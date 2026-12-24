//! OV170-307: a project whose Hive upgrade stopped part-way and that Hive cannot finish alone.
//!
//! [`project_stall`] is the one judgement of that state. `hive project repair`, `hive doctor`,
//! the session-start line and the first-run report all ask it, so they never disagree. It only
//! reads. An interrupted upgrade that `--recover` or the first run finishes is not a stall.
use super::{
    canonical_json, capability_parent, claim_quarantine_name, ensure_prior_package_unedited,
    io_error, is_prior_package, open_target_capability, read_base_ledger, read_bounded_optional,
    read_full_optional, validate_journal, UpgradeJournal, JOURNAL_PATH, MAX_LEDGER_BYTES,
};
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use hive_update::UpdateError;
use serde::Serialize;
use std::path::Path;

/// Result code of a project that needs the repair.
#[allow(dead_code)] // Used by the repair command and the notices built on this judgement.
pub(crate) const NEEDED: &str = "hive.project-repair-needed";

/// Why Hive cannot finish the upgrade alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum StallReason {
    /// A file changed after the upgrade stopped.
    UserEdited,
    /// The record of the stopped upgrade, or its backup, cannot be read.
    JournalDamaged,
    /// Files differ from the installed record and no upgrade record explains them.
    HalfApplied,
}

/// A stopped upgrade that needs decisions, with the files that caused it (empty when unknown).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectStall {
    pub(crate) reason: StallReason,
    pub(crate) files: Vec<String>,
}

/// The stall of one project, or `None` when Hive finishes or has nothing to finish. Reads the
/// journal first; without one, only the recorded files of an earlier test package.
pub(crate) fn project_stall(target: &Path) -> Option<ProjectStall> {
    let dir = open_target_capability(target).ok()?;
    match journal(&dir) {
        JournalState::Damaged => Some(ProjectStall {
            reason: StallReason::JournalDamaged,
            files: Vec::new(),
        }),
        JournalState::Valid(journal) => journal_stall(&dir, &journal),
        JournalState::None => {
            let ledger = read_base_ledger(&dir, None).ok()??;
            if !is_prior_package(&ledger) || ensure_prior_package_unedited(&dir, &ledger).is_ok() {
                return None;
            }
            let files = ledger
                .files
                .iter()
                .filter(|entry| {
                    super::read_mergeable(&dir, &entry.path)
                        .ok()
                        .flatten()
                        .as_deref()
                        != Some(entry.content.as_bytes())
                })
                .map(|entry| entry.path.clone())
                .collect();
            Some(ProjectStall {
                reason: StallReason::HalfApplied,
                files,
            })
        }
    }
}

pub(super) enum JournalState {
    None,
    Damaged,
    Valid(UpgradeJournal),
}

/// The upgrade journal at its own path or, when it was being replaced, in its claim folder.
pub(super) fn journal(dir: &Dir) -> JournalState {
    let path = Path::new(JOURNAL_PATH);
    let read = |path: &Path| read_bounded_optional(dir, path, MAX_LEDGER_BYTES);
    let bytes = match read(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => match claimed_bytes(dir, path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return JournalState::None,
            Err(_) => return JournalState::Damaged,
        },
        Err(_) => return JournalState::Damaged,
    };
    serde_json::from_slice::<UpgradeJournal>(&bytes)
        .ok()
        .filter(|journal| {
            validate_journal(journal).is_ok()
                && canonical_json(journal).is_ok_and(|canonical| canonical == bytes)
        })
        .map_or(JournalState::Damaged, JournalState::Valid)
}

/// The bytes a project path holds now; a file caught between two versions is in its claim.
pub(super) fn current_bytes(dir: &Dir, path: &str) -> Result<Option<Vec<u8>>, UpdateError> {
    let relative = Path::new(path);
    match read_full_optional(dir, relative)? {
        Some(bytes) => Ok(Some(bytes)),
        None => claimed_bytes(dir, relative),
    }
}

/// `claimed.bin` of the claim folder beside `relative`: the file as it was when Hive took it.
fn claimed_bytes(dir: &Dir, relative: &Path) -> Result<Option<Vec<u8>>, UpdateError> {
    let Some((parent, _)) = capability_parent(dir, relative, false)? else {
        return Ok(None);
    };
    match parent.open_dir_nofollow(claim_quarantine_name(relative)?) {
        Ok(claim) => read_full_optional(&claim, Path::new("claimed.bin")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn journal_stall(dir: &Dir, journal: &UpgradeJournal) -> Option<ProjectStall> {
    let mut edited = Vec::new();
    let mut unrestorable = Vec::new();
    let mut applied = Vec::new();
    for change in &journal.changes {
        let Ok(current) = current_bytes(dir, &change.path) else {
            edited.push(change.path.clone());
            continue;
        };
        let digest = current.as_deref().map(sha256_digest);
        if digest == change.after_digest {
            applied.push(change);
        } else if digest != change.before_digest {
            edited.push(change.path.clone());
        }
    }
    // Going back needs the backup of every applied file; a finished upgrade needs none.
    if applied.len() < journal.changes.len() {
        for change in applied {
            let Some(backup) = &change.backup_path else {
                continue;
            };
            let relative = Path::new(&journal.backup_root).join(backup);
            let bytes = read_bounded_optional(dir, &relative, MAX_LEDGER_BYTES);
            if !bytes.is_ok_and(|bytes| bytes.as_deref().map(sha256_digest) == change.before_digest)
            {
                unrestorable.push(change.path.clone());
            }
        }
    }
    let (reason, files) = if unrestorable.is_empty() {
        (StallReason::UserEdited, edited)
    } else {
        unrestorable.extend(edited);
        (StallReason::JournalDamaged, unrestorable)
    };
    (!files.is_empty()).then_some(ProjectStall { reason, files })
}
