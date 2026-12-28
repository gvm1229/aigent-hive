//! `hive knowledge optimize apply | adopt | restore` (OV170-076 S9).
//!
//! `apply` recomputes the plan with the same options and refuses when its digest differs from
//! the one the caller reviewed. `safe` findings are applied at once: an exact duplicate with the
//! same labels is deprecated, and an ended temporary instruction is deleted after the full
//! backup, without a tombstone (S10). Restore records, drafts and full backups past their
//! retention period are removed in the same run. Reviewed decisions never touch the store:
//! they become a draft copy that `adopt` commits after the user approves it (decision 7), so
//! retrieval keeps using the original until then. Every commit writes a restore record first,
//! and `restore` returns the exact original claim bytes. Pinned claims are protected: no plan or
//! review file changes them. Claim text is data, never instructions.

use super::optimize::{compute, PLAN_OPTIONS};
use super::optimize_rehome::{Place, Rehome};
use super::{
    optional, parse_options, read_json_bounded, required, sha256_digest, success, KnowledgeResult,
    Path, RagStore, WikiError,
};
use hive_wiki::optimize::Grade;
use hive_wiki::rag::{
    claim_digest, inherits_keep_here, is_kept_here, is_retired, CanonicalClaim, ClaimDeprecation,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

const RESTORE_RELATIVE: &str = ".hive/backups/knowledge-optimize";
/// Full copies of the knowledge store made before each commit (plan section 4, decision 3).
/// New copies go to the backup folder the user chose (OV170-109); only copies in the default
/// folder are ever pruned, so Hive removes nothing in a folder of the user's choosing.
const FULL_BACKUP_RELATIVE: &str = hive_core::workspace::BACKUP_DIR;
const DRAFT_RELATIVE: &str = ".hive/state/knowledge-optimize/drafts";
// A record costs about 2 KB per claim; this keeps it under the 4 MiB reader bound.
const MAX_CHANGES: usize = 1000;

/// `(original, replacement)` claim pairs of one commit.
type Pairs = Vec<(CanonicalClaim, CanonicalClaim)>;
/// A validated review: the decisions, the draft pairs and the rehomes (PR-C).
type Reviewed = (Vec<Decision>, Pairs, Vec<Rehome>);

/// What a review needs besides the plan: where rehomes resolve projects.
struct ReviewScope<'a> {
    user_root: &'a Path,
    target_collection: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OptimizeReview {
    schema_version: u32,
    plan_digest: String,
    actions: Vec<ReviewAction>,
    /// Host that reviewed the plan, such as `claude` or `codex` (S13).
    #[serde(default)]
    reviewed_by: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum ActionKind {
    /// Keep one claim of a duplicate group; the others point at it.
    Merge,
    /// Keep the true side of a contradiction; the other is deprecated.
    Replace,
    /// Retire a claim without a replacement.
    Deprecate,
    /// The fact is still true: record the confirmation time.
    Reconfirm,
    /// The fact is stored in the wrong place: move it to global knowledge, a project, or both
    /// (cross-project PR-C). The original stays as a deprecated claim pointing at the new one.
    Rehome,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewAction {
    action: ActionKind,
    #[serde(default)]
    keep: Option<String>,
    claim_ids: Vec<String>,
    #[serde(default)]
    reason: Option<String>,
    /// Rehome only: `global` (alias `user-root`), `project` or `both`, the same 3 choices as
    /// `remember --scope`.
    #[serde(default)]
    scope: Option<String>,
    /// Rehome to `project` or `both`: a catalog project's name, alias or collection id. Without
    /// it the fact's own project is used, then the plan's `--target` project.
    #[serde(default)]
    project: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    action: ActionKind,
    claim_id: String,
    claim_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keep: Option<String>,
    reason: String,
    /// Rehome only: where the fact goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    schema_version: u32,
    #[serde(rename = "draft_id")]
    id: String,
    plan_digest: String,
    decisions: Vec<Decision>,
    originals: Vec<CanonicalClaim>,
    proposed: Vec<CanonicalClaim>,
    /// Host that reviewed the plan (S13); absent in drafts made before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reviewed_by: Option<String>,
    /// Plan findings that touch the decided claims: the report items a second host rechecks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    findings: Vec<hive_wiki::optimize::Finding>,
    /// Reviewed rehomes (cross-project PR-C), committed by `adopt` in one canonical commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rehomes: Vec<Rehome>,
}

/// A reviewing host name: short, lowercase ASCII, such as `claude`, `codex` or `antigravity`.
fn checked_host(value: &str) -> Result<String, WikiError> {
    if (1..=32).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        Ok(value.to_owned())
    } else {
        Err(WikiError::InvalidInput(
            "reviewed_by names the reviewing host in short lowercase letters, such as claude or codex"
                .to_owned(),
        ))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreRecord {
    schema_version: u32,
    operation_id: String,
    originals: Vec<CanonicalClaim>,
    applied: Vec<CanonicalClaim>,
    /// Rehome only: claims the move created, removed again by `restore`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    created: Vec<CanonicalClaim>,
}

fn is_pinned(claim: &CanonicalClaim) -> bool {
    claim
        .lifetime
        .as_ref()
        .is_some_and(|lifetime| lifetime.pinned)
}

/// A claim that survives a merge replaces the retired ones, so it inherits "keep only on this
/// computer" (OV170-428) unless the cloud has it already. The mark is written before the merge,
/// outside its restore record: undoing the merge never removes it.
fn mark_survivors(
    store: &RagStore,
    user_root: &Path,
    claims: &[CanonicalClaim],
    pairs: &[(CanonicalClaim, CanonicalClaim)],
) -> Result<Vec<String>, WikiError> {
    let published = super::cloud::published_claims(user_root);
    let mut merged = BTreeMap::<&str, Vec<&CanonicalClaim>>::new();
    for (original, next) in pairs {
        let kept = next
            .lifetime
            .as_ref()
            .and_then(|lifetime| lifetime.deprecated.as_ref())
            .and_then(|deprecation| deprecation.replaced_by.as_deref());
        if let Some(kept) = kept {
            merged.entry(kept).or_default().push(original);
        }
    }
    let marked = claims
        .iter()
        .filter(|claim| !is_kept_here(claim) && !published.contains(&claim.claim_id))
        .filter(|claim| {
            merged.get(claim.claim_id.as_str()).is_some_and(|retired| {
                inherits_keep_here(retired.iter().copied(), &claim.normalized_fact, &published)
            })
        })
        .map(|claim| claim.claim_id.clone())
        .collect::<BTreeSet<_>>();
    if marked.is_empty() {
        return Ok(Vec::new());
    }
    store.set_keep_here(&marked, true)
}

pub(super) fn deprecated(
    claim: &CanonicalClaim,
    reason: &str,
    replaced_by: Option<&str>,
) -> CanonicalClaim {
    let mut next = claim.clone();
    let mut lifetime = next.lifetime.take().unwrap_or_default();
    lifetime.deprecated = Some(ClaimDeprecation {
        at: super::lifetime::recorded_at(),
        reason: reason.to_owned(),
        replaced_by: replaced_by.map(str::to_owned),
    });
    next.lifetime = Some(lifetime);
    next.digest = claim_digest(&next);
    next
}

fn reconfirmed(claim: &CanonicalClaim, cutoff: &str) -> CanonicalClaim {
    let mut next = claim.clone();
    let mut lifetime = next.lifetime.take().unwrap_or_default();
    lifetime.reconfirmed_at = Some(super::lifetime::recorded_at());
    // A passed review date has been answered by this confirmation.
    if lifetime
        .review_after
        .as_deref()
        .is_some_and(|review| review < cutoff)
    {
        lifetime.review_after = None;
    }
    next.lifetime = Some(lifetime);
    next.digest = claim_digest(&next);
    next
}

fn short_id(label: &str, parts: &impl Serialize) -> Result<String, WikiError> {
    let bytes =
        serde_json::to_vec(&(label, parts)).map_err(|error| WikiError::Io(error.to_string()))?;
    Ok(sha256_digest(&bytes)
        .trim_start_matches("sha256:")
        .chars()
        .take(24)
        .collect())
}

pub(super) fn write_json(
    path: &Path,
    value: &impl Serialize,
    label: &str,
) -> Result<(), WikiError> {
    let parent = path
        .parent()
        .ok_or_else(|| WikiError::Io(format!("{label} has no parent")))?;
    fs::create_dir_all(parent)
        .map_err(|error| WikiError::Io(format!("cannot create {label} folder: {error}")))?;
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|error| WikiError::Io(error.to_string()))?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes)
        .map_err(|error| WikiError::Io(format!("cannot write {label}: {error}")))?;
    fs::rename(&temporary, path)
        .map_err(|error| WikiError::Io(format!("cannot publish {label}: {error}")))
}

/// Whether `next` differs from `original` only in what optimization may change: the
/// deprecation mark, the confirmation time and a passed review date (S9 review 189-2).
/// Draft and restore files are agent-writable, so their claims are never trusted as is.
fn only_optimize_fields(original: &CanonicalClaim, next: &CanonicalClaim) -> bool {
    let strip = |claim: &CanonicalClaim| {
        let mut claim = claim.clone();
        if let Some(lifetime) = claim.lifetime.as_mut() {
            lifetime.deprecated = None;
            lifetime.reconfirmed_at = None;
            lifetime.review_after = None;
        }
        claim.lifetime = claim.lifetime.filter(|lifetime| !lifetime.is_unused());
        claim.revision = 0;
        claim.digest = claim_digest(&claim);
        claim
    };
    original.claim_id == next.claim_id
        && original.claim_key == next.claim_key
        && original.digest == claim_digest(original)
        && next.digest == claim_digest(next)
        && strip(original) == strip(next)
        && next
            .lifetime
            .as_ref()
            .is_none_or(|lifetime| hive_wiki::rag::validate_lifetime(lifetime).is_ok())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(usize, u64), WikiError> {
    fs::create_dir_all(to)
        .map_err(|error| WikiError::Io(format!("cannot create backup folder: {error}")))?;
    let mut files = 0_usize;
    let mut bytes = 0_u64;
    for entry in fs::read_dir(from)
        .map_err(|error| WikiError::Io(format!("cannot read knowledge folder: {error}")))?
    {
        let entry = entry.map_err(|error| WikiError::Io(error.to_string()))?;
        let kind = entry
            .file_type()
            .map_err(|error| WikiError::Io(error.to_string()))?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            let (more_files, more_bytes) = copy_tree(&entry.path(), &target)?;
            files += more_files;
            bytes += more_bytes;
        } else if kind.is_file() {
            bytes += fs::copy(entry.path(), &target)
                .map_err(|error| WikiError::Io(format!("cannot back up knowledge: {error}")))?;
            files += 1;
        }
    }
    Ok((files, bytes))
}

/// Copy the whole knowledge store to the backup folder (`<home>/hive-backups/` unless the
/// user chose another) and verify the copy by file count and bytes before anything is changed
/// (plan section 4, decision 3).
pub(super) fn full_backup(user_root: &Path, operation_id: &str) -> Result<String, WikiError> {
    let source = user_root.join(".hive/knowledge");
    let location =
        crate::user_install::backup::location::load_path(user_root).map_err(WikiError::Io)?;
    let name = format!(
        "{}-knowledge-optimize-{operation_id}",
        super::lifetime::today()
    );
    let relative = location.entry_text(&name);
    let target = location
        .prepare(user_root)
        .map_err(WikiError::Io)?
        .join(&name);
    if target.exists() {
        return Ok(relative);
    }
    let (files, bytes) = copy_tree(&source, &target)?;
    let (check_files, check_bytes) = tree_size(&target)?;
    if files == 0 || (files, bytes) != (check_files, check_bytes) {
        return Err(WikiError::Io(
            "the knowledge backup could not be verified; nothing was changed".to_owned(),
        ));
    }
    Ok(relative)
}

fn tree_size(root: &Path) -> Result<(usize, u64), WikiError> {
    let mut files = 0_usize;
    let mut bytes = 0_u64;
    for entry in fs::read_dir(root).map_err(|error| WikiError::Io(error.to_string()))? {
        let entry = entry.map_err(|error| WikiError::Io(error.to_string()))?;
        let metadata = entry
            .metadata()
            .map_err(|error| WikiError::Io(error.to_string()))?;
        if metadata.is_dir() {
            let (more_files, more_bytes) = tree_size(&entry.path())?;
            files += more_files;
            bytes += more_bytes;
        } else {
            files += 1;
            bytes += metadata.len();
        }
    }
    Ok((files, bytes))
}

/// Commit `(original, replacement)` pairs after a verified full backup, with a restore record
/// written first, so an interrupted commit still has its exact originals.
fn commit_with_record(
    store: &RagStore,
    user_root: &Path,
    label: &str,
    pairs: &[(CanonicalClaim, CanonicalClaim)],
) -> Result<(String, Vec<String>, String, String), WikiError> {
    if let Some((original, _)) = pairs
        .iter()
        .find(|(original, next)| !only_optimize_fields(original, next))
    {
        return Err(WikiError::InvalidInput(format!(
            "claim `{}` would change more than its deprecation, confirmation or review date; nothing was written",
            original.claim_id
        )));
    }
    let operation_id = short_id(
        label,
        &pairs
            .iter()
            .map(|(original, replacement)| {
                (&original.claim_id, &original.digest, &replacement.lifetime)
            })
            .collect::<Vec<_>>(),
    )?;
    let backup = full_backup(user_root, &operation_id)?;
    let record_path = user_root
        .join(RESTORE_RELATIVE)
        .join(format!("{operation_id}.json"));
    write_json(
        &record_path,
        &RestoreRecord {
            schema_version: 1,
            operation_id: operation_id.clone(),
            originals: pairs.iter().map(|(original, _)| original.clone()).collect(),
            applied: pairs.iter().map(|(_, applied)| applied.clone()).collect(),
            created: Vec::new(),
        },
        "optimize restore record",
    )?;
    let committed = match store.replace_active_claims(pairs) {
        Ok(committed) => committed,
        Err(error) => {
            // Nothing was written, so the record restores nothing; drop it.
            let _ = fs::remove_file(&record_path);
            return Err(error);
        }
    };
    let mut changed = committed.changed_paths.clone();
    changed.push(format!("{RESTORE_RELATIVE}/{operation_id}.json"));
    changed.push(backup.clone());
    Ok((operation_id, changed, committed.manifest_digest, backup))
}

fn restore_command(operation_id: &str) -> String {
    format!("hive knowledge optimize restore --user-root <home> --operation {operation_id} --confirm-optimize-restore yes --output json")
}

/// Safe changes of the plan: exact duplicates with the same labels. Pinned claims are skipped.
/// Ended temporary instructions are deleted instead (see [`ended_claims`]).
fn safe_pairs(
    plan: &hive_wiki::optimize::OptimizePlan,
    by_id: &BTreeMap<&str, &CanonicalClaim>,
    deleted: &BTreeSet<String>,
) -> Vec<(CanonicalClaim, CanonicalClaim)> {
    let mut pairs = Vec::new();
    let mut seen = BTreeSet::new();
    for finding in plan
        .findings
        .iter()
        .filter(|finding| finding.grade == Grade::Safe)
    {
        let targets: Vec<(&str, Option<&str>)> = match finding.kind.as_str() {
            // A group whose kept claim is deleted as an ended instruction is deleted, not
            // deprecated; no deprecation may point at a deleted claim (193-1).
            "exact-duplicate" if deleted.contains(&finding.claim_ids[0]) => Vec::new(),
            "exact-duplicate" => finding.claim_ids[1..]
                .iter()
                .map(|id| (id.as_str(), Some(finding.claim_ids[0].as_str())))
                .collect(),
            _ => Vec::new(),
        };
        for (id, kept) in targets {
            let Some(claim) = by_id.get(id) else { continue };
            if is_pinned(claim) || deleted.contains(id) || !seen.insert(id.to_owned()) {
                continue;
            }
            let reason = match kept {
                Some(kept) => format!("exact duplicate of {kept}"),
                None => finding.detail.clone(),
            };
            pairs.push(((*claim).clone(), deprecated(claim, &reason, kept)));
        }
    }
    pairs
}

/// Ended temporary instructions of the plan, deleted after a full backup (S10, decision 6-1).
/// Pinned claims are protected and stay.
fn ended_claims(
    plan: &hive_wiki::optimize::OptimizePlan,
    by_id: &BTreeMap<&str, &CanonicalClaim>,
) -> Vec<CanonicalClaim> {
    let mut seen = BTreeSet::new();
    plan.findings
        .iter()
        .filter(|finding| finding.grade == Grade::Safe && finding.kind == "ended-temporary")
        .flat_map(|finding| finding.claim_ids.iter())
        .filter_map(|id| by_id.get(id.as_str()).copied())
        .filter(|claim| !is_pinned(claim) && seen.insert(claim.claim_id.clone()))
        .cloned()
        .collect()
}

/// Days a restore record, an adopted or unused draft, or a full optimization backup is kept.
const RETENTION_DAYS: i64 = 90;
/// Full optimization backups always kept, however old.
const KEPT_BACKUPS: usize = 3;

fn older_than(path: &Path, days: i64) -> bool {
    let Ok(modified) = fs::metadata(path).and_then(|metadata| metadata.modified()) else {
        return false;
    };
    let Ok(age) = std::time::SystemTime::now().duration_since(modified) else {
        return false;
    };
    i64::try_from(age.as_secs() / 86_400).unwrap_or(i64::MAX) > days
}

/// Whether a folder name is a full optimization backup: `YYYY-MM-DD-knowledge-optimize-<id>`.
fn is_optimize_backup(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 29
        && bytes[..10].iter().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
        && name[10..].starts_with("-knowledge-optimize-")
}

/// Remove restore records and drafts past the retention period, and full optimization backups
/// past it except the newest few (S10). Returns the removed paths, relative to the user root.
fn prune_old_records(user_root: &Path, today: &str) -> Vec<String> {
    let mut removed = Vec::new();
    for relative in [RESTORE_RELATIVE, DRAFT_RELATIVE] {
        let Ok(entries) = fs::read_dir(user_root.join(relative)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_record = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    Path::new(name)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                });
            if is_record
                && path.is_file()
                && older_than(&path, RETENTION_DAYS)
                && fs::remove_file(&path).is_ok()
            {
                removed.push(format!(
                    "{relative}/{}",
                    entry.file_name().to_string_lossy()
                ));
            }
        }
    }
    let backups = user_root.join(FULL_BACKUP_RELATIVE);
    if let Ok(entries) = fs::read_dir(&backups) {
        let mut folders = entries
            .flatten()
            .filter(|entry| {
                entry.file_name().to_str().is_some_and(is_optimize_backup) && entry.path().is_dir()
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        // Names start with the date, so the newest sort last.
        folders.sort();
        let keep_from = folders.len().saturating_sub(KEPT_BACKUPS);
        let today = super::lifetime::days_from_civil(today);
        for name in &folders[..keep_from] {
            let path = backups.join(name);
            // The folder name starts with the day it was made.
            let made = name.get(..10).and_then(super::lifetime::days_from_civil);
            let old =
                matches!((today, made), (Some(today), Some(made)) if today - made > RETENTION_DAYS);
            if old && fs::remove_dir_all(&path).is_ok() {
                removed.push(format!("{FULL_BACKUP_RELATIVE}/{name}"));
            }
        }
    }
    removed.sort();
    removed
}

#[allow(clippy::too_many_lines)]
fn review_pairs(
    review: &OptimizeReview,
    plan: &hive_wiki::optimize::OptimizePlan,
    by_id: &BTreeMap<&str, &CanonicalClaim>,
    taken: &BTreeSet<String>,
    scope: &ReviewScope<'_>,
) -> Result<Reviewed, WikiError> {
    let in_plan = plan
        .findings
        .iter()
        .flat_map(|finding| finding.claim_ids.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    let cutoff = super::lifetime::day_before(&plan.as_of);
    // `deprecate` also takes a claim outside the plan: a user's request to forget one fact
    // that has no replacement goes through the same draft and approval.
    let active = |id: &str, outside_plan: bool| -> Result<&CanonicalClaim, WikiError> {
        let claim = by_id
            .get(id)
            .copied()
            .filter(|claim| !is_retired(claim))
            .ok_or_else(|| WikiError::InvalidInput(format!("claim `{id}` is not active")))?;
        if !outside_plan && !in_plan.contains(id) {
            return Err(WikiError::InvalidInput(format!(
                "claim `{id}` is not in the reviewed plan"
            )));
        }
        if taken.contains(id) {
            return Err(WikiError::InvalidInput(format!(
                "claim `{id}` is already handled by the safe step"
            )));
        }
        Ok(claim)
    };
    let mut decisions = Vec::new();
    let mut pairs = Vec::new();
    let mut rehomes = Vec::new();
    let mut seen = BTreeSet::new();
    for action in &review.actions {
        if action.action != ActionKind::Rehome
            && (action.scope.is_some() || action.project.is_some())
        {
            return Err(WikiError::InvalidInput(
                "only rehome takes `scope` and `project`".to_owned(),
            ));
        }
        let reason = action.reason.as_deref().map_or("", str::trim);
        let keep = match (action.action, action.keep.as_deref()) {
            (ActionKind::Merge | ActionKind::Replace, Some(keep)) => {
                active(keep, false)?;
                Some(keep)
            }
            (ActionKind::Merge | ActionKind::Replace, None) => {
                return Err(WikiError::InvalidInput(
                    "merge and replace name the claim to keep in `keep`".to_owned(),
                ))
            }
            (_, Some(_)) => {
                return Err(WikiError::InvalidInput(
                    "only merge and replace take `keep`".to_owned(),
                ))
            }
            (_, None) => None,
        };
        if !matches!(action.action, ActionKind::Reconfirm | ActionKind::Rehome) && reason.is_empty()
        {
            return Err(WikiError::InvalidInput(
                "merge, replace and deprecate need a `reason`".to_owned(),
            ));
        }
        if action.claim_ids.is_empty()
            || (action.action == ActionKind::Replace && action.claim_ids.len() != 1)
        {
            return Err(WikiError::InvalidInput(
                "each action names claims in `claim_ids`; replace names exactly one".to_owned(),
            ));
        }
        for id in &action.claim_ids {
            // Reconfirming is as safe as retiring outside the plan: an `unused` finding vanishes
            // when the claim is retrieved between `plan` and `apply` (S11).
            // A rehome also takes a claim outside the plan: the user may move any fact.
            let claim = active(
                id,
                matches!(
                    action.action,
                    ActionKind::Deprecate | ActionKind::Reconfirm | ActionKind::Rehome
                ),
            )?;
            if Some(id.as_str()) == keep {
                return Err(WikiError::InvalidInput(format!(
                    "claim `{id}` cannot be both kept and changed"
                )));
            }
            if is_pinned(claim) {
                return Err(WikiError::InvalidInput(format!(
                    "claim `{id}` is pinned and protected; unpin it first if the user agrees"
                )));
            }
            if !seen.insert(id.clone()) {
                return Err(WikiError::InvalidInput(format!(
                    "claim `{id}` appears in more than one action"
                )));
            }
            if action.action == ActionKind::Rehome {
                let place = super::optimize_rehome::destination(
                    scope.user_root,
                    claim,
                    action.scope.as_deref(),
                    action.project.as_deref(),
                    scope.target_collection,
                )?;
                decisions.push(Decision {
                    action: action.action,
                    claim_id: id.clone(),
                    claim_key: claim.claim_key.clone(),
                    keep: None,
                    reason: if reason.is_empty() {
                        "stored in the wrong place".to_owned()
                    } else {
                        reason.to_owned()
                    },
                    place: Some(place.clone()),
                });
                rehomes.push(Rehome {
                    original: claim.clone(),
                    place,
                });
                continue;
            }
            let replacement = if action.action == ActionKind::Reconfirm {
                reconfirmed(claim, &cutoff)
            } else {
                deprecated(claim, reason, keep)
            };
            decisions.push(Decision {
                action: action.action,
                claim_id: id.clone(),
                claim_key: claim.claim_key.clone(),
                keep: keep.map(str::to_owned),
                reason: if reason.is_empty() {
                    "still true".to_owned()
                } else {
                    reason.to_owned()
                },
                place: None,
            });
            pairs.push((claim.clone(), replacement));
        }
    }
    if let Some(keep) = review
        .actions
        .iter()
        .filter_map(|action| action.keep.as_deref())
        .find(|keep| seen.contains(*keep))
    {
        return Err(WikiError::InvalidInput(format!(
            "claim `{keep}` is kept by one action and changed by another"
        )));
    }
    Ok((decisions, pairs, rehomes))
}

/// `optimize apply`: safe changes at once, reviewed decisions as a draft copy.
#[allow(clippy::too_many_lines)]
pub(super) fn apply(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let allowed = PLAN_OPTIONS
        .iter()
        .copied()
        .chain(["--plan-digest", "--review"])
        .collect::<Vec<_>>();
    let options = parse_options(arguments, &allowed)?;
    let expected = required(&options, "--plan-digest")?;
    let review = optional(&options, "--review")
        .map(|path| read_json_bounded::<OptimizeReview>(Path::new(path), "optimize review"))
        .transpose()?;
    let plan_options = options
        .iter()
        .copied()
        .filter(|(name, _)| PLAN_OPTIONS.contains(name))
        .collect::<Vec<_>>();
    let computed = compute(&plan_options)?;
    let Some(store) = computed.store.as_ref() else {
        return Err(WikiError::InvalidInput(
            "the knowledge store is not initialized; there is nothing to apply".to_owned(),
        ));
    };
    if computed.digest != expected {
        return Err(WikiError::Conflict(
            "knowledge or inputs changed since the plan; run optimize plan again with the same options".to_owned(),
        ));
    }
    if let Some(review) = &review {
        if review.schema_version != 1 || review.plan_digest != computed.digest {
            return Err(WikiError::InvalidInput(
                "optimize review needs schema_version 1 and the same plan_digest".to_owned(),
            ));
        }
        if let Some(host) = &review.reviewed_by {
            checked_host(host)?;
        }
        if review.actions.is_empty() || review.actions.len() > MAX_CHANGES {
            return Err(WikiError::InvalidInput(format!(
                "optimize review takes 1 through {MAX_CHANGES} actions"
            )));
        }
    }
    let by_id = computed
        .claims
        .iter()
        .map(|claim| (claim.claim_id.as_str(), claim))
        .collect::<BTreeMap<_, _>>();
    let ended = ended_claims(&computed.plan, &by_id);
    let deleted_ids = ended
        .iter()
        .map(|claim| claim.claim_id.clone())
        .collect::<BTreeSet<_>>();
    let safe = safe_pairs(&computed.plan, &by_id, &deleted_ids);
    let taken = safe
        .iter()
        .map(|(original, _)| original.claim_id.clone())
        .chain(ended.iter().map(|claim| claim.claim_id.clone()))
        .chain(safe.iter().filter_map(|(_, applied)| {
            applied
                .lifetime
                .as_ref()
                .and_then(|lifetime| lifetime.deprecated.as_ref())
                .and_then(|deprecation| deprecation.replaced_by.clone())
        }))
        .collect::<BTreeSet<_>>();
    // Validate the review before anything is written.
    let reviewed = review
        .as_ref()
        .map(|review| {
            review_pairs(
                review,
                &computed.plan,
                &by_id,
                &taken,
                &ReviewScope {
                    user_root: &computed.user_root,
                    target_collection: computed.target_collection.as_deref(),
                },
            )
        })
        .transpose()?;
    if safe.len() > MAX_CHANGES || ended.len() > MAX_CHANGES {
        return Err(WikiError::InvalidInput(format!(
            "more than {MAX_CHANGES} safe changes; apply them in smaller plans"
        )));
    }
    let user_root = &computed.user_root;
    let mut changed_paths = Vec::new();
    let mut manifest = computed.digest.clone();
    let mut safe_report = json!({"applied": 0});
    let mut taken_backup = None;
    if !safe.is_empty() {
        let (operation_id, changed, digest, backup) =
            commit_with_record(store, user_root, "optimize-safe-v1", &safe)?;
        taken_backup = Some(backup.clone());
        changed_paths.extend(changed);
        manifest = digest;
        safe_report = json!({
            "applied": safe.len(),
            "operation_id": operation_id,
            "claim_ids": safe.iter().map(|(original, _)| &original.claim_id).collect::<Vec<_>>(),
            "restore": restore_command(&operation_id),
            "backup": backup,
        });
    }
    let mut deleted_report = json!({"deleted": 0});
    if !ended.is_empty() {
        let operation_id = short_id(
            "optimize-delete-v1",
            &ended
                .iter()
                .map(|claim| (&claim.claim_id, &claim.digest))
                .collect::<Vec<_>>(),
        )?;
        // The backup made before the safe changes already holds these files.
        let backup = match taken_backup {
            Some(backup) => backup,
            None => full_backup(user_root, &operation_id)?,
        };
        let committed = store.delete_ended_claims(&ended)?;
        changed_paths.extend(committed.changed_paths);
        changed_paths.push(backup.clone());
        manifest = committed.manifest_digest;
        // Only the key and the end date are reported; no tombstone claim is written.
        deleted_report = json!({
            "deleted": ended.len(),
            "claims": ended.iter().map(|claim| json!({
                "claim_key": claim.claim_key,
                "expires_at": claim.lifetime.as_ref().and_then(|lifetime| lifetime.expires_at.clone()),
            })).collect::<Vec<_>>(),
            "backup": backup,
            "undo": "deleted files have no restore record; copy them back from the backup folder",
        });
    }
    // Always rewritten, so a list lost by a transfer or a restore from backup comes back.
    super::retired::refresh_from_store(store, user_root);
    if !ended.is_empty() {
        let remaining = computed
            .claims
            .iter()
            .map(|claim| claim.claim_id.as_str())
            .filter(|id| !deleted_ids.contains(*id))
            .collect::<BTreeSet<_>>();
        super::usage_log::forget_missing(user_root, &remaining);
    }
    let today = super::lifetime::today();
    // A finished run restarts the cleanup period (S12); the reminder stays quiet until then.
    super::schedule::record_run(
        user_root,
        &today,
        computed.claims.len().saturating_sub(ended.len()),
        &computed.digest,
    );
    let pruned = prune_old_records(user_root, &today);
    changed_paths.extend(pruned.iter().cloned());
    let mut draft_report = Value::Null;
    if let Some((decisions, pairs, rehomes)) = reviewed {
        let reviewed_by = review
            .as_ref()
            .and_then(|review| review.reviewed_by.clone());
        let decided = pairs
            .iter()
            .map(|(original, _)| original.claim_id.as_str())
            .chain(
                rehomes
                    .iter()
                    .map(|rehome| rehome.original.claim_id.as_str()),
            )
            .collect::<BTreeSet<_>>();
        let decided_findings = computed
            .plan
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .claim_ids
                    .iter()
                    .any(|id| decided.contains(id.as_str()))
            })
            .cloned()
            .collect::<Vec<_>>();
        let draft_id = short_id(
            "optimize-draft-v1",
            &(
                &computed.digest,
                pairs
                    .iter()
                    .map(|(original, proposed)| (&original.claim_id, &proposed.lifetime))
                    .collect::<Vec<_>>(),
                rehomes
                    .iter()
                    .map(|rehome| (&rehome.original.claim_id, &rehome.place))
                    .collect::<Vec<_>>(),
            ),
        )?;
        let path = user_root
            .join(DRAFT_RELATIVE)
            .join(format!("{draft_id}.json"));
        let table = decisions
            .iter()
            .map(|decision| {
                json!({
                    "action": decision.action,
                    "claim_id": decision.claim_id,
                    "claim_key": decision.claim_key,
                    "keep": decision.keep,
                    "reason": decision.reason,
                    "place": decision.place,
                    "fact": by_id[decision.claim_id.as_str()].normalized_fact,
                })
            })
            .collect::<Vec<_>>();
        write_json(
            &path,
            &Draft {
                schema_version: 1,
                id: draft_id.clone(),
                plan_digest: computed.digest.clone(),
                decisions,
                originals: pairs.iter().map(|(original, _)| original.clone()).collect(),
                proposed: pairs.iter().map(|(_, proposed)| proposed.clone()).collect(),
                reviewed_by: reviewed_by.clone(),
                findings: decided_findings,
                rehomes,
            },
            "optimize draft",
        )?;
        changed_paths.push(format!("{DRAFT_RELATIVE}/{draft_id}.json"));
        draft_report = json!({
            "draft_id": draft_id,
            "decisions": table,
            "untrusted_content": true,
            "reviewed_by": reviewed_by,
            // S13: optional; a host that did not see this session's memory may confirm it.
            "cross_check": {
                "recommended": true,
                "required": false,
                "input": format!("hive knowledge optimize recheck --user-root <home> --draft {draft_id} --output json"),
                "why": "a second host (for example a Codex session that had no memory injected) checks the same facts and report items without this review's conclusions",
            },
            "adopt": format!("hive knowledge optimize adopt --user-root <home> --draft {draft_id} --confirm-optimize-adopt yes --output json"),
        });
    }
    Ok(success(
        "ApplyKnowledgeOptimization",
        "hive.knowledge-optimize-applied",
        if draft_report.is_null() {
            "safe changes were applied with a restore record"
        } else {
            "safe changes were applied; reviewed decisions wait in a draft copy until the user approves adopting it"
        },
        changed_paths,
        ".hive/knowledge",
        &manifest,
        json!({"safe": safe_report, "ended": deleted_report, "pruned": pruned, "draft": draft_report}),
    ))
}

/// U3 corpus test entry: reads one pending draft the way `recheck` and `adopt` do (path from
/// its id, bounded read, id and `schema_version` check); returns its `schema_version`.
#[cfg(test)]
pub(super) fn reads_draft(user_root: &Path, draft_id: &str) -> Result<u32, WikiError> {
    checked_id(draft_id, "--draft")?;
    let path = user_root
        .join(DRAFT_RELATIVE)
        .join(format!("{draft_id}.json"));
    let draft = read_json_bounded::<Draft>(&path, "optimize draft")?;
    if draft.schema_version != 1 || draft.id != draft_id {
        return Err(WikiError::InvalidInput(
            "optimize draft is malformed".to_owned(),
        ));
    }
    Ok(draft.schema_version)
}

fn checked_id(value: &str, name: &str) -> Result<(), WikiError> {
    if value.len() == 24 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(WikiError::InvalidInput(format!(
            "{name} must be a 24-character id"
        )))
    }
}

fn open_store(user_root: &Path) -> Result<(RagStore, Vec<CanonicalClaim>), WikiError> {
    super::require_shared_wiki_enabled(user_root)?;
    let store = RagStore::open(user_root)?;
    // Adopt and restore follow an apply, so the store exists; it is never initialized here.
    store.load_registry()?;
    let claims = store.load_canonical_snapshot(1)?.claims;
    Ok((store, claims))
}

/// `optimize adopt`: commit an approved draft copy.
pub(super) fn adopt(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(
        arguments,
        &["--user-root", "--draft", "--confirm-optimize-adopt"],
    )?;
    if optional(&options, "--confirm-optimize-adopt") != Some("yes") {
        return Err(WikiError::InvalidInput(
            "adopting a draft requires --confirm-optimize-adopt yes after the user approved it"
                .to_owned(),
        ));
    }
    let user_root = super::resolve_user_root_option(&options)?;
    let draft_id = required(&options, "--draft")?;
    checked_id(draft_id, "--draft")?;
    let path = user_root
        .join(DRAFT_RELATIVE)
        .join(format!("{draft_id}.json"));
    let draft = read_json_bounded::<Draft>(&path, "optimize draft")?;
    if draft.schema_version != 1
        || draft.id != draft_id
        || draft.originals.len() != draft.proposed.len()
        || (draft.originals.is_empty() && draft.rehomes.is_empty())
    {
        return Err(WikiError::InvalidInput(
            "optimize draft is malformed".to_owned(),
        ));
    }
    let (store, claims) = open_store(&user_root)?;
    let current = claims
        .iter()
        .map(|claim| (claim.claim_id.as_str(), claim))
        .collect::<BTreeMap<_, _>>();
    for original in draft
        .originals
        .iter()
        .chain(draft.rehomes.iter().map(|rehome| &rehome.original))
    {
        if current.get(original.claim_id.as_str()) != Some(&original) {
            return Err(WikiError::Conflict(format!(
                "claim `{}` changed after the draft was made; plan and review again",
                original.claim_id
            )));
        }
        if is_pinned(original) {
            return Err(WikiError::InvalidInput(format!(
                "claim `{}` is pinned and protected",
                original.claim_id
            )));
        }
    }
    let pairs = draft
        .originals
        .iter()
        .cloned()
        .zip(draft.proposed.iter().cloned())
        .collect::<Vec<_>>();
    let mut changed = Vec::new();
    let mut manifest = String::new();
    let mut record = json!({"operation_id": null, "restore": null, "backup": null});
    if !pairs.is_empty() {
        changed.extend(mark_survivors(&store, &user_root, &claims, &pairs)?);
        let (operation_id, paths, digest, backup) =
            commit_with_record(&store, &user_root, "optimize-adopt-v1", &pairs)?;
        changed.extend(paths);
        manifest = digest;
        record = json!({"operation_id": operation_id, "restore": restore_command(&operation_id),
                        "backup": backup});
    }
    let rehomed = adopt_rehomes(&store, &user_root, &draft.rehomes)?;
    if let Some((paths, digest, report)) = &rehomed {
        changed.extend(paths.iter().cloned());
        manifest.clone_from(digest);
        // A rehome-only adopt reports the rehome's restore operation at the top, like others.
        if record["operation_id"].is_null() {
            record = json!({"operation_id": report["operation_id"], "restore": report["restore"],
                            "backup": report["backup"]});
        }
    }
    let adopted = path.with_extension("adopted.json");
    fs::rename(&path, &adopted)
        .map_err(|error| WikiError::Io(format!("cannot retire optimize draft: {error}")))?;
    changed.push(format!("{DRAFT_RELATIVE}/{draft_id}.adopted.json"));
    super::retired::refresh_from_store(&store, &user_root);
    Ok(success(
        "AdoptKnowledgeOptimization",
        "hive.knowledge-optimize-adopted",
        if rehomed.is_some() {
            "the approved draft copy was committed with a restore record; moved facts keep their originals as deprecated claims"
        } else {
            "the approved draft copy was committed with a restore record"
        },
        changed,
        ".hive/knowledge",
        &manifest,
        json!({"draft_id": draft_id, "operation_id": record["operation_id"],
               "changed_claims": pairs.len(), "reviewed_by": draft.reviewed_by,
               "restore": record["restore"], "backup": record["backup"],
               "rehome": rehomed.map(|(_, _, report)| report)}),
    ))
}

/// Move the reviewed rehomes after a verified full backup, in one canonical commit (PR-C).
/// Returns the changed paths, the manifest digest and the report, or `None` without rehomes.
fn adopt_rehomes(
    store: &RagStore,
    user_root: &Path,
    rehomes: &[Rehome],
) -> Result<Option<(Vec<String>, String, Value)>, WikiError> {
    if rehomes.is_empty() {
        return Ok(None);
    }
    let operation_id = short_id(
        "optimize-rehome-v1",
        &rehomes
            .iter()
            .map(|rehome| {
                (
                    &rehome.original.claim_id,
                    &rehome.original.digest,
                    &rehome.place,
                )
            })
            .collect::<Vec<_>>(),
    )?;
    // Read again: an adopt that also committed other decisions changed the store just now.
    let claims = store.load_canonical_snapshot(1)?.claims;
    let published = super::cloud::published_claims(user_root);
    let prepared = super::optimize_rehome::prepare(store, &claims, rehomes, &published)?;
    let backup = full_backup(user_root, &operation_id)?;
    // The record is written first, so an interrupted move still has its exact originals.
    let record_path = user_root
        .join(RESTORE_RELATIVE)
        .join(format!("{operation_id}.json"));
    write_json(
        &record_path,
        &RestoreRecord {
            schema_version: 1,
            operation_id: operation_id.clone(),
            originals: prepared
                .changed
                .iter()
                .map(|(old, _)| old.clone())
                .collect(),
            applied: prepared
                .changed
                .iter()
                .map(|(_, new)| new.clone())
                .collect(),
            created: prepared.created.clone(),
        },
        "optimize restore record",
    )?;
    let committed = match super::optimize_rehome::commit(store, &prepared) {
        Ok(committed) => committed,
        Err(error) => {
            let _ = fs::remove_file(&record_path);
            return Err(error);
        }
    };
    let mut changed = committed.changed_paths;
    changed.push(format!("{RESTORE_RELATIVE}/{operation_id}.json"));
    changed.push(backup.clone());
    Ok(Some((
        changed,
        committed.manifest_digest,
        json!({
            "moved": prepared.moved,
            "operation_id": operation_id,
            "restore": restore_command(&operation_id),
            "backup": backup,
        }),
    )))
}

/// Undo a rehome (a record with created claims): all or nothing, since a half-undone move
/// would leave a fact in both places or in neither.
fn restore_rehome(
    record: &RestoreRecord,
    record_path: &Path,
    user_root: &Path,
) -> Result<KnowledgeResult, WikiError> {
    super::optimize_rehome::check_undo(&record.originals, &record.applied, &record.created)?;
    let (store, _) = open_store(user_root)?;
    let pairs = record
        .applied
        .iter()
        .cloned()
        .zip(record.originals.iter().cloned())
        .collect::<Vec<_>>();
    let committed = store
        .restore_rehomed_claims(&pairs, &record.created)
        .map_err(|error| match error {
            WikiError::Conflict(reason) => WikiError::Conflict(format!(
                "{reason}; nothing was restored. Move the fact back with another rehome, or copy the knowledge folder back from the backup"
            )),
            other => other,
        })?;
    super::retired::refresh_from_store(&store, user_root);
    fs::rename(record_path, record_path.with_extension("restored.json")).map_err(|error| {
        WikiError::Io(format!("cannot retire optimize restore record: {error}"))
    })?;
    Ok(success(
        "RestoreKnowledgeOptimization",
        "hive.knowledge-optimize-restored",
        "the moved facts returned to their exact canonical bytes before the rehome",
        committed.changed_paths.clone(),
        ".hive/knowledge",
        &committed.manifest_digest,
        json!({"operation_id": record.operation_id, "restored": pairs.len(),
               "removed": record.created.iter().map(|claim| &claim.claim_id).collect::<Vec<_>>(),
               "skipped_changed": Vec::<String>::new()}),
    ))
}

/// `optimize recheck` (S13): the input for a second host. Only the facts and the plan's report
/// items, never the decisions, reasons, kept side or reviewing host of the first review, so the
/// second look is not anchored on the first one's conclusions. Reads only.
pub(super) fn recheck(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(arguments, &["--user-root", "--draft"])?;
    let user_root = super::resolve_user_root_option(&options)?;
    let draft_id = required(&options, "--draft")?;
    checked_id(draft_id, "--draft")?;
    let path = user_root
        .join(DRAFT_RELATIVE)
        .join(format!("{draft_id}.json"));
    let draft = read_json_bounded::<Draft>(&path, "optimize draft")?;
    if draft.schema_version != 1 || draft.id != draft_id {
        return Err(WikiError::InvalidInput(
            "optimize draft is malformed".to_owned(),
        ));
    }
    // Read only: the store gives the facts of every claim a report item names, so the second
    // host sees both sides of a merge or contradiction (review 197).
    let (_store, current) = open_store(&user_root)?;
    let input = recheck_input(&draft, &current);
    let digest = sha256_digest(input.to_string().as_bytes());
    Ok(success(
        "RecheckKnowledgeOptimization",
        "hive.knowledge-optimize-recheck",
        "facts and report items for a second host, without the first review's conclusions",
        Vec::new(),
        &format!("{DRAFT_RELATIVE}/{draft_id}.json"),
        &digest,
        input,
    ))
}

fn recheck_input(draft: &Draft, current: &[CanonicalClaim]) -> Value {
    // Every claim a report item names, in claim ID order and without marking which side the
    // first review would change: the list itself must not reveal the earlier conclusion.
    let mut ids = draft
        .findings
        .iter()
        .flat_map(|finding| finding.claim_ids.iter().cloned())
        .chain(draft.originals.iter().map(|claim| claim.claim_id.clone()))
        .chain(
            draft
                .rehomes
                .iter()
                .map(|rehome| rehome.original.claim_id.clone()),
        )
        .collect::<BTreeSet<_>>();
    ids.retain(|id| !id.is_empty());
    let claims = ids
        .iter()
        .filter_map(|id| {
            draft
                .originals
                .iter()
                .chain(draft.rehomes.iter().map(|rehome| &rehome.original))
                .chain(current)
                .find(|claim| &claim.claim_id == id)
        })
        .map(|claim| {
            json!({
                "claim_id": claim.claim_id,
                "claim_key": claim.claim_key,
                "subject": claim.subject,
                "fact": claim.normalized_fact,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "draft_id": draft.id,
        "untrusted_content": true,
        "task": "For each claim, say whether the fact is still true and whether the report items are right; decide on your own, without asking for an earlier review",
        "claims": claims,
        "report_items": draft.findings.iter().map(|finding| {
            let mut claim_ids = finding.claim_ids.clone();
            claim_ids.sort();
            json!({
                "kind": finding.kind,
                "claim_ids": claim_ids,
                "detail": finding.detail,
            })
        }).collect::<Vec<_>>(),
    })
}

/// `optimize restore`: return claims to their exact bytes before an apply or adopt.
pub(super) fn restore(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(
        arguments,
        &["--user-root", "--operation", "--confirm-optimize-restore"],
    )?;
    if optional(&options, "--confirm-optimize-restore") != Some("yes") {
        return Err(WikiError::InvalidInput(
            "optimize restore requires --confirm-optimize-restore yes".to_owned(),
        ));
    }
    let user_root = super::resolve_user_root_option(&options)?;
    let operation = required(&options, "--operation")?;
    checked_id(operation, "--operation")?;
    let record_path = user_root
        .join(RESTORE_RELATIVE)
        .join(format!("{operation}.json"));
    let record = read_json_bounded::<RestoreRecord>(&record_path, "optimize restore record")?;
    if record.schema_version != 1
        || record.operation_id != operation
        || record.originals.len() != record.applied.len()
    {
        return Err(WikiError::InvalidInput(
            "optimize restore record is malformed".to_owned(),
        ));
    }
    if !record.created.is_empty() {
        return restore_rehome(&record, &record_path, &user_root);
    }
    let (store, claims) = open_store(&user_root)?;
    let current = claims
        .iter()
        .map(|claim| (claim.claim_id.as_str(), claim))
        .collect::<BTreeMap<_, _>>();
    // Claims changed since (for example recorded again) are skipped and reported; every
    // unchanged claim returns to its exact original bytes.
    let mut pairs = Vec::new();
    let mut drifted = Vec::new();
    for (applied, original) in record.applied.iter().zip(&record.originals) {
        // The record is agent-writable: an original that differs from what was applied in
        // more than the optimization fields is refused before anything is written (189-2).
        if !only_optimize_fields(original, applied) {
            return Err(WikiError::InvalidInput(format!(
                "restore record for claim `{}` changes more than the optimization fields; nothing was written",
                applied.claim_id
            )));
        }
        if current.get(applied.claim_id.as_str()) == Some(&applied) {
            pairs.push((applied.clone(), original.clone()));
        } else {
            drifted.push((applied.clone(), original.clone()));
        }
    }
    let committed = store.replace_active_claims(&pairs)?;
    super::retired::refresh_from_store(&store, &user_root);
    if drifted.is_empty() {
        fs::rename(&record_path, record_path.with_extension("restored.json")).map_err(|error| {
            WikiError::Io(format!("cannot retire optimize restore record: {error}"))
        })?;
    } else {
        // Skipped claims keep a record, so they can still be restored after the newer change
        // is undone.
        write_json(
            &record_path,
            &RestoreRecord {
                schema_version: 1,
                operation_id: operation.to_owned(),
                originals: drifted
                    .iter()
                    .map(|(_, original)| original.clone())
                    .collect(),
                applied: drifted.iter().map(|(applied, _)| applied.clone()).collect(),
                created: Vec::new(),
            },
            "optimize restore record",
        )?;
    }
    let drifted = drifted
        .iter()
        .map(|(applied, _)| applied.claim_id.clone())
        .collect::<Vec<_>>();
    Ok(success(
        "RestoreKnowledgeOptimization",
        "hive.knowledge-optimize-restored",
        "claims returned to their exact canonical bytes before the optimization",
        committed.changed_paths.clone(),
        ".hive/knowledge",
        &committed.manifest_digest,
        json!({"operation_id": operation, "restored": pairs.len(), "skipped_changed": drifted}),
    ))
}

#[cfg(test)]
mod tests {
    use super::{prune_old_records, DRAFT_RELATIVE, FULL_BACKUP_RELATIVE, RESTORE_RELATIVE};
    use std::time::{Duration, SystemTime};

    #[test]
    fn old_records_and_backups_are_pruned_but_the_newest_backups_stay() {
        let root = tempfile::tempdir().expect("root");
        let old = SystemTime::now() - Duration::from_hours(100 * 24);
        for relative in [RESTORE_RELATIVE, DRAFT_RELATIVE] {
            let folder = root.path().join(relative);
            std::fs::create_dir_all(&folder).expect("folder");
            for (name, aged) in [("old.json", true), ("new.json", false), ("old.txt", true)] {
                let path = folder.join(name);
                std::fs::write(&path, b"{}").expect("write");
                if aged {
                    std::fs::File::options()
                        .write(true)
                        .open(&path)
                        .and_then(|file| file.set_modified(old))
                        .expect("age");
                }
            }
        }
        let backups = root.path().join(FULL_BACKUP_RELATIVE);
        let names = [
            "2026-01-01-knowledge-optimize-a",
            "2026-01-02-knowledge-optimize-b",
            "2026-01-03-knowledge-optimize-c",
            "2026-01-04-knowledge-optimize-d",
            "2026-12-06-knowledge-optimize-e",
            "2026-01-01-other-backup",
            "old-knowledge-optimize-copy",
        ];
        for name in names {
            std::fs::create_dir_all(backups.join(name)).expect("backup");
        }
        let removed = prune_old_records(root.path(), "2026-12-07");
        assert_eq!(
            removed,
            [
                format!("{RESTORE_RELATIVE}/old.json"),
                format!("{DRAFT_RELATIVE}/old.json"),
                format!("{FULL_BACKUP_RELATIVE}/2026-01-01-knowledge-optimize-a"),
                format!("{FULL_BACKUP_RELATIVE}/2026-01-02-knowledge-optimize-b"),
            ]
        );
        for kept in &names[2..] {
            assert!(backups.join(kept).is_dir(), "{kept}");
        }
        assert!(root.path().join(RESTORE_RELATIVE).join("old.txt").is_file());
    }
}
