//! Changes the user made in the plugin copy a host loads (OV170-315).
//!
//! Every host copies Hive's plugin folder to a place of its own and loads that copy, so that is
//! where a user finds and edits a Skill. Claude Code and Codex keep it in their plugin cache and
//! drop it when Hive registers the plugin again; Antigravity keeps one folder beside the source.
//! Hive never writes to a cache. It reads the copy before the host replaces it and puts the
//! change into the source folder, so the host's next copy holds it, and everything
//! [`super`] does for a changed source file applies.
//!
//! A cache copy may also just be old. A file counts as changed only in a copy of the installed
//! version, or in the only copy the host has, and only when its bytes are neither Hive's own nor a version this list already has.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use serde_json::Value;

use super::{
    claim_recovery, fits, hive_exclusive_entry, is_managed_ownership, load, manifest_relative,
    pending_host, plan_digest, read_folder, read_installed_manifest, read_optional_regular,
    record_recovery, selected_host, sha256_digest, stage_path, Drift, Edit, InstallError, Ledger,
    UserHost, UserOwnershipEntry, UserOwnershipManifest, MAX_USER_FILE_BYTES,
};
use crate::user_install::{has_open_transaction_at, open_user_root_for_setup, setup_lock};

/// Changed in the source folder and, differently, in the host's copy.
pub(super) type SecondVersion = (UserOwnershipEntry, Vec<u8>);

/// The plugin folder Hive installs for a host that keeps its copy in a cache, and that cache.
/// The cache holds one folder per version, named by the host.
const fn cache_of(host: UserHost) -> Option<(&'static str, &'static str)> {
    match host {
        UserHost::Claude => Some((
            ".hive/marketplaces/claude/plugins/aigent-hive",
            ".claude/plugins/cache/aigent-hive/aigent-hive",
        )),
        UserHost::Codex => Some((
            ".hive/marketplaces/codex/plugins/aigent-hive",
            ".codex/plugins/cache/aigent-hive/aigent-hive",
        )),
        UserHost::Antigravity => None,
    }
}

/// The exact version, test number included, that a plugin folder names. Codex's own manifest
/// carries only the product version, so the Claude one beside it is read for both.
fn version(root: &Dir, plugin: &str) -> Option<String> {
    let manifest = format!("{plugin}/.claude-plugin/plugin.json");
    let bytes = read_optional_regular(root, Path::new(&manifest), MAX_USER_FILE_BYTES).ok()??;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value["version"].as_str().map(str::to_owned)
}

/// The host's cache copy of the plugin folder Hive installed.
struct Copy {
    source: &'static str,
    folder: String,
    /// The copy holds the installed version. Otherwise an install stopped after it replaced the
    /// plugin folder (OV170-328) and the host still loads its only, older copy.
    current: bool,
}

fn cache_copy(root: &Dir, host: UserHost) -> Option<Copy> {
    let (source, cache) = cache_of(host)?;
    let installed = version(root, source)?;
    let folders = read_folder(root, cache)
        .into_iter()
        .map(|name| format!("{cache}/{name}"))
        .filter_map(|folder| Some((version(root, &folder)?, folder)))
        .collect::<Vec<_>>();
    if let Some((_, folder)) = folders.iter().find(|(found, _)| *found == installed) {
        return Some(Copy {
            source,
            folder: folder.clone(),
            current: true,
        });
    }
    // Claude Code marks a copy it no longer loads.
    let mut loaded = folders.into_iter().filter(|(_, folder)| {
        !read_folder(root, folder)
            .iter()
            .any(|name| name == ".orphaned_at")
    });
    let (_, folder) = loaded.next()?;
    loaded.next().is_none().then_some(Copy {
        source,
        folder,
        current: false,
    })
}

/// Whether the list already accounts for these bytes, so an old cache copy never replaces a
/// newer version. A listed version that is not in the install record yet comes from a run that
/// stopped half way, and is taken up again.
pub(super) fn listed(edit: &Edit, digest: &str) -> bool {
    edit.original_digest == digest
        || edit.earlier.iter().any(|known| known == digest)
        || edit.others.iter().any(|known| known == digest)
        || (!edit.in_place && edit.edited_digest == digest)
}

/// Files whose copy differs from the install record because the user changed the copy.
fn changed(
    root: &Dir,
    manifest: &UserOwnershipManifest,
    ledger: &Ledger,
) -> Result<Vec<SecondVersion>, InstallError> {
    let host = manifest.host;
    let cache = cache_copy(root, host);
    let mut entries = manifest.entries.clone();
    if let Some(copy) = cache.as_ref().filter(|copy| !copy.current) {
        // The interrupted install may have taken a file away, so the record lacks it.
        let shipped = record_recovery::Evidence::of_installs(root, host);
        let recorded = entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<BTreeSet<_>>();
        entries.extend(
            shipped
                .paths()
                .into_iter()
                .filter(|path| path.starts_with(copy.source) && !recorded.contains(path))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|path| shipped.entry(&path, record_recovery::UNKNOWN.to_owned())),
        );
    }
    let mut found = Vec::new();
    for entry in &entries {
        if !is_managed_ownership(&entry.ownership) || !hive_exclusive_entry(host, entry) {
            continue;
        }
        let bytes = if host == UserHost::Antigravity {
            let Some(stage) = stage_path(root, entry) else {
                continue;
            };
            read_optional_regular(root, &stage, MAX_USER_FILE_BYTES)?
        } else {
            let Some(copy) = cache.as_ref().and_then(|copy| {
                let relative = entry.path.strip_prefix(copy.source)?;
                Some(PathBuf::from(format!("{}{relative}", copy.folder)))
            }) else {
                continue;
            };
            // The host owns this folder: a link or a folder in a file's place is not Hive's.
            read_optional_regular(root, &copy, MAX_USER_FILE_BYTES)
                .ok()
                .flatten()
        };
        let Some(bytes) = bytes else {
            continue;
        };
        let digest = sha256_digest(&bytes);
        // Every settle makes Antigravity's folder equal to the source, so it is never just old.
        if digest == entry.digest
            || host != UserHost::Antigravity
                && ledger.files.iter().any(|edit| {
                    edit.host == host && edit.path == entry.path && listed(edit, &digest)
                })
        {
            continue;
        }
        found.push((entry.clone(), bytes));
    }
    if host != UserHost::Antigravity && !found.is_empty() {
        let shipped = record_recovery::Evidence::of_installs(root, host);
        found.retain(|(entry, bytes)| !shipped.proves(&entry.path, &sha256_digest(bytes)));
        if cache.is_some_and(|copy| !copy.current) {
            // The record names newer content than the user changed, so the change must be merged.
            for (entry, _) in &mut found {
                record_recovery::UNKNOWN.clone_into(&mut entry.digest);
            }
        }
    }
    Ok(found)
}

/// Adds the changes made in the host's copy to those `found` in the source folder. Returns the
/// ones that cannot take the source file's place because that file was changed differently.
pub(super) fn add_changes(
    root: &Dir,
    manifest: &UserOwnershipManifest,
    ledger: &Ledger,
    found: &mut Vec<(UserOwnershipEntry, Drift)>,
) -> Result<Vec<SecondVersion>, InstallError> {
    if manifest.plan_digest != plan_digest(manifest) {
        return Ok(Vec::new());
    }
    let mut second = Vec::new();
    for (entry, bytes) in changed(root, manifest, ledger)? {
        match found.iter_mut().find(|(seen, _)| seen.path == entry.path) {
            Some((_, Drift::Edited(source))) if *source == bytes => {}
            // The file Hive installs from wins; the other version is listed beside it.
            Some((_, Drift::Edited(_))) => second.push((entry, bytes)),
            Some((_, drift)) => *drift = Drift::Edited(bytes),
            None => found.push((entry, Drift::Edited(bytes))),
        }
    }
    Ok(second)
}

/// Whether the host can load every changed file of its copy from the source folder too. When it
/// cannot, only an install can settle the change, because it brings Hive's own file along.
fn loadable(root: &Dir, changes: &[SecondVersion]) -> bool {
    changes.iter().all(|(entry, bytes)| {
        read_optional_regular(root, Path::new(&entry.path), MAX_USER_FILE_BYTES)
            .ok()
            .flatten()
            .is_some_and(|source| fits(&entry.path, bytes, &source))
    })
}

/// Reads only, but the caller holds the setup lock: on Windows even an open folder can stop the
/// installer that wants to remove it (OV170-336).
fn unsettled(root: &Dir, host: UserHost) -> Result<Option<Vec<SecondVersion>>, InstallError> {
    if cache_of(host).is_none()
        || has_open_transaction_at(root, host)?
        || pending_host::copy_is_away(root, selected_host(host))
        // The next install or update ends a replacement that was cut off (OV170-328) first.
        || claim_recovery::waiting(root, host)
    {
        return Ok(None);
    }
    // A damaged record is reported and rebuilt elsewhere.
    let Ok(Some(manifest)) = read_installed_manifest(root, &manifest_relative(host), host) else {
        return Ok(None);
    };
    if manifest.plan_digest != plan_digest(&manifest) {
        return Ok(None);
    }
    changed(root, &manifest, &load(root)).map(|found| (!found.is_empty()).then_some(found))
}

/// Before Hive registers `host` again: settle a change that exists only in the host's cache. The
/// caller holds the setup lock.
pub(in crate::user_install) fn keep(root: &Dir, host: UserHost) -> Result<(), InstallError> {
    if unsettled(root, host)?.is_some() {
        super::settle_host(root, host, false)?;
    }
    Ok(())
}

/// At a session start: the same, so a change also survives when the user reinstalls the plugin
/// with the host's own command. Nothing waits to be merged yet, and a problem is left to the
/// next update, which reports it. It never waits: while another command holds the lock, the
/// change is left to that command or to the next session start.
pub(crate) fn keep_at_session_start(user_root: &Path) {
    let Ok(root) = open_user_root_for_setup(user_root) else {
        return;
    };
    if !super::HOSTS
        .into_iter()
        .filter_map(cache_of)
        .any(|(source, cache)| root.is_dir(source) && root.is_dir(cache))
    {
        return;
    }
    let Ok(_lease) = setup_lock::try_lock(&root) else {
        return;
    };
    // The next install or update rebuilds a damaged list first (OV170-337).
    if super::list_repair::damaged(&root) {
        return;
    }
    for host in super::HOSTS {
        let Ok(Some(changes)) = unsettled(&root, host) else {
            continue;
        };
        if !loadable(&root, &changes) {
            continue;
        }
        let _ = keep(&root, host);
    }
}
