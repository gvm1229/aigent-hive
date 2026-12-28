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
//! version, or in the only copy the host has, and only when its bytes are not Hive's own.
//!
//! The bytes alone cannot tell an old copy from one where the user went back to an earlier
//! version. So [`SEEN`] keeps the digest each changed file had in the host's copy when Hive last
//! settled it (OV170-338). The same digest later means that nobody touched the copy: it is old.
//! Another digest means that the host copied the plugin folder again, and then the file equals
//! the install record, or that the user changed the copy. What the copy holds then is the user's
//! latest wish, also when it is Hive's own content or an earlier version.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    claim_recovery, fits, hive_exclusive_entry, is_managed_ownership, json_line, load,
    manifest_relative, pending_host, plan_digest, read_folder, read_installed_manifest,
    read_optional_regular, read_unless_held, record_recovery, save, selected_host, sha256_digest,
    stage_path, Drift, Edit, InstallError, Ledger, UserHost, UserOwnershipEntry,
    UserOwnershipManifest, MAX_USER_FILE_BYTES,
};
use crate::user_install::{has_open_transaction_at, open_user_root_for_setup, setup_lock};

/// Changed in the source folder and, differently, in the host's copy.
pub(super) type SecondVersion = (UserOwnershipEntry, Vec<u8>);

/// What the hosts' copies held when Hive last settled them. It is kept apart from the list of
/// changes, so a Hive that does not know it still reads that list.
pub(in crate::user_install) const SEEN: &str = ".hive/backups/user-edits/host-copies.json";

/// Digest per path of one host's plugin folder.
type Digests = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct Seen {
    schema_version: u32,
    hosts: BTreeMap<String, Digests>,
}

/// A lost or damaged file is derived again: until then [`listed`] decides alone.
fn load_seen(root: &Dir) -> Seen {
    read_optional_regular(root, Path::new(SEEN), MAX_USER_FILE_BYTES)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Seen>(&bytes).ok())
        .filter(|seen| seen.schema_version == 1)
        .unwrap_or_default()
}

fn store_seen(root: &Dir, host: UserHost, digests: Digests) -> Result<(), InstallError> {
    let before = load_seen(root);
    let mut seen = before.clone();
    if digests.is_empty() {
        seen.hosts.remove(host.as_str());
    } else {
        seen.hosts.insert(host.as_str().to_owned(), digests);
    }
    if seen == before {
        return Ok(());
    }
    seen.schema_version = 1;
    save(root, Path::new(SEEN), &json_line(&seen)?)
}

/// What a look at the host's copy found.
#[derive(Default)]
pub(super) struct Copies {
    /// Changes that cannot take the source file's place because that was changed differently.
    pub(super) second: Vec<SecondVersion>,
    /// Every managed file the copy holds. `None`: the host has no copy to compare.
    pub(super) digests: Option<Digests>,
}

/// The plugin folder Hive installs for a host that keeps its copy in a cache, and that cache.
/// The cache holds one folder per version, named by the host.
pub(super) const fn cache_of(host: UserHost) -> Option<(&'static str, &'static str)> {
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
fn version(root: &Dir, plugin: &str) -> Result<Option<String>, InstallError> {
    let manifest = format!("{plugin}/.claude-plugin/plugin.json");
    let bytes = read_unless_held(root, Path::new(&manifest))?;
    Ok(bytes
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value["version"].as_str().map(str::to_owned)))
}

/// The host's cache copy of the plugin folder Hive installed.
struct Copy {
    source: &'static str,
    folder: String,
    /// The copy holds the installed version. Otherwise an install stopped after it replaced the
    /// plugin folder (OV170-328) and the host still loads its only, older copy.
    current: bool,
}

fn cache_copy(root: &Dir, host: UserHost) -> Result<Option<Copy>, InstallError> {
    let Some((source, cache)) = cache_of(host) else {
        return Ok(None);
    };
    let Some(installed) = version(root, source)? else {
        return Ok(None);
    };
    let mut folders = Vec::new();
    for name in read_folder(root, cache) {
        let folder = format!("{cache}/{name}");
        if let Some(found) = version(root, &folder)? {
            folders.push((found, folder));
        }
    }
    if let Some((_, folder)) = folders.iter().find(|(found, _)| *found == installed) {
        return Ok(Some(Copy {
            source,
            folder: folder.clone(),
            current: true,
        }));
    }
    // Claude Code marks a copy it no longer loads.
    let mut loaded = folders.into_iter().filter(|(_, folder)| {
        !read_folder(root, folder)
            .iter()
            .any(|name| name == ".orphaned_at")
    });
    let only = loaded.next().filter(|_| loaded.next().is_none());
    Ok(only.map(|(_, folder)| Copy {
        source,
        folder,
        current: false,
    }))
}

/// Where the copy the app loads holds each of Hive's own files. Empty when the host has no copy
/// of the installed version. Reads only.
pub(super) fn files_in_app_copy(root: &Dir, manifest: &UserOwnershipManifest) -> Vec<String> {
    let host = manifest.host;
    let cache = cache_copy(root, host)
        .ok()
        .flatten()
        .filter(|copy| copy.current);
    manifest
        .entries
        .iter()
        .filter(|entry| is_managed_ownership(&entry.ownership) && hive_exclusive_entry(host, entry))
        .filter_map(|entry| {
            if host == UserHost::Antigravity {
                let stage = stage_path(root, entry).ok().flatten()?;
                return Some(stage.to_string_lossy().replace('\\', "/"));
            }
            let copy = cache.as_ref()?;
            let relative = entry.path.strip_prefix(copy.source)?;
            Some(format!("{}{relative}", copy.folder))
        })
        .collect()
}

/// The folder with the host's copy of the installed version.
pub(super) fn current_folder(root: &Dir, host: UserHost) -> Result<Option<String>, InstallError> {
    Ok(cache_copy(root, host)?
        .filter(|copy| copy.current)
        .map(|copy| copy.folder))
}

/// Whether the host's copy of a file is only old, so it never replaces a newer version. `seen` is
/// what the copy held when Hive last settled it.
fn is_old(edit: Option<&Edit>, seen: Option<&String>, digest: &str) -> bool {
    // The current version that is not in the install record yet comes from a run that stopped
    // half way, and is taken up again.
    if edit.is_some_and(|edit| edit.in_place && edit.edited_digest == digest) {
        return false;
    }
    seen.map_or_else(
        || edit.is_some_and(|edit| listed(edit, digest)),
        |seen| seen == digest,
    )
}

/// Whether the list already accounts for these bytes. This decides for a change that an earlier
/// Hive listed without noting what the host's copy held.
fn listed(edit: &Edit, digest: &str) -> bool {
    edit.original_digest == digest
        || edit.earlier.iter().any(|known| known == digest)
        || edit.others.iter().any(|known| known == digest)
        || (!edit.in_place && edit.edited_digest == digest)
}

/// Files whose copy differs from the install record because the user changed the copy, and what
/// a cache copy holds.
fn changed(
    root: &Dir,
    manifest: &UserOwnershipManifest,
    ledger: &Ledger,
) -> Result<(Vec<SecondVersion>, Option<Digests>), InstallError> {
    let host = manifest.host;
    let seen = load_seen(root)
        .hosts
        .remove(host.as_str())
        .unwrap_or_default();
    let mut digests = Digests::new();
    // Changes that Hive's own content may be: the user put it back.
    let mut taken_back = BTreeSet::new();
    let cache = cache_copy(root, host)?;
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
            let Some(stage) = stage_path(root, entry)? else {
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
            read_unless_held(root, &copy)?
        };
        let Some(bytes) = bytes else {
            continue;
        };
        let digest = sha256_digest(&bytes);
        let same = digest == entry.digest;
        // Every settle makes Antigravity's folder equal to the source, so it is never just old.
        if host != UserHost::Antigravity {
            digests.insert(entry.path.clone(), digest.clone());
            let edit = ledger
                .files
                .iter()
                .find(|edit| edit.host == host && edit.path == entry.path);
            let before = seen.get(&entry.path);
            if !same && is_old(edit, before, &digest) {
                continue;
            }
            if before.is_some() && edit.is_some_and(|edit| edit.in_place) {
                taken_back.insert(entry.path.clone());
            }
        }
        if same {
            continue;
        }
        found.push((entry.clone(), bytes));
    }
    if host != UserHost::Antigravity && !found.is_empty() {
        let shipped = record_recovery::Evidence::of_installs(root, host);
        found.retain(|(entry, bytes)| {
            taken_back.contains(&entry.path) || !shipped.proves(&entry.path, &sha256_digest(bytes))
        });
        if cache.as_ref().is_some_and(|copy| !copy.current) {
            // The record names newer content than the user changed, so the change must be merged.
            for (entry, _) in &mut found {
                record_recovery::UNKNOWN.clone_into(&mut entry.digest);
            }
        }
    }
    Ok((found, cache.map(|_| digests)))
}

/// Notes what the host's copy held when its changes were settled. Only a changed file needs it,
/// and one whose copy still differs from the install record.
pub(super) fn note_settled(
    root: &Dir,
    host: UserHost,
    digests: Option<&Digests>,
) -> Result<(), InstallError> {
    let Some(digests) = digests else {
        return Ok(());
    };
    let Ok(Some(manifest)) = read_installed_manifest(root, &manifest_relative(host), host) else {
        return Ok(());
    };
    let ledger = load(root);
    let shipped = LazyCell::new(|| record_recovery::Evidence::of_installs(root, host));
    let noted = manifest
        .entries
        .iter()
        .filter_map(|entry| Some((entry, digests.get(&entry.path)?)))
        .filter(|(entry, digest)| {
            is_listed(&ledger, host, &entry.path)
                || **digest != entry.digest && !shipped.proves(&entry.path, digest)
        })
        .map(|(entry, digest)| (entry.path.clone(), digest.clone()))
        .collect();
    store_seen(root, host, noted)
}

fn is_listed(ledger: &Ledger, host: UserHost, path: &str) -> bool {
    ledger
        .files
        .iter()
        .any(|edit| edit.host == host && edit.path == path)
}

/// The files whose copy caught up with the install record since Hive last noted it, with every
/// other note kept. `None`: nothing to note.
fn caught_up(root: &Dir, host: UserHost) -> Option<Digests> {
    let ledger = load(root);
    let before = load_seen(root)
        .hosts
        .remove(host.as_str())
        .unwrap_or_default();
    if before.is_empty() && !ledger.files.iter().any(|edit| edit.host == host) {
        return None;
    }
    let copy = cache_copy(root, host).ok()?.filter(|copy| copy.current)?;
    let manifest = read_installed_manifest(root, &manifest_relative(host), host).ok()??;
    let mut noted = before.clone();
    for entry in &manifest.entries {
        let is_listed = is_listed(&ledger, host, &entry.path);
        if !is_listed && !before.contains_key(&entry.path) {
            continue;
        }
        let Some(relative) = entry.path.strip_prefix(copy.source) else {
            continue;
        };
        let file = PathBuf::from(format!("{}{relative}", copy.folder));
        let equal = read_optional_regular(root, &file, MAX_USER_FILE_BYTES)
            .ok()
            .flatten()
            .is_some_and(|bytes| sha256_digest(&bytes) == entry.digest);
        // Any other content is a change to settle or the old copy already noted.
        if equal && is_listed {
            noted.insert(entry.path.clone(), entry.digest.clone());
        } else if equal {
            noted.remove(&entry.path);
        }
    }
    (noted != before).then_some(noted)
}

/// After an install registered `host` again: the host copied the plugin folder. The caller holds
/// the setup lock. A failure only means that the next settle notes it.
pub(in crate::user_install) fn note_new_copy(root: &Dir, host: UserHost) {
    super::saved::note_new_copy(root);
    if let Some(noted) = caught_up(root, host) {
        let _ = store_seen(root, host, noted);
    }
}

/// Adds the changes made in the host's copy to those `found` in the source folder.
pub(super) fn add_changes(
    root: &Dir,
    manifest: &UserOwnershipManifest,
    ledger: &Ledger,
    found: &mut Vec<(UserOwnershipEntry, Drift)>,
) -> Result<Copies, InstallError> {
    if manifest.plan_digest != plan_digest(manifest) {
        return Ok(Copies::default());
    }
    let mut second = Vec::new();
    let (changes, digests) = changed(root, manifest, ledger)?;
    for (entry, bytes) in changes {
        match found.iter_mut().find(|(seen, _)| seen.path == entry.path) {
            Some((_, Drift::Edited(source))) if *source == bytes => {}
            // The file Hive installs from wins; the other version is listed beside it.
            Some((_, Drift::Edited(_))) => second.push((entry, bytes)),
            Some((_, drift)) => *drift = Drift::Edited(bytes),
            None => found.push((entry, Drift::Edited(bytes))),
        }
    }
    Ok(Copies { second, digests })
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

/// Whether another step has to bring the files and the record in line first.
fn waits(root: &Dir, host: UserHost) -> bool {
    !has_open_transaction_at(root, host).is_ok_and(|open| !open)
        || pending_host::copy_is_away(root, selected_host(host))
        // The next install or update ends a replacement that was cut off (OV170-328) first.
        || claim_recovery::waiting(root, host)
}

/// Reads only, but the caller holds the setup lock: on Windows even an open folder can stop the
/// installer that wants to remove it (OV170-336).
fn unsettled(root: &Dir, host: UserHost) -> Result<Option<Vec<SecondVersion>>, InstallError> {
    if cache_of(host).is_none() || waits(root, host) {
        return Ok(None);
    }
    // A damaged record is reported and rebuilt elsewhere.
    let Ok(Some(manifest)) = read_installed_manifest(root, &manifest_relative(host), host) else {
        return Ok(None);
    };
    if manifest.plan_digest != plan_digest(&manifest) {
        return Ok(None);
    }
    changed(root, &manifest, &load(root)).map(|(found, _)| (!found.is_empty()).then_some(found))
}

/// Before Hive registers `host` again: settle a change that exists only in the host's cache, and
/// save the files the user added there. The caller holds the setup lock.
pub(in crate::user_install) fn keep(root: &Dir, host: UserHost) -> Result<(), InstallError> {
    if unsettled(root, host)?.is_some() {
        super::settle_host(root, host, false)?;
    }
    super::saved::save_added(root, host)
}

/// The installed files whose copy in the host's cache holds a change of the user that only
/// [`keep`] would save (OV170-388). Reads only. A copy that cannot be read counts as unchanged:
/// it belongs to the host, and Hive does not touch it.
pub(in crate::user_install) fn changed_paths(root: &Dir, host: UserHost) -> Vec<String> {
    unsettled(root, host)
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|(entry, _)| entry.path)
        .collect()
}

/// The same for every host: Antigravity's own folder counts too. Reads only.
pub(super) fn paths_changed_in_copy(root: &Dir, host: UserHost) -> Vec<String> {
    if host != UserHost::Antigravity {
        return changed_paths(root, host);
    }
    if waits(root, host) {
        return Vec::new();
    }
    read_installed_manifest(root, &manifest_relative(host), host)
        .ok()
        .flatten()
        .filter(|manifest| manifest.plan_digest == plan_digest(manifest))
        .and_then(|manifest| changed(root, &manifest, &load(root)).ok())
        .map_or_else(Vec::new, |(found, _)| {
            found.into_iter().map(|(entry, _)| entry.path).collect()
        })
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
            // Nothing to save, but the host may have copied the plugin folder again since.
            if !waits(&root, host) && caught_up(&root, host).is_some() {
                note_new_copy(&root, host);
            }
            continue;
        };
        if !loadable(&root, &changes) {
            continue;
        }
        let _ = super::settle_host(&root, host, false);
    }
}
