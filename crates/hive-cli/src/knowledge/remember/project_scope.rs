//! Project-only facts never fall back to global Hive knowledge.
//!
//! The simple remember paths (`--user-statement`, `--batch`) write to the user root. A fact
//! that belongs to one project says so with `--scope project --target <project-root>` (or
//! `"scope": "project"` per batch fact). Hive then records nothing and names the place the
//! fact belongs: the repository's directives in a Hive source workspace (which has no `.hive/`
//! knowledge of its own), or the project's own knowledge (`hive knowledge add`) elsewhere.

use super::super::{json, sha256_digest, KnowledgeEvidence, KnowledgeResult, Path, WikiError};
use hive_core::TargetGuardError;

/// Where a remembered fact is meant to live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FactScope {
    UserRoot,
    Project,
}

/// Parse `--scope` or a batch fact's `scope`; absent means the user root.
pub(super) fn parse_scope(value: Option<&str>) -> Result<FactScope, WikiError> {
    match value {
        None | Some("user-root") => Ok(FactScope::UserRoot),
        Some("project") => Ok(FactScope::Project),
        Some(other) => Err(WikiError::InvalidInput(format!(
            "scope must be user-root or project; got {other}"
        ))),
    }
}

/// The project a project-scoped fact is about; `--target` is required for it.
pub(super) fn project_target<'a>(target: Option<&'a str>) -> Result<&'a Path, WikiError> {
    target.map(Path::new).ok_or_else(|| {
        WikiError::InvalidInput("a project-scoped fact requires --target <project-root>".to_owned())
    })
}

/// Nothing was recorded: each listed fact belongs to the project, not to global knowledge.
pub(super) fn project_fact_result(
    target: &Path,
    facts: &[serde_json::Value],
) -> Result<KnowledgeResult, WikiError> {
    let source_workspace = match hive_core::ensure_consumer_target(target) {
        Ok(()) => false,
        Err(TargetGuardError::SourceWorkspace { .. }) => true,
        Err(error) => return Err(WikiError::InvalidInput(error.to_string())),
    };
    let (code, destination, message, next_action) = if source_workspace {
        (
            "hive.knowledge-needs-directive",
            "directives",
            "project-only facts are not stored in global Hive knowledge; a Hive source workspace keeps its project rules in its directives, so nothing was recorded",
            "add each listed fact as a rule in this repository's directives (AGENTS.md or .agents/directives) with the current work; record only user-wide facts with --scope user-root",
        )
    } else {
        (
            "hive.knowledge-project-fact",
            "project-knowledge",
            "project-only facts are not stored in global Hive knowledge; nothing was recorded",
            "record each listed fact in the project's own knowledge with `hive knowledge add --target <project-root>`; record only user-wide facts with --scope user-root",
        )
    };
    let data = json!({
        "recorded": false,
        "destination": destination,
        "target": target.display().to_string(),
        "facts": facts,
    });
    Ok(KnowledgeResult {
        schema_version: 1,
        action: "RememberKnowledge",
        status: "blocked",
        exit_code: 3,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![KnowledgeEvidence {
            kind: "report",
            locator: ".hive/knowledge".to_owned(),
            digest: sha256_digest(data.to_string().as_bytes()),
        }],
        next_action: Some(next_action.to_owned()),
        data: Some(data),
    })
}
