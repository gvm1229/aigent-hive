//! `hive knowledge optimize plan`: read-only knowledge optimization report (OV170-076 S8).

use super::{
    ensure_rag_registry, optional, parse_options, require_shared_wiki_enabled, required,
    sha256_digest, success, KnowledgeResult, Path, PathBuf, RagStore, WikiError,
};
use hive_wiki::optimize::{normalize_documents, optimize_plan, PlanContext};
use std::collections::BTreeSet;

/// Most files walked in the target folder for path and document checks.
const MAX_TARGET_FILES: usize = 20_000;
/// Most document bytes read for the "can be read again" check.
const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const SKIPPED_DIRECTORIES: &[&str] = &[".git", "target", "node_modules", ".hive"];

pub(super) fn run_optimize(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    match arguments.first().map(String::as_str) {
        Some("plan") => plan(&arguments[1..]),
        _ => Err(WikiError::InvalidInput(
            "knowledge optimize requires plan (apply arrives with OV170-076 S9)".to_owned(),
        )),
    }
}

fn walk_target(target: &Path) -> (BTreeSet<String>, String) {
    let mut paths = BTreeSet::new();
    let mut documents = String::new();
    let mut stack = vec![PathBuf::new()];
    let mut seen = 0_usize;
    while let Some(relative) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(target.join(&relative)) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            seen += 1;
            if seen > MAX_TARGET_FILES {
                return (paths, documents);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = relative.join(&name);
            let display = child.to_string_lossy().replace('\\', "/");
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                    paths.insert(display);
                    stack.push(child);
                }
            } else {
                if name.to_ascii_lowercase().ends_with(".md")
                    && documents.len() < MAX_DOCUMENT_BYTES
                {
                    if let Ok(text) = std::fs::read_to_string(entry.path()) {
                        documents.push_str(&normalize_documents(&text));
                    }
                }
                paths.insert(display);
            }
        }
    }
    (paths, documents)
}

fn read_lines(
    path: &Path,
    shown: &str,
    origin: &hive_wiki::rule_check::RuleOrigin,
) -> Vec<hive_wiki::rule_check::RuleLine> {
    std::fs::read_to_string(path).map_or_else(
        |_| Vec::new(),
        |text| hive_wiki::rule_check::rule_lines(shown, &text, origin),
    )
}

/// Rule lines of the target's instruction files: always-read entry files and references.
fn instruction_lines(target: &Path) -> Vec<hive_wiki::rule_check::RuleLine> {
    use hive_wiki::rule_check::RuleOrigin;
    let mut lines = Vec::new();
    for name in ["AGENTS.md", "CLAUDE.md", "GEMINI.md"] {
        lines.extend(read_lines(
            &target.join(name),
            name,
            &RuleOrigin::AlwaysRead,
        ));
    }
    let mut stack = vec![
        PathBuf::from(".agents/directives"),
        PathBuf::from(".agents/skills"),
    ];
    while let Some(relative) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(target.join(&relative)) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let child = relative.join(entry.file_name());
            let shown = child.to_string_lossy().replace('\\', "/");
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(child),
                Ok(kind) if kind.is_file() && shown.to_ascii_lowercase().ends_with(".md") => {
                    lines.extend(read_lines(&entry.path(), &shown, &RuleOrigin::Reference));
                }
                _ => {}
            }
        }
    }
    lines.sort_by(|left, right| left.path.cmp(&right.path).then(left.line.cmp(&right.line)));
    lines
}

/// Rule lines of a host memory folder, read only on request; findings name file and line only.
fn memory_lines(folder: &Path) -> Vec<hive_wiki::rule_check::RuleLine> {
    use hive_wiki::rule_check::RuleOrigin;
    let mut lines = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return lines;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(".md")
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            lines.extend(read_lines(
                &entry.path(),
                &format!("memory/{name}"),
                &RuleOrigin::HostMemory,
            ));
        }
    }
    lines.sort_by(|left, right| left.path.cmp(&right.path).then(left.line.cmp(&right.line)));
    lines
}

fn plan(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(
        arguments,
        &[
            "--user-root",
            "--target",
            "--as-of",
            "--rules",
            "--host-memory",
        ],
    )?;
    let rules = match optional(&options, "--rules") {
        None | Some("no") => false,
        Some("yes") => true,
        Some(_) => {
            return Err(WikiError::InvalidInput(
                "--rules takes yes or no".to_owned(),
            ))
        }
    };
    if optional(&options, "--host-memory").is_some() && !rules {
        return Err(WikiError::InvalidInput(
            "--host-memory is read only together with --rules yes".to_owned(),
        ));
    }
    let user_root = PathBuf::from(required(&options, "--user-root")?);
    require_shared_wiki_enabled(&user_root)?;
    let as_of = match optional(&options, "--as-of") {
        Some(day) if day.len() == 10 && day.as_bytes()[4] == b'-' && day.as_bytes()[7] == b'-' => {
            day.to_owned()
        }
        Some(_) => {
            return Err(WikiError::InvalidInput(
                "--as-of takes a date such as 2026-12-31".to_owned(),
            ))
        }
        None => super::lifetime::today(),
    };
    let store = RagStore::open(&user_root)?;
    // Only a first-use registry initialization may write; the plan itself changes nothing.
    let initialized = ensure_rag_registry(&user_root, &store)?;
    let snapshot = store.load_canonical_snapshot(initialized.generation.saturating_add(1))?;
    let (existing_paths, documents_text) = optional(&options, "--target")
        .map(|target| walk_target(Path::new(target)))
        .map_or((None, None), |(paths, text)| (Some(paths), Some(text)));
    let context = PlanContext {
        as_of,
        existing_paths,
        hive_commands: crate::cli_help::COMMANDS
            .iter()
            .map(|command| command.name.to_owned())
            .collect(),
        documents_text,
    };
    let mut plan = optimize_plan(&snapshot.claims, &context);
    if rules {
        // OV170-076 S15: instruction files of the target, and host memory only when named.
        let mut lines = optional(&options, "--target")
            .map_or_else(Vec::new, |target| instruction_lines(Path::new(target)));
        if let Some(memory) = optional(&options, "--host-memory") {
            lines.extend(memory_lines(Path::new(memory)));
        }
        plan.findings.extend(hive_wiki::rule_check::rule_findings(
            &snapshot.claims,
            &lines,
            env!("CARGO_PKG_VERSION"),
        ));
        plan.findings.sort_by(|left, right| {
            left.grade
                .cmp(&right.grade)
                .then_with(|| left.kind.cmp(&right.kind))
                .then_with(|| left.claim_ids.cmp(&right.claim_ids))
                .then_with(|| left.locations.cmp(&right.locations))
        });
        plan.counts.clear();
        for finding in &plan.findings {
            *plan.counts.entry(finding.kind.clone()).or_insert(0) += 1;
        }
    }
    let value = serde_json::to_value(&plan).map_err(|error| WikiError::Io(error.to_string()))?;
    let digest = sha256_digest(value.to_string().as_bytes());
    Ok(success(
        "PlanKnowledgeOptimization",
        "hive.knowledge-optimize-planned",
        "read-only knowledge optimization plan; nothing was changed",
        initialized.changed_paths,
        ".hive/knowledge",
        &digest,
        serde_json::json!({"plan": plan, "plan_digest": digest, "changed": false}),
    ))
}
