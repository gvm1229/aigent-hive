//! `--project <name>` on `remember` and `retrieve` (cross-project PR-B, sub-function Apollon).
//!
//! A name resolves through the project catalog (collection id, alias, then shown folder name).
//! A name that finds no single project, or a user root with no catalog (the Markdown global Wiki
//! off, or the Notion backend), returns `blocked` with the reason and the way forward; it never
//! returns an empty answer that would look like "no knowledge".

use super::{json, sha256_digest, KnowledgeEvidence, KnowledgeResult, Path, Value, WikiError};
use crate::project_catalog::{find_named, NamedLookupError, NamedProject};

/// Which command asked, for the result's action and its wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asker {
    Remember,
    Retrieve,
}

impl Asker {
    const fn action(self) -> &'static str {
        match self {
            Self::Remember => "RememberKnowledge",
            Self::Retrieve => "RetrieveKnowledge",
        }
    }

    const fn nothing(self) -> &'static str {
        match self {
            Self::Remember => "nothing was recorded",
            Self::Retrieve => "nothing was searched",
        }
    }

    const fn meanwhile(self) -> &'static str {
        match self {
            Self::Remember => "until then, save with --scope global, or --scope project --target <project-root> for the current project",
            Self::Retrieve => "until then, search global knowledge and the current project with --target <project-root>",
        }
    }
}

/// A `--project` name that found no single catalog project.
pub(super) struct Blocked {
    pub(super) name: String,
    pub(super) error: NamedLookupError,
}

/// Resolve one `--project` name; a lookup that cannot decide is returned as [`Blocked`].
///
/// # Errors
///
/// Returns an error only when the catalog exists but cannot be read.
pub(super) fn resolve(
    user_root: &Path,
    name: &str,
) -> Result<Result<NamedProject, Blocked>, WikiError> {
    match find_named(user_root, name) {
        Ok(project) => Ok(Ok(project)),
        Err(NamedLookupError::Unreadable(message)) => Err(WikiError::Verification(format!(
            "the project catalog could not be read: {message}"
        ))),
        Err(error) => Ok(Err(Blocked {
            name: name.to_owned(),
            error,
        })),
    }
}

/// The notice group facts are listed under when their project was not found.
pub(super) const NOT_FOUND_GROUP: &str = "project-not-found";

/// The blocked result for a `--project` name; `facts` are the remember facts that waited for it.
pub(super) fn blocked_result(asker: Asker, blocked: &Blocked, facts: &[Value]) -> KnowledgeResult {
    let name = &blocked.name;
    let nothing = asker.nothing();
    let (code, message, next_action, detail) = match &blocked.error {
        NamedLookupError::Unavailable(reason) => (
            "hive.knowledge-project-catalog-unavailable",
            format!(
                "--project {name} needs the project catalog, which lives in the Markdown global Wiki; here the Wiki is off or uses the Notion backend, so {nothing}"
            ),
            format!(
                "turn the Markdown global Wiki on with `hive setup --scope user --section wiki` (choose Markdown), then register the project with `hive project register --target <folder>`; {}",
                asker.meanwhile()
            ),
            json!({"reason": reason}),
        ),
        NamedLookupError::Unknown(known) => (
            "hive.knowledge-project-unknown",
            format!("no catalog project is named `{name}`, so {nothing}"),
            "register the project once with `hive project register --target <folder> [--alias <name>]`, or use one of the listed names (`hive project list` shows every project)".to_owned(),
            json!({"known_projects": known}),
        ),
        NamedLookupError::Ambiguous(candidates) => (
            "hive.knowledge-project-ambiguous",
            format!("`{name}` names several catalog projects, so {nothing}"),
            "ask the user which listed project is meant, then run the same command again with that project's collection_id as --project <collection-id>".to_owned(),
            json!({"candidates": candidates}),
        ),
        NamedLookupError::Unreadable(reason) => (
            "hive.knowledge-project-catalog-unreadable",
            format!("the project catalog could not be read, so {nothing}"),
            "run `hive project list` to see the catalog error".to_owned(),
            json!({"reason": reason}),
        ),
    };
    let data = match asker {
        Asker::Remember => json!({
            "recorded": false,
            "project": name,
            "detail": detail,
            "facts": facts,
        }),
        Asker::Retrieve => json!({"searched": false, "project": name, "detail": detail}),
    };
    KnowledgeResult {
        schema_version: 1,
        action: asker.action(),
        status: "blocked",
        exit_code: 3,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: vec![KnowledgeEvidence {
            kind: "report",
            locator: ".hive/knowledge".to_owned(),
            digest: sha256_digest(data.to_string().as_bytes()),
        }],
        next_action: Some(next_action),
        data: Some(data),
    }
}
