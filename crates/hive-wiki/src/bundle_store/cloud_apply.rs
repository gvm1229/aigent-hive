//! Local half of optional cloud knowledge sync (OV170-272): read the canonical files, decide
//! with [`crate::cloud_sync`], and write the result in one rollback-capable transaction.
//!
//! No network code lives here. The caller pulls, calls [`sync_cloud_local`], saves the returned
//! state, sends the returned uploads and records each accepted one with
//! [`CloudUpload::accepted`]. Every step can be repeated after a crash.
//!
//! Unlike a bundle, sync carries confidential claims and pages: the user chose to send all that
//! the search index holds. Credentials and machine-bound absolute paths still never leave: a
//! file whose text names a folder of the user is compared and received like any other, but its
//! own content is not sent (`cloud_folders`).

use super::cloud_folders::OwnFolders;
use super::{
    activate_import, canonical_suppression_bytes, checked_portable_claim, checked_portable_page,
    claim_has_absolute_locator, collect_export_claims, collect_export_suppression,
    collect_export_wiki, is_absolute_like, load_registry, merge_claim_lifetime, merge_suppression,
    parse_portable_payload_path, payload_destination, payload_max_bytes, pin_absolute_directory,
    portable_claim_path, rag_error, read_bounded_optional, registry_bytes, reject_dirty,
    validate_local_registry, validate_planned_suppressions, wiki_indexing_enabled,
    ExportExclusions, ImportPlan, IncomingKind, PlannedWrite, PortableCollectionRecord, TargetRoot,
    SUPPRESSION_RELATIVE, WIKI_RELATIVE,
};
use crate::cloud_sync::{
    is_shared_collection, is_shared_path, plan_cloud, CloudConflictKind, CloudDecision, CloudItem,
    CloudPlan, CloudPlanInput, CloudPolicy, CloudState, CloudStep,
};
use crate::collection::{
    CollectionRecord, CollectionRegistry, CollectionState, USER_ROOT_COLLECTION_ID,
};
use crate::portable::{BundleEntryInput, BundleScope, PortableEntryClassification};
use crate::rag::{
    claim_digest, is_kept_here, is_retired, render_claim_markdown, replaced_by, AssertionStatus,
    CanonicalClaim, RagVisibility,
};
use crate::store::{CLAIMS_RELATIVE, COLLECTION_REGISTRY_RELATIVE};
use crate::WikiError;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const RECORD_LEAF: &str = "collection.json";
const PORTABLE_COLLECTIONS: &str = ".hive/portable/collections/";

/// Whether to change canonical files.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudSyncMode {
    /// Report the same result without writing.
    Preview,
    /// Write the local side.
    Apply,
}

/// One comparison request.
pub struct CloudSyncRequest<'a> {
    /// State saved by the previous run.
    pub state: &'a CloudState,
    /// Cloud changes from [`cloud_pull_from`] on.
    pub pulled: &'a [CloudItem],
    /// Answers of the user by portable path.
    pub decisions: &'a BTreeMap<String, CloudDecision>,
    /// Choices for the whole run.
    pub policy: CloudPolicy,
}

/// One change to send. The cloud refuses it when its version is not `base_version`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloudUpload {
    /// Portable path.
    pub path: String,
    /// Owning logical collection.
    pub collection_id: String,
    /// Canonical text; empty for a deletion.
    pub content: String,
    /// `sha256:` digest of `content`.
    pub sha256: String,
    /// Cloud version this change replaces; zero for a new path.
    pub base_version: u64,
    /// Send a deletion marker.
    pub deleted: bool,
}

impl CloudUpload {
    /// Record in `state` that the cloud accepted this change as `version`.
    pub fn accepted(&self, state: &mut CloudState, version: u64) {
        if is_record_path(&self.path) {
            state.collections.insert(self.collection_id.clone());
        } else {
            let digest = (!self.deleted).then_some(self.sha256.as_str());
            state.record_upload(&self.path, version, digest);
        }
    }
}

/// Result of one comparison.
/// A replaced claim that stays current elsewhere, because the other computers could not follow
/// its line of replacements to the end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeldLine {
    /// The claim the cloud still has as current.
    pub claim_id: String,
    /// The marked claims that keep a step of the line here.
    pub held_by: Vec<String>,
    /// A step holds a password or a folder of a computer, or is a retired confidential claim.
    pub cannot_be_sent: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloudSyncOutcome {
    /// State to save. Equal to the input state when [`Self::mass_delete`] stopped the run.
    pub state: CloudState,
    /// Changes to send after the state was saved.
    pub uploads: Vec<CloudUpload>,
    /// Paths written here (planned paths in a preview).
    pub written: Vec<String>,
    /// Paths deleted here (planned paths in a preview). Back them up between preview and apply.
    pub deleted: Vec<String>,
    /// Files that stay here because they look like a credential or name an absolute path.
    pub withheld: Vec<String>,
    /// Cloud paths skipped because this computer has no folder for their project.
    pub without_folder: usize,
    /// Facts and pages of projects, which stay on this computer.
    pub projects_kept_here: usize,
    /// Marks of moved or replaced facts that stay here until the replacement can go up too.
    pub marks_held_back: usize,
    /// The replaced claims among them, each with what keeps its line of replacements here.
    pub held_lines: Vec<HeldLine>,
    /// The run stopped before any change because it would delete unusually much.
    pub mass_delete: bool,
    /// Whether canonical files changed.
    pub canonical_mutation: bool,
}

/// Version to pull from for this state: zero when a skipped folder became visible again.
///
/// # Errors
///
/// Returns an error for an unsafe user root or an invalid collection registry.
pub fn cloud_pull_from(user_root: &Path, state: &CloudState) -> Result<u64, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let registry = load_registry(&root_path, &root)?.registry;
    let roots = visible_roots(&root, &registry)?;
    let from = state.pull_from(&|path| {
        !is_shared_path(path)
            || portable_parts(path).is_none_or(|(collection, leaf)| {
                // Claims need no project folder, so only pages can become visible again.
                leaf == "Claims" || !roots.iter().any(|root| root.collection_id == collection)
            })
    });
    // A claim the cloud is agreed to have, with a change that was not taken, is read again from
    // that agreement on: the change may be its deletion. Versions count up across all paths.
    Ok(state
        .deferred
        .iter()
        .filter(|path| is_shared_path(path) && claim_id(path).is_some())
        .filter_map(|path| state.base.get(path))
        .filter(|agreed| agreed.sha256.is_some())
        .fold(from, |from, agreed| from.min(agreed.version)))
}

/// Present content of the given portable paths, for a backup before they are deleted here.
///
/// # Errors
///
/// Returns an error for an unsafe user root or invalid canonical files.
pub fn cloud_local_files(
    user_root: &Path,
    paths: &[String],
) -> Result<BTreeMap<String, Vec<u8>>, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let registry = load_registry(&root_path, &root)?.registry;
    let mut files = LocalFiles::read(
        &visible_roots(&root, &registry)?,
        &registry,
        super::SameText::NotApplied,
    )?
    .files;
    files.retain(|path, _| paths.contains(path));
    Ok(files)
}

/// Portable paths of the pages below `wiki` (a portable folder) that `ledger` calls forgotten
/// although they are in use here.
pub(super) fn cloud_forgotten_pages(
    user_root: &Path,
    wiki: &str,
    ledger: &str,
) -> Result<Vec<String>, WikiError> {
    let ledger: crate::SuppressionLedger = serde_yaml::from_str(ledger)
        .map_err(|error| WikiError::Verification(format!("invalid suppression ledger: {error}")))?;
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let registry = load_registry(&root_path, &root)?.registry;
    let files = LocalFiles::read(
        &visible_roots(&root, &registry)?,
        &registry,
        super::SameText::NotApplied,
    )?
    .files;
    Ok(files
        .into_iter()
        .filter(|(path, bytes)| {
            path.strip_prefix(wiki).is_some_and(|name| {
                let locator = format!("wiki:{}", name.trim_end_matches(".md"));
                let digest = sha256_digest(bytes);
                ledger
                    .entries
                    .iter()
                    .any(|entry| entry.source_locator == locator || entry.fingerprint == digest)
            })
        })
        .map(|(path, _)| path)
        .collect())
}

/// Portable paths of the claims that stay here: marked, or saying the same as a marked one and
/// not in the cloud by `state`.
///
/// # Errors
///
/// Returns an error for an unsafe user root or invalid canonical files.
pub fn cloud_marked_paths(
    user_root: &Path,
    state: &CloudState,
) -> Result<BTreeSet<String>, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let registry = load_registry(&root_path, &root)?.registry;
    Ok(LocalFiles::read(
        &visible_roots(&root, &registry)?,
        &registry,
        super::SameText::Cloud(&cloud_has(state, &[])),
    )?
    .kept)
}

/// What the cloud has, by the last agreement, the open questions and what was pulled now. No
/// digest lets any bytes of a path through; a digest only those.
fn cloud_has(state: &CloudState, pulled: &[CloudItem]) -> BTreeMap<String, Option<String>> {
    let waiting = state.conflicts.values().map(|conflict| &conflict.cloud);
    let mut has = state
        .base
        .iter()
        .filter(|(_, base)| base.sha256.is_some())
        .map(|(path, _)| path)
        .chain(waiting.filter(|item| !item.deleted).map(|item| &item.path))
        .map(|path| (path.clone(), None))
        .collect::<BTreeMap<_, _>>();
    // A change not taken may be a deletion, so of those only the agreed bytes count.
    for path in &state.deferred {
        if let Some(digest) = state.base.get(path).and_then(|base| base.sha256.clone()) {
            has.insert(path.clone(), Some(digest));
        }
    }
    for item in pulled {
        if !item.deleted {
            has.insert(item.path.clone(), None);
            continue;
        }
        // Taking another computer's deletion sends nothing. Bytes changed here stay held.
        let agreed = state.base.get(&item.path);
        match agreed.and_then(|base| base.sha256.clone()) {
            Some(digest) => has.insert(item.path.clone(), Some(digest)),
            None => has.remove(&item.path),
        };
    }
    has
}

/// The current claims without a mark that the marks keep here, each with the IDs of every marked
/// claim that holds it.
///
/// # Errors
///
/// Returns an error for an unsafe user root or invalid canonical files.
pub fn cloud_held_along(
    user_root: &Path,
    state: &CloudState,
) -> Result<Vec<(String, Vec<String>)>, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let registry = load_registry(&root_path, &root)?.registry;
    // What a sync would hold now, so this never says another thing than the exit does.
    let held = LocalFiles::read(
        &visible_roots(&root, &registry)?,
        &registry,
        super::SameText::Cloud(&cloud_has(state, &[])),
    )?
    .held;
    let claims = crate::store::RagStore::open(user_root)?
        .load_canonical_snapshot(1)?
        .claims;
    let marks = claims
        .iter()
        .filter(|claim| is_kept_here(claim))
        .cloned()
        .collect::<Vec<_>>();
    let all = claims
        .into_iter()
        .map(|claim| (claim.claim_id.clone(), claim))
        .collect::<BTreeMap<_, _>>();
    let holders = super::holders(&marks, &all);
    Ok(held
        .iter()
        .filter(|claim| !is_kept_here(claim) && !is_retired(claim))
        .map(|claim| (claim.claim_id.clone(), holders(claim)))
        .collect())
}

/// Compare this computer with the pulled cloud changes and write the local side.
///
/// # Errors
///
/// Returns an error for tampered cloud content, invalid canonical files, a dirty store or a
/// failed transaction. A failed transaction restores every file and the search index.
#[allow(clippy::too_many_lines)]
pub fn sync_cloud_local(
    user_root: &Path,
    request: &CloudSyncRequest<'_>,
    mode: CloudSyncMode,
) -> Result<CloudSyncOutcome, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let _lock = match mode {
        CloudSyncMode::Preview => None,
        CloudSyncMode::Apply => Some(crate::CapabilityKnowledgeLock::acquire(&root)?),
    };
    reject_dirty(&root)?;
    let loaded = load_registry(&root_path, &root)?;
    let records = RecordMerge::new(&loaded.registry, request)?;
    validate_local_registry(&root_path, &records.registry)?;
    let roots = visible_roots(&root, &loaded.registry)?;
    let had = cloud_has(request.state, request.pulled);
    let local = LocalFiles::read(&roots, &loaded.registry, super::SameText::Cloud(&had))?;
    let files = request
        .pulled
        .iter()
        .filter(|item| !is_record_path(&item.path) && !is_left_alone(&item.path))
        .cloned()
        .collect::<Vec<_>>();
    let refused = refused_items(&files, &records.registry)?;

    let moved = local
        .files
        .keys()
        .chain(&local.kept)
        .filter(|path| !is_shared_path(path))
        .filter_map(|path| claim_id(path))
        .collect::<BTreeSet<_>>();
    // A global fact whose file moved into a project here under its ID: its absence says
    // nothing, unless the cloud brings something about it or a question is open.
    let moved_away = |path: &str| {
        claim_id(path).is_some_and(|id| moved.contains(id))
            && !local.files.contains_key(path)
            && !request.state.conflicts.contains_key(path)
            // This computer reads its own uploads again; only a newer version says something.
            && files.iter().filter(|item| item.path == path).all(|item| {
                request
                    .state
                    .base
                    .get(path)
                    .is_some_and(|agreed| item.version <= agreed.version)
            })
    };
    let unobserved = |path: &str| {
        !is_shared_path(path)
            || local.kept.contains(path)
            || moved_away(path)
            || portable_parts(path).is_none_or(|(collection, leaf)| {
                records.divergent.contains(collection)
                    || local.withheld.contains(path)
                    || local.left_out.contains(path)
                    || refused.contains(path)
                    || !records.knows(collection)
                    || (leaf != "Claims"
                        && !roots.iter().any(|root| root.collection_id == collection))
            })
    };
    let digests = local
        .files
        .iter()
        .filter(|(path, _)| is_shared_path(path))
        .map(|(path, bytes)| (path.clone(), sha256_digest(bytes)))
        .collect::<BTreeMap<_, _>>();
    // An answer for a project page would still send that project's list of forgotten pages.
    let decisions = request
        .decisions
        .iter()
        .filter(|(path, _)| is_shared_path(path))
        .map(|(path, decision)| (path.clone(), *decision))
        .collect::<BTreeMap<_, _>>();
    let request = &CloudSyncRequest {
        decisions: &decisions,
        ..*request
    };
    let mut plan = plan_cloud(&CloudPlanInput {
        local: &digests,
        unobserved: &unobserved,
        state: request.state,
        pulled: &files,
        decisions: request.decisions,
        policy: request.policy,
    });
    let mut outcome = CloudSyncOutcome {
        state: request.state.clone(),
        uploads: Vec::new(),
        written: Vec::new(),
        deleted: Vec::new(),
        withheld: local
            .withheld
            .iter()
            .filter(|path| is_shared_path(path))
            .chain(&refused)
            .cloned()
            .collect(),
        without_folder: 0,
        projects_kept_here: local
            .files
            .keys()
            .chain(&local.kept)
            .filter(|path| {
                !is_shared_path(path)
                    && portable_parts(path).is_some_and(|(_, leaf)| leaf != "suppression.yml")
            })
            .count(),
        marks_held_back: 0,
        held_lines: Vec::new(),
        mass_delete: false,
        canonical_mutation: false,
    };
    if !request.policy.allow_mass_delete && plan.is_mass_delete(digests.len(), request.state) {
        outcome.mass_delete = true;
        return Ok(outcome);
    }

    let mut changes = Changes::resolve(&mut plan, &local, request)?;
    let folders = OwnFolders::new(&root_path, &loaded.registry);
    for path in changes.keep_folders_here(&folders) {
        if !outcome.withheld.contains(&path) {
            outcome.withheld.push(path);
        }
    }
    changes.stop_duplicate_claims(&mut plan, &local);
    changes.hold_marks(&mut plan, &local, request, &refused);
    let targets = Targets::new(&records.registry, roots);
    let writes = changes.writes(&mut plan, &targets, &local)?;
    outcome.state = plan.next_state(request.state);
    outcome.state.last_version = request
        .pulled
        .iter()
        .map(|item| item.version)
        .fold(outcome.state.last_version, u64::max);
    // No question waits for a marked claim; removing the mark compares everything again. A
    // change not taken stays in `deferred`: forgetting a deletion would send the claim back.
    outcome
        .state
        .conflicts
        .retain(|path, _| !local.kept.contains(path));
    outcome.state.collections.clone_from(&records.in_cloud);
    outcome.state.divergent.clone_from(&records.divergent);
    outcome.without_folder = plan
        .steps
        .iter()
        .filter(|(path, step)| {
            **step == CloudStep::Skip
                && is_shared_path(path)
                && plan.cloud.contains_key(*path)
                && portable_parts(path).is_some_and(|(collection, _)| {
                    records.knows(collection) && targets.index(collection).is_none()
                })
        })
        .count();
    outcome.uploads = records.uploads;
    outcome.uploads.extend(changes.uploads());
    (outcome.marks_held_back, outcome.held_lines) = gate_uploads(
        &mut outcome.uploads,
        request.state,
        &plan,
        &local,
        &had,
        &outcome.withheld,
    );
    for (path, change) in &changes.0 {
        match &change.write {
            Some(bytes) if bytes.is_empty() => outcome.deleted.push(path.clone()),
            Some(_) => outcome.written.push(path.clone()),
            None => {}
        }
    }

    let mut writes = writes;
    let new_registry = registry_bytes(&records.registry)?;
    // A new computer has no registry file yet, and the search index needs one.
    let first_files = loaded.bytes.is_none() && !writes.is_empty();
    if (!records.added.is_empty() || first_files)
        && loaded.bytes.as_deref() != Some(new_registry.as_slice())
    {
        writes.insert(
            0,
            PlannedWrite {
                root_index: 0,
                relative: PathBuf::from(COLLECTION_REGISTRY_RELATIVE),
                logical_locator: COLLECTION_REGISTRY_RELATIVE.to_owned(),
                expected_bytes: loaded.bytes,
                bytes: new_registry,
            },
        );
    }
    if mode == CloudSyncMode::Apply && !writes.is_empty() {
        writes.sort_by(|left, right| {
            (left.root_index, &left.relative).cmp(&(right.root_index, &right.relative))
        });
        let rebuild_index = wiki_indexing_enabled(&targets.roots[0].dir)?;
        let mut import = ImportPlan {
            roots: targets.roots,
            entry_count: writes.len(),
            added_count: 0,
            unchanged_count: 0,
            lifetime_updated_paths: Vec::new(),
            conflict_paths: Vec::new(),
            target_state_digest: String::new(),
            detached_collection_ids: Vec::new(),
            writes,
        };
        activate_import(&root_path, &mut import, rebuild_index)?;
        outcome.canonical_mutation = true;
    }
    Ok(outcome)
}

/// Cloud paths that are not even read: project knowledge, and paths a later Hive may add.
/// Anything else that is not shared is still refused as tampered.
fn is_left_alone(path: &str) -> bool {
    path.starts_with(".hive/portable/") && !is_shared_path(path)
}

fn local_files(local: &LocalFiles) -> impl Iterator<Item = (&str, &[u8])> {
    local
        .files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
}

/// The claim of a portable claim path, when its content reads as one.
pub(super) fn claim_of(path: &str, bytes: &[u8]) -> Option<CanonicalClaim> {
    let (collection, "Claims") = portable_parts(path)? else {
        return None;
    };
    let name = path.rsplit('/').next()?;
    checked_portable_claim(collection, name, bytes).ok()
}

/// Claims by ID; a later entry replaces an earlier one.
pub(super) fn claims_by_id<'a>(
    files: impl Iterator<Item = (&'a str, &'a [u8])>,
) -> BTreeMap<String, CanonicalClaim> {
    files
        .filter_map(|(path, bytes)| Some((claim_id(path)?.to_owned(), claim_of(path, bytes)?)))
        .collect()
}

/// Whether the chain of replacements that starts at `first` leads to a fact that `arrived`
/// accepts. A claim that is not here is followed through the claims that supersede it.
fn chain_reaches(
    first: &str,
    claims: &BTreeMap<String, CanonicalClaim>,
    mut arrived: impl FnMut(&str) -> bool,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![first.to_owned()];
    while let Some(id) = next.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if arrived(&id) {
            return true;
        }
        match claims.get(&id) {
            Some(claim) => next.extend(replaced_by(claim).map(str::to_owned)),
            None => next.extend(
                claims
                    .values()
                    .filter(|claim| claim.supersedes.contains(&id))
                    .map(|claim| claim.claim_id.clone()),
            ),
        }
    }
    false
}

/// The IDs on the lines of replacements that start at these claims: the steps between each one
/// and its last answer, and a forgotten end (OV170-428).
fn lines_from<'a>(
    claims: &BTreeMap<String, CanonicalClaim>,
    starts: impl Iterator<Item = &'a str>,
) -> BTreeSet<String> {
    let mut line = BTreeSet::new();
    for start in starts {
        chain_reaches(start, claims, |id| {
            line.insert(id.to_owned());
            false
        });
    }
    line
}

/// A retired confidential claim the cloud never had stays here (open decision, OV170-428).
fn retired_confidential_stays(claim: &CanonicalClaim) -> bool {
    claim.visibility == RagVisibility::Confidential
}

/// The claims as the cloud holds them, which is all a receiving computer can follow.
#[derive(Clone, Default)]
struct CloudView {
    claims: BTreeMap<String, CanonicalClaim>,
    /// There with a content this computer cannot read now: taken as current.
    unread: BTreeSet<String>,
    /// Deleted there.
    gone: BTreeSet<String>,
}

impl CloudView {
    fn now(state: &CloudState, plan: &CloudPlan, local: &LocalFiles) -> Self {
        let mut view = Self::default();
        for (path, base) in &state.base {
            let mine = local
                .files
                .get(path)
                .filter(|bytes| base.sha256.as_deref() == Some(sha256_digest(bytes).as_str()));
            view.set(path, base.sha256.is_none(), mine.map(Vec::as_slice));
        }
        for (path, item) in &plan.cloud {
            view.set(path, item.deleted, Some(item.content.as_bytes()));
        }
        view
    }

    fn set(&mut self, path: &str, deleted: bool, content: Option<&[u8]>) {
        let Some(id) = claim_id(path).filter(|_| is_shared_path(path)) else {
            return;
        };
        self.claims.remove(id);
        self.unread.remove(id);
        self.gone.remove(id);
        if deleted {
            self.gone.insert(id.to_owned());
        } else if let Some(claim) = content.and_then(|bytes| claim_of(path, bytes)) {
            self.claims.insert(id.to_owned(), claim);
        } else {
            self.unread.insert(id.to_owned());
        }
    }

    fn has(&self, id: &str) -> bool {
        self.claims.contains_key(id) || self.unread.contains(id)
    }

    fn current(&self, id: &str) -> bool {
        self.unread.contains(id) || self.claims.get(id).is_some_and(|claim| !is_retired(claim))
    }

    /// Whether a line of replacements is over at `id` for a receiver.
    fn ends_at(&self, id: &str) -> bool {
        self.unread.contains(id)
            || self.gone.contains(id)
            || self
                .claims
                .get(id)
                .is_some_and(|claim| replaced_by(claim).is_none())
    }
}

/// The last gate before anything leaves this computer, whatever an earlier step added: only
/// shared paths, nothing marked, no old claim that nothing in the cloud led to, and no line of
/// replacements another computer could not follow. Returns how many records stay here, and the
/// lines among them.
fn gate_uploads(
    uploads: &mut Vec<CloudUpload>,
    state: &CloudState,
    plan: &CloudPlan,
    local: &LocalFiles,
    had: &BTreeMap<String, Option<String>>,
    withheld: &[String],
) -> (usize, Vec<HeldLine>) {
    uploads.retain(|upload| is_shared_path(&upload.path) && !mark_keeps_here(upload, local));
    // Every claim of this computer, also the ones that cannot leave it: they are steps too.
    let sent = uploads
        .iter()
        .map(|upload| (upload.path.as_str(), upload.content.as_bytes()));
    let mut claims = claims_by_id(local_files(local).chain(sent));
    for claim in local.withheld_claims.iter().chain(&local.held) {
        claims
            .entry(claim.claim_id.clone())
            .or_insert_with(|| claim.clone());
    }
    let cloud = CloudView::now(state, plan, local);
    // What changed or was forgotten before the cloud ever had it stays here, unless it lies on
    // a line from a claim the cloud has: without it the other computers cannot follow that line.
    // Its file is still here, so this is no deletion.
    let line = lines_from(
        &claims,
        had.keys()
            .filter_map(|path| claim_id(path))
            .filter(|id| !cloud.gone.contains(*id)),
    );
    uploads.retain(|upload| {
        had.contains_key(&upload.path)
            || claim_of(&upload.path, upload.content.as_bytes()).is_none_or(|claim| {
                !is_retired(&claim)
                    || (!retired_confidential_stays(&claim) && line.contains(&claim.claim_id))
            })
    });
    hold_back_replaced(uploads, &claims, &cloud, local, withheld)
}

/// Whether "keep only on this computer" keeps this upload here (OV170-428). It never asks which
/// collections are shared: the mark holds for a project claim as it does for a global one.
fn mark_keeps_here(upload: &CloudUpload, local: &LocalFiles) -> bool {
    local.kept.contains(&upload.path)
        || claim_of(&upload.path, upload.content.as_bytes())
            .is_some_and(|claim| is_kept_here(&claim))
}

/// Send no line of replacements a receiver could not follow to its end, and send replacements
/// first, so a run that breaks off leaves a current answer there.
fn hold_back_replaced(
    uploads: &mut Vec<CloudUpload>,
    claims: &BTreeMap<String, CanonicalClaim>,
    cloud: &CloudView,
    local: &LocalFiles,
    withheld: &[String],
) -> (usize, Vec<HeldLine>) {
    // Claims that live here in a collection that is not shared.
    let kept_here = local
        .files
        .keys()
        .chain(&local.kept)
        .filter(|path| !is_shared_path(path))
        .filter_map(|path| claim_id(path))
        .collect::<BTreeSet<_>>();
    // The same fact moved into a project under its ID: deleting it in the cloud would take it
    // away from the other computers.
    uploads.retain(|upload| {
        !upload.deleted || claim_id(&upload.path).is_none_or(|id| !kept_here.contains(id))
    });
    let gone_on = fact_goes_on_held(claims, &local.held);
    let before = uploads.len();
    uploads.retain(|upload| {
        upload.deleted
            || claim_of(&upload.path, upload.content.as_bytes())
                .is_none_or(|claim| !gone_on(&claim))
    });
    let records = before - uploads.len();
    let lines = hold_broken_lines(uploads, claims, cloud, local, withheld);
    let depth = |upload: &CloudUpload| {
        let mut seen = BTreeSet::new();
        let mut id = claim_id(&upload.path);
        while let Some(claim) = id
            .filter(|id| seen.insert((*id).to_owned()))
            .and_then(|id| claims.get(id))
        {
            id = replaced_by(claim);
            if id.is_none() {
                break;
            }
        }
        seen.len().saturating_sub(1)
    };
    uploads.sort_by_cached_key(depth);
    (records + lines.len(), lines)
}

/// A line is broken when a claim that is still current in the cloud was replaced here, and its
/// "replaced" cannot go or a receiver's walk reaches no end. Its uploads stay here: nothing
/// records them, so every later sync offers them again.
fn hold_broken_lines(
    uploads: &mut Vec<CloudUpload>,
    claims: &BTreeMap<String, CanonicalClaim>,
    cloud: &CloudView,
    local: &LocalFiles,
    withheld: &[String],
) -> Vec<HeldLine> {
    let readable = local
        .files
        .keys()
        .filter_map(|path| claim_id(path))
        .collect::<BTreeSet<_>>();
    let open = claims
        .values()
        .filter(|claim| cloud.current(&claim.claim_id))
        .filter_map(|claim| Some((claim.claim_id.as_str(), replaced_by(claim)?)))
        .map(|(id, next)| (id, next, lines_from(claims, std::iter::once(id))))
        // A line whose ends the cloud has already hides nothing.
        .filter(|(start, _, line)| {
            let mut ends = line
                .iter()
                .filter(|id| *id != start)
                .filter(|id| {
                    claims
                        .get(*id)
                        .is_some_and(|end| replaced_by(end).is_none())
                })
                .peekable();
            ends.peek().is_none() || !ends.all(|id| cloud.has(id))
        })
        .collect::<Vec<_>>();
    let mut held = BTreeMap::new();
    // One hold can break another line that joins it, so until nothing changes.
    loop {
        let mut after = cloud.clone();
        for upload in uploads.iter() {
            after.set(
                &upload.path,
                upload.deleted,
                Some(upload.content.as_bytes()),
            );
        }
        let broken = open
            .iter()
            .filter(|(start, next, _)| {
                !held.contains_key(start)
                    && (!readable.contains(start)
                        || !chain_reaches(next, &after.claims, |id| after.ends_at(id)))
            })
            .collect::<Vec<_>>();
        if broken.is_empty() {
            break;
        }
        for (start, _, line) in broken {
            held.insert(*start, line);
            uploads.retain(|upload| {
                upload.deleted
                    || claim_id(&upload.path).is_none_or(|id| {
                        !line.contains(id)
                            // An end the cloud has is its current answer either way.
                            || (cloud.has(id)
                                && claims.get(id).is_some_and(|end| replaced_by(end).is_none()))
                    })
            });
        }
    }
    let marks = local
        .held
        .iter()
        .filter(|claim| is_kept_here(claim))
        .cloned()
        .collect::<Vec<_>>();
    let holders = super::holders(&marks, claims);
    // Read from the files here, and left here by the sync: a credential or a folder.
    let withheld = withheld
        .iter()
        .filter_map(|path| claim_id(path))
        .collect::<BTreeSet<_>>();
    held.into_iter()
        .map(|(start, line)| {
            let held_by = local
                .held
                .iter()
                .filter(|claim| line.contains(&claim.claim_id))
                .flat_map(|claim| {
                    if is_kept_here(claim) {
                        vec![claim.claim_id.clone()]
                    } else {
                        holders(claim)
                    }
                })
                .collect::<BTreeSet<_>>();
            let cannot_be_sent = line.iter().any(|id| {
                withheld.contains(id.as_str())
                    || (!cloud.has(id)
                        && claims.get(id).is_some_and(|claim| {
                            is_retired(claim) && retired_confidential_stays(claim)
                        }))
            });
            HeldLine {
                claim_id: start.to_owned(),
                held_by: held_by.into_iter().collect(),
                cannot_be_sent,
            }
        })
        .collect()
}

/// Whether telling that `claim` is retired without a replacement, which is what a rescan says,
/// would take its fact away: the fact goes on here under a current claim that stays here. That
/// claim says the same, or follows the scanned claim this one was made from.
fn fact_goes_on_held<'a>(
    claims: &'a BTreeMap<String, CanonicalClaim>,
    held: &'a [CanonicalClaim],
) -> impl Fn(&CanonicalClaim) -> bool + 'a {
    let mut all = claims.clone();
    all.extend(
        held.iter()
            .map(|claim| (claim.claim_id.clone(), claim.clone())),
    );
    let staying = held
        .iter()
        .filter(|claim| !is_retired(claim))
        .collect::<Vec<_>>();
    move |claim| {
        claim.status == AssertionStatus::Superseded
            && replaced_by(claim).is_none()
            && staying.iter().any(|carrier| {
                carrier.normalized_fact == claim.normalized_fact
                    // The chain starts at the scanned claim this one was made from. Read by
                    // its ID, so it holds also when that file is gone.
                    || scanned_source(claim).is_some_and(|source| {
                        chain_reaches(source, &all, |id| id == carrier.claim_id)
                    })
            })
    }
}

/// The claim ID in the file a promoted claim was made from.
pub(super) fn scanned_source(claim: &CanonicalClaim) -> Option<&str> {
    claim
        .provenance
        .locator
        .strip_prefix(".hive/knowledge/Claims/")?
        .rsplit_once('/')?
        .1
        .strip_suffix(".md")
}

/// Portable paths of the retired claims of an export that would take their fact away from a
/// receiver (OV170-428): a chain of replacements that passes what stays here and ends in no
/// current claim of this file, or a rescan's retirement whose fact goes on here.
pub(super) fn retirements_to_hold<'a>(
    all: impl Iterator<Item = (&'a str, &'a [u8])>,
    held: &[CanonicalClaim],
    file: impl Iterator<Item = (&'a str, &'a [u8])>,
) -> BTreeSet<String> {
    let mut claims = claims_by_id(all);
    let file = claims_by_id(file);
    let staying = held
        .iter()
        .map(|claim| claim.claim_id.as_str())
        .collect::<BTreeSet<_>>();
    claims.extend(
        held.iter()
            .map(|claim| (claim.claim_id.clone(), claim.clone())),
    );
    let gone_on = fact_goes_on_held(&claims, held);
    file.values()
        .filter(|claim| {
            gone_on(claim)
                || replaced_by(claim).is_some_and(|next| {
                    chain_reaches(next, &claims, |id| staying.contains(id))
                        && !chain_reaches(next, &claims, |id| {
                            file.get(id).is_some_and(|end| !is_retired(end))
                        })
                })
        })
        .map(|claim| portable_claim_path(&claim.collection_id, &format!("{}.md", claim.claim_id)))
        .collect()
}

fn is_record_path(path: &str) -> bool {
    path.strip_prefix(PORTABLE_COLLECTIONS)
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, leaf)| leaf == RECORD_LEAF)
}

/// Collection and kind (`Wiki`, `Claims`, `suppression.yml`) of a synced path.
fn portable_parts(path: &str) -> Option<(&str, &str)> {
    let (collection, rest) = path.strip_prefix(PORTABLE_COLLECTIONS)?.split_once('/')?;
    Some((
        collection,
        rest.split_once('/').map_or(rest, |(leaf, _)| leaf),
    ))
}

fn claim_id(path: &str) -> Option<&str> {
    path.split_once("/Claims/")
        .and_then(|(_, name)| name.strip_suffix(".md"))
}

/// Folders whose pages can be read now; the user root is always the first one.
fn visible_roots(
    user_root: &Dir,
    registry: &CollectionRegistry,
) -> Result<Vec<TargetRoot>, WikiError> {
    let mut roots = vec![TargetRoot {
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        dir: user_root
            .try_clone()
            .map_err(|error| WikiError::Io(format!("cannot clone pinned user root: {error}")))?,
    }];
    for collection in registry.collections.iter().filter(|collection| {
        collection.collection_id != USER_ROOT_COLLECTION_ID
            && collection.state == CollectionState::Attached
    }) {
        let Some(locator) = collection.local_locator.as_deref().map(Path::new) else {
            continue;
        };
        // A deleted or moved folder is skipped, never read as "every page was deleted".
        if crate::shared::usable_registered_root(locator).is_none() {
            continue;
        }
        roots.push(TargetRoot {
            collection_id: collection.collection_id.clone(),
            dir: pin_absolute_directory(
                &crate::shared::canonical_root(locator)?,
                "collection root",
            )?,
        });
    }
    Ok(roots)
}

/// Canonical bytes by portable path, and paths that must stay on this computer.
struct LocalFiles {
    files: BTreeMap<String, Vec<u8>>,
    withheld: BTreeSet<String>,
    /// Claims marked "keep only on this computer", and claims that say the same and have not
    /// left yet: there, but never sent or overwritten.
    kept: BTreeSet<String>,
    /// The claims behind `kept`.
    held: Vec<CanonicalClaim>,
    /// The claims behind the claim paths in `withheld`.
    withheld_claims: Vec<CanonicalClaim>,
    /// Paths whose file here is not readable knowledge. It exists, so its absence from `files`
    /// never means that the user deleted it.
    left_out: BTreeSet<String>,
}

impl LocalFiles {
    fn read(
        roots: &[TargetRoot],
        registry: &CollectionRegistry,
        same_text: super::SameText<'_>,
    ) -> Result<Self, WikiError> {
        let mut entries = Vec::new();
        let mut exclusions = ExportExclusions::default();
        let scope = BundleScope::AllPortable;
        for collection in &registry.collections {
            collect_export_claims(
                &roots[0].dir,
                collection,
                &scope,
                &mut entries,
                &mut exclusions,
            )?;
            if let Some(source) = roots
                .iter()
                .find(|root| root.collection_id == collection.collection_id)
            {
                collect_export_wiki(
                    &source.dir,
                    collection,
                    &scope,
                    &mut entries,
                    &mut exclusions,
                )?;
                collect_export_suppression(&source.dir, collection, &mut entries, &mut exclusions)?;
            }
        }
        let marked = exclusions.held.clone();
        let mut claims = claims_by_id(
            entries
                .iter()
                .map(|entry| (entry.relative_path.as_str(), entry.bytes.as_slice())),
        );
        claims.extend(
            marked
                .iter()
                .map(|claim| (claim.claim_id.clone(), claim.clone())),
        );
        super::hold_same_text(&mut entries, &mut exclusions, &marked, &claims, same_text);
        let mut local = Self {
            files: BTreeMap::new(),
            withheld: BTreeSet::new(),
            left_out: exclusions.left_out,
            kept: exclusions.kept_here,
            held: exclusions.held,
            withheld_claims: Vec::new(),
        };
        for BundleEntryInput {
            relative_path,
            bytes,
            classification,
        } in entries
        {
            match classification {
                PortableEntryClassification::Credential
                | PortableEntryClassification::AbsolutePath => {
                    local
                        .withheld_claims
                        .extend(claim_of(&relative_path, &bytes));
                    local.withheld.insert(relative_path);
                }
                _ => {
                    local.files.insert(relative_path, bytes);
                }
            }
        }
        Ok(local)
    }
}

/// Collection records travel as one small file each and are only ever added.
struct RecordMerge {
    registry: CollectionRegistry,
    /// Collections this run adds here.
    added: BTreeSet<String>,
    /// Same ID, different project: nothing of it may be mixed.
    divergent: BTreeSet<String>,
    in_cloud: BTreeSet<String>,
    uploads: Vec<CloudUpload>,
}

impl RecordMerge {
    fn new(local: &CollectionRegistry, request: &CloudSyncRequest<'_>) -> Result<Self, WikiError> {
        let mut merge = Self {
            registry: local.clone(),
            added: BTreeSet::new(),
            divergent: request.state.divergent.clone(),
            in_cloud: request.state.collections.clone(),
            uploads: Vec::new(),
        };
        // A record that is not shared is not even parsed, so a damaged one stops nothing.
        for item in request
            .pulled
            .iter()
            .filter(|item| is_record_path(&item.path) && !item.deleted)
            .filter(|item| is_shared_path(&item.path))
        {
            check_digest(item)?;
            let record: PortableCollectionRecord =
                serde_json::from_str(&item.content).map_err(|error| {
                    WikiError::Verification(format!("invalid cloud collection record: {error}"))
                })?;
            if item.path != record_path(&record.collection_id)
                || record.collection_id != item.collection_id
                || record.aliases.iter().any(|alias| is_absolute_like(alias))
            {
                return Err(WikiError::Verification(
                    "cloud collection record does not match its path".to_owned(),
                ));
            }
            merge.in_cloud.insert(record.collection_id.clone());
            match local
                .collections
                .iter()
                .find(|known| known.collection_id == record.collection_id)
            {
                Some(known)
                    if known.kind == record.kind
                        && known.source_project_id == record.source_project_id =>
                {
                    merge.divergent.remove(&record.collection_id);
                }
                Some(_) => {
                    merge.divergent.insert(record.collection_id);
                }
                None => {
                    merge.added.insert(record.collection_id.clone());
                    merge.registry.collections.push(CollectionRecord {
                        collection_id: record.collection_id,
                        kind: record.kind,
                        state: CollectionState::Detached,
                        aliases: record.aliases,
                        local_locator: None,
                        source_project_id: record.source_project_id,
                        default_visibility: record.default_visibility,
                        explicitly_detached: false,
                        extra_locators: Vec::new(),
                    });
                }
            }
        }
        merge.registry = merge
            .registry
            .canonicalized()
            .map_err(|error| WikiError::Conflict(error.to_string()))?;
        for collection in &local.collections {
            let id = &collection.collection_id;
            // The user root has no record: every computer has it.
            if !is_shared_collection(id)
                || id == USER_ROOT_COLLECTION_ID
                || merge.in_cloud.contains(id)
            {
                continue;
            }
            let record = PortableCollectionRecord {
                collection_id: id.clone(),
                kind: collection.kind,
                aliases: collection
                    .aliases
                    .iter()
                    .filter(|alias| !is_absolute_like(alias))
                    .cloned()
                    .collect(),
                source_project_id: collection.source_project_id.clone(),
                default_visibility: collection.default_visibility,
            };
            let content = serde_json::to_string(&record)
                .map_err(|error| WikiError::Io(format!("cannot write record: {error}")))?;
            merge.uploads.push(CloudUpload {
                path: record_path(id),
                collection_id: id.clone(),
                sha256: sha256_digest(content.as_bytes()),
                content,
                base_version: 0,
                deleted: false,
            });
        }
        Ok(merge)
    }

    fn knows(&self, collection: &str) -> bool {
        self.registry
            .collections
            .iter()
            .any(|known| known.collection_id == collection)
    }
}

fn record_path(collection_id: &str) -> String {
    format!("{PORTABLE_COLLECTIONS}{collection_id}/{RECORD_LEAF}")
}

fn check_digest(item: &CloudItem) -> Result<(), WikiError> {
    if item.version == 0 || (!item.deleted && sha256_digest(item.content.as_bytes()) != item.sha256)
    {
        return Err(WikiError::Verification(format!(
            "cloud content does not match its digest: {}",
            item.path
        )));
    }
    Ok(())
}

/// Check every pulled file as untrusted input. Returns paths whose content this computer
/// refuses to store although they are well-formed.
fn refused_items(
    items: &[CloudItem],
    registry: &CollectionRegistry,
) -> Result<BTreeSet<String>, WikiError> {
    let mut seen = BTreeSet::new();
    let mut refused = BTreeSet::new();
    for item in items {
        check_digest(item)?;
        let (collection_id, leaf, file_name) = parse_portable_payload_path(&item.path)?;
        if collection_id != item.collection_id
            || item.path.contains('\\')
            || !seen.insert(item.path.as_str())
            || !registry
                .collections
                .iter()
                .any(|known| known.collection_id == collection_id)
        {
            return Err(WikiError::Verification(format!(
                "cloud path is repeated or names an unknown collection: {}",
                item.path
            )));
        }
        if item.deleted {
            continue;
        }
        let bytes = item.content.as_bytes();
        let kind = kind_of(&item.path)?;
        if bytes.is_empty() || bytes.len() > payload_max_bytes(&kind) {
            return Err(WikiError::Verification(format!(
                "cloud content has an unsupported size: {}",
                item.path
            )));
        }
        let absolute = match (leaf.as_str(), file_name.as_deref()) {
            ("Wiki", Some(name)) if !matches!(name, "index.md" | "log.md") => {
                checked_portable_page(&item.path, name, bytes)?
                    .frontmatter
                    .sources
                    .iter()
                    .any(|source| is_absolute_like(source))
            }
            ("Claims", Some(name)) => {
                claim_has_absolute_locator(&checked_portable_claim(&collection_id, name, bytes)?)
            }
            ("suppression.yml", None) if canonical_suppression_bytes(bytes)? == bytes => false,
            _ => {
                return Err(WikiError::Verification(format!(
                    "unsupported cloud path or content: {}",
                    item.path
                )));
            }
        };
        if absolute || crate::reject_likely_credentials(bytes).is_err() {
            refused.insert(item.path.clone());
        }
    }
    Ok(refused)
}

fn kind_of(path: &str) -> Result<IncomingKind, WikiError> {
    let (_, leaf, file_name) = parse_portable_payload_path(path)?;
    match (leaf.as_str(), file_name) {
        ("Wiki", Some(file_name)) => Ok(IncomingKind::Wiki { file_name }),
        ("Claims", Some(file_name)) => Ok(IncomingKind::Claim {
            claim_id: file_name.trim_end_matches(".md").to_owned(),
            file_name,
        }),
        ("suppression.yml", None) => Ok(IncomingKind::Suppression),
        _ => Err(WikiError::Verification(format!(
            "unsupported cloud path `{path}`"
        ))),
    }
}

/// Folders and collection records that decide where a portable path lands.
struct Targets {
    registry: CollectionRegistry,
    roots: Vec<TargetRoot>,
}

impl Targets {
    fn new(registry: &CollectionRegistry, roots: Vec<TargetRoot>) -> Self {
        Self {
            registry: registry.clone(),
            roots,
        }
    }

    fn index(&self, collection: &str) -> Option<usize> {
        self.roots
            .iter()
            .position(|root| root.collection_id == collection)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<PlannedWrite, WikiError> {
        let (collection_id, _, _) = parse_portable_payload_path(path)?;
        let collection = self
            .registry
            .collections
            .iter()
            .find(|known| known.collection_id == collection_id)
            .ok_or_else(|| WikiError::Io("cloud collection disappeared".to_owned()))?;
        let indices = self
            .roots
            .iter()
            .enumerate()
            .map(|(index, root)| (root.collection_id.as_str(), index))
            .collect();
        let kind = kind_of(path)?;
        let (root_index, relative, logical_locator) = match &kind {
            IncomingKind::Claim { file_name, .. } => {
                let locator = format!("{CLAIMS_RELATIVE}/{collection_id}/{file_name}");
                (0, PathBuf::from(&locator), locator)
            }
            IncomingKind::Wiki { file_name } => {
                payload_destination(collection, &indices, WIKI_RELATIVE, file_name)?
            }
            _ => payload_destination(
                collection,
                &indices,
                SUPPRESSION_RELATIVE.trim_end_matches("/suppression.yml"),
                "suppression.yml",
            )?,
        };
        Ok(PlannedWrite {
            expected_bytes: read_bounded_optional(
                &self.roots[root_index].dir,
                &relative,
                payload_max_bytes(&kind),
                "cloud sync destination",
            )?,
            root_index,
            relative,
            logical_locator,
            bytes: bytes.to_vec(),
        })
    }
}

/// What one path needs here and in the cloud.
#[derive(Default)]
struct Change {
    /// New canonical bytes; empty deletes the file.
    write: Option<Vec<u8>>,
    /// Bytes to send with the version they replace; absent bytes send a deletion.
    upload: Option<(Option<Vec<u8>>, u64)>,
}

struct Changes(BTreeMap<String, Change>);

impl Changes {
    /// Turn steps into bytes; a merge that the content does not allow becomes a conflict.
    fn resolve(
        plan: &mut CloudPlan,
        local: &LocalFiles,
        request: &CloudSyncRequest<'_>,
    ) -> Result<Self, WikiError> {
        let mut changes = BTreeMap::new();
        for (path, step) in &mut plan.steps {
            let mine = local.files.get(path);
            let theirs = plan.cloud.get(path).map(|item| item.content.as_bytes());
            let mut change = Change::default();
            if let CloudStep::Merge { base_version } = *step {
                let (Some(mine), Some(theirs)) = (mine, theirs) else {
                    return Err(WikiError::Io("cloud merge lost one side".to_owned()));
                };
                let both = request.decisions.get(path) == Some(&CloudDecision::KeepBoth);
                let merged = match merged_content(path, mine, theirs)? {
                    None if both => both_pages(path, mine, theirs)?,
                    merged => merged,
                };
                if let Some(merged) = merged {
                    if merged != *mine {
                        change.write = Some(merged.clone());
                    }
                    if merged != theirs {
                        change.upload = Some((Some(merged), base_version));
                    }
                } else if request.policy.prefer_cloud {
                    *step = CloudStep::Download;
                } else {
                    *step = CloudStep::Conflict(CloudConflictKind::BothChanged);
                }
            }
            match *step {
                CloudStep::Download => {
                    change.write = Some(
                        theirs
                            .ok_or_else(|| {
                                WikiError::Io("cloud download lost its content".to_owned())
                            })?
                            .to_vec(),
                    );
                }
                CloudStep::DeleteLocal => change.write = Some(Vec::new()),
                CloudStep::Upload { base_version } => {
                    change.upload = Some((mine.cloned(), base_version));
                }
                CloudStep::DeleteCloud { base_version } => {
                    change.upload = Some((None, base_version));
                }
                _ => {}
            }
            if change.write.is_some() || change.upload.is_some() {
                changes.insert(path.clone(), change);
            }
        }
        let mut changes = Self(changes);
        for (path, decision) in request.decisions {
            changes.allow_page(plan, local, request.state, path, *decision)?;
        }
        Ok(changes)
    }

    /// A page the user decided to keep leaves the list of forgotten pages; that list would
    /// refuse it on every computer otherwise.
    fn allow_page(
        &mut self,
        plan: &mut CloudPlan,
        local: &LocalFiles,
        state: &CloudState,
        path: &str,
        decision: CloudDecision,
    ) -> Result<(), WikiError> {
        let (collection, leaf, Some(file_name)) = parse_portable_payload_path(path)? else {
            return Ok(());
        };
        let cloud = plan.cloud.get(path).filter(|item| !item.deleted);
        let page = match decision {
            CloudDecision::UseCloud => cloud.map(|item| item.content.as_bytes()),
            _ => local.files.get(path).map(Vec::as_slice),
        };
        let (Some(page), "Wiki") = (page, leaf.as_str()) else {
            return Ok(());
        };
        let fingerprint = sha256_digest(page);
        let page_locator = format!("wiki:{}", file_name.trim_end_matches(".md"));
        let ledger_path = format!("{PORTABLE_COLLECTIONS}{collection}/suppression.yml");
        let mine = local.files.get(&ledger_path);
        let theirs = plan
            .cloud
            .get(&ledger_path)
            .filter(|item| !item.deleted)
            .map(|item| item.content.as_bytes());
        let planned = self.0.get(&ledger_path);
        let Some(ledger) = planned
            .and_then(|change| change.write.as_deref())
            .or(theirs)
            .or(mine.map(Vec::as_slice))
            .filter(|bytes| !bytes.is_empty())
        else {
            return Ok(());
        };
        let mut ledger: crate::SuppressionLedger =
            serde_yaml::from_slice(&merge_suppression(mine.map(Vec::as_slice), ledger)?)
                .map_err(|error| WikiError::Verification(format!("invalid ledger: {error}")))?;
        let before = ledger.entries.len();
        ledger.entries.retain(|entry| {
            entry.source_locator != page_locator && entry.fingerprint != fingerprint
        });
        if ledger.entries.len() == before {
            return Ok(());
        }
        let bytes = serde_yaml::to_string(&ledger)
            .map(String::into_bytes)
            .map_err(|error| WikiError::Io(format!("cannot write ledger: {error}")))?;
        let base_version = plan.cloud.get(&ledger_path).map_or_else(
            || state.base.get(&ledger_path).map_or(0, |base| base.version),
            |item| item.version,
        );
        plan.steps
            .insert(ledger_path.clone(), CloudStep::Upload { base_version });
        self.0.insert(
            ledger_path,
            Change {
                write: (mine != Some(&bytes)).then(|| bytes.clone()),
                upload: Some((Some(bytes), base_version)),
            },
        );
        Ok(())
    }

    /// Send no text that names a folder of the user, and return the paths that stay here. The
    /// next comparison finds them again, so they go up once the text no longer names one.
    fn keep_folders_here(&mut self, folders: &OwnFolders) -> Vec<String> {
        let mut kept = Vec::new();
        for (path, change) in &mut self.0 {
            let sent = change.upload.as_ref().and_then(|(bytes, _)| bytes.as_ref());
            if sent.is_some_and(|bytes| folders.named_in(bytes)) {
                change.upload = None;
                kept.push(path.clone());
            }
        }
        kept
    }

    fn conflict(&mut self, plan: &mut CloudPlan, path: &str, kind: CloudConflictKind) {
        self.0.remove(path);
        plan.steps
            .insert(path.to_owned(), CloudStep::Conflict(kind));
    }

    /// One claim ID may be active in one collection only; a second copy would break the index.
    fn stop_duplicate_claims(&mut self, plan: &mut CloudPlan, local: &LocalFiles) {
        let staying = local
            .files
            .keys()
            .chain(&local.withheld)
            .chain(&local.kept)
            .filter(|path| {
                self.0
                    .get(*path)
                    .and_then(|change| change.write.as_ref())
                    .is_none_or(|bytes| !bytes.is_empty())
            })
            .filter_map(|path| claim_id(path).map(|id| (id.to_owned(), path.clone())))
            .collect::<BTreeMap<_, _>>();
        let mut arriving = BTreeSet::new();
        let duplicates = self
            .0
            .iter()
            .filter(|(_, change)| change.write.as_ref().is_some_and(|bytes| !bytes.is_empty()))
            .filter(|(path, _)| {
                claim_id(path).is_some_and(|id| {
                    staying.get(id).is_some_and(|known| known != *path)
                        || !arriving.insert(id.to_owned())
                })
            })
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        for path in duplicates {
            self.conflict(plan, &path, CloudConflictKind::ClaimElsewhere);
        }
    }

    /// A received mark that says another fact took over would make the fact disappear here
    /// when that other fact is nowhere to be had. It waits, saved with the state, until the
    /// replacement arrives; nothing is written or sent for it meanwhile. An answer of the user
    /// is not held.
    fn hold_marks(
        &mut self,
        plan: &mut CloudPlan,
        local: &LocalFiles,
        request: &CloudSyncRequest<'_>,
        refused: &BTreeSet<String>,
    ) {
        let incoming = plan
            .cloud
            .values()
            .filter(|item| !item.deleted && is_shared_path(&item.path))
            .filter(|item| !refused.contains(&item.path))
            .map(|item| (item.path.as_str(), item.content.as_bytes()));
        let claims = claims_by_id(local_files(local).chain(incoming));
        // What this computer has, in any collection, and what both sides agreed on.
        let known = local
            .files
            .keys()
            .chain(&local.withheld)
            .chain(&local.left_out)
            .chain(&local.kept)
            .chain(
                request
                    .state
                    .base
                    .keys()
                    .chain(plan.cloud.keys())
                    .filter(|path| is_shared_path(path) && !refused.contains(*path)),
            )
            .filter_map(|path| claim_id(path))
            .collect::<BTreeSet<_>>();
        let arrived = |id: &str| {
            claims
                .get(id)
                .map_or_else(|| known.contains(id), |claim| replaced_by(claim).is_none())
        };
        let held = self
            .0
            .iter()
            .filter(|(path, _)| is_shared_path(path) && !request.decisions.contains_key(*path))
            .filter(|(path, change)| {
                let write = change.write.as_deref().filter(|bytes| !bytes.is_empty());
                let (Some(mine), Some(write)) = (local.files.get(*path), write) else {
                    return false;
                };
                let active = claim_of(path, mine).is_some_and(|claim| !is_retired(&claim));
                active
                    && claim_of(path, write).is_some_and(|claim| {
                        replaced_by(&claim)
                            .is_some_and(|next| !chain_reaches(next, &claims, arrived))
                    })
            })
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        for path in held {
            self.conflict(plan, &path, CloudConflictKind::SuppressedPage);
        }
    }

    /// Build the writes. A collection whose pages and suppression ledger contradict each other
    /// becomes a conflict and does not stop the others.
    fn writes(
        &mut self,
        plan: &mut CloudPlan,
        targets: &Targets,
        local: &LocalFiles,
    ) -> Result<Vec<PlannedWrite>, WikiError> {
        let mut by_collection = BTreeMap::<String, Vec<(String, PlannedWrite)>>::new();
        for (path, change) in &self.0 {
            if let Some(bytes) = &change.write {
                let write = targets.write(path, bytes)?;
                if portable_parts(path).is_some_and(|(_, leaf)| leaf != "suppression.yml")
                    && write.expected_bytes.as_ref() != local.files.get(path)
                {
                    return Err(WikiError::Conflict(format!(
                        "canonical file changed during the cloud comparison: {}",
                        write.logical_locator
                    )));
                }
                if write.expected_bytes.as_deref().unwrap_or_default() != bytes.as_slice() {
                    let collection = portable_parts(path).map_or("", |(collection, _)| collection);
                    by_collection
                        .entry(collection.to_owned())
                        .or_default()
                        .push((path.clone(), write));
                }
            }
        }
        let mut accepted = Vec::new();
        for planned in by_collection.into_values() {
            let (paths, mut writes): (Vec<_>, Vec<_>) = planned.into_iter().unzip();
            match validate_planned_suppressions(&targets.roots, &writes) {
                Ok(()) => {}
                Err(WikiError::Conflict(_)) => {
                    let mut kept = Vec::new();
                    for (path, write) in paths.iter().zip(writes) {
                        if claim_id(path).is_some() {
                            kept.push(write);
                        } else {
                            self.conflict(plan, path, CloudConflictKind::SuppressedPage);
                        }
                    }
                    writes = kept;
                }
                Err(error) => return Err(error),
            }
            accepted.append(&mut writes);
        }
        Ok(accepted)
    }

    fn uploads(&self) -> Vec<CloudUpload> {
        self.0
            .iter()
            .filter_map(|(path, change)| {
                let (bytes, base_version) = change.upload.as_ref()?;
                let content = String::from_utf8_lossy(bytes.as_deref().unwrap_or_default());
                Some(CloudUpload {
                    path: path.clone(),
                    collection_id: portable_parts(path)?.0.to_owned(),
                    sha256: sha256_digest(content.as_bytes()),
                    content: content.into_owned(),
                    base_version: *base_version,
                    deleted: bytes.is_none(),
                })
            })
            .collect()
    }
}

/// Merge both sides where the content has one safe answer.
fn merged_content(path: &str, mine: &[u8], theirs: &[u8]) -> Result<Option<Vec<u8>>, WikiError> {
    match kind_of(path)? {
        IncomingKind::Claim { file_name, .. } => {
            let (collection_id, _, _) = parse_portable_payload_path(path)?;
            let mut ours = checked_portable_claim(&collection_id, &file_name, mine)?;
            let mut cloud = checked_portable_claim(&collection_id, &file_name, theirs)?;
            if ours.status == AssertionStatus::Superseded
                && cloud.status == AssertionStatus::Superseded
            {
                // Both computers already replaced this fact, so nothing current is at stake.
                // The first copy in the cloud wins and every computer ends with the same file.
                return Ok(Some(theirs.to_vec()));
            }
            let locator = format!("{CLAIMS_RELATIVE}/{collection_id}/{file_name}");
            // An older Hive wrote claims without a subject. The same fact with one is the same
            // knowledge in the newer format, so both sides get it (OV170-284).
            let named = adopt_subject(&mut ours, &cloud) || adopt_subject(&mut cloud, &ours);
            if ours.digest == cloud.digest && (named || ours.revision != cloud.revision) {
                // The revision only counts writes on one computer and is outside the digest.
                let mut theirs = cloud;
                theirs.revision = theirs.revision.max(ours.revision);
                ours.revision = theirs.revision;
                let render = |claim| {
                    render_claim_markdown(claim)
                        .map(String::into_bytes)
                        .map_err(rag_error)
                };
                return merge_claim_lifetime(&locator, &render(&ours)?, &render(&theirs)?);
            }
            merge_claim_lifetime(&locator, mine, theirs)
        }
        IncomingKind::Suppression => merge_suppression(Some(mine), theirs).map(Some),
        _ => Ok(None),
    }
}

/// Give `claim` the subject of `other` when only `other` has one. The digest follows.
fn adopt_subject(claim: &mut CanonicalClaim, other: &CanonicalClaim) -> bool {
    let missing = claim.subject.is_none() && other.subject.is_some();
    if missing {
        claim.subject.clone_from(&other.subject);
        claim.digest = claim_digest(claim);
    }
    missing
}

/// One page with the text of both sides: this computer's page, then the cloud text below a
/// heading. `None` for anything that is not a page.
fn both_pages(path: &str, mine: &[u8], theirs: &[u8]) -> Result<Option<Vec<u8>>, WikiError> {
    let IncomingKind::Wiki { file_name } = kind_of(path)? else {
        return Ok(None);
    };
    let mut page = checked_portable_page(path, &file_name, mine)?;
    let other = checked_portable_page(path, &file_name, theirs)?;
    let add = |ours: &mut Vec<String>, more: Vec<String>| {
        for value in more {
            if !ours.contains(&value) {
                ours.push(value);
            }
        }
    };
    let (ours, more) = (&mut page.frontmatter, other.frontmatter);
    add(&mut ours.tags, more.tags);
    add(&mut ours.aliases, more.aliases);
    add(&mut ours.sources, more.sources);
    add(&mut ours.source_links, more.source_links);
    add(&mut ours.links, more.links);
    add(&mut ours.related_concepts, more.related_concepts);
    add(&mut ours.topics, more.topics);
    let body = format!(
        "{}\n\n## Other computer\n\n{}",
        page.body.trim(),
        other.body.trim()
    );
    let bytes = crate::render_page(&page.frontmatter, &body)?;
    if bytes.len() > payload_max_bytes(&IncomingKind::Wiki { file_name }) {
        return Err(WikiError::Conflict(
            "both texts together are too long for one page; choose one of them".to_owned(),
        ));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
pub(super) mod tests;
