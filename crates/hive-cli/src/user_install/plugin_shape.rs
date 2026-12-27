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
//!
//! Files the user added are found by [`added`] (OV170-392). Codex and Claude Code do not mind
//! them. Antigravity replaces the whole folder it loads and Hive compares that folder with the
//! plugin folder it came from, so both must hold nothing else. What was added goes to the
//! quarantine too, unread and named in the result.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use serde_json::{json, Value};

use super::{
    backup, capability_parent, claim_recovery, hive_exclusive_entry, is_managed_ownership,
    pending_host, portable, read_installed_manifest, read_optional_regular, record_recovery,
    selected_host, user_edits, InstallError, UserHost, UserOwnershipEntry,
    ANTIGRAVITY_SOURCE_RELATIVE, ANTIGRAVITY_STAGE_RELATIVE, MAX_USER_FILE_BYTES,
};

/// The machine result has an 8 KiB budget, so it names this many paths and counts the rest.
const LISTED: usize = 5;

/// Names below one folder, with "/" between the parts.
type Names = BTreeSet<String>;

/// What was moved out of one host's plugin folder: where it was, and where it is now.
#[derive(Clone, Debug)]
pub(crate) struct Cleared {
    host: UserHost,
    /// It blocked a file of Hive.
    moved: Vec<(String, String)>,
    /// The user added it.
    added: Vec<(String, String)>,
}

impl Cleared {
    const fn new(host: UserHost) -> Self {
        Self {
            host,
            moved: Vec::new(),
            added: Vec::new(),
        }
    }

    fn found(self) -> Option<Self> {
        (!self.moved.is_empty() || !self.added.is_empty()).then_some(self)
    }

    /// Moves every item of `folder` that `names` does not account for to the quarantine.
    fn move_added(&mut self, root: &Dir, folder: &str, names: &Names) -> Result<(), InstallError> {
        let items = added(root, folder, names);
        if items.is_empty() {
            return Ok(());
        }
        let quarantine = claim_recovery::quarantine_folder(ADDED)?;
        for item in items {
            let target = claim_recovery::move_aside(root, &item, &quarantine.join(&item))?;
            user_edits::saved::note_moved(root, self.host, &portable(&item), &target);
            self.added.push((portable(&item), target));
        }
        Ok(())
    }
}

/// The quarantine folder of what the user added. The cleanup never empties it.
pub(crate) const ADDED: &str = "plugin-files";

/// The paths of `entries` below `folder`.
pub(super) fn names_in<'a>(paths: impl IntoIterator<Item = &'a str>, folder: &str) -> Names {
    paths
        .into_iter()
        .filter_map(|path| path.strip_prefix(folder)?.strip_prefix('/'))
        .map(str::to_owned)
        .collect()
}

/// Everything below `folder` that is no file in `names`. Reads no file and follows no link. A
/// folder without any file of Hive counts as one item, and one that holds nothing not at all.
pub(super) fn added(root: &Dir, folder: &str, names: &Names) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Some(directory) = open_folder(root, folder) {
        add_unnamed(&directory, Path::new(""), names, &mut found);
    }
    found.sort();
    found
        .into_iter()
        .map(|item| Path::new(folder).join(item))
        .collect()
}

pub(super) fn open_folder(root: &Dir, folder: &str) -> Option<Dir> {
    let (parent, name) = capability_parent(root, Path::new(folder), false).ok()??;
    parent.open_dir_nofollow(name).ok()
}

fn add_unnamed(directory: &Dir, prefix: &Path, names: &Names, found: &mut Vec<PathBuf>) {
    for entry in directory.entries().into_iter().flatten().flatten() {
        let name = entry.file_name();
        let item = prefix.join(&name);
        let path = portable(&item);
        let Ok(metadata) = directory.symlink_metadata(&name) else {
            continue;
        };
        // An interrupted replacement has its own repair.
        if claim_recovery::in_claim(&path)
            || (names.contains(&path)
                && metadata.is_file()
                && metadata.len() <= MAX_USER_FILE_BYTES)
        {
            continue;
        }
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            if let Ok(child) = directory.open_dir_nofollow(&name) {
                let inside = format!("{path}/");
                if names
                    .range(inside.clone()..)
                    .next()
                    .is_some_and(|name| name.starts_with(&inside))
                {
                    add_unnamed(&child, &item, names, found);
                    continue;
                }
                if holds_nothing(&child) {
                    continue;
                }
            }
        }
        found.push(item);
    }
}

fn holds_nothing(folder: &Dir) -> bool {
    folder.entries().is_ok_and(|mut entries| {
        entries.all(|entry| {
            entry.is_ok_and(|entry| {
                folder
                    .open_dir_nofollow(entry.file_name())
                    .is_ok_and(|child| holds_nothing(&child))
            })
        })
    })
}

/// Removes the folders below `folder` that hold nothing.
pub(super) fn drop_empty_folders(root: &Dir, folder: &str) {
    if let Some(directory) = open_folder(root, folder) {
        drop_empty(&directory);
    }
}

/// The system refuses to remove a folder that holds something.
fn drop_empty(folder: &Dir) {
    for entry in folder.entries().into_iter().flatten().flatten() {
        if let Ok(child) = folder.open_dir_nofollow(entry.file_name()) {
            drop_empty(&child);
            drop(child);
            let _ = folder.remove_dir(entry.file_name());
        }
    }
}

/// The plugin files of Antigravity among `paths`. An early record names its copy, not the source.
fn antigravity_names<'a>(paths: impl IntoIterator<Item = &'a str> + Clone) -> Names {
    let mut names = names_in(paths.clone(), ANTIGRAVITY_SOURCE_RELATIVE);
    names.extend(names_in(paths, ANTIGRAVITY_STAGE_RELATIVE));
    names
}

fn recorded_antigravity_names(root: &Dir) -> Option<Names> {
    let host = UserHost::Antigravity;
    let manifest = read_installed_manifest(root, &user_edits::manifest_relative(host), host)
        .ok()
        .flatten()?;
    let entries = manifest
        .entries
        .iter()
        .filter(|entry| is_managed_ownership(&entry.ownership))
        .map(|entry| entry.path.as_str());
    Some(antigravity_names(entries)).filter(|names| names.contains("plugin.json"))
}

/// Moves what blocks a plugin file of `host` out of the way, and what the user added to a folder
/// of Antigravity. `recovered` names what was moved, also when a later step fails.
pub(super) fn clear(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
    recovered: &mut Vec<record_recovery::Recovered>,
) -> Result<(), InstallError> {
    let mut cleared = Cleared::new(host);
    let result = clear_into(user_root, root, &mut cleared);
    recovered.extend(
        cleared
            .found()
            .map(record_recovery::Recovered::PluginFolder),
    );
    result
}

fn clear_into(user_root: &Path, root: &Dir, cleared: &mut Cleared) -> Result<(), InstallError> {
    let host = cleared.host;
    let mut paths = recorded_files(root, host)
        .into_iter()
        .map(|entry| entry.path)
        .collect::<BTreeSet<_>>();
    if let Some(evidence) = record_recovery::evidence(user_root, host)? {
        paths.extend(evidence.paths());
    }
    for path in paths.iter().filter(|path| in_plugin_folder(path)) {
        let Some(blocked) = blocked_at(root, Path::new(path))? else {
            continue;
        };
        if let Some(target) = backup::set_aside_unread(root, &blocked)? {
            cleared.moved.push((portable(&blocked), portable(&target)));
        }
    }
    // Without a record of Hive the folder may be somebody else's plugin.
    if host == UserHost::Antigravity
        && (record_recovery::exists(root, &user_edits::manifest_relative(host))
            || record_recovery::lost(root, host))
    {
        let names = antigravity_names(paths.iter().map(String::as_str));
        if names.contains("plugin.json") {
            cleared.move_added(root, ANTIGRAVITY_SOURCE_RELATIVE, &names)?;
            cleared.move_added(root, ANTIGRAVITY_STAGE_RELATIVE, &names)?;
        }
    }
    if cleared.moved.is_empty() {
        return Ok(());
    }
    // One object can block every host: `.hive/marketplaces` itself. All of them get their files
    // back now, or the next host would count its own as deleted by the user.
    for host in user_edits::HOSTS {
        // A copy that is set aside while its app runs comes back as a whole later.
        if pending_host::copy_is_away(root, selected_host(host)) {
            continue;
        }
        for entry in recorded_files(root, host) {
            if cleared
                .moved
                .iter()
                .any(|(from, _)| Path::new(&entry.path).starts_with(from))
            {
                user_edits::put_back(root, &entry)?;
            }
        }
    }
    Ok(())
}

/// Once record and files agree: the copy Antigravity loads holds recorded files only, and its
/// `plugin.json`, without which no other file of it can be settled.
pub(super) fn clear_app_copy(
    root: &Dir,
    recovered: &mut Vec<record_recovery::Recovered>,
) -> Result<(), InstallError> {
    let host = UserHost::Antigravity;
    let Some(names) = recorded_antigravity_names(root) else {
        return Ok(());
    };
    let mut cleared = Cleared::new(host);
    let result = cleared.move_added(root, ANTIGRAVITY_STAGE_RELATIVE, &names);
    recovered.extend(
        cleared
            .found()
            .map(record_recovery::Recovered::PluginFolder),
    );
    result?;
    drop_empty_folders(root, ANTIGRAVITY_STAGE_RELATIVE);
    let stage = Path::new(ANTIGRAVITY_STAGE_RELATIVE);
    let in_copy = |name: &str| record_recovery::exists(root, &stage.join(name));
    if in_copy("plugin.json") || !names.iter().any(|name| in_copy(name)) {
        return Ok(());
    }
    let source = format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json");
    let entry = recorded_files(root, host)
        .into_iter()
        .find(|entry| entry.path == source);
    let bytes = read_optional_regular(root, Path::new(&source), MAX_USER_FILE_BYTES)?;
    if let (Some(entry), Some(bytes)) = (entry, bytes) {
        user_edits::write_managed(root, &stage.join("plugin.json"), &entry, &bytes)?;
    }
    Ok(())
}

/// What [`clear`] and [`clear_app_copy`] would move because the user added it. Reads only.
pub(super) fn waiting(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
) -> Result<Vec<String>, InstallError> {
    if host != UserHost::Antigravity {
        return Ok(Vec::new());
    }
    let Some(names) = recorded_antigravity_names(root) else {
        return Ok(Vec::new());
    };
    let mut items = added(root, ANTIGRAVITY_STAGE_RELATIVE, &names);
    if let Some(evidence) = record_recovery::evidence(user_root, host)? {
        let mut known = antigravity_names(evidence.paths().iter().map(String::as_str));
        known.extend(names);
        let source = Path::new(ANTIGRAVITY_SOURCE_RELATIVE);
        // What sits in the place of a file or folder of Hive is [`blocked`].
        items.extend(
            added(root, ANTIGRAVITY_SOURCE_RELATIVE, &known)
                .into_iter()
                .filter(|item| !known.iter().any(|name| source.join(name).starts_with(item))),
        );
    }
    Ok(items.iter().map(|item| portable(item)).collect())
}

/// Recorded files of `host` whose place holds something else. Reads only.
pub(super) fn blocked(root: &Dir, host: UserHost) -> Vec<String> {
    recorded_files(root, host)
        .into_iter()
        .filter_map(|entry| blocked_at(root, Path::new(&entry.path)).ok()?)
        .map(|path| portable(&path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// What the user added to the folder Hive installs `host` from, measured by its record. Reads
/// only.
pub(super) fn added_to_source(root: &Dir, host: UserHost) -> Vec<String> {
    let folder = format!(".hive/marketplaces/{}", host.as_str());
    let recorded = recorded_files(root, host);
    let names = names_in(recorded.iter().map(|entry| entry.path.as_str()), &folder);
    added(root, &folder, &names)
        .iter()
        .map(|item| portable(item))
        .collect()
}

/// What lies in Hive's plugin folders outside the folder of every host in `present`. Reads only.
pub(super) fn beside_the_hosts(root: &Dir, present: &[UserHost]) -> Vec<String> {
    let recorded = present
        .iter()
        .flat_map(|host| recorded_files(root, *host))
        .map(|entry| entry.path)
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    for folder in [".hive/marketplaces", ".hive/plugins"] {
        let names = names_in(recorded.iter().map(String::as_str), folder);
        found.extend(
            added(root, folder, &names)
                .iter()
                .map(|item| portable(item)),
        );
    }
    found.retain(|path| {
        !present.iter().any(|host| {
            Path::new(path).starts_with(format!(".hive/marketplaces/{}", host.as_str()))
        })
    });
    found
}

/// Before every plugin folder is deleted for a fresh install: what the user added to one.
pub(super) fn save_added(
    user_root: &Path,
    root: &Dir,
    recovered: &mut Vec<record_recovery::Recovered>,
) -> Result<(), InstallError> {
    for host in user_edits::HOSTS {
        let folder = format!(".hive/marketplaces/{}", host.as_str());
        let mut names = names_in(
            recorded_files(root, host)
                .iter()
                .map(|entry| entry.path.as_str()),
            &folder,
        );
        if let Some(evidence) = record_recovery::evidence(user_root, host)? {
            names.extend(names_in(
                evidence.paths().iter().map(String::as_str),
                &folder,
            ));
        }
        let mut cleared = Cleared::new(host);
        let result = cleared.move_added(root, &folder, &names);
        recovered.extend(
            cleared
                .found()
                .map(record_recovery::Recovered::PluginFolder),
        );
        result?;
    }
    Ok(())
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
    hive_wiki::left_out::first_blocked(root, file, MAX_USER_FILE_BYTES)
        .map(|blocked| blocked.map(|blocked| blocked.path))
        .map_err(|error| InstallError::Internal(error.to_string()))
}

/// What was moved, in plain words.
pub(super) fn sentence(cleared: &Cleared, korean: bool) -> String {
    let names = |moved: &[(String, String)]| {
        record_recovery::names(
            &moved.iter().map(|(from, _)| from).collect::<Vec<_>>(),
            korean,
        )
    };
    let mut text = Vec::new();
    if !cleared.moved.is_empty() {
        let names = names(&cleared.moved);
        text.push(if korean {
            format!("Hive 플러그인 폴더에서 Hive 파일의 자리를 막고 있던 항목을 .hive/quarantine/으로 옮기고 Hive 파일을 다시 설치했습니다: {names}.")
        } else {
            format!("Items that blocked Hive's own files in the plugin folder were moved to .hive/quarantine/, and Hive's files were installed again: {names}.")
        });
    }
    if let Some((from, to)) = cleared.added.first() {
        let names = names(&cleared.added);
        let folder = to.strip_suffix(from.as_str()).unwrap_or(to);
        text.push(if korean {
            format!("Hive 플러그인 폴더에 직접 넣은 항목은 지우지 않고 {folder}(으)로 옮겼습니다: {names}.")
        } else {
            format!("Items you added to a Hive plugin folder were not deleted. They were moved to {folder}: {names}.")
        });
    }
    text.join(" ")
}

/// Machine-readable form of the same report.
pub(super) fn report(cleared: &Cleared) -> Value {
    let listed = |moved: &[(String, String)]| {
        moved
            .iter()
            .take(LISTED)
            .map(|(from, to)| json!({"path": from, "moved_to": to}))
            .collect::<Vec<_>>()
    };
    let mut report = json!({
        "host": cleared.host.as_str(),
        "count": cleared.moved.len(),
        "moved": listed(&cleared.moved),
    });
    if !cleared.added.is_empty() {
        report["added"] = json!({
            "count": cleared.added.len(),
            "moved": listed(&cleared.added),
        });
    }
    report
}
