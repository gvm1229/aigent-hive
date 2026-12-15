//! A global fact that names a registered project is held back (OV170-106).
//!
//! A project's rules belong to that project: a fact stored in global Hive knowledge reaches
//! every project, so a rule that only fits one of them leaks into all the others. The check uses
//! one general signal, the same one the optimization plan's `rehome` finding uses: the fact
//! names a catalog project by its name, alias or folder name ([`hive_wiki::optimize::mentioned_projects`]).
//! There is no keyword list; a project known under another name gets that name with
//! `hive project register --alias`.
//!
//! A `--scope global` fact that names a project records nothing and returns `blocked` with
//! `hive.knowledge-project-fact-in-global`, listing the fact and the projects it names. The user
//! then chooses: store it in the project (`--scope project --project <name>`), in both, or keep
//! it global on purpose (`--keep-global yes`, or `"keep_global": true` per batch fact). Without
//! a ready project catalog there is nothing to compare against and the write goes on as before.

use super::super::{json, sha256_digest, KnowledgeEvidence, KnowledgeResult, Value, WikiError};
use super::RememberRequest;

/// Result code of a global fact that names a project.
pub(super) const CODE: &str = "hive.knowledge-project-fact-in-global";
/// Notice group the held-back facts are listed under.
pub(super) const GROUP: &str = "names-project";

/// The three choices, recommendation first.
const CHOICES: [(&str, &str); 3] = [
    ("project", "store it only in the named project: --scope project --project <name> (recommended; a project's rules stay in that project)"),
    ("both", "store it in the named project and let every project find it: --scope both --project <name>"),
    ("keep-global", "it is a user-wide rule that only mentions the project: run the same command again with --keep-global yes (a --batch fact takes \"keep_global\": true)"),
];

/// Parse `--keep-global`: `yes` keeps a project-naming fact global on purpose.
pub(super) fn parse_keep_global(value: Option<&str>) -> Result<bool, WikiError> {
    match value {
        None | Some("no") => Ok(false),
        Some("yes") => Ok(true),
        Some(other) => Err(WikiError::InvalidInput(format!(
            "--keep-global takes yes or no; got {other}"
        ))),
    }
}

pub(super) use super::super::project_mentions::{catalog_projects, named_projects};

/// One held-back fact, as the result and the Apollon notice list it.
pub(super) fn held_fact(index: usize, request: &RememberRequest, projects: &[String]) -> Value {
    json!({
        "fact": index,
        "claim_key": request.claim_key,
        "kind": request.kind,
        "subject": request.subject,
        "normalized_fact": request.normalized_fact,
        "projects": projects,
        "scope": GROUP,
        "disposition": "blocked",
    })
}

/// Nothing was recorded: a global fact names a registered project.
pub(super) fn blocked_result(facts: &[Value]) -> KnowledgeResult {
    let data = json!({
        "recorded": false,
        "facts": facts,
        "choices": CHOICES
            .iter()
            .map(|(id, effect)| json!({"id": id, "effect": effect}))
            .collect::<Vec<_>>(),
    });
    KnowledgeResult {
        schema_version: 1,
        action: "RememberKnowledge",
        status: "blocked",
        exit_code: 3,
        code: CODE,
        message: "a global fact names a registered project, so nothing was recorded: a project's rules belong to that project".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![KnowledgeEvidence {
            kind: "report",
            locator: ".hive/knowledge".to_owned(),
            digest: sha256_digest(data.to_string().as_bytes()),
        }],
        next_action: Some(
            "unless the user already said it is user-wide, ask one self-contained choice question per listed fact with its text and project (project recommended, both, keep-global); then run the same command again with --scope project|both --project <name>, or with --keep-global yes; a --batch file takes \"scope\", \"project\" or \"keep_global\": true per fact; in an autonomous run, hold the save and list it in the final questions instead of keeping it global"
                .to_owned(),
        ),
        data: Some(data),
    }
}
