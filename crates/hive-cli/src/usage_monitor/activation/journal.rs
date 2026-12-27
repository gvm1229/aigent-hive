//! Recoverable, scope-bound writes for one confirmed monitor activation.
use super::super::{error, serialize, AdapterError, Configuration, PinnedTarget, CONFIG, STATE};
use super::{digest, root_identity, Binding};
use crate::user_install::backup::{quarantine, Quarantined};
use crate::user_install::{
    host_policy_mode, inspect_setup_write_claim, read_user_setup_file, recover_user_setup_file,
    replace_user_setup_file, setup_file_mode,
};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(super) const PATH: &str = ".hive/config/setup-progress/monitor-activation.json";
const WRITE: &str = ".hive/config/setup-progress/monitor-activation-write.json";
const LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(in crate::usage_monitor) enum Phase {
    Prepared,
    BinaryStaged,
    Pausing,
    Stopped,
    StatePrepared,
    Configured,
    Registering,
    Registered,
    Starting,
    Checking,
    Complete,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::usage_monitor) struct Record {
    pub schema_version: u8,
    pub operation_id: String,
    pub approval: String,
    pub binding: Binding,
    pub desired: Configuration,
    pub previous_config: Option<Vec<u8>>,
    pub phase: Phase,
    pub started_at: u64,
    pub completed_at: Option<u64>,
    pub state_before_digest: Option<String>,
    pub prepared_state: Option<Vec<u8>>,
}

impl Record {
    pub fn unfinished(&self) -> bool {
        !matches!(self.phase, Phase::Complete | Phase::Cancelled)
    }
}

/// The saved activation without finishing an interrupted write. A record this build cannot read
/// counts as none: `enable` sets it aside.
pub(in crate::usage_monitor) fn peek(root: &PinnedTarget) -> Option<Record> {
    let store = Store {
        root,
        expected: None,
    };
    let bytes = store.read(PATH, LIMIT).ok().flatten()?;
    store.parse_record(&bytes).ok()
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WriteIntent {
    schema_version: u8,
    root_identity: String,
    disable_digest: String,
    path: String,
    before: String,
    after: String,
    before_mode: Option<u32>,
}

pub(super) struct Store<'a> {
    root: &'a PinnedTarget,
    expected: Option<Vec<u8>>,
}

impl<'a> Store<'a> {
    pub fn disabled_candidate(
        &self,
        record: &Record,
    ) -> Result<Option<Configuration>, AdapterError> {
        if self.read(CONFIG, 65536)?.is_some() {
            return Ok(None);
        }
        let Some(bytes) = self.read(WRITE, LIMIT)? else {
            return Ok(None);
        };
        let intent = self.parse_intent(&bytes)?;
        if intent.path != CONFIG
            || intent.disable_digest != record.binding.disable_digest
            || matches!(record.phase, Phase::Complete | Phase::Cancelled)
        {
            return Err(error(
                "missing monitor configuration has no matching unfinished write",
            ));
        }
        let mut candidate = None;
        if let Some(claim) =
            inspect_setup_write_claim(self.root.target_dir(), Path::new(CONFIG), LIMIT)
                .map_err(AdapterError::Conflict)?
        {
            if let Some(before) = claim.before.as_deref() {
                if digest(Some(before)) != intent.before || claim.before_mode != intent.before_mode
                {
                    return Err(error("retained monitor choice changed; preserved"));
                }
                self.validate_payload(CONFIG, before)?;
                candidate = Some(
                    serde_json::from_slice::<Configuration>(before)
                        .map_err(|_| error("invalid retained monitor choice"))?,
                );
            }
            if let Some(after) = claim.staged.as_deref() {
                if digest(Some(after)) != intent.after {
                    return Err(error("staged monitor choice changed; preserved"));
                }
                self.validate_payload(CONFIG, after)?;
                if candidate.is_none() {
                    candidate = Some(
                        serde_json::from_slice(after)
                            .map_err(|_| error("invalid staged monitor choice"))?,
                    );
                }
            }
        }
        let mut candidate = candidate.unwrap_or_else(|| record.desired.clone());
        candidate.enabled = false;
        self.root.verify_current()?;
        if self.read(CONFIG, 65536)?.is_some()
            || self.read(WRITE, LIMIT)?.as_deref() != Some(bytes.as_slice())
            || self.read(PATH, LIMIT)? != self.expected
        {
            return Err(error("monitor cancellation inputs changed; preserved"));
        }
        Ok(Some(candidate))
    }

    pub fn open_retiring(root: &'a PinnedTarget) -> Result<(Self, Option<Record>), AdapterError> {
        let mut store = Self {
            root,
            expected: None,
        };
        // Metadata recovery cannot publish CONFIG or STATE from a cancelled intent.
        store.recover_intent()?;
        if let Some(bytes) = store.read(WRITE, LIMIT)? {
            if store.parse_intent(&bytes)?.path == PATH {
                store.recover_write()?;
            }
        }
        store.expected = store.read(PATH, LIMIT)?;
        let record = store
            .expected
            .as_deref()
            .map(|bytes| store.parse_record(bytes))
            .transpose()?;
        Ok((store, record))
    }

    pub fn retire_write(&self, record: &Record, binding: &Binding) -> Result<(), AdapterError> {
        let Some(bytes) = self.read(WRITE, LIMIT)? else {
            for path in [CONFIG, STATE] {
                if inspect_setup_write_claim(self.root.target_dir(), Path::new(path), LIMIT)
                    .map_err(AdapterError::Conflict)?
                    .is_some()
                {
                    return Err(error("monitor claim has no bound write intent; preserved"));
                }
            }
            return Ok(());
        };
        let intent = self.parse_intent(&bytes)?;
        if !matches!(intent.path.as_str(), CONFIG | STATE)
            || intent.disable_digest != record.binding.disable_digest
            || binding.previous.enabled
            || !binding.previous.configured
        {
            return Err(error(
                "cancelled monitor write needs separate recovery; retained data preserved",
            ));
        }
        if let Some(claim) =
            inspect_setup_write_claim(self.root.target_dir(), Path::new(&intent.path), LIMIT)
                .map_err(AdapterError::Conflict)?
        {
            for retained in [claim.before.as_deref(), claim.staged.as_deref()]
                .into_iter()
                .flatten()
            {
                self.validate_payload(&intent.path, retained)?;
            }
        }
        self.root.verify_current()?;
        if intent.path == CONFIG {
            crate::user_install::retire_monitor_config_claim(
                self.root.target_dir(),
                &record.operation_id,
                &intent.before,
                &intent.after,
                intent.before_mode,
                &binding.previous.config_digest,
                &bytes,
            )
            .map_err(AdapterError::Conflict)?;
        } else {
            let state_digest = digest(self.read(STATE, 65536)?.as_deref());
            crate::user_install::retire_monitor_state_claim(
                self.root.target_dir(),
                &record.operation_id,
                &intent.before,
                &intent.after,
                intent.before_mode,
                &state_digest,
                &bytes,
            )
            .map_err(AdapterError::Conflict)?;
        }
        if digest(self.read(CONFIG, 65536)?.as_deref()) != binding.previous.config_digest
            || self.disable_digest()? != binding.disable_digest
        {
            return Err(error(
                "monitor disable changed during write retirement; preserved",
            ));
        }
        replace_user_setup_file(self.root.target_dir(), Path::new(WRITE), Some(&bytes), None)
            .map_err(AdapterError::Conflict)
    }

    pub fn open(root: &'a PinnedTarget) -> Result<(Self, Option<Record>), AdapterError> {
        let mut store = Self {
            root,
            expected: None,
        };
        store.recover_write()?;
        store.expected = store.read(PATH, LIMIT)?;
        let record = store
            .expected
            .as_deref()
            .map(|bytes| store.parse_record(bytes))
            .transpose()?;
        Ok((store, record))
    }

    fn read(&self, path: &str, limit: u64) -> Result<Option<Vec<u8>>, AdapterError> {
        read_user_setup_file(self.root.target_dir(), Path::new(path), limit)
            .map_err(AdapterError::Conflict)
    }

    fn parse_record(&self, bytes: &[u8]) -> Result<Record, AdapterError> {
        let record: Record = serde_json::from_slice(bytes)
            .map_err(|_| error("invalid monitor activation record"))?;
        if record.schema_version != 1
            || record.operation_id.len() != 64
            || !record
                .operation_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !crate::is_sha256_digest(&record.approval)
            || record.binding.root_identity_digest != root_identity(self.root)?
            || digest(record.previous_config.as_deref()) != record.binding.previous.config_digest
            || record.binding.previous.configured != record.previous_config.is_some()
            || record.binding.previous.enabled
            || !record.desired.enabled
            || record.desired.schema_version != 1
            || !valid_digest(&record.binding.disable_digest)
            || !crate::is_sha256_digest(&record.desired.executable_digest)
            || record
                .state_before_digest
                .as_ref()
                .is_some_and(|hash| !valid_digest(hash))
            || record
                .prepared_state
                .as_ref()
                .is_some_and(|bytes| bytes.len() > 65536)
        {
            return Err(error("monitor activation record scope or payload changed"));
        }
        super::super::upgrade::authenticate_ownership(
            self.root,
            &record.desired,
            &super::super::monitor_task_name(&super::super::monitor_root_path(
                self.root.requested_path(),
            )?),
        )?;
        if let Some(bytes) = &record.previous_config {
            let previous: Configuration = serde_json::from_slice(bytes)
                .map_err(|_| error("invalid previous monitor configuration"))?;
            super::super::upgrade::authenticate_ownership(
                self.root,
                &previous,
                &record.desired.task_name,
            )?;
            if previous.enabled {
                return Err(error("activation cannot replace an enabled selection"));
            }
        }
        if let Some(bytes) = &record.prepared_state {
            let mut state: super::super::MonitorState = serde_json::from_slice(bytes)
                .map_err(|_| error("invalid prepared monitor state"))?;
            state.migrate()?;
        }
        Ok(record)
    }

    pub fn save(&mut self, record: &Record) -> Result<(), AdapterError> {
        let bytes = serialize(record)?;
        self.parse_record(&bytes)?;
        if bytes.len()
            > usize::try_from(LIMIT).expect("activation record limit fits supported targets")
        {
            return Err(error("monitor activation record exceeds its limit"));
        }
        self.write_bound(
            PATH,
            self.expected.as_deref(),
            &bytes,
            &record.binding.disable_digest,
        )?;
        self.expected = Some(bytes);
        Ok(())
    }

    pub fn publish(
        &self,
        path: &str,
        before: Option<&[u8]>,
        after: &[u8],
        record: &Record,
    ) -> Result<(), AdapterError> {
        if !matches!(path, CONFIG | STATE) || after.len() > 65536 {
            return Err(error("monitor activation write escaped its scope"));
        }
        self.write_bound(path, before, after, &record.binding.disable_digest)
    }

    fn parse_intent(&self, bytes: &[u8]) -> Result<WriteIntent, AdapterError> {
        let intent: WriteIntent = serde_json::from_slice(bytes)
            .map_err(|_| error("invalid monitor activation write intent"))?;
        if intent.schema_version != 1
            || intent.root_identity != root_identity(self.root)?
            || !matches!(intent.path.as_str(), PATH | CONFIG | STATE)
            || !valid_digest(&intent.before)
            || !valid_digest(&intent.after)
            || !valid_digest(&intent.disable_digest)
            || intent.before_mode.is_some_and(|mode| mode > 0o7777)
        {
            return Err(error("monitor activation write intent changed"));
        }
        Ok(intent)
    }

    fn recover_intent(&self) -> Result<(), AdapterError> {
        let path = Path::new(WRITE);
        let Some(claim) = inspect_setup_write_claim(self.root.target_dir(), path, LIMIT)
            .map_err(AdapterError::Conflict)?
        else {
            return Ok(());
        };
        let current = self.read(WRITE, LIMIT)?;
        if let Some(before) = &claim.before {
            self.parse_intent(before)?;
            if claim.staged.is_some() || current.as_ref().is_some_and(|value| value != before) {
                return Err(error("monitor write intent removal changed"));
            }
            recover_user_setup_file(
                self.root.target_dir(),
                path,
                &sha256_digest(before),
                "absent",
                claim.before_mode,
            )
            .map_err(AdapterError::Conflict)?;
        } else {
            let candidate = current.as_ref().or(claim.staged.as_ref());
            if let Some(bytes) = candidate {
                self.parse_intent(bytes)?;
            }
            if current
                .as_ref()
                .zip(claim.staged.as_ref())
                .is_some_and(|(a, b)| a != b)
            {
                return Err(error("monitor write intent publication changed"));
            }
            recover_user_setup_file(
                self.root.target_dir(),
                path,
                "absent",
                &digest(candidate.map(Vec::as_slice)),
                None,
            )
            .map_err(AdapterError::Conflict)?;
        }
        Ok(())
    }

    fn recover_write(&self) -> Result<(), AdapterError> {
        self.recover_intent()?;
        let Some(bytes) = self.read(WRITE, LIMIT)? else {
            return Ok(());
        };
        let intent = self.parse_intent(&bytes)?;
        if intent.path != PATH
            && (self.disable_digest()? != intent.disable_digest
                || super::super::usage_policy_disabled(self.root)?)
        {
            return Err(error("a newer disable selection prevents activation write recovery; retained data preserved"));
        }
        let path = Path::new(&intent.path);
        let current = self.read(&intent.path, LIMIT)?;
        if let Some(value) = &current {
            self.validate_payload(&intent.path, value)?;
            let hash = sha256_digest(value);
            let mode =
                host_policy_mode(self.root.target_dir(), path).map_err(AdapterError::Conflict)?;
            if !((hash == intent.before && mode == intent.before_mode)
                || (hash == intent.after && mode == setup_file_mode(path)))
            {
                return Err(error("monitor activation data changed during recovery"));
            }
        }
        if let Some(claim) = inspect_setup_write_claim(self.root.target_dir(), path, LIMIT)
            .map_err(AdapterError::Conflict)?
        {
            if let Some(before) = &claim.before {
                if sha256_digest(before) != intent.before || claim.before_mode != intent.before_mode
                {
                    return Err(error("retained monitor data changed"));
                }
                self.validate_payload(&intent.path, before)?;
            }
            if let Some(after) = &claim.staged {
                if sha256_digest(after) != intent.after {
                    return Err(error("staged monitor data changed"));
                }
                self.validate_payload(&intent.path, after)?;
            }
            recover_user_setup_file(
                self.root.target_dir(),
                path,
                &intent.before,
                &intent.after,
                intent.before_mode,
            )
            .map_err(AdapterError::Conflict)?;
        } else if ![intent.before.as_str(), intent.after.as_str()]
            .contains(&digest(current.as_deref()).as_str())
        {
            return Err(error("monitor activation write no longer matches"));
        }
        replace_user_setup_file(self.root.target_dir(), Path::new(WRITE), Some(&bytes), None)
            .map_err(AdapterError::Conflict)
    }

    fn validate_payload(&self, path: &str, bytes: &[u8]) -> Result<(), AdapterError> {
        if path == PATH {
            self.parse_record(bytes).map(|_| ())
        } else if path == CONFIG {
            let config: Configuration = serde_json::from_slice(bytes)
                .map_err(|_| error("invalid retained monitor configuration"))?;
            super::super::upgrade::authenticate_ownership(
                self.root,
                &config,
                &super::super::monitor_task_name(&super::super::monitor_root_path(
                    self.root.requested_path(),
                )?),
            )
        } else {
            let mut state: super::super::MonitorState = serde_json::from_slice(bytes)
                .map_err(|_| error("invalid retained monitor state"))?;
            state.migrate()
        }
    }

    pub fn disable_digest(&self) -> Result<String, AdapterError> {
        Ok(digest(
            self.read(super::super::transition::JOURNAL, 65536)?
                .as_deref(),
        ))
    }

    fn write_bound(
        &self,
        path: &str,
        before: Option<&[u8]>,
        after: &[u8],
        disable: &str,
    ) -> Result<(), AdapterError> {
        self.root.verify_current()?;
        self.validate_payload(path, after)?;
        if path != PATH && self.disable_digest()? != disable {
            return Err(error("monitor selection changed before activation write"));
        }
        let relative = Path::new(path);
        let mode = before
            .map(|_| host_policy_mode(self.root.target_dir(), relative))
            .transpose()
            .map_err(AdapterError::Conflict)?
            .flatten();
        if before.is_some() && mode != setup_file_mode(relative) {
            return Err(error(
                "monitor file permissions differ; existing permissions preserved",
            ));
        }
        let intent = WriteIntent {
            schema_version: 1,
            root_identity: root_identity(self.root)?,
            disable_digest: disable.into(),
            path: path.into(),
            before: digest(before),
            after: sha256_digest(after),
            before_mode: mode,
        };
        let encoded = serialize(&intent)?;
        replace_user_setup_file(
            self.root.target_dir(),
            Path::new(WRITE),
            None,
            Some(&encoded),
        )
        .map_err(AdapterError::Conflict)?;
        replace_user_setup_file(self.root.target_dir(), relative, before, Some(after))
            .map_err(AdapterError::Conflict)?;
        replace_user_setup_file(
            self.root.target_dir(),
            Path::new(WRITE),
            Some(&encoded),
            None,
        )
        .map_err(AdapterError::Conflict)
    }
}

/// Upgrade contract U4: activation records this build cannot read (an older Hive bound them to
/// another root identity, or they are damaged) never block turning the monitor on, off or
/// removing it. Each gets a verified backup and moves to `.hive/quarantine/`; its consent is
/// never reused. The caller holds `control.lock`.
///
/// Nothing moves while an interrupted write of the monitor's own files is open: those files may
/// be half written, so the normal checks keep refusing. A record that cannot be moved stays in
/// place for the same reason.
pub(super) fn set_aside_unreadable(root: &PinnedTarget) -> Vec<Quarantined> {
    let store = Store {
        root,
        expected: None,
    };
    let (Ok(record), Ok(intent)) = (store.read(PATH, LIMIT), store.read(WRITE, LIMIT)) else {
        return Vec::new();
    };
    let record_failure = record
        .as_deref()
        .and_then(|bytes| store.parse_record(bytes).err());
    let intent_failure = intent
        .as_deref()
        .and_then(|bytes| store.parse_intent(bytes).err());
    if record_failure.is_none() && intent_failure.is_none() {
        return Vec::new();
    }
    // The two record files themselves are the only writes that may be discarded.
    let open_elsewhere = intent.as_deref().is_some_and(|bytes| {
        serde_json::from_slice::<serde_json::Value>(bytes)
            .is_ok_and(|value| value["path"].as_str().is_some_and(|path| path != PATH))
    });
    let claimed = [CONFIG, STATE, PATH, WRITE].iter().any(|path| {
        !matches!(
            inspect_setup_write_claim(root.target_dir(), Path::new(path), LIMIT),
            Ok(None)
        )
    });
    if open_elsewhere || claimed {
        return Vec::new();
    }
    let reason = record_failure
        .as_ref()
        .or(intent_failure.as_ref())
        .map_or(
            "unreadable monitor activation record",
            AdapterError::message,
        )
        .to_owned();
    // The write record goes first: it names the activation record's bytes.
    let mut paths = Vec::new();
    if intent.is_some() {
        paths.push(WRITE);
    }
    if record_failure.is_some() {
        paths.push(PATH);
    }
    let mut moved = Vec::new();
    for path in paths {
        match quarantine(
            root.target_dir(),
            Path::new(path),
            "monitor_activation",
            &reason,
        ) {
            Ok(item) => moved.extend(item),
            Err(_) => break,
        }
    }
    moved
}

fn valid_digest(value: &str) -> bool {
    value == "absent" || crate::is_sha256_digest(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn record(root: &PinnedTarget, approval: String) -> Record {
        Record {
            schema_version: 1,
            operation_id: "a".repeat(64),
            approval,
            binding: Binding::capture(root).unwrap(),
            desired: super::super::super::configuration(root.requested_path()).unwrap(),
            previous_config: None,
            phase: Phase::Prepared,
            started_at: 1,
            completed_at: None,
            state_before_digest: None,
            prepared_state: None,
        }
    }
    fn intent(root: &PinnedTarget, path: &str, before: Option<&[u8]>, after: &[u8]) -> WriteIntent {
        WriteIntent {
            schema_version: 1,
            root_identity: root_identity(root).unwrap(),
            disable_digest: "absent".into(),
            path: path.into(),
            before: digest(before),
            after: sha256_digest(after),
            before_mode: before
                .and_then(|_| host_policy_mode(root.target_dir(), Path::new(path)).unwrap()),
        }
    }
    fn save_intent(root: &PinnedTarget, intent: &WriteIntent) {
        replace_user_setup_file(
            root.target_dir(),
            Path::new(WRITE),
            None,
            Some(&serialize(intent).unwrap()),
        )
        .unwrap();
    }

    #[test]
    fn activation_record_recovers_a_claimed_or_published_phase_without_other_writes() {
        for published in [false, true] {
            let (temp, root, approval) = super::super::runner::tests::fixture();
            let (mut store, _) = Store::open(&root).unwrap();
            let mut record = record(&root, approval);
            store.save(&record).unwrap();
            let before = root
                .read_required(Path::new(PATH), usize::try_from(LIMIT).unwrap())
                .unwrap();
            record.phase = Phase::BinaryStaged;
            let after = serialize(&record).unwrap();
            save_intent(&root, &intent(&root, PATH, Some(&before), &after));
            crate::user_install::interrupt_setup_replace(
                root.target_dir(),
                Path::new(PATH),
                &before,
                &after,
                published,
            );
            let (_, restored) = Store::open(&root).unwrap();
            assert_eq!(
                restored.unwrap().phase,
                if published {
                    Phase::BinaryStaged
                } else {
                    Phase::Prepared
                }
            );
            assert!(!temp.path().join(WRITE).exists());
            assert!(!temp.path().join(CONFIG).exists());
            assert!(!temp.path().join(STATE).exists());
            assert!(
                inspect_setup_write_claim(root.target_dir(), Path::new(PATH), LIMIT)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn a_later_disable_never_rolls_a_retained_active_configuration_forward() {
        let (_temp, root, approval) = super::super::runner::tests::fixture();
        let (mut store, _) = Store::open(&root).unwrap();
        let record = record(&root, approval);
        store.save(&record).unwrap();
        let mut inactive = record.desired.clone();
        inactive.enabled = false;
        let before = serialize(&inactive).unwrap();
        let after = serialize(&record.desired).unwrap();
        replace_user_setup_file(root.target_dir(), Path::new(CONFIG), None, Some(&before)).unwrap();
        save_intent(&root, &intent(&root, CONFIG, Some(&before), &after));
        crate::user_install::interrupt_setup_replace(
            root.target_dir(),
            Path::new(CONFIG),
            &before,
            &after,
            true,
        );
        super::super::super::transition::quiesce(
            &root,
            |_, _| Ok(json!({"removed":true})),
            Duration::ZERO,
            None,
        )
        .unwrap();
        let off = root.read_required(Path::new(CONFIG), 65536).unwrap();
        let marker = root
            .read_required(Path::new(super::super::super::transition::JOURNAL), 65536)
            .unwrap();
        assert!(Store::open(&root).is_err());
        assert_eq!(root.read_required(Path::new(CONFIG), 65536).unwrap(), off);
        assert_eq!(
            root.read_required(Path::new(super::super::super::transition::JOURNAL), 65536)
                .unwrap(),
            marker
        );
        assert!(
            inspect_setup_write_claim(root.target_dir(), Path::new(CONFIG), LIMIT)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn explicit_disable_archives_published_config_claim_and_allows_a_new_consent() {
        let (_temp, root, approval) = super::super::runner::tests::fixture();
        let (mut store, _) = Store::open(&root).unwrap();
        let record = record(&root, approval.clone());
        store.save(&record).unwrap();
        let mut inactive = record.desired.clone();
        inactive.enabled = false;
        let before = serialize(&inactive).unwrap();
        let after = serialize(&record.desired).unwrap();
        replace_user_setup_file(root.target_dir(), Path::new(CONFIG), None, Some(&before)).unwrap();
        save_intent(&root, &intent(&root, CONFIG, Some(&before), &after));
        crate::user_install::interrupt_setup_replace(
            root.target_dir(),
            Path::new(CONFIG),
            &before,
            &after,
            true,
        );
        let result = super::super::super::transition::disable(
            &root,
            |_, _| Ok(serde_json::json!({"removed":true})),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(result["activation_retirement"], "cancelled");
        assert_eq!(
            root.read_required(Path::new(CONFIG), 65536).unwrap(),
            before
        );
        assert_eq!(
            Store::open(&root).unwrap().1.unwrap().phase,
            Phase::Cancelled
        );
        assert!(
            inspect_setup_write_claim(root.target_dir(), Path::new(CONFIG), LIMIT)
                .unwrap()
                .is_none()
        );
        assert!(root
            .read_optional(Path::new(WRITE), 1024 * 1024)
            .unwrap()
            .is_none());
        let archive = format!(
            ".hive/config/setup-progress/cancelled-monitor/{}/config-claim/claimed.bin",
            record.operation_id
        );
        assert_eq!(
            root.read_required(Path::new(&archive), 65536).unwrap(),
            before
        );
        let again = super::super::super::transition::disable(
            &root,
            |_, _| Ok(serde_json::json!({"removed":true})),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(again["activation_retirement"], "not-needed");
        assert_eq!(
            root.read_required(Path::new(&archive), 65536).unwrap(),
            before
        );
        let fresh = super::super::super::preview(root.requested_path()).unwrap()["preview_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_ne!(fresh, approval);
        let result = super::super::runner::tests::activate_fixture(&root, &fresh).unwrap();
        assert_eq!(result["activation"], "verified");
    }

    #[test]
    fn explicit_disable_preserves_changed_claims_and_foreign_archives_as_pending() {
        for tamper in [true, false] {
            let (_temp, root, approval) = super::super::runner::tests::fixture();
            let (mut store, _) = Store::open(&root).unwrap();
            let record = record(&root, approval);
            store.save(&record).unwrap();
            let mut inactive = record.desired.clone();
            inactive.enabled = false;
            let before = serialize(&inactive).unwrap();
            let after = serialize(&record.desired).unwrap();
            replace_user_setup_file(root.target_dir(), Path::new(CONFIG), None, Some(&before))
                .unwrap();
            save_intent(&root, &intent(&root, CONFIG, Some(&before), &after));
            crate::user_install::interrupt_setup_replace(
                root.target_dir(),
                Path::new(CONFIG),
                &before,
                &after,
                true,
            );
            if tamper {
                let path =
                    root.requested_path()
                        .join(crate::user_install::retained_setup_path_for_test(
                            Path::new(CONFIG),
                        ));
                std::fs::write(path, b"outside change").unwrap();
            } else {
                let path = format!(
                    ".hive/config/setup-progress/cancelled-monitor/{}/write.json",
                    record.operation_id
                );
                replace_user_setup_file(
                    root.target_dir(),
                    Path::new(&path),
                    None,
                    Some(b"outside archive"),
                )
                .unwrap();
            }
            let result = super::super::super::transition::disable(
                &root,
                |_, _| Ok(serde_json::json!({"removed":true})),
                std::time::Duration::ZERO,
            )
            .unwrap();
            assert_eq!(result["activation_retirement"], "pending");
            assert_eq!(
                root.read_required(Path::new(CONFIG), 65536).unwrap(),
                before
            );
            assert!(root
                .read_optional(Path::new(WRITE), 1024 * 1024)
                .unwrap()
                .is_some());
            assert!(
                inspect_setup_write_claim(root.target_dir(), Path::new(CONFIG), LIMIT)
                    .unwrap()
                    .is_some()
            );
        }
    }

    #[test]
    fn missing_config_explicit_disable_restores_owned_choice_and_preserves_history() {
        let (_temp, root, approval) = super::super::runner::tests::fixture();
        let (mut store, _) = Store::open(&root).unwrap();
        let record = record(&root, approval);
        store.save(&record).unwrap();
        let mut inactive = record.desired.clone();
        inactive.enabled = false;
        let before = serialize(&inactive).unwrap();
        let after = serialize(&record.desired).unwrap();
        replace_user_setup_file(root.target_dir(), Path::new(CONFIG), None, Some(&before)).unwrap();
        save_intent(&root, &intent(&root, CONFIG, Some(&before), &after));
        crate::user_install::interrupt_setup_replace(
            root.target_dir(),
            Path::new(CONFIG),
            &before,
            &after,
            false,
        );
        super::super::super::write(
            &root,
            STATE,
            &serde_json::json!({"private_history":"preserve exact bytes"}),
        )
        .unwrap();
        let history = root.read_required(Path::new(STATE), 65536).unwrap();
        assert!(super::super::super::transition::selection(&root).is_err());
        let result = super::super::super::transition::disable(
            &root,
            |request, _| {
                assert_eq!(request["operation"], "unregister");
                Ok(serde_json::json!({"removed":true}))
            },
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(result["activation_retirement"], "cancelled");
        assert_eq!(
            root.read_required(Path::new(CONFIG), 65536).unwrap(),
            before
        );
        assert_eq!(
            root.read_required(Path::new(STATE), 65536).unwrap(),
            history
        );
        assert_eq!(
            Store::open(&root).unwrap().1.unwrap().phase,
            Phase::Cancelled
        );
    }

    #[test]
    fn missing_config_explicit_disable_can_cancel_an_unpublished_creation() {
        let (_temp, root, approval) = super::super::runner::tests::fixture();
        let (mut store, _) = Store::open(&root).unwrap();
        let record = record(&root, approval);
        store.save(&record).unwrap();
        let after = serialize(&record.desired).unwrap();
        save_intent(&root, &intent(&root, CONFIG, None, &after));
        crate::user_install::interrupt_setup_creation(
            root.target_dir(),
            Path::new(CONFIG),
            Some(&after),
            false,
        );
        assert!(root
            .read_optional(Path::new(CONFIG), 65536)
            .unwrap()
            .is_none());
        let result = super::super::super::transition::disable(
            &root,
            |_, _| Ok(serde_json::json!({"removed":true})),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(result["activation_retirement"], "cancelled");
        let config: Configuration = super::super::super::load(&root, CONFIG).unwrap().unwrap();
        assert!(!config.enabled);
        let archived = format!(
            ".hive/config/setup-progress/cancelled-monitor/{}/config-claim/replacement.bin",
            record.operation_id
        );
        assert_eq!(
            root.read_required(Path::new(&archived), 65536).unwrap(),
            after
        );
    }

    #[test]
    fn missing_config_changed_claim_is_not_used_for_restore() {
        let (_temp, root, approval) = super::super::runner::tests::fixture();
        let (mut store, _) = Store::open(&root).unwrap();
        let record = record(&root, approval);
        store.save(&record).unwrap();
        let mut inactive = record.desired.clone();
        inactive.enabled = false;
        let before = serialize(&inactive).unwrap();
        let after = serialize(&record.desired).unwrap();
        replace_user_setup_file(root.target_dir(), Path::new(CONFIG), None, Some(&before)).unwrap();
        save_intent(&root, &intent(&root, CONFIG, Some(&before), &after));
        crate::user_install::interrupt_setup_replace(
            root.target_dir(),
            Path::new(CONFIG),
            &before,
            &after,
            false,
        );
        let path = root
            .requested_path()
            .join(crate::user_install::retained_setup_path_for_test(
                Path::new(CONFIG),
            ));
        std::fs::write(&path, b"outside change").unwrap();
        assert!(super::super::super::transition::disable(
            &root,
            |_, _| panic!("unverified task control"),
            std::time::Duration::ZERO
        )
        .is_err());
        assert!(root
            .read_optional(Path::new(CONFIG), 65536)
            .unwrap()
            .is_none());
        assert_eq!(std::fs::read(path).unwrap(), b"outside change");
    }

    #[test]
    fn changed_or_out_of_scope_activation_write_intents_are_preserved() {
        let (temp, root, approval) = super::super::runner::tests::fixture();
        let record = record(&root, approval);
        let after = serialize(&record).unwrap();
        let mut outside = intent(&root, PATH, None, &after);
        outside.path = ".hive/config/user-setup.yml".into();
        save_intent(&root, &outside);
        let original = std::fs::read(temp.path().join(".hive/config/user-setup.yml")).unwrap();
        assert!(Store::open(&root).is_err());
        assert_eq!(
            std::fs::read(temp.path().join(".hive/config/user-setup.yml")).unwrap(),
            original
        );
        assert!(temp.path().join(WRITE).exists());
    }

    fn pending_state_write(
        published: bool,
        creation: bool,
    ) -> (
        tempfile::TempDir,
        PinnedTarget,
        Record,
        Option<Vec<u8>>,
        Vec<u8>,
    ) {
        let (temp, root, approval) = super::super::runner::tests::fixture();
        let (mut store, _) = Store::open(&root).unwrap();
        let mut record = record(&root, approval);
        let mut config = record.desired.clone();
        config.enabled = false;
        replace_user_setup_file(
            root.target_dir(),
            Path::new(CONFIG),
            None,
            Some(&serialize(&config).unwrap()),
        )
        .unwrap();
        let mut state = super::super::super::MonitorState::new();
        state.observation_count = 7;
        state.observation_watch_started_at = Some(100);
        state.consecutive_query_failures = 9;
        let before = (!creation).then(|| serialize(&state).unwrap());
        super::super::super::prepare_activation(&mut state);
        let after = serialize(&state).unwrap();
        record.phase = Phase::Stopped;
        record.state_before_digest = Some(digest(before.as_deref()));
        record.prepared_state = Some(after.clone());
        store.save(&record).unwrap();
        if let Some(bytes) = &before {
            replace_user_setup_file(root.target_dir(), Path::new(STATE), None, Some(bytes))
                .unwrap();
        }
        save_intent(&root, &intent(&root, STATE, before.as_deref(), &after));
        if let Some(bytes) = &before {
            crate::user_install::interrupt_setup_replace(
                root.target_dir(),
                Path::new(STATE),
                bytes,
                &after,
                published,
            );
        } else {
            crate::user_install::interrupt_setup_creation(
                root.target_dir(),
                Path::new(STATE),
                Some(&after),
                published,
            );
        }
        (temp, root, record, before, after)
    }

    #[test]
    fn cancelled_monitor_state_preserves_published_bytes_or_restores_only_the_old_state() {
        for published in [false, true] {
            for creation in [false, true] {
                let (_temp, root, record, before, after) = pending_state_write(published, creation);
                let config = root.read_required(Path::new(CONFIG), 65536).unwrap();
                let result = super::super::super::transition::disable(
                    &root,
                    |_, _| Ok(serde_json::json!({"removed":true})),
                    std::time::Duration::ZERO,
                )
                .unwrap();
                assert_eq!(result["activation_retirement"], "cancelled", "{result}");
                assert_eq!(
                    root.read_required(Path::new(CONFIG), 65536).unwrap(),
                    config
                );
                assert_eq!(
                    root.read_optional(Path::new(STATE), 65536).unwrap(),
                    if published {
                        Some(after.clone())
                    } else {
                        before.clone()
                    }
                );
                assert_eq!(
                    Store::open(&root).unwrap().1.unwrap().phase,
                    Phase::Cancelled
                );
                assert!(
                    inspect_setup_write_claim(root.target_dir(), Path::new(STATE), LIMIT)
                        .unwrap()
                        .is_none()
                );
                let archive = format!(
                    ".hive/config/setup-progress/cancelled-monitor/{}/",
                    record.operation_id
                );
                if !published {
                    if let Some(bytes) = before {
                        assert_eq!(
                            root.read_required(Path::new(&(archive + "state-before.bin")), 65536)
                                .unwrap(),
                            bytes
                        );
                    } else {
                        assert_eq!(
                            root.read_required(Path::new(&(archive + "state-after.bin")), 65536)
                                .unwrap(),
                            after
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cancelled_monitor_state_replays_after_old_bytes_were_restored_before_claim_cleanup() {
        let (_temp, root, _, before, _) = pending_state_write(false, false);
        let before = before.unwrap();
        // This is the rollback boundary: old bytes are visible while the original claim remains.
        super::super::super::write(
            &root,
            STATE,
            &serde_json::from_slice::<serde_json::Value>(&before).unwrap(),
        )
        .unwrap();
        let visible = root.read_required(Path::new(STATE), 65536).unwrap();
        let result = super::super::super::transition::disable(
            &root,
            |_, _| Ok(serde_json::json!({"removed":true})),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(result["activation_retirement"], "cancelled");
        assert_eq!(
            root.read_required(Path::new(STATE), 65536).unwrap(),
            visible
        );
        assert!(
            inspect_setup_write_claim(root.target_dir(), Path::new(STATE), LIMIT)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cancelled_monitor_state_preserves_changed_retained_history_as_pending() {
        let (_temp, root, _, _, after) = pending_state_write(true, false);
        let claimed =
            root.requested_path()
                .join(crate::user_install::retained_setup_path_for_test(
                    Path::new(STATE),
                ));
        std::fs::write(&claimed, b"outside state change").unwrap();
        let result = super::super::super::transition::disable(
            &root,
            |_, _| Ok(serde_json::json!({"removed":true})),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(result["activation_retirement"], "pending");
        assert_eq!(root.read_required(Path::new(STATE), 65536).unwrap(), after);
        assert_eq!(std::fs::read(claimed).unwrap(), b"outside state change");
    }

    /// A record as 0.14.0 to 0.17.0-test.14 wrote it: bound to the older root identity.
    fn old_format_record(root: &PinnedTarget, approval: String, phase: Phase) -> Vec<u8> {
        let mut old = record(root, approval);
        old.binding.root_identity_digest = sha256_digest(b"monitor-root-v1");
        old.phase = phase;
        old.completed_at = (phase == Phase::Complete).then_some(2);
        serialize(&old).unwrap()
    }

    fn plant(root: &PinnedTarget, path: &str, bytes: &[u8]) {
        replace_user_setup_file(root.target_dir(), Path::new(path), None, Some(bytes)).unwrap();
    }

    fn turn_off(root: &PinnedTarget) -> Result<serde_json::Value, AdapterError> {
        super::super::super::transition::disable(
            root,
            |_, _| Ok(json!({"removed":true})),
            Duration::ZERO,
        )
    }

    /// OV170-250 MA-1 and MA-2: an old record, finished or not, never blocks the monitor and
    /// its exact bytes stay in quarantine and in the backup.
    #[test]
    fn old_format_activation_records_are_set_aside_by_enable_disable_and_removal() {
        for phase in [Phase::Checking, Phase::Complete] {
            for route in ["enable", "disable", "remove"] {
                let (temp, root, approval) = super::super::runner::tests::fixture();
                let old = old_format_record(&root, approval.clone(), phase);
                plant(&root, PATH, &old);
                assert!(Store::open(&root).is_err());
                let moved = match route {
                    "enable" => {
                        let result =
                            super::super::runner::tests::activate_fixture(&root, &approval)
                                .unwrap();
                        assert_eq!(result["activation"], "verified");
                        let saved = Store::open(&root).unwrap().1.unwrap();
                        assert_ne!(saved.operation_id, "a".repeat(64), "a new operation");
                        result["quarantined"].clone()
                    }
                    "disable" => {
                        let result = turn_off(&root).unwrap();
                        assert_eq!(result["activation_retirement"], "not-needed", "{result}");
                        result["quarantined"].clone()
                    }
                    _ => {
                        let choice =
                            super::super::super::inspect_saved_choice(temp.path()).unwrap();
                        drop(
                            super::super::super::quiesce_for_uninstall(
                                temp.path(),
                                &choice,
                                "remove-a",
                            )
                            .unwrap(),
                        );
                        assert!(!temp.path().join(PATH).exists());
                        continue;
                    }
                };
                assert_eq!(moved.as_array().unwrap().len(), 1, "{moved}");
                assert_eq!(moved[0]["path"], PATH);
                let target = moved[0]["moved_to"].as_str().unwrap();
                assert!(target.starts_with(".hive/quarantine/"), "{target}");
                assert_eq!(std::fs::read(temp.path().join(target)).unwrap(), old);
                assert!(moved[0]["backup"].is_string());
            }
        }
    }

    /// A write record of the activation record itself is discarded with it.
    #[test]
    fn an_old_write_record_of_the_activation_record_is_set_aside_too() {
        let (temp, root, approval) = super::super::runner::tests::fixture();
        let old = old_format_record(&root, approval, Phase::Checking);
        let mut write = intent(&root, PATH, None, &old);
        write.root_identity = sha256_digest(b"monitor-root-v1");
        plant(&root, PATH, &old);
        save_intent(&root, &write);
        let result = turn_off(&root).unwrap();
        assert_eq!(result["quarantined"].as_array().unwrap().len(), 2);
        assert!(!temp.path().join(PATH).exists());
        assert!(!temp.path().join(WRITE).exists());
    }

    /// OV170-250 MA-3: an open write of the monitor's own files keeps the refusal.
    #[test]
    fn an_open_monitor_file_write_keeps_the_unreadable_record_in_place() {
        for path in [CONFIG, STATE] {
            let (temp, root, approval) = super::super::runner::tests::fixture();
            let old = old_format_record(&root, approval.clone(), Phase::Checking);
            plant(&root, PATH, &old);
            save_intent(&root, &intent(&root, path, None, b"{}"));
            let written = std::fs::read(temp.path().join(WRITE)).unwrap();
            assert!(turn_off(&root).is_err());
            assert_eq!(std::fs::read(temp.path().join(WRITE)).unwrap(), written);
            assert!(super::super::runner::tests::activate_fixture(&root, &approval).is_err());
            assert_eq!(std::fs::read(temp.path().join(PATH)).unwrap(), old);
            assert!(!temp.path().join(".hive/quarantine").exists());
        }
    }
}
