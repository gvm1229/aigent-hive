//! Recover metadata CAS without mistaking a live writer for an abandoned claim.
//! This journal binds file bytes; it never authorizes setup execution.
use super::{
    abandon, history, valid_hash, ProgressStore, SetupError, SetupProgress, TargetBinding,
};
use crate::user_install::{
    backup, host_policy_mode, inspect_setup_write_claim, lock_setup_state,
    quarantine_setup_write_claim, read_user_setup_file, recover_user_setup_file,
    replace_user_setup_file, SetupWriteClaim,
};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LIMIT: u64 = 8192;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    schema_version: u8,
    binding: TargetBinding,
    path: String,
    before: String,
    after: String,
    before_mode: Option<u32>,
}

fn digest(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| "absent".into(), sha256_digest)
}

/// The state path a write record names, read leniently so a damaged record can still be
/// set aside together with its claim.
fn recorded_path(bytes: &[u8]) -> Option<PathBuf> {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()?
        .get("path")?
        .as_str()
        .map(PathBuf::from)
}

impl ProgressStore {
    fn intent_path(&self) -> PathBuf {
        Path::new(".hive/config/setup-progress/writes")
            .join(format!("{}.json", &self.binding.target_id[7..]))
    }

    fn validate_intent(&self, bytes: &[u8]) -> Result<Intent, SetupError> {
        let intent: Intent = serde_json::from_slice(bytes)
            .map_err(|_| SetupError::Verification("invalid setup state write record".into()))?;
        if intent.schema_version != 1
            || intent.binding != self.binding
            || !self.state_path(Path::new(&intent.path))
            || [&intent.before, &intent.after]
                .iter()
                .any(|hash| hash.as_str() != "absent" && !valid_hash(hash))
            || intent.before_mode.is_some_and(|mode| mode > 0o7777)
        {
            return Err(SetupError::Conflict(
                "setup state write scope or fingerprints changed".into(),
            ));
        }
        Ok(intent)
    }

    fn state_path(&self, relative: &Path) -> bool {
        relative == self.relative
            || (self.binding.scope == hive_core::preferences::PreferenceScope::User
                && relative == Path::new(super::monitor_review::PATH))
            || history::is_record_path(relative)
            || abandon::is_record_path(relative)
            || (self.binding.scope == hive_core::preferences::PreferenceScope::User
                && relative == Path::new(super::LEGACY_PROGRESS))
    }

    fn validate_state(&self, relative: &Path, bytes: &[u8]) -> Result<(), SetupError> {
        if relative == self.relative {
            let mut progress: SetupProgress = serde_yaml::from_slice(bytes)
                .map_err(|_| SetupError::Verification("invalid retained setup progress".into()))?;
            // The bytes an earlier Hive wrote use its names (OV170-374).
            super::use_current_names(self.binding.scope, &mut progress);
            self.validate(&progress)
        } else if relative == Path::new(super::LEGACY_PROGRESS)
            && self.binding.scope == hive_core::preferences::PreferenceScope::User
        {
            super::parse_progress_file(bytes).map(|_| ())
        } else if relative == Path::new(super::monitor_review::PATH) {
            super::monitor_review::validate_scope(self, bytes).map(|_| ())
        } else if abandon::is_record_path(relative) {
            abandon::validate_scope(self, relative, bytes)
        } else {
            history::validate_scope(self, relative, bytes)
        }
    }

    fn read_intent(&self) -> Result<Option<Vec<u8>>, SetupError> {
        let path = self.intent_path();
        let current =
            read_user_setup_file(&self.root, &path, LIMIT).map_err(SetupError::Conflict)?;
        if current.is_some() {
            return Ok(current);
        }
        let claim =
            inspect_setup_write_claim(&self.root, &path, LIMIT).map_err(SetupError::Conflict)?;
        Ok(claim.and_then(|claim| claim.before.or(claim.staged)))
    }

    pub(super) fn read_state(
        &self,
        relative: &Path,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, SetupError> {
        let current =
            read_user_setup_file(&self.root, relative, limit).map_err(SetupError::Conflict)?;
        let Some(claim) =
            inspect_setup_write_claim(&self.root, relative, limit).map_err(SetupError::Conflict)?
        else {
            return Ok(current);
        };
        match self.read_claimed(relative, current, &claim) {
            Ok(bytes) => Ok(bytes),
            Err(error) => self.reset_after_read(relative, limit, error),
        }
    }

    fn read_claimed(
        &self,
        relative: &Path,
        current: Option<Vec<u8>>,
        claim: &SetupWriteClaim,
    ) -> Result<Option<Vec<u8>>, SetupError> {
        let bytes = self.read_intent()?.ok_or_else(|| {
            SetupError::Conflict("setup state claim has no recovery record".into())
        })?;
        let intent = self.validate_intent(&bytes)?;
        if Path::new(&intent.path) != relative {
            return Err(SetupError::Conflict(
                "setup state claim differs from its recovery record".into(),
            ));
        }
        self.validate_claim(&intent, claim)?;
        let current_digest = digest(current.as_deref());
        if current_digest == intent.after || current_digest == intent.before {
            return Ok(current);
        }
        if current.is_none() && claim.before.is_some() {
            return Ok(claim.before.clone());
        }
        Err(SetupError::Conflict(
            "setup state changed during an interrupted write".into(),
        ))
    }

    /// A read found a claim it cannot trust. Without a live writer (the lease is free), the
    /// write is recovered or set aside (U4) and the published file is read again. A live
    /// writer keeps the original error.
    fn reset_after_read(
        &self,
        relative: &Path,
        limit: u64,
        error: SetupError,
    ) -> Result<Option<Vec<u8>>, SetupError> {
        let Ok(_lease) = lock_setup_state(&self.root, &self.binding.target_id[7..]) else {
            return Err(error);
        };
        self.recover_or_reset(Some(relative))?;
        read_user_setup_file(&self.root, relative, limit).map_err(SetupError::Conflict)
    }

    /// Under the caller's lease: finish an interrupted write, or set it aside when it cannot
    /// be finished. A claim left on `extra` without a write record is set aside too.
    fn recover_or_reset(&self, extra: Option<&Path>) -> Result<(), SetupError> {
        if let Err(error) = self.recover_state_write() {
            self.reset_interrupted_write(error.message())?;
        }
        if let Some(path) = extra {
            let moved =
                quarantine_setup_write_claim(&self.root, path, "claim without write record")
                    .map_err(SetupError::Conflict)?;
            self.remember_set_aside(moved);
        }
        Ok(())
    }

    /// Under the caller's lease: set aside a write that cannot be finished (upgrade contract
    /// U4). Its claim objects and the write record get a verified backup and move to
    /// `.hive/quarantine/`. The published file stays; `load()` checks it like any progress.
    pub(super) fn reset_interrupted_write(&self, reason: &str) -> Result<(), SetupError> {
        let journal = self.intent_path();
        let record = read_user_setup_file(&self.root, &journal, LIMIT)
            .ok()
            .flatten()
            .or_else(|| {
                inspect_setup_write_claim(&self.root, &journal, LIMIT)
                    .ok()
                    .flatten()
                    .and_then(|claim| claim.before.or(claim.staged))
            });
        let mut paths: Vec<PathBuf> = record
            .as_deref()
            .and_then(recorded_path)
            .filter(|path| self.state_path(path))
            .into_iter()
            .collect();
        paths.push(journal.clone());
        let mut moved = Vec::new();
        for path in &paths {
            moved.extend(
                quarantine_setup_write_claim(&self.root, path, reason)
                    .map_err(SetupError::Conflict)?,
            );
        }
        moved.extend(
            backup::quarantine(&self.root, &journal, "write_record", reason)
                .map_err(SetupError::Conflict)?,
        );
        self.remember_set_aside(moved);
        Ok(())
    }

    fn validate_claim(&self, intent: &Intent, claim: &SetupWriteClaim) -> Result<(), SetupError> {
        let path = Path::new(&intent.path);
        if let Some(before) = &claim.before {
            if sha256_digest(before) != intent.before || claim.before_mode != intent.before_mode {
                return Err(SetupError::Conflict("retained setup state changed".into()));
            }
            self.validate_state(path, before)?;
        }
        if let Some(staged) = &claim.staged {
            if sha256_digest(staged) != intent.after {
                return Err(SetupError::Conflict("staged setup state changed".into()));
            }
            self.validate_state(path, staged)?;
        }
        Ok(())
    }

    // The write record is only created or removed, never replaced in place.
    // A failed creation cannot precede a data write; a failed deletion follows settled data.
    fn recover_intent_file(&self) -> Result<(), SetupError> {
        let path = self.intent_path();
        let Some(claim) =
            inspect_setup_write_claim(&self.root, &path, LIMIT).map_err(SetupError::Conflict)?
        else {
            return Ok(());
        };
        let current =
            read_user_setup_file(&self.root, &path, LIMIT).map_err(SetupError::Conflict)?;
        if let Some(before) = &claim.before {
            self.validate_intent(before)?;
            if claim.staged.is_some() || current.as_ref().is_some_and(|value| value != before) {
                return Err(SetupError::Conflict(
                    "setup write record deletion changed".into(),
                ));
            }
            recover_user_setup_file(
                &self.root,
                &path,
                &sha256_digest(before),
                "absent",
                claim.before_mode,
            )
            .map_err(SetupError::Conflict)?;
        } else {
            let candidate = current.as_ref().or(claim.staged.as_ref());
            if let Some(bytes) = candidate {
                self.validate_intent(bytes)?;
            }
            if current
                .as_ref()
                .zip(claim.staged.as_ref())
                .is_some_and(|(a, b)| a != b)
            {
                return Err(SetupError::Conflict(
                    "setup write record publication changed".into(),
                ));
            }
            recover_user_setup_file(
                &self.root,
                &path,
                "absent",
                &digest(candidate.map(Vec::as_slice)),
                None,
            )
            .map_err(SetupError::Conflict)?;
        }
        Ok(())
    }

    fn recover_state_write(&self) -> Result<(), SetupError> {
        self.recover_intent_file()?;
        let journal = self.intent_path();
        let Some(bytes) =
            read_user_setup_file(&self.root, &journal, LIMIT).map_err(SetupError::Conflict)?
        else {
            return Ok(());
        };
        let intent = self.validate_intent(&bytes)?;
        let path = Path::new(&intent.path);
        let current = read_user_setup_file(&self.root, path, super::MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?;
        if let Some(current) = &current {
            self.validate_state(path, current)?;
            let hash = sha256_digest(current);
            let mode = host_policy_mode(&self.root, path).map_err(SetupError::Conflict)?;
            let installed_mode = crate::user_install::setup_file_mode(path);
            if !((hash == intent.before && mode == intent.before_mode)
                || (hash == intent.after && mode == installed_mode))
            {
                return Err(SetupError::Conflict(
                    "published setup state or permissions changed".into(),
                ));
            }
        }
        if let Some(claim) =
            inspect_setup_write_claim(&self.root, path, super::MAX_USER_SETUP_BYTES)
                .map_err(SetupError::Conflict)?
        {
            self.validate_claim(&intent, &claim)?;
            recover_user_setup_file(
                &self.root,
                path,
                &intent.before,
                &intent.after,
                intent.before_mode,
            )
            .map_err(SetupError::Conflict)?;
        } else if ![intent.before.as_str(), intent.after.as_str()]
            .contains(&digest(current.as_deref()).as_str())
        {
            return Err(SetupError::Conflict(
                "setup state no longer matches the write record".into(),
            ));
        }
        replace_user_setup_file(&self.root, &journal, Some(&bytes), None)
            .map_err(SetupError::Conflict)
    }

    pub(in crate::user_setup) fn recover_pending_state(&self) -> Result<(), SetupError> {
        self.verify_directory_binding()?;
        let path = self.intent_path();
        if read_user_setup_file(&self.root, &path, LIMIT)
            .map_err(SetupError::Conflict)?
            .is_none()
            && inspect_setup_write_claim(&self.root, &path, LIMIT)
                .map_err(SetupError::Conflict)?
                .is_none()
        {
            return Ok(());
        }
        let _lease = lock_setup_state(&self.root, &self.binding.target_id[7..])
            .map_err(SetupError::Conflict)?;
        self.recover_or_reset(None)
    }

    pub(super) fn write_state(
        &self,
        relative: &Path,
        expected: Option<&[u8]>,
        desired: Option<&[u8]>,
    ) -> Result<(), SetupError> {
        self.verify_directory_binding()?;
        if !self.state_path(relative) {
            return Err(SetupError::Conflict("unowned setup state path".into()));
        }
        for bytes in [expected, desired].into_iter().flatten() {
            self.validate_state(relative, bytes)?;
        }
        let _lease = lock_setup_state(&self.root, &self.binding.target_id[7..])
            .map_err(SetupError::Conflict)?;
        self.recover_or_reset(Some(relative))?;
        let current = read_user_setup_file(&self.root, relative, super::MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?;
        if current.as_deref() != expected
            || inspect_setup_write_claim(&self.root, relative, super::MAX_USER_SETUP_BYTES)
                .map_err(SetupError::Conflict)?
                .is_some()
        {
            return Err(SetupError::Conflict(
                "setup state changed before writing".into(),
            ));
        }
        let before_mode = if current.is_some() {
            host_policy_mode(&self.root, relative).map_err(SetupError::Conflict)?
        } else {
            None
        };
        let intent = Intent {
            schema_version: 1,
            binding: self.binding.clone(),
            path: relative.to_string_lossy().replace('\\', "/"),
            before: digest(expected),
            after: digest(desired),
            before_mode,
        };
        let bytes =
            serde_json::to_vec(&intent).map_err(|error| SetupError::Internal(error.to_string()))?;
        let journal = self.intent_path();
        replace_user_setup_file(&self.root, &journal, None, Some(&bytes))
            .map_err(SetupError::Conflict)?;
        replace_user_setup_file(&self.root, relative, expected, desired)
            .map_err(SetupError::Conflict)?;
        replace_user_setup_file(&self.root, &journal, Some(&bytes), None)
            .map_err(SetupError::Conflict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_install::{
        interrupt_setup_creation, interrupt_setup_remove, interrupt_setup_replace,
    };
    use serde_json::json;
    use std::fs;

    fn sample(store: &ProgressStore) -> SetupProgress {
        let progress = store
            .new_progress("user-language".into(), json!({"interface_language":"ko"}))
            .unwrap();
        store.save(&store.load().unwrap(), &progress).unwrap();
        progress
    }

    fn intent(
        store: &ProgressStore,
        relative: &Path,
        before: Option<&[u8]>,
        after: Option<&[u8]>,
    ) -> Vec<u8> {
        serde_json::to_vec(&Intent {
            schema_version: 1,
            binding: store.binding.clone(),
            path: relative.to_string_lossy().replace('\\', "/"),
            before: digest(before),
            after: digest(after),
            before_mode: if before.is_some() {
                host_policy_mode(&store.root, relative).unwrap()
            } else {
                None
            },
        })
        .unwrap()
    }

    fn arm(store: &ProgressStore, relative: &Path, before: &[u8], after: &[u8]) -> Vec<u8> {
        let bytes = intent(store, relative, Some(before), Some(after));
        replace_user_setup_file(&store.root, &store.intent_path(), None, Some(&bytes)).unwrap();
        bytes
    }

    #[test]
    fn interrupted_progress_reads_are_pure_and_explicit_recovery_keeps_published_answers() {
        for published in [false, true] {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let before_progress = sample(&store);
            let before = fs::read(root.path().join(&store.relative)).unwrap();
            let mut after_progress = before_progress.clone();
            after_progress.answers["interface_language"] = json!("en");
            let after = serde_yaml::to_string(&after_progress).unwrap().into_bytes();
            let journal = arm(&store, &store.relative, &before, &after);
            interrupt_setup_replace(&store.root, &store.relative, &before, &after, published);
            let expected = if published {
                &after_progress
            } else {
                &before_progress
            };
            assert_eq!(store.load().unwrap().progress.as_ref(), Some(expected));
            assert!(
                inspect_setup_write_claim(&store.root, &store.relative, 1_048_576)
                    .unwrap()
                    .is_some()
            );
            assert_eq!(
                fs::read(root.path().join(store.intent_path())).unwrap(),
                journal
            );
            store.recover_pending_state().unwrap();
            assert_eq!(store.load().unwrap().progress.as_ref(), Some(expected));
            assert!(
                inspect_setup_write_claim(&store.root, &store.relative, 1_048_576)
                    .unwrap()
                    .is_none()
            );
            assert!(!root.path().join(store.intent_path()).exists());
            store.save(&store.load().unwrap(), &after_progress).unwrap();
            assert_eq!(
                store.load().unwrap().progress.as_ref(),
                Some(&after_progress)
            );
        }
    }

    #[test]
    fn lifecycle_record_write_can_resume_before_and_after_publication() {
        for published in [false, true] {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = sample(&store);
            progress.phase = super::super::ProgressPhase::Applying;
            store.save(&store.load().unwrap(), &progress).unwrap();
            store.record_applying(&progress).unwrap();
            let path = PathBuf::from(format!(
                ".hive/history/lifecycle/{}.json",
                progress.operation_id
            ));
            let before = fs::read(root.path().join(&path)).unwrap();
            let mut value: serde_json::Value = serde_json::from_slice(&before).unwrap();
            value["phase"] = json!("recoverable-failure");
            let after = serde_json::to_vec(&value).unwrap();
            arm(&store, &path, &before, &after);
            interrupt_setup_replace(&store.root, &path, &before, &after, published);
            store.record_failure(&progress).unwrap();
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(root.path().join(&path)).unwrap()).unwrap();
            assert_eq!(saved["phase"], "recoverable-failure");
            assert!(!root.path().join(store.intent_path()).exists());
            store.record_applying(&progress).unwrap();
        }
    }

    #[test]
    fn the_write_record_itself_recovers_creation_and_deletion_without_changing_data() {
        for stage in ["empty", "staged", "published", "deleted"] {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            sample(&store);
            let original = fs::read(root.path().join(&store.relative)).unwrap();
            let journal = intent(&store, &store.relative, Some(&original), Some(&original));
            if stage == "deleted" {
                replace_user_setup_file(&store.root, &store.intent_path(), None, Some(&journal))
                    .unwrap();
                interrupt_setup_remove(&store.root, &store.intent_path(), &journal);
            } else {
                interrupt_setup_creation(
                    &store.root,
                    &store.intent_path(),
                    (stage != "empty").then_some(journal.as_slice()),
                    stage == "published",
                );
            }
            store.recover_pending_state().unwrap();
            assert_eq!(
                fs::read(root.path().join(&store.relative)).unwrap(),
                original
            );
            assert!(!root.path().join(store.intent_path()).exists());
            assert!(
                inspect_setup_write_claim(&store.root, &store.intent_path(), LIMIT)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn a_live_writer_blocks_recovery_and_changed_retained_bytes_are_set_aside() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        sample(&store);
        let before = fs::read(root.path().join(&store.relative)).unwrap();
        let journal = arm(&store, &store.relative, &before, &before);
        let lease = lock_setup_state(&store.root, &store.binding.target_id[7..]).unwrap();
        interrupt_setup_replace(&store.root, &store.relative, &before, &before, false);
        assert!(store.recover_pending_state().is_err());
        assert_eq!(
            fs::read(root.path().join(store.intent_path())).unwrap(),
            journal
        );
        drop(lease);
        store.recover_pending_state().unwrap();
        arm(&store, &store.relative, &before, &before);
        interrupt_setup_replace(&store.root, &store.relative, &before, &before, true);
        fs::write(root.path().join(&store.relative), b"changed externally").unwrap();
        // No live writer: the write and the changed file are set aside, never overwritten.
        let snapshot = store.load().unwrap();
        assert!(snapshot.progress.is_none());
        let fields: Vec<&str> = snapshot
            .quarantined
            .iter()
            .map(|item| item.field.as_str())
            .collect();
        assert!(fields.contains(&"write_record"), "{fields:?}");
        assert!(fields.contains(&"interrupted_write"), "{fields:?}");
        assert!(fields.contains(&"document"), "{fields:?}");
        let kept = snapshot
            .quarantined
            .iter()
            .find(|item| item.field == "document")
            .unwrap();
        assert_eq!(
            fs::read(root.path().join(&kept.moved_to)).unwrap(),
            b"changed externally"
        );
        assert!(!root.path().join(store.intent_path()).exists());
        assert!(
            inspect_setup_write_claim(&store.root, &store.relative, 1_048_576)
                .unwrap()
                .is_none()
        );
        store.recover_pending_state().unwrap();
    }

    #[test]
    fn invalid_write_scope_cannot_select_other_settings_and_the_record_is_set_aside() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        sample(&store);
        let original = fs::read(root.path().join(&store.relative)).unwrap();
        let bytes = intent(&store, &store.relative, Some(&original), Some(&original));
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value["path"] = json!(".codex/config.toml");
        let bytes = serde_json::to_vec(&value).unwrap();
        replace_user_setup_file(&store.root, &store.intent_path(), None, Some(&bytes)).unwrap();
        store.recover_pending_state().unwrap();
        assert!(!root.path().join(store.intent_path()).exists());
        assert!(!root.path().join(".codex").exists());
        assert_eq!(
            fs::read(root.path().join(&store.relative)).unwrap(),
            original
        );
        let snapshot = store.load().unwrap();
        assert!(snapshot.progress.is_some());
        let record = &snapshot.quarantined[0];
        assert_eq!(record.field, "write_record");
        assert_eq!(fs::read(root.path().join(&record.moved_to)).unwrap(), bytes);
        assert!(root.path().join(&record.backup).is_dir());
    }

    #[test]
    fn first_progress_creation_and_confirmed_clear_recover_without_resurrecting_answers() {
        for published in [false, true] {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let progress = store
                .new_progress("user-language".into(), json!({"interface_language":"ko"}))
                .unwrap();
            let bytes = serde_yaml::to_string(&progress).unwrap().into_bytes();
            let journal = intent(&store, &store.relative, None, Some(&bytes));
            replace_user_setup_file(&store.root, &store.intent_path(), None, Some(&journal))
                .unwrap();
            interrupt_setup_creation(&store.root, &store.relative, Some(&bytes), published);
            assert_eq!(store.load().unwrap().progress.is_some(), published);
            store.recover_pending_state().unwrap();
            assert_eq!(store.load().unwrap().progress.is_some(), published);
            if !published {
                store.save(&store.load().unwrap(), &progress).unwrap();
            }
            let journal = intent(&store, &store.relative, Some(&bytes), None);
            replace_user_setup_file(&store.root, &store.intent_path(), None, Some(&journal))
                .unwrap();
            interrupt_setup_remove(&store.root, &store.relative, &bytes);
            assert!(store.load().unwrap().progress.is_none());
            store.recover_pending_state().unwrap();
            assert!(store.load().unwrap().progress.is_none());
            assert!(!root.path().join(store.intent_path()).exists());
        }
    }

    #[test]
    fn changed_original_fingerprint_and_copied_scope_records_are_set_aside_with_evidence() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        sample(&store);
        let before = fs::read(root.path().join(&store.relative)).unwrap();
        let mut journal: serde_json::Value = serde_json::from_slice(&intent(
            &store,
            &store.relative,
            Some(&before),
            Some(&before),
        ))
        .unwrap();
        journal["before"] = json!(sha256_digest(b"changed source"));
        let bytes = serde_json::to_vec(&journal).unwrap();
        replace_user_setup_file(&store.root, &store.intent_path(), None, Some(&bytes)).unwrap();
        interrupt_setup_replace(&store.root, &store.relative, &before, &before, false);
        let snapshot = store.load().unwrap();
        assert!(
            inspect_setup_write_claim(&store.root, &store.relative, 1_048_576)
                .unwrap()
                .is_none()
        );
        // The retained original is kept as quarantined evidence with a verified backup.
        assert!(snapshot
            .quarantined
            .iter()
            .any(|item| item.field == "interrupted_write"
                && fs::read(root.path().join(&item.moved_to)).unwrap() == before));
        store.recover_pending_state().unwrap();

        let other = crate::test_tempdir();
        let other_store = ProgressStore::open(other.path(), None).unwrap();
        let other_progress = sample(&other_store);
        replace_user_setup_file(
            &other_store.root,
            &other_store.intent_path(),
            None,
            Some(&bytes),
        )
        .unwrap();
        other_store.recover_pending_state().unwrap();
        let snapshot = other_store.load().unwrap();
        assert_eq!(snapshot.progress, Some(other_progress));
        assert_eq!(snapshot.quarantined[0].field, "write_record");
        assert!(!other.path().join(other_store.intent_path()).exists());
    }

    #[test]
    fn user_completion_does_not_recover_or_block_on_a_different_projects_write() {
        let root = crate::test_tempdir();
        let target = crate::test_tempdir();
        let project = ProgressStore::open(root.path(), Some(target.path())).unwrap();
        let mut progress = project
            .new_progress("profile".into(), json!({"project_name":"other"}))
            .unwrap();
        progress.phase = super::super::ProgressPhase::Applying;
        project.save(&project.load().unwrap(), &progress).unwrap();
        project.record_applying(&progress).unwrap();
        project.record_completion(&progress).unwrap();
        let path = PathBuf::from(format!(
            ".hive/history/lifecycle/{}.json",
            progress.operation_id
        ));
        let before = fs::read(root.path().join(&path)).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&before).unwrap();
        value["completed_at_unix_nanos"] =
            json!(value["completed_at_unix_nanos"].as_u64().unwrap() + 1);
        let after = serde_json::to_vec(&value).unwrap();
        let journal = arm(&project, &path, &before, &after);
        interrupt_setup_replace(&project.root, &path, &before, &after, true);

        let user = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = sample(&user);
        progress.phase = super::super::ProgressPhase::Applying;
        user.save(&user.load().unwrap(), &progress).unwrap();
        user.record_applying(&progress).unwrap();
        user.record_completion(&progress).unwrap();
        assert_eq!(
            fs::read(root.path().join(project.intent_path())).unwrap(),
            journal
        );
        assert_eq!(fs::read(root.path().join(&path)).unwrap(), after);
        assert!(inspect_setup_write_claim(&project.root, &path, 1_048_576)
            .unwrap()
            .is_some());
        project.recover_pending_state().unwrap();
    }

    #[test]
    fn a_claim_without_its_write_record_is_set_aside_on_read() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = sample(&store);
        let before = fs::read(root.path().join(&store.relative)).unwrap();
        arm(&store, &store.relative, &before, &before);
        interrupt_setup_replace(&store.root, &store.relative, &before, &before, true);
        fs::remove_file(root.path().join(store.intent_path())).unwrap();
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.progress, Some(progress));
        assert!(snapshot
            .quarantined
            .iter()
            .all(|item| item.field == "interrupted_write"));
        assert!(!snapshot.quarantined.is_empty());
        assert!(
            inspect_setup_write_claim(&store.root, &store.relative, 1_048_576)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_damaged_lifecycle_record_retires_its_operation_with_evidence() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = sample(&store);
        progress.phase = super::super::ProgressPhase::Applying;
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        let path = root.path().join(format!(
            ".hive/history/lifecycle/{}.json",
            progress.operation_id
        ));
        assert!(!store.lifecycle_damaged(&progress));
        fs::write(&path, b"{damaged").unwrap();
        assert!(store.lifecycle_damaged(&progress));
        assert!(store.record_failure(&progress).is_err());
        store.record_retired_failure(&progress).unwrap();
        assert!(!path.exists());
        let report = store.load().unwrap();
        let item = &report.quarantined[0];
        assert_eq!(item.field, "document");
        assert_eq!(
            fs::read(root.path().join(&item.moved_to)).unwrap(),
            b"{damaged"
        );
    }

    // #407 결함 18 재현
    #[test]
    fn clear_after_an_interrupted_write_leaves_no_progress_to_resurrect() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let before_progress = sample(&store);
        let before = fs::read(root.path().join(&store.relative)).unwrap();
        let mut after_progress = before_progress.clone();
        after_progress.answers["interface_language"] = json!("en");
        let after = serde_yaml::to_string(&after_progress).unwrap().into_bytes();
        arm(&store, &store.relative, &before, &after);
        // Interrupted before publication: the published file is moved into the claim.
        interrupt_setup_replace(&store.root, &store.relative, &before, &after, false);
        assert!(!root.path().join(&store.relative).exists());
        // `hive setup --progress clear` (U8) must leave nothing to read back.
        store.clear_unchecked().unwrap();
        assert!(
            store.load().unwrap().progress.is_none(),
            "cleared progress came back from the interrupted write claim"
        );
        assert!(!root.path().join(store.intent_path()).exists());
    }
}
