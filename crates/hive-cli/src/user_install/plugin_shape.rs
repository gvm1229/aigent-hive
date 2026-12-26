//! Clears what blocks a file of Hive's plugin folder (OV170-344).
//!
//! A changed plugin file is a user's edit ([`super::user_edits`]) and a deleted one is installed
//! again. A folder, a link or a huge file in the place of a plugin file, or a file or link in
//! the place of a plugin folder, is neither: nothing could be read or written there, and every
//! install and update stopped.
//!
//! [`clear`] moves such an object, unread, to `.hive/quarantine/` and names it in the result. The
//! files that were behind it come back from their saved copies, so a user's earlier edit of one
//! of them stays. The install then writes whatever is still missing.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use serde_json::{json, Value};

use super::{
    backup, capability_parent, hive_exclusive_entry, io_internal, is_managed_ownership,
    pending_host, portable, read_installed_manifest, record_recovery, selected_host, user_edits,
    InstallError, UserHost, UserOwnershipEntry, MAX_USER_FILE_BYTES,
};

/// The machine result has an 8 KiB budget, so it names this many paths and counts the rest.
const LISTED: usize = 5;

/// What blocked one host's plugin folder.
#[derive(Clone, Debug)]
pub(crate) struct Cleared {
    host: UserHost,
    /// Where it was, and where it is now.
    moved: Vec<(String, String)>,
}

/// Moves everything that blocks a plugin file of `host` out of the way.
pub(super) fn clear(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
) -> Result<Option<Cleared>, InstallError> {
    let mut paths = recorded_files(root, host)
        .into_iter()
        .map(|entry| entry.path)
        .collect::<BTreeSet<_>>();
    if let Some(evidence) = record_recovery::evidence(user_root, host)? {
        paths.extend(evidence.paths());
    }
    let mut moved: Vec<(String, String)> = Vec::new();
    for path in paths.iter().filter(|path| in_plugin_folder(path)) {
        let Some(blocked) = blocked_at(root, Path::new(path))? else {
            continue;
        };
        if let Some(target) = backup::set_aside_unread(root, &blocked)? {
            moved.push((portable(&blocked), portable(&target)));
        }
    }
    if moved.is_empty() {
        return Ok(None);
    }
    // One object can block every host: `.hive/marketplaces` itself. All of them get their files
    // back now, or the next host would count its own as deleted by the user.
    for host in user_edits::HOSTS {
        // A copy that is set aside while its app runs comes back as a whole later.
        if pending_host::copy_is_away(root, selected_host(host)) {
            continue;
        }
        for entry in recorded_files(root, host) {
            if moved
                .iter()
                .any(|(from, _)| Path::new(&entry.path).starts_with(from))
            {
                user_edits::put_back(root, &entry)?;
            }
        }
    }
    Ok(Some(Cleared { host, moved }))
}

fn recorded_files(root: &Dir, host: UserHost) -> Vec<UserOwnershipEntry> {
    read_installed_manifest(root, &user_edits::manifest_relative(host), host)
        .ok()
        .flatten()
        .map_or_else(Vec::new, |manifest| manifest.entries)
        .into_iter()
        .filter(|entry| {
            is_managed_ownership(&entry.ownership)
                && hive_exclusive_entry(host, entry)
                && in_plugin_folder(&entry.path)
        })
        .collect()
}

/// Folders that hold nothing but Hive's plugin copies.
fn in_plugin_folder(path: &str) -> bool {
    [".hive/marketplaces/", ".hive/plugins/"]
        .iter()
        .any(|folder| path.starts_with(folder))
}

/// The first part of `file` below `.hive` that cannot be what Hive needs there.
fn blocked_at(root: &Dir, file: &Path) -> Result<Option<PathBuf>, InstallError> {
    let mut path = PathBuf::from(".hive");
    for part in file.components().skip(1) {
        path.push(part);
        let Some((parent, name)) = capability_parent(root, &path, false)? else {
            return Ok(None);
        };
        let found = match parent.symlink_metadata(&name) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_internal("inspect", &path, error)),
        };
        let fits = if path == file {
            found.is_file() && found.len() <= MAX_USER_FILE_BYTES
        } else {
            found.is_dir()
        };
        if found.file_type().is_symlink() || !fits {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// What was moved, in plain words.
pub(super) fn sentence(cleared: &Cleared, korean: bool) -> String {
    let names = record_recovery::names(
        &cleared
            .moved
            .iter()
            .map(|(from, _)| from)
            .collect::<Vec<_>>(),
        korean,
    );
    if korean {
        format!("Hive 플러그인 폴더에서 Hive 파일의 자리를 막고 있던 항목을 .hive/quarantine/으로 옮기고 Hive 파일을 다시 설치했습니다: {names}.")
    } else {
        format!("Items that blocked Hive's own files in the plugin folder were moved to .hive/quarantine/, and Hive's files were installed again: {names}.")
    }
}

/// Machine-readable form of the same report.
pub(super) fn report(cleared: &Cleared) -> Value {
    json!({
        "host": cleared.host.as_str(),
        "count": cleared.moved.len(),
        "moved": cleared
            .moved
            .iter()
            .take(LISTED)
            .map(|(from, to)| json!({"path": from, "moved_to": to}))
            .collect::<Vec<_>>(),
    })
}
