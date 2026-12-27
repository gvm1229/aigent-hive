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
    rag_error, read_bounded_optional, registry_bytes, reject_dirty, validate_local_registry,
    validate_planned_suppressions, wiki_indexing_enabled, ExportExclusions, ImportPlan,
    IncomingKind, PlannedWrite, PortableCollectionRecord, TargetRoot, SUPPRESSION_RELATIVE,
    WIKI_RELATIVE,
};
use crate::cloud_sync::{
    plan_cloud, CloudConflictKind, CloudDecision, CloudItem, CloudPlan, CloudPlanInput,
    CloudPolicy, CloudState, CloudStep,
};
use crate::collection::{
    CollectionRecord, CollectionRegistry, CollectionState, USER_ROOT_COLLECTION_ID,
};
use crate::portable::{BundleEntryInput, BundleScope, PortableEntryClassification};
use crate::project_link::{
    arrived, claim_id_in, familiar, forget_sameness, joined_aliases, learn, may_travel, overtaken,
    relation, CloudProjects, ProjectLinks, ProjectRelation,
};
use crate::rag::{
    claim_digest, is_retired, render_claim_markdown, AssertionStatus, CanonicalClaim,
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
    /// This computer and its project folders.
    pub projects: &'a CloudProjects,
    /// Whether `pulled` holds everything the cloud has, not only the latest changes.
    pub complete: bool,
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
    /// Whether this describes a collection. Its files are sent only after it.
    #[must_use]
    pub fn is_record(&self) -> bool {
        is_record_path(&self.path)
    }

    /// Record in `state` that the cloud accepted this change as `version`.
    pub fn accepted(&self, state: &mut CloudState, version: u64) {
        if is_record_path(&self.path) {
            state.collections.insert(self.collection_id.clone());
            state.records.insert(
                self.collection_id.clone(),
                CloudItem {
                    path: self.path.clone(),
                    collection_id: self.collection_id.clone(),
                    content: self.content.clone(),
                    sha256: self.sha256.clone(),
                    version,
                    deleted: self.deleted,
                },
            );
        } else {
            let digest = (!self.deleted).then_some(self.sha256.as_str());
            state.record_upload(&self.path, version, digest);
        }
    }
}

/// Result of one comparison.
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
    /// The run stopped before any change because it would delete unusually much.
    pub mass_delete: bool,
    /// Whether canonical files changed.
    pub canonical_mutation: bool,
    /// Written paths that had no file here before.
    pub received: Vec<String>,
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
    if has_ended_waiting(&registry, state) {
        return Ok(0);
    }
    let roots = visible_roots(&root, &registry)?;
    Ok(state.pull_from(&|path| {
        portable_parts(path).is_none_or(|(collection, leaf)| {
            // Claims need no project folder, so only pages can become visible again.
            leaf == "Claims" || !roots.iter().any(|root| root.collection_id == collection)
        })
    }))
}

/// Whether files that waited for their project can be compared now.
fn has_ended_waiting(registry: &CollectionRegistry, state: &CloudState) -> bool {
    state.waiting.iter().any(|id| {
        !state.divergent.contains(id)
            && registry
                .collections
                .iter()
                .any(|known| known.collection_id == *id)
    })
}

/// Whether the result of a comparison asks for another one from the start: a project became
/// known or certain, and its files were skipped before.
///
/// # Errors
///
/// Returns an error for an unsafe user root or an invalid collection registry.
pub fn cloud_waiting_ended(user_root: &Path, state: &CloudState) -> Result<bool, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    Ok(has_ended_waiting(
        &load_registry(&root_path, &root)?.registry,
        state,
    ))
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
    let mut files = LocalFiles::read(&visible_roots(&root, &registry)?, &registry)?.files;
    files.retain(|path, _| paths.contains(path));
    Ok(files)
}

/// Portable paths of the claims of one collection here.
///
/// # Errors
///
/// The same as [`cloud_local_files`].
pub fn cloud_claim_paths(user_root: &Path, collection: &str) -> Result<Vec<String>, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let registry = load_registry(&root_path, &root)?.registry;
    let files = LocalFiles::read(&visible_roots(&root, &registry)?, &registry)?.files;
    Ok(files
        .into_keys()
        .filter(|path| portable_parts(path) == Some((collection, "Claims")))
        .collect())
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
    let files = LocalFiles::read(&visible_roots(&root, &registry)?, &registry)?.files;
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
    let roots = visible_roots(&root, &loaded.registry)?;
    let mut local = LocalFiles::read(&roots, &loaded.registry)?;
    let records = RecordMerge::new(&loaded.registry, request, &local)?;
    validate_local_registry(&root_path, &records.registry)?;
    if !records.added.is_empty() {
        // Claims of a project whose record was lost here can still be here.
        local = LocalFiles::read(&roots, &records.registry)?;
    }
    // Knowledge of a project nobody described yet waits; it must not stop everything else.
    let files = request
        .pulled
        .iter()
        .filter(|item| !is_record_path(&item.path) && records.knows(&item.collection_id))
        .cloned()
        .collect::<Vec<_>>();
    // What was agreed on belonged to a record that is gone, so it tells no deletion.
    let state = request.state.without(&|path| {
        portable_parts(path).is_some_and(|(collection, _)| records.added.contains(collection))
    });
    let request = &CloudSyncRequest {
        state: &state,
        ..*request
    };
    let refused = refused_items(&files, &records.registry)?;

    let unobserved = |path: &str| {
        portable_parts(path).is_none_or(|(collection, leaf)| {
            records.divergent.contains(collection)
                || local.withheld.contains(path)
                || local.left_out.contains(path)
                || refused.contains(path)
                || !records.knows(collection)
                || (leaf != "Claims" && !roots.iter().any(|root| root.collection_id == collection))
        })
    };
    let digests = local
        .files
        .iter()
        .map(|(path, bytes)| (path.clone(), sha256_digest(bytes)))
        .collect::<BTreeMap<_, _>>();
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
        withheld: local.withheld.iter().chain(&refused).cloned().collect(),
        without_folder: 0,
        mass_delete: false,
        canonical_mutation: false,
        received: Vec::new(),
    };
    let mut moved = moved_paths(&plan, &records.registry);
    moved.extend(repeated_paths(&plan, &local, &request.projects.merged));
    if !request.policy.allow_mass_delete
        && plan.is_mass_delete(digests.len(), request.state, &|path| moved.contains(path))
    {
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
    let holders = changes.stop_duplicate_claims(&mut plan, &local, &records.divergent);
    let targets = Targets::new(&records.registry, roots);
    let writes = changes.writes(&mut plan, &targets, &local)?;
    outcome.state = plan.next_state(request.state);
    outcome.state.last_version = request
        .pulled
        .iter()
        .map(|item| item.version)
        .fold(outcome.state.last_version, u64::max);
    outcome.state.collections.clone_from(&records.in_cloud);
    outcome.state.divergent.clone_from(&records.divergent);
    outcome.state.records.clone_from(&records.cloud);
    outcome.state.waiting.retain(|id| {
        // A pull from the start just looked at the others again.
        records.divergent.contains(id) || !records.knows(id) || !request.complete
    });
    outcome.state.waiting.extend(
        request
            .pulled
            .iter()
            .map(|item| &item.collection_id)
            .filter(|id| records.divergent.contains(*id) || !records.knows(id))
            .chain(&holders)
            .cloned(),
    );
    outcome.without_folder = plan
        .steps
        .iter()
        .filter(|(path, step)| {
            **step == CloudStep::Skip
                && plan.cloud.contains_key(*path)
                && portable_parts(path).is_some_and(|(collection, _)| {
                    records.knows(collection)
                        && targets.index(collection).is_none()
                        && !records.has_moved(collection)
                })
        })
        .count();
    outcome.uploads = records.uploads;
    outcome.uploads.extend(changes.uploads());
    for (path, change) in &changes.0 {
        match &change.write {
            Some(bytes) if bytes.is_empty() => outcome.deleted.push(path.clone()),
            Some(_) => {
                if !local.files.contains_key(path) {
                    outcome.received.push(path.clone());
                }
                outcome.written.push(path.clone());
            }
            None => {}
        }
    }

    let mut writes = writes;
    let new_registry = registry_bytes(&records.registry)?;
    // A new computer has no registry file yet, and the search index needs one.
    let first_files = loaded.bytes.is_none() && !writes.is_empty();
    if (!records.added.is_empty() || records.learned || first_files)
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

/// Deletions that only follow a project into the collection it shares with other computers.
fn moved_paths(plan: &CloudPlan, registry: &CollectionRegistry) -> BTreeSet<String> {
    let staying = plan
        .steps
        .iter()
        .filter(|(_, step)| {
            matches!(
                step,
                CloudStep::Settled
                    | CloudStep::Record
                    | CloudStep::Download
                    | CloudStep::Upload { .. }
            )
        })
        .filter_map(|(path, _)| claim_id(path))
        .collect::<BTreeSet<_>>();
    let left = registry
        .collections
        .iter()
        .filter(|known| ProjectLinks::of(known).moved)
        .map(|known| known.collection_id.as_str())
        .collect::<BTreeSet<_>>();
    plan.steps
        .iter()
        .filter(|(_, step)| matches!(step, CloudStep::DeleteLocal | CloudStep::DeleteCloud { .. }))
        .map(|(path, _)| path)
        .filter(|path| {
            claim_id(path).is_some_and(|id| {
                staying.contains(id)
                    || registry.collections.iter().any(|to| {
                        let moved = claim_id_in(&to.collection_id, id);
                        staying.contains(moved.as_str())
                    })
            }) || portable_parts(path).is_some_and(|(collection, _)| left.contains(collection))
        })
        .cloned()
        .collect()
}

/// Deletions of a fact that another claim of the same collection still tells.
fn repeated_paths(
    plan: &CloudPlan,
    local: &LocalFiles,
    merged: &BTreeSet<String>,
) -> BTreeSet<String> {
    let fact = |path: &str, bytes: &[u8]| {
        let (collection, _, name) = parse_portable_payload_path(path).ok()?;
        let claim = checked_portable_claim(&collection, &name?, bytes).ok()?;
        (!is_retired(&claim)).then_some((collection, claim.claim_key, claim.normalized_fact))
    };
    let leaving = plan
        .steps
        .iter()
        .filter(|(path, step)| **step == CloudStep::DeleteLocal && claim_id(path).is_some())
        .map(|(path, _)| path)
        .collect::<BTreeSet<_>>();
    let mut found = plan
        .steps
        .keys()
        .filter(|path| claim_id(path).is_some_and(|id| merged.contains(id)))
        .cloned()
        .collect::<BTreeSet<_>>();
    if leaving.is_empty() {
        return found;
    }
    let arriving = plan
        .steps
        .iter()
        .filter(|(path, step)| **step == CloudStep::Download && claim_id(path).is_some())
        .filter_map(|(path, _)| fact(path, plan.cloud.get(path)?.content.as_bytes()));
    let staying = local
        .files
        .iter()
        .filter(|(path, _)| claim_id(path).is_some() && !leaving.contains(path))
        .filter_map(|(path, bytes)| fact(path, bytes))
        .chain(arriving)
        .collect::<BTreeSet<_>>();
    found.extend(
        leaving
            .into_iter()
            .filter(|path| {
                let bytes = local.files.get(*path);
                bytes
                    .and_then(|bytes| fact(path, bytes))
                    .is_some_and(|fact| staying.contains(&fact))
            })
            .cloned(),
    );
    found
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
    /// Paths whose file here is not readable knowledge. It exists, so its absence from `files`
    /// never means that the user deleted it.
    left_out: BTreeSet<String>,
}

impl LocalFiles {
    fn read(roots: &[TargetRoot], registry: &CollectionRegistry) -> Result<Self, WikiError> {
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
        let mut local = Self {
            files: BTreeMap::new(),
            withheld: BTreeSet::new(),
            left_out: exclusions.left_out,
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
                    local.withheld.insert(relative_path);
                }
                _ => {
                    local.files.insert(relative_path, bytes);
                }
            }
        }
        Ok(local)
    }

    /// Portable paths of the claims of one collection, also of those that never leave.
    fn claims_of<'a>(&'a self, collection: &'a str) -> impl Iterator<Item = &'a str> {
        self.files
            .keys()
            .chain(&self.withheld)
            .filter(move |path| portable_parts(path) == Some((collection, "Claims")))
            .map(String::as_str)
    }
}

/// Collection records travel as one small file each. They are added, and later only change what
/// tells the same project on another computer (`project_link`).
struct RecordMerge {
    registry: CollectionRegistry,
    /// Collections this run adds here.
    added: BTreeSet<String>,
    /// Same ID, different project: nothing of it may be mixed.
    divergent: BTreeSet<String>,
    in_cloud: BTreeSet<String>,
    /// Records as the cloud has them.
    cloud: BTreeMap<String, CloudItem>,
    /// The registry here changed.
    learned: bool,
    uploads: Vec<CloudUpload>,
}

impl RecordMerge {
    fn new(
        local: &CollectionRegistry,
        request: &CloudSyncRequest<'_>,
        files: &LocalFiles,
    ) -> Result<Self, WikiError> {
        let mut merge = Self {
            registry: local.clone(),
            added: BTreeSet::new(),
            divergent: BTreeSet::new(),
            in_cloud: request.state.collections.clone(),
            cloud: request.state.records.clone(),
            learned: false,
            uploads: Vec::new(),
        };
        for item in request
            .pulled
            .iter()
            .filter(|item| is_record_path(&item.path) && !item.deleted)
        {
            check_digest(item)?;
            let record = read_record(item)?;
            if item.path != record_path(&record.collection_id)
                || record.collection_id != item.collection_id
                || record.aliases.iter().any(|alias| is_absolute_like(alias))
            {
                return Err(WikiError::Verification(
                    "cloud collection record does not match its path".to_owned(),
                ));
            }
            merge.in_cloud.insert(record.collection_id.clone());
            merge.cloud.insert(record.collection_id, item.clone());
        }
        // A state without its records cannot tell more than before.
        merge.divergent.extend(
            request
                .state
                .divergent
                .iter()
                .filter(|id| !merge.cloud.contains_key(*id))
                .cloned(),
        );
        // Every record counts, also an unchanged one: the registry here can be older.
        let records = merge.cloud.values().cloned().collect::<Vec<_>>();
        let mut forgot = false;
        for item in &records {
            forgot |= merge.meet(read_record(item)?, request, files)?;
        }
        if forgot {
            // What the records of this cloud say about each other stays.
            for item in &records {
                let record = read_record(item)?;
                let mut known = merge.registry.collections.iter_mut();
                let known = known.find(|known| known.collection_id == record.collection_id);
                if let Some(known) =
                    known.filter(|_| !merge.divergent.contains(&item.collection_id))
                {
                    learn(known, &ProjectLinks::read(&record.aliases));
                }
            }
        }
        let projects = request.projects;
        for known in &mut merge.registry.collections {
            let mut links = ProjectLinks::of(known);
            if links == ProjectLinks::default() {
                continue;
            }
            let id = &known.collection_id;
            if !merge.in_cloud.contains(id) && !projects.member.is_empty() {
                projects.carry(id, &mut links);
                // This cloud confirmed nothing yet, and a changed folder is no member by itself.
                if links.here
                    && !projects.others(&links).is_empty()
                    && projects.in_doubt(id, &links, None, false, false)
                {
                    merge.divergent.insert(id.clone());
                }
            }
            let belongs = links.here && !merge.divergent.contains(&known.collection_id);
            projects.sign(&known.collection_id, &mut links, belongs);
            links.write(known);
        }
        merge.registry = merge
            .registry
            .canonicalized()
            .map_err(|error| WikiError::Conflict(error.to_string()))?;
        merge.learned = merge.registry != *local;
        merge.collect_uploads(projects)?;
        Ok(merge)
    }

    /// Compare one record of the cloud with the collection here. Returns whether something known
    /// from before does not count for this cloud.
    fn meet(
        &mut self,
        record: PortableCollectionRecord,
        request: &CloudSyncRequest<'_>,
        files: &LocalFiles,
    ) -> Result<bool, WikiError> {
        let id = record.collection_id;
        let Some(known) = self
            .registry
            .collections
            .iter_mut()
            .find(|known| known.collection_id == id)
        else {
            self.added.insert(id.clone());
            self.registry.collections.push(CollectionRecord {
                collection_id: id,
                kind: record.kind,
                state: CollectionState::Detached,
                aliases: arrived(record.aliases),
                local_locator: None,
                source_project_id: record.source_project_id,
                default_visibility: record.default_visibility,
                explicitly_detached: false,
                extra_locators: Vec::new(),
            });
            return Ok(false);
        };
        let mut cloud = ProjectLinks::read(&record.aliases);
        if ProjectLinks::of(known).here {
            let records = &self.cloud;
            let said = |other: &str| {
                let record = read_record(records.get(other)?).ok()?;
                let links = ProjectLinks::read(&record.aliases);
                links.answers.get(&id).copied()
            };
            overtaken(known, &cloud, request.projects, &said);
            cloud.hear_left(&ProjectLinks::of(known));
        }
        let agreed = request.state.collections.contains(&id);
        let apart = request.state.divergent.contains(&id);
        let mine = ProjectLinks::of(known);
        // Nothing is left here under this name, but others can still be called the same.
        let mut emptied = false;
        let doubt =
            if known.kind != record.kind || known.source_project_id != record.source_project_id {
                true
            } else if mine.here || known.state == CollectionState::Attached {
                let last = match request.state.records.get(&id) {
                    Some(item) => {
                        let last = ProjectLinks::read(&read_record(item)?.aliases);
                        request.projects.mine(&last)
                    }
                    None => None,
                };
                request
                    .projects
                    .in_doubt(&id, &cloud, last.as_ref(), agreed, apart)
            } else {
                // A copy of a project of another computer. In another cloud the same folder path can
                // name something else.
                let ours = files.claims_of(&id).collect::<BTreeSet<_>>();
                let strange = (apart || !agreed)
                    && !familiar(known, &cloud)
                    && !request
                        .pulled
                        .iter()
                        .any(|item| ours.contains(item.path.as_str()));
                emptied = strange && ours.is_empty();
                strange && !ours.is_empty()
            };
        let forget = emptied || (doubt && !agreed);
        if forget {
            forget_sameness(&mut self.registry, &id, emptied);
        }
        if doubt {
            // The same folder path on two computers gives the same ID to projects that may have
            // nothing in common.
            self.divergent.insert(id);
        } else if let Some(known) = self
            .registry
            .collections
            .iter_mut()
            .find(|known| known.collection_id == id)
        {
            learn(known, &cloud);
        }
        Ok(forget)
    }

    /// Records the cloud does not have, or that say something new here.
    fn collect_uploads(&mut self, projects: &CloudProjects) -> Result<(), WikiError> {
        for collection in &self.registry.collections {
            let id = &collection.collection_id;
            if id == USER_ROOT_COLLECTION_ID {
                continue;
            }
            let belongs = !self.divergent.contains(id);
            let (record, base_version) = if self.in_cloud.contains(id) {
                let Some(known) = self.cloud.get(id) else {
                    continue;
                };
                let mut record = read_record(known)?;
                if record.kind != collection.kind {
                    continue;
                }
                let aliases = joined_aliases(&record.aliases, collection, projects, belongs);
                let before = record.aliases.iter().collect::<BTreeSet<_>>();
                if aliases.iter().collect::<BTreeSet<_>>() == before {
                    continue;
                }
                record.aliases = aliases;
                (record, known.version)
            } else {
                let aliases = collection
                    .aliases
                    .iter()
                    .filter(|alias| !is_absolute_like(alias) && may_travel(alias))
                    .cloned()
                    .collect();
                let record = PortableCollectionRecord {
                    collection_id: id.clone(),
                    kind: collection.kind,
                    aliases,
                    source_project_id: collection.source_project_id.clone(),
                    default_visibility: collection.default_visibility,
                };
                (record, 0)
            };
            let content = serde_json::to_string(&record)
                .map_err(|error| WikiError::Io(format!("cannot write record: {error}")))?;
            self.uploads.push(CloudUpload {
                path: record_path(id),
                collection_id: id.clone(),
                sha256: sha256_digest(content.as_bytes()),
                content,
                base_version,
                deleted: false,
            });
        }
        Ok(())
    }

    /// Whether a folder here is the same project under another collection.
    fn has_moved(&self, collection: &str) -> bool {
        let find = |id: &str| {
            let mut records = self.registry.collections.iter();
            records.find(|known| known.collection_id == id)
        };
        find(collection).is_some_and(|record| {
            ProjectLinks::of(record).moved
                || self.registry.collections.iter().any(|other| {
                    other.collection_id != record.collection_id
                        && other.state == CollectionState::Attached
                        && relation(other, record) == ProjectRelation::Same
                })
        })
    }

    fn knows(&self, collection: &str) -> bool {
        self.registry
            .collections
            .iter()
            .any(|known| known.collection_id == collection)
    }
}

fn read_record(item: &CloudItem) -> Result<PortableCollectionRecord, WikiError> {
    serde_json::from_str(&item.content).map_err(|error| {
        WikiError::Verification(format!("invalid cloud collection record: {error}"))
    })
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
    /// When the first copy is in a project whose identity is in doubt here, the answer about that
    /// project decides, so the second one just waits. Returns those projects.
    fn stop_duplicate_claims(
        &mut self,
        plan: &mut CloudPlan,
        local: &LocalFiles,
        divergent: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let staying = local
            .files
            .keys()
            .chain(&local.withheld)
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
        let mut holders = BTreeSet::new();
        for path in duplicates {
            let holder = claim_id(&path)
                .and_then(|id| staying.get(id))
                .and_then(|known| portable_parts(known))
                .map(|(collection, _)| collection.to_owned())
                .filter(|collection| divergent.contains(collection));
            if let Some(holder) = holder {
                self.0.remove(&path);
                plan.steps.insert(path, CloudStep::Skip);
                holders.insert(holder);
            } else {
                self.conflict(plan, &path, CloudConflictKind::ClaimElsewhere);
            }
        }
        holders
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
