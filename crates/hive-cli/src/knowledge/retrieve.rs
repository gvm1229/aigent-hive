//! Retrieve command parsing and execution.

use super::{
    derive_retrieval_collection_authority, map_rag_error, optional, parse_bounded_usize,
    parse_options, read_json_bounded, require_shared_wiki_enabled, required,
    resolve_collection_reference, success, vector, verify_and_consume_authorization, BTreeSet,
    CollectionResolution, FromStr, KnowledgeResult, Path, PathBuf, RagStore, RetrievalRequest,
    RetrievalScope, WikiError, SHARED_INDEX_RELATIVE, USER_ROOT_COLLECTION_ID,
};
use crate::project_catalog::NamedProject;
use serde_json::{json, Value};

/// Split the repeatable `--project <name>` options from the other retrieve options.
fn take_projects(arguments: &[String]) -> Result<(Vec<String>, Vec<String>), WikiError> {
    let mut rest = Vec::with_capacity(arguments.len());
    let mut projects = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--project" {
            let name = arguments
                .get(index + 1)
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| WikiError::InvalidInput("missing value for --project".to_owned()))?;
            if !projects.contains(name) {
                projects.push(name.clone());
            }
            index += 2;
        } else {
            rest.push(arguments[index].clone());
            index += 1;
        }
    }
    if projects.len() > MAX_NAMED_PROJECTS {
        return Err(WikiError::InvalidInput(format!(
            "--project accepts at most {MAX_NAMED_PROJECTS} projects"
        )));
    }
    Ok((rest, projects))
}

/// How many projects one retrieve may name, so one lookup stays bounded.
const MAX_NAMED_PROJECTS: usize = 5;

/// Put each named project's hits before the scope's own hits, then keep the merged list inside
/// the request's `top_k` and `byte_budget`: the user asked for those projects by name, so the
/// budget trims the ordinary results first. An explicitly named project includes its
/// project-private knowledge, the same as `--scope collection:<id>`.
fn add_named_projects(
    result: &mut Value,
    projects: &[NamedProject],
    request: &RetrievalRequest,
    retrieve: impl Fn(&RetrievalRequest) -> Result<Value, WikiError>,
) -> Result<(), WikiError> {
    let mut seen = BTreeSet::new();
    let mut merged: Vec<(Option<usize>, Value)> = Vec::new();
    let mut truncated = result["insufficient_budget"] == true;
    for (index, project) in projects.iter().enumerate() {
        let mut named = request.clone();
        named.scope = RetrievalScope::Collection(project.collection_id.clone());
        let found = retrieve(&named)?;
        truncated |= found["insufficient_budget"] == true;
        for hit in found["hits"].as_array().into_iter().flatten() {
            if remember_chunk(&mut seen, hit) {
                merged.push((Some(index), hit.clone()));
            }
        }
    }
    let own = result["hits"].take();
    for hit in own.as_array().into_iter().flatten() {
        if remember_chunk(&mut seen, hit) {
            merged.push((None, hit.clone()));
        }
    }
    let (kept, used, trimmed) = fit_budget(merged, request.top_k, request.byte_budget);
    let summary = projects
        .iter()
        .enumerate()
        .map(|(index, project)| {
            let hits = kept.iter().filter(|(from, _)| *from == Some(index)).count();
            json!({"name": project.name, "collection_id": project.collection_id, "hits": hits})
        })
        .collect::<Vec<_>>();
    result["hits"] = Value::Array(kept.into_iter().map(|(_, hit)| hit).collect());
    result["returned_bytes"] = json!(used);
    result["insufficient_budget"] = json!(truncated || trimmed);
    result["projects"] = Value::Array(summary);
    Ok(())
}

/// Record a hit's chunk ID; false when the same chunk was already taken.
fn remember_chunk(seen: &mut BTreeSet<String>, hit: &Value) -> bool {
    hit["chunk_id"]
        .as_str()
        .is_none_or(|id| seen.insert(id.to_owned()))
}

/// Keep hits in order until `top_k` hits or `byte_budget` text bytes are used, cutting the last
/// hit's text on a UTF-8 boundary the way the index does. Returns the kept hits, the bytes
/// used, and whether anything was left out or cut.
fn fit_budget<T>(
    hits: Vec<(T, Value)>,
    top_k: usize,
    byte_budget: usize,
) -> (Vec<(T, Value)>, usize, bool) {
    let total = hits.len();
    let mut kept = Vec::with_capacity(total.min(top_k));
    let mut used = 0_usize;
    for (tag, mut hit) in hits {
        if kept.len() == top_k || used == byte_budget {
            return (kept, used, true);
        }
        let text = hit["text"].as_str().unwrap_or_default();
        let room = byte_budget - used;
        if text.len() > room {
            let mut end = room;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if end == 0 {
                return (kept, used, true);
            }
            let cut = text[..end].to_owned();
            used += cut.len();
            hit["text"] = json!(cut);
            kept.push((tag, hit));
            return (kept, used, true);
        }
        used += text.len();
        kept.push((tag, hit));
    }
    (kept, used, false)
}

#[allow(clippy::too_many_lines)]
pub(super) fn run_retrieve(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let (arguments, project_names) = take_projects(arguments)?;
    let arguments = arguments.as_slice();
    let options = parse_options(
        arguments,
        &[
            "--user-root",
            "--target",
            "--request",
            "--scope",
            "--query",
            "--top-k",
            "--byte-budget",
            "--expansions",
            "--mode",
            "--authorization-id",
            "--authorization-token",
            "--capabilities",
            "--usage",
            "--include-deprecated",
        ],
    )?;
    let include_deprecated = match optional(&options, "--include-deprecated") {
        None | Some("no") => false,
        Some("yes") => true,
        Some(_) => {
            return Err(WikiError::InvalidInput(
                "--include-deprecated takes yes or no".to_owned(),
            ))
        }
    };
    let mode = optional(&options, "--mode").unwrap_or("fts");
    if !["fts", "semantic"].contains(&mode) {
        return Err(WikiError::InvalidInput(
            "--mode must be fts or semantic".to_owned(),
        ));
    }
    let user_root = super::resolve_user_root_option(&options)?;
    let target = PathBuf::from(required(&options, "--target")?);
    let mut request = parse_retrieval_request(&options, RetrievalScope::Auto)?;
    // Named projects resolve through the catalog first: without a catalog (Wiki off, Notion)
    // or with a name that finds no single project, the result is blocked, never empty.
    let mut projects = Vec::with_capacity(project_names.len());
    for name in &project_names {
        match super::named_project::resolve(&user_root, name)? {
            Ok(project) => projects.push(project),
            Err(blocked) => {
                return Ok(super::named_project::blocked_result(
                    super::named_project::Asker::Retrieve,
                    &blocked,
                    &[],
                ));
            }
        }
    }
    require_shared_wiki_enabled(&user_root)?;
    let store = RagStore::open(&user_root)?;
    let registry = store.load_registry()?;
    // OV170-195: read-only; the Hive source workspace gets user-root and shared knowledge.
    let (canonical_target, current_collection_id) =
        derive_retrieval_collection_authority(&registry, &target)?;
    request
        .current_collection_id
        .clone_from(&current_collection_id);
    let authorization_fields = [
        "--authorization-id",
        "--authorization-token",
        "--capabilities",
        "--usage",
    ];
    let authorization_count = authorization_fields
        .iter()
        .filter(|option| optional(&options, option).is_some())
        .count();
    if authorization_count != 0 && authorization_count != authorization_fields.len() {
        return Err(WikiError::InvalidInput(
            "confidential retrieval requires authorization ID, token, capability snapshot, and usage snapshot together"
                .to_owned(),
        ));
    }
    let mut changed_paths = Vec::new();
    if authorization_count == authorization_fields.len() {
        let current_collection_id = current_collection_id.as_deref().ok_or_else(|| {
            WikiError::InvalidInput(
                "confidential retrieval requires an attached current project collection".to_owned(),
            )
        })?;
        let consumption = verify_and_consume_authorization(
            &user_root,
            &store,
            &registry,
            &request,
            &canonical_target,
            current_collection_id,
            required(&options, "--authorization-id")?,
            required(&options, "--authorization-token")?,
            Path::new(required(&options, "--capabilities")?),
            Path::new(required(&options, "--usage")?),
        )?;
        request.confidential_collection_id = Some(consumption.collection_id);
        changed_paths.push(consumption.changed_path);
    }
    let run = |request: &RetrievalRequest| -> Result<Value, WikiError> {
        if mode == "semantic" {
            vector::retrieve(&user_root, &store, request)
        } else {
            serde_json::to_value(store.checked_retrieve(request)?)
                .map_err(|error| WikiError::Io(error.to_string()))
        }
    };
    let found = super::index_state::search(&store, || {
        let mut result = run(&request)?;
        if !projects.is_empty() {
            add_named_projects(&mut result, &projects, &request, run)?;
        }
        Ok(result)
    })?;
    // Without an index the search finds nothing; the result says so instead of failing.
    let searched = found.is_some();
    let mut result = found.unwrap_or_else(|| {
        json!({"generation": 0, "manifest_digest": super::sha256_digest(b""), "hits": [],
               "returned_bytes": 0, "insufficient_budget": false})
    });
    // OV170-076 S7: ended temporary instructions never return; review-due facts are marked.
    super::lifetime::apply_to_hits(&user_root, &mut result, false);
    // OV170-076 S10: a replaced or same-subject deprecated memory goes with its hit as one line.
    super::retired::annotate_hits(&user_root, &mut result);
    // OV170-076 S11: count the returned claims; the request itself is never stored.
    super::usage_log::record_hits(&user_root, &result, &super::lifetime::today());
    if include_deprecated {
        let mut collections = BTreeSet::from([USER_ROOT_COLLECTION_ID.to_owned()]);
        collections.extend(current_collection_id.clone());
        let claims = store.load_canonical_snapshot(1)?.claims;
        if let Some(object) = result.as_object_mut() {
            object.insert(
                "deprecated".to_owned(),
                super::retired::list_all(&claims, &collections),
            );
        }
    }
    let digest = result["manifest_digest"]
        .as_str()
        .ok_or_else(|| WikiError::Verification("retrieval manifest is absent".to_owned()))?
        .to_owned();
    let historical = result["hits"].as_array().is_some_and(|hits| {
        hits.iter()
            .any(|hit| hit["source_freshness"] == "historical-unverified")
    });
    let stale = result["stale_hits_dropped"].as_u64().unwrap_or(0);
    let mut outcome = success(
        "RetrieveKnowledge",
        if searched {
            "hive.knowledge-retrieved"
        } else {
            "hive.knowledge-index-unavailable"
        },
        if searched {
            "bounded knowledge retrieval completed"
        } else {
            "the knowledge search did not run, so this empty result does not mean that no knowledge exists"
        },
        changed_paths,
        SHARED_INDEX_RELATIVE,
        &digest,
        result,
    );
    if historical {
        outcome.next_action = Some("Historical knowledge is available, but original sources are unavailable locally. Do not treat these items as current source evidence; restore the sources or explicitly rescan and review before current-code use.".to_owned());
    } else if stale > 0 {
        outcome.next_action = Some(format!(
            "{stale} result(s) were left out because their source changed after indexing; run `hive index rebuild --user-root <home>` to search them again."
        ));
    }
    Ok(outcome)
}

pub(super) fn parse_retrieval_request(
    options: &[(&str, &str)],
    default_scope: RetrievalScope,
) -> Result<RetrievalRequest, WikiError> {
    let request_path = optional(options, "--request");
    let inline_present = [
        "--scope",
        "--query",
        "--top-k",
        "--byte-budget",
        "--expansions",
    ]
    .iter()
    .any(|option| optional(options, option).is_some());
    if request_path.is_some() && inline_present {
        return Err(WikiError::InvalidInput(
            "--request cannot be combined with inline retrieval options".to_owned(),
        ));
    }
    let mut request = if let Some(path) = request_path {
        read_json_bounded::<RetrievalRequest>(Path::new(path), "retrieval request")?
    } else {
        RetrievalRequest {
            scope: optional(options, "--scope").map_or(Ok(default_scope), |value| {
                RetrievalScope::from_str(value).map_err(map_rag_error)
            })?,
            current_collection_id: None,
            query: required(options, "--query")?.to_owned(),
            // Host-supplied Korean, English and inflected variants, separated by `,`.
            query_expansions: optional(options, "--expansions").map_or_else(Vec::new, |value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|term| !term.is_empty())
                    .map(str::to_owned)
                    .collect()
            }),
            top_k: parse_bounded_usize(optional(options, "--top-k"), 5, 1, 100, "--top-k")?,
            byte_budget: parse_bounded_usize(
                optional(options, "--byte-budget"),
                16 * 1024,
                1,
                1024 * 1024,
                "--byte-budget",
            )?,
            confidential_collection_id: None,
        }
    };
    if request.current_collection_id.is_some() || request.confidential_collection_id.is_some() {
        return Err(WikiError::InvalidInput(
            "retrieval request files cannot self-assert current or confidential collection authority"
                .to_owned(),
        ));
    }
    request.query = normalize_retrieval_text(&request.query, "query")?;
    let mut seen = BTreeSet::new();
    let mut expansions = Vec::new();
    for expansion in &request.query_expansions {
        let normalized = normalize_retrieval_text(expansion, "query expansion")?;
        if seen.insert(normalized.clone()) {
            expansions.push(normalized);
        }
    }
    if expansions.len() > 8 {
        return Err(WikiError::InvalidInput(
            "query_expansions exceeds 8 normalized entries".to_owned(),
        ));
    }
    if request.top_k == 0 || request.top_k > 100 {
        return Err(WikiError::InvalidInput(
            "top_k must be between 1 and 100".to_owned(),
        ));
    }
    if request.byte_budget == 0 || request.byte_budget > 1024 * 1024 {
        return Err(WikiError::InvalidInput(
            "byte_budget must be between 1 and 1048576".to_owned(),
        ));
    }
    request.query_expansions = expansions;
    Ok(request)
}

pub(super) fn normalize_retrieval_text(value: &str, label: &str) -> Result<String, WikiError> {
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() || normalized.len() > 4096 {
        return Err(WikiError::InvalidInput(format!(
            "{label} must contain 1 through 4096 UTF-8 bytes"
        )));
    }
    Ok(normalized)
}

pub(super) fn resolve_retrieval_collection(
    registry: &hive_wiki::collection::CollectionRegistry,
    scope: &RetrievalScope,
    current_collection_id: &str,
) -> Result<String, WikiError> {
    match scope {
        RetrievalScope::Auto => Ok(current_collection_id.to_owned()),
        RetrievalScope::Project(project_id) => match registry.resolve_project(project_id) {
            CollectionResolution::Resolved(collection_id) => Ok(collection_id),
            CollectionResolution::Unknown => {
                Err(WikiError::InvalidInput("unknown project scope".to_owned()))
            }
            CollectionResolution::Ambiguous(ids) => Err(WikiError::Conflict(format!(
                "ambiguous project scope resolves to {}",
                ids.join(", ")
            ))),
        },
        RetrievalScope::Collection(reference) => {
            resolve_collection_reference(registry, reference, "collection scope")
        }
        RetrievalScope::Global | RetrievalScope::AllVisible => {
            Ok(USER_ROOT_COLLECTION_ID.to_owned())
        }
    }
}
