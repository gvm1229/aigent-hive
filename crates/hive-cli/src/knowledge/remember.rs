//! Remember command parsing and execution.

use super::{
    advise_subject, ensure_rag_registry, json, map_rag_error, optional, parse_options,
    plan_remember, plan_remember_batch, read_json_bounded, require_shared_wiki_enabled, required,
    resolve_same_key_replacement, sha256_digest, success, AssertionStatus, ClaimKind,
    ClaimProvenance, KnowledgeResult, Path, RagError, RagStore, RagVisibility, RememberRequest,
    RememberSourceKind, WikiError, SHARED_INDEX_RELATIVE, USER_ROOT_COLLECTION_ID,
};

use hive_wiki::rule_gate::{
    coexistence_pair, load_coexistence, parse_rule_conflict_decision, record_coexistence,
    resolve_rule_conflicts, rule_conflicts_counted, rule_identity, similar_claims, RuleConflict,
    RuleConflictDecision, RuleConflictResolution, RULE_COEXISTENCE_RELATIVE,
};

mod global_guard;
mod project_scope;

/// Existing subjects offered with each recorded fact.
const SUBJECT_SUGGESTION_LIMIT: usize = 5;

/// The four ways a user settles a rule conflict, shown with every blocked result (S18).
const RULE_CONFLICT_CHOICES: [(&str, &str); 4] = [
    ("replace", "record the new rule under the stored rule's key and retire the stored rule"),
    ("merge", "record one merged sentence (exception and scope in the same rule) under the stored rule's key"),
    ("keep-both", "not a real conflict: keep both rules and never ask about this pair again"),
    ("cancel", "record nothing"),
];

/// Stored claims whose temporary end date has not passed: ended instructions are never offered
/// as gate candidates, similar facts or pinned rules (decision 6-1).
fn live_claims(claims: &[hive_wiki::rag::CanonicalClaim]) -> Vec<hive_wiki::rag::CanonicalClaim> {
    claims
        .iter()
        .filter(|claim| !super::lifetime::ended(claim))
        .cloned()
        .collect()
}

/// What the save-time gate decided for one fact.
enum Gate {
    /// No candidate, or the user's decision settled them.
    Proceed {
        resolution: Option<RuleConflictResolution>,
        conflicts: Vec<RuleConflict>,
    },
    /// Candidates and no decision: record nothing and ask the user. The count is how many more
    /// candidates the limit left out.
    Blocked(Vec<RuleConflict>, usize),
    /// The user chose to record nothing.
    Cancelled(Vec<RuleConflict>),
}

/// Check one rule record against stored rules and apply the user's decision (OV170-076 S18).
fn rule_gate(
    claims: &[hive_wiki::rag::CanonicalClaim],
    request: &mut RememberRequest,
    coexisting: &std::collections::BTreeSet<(String, String)>,
    decision: Option<&str>,
    simple: bool,
) -> Result<Gate, WikiError> {
    let (conflicts, omitted) = rule_conflicts_counted(claims, request, coexisting);
    if conflicts.is_empty() {
        return Ok(Gate::Proceed {
            resolution: None,
            conflicts,
        });
    }
    let Some(decision) = decision else {
        return Ok(Gate::Blocked(conflicts, omitted));
    };
    let choices = match parse_rule_conflict_decision(decision).map_err(WikiError::InvalidInput)? {
        RuleConflictDecision::Cancel => return Ok(Gate::Cancelled(conflicts)),
        RuleConflictDecision::Choices(choices) => choices,
    };
    let resolution =
        resolve_rule_conflicts(&conflicts, &choices).map_err(WikiError::InvalidInput)?;
    if let Some(key) = &resolution.replace_key {
        // Moving to the stored key would leave a rule already under the requested key alive
        // next to the replacement, so that case is refused with the way out.
        let own_key_active = claims.iter().any(|claim| {
            claim.collection_id == request.collection_id
                && !hive_wiki::rag::is_retired(claim)
                && claim.claim_key == request.claim_key
        });
        if own_key_active && *key != request.claim_key {
            return Err(WikiError::InvalidInput(format!(
                "`{}` already holds an active rule, so replacing `{key}` would leave both alive; record under `{}` with keep-both:{key}, or settle `{key}` in a separate write",
                request.claim_key, request.claim_key
            )));
        }
        // One current-truth key holds one rule, so a replacement takes the stored key and the
        // same-key replacement retires the stored rule (S2).
        request.claim_key.clone_from(key);
        if !simple && request.supersedes.is_empty() {
            request.supersedes = conflicts
                .iter()
                .filter(|conflict| &conflict.claim_key == key)
                .map(|conflict| conflict.claim_id.clone())
                .collect();
        }
    }
    Ok(Gate::Proceed {
        resolution: Some(resolution),
        conflicts,
    })
}

fn choices_json() -> serde_json::Value {
    serde_json::Value::Array(
        RULE_CONFLICT_CHOICES
            .iter()
            .map(|(id, effect)| json!({"id": id, "effect": effect}))
            .collect(),
    )
}

/// Nothing was recorded: the user must choose how to settle the rule conflict.
fn blocked_result(facts: &serde_json::Value, changed_paths: Vec<String>) -> KnowledgeResult {
    let data = json!({"recorded": false, "rule_conflicts": facts, "choices": choices_json()});
    KnowledgeResult {
        schema_version: 1,
        action: "RememberKnowledge",
        status: "blocked",
        exit_code: 3,
        code: "hive.knowledge-rule-conflict",
        message: "a new rule may conflict with stored rules; nothing was recorded".to_owned(),
        changed_paths,
        evidence: vec![super::KnowledgeEvidence {
            kind: "report",
            locator: ".hive/knowledge".to_owned(),
            digest: sha256_digest(data.to_string().as_bytes()),
        }],
        next_action: Some(
            "show each conflicting rule's text to the user and ask one self-contained choice question (replace, merge, keep-both, cancel); then run the same command again with --rule-conflict <choice>[:<claim-key>], or `rule_conflict` per batch fact"
                .to_owned(),
        ),
        data: Some(data),
    }
}

/// Rule pairs the user kept both of, by the exact texts they saw (a later edit asks again).
fn kept_pairs(
    request: &RememberRequest,
    resolution: Option<&RuleConflictResolution>,
    conflicts: &[RuleConflict],
) -> Vec<(String, String)> {
    let Some(resolution) = resolution else {
        return Vec::new();
    };
    let own = rule_identity(&request.claim_key, &request.normalized_fact);
    conflicts
        .iter()
        .filter(|conflict| resolution.keep_both.contains(&conflict.claim_key))
        .map(|conflict| coexistence_pair(&own, &rule_identity(&conflict.claim_key, &conflict.fact)))
        .collect()
}

fn resolution_json(
    resolution: Option<&RuleConflictResolution>,
    conflicts: &[RuleConflict],
) -> serde_json::Value {
    resolution.map_or(serde_json::Value::Null, |resolution| {
        json!({
            "replaced_key": resolution.replace_key,
            "merged": resolution.merged,
            "kept_both": resolution.keep_both,
            "candidates": conflicts,
        })
    })
}

/// Every option of `hive knowledge remember`.
const OPTIONS: &[&str] = &[
    "--user-root",
    "--request",
    "--user-statement",
    "--claim-key",
    "--kind",
    "--subject",
    "--batch",
    "--rule-conflict",
    "--review-after",
    "--expires-at",
    "--alias",
    "--pin",
    "--scope",
    "--target",
    "--project",
    "--keep-global",
];

/// Whether one fact on the command line has every option it needs. Nothing runs.
#[cfg(test)]
pub(super) fn check_arguments(arguments: &[String]) -> Result<(), WikiError> {
    let options = parse_options(arguments, OPTIONS)?;
    project_scope::parse_scope(optional(&options, "--scope"))?
        .ok_or_else(|| WikiError::InvalidInput("remember requires --scope".to_owned()))?;
    single_request(&options).map(drop)
}

#[allow(clippy::too_many_lines)]
pub(super) fn run_remember(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(arguments, OPTIONS)?;
    let user_root = super::resolve_user_root_option(&options)?;
    if let Some(batch) = optional(&options, "--batch") {
        for (option, per_fact) in [
            ("--scope", "scope"),
            ("--project", "project"),
            ("--keep-global", "keep_global"),
        ] {
            if optional(&options, option).is_some() {
                return Err(WikiError::InvalidInput(format!(
                    "--batch takes `{per_fact}` per fact, not {option}"
                )));
            }
        }
        for option in [
            "--request",
            "--user-statement",
            "--claim-key",
            "--kind",
            "--subject",
            "--rule-conflict",
            "--review-after",
            "--expires-at",
            "--alias",
            "--pin",
        ] {
            if optional(&options, option).is_some() {
                return Err(WikiError::InvalidInput(format!(
                    "--batch cannot be combined with {option}"
                )));
            }
        }
        return run_remember_batch(&user_root, Path::new(batch), optional(&options, "--target"));
    }
    let scope = project_scope::parse_scope(optional(&options, "--scope"))?;
    // The simple path replaces a changed fact under the same key (OV170-076 S2);
    // a strict --request keeps naming its supersedes explicitly.
    let simple = optional(&options, "--user-statement").is_some();
    let kind_given = optional(&options, "--kind").is_some();
    let mut request = single_request(&options)?;
    // No scope: record nothing and list the fact with the three choices (cross-project PR-B).
    let Some(scope) = scope else {
        project_scope::check_echo(&request)?;
        return Ok(project_scope::scope_required_result(&[
            project_scope::pending_fact(1, &request),
        ]));
    };
    let project_name = optional(&options, "--project");
    if let Some(name) = project_name {
        if !scope.in_project() {
            return Err(WikiError::InvalidInput(format!(
                "--project {name} needs --scope project or both"
            )));
        }
        if !simple {
            return Err(WikiError::InvalidInput(
                "--project requires --user-statement; a --request names its collection itself"
                    .to_owned(),
            ));
        }
        if optional(&options, "--target").is_some() {
            return Err(WikiError::InvalidInput(
                "use --target <project-root> for the current project or --project <name> for a catalog project, not both".to_owned(),
            ));
        }
    }
    if !simple {
        project_scope::check_request_scope(&request, scope)?;
    }
    let target = if scope.in_project() && simple && project_name.is_none() {
        Some(project_scope::project_target(optional(
            &options, "--target",
        ))?)
    } else {
        None
    };
    // A named project resolves through the catalog before anything is written.
    let named = match project_name {
        Some(name) => match super::named_project::resolve(&user_root, name)? {
            Ok(project) => Some(project),
            Err(blocked) => {
                project_scope::check_echo(&request)?;
                return Ok(super::named_project::blocked_result(
                    super::named_project::Asker::Remember,
                    &blocked,
                    &[project_scope::not_found_fact(1, &request, scope)],
                ));
            }
        },
        None => None,
    };
    if let Some(target) = target {
        if let Some(reason) = project_scope::missing_store(target, &user_root)? {
            // A blocked result echoes the fact, so shape and secret checks run first.
            plan_remember(&[], &request, 1).map_err(map_rag_error)?;
            return Ok(project_scope::blocked_result(
                target,
                reason,
                &[project_scope::blocked_fact(1, &request, scope, reason)],
            ));
        }
    }
    // A global fact that names a registered project is held back (OV170-106).
    let keep_global = global_guard::parse_keep_global(optional(&options, "--keep-global"))?;
    if keep_global && scope != project_scope::FactScope::UserRoot {
        return Err(WikiError::InvalidInput(
            "--keep-global applies only to --scope global".to_owned(),
        ));
    }
    if scope == project_scope::FactScope::UserRoot && !keep_global {
        let named = global_guard::named_projects(
            &request.normalized_fact,
            &global_guard::catalog_projects(&user_root),
        );
        if !named.is_empty() {
            project_scope::check_echo(&request)?;
            return Ok(global_guard::blocked_result(&[global_guard::held_fact(
                1, &request, &named,
            )]));
        }
    }
    let patch = super::lifetime::parse_patch(
        optional(&options, "--review-after"),
        optional(&options, "--expires-at"),
        optional(&options, "--alias"),
        optional(&options, "--pin"),
    )?;
    require_shared_wiki_enabled(&user_root)?;

    // Independent inserts can finish shape and secret validation before initialization.
    // Explicit supersedes need the authenticated current claim set for validation.
    if request.supersedes.is_empty() {
        plan_remember(&[], &request, 1).map_err(map_rag_error)?;
    }
    let store = RagStore::open(&user_root)?;
    // A project fact lands in its project's collection; the first record registers the project.
    let project = target
        .map(|target| project_scope::project_collection(target, &user_root, &store))
        .transpose()?;
    if let Some(project) = &project {
        project_scope::place(&mut request, &project.collection_id, scope);
    }
    if let Some(named) = &named {
        project_scope::place(&mut request, &named.collection_id, scope);
    }
    let mut initialized = ensure_rag_registry(&user_root, &store)?;
    if let Some(project) = &project {
        initialized
            .changed_paths
            .extend(project.changed_paths.iter().cloned());
        initialized.changed_paths.sort();
        initialized.changed_paths.dedup();
    }
    let revision = initialized
        .generation
        .checked_add(1)
        .ok_or_else(|| WikiError::Conflict("RAG generation is exhausted".to_owned()))?;
    let snapshot = store.load_canonical_snapshot(revision)?;
    let coexisting = load_coexistence(&user_root)?;
    let decision = optional(&options, "--rule-conflict");
    let (resolution, conflicts) = match rule_gate(
        &live_claims(&snapshot.claims),
        &mut request,
        &coexisting,
        decision,
        simple,
    )? {
        Gate::Blocked(conflicts, omitted) => {
            return Ok(blocked_result(
                &json!([{"fact": request.normalized_fact, "claim_key": request.claim_key,
                        "candidates": conflicts, "omitted_candidates": omitted}]),
                initialized.changed_paths,
            ));
        }
        Gate::Cancelled(conflicts) => {
            return Ok(success(
                "RememberKnowledge",
                "hive.knowledge-remember-cancelled",
                "the user cancelled recording a conflicting rule; nothing was recorded",
                initialized.changed_paths,
                ".hive/knowledge",
                &sha256_digest(request.normalized_fact.as_bytes()),
                json!({"recorded": false, "rule_conflicts": conflicts}),
            ));
        }
        Gate::Proceed {
            resolution,
            conflicts,
        } => (resolution, conflicts),
    };
    if simple {
        resolve_same_key_replacement(&snapshot.claims, &mut request, kind_given)
            .map_err(map_rag_error)?;
    }
    // Lifetime fields not given are inherited from the stored claim, also across a same-key
    // replacement, so a pin or an end date never disappears silently (S7).
    let lifetime_before = super::lifetime::stored_for(&snapshot.claims, &request)
        .and_then(|claim| claim.lifetime.clone());
    if simple {
        request.lifetime = super::lifetime::merge(lifetime_before.as_ref(), &patch)?;
    }
    let live = live_claims(&snapshot.claims);
    let similar = similar_claims(
        &live,
        &request.collection_id,
        &request.claim_key,
        &request.normalized_fact,
    );
    let time_warning = super::lifetime::check_time_words(&request)?;
    super::lifetime::check_pins(&live, &request)?;
    let plan = plan_remember(&snapshot.claims, &request, revision).map_err(map_rag_error)?;
    let subjects = advise_subject(
        &snapshot.claims,
        &request.collection_id,
        &request.normalized_fact,
        request.subject.as_deref(),
        SUBJECT_SUGGESTION_LIMIT,
    );
    say_known_facts_again(&user_root, [(&request, &plan)])?;
    let (committed, pending) = store.apply_remember_plans_or_defer(std::slice::from_ref(&plan))?;
    super::index_state::note_recorded(pending);
    let graph_update = super::semantic_graph::after_capture(
        &user_root,
        false,
        &request.collection_id,
        visibility_label(request.visibility),
        plan.disposition != hive_wiki::rag::RememberDisposition::Noop,
        &committed.manifest_digest,
    );
    let mut changed_paths = initialized.changed_paths;
    changed_paths.extend(committed.changed_paths.clone());
    let pairs = kept_pairs(&request, resolution.as_ref(), &conflicts);
    if record_coexistence(&user_root, &pairs)? {
        changed_paths.push(RULE_COEXISTENCE_RELATIVE.to_owned());
    }
    Ok(success(
        "RememberKnowledge",
        "hive.knowledge-remembered",
        "agent-reviewed durable knowledge was written to canonical Markdown",
        changed_paths,
        SHARED_INDEX_RELATIVE,
        &committed.manifest_digest,
        json!({"plan": plan, "store": committed, "graph_update": graph_update, "subjects": subjects,
               "similar_claims": similar,
               "time_warning": time_warning,
               "lifetime_before": lifetime_before,
               "lifetime_after": request.lifetime.as_ref().filter(|lifetime| !lifetime.is_unused()),
               "rule_conflict": resolution_json(resolution.as_ref(), &conflicts),
               "registered_project": project.and_then(|project| project.registered),
               "facts": [notice_fact(&request, &plan, named.as_ref().map(|named| named.name.as_str()))]}),
    ))
}

/// A fact that is already stored writes no file, yet in a shared project it now has one more
/// author. This runs first, so a refusal leaves everything as it was.
fn say_known_facts_again<'a>(
    user_root: &Path,
    facts: impl IntoIterator<Item = (&'a RememberRequest, &'a hive_wiki::rag::RememberPlan)>,
) -> Result<(), WikiError> {
    for (request, plan) in facts {
        if plan.disposition == hive_wiki::rag::RememberDisposition::Noop {
            hive_wiki::bundle_store::project_apply::say_again(user_root, request)?;
        }
    }
    Ok(())
}

const fn visibility_label(visibility: RagVisibility) -> &'static str {
    match visibility {
        RagVisibility::Shared => "shared",
        RagVisibility::ProjectPrivate => "project-private",
        RagVisibility::Confidential => "confidential",
    }
}

/// The one fact of a non-batch remember: a strict `--request` file or a `--user-statement`.
fn single_request(options: &[(&str, &str)]) -> Result<RememberRequest, WikiError> {
    match (
        optional(options, "--request"),
        optional(options, "--user-statement"),
    ) {
        (Some(request), None) => {
            for option in [
                "--claim-key",
                "--kind",
                "--subject",
                "--review-after",
                "--expires-at",
                "--alias",
                "--pin",
            ] {
                if optional(options, option).is_some() {
                    return Err(WikiError::InvalidInput(format!(
                        "{option} requires --user-statement, not --request"
                    )));
                }
            }
            read_json_bounded::<RememberRequest>(Path::new(request), "remember request")
        }
        (None, Some(statement)) => user_statement_remember_request(options, statement),
        (Some(_), Some(_)) => Err(WikiError::InvalidInput(
            "remember accepts exactly one of --request or --user-statement".to_owned(),
        )),
        (None, None) => Err(WikiError::InvalidInput(
            "remember requires --request, --user-statement, or --batch".to_owned(),
        )),
    }
}

/// What the sub-function notice lists for one remembered fact (OV170-034).
///
/// `replaced` holds the earlier facts this fact superseded, so the result and the
/// notice can show "old fact → new fact" (OV170-076 S2).
fn notice_fact(
    request: &RememberRequest,
    plan: &hive_wiki::rag::RememberPlan,
    named: Option<&str>,
) -> serde_json::Value {
    let mut fact = json!({
        "kind": request.kind,
        "subject": request.subject,
        "normalized_fact": request.normalized_fact,
        "visibility": request.visibility,
        "disposition": plan.disposition,
        "scope": stored_scope(request),
    });
    // A fact saved into a project named with --project is listed under "another project".
    if let Some(name) = named {
        if fact["scope"] == "project" {
            fact["scope"] = json!("other-project");
        }
        fact["project"] = json!(name);
    }
    if !plan.superseded_claims.is_empty() {
        fact["replaced"] = plan
            .superseded_claims
            .iter()
            .map(|claim| json!({"claim_id": claim.claim_id, "normalized_fact": claim.normalized_fact}))
            .collect();
    }
    if let Some(missing) = &plan.missing_replacement {
        fact["missing_replacement"] = json!(missing);
    }
    fact
}

/// Where a remembered fact was stored, for the Apollon notice's sub-headings: `user-root` (global
/// Hive knowledge), `project` (this project only) or `both` (a project fact shared across
/// collections).
fn stored_scope(request: &RememberRequest) -> &'static str {
    if request.collection_id == hive_wiki::collection::USER_ROOT_COLLECTION_ID {
        "user-root"
    } else if matches!(request.visibility, hive_wiki::rag::RagVisibility::Shared) {
        "both"
    } else {
        "project"
    }
}

/// One user-root fact inside a `--batch` file.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchFact {
    normalized_fact: String,
    claim_key: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    subject: Option<String>,
    /// The user's decision for this fact's rule conflict (S18), as in `--rule-conflict`.
    #[serde(default)]
    rule_conflict: Option<String>,
    /// Lifetime metadata (S7), as in `--review-after`, `--expires-at`, `--alias`, `--pin`.
    #[serde(default)]
    review_after: Option<String>,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    aliases: Option<String>,
    #[serde(default)]
    pinned: Option<String>,
    /// Required: `global` (alias `user-root`), `project` (only that project) or `both` (the
    /// project, shared). A batch with a fact that has none records nothing.
    #[serde(default)]
    scope: Option<String>,
    /// A catalog project (name, alias or collection id) for a `project` or `both` fact, instead
    /// of the batch's `--target`.
    #[serde(default)]
    project: Option<String>,
    /// Keep a global fact that names a registered project global on purpose (OV170-106).
    #[serde(default)]
    keep_global: bool,
}

/// Strict `--batch` file: several safe user-root facts from one turn.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RememberBatch {
    schema_version: u32,
    facts: Vec<BatchFact>,
}

#[allow(clippy::too_many_lines)]
fn run_remember_batch(
    user_root: &Path,
    path: &Path,
    target: Option<&str>,
) -> Result<KnowledgeResult, WikiError> {
    let batch = read_json_bounded::<RememberBatch>(path, "remember batch")?;
    if batch.schema_version != 1 {
        return Err(WikiError::InvalidInput(
            "remember batch schema_version must be 1".to_owned(),
        ));
    }
    let given_scopes = batch
        .facts
        .iter()
        .map(|fact| project_scope::parse_scope(fact.scope.as_deref()))
        .collect::<Result<Vec<_>, WikiError>>()?;
    let requests = batch
        .facts
        .iter()
        .map(|fact| {
            let mut request = user_statement_request(
                &fact.claim_key,
                fact.kind.as_deref(),
                fact.subject.as_deref(),
                &fact.normalized_fact,
            )?;
            let fact_patch = super::lifetime::parse_patch(
                fact.review_after.as_deref(),
                fact.expires_at.as_deref(),
                fact.aliases.as_deref(),
                fact.pinned.as_deref(),
            )?;
            request.lifetime = super::lifetime::merge(None, &fact_patch)?;
            Ok((request, fact_patch))
        })
        .collect::<Result<Vec<_>, WikiError>>()?;
    let (mut requests, patches): (Vec<_>, Vec<_>) = requests.into_iter().unzip();
    // A fact without a scope stops the whole batch: the result lists the facts that wait for
    // one, so the caller asks once and retries with every fact's scope (cross-project PR-B).
    if given_scopes.iter().any(Option::is_none) {
        plan_remember_batch(&[], &requests, 1).map_err(map_rag_error)?;
        let pending = requests
            .iter()
            .zip(&given_scopes)
            .enumerate()
            .filter(|(_, (_, scope))| scope.is_none())
            .map(|(index, (request, _))| project_scope::pending_fact(index + 1, request))
            .collect::<Vec<_>>();
        return Ok(project_scope::scope_required_result(&pending));
    }
    let scopes = given_scopes.into_iter().flatten().collect::<Vec<_>>();
    for (index, (fact, scope)) in batch.facts.iter().zip(&scopes).enumerate() {
        if fact.project.is_some() && !scope.in_project() {
            return Err(WikiError::InvalidInput(format!(
                "batch fact {}: `project` needs scope project or both",
                index + 1
            )));
        }
    }
    // Global facts that name a registered project stop the whole batch (OV170-106).
    let mut catalog = None;
    let mut held = Vec::new();
    for (index, ((fact, scope), request)) in
        batch.facts.iter().zip(&scopes).zip(&requests).enumerate()
    {
        if fact.keep_global && *scope != project_scope::FactScope::UserRoot {
            return Err(WikiError::InvalidInput(format!(
                "batch fact {}: `keep_global` applies only to scope global",
                index + 1
            )));
        }
        if *scope == project_scope::FactScope::UserRoot && !fact.keep_global {
            let projects = catalog.get_or_insert_with(|| global_guard::catalog_projects(user_root));
            let named = global_guard::named_projects(&request.normalized_fact, projects);
            if !named.is_empty() {
                held.push(global_guard::held_fact(index + 1, request, &named));
            }
        }
    }
    if !held.is_empty() {
        plan_remember_batch(&[], &requests, 1).map_err(map_rag_error)?;
        return Ok(global_guard::blocked_result(&held));
    }
    let target = if batch
        .facts
        .iter()
        .zip(&scopes)
        .any(|(fact, scope)| scope.in_project() && fact.project.is_none())
    {
        Some(project_scope::project_target(target)?)
    } else {
        None
    };
    // Named projects resolve through the catalog before anything is written; one name that
    // finds no single project stops the batch and lists the facts that named it.
    let mut named = Vec::with_capacity(batch.facts.len());
    let mut resolved: Vec<(String, crate::project_catalog::NamedProject)> = Vec::new();
    for fact in &batch.facts {
        let Some(name) = fact.project.as_deref() else {
            named.push(None);
            continue;
        };
        if let Some((_, project)) = resolved.iter().find(|(known, _)| known == name) {
            named.push(Some(project.clone()));
            continue;
        }
        match super::named_project::resolve(user_root, name)? {
            Ok(project) => {
                resolved.push((name.to_owned(), project.clone()));
                named.push(Some(project));
            }
            Err(blocked) => {
                plan_remember_batch(&[], &requests, 1).map_err(map_rag_error)?;
                let facts = requests
                    .iter()
                    .zip(&batch.facts)
                    .zip(&scopes)
                    .enumerate()
                    .filter(|(_, ((_, fact), _))| fact.project.as_deref() == Some(name))
                    .map(|(index, ((request, _), scope))| {
                        project_scope::not_found_fact(index + 1, request, *scope)
                    })
                    .collect::<Vec<_>>();
                return Ok(super::named_project::blocked_result(
                    super::named_project::Asker::Remember,
                    &blocked,
                    &facts,
                ));
            }
        }
    }
    // A project fact without a project store stops the whole batch before anything is written,
    // so a mixed batch never half-lands; the result lists the facts that could not be stored.
    if let Some(target) = target {
        if let Some(reason) = project_scope::missing_store(target, user_root)? {
            // A blocked result echoes the facts, so shape and secret checks run first.
            plan_remember_batch(&[], &requests, 1).map_err(map_rag_error)?;
            let facts = requests
                .iter()
                .zip(&scopes)
                .zip(&named)
                .enumerate()
                .filter(|(_, ((_, scope), named))| scope.in_project() && named.is_none())
                .map(|(index, ((request, scope), _))| {
                    project_scope::blocked_fact(index + 1, request, *scope, reason)
                })
                .collect::<Vec<_>>();
            return Ok(project_scope::blocked_result(target, reason, &facts));
        }
    }
    require_shared_wiki_enabled(user_root)?;
    // Shape, duplicate-key and secret validation finish before any initialization.
    plan_remember_batch(&[], &requests, 1).map_err(map_rag_error)?;
    let store = RagStore::open(user_root)?;
    // Project and both facts land in the project's collection in the same publication.
    let project = target
        .map(|target| project_scope::project_collection(target, user_root, &store))
        .transpose()?;
    for ((request, scope), named) in requests.iter_mut().zip(&scopes).zip(&named) {
        if let Some(named) = named {
            project_scope::place(request, &named.collection_id, *scope);
        } else if let Some(project) = project.as_ref().filter(|_| scope.in_project()) {
            project_scope::place(request, &project.collection_id, *scope);
        }
    }
    let mut initialized = ensure_rag_registry(user_root, &store)?;
    if let Some(project) = &project {
        initialized
            .changed_paths
            .extend(project.changed_paths.iter().cloned());
        initialized.changed_paths.sort();
        initialized.changed_paths.dedup();
    }
    let revision = initialized
        .generation
        .checked_add(1)
        .ok_or_else(|| WikiError::Conflict("RAG generation is exhausted".to_owned()))?;
    let snapshot = store.load_canonical_snapshot(revision)?;
    // The save-time gate runs per fact against the stored rules before anything is written.
    let coexisting = load_coexistence(user_root)?;
    let mut blocked = Vec::new();
    let mut cancelled = Vec::new();
    let mut gated = Vec::with_capacity(requests.len());
    // Each fact is checked against the store plus the batch facts before it, so two opposite
    // rules in one batch are caught too.
    let mut seen_rules = snapshot.claims.clone();
    for (index, (request, fact)) in requests.iter_mut().zip(&batch.facts).enumerate() {
        let gate = rule_gate(
            &seen_rules,
            request,
            &coexisting,
            fact.rule_conflict.as_deref(),
            true,
        )?;
        if !matches!(gate, Gate::Cancelled(_)) {
            if let Ok(plan) = plan_remember(&seen_rules, request, revision) {
                if let Some(claim) = plan.new_claim {
                    seen_rules.push(claim);
                }
            }
        }
        match gate {
            Gate::Blocked(conflicts, omitted) => blocked.push(json!({
                "fact_index": index + 1,
                "fact": request.normalized_fact,
                "claim_key": request.claim_key,
                "candidates": conflicts,
                "omitted_candidates": omitted,
            })),
            Gate::Cancelled(_) => cancelled.push(index),
            Gate::Proceed {
                resolution,
                conflicts,
            } => gated.push((index, resolution, conflicts)),
        }
    }
    if !blocked.is_empty() {
        return Ok(blocked_result(
            &serde_json::Value::Array(blocked),
            initialized.changed_paths,
        ));
    }
    if !cancelled.is_empty() {
        let mut index = 0;
        requests.retain(|_| {
            let keep = !cancelled.contains(&index);
            index += 1;
            keep
        });
        if requests.is_empty() {
            return Ok(success(
                "RememberKnowledge",
                "hive.knowledge-remember-cancelled",
                "the user cancelled recording every conflicting rule; nothing was recorded",
                initialized.changed_paths,
                ".hive/knowledge",
                &sha256_digest(b"cancelled"),
                json!({"recorded": false, "cancelled_facts": cancelled.iter().map(|i| i + 1).collect::<Vec<_>>()}),
            ));
        }
    }
    let kept_facts = batch
        .facts
        .iter()
        .enumerate()
        .filter(|(index, _)| !cancelled.contains(index))
        .map(|(_, fact)| fact)
        .collect::<Vec<_>>();
    // A batch never repeats a key, so each fact resolves against the stored snapshot.
    for (index, (request, fact)) in requests.iter_mut().zip(kept_facts).enumerate() {
        resolve_same_key_replacement(&snapshot.claims, request, fact.kind.is_some()).map_err(
            |error| match error {
                RagError::Conflict(message) => map_rag_error(RagError::Conflict(format!(
                    "batch fact {}: {message}",
                    index + 1
                ))),
                other => map_rag_error(other),
            },
        )?;
    }
    // Inherit stored lifetime fields per fact, then check time words and pins (S7).
    for (request, fact_patch) in requests.iter_mut().zip(&patches) {
        let stored = super::lifetime::stored_for(&snapshot.claims, request)
            .and_then(|claim| claim.lifetime.clone());
        request.lifetime = super::lifetime::merge(stored.as_ref(), fact_patch)?;
        super::lifetime::check_time_words(request)?;
    }
    let mut pin_view = live_claims(&snapshot.claims);
    for request in &requests {
        super::lifetime::check_pins(&pin_view, request)?;
        if let Ok(plan) = plan_remember(&pin_view, request, revision) {
            pin_view.extend(plan.new_claim);
        }
    }
    let plans =
        plan_remember_batch(&snapshot.claims, &requests, revision).map_err(map_rag_error)?;
    // Each fact is advised against the store plus the facts before it in this batch.
    let mut seen_claims = snapshot.claims.clone();
    let mut subjects = Vec::with_capacity(requests.len());
    for (request, plan) in requests.iter().zip(&plans) {
        subjects.push(advise_subject(
            &seen_claims,
            &request.collection_id,
            &request.normalized_fact,
            request.subject.as_deref(),
            SUBJECT_SUGGESTION_LIMIT,
        ));
        if let Some(claim) = &plan.new_claim {
            seen_claims.retain(|existing| existing.claim_id != claim.claim_id);
            seen_claims.push(claim.clone());
        }
    }
    say_known_facts_again(user_root, requests.iter().zip(&plans))?;
    let (committed, pending) = store.apply_remember_plans_or_defer(&plans)?;
    super::index_state::note_recorded(pending);
    let changed = plans
        .iter()
        .any(|plan| plan.disposition != hive_wiki::rag::RememberDisposition::Noop);
    // One graph update per place the batch wrote to; a user-root-only batch keeps one object.
    let mut places = Vec::new();
    for request in &requests {
        let place = (
            request.collection_id.as_str(),
            visibility_label(request.visibility),
        );
        if !places.contains(&place) {
            places.push(place);
        }
    }
    if places.is_empty() {
        places.push((USER_ROOT_COLLECTION_ID, "shared"));
    }
    let mut graph_updates = places
        .iter()
        .map(|(collection, visibility)| {
            super::semantic_graph::after_capture(
                user_root,
                false,
                collection,
                visibility,
                changed,
                &committed.manifest_digest,
            )
        })
        .collect::<Vec<_>>();
    let graph_update = if graph_updates.len() == 1 {
        graph_updates.remove(0)
    } else {
        serde_json::Value::Array(graph_updates)
    };
    let mut changed_paths = initialized.changed_paths;
    changed_paths.extend(committed.changed_paths.clone());
    let mut pairs = Vec::new();
    let mut resolutions = Vec::new();
    for ((_, resolution, conflicts), request) in gated.iter().zip(&requests) {
        pairs.extend(kept_pairs(request, resolution.as_ref(), conflicts));
        resolutions.push(resolution_json(resolution.as_ref(), conflicts));
    }
    if record_coexistence(user_root, &pairs)? {
        changed_paths.push(RULE_COEXISTENCE_RELATIVE.to_owned());
    }
    let similar = requests
        .iter()
        .map(|request| {
            similar_claims(
                &snapshot.claims,
                &request.collection_id,
                &request.claim_key,
                &request.normalized_fact,
            )
        })
        .collect::<Vec<_>>();
    let kept_named = named
        .iter()
        .enumerate()
        .filter(|(index, _)| !cancelled.contains(index))
        .map(|(_, named)| named.as_ref().map(|named| named.name.as_str()))
        .collect::<Vec<_>>();
    Ok(success(
        "RememberKnowledge",
        "hive.knowledge-remembered",
        "agent-reviewed durable knowledge was written to canonical Markdown",
        changed_paths,
        SHARED_INDEX_RELATIVE,
        &committed.manifest_digest,
        json!({"plans": plans, "store": committed, "graph_update": graph_update, "subjects": subjects,
               "similar_claims": similar, "rule_conflicts": resolutions,
               "cancelled_facts": cancelled.iter().map(|i| i + 1).collect::<Vec<_>>(),
               "registered_project": project.and_then(|project| project.registered),
               "facts": requests.iter().zip(&plans).zip(&kept_named)
                   .map(|((request, plan), named)| notice_fact(request, plan, *named))
                   .collect::<Vec<_>>()}),
    ))
}

fn user_statement_remember_request(
    options: &[(&str, &str)],
    normalized_fact: &str,
) -> Result<RememberRequest, WikiError> {
    user_statement_request(
        required(options, "--claim-key")?,
        optional(options, "--kind"),
        optional(options, "--subject"),
        normalized_fact,
    )
}

fn user_statement_request(
    claim_key: &str,
    kind: Option<&str>,
    subject: Option<&str>,
    normalized_fact: &str,
) -> Result<RememberRequest, WikiError> {
    let kind = match kind.unwrap_or("preference") {
        "project-profile" => ClaimKind::ProjectProfile,
        "decision" => ClaimKind::Decision,
        "convention" => ClaimKind::Convention,
        "preference" => ClaimKind::Preference,
        "workflow" => ClaimKind::Workflow,
        value => {
            return Err(WikiError::InvalidInput(format!(
                "--kind must be project-profile, decision, convention, preference, or workflow; got {value}"
            )));
        }
    };
    let source = format!("request:{claim_key}");
    Ok(RememberRequest {
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        claim_key: claim_key.to_owned(),
        claim_id: None,
        locator: format!("user-root/{claim_key}"),
        kind,
        status: AssertionStatus::UserStated,
        visibility: RagVisibility::Shared,
        normalized_fact: normalized_fact.to_owned(),
        subject: subject.map(str::to_owned),
        provenance: ClaimProvenance {
            source_kind: RememberSourceKind::UserStatement,
            summary: "Bounded automatic user-statement capture".to_owned(),
            locator: source.clone(),
            digest: sha256_digest(normalized_fact.as_bytes()),
        },
        sources: vec![source],
        supersedes: Vec::new(),
        expected_active_digest: None,
        observed_at: None,
        verified_at: None,
        lifetime: None,
    })
}
