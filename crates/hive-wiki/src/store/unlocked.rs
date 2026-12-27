//! Consistent reads where this process may not create the knowledge lock (OV170-396).
//!
//! A host sandbox may allow reading the user root and refuse every write. The lock cannot be
//! taken there, so a read proves its own consistency instead:
//! - Every knowledge write puts the journal in place first and ends with a new generation in the
//!   trust record. When neither changed while the read ran and no journal was there, no write
//!   overlapped it.
//! - Hive replaces a file by moving the old one away and linking the new one, so a file may be
//!   absent for a moment. A failed read therefore counts only when no writer is alive.
//! - The `SQLite` file is read as bytes, checked against the digest in the trust record, and
//!   opened in memory. No WAL or shared-memory file takes part.
//!
//! An index that is damaged, missing or behind an interrupted write is built in memory from the
//! canonical Markdown. A process that may write keeps using the lock.
use super::{
    build_rag_index, rag_error, read_bounded_optional, CollectionRegistry, GenerationManifest,
    IndexReadiness, RagIndexArtifact, RagStore, StoreCommit, WikiError,
    COLLECTION_REGISTRY_RELATIVE, MAX_DIRTY_BYTES, MAX_RAG_TRUST_BYTES, MAX_REGISTRY_BYTES,
    RAG_DIRTY_RELATIVE, RAG_TRUST_RELATIVE,
};
use crate::rag::RagError;
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::OpenOptions;
use hive_core::write_access;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

const PAUSE: Duration = Duration::from_millis(10);
/// Names for the parts a command could not refresh.
pub(super) const INDEX: &str = "knowledge-index";
pub(super) const CATALOG: &str = "project-catalog";

/// An index that exists only in this process.
pub(super) struct MemoryIndex {
    artifact: RagIndexArtifact,
    registry: CollectionRegistry,
}

/// The files that every knowledge write changes, or why one could not be read.
type Mark = [Result<Option<Vec<u8>>, String>; 4];

/// Why this process may not write the knowledge folders of `user_root`, or `None` when it may or
/// when there is no such folder yet.
pub(crate) fn write_refusal(user_root: &Path) -> Option<String> {
    [".hive/index", ".hive"].iter().find_map(|relative| {
        let folder = user_root.join(relative);
        // A linked folder is refused by the ordinary path, which names it.
        hive_core::ensure_no_symlink_ancestors(user_root, &Path::new(relative).join("probe"))
            .ok()?;
        folder
            .is_dir()
            .then(|| write_access::refusal(&folder))
            .flatten()
            .map(|error| format!("{relative}: {error}"))
    })
}

impl RagStore {
    /// Whether this process may not write here. Asked once per store.
    pub(crate) fn read_only(&self) -> Option<&str> {
        self.refusal
            .get_or_init(|| write_refusal(&self.root_path))
            .as_deref()
    }

    /// Run a read of the published index: under the lock, or proven unchanged without it.
    pub(super) fn read_snapshot<T>(
        &self,
        operation: impl Fn(&[u8], &GenerationManifest, &CollectionRegistry) -> Result<T, RagError>,
    ) -> Result<T, WikiError> {
        if self.read_only().is_none() {
            return self.with_retrieval_snapshot(operation);
        }
        if let Some(memory) = self.memory.get() {
            return operation(
                &memory.artifact.sqlite_bytes,
                &memory.artifact.manifest,
                &memory.registry,
            )
            .map_err(rag_error);
        }
        self.unlocked(|| {
            self.preflight_initialized_snapshot()?;
            self.read_index(&operation)
        })
    }

    /// Repeat `read` until no knowledge write overlapped it, for as long as a lock is waited for.
    pub(crate) fn unlocked<T>(
        &self,
        read: impl Fn() -> Result<T, WikiError>,
    ) -> Result<T, WikiError> {
        let started = Instant::now();
        loop {
            let before = self.mark();
            let outcome = read();
            let clean = outcome.is_ok() && matches!(before[0], Ok(None));
            if (clean || !self.writer_is_alive()) && self.mark() == before {
                return outcome;
            }
            if started.elapsed() >= crate::LOCK_TIMEOUT {
                return Err(WikiError::Conflict(format!(
                    "{}; another Hive command kept changing the knowledge",
                    crate::LOCK_TIMEOUT_MESSAGE
                )));
            }
            std::thread::sleep(PAUSE);
        }
    }

    fn mark(&self) -> Mark {
        [
            (RAG_DIRTY_RELATIVE, MAX_DIRTY_BYTES),
            (RAG_TRUST_RELATIVE, MAX_RAG_TRUST_BYTES),
            (COLLECTION_REGISTRY_RELATIVE, MAX_REGISTRY_BYTES),
            (crate::shared::PROJECT_REGISTRY_RELATIVE, MAX_REGISTRY_BYTES),
        ]
        .map(|(relative, maximum)| {
            read_bounded_optional(&self.root, Path::new(relative), maximum, relative)
                .map_err(|error| error.to_string())
        })
    }

    /// Whether another process holds the knowledge lock. A writer has the lock file in place for
    /// its whole write; one left by a stopped process has no kernel lock on it.
    fn writer_is_alive(&self) -> bool {
        let Ok(Some((parent, name))) =
            crate::capability_parent(&self.root, Path::new(crate::LOCK_RELATIVE), false)
        else {
            return false;
        };
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        match parent.open_with(&name, &options) {
            Ok(file) => matches!(
                file.into_std().try_lock_shared(),
                Err(std::fs::TryLockError::WouldBlock)
            ),
            // Windows refuses to open a lock file that is just being deleted.
            Err(error) => cfg!(windows) && error.kind() != ErrorKind::NotFound,
        }
    }

    /// [`Self::ensure_index_ready`] without a write: an unusable index is built in memory.
    pub(super) fn ready_in_memory(&self) -> Result<IndexReadiness, WikiError> {
        self.refuse_foreign_index()?;
        if self.memory.get().is_some() || self.unlocked(|| self.load_registry_optional())?.is_none()
        {
            return Ok(IndexReadiness::Ready);
        }
        match self.unlocked(|| self.reject_journal().and_then(|()| self.current_commit())) {
            Ok(_) => return Ok(IndexReadiness::Ready),
            Err(error) if error.is_lock_timeout() => return Err(error),
            Err(_) => {}
        }
        let generation = self.pending_index_base()?.generation.max(1);
        let snapshot = self.unlocked(|| self.load_canonical_snapshot(generation))?;
        let artifact = build_rag_index(&snapshot).map_err(rag_error)?;
        let _ = self.memory.set(MemoryIndex {
            artifact,
            registry: snapshot.registry,
        });
        write_access::note_skipped(INDEX);
        Ok(IndexReadiness::Ready)
    }

    /// The commit that answers now, with nothing published.
    pub(super) fn commit_in_use(&self) -> Result<StoreCommit, WikiError> {
        match self.memory.get() {
            Some(memory) => Ok(StoreCommit {
                changed_paths: Vec::new(),
                generation: memory.artifact.manifest.generation,
                manifest_digest: memory.artifact.manifest.logical_digest.clone(),
            }),
            // The list of collections is right even while the index is not.
            None => self.current_commit().or_else(|_| self.pending_index_base()),
        }
    }
}
