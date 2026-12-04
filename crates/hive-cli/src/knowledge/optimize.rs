//! `hive knowledge optimize plan`: read-only knowledge optimization report (OV170-076 S8).

use super::{
    optional, parse_options, require_shared_wiki_enabled, required, sha256_digest, success,
    KnowledgeResult, Path, PathBuf, RagStore, WikiError,
};
use hive_wiki::optimize::{normalize_documents, optimize_plan, PlanContext};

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

/// The target's Markdown documents, normalized, up to the byte limit; and whether it was cut.
fn read_documents(target: &Path) -> (String, bool) {
    let mut documents = String::new();
    let mut stack = vec![PathBuf::new()];
    let mut seen = 0_usize;
    while let Some(relative) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(target.join(&relative)) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            seen += 1;
            if seen > MAX_TARGET_FILES || documents.len() >= MAX_DOCUMENT_BYTES {
                return (documents, true);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                stack.push(relative.join(&name));
            } else if kind.is_file() && name.to_ascii_lowercase().ends_with(".md") {
                if let Ok(text) = std::fs::read_to_string(entry.path()) {
                    documents.push_str(&normalize_documents(&text));
                }
            }
        }
    }
    (documents, false)
}

fn empty_plan(as_of: &str) -> KnowledgeResult {
    let plan = optimize_plan(
        &[],
        &PlanContext {
            as_of: as_of.to_owned(),
            ..PlanContext::default()
        },
    );
    success(
        "PlanKnowledgeOptimization",
        "hive.knowledge-optimize-planned",
        "knowledge store is not initialized yet; nothing to plan and nothing was changed",
        Vec::new(),
        ".hive/knowledge",
        &sha256_digest(as_of.as_bytes()),
        serde_json::json!({"plan": plan, "changed": false, "initialized": false}),
    )
}

fn plan(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(arguments, &["--user-root", "--target", "--as-of"])?;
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
    // Read-only: an uninitialized store gets an empty plan instead of being initialized.
    let Ok(registry) = store.load_registry() else {
        return Ok(empty_plan(&as_of));
    };
    let snapshot = store.load_canonical_snapshot(1)?;
    let target = optional(&options, "--target").map(PathBuf::from);
    let target_collection = target.as_ref().and_then(|target| {
        super::derive_optional_current_collection_authority(&registry, target)
            .ok()
            .and_then(|(_, collection)| collection)
    });
    let (documents_text, documents_truncated) = target.as_ref().map_or((None, false), |target| {
        let (text, truncated) = read_documents(target);
        (Some(text), truncated)
    });
    let context = PlanContext {
        cutoff: super::lifetime::day_before(&as_of),
        as_of,
        target,
        target_collection,
        documents_truncated,
        hive_commands: crate::cli_help::COMMANDS
            .iter()
            .map(|command| command.name.to_owned())
            .collect(),
        documents_text,
    };
    let plan = optimize_plan(&snapshot.claims, &context);
    let value = serde_json::to_value(&plan).map_err(|error| WikiError::Io(error.to_string()))?;
    let digest = sha256_digest(value.to_string().as_bytes());
    Ok(success(
        "PlanKnowledgeOptimization",
        "hive.knowledge-optimize-planned",
        "read-only knowledge optimization plan; nothing was changed",
        Vec::new(),
        ".hive/knowledge",
        &digest,
        serde_json::json!({"plan": plan, "plan_digest": digest, "changed": false}),
    ))
}
