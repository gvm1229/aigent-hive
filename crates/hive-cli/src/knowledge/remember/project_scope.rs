//! Where a remember stores a fact: global Hive knowledge, one project, or both.
//!
//! Every remember path (`--user-statement`, `--batch`, `--request`) must say where its facts
//! go (`--scope global|project|both`, or `"scope"` per batch fact; `user-root` stays an alias
//! of `global`). A write without a scope records nothing and returns `blocked` with
//! `hive.knowledge-scope-required`, listing the facts that wait for a scope, so a stale caller
//! learns the three choices and recovers in one retry instead of filling global knowledge.
//!
//! A fact that belongs to one project says so with `--scope project` and either `--target
//! <project-root>` (the current project) or `--project <name>` (a catalog project, from any
//! folder). It is stored in that project's knowledge collection, visible only there. `--scope
//! both` stores it in the project collection with shared visibility, so every project and the
//! user root can find it too.
//!
//! A consumer project (a folder with `.hive/`) that is not in the project registry yet is
//! registered by the same first-record path `hive knowledge add` uses. Only where no project
//! store exists does Hive record nothing: a Hive source workspace keeps its project rules in its
//! directives, and a folder without `.hive/` has no project knowledge at all.

use super::super::{
    auto_register, derive_optional_current_collection_authority, ensure_rag_registry, json,
    map_rag_error, plan_remember, sha256_digest, KnowledgeEvidence, KnowledgeResult, Path,
    RagStore, RagVisibility, RememberRequest, SharedTargetKind, Value, WikiError,
};
use hive_core::TargetGuardError;

/// Where a remembered fact is meant to live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FactScope {
    UserRoot,
    Project,
    Both,
}

impl FactScope {
    /// Whether the fact needs a project store.
    pub(super) const fn in_project(self) -> bool {
        matches!(self, Self::Project | Self::Both)
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::UserRoot => "global",
            Self::Project => "project",
            Self::Both => "both",
        }
    }
}

/// Parse `--scope` or a batch fact's `scope`; `None` means the caller gave no scope.
pub(super) fn parse_scope(value: Option<&str>) -> Result<Option<FactScope>, WikiError> {
    match value {
        None => Ok(None),
        Some("global" | "user-root") => Ok(Some(FactScope::UserRoot)),
        Some("project") => Ok(Some(FactScope::Project)),
        Some("both") => Ok(Some(FactScope::Both)),
        Some(other) => Err(WikiError::InvalidInput(format!(
            "scope must be global (alias user-root), project, or both; got {other}"
        ))),
    }
}

/// A strict `--request` names its collection and visibility itself; `--scope` must agree.
pub(super) fn check_request_scope(
    request: &RememberRequest,
    scope: FactScope,
) -> Result<(), WikiError> {
    let global = request.collection_id == hive_wiki::collection::USER_ROOT_COLLECTION_ID;
    let agrees = match scope {
        FactScope::UserRoot => global,
        FactScope::Project => !global && request.visibility != RagVisibility::Shared,
        FactScope::Both => !global && request.visibility == RagVisibility::Shared,
    };
    if agrees {
        return Ok(());
    }
    Err(WikiError::InvalidInput(format!(
        "--scope {} does not match the request (collection `{}`, {:?} visibility): global is the user-root collection, project a project collection that is not shared, both a shared project collection",
        scope.as_str(),
        request.collection_id,
        request.visibility
    )))
}

/// Shape and secret checks for a fact a blocked result echoes; nothing is written.
pub(super) fn check_echo(request: &RememberRequest) -> Result<(), WikiError> {
    let mut probe = request.clone();
    // Explicit supersedes need the stored claims; the echo only needs the fact itself checked.
    probe.supersedes.clear();
    probe.expected_active_digest = None;
    plan_remember(&[], &probe, 1).map_err(map_rag_error)?;
    Ok(())
}

/// The notice group facts that wait for a scope are listed under.
const NEEDS_SCOPE_GROUP: &str = "needs-scope";

/// One fact that waits for a scope, as the result and the Apollon notice list it.
pub(super) fn pending_fact(index: usize, request: &RememberRequest) -> Value {
    json!({
        "fact": index,
        "claim_key": request.claim_key,
        "kind": request.kind,
        "subject": request.subject,
        "normalized_fact": request.normalized_fact,
        "scope": NEEDS_SCOPE_GROUP,
        "disposition": "blocked",
    })
}

/// The three choices, in the order the agent offers them after its recommendation.
pub(super) const SCOPE_CHOICES: [(&str, &str); 3] = [
    ("global", "global Hive knowledge: every project and folder can find it"),
    ("project", "this project only: add --target <project-root> for the current project or --project <name> for a catalog project"),
    ("both", "stored in the project (--target or --project as for project) and found globally too"),
];

/// Nothing was recorded: the write named no scope (cross-project PR-B).
pub(super) fn scope_required_result(facts: &[Value]) -> KnowledgeResult {
    let data = json!({
        "recorded": false,
        "facts": facts,
        "choices": SCOPE_CHOICES
            .iter()
            .map(|(id, effect)| json!({"id": id, "effect": effect}))
            .collect::<Vec<_>>(),
    });
    KnowledgeResult {
        schema_version: 1,
        action: "RememberKnowledge",
        status: "blocked",
        exit_code: 3,
        code: "hive.knowledge-scope-required",
        message: "every remember needs a scope, so nothing was recorded: --scope global (all projects), --scope project (this project only) or --scope both (the project, also found globally)".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![KnowledgeEvidence {
            kind: "report",
            locator: ".hive/knowledge".to_owned(),
            digest: sha256_digest(data.to_string().as_bytes()),
        }],
        next_action: Some(
            "unless the user already said where, recommend one scope and ask one choice question for the listed facts (global, project, both); then run the same command again with --scope global|project|both (a --batch file takes \"scope\" per fact); project and both also take --target <project-root> for the current project or --project <name> for a named catalog project; in an autonomous run, hold the save and list it in the final questions instead of choosing global"
                .to_owned(),
        ),
        data: Some(data),
    }
}

/// The project a project-scoped fact is about; `--target` is required for it.
pub(super) fn project_target(target: Option<&str>) -> Result<&Path, WikiError> {
    target.map(Path::new).ok_or_else(|| {
        WikiError::InvalidInput(
            "a project or both scoped fact requires --target <project-root> (the current project) or --project <name> (a catalog project)".to_owned(),
        )
    })
}

/// Why a project fact cannot be stored at its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoStore {
    /// A Hive source workspace: project rules belong in its directives.
    Directive,
    /// A folder without a Hive project file `.hive/config/harness.toml` (or the user root
    /// itself): no project knowledge exists. A `.hive/` with no project file counts too, so
    /// it gets this notice instead of the first-record registration refusal.
    NoProject,
}

impl NoStore {
    /// The notice group the blocked facts are listed under.
    const fn group(self) -> &'static str {
        match self {
            Self::Directive => "directive",
            Self::NoProject => "no-project-store",
        }
    }
}

/// Whether the target has no project store, checked before anything is written.
pub(super) fn missing_store(target: &Path, user_root: &Path) -> Result<Option<NoStore>, WikiError> {
    match hive_core::ensure_consumer_target(target) {
        Ok(()) => {}
        Err(TargetGuardError::SourceWorkspace { .. }) => return Ok(Some(NoStore::Directive)),
        Err(error) => return Err(WikiError::InvalidInput(error.to_string())),
    }
    let is_user_root =
        hive_wiki::shared::canonical_root(target)? == hive_wiki::shared::canonical_root(user_root)?;
    let has_project = std::fs::symlink_metadata(target.join(auto_register::HARNESS))
        .is_ok_and(|meta| meta.is_file());
    Ok((is_user_root || !has_project).then_some(NoStore::NoProject))
}

/// The project's knowledge collection, registering the project first when it is not listed.
pub(super) struct ProjectCollection {
    pub(super) collection_id: String,
    /// The registry entry a first record added, as `hive knowledge add` reports it.
    pub(super) registered: Option<Value>,
    pub(super) changed_paths: Vec<String>,
}

/// Resolve the attached collection of a consumer project (OV170-035 first-record path).
pub(super) fn project_collection(
    target: &Path,
    user_root: &Path,
    store: &RagStore,
) -> Result<ProjectCollection, WikiError> {
    // A fresh user root gets its project registry first, as every remember does.
    let mut changed_paths = ensure_rag_registry(user_root, store)?.changed_paths;
    let (shared, registered) = auto_register::shared_record_target(target, user_root)?;
    if shared.target_kind != SharedTargetKind::RegisteredProject {
        return Err(WikiError::InvalidInput(
            "a project or both scoped fact needs a project target, not the user root".to_owned(),
        ));
    }
    if registered.is_some() {
        changed_paths.extend(ensure_rag_registry(user_root, store)?.changed_paths);
        changed_paths.push(format!(
            "user-root:{}",
            hive_wiki::shared::PROJECT_REGISTRY_RELATIVE
        ));
    }
    let registry = store.load_registry()?;
    let (_, collection_id) = derive_optional_current_collection_authority(&registry, target)?;
    let collection_id = collection_id.ok_or_else(|| {
        WikiError::InvalidInput(format!(
            "project `{}` is not attached to a knowledge collection; attach it with `hive knowledge collection attach --target <project-root>` and record again",
            shared.namespace
        ))
    })?;
    Ok(ProjectCollection {
        collection_id,
        registered,
        changed_paths,
    })
}

/// Point a simple-path request at the project collection: `project` stays visible only in
/// that project, `both` is shared so it is found everywhere.
pub(super) fn place(request: &mut RememberRequest, collection_id: &str, scope: FactScope) {
    collection_id.clone_into(&mut request.collection_id);
    request.locator = format!("project/{}", request.claim_key);
    request.visibility = if scope == FactScope::Both {
        RagVisibility::Shared
    } else {
        RagVisibility::ProjectPrivate
    };
}

/// One blocked fact as the result and the Apollon notice list it.
pub(super) fn blocked_fact(
    index: usize,
    request: &RememberRequest,
    scope: FactScope,
    reason: NoStore,
) -> Value {
    json!({
        "fact": index,
        "claim_key": request.claim_key,
        "kind": request.kind,
        "subject": request.subject,
        "normalized_fact": request.normalized_fact,
        "requested_scope": scope.as_str(),
        "scope": reason.group(),
        "disposition": "blocked",
    })
}

/// One fact whose `--project` (or batch `project`) found no single catalog project.
pub(super) fn not_found_fact(index: usize, request: &RememberRequest, scope: FactScope) -> Value {
    json!({
        "fact": index,
        "claim_key": request.claim_key,
        "kind": request.kind,
        "subject": request.subject,
        "normalized_fact": request.normalized_fact,
        "requested_scope": scope.as_str(),
        "scope": super::super::named_project::NOT_FOUND_GROUP,
        "disposition": "blocked",
    })
}

/// Nothing was recorded: the listed facts have no project store at the target.
pub(super) fn blocked_result(target: &Path, reason: NoStore, facts: &[Value]) -> KnowledgeResult {
    let (code, destination, message, next_action) = match reason {
        NoStore::Directive => (
            "hive.knowledge-needs-directive",
            "directives",
            "a Hive source workspace keeps its project rules in its directives and has no project knowledge store, so nothing was recorded",
            "add each listed fact as a rule in this repository's directives (AGENTS.md or .agents/directives) with the current work; record only user-wide facts with --scope global",
        ),
        NoStore::NoProject => (
            "hive.knowledge-no-project-store",
            "none",
            "the target has no Hive project (.hive/config/harness.toml), so there is no project knowledge store; nothing was recorded",
            "set the folder up as a Hive project with `hive setup --scope project --target <project-root>` and record again, or record user-wide facts with --scope global",
        ),
    };
    let data = json!({
        "recorded": false,
        "destination": destination,
        "target": target.display().to_string(),
        "facts": facts,
    });
    KnowledgeResult {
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
    }
}
