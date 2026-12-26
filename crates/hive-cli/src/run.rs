use super::{emit_action_result, ActionResult, Evidence};
mod auto_handoff;
pub(crate) mod policy_review;
use crate::usage::{
    qualify_and_dispatch_snapshot, AutomaticDispatchError, SensorError, UsageMonitorEvidence,
    UsageObservation,
};
use cap_fs_ext::{
    DirExt, FollowSymlinks, MetadataExt as CapMetadataExt, OpenOptionsFollowExt, OpenOptionsSyncExt,
};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use hive_core::held_lock::open_lock_file;
use hive_core::role::RoleDocument;
use hive_core::run::{
    prepare_dispatch_brief, validate_transition, verify_owner_continuity, CapabilityResolution,
    ContinuationState, DispatchBrief, DispatchContractError, Host, OwnerBinding, OwnerContinuity,
    ResolvedOwner, RunPlan, RunState, RunStatus, RunStatusDocument, SupportLevel,
};
use hive_core::usage_policy::{UsageSnapshot, UsageWindow, DEFAULT_QUOTA_POOL};
use hive_core::{ensure_consumer_target, sha256_digest, validate_project_relative};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHECKPOINT_REQUEST_SCHEMA: &str =
    include_str!("../../../schemas/run-checkpoint-request.schema.json");
const MAX_EXPLICIT_FILE_BYTES: usize = 1024 * 1024;
const MAX_EVIDENCE_FILE_BYTES: usize = 256 * 1024;
const MAX_TOTAL_EVIDENCE_BYTES: usize = 1024 * 1024;
const MAX_RUNTIME_RECORD_BYTES: usize = 64 * 1024;
const FRESH_CAPABILITY_MAX_AGE: Duration = Duration::from_mins(1);
const NEW_STATUS_BODY: &[u8] = b"# Run status\n";
const CHECKPOINT_USAGE: &str = "\
Record one optimistic durable run checkpoint.

USAGE:
    hive run checkpoint --target <dir> --request <request.json> --capabilities <fresh-json> [--output json]
";
const RESUME_USAGE: &str = "\
Inspect a durable run, or prepare one session-bound automatic authorization without spawning.

USAGE:
    hive run resume --target <dir> --run <run-id> --capabilities <fresh-json> [--dispatch-intent manual|automatic] [--account-digest <sha256:...>] [--session-id <host-session-id> --process-id <positive-u32>] [--user-root <dir>] [--role <role-id> [--threshold <0..99>]] [--output json]
    Automatic preparation requires --session-id, --process-id, and --role. Manual inspection remains read-only.
    hive run resume --target <dir> [--user-root <dir>] [--output json]
    Without a run, read the handoff Hive saved automatically for ordinary work in this folder.
";
const CLOSURE_USAGE: &str = "\
Calculate whether one durable Hive run may finish without spawning or mutation.

USAGE:
    hive run closure --target <dir> --run <run-id> [--output json]
";
const CONTINUATION_USAGE: &str = "\
Evaluate one host-owned continuation request without spawning or mutation.

USAGE:
    hive run continuation --target <dir> --run <run-id> --session-id <host-session-id> [--output json]
";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub(crate) enum AdapterError {
    Input(String),
    Safety(String),
    Conflict(String),
    UpdateRecoveryRequired(String),
    OwnerBlocked(String),
    Unsupported(String),
    OwnerUnsupported(String),
    Verification(String),
    Internal(String),
    Rollback(String),
}

impl AdapterError {
    pub(crate) const fn status(&self) -> &'static str {
        match self {
            Self::Input(_) | Self::Internal(_) | Self::Rollback(_) => "error",
            Self::Safety(_) | Self::UpdateRecoveryRequired(_) | Self::OwnerBlocked(_) => "blocked",
            Self::Conflict(_) => "conflict",
            Self::Unsupported(_) | Self::OwnerUnsupported(_) => "unsupported",
            Self::Verification(_) => "verification-failed",
        }
    }

    pub(crate) const fn exit_code(&self) -> u8 {
        match self {
            Self::Input(_) => 2,
            Self::Safety(_)
            | Self::Conflict(_)
            | Self::UpdateRecoveryRequired(_)
            | Self::OwnerBlocked(_) => 3,
            Self::Unsupported(_) | Self::OwnerUnsupported(_) => 4,
            Self::Verification(_) => 5,
            Self::Internal(_) | Self::Rollback(_) => 10,
        }
    }

    pub(crate) const fn code(&self) -> &'static str {
        match self {
            Self::Input(_) => "hive.invalid-input",
            Self::Safety(_) => "hive.run-blocked",
            Self::Conflict(_) => "hive.run-conflict",
            Self::UpdateRecoveryRequired(_) => "hive.update-recovery-required",
            Self::OwnerBlocked(_) => "hive.run-owner-drift",
            Self::Unsupported(_) => "hive.run-unsupported",
            Self::OwnerUnsupported(_) => "hive.run-owner-unsupported",
            Self::Verification(_) => "hive.run-verification-failed",
            Self::Internal(_) => "hive.internal-error",
            Self::Rollback(_) => "hive.run-rollback-failed",
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Input(message)
            | Self::Safety(message)
            | Self::Conflict(message)
            | Self::UpdateRecoveryRequired(message)
            | Self::OwnerBlocked(message)
            | Self::Unsupported(message)
            | Self::OwnerUnsupported(message)
            | Self::Verification(message)
            | Self::Internal(message)
            | Self::Rollback(message) => message,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum FileSnapshot {
    Missing,
    File(Vec<u8>),
}

impl FileSnapshot {
    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Missing => None,
            Self::File(bytes) => Some(bytes),
        }
    }
}

pub(crate) struct PinnedTarget {
    requested: PathBuf,
    dir: Dir,
}

impl PinnedTarget {
    pub(crate) fn open(target: &Path) -> Result<Self, AdapterError> {
        let absolute = absolute_lexical(target)?;
        ensure_consumer_target(&absolute)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        let dir = open_directory_nofollow_path(&absolute)?;
        let pinned = Self {
            requested: absolute,
            dir,
        };
        if pinned
            .read_optional(Path::new("hive-source.json"), 4096)?
            .is_some()
        {
            return Err(AdapterError::Safety(
                "consumer run commands are forbidden in the Hive source workspace".to_owned(),
            ));
        }
        Ok(pinned)
    }

    /// Pin a usage-inspection target. Unlike consumer run state, usage inspection may identify
    /// the Hive source workspace; callers must keep all runtime writes outside that workspace.
    pub(crate) fn open_usage(target: &Path) -> Result<Self, AdapterError> {
        let absolute = absolute_lexical(target)?;
        let dir = open_directory_nofollow_path(&absolute)?;
        Ok(Self {
            requested: absolute,
            dir,
        })
    }

    /// Pin an explicitly approved host-configuration target, including a source root.
    /// The policy adapter owns its fixed configuration paths; consumer run paths stay forbidden.
    pub(crate) fn open_policy_configuration(target: &Path) -> Result<Self, AdapterError> {
        Self::open_usage(target)
    }

    pub(crate) fn read_required(
        &self,
        relative: &Path,
        max_bytes: usize,
    ) -> Result<Vec<u8>, AdapterError> {
        self.read_optional(relative, max_bytes)?.ok_or_else(|| {
            AdapterError::Input(format!(
                "required artifact is missing: {}",
                relative.display()
            ))
        })
    }

    pub(crate) fn requested_path(&self) -> &Path {
        &self.requested
    }

    pub(crate) fn target_dir(&self) -> &Dir {
        &self.dir
    }

    pub(crate) fn read_optional(
        &self,
        relative: &Path,
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>, AdapterError> {
        let Some((parent, file_name)) = self.parent_for(relative)? else {
            return Ok(None);
        };
        match while_replaced(|| parent.symlink_metadata(&file_name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(AdapterError::Safety(format!(
                "cannot inspect {}: {error}",
                relative.display()
            ))),
            Ok(metadata) if metadata.is_file() => {
                let file_len = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
                if file_len > max_bytes {
                    return Err(AdapterError::Input(format!(
                        "artifact exceeds {max_bytes} bytes: {}",
                        relative.display()
                    )));
                }
                match while_replaced(|| read_parent_file(&parent, &file_name, max_bytes)) {
                    Ok(bytes) => Ok(Some(bytes)),
                    // Removed since the look above.
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                    Err(error) => Err(AdapterError::Safety(format!(
                        "cannot read no-follow artifact {}: {error}",
                        relative.display()
                    ))),
                }
            }
            Ok(_) => Err(AdapterError::Safety(format!(
                "artifact is not a no-follow regular file: {}",
                relative.display()
            ))),
        }
    }

    pub(crate) fn snapshot(&self, relative: &Path) -> Result<FileSnapshot, AdapterError> {
        self.snapshot_bounded(relative, MAX_EXPLICIT_FILE_BYTES)
    }

    pub(crate) fn snapshot_bounded(
        &self,
        relative: &Path,
        max_bytes: usize,
    ) -> Result<FileSnapshot, AdapterError> {
        Ok(self
            .read_optional(relative, max_bytes)?
            .map_or(FileSnapshot::Missing, FileSnapshot::File))
    }

    pub(crate) fn publish(
        &self,
        relative: &Path,
        expected: &FileSnapshot,
        desired: &[u8],
    ) -> Result<bool, AdapterError> {
        self.publish_with(relative, expected, desired, publish_parent_file)
    }

    fn publish_with(
        &self,
        relative: &Path,
        expected: &FileSnapshot,
        desired: &[u8],
        write: impl FnOnce(&Dir, &OsStr, &FileSnapshot, &[u8]) -> io::Result<()>,
    ) -> Result<bool, AdapterError> {
        self.verify_current()?;
        let current = self.snapshot(relative)?;
        if current.bytes() == Some(desired) {
            return Ok(false);
        }
        if current.bytes() != expected.bytes() {
            return Err(AdapterError::Conflict(format!(
                "artifact changed after optimistic read: {}",
                relative.display()
            )));
        }
        let (parent, file_name) = self.parent_for(relative)?.ok_or_else(|| {
            AdapterError::Safety(format!(
                "artifact parent is missing: {}",
                relative.display()
            ))
        })?;
        write(&parent, &file_name, expected, desired).map_err(|error| {
            let message = format!("cannot publish {} atomically: {error}", relative.display());
            if matches!(
                error.kind(),
                io::ErrorKind::AlreadyExists | io::ErrorKind::NotFound | io::ErrorKind::WouldBlock
            ) {
                AdapterError::Conflict(message)
            } else {
                AdapterError::Internal(message)
            }
        })?;
        Ok(true)
    }

    pub(crate) fn ensure_owned_parent(
        &self,
        relative: &Path,
        owned_root: &Path,
    ) -> Result<(), AdapterError> {
        validate_project_relative(relative)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        validate_project_relative(owned_root)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        let parent = relative
            .parent()
            .ok_or_else(|| AdapterError::Safety("artifact path has no parent".to_owned()))?;
        if !parent.starts_with(owned_root) {
            return Err(AdapterError::Safety(format!(
                "artifact parent escaped owned root {}: {}",
                owned_root.display(),
                parent.display()
            )));
        }
        let mut current = self
            .dir
            .try_clone()
            .map_err(|error| AdapterError::Internal(error.to_string()))?;
        let mut walked = PathBuf::new();
        for component in parent.components() {
            let name = component.as_os_str();
            walked.push(name);
            match current.symlink_metadata(name) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => {
                    return Err(AdapterError::Safety(format!(
                        "owned ancestor is not a no-follow directory: {}",
                        walked.display()
                    )));
                }
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        && walked.starts_with(owned_root) =>
                {
                    match current.create_dir(name) {
                        Ok(()) => {}
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(create_error) => {
                            return Err(AdapterError::Safety(format!(
                                "cannot create owned directory {}: {create_error}",
                                walked.display()
                            )));
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(AdapterError::Safety(format!(
                        "ancestor is missing before owned root: {}",
                        walked.display()
                    )));
                }
                Err(error) => {
                    return Err(AdapterError::Safety(format!(
                        "cannot inspect owned ancestor {}: {error}",
                        walked.display()
                    )));
                }
            }
            current = current.open_dir_nofollow(name).map_err(|error| {
                AdapterError::Safety(format!(
                    "cannot open owned ancestor no-follow {}: {error}",
                    walked.display()
                ))
            })?;
        }
        Ok(())
    }

    fn ensure_runtime_parent(&self, relative: &Path) -> Result<(), AdapterError> {
        validate_project_relative(relative)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        if !relative.starts_with(".hive/runtime") {
            return Err(AdapterError::Safety(
                "runtime publication escaped .hive/runtime".to_owned(),
            ));
        }
        let parent = relative
            .parent()
            .ok_or_else(|| AdapterError::Safety("runtime path has no parent".to_owned()))?;
        let mut current = self
            .dir
            .try_clone()
            .map_err(|error| AdapterError::Internal(error.to_string()))?;
        let mut walked = PathBuf::new();
        for component in parent.components() {
            let name = component.as_os_str();
            walked.push(name);
            match current.symlink_metadata(name) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => {
                    return Err(AdapterError::Safety(format!(
                        "runtime ancestor is not a no-follow directory: {}",
                        walked.display()
                    )));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    // Another Hive process may create it at the same moment.
                    match current.create_dir(name) {
                        Err(create_error)
                            if create_error.kind() != io::ErrorKind::AlreadyExists =>
                        {
                            return Err(AdapterError::Safety(format!(
                                "cannot create Hive runtime directory {}: {create_error}",
                                walked.display()
                            )));
                        }
                        _ => {}
                    }
                }
                Err(error) => {
                    return Err(AdapterError::Safety(format!(
                        "cannot inspect runtime ancestor {}: {error}",
                        walked.display()
                    )));
                }
            }
            current = current.open_dir_nofollow(name).map_err(|error| {
                AdapterError::Safety(format!(
                    "cannot open runtime ancestor no-follow {}: {error}",
                    walked.display()
                ))
            })?;
        }
        Ok(())
    }

    /// Write one of Hive's own runtime records. Readers see the old or the new record and never
    /// none, also when this process is killed halfway (OV170-335). Every Hive writer takes the
    /// same lock, so a record changed since `expected` is a conflict.
    pub(crate) fn publish_runtime(
        &self,
        relative: &Path,
        expected: &FileSnapshot,
        desired: &[u8],
    ) -> Result<bool, AdapterError> {
        self.ensure_runtime_parent(relative)?;
        let _lock = self.lock_runtime()?;
        self.publish_with(relative, expected, desired, replace_parent_file)
    }

    /// Held for one publication or removal; the system frees it when the process ends.
    fn lock_runtime(&self) -> Result<std::fs::File, AdapterError> {
        let path = Path::new(RUNTIME_LOCK);
        let (parent, name) = self.parent_for(path)?.ok_or_else(|| {
            AdapterError::Conflict("the runtime folder disappeared before its lock".to_owned())
        })?;
        let file = while_replaced(|| open_lock_file(&parent, &name)).map_err(|error| {
            AdapterError::Safety(format!("cannot open {}: {error}", path.display()))
        })?;
        for attempt in 0..RUNTIME_LOCK_ATTEMPTS {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if attempt + 1 < RUNTIME_LOCK_ATTEMPTS {
                        std::thread::sleep(REPLACE_PAUSE);
                    }
                }
                Err(std::fs::TryLockError::Error(error)) => {
                    return Err(AdapterError::Safety(format!(
                        "cannot lock {}: {error}",
                        path.display()
                    )))
                }
            }
        }
        Err(AdapterError::Conflict(
            "another Hive process kept the runtime records locked; try again".to_owned(),
        ))
    }

    pub(crate) fn remove_runtime(
        &self,
        relative: &Path,
        expected: &FileSnapshot,
    ) -> Result<bool, AdapterError> {
        self.verify_current()?;
        validate_project_relative(relative)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        if !relative.starts_with(".hive/runtime") {
            return Err(AdapterError::Safety(
                "runtime removal escaped .hive/runtime".to_owned(),
            ));
        }
        let FileSnapshot::File(expected_bytes) = expected else {
            return Ok(false);
        };
        let Some((parent, file_name)) = self.parent_for(relative)? else {
            return Ok(false);
        };
        let _lock = self.lock_runtime()?;
        remove_unchanged(&parent, &file_name, expected_bytes).map_err(|error| {
            AdapterError::Conflict(format!(
                "runtime artifact changed during exact removal at {}: {error}",
                relative.display()
            ))
        })
    }

    /// Exact removal of one file under `owned_root`: removed only while it holds `expected`.
    pub(crate) fn remove_owned(
        &self,
        relative: &Path,
        owned_root: &Path,
        expected: &[u8],
    ) -> Result<bool, AdapterError> {
        self.verify_current()?;
        validate_project_relative(relative)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        if !relative.starts_with(owned_root) {
            return Err(AdapterError::Safety(format!(
                "removal escaped owned root {}",
                owned_root.display()
            )));
        }
        let Some((parent, file_name)) = self.parent_for(relative)? else {
            return Ok(false);
        };
        remove_parent_file(&parent, &file_name, expected).map_err(|error| {
            AdapterError::Conflict(format!(
                "artifact changed during exact removal at {}: {error}",
                relative.display()
            ))
        })
    }

    pub(crate) fn restore(
        &self,
        relative: &Path,
        snapshot: &FileSnapshot,
        published: &[u8],
    ) -> Result<(), AdapterError> {
        self.verify_current()?;
        let current = self.snapshot(relative)?;
        if current.bytes() != Some(published) {
            return Err(AdapterError::Rollback(format!(
                "rollback refused to overwrite changed artifact: {}",
                relative.display()
            )));
        }
        match snapshot {
            FileSnapshot::Missing => {
                let (parent, file_name) = self.parent_for(relative)?.ok_or_else(|| {
                    AdapterError::Rollback(format!(
                        "rollback parent disappeared: {}",
                        relative.display()
                    ))
                })?;
                parent.remove_file(&file_name).map_err(|error| {
                    AdapterError::Rollback(format!(
                        "cannot remove created artifact {}: {error}",
                        relative.display()
                    ))
                })
            }
            FileSnapshot::File(bytes) => {
                self.publish(relative, &current, bytes)?;
                Ok(())
            }
        }
    }

    fn parent_for(&self, relative: &Path) -> Result<Option<(Dir, OsString)>, AdapterError> {
        validate_project_relative(relative)
            .map_err(|error| AdapterError::Safety(error.to_string()))?;
        let file_name = relative
            .file_name()
            .ok_or_else(|| AdapterError::Input("artifact path has no file name".to_owned()))?
            .to_os_string();
        let mut current = self
            .dir
            .try_clone()
            .map_err(|error| AdapterError::Internal(error.to_string()))?;
        let mut walked = PathBuf::new();
        if let Some(parent) = relative.parent() {
            for component in parent.components() {
                let component = component.as_os_str();
                walked.push(component);
                match current.symlink_metadata(component) {
                    Ok(metadata) if metadata.is_dir() => {}
                    Ok(_) => {
                        return Err(AdapterError::Safety(format!(
                            "artifact ancestor is not a no-follow directory: {}",
                            walked.display()
                        )));
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => {
                        return Err(AdapterError::Safety(format!(
                            "cannot inspect artifact ancestor {}: {error}",
                            walked.display()
                        )));
                    }
                }
                current = current.open_dir_nofollow(component).map_err(|error| {
                    AdapterError::Safety(format!(
                        "cannot open artifact ancestor no-follow {}: {error}",
                        walked.display()
                    ))
                })?;
            }
        }
        Ok(Some((current, file_name)))
    }

    pub(crate) fn verify_current(&self) -> Result<(), AdapterError> {
        let current = open_directory_nofollow_path(&self.requested).map_err(|error| {
            AdapterError::Conflict(format!(
                "target no longer resolves safely: {}",
                error.message()
            ))
        })?;
        let pinned_metadata = self
            .dir
            .dir_metadata()
            .map_err(|error| AdapterError::Internal(error.to_string()))?;
        let current_metadata = current
            .dir_metadata()
            .map_err(|error| AdapterError::Internal(error.to_string()))?;
        if CapMetadataExt::dev(&pinned_metadata) != CapMetadataExt::dev(&current_metadata)
            || CapMetadataExt::ino(&pinned_metadata) != CapMetadataExt::ino(&current_metadata)
        {
            return Err(AdapterError::Conflict(
                "target changed after it was pinned".to_owned(),
            ));
        }
        Ok(())
    }
}

/// One lock for every record under `.hive/runtime`.
pub(crate) const RUNTIME_LOCK: &str = ".hive/runtime/.publish.lock";
const REPLACE_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);
/// Three seconds: a hook ends after ten.
const RUNTIME_LOCK_ATTEMPTS: u32 = 300;
const OPEN_ATTEMPTS: u32 = 20;
/// A virus scanner may hold a record just written for longer than a Hive reader does.
const REPLACE_ATTEMPTS: u32 = 150;

/// Windows refuses to open or replace a file for the moment another process replaces or scans it.
fn while_replaced<T>(action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    while_busy(OPEN_ATTEMPTS, action)
}

fn while_busy<T>(attempts: u32, mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 1;
    loop {
        match action() {
            Err(error) if cfg!(windows) && attempt < attempts && is_busy(&error) => {
                attempt += 1;
                std::thread::sleep(REPLACE_PAUSE);
            }
            result => return result,
        }
    }
}

/// `ERROR_SHARING_VIOLATION` (32) and `ERROR_LOCK_VIOLATION` (33) have no stable kind.
fn is_busy(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(32 | 33))
}

/// Replace a record with one rename. The caller holds the runtime lock.
fn replace_parent_file(
    parent: &Dir,
    destination: &OsStr,
    expected: &FileSnapshot,
    desired: &[u8],
) -> io::Result<()> {
    replace_parent_file_with_hook(parent, destination, expected, desired, || Ok(()))
}

fn replace_parent_file_with_hook(
    parent: &Dir,
    destination: &OsStr,
    expected: &FileSnapshot,
    desired: &[u8],
    before_rename: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let FileSnapshot::File(expected) = expected else {
        return create_record(parent, destination, desired);
    };
    let temporary = create_temporary(parent, ".aigent-hive-run", desired)?;
    let replaced =
        while_replaced(|| read_parent_file(parent, destination, MAX_EXPLICIT_FILE_BYTES))
            .and_then(|live| {
                if live == *expected {
                    before_rename()
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "the record changed since it was read",
                    ))
                }
            })
            .and_then(|()| {
                while_busy(REPLACE_ATTEMPTS, || {
                    parent.rename(&temporary.name, parent, destination)
                })
            });
    if replaced.is_err() {
        let _ = parent.remove_file(&temporary.name);
    }
    replaced
}

/// Publish a record that does not exist yet. The caller holds the runtime lock.
///
/// A folder may refuse the hard link (access rules, a drive without links) and still allow a
/// rename, which shows the whole record at once too. A record that appeared meanwhile stays.
fn create_record(parent: &Dir, destination: &OsStr, desired: &[u8]) -> io::Result<()> {
    let linked = while_replaced(|| {
        publish_parent_file(parent, destination, &FileSnapshot::Missing, desired)
    });
    let Err(refused) = linked else {
        return Ok(());
    };
    let still_missing = matches!(
        parent.symlink_metadata(destination),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    if !still_missing {
        return Err(refused);
    }
    let Ok(temporary) = create_temporary(parent, ".aigent-hive-run", desired) else {
        return Err(refused);
    };
    let renamed = while_replaced(|| parent.rename(&temporary.name, parent, destination));
    if renamed.is_err() {
        let _ = parent.remove_file(&temporary.name);
    }
    renamed
}

/// Remove a record that still holds `expected`. The caller holds the runtime lock.
fn remove_unchanged(parent: &Dir, name: &OsStr, expected: &[u8]) -> io::Result<bool> {
    match while_replaced(|| parent_file_matches(parent, name, expected)) {
        Ok(true) => {}
        Ok(false) => return Err(io::Error::other("the record changed since it was read")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    while_busy(REPLACE_ATTEMPTS, || parent.remove_file(name)).map(|()| true)
}

pub(crate) fn read_parent_file(
    parent: &Dir,
    name: &OsStr,
    max_bytes: usize,
) -> io::Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    options.follow(FollowSymlinks::No);
    let mut file = parent.open_with(name, &options)?;
    read_open_file(&mut file, max_bytes)
}

fn read_open_file(file: &mut impl Read, max_bytes: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    Read::by_ref(file)
        .take(u64::try_from(max_bytes).unwrap_or(u64::MAX) + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds bounded read",
        ));
    }
    Ok(bytes)
}

fn parent_file_matches(parent: &Dir, name: &OsStr, expected: &[u8]) -> io::Result<bool> {
    let mut options = OpenOptions::new();
    options.read(true);
    options.follow(FollowSymlinks::No);
    let mut file = parent.open_with(name, &options)?;
    let mut buffer = vec![0_u8; 64 * 1024];
    for chunk in expected.chunks(buffer.len()) {
        file.read_exact(&mut buffer[..chunk.len()])?;
        if &buffer[..chunk.len()] != chunk {
            return Ok(false);
        }
    }
    // A matching prefix is insufficient: appended bytes must also prevent removal.
    Ok(file.read(&mut buffer[..1])? == 0)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
struct FileIdentity {
    device: u64,
    inode: u64,
}

impl FileIdentity {
    fn from_metadata(metadata: &cap_std::fs::Metadata) -> Self {
        Self {
            device: CapMetadataExt::dev(metadata),
            inode: CapMetadataExt::ino(metadata),
        }
    }

    fn matches(self, metadata: &cap_std::fs::Metadata) -> bool {
        self == Self::from_metadata(metadata)
    }
}

struct TemporaryFile {
    name: OsString,
    identity: FileIdentity,
}

fn create_temporary(parent: &Dir, prefix: &str, bytes: &[u8]) -> io::Result<TemporaryFile> {
    for _ in 0..128 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let name = OsString::from(format!(
            "{prefix}-{}-{epoch:x}-{counter:x}",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        options.follow(FollowSymlinks::No);
        match parent.open_with(&name, &options) {
            Ok(mut file) => {
                if let Err(error) = file
                    .write_all(bytes)
                    .and_then(|()| file.flush())
                    .and_then(|()| file.sync_all())
                {
                    drop(file);
                    let _ = parent.remove_file(&name);
                    return Err(error);
                }
                let metadata = file.metadata()?;
                if !metadata.is_file() {
                    drop(file);
                    let _ = parent.remove_file(&name);
                    return Err(io::Error::other(
                        "exclusive temporary is not a regular file",
                    ));
                }
                return Ok(TemporaryFile {
                    name,
                    identity: FileIdentity::from_metadata(&metadata),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot allocate exclusive same-directory temporary file",
    ))
}

pub(crate) fn publish_parent_file(
    parent: &Dir,
    destination: &OsStr,
    expected: &FileSnapshot,
    desired: &[u8],
) -> io::Result<()> {
    publish_parent_file_with_hooks(
        parent,
        destination,
        expected,
        desired,
        |_, _| Ok(()),
        |_, _| Ok(()),
    )
}

/// Removes an exact regular file through a no-follow parent handle.
///
/// The destination is first moved into a private same-parent quarantine. A changed or non-regular
/// destination is restored and never removed.
///
/// # Errors
///
/// Returns an error when the destination cannot be exclusively claimed, does not contain the
/// expected bytes, or cannot be safely removed. A `NotFound` destination is reported as `Ok(false)`.
pub(crate) fn remove_parent_file(
    parent: &Dir,
    destination: &OsStr,
    expected: &[u8],
) -> io::Result<bool> {
    match parent.symlink_metadata(destination) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(io::Error::other(
                "refusing to remove a non-regular destination",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }

    let (quarantine, quarantine_name) = create_quarantine(parent)?;
    let claimed_name = OsStr::new("claimed");
    if let Err(error) = parent.rename(destination, &quarantine, claimed_name) {
        drop(quarantine);
        let _ = parent.remove_dir(&quarantine_name);
        return Err(error);
    }

    let claimed = quarantine.symlink_metadata(claimed_name);
    if !matches!(claimed.as_ref(), Ok(metadata) if metadata.is_file()) {
        return Err(restore_claim_error(
            parent,
            destination,
            quarantine,
            &quarantine_name,
            "claimed destination is not a regular file",
        ));
    }
    let matches = match parent_file_matches(&quarantine, claimed_name, expected) {
        Ok(matches) => matches,
        Err(error) => {
            return Err(restore_claim_error(
                parent,
                destination,
                quarantine,
                &quarantine_name,
                &format!("cannot verify claimed bytes: {error}"),
            ));
        }
    };
    if !matches {
        return Err(restore_claim_error(
            parent,
            destination,
            quarantine,
            &quarantine_name,
            "claimed bytes changed during removal",
        ));
    }
    if let Err(error) = quarantine.remove_file(claimed_name) {
        return Err(restore_claim_error(
            parent,
            destination,
            quarantine,
            &quarantine_name,
            &format!("cannot remove claimed destination: {error}"),
        ));
    }
    drop(quarantine);
    let _ = parent.remove_dir(&quarantine_name);
    Ok(true)
}

#[cfg(test)]
fn publish_parent_file_with_hook(
    parent: &Dir,
    destination: &OsStr,
    expected: &FileSnapshot,
    desired: &[u8],
    after_claim: impl FnOnce(&Dir, &OsStr) -> io::Result<()>,
) -> io::Result<()> {
    publish_parent_file_with_hooks(
        parent,
        destination,
        expected,
        desired,
        after_claim,
        |_, _| Ok(()),
    )
}

#[allow(clippy::too_many_lines)]
fn publish_parent_file_with_hooks(
    parent: &Dir,
    destination: &OsStr,
    expected: &FileSnapshot,
    desired: &[u8],
    after_claim: impl FnOnce(&Dir, &OsStr) -> io::Result<()>,
    before_temporary_cleanup: impl FnOnce(&Dir, &OsStr) -> io::Result<()>,
) -> io::Result<()> {
    let temporary = create_temporary(parent, ".aigent-hive-run", desired)?;
    match expected {
        FileSnapshot::Missing => {
            if let Err(error) = parent.hard_link(&temporary.name, parent, destination) {
                let _ = parent.remove_file(&temporary.name);
                return Err(error);
            }
            if let Err(error) = before_temporary_cleanup(parent, &temporary.name) {
                return Err(rollback_new_publication(
                    parent,
                    destination,
                    &temporary,
                    &format!("temporary cleanup failed: {error}"),
                ));
            }
            if let Err(error) = parent.remove_file(&temporary.name) {
                return Err(rollback_new_publication(
                    parent,
                    destination,
                    &temporary,
                    &format!("temporary cleanup failed: {error}"),
                ));
            }
            Ok(())
        }
        FileSnapshot::File(expected_bytes) => {
            let (quarantine, quarantine_name) = create_quarantine(parent)?;
            let claimed_name = OsStr::new("claimed");
            if let Err(error) = parent.rename(destination, &quarantine, claimed_name) {
                let _ = parent.remove_file(&temporary.name);
                drop(quarantine);
                let _ = parent.remove_dir(&quarantine_name);
                return Err(error);
            }
            let moved = match read_parent_file(&quarantine, claimed_name, MAX_EXPLICIT_FILE_BYTES) {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = parent.remove_file(&temporary.name);
                    return Err(restore_claim_error(
                        parent,
                        destination,
                        quarantine,
                        &quarantine_name,
                        &format!("cannot verify claimed bytes: {error}"),
                    ));
                }
            };
            if moved != *expected_bytes {
                let _ = parent.remove_file(&temporary.name);
                return Err(restore_claim_error(
                    parent,
                    destination,
                    quarantine,
                    &quarantine_name,
                    "claimed bytes changed during optimistic publication",
                ));
            }
            if let Err(error) = after_claim(parent, destination) {
                let _ = parent.remove_file(&temporary.name);
                return Err(restore_claim_error(
                    parent,
                    destination,
                    quarantine,
                    &quarantine_name,
                    &format!("publication hook failed after claim: {error}"),
                ));
            }
            if let Err(error) = parent.hard_link(&temporary.name, parent, destination) {
                let _ = parent.remove_file(&temporary.name);
                return Err(restore_claim_error(
                    parent,
                    destination,
                    quarantine,
                    &quarantine_name,
                    &format!("exclusive publication was blocked: {error}"),
                ));
            }
            if let Err(error) = before_temporary_cleanup(parent, &temporary.name) {
                return Err(rollback_claimed_publication(
                    parent,
                    destination,
                    desired,
                    quarantine,
                    &quarantine_name,
                    &format!("temporary cleanup failed: {error}"),
                ));
            }
            if let Err(error) = parent.remove_file(&temporary.name) {
                return Err(rollback_claimed_publication(
                    parent,
                    destination,
                    desired,
                    quarantine,
                    &quarantine_name,
                    &format!("temporary cleanup failed: {error}"),
                ));
            }
            if let Err(error) = quarantine.remove_file(claimed_name) {
                return Err(rollback_claimed_publication(
                    parent,
                    destination,
                    desired,
                    quarantine,
                    &quarantine_name,
                    &format!("claim cleanup failed: {error}"),
                ));
            }
            drop(quarantine);
            let _ = parent.remove_dir(&quarantine_name);
            Ok(())
        }
    }
}

fn rollback_new_publication(
    parent: &Dir,
    destination: &OsStr,
    temporary: &TemporaryFile,
    reason: &str,
) -> io::Error {
    let (quarantine, quarantine_name) = match create_quarantine(parent) {
        Ok(created) => created,
        Err(error) => {
            return io::Error::other(format!(
                "{reason}; canonical destination was preserved because rollback quarantine creation failed: {error}"
            ));
        }
    };
    let claimed_name = OsStr::new("claimed");
    if let Err(error) = parent.rename(destination, &quarantine, claimed_name) {
        drop(quarantine);
        let _ = parent.remove_dir(&quarantine_name);
        return io::Error::other(format!(
            "{reason}; canonical destination was preserved because exclusive rollback claim failed: {error}"
        ));
    }
    let claimed_metadata = quarantine.symlink_metadata(claimed_name);
    if claimed_metadata
        .as_ref()
        .is_ok_and(|metadata| metadata.is_file() && temporary.identity.matches(metadata))
    {
        let cleanup_file = quarantine.remove_file(claimed_name);
        drop(quarantine);
        let cleanup = cleanup_file.and_then(|()| parent.remove_dir(&quarantine_name));
        return cleanup.err().map_or_else(
            || {
                io::Error::other(format!(
                    "{reason}; exact published destination rolled back and recovery link {} retained",
                    temporary.name.to_string_lossy()
                ))
            },
            |cleanup| {
                io::Error::other(format!(
                    "{reason}; exact published destination rolled back and recovery link {} retained, but rollback quarantine cleanup failed: {cleanup}",
                    temporary.name.to_string_lossy()
                ))
            },
        );
    }
    let inspection = claimed_metadata.err().map_or_else(String::new, |error| {
        format!("; claim inspection failed: {error}")
    });
    let restored = restore_claim_error(parent, destination, quarantine, &quarantine_name, reason);
    io::Error::other(format!(
        "{reason}; racing destination was preserved{inspection}: {restored}"
    ))
}

fn create_quarantine(parent: &Dir) -> io::Result<(Dir, OsString)> {
    for _ in 0..128 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let name = OsString::from(format!(
            ".aigent-hive-run-claim-{}-{epoch:x}-{counter:x}",
            std::process::id()
        ));
        match parent.create_dir(&name) {
            Ok(()) => match parent.open_dir_nofollow(&name) {
                Ok(directory) => return Ok((directory, name)),
                Err(error) => {
                    let _ = parent.remove_dir(&name);
                    return Err(error);
                }
            },
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot allocate exclusive claim quarantine",
    ))
}

fn restore_claim_error(
    parent: &Dir,
    destination: &OsStr,
    quarantine: Dir,
    quarantine_name: &OsStr,
    reason: &str,
) -> io::Error {
    let claimed_name = OsStr::new("claimed");
    match quarantine.hard_link(claimed_name, parent, destination) {
        Ok(()) => {
            let cleanup_file = quarantine.remove_file(claimed_name);
            drop(quarantine);
            let cleanup = cleanup_file.and_then(|()| parent.remove_dir(quarantine_name));
            cleanup.err().map_or_else(
                || io::Error::new(io::ErrorKind::WouldBlock, reason),
                |cleanup| {
                    io::Error::other(format!(
                        "{reason}; prior bytes restored but claim cleanup failed: {cleanup}"
                    ))
                },
            )
        }
        Err(restore) => {
            drop(quarantine);
            io::Error::new(
                io::ErrorKind::WouldBlock,
                format!(
                    "{reason}; racing destination was preserved and prior bytes remain in private recovery: {restore}"
                ),
            )
        }
    }
}

fn rollback_claimed_publication(
    parent: &Dir,
    destination: &OsStr,
    desired: &[u8],
    quarantine: Dir,
    quarantine_name: &OsStr,
    reason: &str,
) -> io::Error {
    let current = read_parent_file(parent, destination, MAX_EXPLICIT_FILE_BYTES);
    if !matches!(current.as_deref(), Ok(bytes) if bytes == desired) {
        drop(quarantine);
        return io::Error::other(format!(
            "{reason}; live destination changed and was preserved while prior bytes remain recoverable"
        ));
    }
    if let Err(error) = parent.remove_file(destination) {
        drop(quarantine);
        return io::Error::other(format!(
            "{reason}; cannot remove exact published bytes before rollback: {error}"
        ));
    }
    let restored = restore_claim_error(parent, destination, quarantine, quarantine_name, reason);
    io::Error::other(format!("{reason}; publication rolled back: {restored}"))
}

pub(crate) fn read_explicit_file(path: &Path, max_bytes: usize) -> Result<Vec<u8>, AdapterError> {
    read_explicit_file_with_metadata(path, max_bytes).map(|(bytes, _)| bytes)
}

fn read_fresh_capability_file(path: &Path, max_bytes: usize) -> Result<Vec<u8>, AdapterError> {
    let (bytes, metadata) = read_explicit_file_with_metadata(path, max_bytes)?;
    let modified = metadata.modified().map_err(|error| {
        AdapterError::Input(format!(
            "cannot inspect fresh capability evidence timestamp: {error}"
        ))
    })?;
    let age = SystemTime::now()
        .duration_since(modified.into_std())
        .map_err(|_| {
            AdapterError::Input("fresh capability evidence timestamp is in the future".to_owned())
        })?;
    if age > FRESH_CAPABILITY_MAX_AGE {
        return Err(AdapterError::Input(
            "fresh capability evidence is older than 60 seconds".to_owned(),
        ));
    }
    Ok(bytes)
}

fn read_explicit_file_with_metadata(
    path: &Path,
    max_bytes: usize,
) -> Result<(Vec<u8>, cap_std::fs::Metadata), AdapterError> {
    read_explicit_file_with_metadata_and_hooks(path, max_bytes, |_, _| Ok(()), |_, _| Ok(()))
}

fn read_explicit_file_with_metadata_and_hooks(
    path: &Path,
    max_bytes: usize,
    after_preflight: impl FnOnce(&Dir, &OsStr) -> io::Result<()>,
    after_read: impl FnOnce(&Dir, &OsStr) -> io::Result<()>,
) -> Result<(Vec<u8>, cap_std::fs::Metadata), AdapterError> {
    let absolute = absolute_lexical(path)?;
    let parent_path = absolute
        .parent()
        .ok_or_else(|| AdapterError::Input("explicit input has no parent".to_owned()))?;
    let name = absolute
        .file_name()
        .ok_or_else(|| AdapterError::Input("explicit input has no file name".to_owned()))?;
    let parent = open_directory_nofollow_path(parent_path)?;
    let path_metadata = parent.symlink_metadata(name).map_err(|error| {
        AdapterError::Input(format!(
            "cannot inspect explicit input {}: {error}",
            path.display()
        ))
    })?;
    if !path_metadata.is_file()
        || path_metadata.len() > u64::try_from(max_bytes).unwrap_or(u64::MAX)
    {
        return Err(AdapterError::Input(format!(
            "explicit input must be a regular file no larger than {max_bytes} bytes"
        )));
    }
    let path_identity = FileIdentity::from_metadata(&path_metadata);
    after_preflight(&parent, name).map_err(|error| {
        AdapterError::Input(format!("explicit input pre-open boundary failed: {error}"))
    })?;
    let mut options = OpenOptions::new();
    options.read(true);
    options.follow(FollowSymlinks::No);
    options.nonblock(true);
    let mut file = parent.open_with(name, &options).map_err(|error| {
        AdapterError::Input(format!("cannot open explicit input no-follow: {error}"))
    })?;
    let metadata = file.metadata().map_err(|error| {
        AdapterError::Input(format!("cannot inspect opened explicit input: {error}"))
    })?;
    if !metadata.is_file() || metadata.len() > u64::try_from(max_bytes).unwrap_or(u64::MAX) {
        return Err(AdapterError::Input(format!(
            "explicit input must be a regular file no larger than {max_bytes} bytes"
        )));
    }
    if !path_identity.matches(&metadata) {
        return Err(AdapterError::Input(
            "explicit input changed between preflight and open".to_owned(),
        ));
    }
    let opened_identity = FileIdentity::from_metadata(&metadata);
    let opened_len = metadata.len();
    let opened_modified = metadata
        .modified()
        .map_err(|error| {
            AdapterError::Input(format!(
                "cannot inspect opened explicit input timestamp: {error}"
            ))
        })?
        .into_std();
    let bytes = read_open_file(&mut file, max_bytes)
        .map_err(|error| AdapterError::Input(format!("cannot read explicit input: {error}")))?;
    after_read(&parent, name).map_err(|error| {
        AdapterError::Input(format!("explicit input post-read boundary failed: {error}"))
    })?;
    let final_metadata = file.metadata().map_err(|error| {
        AdapterError::Input(format!("cannot re-inspect opened explicit input: {error}"))
    })?;
    let final_modified = final_metadata
        .modified()
        .map_err(|error| {
            AdapterError::Input(format!(
                "cannot re-inspect opened explicit input timestamp: {error}"
            ))
        })?
        .into_std();
    if !final_metadata.is_file()
        || !opened_identity.matches(&final_metadata)
        || final_metadata.len() != opened_len
        || final_modified != opened_modified
        || u64::try_from(bytes.len()).unwrap_or(u64::MAX) != opened_len
    {
        return Err(AdapterError::Input(
            "explicit input changed while it was read".to_owned(),
        ));
    }
    Ok((bytes, final_metadata))
}

fn absolute_lexical(path: &Path) -> Result<PathBuf, AdapterError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|current| current.join(path))
            .map_err(|error| {
                AdapterError::Input(format!("cannot resolve current directory: {error}"))
            })?
    };
    Ok(hive_core::normalize_platform_root(&absolute))
}

pub(crate) fn open_directory_nofollow_path(path: &Path) -> Result<Dir, AdapterError> {
    let normalized = hive_core::normalize_platform_root(path);
    let mut root = PathBuf::new();
    let mut names = Vec::new();
    for component in normalized.components() {
        match component {
            Component::Prefix(prefix) => root.push(prefix.as_os_str()),
            Component::RootDir => root.push(component.as_os_str()),
            Component::Normal(name) => names.push(name.to_os_string()),
            Component::CurDir | Component::ParentDir => {
                return Err(AdapterError::Safety(format!(
                    "directory path is not lexically safe: {}",
                    normalized.display()
                )));
            }
        }
    }
    if root.as_os_str().is_empty() {
        return Err(AdapterError::Safety(format!(
            "directory path is not absolute: {}",
            normalized.display()
        )));
    }
    let mut current = Dir::open_ambient_dir(&root, ambient_authority()).map_err(|error| {
        AdapterError::Safety(format!(
            "cannot open filesystem root {}: {error}",
            root.display()
        ))
    })?;
    let mut walked = root;
    for name in names {
        walked.push(&name);
        match current.symlink_metadata(&name) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(AdapterError::Safety(format!(
                    "directory component is not a no-follow directory: {}",
                    walked.display()
                )));
            }
            Err(error) => {
                return Err(AdapterError::Safety(format!(
                    "cannot inspect directory component {}: {error}",
                    walked.display()
                )));
            }
        }
        current = current.open_dir_nofollow(&name).map_err(|error| {
            AdapterError::Safety(format!(
                "cannot open directory component no-follow {}: {error}",
                walked.display()
            ))
        })?;
    }
    Ok(current)
}

pub(crate) fn read_json_request<T: DeserializeOwned>(
    path: &Path,
    schema: &str,
    label: &str,
) -> Result<(T, Vec<u8>), AdapterError> {
    let bytes = read_explicit_file(path, MAX_EXPLICIT_FILE_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| AdapterError::Input(format!("invalid {label} JSON: {error}")))?;
    validate_schema(schema, &value, label)?;
    let typed = serde_json::from_value(value)
        .map_err(|error| AdapterError::Input(format!("invalid {label}: {error}")))?;
    Ok((typed, bytes))
}

fn validate_schema(schema: &str, value: &Value, label: &str) -> Result<(), AdapterError> {
    let schema: Value = serde_json::from_str(schema)
        .map_err(|error| AdapterError::Internal(format!("invalid embedded schema: {error}")))?;
    jsonschema::meta::validate(&schema)
        .map_err(|error| AdapterError::Internal(format!("invalid embedded schema: {error}")))?;
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|error| AdapterError::Internal(format!("cannot compile schema: {error}")))?;
    validator
        .validate(value)
        .map_err(|error| AdapterError::Input(format!("{label} violates schema: {error}")))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointRequest {
    schema_version: u32,
    run_id: String,
    expected_revision: u64,
    state: RunState,
    passed_criteria: Vec<String>,
    failed_criteria: Vec<String>,
    blocked_criteria: Vec<String>,
    active_roles: Vec<String>,
    next_action: Option<String>,
    #[serde(default)]
    latest_evidence: Vec<String>,
    blocker: Option<String>,
    resume_note: Option<String>,
    criterion_evidence: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    continuation: Option<ContinuationState>,
    updated_at: String,
}

struct CheckpointArguments {
    target: PathBuf,
    request: PathBuf,
    capabilities: PathBuf,
}

struct ResumeArguments {
    target: PathBuf,
    run_id: String,
    capabilities: PathBuf,
    dispatch_intent: DispatchIntent,
    account_digest: Option<String>,
    session_id: Option<String>,
    process_id: Option<u32>,
    user_root: Option<PathBuf>,
    role_id: Option<String>,
    threshold: Option<u8>,
}

struct ClosureArguments {
    target: PathBuf,
    run_id: String,
}

pub(crate) struct ContinuationArguments {
    pub(crate) target: PathBuf,
    pub(crate) run_id: String,
    pub(crate) session_id: String,
    pub(crate) claim_nudge: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ContinuationNudgeRecord {
    schema_version: u32,
    run_id: String,
    run_revision: u64,
    closure_digest: String,
    session_id_digest: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum DispatchIntent {
    Manual,
    Automatic,
}

impl DispatchIntent {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Automatic => "automatic",
        }
    }
}

pub(crate) fn run_run(arguments: &[String]) -> ExitCode {
    if arguments
        .first()
        .is_some_and(|argument| argument == "policy-review")
    {
        return policy_review::run(&arguments[1..]);
    }
    if arguments
        .first()
        .is_some_and(|argument| argument == "auto-handoff")
    {
        return auto_handoff::run(&arguments[1..]);
    }
    if arguments == ["checkpoint", "--help"] {
        print!("{CHECKPOINT_USAGE}");
        return ExitCode::SUCCESS;
    }
    if arguments == ["resume", "--help"] {
        print!("{RESUME_USAGE}");
        return ExitCode::SUCCESS;
    }
    if arguments == ["closure", "--help"] {
        print!("{CLOSURE_USAGE}");
        return ExitCode::SUCCESS;
    }
    if arguments == ["continuation", "--help"] {
        print!("{CONTINUATION_USAGE}");
        return ExitCode::SUCCESS;
    }
    let (action, result) = match arguments.first().map(String::as_str) {
        Some("checkpoint") => (
            "CheckpointRun",
            parse_checkpoint_arguments(&arguments[1..]).and_then(|parsed| checkpoint(&parsed)),
        ),
        Some("resume") => (
            "ResumeWork",
            auto_handoff::resume_ordinary(&arguments[1..]).unwrap_or_else(|| {
                parse_resume_arguments(&arguments[1..]).and_then(|parsed| resume(&parsed))
            }),
        ),
        Some("closure") => (
            "CheckRunClosure",
            parse_closure_arguments(&arguments[1..]).and_then(|parsed| closure(&parsed)),
        ),
        Some("continuation") => (
            "CheckRunContinuation",
            parse_continuation_arguments(&arguments[1..]).and_then(|parsed| continuation(&parsed)),
        ),
        Some(other) => (
            "RunWork",
            Err(AdapterError::Input(format!("unknown run action: {other}"))),
        ),
        None => (
            "RunWork",
            Err(AdapterError::Input("run requires an action".to_owned())),
        ),
    };
    let result = result.unwrap_or_else(|error| failure_result(action, &error));
    emit_action_result(&result)
}

fn parse_continuation_arguments(
    arguments: &[String],
) -> Result<ContinuationArguments, AdapterError> {
    let options = parse_options(
        arguments,
        &["--target", "--run", "--session-id", "--claim-nudge"],
    )?;
    let claim_nudge = match optional(&options, "--claim-nudge") {
        None | Some("false") => false,
        Some("true") => true,
        Some(value) => {
            return Err(AdapterError::Input(format!(
                "--claim-nudge must be true or false, got {value}"
            )));
        }
    };
    Ok(ContinuationArguments {
        target: PathBuf::from(required(&options, "--target")?),
        run_id: required(&options, "--run")?.to_owned(),
        session_id: required(&options, "--session-id")?.to_owned(),
        claim_nudge,
    })
}

pub(crate) fn continuation(
    arguments: &ContinuationArguments,
) -> Result<ActionResult, AdapterError> {
    let closure_result = closure(&ClosureArguments {
        target: arguments.target.clone(),
        run_id: arguments.run_id.clone(),
    })?;
    let data = closure_result
        .data
        .as_ref()
        .ok_or_else(|| AdapterError::Internal("closure result is missing data".to_owned()))?;
    let closure = data
        .get("closure")
        .cloned()
        .ok_or_else(|| AdapterError::Internal("closure result is missing closure".to_owned()))?;
    let envelope = data.get("continuation").cloned().ok_or_else(|| {
        AdapterError::Internal("closure result is missing continuation envelope".to_owned())
    })?;
    let session_digest = sha256_digest(arguments.session_id.as_bytes());
    let expected_digest = envelope
        .pointer("/session_binding/session_id_digest")
        .and_then(Value::as_str);
    let ready_for_final = closure
        .get("ready_for_final")
        .and_then(Value::as_bool)
        .ok_or_else(|| AdapterError::Internal("closure ready_for_final is missing".to_owned()))?;
    let agent_owned = closure
        .get("agent_owned")
        .and_then(Value::as_array)
        .ok_or_else(|| AdapterError::Internal("closure agent_owned is missing".to_owned()))?;
    let retry_permitted = envelope
        .pointer("/retry_budget/retry_permitted")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            AdapterError::Internal("continuation retry permission is missing".to_owned())
        })?;
    let antigravity_owner = envelope
        .pointer("/outer_owner/host")
        .and_then(Value::as_str)
        .is_some_and(hive_core::automation_terms::is_terms_restricted);
    let (mut decision, mut reason) = if antigravity_owner {
        // Google's Antigravity terms: Hive never re-invokes Antigravity automatically.
        ("allow", "terms-of-service")
    } else if expected_digest != Some(session_digest.as_str()) {
        ("allow", "session-binding-mismatch")
    } else if ready_for_final || agent_owned.is_empty() {
        ("allow", "closure-ready")
    } else if !retry_permitted {
        ("allow", "retry-not-permitted")
    } else {
        ("nudge", "host-owned-continuation")
    };
    let mut nudge_claimed = false;
    if decision == "nudge" && arguments.claim_nudge {
        let closure_digest = closure
            .get("closure_digest")
            .and_then(Value::as_str)
            .ok_or_else(|| AdapterError::Internal("closure digest is missing".to_owned()))?;
        let run_revision = closure
            .get("run_revision")
            .and_then(Value::as_u64)
            .ok_or_else(|| AdapterError::Internal("closure revision is missing".to_owned()))?;
        nudge_claimed = claim_continuation_nudge(
            &arguments.target,
            &arguments.run_id,
            run_revision,
            closure_digest,
            &session_digest,
        )?;
        if !nudge_claimed {
            decision = "allow";
            reason = "revision-already-nudged";
        }
    }
    let adapter = continuation_adapter(envelope.get("outer_owner"));
    Ok(ActionResult {
        schema_version: 1,
        action: "CheckRunContinuation",
        status: "success",
        exit_code: 0,
        code: "hive.run-continuation-evaluated",
        message: "host-owned continuation decision evaluated".to_owned(),
        changed_paths: Vec::new(),
        evidence: closure_result.evidence,
        next_action: closure_result.next_action,
        data: Some(json!({
            "decision": decision,
            "reason": reason,
            "session_id_digest": session_digest,
            "closure": closure,
            "continuation": envelope,
            "adapter": adapter,
            "nudge_claimed": nudge_claimed,
            "spawned": false,
        })),
    })
}

fn claim_continuation_nudge(
    target_path: &Path,
    run_id: &str,
    run_revision: u64,
    closure_digest: &str,
    session_id_digest: &str,
) -> Result<bool, AdapterError> {
    let target = PinnedTarget::open(target_path)?;
    let path = Path::new(".hive/runtime/continuation-nudges").join(format!("{run_id}.json"));
    let snapshot = target.snapshot_bounded(&path, MAX_RUNTIME_RECORD_BYTES)?;
    if let Some(bytes) = snapshot.bytes() {
        let prior: ContinuationNudgeRecord = serde_json::from_slice(bytes).map_err(|_| {
            AdapterError::Safety("continuation nudge record is malformed".to_owned())
        })?;
        if prior.schema_version != 1
            || prior.run_id != run_id
            || !is_sha256_digest(&prior.closure_digest)
        {
            return Err(AdapterError::Safety(
                "continuation nudge record is invalid".to_owned(),
            ));
        }
        if prior.run_revision >= run_revision {
            return Ok(false);
        }
    }
    let record = ContinuationNudgeRecord {
        schema_version: 1,
        run_id: run_id.to_owned(),
        run_revision,
        closure_digest: closure_digest.to_owned(),
        session_id_digest: session_id_digest.to_owned(),
    };
    let bytes = serde_json_canonicalizer::to_vec(&record).map_err(|error| {
        AdapterError::Internal(format!("canonicalize continuation nudge: {error}"))
    })?;
    target.publish_runtime(&path, &snapshot, &bytes)
}

fn continuation_adapter(owner: Option<&Value>) -> Value {
    let Some(owner) = owner else {
        return json!({ "support": "unsupported", "reason": "owner-binding-missing" });
    };
    let Ok(binding) = serde_json::from_value::<OwnerBinding>(owner.clone()) else {
        return json!({ "support": "unsupported", "reason": "owner-binding-invalid" });
    };
    if binding.resolved_owner != ResolvedOwner::HostNative {
        return json!({ "support": "unsupported", "reason": "external-owner" });
    }
    let task_kind = match binding.host {
        Host::Codex => "goal",
        Host::Claude => "task",
        Host::Antigravity => {
            return json!({
                "support": "unsupported",
                "reason": "terms-of-service",
                "message": hive_core::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL,
            });
        }
    };
    json!({
        "support": "requires-host-capability",
        "host": binding.host,
        "task_kind": task_kind,
        "stop_event": "Stop",
        "mutation": false,
    })
}

fn parse_closure_arguments(arguments: &[String]) -> Result<ClosureArguments, AdapterError> {
    let options = parse_options(arguments, &["--target", "--run"])?;
    Ok(ClosureArguments {
        target: PathBuf::from(required(&options, "--target")?),
        run_id: required(&options, "--run")?.to_owned(),
    })
}

fn closure(arguments: &ClosureArguments) -> Result<ActionResult, AdapterError> {
    let target = PinnedTarget::open(&arguments.target)?;
    let plan_path = run_path(&arguments.run_id, "PLAN.md")?;
    let status_path = run_path(&arguments.run_id, "STATUS.md")?;
    let plan_bytes = target.read_required(&plan_path, MAX_EXPLICIT_FILE_BYTES)?;
    let status_bytes = target.read_required(&status_path, MAX_EXPLICIT_FILE_BYTES)?;
    let plan = RunPlan::parse_markdown(&plan_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    let status = RunStatusDocument::parse_markdown(&status_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    if status.status().run_id != arguments.run_id {
        return Err(AdapterError::Verification(
            "STATUS.md run_id does not match requested run".to_owned(),
        ));
    }
    if as_set(plan.criteria()) != as_set(&status.status().required_criteria) {
        return Err(AdapterError::Verification(
            "PLAN.md criteria differ from STATUS.md".to_owned(),
        ));
    }
    let outer_owner = status.owner_binding().ok();
    let passed = as_set(&status.status().passed_criteria);
    let pending = plan
        .criteria()
        .iter()
        .filter(|criterion| !passed.contains(criterion.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let (agent_owned, blocked) = match status.status().state {
        RunState::Planned | RunState::Executing | RunState::Verifying | RunState::ResumeReady => {
            (pending, Vec::new())
        }
        RunState::Blocked | RunState::UsageLimited => {
            (Vec::new(), status.status().blocked_criteria.clone())
        }
        RunState::Succeeded | RunState::Cancelled => (Vec::new(), Vec::new()),
    };
    let ready_for_final = agent_owned.is_empty() && blocked.is_empty();
    let global_block_permitted = agent_owned.is_empty() && !blocked.is_empty();
    let mut payload = json!({
        "schema_version": 1,
        "run_id": arguments.run_id,
        "run_revision": status.status().revision,
        "run_state": status.status().state,
        "ready_for_final": ready_for_final,
        "agent_owned": agent_owned,
        "awaiting_user_authority": [],
        "awaiting_external_evidence": [],
        "blocked": blocked,
        "excluded": [],
        "global_block_permitted": global_block_permitted,
    });
    let closure_digest = sha256_digest(
        &serde_json_canonicalizer::to_vec(&payload)
            .map_err(|error| AdapterError::Internal(format!("canonicalize closure: {error}")))?,
    );
    payload
        .as_object_mut()
        .expect("closure payload is an object")
        .insert("closure_digest".to_owned(), Value::String(closure_digest));
    Ok(ActionResult {
        schema_version: 1,
        action: "CheckRunClosure",
        status: "success",
        exit_code: 0,
        code: "hive.run-closure-ready",
        message: if ready_for_final {
            "run closure permits final response".to_owned()
        } else {
            "run closure retains non-terminal work or blocker".to_owned()
        },
        changed_paths: Vec::new(),
        evidence: vec![
            Evidence {
                kind: "file",
                locator: plan_path.display().to_string(),
                digest: plan.digest(),
            },
            Evidence {
                kind: "run-status",
                locator: status_path.display().to_string(),
                digest: sha256_digest(&status_bytes),
            },
        ],
        next_action: status.status().next_action.clone(),
        data: Some(json!({
            "closure": payload,
            "continuation": continuation_envelope(&arguments.run_id, &status, outer_owner.as_ref()),
        })),
    })
}

fn continuation_envelope(
    run_id: &str,
    status: &RunStatusDocument,
    outer_owner: Option<&OwnerBinding>,
) -> Value {
    let continuation = status.status().continuation.as_ref();
    // Antigravity is never a continuation target (Google's Antigravity terms).
    let antigravity_owner = outer_owner.is_some_and(|binding| binding.host == Host::Antigravity);
    let retry_permitted = !antigravity_owner
        && continuation.is_some_and(|value| {
            !value.cancel_requested
                && value.attempts_used < value.max_retry_attempts
                && !matches!(
                    status.status().state,
                    RunState::Cancelled | RunState::Succeeded
                )
        });
    json!({
        "schema_version": 1,
        "run_id": run_id,
        "run_revision": status.status().revision,
        "outer_owner": outer_owner,
        "session_binding": {
            "binding_state": if continuation.is_some() { "recorded" } else { "awaiting-host-attestation" },
            "host": outer_owner
                .map(|binding| binding.host)
                .filter(|host| *host != Host::Antigravity),
            "session_id_digest": continuation.map(|value| &value.session_binding_digest),
        },
        "next_action": status.status().next_action,
        "retry_budget": {
            "state": if continuation.is_some() { "configured" } else { "not-configured" },
            "maximum_attempts": continuation.map(|value| value.max_retry_attempts),
            "attempts_used": continuation.map(|value| value.attempts_used),
            "remaining_attempts": continuation.map(|value| value.max_retry_attempts - value.attempts_used),
            "retry_permitted": retry_permitted,
        },
        "cancel": {
            "state": if status.status().state == RunState::Cancelled {
                "cancelled"
            } else if continuation.is_some_and(|value| value.cancel_requested) {
                "cancel-requested"
            } else {
                "not-cancelled"
            },
            "user_interrupt_permitted": true,
        },
        "task_launch": "host-owned",
        "spawned": false,
    })
}

fn parse_checkpoint_arguments(arguments: &[String]) -> Result<CheckpointArguments, AdapterError> {
    let options = parse_options(arguments, &["--target", "--request", "--capabilities"])?;
    Ok(CheckpointArguments {
        target: PathBuf::from(required(&options, "--target")?),
        request: PathBuf::from(required(&options, "--request")?),
        capabilities: PathBuf::from(required(&options, "--capabilities")?),
    })
}

fn parse_resume_arguments(arguments: &[String]) -> Result<ResumeArguments, AdapterError> {
    let options = parse_options(
        arguments,
        &[
            "--target",
            "--run",
            "--capabilities",
            "--dispatch-intent",
            "--account-digest",
            "--session-id",
            "--process-id",
            "--user-root",
            "--role",
            "--threshold",
        ],
    )?;
    let dispatch_intent = match optional(&options, "--dispatch-intent").unwrap_or("manual") {
        "manual" => DispatchIntent::Manual,
        "automatic" => DispatchIntent::Automatic,
        other => {
            return Err(AdapterError::Input(format!(
                "unsupported dispatch intent: {other}"
            )));
        }
    };
    let account_digest = optional(&options, "--account-digest").map(str::to_owned);
    let session_id = optional(&options, "--session-id").map(str::to_owned);
    let process_id = optional(&options, "--process-id")
        .map(|value| {
            value
                .parse::<u32>()
                .ok()
                .filter(|pid| *pid > 0)
                .ok_or_else(|| {
                    AdapterError::Input("host process id must be a positive u32".to_owned())
                })
        })
        .transpose()?;
    let user_root = optional(&options, "--user-root").map(PathBuf::from);
    let role_id = optional(&options, "--role").map(str::to_owned);
    let threshold = optional(&options, "--threshold")
        .map(|value| {
            value
                .parse::<u8>()
                .ok()
                .filter(|value| (0..=99).contains(value))
                .ok_or_else(|| {
                    AdapterError::Input(
                        "usage threshold must be an integer from 0 to 99".to_owned(),
                    )
                })
        })
        .transpose()?;
    let parsed = ResumeArguments {
        target: PathBuf::from(required(&options, "--target")?),
        run_id: required(&options, "--run")?.to_owned(),
        capabilities: PathBuf::from(required(&options, "--capabilities")?),
        dispatch_intent,
        account_digest,
        session_id,
        process_id,
        user_root,
        role_id,
        threshold,
    };
    validate_resume_arguments(&parsed)?;
    Ok(parsed)
}

fn validate_resume_arguments(arguments: &ResumeArguments) -> Result<(), AdapterError> {
    match arguments.dispatch_intent {
        DispatchIntent::Manual
            if arguments.account_digest.is_some()
                || arguments.session_id.is_some()
                || arguments.process_id.is_some()
                || arguments.user_root.is_some()
                || arguments.role_id.is_some()
                || arguments.threshold.is_some() =>
        {
            return Err(AdapterError::Input(
                "usage account, session, process, user root, role, and threshold options require --dispatch-intent automatic".to_owned(),
            ));
        }
        DispatchIntent::Automatic => {
            if arguments.session_id.is_none() || arguments.process_id.is_none() {
                return Err(AdapterError::Input(
                    "--dispatch-intent automatic requires --session-id and --process-id".to_owned(),
                ));
            }
            if arguments
                .account_digest
                .as_deref()
                .is_some_and(|digest| !is_sha256_digest(digest))
            {
                return Err(AdapterError::Input(
                    "account digest must be sha256 followed by 64 lowercase hex digits".to_owned(),
                ));
            }
            if arguments.session_id.as_deref().is_some_and(|session| {
                session.is_empty() || session.len() > 256 || session.chars().any(char::is_control)
            }) {
                return Err(AdapterError::Input(
                    "host session id must contain 1 through 256 non-control characters".to_owned(),
                ));
            }
            let role_id = arguments.role_id.as_deref().ok_or_else(|| {
                AdapterError::Input("--dispatch-intent automatic requires --role".to_owned())
            })?;
            validate_project_relative(Path::new(role_id)).map_err(|_| {
                AdapterError::Input("automatic role must be one safe role identifier".to_owned())
            })?;
            if role_id.contains('/') || role_id.contains('\\') {
                return Err(AdapterError::Input(
                    "automatic role must be one safe role identifier".to_owned(),
                ));
            }
        }
        DispatchIntent::Manual => {}
    }
    Ok(())
}

fn is_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

pub(crate) fn parse_options<'a>(
    arguments: &'a [String],
    allowed: &[&str],
) -> Result<Vec<(&'a str, &'a str)>, AdapterError> {
    let mut options = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| AdapterError::Input(format!("missing value for {option}")))?;
        if option == "--output" {
            if value != "json" {
                return Err(AdapterError::Input(
                    "role and run commands require --output json".to_owned(),
                ));
            }
        } else if !allowed.contains(&option) {
            return Err(AdapterError::Input(format!("unknown option: {option}")));
        }
        if options.iter().any(|(existing, _)| *existing == option) {
            return Err(AdapterError::Input(format!("duplicate option: {option}")));
        }
        options.push((option, value.as_str()));
        index += 2;
    }
    if optional(&options, "--output").is_some_and(|value| value != "json") {
        return Err(AdapterError::Input(
            "role and run commands require --output json".to_owned(),
        ));
    }
    Ok(options)
}

pub(crate) fn required<'a>(
    options: &[(&'a str, &'a str)],
    name: &str,
) -> Result<&'a str, AdapterError> {
    optional(options, name)
        .ok_or_else(|| AdapterError::Input(format!("missing required option {name}")))
}

pub(crate) fn optional<'a>(options: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    options
        .iter()
        .find_map(|(option, value)| (*option == name).then_some(*value))
}

fn failure_result(action: &'static str, error: &AdapterError) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status: error.status(),
        exit_code: error.exit_code(),
        code: error.code(),
        message: error.message().to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

#[allow(clippy::too_many_lines)]
fn checkpoint(arguments: &CheckpointArguments) -> Result<ActionResult, AdapterError> {
    let (request, request_bytes) = read_json_request::<CheckpointRequest>(
        &arguments.request,
        CHECKPOINT_REQUEST_SCHEMA,
        "run checkpoint request",
    )?;
    let capability_bytes =
        read_fresh_capability_file(&arguments.capabilities, MAX_EXPLICIT_FILE_BYTES)?;
    let capability = CapabilityResolution::parse_json(&capability_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    let target = PinnedTarget::open(&arguments.target)?;
    let plan_path = run_path(&request.run_id, "PLAN.md")?;
    let status_path = run_path(&request.run_id, "STATUS.md")?;
    let plan_bytes = target.read_required(&plan_path, MAX_EXPLICIT_FILE_BYTES)?;
    let plan = RunPlan::parse_markdown(&plan_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    let roles = load_active_roles(&target, &request.active_roles, &request.run_id)?;
    let status_snapshot = target.snapshot(&status_path)?;
    let existing = match &status_snapshot {
        FileSnapshot::Missing => None,
        FileSnapshot::File(bytes) => Some(
            RunStatusDocument::parse_markdown(bytes)
                .map_err(|error| AdapterError::Verification(error.to_string()))?,
        ),
    };

    let (binding, body) = if let Some(existing) = existing.as_ref() {
        existing
            .validate_checkpoint()
            .map_err(|error| AdapterError::Verification(error.to_string()))?;
        if existing.status().run_id != request.run_id {
            return Err(AdapterError::Verification(
                "STATUS.md run_id does not match its path".to_owned(),
            ));
        }
        if as_set(plan.criteria()) != as_set(&existing.status().required_criteria) {
            return Err(AdapterError::Verification(
                "PLAN.md criteria differ from the existing checkpoint".to_owned(),
            ));
        }
        enforce_owner_continuity(existing, &capability)?;
        (
            existing.owner_binding().map_err(core_verification)?,
            existing.body().to_vec(),
        )
    } else {
        if request.expected_revision != 0 {
            return Err(AdapterError::Conflict(format!(
                "STATUS.md is missing at expected revision {}",
                request.expected_revision
            )));
        }
        (
            capability
                .owner_binding()
                .map_err(|error| AdapterError::Verification(error.to_string()))?,
            NEW_STATUS_BODY.to_vec(),
        )
    };

    let next_revision = request
        .expected_revision
        .checked_add(1)
        .ok_or_else(|| AdapterError::Input("checkpoint revision overflow".to_owned()))?;
    let desired = checkpoint_document(&request, plan.criteria(), &binding, next_revision, body)?;
    let desired_bytes = desired
        .encode_canonical()
        .map_err(|error| AdapterError::Verification(error.to_string()))?;

    if let Some(existing) = existing.as_ref() {
        let current_revision = existing.status().revision;
        if current_revision == next_revision {
            if status_snapshot.bytes() != Some(desired_bytes.as_slice()) {
                return Err(AdapterError::Conflict(format!(
                    "revision {current_revision} already contains different checkpoint bytes"
                )));
            }
        } else if current_revision == request.expected_revision {
            validate_transition(existing, &desired).map_err(core_verification)?;
        } else {
            return Err(AdapterError::Conflict(format!(
                "expected revision {}, found {current_revision}",
                request.expected_revision
            )));
        }
    }

    let verified_evidence = verify_checkpoint_evidence(&target, desired.status())?;
    let changed = target.publish(&status_path, &status_snapshot, &desired_bytes)?;
    let status_digest = sha256_digest(&desired_bytes);
    let mut evidence = vec![
        Evidence {
            kind: "file",
            locator: arguments.request.display().to_string(),
            digest: sha256_digest(&request_bytes),
        },
        Evidence {
            kind: "file",
            locator: arguments.capabilities.display().to_string(),
            digest: sha256_digest(&capability_bytes),
        },
        Evidence {
            kind: "file",
            locator: portable_relative_path(&plan_path),
            digest: sha256_digest(&plan_bytes),
        },
        Evidence {
            kind: "file",
            locator: portable_relative_path(&status_path),
            digest: status_digest,
        },
    ];
    evidence.extend(verified_evidence);
    evidence.extend(roles.iter().flat_map(LoadedRole::result_evidence));
    let data = serde_json::to_value(desired.status())
        .map_err(|error| AdapterError::Internal(error.to_string()))?;
    Ok(ActionResult {
        schema_version: 1,
        action: "CheckpointRun",
        status: "success",
        exit_code: 0,
        code: if changed {
            "hive.run-checkpointed"
        } else {
            "hive.run-checkpoint-idempotent"
        },
        message: if changed {
            "durable run checkpoint committed atomically".to_owned()
        } else {
            "identical durable run checkpoint already exists".to_owned()
        },
        changed_paths: changed
            .then(|| portable_relative_path(&status_path))
            .into_iter()
            .collect(),
        evidence,
        next_action: desired.status().next_action.clone(),
        data: Some(data),
    })
}

fn checkpoint_document(
    request: &CheckpointRequest,
    criteria: &[String],
    binding: &OwnerBinding,
    revision: u64,
    body: Vec<u8>,
) -> Result<RunStatusDocument, AdapterError> {
    if request.schema_version != 1 {
        return Err(AdapterError::Input(
            "unsupported checkpoint request version".to_owned(),
        ));
    }
    RunStatusDocument::from_status(
        RunStatus {
            schema_version: 1,
            run_id: request.run_id.clone(),
            revision,
            state: request.state,
            required_criteria: criteria.to_vec(),
            passed_criteria: request.passed_criteria.clone(),
            failed_criteria: request.failed_criteria.clone(),
            blocked_criteria: request.blocked_criteria.clone(),
            active_roles: request.active_roles.clone(),
            next_action: request.next_action.clone(),
            latest_evidence: request.latest_evidence.clone(),
            blocker: request.blocker.clone(),
            updated_at: request.updated_at.clone(),
            host: Some(binding.host),
            host_version: Some(binding.host_version.clone()),
            surface: Some(binding.surface),
            external_runtime: binding.external_runtime,
            resolved_owner: Some(binding.resolved_owner),
            resolution_evidence_digest: Some(binding.resolution_evidence_digest.clone()),
            subagent_support: Some(binding.subagent_support),
            resume_note: request.resume_note.clone(),
            criterion_evidence: request.criterion_evidence.clone(),
            continuation: request.continuation.clone(),
        },
        body,
    )
    .map_err(core_verification)
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum UsageHistoryRecord {
    V1(UsageHistoryRecordV1),
    V2(UsageHistoryRecordV2),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UsageHistoryRecordV1 {
    schema_version: u32,
    snapshot: UsageSnapshot,
    evidence_digest: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UsageHistoryRecordV2 {
    schema_version: u32,
    snapshots: Vec<UsageSnapshot>,
    evidence_digest: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DispatchAuthorizationRecord {
    pub(crate) schema_version: u32,
    pub(crate) authorization_id: String,
    pub(crate) run_id: String,
    pub(crate) status_revision: u64,
    pub(crate) role_id: String,
    pub(crate) brief_digest: String,
    pub(crate) usage_evidence_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session_guard_digest: Option<String>,
    /// The one-use automatic permit this authorization spent (OV170-172).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) usage_permit_id: Option<String>,
    pub(crate) state: String,
    pub(crate) record_digest: String,
}

struct InstalledUsageConfig {
    threshold: u8,
    primary_host: Host,
    policy_schema_version: u8,
}

fn installed_usage_config(
    target: &PinnedTarget,
    user_root: Option<&Path>,
) -> Result<InstalledUsageConfig, AdapterError> {
    let config = crate::usage_control::read_effective_config(target, user_root, None)?;
    let primary_host = match config.primary_host.as_str() {
        "codex" => Host::Codex,
        "claude" => Host::Claude,
        "antigravity" => Host::Antigravity,
        _ => {
            return Err(AdapterError::Safety(
                "automatic dispatch requires a configured Hive usage monitor".to_owned(),
            ))
        }
    };
    Ok(InstalledUsageConfig {
        threshold: config.threshold,
        primary_host,
        policy_schema_version: if config.policy.is_some() { 2 } else { 1 },
    })
}

fn usage_history_path(account_digest: &str) -> PathBuf {
    let key = sha256_digest(account_digest.as_bytes());
    Path::new(".hive/runtime/usage-history").join(format!(
        "{}.json",
        key.strip_prefix("sha256:").unwrap_or(&key)
    ))
}

fn valid_quota_pool(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().enumerate().all(|(index, byte)| match byte {
            b'a'..=b'z' | b'0'..=b'9' => true,
            b'-' => index > 0 && index + 1 < value.len(),
            _ => false,
        })
}

fn usage_window_rank(window: UsageWindow) -> u8 {
    match window {
        UsageWindow::Session => 0,
        UsageWindow::Weekly => 1,
        UsageWindow::Provider => 2,
    }
}

fn canonical_usage_snapshots(snapshots: &[UsageSnapshot]) -> Vec<UsageSnapshot> {
    let mut canonical = snapshots.to_vec();
    canonical.sort_by(|left, right| {
        left.quota_pool
            .as_deref()
            .unwrap_or("default")
            .cmp(right.quota_pool.as_deref().unwrap_or("default"))
            .then_with(|| {
                usage_window_rank(left.quota_window).cmp(&usage_window_rank(right.quota_window))
            })
    });
    canonical
}

fn valid_pooled_history(snapshots: &[UsageSnapshot]) -> bool {
    let mut keys = BTreeSet::new();
    !snapshots.is_empty()
        && snapshots.iter().all(|snapshot| {
            snapshot.schema_version == 2
                && snapshot.quota_pool.as_deref().is_some_and(valid_quota_pool)
                && keys.insert((
                    snapshot
                        .quota_pool
                        .clone()
                        .expect("validated pooled snapshot"),
                    usage_window_rank(snapshot.quota_window),
                ))
        })
}

fn read_usage_history(
    target: &PinnedTarget,
    account_digest: &str,
) -> Result<(PathBuf, FileSnapshot, Vec<UsageSnapshot>, &'static str), AdapterError> {
    let path = usage_history_path(account_digest);
    let snapshot = target.snapshot(&path)?;
    let Some(bytes) = snapshot.bytes() else {
        return Ok((path, snapshot, Vec::new(), "absent"));
    };
    if bytes.len() > MAX_RUNTIME_RECORD_BYTES {
        return Err(AdapterError::Safety(
            "usage history exceeds the bounded runtime record size".to_owned(),
        ));
    }
    let record: UsageHistoryRecord = serde_json::from_slice(bytes)
        .map_err(|_| AdapterError::Safety("usage history is malformed".to_owned()))?;
    let snapshots = match record {
        UsageHistoryRecord::V1(record) => {
            if record.schema_version != 1
                || record.snapshot.schema_version != 1
                || record.snapshot.quota_pool.is_some()
                || record.snapshot.account_scope_digest != account_digest
                || record.evidence_digest
                    != sha256_digest(
                        &serde_json_canonicalizer::to_vec(&record.snapshot)
                            .map_err(|error| AdapterError::Internal(error.to_string()))?,
                    )
            {
                return Err(AdapterError::Safety(
                    "usage history failed its account or integrity binding".to_owned(),
                ));
            }
            let mut snapshot = record.snapshot;
            if snapshot.host_scope == "antigravity" && snapshot.quota_window == UsageWindow::Weekly
            {
                snapshot.schema_version = 2;
                snapshot.quota_pool = Some(DEFAULT_QUOTA_POOL.to_owned());
                snapshot.quota_window = UsageWindow::Provider;
            }
            vec![snapshot]
        }
        UsageHistoryRecord::V2(record) => {
            let canonical = canonical_usage_snapshots(&record.snapshots);
            if record.schema_version != 2
                || !valid_pooled_history(&record.snapshots)
                || record.snapshots != canonical
                || record
                    .snapshots
                    .iter()
                    .any(|snapshot| snapshot.account_scope_digest != account_digest)
                || record.evidence_digest
                    != sha256_digest(
                        &serde_json_canonicalizer::to_vec(&record.snapshots)
                            .map_err(|error| AdapterError::Internal(error.to_string()))?,
                    )
            {
                return Err(AdapterError::Safety(
                    "usage history failed its account or integrity binding".to_owned(),
                ));
            }
            record.snapshots
        }
    };
    Ok((path, snapshot, snapshots, "available"))
}

#[cfg(test)]
fn publish_usage_history(
    target: &PinnedTarget,
    path: &Path,
    expected: &FileSnapshot,
    snapshots: &[UsageSnapshot],
) -> Result<bool, AdapterError> {
    target.publish_runtime(path, expected, &usage_history_bytes(snapshots)?)
}

/// Keep the measurement for the next check. The usage answer is already known, so a record that
/// cannot be written only gives a warning for the user (OV170-368).
fn keep_usage_history(
    target: &PinnedTarget,
    path: &Path,
    expected: &FileSnapshot,
    snapshots: &[UsageSnapshot],
    changed_paths: &mut Vec<String>,
) -> Result<Option<String>, AdapterError> {
    let bytes = usage_history_bytes(snapshots)?;
    Ok(match target.publish_runtime(path, expected, &bytes) {
        Ok(changed) => {
            if changed {
                changed_paths.push(portable_relative_path(path));
            }
            None
        }
        Err(error) => Some(format!(
            "The usage record could not be saved, which changes nothing now; the next check cannot compare with this measurement. File: {} (cause: {})",
            target.requested_path().join(path).display(),
            error.message()
        )),
    })
}

fn usage_history_bytes(snapshots: &[UsageSnapshot]) -> Result<Vec<u8>, AdapterError> {
    if snapshots.is_empty() {
        return Err(AdapterError::Internal(
            "normalized usage observation must contain at least one selected window".to_owned(),
        ));
    }
    let mut canonical = canonical_usage_snapshots(snapshots);
    // Schema 1 retains its exact single-window representation. Multiple cadence windows
    // share the existing default quota pool in schema 2; do not drop weekly exhaustion.
    if canonical.len() > 1
        && canonical
            .iter()
            .all(|snapshot| snapshot.schema_version == 1 && snapshot.quota_pool.is_none())
    {
        for snapshot in &mut canonical {
            snapshot.schema_version = 2;
            snapshot.quota_pool = Some(DEFAULT_QUOTA_POOL.to_owned());
        }
    }
    let account_digest = &canonical[0].account_scope_digest;
    if canonical
        .iter()
        .any(|snapshot| snapshot.account_scope_digest != *account_digest)
    {
        return Err(AdapterError::Internal(
            "normalized usage observation spans multiple accounts".to_owned(),
        ));
    }
    let bytes = match canonical.as_slice() {
        [snapshot] if snapshot.schema_version == 1 && snapshot.quota_pool.is_none() => {
            let record = UsageHistoryRecordV1 {
                schema_version: 1,
                snapshot: snapshot.clone(),
                evidence_digest: sha256_digest(
                    &serde_json_canonicalizer::to_vec(snapshot)
                        .map_err(|error| AdapterError::Internal(error.to_string()))?,
                ),
            };
            serde_json_canonicalizer::to_vec(&record)
        }
        _ => {
            if !valid_pooled_history(&canonical) {
                return Err(AdapterError::Internal(
                    "pooled usage observation failed its schema or key contract".to_owned(),
                ));
            }
            let record = UsageHistoryRecordV2 {
                schema_version: 2,
                snapshots: canonical.clone(),
                evidence_digest: sha256_digest(
                    &serde_json_canonicalizer::to_vec(&canonical)
                        .map_err(|error| AdapterError::Internal(error.to_string()))?,
                ),
            };
            serde_json_canonicalizer::to_vec(&record)
        }
    }
    .map_err(|error| AdapterError::Internal(error.to_string()))?;
    if bytes.len() > MAX_RUNTIME_RECORD_BYTES {
        return Err(AdapterError::Internal(
            "canonical usage history exceeds the runtime record bound".to_owned(),
        ));
    }
    Ok(bytes)
}

fn authorization_binding(
    run_id: &str,
    status_revision: u64,
    role_id: &str,
    brief: &DispatchBrief,
) -> Result<(String, String, PathBuf), AdapterError> {
    let brief_digest = sha256_digest(
        &serde_json_canonicalizer::to_vec(brief)
            .map_err(|error| AdapterError::Internal(error.to_string()))?,
    );
    let binding = json!({
        "run_id": run_id,
        "status_revision": status_revision,
        "role_id": role_id,
        "brief_digest": brief_digest,
    });
    let authorization_id = sha256_digest(
        &serde_json_canonicalizer::to_vec(&binding)
            .map_err(|error| AdapterError::Internal(error.to_string()))?,
    );
    let file_name = authorization_id
        .strip_prefix("sha256:")
        .unwrap_or(&authorization_id);
    let path = Path::new(".hive/runtime/dispatch-authorizations").join(format!("{file_name}.json"));
    Ok((authorization_id, brief_digest, path))
}

fn existing_authorization(
    target: &PinnedTarget,
    path: &Path,
    authorization_id: &str,
    run_id: &str,
    status_revision: u64,
    role_id: &str,
    brief_digest: &str,
) -> Result<Option<FileSnapshot>, AdapterError> {
    let snapshot = target.snapshot(path)?;
    let Some(bytes) = snapshot.bytes() else {
        return Ok(Some(snapshot));
    };
    if bytes.len() > MAX_RUNTIME_RECORD_BYTES {
        return Err(AdapterError::Safety(
            "dispatch authorization exceeds the bounded runtime record size".to_owned(),
        ));
    }
    let record: DispatchAuthorizationRecord = serde_json::from_slice(bytes)
        .map_err(|_| AdapterError::Safety("dispatch authorization is malformed".to_owned()))?;
    let valid_session = match (
        record.schema_version,
        record.session_guard_digest.as_deref(),
    ) {
        (1, None) => true, // Historical issuance remains consumed; it never grants a new permit.
        (2, Some(digest)) => is_sha256_digest(digest),
        _ => false,
    };
    if !valid_session
        || record.authorization_id != authorization_id
        || record.run_id != run_id
        || record.status_revision != status_revision
        || record.role_id != role_id
        || record.brief_digest != brief_digest
        || record.state != "issued"
        || !is_sha256_digest(&record.usage_evidence_digest)
        || record.record_digest != authorization_record_digest(&record)?
    {
        return Err(AdapterError::Safety(
            "dispatch authorization failed its immutable binding".to_owned(),
        ));
    }
    Ok(None)
}

pub(crate) fn authorization_record_digest(
    record: &DispatchAuthorizationRecord,
) -> Result<String, AdapterError> {
    let mut payload = json!({
        "schema_version": record.schema_version,
        "authorization_id": record.authorization_id,
        "run_id": record.run_id,
        "status_revision": record.status_revision,
        "role_id": record.role_id,
        "brief_digest": record.brief_digest,
        "usage_evidence_digest": record.usage_evidence_digest,
        "state": record.state,
    });
    if record.schema_version == 2 {
        payload["session_guard_digest"] = json!(record.session_guard_digest);
    }
    Ok(sha256_digest(
        &serde_json_canonicalizer::to_vec(&payload)
            .map_err(|error| AdapterError::Internal(error.to_string()))?,
    ))
}

fn publish_authorization(
    target: &PinnedTarget,
    path: &Path,
    expected: &FileSnapshot,
    record: &DispatchAuthorizationRecord,
) -> Result<bool, AdapterError> {
    let bytes = serde_json_canonicalizer::to_vec(record)
        .map_err(|error| AdapterError::Internal(error.to_string()))?;
    target.publish_runtime(path, expected, &bytes)
}

#[allow(clippy::too_many_arguments)]
fn issue_dispatch_authorization(
    target: &PinnedTarget,
    path: &Path,
    expected: &FileSnapshot,
    authorization_id: &str,
    run_id: &str,
    status_revision: u64,
    role_id: &str,
    brief_digest: &str,
    usage_evidence_digest: &str,
    authorization: &crate::usage_control::AutomaticAuthorization,
) -> Result<bool, AdapterError> {
    // OV170-172: recheck the measurement and spend the one-use permit right before publishing.
    let permit = authorization.spend()?;
    let preflight = &authorization.preflight;
    let mut record = DispatchAuthorizationRecord {
        schema_version: 2,
        authorization_id: authorization_id.to_owned(),
        run_id: run_id.to_owned(),
        status_revision,
        role_id: role_id.to_owned(),
        brief_digest: brief_digest.to_owned(),
        usage_evidence_digest: usage_evidence_digest.to_owned(),
        session_guard_digest: Some(preflight.binding_digest()),
        usage_permit_id: Some(permit.permit_id),
        state: "issued".to_owned(),
        record_digest: String::new(),
    };
    record.record_digest = authorization_record_digest(&record)?;
    publish_authorization(target, path, expected, &record)
}

fn resume(arguments: &ResumeArguments) -> Result<ActionResult, AdapterError> {
    let mut changes = Vec::new();
    match resume_inner(arguments, &mut changes) {
        Err(error) if !changes.is_empty() => {
            let mut result = failure_result("ResumeWork", &error);
            result.changed_paths = changes;
            Ok(result)
        }
        outcome => outcome,
    }
}

#[allow(clippy::too_many_lines)]
fn resume_inner(
    arguments: &ResumeArguments,
    runtime_changed_paths: &mut Vec<String>,
) -> Result<ActionResult, AdapterError> {
    let capability_bytes =
        read_fresh_capability_file(&arguments.capabilities, MAX_EXPLICIT_FILE_BYTES)?;
    let capability = CapabilityResolution::parse_json(&capability_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    let target = PinnedTarget::open(&arguments.target)?;
    let plan_path = run_path(&arguments.run_id, "PLAN.md")?;
    let status_path = run_path(&arguments.run_id, "STATUS.md")?;
    let plan_bytes = target.read_required(&plan_path, MAX_EXPLICIT_FILE_BYTES)?;
    let status_bytes = target.read_required(&status_path, MAX_EXPLICIT_FILE_BYTES)?;
    let plan = RunPlan::parse_markdown(&plan_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    let status = RunStatusDocument::parse_markdown(&status_bytes)
        .map_err(|error| AdapterError::Verification(error.to_string()))?;
    status.validate_checkpoint().map_err(core_verification)?;
    if status.status().run_id != arguments.run_id {
        return Err(AdapterError::Verification(
            "STATUS.md run_id does not match requested run".to_owned(),
        ));
    }
    if as_set(plan.criteria()) != as_set(&status.status().required_criteria) {
        return Err(AdapterError::Verification(
            "PLAN.md criteria differ from STATUS.md".to_owned(),
        ));
    }
    enforce_owner_continuity(&status, &capability)?;
    let roles = load_active_roles(&target, &status.status().active_roles, &arguments.run_id)?;
    let verified_evidence = verify_checkpoint_evidence(&target, status.status())?;

    let support = status
        .owner_binding()
        .map_err(core_verification)?
        .subagent_support;
    let dispatchable = matches!(
        status.status().state,
        RunState::Executing | RunState::Verifying
    );
    if dispatchable
        && matches!(
            support,
            SupportLevel::Unsupported | SupportLevel::Unverified
        )
    {
        return Err(AdapterError::Unsupported(format!(
            "pinned subagent support is {support:?}; no dispatch brief was prepared"
        )));
    }
    let mut usage_failure = None;
    let mut unmeasured_notice = None;
    let mut unsaved_permit = None;
    let mut unsaved_history = None;
    let mut usage_evidence = None;
    let mut usage_next_action = None;
    let (briefs, usage_monitor) = 'dispatch: {
        if !dispatchable {
            break 'dispatch (
                Vec::new(),
                json!({
                    "dispatch_intent": arguments.dispatch_intent.as_str(),
                    "evaluated": false,
                    "outcome": "not_applicable",
                    "evidence_digest": null,
                    "window": null,
                }),
            );
        }
        if arguments.dispatch_intent == DispatchIntent::Manual {
            break 'dispatch (
                prepare_role_dispatch_briefs(&plan, &status, &roles, &capability)?,
                json!({
                    "dispatch_intent": "manual",
                    "evaluated": false,
                    "outcome": "not_requested",
                    "evidence_digest": null,
                    "window": null,
                }),
            );
        }
        if capability.host == Host::Antigravity {
            return Err(AdapterError::Unsupported(
                hive_core::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL.to_owned(),
            ));
        }
        let requested_account_digest = arguments.account_digest.as_deref();
        let role_id = arguments
            .role_id
            .as_deref()
            .ok_or_else(|| AdapterError::Internal("automatic role was not parsed".to_owned()))?;
        let installed = installed_usage_config(&target, arguments.user_root.as_deref())?;
        if installed.primary_host != capability.host {
            return Err(AdapterError::OwnerBlocked(
                "installed primary_host does not match the pinned run host".to_owned(),
            ));
        }
        let configured_threshold = installed.threshold;
        if arguments
            .threshold
            .is_some_and(|requested| requested != configured_threshold)
        {
            return Err(AdapterError::Input(format!(
                "--threshold must equal installed usage_stop_remaining_percent ({configured_threshold})"
            )));
        }
        let session_id = arguments.session_id.as_deref().ok_or_else(|| {
            AdapterError::Input("automatic dispatch requires a host session id".to_owned())
        })?;
        let process_id = arguments.process_id.filter(|pid| *pid > 0).ok_or_else(|| {
            AdapterError::Input("automatic dispatch requires a positive host process id".to_owned())
        })?;
        if let Some(binding) = &status.status().continuation {
            if binding.cancel_requested
                || binding.session_binding_digest != sha256_digest(session_id.as_bytes())
            {
                return Err(AdapterError::Safety("run is cancelled or bound to another host session; inspect its checkpoint before automatic dispatch".to_owned()));
            }
        }
        let selected_role = roles
            .iter()
            .find(|loaded| loaded.role_id == role_id)
            .ok_or_else(|| {
                AdapterError::Input(format!(
                    "automatic role is not active for this run: {role_id}"
                ))
            })?;
        let brief =
            prepare_dispatch_brief(&plan, &status, &selected_role.document, Some(&capability))
                .map_err(map_dispatch_error)?;
        let (authorization_id, brief_digest, authorization_path) =
            authorization_binding(&arguments.run_id, status.status().revision, role_id, &brief)?;
        let authorization_snapshot = existing_authorization(
            &target,
            &authorization_path,
            &authorization_id,
            &arguments.run_id,
            status.status().revision,
            role_id,
            &brief_digest,
        )?;
        if authorization_snapshot.is_none() {
            usage_failure = Some((
                "hive.usage-unknown",
                "automatic dispatch authorization was already issued for this exact brief"
                    .to_owned(),
            ));
            (
                Vec::new(),
                json!({
                    "dispatch_intent": "automatic",
                    "evaluated": false,
                    "outcome": "already_issued",
                    "evidence_digest": null,
                    "window": null,
                    "configured_threshold_percent": configured_threshold,
                    "history": "not_sampled",
                    "authorization_id": authorization_id,
                    "role_id": role_id,
                    "host_scope": installed.primary_host,
                }),
            )
        } else {
            let Some(authorization_snapshot) = authorization_snapshot else {
                unreachable!("existing authorization is handled by the replay branch")
            };
            let host_name = match installed.primary_host {
                Host::Codex => "codex",
                Host::Claude => "claude",
                Host::Antigravity => "antigravity",
            };
            let mut history = None;
            let task_id = format!("{}:{role_id}", arguments.run_id);
            let authorization = match crate::usage_control::authorize_automatic_dispatch(
                &crate::usage_control::AutomaticRequest {
                    target: &arguments.target,
                    host: host_name,
                    session_id,
                    process_id,
                    user_root: arguments.user_root.as_deref(),
                    kind: crate::usage_control::AutomaticKind::RunResume,
                    task_id: &task_id,
                    run_id: Some(&arguments.run_id),
                    account: requested_account_digest,
                },
                |snapshot| {
                    // Reject malformed/foreign history before the shared check can write runtime state.
                    if installed.policy_schema_version == 1 {
                        history = Some(read_usage_history(&target, &snapshot.account_digest)?);
                    }
                    Ok(())
                },
            ) {
                Ok(authorization) => authorization,
                Err(error) => {
                    // A usage refusal keeps the recovery view of the run; other errors do not.
                    let Some((code, reason)) = crate::usage_control::refusal_parts(&error) else {
                        return Err(error);
                    };
                    let outcome = if code.starts_with("hive.usage-auto-") {
                        "limited"
                    } else {
                        "unknown"
                    };
                    usage_failure = Some((code, reason));
                    break 'dispatch (
                        Vec::new(),
                        json!({"dispatch_intent":"automatic","evaluated":false,"outcome":outcome,
                        "evidence_digest":null,"window":null,"configured_threshold_percent":configured_threshold,
                        "history":"not_sampled","authorization_id":null,"role_id":role_id,"host_scope":installed.primary_host,
                        "session_id_digest":sha256_digest(session_id.as_bytes()),"process_id":process_id}),
                    );
                }
            };
            let preflight = &authorization.preflight;
            runtime_changed_paths.extend(preflight.result.changed_paths.iter().cloned());
            let configured_threshold = preflight
                .result
                .data
                .as_ref()
                .and_then(|data| data["threshold_remaining_percent"].as_u64())
                .and_then(|value| u8::try_from(value).ok())
                .filter(|value| (0..=99).contains(value))
                .unwrap_or(configured_threshold);
            if arguments
                .threshold
                .is_some_and(|requested| requested != configured_threshold)
            {
                return Err(AdapterError::Conflict(
                    "usage threshold changed during dispatch preparation".to_owned(),
                ));
            }
            if preflight.result.exit_code != 0 {
                let history_state = history
                    .as_ref()
                    .map_or("not_sampled", |(_, _, _, state)| *state);
                if let (Some(snapshot), Some((path, expected, _, _))) =
                    (preflight.snapshot(), history.as_ref())
                {
                    unsaved_history = keep_usage_history(
                        &target,
                        path,
                        expected,
                        &snapshot.core_snapshots(),
                        runtime_changed_paths,
                    )?;
                }
                let evidence_digest = preflight
                    .result
                    .data
                    .as_ref()
                    .and_then(|data| data["evidence_digest"].as_str());
                let window = preflight
                    .result
                    .data
                    .as_ref()
                    .and_then(|data| data["selected_window"].as_str());
                usage_evidence = preflight.snapshot().map(|snapshot| UsageMonitorEvidence {
                    digest: snapshot.evidence_digest(),
                    window: snapshot.selected_window_label(),
                });
                usage_next_action.clone_from(&preflight.result.next_action);
                usage_failure = Some((preflight.result.code, preflight.result.message.clone()));
                break 'dispatch (
                    Vec::new(),
                    json!({"dispatch_intent":"automatic","evaluated":false,"outcome":"unknown",
                    "evidence_digest":evidence_digest,"window":window,"configured_threshold_percent":configured_threshold,
                    "history":history_state,"authorization_id":null,"role_id":role_id,"host_scope":installed.primary_host,
                    "session_id_digest":sha256_digest(session_id.as_bytes()),"process_id":process_id,
                    "preflight":preflight.result.data}),
                );
            }
            let version_two_policy = preflight
                .result
                .data
                .as_ref()
                .is_some_and(|data| data["policy_schema_version"] == 2);
            if version_two_policy
                || matches!(
                    preflight.result.code,
                    "hive.usage-session-bypassed"
                        | "hive.usage-disabled"
                        | "hive.usage-preflight-disabled"
                )
            {
                let evidence_digest = preflight.snapshot().map_or_else(
                    || preflight.binding_digest(),
                    crate::usage::NormalizedSnapshot::evidence_digest,
                );
                let window = preflight
                    .snapshot()
                    .map(crate::usage::NormalizedSnapshot::selected_window_label);
                let evaluated = preflight.snapshot().is_some();
                usage_evidence = preflight.snapshot().map(|snapshot| UsageMonitorEvidence {
                    digest: snapshot.evidence_digest(),
                    window: snapshot.selected_window_label(),
                });
                if issue_dispatch_authorization(
                    &target,
                    &authorization_path,
                    &authorization_snapshot,
                    &authorization_id,
                    &arguments.run_id,
                    status.status().revision,
                    role_id,
                    &brief_digest,
                    &evidence_digest,
                    &authorization,
                )? {
                    runtime_changed_paths.push(portable_relative_path(&authorization_path));
                }
                unsaved_permit = authorization.unsaved_warning();
                unmeasured_notice = authorization.unmeasured_notice();
                break 'dispatch (
                    vec![brief],
                    json!({
                        "dispatch_intent": "automatic",
                        "evaluated": evaluated,
                        "outcome": if preflight.result.code == "hive.usage-observation-warning" {"observation-unavailable"} else if evaluated {"authorized"} else {"disabled"},
                        "policy_evaluated": true,
                        "monitor_enabled": preflight.result.code != "hive.usage-disabled",
                        "observation_required": preflight.result.data.as_ref().is_some_and(|data| data["observation_required"] == true),
                        "evidence_digest": evidence_digest,
                        "window": window,
                        "configured_threshold_percent": configured_threshold,
                        "history": if evaluated {"session-policy-baseline"} else {"not_sampled"},
                        "authorization_id": authorization_id,
                        "role_id": role_id,
                        "host_scope": installed.primary_host,
                        "session_id_digest": sha256_digest(session_id.as_bytes()),
                        "process_id": process_id,
                        "session_guard_digest": preflight.binding_digest(),
                        "notice": preflight.result.data.as_ref().and_then(|data| data.get("notice")),
                        "notices": preflight.result.data.as_ref().and_then(|data| data.get("notices")),
                    }),
                );
            }
            let sampled_at = SystemTime::now();
            let snapshot = preflight.snapshot().ok_or_else(|| {
                AdapterError::Safety("allowed dispatch has no current usage snapshot".to_owned())
            })?;
            let usage_scope_digest = &snapshot.account_digest;
            let (history_path, history_snapshot, previous_snapshots, history_state) = history
                .ok_or_else(|| {
                    AdapterError::Safety(
                        "usage history was not validated before dispatch".to_owned(),
                    )
                })?;
            // A refilled limit starts a new history; it never holds the run back.
            let previous_snapshots = if hive_core::usage_policy::detect_usage_reset(
                &snapshot.core_snapshots(),
                &previous_snapshots,
            )
            .is_some()
            {
                Vec::new()
            } else {
                previous_snapshots
            };
            let dispatch_result = qualify_and_dispatch_snapshot(
                snapshot,
                usage_scope_digest,
                configured_threshold,
                &previous_snapshots,
                sampled_at,
                current_usage_unix_seconds,
                || Ok::<DispatchBrief, AdapterError>(brief),
            );
            match dispatch_result {
                Ok(authorized) => {
                    let observation = authorized.observation;
                    let evidence = observation.evidence;
                    let brief = authorized.value?;
                    unsaved_history = keep_usage_history(
                        &target,
                        &history_path,
                        &history_snapshot,
                        &observation.snapshots,
                        runtime_changed_paths,
                    )?;
                    if issue_dispatch_authorization(
                        &target,
                        &authorization_path,
                        &authorization_snapshot,
                        &authorization_id,
                        &arguments.run_id,
                        status.status().revision,
                        role_id,
                        &brief_digest,
                        &evidence.digest,
                        &authorization,
                    )? {
                        runtime_changed_paths.push(portable_relative_path(&authorization_path));
                    }
                    unsaved_permit = authorization.unsaved_warning();
                    let briefs = vec![brief];
                    let data = json!({
                        "dispatch_intent": "automatic",
                        "evaluated": true,
                        "policy_evaluated": true,
                        "monitor_enabled": true,
                        "observation_required": true,
                        "outcome": "authorized",
                        "evidence_digest": evidence.digest,
                        "window": evidence.window,
                        "configured_threshold_percent": configured_threshold,
                        "history": history_state,
                        "authorization_id": authorization_id,
                        "role_id": role_id,
                        "host_scope": installed.primary_host,
                        "session_id_digest": sha256_digest(session_id.as_bytes()),
                        "process_id": process_id,
                        "session_guard_digest": preflight.binding_digest(),
                    });
                    usage_evidence = Some(evidence);
                    (briefs, data)
                }
                Err(error) => {
                    if let Some(observation) = automatic_observation(&error) {
                        unsaved_history = keep_usage_history(
                            &target,
                            &history_path,
                            &history_snapshot,
                            &observation.snapshots,
                            runtime_changed_paths,
                        )?;
                    }
                    let failure = resume_usage_failure(error);
                    let data = json!({
                        "dispatch_intent": "automatic",
                        "evaluated": false,
                        "outcome": failure.outcome,
                        "evidence_digest": failure.evidence.as_ref().map(|item| item.digest.as_str()),
                        "window": failure.evidence.as_ref().map(|item| item.window),
                        "configured_threshold_percent": configured_threshold,
                        "history": history_state,
                        "authorization_id": null,
                        "role_id": role_id,
                        "host_scope": installed.primary_host,
                    });
                    usage_evidence = failure.evidence;
                    usage_next_action = failure.next_action;
                    usage_failure = Some((failure.code, failure.message));
                    (Vec::new(), data)
                }
            }
        }
    };
    let recovery_roles = roles
        .iter()
        .map(LoadedRole::recovery_data)
        .collect::<Result<Vec<_>, _>>()?;
    let evidence_data = verified_evidence
        .iter()
        .map(|item| {
            json!({
                "locator": item.locator,
                "digest": item.digest,
            })
        })
        .collect::<Vec<_>>();
    let plan_markdown = String::from_utf8(plan_bytes.clone())
        .map_err(|_| AdapterError::Verification("PLAN.md must be UTF-8".to_owned()))?;
    let status_body = String::from_utf8(status.body().to_vec())
        .map_err(|_| AdapterError::Verification("STATUS.md body must be UTF-8".to_owned()))?;
    let data = json!({
        "run_id": arguments.run_id,
        "state": status.status().state,
        "next_action": status.status().next_action,
        "plan_markdown": plan_markdown,
        "plan_digest": sha256_digest(&plan_bytes),
        "status": status.status(),
        "status_body": status_body,
        "status_digest": sha256_digest(&status_bytes),
        "roles": recovery_roles,
        "evidence": evidence_data,
        "dispatch_briefs": briefs,
        "recovery_only": !dispatchable || usage_failure.is_some(),
        "usage_monitor": usage_monitor,
        "spawned": false
    });
    let state_blocked = matches!(
        status.status().state,
        RunState::Blocked | RunState::UsageLimited
    );
    let blocked = state_blocked || usage_failure.is_some();
    let (code, message) = if let Some((code, message)) = usage_failure.as_ref() {
        (*code, message.clone())
    } else if state_blocked {
        (
            "hive.run-resume-blocked",
            "run is blocked; recovery data was loaded without dispatch".to_owned(),
        )
    } else if dispatchable {
        (
            "hive.run-resume-prepared",
            if arguments.dispatch_intent == DispatchIntent::Automatic {
                "automatic dispatch data prepared without spawning".to_owned()
            } else {
                "manual unevaluated dispatch data prepared without spawning".to_owned()
            },
        )
    } else {
        (
            "hive.run-recovery-loaded",
            "durable recovery data loaded without a hidden transition".to_owned(),
        )
    };
    let mut data = data;
    let mut message = message;
    if let Some(line) = unsaved_history {
        data["usage_history_warning"] = json!(line);
        message = format!("{message}\n{line}");
    }
    if let Some(line) = unsaved_permit {
        crate::usage_control::warn_unsaved(&mut message, &mut data, &line);
    }
    let message = match unmeasured_notice {
        Some(line) => {
            data["unmeasured_notice"] = json!(line);
            format!("{message}\n{line}")
        }
        None => message,
    };
    let mut result_evidence = vec![
        Evidence {
            kind: "file",
            locator: arguments.capabilities.display().to_string(),
            digest: sha256_digest(&capability_bytes),
        },
        Evidence {
            kind: "file",
            locator: portable_relative_path(&plan_path),
            digest: sha256_digest(&plan_bytes),
        },
        Evidence {
            kind: "file",
            locator: portable_relative_path(&status_path),
            digest: sha256_digest(&status_bytes),
        },
    ];
    if let Some(evidence) = usage_evidence {
        result_evidence.push(Evidence {
            kind: "report",
            locator: format!("usage-snapshots:normalized:{}", evidence.window),
            digest: evidence.digest,
        });
    }
    Ok(ActionResult {
        schema_version: 1,
        action: "ResumeWork",
        status: if blocked { "blocked" } else { "success" },
        exit_code: if blocked { 3 } else { 0 },
        code,
        message,
        changed_paths: runtime_changed_paths.clone(),
        evidence: result_evidence,
        next_action: usage_next_action.or_else(|| status.status().next_action.clone()),
        data: Some(data),
    })
}

fn prepare_role_dispatch_briefs(
    plan: &RunPlan,
    status: &RunStatusDocument,
    roles: &[LoadedRole],
    capability: &CapabilityResolution,
) -> Result<Vec<DispatchBrief>, AdapterError> {
    roles
        .iter()
        .map(|loaded| {
            prepare_dispatch_brief(plan, status, &loaded.document, Some(capability))
                .map_err(map_dispatch_error)
        })
        .collect()
}

struct ResumeUsageFailure {
    code: &'static str,
    message: String,
    outcome: &'static str,
    evidence: Option<UsageMonitorEvidence>,
    next_action: Option<String>,
}

fn automatic_observation(error: &AutomaticDispatchError) -> Option<&UsageObservation> {
    match error {
        AutomaticDispatchError::Blocked(observation)
        | AutomaticDispatchError::Permit(_, observation) => Some(observation),
        AutomaticDispatchError::Sensor(_)
        | AutomaticDispatchError::InvalidPolicy
        | AutomaticDispatchError::Unknown(_) => None,
    }
}

fn resume_usage_failure(error: AutomaticDispatchError) -> ResumeUsageFailure {
    match error {
        AutomaticDispatchError::Blocked(observation) => ResumeUsageFailure {
            code: "hive.usage-limited",
            message: "subscription usage is at or below the automatic dispatch threshold"
                .to_owned(),
            outcome: "limited",
            evidence: Some(observation.evidence),
            next_action: None,
        },
        AutomaticDispatchError::Sensor(error) => {
            let next_action = match error {
                SensorError::FallbackRequired(host) => {
                    Some(crate::usage::fallback_install_next_action(host))
                }
                _ => None,
            };
            ResumeUsageFailure {
                code: "hive.usage-unknown",
                message: error.to_string(),
                outcome: "unknown",
                evidence: None,
                next_action,
            }
        }
        AutomaticDispatchError::InvalidPolicy => ResumeUsageFailure {
            code: "hive.usage-unknown",
            message: "automatic dispatch usage policy is invalid".to_owned(),
            outcome: "unknown",
            evidence: None,
            next_action: None,
        },
        AutomaticDispatchError::Unknown(observation) => ResumeUsageFailure {
            code: "hive.usage-unknown",
            message: "subscription usage could not authorize automatic dispatch".to_owned(),
            outcome: "unknown",
            evidence: Some(observation.evidence),
            next_action: None,
        },
        AutomaticDispatchError::Permit(error, observation) => ResumeUsageFailure {
            code: "hive.usage-unknown",
            message: format!("automatic dispatch usage permit was rejected: {error:?}"),
            outcome: "unknown",
            evidence: Some(observation.evidence),
            next_action: None,
        },
    }
}

fn current_usage_unix_seconds() -> Result<i64, SensorError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .ok_or(SensorError::Malformed)
}

fn enforce_owner_continuity(
    status: &RunStatusDocument,
    capability: &CapabilityResolution,
) -> Result<(), AdapterError> {
    let binding = status.owner_binding().map_err(core_verification)?;
    match verify_owner_continuity(&binding, Some(capability)) {
        OwnerContinuity::Matched => Ok(()),
        OwnerContinuity::Blocked(reason) => Err(AdapterError::OwnerBlocked(format!(
            "run owner continuity blocked: {reason:?}"
        ))),
        OwnerContinuity::Unsupported(reason) => Err(AdapterError::OwnerUnsupported(format!(
            "run owner continuity unsupported: {reason:?}"
        ))),
    }
}

fn map_dispatch_error(error: DispatchContractError) -> AdapterError {
    match error {
        DispatchContractError::Blocked(reason) => {
            AdapterError::OwnerBlocked(format!("dispatch blocked: {reason:?}"))
        }
        DispatchContractError::Unsupported(reason) => {
            AdapterError::OwnerUnsupported(format!("dispatch unsupported: {reason:?}"))
        }
        other => AdapterError::Verification(other.to_string()),
    }
}

fn core_verification(error: impl std::fmt::Display) -> AdapterError {
    AdapterError::Verification(error.to_string())
}

pub(crate) fn run_path(run_id: &str, file_name: &str) -> Result<PathBuf, AdapterError> {
    let relative = Path::new(".hive").join("runs").join(run_id).join(file_name);
    validate_project_relative(&relative)
        .map_err(|error| AdapterError::Input(format!("unsafe run id: {error}")))?;
    Ok(relative)
}

pub(crate) fn role_path(role_id: &str) -> Result<PathBuf, AdapterError> {
    let relative = Path::new(".hive")
        .join("team")
        .join("roles")
        .join(format!("{role_id}.md"));
    validate_project_relative(&relative)
        .map_err(|error| AdapterError::Input(format!("unsafe role id: {error}")))?;
    Ok(relative)
}

pub(crate) fn portable_relative_path(path: &Path) -> String {
    path.iter()
        .map(OsStr::to_string_lossy)
        .collect::<Vec<_>>()
        .join("/")
}

struct LoadedRole {
    role_id: String,
    relative: PathBuf,
    bytes: Vec<u8>,
    document: RoleDocument,
    handoff_relative: PathBuf,
    handoff_bytes: Vec<u8>,
}

impl LoadedRole {
    fn result_evidence(&self) -> Vec<Evidence> {
        vec![
            Evidence {
                kind: "file",
                locator: portable_relative_path(&self.relative),
                digest: sha256_digest(&self.bytes),
            },
            Evidence {
                kind: "file",
                locator: portable_relative_path(&self.handoff_relative),
                digest: sha256_digest(&self.handoff_bytes),
            },
        ]
    }

    fn recovery_data(&self) -> Result<Value, AdapterError> {
        let body = String::from_utf8(self.document.body().to_vec())
            .map_err(|_| AdapterError::Verification("role body must be UTF-8".to_owned()))?;
        let handoff = crate::role::handoff_entry(
            &self.handoff_bytes,
            &self.role_id,
            self.document
                .profile()
                .current_assignment
                .as_deref()
                .ok_or_else(|| {
                    AdapterError::Verification("active role assignment is missing".to_owned())
                })?,
        )?;
        Ok(json!({
            "profile": self.document.profile(),
            "body": body,
            "body_digest": sha256_digest(self.document.body()),
            "handoff": handoff,
            "handoff_digest": sha256_digest(&self.handoff_bytes)
        }))
    }
}

fn load_active_roles(
    target: &PinnedTarget,
    role_ids: &[String],
    run_id: &str,
) -> Result<Vec<LoadedRole>, AdapterError> {
    let expected_handoff = run_path(run_id, "HANDOFF.md")?;
    let expected_handoff_text = portable_relative_path(&expected_handoff);
    let mut loaded = Vec::with_capacity(role_ids.len());
    for role_id in role_ids {
        let relative = role_path(role_id)?;
        let bytes = target.read_required(&relative, MAX_EXPLICIT_FILE_BYTES)?;
        let document = RoleDocument::parse(&bytes, role_id).map_err(core_verification)?;
        document.validate_runtime().map_err(core_verification)?;
        if document.profile().current_assignment.as_deref() != Some(run_id) {
            return Err(AdapterError::Conflict(format!(
                "active role {role_id} is not assigned to run {run_id}"
            )));
        }
        if document.profile().handoff_path.as_deref() != Some(expected_handoff_text.as_str()) {
            return Err(AdapterError::Conflict(format!(
                "active role {role_id} does not reference the exact run handoff"
            )));
        }
        let handoff_bytes = target.read_required(&expected_handoff, MAX_EXPLICIT_FILE_BYTES)?;
        crate::role::validate_handoff_document(&handoff_bytes, role_id, run_id)?;
        loaded.push(LoadedRole {
            role_id: role_id.clone(),
            relative,
            bytes,
            document,
            handoff_relative: expected_handoff.clone(),
            handoff_bytes,
        });
    }
    Ok(loaded)
}

fn verify_checkpoint_evidence(
    target: &PinnedTarget,
    status: &RunStatus,
) -> Result<Vec<Evidence>, AdapterError> {
    let mut locators = BTreeSet::new();
    locators.extend(status.latest_evidence.iter().cloned());
    for values in status.criterion_evidence.values() {
        locators.extend(values.iter().cloned());
    }
    let mut total = 0_usize;
    let mut verified = Vec::with_capacity(locators.len());
    for locator in locators {
        let (path, expected_digest) = locator.split_once('#').ok_or_else(|| {
            AdapterError::Verification(format!("evidence locator lacks digest: {locator}"))
        })?;
        let relative = Path::new(path);
        let bytes = target.read_required(relative, MAX_EVIDENCE_FILE_BYTES)?;
        total = total
            .checked_add(bytes.len())
            .ok_or_else(|| AdapterError::Verification("evidence byte count overflow".to_owned()))?;
        if total > MAX_TOTAL_EVIDENCE_BYTES {
            return Err(AdapterError::Verification(
                "verified evidence exceeds the bounded aggregate".to_owned(),
            ));
        }
        let actual = sha256_digest(&bytes);
        if actual != expected_digest {
            return Err(AdapterError::Verification(format!(
                "evidence digest mismatch at {path}"
            )));
        }
        verified.push(Evidence {
            kind: "file",
            locator,
            digest: actual,
        });
    }
    Ok(verified)
}

fn as_set(values: &[String]) -> BTreeSet<String> {
    values.iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::{
        checkpoint, continuation_adapter, parse_resume_arguments, publish_parent_file,
        publish_parent_file_with_hook, publish_parent_file_with_hooks,
        read_explicit_file_with_metadata_and_hooks, resume, run_run, CheckpointArguments,
        DispatchIntent, FileSnapshot, ResumeArguments,
    };
    #[cfg(unix)]
    use super::{read_explicit_file, PinnedTarget};
    use cap_std::ambient_authority;
    use cap_std::fs::Dir;
    use hive_core::sha256_digest;
    use serde_json::json;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    const CAPABILITY: &[u8] =
        include_bytes!("../../../tests/fixtures/setup/capabilities-codex-omx.json");
    const ABSENT_CAPABILITY: &[u8] =
        include_bytes!("../../../tests/fixtures/setup/capabilities-absent.json");

    #[test]
    fn exact_removal_streams_large_files_and_restores_changed_bytes() {
        let directory = crate::test_tempdir();
        let parent = Dir::open_ambient_dir(directory.path(), ambient_authority()).unwrap();
        let name = OsStr::new("hive-old.exe");
        let path = directory.path().join(name);
        for length in [0, super::MAX_EXPLICIT_FILE_BYTES, 51 * 1024 * 1024 + 17] {
            let expected = vec![0x5a; length];
            fs::write(&path, &expected).unwrap();
            assert!(super::remove_parent_file(&parent, name, &expected).unwrap());
            assert!(!path.exists());
            assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        }
        let expected = vec![0x5a; super::MAX_EXPLICIT_FILE_BYTES + 17];
        for change in [0, 1, 2] {
            let mut actual = expected.clone();
            match change {
                0 => *actual.last_mut().unwrap() ^= 1,
                1 => actual.push(0),
                _ => {
                    actual.pop();
                }
            }
            fs::write(&path, &actual).unwrap();
            assert!(super::remove_parent_file(&parent, name, &expected).is_err());
            assert_eq!(fs::read(&path).unwrap(), actual);
            assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        }
    }

    #[cfg(windows)]
    #[test]
    fn exact_removal_preserves_a_large_windows_file_without_delete_sharing() {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = crate::test_tempdir();
        let parent = Dir::open_ambient_dir(directory.path(), ambient_authority()).unwrap();
        let name = OsStr::new("hive-in-use.exe");
        let path = directory.path().join(name);
        let expected = vec![0x5a; super::MAX_EXPLICIT_FILE_BYTES + 17];
        fs::write(&path, &expected).unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(super::remove_parent_file(&parent, name, &expected).is_err());
        assert_eq!(fs::read(&path).unwrap(), expected);
        drop(held);
        assert!(super::remove_parent_file(&parent, name, &expected).unwrap());
    }

    #[test]
    fn continuation_adapter_maps_host_native_owners_without_mutation() {
        for (host, task_kind) in [("codex", "goal"), ("claude", "task")] {
            let owner = json!({
                "host": host,
                "host_version": "fixture",
                "surface": "cli",
                "external_runtime": null,
                "resolved_owner": "host-native",
                "resolution_evidence_digest": format!("sha256:{}", "0".repeat(64)),
                "subagent_support": "supported",
            });
            let adapter = continuation_adapter(Some(&owner));
            assert_eq!(adapter["support"], "requires-host-capability");
            assert_eq!(adapter["task_kind"], task_kind);
            assert_eq!(adapter["stop_event"], "Stop");
            assert_eq!(adapter["mutation"], false);
        }
        let external = json!({
            "host": "codex",
            "host_version": "fixture",
            "surface": "cli",
            "external_runtime": "omx",
            "resolved_owner": "omx",
            "resolution_evidence_digest": format!("sha256:{}", "0".repeat(64)),
            "subagent_support": "supported",
        });
        assert_eq!(
            continuation_adapter(Some(&external))["reason"],
            "external-owner"
        );
        let antigravity = json!({
            "host": "antigravity",
            "host_version": "fixture",
            "surface": "cli",
            "external_runtime": null,
            "resolved_owner": "host-native",
            "resolution_evidence_digest": format!("sha256:{}", "0".repeat(64)),
            "subagent_support": "supported",
        });
        let refused = continuation_adapter(Some(&antigravity));
        assert_eq!(refused["support"], "unsupported");
        assert_eq!(refused["reason"], "terms-of-service");
        assert_eq!(
            refused["message"],
            hive_core::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
    }

    fn canonical(path: &Path) -> PathBuf {
        path.canonicalize().expect("canonical path")
    }

    fn role_bytes(role_id: &str) -> Vec<u8> {
        format!(
            "---\n{{\"allowed_capabilities\":[\"filesystem-read\"],\"context_paths\":[\"docs/\"],\"current_assignment\":\"run-1\",\"display_name\":\"Role\",\"handoff_path\":\".hive/runs/run-1/HANDOFF.md\",\"non_responsibilities\":[\"other\"],\"responsibilities\":[\"work\"],\"role_id\":\"{role_id}\",\"schema_version\":1,\"verification_duties\":[\"verify\"],\"write_scope\":[\".hive/runs/\"]}}\n---\n# {role_id}\n"
        )
        .into_bytes()
    }

    fn shared_handoff(role_id: &str) -> Vec<u8> {
        let mut handoffs = serde_json::Map::new();
        handoffs.insert(
            role_id.to_owned(),
            json!({
                "markdown": "continue",
                "updated_at": "2026-07-24T00:00:00Z"
            }),
        );
        let value = json!({
            "schema_version": 1,
            "run_id": "run-1",
            "updated_at": "2026-07-24T00:00:00Z",
            "handoffs": handoffs
        });
        let frontmatter =
            serde_json_canonicalizer::to_string(&value).expect("canonical handoff JSON");
        format!("---\n{frontmatter}\n---\n# Role handoffs\n").into_bytes()
    }

    fn setup_run() -> (TempDir, PathBuf, PathBuf) {
        let temp = TempDir::new().expect("temporary consumer");
        let target = canonical(temp.path());
        fs::create_dir_all(target.join(".hive/team/roles")).expect("role directory");
        fs::create_dir_all(target.join(".hive/runs/run-1/evidence")).expect("run directory");
        fs::write(
            target.join(".hive/runs/run-1/PLAN.md"),
            "# Plan\n\n- [ ] [build] build succeeds\n- [ ] [tests] tests pass\n",
        )
        .expect("plan");
        fs::write(
            target.join(".hive/team/roles/reviewer.md"),
            role_bytes("reviewer"),
        )
        .expect("role");
        fs::write(
            target.join(".hive/runs/run-1/HANDOFF.md"),
            shared_handoff("reviewer"),
        )
        .expect("handoff");
        let capability = target.join("capability.json");
        fs::write(&capability, CAPABILITY).expect("capability");
        (temp, target, capability)
    }

    fn write_usage_config(target: &Path, enabled: bool, fallback_enabled: bool) {
        fs::create_dir_all(target.join(".hive/config")).expect("config directory");
        let version = env!("CARGO_PKG_VERSION");
        fs::write(
            target.join(".hive/config/harness.toml"),
            format!(
                "schema_version = 1\nharness_version = \"{version}\"\nsource_release_version = \"{version}\"\nprimary_host = \"codex\"\nusage_monitor_enabled = {enabled}\ncodexbar_fallback_enabled = {fallback_enabled}\nusage_stop_remaining_percent = 20\n"
            ),
        )
        .expect("usage config");
    }

    fn write_checkpoint_request(
        target: &Path,
        expected_revision: u64,
        updated_at: &str,
        passed: &[&str],
        evidence: Option<&str>,
    ) -> PathBuf {
        let passed = passed.to_vec();
        let criterion_evidence =
            evidence.map_or_else(|| json!({}), |locator| json!({"build": [locator]}));
        let latest_evidence = evidence.map_or_else(Vec::new, |locator| vec![locator]);
        let request = json!({
            "schema_version": 1,
            "run_id": "run-1",
            "expected_revision": expected_revision,
            "state": "executing",
            "passed_criteria": passed,
            "failed_criteria": [],
            "blocked_criteria": [],
            "active_roles": ["reviewer"],
            "next_action": "continue",
            "latest_evidence": latest_evidence,
            "blocker": null,
            "resume_note": null,
            "criterion_evidence": criterion_evidence,
            "updated_at": updated_at
        });
        let timestamp_digest = sha256_digest(updated_at.as_bytes());
        let path = target.join(format!(
            "checkpoint-{expected_revision}-{}.json",
            &timestamp_digest[7..15]
        ));
        fs::write(
            &path,
            serde_json::to_vec(&request).expect("checkpoint JSON"),
        )
        .expect("checkpoint request");
        path
    }

    fn write_custom_checkpoint_request(
        target: &Path,
        state: &str,
        blocker: Option<&str>,
    ) -> PathBuf {
        let request = json!({
            "schema_version": 1,
            "run_id": "run-1",
            "expected_revision": 0,
            "state": state,
            "passed_criteria": [],
            "failed_criteria": [],
            "blocked_criteria": ["build", "tests"],
            "active_roles": ["reviewer"],
            "next_action": "continue",
            "latest_evidence": [],
            "blocker": blocker,
            "resume_note": null,
            "criterion_evidence": {},
            "updated_at": "2026-07-24T00:00:00Z"
        });
        let path = target.join(format!("checkpoint-{state}.json"));
        fs::write(
            &path,
            serde_json::to_vec(&request).expect("checkpoint JSON"),
        )
        .expect("checkpoint request");
        path
    }

    fn write_unsupported_capability(target: &Path) -> PathBuf {
        let mut value: serde_json::Value =
            serde_json::from_slice(ABSENT_CAPABILITY).expect("absent capability");
        value["capabilities"]["subagents"] = json!("unsupported");
        value
            .as_object_mut()
            .expect("capability object")
            .remove("evidence_digest");
        let canonical =
            serde_json_canonicalizer::to_vec(&value).expect("canonical capability body");
        value["evidence_digest"] = json!(sha256_digest(&canonical));
        let path = target.join("unsupported-capability.json");
        fs::write(
            &path,
            serde_json::to_vec(&value).expect("unsupported capability"),
        )
        .expect("capability");
        path
    }

    #[test]
    fn atomic_publication_creates_updates_and_rejects_stale_bytes() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let directory =
            Dir::open_ambient_dir(&root, ambient_authority()).expect("capability directory");
        publish_parent_file(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::Missing,
            b"one",
        )
        .expect("create");
        assert_eq!(fs::read(root.join("status")).expect("created"), b"one");
        publish_parent_file(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::File(b"one".to_vec()),
            b"two",
        )
        .expect("update");
        assert_eq!(fs::read(root.join("status")).expect("updated"), b"two");
        let error = publish_parent_file(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::File(b"one".to_vec()),
            b"three",
        )
        .expect_err("stale bytes");
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
        assert_eq!(fs::read(root.join("status")).expect("preserved"), b"two");
    }

    /// OV170-335: a reader during the replacement sees the old or the new record, never none.
    #[test]
    fn a_runtime_record_is_never_missing_while_it_is_replaced() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let relative = Path::new(".hive/runtime/usage-monitor/record.json");
        let record = |value: u32| format!("{{\"value\":{value}}}").into_bytes();
        let target = super::PinnedTarget::open_usage(&root).expect("root");
        target
            .publish_runtime(relative, &FileSnapshot::Missing, &record(0))
            .expect("first record");
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let readers: Vec<_> = (0..3)
                .map(|_| {
                    scope.spawn(|| {
                        let target = super::PinnedTarget::open_usage(&root).expect("root");
                        let mut reads = 0_u32;
                        while !done.load(std::sync::atomic::Ordering::Relaxed) {
                            let bytes = target.read_optional(relative, 1024).expect("readable");
                            assert!(bytes.is_some(), "missing after {reads} reads");
                            reads += 1;
                        }
                        reads
                    })
                })
                .collect();
            let written = (1..200).try_for_each(|value| {
                target
                    .publish_runtime(
                        relative,
                        &FileSnapshot::File(record(value - 1)),
                        &record(value),
                    )
                    .map(|_| ())
            });
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            written.expect("every replacement");
            for reader in readers {
                assert!(reader.join().expect("no reader saw it missing") > 0);
            }
        });
    }

    /// OV170-335: a process killed at the last step before the replacement leaves the old record.
    #[test]
    fn a_kill_during_the_replacement_keeps_the_old_record() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        fs::write(root.join("record"), b"old").expect("old");
        let directory =
            Dir::open_ambient_dir(&root, ambient_authority()).expect("capability directory");
        let replace = |hook: &mut dyn FnMut() -> std::io::Result<()>| {
            super::replace_parent_file_with_hook(
                &directory,
                OsStr::new("record"),
                &FileSnapshot::File(b"old".to_vec()),
                b"new",
                hook,
            )
        };
        // Unwinding out of the hook runs no cleanup, as a kill does.
        let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            replace(&mut || std::panic::resume_unwind(Box::new("killed")))
        }));
        assert!(killed.is_err());
        assert_eq!(fs::read(root.join("record")).expect("old record"), b"old");
        replace(&mut || Ok(())).expect("the next writer goes on");
        assert_eq!(fs::read(root.join("record")).expect("new record"), b"new");
    }

    /// OV170-335: of writers that read the same record, exactly one replaces it.
    #[test]
    fn of_two_writers_of_one_runtime_record_one_wins() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let relative = Path::new(".hive/runtime/permit.json");
        for round in 0..20 {
            let target = super::PinnedTarget::open_usage(&root).expect("root");
            let before = target.snapshot(relative).expect("before");
            let barrier = std::sync::Barrier::new(4);
            let won = std::thread::scope(|scope| {
                let writers: Vec<_> = (0..4)
                    .map(|writer| {
                        let (before, barrier, root) = (&before, &barrier, &root);
                        scope.spawn(move || {
                            let target = super::PinnedTarget::open_usage(root).expect("root");
                            let bytes = format!("{round}-{writer}");
                            barrier.wait();
                            match target.publish_runtime(relative, before, bytes.as_bytes()) {
                                Ok(changed) => changed,
                                Err(super::AdapterError::Conflict(_)) => false,
                                Err(error) => panic!("{}", error.message()),
                            }
                        })
                    })
                    .collect();
                writers
                    .into_iter()
                    .map(|writer| writer.join().expect("writer"))
                    .filter(|won| *won)
                    .count()
            });
            assert_eq!(won, 1, "round {round}");
        }
    }

    /// OV170-355: the first records of a new project, written at the same moment, all succeed.
    #[test]
    fn the_first_runtime_records_of_a_project_can_be_written_at_once() {
        const WRITERS: usize = 8;
        for round in 0..30 {
            let temp = TempDir::new().expect("temp");
            let root = canonical(temp.path());
            let barrier = std::sync::Barrier::new(WRITERS);
            std::thread::scope(|scope| {
                for writer in 0..WRITERS {
                    let (barrier, root) = (&barrier, &root);
                    scope.spawn(move || {
                        let target = super::PinnedTarget::open_usage(root).expect("root");
                        let relative = PathBuf::from(format!(".hive/runtime/{writer}.json"));
                        barrier.wait();
                        let changed = target
                            .publish_runtime(&relative, &FileSnapshot::Missing, b"first")
                            .unwrap_or_else(|error| panic!("round {round}: {}", error.message()));
                        assert!(changed);
                    });
                }
            });
        }
    }

    #[test]
    fn atomic_publication_preserves_racing_destination_and_recovery_copy() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        fs::write(root.join("status"), b"prior").expect("prior");
        let directory =
            Dir::open_ambient_dir(&root, ambient_authority()).expect("capability directory");
        let error = publish_parent_file_with_hook(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::File(b"prior".to_vec()),
            b"desired",
            |parent, destination| parent.write(destination, b"racer"),
        )
        .expect_err("racer blocks exclusive publication");
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
        assert_eq!(fs::read(root.join("status")).expect("racer"), b"racer");
        let recovered = fs::read_dir(&root)
            .expect("root entries")
            .filter_map(Result::ok)
            .find_map(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".aigent-hive-run-claim-")
                    .then(|| fs::read(entry.path().join("claimed")).ok())
                    .flatten()
            });
        assert_eq!(recovered.as_deref(), Some(b"prior".as_slice()));
    }

    #[test]
    fn failed_new_file_cleanup_rolls_back_exact_publish_and_retains_recovery_link() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let directory =
            Dir::open_ambient_dir(&root, ambient_authority()).expect("capability directory");
        let error = publish_parent_file_with_hooks(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::Missing,
            b"desired",
            |_, _| Ok(()),
            |_, _| Err(std::io::Error::other("injected unlink failure")),
        )
        .expect_err("cleanup failure reported");
        assert_eq!(error.kind(), std::io::ErrorKind::Other);
        assert!(
            !root.join("status").exists(),
            "failed first publication must leave canonical write-zero"
        );
        let recovery = fs::read_dir(&root)
            .expect("root entries")
            .filter_map(Result::ok)
            .find_map(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".aigent-hive-run-")
                    .then(|| fs::read(entry.path()).ok())
                    .flatten()
            });
        assert_eq!(recovery.as_deref(), Some(b"desired".as_slice()));
    }

    #[test]
    fn failed_new_file_cleanup_preserves_racing_destination() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let directory =
            Dir::open_ambient_dir(&root, ambient_authority()).expect("capability directory");
        publish_parent_file_with_hooks(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::Missing,
            b"desired",
            |_, _| Ok(()),
            |parent, _| {
                parent.remove_file("status")?;
                parent.write("status", b"racer")?;
                Err(std::io::Error::other("injected cleanup race"))
            },
        )
        .expect_err("cleanup race reported");
        assert_eq!(fs::read(root.join("status")).expect("racer"), b"racer");
        let desired_recovery = fs::read_dir(&root)
            .expect("root entries")
            .filter_map(Result::ok)
            .find_map(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".aigent-hive-run-")
                    .then(|| fs::read(entry.path()).ok())
                    .flatten()
                    .filter(|bytes| bytes == b"desired")
            });
        assert_eq!(desired_recovery.as_deref(), Some(b"desired".as_slice()));
    }

    #[test]
    fn failed_update_cleanup_rolls_back_prior_bytes() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        fs::write(root.join("status"), b"prior").expect("prior");
        let directory =
            Dir::open_ambient_dir(&root, ambient_authority()).expect("capability directory");
        publish_parent_file_with_hooks(
            &directory,
            OsStr::new("status"),
            &FileSnapshot::File(b"prior".to_vec()),
            b"desired",
            |_, _| Ok(()),
            |_, _| Err(std::io::Error::other("injected unlink failure")),
        )
        .expect_err("cleanup failure reported");
        assert_eq!(fs::read(root.join("status")).expect("restored"), b"prior");
    }

    #[test]
    fn resume_dispatch_intent_options_are_additive_and_automatic_only() {
        let base = [
            "--target",
            "/consumer",
            "--run",
            "run-1",
            "--capabilities",
            "/capabilities.json",
            "--output",
            "json",
        ]
        .map(str::to_owned);
        let manual = parse_resume_arguments(&base).expect("default manual intent");
        assert_eq!(manual.dispatch_intent, DispatchIntent::Manual);
        assert_eq!(manual.account_digest, None);
        assert_eq!(manual.role_id, None);
        assert_eq!(manual.threshold, None);

        let mut automatic = base.to_vec();
        automatic.extend(
            [
                "--dispatch-intent",
                "automatic",
                "--session-id",
                "fixture-session",
                "--process-id",
                "4242",
                "--account-digest",
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "--role",
                "reviewer",
                "--threshold",
                "17",
            ]
            .map(str::to_owned),
        );
        let automatic = parse_resume_arguments(&automatic).expect("automatic intent");
        assert_eq!(automatic.dispatch_intent, DispatchIntent::Automatic);
        assert_eq!(automatic.role_id.as_deref(), Some("reviewer"));
        assert_eq!(automatic.threshold, Some(17));

        let mut missing_account = base.to_vec();
        missing_account.extend(["--dispatch-intent", "automatic"].map(str::to_owned));
        assert!(parse_resume_arguments(&missing_account).is_err());

        let mut manual_threshold = base.to_vec();
        manual_threshold.extend(["--threshold", "17"].map(str::to_owned));
        assert!(parse_resume_arguments(&manual_threshold).is_err());
    }

    #[test]
    fn automatic_dispatch_is_refused_for_antigravity_runs() {
        let (_temp, target, capability) = setup_run();
        fs::write(
            &capability,
            include_bytes!("../../../tests/fixtures/setup/capabilities-antigravity-absent.json"),
        )
        .expect("antigravity capability");
        let request = write_checkpoint_request(&target, 0, "2026-07-24T00:00:00Z", &[], None);
        checkpoint(&CheckpointArguments {
            target: target.clone(),
            request,
            capabilities: capability.clone(),
        })
        .expect("checkpoint");
        let arguments = ResumeArguments {
            target,
            run_id: "run-1".to_owned(),
            capabilities: capability,
            dispatch_intent: DispatchIntent::Automatic,
            account_digest: None,
            session_id: Some("fixture-session".to_owned()),
            process_id: Some(4242),
            user_root: None,
            role_id: Some("reviewer".to_owned()),
            threshold: None,
        };
        let Err(super::AdapterError::Unsupported(message)) = resume(&arguments) else {
            panic!("automatic Antigravity dispatch must be refused");
        };
        assert_eq!(
            message,
            hive_core::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
    }

    /// An automatic resume of a session whose usage monitor the user switched off.
    fn switched_off_resume() -> (TempDir, ResumeArguments) {
        let (temp, target, capability) = setup_run();
        write_usage_config(&target, false, false);
        let session_digest = sha256_digest(b"codex\0fixture-session");
        let control_path = target
            .join(".hive/runtime/usage-readings/sessions")
            .join(session_digest.strip_prefix("sha256:").expect("digest"))
            .join("control.json");
        fs::create_dir_all(control_path.parent().expect("control parent")).expect("control dir");
        fs::write(
            control_path,
            serde_json::to_vec(&json!({
                "schema_version": 1, "host_scope": "codex", "session_id_digest": session_digest,
                "process_id": 4242, "threshold_enabled": false, "zero_quota_disabled": true,
                "revision": 1,
            }))
            .expect("control bytes"),
        )
        .expect("explicit opt-out fixture");
        let request = write_checkpoint_request(&target, 0, "2026-07-24T00:00:00Z", &[], None);
        checkpoint(&CheckpointArguments {
            target: target.clone(),
            request,
            capabilities: capability.clone(),
        })
        .expect("checkpoint");
        let arguments = ResumeArguments {
            target,
            run_id: "run-1".to_owned(),
            capabilities: capability,
            dispatch_intent: DispatchIntent::Automatic,
            account_digest: Some(
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    .to_owned(),
            ),
            session_id: Some("fixture-session".to_owned()),
            process_id: Some(4242),
            user_root: None,
            role_id: Some("reviewer".to_owned()),
            threshold: None,
        };
        (temp, arguments)
    }

    /// OV170-368: `hive run resume` goes on when its usage permit cannot be written, and says so.
    #[test]
    fn a_resume_goes_on_when_its_usage_permit_cannot_be_written() {
        let (_temp, arguments) = switched_off_resume();
        let folder = arguments.target.join(".hive/runtime/usage-permits");
        let Some(_refused) =
            crate::usage_control::Refused::new(folder, crate::usage_control::NO_NEW_FILE)
        else {
            return;
        };
        let resumed = resume(&arguments).expect("resume");
        assert_eq!(resumed.status, "success", "{}", resumed.message);
        let data = resumed.data.expect("resume data");
        assert_eq!(data["warning_code"], "hive.usage-permit-unsaved");
        assert_eq!(data["dispatch_briefs"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn a_switched_off_session_preserves_one_shot_authorization_without_sensors() {
        let (_temp, arguments) = switched_off_resume();
        let first = resume(&arguments).expect("disabled monitor should bypass sensor dispatch");
        assert_eq!(first.status, "success");
        let first_data = first.data.expect("resume data");
        assert_eq!(first_data["usage_monitor"]["evaluated"], json!(false));
        assert_eq!(first_data["usage_monitor"]["outcome"], json!("disabled"));
        assert_eq!(
            first_data["dispatch_briefs"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(first_data["recovery_only"], json!(false));

        let replay = resume(&arguments).expect("replay should return recovery data");
        assert_eq!(replay.status, "blocked");
        let replay_data = replay.data.expect("replay data");
        assert_eq!(
            replay_data["usage_monitor"]["outcome"],
            json!("already_issued")
        );
        assert_eq!(
            replay_data["dispatch_briefs"].as_array().map(Vec::len),
            Some(0)
        );
    }

    #[test]
    fn cadence_history_round_trip_preserves_both_windows_and_single_window_compatibility() {
        let (_temp, target, _capability) = setup_run();
        let pinned = super::PinnedTarget::open(&target).expect("target");
        let account = sha256_digest(b"history-account");
        let mut snapshot = hive_core::usage_policy::UsageSnapshot {
            schema_version: 1,
            sensor_id: "test".to_owned(),
            sensor_version: "1".to_owned(),
            host_scope: "codex".to_owned(),
            account_scope_digest: account.clone(),
            quota_pool: None,
            quota_window: hive_core::usage_policy::UsageWindow::Session,
            remaining_percent: 50.0,
            measured_at_unix_seconds: 100,
            expires_at_unix_seconds: 200,
            resets_at_unix_seconds: 300,
            source_confidence: hive_core::usage_policy::SourceConfidence::High,
            recovery_signal: None,
        };
        let (path, before, _, _) =
            super::read_usage_history(&pinned, &account).expect("empty history");
        super::publish_usage_history(&pinned, &path, &before, &[snapshot.clone()])
            .expect("single history");
        let bytes = fs::read(target.join(&path)).expect("bytes");
        let record: serde_json::Value = serde_json::from_slice(&bytes).expect("record");
        assert_eq!(record["schema_version"], json!(1));
        assert_eq!(record["snapshot"]["schema_version"], json!(1));
        let mut windows = vec![snapshot.clone()];
        snapshot.quota_window = hive_core::usage_policy::UsageWindow::Weekly;
        snapshot.remaining_percent = 0.0;
        windows.push(snapshot);
        let (_, before, _, _) = super::read_usage_history(&pinned, &account).expect("single read");
        super::publish_usage_history(&pinned, &path, &before, &windows).expect("two windows");
        let (_, _, decoded, state) =
            super::read_usage_history(&pinned, &account).expect("two-window read");
        assert_eq!(state, "available");
        assert_eq!(decoded.len(), 2);
        assert!(decoded
            .iter()
            .all(|item| item.schema_version == 2 && item.quota_pool.as_deref() == Some("default")));
        assert_eq!(decoded[1].remaining_percent.to_bits(), 0.0_f64.to_bits());
        assert!(!super::publish_usage_history(
            &pinned,
            &path,
            &pinned.snapshot(&path).expect("snapshot"),
            &windows
        )
        .expect("idempotent"));
        // OV170-368: a record that cannot be written is a warning, not an error.
        let folder = target.join(path.parent().expect("history folder"));
        if let Some(_refused) =
            crate::usage_control::Refused::new(folder, crate::usage_control::NO_NEW_FILE)
        {
            let before = pinned.snapshot(&path).expect("snapshot");
            let mut changed = Vec::new();
            let warning =
                super::keep_usage_history(&pinned, &path, &before, &windows[..1], &mut changed)
                    .expect("no error")
                    .expect("a warning");
            assert!(warning.contains("usage-history"), "{warning}");
            assert_eq!(changed.len(), 0);
        }
    }

    #[test]
    fn checkpoint_is_idempotent_and_lost_revision_is_rejected() {
        let (_temp, target, capability) = setup_run();
        let request = write_checkpoint_request(&target, 0, "2026-07-24T00:00:00Z", &[], None);
        let arguments = || CheckpointArguments {
            target: target.clone(),
            request: request.clone(),
            capabilities: capability.clone(),
        };
        let first = checkpoint(&arguments()).expect("checkpoint");
        assert_eq!(first.status, "success");
        let status_path = target.join(".hive/runs/run-1/STATUS.md");
        let first_bytes = fs::read(&status_path).expect("status");
        let retry = checkpoint(&arguments()).expect("exact retry");
        assert_eq!(retry.code, "hive.run-checkpoint-idempotent");
        assert_eq!(fs::read(&status_path).expect("status"), first_bytes);

        let lost = write_checkpoint_request(&target, 0, "2026-07-24T00:01:00Z", &[], None);
        let error = checkpoint(&CheckpointArguments {
            target,
            request: lost,
            capabilities: capability,
        })
        .err()
        .expect("lost revision rejected");
        assert_eq!(error.status(), "conflict");
    }

    #[test]
    fn checkpoint_verifies_exact_evidence_bytes_and_resume_is_read_only() {
        let (_temp, target, capability) = setup_run();
        let evidence_path = target.join(".hive/runs/run-1/evidence/build.json");
        fs::write(&evidence_path, b"{\"ok\":true}\n").expect("evidence");
        let locator = format!(
            ".hive/runs/run-1/evidence/build.json#{}",
            sha256_digest(b"{\"ok\":true}\n")
        );
        let request = write_checkpoint_request(
            &target,
            0,
            "2026-07-24T00:00:00Z",
            &["build"],
            Some(&locator),
        );
        checkpoint(&CheckpointArguments {
            target: target.clone(),
            request,
            capabilities: capability.clone(),
        })
        .expect("checkpoint with evidence");
        let status_before =
            fs::read(target.join(".hive/runs/run-1/STATUS.md")).expect("status before");
        let resumed = resume(&ResumeArguments {
            target: target.clone(),
            run_id: "run-1".to_owned(),
            capabilities: capability.clone(),
            dispatch_intent: DispatchIntent::Manual,
            account_digest: None,
            session_id: None,
            process_id: None,
            user_root: None,
            role_id: None,
            threshold: None,
        })
        .expect("resume prepares briefs");
        assert_eq!(resumed.code, "hive.run-resume-prepared");
        assert_eq!(
            resumed.data.as_ref().and_then(|data| data.get("spawned")),
            Some(&json!(false))
        );
        assert_eq!(
            fs::read(target.join(".hive/runs/run-1/STATUS.md")).expect("status after"),
            status_before
        );

        fs::write(&evidence_path, b"{\"ok\":false}\n").expect("tamper");
        let error = resume(&ResumeArguments {
            target,
            run_id: "run-1".to_owned(),
            capabilities: capability,
            dispatch_intent: DispatchIntent::Manual,
            account_digest: None,
            session_id: None,
            process_id: None,
            user_root: None,
            role_id: None,
            threshold: None,
        })
        .err()
        .expect("tamper rejected");
        assert_eq!(error.status(), "verification-failed");
    }

    #[test]
    fn resume_rejects_owner_drift_and_unsupported_dispatch_without_briefs() {
        let (_temp, target, capability) = setup_run();
        let request = write_checkpoint_request(&target, 0, "2026-07-24T00:00:00Z", &[], None);
        checkpoint(&CheckpointArguments {
            target: target.clone(),
            request,
            capabilities: capability,
        })
        .expect("OMX checkpoint");
        let absent_path = target.join("absent.json");
        fs::write(&absent_path, ABSENT_CAPABILITY).expect("absent capability");
        let drift = resume(&ResumeArguments {
            target: target.clone(),
            run_id: "run-1".to_owned(),
            capabilities: absent_path,
            dispatch_intent: DispatchIntent::Manual,
            account_digest: None,
            session_id: None,
            process_id: None,
            user_root: None,
            role_id: None,
            threshold: None,
        })
        .err()
        .expect("owner drift blocks");
        assert!(matches!(
            drift,
            super::AdapterError::OwnerBlocked(_) | super::AdapterError::OwnerUnsupported(_)
        ));

        fs::remove_file(target.join(".hive/runs/run-1/STATUS.md")).expect("reset status");
        let unsupported = write_unsupported_capability(&target);
        let request = write_checkpoint_request(&target, 0, "2026-07-24T00:02:00Z", &[], None);
        checkpoint(&CheckpointArguments {
            target: target.clone(),
            request,
            capabilities: unsupported.clone(),
        })
        .expect("unsupported support may checkpoint");
        let error = resume(&ResumeArguments {
            target,
            run_id: "run-1".to_owned(),
            capabilities: unsupported,
            dispatch_intent: DispatchIntent::Manual,
            account_digest: None,
            session_id: None,
            process_id: None,
            user_root: None,
            role_id: None,
            threshold: None,
        })
        .err()
        .expect("unsupported dispatch rejected");
        assert_eq!(error.exit_code(), 4);
    }

    #[test]
    fn blocked_resume_returns_recovery_without_dispatch() {
        let (_temp, target, capability) = setup_run();
        let request =
            write_custom_checkpoint_request(&target, "blocked", Some("manual approval required"));
        checkpoint(&CheckpointArguments {
            target: target.clone(),
            request,
            capabilities: capability.clone(),
        })
        .expect("blocked checkpoint");
        let result = resume(&ResumeArguments {
            target,
            run_id: "run-1".to_owned(),
            capabilities: capability,
            dispatch_intent: DispatchIntent::Manual,
            account_digest: None,
            session_id: None,
            process_id: None,
            user_root: None,
            role_id: None,
            threshold: None,
        })
        .expect("blocked recovery");
        assert_eq!(result.status, "blocked");
        assert_eq!(result.exit_code, 3);
        let data = result.data.expect("recovery data");
        assert_eq!(data["dispatch_briefs"], json!([]));
        assert_eq!(data["recovery_only"], json!(true));
        assert_eq!(data["spawned"], json!(false));
    }

    #[test]
    fn explicit_input_rejects_identity_swap_after_preflight() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let input = root.join("input.json");
        fs::write(&input, b"original").expect("input");
        fs::write(root.join("replacement.json"), b"replacement").expect("replacement");

        let error = read_explicit_file_with_metadata_and_hooks(
            &input,
            1024,
            |parent, name| {
                parent.remove_file(name)?;
                parent.rename("replacement.json", parent, name)
            },
            |_, _| Ok(()),
        )
        .expect_err("replacement inode must be rejected");

        assert!(
            error
                .message()
                .contains("changed between preflight and open"),
            "{}",
            error.message()
        );
        assert_eq!(
            fs::read(input).expect("replacement preserved"),
            b"replacement"
        );
    }

    #[test]
    fn explicit_input_rejects_same_handle_mutation_during_read() {
        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let input = root.join("input.json");
        fs::write(&input, b"original").expect("input");

        let error = read_explicit_file_with_metadata_and_hooks(
            &input,
            1024,
            |_, _| Ok(()),
            |parent, name| parent.write(name, b"changed-and-longer"),
        )
        .expect_err("same inode mutation must be rejected");

        assert!(
            error.message().contains("changed while it was read"),
            "{}",
            error.message()
        );
    }

    #[cfg(unix)]
    #[test]
    fn explicit_input_fifo_swap_is_nonblocking_and_rejected() {
        use std::process::Command;
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let input = root.join("input.json");
        fs::write(&input, b"original").expect("input");
        let worker_input = input.clone();
        let (sender, receiver) = mpsc::channel();

        let worker = thread::spawn(move || {
            let fifo_path = worker_input.clone();
            let outcome = read_explicit_file_with_metadata_and_hooks(
                &worker_input,
                1024,
                move |parent, name| {
                    parent.remove_file(name)?;
                    let status = Command::new("mkfifo").arg(&fifo_path).status()?;
                    if status.success() {
                        Ok(())
                    } else {
                        Err(std::io::Error::other(format!(
                            "mkfifo exited with {status}"
                        )))
                    }
                },
                |_, _| Ok(()),
            )
            .map(|_| ())
            .map_err(|error| error.message().to_owned());
            let _ = sender.send(outcome);
        });

        let outcome = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("nonblocking open must reject a FIFO swap within five seconds");
        worker.join().expect("reader thread");
        let error = outcome.expect_err("FIFO must be rejected");
        assert!(error.contains("regular file"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn nofollow_inputs_and_pinned_target_reject_symlink_swaps() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().expect("temp");
        let root = canonical(temp.path());
        let real = root.join("real.json");
        let alias = root.join("alias.json");
        fs::write(&real, b"{}").expect("real");
        symlink(&real, &alias).expect("input symlink");
        assert!(read_explicit_file(&alias, 1024).is_err());

        let target = root.join("consumer");
        fs::create_dir(&target).expect("target");
        let pinned = PinnedTarget::open(&target).expect("pin target");
        let moved = root.join("moved");
        fs::rename(&target, &moved).expect("move target");
        symlink(&moved, &target).expect("swap target");
        let error = pinned
            .snapshot(Path::new(".hive/runs/run-1/STATUS.md"))
            .expect("pinned handle remains readable");
        assert!(matches!(error, FileSnapshot::Missing));
        assert!(pinned
            .publish(
                Path::new(".hive/runs/run-1/STATUS.md"),
                &FileSnapshot::Missing,
                b"new"
            )
            .is_err());
    }

    #[test]
    fn run_action_help_is_read_only_and_successful() {
        for action in ["checkpoint", "resume"] {
            assert_eq!(
                run_run(&[action.to_owned(), "--help".to_owned()]),
                std::process::ExitCode::SUCCESS
            );
        }
    }
}
