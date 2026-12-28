//! Self-repair of the disposable knowledge index (OV170-300).
//!
//! The canonical Markdown is the only truth, so a damaged index file is never a reason to stop:
//! it moves to `.hive/quarantine/<date>/index/` and the index is built again from Markdown.
//! A file another program holds open cannot be replaced; the caller then goes on without the
//! index and a later command builds it. Nothing here writes a canonical file, except
//! [`RagStore::apply_remember_plans_or_defer`], which records facts the caller asked for.
use super::{
    build_rag_index, json_bytes, parse_generation_manifest, path_to_locator, rag_error,
    validate_dirty_state, validate_prefixed_sha256, CollectionRegistry, GenerationManifest,
    PersistentDirtyState, RagIndexArtifact, RagStore, RagTrustBinding, RememberPlan, StoreCommit,
    WikiError, MAX_DIRTY_BYTES, MAX_MANIFEST_BYTES, MAX_RAG_TRUST_BYTES,
    MAX_SERIALIZED_INDEX_BYTES, RAG_DIRTY_RELATIVE, RAG_MANIFEST_RELATIVE, RAG_TRUST_RELATIVE,
    RAG_TRUST_SCHEMA_VERSION, SHARED_INDEX_RELATIVE,
};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use hive_core::sha256_digest;
use std::cell::Cell;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const QUARANTINE_RELATIVE: &str = ".hive/quarantine";
/// Virus scanners and backup tools hold a file for a moment; wait that long before giving up.
const BUSY_RETRIES: u32 = 10;
const BUSY_WAIT: Duration = Duration::from_millis(30);

/// One damaged index file and the place its bytes now live.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetAsideIndexFile {
    /// User-root-relative path the damaged file had.
    pub path: String,
    /// User-root-relative path under `.hive/quarantine/`.
    pub moved_to: String,
}

/// What a caller can expect from the index right now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IndexReadiness {
    /// The index is current, or this store has no index yet.
    Ready,
    /// The index was damaged, missing or left by an interrupted write, and is built again.
    Rebuilt {
        /// Damaged files that were moved aside first.
        set_aside: Vec<SetAsideIndexFile>,
        /// The published generation.
        commit: StoreCommit,
    },
    /// Another program holds an index file, or its folder refuses changes.
    Unavailable(String),
}

/// The state of one index file on disk.
enum FileState {
    Missing,
    Bytes(Vec<u8>),
    /// A regular file that is too large or that this account may not read.
    Unreadable,
    /// A link, a folder or a linked parent folder. Refused, never repaired.
    Foreign(WikiError),
    /// Another program holds the file.
    Busy(String),
}

/// The interrupted-write journal.
pub(super) enum Journal {
    None,
    Valid(PersistentDirtyState),
    Unreadable,
}

struct Survey {
    journal: Journal,
    damaged: Vec<&'static str>,
    busy: Option<String>,
}

pub(super) enum Repair {
    Done(Vec<SetAsideIndexFile>, StoreCommit),
    Blocked(String),
}

impl RagStore {
    /// Make the index usable without asking: build it again from canonical Markdown when a file
    /// is damaged, missing, from another schema, or left by an interrupted write. A process that
    /// may not write here gets the same index in memory, for reads through this store only.
    ///
    /// # Errors
    ///
    /// Returns an error when the store lock is held, a canonical file is malformed, or an
    /// interrupted write reached only some of its canonical files.
    pub fn ensure_index_ready(&self) -> Result<IndexReadiness, WikiError> {
        if self.read_only().is_some() {
            return self.ready_in_memory();
        }
        let _lock = crate::CapabilityKnowledgeLock::acquire(&self.root)?;
        self.refuse_foreign_index()?;
        if self.load_registry_optional()?.is_none() {
            // First use: initialization builds the index. Only an unreadable journal blocks it.
            if matches!(self.journal(), Journal::Unreadable) {
                if let Err(reason) = self.set_aside(&[RAG_DIRTY_RELATIVE]) {
                    return Ok(IndexReadiness::Unavailable(reason));
                }
            }
            return Ok(IndexReadiness::Ready);
        }
        if matches!(self.journal(), Journal::None) && self.current_commit().is_ok() {
            return Ok(IndexReadiness::Ready);
        }
        Ok(match self.repair_locked()? {
            Repair::Done(set_aside, commit) => IndexReadiness::Rebuilt { set_aside, commit },
            Repair::Blocked(reason) => IndexReadiness::Unavailable(reason),
        })
    }

    /// Build from Markdown first, move damaged files aside second, publish last, so a failure
    /// at any point leaves either the old files or their quarantined copies.
    pub(super) fn repair_locked(&self) -> Result<Repair, WikiError> {
        self.refuse_foreign_index()?;
        let survey = self.survey();
        if let Some(reason) = survey.busy {
            return Ok(Repair::Blocked(reason));
        }
        let artifact = self.artifact_for(&survey.journal)?;
        let set_aside = match self.set_aside(&survey.damaged) {
            Ok(set_aside) => set_aside,
            Err(reason) => return Ok(Repair::Blocked(reason)),
        };
        match self.publish_rebuild_locked(&artifact) {
            Ok(mut commit) => {
                commit
                    .changed_paths
                    .extend(set_aside.iter().map(|file| file.moved_to.clone()));
                Ok(Repair::Done(set_aside, commit))
            }
            Err(error) => Ok(Repair::Blocked(error.to_string())),
        }
    }

    fn artifact_for(&self, journal: &Journal) -> Result<RagIndexArtifact, WikiError> {
        let build = |generation| -> Result<RagIndexArtifact, WikiError> {
            build_rag_index(&self.load_canonical_snapshot(generation)?).map_err(rag_error)
        };
        if let Journal::Valid(journal) = journal {
            return build(self.recovery_generation(journal)?);
        }
        let Some(base) = self.trusted_manifest() else {
            return build(1);
        };
        let candidate = build(base.generation)?;
        if candidate.manifest == base {
            return Ok(candidate);
        }
        build(next_generation(base.generation)?)
    }

    /// Refuse a link or another object that is not a plain file at any index path. Moving or
    /// replacing one is outside self-repair: it is not a file Hive wrote.
    pub(super) fn refuse_foreign_index(&self) -> Result<(), WikiError> {
        for relative in [
            RAG_DIRTY_RELATIVE,
            RAG_TRUST_RELATIVE,
            RAG_MANIFEST_RELATIVE,
            SHARED_INDEX_RELATIVE,
        ] {
            if let Some(error) = foreign_object(&self.root, Path::new(relative)) {
                return Err(error);
            }
        }
        Ok(())
    }

    /// The generation the trust record names, or `None` when that record is unusable.
    fn trusted_manifest(&self) -> Option<GenerationManifest> {
        self.load_manifest_repairable().ok().flatten()
    }

    pub(super) fn journal(&self) -> Journal {
        match self.file_state(RAG_DIRTY_RELATIVE, MAX_DIRTY_BYTES) {
            FileState::Missing => Journal::None,
            FileState::Bytes(bytes) => serde_json::from_slice::<PersistentDirtyState>(&bytes)
                .ok()
                .filter(|journal| validate_dirty_state(journal).is_ok())
                .map_or(Journal::Unreadable, Journal::Valid),
            FileState::Unreadable | FileState::Foreign(_) | FileState::Busy(_) => {
                Journal::Unreadable
            }
        }
    }

    /// Move an unreadable journal aside and build the index again before a new write. The
    /// journal can no longer say what it protected, and Markdown is the truth either way.
    pub(super) fn heal_unreadable_journal_locked(&self) -> Result<(), WikiError> {
        if !matches!(self.journal(), Journal::Unreadable) {
            return Ok(());
        }
        if self.load_registry_optional()?.is_none() {
            return self
                .set_aside(&[RAG_DIRTY_RELATIVE])
                .map(|_| ())
                .map_err(WikiError::Conflict);
        }
        match self.repair_locked()? {
            Repair::Done(..) => Ok(()),
            Repair::Blocked(reason) => Err(WikiError::Conflict(reason)),
        }
    }

    /// Move every damaged index file aside, without building anything.
    pub(super) fn set_aside_damaged_locked(&self) -> Result<Vec<SetAsideIndexFile>, String> {
        let survey = self.survey();
        match survey.busy {
            Some(reason) => Err(reason),
            None => self.set_aside(&survey.damaged),
        }
    }

    /// Find the damaged files. An intact file of another index schema is not damage: it still
    /// matches the trust record and is only replaced.
    fn survey(&self) -> Survey {
        let mut damaged = Vec::new();
        let mut busy = None;
        let mut read = |relative: &'static str, maximum| match self.file_state(relative, maximum) {
            FileState::Missing => None,
            FileState::Bytes(bytes) => Some(bytes),
            FileState::Unreadable => {
                damaged.push(relative);
                None
            }
            FileState::Busy(reason) => {
                busy.get_or_insert(reason);
                None
            }
            // The callers refuse these first; one that appears meanwhile blocks the repair.
            FileState::Foreign(error) => {
                busy.get_or_insert(error.to_string());
                None
            }
        };
        let journal_bytes = read(RAG_DIRTY_RELATIVE, MAX_DIRTY_BYTES);
        let trust = read(RAG_TRUST_RELATIVE, MAX_RAG_TRUST_BYTES);
        let manifest = read(RAG_MANIFEST_RELATIVE, MAX_MANIFEST_BYTES);
        let sqlite = read(SHARED_INDEX_RELATIVE, MAX_SERIALIZED_INDEX_BYTES);
        let journal = self.journal();
        if journal_bytes.is_some() && matches!(journal, Journal::Unreadable) {
            damaged.push(RAG_DIRTY_RELATIVE);
        }
        let binding = trust.as_deref().and_then(readable_binding);
        if trust.is_some() && binding.is_none() {
            damaged.push(RAG_TRUST_RELATIVE);
        }
        // An interrupted write leaves files of two generations; that is not damage.
        if !matches!(journal, Journal::Valid(_)) {
            let parsed = manifest
                .as_deref()
                .and_then(|bytes| parse_generation_manifest(bytes).ok());
            if let Some(bytes) = &manifest {
                let intact = binding.as_ref().map_or(parsed.is_some(), |binding| {
                    binding.manifest_digest == sha256_digest(bytes)
                });
                if !intact {
                    damaged.push(RAG_MANIFEST_RELATIVE);
                }
            }
            if let Some(bytes) = &sqlite {
                let expected = binding
                    .map(|binding| binding.sqlite_digest)
                    .or_else(|| parsed.map(|manifest| manifest.sqlite_digest));
                if expected != Some(sha256_digest(bytes)) {
                    damaged.push(SHARED_INDEX_RELATIVE);
                }
            }
        }
        Survey {
            journal,
            damaged,
            busy,
        }
    }

    fn file_state(&self, relative: &str, maximum: usize) -> FileState {
        let mut attempt = 0;
        loop {
            match read_state(&self.root, Path::new(relative), maximum) {
                FileState::Busy(_) if attempt < BUSY_RETRIES => {
                    attempt += 1;
                    std::thread::sleep(BUSY_WAIT);
                }
                state => return state,
            }
        }
    }

    /// Rename each regular file into the quarantine folder. Nothing is copied or followed, so
    /// an unreadable file moves as it is.
    fn set_aside(&self, relatives: &[&'static str]) -> Result<Vec<SetAsideIndexFile>, String> {
        relatives
            .iter()
            .filter_map(|relative| {
                quarantine(&self.root, Path::new(relative))
                    .map_err(|error| error.to_string())
                    .transpose()
            })
            .collect()
    }

    /// The state a remember plans on while the index files cannot be replaced.
    ///
    /// # Errors
    ///
    /// Returns an error when the trust record cannot be read.
    pub fn pending_index_base(&self) -> Result<StoreCommit, WikiError> {
        let base = self.load_manifest_repairable()?;
        let generation = base.as_ref().map_or(0, |manifest| manifest.generation);
        let generation = match self.journal() {
            Journal::Valid(journal) => generation.max(journal.target_generation),
            Journal::None | Journal::Unreadable => generation,
        };
        Ok(StoreCommit {
            changed_paths: Vec::new(),
            generation,
            manifest_digest: base
                .map_or_else(super::empty_manifest_digest, |base| base.logical_digest),
        })
    }

    /// [`Self::apply_remember_plans`] that keeps the facts when only the index files refuse to
    /// change: the Markdown is written and the journal stays, so a later command builds the
    /// index. The second value is the reason when the index is still pending.
    ///
    /// # Errors
    ///
    /// Same as [`Self::apply_remember_plans`], except for index files that cannot be replaced.
    pub fn apply_remember_plans_or_defer(
        &self,
        plans: &[RememberPlan],
    ) -> Result<(StoreCommit, Option<String>), WikiError> {
        const PENDING: &str = "an earlier fact is still waiting for the index";
        let _lock = crate::CapabilityKnowledgeLock::acquire(&self.root)?;
        self.refuse_foreign_index()?;
        let journal = self.journal();
        let writes = self.plan_remember_writes(plans)?;
        if !matches!(journal, Journal::None) {
            if writes.is_empty() {
                return Ok((self.pending_index_base()?, Some(PENDING.to_owned())));
            }
            return self
                .commit_without_index_locked(journal, &writes)
                .map(|commit| (commit, Some(PENDING.to_owned())));
        }
        if writes.is_empty() {
            return match self.current_commit() {
                Ok(commit) => Ok((commit, None)),
                Err(error) => Ok((self.pending_index_base()?, Some(error.to_string()))),
            };
        }
        let index_refused = Cell::new(false);
        match self.commit_tracked_canonical_writes_locked(writes.clone(), None, &index_refused) {
            Ok(commit) => Ok((commit, None)),
            Err(error) if index_refused.get() => self
                .commit_without_index_locked(self.journal(), &writes)
                .map(|commit| (commit, Some(error.to_string()))),
            Err(error) => Err(error),
        }
    }

    /// Write canonical files and leave a valid journal that names every one of them, merged
    /// with the files of earlier deferred writes.
    fn commit_without_index_locked(
        &self,
        journal: Journal,
        writes: &[(PathBuf, Vec<u8>)],
    ) -> Result<StoreCommit, WikiError> {
        let mut writes = writes.to_vec();
        writes.extend(self.shared_project_records(&writes)?);
        let writes = writes.as_slice();
        crate::left_out::clear_claim_places(
            &self.root,
            writes.iter().map(|(path, _)| path.as_path()),
        )?;
        let base = self.pending_index_base()?;
        let target = next_generation(base.generation)?;
        let mut dirty = self.dirty_state(target, writes)?;
        match journal {
            Journal::None => {}
            Journal::Unreadable => {
                self.set_aside(&[RAG_DIRTY_RELATIVE])
                    .map_err(WikiError::Conflict)?;
            }
            Journal::Valid(earlier) => {
                let (landed, pending) = self.journal_progress(&earlier)?;
                if pending.is_some() && (landed > 0 || !self.dirty_journal_is_abandoned()) {
                    return Err(WikiError::Verification(
                        "an interrupted knowledge write must finish before a new fact is recorded"
                            .to_owned(),
                    ));
                }
                dirty.base_generation = earlier.base_generation;
                dirty
                    .base_manifest_digest
                    .clone_from(&earlier.base_manifest_digest);
                if pending.is_none() {
                    let kept = earlier.entries.into_iter().filter(|entry| {
                        !writes
                            .iter()
                            .any(|(path, _)| path_to_locator(path) == entry.locator)
                    });
                    dirty.entries.extend(kept);
                    dirty.entries.sort();
                }
            }
        }
        validate_dirty_state(&dirty)?;
        let dirty_bytes = json_bytes(&dirty, "RAG dirty journal")?;
        let mut snapshots = std::iter::once(Path::new(RAG_DIRTY_RELATIVE))
            .chain(writes.iter().map(|(path, _)| path.as_path()))
            .map(|path| crate::CapabilityFileSnapshot::capture(&self.root, path))
            .collect::<Result<Vec<_>, _>>()?;
        let absent = super::absent_claim_directories(&self.root, writes)?;
        let result = crate::transactional_capability(&self.root, &mut snapshots, |snapshots| {
            snapshots[0].install_staged(&self.root, &dirty_bytes)?;
            let mut changed_paths = Vec::new();
            for (snapshot, (path, bytes)) in snapshots[1..].iter_mut().zip(writes) {
                let landed = if bytes.is_empty() {
                    snapshot.remove(&self.root)?
                } else {
                    snapshot.install_staged(&self.root, bytes)?
                };
                if landed {
                    changed_paths.push(path_to_locator(path));
                }
            }
            Ok(StoreCommit {
                changed_paths,
                generation: target,
                manifest_digest: base.manifest_digest.clone(),
            })
        });
        if result.is_err() {
            super::cleanup_absent_directories(&self.root, &absent)?;
        }
        result
    }

    /// Whether setup may use the published index as it is.
    pub(super) fn usable_commit(
        &self,
        registry: Option<&CollectionRegistry>,
    ) -> Option<StoreCommit> {
        (registry.is_some() && matches!(self.journal(), Journal::None))
            .then(|| self.current_commit().ok())
            .flatten()
    }
}

fn next_generation(generation: u64) -> Result<u64, WikiError> {
    generation
        .checked_add(1)
        .ok_or_else(|| WikiError::Conflict("RAG generation counter is exhausted".to_owned()))
}

fn readable_binding(bytes: &[u8]) -> Option<RagTrustBinding> {
    serde_json::from_slice::<RagTrustBinding>(bytes)
        .ok()
        .filter(|binding| {
            binding.schema_version == RAG_TRUST_SCHEMA_VERSION
                && binding.generation != 0
                && [
                    &binding.logical_digest,
                    &binding.sqlite_digest,
                    &binding.manifest_digest,
                ]
                .iter()
                .all(|digest| validate_prefixed_sha256("trusted digest", digest).is_ok())
                && json_bytes(binding, "RAG canonical trust binding")
                    .is_ok_and(|canonical| canonical == bytes)
        })
}

/// The refusal for a link, a folder or a linked parent folder at an index path.
fn foreign_object(root: &Dir, relative: &Path) -> Option<WikiError> {
    match crate::capability_parent(root, relative, false) {
        Err(error @ WikiError::Conflict(_)) => Some(error),
        Err(_) | Ok(None) => None,
        Ok(Some((parent, name))) => parent
            .symlink_metadata(&name)
            .is_ok_and(|metadata| !metadata.is_file())
            .then(|| {
                WikiError::Conflict(format!(
                    "{}: {}",
                    crate::FOREIGN_INDEX_MESSAGE,
                    relative.display()
                ))
            }),
    }
}

fn read_state(root: &Dir, relative: &Path, maximum: usize) -> FileState {
    if let Some(error) = foreign_object(root, relative) {
        return FileState::Foreign(error);
    }
    let (parent, name) = match crate::capability_parent(root, relative, false) {
        Ok(Some(found)) => found,
        Ok(None) => return FileState::Missing,
        Err(error) => return FileState::Busy(error.to_string()),
    };
    match read_regular(&parent, &name, maximum) {
        Ok(Some(bytes)) => FileState::Bytes(bytes),
        Ok(None) => FileState::Unreadable,
        Err(error) if error.kind() == io::ErrorKind::NotFound => FileState::Missing,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => FileState::Unreadable,
        Err(error) => FileState::Busy(format!("cannot read {}: {error}", relative.display())),
    }
}

/// The bytes of a file within the bound, or `None` for a larger one. Links are not followed.
fn read_regular(parent: &Dir, name: &OsStr, maximum: usize) -> io::Result<Option<Vec<u8>>> {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut bytes = Vec::new();
    parent
        .open_with(name, &options)?
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() <= maximum).then_some(bytes))
}

/// Move one regular derived file, never a link, to `.hive/quarantine/<date>/`, the folder `hive storage` already cleans
/// after its retention time. `None` when the file is gone.
pub(crate) fn quarantine(
    root: &Dir,
    relative: &Path,
) -> Result<Option<SetAsideIndexFile>, WikiError> {
    let Some((parent, name)) = crate::capability_parent(root, relative, false)? else {
        return Ok(None);
    };
    if let Some(error) = foreign_object(root, relative) {
        return Err(error);
    }
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let inner = relative.strip_prefix(".hive").unwrap_or(relative);
    let mut unique = name.clone();
    unique.push(crate::capability_temp_name("damaged"));
    let target = Path::new(QUARANTINE_RELATIVE)
        .join(hive_core::workspace::local_date_at(seconds, 0))
        .join(inner)
        .with_file_name(unique);
    let refused = |error: &io::Error| {
        WikiError::Conflict(format!("cannot move {}: {error}", relative.display()))
    };
    let (folder, file) = crate::capability_parent(root, &target, true)?
        .ok_or_else(|| WikiError::Io("quarantine folder disappeared".to_owned()))?;
    match parent.rename(&name, &folder, &file) {
        Ok(()) => Ok(Some(SetAsideIndexFile {
            path: path_to_locator(relative),
            moved_to: path_to_locator(&target),
        })),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(refused(&error)),
    }
}

#[cfg(test)]
#[path = "index_repair_tests.rs"]
mod tests;
