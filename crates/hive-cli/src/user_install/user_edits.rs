//! Hive's own installed files that the user changed (OV170-309).
//!
//! A host's plugin files under `.hive/` belong to Hive, and the update replaces them only when
//! they still hold the bytes Hive installed. A changed file used to stop the update after the
//! new program was already installed, so the program, the settings and the hosts disagreed.
//!
//! A changed file now keeps the user's bytes in its place. [`settle`] runs before the newly
//! installed program changes anything: it copies the user's bytes, and the Hive bytes they were
//! based on, to `.hive/backups/user-edits/`, lists the file in `record.json` there and writes
//! the bytes on disk into the install record. From then on [`overlay`] puts those bytes into
//! every file set Hive builds, so the install plan, its checks and the host registration all see
//! the user's version, and everything else is updated around it.
//!
//! `original_digest` names the Hive content the user's version already contains. When Hive ships
//! other content for that file, the file waits to be merged ([`report`]).
//!
//! Two kinds of file cannot stay: a host control file whose version or structure the host checks
//! ([`fits`]), and a file outside the current plugin folder. Hive's version is installed there
//! and the user's bytes stay in the backup folder, listed the same way.
//!
//! A change in the copy a host made for itself counts like a change in the plugin folder
//! ([`host_copies`], OV170-315).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) mod host_copies;
pub(crate) mod list_repair;
pub(super) mod new_files;
pub(crate) mod repair;
pub(super) mod saved;

use crate::user_setup::{InterfaceLanguage, SelectedHost};
use crate::ActionResult;

use super::claim_recovery;
use super::knowledge_files;
use super::plugin_shape;
use super::record_recovery::{self, Evidence, Recovered};
use super::{
    file_locked_or_busy, file_permissions, hive_exclusive_entry, installed_unix_mode,
    inventory_digest, is_managed_ownership, json_line, pending_host,
    permissions_match_managed_mode, read_installed_manifest, read_optional_regular,
    remove_regular_if_exists, selected_host, settle_open_transaction,
    source_release_digest_from_entries, write_atomic_with_permissions, FilePermissions,
    InstallError, PlannedFile, UserHost, UserOwnershipEntry, UserOwnershipManifest,
    ANTIGRAVITY_SOURCE_RELATIVE, ANTIGRAVITY_STAGE_RELATIVE, MAX_USER_FILE_BYTES,
};

pub(super) const FOLDER: &str = ".hive/backups/user-edits";
pub(super) const RECORD: &str = ".hive/backups/user-edits/record.json";
/// The help code whose page section explains changed files.
pub(crate) const HELP_CODE: &str = "hive.update-user-edits-kept";
pub(super) const HOSTS: [UserHost; 3] = [UserHost::Codex, UserHost::Claude, UserHost::Antigravity];
/// Where Antigravity releases up to 0.16.1 kept a second copy of every Skill (OV170-083).
const OLD_ANTIGRAVITY_SKILLS: &str = ".gemini/config/skills/";
/// The machine result has an 8 KiB budget, so it names this many files and counts the rest.
const LISTED: usize = 5;
/// [`Edit::original_digest`] of a file kept after Hive stopped shipping it.
const DROPPED: &str = "not-shipped";
/// [`Edit::original_digest`] of a file the user made where Hive ships one now ([`new_files`]).
/// It is based on no Hive content, so Hive's file is installed and this one waits beside it.
const OWN: &str = "not-from-hive";

/// Every changed file, sorted by host and path.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema_version: u32,
    files: Vec<Edit>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    host: UserHost,
    path: String,
    /// The Hive content that the user's version already contains.
    original_digest: String,
    /// The user's version.
    edited_digest: String,
    /// Hive ships other content now and nobody merged it yet.
    waiting: bool,
    /// The installed file holds the user's version.
    in_place: bool,
    /// Versions the user made in the host's own copy while the installed file was changed
    /// differently. They wait to be merged too (OV170-315).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    others: Vec<String>,
    /// Versions that a newer change or a merge replaced. A host's copy may still hold one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    earlier: Vec<String>,
}

impl Edit {
    /// Puts another version in the place of the user's current one.
    fn replace_version(&mut self, digest: String) {
        if self.edited_digest == digest {
            return;
        }
        self.earlier.retain(|known| *known != digest);
        self.others.retain(|known| *known != digest);
        self.earlier
            .push(std::mem::replace(&mut self.edited_digest, digest));
    }
}

/// How one changed file fits the file set Hive just built.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Observed {
    path: String,
    /// This Hive's content. `None`: it no longer ships the file.
    incoming: Option<Vec<u8>>,
    in_place: bool,
    /// The user turned this Skill off, so there is nothing to merge.
    deselected: bool,
}

/// How one managed file differs from the install record.
enum Drift {
    Edited(Vec<u8>),
    Missing,
    /// Same bytes, other permission bits.
    Mode(Vec<u8>),
}

/// The list as it reads. Every command that writes rebuilds a damaged one first
/// ([`list_repair::heal`]); the entries that still read count until then.
fn load(root: &Dir) -> Ledger {
    list_repair::read(root).0
}

/// Writes the list. A damaged one is saved first; returns where.
fn store(root: &Dir, ledger: &mut Ledger) -> Result<Option<String>, InstallError> {
    let damaged = list_repair::keep_damaged(root)?;
    ledger.schema_version = 1;
    ledger.files.sort_by(|left, right| {
        (left.host.as_str(), &left.path).cmp(&(right.host.as_str(), &right.path))
    });
    if ledger.files.is_empty()
        && read_optional_regular(root, Path::new(RECORD), MAX_USER_FILE_BYTES)?.is_none()
    {
        return Ok(damaged);
    }
    save(root, Path::new(RECORD), &json_line(ledger)?)?;
    Ok(damaged)
}

/// The path a change is listed under. An old second copy of an Antigravity Skill moves to the
/// plugin folder that replaced it.
fn listed_path(host: UserHost, path: &str) -> String {
    path.strip_prefix(OLD_ANTIGRAVITY_SKILLS)
        .filter(|_| host == UserHost::Antigravity)
        .map_or_else(
            || path.to_owned(),
            |rest| format!("{ANTIGRAVITY_SOURCE_RELATIVE}/skills/{rest}"),
        )
}

/// Where the copy of `path` with these bytes is kept. The name holds the digest, so a copy is
/// never overwritten by another version.
pub(super) fn copy_path(path: &str, digest: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let digest = digest.strip_prefix("sha256:").unwrap_or(digest);
    format!("{FOLDER}/{}-{name}", digest.get(..16).unwrap_or(digest))
}

fn read_with_digest(root: &Dir, relative: &str, digest: &str) -> Option<Vec<u8>> {
    read_optional_regular(root, Path::new(relative), MAX_USER_FILE_BYTES)
        .ok()
        .flatten()
        .filter(|bytes| sha256_digest(bytes) == digest)
}

/// The user's version of a changed file: its copy, or the installed file itself.
fn user_bytes(root: &Dir, edit: &Edit) -> Option<Vec<u8>> {
    read_with_digest(
        root,
        &copy_path(&edit.path, &edit.edited_digest),
        &edit.edited_digest,
    )
    .or_else(|| read_with_digest(root, &edit.path, &edit.edited_digest))
}

/// A JSON file without the texts that only people read.
fn without_descriptions(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|key, _| !key.to_ascii_lowercase().contains("description"));
            fields.values_mut().for_each(without_descriptions);
        }
        Value::Array(items) => items.iter_mut().for_each(without_descriptions),
        _ => {}
    }
}

/// Whether the host can load the user's version in place of Hive's. A plugin or marketplace
/// manifest may differ only in its descriptions: it carries the version and the folders that the
/// host registers. Any other JSON file must stay readable, and a text file must stay text: an
/// empty one, or one with zero bytes, is what a crash or a full disk leaves (OV170-344).
fn fits(path: &str, yours: &[u8], hive: &[u8]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    if !Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    {
        let hive_is_text =
            !hive.is_empty() && !hive.contains(&0) && std::str::from_utf8(hive).is_ok();
        return !hive_is_text || !(yours.is_empty() || yours.contains(&0));
    }
    let Ok(mut yours) = serde_json::from_slice::<Value>(yours) else {
        return false;
    };
    if !matches!(name, "plugin.json" | "marketplace.json") {
        return true;
    }
    let Ok(mut hive) = serde_json::from_slice::<Value>(hive) else {
        return false;
    };
    without_descriptions(&mut yours);
    without_descriptions(&mut hive);
    yours == hive
}

/// The Skill folder name of a file in `host`'s current plugin folder.
fn plugin_skill(host: UserHost, path: &str) -> Option<&str> {
    let plugin = match host {
        UserHost::Codex => ".hive/marketplaces/codex/plugins/aigent-hive",
        UserHost::Claude => ".hive/marketplaces/claude/plugins/aigent-hive",
        UserHost::Antigravity => ANTIGRAVITY_SOURCE_RELATIVE,
    };
    path.strip_prefix(plugin)?
        .strip_prefix("/skills/")?
        .split_once('/')
        .filter(|(name, rest)| !name.is_empty() && !rest.is_empty())
        .map(|(name, _)| name)
}

/// Puts the user's version of every changed file into the file set Hive installs for `host`.
pub(super) fn overlay(
    root: &Dir,
    host: UserHost,
    selected_skills: &[String],
    files: &mut BTreeMap<PathBuf, PlannedFile>,
) -> Vec<Observed> {
    let mut observed = Vec::new();
    let (mut ledger, damage) = list_repair::read(root);
    if let Some(damage) = damage {
        let evidence = Evidence::of_files(root, host, files);
        let found = list_repair::find(
            root,
            host,
            &evidence,
            &ledger,
            damage,
            &list_repair::copies(root),
        );
        ledger
            .files
            .extend(found.iter().map(|found| list_repair::edit(host, found)));
    }
    for edit in ledger.files {
        let entry = UserOwnershipEntry {
            path: edit.path.clone(),
            digest: edit.edited_digest.clone(),
            executable: false,
            unix_mode: installed_unix_mode(false),
            ownership: "immutable-plugin-package".to_owned(),
        };
        if edit.host != host || !hive_exclusive_entry(host, &entry) {
            continue;
        }
        let Some(yours) = user_bytes(root, &edit) else {
            continue;
        };
        let skill = plugin_skill(host, &edit.path);
        let deselected = skill.is_some_and(|name| {
            !selected_skills.iter().any(|selected| selected == name)
                && hive_projection::canonical_builtin_skill_name(name)
                    .is_ok_and(|current| current.as_deref() == Some(name))
        });
        let (incoming, in_place) = match files.get_mut(Path::new(&edit.path)) {
            Some(planned) if !is_managed_ownership(planned.ownership) => continue,
            Some(planned) => {
                let in_place =
                    edit.original_digest != OWN && fits(&edit.path, &yours, &planned.bytes);
                let incoming = if in_place {
                    std::mem::replace(&mut planned.bytes, yours)
                } else {
                    planned.bytes.clone()
                };
                (Some(incoming), in_place)
            }
            // This Hive dropped the file. The user's version stays until it is merged.
            None if skill.is_some() && !deselected => {
                files.insert(
                    PathBuf::from(&edit.path),
                    PlannedFile {
                        bytes: yours,
                        executable: false,
                        ownership: "immutable-plugin-package",
                    },
                );
                (None, true)
            }
            None => (None, false),
        };
        observed.push(Observed {
            path: edit.path,
            incoming,
            in_place,
            deselected,
        });
    }
    observed
}

/// After `host` was installed: which changed files still wait to be merged.
pub(super) fn record_installed(
    root: &Dir,
    host: UserHost,
    observed: &[Observed],
) -> Result<(), InstallError> {
    let before = load(root);
    let mut ledger = before.clone();
    ledger.files.retain_mut(|edit| {
        if edit.host != host {
            return true;
        }
        let Some(seen) = observed.iter().find(|seen| seen.path == edit.path) else {
            return false;
        };
        let shipped = seen
            .incoming
            .as_deref()
            .map_or_else(|| DROPPED.to_owned(), sha256_digest);
        edit.in_place = seen.in_place;
        edit.waiting = !seen.deselected
            && (!seen.in_place || shipped != edit.original_digest || !edit.others.is_empty());
        // Hive ships exactly the user's version now: nothing differs any more.
        shipped != edit.edited_digest || (edit.waiting && !edit.others.is_empty())
    });
    if ledger == before {
        return Ok(());
    }
    store(root, &mut ledger).map(|_| ())
}

pub(super) fn manifest_relative(host: UserHost) -> PathBuf {
    PathBuf::from(format!(".hive/install/{}.json", host.as_str()))
}

pub(super) fn plan_digest(manifest: &UserOwnershipManifest) -> String {
    inventory_digest(
        manifest.host,
        &manifest.product_version,
        &manifest.host_version_range,
        Path::new(&manifest.guidance_path),
        &manifest.source_release_digest,
        &manifest.entries,
    )
}

/// Files of a self-consistent install record that no longer hold their recorded bytes. Only
/// files in places where nothing but Hive writes count; any other difference keeps the
/// installer's own refusal.
fn drifted(
    root: &Dir,
    manifest: &UserOwnershipManifest,
) -> Result<Vec<(UserOwnershipEntry, Drift)>, InstallError> {
    if manifest.plan_digest != plan_digest(manifest) {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in &manifest.entries {
        if !is_managed_ownership(&entry.ownership) || !hive_exclusive_entry(manifest.host, entry) {
            continue;
        }
        let path = Path::new(&entry.path);
        let drift = match read_optional_regular(root, path, MAX_USER_FILE_BYTES)? {
            None => Drift::Missing,
            Some(bytes) if sha256_digest(&bytes) != entry.digest => Drift::Edited(bytes),
            Some(bytes) => {
                if permissions_match_managed_mode(file_permissions(root, path)?, entry.executable) {
                    continue;
                }
                Drift::Mode(bytes)
            }
        };
        found.push((entry.clone(), drift));
    }
    Ok(found)
}

/// Whether a file of the install record is gone or holds other bytes. Reads only.
pub(super) fn differs(root: &Dir, host: UserHost) -> Result<bool, InstallError> {
    let Some(manifest) = read_installed_manifest(root, &manifest_relative(host), host)? else {
        return Ok(false);
    };
    Ok(drifted(root, &manifest)?
        .iter()
        .any(|(_, drift)| !matches!(drift, Drift::Mode(_))))
}

/// The files of the install record that an apply settles first. Reads only.
pub(super) fn drifted_paths(root: &Dir, host: UserHost) -> Vec<String> {
    read_installed_manifest(root, &manifest_relative(host), host)
        .ok()
        .flatten()
        .and_then(|manifest| drifted(root, &manifest).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(entry, _)| entry.path)
        .collect()
}

/// The changed files among them, whose content an apply saves. Reads only.
fn edited_paths(root: &Dir, host: UserHost) -> Vec<String> {
    read_installed_manifest(root, &manifest_relative(host), host)
        .ok()
        .flatten()
        .and_then(|manifest| drifted(root, &manifest).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, drift)| matches!(drift, Drift::Edited(_)))
        .map(|(entry, _)| entry.path)
        .collect()
}

/// Whether the update can settle this host's changed files itself.
pub(super) fn has_drift(root: &Dir, manifest: &UserOwnershipManifest) -> bool {
    drifted(root, manifest).is_ok_and(|found| !found.is_empty())
}

pub(super) fn read_folder(root: &Dir, relative: &str) -> Vec<String> {
    let Ok(mut current) = root.try_clone() else {
        return Vec::new();
    };
    for part in relative.split('/') {
        let Ok(next) = current.open_dir_nofollow(part) else {
            return Vec::new();
        };
        current = next;
    }
    let mut names = current
        .entries()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// The bytes Hive installed at `entry.path`, from a copy with exactly the recorded digest: the
/// other hosts' copies, the copies the hosts made for themselves, then Hive's own backups.
fn find_original(root: &Dir, entry: &UserOwnershipEntry) -> Option<Vec<u8>> {
    let mut candidates = Vec::new();
    let in_plugin = entry
        .path
        .strip_prefix(".hive/marketplaces/")
        .and_then(|rest| rest.split_once("/plugins/aigent-hive/"))
        .map(|(_, relative)| relative);
    if let Some(relative) = in_plugin {
        for host in HOSTS {
            candidates.push(format!(
                ".hive/marketplaces/{}/plugins/aigent-hive/{relative}",
                host.as_str()
            ));
        }
        candidates.push(format!("{}/{relative}", super::ANTIGRAVITY_STAGE_RELATIVE));
        for cache in [
            ".claude/plugins/cache/aigent-hive/aigent-hive",
            ".codex/plugins/cache/aigent-hive/aigent-hive",
        ] {
            for version in read_folder(root, cache) {
                candidates.push(format!("{cache}/{version}/{relative}"));
            }
        }
    }
    for host in HOSTS {
        let folder = format!(".hive/backups/user-install/{}", host.as_str());
        for backup in read_folder(root, &folder) {
            candidates.push(format!("{folder}/{backup}/files/{}", entry.path));
        }
    }
    candidates.into_iter().find_map(|candidate| {
        read_optional_regular(root, Path::new(&candidate), MAX_USER_FILE_BYTES)
            .ok()
            .flatten()
            .filter(|bytes| sha256_digest(bytes) == entry.digest)
    })
}

/// Puts one recorded file back after something else sat in its place: the user's version, or the
/// Hive bytes it had. Without a copy it stays missing and is installed again.
pub(super) fn put_back(root: &Dir, entry: &UserOwnershipEntry) -> Result<(), InstallError> {
    let bytes = read_with_digest(root, &copy_path(&entry.path, &entry.digest), &entry.digest)
        .or_else(|| find_original(root, entry));
    bytes.map_or(Ok(()), |bytes| {
        write_managed(root, Path::new(&entry.path), entry, &bytes)
    })
}

/// Writes a file that must not exist yet, or already holds these bytes from an interrupted run.
fn save(root: &Dir, relative: &Path, bytes: &[u8]) -> Result<(), InstallError> {
    let current = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?;
    if current.as_deref() == Some(bytes) {
        return Ok(());
    }
    let permissions = current
        .as_ref()
        .map(|_| file_permissions(root, relative))
        .transpose()?;
    write_atomic_with_permissions(
        root,
        relative,
        bytes,
        FilePermissions {
            executable: false,
            unix_mode: installed_unix_mode(false),
        },
        current.as_deref(),
        permissions,
    )?;
    if read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?.as_deref() == Some(bytes) {
        Ok(())
    } else {
        Err(InstallError::Verification(format!(
            "the saved copy of your change does not match: {}",
            relative.display()
        )))
    }
}

/// Keeps a copy named by its digest.
pub(super) fn keep_copy(root: &Dir, path: &str, bytes: &[u8]) -> Result<(), InstallError> {
    save(
        root,
        Path::new(&copy_path(path, &sha256_digest(bytes))),
        bytes,
    )
}

pub(super) fn write_managed(
    root: &Dir,
    relative: &Path,
    entry: &UserOwnershipEntry,
    bytes: &[u8],
) -> Result<(), InstallError> {
    let current = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?;
    let permissions = current
        .as_ref()
        .map(|_| file_permissions(root, relative))
        .transpose()?;
    if current.as_deref() == Some(bytes)
        && permissions.is_some_and(|found| permissions_match_managed_mode(found, entry.executable))
    {
        return Ok(());
    }
    write_atomic_with_permissions(
        root,
        relative,
        bytes,
        FilePermissions {
            executable: entry.executable,
            unix_mode: entry.unix_mode,
        },
        current.as_deref(),
        permissions,
    )
}

/// Antigravity loads its own copy of the plugin folder, and the installer requires both to be
/// equal. Returns that copy's path for a plugin file while the copy exists.
fn stage_path(root: &Dir, entry: &UserOwnershipEntry) -> Result<Option<PathBuf>, InstallError> {
    let Ok(relative) = Path::new(&entry.path).strip_prefix(ANTIGRAVITY_SOURCE_RELATIVE) else {
        return Ok(None);
    };
    let stage = Path::new(ANTIGRAVITY_STAGE_RELATIVE);
    Ok(read_unless_held(root, &stage.join("plugin.json"))?.map(|_| stage.join(relative)))
}

/// A file in a folder the host owns: anything that is no readable regular file counts as absent.
/// A file its app holds open is an error instead, or a change in it would go unnoticed.
fn read_unless_held(root: &Dir, relative: &Path) -> Result<Option<Vec<u8>>, InstallError> {
    match read_optional_regular(root, relative, MAX_USER_FILE_BYTES) {
        Err(error) if file_locked_or_busy(error.message()) => Err(error),
        read => Ok(read.ok().flatten()),
    }
}

/// Files that only Antigravity's copy lost: the unchanged source file is put back there.
fn lost_in_stage(
    root: &Dir,
    manifest: &UserOwnershipManifest,
    known: &[(UserOwnershipEntry, Drift)],
) -> Result<Vec<(UserOwnershipEntry, Drift)>, InstallError> {
    if manifest.host != UserHost::Antigravity || manifest.plan_digest != plan_digest(manifest) {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in &manifest.entries {
        if !is_managed_ownership(&entry.ownership)
            || !hive_exclusive_entry(manifest.host, entry)
            || known.iter().any(|(seen, _)| seen.path == entry.path)
        {
            continue;
        }
        let Some(stage) = stage_path(root, entry)? else {
            continue;
        };
        if read_optional_regular(root, &stage, MAX_USER_FILE_BYTES)?.is_none() {
            let source = read_optional_regular(root, Path::new(&entry.path), MAX_USER_FILE_BYTES)?;
            found.push((entry.clone(), Drift::Mode(source.unwrap_or_default())));
        }
    }
    Ok(found)
}

/// Lists one changed file and keeps its bytes. Returns nothing when the user put Hive's own
/// content back.
fn list_edit(
    root: &Dir,
    ledger: &mut Ledger,
    host: UserHost,
    entry: &UserOwnershipEntry,
    bytes: &[u8],
    waiting: bool,
) -> Result<(), InstallError> {
    let edited_digest = sha256_digest(bytes);
    let path = listed_path(host, &entry.path);
    keep_copy(root, &path, bytes)?;
    let known = ledger
        .files
        .iter()
        .position(|edit| edit.host == host && edit.path == path);
    if let Some(index) = known {
        if path != entry.path {
            return Ok(());
        }
        if ledger.files[index].original_digest == OWN {
            // The user's own file still waits, now beside what replaced Hive's file.
            if let Some(original) = find_original(root, entry) {
                keep_copy(root, &path, &original)?;
            }
            let edit = &mut ledger.files[index];
            let own = edit.edited_digest.clone();
            if own != edited_digest {
                edit.replace_version(edited_digest);
                edit.earlier.retain(|known| *known != own);
                edit.others.push(own);
            }
            edit.original_digest.clone_from(&entry.digest);
            edit.in_place = entry.digest != OWN;
            edit.waiting = true;
        } else if ledger.files[index].original_digest == edited_digest {
            ledger.files.remove(index);
        } else {
            ledger.files[index].replace_version(edited_digest);
        }
        return Ok(());
    }
    if let Some(original) = find_original(root, entry) {
        keep_copy(root, &path, &original)?;
    }
    ledger.files.push(Edit {
        host,
        path,
        original_digest: entry.digest.clone(),
        edited_digest,
        waiting,
        in_place: entry.digest != OWN,
        others: Vec::new(),
        earlier: Vec::new(),
    });
    Ok(())
}

/// Lists a second version of a file whose own change was listed just before.
fn list_other(
    root: &Dir,
    ledger: &mut Ledger,
    host: UserHost,
    entry: &UserOwnershipEntry,
    bytes: &[u8],
) -> Result<(), InstallError> {
    keep_copy(root, &entry.path, bytes)?;
    let digest = sha256_digest(bytes);
    if let Some(edit) = ledger
        .files
        .iter_mut()
        .find(|edit| edit.host == host && edit.path == entry.path)
        // Hive's own content put back in the copy adds nothing to the other change.
        .filter(|edit| {
            edit.edited_digest != digest
                && edit.original_digest != digest
                && !edit.others.contains(&digest)
        })
    {
        edit.earlier.retain(|known| *known != digest);
        edit.others.push(digest);
        edit.waiting = true;
    }
    Ok(())
}

/// `updating`: Hive is about to install its own files, so a new change may wait to be merged.
pub(super) fn settle_host(root: &Dir, host: UserHost, updating: bool) -> Result<(), InstallError> {
    let relative = manifest_relative(host);
    // A record that stayed unreadable is reported by the installer itself.
    let Ok(Some(manifest)) = read_installed_manifest(root, &relative, host) else {
        return Ok(());
    };
    let mut found = drifted(root, &manifest)?;
    let copies = host_copies::add_changes(root, &manifest, &load(root), &mut found)?;
    settle_found(root, manifest, found, copies.second, updating)?;
    // Last: a run that stops before this looks at the host's copy again.
    host_copies::note_settled(root, host, copies.digests.as_ref())
}

fn settle_found(
    root: &Dir,
    mut manifest: UserOwnershipManifest,
    mut found: Vec<(UserOwnershipEntry, Drift)>,
    second: Vec<host_copies::SecondVersion>,
    updating: bool,
) -> Result<(), InstallError> {
    let host = manifest.host;
    let relative = manifest_relative(host);
    let lost = lost_in_stage(root, &manifest, &found)?;
    found.extend(lost);
    if found.is_empty() {
        return Ok(());
    }
    // The plugin folder's own change is listed before a change in an old second copy.
    found.sort_by_key(|(entry, _)| entry.path.starts_with(OLD_ANTIGRAVITY_SKILLS));
    // Every change of this host is copied and listed before the first file is touched.
    let mut ledger = load(root);
    let mut settled = Vec::new();
    for (entry, drift) in found {
        let bytes = match drift {
            Drift::Edited(bytes) => {
                list_edit(root, &mut ledger, host, &entry, &bytes, updating)?;
                Some(bytes)
            }
            Drift::Mode(bytes) => Some(bytes),
            // A deleted file comes back with Hive's content, also when it was changed before.
            Drift::Missing => {
                let listed = ledger.files.len();
                ledger
                    .files
                    .retain(|edit| edit.host != host || edit.path != entry.path);
                (listed == ledger.files.len())
                    .then(|| find_original(root, &entry))
                    .flatten()
            }
        };
        settled.push((entry, bytes));
    }
    for (entry, bytes) in second {
        list_other(root, &mut ledger, host, &entry, &bytes)?;
    }
    store(root, &mut ledger)?;
    let mut digests = BTreeMap::new();
    for (entry, bytes) in settled {
        // Only an interrupted install leaves a changed file out of the record.
        if bytes.is_some()
            && !manifest
                .entries
                .iter()
                .any(|known| known.path == entry.path)
        {
            manifest.entries.push(entry.clone());
        }
        let stage = stage_path(root, &entry)?;
        if let Some(bytes) = &bytes {
            write_managed(root, Path::new(&entry.path), &entry, bytes)?;
            if let Some(stage) = stage {
                write_managed(root, &stage, &entry, bytes)?;
            }
        } else if let Some(stage) = stage {
            if let Some(current) = read_optional_regular(root, &stage, MAX_USER_FILE_BYTES)? {
                let permissions = file_permissions(root, &stage)?;
                remove_regular_if_exists(root, &stage, Some(&current), Some(permissions))?;
            }
        }
        digests.insert(entry.path, bytes.as_deref().map(sha256_digest));
    }
    manifest
        .entries
        .retain_mut(|entry| match digests.get(&entry.path) {
            Some(Some(digest)) => {
                entry.digest.clone_from(digest);
                true
            }
            Some(None) => false,
            None => true,
        });
    manifest
        .entries
        .sort_by(|left, right| left.path.cmp(&right.path));
    manifest.source_release_digest = source_release_digest_from_entries(&manifest.entries);
    manifest.plan_digest = plan_digest(&manifest);
    let before = read_optional_regular(root, &relative, MAX_USER_FILE_BYTES)?;
    let bytes = json_line(&manifest)?;
    if before.as_deref() == Some(bytes.as_slice()) {
        return Ok(());
    }
    let permissions = file_permissions(root, &relative)?;
    write_atomic_with_permissions(
        root,
        &relative,
        &bytes,
        permissions,
        before.as_deref(),
        Some(permissions),
    )
}

/// Lists every change the user made to Hive's installed files and makes the install records
/// name the bytes on disk. A host whose earlier transaction is still open is left to its
/// recovery, and a host whose plugin copy is set aside is left to its own restore. A replacement
/// that was cut off after its journal was gone is ended first (OV170-328), then a damaged
/// install record is rebuilt (OV170-314). A damaged list of changes comes first of all
/// (OV170-337). Returns what was rebuilt.
///
/// A host whose app holds its files open is left for a later run and named in the result, so it
/// never stops the other hosts (OV170-340). Its caller must not install that host now: a change
/// the user made in its copy may not be listed yet.
pub(crate) fn settle(user_root: &Path, root: &Dir) -> Result<Settled, String> {
    settle_hosts(user_root, root, &HOSTS).map_err(|error| error.message().to_owned())
}

#[derive(Debug, Default)]
pub(crate) struct Settled {
    pub(crate) recovered: Vec<Recovered>,
    /// Hosts whose app holds their files open.
    pub(crate) held: Vec<SelectedHost>,
}

pub(super) fn settle_hosts(
    user_root: &Path,
    root: &Dir,
    hosts: &[UserHost],
) -> Result<Settled, InstallError> {
    note_missing(user_root);
    let mut settled = Settled::default();
    knowledge_files::clear_installed(root)?;
    settled
        .recovered
        .extend(list_repair::heal(user_root, root)?.map(Recovered::EditList));
    // After `heal`, which first puts back what a killed write moved aside (OV170-325).
    crate::user_setup::projection_recovery::set_aside_unreadable(root)
        .map_err(InstallError::Conflict)?;
    let parked = pending_host::pending(user_root)
        .into_iter()
        .map(|(host, _)| host.as_str())
        .collect::<BTreeSet<_>>();
    let damaged = record_recovery::damaged(user_root);
    for host in hosts.iter().copied() {
        let selected = selected_host(host);
        let damaged = damaged.iter().any(|(name, _)| *name == host.as_str());
        let parked = parked.contains(host.as_str());
        let recovered = &mut settled.recovered;
        match settle_whole_host(user_root, root, host, (damaged, parked), recovered) {
            Err(error) if pending_host::held_by_app(user_root, selected, error.message()) => {
                settled.held.push(selected);
            }
            result => result?,
        }
    }
    Ok(settled)
}

fn settle_whole_host(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
    (damaged, parked): (bool, bool),
    recovered: &mut Vec<Recovered>,
) -> Result<(), InstallError> {
    // First of all: nothing below can read or write a file behind a folder or a link.
    plugin_shape::clear(user_root, root, host, recovered)?;
    if settle_open_transaction(root, host)? {
        return Ok(());
    }
    let selected = selected_host(host);
    if pending_host::copy_is_away(root, selected) {
        if parked {
            return Ok(());
        }
        // The run that set the copy aside was killed before it noted that.
        pending_host::restore(user_root, selected).map_err(InstallError::Conflict)?;
    }
    // Antigravity's folder without `plugin.json` is no plugin, and no deleted file can be put
    // back into it one by one (OV170-344).
    let no_plugin = host == UserHost::Antigravity
        && !record_recovery::exists(
            root,
            &Path::new(ANTIGRAVITY_SOURCE_RELATIVE).join("plugin.json"),
        );
    if claim_recovery::settle(user_root, root, host)? || no_plugin {
        recovered.extend(record_recovery::heal_interrupted(user_root, host)?);
    }
    // Files without a record are taken over only for a host the user selected.
    if damaged || read_installed_manifest(root, &manifest_relative(host), host).is_err() {
        recovered.extend(record_recovery::heal(user_root, host)?);
    }
    if host == UserHost::Antigravity {
        plugin_shape::clear_app_copy(root, recovered)?;
    }
    settle_host(root, host, true)?;
    saved::save_added(root, host)
}

/// The Hive content behind every user version that [`overlay`] put into a file set.
pub(super) fn replaced_content(
    observed: &[Observed],
) -> impl Iterator<Item = (&str, Option<&[u8]>)> {
    observed
        .iter()
        .filter(|seen| seen.in_place)
        .map(|seen| (seen.path.as_str(), seen.incoming.as_deref()))
}

/// Bytes that were ever kept as a changed file's content. An install backup that names them does
/// not prove that Hive shipped them.
pub(super) struct SavedVersions {
    copies: BTreeSet<String>,
    ledger: Ledger,
}

impl SavedVersions {
    pub(super) fn read(root: &Dir) -> Self {
        Self {
            copies: read_folder(root, FOLDER)
                .into_iter()
                .map(|name| format!("{FOLDER}/{name}"))
                .collect(),
            ledger: load(root),
        }
    }

    pub(super) fn contain(&self, path: &str, digest: &str) -> bool {
        let files = &self.ledger.files;
        if files
            .iter()
            .any(|edit| edit.path == path && edit.edited_digest == digest)
        {
            return true;
        }
        // The folder also holds the Hive content behind each change, and the hosts share most of
        // that content. One host's saved original is no version of the user (OV170-360).
        let original = files.iter().any(|edit| edit.original_digest == digest)
            && !files.iter().any(|edit| {
                edit.edited_digest == digest
                    || edit.others.iter().any(|known| known == digest)
                    || edit.earlier.iter().any(|known| known == digest)
            });
        !original && self.copies.contains(&copy_path(path, digest))
    }
}

/// Lists changed files found while an install record was rebuilt; each entry's digest names the
/// Hive content the change is based on.
pub(super) fn list_changes(
    root: &Dir,
    host: UserHost,
    changed: &[(UserOwnershipEntry, Vec<u8>)],
) -> Result<(), InstallError> {
    if changed.is_empty() {
        return Ok(());
    }
    let mut ledger = load(root);
    for (entry, bytes) in changed {
        list_edit(root, &mut ledger, host, entry, bytes, true)?;
    }
    store(root, &mut ledger).map(|_| ())
}

/// Machine-readable list of the changed files that wait to be merged, or nothing.
pub(crate) fn report(root: &Dir) -> Option<Value> {
    let waiting = load(root)
        .files
        .into_iter()
        .filter(|edit| edit.waiting)
        .collect::<Vec<_>>();
    if waiting.is_empty() {
        return None;
    }
    let files = waiting
        .iter()
        .take(LISTED)
        .map(|edit| {
            json!({
                "path": edit.path,
                "host": edit.host.as_str(),
                "saved_copy": (!edit.in_place).then(|| copy_path(&edit.path, &edit.edited_digest)),
            })
        })
        .collect::<Vec<_>>();
    Some(json!({
        "count": waiting.len(),
        "replaced": waiting.iter().filter(|edit| !edit.in_place).count(),
        "own_files": waiting.iter().filter(|edit| edit.original_digest == OWN).count(),
        "files": files,
    }))
}

/// Every result names the changed files that still wait to be merged, and links the help
/// section about them. It also names, once, every file that was saved since the last result
/// (OV170-422).
pub(crate) fn attach(user_root: &Path, language: InterfaceLanguage, result: &mut ActionResult) {
    attach_waiting(user_root, language, result);
    saved::name_new(user_root, language == InterfaceLanguage::Ko, result);
}

/// The second part alone, for a setup, which reports nothing about merging. A preview must not
/// call it: it notes that the files were named.
pub(crate) fn attach_saved(
    user_root: &Path,
    language: InterfaceLanguage,
    result: &mut ActionResult,
) {
    saved::name_new(user_root, language == InterfaceLanguage::Ko, result);
}

fn attach_waiting(user_root: &Path, language: InterfaceLanguage, result: &mut ActionResult) {
    let Some(edits) = report_at(user_root) else {
        return;
    };
    let korean = language == InterfaceLanguage::Ko;
    if !result.message.ends_with(['.', '!', '?']) {
        result.message.push('.');
    }
    result.message.push(' ');
    result.message.push_str(&sentence(&edits, korean));
    let data = result.data.get_or_insert_with(|| json!({}));
    data["user_edits"] = edits;
    // A failed update stopped for its own reason, keeps that link and is finished first.
    if result.exit_code != 0 {
        return;
    }
    let url = crate::update_help::help_url_here(
        None,
        Some(env!("CARGO_PKG_VERSION")),
        HELP_CODE,
        result.status,
    );
    // The program that shows this result may face a person or an agent, so it names both. Every
    // released updater prints this line, but an older one drops the message and the link in
    // `data`, so the names and the link are here too (OV170-357).
    let line = format!(
        "{}: {}. {} {} {url}",
        repair::person_line(korean),
        names(&data["user_edits"], korean),
        repair::agent_line(user_root, korean),
        if korean { "도움말:" } else { "Help:" },
    );
    data["help_url"] = json!(url);
    result.next_action = Some(match result.next_action.take() {
        Some(next) => format!("{next}; {line}"),
        None => line,
    });
}

/// What was gone before this command first changed a host.
struct Missing {
    user_root: PathBuf,
    files: Vec<String>,
    /// The hosts Hive is installed for, which the command to run again names.
    hosts: Vec<&'static str>,
}

thread_local! {
    static MISSING: RefCell<Option<Missing>> = const { RefCell::new(None) };
}

/// Only presence is looked at: a file Hive cannot read or write again is still named.
fn is_gone(root: &Dir, path: &str) -> bool {
    matches!(root.symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// The deleted files of the setup's own record, such as the user directive.
fn setup_files_gone(root: &Dir) -> BTreeSet<String> {
    crate::user_setup::restorable_projection_paths(root)
        .into_iter()
        .filter(|path| is_gone(root, path))
        .collect()
}

/// The deleted files of one host's install record: Hive's own files, the files it wrote once
/// such as guides and the guidance file, and the files of the copy the app loads. `None`: Hive
/// has no record for the host. Reads only.
fn gone_of(root: &Dir, host: UserHost) -> Option<Vec<String>> {
    let manifest = super::read_installed_manifest(root, &manifest_relative(host), host).ok()??;
    let mut gone = manifest
        .entries
        .iter()
        .filter(|entry| entry.ownership != "shared-migration-state")
        .map(|entry| entry.path.clone())
        .filter(|path| is_gone(root, path))
        .collect::<Vec<_>>();
    gone.extend(
        host_copies::files_in_app_copy(root, &manifest)
            .into_iter()
            .filter(|path| is_gone(root, path)),
    );
    Some(gone)
}

/// Every Hive file that is deleted, for the checked hosts. Reads only (OV170-450).
pub(super) fn deleted_files(root: &Dir, hosts: &[UserHost]) -> BTreeSet<String> {
    let mut files = BTreeSet::new();
    let mut installed = false;
    for host in hosts {
        if let Some(gone) = gone_of(root, *host) {
            installed = true;
            files.extend(gone);
        }
    }
    if installed {
        files.extend(setup_files_gone(root));
    }
    files
}

/// Remember which files of the install records are not on disk, before a command that puts them
/// back. Only the first call of a command looks. A host whose plugin copy Hive itself set aside
/// is left out: nothing was deleted there.
pub(super) fn note_missing(user_root: &Path) {
    if MISSING.with_borrow(Option::is_some) {
        return;
    }
    let Ok(root) = super::open_user_root_for_setup(user_root) else {
        return;
    };
    let set_aside = super::pending_host::pending(user_root);
    let mut files = setup_files_gone(&root);
    let mut hosts = Vec::new();
    for host in HOSTS {
        if set_aside
            .iter()
            .any(|(pending, _)| pending.as_str() == host.as_str())
        {
            continue;
        }
        if let Some(gone) = gone_of(&root, host) {
            hosts.push(host.as_str());
            files.extend(gone);
        }
    }
    MISSING.set(Some(Missing {
        user_root: user_root.to_path_buf(),
        files: files.into_iter().collect(),
        hosts,
    }));
}

/// The first five names for one sentence, then how many more.
pub(super) fn file_list(files: &[String], korean: bool) -> String {
    const SHOWN: usize = 5;
    let named = files[..files.len().min(SHOWN)].join(", ");
    match (files.len().saturating_sub(SHOWN), korean) {
        (0, _) => named,
        (more, true) => format!("{named} 외 {more}개"),
        (more, false) => format!("{named} and {more} more"),
    }
}

/// Name the missing files that are back when the command reports (OV170-425). A command that
/// failed with some still gone says which command puts them back (OV170-450).
pub(crate) fn attach_restored(result: &mut ActionResult) {
    let Some(missing) = MISSING.take() else {
        return;
    };
    let user_root = missing.user_root;
    let (restored, gone): (Vec<_>, Vec<_>) = missing
        .files
        .into_iter()
        .partition(|path| user_root.join(path).is_file());
    let korean = crate::human_output::language() == InterfaceLanguage::Ko;
    if result.exit_code != 0 && !gone.is_empty() && !missing.hosts.is_empty() {
        let command = format!(
            "hive install --scope user --hosts {} --apply{}",
            missing.hosts.join(","),
            repair::user_root_option(&user_root)
        );
        let next = if korean {
            format!("원인을 해결한 뒤 다음 명령을 실행해 없는 Hive 파일을 다시 만드세요: {command}")
        } else {
            format!("fix the cause, then run this command to put the missing Hive files back: {command}")
        };
        let data = result.data.get_or_insert_with(|| json!({}));
        data["unrestored_files"] = json!({"files": gone, "next_step": next});
    }
    if restored.is_empty() {
        return;
    }
    let named = file_list(&restored, korean);
    let count = restored.len();
    let note = if korean {
        format!("없던 Hive 파일 {count}개를 다시 만듦: {named}.")
    } else {
        format!("Put back {count} missing Hive file(s): {named}.")
    };
    if !result.message.ends_with(['.', '!', '?']) {
        result.message.push('.');
    }
    result.message.push(' ');
    result.message.push_str(&note);
    let data = result.data.get_or_insert_with(|| json!({}));
    data["restored_files"] = json!({"files": restored, "note": note});
}

pub(crate) fn report_at(user_root: &Path) -> Option<Value> {
    report(&super::open_user_root_for_setup(user_root).ok()?)
}

/// The changed files' names for one sentence: the first few, then how many more.
fn names(report: &Value, korean: bool) -> String {
    let files = report["files"].as_array().map_or(&[][..], Vec::as_slice);
    let count = report["count"].as_u64().unwrap_or(0);
    let shown = files
        .iter()
        .take(3)
        .filter_map(|file| file["path"].as_str())
        .collect::<Vec<_>>();
    let more = count.saturating_sub(shown.len() as u64);
    let list = shown.join(", ");
    match (more, korean) {
        (0, _) => list,
        (more, true) => format!("{list} 외 {more}개"),
        (more, false) => format!("{list} and {more} more"),
    }
}

/// The waiting files in plain words, for the update result, `hive doctor` and a session start.
pub(crate) fn sentence(report: &Value, korean: bool) -> String {
    let names = names(report, korean);
    let own = report["own_files"].as_u64().unwrap_or(0);
    if own > 0 && report["count"] == own {
        return if korean {
            format!("새 Hive 파일이 들어갈 자리에 직접 만든 파일이 있었습니다: {names}. 그 자리에는 Hive 파일을 설치했고, 직접 만든 파일은 {FOLDER}에 보관했습니다. 두 내용은 아직 합쳐지지 않았습니다.")
        } else {
            format!("Files you made were in places that new Hive files need: {names}. Hive's files are installed there and your files are saved in {FOLDER}. They are not merged yet.")
        };
    }
    let kept = if korean {
        format!("직접 고친 Hive 파일은 고친 내용 그대로 두었습니다: {names}. 이 파일에는 새 Hive 내용이 아직 합쳐지지 않았습니다.")
    } else {
        format!("Hive files you changed were kept as you left them: {names}. The new Hive content is not merged into them yet.")
    };
    let replaced = report["replaced"].as_u64().unwrap_or(0).saturating_sub(own);
    let made = match (own, korean) {
        (0, _) => String::new(),
        (_, true) => format!(" 그중 {own}개는 새 Hive 파일이 들어갈 자리에 직접 만든 파일이라 Hive 파일을 설치하고, 직접 만든 파일은 {FOLDER}에 보관했습니다."),
        (_, false) => format!(" {own} of them you made in a place that a new Hive file needs, so Hive's file was installed and yours is in {FOLDER}."),
    };
    let moved = match (replaced, korean) {
        (0, _) => String::new(),
        (_, true) => format!(" 그중 {replaced}개는 앱이 Hive를 읽으려면 Hive 파일이 필요해 새 파일을 설치하고, 고친 내용은 {FOLDER}에 보관했습니다."),
        (_, false) => format!(" For {replaced} of them the host needs Hive's own file, so that was installed and your version is in {FOLDER}."),
    };
    format!("{kept}{moved}{made}")
}

/// The same sentence with the help link and `next`, or nothing when no file waits.
pub(crate) fn notice(user_root: &Path, korean: bool, next: &str) -> Option<String> {
    let root = super::open_user_root_for_setup(user_root).ok()?;
    if list_repair::unreadable(&root) {
        let line = if korean {
            "직접 고친 Hive 파일의 목록이 망가졌습니다. 고친 내용은 그대로이며 Hive가 저장된 사본으로 목록을 다시 만듭니다."
        } else {
            "the list of Hive files you changed is damaged. Your content is intact and Hive rebuilds the list from the saved copies."
        };
        return Some(format!("Aigent Hive: {line}\n{next}"));
    }
    let report = report(&root)?;
    let url = crate::update_help::help_url_here(
        None,
        Some(env!("CARGO_PKG_VERSION")),
        HELP_CODE,
        "success",
    );
    Some(format!(
        "Aigent Hive: {} {url}\n{next}",
        sentence(&report, korean)
    ))
}
