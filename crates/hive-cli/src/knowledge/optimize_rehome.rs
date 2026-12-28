//! Rehome decisions of `hive knowledge optimize` (cross-project PR-C, sub-function Apollon).
//!
//! A fact stored in the wrong place (a global fact about one catalog project, a project-only
//! fact that reads as user-wide, a project fact about another project) is moved with the same
//! 3 choices `remember --scope` offers: global, a project (its own, the `--target` project or a
//! named catalog project), or both. A review only writes a draft; `adopt` moves the facts after
//! the user approves, in one canonical commit after a verified full backup. The new place uses
//! the usual same-key replacement; the original stays as a deprecated claim that points at its
//! new claim (or is superseded by it when only its visibility changes), so nothing is lost.
//! A restore record is saved before the commit, so `optimize restore` undoes the move.

use super::{map_rag_error, Path, RagStore, RagVisibility, RememberRequest, WikiError};
use crate::project_catalog::{find_named, NamedLookupError};
use hive_wiki::collection::USER_ROOT_COLLECTION_ID;
use hive_wiki::rag::{
    claim_digest, plan_remember_published, AssertionStatus, CanonicalClaim, RememberPlan,
};
use hive_wiki::store::StoreCommit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Where a rehomed fact goes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Place {
    /// `global`, `project` or `both`.
    pub(super) scope: String,
    /// Destination collection id.
    pub(super) collection_id: String,
    /// Shown project name, absent for global knowledge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) project: Option<String>,
}

impl Place {
    /// `project` stays visible only in its project; `both` and global are shared.
    fn visibility(&self) -> RagVisibility {
        if self.scope == "project" {
            RagVisibility::ProjectPrivate
        } else {
            RagVisibility::Shared
        }
    }
}

/// One reviewed rehome waiting in a draft: the claim as reviewed and where it goes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rehome {
    pub(super) original: CanonicalClaim,
    pub(super) place: Place,
}

fn invalid(message: String) -> WikiError {
    WikiError::InvalidInput(message)
}

/// A named catalog project, or why a rehome cannot use it.
fn named(user_root: &Path, name: &str) -> Result<(String, String), WikiError> {
    match find_named(user_root, name) {
        Ok(found) => Ok((found.collection_id, found.name)),
        Err(NamedLookupError::Unavailable(reason)) => Err(invalid(format!(
            "a rehome to project `{name}` needs the project catalog, which lives in the Markdown global Wiki ({reason}); choose scope global, or turn the Markdown Wiki on with `hive setup --scope user --section wiki`"
        ))),
        Err(NamedLookupError::Unknown(known)) => Err(invalid(format!(
            "no catalog project is named `{name}`; known projects: {}",
            known.join(", ")
        ))),
        Err(NamedLookupError::Ambiguous(candidates)) => Err(invalid(format!(
            "`{name}` names several catalog projects ({candidates}); ask the user which one and name it by its collection_id"
        ))),
        Err(NamedLookupError::Unreadable(reason)) => Err(WikiError::Verification(format!(
            "the project catalog could not be read: {reason}"
        ))),
    }
}

/// Resolve where a reviewed rehome sends `claim`: `scope` is one of the 3 save choices, and
/// `project` names the project for `project` or `both` (default: the fact's own project, then
/// the plan's `--target` project).
pub(super) fn destination(
    user_root: &Path,
    claim: &CanonicalClaim,
    scope: Option<&str>,
    project: Option<&str>,
    target_collection: Option<&str>,
) -> Result<Place, WikiError> {
    let scope = match scope {
        Some("global" | "user-root") => "global",
        Some("project") => "project",
        Some("both") => "both",
        _ => {
            return Err(invalid(
                "rehome needs `scope`: global (alias user-root), project or both, the same 3 choices as remember --scope".to_owned(),
            ))
        }
    };
    let place = match (scope, project) {
        ("global", Some(_)) => {
            return Err(invalid(
                "a rehome to global knowledge takes no `project`".to_owned(),
            ))
        }
        ("global", None) => Place {
            scope: scope.to_owned(),
            collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
            project: None,
        },
        (_, Some(name)) => {
            let (collection_id, name) = named(user_root, name)?;
            Place {
                scope: scope.to_owned(),
                collection_id,
                project: Some(name),
            }
        }
        (_, None) => {
            let own = Some(claim.collection_id.as_str())
                .filter(|id| *id != USER_ROOT_COLLECTION_ID)
                .or_else(|| target_collection.filter(|id| *id != USER_ROOT_COLLECTION_ID))
                .ok_or_else(|| {
                    invalid("a rehome to project or both names the catalog project in `project` (name, alias or collection id)".to_owned())
                })?;
            let name =
                find_named(user_root, own).map_or_else(|_| own.to_owned(), |found| found.name);
            Place {
                scope: scope.to_owned(),
                collection_id: own.to_owned(),
                project: Some(name),
            }
        }
    };
    if place.collection_id == claim.collection_id && place.visibility() == claim.visibility {
        return Err(invalid(format!(
            "claim `{}` is already stored there ({scope}); nothing to move",
            claim.claim_id
        )));
    }
    if claim.scan_metadata.is_some() {
        return Err(invalid(format!(
            "claim `{}` belongs to a reviewed scan; scan the source again instead of moving it",
            claim.claim_id
        )));
    }
    Ok(place)
}

/// The remember request that stores `original` at `place`, replacing every same-key claim
/// there (the usual same-key replacement).
fn request(
    original: &CanonicalClaim,
    place: &Place,
    working: &[CanonicalClaim],
) -> RememberRequest {
    let supersedes = working
        .iter()
        .filter(|claim| {
            claim.collection_id == place.collection_id
                && claim.status != AssertionStatus::Superseded
                && claim.claim_key == original.claim_key
        })
        .map(|claim| claim.claim_id.clone())
        .collect();
    let lifetime = original.lifetime.clone().map(|mut lifetime| {
        lifetime.deprecated = None;
        lifetime
    });
    RememberRequest {
        collection_id: place.collection_id.clone(),
        claim_key: original.claim_key.clone(),
        claim_id: None,
        locator: format!("rehome/{}", original.claim_key),
        kind: original.kind,
        status: original.status,
        visibility: place.visibility(),
        normalized_fact: original.normalized_fact.clone(),
        subject: original.subject.clone(),
        provenance: original.provenance.clone(),
        sources: original.sources.clone(),
        supersedes,
        expected_active_digest: None,
        observed_at: original.observed_at.clone(),
        verified_at: original.verified_at.clone(),
        lifetime: lifetime.filter(|lifetime| !lifetime.is_unused()),
    }
}

fn put(working: &mut Vec<CanonicalClaim>, claim: &CanonicalClaim) {
    match working
        .iter_mut()
        .find(|known| known.claim_id == claim.claim_id)
    {
        Some(known) => *known = claim.clone(),
        None => working.push(claim.clone()),
    }
}

/// What one rehome writes, worked out before anything is written, so its restore record can
/// be saved first.
pub(super) struct Prepared {
    plans: Vec<RememberPlan>,
    deprecations: Vec<(CanonicalClaim, CanonicalClaim)>,
    /// A report line per moved fact.
    pub(super) moved: Vec<Value>,
    /// `(before, after)` for every existing claim the move rewrites.
    pub(super) changed: Vec<(CanonicalClaim, CanonicalClaim)>,
    /// Claims the move creates.
    pub(super) created: Vec<CanonicalClaim>,
}

/// Write a prepared move in one canonical commit.
pub(super) fn commit(store: &RagStore, prepared: &Prepared) -> Result<StoreCommit, WikiError> {
    store.rehome_claims(&prepared.plans, &prepared.deprecations)
}

/// The id a rehome points at: the new claim of a superseded or deprecated original.
fn pointer(claim: &CanonicalClaim) -> Option<&str> {
    claim.replacement.as_deref().or_else(|| {
        claim
            .lifetime
            .as_ref()
            .and_then(|lifetime| lifetime.deprecated.as_ref())
            .and_then(|deprecation| deprecation.replaced_by.as_deref())
    })
}

/// Whether a restore record holds exactly what one rehome wrote: each rewritten claim differs
/// only in its supersession or deprecation and points at a created claim, and each created
/// claim carries the fact of a claim that points at it. Restore records are agent-writable,
/// so nothing else is trusted (189-2).
pub(super) fn check_undo(
    originals: &[CanonicalClaim],
    applied: &[CanonicalClaim],
    created: &[CanonicalClaim],
) -> Result<(), WikiError> {
    let strip = |claim: &CanonicalClaim| {
        let mut claim = claim.clone();
        claim.status = AssertionStatus::Superseded;
        claim.replacement = None;
        claim.revision = 0;
        if let Some(lifetime) = claim.lifetime.as_mut() {
            lifetime.deprecated = None;
        }
        claim.lifetime = claim.lifetime.filter(|lifetime| !lifetime.is_unused());
        claim.digest = String::new();
        claim
    };
    let sound = |claim: &CanonicalClaim| claim.digest == claim_digest(claim);
    let created_ids = created
        .iter()
        .map(|claim| claim.claim_id.as_str())
        .collect::<BTreeSet<_>>();
    if originals.len() != applied.len() || created_ids.len() != created.len() {
        return Err(invalid("rehome restore record is malformed".to_owned()));
    }
    for (original, next) in originals.iter().zip(applied) {
        if original.claim_id != next.claim_id
            || !sound(original)
            || !sound(next)
            || original.status == AssertionStatus::Superseded
            || original.replacement.is_some()
            || strip(original) != strip(next)
            || !pointer(next).is_some_and(|id| created_ids.contains(id))
            || original
                .lifetime
                .as_ref()
                .is_some_and(|lifetime| hive_wiki::rag::validate_lifetime(lifetime).is_err())
        {
            return Err(invalid(format!(
                "restore record for claim `{}` changes more than a rehome writes; nothing was written",
                original.claim_id
            )));
        }
    }
    for claim in created {
        if !sound(claim)
            || claim.replacement.is_some()
            || claim.status == AssertionStatus::Superseded
            || originals
                .iter()
                .any(|known| known.claim_id == claim.claim_id)
            || !applied.iter().any(|next| {
                pointer(next) == Some(claim.claim_id.as_str())
                    && next.claim_key == claim.claim_key
                    && next.normalized_fact == claim.normalized_fact
            })
        {
            return Err(invalid(format!(
                "restore record would remove claim `{}`, which no rehome created; nothing was written",
                claim.claim_id
            )));
        }
    }
    Ok(())
}

/// Work out every reviewed move. `claims` is the current store; each original must still be
/// exactly the reviewed claim. Nothing is written.
pub(super) fn prepare(
    store: &RagStore,
    claims: &[CanonicalClaim],
    rehomes: &[Rehome],
    published: &BTreeSet<String>,
) -> Result<Prepared, WikiError> {
    let revision = store
        .validate_current()?
        .generation
        .checked_add(1)
        .ok_or_else(|| WikiError::Conflict("RAG generation is exhausted".to_owned()))?;
    let mut working = claims.to_vec();
    let mut plans = Vec::new();
    let mut deprecations = Vec::new();
    let mut moved = Vec::new();
    for rehome in rehomes {
        let original = &rehome.original;
        let plan = plan_remember_published(
            &working,
            &request(original, &rehome.place, &working),
            revision,
            published,
        )
        .map_err(map_rag_error)?;
        let new_claim = plan
            .new_claim
            .clone()
            .ok_or_else(|| invalid("a rehome plan wrote no claim".to_owned()))?;
        for superseded in &plan.superseded_claims {
            put(&mut working, superseded);
        }
        put(&mut working, &new_claim);
        if !plan
            .superseded_claims
            .iter()
            .any(|claim| claim.claim_id == original.claim_id)
        {
            let reason = format!(
                "moved to {}",
                rehome.place.project.as_deref().map_or_else(
                    || "global knowledge".to_owned(),
                    |name| format!("project {name} ({})", rehome.place.scope)
                )
            );
            let retired =
                super::optimize_apply::deprecated(original, &reason, Some(&new_claim.claim_id));
            put(&mut working, &retired);
            deprecations.push((original.clone(), retired));
        }
        moved.push(json!({
            "claim_key": original.claim_key,
            "from": original.collection_id,
            "to": rehome.place,
            "new_claim_id": new_claim.claim_id,
        }));
        plans.push(plan);
    }
    let before = claims
        .iter()
        .map(|claim| (claim.claim_id.as_str(), claim))
        .collect::<BTreeMap<_, _>>();
    let mut changed = Vec::new();
    let mut created = Vec::new();
    for claim in &working {
        match before.get(claim.claim_id.as_str()) {
            Some(old) if *old != claim => changed.push(((*old).clone(), claim.clone())),
            Some(_) => {}
            None => created.push(claim.clone()),
        }
    }
    Ok(Prepared {
        plans,
        deprecations,
        moved,
        changed,
        created,
    })
}
