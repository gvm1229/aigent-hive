//! Turns the facts of an old Hive (up to 0.17.0-test.39) into new ones, once.
//! Remove this with 0.19.0.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hive_core::{project_names, project_root};
use hive_knowledge::{Fact, Knowledge, Sensitive, sensitive};

use crate::backup::{Moved, backup};
use crate::{Computer, files};

/// What became of the old facts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Converted {
    pub kept: usize,
    /// Kept in the confidential place, because they look personal.
    pub confidential: usize,
    /// Out of date, or only read from a repository that still says it. In the backup.
    pub retired: usize,
    /// Keys of facts that look like a password or key. In the backup only.
    pub secret: Vec<String>,
    /// Old names of projects whose folder is not known, with the number of their facts.
    pub homeless: BTreeMap<String, usize>,
    pub backup: PathBuf,
}

/// Where old facts wait, if there are any.
pub fn old_facts(computer: &Computer) -> Option<PathBuf> {
    Some(computer.hive.join("knowledge").join("Claims")).filter(|folder| folder.is_dir())
}

/// Converts every old fact. `projects` is the text of the old `collections.yml`, which says
/// where the projects were. The old files go to the backup.
pub fn convert(computer: &Computer, projects: &str) -> Result<Option<Converted>, String> {
    let Some(old) = old_facts(computer) else { return Ok(None) };
    backup(computer)?;
    let places = places(projects);
    let mut done = Converted::default();
    for folder in folders(&old)? {
        let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let everywhere = id == "user-root";
        let names = match places.get(&id) {
            Some(path) => names(path),
            None => vec![id.clone()],
        };
        let homeless = !everywhere && !places.contains_key(&id);
        let before = done.kept;
        take(computer, &folder, names, everywhere, &mut done)?;
        if homeless && done.kept > before {
            done.homeless.insert(id, done.kept - before);
        }
    }
    let moved = Moved::new(computer)?;
    moved.take(&old)?;
    let list = old.with_file_name("suppression.yml");
    if list.exists() {
        moved.take(&list)?;
    }
    done.backup = moved.folder;
    Ok(Some(done))
}

/// Converts the facts that an old Hive kept inside a project.
pub(crate) fn take_over(
    computer: &Computer,
    folder: &Path,
    root: &Path,
    done: &mut Converted,
) -> Result<(), String> {
    take(computer, folder, project_names(root), false, done)
}

fn take(
    computer: &Computer,
    folder: &Path,
    names: Vec<String>,
    everywhere: bool,
    done: &mut Converted,
) -> Result<(), String> {
    let store = Knowledge::new(&computer.hive, names);
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    for file in facts(folder)? {
        let text = files::read(&file)?.replace("\r\n", "\n");
        let Some(mut fact) = parse(&text) else {
            done.retired += 1;
            continue;
        };
        let count = used.entry(fact.key.clone()).or_default();
        *count += 1;
        if *count > 1 {
            fact.key = format!("{}-{count}", fact.key);
        }
        let found = sensitive(&format!("{} {}", fact.text, fact.names.join(" ")));
        if matches!(found, Some(Sensitive::Secret(_))) {
            done.secret.push(fact.key);
            continue;
        }
        fact.confidential = found.is_some() || text.contains("\nvisibility: confidential\n");
        store.put(&fact, everywhere)?;
        done.kept += 1;
        done.confidential += usize::from(fact.confidential);
    }
    Ok(())
}

/// The names of a project that may be gone by now.
fn names(path: &Path) -> Vec<String> {
    project_names(&project_root(path).unwrap_or_else(|_| path.to_owned()))
}

/// Old project ids with their folders.
fn places(projects: &str) -> BTreeMap<String, PathBuf> {
    let mut places = BTreeMap::new();
    let mut id = None;
    for line in projects.lines() {
        let line = line.trim_start_matches(['-', ' ']);
        if let Some(value) = line.strip_prefix("collection_id:") {
            id = Some(plain(value));
        } else if let Some(value) = line.strip_prefix("local_locator:")
            && let Some(id) = &id
        {
            places.insert(id.clone(), PathBuf::from(plain(value)));
        }
    }
    places
}

/// Reads an old file. `None` for one that no longer holds or was copied from a repository.
fn parse(text: &str) -> Option<Fact> {
    let (head, body) = text.strip_prefix("---\n")?.split_once("\n---\n")?;
    let value = |name: &str| {
        let line = head.lines().find_map(|line| line.trim_start().strip_prefix(name));
        line.map(plain).filter(|value| !value.is_empty())
    };
    let gone = value("status:").is_some_and(|status| status == "superseded")
        || head.contains("\n  deprecated:")
        || head.contains("\nscan_metadata:");
    // Pages in a project only had an id.
    let key: String = value("claim_key:")
        .or_else(|| value("id:"))?
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    if gone || body.trim().is_empty() {
        return None;
    }
    // A key needs three letters or digits, and some old ones have none that fit.
    let key = if key.chars().filter(char::is_ascii_alphanumeric).count() < 3 {
        format!("old-fact-{key}")
    } else {
        key
    };
    let others = head.lines().skip_while(|line| line.trim() != "aliases:").skip(1);
    let others = others.map_while(|line| line.trim_start().strip_prefix("- ")).map(plain);
    let subject = value("subject:").map(|subject| subject.replace(['/', '-'], " "));
    let day = |name: &str| value(name).and_then(|time| time.get(..10).map(str::to_owned));
    Some(Fact {
        key,
        names: others.chain(subject).map(|name| name.replace(',', " ")).collect(),
        added: day("recorded_at:").or_else(|| day("verified_at:")).unwrap_or_default(),
        until: day("expires_at:"),
        from: value("source_kind:").map(|kind| match kind.as_str() {
            "user-statement" => "the user, in an old Hive".to_owned(),
            _ => format!("{kind}, in an old Hive"),
        }),
        title: None,
        text: body.trim().to_owned(),
        confidential: false,
    })
}

fn plain(value: &str) -> String {
    value.trim().trim_matches(['"', '\'']).to_owned()
}

fn folders(folder: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(entries(folder)?.into_iter().filter(|path| path.is_dir()).collect())
}

fn facts(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let found = entries(folder)?.into_iter();
    Ok(found.filter(|path| path.extension().is_some_and(|e| e == "md")).collect())
}

fn entries(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(folder).map_err(|e| files::at(folder, e))?;
    let paths = entries.map(|entry| entry.map(|entry| entry.path()));
    let mut paths = paths.collect::<Result<Vec<_>, _>>().map_err(|e| files::at(folder, e))?;
    paths.sort();
    Ok(paths)
}
