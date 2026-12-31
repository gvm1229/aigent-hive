//! Limits that keep the code small: line budgets, file size, dependency direction,
//! expiry dates, and no path carried over from the old code.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::output;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub total_lines: usize,
    pub file_warn: usize,
    pub file_block: usize,
    pub old_commit: String,
    pub shared_paths: BTreeSet<String>,
    pub crates: BTreeMap<String, CrateRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateRule {
    pub lines: usize,
    pub may_use: BTreeSet<String>,
}

/// One workspace crate as measured.
pub struct Crate {
    pub name: String,
    /// Product crates count against the total. Tooling does not.
    pub product: bool,
    pub uses: BTreeSet<String>,
    pub files: Vec<Source>,
}

pub struct Source {
    pub path: String,
    pub text: String,
}

#[derive(Default)]
pub struct Report {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub total: usize,
}

/// Measures the repository at `root` and fails on any broken limit.
pub fn check(root: &Path) -> Result<(), String> {
    let text = fs::read_to_string(root.join("structure.toml")).map_err(|e| e.to_string())?;
    let rules: Rules = toml::from_str(&text).map_err(|e| format!("structure.toml: {e}"))?;
    let mut report = judge(&rules, &crates(root)?, &today());

    let tracked = output(root, "git", &["ls-files"])?;
    let old = output(root, "git", &["ls-tree", "-r", "--name-only", &rules.old_commit])
        .map_err(|e| format!("cannot list the old code; fetch {} first: {e}", rules.old_commit))?;
    report.errors.extend(reused_paths(&rules, &tracked, &old));

    println!("product lines: {} of {}", report.total, rules.total_lines);
    for warning in &report.warnings {
        println!("warning: {warning}");
    }
    if report.errors.is_empty() { Ok(()) } else { Err(report.errors.join("\n")) }
}

/// Applies the limits to measured crates. `today` is `YYYY-MM-DD`.
pub fn judge(rules: &Rules, crates: &[Crate], today: &str) -> Report {
    let mut report = Report::default();
    for item in crates {
        let lines: usize = item.files.iter().map(|f| f.text.lines().count()).sum();
        if item.product {
            report.total += lines;
        }
        let Some(rule) = rules.crates.get(&item.name) else {
            report.errors.push(format!("{}: not listed in structure.toml", item.name));
            continue;
        };
        if lines > rule.lines {
            report.errors.push(format!("{}: {lines} lines, budget {}", item.name, rule.lines));
        }
        for used in item.uses.difference(&rule.may_use) {
            report.errors.push(format!("{} may not depend on {used}", item.name));
        }
        for file in &item.files {
            file_limits(rules, file, today, &mut report);
        }
    }
    if report.total > rules.total_lines {
        report.errors.push(format!("total: {} lines, budget {}", report.total, rules.total_lines));
    }
    report
}

fn file_limits(rules: &Rules, file: &Source, today: &str, report: &mut Report) {
    let lines = file.text.lines().count();
    if lines > rules.file_block {
        report.errors.push(format!("{}: {lines} lines, limit {}", file.path, rules.file_block));
    } else if lines > rules.file_warn {
        report.warnings.push(format!("{}: {lines} lines", file.path));
    }
    for (line, note) in notes(&file.text) {
        let place = format!("{}:{line}", file.path);
        let expiry =
            note.split_once("EXPIRES(").map(|(_, rest)| rest.split(')').next().unwrap_or(""));
        match expiry {
            None if !note.starts_with("//") => {
                report
                    .errors
                    .push(format!("{place}: allow needs EXPIRES(YYYY-MM-DD) in its reason"));
            }
            Some(date) if !is_date(date) => {
                report.errors.push(format!("{place}: EXPIRES needs a YYYY-MM-DD date"));
            }
            Some(date) if date < today => report.errors.push(format!("{place}: expired on {date}")),
            _ => {}
        }
    }
}

/// Comments and whole `allow` attributes, each with its line number.
fn notes(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut lines = text.lines().enumerate();
    while let Some((index, line)) = lines.next() {
        let mut note = line.trim().to_owned();
        if note.starts_with("#[allow(") || note.starts_with("#![allow(") {
            while !note.ends_with(")]") {
                let Some((_, next)) = lines.next() else { break };
                note.push_str(next.trim());
            }
        } else if !note.starts_with("//") {
            continue;
        }
        found.push((index + 1, note));
    }
    found
}

fn is_date(text: &str) -> bool {
    text.len() == 10
        && text
            .char_indices()
            .all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
}

/// Lists tracked paths that already existed in the old code and are not shared by design.
pub fn reused_paths(rules: &Rules, tracked: &str, old: &str) -> Vec<String> {
    let old: BTreeSet<&str> = old.lines().collect();
    tracked
        .lines()
        .filter(|path| old.contains(path) && !rules.shared_paths.contains(*path))
        .map(|path| format!("{path}: this path belongs to the old code"))
        .collect()
}

fn crates(root: &Path) -> Result<Vec<Crate>, String> {
    #[derive(Deserialize)]
    struct Metadata {
        packages: Vec<Package>,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
        manifest_path: String,
        dependencies: Vec<Dependency>,
    }
    #[derive(Deserialize)]
    struct Dependency {
        name: String,
        path: Option<String>,
    }

    let json = output(root, "cargo", &["metadata", "--no-deps", "--format-version", "1"])?;
    let metadata: Metadata = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for package in metadata.packages {
        let dir = Path::new(&package.manifest_path).parent().ok_or("manifest has no folder")?;
        let mut files = Vec::new();
        sources(root, &dir.join("src"), &mut files)?;
        result.push(Crate {
            product: package.name != "xtask",
            uses: package
                .dependencies
                .into_iter()
                .filter(|d| d.path.is_some())
                .map(|d| d.name)
                .collect(),
            name: package.name,
            files,
        });
    }
    Ok(result)
}

fn sources(root: &Path, dir: &Path, files: &mut Vec<Source>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            sources(root, &path, files)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(Source {
                path: path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/"),
                text: fs::read_to_string(&path).map_err(|e| e.to_string())?,
            });
        }
    }
    Ok(())
}

/// Today in UTC as `YYYY-MM-DD`, from days since 1970 (Howard Hinnant's civil calendar method).
fn today() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
