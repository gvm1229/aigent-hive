//! Verified copies outside `.hive` (OV160-023).
//!
//! `.hive/backups` sits inside the trees that reinstall and uninstall of 0.15.3 and earlier
//! delete, so recovery copies live in `<home>/hive-backups`, or in the folder the user
//! chose ([`location`], OV170-109), and Hive never prunes them.
use super::{
    capability_metadata, file_permissions, installed_unix_mode, io_internal, json_line,
    lock_user_setup, open_canonical_user_root, portable, read_optional_regular, unix_seconds,
    validate_relative, write_atomic_with_permissions, FilePermissions, InstallError,
};
use crate::ActionResult;
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use hive_core::state_registry::{Rebuild, StateClass, StateEntry};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) mod location;
mod relocate;
pub(crate) mod skipped;
pub(crate) use location::BackupLocation;
pub(crate) use relocate::move_command;
use skipped::{Skipped, Why};

const MANIFEST: &str = "manifest.json";
const FILE_LIMIT: u64 = 128 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 512 * 1024 * 1024;

/// Host files that Hive edits. Nothing else in a host's own folders is read: no sign-in data.
const HOST_FILES: &[&str] = &[
    ".claude/settings.json",
    ".claude/CLAUDE.md",
    ".codex/AGENTS.md",
    ".codex/AGENTS.override.md",
    ".gemini/GEMINI.md",
    ".gemini/antigravity-cli/settings.json",
];
const HIVE_FILES: &[&str] = &[
    ".hive/roster.toml",
    ".hive/state/claude-statusline.json",
    ".hive/state/antigravity-statusline.json",
    ".hive/state/claude-browser-deny.json",
    ".hive/state/host-settings.json",
    ".hive/state/host-memory.json",
    ".hive/runtime/usage-monitor/config.json",
    ".hive/runtime/usage-monitor/disable.json",
    ".hive/install/codex.json",
    ".hive/install/claude.json",
    ".hive/install/antigravity.json",
    ".hive/install/user-projection.json",
];
const REGENERABLE: &[&str] = &[
    ".hive/marketplaces",
    ".hive/plugins",
    ".hive/index",
    ".hive/install-transactions",
];
const PROJECTION_ROOTS: &[&str] = &[
    ".hive",
    ".agents",
    ".gemini/config",
    ".claude/skills",
    ".codex/skills",
];
/// A default restore returns only what a person owns. Guides, runtime state, claims, knowledge
/// and install records can disagree with the installed version, so they need `--path`.
const DEFAULT_RESTORE: &[&str] = &[
    ".hive/config/projects.yml",
    ".hive/config/collections.yml",
    ".hive/config/user-setup.yml",
    ".hive/config/user-feature-answers.yml",
    ".hive/config/user-preferences.json",
    ".hive/roster.toml",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    digest: String,
    executable: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u8,
    operation: String,
    created_at: u64,
    product_version: String,
    entries: Vec<Entry>,
    skipped: Vec<String>,
}

/// A path that a backup may read and a restore may write.
fn in_scope(path: &Path) -> bool {
    validate_relative(path).is_ok()
        && path.extension().is_none_or(|extension| extension != "lock")
        && (HOST_FILES.iter().any(|file| path == Path::new(file))
            || PROJECTION_ROOTS.iter().any(|root| path.starts_with(root)))
}

fn private_mode() -> Option<u32> {
    installed_unix_mode(false).map(|_| 0o600)
}

fn write_private(root: &Dir, path: &Path, bytes: &[u8]) -> Result<(), InstallError> {
    write_atomic_with_permissions(
        root,
        path,
        bytes,
        FilePermissions {
            executable: false,
            unix_mode: private_mode(),
        },
        None,
        None,
    )
}

fn standard_paths(root: &Dir) -> Result<BTreeSet<PathBuf>, InstallError> {
    let mut paths: BTreeSet<PathBuf> = HOST_FILES
        .iter()
        .chain(HIVE_FILES)
        .map(PathBuf::from)
        .collect();
    let hive = Path::new(".hive");
    let config = Path::new(".hive/config");
    let opened = match root.open_dir_nofollow(hive) {
        Ok(directory) => directory,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(paths),
        Err(error) => return Err(io_internal("open", hive, error)),
    };
    let directory = match opened.open_dir_nofollow("config") {
        Ok(directory) => directory,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(paths),
        Err(error) => return Err(io_internal("open", config, error)),
    };
    for entry in directory
        .entries()
        .map_err(|error| io_internal("list", config, error))?
    {
        let entry = entry.map_err(|error| io_internal("list", config, error))?;
        if entry
            .file_type()
            .map_err(|error| io_internal("inspect", config, error))?
            .is_file()
        {
            paths.insert(config.join(entry.file_name()));
        }
    }
    Ok(paths)
}

/// Every regular file below `tree`, without following links.
pub(super) fn tree_files(root: &Dir, tree: &Path) -> Result<Vec<PathBuf>, InstallError> {
    let mut found = Vec::new();
    let mut pending = vec![tree.to_path_buf()];
    while let Some(relative) = pending.pop() {
        let mut directory = root
            .try_clone()
            .map_err(|error| io_internal("pin", &relative, error))?;
        let mut missing = false;
        for component in relative.components() {
            match directory.open_dir_nofollow(component.as_os_str()) {
                Ok(next) => directory = next,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    missing = true;
                    break;
                }
                Err(error) => return Err(io_internal("open", &relative, error)),
            }
        }
        if missing {
            continue;
        }
        for entry in directory
            .entries()
            .map_err(|error| io_internal("list", &relative, error))?
        {
            let entry = entry.map_err(|error| io_internal("list", &relative, error))?;
            let kind = entry
                .file_type()
                .map_err(|error| io_internal("inspect", &relative, error))?;
            let path = relative.join(entry.file_name());
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                found.push(path);
            }
        }
    }
    Ok(found)
}

/// Copy what an operation may lose. Any failure is returned before the caller changes a byte.
/// A root with nothing to lose gets no backup.
pub(super) fn create(
    root: &Dir,
    operation: &str,
    affected: impl IntoIterator<Item = PathBuf>,
) -> Result<Option<PathBuf>, InstallError> {
    save(root, operation, affected, false).map(|(folder, _)| folder)
}

/// [`create`], and what it left out. With `past_unreadable`, a derived record that this account
/// may not read is left out as well instead of ending the backup (OV170-394).
fn save(
    root: &Dir,
    operation: &str,
    affected: impl IntoIterator<Item = PathBuf>,
    past_unreadable: bool,
) -> Result<(Option<PathBuf>, Vec<Skipped>), InstallError> {
    let affected: BTreeSet<PathBuf> = affected.into_iter().collect();
    let mut paths = standard_paths(root)?;
    paths.extend(affected.iter().cloned());

    let mut copies = Vec::new();
    let mut left_out = Vec::new();
    let mut total = 0_u64;
    for path in paths {
        if path
            .extension()
            .is_some_and(|extension| extension == "lock")
            || REGENERABLE.iter().any(|tree| path.starts_with(tree))
        {
            continue;
        }
        if !in_scope(&path) {
            return Err(InstallError::Conflict(format!(
                "cannot back up a path outside Hive's write scope; nothing was changed: {}",
                path.display()
            )));
        }
        let read = match capability_metadata(root, &path) {
            Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => continue,
            Ok(Err(error)) => Err(io_internal("inspect", &path, error)),
            Ok(Ok(metadata)) if metadata.is_dir() => continue,
            Ok(Ok(_)) => read_optional_regular(root, &path, FILE_LIMIT),
            Err(error) => Err(error),
        };
        let bytes = match read {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            // A linked or oversized file that this operation does not write is only noted.
            Err(InstallError::Conflict(_)) if !affected.contains(&path) => {
                left_out.push(Skipped::new(&path, Why::LinkOrTooLarge));
                continue;
            }
            // So is a host file its running app holds open: nobody can write it either, and an
            // install that changes it later keeps its own copy (OV170-340).
            Err(error)
                if !affected.contains(&path)
                    && HOST_FILES.iter().any(|file| path == Path::new(file))
                    && super::file_locked_or_busy(error.message()) =>
            {
                left_out.push(Skipped::new(&path, Why::InUse));
                continue;
            }
            Err(error)
                if past_unreadable
                    && skipped::unreadable(&error)
                    && registered_derived(&path).is_ok() =>
            {
                left_out.push(Skipped::new(&path, Why::NoPermission));
                continue;
            }
            Err(error) => {
                return Err(error.with_suffix("; the backup failed, so nothing was changed"))
            }
        };
        total = total.saturating_add(bytes.len() as u64);
        if total > TOTAL_LIMIT {
            return Err(InstallError::Conflict(
                "the recovery backup would exceed 512 MiB; nothing was changed".to_owned(),
            ));
        }
        let executable = file_permissions(root, &path)?.executable;
        copies.push((path, bytes, executable));
    }
    if copies.is_empty() {
        return Ok((None, left_out));
    }

    let created_at = unix_seconds()?;
    let (location, folder) = open_for_write(root)?;
    let name = format!("{operation}-{created_at}-{}", nonce()?);
    publish(
        &folder,
        Path::new(&name),
        operation,
        created_at,
        copies,
        left_out.iter().map(|file| file.path.clone()).collect(),
    )?;
    Ok((Some(location.entry(&name)), left_out))
}

/// The saved backup folder, created when missing.
fn open_for_write(root: &Dir) -> Result<(BackupLocation, Dir), InstallError> {
    let location = location::load(root)?;
    let folder = location.open(root, true)?.ok_or_else(|| {
        InstallError::Conflict(format!(
            "cannot open the backup folder {}; nothing was changed",
            location.label()
        ))
    })?;
    Ok((location, folder))
}

/// Every folder a backup may be read from: the saved one first, then the default folder that
/// earlier backups used.
fn readable_folders(root: &Dir) -> Result<Vec<(BackupLocation, Dir)>, InstallError> {
    let current = location::load(root)?;
    let mut folders = Vec::new();
    if current != BackupLocation::Default {
        if let Some(folder) = current.open(root, false)? {
            folders.push((current, folder));
        }
    }
    if let Some(folder) = BackupLocation::Default.open(root, false)? {
        folders.push((BackupLocation::Default, folder));
    }
    Ok(folders)
}

fn nonce() -> Result<String, InstallError> {
    let mut nonce = [0_u8; 8];
    getrandom::fill(&mut nonce)
        .map_err(|error| InstallError::Internal(format!("cannot name the backup: {error}")))?;
    Ok(sha256_digest(&nonce)["sha256:".len()..][..16].to_owned())
}

/// Write verified copies and, last, the manifest that makes the folder restorable.
fn publish(
    folder: &Dir,
    directory: &Path,
    operation: &str,
    created_at: u64,
    copies: Vec<(PathBuf, Vec<u8>, bool)>,
    skipped: Vec<String>,
) -> Result<(), InstallError> {
    let mut entries = Vec::new();
    for (path, bytes, executable) in copies {
        let copy = directory.join("files").join(&path);
        write_private(folder, &copy, &bytes)?;
        if read_optional_regular(folder, &copy, FILE_LIMIT)?.as_deref() != Some(bytes.as_slice()) {
            return Err(InstallError::Verification(format!(
                "backup copy does not match its source; nothing was changed: {}",
                path.display()
            )));
        }
        entries.push(Entry {
            path: portable(&path),
            digest: sha256_digest(&bytes),
            executable,
        });
    }
    // Written last: a folder without a manifest is an incomplete backup and is never restored.
    write_private(
        folder,
        &directory.join(MANIFEST),
        &json_line(&Manifest {
            schema_version: 1,
            operation: operation.to_owned(),
            created_at,
            product_version: env!("CARGO_PKG_VERSION").to_owned(),
            entries,
            skipped,
        })?,
    )
}

/// Keeps a verified copy of one user file before its bytes are replaced. Returns the backup.
pub(crate) fn keep_user_file(root: &Dir, relative: &Path) -> Result<Option<String>, String> {
    create(root, "update", [relative.to_path_buf()])
        .map(|saved| saved.map(|folder| portable(&folder)))
        .map_err(|error| error.message().to_owned())
}

/// Derived state that Hive set aside instead of stopping (OV170-088, upgrade contract U4).
/// Paths are relative to the user root and contain no private path.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Quarantined {
    /// The file that did not match.
    pub(crate) path: String,
    /// The field that did not match, such as `binding.path_digest`, or `document`.
    pub(crate) field: String,
    /// Why it did not match, without file contents.
    pub(crate) reason: String,
    /// The verified copy in the backup folder.
    pub(crate) backup: String,
    /// Where the file now lives under `.hive/quarantine/`.
    pub(crate) moved_to: String,
    /// What Hive does instead, from the state registry.
    pub(crate) rebuild: &'static str,
}

fn registered_derived(relative: &Path) -> Result<&'static StateEntry, InstallError> {
    let path = portable(relative);
    match hive_core::state_registry::classify(&path) {
        Some(entry) if entry.class == StateClass::Derived => Ok(entry),
        _ => Err(InstallError::Conflict(format!(
            "{path} is not registered derived state; it was preserved"
        ))),
    }
}

fn utc_date(seconds: u64) -> String {
    hive_core::workspace::civil_date(i64::try_from(seconds / 86_400).unwrap_or(i64::MAX))
}

fn remove_exact(root: &Dir, relative: &Path, bytes: &[u8]) -> Result<(), InstallError> {
    let Some((parent, name)) = super::capability_parent(root, relative, false)? else {
        return Ok(());
    };
    // Re-read under the caller's lock: a file another writer replaced is not removed.
    if read_optional_regular(root, relative, FILE_LIMIT)?.as_deref() != Some(bytes) {
        return Err(InstallError::Conflict(format!(
            "{} changed while it was set aside; it was preserved",
            portable(relative)
        )));
    }
    parent
        .remove_file(&name)
        .map_err(|error| io_internal("remove", relative, error))
}

/// Copy derived files to one verified backup, then remove them. Returns the backup folder
/// and the removed paths. Nothing is validated: this is the escape hatch that must work on
/// damaged state (upgrade contract U8). User data is refused.
pub(crate) fn backup_then_remove(
    root: &Dir,
    operation: &str,
    paths: &[PathBuf],
) -> Result<(Option<String>, Vec<String>), String> {
    backup_then_remove_inner(root, operation, paths).map_err(|error| error.message().to_owned())
}

fn backup_then_remove_inner(
    root: &Dir,
    operation: &str,
    paths: &[PathBuf],
) -> Result<(Option<String>, Vec<String>), InstallError> {
    let mut copies = Vec::new();
    let mut unread = Vec::new();
    for path in paths {
        registered_derived(path)?;
        if non_regular(root, path)? {
            unread.push(path.clone());
        } else if let Some(bytes) = read_optional_regular(root, path, FILE_LIMIT)? {
            copies.push((path.clone(), bytes, false));
        }
    }
    let mut backup = None;
    let mut removed = Vec::new();
    if !copies.is_empty() {
        let created_at = unix_seconds()?;
        let (location, folder) = open_for_write(root)?;
        let name = format!("{}-{operation}-{}", utc_date(created_at), nonce()?);
        publish(
            &folder,
            Path::new(&name),
            operation,
            created_at,
            copies.clone(),
            Vec::new(),
        )?;
        for (path, bytes, _) in &copies {
            remove_exact(root, path, bytes)?;
            removed.push(portable(path));
        }
        backup = Some(portable(&location.entry(&name)));
    }
    for path in &unread {
        set_aside_unread(root, path)?;
        removed.push(portable(path));
    }
    Ok((backup, removed))
}

/// Whether a folder or link sits where a derived file belongs.
fn non_regular(root: &Dir, relative: &Path) -> Result<bool, InstallError> {
    let Some((parent, name)) = super::capability_parent(root, relative, false)? else {
        return Ok(false);
    };
    match parent.symlink_metadata(&name) {
        Ok(metadata) => Ok(metadata.file_type().is_symlink() || !metadata.is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_internal("inspect", relative, error)),
    }
}

/// Move a folder or link at a derived path to `.hive/quarantine/<date>/` without reading or
/// following it, so the escape hatch still works on damaged state (upgrade contract U8).
/// Returns where it is now.
pub(super) fn set_aside_unread(
    root: &Dir,
    relative: &Path,
) -> Result<Option<PathBuf>, InstallError> {
    if super::capability_parent(root, relative, false)?.is_none() {
        return Ok(None);
    }
    let inner = relative.strip_prefix(".hive").unwrap_or(relative);
    let mut target = Path::new(".hive/quarantine")
        .join(utc_date(unix_seconds()?))
        .join(inner);
    let file_name = target
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    target.set_file_name(format!("{file_name}.{}", nonce()?));
    move_unread(root, relative, &target)?;
    Ok(Some(target))
}

/// Moves one item without reading it.
fn move_unread(root: &Dir, relative: &Path, target: &Path) -> Result<(), InstallError> {
    let folder = |path, create| {
        super::capability_parent(root, path, create)?.ok_or_else(|| {
            InstallError::Conflict(format!(
                "cannot open the folder to move {}; it was preserved",
                portable(relative)
            ))
        })
    };
    let (parent, name) = folder(relative, false)?;
    let (target_parent, target_name) = folder(target, true)?;
    parent
        .rename(&name, &target_parent, &target_name)
        .map_err(|error| io_internal("set aside", relative, error))
}

/// [`set_aside_unread`] for a derived file outside this module.
pub(crate) fn set_aside(root: &Dir, relative: &Path) -> Result<(), String> {
    registered_derived(relative)
        .and_then(|_| set_aside_unread(root, relative).map(|_| ()))
        .map_err(|error| error.message().to_owned())
}

/// Every copy of one file in the backups, newest first. Only evidence: what cannot be read is
/// left out.
pub(crate) fn saved_copies(root: &Dir, relative: &Path) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    for (location, folder) in readable_folders(root).unwrap_or_default() {
        let label = PathBuf::from(location.label());
        for (created_at, id, _) in complete_backups(&folder, &label).unwrap_or_default() {
            let copy = Path::new(&id).join("files").join(relative);
            if let Ok(Some(bytes)) = read_optional_regular(&folder, &copy, FILE_LIMIT) {
                found.push((created_at, bytes));
            }
        }
    }
    found.sort_by_key(|(created_at, _)| std::cmp::Reverse(*created_at));
    found.into_iter().map(|(_, bytes)| bytes).collect()
}

/// Back up one derived file, move it to `.hive/quarantine/<date>/`, and report it. `None`
/// when the file is already gone. The caller holds the lock that guards the file.
pub(crate) fn quarantine(
    root: &Dir,
    relative: &Path,
    field: &str,
    reason: &str,
) -> Result<Option<Quarantined>, String> {
    quarantine_inner(root, relative, field, reason, true)
        .map_err(|error| error.message().to_owned())
}

/// Like [`quarantine`], but the damaged file stays in place: the caller replaces it in its
/// own transaction, so a rollback or recovery still finds the bytes it recorded.
pub(crate) fn keep_damaged_copy(
    root: &Dir,
    relative: &Path,
    field: &str,
    reason: &str,
) -> Result<Option<Quarantined>, String> {
    quarantine_inner(root, relative, field, reason, false)
        .map_err(|error| error.message().to_owned())
}

fn quarantine_inner(
    root: &Dir,
    relative: &Path,
    field: &str,
    reason: &str,
    remove: bool,
) -> Result<Option<Quarantined>, InstallError> {
    let entry = registered_derived(relative)?;
    let Some(bytes) = read_optional_regular(root, relative, FILE_LIMIT)? else {
        return Ok(None);
    };
    let created_at = unix_seconds()?;
    let date = utc_date(created_at);
    let (location, folder) = open_for_write(root)?;
    let name = format!("{date}-quarantine-{}", nonce()?);
    publish(
        &folder,
        Path::new(&name),
        "quarantine",
        created_at,
        vec![(relative.to_path_buf(), bytes.clone(), false)],
        Vec::new(),
    )?;
    let inner = relative.strip_prefix(".hive").unwrap_or(relative);
    let mut target = Path::new(".hive/quarantine").join(&date).join(inner);
    if read_optional_regular(root, &target, FILE_LIMIT)?.is_some() {
        let name = target
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        target.set_file_name(format!("{name}.{}", nonce()?));
    }
    write_private(root, &target, &bytes)?;
    if read_optional_regular(root, &target, FILE_LIMIT)?.as_deref() != Some(bytes.as_slice()) {
        return Err(InstallError::Verification(format!(
            "quarantine copy does not match {}; it was preserved",
            portable(relative)
        )));
    }
    if remove {
        remove_exact(root, relative, &bytes)?;
    }
    Ok(Some(Quarantined {
        path: portable(relative),
        field: field.to_owned(),
        reason: reason.to_owned(),
        backup: portable(&location.entry(&name)),
        moved_to: portable(&target),
        rebuild: match entry.rebuild {
            Rebuild::Keep => "keep",
            Rebuild::Recompute => "recompute",
            Rebuild::StartEmpty => "start-empty",
        },
    }))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn read_manifest(folder: &Dir, id: &str) -> Result<Option<Manifest>, InstallError> {
    let path = Path::new(id).join(MANIFEST);
    let Some(bytes) = read_optional_regular(folder, &path, FILE_LIMIT)? else {
        return Ok(None);
    };
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|_| InstallError::Conflict(format!("backup manifest is damaged: {id}")))?;
    if manifest.schema_version != 1
        || manifest
            .entries
            .iter()
            .any(|entry| !in_scope(Path::new(&entry.path)))
    {
        return Err(InstallError::Conflict(format!(
            "backup manifest names an unsupported format or path: {id}"
        )));
    }
    Ok(Some(manifest))
}

fn success(action: &'static str, code: &'static str, message: &str) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

/// Complete backups in one folder, newest first. Folders that a person made by hand, or that
/// are incomplete, are left alone.
fn complete_backups(folder: &Dir, label: &Path) -> Result<Vec<(u64, String, usize)>, InstallError> {
    let mut found = Vec::new();
    for entry in folder
        .entries()
        .map_err(|error| io_internal("list", label, error))?
    {
        let entry = entry.map_err(|error| io_internal("list", label, error))?;
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !valid_id(&id) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(Some(manifest)) = read_manifest(folder, &id) else {
            continue;
        };
        found.push((manifest.created_at, id, manifest.entries.len()));
    }
    found.sort_by(|left, right| right.cmp(left));
    Ok(found)
}

fn items(found: Vec<(u64, String, usize)>) -> Vec<serde_json::Value> {
    found
        .into_iter()
        .map(|(created_at, id, count)| json!({"name":id,"created_at":created_at,"count":count}))
        .collect()
}

fn list(user_root: &Path) -> Result<ActionResult, InstallError> {
    let (_, root) = open_canonical_user_root(user_root)?;
    let current = location::load(&root)?;
    let mut result = success(
        "ListHiveBackups",
        "hive.backups-listed",
        "recovery backups were listed; nothing was changed",
    );
    let found = match current.open(&root, false)? {
        Some(folder) => complete_backups(&folder, Path::new(&current.label()))?,
        None => Vec::new(),
    };
    let mut data = json!({
        "location": current.label(),
        "items": items(found),
    });
    // After the folder moved, backups made before stay in the default folder until the user
    // moves them; they are listed and can still be restored.
    if current != BackupLocation::Default {
        let old = match BackupLocation::Default.open(&root, false)? {
            Some(folder) => complete_backups(&folder, Path::new(location::DEFAULT_DIR))?,
            None => Vec::new(),
        };
        if !old.is_empty() {
            result.next_action = Some(format!(
                "hive storage backup move --user-root \"{}\"",
                user_root.display()
            ));
        }
        data["old_location"] = json!(location::DEFAULT_DIR);
        data["old_items"] = json!(items(old));
    }
    result.data = Some(data);
    Ok(result)
}

struct Change {
    path: PathBuf,
    bytes: Vec<u8>,
    executable: bool,
    current: Option<Vec<u8>>,
}

/// ADR-0031: a CLI restore overwrites files, so later changes in them can be lost. It is never
/// called irreversible: the files it replaces are always backed up first.
const RESTORE_WARNING_EN: &str = "Restoring overwrites the listed files, so changes made after \
     the backup may be lost. Hive backs up the current files first. To keep your later changes, \
     give an AI agent the prompt shown with this result instead.";
const RESTORE_WARNING_KO: &str = "복원하면 목록의 파일을 덮어써 백업 뒤에 바꾼 내용이 사라질 수 \
     있습니다. 덮어쓰기 전에 지금 파일을 먼저 백업합니다. 나중에 바꾼 내용을 지키려면 이 결과의 AI \
     에이전트 프롬프트를 AI 에이전트에 넣어 합치세요.";

/// The overwrite warning and the AI agent prompt every restore result carries (ADR-0031).
fn restore_guidance(
    user_root: &Path,
    backup: &str,
    current_copy: Option<&str>,
    items: &[String],
) -> serde_json::Value {
    let prompt = crate::agent_prompt::restore(
        &crate::agent_prompt::root_label(user_root),
        &crate::agent_prompt::RestorePrompt {
            situation: "I want files back from a Hive backup without losing the changes I made \
                        after it.",
            backup,
            current_copy,
            items,
        },
    );
    json!({
        "restore_warning": {"ko": RESTORE_WARNING_KO, "en": RESTORE_WARNING_EN},
        "agent_prompt": prompt,
    })
}

/// The verified files of one backup that differ from what is on disk now, and where the
/// backup is.
fn planned_changes(
    root: &Dir,
    id: &str,
    only: Option<&str>,
) -> Result<(String, Vec<Change>), InstallError> {
    let mut found = None;
    for (location, folder) in readable_folders(root)? {
        if let Some(manifest) = read_manifest(&folder, id)? {
            found = Some((location.entry_text(id), folder, manifest));
            break;
        }
    }
    let (backup, folder, manifest) = found.ok_or_else(|| {
        InstallError::Input(format!("no complete recovery backup has this id: {id}"))
    })?;
    if let Some(only) = only {
        if !manifest.entries.iter().any(|entry| entry.path == only) {
            return Err(InstallError::Input(format!(
                "this backup has no such file: {only}"
            )));
        }
    }

    let mut changes = Vec::new();
    for entry in manifest.entries {
        let path = PathBuf::from(&entry.path);
        let selected = only.map_or_else(
            || DEFAULT_RESTORE.contains(&entry.path.as_str()),
            |only| entry.path == only,
        );
        if !selected {
            continue;
        }
        let copy = Path::new(id).join("files").join(&path);
        let bytes = read_optional_regular(&folder, &copy, FILE_LIMIT)?
            .filter(|bytes| sha256_digest(bytes) == entry.digest)
            .ok_or_else(|| {
                InstallError::Conflict(format!(
                    "backup copy is missing or changed; nothing was restored: {}",
                    entry.path
                ))
            })?;
        let current = read_optional_regular(root, &path, FILE_LIMIT)?;
        if current.as_deref() != Some(bytes.as_slice()) {
            changes.push(Change {
                path,
                bytes,
                executable: entry.executable,
                current,
            });
        }
    }
    Ok((backup, changes))
}

fn restore(
    user_root: &Path,
    id: &str,
    only: Option<&str>,
    confirm: Option<&str>,
) -> Result<ActionResult, InstallError> {
    if !valid_id(id) {
        return Err(InstallError::Input("invalid backup id".to_owned()));
    }
    let (_, root) = open_canonical_user_root(user_root)?;
    let _lease = confirm
        .map(|_| lock_user_setup(&root).map_err(InstallError::Conflict))
        .transpose()?;
    let (backup, changes) = planned_changes(&root, id, only)?;
    let items: Vec<String> = changes
        .iter()
        .map(|change| portable(&change.path))
        .collect();
    let preview: Vec<_> = changes
        .iter()
        .map(|change| {
            json!({
                "path": portable(&change.path),
                "before": change.current.as_deref().map(sha256_digest),
                "after": sha256_digest(&change.bytes),
            })
        })
        .collect();
    let approval = sha256_digest(json!([id, only, preview]).to_string().as_bytes());

    let Some(confirm) = confirm else {
        let mut result = success(
            "RestoreHiveBackup",
            "hive.backup-restore-previewed",
            &format!("restore preview only; nothing was changed. {RESTORE_WARNING_EN}"),
        );
        if !changes.is_empty() {
            let selection = only.map_or_else(String::new, |only| format!(" --path \"{only}\""));
            result.next_action = Some(format!(
                "hive storage backup restore --id {id}{selection} --user-root \"{}\" --confirm {approval}",
                user_root.display()
            ));
        }
        let mut data = restore_guidance(user_root, &backup, None, &items);
        data["items"] = json!(preview);
        data["approval_digest"] = json!(approval);
        result.data = Some(data);
        return Ok(result);
    };
    if confirm != approval {
        return Err(InstallError::Conflict(
            "files changed after the restore preview; preview again. Nothing was restored"
                .to_owned(),
        ));
    }

    let saved = create(
        &root,
        "restore",
        changes.iter().map(|change| change.path.clone()),
    )?;
    let mut result = success(
        "RestoreHiveBackup",
        "hive.backup-restored",
        &format!("selected backup files were restored; no file was deleted. {RESTORE_WARNING_EN}"),
    );
    let knowledge_changes = changes
        .iter()
        .any(|change| change.path.starts_with(".hive/knowledge"));
    for change in changes {
        let existing = change
            .current
            .as_ref()
            .map(|_| file_permissions(&root, &change.path))
            .transpose()?;
        let permissions = existing.unwrap_or(FilePermissions {
            executable: change.executable,
            unix_mode: if change.executable {
                installed_unix_mode(true)
            } else {
                private_mode()
            },
        });
        write_atomic_with_permissions(
            &root,
            &change.path,
            &change.bytes,
            permissions,
            change.current.as_deref(),
            existing,
        )
        .map_err(|error| match &saved {
            Some(saved) => error.with_suffix(&format!(
                "; the files before this restore were saved at {}",
                portable(saved)
            )),
            None => error,
        })?;
        result.changed_paths.push(portable(&change.path));
    }
    if knowledge_changes {
        // Older knowledge beside the newer record of the last cloud sync would look like
        // changes and deletions of the user (OV170-284).
        crate::knowledge::cloud_compare_again(user_root);
    }
    let saved_text = saved.as_deref().map(portable);
    let mut data = restore_guidance(user_root, &backup, saved_text.as_deref(), &items);
    data["backup"] = json!(saved_text);
    result.data = Some(data);
    Ok(result)
}

/// The first step of `hive update`, before settings or projections change. Returns the files
/// that are not in the backup. A derived record that may not be read moves only after the rest
/// was saved, so a failed backup still changed nothing.
pub(crate) fn before_update(user_root: &Path) -> Result<Vec<Skipped>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            let (_, mut left_out) = save(&root, "update", Vec::new(), true)?;
            // The backup never held these, but the update reads them (OV170-423).
            for path in [crate::user_setup::USER_PROGRESS, skipped::DISCORD_GUIDE] {
                let path = Path::new(path);
                if read_optional_regular(&root, path, FILE_LIMIT)
                    .is_err_and(|error| skipped::unreadable(&error))
                {
                    left_out.push(Skipped::new(path, Why::NoPermission));
                }
            }
            skipped::set_aside(&root, &mut left_out)?;
            Ok(left_out)
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy of the project registry taken before `hive project registry rebuild` adds
/// entries (OV170-026).
pub(crate) fn before_registry_rebuild(user_root: &Path) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            create(
                &root,
                "registry-rebuild",
                vec![PathBuf::from(".hive/config/projects.yml")],
            )
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy of the collection registry taken before `hive project register` records
/// another folder of a project (`extra_locators`). An older 0.17 test build refuses that field,
/// so rolling back restores this copy.
pub(crate) fn before_catalog_move(user_root: &Path) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            create(
                &root,
                "catalog-move",
                vec![PathBuf::from(".hive/config/collections.yml")],
            )
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy of both project lists taken before a project joins the same project of another
/// computer (OV170-411).
pub(crate) fn before_project_join(user_root: &Path) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            create(
                &root,
                "project-join",
                vec![
                    PathBuf::from(".hive/config/collections.yml"),
                    PathBuf::from(".hive/config/projects.yml"),
                ],
            )
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy of the user roster taken before `hive update` renames its old `[gods]`
/// table (OV170-072).
pub(crate) fn before_roster_rename(user_root: &Path) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            create(
                &root,
                "roster-rename",
                vec![PathBuf::from(".hive/roster.toml")],
            )
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy of the user settings taken before Hive moves them to the current usage
/// monitor names (OV170-255).
pub(crate) fn before_usage_names(user_root: &Path) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            create(
                &root,
                "usage-names",
                vec![PathBuf::from(".hive/config/user-setup.yml")],
            )
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy of the user settings taken before settings of another computer replace some of
/// them (OV170-283).
pub(crate) fn before_shared_settings(user_root: &Path) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| {
            create(
                &root,
                "shared-settings",
                vec![PathBuf::from(".hive/config/user-setup.yml")],
            )
        })
        .map_err(|error| error.message().to_owned())
}

/// A verified copy taken before Hive edits one host settings file after the user's approval.
pub(crate) fn before_host_settings_change(
    user_root: &Path,
    operation: &str,
    settings: &str,
) -> Result<Option<PathBuf>, String> {
    open_canonical_user_root(user_root)
        .and_then(|(_, root)| create(&root, operation, vec![PathBuf::from(settings)]))
        .map_err(|error| error.message().to_owned())
}

pub(crate) fn list_command(user_root: &Path) -> ActionResult {
    list(user_root).unwrap_or_else(|error| super::failure("ListHiveBackups", &error))
}

pub(crate) fn restore_command(
    user_root: &Path,
    id: &str,
    only: Option<&str>,
    confirm: Option<&str>,
) -> ActionResult {
    restore(user_root, id, only, confirm)
        .unwrap_or_else(|error| super::failure("RestoreHiveBackup", &error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PROJECTS: &str = ".hive/config/projects.yml";

    fn seeded() -> (tempfile::TempDir, PathBuf, Dir) {
        let temporary = tempfile::tempdir().unwrap();
        let (user, root) = open_canonical_user_root(temporary.path()).unwrap();
        fs::create_dir_all(user.join(".hive/config")).unwrap();
        fs::write(user.join(PROJECTS), b"sixteen projects\n").unwrap();
        (temporary, user, root)
    }

    fn id_of(directory: &Path) -> String {
        directory.file_name().unwrap().to_str().unwrap().to_owned()
    }

    #[test]
    fn a_confirmed_restore_returns_exact_bytes_and_keeps_what_it_replaced() {
        let (_temporary, user, root) = seeded();
        let saved = create(&root, "install", Vec::new()).unwrap().unwrap();
        assert!(!saved.starts_with(".hive"));
        let id = id_of(&saved);
        // The 0.15.3 loss: the registry emptied and everything below .hive/backups deleted.
        fs::write(user.join(PROJECTS), b"projects: []\n").unwrap();
        let later = user.join(".hive/config/added-later.yml");
        fs::write(&later, b"newer\n").unwrap();

        let preview = restore(&user, &id, None, None).unwrap();
        assert_eq!(preview.changed_paths, Vec::<String>::new());
        assert_eq!(fs::read(user.join(PROJECTS)).unwrap(), b"projects: []\n");
        let approval = preview.data.unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();

        let restored = restore(&user, &id, None, Some(&approval)).unwrap();
        assert_eq!(
            fs::read(user.join(PROJECTS)).unwrap(),
            b"sixteen projects\n"
        );
        assert_eq!(fs::read(&later).unwrap(), b"newer\n");
        let replaced = restored.data.unwrap()["backup"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            fs::read(user.join(replaced).join("files").join(PROJECTS)).unwrap(),
            b"projects: []\n"
        );
    }

    /// ADR-0031: a CLI restore warns that overwriting can lose later changes, points to the AI
    /// agent prompt, never calls itself irreversible, and still saves what it replaces first.
    #[test]
    fn issue_407_defect_5_restore_warns_of_overwrites_and_offers_the_agent_prompt() {
        let (_temporary, user, root) = seeded();
        let id = id_of(&create(&root, "install", Vec::new()).unwrap().unwrap());
        fs::write(user.join(PROJECTS), b"a later edit\n").unwrap();
        let preview = restore(&user, &id, None, None).unwrap();
        let approval = preview.data.as_ref().unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        let restored = restore(&user, &id, None, Some(&approval)).unwrap();
        for result in [&preview, &restored] {
            let data = result.data.as_ref().unwrap();
            let prompt = data["agent_prompt"].as_str().unwrap();
            assert!(prompt.contains(&format!("hive-backups/{id}")), "{prompt}");
            assert!(prompt.contains(PROJECTS), "{prompt}");
            assert!(result.message.contains("may be lost"), "{}", result.message);
            assert!(result.message.contains("AI agent"), "{}", result.message);
            assert!(data["restore_warning"]["ko"]
                .as_str()
                .unwrap()
                .contains("사라질 수"));
            let text = serde_json::to_string(result).unwrap().to_lowercase();
            for forbidden in ["irreversible", "cannot be undone", "되돌릴 수 없"] {
                assert!(!text.contains(forbidden), "{forbidden}: {text}");
            }
        }
        let saved = restored.data.as_ref().unwrap()["backup"].as_str().unwrap();
        assert_eq!(
            fs::read(user.join(saved).join("files").join(PROJECTS)).unwrap(),
            b"a later edit\n",
            "the overwritten file was saved before the restore"
        );
        assert!(restored.data.as_ref().unwrap()["agent_prompt"]
            .as_str()
            .unwrap()
            .contains(saved));
    }

    #[test]
    fn a_file_changed_after_preview_is_not_overwritten() {
        let (_temporary, user, root) = seeded();
        let id = id_of(&create(&root, "install", Vec::new()).unwrap().unwrap());
        fs::write(user.join(PROJECTS), b"first edit\n").unwrap();
        let approval = restore(&user, &id, None, None).unwrap().data.unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        fs::write(user.join(PROJECTS), b"second edit\n").unwrap();
        assert!(restore(&user, &id, None, Some(&approval)).is_err());
        assert_eq!(fs::read(user.join(PROJECTS)).unwrap(), b"second edit\n");
    }

    #[test]
    fn a_changed_copy_or_an_escaping_manifest_is_refused() {
        let (_temporary, user, root) = seeded();
        let saved = create(&root, "install", Vec::new()).unwrap().unwrap();
        let id = id_of(&saved);
        fs::write(user.join(&saved).join("files").join(PROJECTS), b"forged\n").unwrap();
        assert!(restore(&user, &id, None, None).is_err());

        let manifest = user.join(&saved).join(MANIFEST);
        let original = fs::read_to_string(&manifest).unwrap();
        for path in [
            "../outside.yml",
            ".codex/auth.json",
            ".claude/.credentials.json",
        ] {
            fs::write(&manifest, original.replace(PROJECTS, path)).unwrap();
            assert!(restore(&user, &id, None, None).is_err(), "{path}");
        }
        assert!(restore(&user, "../x", None, None).is_err());
    }

    /// SB-49: older knowledge never sits beside the record of a newer cloud sync, which would
    /// read its gaps as deletions. What the user keeps only here stays marked.
    #[test]
    fn restored_knowledge_makes_the_next_cloud_sync_compare_everything() {
        let (_temporary, user, root) = seeded();
        let page = ".hive/knowledge/Wiki/theme.md";
        fs::create_dir_all(user.join(".hive/knowledge/Wiki")).unwrap();
        fs::write(user.join(page), b"old text\n").unwrap();
        let saved = create(&root, "test", vec![PathBuf::from(page)]);
        let id = id_of(&saved.unwrap().unwrap());
        fs::write(user.join(page), b"new text\n").unwrap();
        fs::write(user.join(PROJECTS), b"projects: []\n").unwrap();
        let state = user.join(".hive/runtime/cloud/state.json");
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        let record = json!({"provider": "neon", "target": "project-1", "state": {
            "schema_version": 1, "last_version": 7, "held": ["only-here"],
            "base": {"theme": {"version": 7, "sha256": "sha256:0"}}}});
        fs::write(&state, record.to_string()).unwrap();
        let bring_back = |only: Option<&str>| {
            let preview = restore(&user, &id, only, None).unwrap().data.unwrap();
            let approval = preview["approval_digest"].as_str().unwrap();
            restore(&user, &id, only, Some(approval)).unwrap();
            let text = fs::read_to_string(&state).unwrap();
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        };
        assert_eq!(bring_back(None), record, "settings alone keep the record");
        let after = bring_back(Some(page));
        assert_eq!(fs::read(user.join(page)).unwrap(), b"old text\n");
        assert_eq!(after["state"]["last_version"], 0);
        assert_eq!(after["state"]["base"], json!({}));
        assert_eq!(after["state"]["held"], json!(["only-here"]));
    }

    #[test]
    fn a_default_restore_leaves_state_and_product_files_alone() {
        let (_temporary, user, root) = seeded();
        let stale = [
            ".hive/runtime/usage-readings/halt.json",
            ".hive/claims/old.json",
            ".hive/guides/guide.md",
        ];
        for relative in stale {
            let path = user.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"old\n").unwrap();
        }
        let saved = create(&root, "uninstall", stale.map(PathBuf::from))
            .unwrap()
            .unwrap();
        for relative in stale {
            fs::write(user.join(relative), b"current\n").unwrap();
        }
        let id = id_of(&saved);
        let preview = restore(&user, &id, None, None).unwrap().data.unwrap();
        assert_eq!(preview["items"], json!([]));
        let named = restore(&user, &id, Some(stale[2]), None)
            .unwrap()
            .data
            .unwrap();
        assert_eq!(named["items"][0]["path"], stale[2]);
        assert_eq!(
            tree_files(&root, Path::new(".hive/guides")).unwrap(),
            [Path::new(".hive/guides").join("guide.md")]
        );
    }

    #[test]
    fn sign_in_files_are_never_copied() {
        let (_temporary, user, root) = seeded();
        fs::create_dir_all(user.join(".codex")).unwrap();
        fs::write(user.join(".codex/auth.json"), b"synthetic").unwrap();
        let saved = create(&root, "install", Vec::new()).unwrap().unwrap();
        assert!(!user.join(&saved).join("files/.codex/auth.json").exists());
        assert!(create(&root, "install", [PathBuf::from(".codex/auth.json")]).is_err());
    }

    fn choose(user: &Path, folder: &Path) {
        fs::write(
            user.join(".hive/config/user-setup.yml"),
            format!(
                "schema_version: 1\nbackup:\n  location: '{}'\n",
                folder.display()
            ),
        )
        .unwrap();
    }

    #[test]
    fn a_chosen_folder_elsewhere_receives_every_kind_of_backup() {
        let (_temporary, user, root) = seeded();
        let other = tempfile::tempdir().unwrap();
        let folder = other.path().canonicalize().unwrap().join("Hive backups");
        choose(&user, &folder);

        let saved = create(&root, "install", Vec::new()).unwrap().unwrap();
        assert!(saved.starts_with(&folder), "{}", saved.display());
        assert!(!user.join(location::DEFAULT_DIR).exists());
        assert_eq!(
            fs::read(saved.join("files").join(PROJECTS)).unwrap(),
            b"sixteen projects\n"
        );
        let id = id_of(&saved);
        let listed = list(&user).unwrap().data.unwrap();
        assert_eq!(listed["location"], folder.display().to_string());
        assert_eq!(listed["items"][0]["name"], id);
        assert_eq!(listed["old_items"], json!([]));

        let derived = ".hive/index/knowledge.sqlite3";
        fs::create_dir_all(user.join(".hive/index")).unwrap();
        fs::write(user.join(derived), b"derived").unwrap();
        let moved = quarantine(&root, Path::new(derived), "document", "test")
            .unwrap()
            .unwrap();
        assert!(Path::new(&moved.backup).starts_with(portable(&folder)));
        assert!(!user.join(location::DEFAULT_DIR).exists());
    }

    /// Upgrade contract U4 (OV170-224 item 2c): every registered derived path, not only setup
    /// progress, is backed up and set aside when damaged; user data is never set aside.
    #[test]
    fn every_registered_derived_path_is_set_aside_and_user_data_is_refused() {
        use hive_core::state_registry::STATE_REGISTRY;

        let (_temporary, user, root) = seeded();
        let damaged: &[u8] = b"{{{ damaged";
        for entry in STATE_REGISTRY {
            // The quarantine folder is where set-aside files go; it is not set aside itself.
            if entry.path == ".hive/quarantine/" {
                continue;
            }
            let relative = if entry.path.ends_with('/') {
                format!("{}damaged-record.json", entry.path)
            } else {
                entry.path.to_owned()
            };
            let class = hive_core::state_registry::classify(&relative).map(|found| found.class);
            fs::create_dir_all(user.join(&relative).parent().unwrap()).unwrap();
            fs::write(user.join(&relative), damaged).unwrap();
            let result = quarantine(&root, Path::new(&relative), "document", "test");
            if class == Some(StateClass::Derived) {
                let moved = result
                    .unwrap_or_else(|error| panic!("{relative}: {error}"))
                    .unwrap_or_else(|| panic!("{relative}: nothing was set aside"));
                assert_eq!(moved.path, relative);
                assert!(!user.join(&relative).exists(), "{relative}");
                assert_eq!(
                    fs::read(user.join(&moved.moved_to)).unwrap(),
                    damaged,
                    "{relative}"
                );
                assert_eq!(
                    fs::read(user.join(&moved.backup).join("files").join(&relative)).unwrap(),
                    damaged,
                    "{relative}"
                );
            } else {
                assert!(result.is_err(), "{relative}: user data was set aside");
                assert_eq!(
                    fs::read(user.join(&relative)).unwrap(),
                    damaged,
                    "{relative}"
                );
            }
        }
    }

    #[test]
    fn an_unusable_chosen_folder_stops_the_backup_before_any_change() {
        let (_temporary, user, root) = seeded();
        let other = tempfile::tempdir().unwrap();
        let blocker = other.path().canonicalize().unwrap().join("a-file");
        fs::write(&blocker, b"x").unwrap();
        choose(&user, &blocker.join("inside"));
        assert!(create(&root, "install", Vec::new()).is_err());
        assert!(before_update(&user).is_err());
        assert!(!user.join(location::DEFAULT_DIR).exists());
        choose(&user, Path::new("relative/folder"));
        assert!(create(&root, "install", Vec::new()).is_err());
    }

    /// OV170-394: Hive never leaves a user's file out of the backup without a word, and moves
    /// nothing when the backup fails.
    #[test]
    fn a_user_file_without_read_permission_stops_the_update_before_any_change() {
        let (_temporary, user, _root) = seeded();
        let record = ".hive/install/codex.json";
        fs::create_dir_all(user.join(".hive/install")).unwrap();
        fs::write(user.join(record), b"{}").unwrap();
        let (Some(_projects), Some(_record)) = (
            skipped::NoRead::new(&user.join(PROJECTS)),
            skipped::NoRead::new(&user.join(record)),
        ) else {
            return;
        };
        let refused = before_update(&user).unwrap_err();
        assert!(refused.contains("nothing was changed"), "{refused}");
        assert_eq!(skipped::denied_path(&refused).as_deref(), Some(PROJECTS));
        assert!(user.join(record).exists());
        assert!(!user.join(".hive/quarantine").exists());
        assert!(!user.join(location::DEFAULT_DIR).exists());
    }

    /// The manifest and the report name what is missing, and other operations stay strict.
    #[test]
    fn a_backup_past_an_unreadable_record_says_it_is_not_complete() {
        let (_temporary, user, root) = seeded();
        let record = ".hive/install/codex.json";
        fs::create_dir_all(user.join(".hive/install")).unwrap();
        fs::write(user.join(record), b"{}").unwrap();
        let Some(mut denied) = skipped::NoRead::new(&user.join(record)) else {
            return;
        };
        assert!(create(&root, "uninstall", Vec::new()).is_err());
        let (saved, left_out) = save(&root, "update", Vec::new(), true).unwrap();
        let folder = saved.unwrap();
        assert_eq!(left_out.len(), 1);
        assert!(user.join(record).exists());
        let manifest: Manifest =
            serde_json::from_slice(&fs::read(user.join(folder).join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest.skipped, [record]);
        let moved = before_update(&user).unwrap();
        let target = moved[0].moved_to.clone().expect("moved");
        denied.moved_to(user.join(&target));
        let mut result = success("Test", "hive.test", "done");
        skipped::attach(
            &moved,
            crate::user_setup::InterfaceLanguage::Ko,
            &mut result,
        );
        assert!(result.message.contains(record), "{}", result.message);
        assert!(
            result.message.contains("백업에 넣지 못한"),
            "{}",
            result.message
        );
        assert_eq!(
            result.data.unwrap()["backup_skipped"][0]["moved_to"],
            target
        );
    }

    /// OV170-423: the guide copy is not in the backup, but the update reads it.
    #[test]
    fn a_guide_without_read_permission_is_set_aside() {
        let (_temporary, user, _root) = seeded();
        fs::create_dir_all(user.join(".hive/guides")).unwrap();
        fs::write(user.join(skipped::DISCORD_GUIDE), b"guide").unwrap();
        let Some(mut denied) = skipped::NoRead::new(&user.join(skipped::DISCORD_GUIDE)) else {
            return;
        };
        let left = before_update(&user).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].path, skipped::DISCORD_GUIDE);
        let moved = user.join(left[0].moved_to.as_deref().expect("moved"));
        denied.moved_to(moved.clone());
        assert!(!user.join(skipped::DISCORD_GUIDE).exists());
        drop(denied);
        assert_eq!(fs::read(moved).unwrap(), b"guide");
    }

    /// OV170-423: the update goes on without the guide that can be neither read nor moved, names
    /// it with the reason, and `hive doctor` keeps naming it until it can be read.
    #[test]
    fn a_stuck_guide_stays_and_the_update_goes_on() {
        let (_temporary, user, root) = seeded();
        let guide = user.join(skipped::DISCORD_GUIDE);
        fs::create_dir_all(guide.parent().unwrap()).unwrap();
        fs::write(&guide, b"old guide").unwrap();
        let Some(denied) = skipped::NoRead::stuck(&guide) else {
            return;
        };
        for _ in 0..2 {
            let left = before_update(&user).expect("the update goes on");
            assert_eq!((left.len(), &left[0].moved_to), (1, &None));
            let error = left[0].move_error.as_deref().expect("reason");
            assert!(error.contains("(os error "), "{error}");
            let mut result = success("Test", "hive.test", "done");
            let language = crate::user_setup::InterfaceLanguage::Ko;
            skipped::attach(&left, language, &mut result);
            for part in [skipped::DISCORD_GUIDE, "(os error ", "`hive update`"] {
                assert!(result.message.contains(part), "{}", result.message);
            }
            let blocked = super::super::knowledge_files::blocked(&root, skipped::DISCORD_GUIDE);
            assert_eq!(blocked.expect("not in the way"), None);
            let mut files = std::collections::BTreeMap::new();
            super::super::seed_root_knowledge(&root, &mut files).expect("the plan goes on");
            assert_eq!(skipped::denied_files(&user), [skipped::DISCORD_GUIDE]);
        }
        drop(denied);
        assert_eq!(fs::read(&guide).unwrap(), b"old guide");
        assert_eq!(skipped::denied_files(&user), Vec::<String>::new());
    }

    /// OV170-423: a record that the update needs stops it before any change, by name. A record
    /// that did move is back in its place.
    #[test]
    fn a_stuck_record_that_the_update_needs_stops_it_and_undoes_every_move() {
        let (_temporary, user, _root) = seeded();
        let moves = user.join(".hive/config/user-active-skills.yml");
        let record = ".hive/install/codex.json";
        fs::create_dir_all(user.join(".hive/install")).unwrap();
        fs::write(&moves, b"skills").unwrap();
        fs::write(user.join(record), b"{}").unwrap();
        let (Some(movable), Some(stuck)) = (
            skipped::NoRead::new(&moves),
            skipped::NoRead::stuck(&user.join(record)),
        ) else {
            return;
        };
        let refused = before_update(&user).unwrap_err();
        assert!(refused.contains("nothing was changed"), "{refused}");
        assert_eq!(skipped::denied_path(&refused).as_deref(), Some(record));
        drop((movable, stuck));
        assert_eq!(fs::read(&moves).unwrap(), b"skills");
        assert_eq!(fs::read(user.join(record)).unwrap(), b"{}");
        assert_eq!(before_update(&user).unwrap(), []);
    }

    #[test]
    fn a_backup_that_cannot_be_written_fails_and_an_empty_root_needs_none() {
        let (_temporary, user, root) = seeded();
        fs::write(user.join(location::DEFAULT_DIR), b"not a folder").unwrap();
        assert!(create(&root, "install", Vec::new()).is_err());
        assert_eq!(
            fs::read(user.join(PROJECTS)).unwrap(),
            b"sixteen projects\n"
        );

        let empty = tempfile::tempdir().unwrap();
        let (_, empty_root) = open_canonical_user_root(empty.path()).unwrap();
        assert_eq!(create(&empty_root, "install", Vec::new()).unwrap(), None);
    }
}
