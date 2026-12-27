//! Rebuilds a host's install record that Hive cannot use any more (OV170-314).
//!
//! `.hive/install/<host>.json` says which files Hive installed. When it was cut off, overwritten
//! or deleted, install, update and uninstall all refused that host, and installing again stopped
//! at the same error.
//!
//! [`heal`] moves the damaged record to `.hive/backups/install-records/` and writes a new one. A
//! file counts as Hive's only when its bytes equal content Hive is known to have shipped for
//! that path ([`Evidence`]). Another file at a path Hive ships is listed as the user's change
//! and keeps its bytes ([`super::user_edits`]). Every other file is left alone and named in the
//! result. Nothing asks a question.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde_json::{json, Value};

use super::{
    antigravity_builtin_skill_entry, build_desired_user_files, capability_parent, claim_name,
    current_release, file_permissions, historical_user_artifact_digest,
    historical_user_artifact_matches, host_uninstall_root, installed_unix_mode,
    is_managed_ownership, json_line, new_backup_relative, open_canonical_user_root, open_user_root,
    parse_recovery_backup, parse_three_part_version, pending_host, permissions_match_managed_mode,
    plugin_shape, published_claude_marketplace_digest, read_installed_manifest,
    read_optional_regular, selected_host, source_release_digest_from_entries,
    transaction_journal_relative, user_edits, write_atomic_with_permissions, FilePermissions,
    InstallError, UserArguments, UserHost, UserMode, UserOwnershipEntry, UserOwnershipManifest,
    ANTIGRAVITY_SOURCE_RELATIVE, ANTIGRAVITY_STAGE_RELATIVE, HISTORICAL_USER_PLUGIN_RELEASES,
    MAX_USER_FILE_BYTES, USER_070_CODEX_MARKETPLACE_DIGEST,
};

use crate::user_setup::InterfaceLanguage;
use crate::ActionResult;

pub(super) const FOLDER: &str = ".hive/backups/install-records";
/// Original content nobody can name any more: such a change always waits to be merged.
pub(super) const UNKNOWN: &str = "unknown";
/// The machine result has an 8 KiB budget, so it names this many files and counts the rest.
const LISTED: usize = 5;
const MAX_FILES: usize = 20_000;

/// Why a record cannot be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Damage {
    /// Hive's files are installed, but the record is gone.
    Missing,
    /// Cut off, not JSON, another schema, or a wrong binding.
    Unreadable,
    /// It reads, but its own digest does not match its entries.
    Inconsistent,
    /// Hive's own write of the record was cut off, which also blocks every later write.
    UnfinishedWrite,
    /// An install stopped halfway and its journal is gone, so files of two Hive releases lie
    /// side by side (OV170-328).
    Interrupted,
}

impl Damage {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unreadable => "unreadable",
            Self::Inconsistent => "inconsistent",
            Self::UnfinishedWrite => "unfinished-write",
            Self::Interrupted => "interrupted-install",
        }
    }
}

/// What one repair did, for the result.
#[derive(Clone, Debug)]
pub(crate) enum Recovered {
    /// A host's install record.
    Record(RecordRebuilt),
    /// The list of files the user changed (OV170-337).
    EditList(user_edits::list_repair::Rebuilt),
    /// Something else sat in the place of a host's plugin files (OV170-344).
    PluginFolder(plugin_shape::Cleared),
}

impl Recovered {
    const fn record(&self) -> Option<&RecordRebuilt> {
        match self {
            Self::Record(record) => Some(record),
            Self::EditList(_) | Self::PluginFolder(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RecordRebuilt {
    host: UserHost,
    damage: Damage,
    backup: Option<String>,
    recorded: usize,
    kept: Vec<String>,
    left: Vec<String>,
}

fn record_relative(host: UserHost) -> PathBuf {
    user_edits::manifest_relative(host)
}

/// The folder a write of the record uses. It exists only while that write runs.
fn claim_relative(host: UserHost) -> PathBuf {
    let record = record_relative(host);
    record.with_file_name(claim_name(&record))
}

fn plugin_relative(host: UserHost) -> String {
    match host {
        UserHost::Antigravity => ANTIGRAVITY_SOURCE_RELATIVE.to_owned(),
        _ => format!(".hive/marketplaces/{}/plugins/aigent-hive", host.as_str()),
    }
}

pub(super) fn exists(root: &Dir, relative: &Path) -> bool {
    capability_parent(root, relative, false)
        .ok()
        .flatten()
        .is_some_and(|(parent, name)| parent.symlink_metadata(name).is_ok())
}

/// A record written by a newer Hive is not damage: this program must not take it over.
pub(crate) fn from_newer_hive(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|record| record["product_version"].as_str().map(str::to_owned))
        .and_then(|version| parse_three_part_version(&version).ok())
        .is_some_and(|version| Some(version) > current_release())
}

/// Whether `host`'s record must be rebuilt. Reads only. An open transaction owns the record, so
/// its own recovery comes first.
pub(super) fn damage(root: &Dir, host: UserHost) -> Option<Damage> {
    if exists(root, &transaction_journal_relative(host)) {
        return None;
    }
    record_damage(root, host)
}

/// Whether `host` was installed but has no readable record to say so: a killed install left its
/// transaction open or its record half written (OV170-374). Reads only.
pub(super) fn lost(root: &Dir, host: UserHost) -> bool {
    exists(root, &transaction_journal_relative(host)) || record_damage(root, host).is_some()
}

/// The same while a journal that cannot be followed is still there.
fn record_damage(root: &Dir, host: UserHost) -> Option<Damage> {
    let relative = record_relative(host);
    match read_optional_regular(root, &relative, MAX_USER_FILE_BYTES) {
        Ok(Some(bytes)) => match read_installed_manifest(root, &relative, host) {
            _ if from_newer_hive(&bytes) => None,
            _ if exists(root, &claim_relative(host)) => Some(Damage::UnfinishedWrite),
            Ok(Some(manifest)) => (manifest.plan_digest != user_edits::plan_digest(&manifest))
                .then_some(Damage::Inconsistent),
            Ok(None) => None,
            Err(_) => Some(Damage::Unreadable),
        },
        Ok(None) if exists(root, &claim_relative(host)) => Some(Damage::UnfinishedWrite),
        Ok(None) => {
            let plugin = plugin_relative(host);
            ["plugin.json", ".claude-plugin/plugin.json", "skills"]
                .iter()
                .any(|part| exists(root, &Path::new(&plugin).join(part)))
                .then_some(Damage::Missing)
        }
        // A folder, a link or an oversized file in the record's place.
        Err(_) => exists(root, &relative).then_some(Damage::Unreadable),
    }
}

/// The content Hive is known to have shipped, per path. Nothing here is a guess: a digest comes
/// from this program, from the tables of published releases, or from Hive's own install backups,
/// which name every file an install wrote.
pub(super) struct Evidence {
    host: UserHost,
    /// What this Hive installs: digest and entry of every managed file.
    shipped: BTreeMap<String, UserOwnershipEntry>,
    /// Digests that install backups name, newest first.
    installed: BTreeMap<String, Vec<String>>,
    /// The same with the user's versions that an install wrote in their place.
    written: BTreeMap<String, Vec<String>>,
    /// What each install found in a file's place, newest first.
    replaced: Vec<(String, String)>,
    /// What the oldest install of a path put where nothing was. It is Hive's: no change of the
    /// user can exist before Hive first made the file (OV170-410).
    created: BTreeMap<String, Option<String>>,
}

impl Evidence {
    /// What earlier installs and published releases prove, without this program's own files.
    pub(super) fn of_installs(root: &Dir, host: UserHost) -> Self {
        Self::collect(root, host, BTreeMap::new())
    }

    /// The same with `files`, the file set this program builds before any change of the user.
    pub(super) fn of_files(
        root: &Dir,
        host: UserHost,
        files: &BTreeMap<PathBuf, super::PlannedFile>,
    ) -> Self {
        let shipped = super::ownership_entries(files)
            .into_iter()
            .filter(|entry| is_managed_ownership(&entry.ownership))
            .map(|entry| (entry.path.clone(), entry))
            .collect();
        Self::collect(root, host, shipped)
    }

    fn collect(root: &Dir, host: UserHost, shipped: BTreeMap<String, UserOwnershipEntry>) -> Self {
        let mut installed = BTreeMap::<String, Vec<String>>::new();
        let mut written = BTreeMap::<String, Vec<String>>::new();
        let mut replaced = Vec::new();
        let mut created = BTreeMap::new();
        let folder = format!(".hive/backups/user-install/{}", host.as_str());
        let saved = user_edits::SavedVersions::read(root);
        for name in user_edits::read_folder(root, &folder).iter().rev() {
            let manifest = PathBuf::from(format!("{folder}/{name}/manifest.json"));
            let Some(backup) = read_optional_regular(root, &manifest, MAX_USER_FILE_BYTES)
                .ok()
                .flatten()
                .and_then(|bytes| parse_recovery_backup(&bytes, host, None).ok())
            else {
                continue;
            };
            for entry in backup.entries {
                // Newest first, so the oldest install has the last word.
                let made = entry.installed_digest.clone();
                created.insert(entry.path.clone(), made.filter(|_| entry.digest.is_none()));
                if let Some(digest) = entry.digest {
                    if entry.installed_digest.as_ref() != Some(&digest) {
                        replaced.push((entry.path.clone(), digest));
                    }
                }
                let Some(digest) = entry.installed_digest else {
                    continue;
                };
                let digests = written.entry(entry.path.clone()).or_default();
                if !digests.contains(&digest) {
                    digests.push(digest.clone());
                }
                // An install also writes the user's version of a changed file.
                if saved.contain(&entry.path, &digest) {
                    continue;
                }
                let digests = installed.entry(entry.path).or_default();
                if !digests.contains(&digest) {
                    digests.push(digest);
                }
            }
        }
        Self {
            host,
            shipped,
            installed,
            written,
            replaced,
            created,
        }
    }

    pub(super) fn replaced(&self) -> impl Iterator<Item = (&str, &str)> {
        self.replaced
            .iter()
            .map(|(path, digest)| (path.as_str(), digest.as_str()))
    }

    /// Whether an install put these bytes there, whoever made them.
    pub(super) fn wrote(&self, path: &str, digest: &str) -> bool {
        self.written
            .get(path)
            .is_some_and(|known| known.iter().any(|known| known == digest))
    }

    /// The content that was in place before the user's version `edited`: what the newest install
    /// wrote there apart from it, when that is Hive's.
    pub(super) fn base_of(&self, path: &str, edited: &str) -> String {
        self.written
            .get(path)
            .and_then(|digests| digests.iter().find(|digest| *digest != edited))
            .filter(|digest| self.proves(path, digest))
            .cloned()
            .unwrap_or_else(|| UNKNOWN.to_owned())
    }

    /// Whether Hive shipped these bytes under any path.
    pub(super) fn shipped_anywhere(&self, digest: &str) -> bool {
        self.shipped.values().any(|entry| entry.digest == digest)
            || self
                .installed
                .values()
                .flatten()
                .any(|known| known == digest)
            || HISTORICAL_USER_PLUGIN_RELEASES
                .iter()
                .flat_map(|(_, files)| files.iter())
                .any(|(_, known)| *known == digest)
    }

    /// A record that still agrees with itself names what Hive installed, also for a numbered
    /// test whose content no table lists. A saved change of the user stays the user's.
    fn add_record(&mut self, root: &Dir) {
        let Ok(Some(manifest)) =
            read_installed_manifest(root, &record_relative(self.host), self.host)
        else {
            return;
        };
        if manifest.plan_digest != user_edits::plan_digest(&manifest) {
            return;
        }
        let saved = user_edits::SavedVersions::read(root);
        for entry in manifest.entries {
            if is_managed_ownership(&entry.ownership) && !saved.contain(&entry.path, &entry.digest)
            {
                self.installed
                    .entry(entry.path)
                    .or_default()
                    .push(entry.digest);
            }
        }
    }

    pub(super) fn knows_path(&self, path: &str) -> bool {
        self.shipped.contains_key(path)
            || self.installed.contains_key(path)
            || path
                .strip_prefix(&format!("{}/", plugin_relative(self.host)))
                .is_some_and(|relative| {
                    HISTORICAL_USER_PLUGIN_RELEASES
                        .iter()
                        .any(|(_, files)| files.iter().any(|(known, _)| *known == relative))
                })
    }

    /// Every path Hive is known to have shipped for this host.
    pub(super) fn paths(&self) -> Vec<String> {
        let plugin = plugin_relative(self.host);
        self.shipped
            .keys()
            .chain(self.installed.keys())
            .cloned()
            .chain(
                HISTORICAL_USER_PLUGIN_RELEASES
                    .iter()
                    .flat_map(|(_, files)| files.iter())
                    .map(|(relative, _)| format!("{plugin}/{relative}")),
            )
            .collect()
    }

    pub(super) fn proves(&self, path: &str, digest: &str) -> bool {
        self.published(path, digest)
            || self
                .installed
                .get(path)
                .is_some_and(|known| known.iter().any(|known| known == digest))
            || self
                .created
                .get(path)
                .and_then(Option::as_deref)
                .is_some_and(|known| known == digest)
    }

    /// Whether this program or a published release ships these bytes for `path`. No file on
    /// this computer can make that true for a change of the user.
    pub(super) fn published(&self, path: &str, digest: &str) -> bool {
        self.shipped
            .get(path)
            .is_some_and(|entry| entry.digest == digest)
            || released(self.host, path, digest)
            || (path == ".hive/marketplaces/codex/.agents/plugins/marketplace.json"
                && USER_070_CODEX_MARKETPLACE_DIGEST == digest)
    }

    /// The Hive content a changed file was most likely based on: what the last install wrote.
    fn base(&self, path: &str) -> String {
        self.installed
            .get(path)
            .and_then(|digests| digests.first())
            .cloned()
            .unwrap_or_else(|| UNKNOWN.to_owned())
    }

    pub(super) fn entry(&self, path: &str, digest: String) -> UserOwnershipEntry {
        if let Some(entry) = self.shipped.get(path) {
            return UserOwnershipEntry {
                digest,
                ..entry.clone()
            };
        }
        let executable = path
            .strip_prefix(&plugin_relative(self.host))
            .is_some_and(|relative| relative.starts_with("/bin/"));
        UserOwnershipEntry {
            path: path.to_owned(),
            digest,
            executable,
            unix_mode: installed_unix_mode(executable),
            ownership: if path.ends_with("/marketplace.json") {
                "host-adapter-metadata"
            } else {
                "immutable-plugin-package"
            }
            .to_owned(),
        }
    }
}

/// Whether a published release shipped these bytes. The answer never changes within a program,
/// and rendering every release's translated Skills for a comparison is slow, so that comes last
/// and each question is answered once.
fn released(host: UserHost, path: &str, digest: &str) -> bool {
    static KNOWN: Mutex<BTreeMap<(String, String), bool>> = Mutex::new(BTreeMap::new());
    let key = (format!("{}:{path}", host.as_str()), digest.to_owned());
    let known = |answers: &BTreeMap<_, bool>| answers.get(&key).copied();
    if let Some(answer) = KNOWN.lock().ok().and_then(|answers| known(&answers)) {
        return answer;
    }
    let releases = || {
        HISTORICAL_USER_PLUGIN_RELEASES
            .iter()
            .map(|(version, _)| *version)
    };
    let answer = releases().any(|version| {
        historical_user_artifact_digest(version, host, path).is_some_and(|known| known == digest)
            || (path == ".hive/marketplaces/claude/.claude-plugin/marketplace.json"
                && published_claude_marketplace_digest(version) == digest)
    }) || releases()
        .any(|version| historical_user_artifact_matches(version, host, path, digest));
    if let Ok(mut answers) = KNOWN.lock() {
        answers.insert(key, answer);
    }
    answer
}

/// Every regular file under `relative`, and every link or other object beside them.
fn walk(directory: &Dir, prefix: &str, files: &mut Vec<String>, other: &mut Vec<String>) {
    let Ok(entries) = directory.entries() else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = format!("{prefix}/{name}");
        let kind = directory.symlink_metadata(&name);
        if files.len() >= MAX_FILES {
            return;
        }
        match kind {
            Ok(kind) if kind.is_dir() => {
                if let Ok(child) = directory.open_dir_nofollow(&name) {
                    walk(&child, &path, files, other);
                }
            }
            Ok(kind) if kind.is_file() => files.push(path),
            _ => other.push(path),
        }
    }
}

fn files_under(root: &Dir, relative: &str, other: &mut Vec<String>) -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(Some((parent, name))) = capability_parent(root, Path::new(relative), false) {
        if let Ok(directory) = parent.open_dir_nofollow(&name) {
            walk(&directory, relative, &mut files, other);
        }
    }
    files.sort();
    files
}

/// Files in Hive's plugin folder at paths Hive is known to have shipped.
pub(super) fn shipped_paths_on_disk(root: &Dir, evidence: &Evidence) -> Vec<String> {
    let folder = format!(".hive/marketplaces/{}", evidence.host.as_str());
    files_under(root, &folder, &mut Vec::new())
        .into_iter()
        .filter(|path| evidence.knows_path(path))
        .collect()
}

/// A plugin file only the copy Antigravity loads still has goes back to the folder Hive installs
/// from; the installer compares both. Without `plugin.json` the folder is no plugin at all, so
/// Hive's own one is written when no copy is left.
fn refill_antigravity_source(
    root: &Dir,
    evidence: &Evidence,
    own_manifest: Option<&[u8]>,
) -> Result<(), InstallError> {
    let mut missing = Vec::new();
    for stage in files_under(root, ANTIGRAVITY_STAGE_RELATIVE, &mut Vec::new()) {
        let Some(rest) = stage.strip_prefix(ANTIGRAVITY_STAGE_RELATIVE) else {
            continue;
        };
        let source = format!("{ANTIGRAVITY_SOURCE_RELATIVE}{rest}");
        if evidence.knows_path(&source) && !exists(root, Path::new(&source)) {
            let bytes = read_optional_regular(root, Path::new(&stage), MAX_USER_FILE_BYTES)?;
            missing.extend(bytes.map(|bytes| (source, bytes)));
        }
    }
    let manifest = format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json");
    if !exists(root, Path::new(&manifest)) && !missing.iter().any(|(path, _)| *path == manifest) {
        missing.extend(own_manifest.map(|bytes| (manifest, bytes.to_vec())));
    }
    for (path, bytes) in missing {
        let entry = evidence.entry(&path, sha256_digest(&bytes));
        user_edits::write_managed(root, Path::new(&path), &entry, &bytes)?;
    }
    Ok(())
}

/// The copy Antigravity loads follows the rebuilt record. A change made only in that copy stays
/// for [`user_edits::settle`], which lists it. `complete` also adds the files an interrupted
/// install had not copied yet.
fn refill_antigravity_stage(
    root: &Dir,
    complete: bool,
    evidence: &Evidence,
    entries: &[UserOwnershipEntry],
    changed: &[(UserOwnershipEntry, Vec<u8>)],
) -> Result<(), InstallError> {
    for entry in entries {
        let Some(rest) = entry.path.strip_prefix(ANTIGRAVITY_SOURCE_RELATIVE) else {
            continue;
        };
        let stage = PathBuf::from(format!("{ANTIGRAVITY_STAGE_RELATIVE}{rest}"));
        let Some(loaded) = read_optional_regular(root, &stage, MAX_USER_FILE_BYTES)? else {
            if let (true, Some(bytes)) = (
                complete && exists(root, Path::new(ANTIGRAVITY_STAGE_RELATIVE)),
                read_optional_regular(root, Path::new(&entry.path), MAX_USER_FILE_BYTES)?,
            ) {
                user_edits::write_managed(root, &stage, entry, &bytes)?;
            }
            continue;
        };
        let digest = sha256_digest(&loaded);
        if digest == entry.digest {
            continue;
        }
        if !evidence.proves(&entry.path, &digest) {
            if !changed.iter().any(|(known, _)| known.path == entry.path) {
                continue;
            }
            // Both were changed. The file Hive installs from wins; the other one is copied.
            user_edits::keep_copy(root, &entry.path, &loaded)?;
        }
        let source = read_optional_regular(root, Path::new(&entry.path), MAX_USER_FILE_BYTES)?;
        if let Some(bytes) = source {
            user_edits::write_managed(root, &stage, entry, &bytes)?;
        }
    }
    Ok(())
}

/// Moves `relative` (a file, a link or a folder) into the backup folder.
pub(super) fn move_to_backup(
    root: &Dir,
    relative: &Path,
    target: &str,
) -> Result<String, InstallError> {
    let target = format!("{FOLDER}/{target}");
    let failed = |error: std::io::Error| {
        InstallError::Verification(format!(
            "the damaged install record could not be moved to {target}: {error}"
        ))
    };
    let (from, name) = capability_parent(root, relative, false)?
        .ok_or_else(|| InstallError::Conflict(format!("{} disappeared", relative.display())))?;
    let (to, new_name) = capability_parent(root, Path::new(&target), true)?
        .ok_or_else(|| InstallError::Internal("the backup folder disappeared".to_owned()))?;
    from.rename(name, &to, new_name).map_err(failed)?;
    Ok(target)
}

/// The release whose files are installed: the version in the plugin copy. A label only; the
/// files are proven by their bytes.
fn installed_release(user_root: &Path, host: UserHost) -> String {
    pending_host::plugin_copy_release(user_root, selected_host(host))
        .filter(|version| {
            parse_three_part_version(version)
                .is_ok_and(|version| version >= (0, 9, 0) && Some(version) <= current_release())
        })
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned())
}

/// Hive's own content of a file set: the managed files, and the entries of shared files.
fn shipped_entries(
    desired: &super::DesiredUserFiles,
) -> (
    BTreeMap<String, UserOwnershipEntry>,
    Vec<UserOwnershipEntry>,
) {
    // The file set holds the user's version of a changed file; Hive's own content counts here.
    let mut shipped = BTreeMap::new();
    let mut entries = Vec::new();
    for entry in super::ownership_entries(&desired.files) {
        if is_managed_ownership(&entry.ownership) {
            shipped.insert(entry.path.clone(), entry);
        } else {
            entries.push(entry);
        }
    }
    for (path, incoming) in user_edits::replaced_content(&desired.user_edits) {
        match (incoming, shipped.get_mut(path)) {
            (Some(bytes), Some(entry)) => entry.digest = sha256_digest(bytes),
            _ => {
                shipped.remove(path);
            }
        }
    }
    (shipped, entries)
}

/// How the files in Hive's folders were told apart.
struct Files {
    recorded: usize,
    /// The user's version of a Hive file, with the Hive content it is based on.
    changed: Vec<(UserOwnershipEntry, Vec<u8>)>,
    left: Vec<String>,
}

fn classify(root: &Dir, evidence: &Evidence, entries: &mut Vec<UserOwnershipEntry>) -> Files {
    let host = evidence.host;
    let mut left = Vec::new();
    let mut changed = Vec::new();
    let mut recorded = 0;
    let hive_folder = format!(".hive/marketplaces/{}", host.as_str());
    let mut paths = files_under(root, &hive_folder, &mut left);
    if host == UserHost::Antigravity {
        // The user's own Skills live beside these, so only Hive's exact bytes count here.
        paths.extend(
            files_under(root, ".gemini/config/skills", &mut Vec::new())
                .into_iter()
                .filter(|path| antigravity_builtin_skill_entry(path)),
        );
    }
    let mut places = paths
        .into_iter()
        .map(|path| (path.clone(), path))
        .collect::<Vec<_>>();
    // Only a removal's preview sees a copy that is still set aside; every repair puts it back.
    if let Some((source, parked)) = pending_host::away(root, selected_host(host)) {
        let mut other = Vec::new();
        let files = files_under(root, &parked, &mut other);
        let home = |path: String| (path.replacen(&parked, &source, 1), path);
        left.extend(other.into_iter().map(|path| home(path).0));
        places.extend(files.into_iter().map(home));
    }
    for (path, place) in places {
        let Ok(Some(bytes)) = read_optional_regular(root, Path::new(&place), MAX_USER_FILE_BYTES)
        else {
            left.push(path);
            continue;
        };
        let digest = sha256_digest(&bytes);
        if evidence.proves(&path, &digest) {
            recorded += 1;
            entries.push(evidence.entry(&path, digest));
        } else if path.starts_with(&hive_folder) && evidence.knows_path(&path) {
            let base = evidence.entry(&path, evidence.base(&path));
            entries.push(evidence.entry(&path, digest));
            changed.push((base, bytes));
        } else {
            left.push(path);
        }
    }
    Files {
        recorded,
        changed,
        left,
    }
}

fn write_record(
    arguments: &UserArguments,
    relative: &Path,
    guidance_path: String,
    entries: Vec<UserOwnershipEntry>,
) -> Result<(), InstallError> {
    let (root, host) = (&arguments.root_cap, arguments.host);
    let mut manifest = UserOwnershipManifest {
        schema_version: 1,
        product_version: installed_release(&arguments.user_root, host),
        host,
        host_version_range: host.version_range().to_owned(),
        source_release_digest: source_release_digest_from_entries(&entries),
        plan_digest: String::new(),
        last_backup: None,
        guidance_path,
        entries,
    };
    manifest.plan_digest = user_edits::plan_digest(&manifest);
    write_atomic_with_permissions(
        root,
        relative,
        &json_line(&manifest)?,
        FilePermissions {
            executable: false,
            unix_mode: installed_unix_mode(false),
        },
        None,
        None,
    )?;
    // Only the bytes decide ownership; a lost permission bit is put back.
    for entry in manifest
        .entries
        .iter()
        .filter(|entry| is_managed_ownership(&entry.ownership))
    {
        let path = Path::new(&entry.path);
        if !permissions_match_managed_mode(file_permissions(root, path)?, entry.executable) {
            if let Some(bytes) = read_optional_regular(root, path, MAX_USER_FILE_BYTES)? {
                user_edits::write_managed(root, path, entry, &bytes)?;
            }
        }
    }
    Ok(())
}

/// What Hive is known to have shipped for `host`. `None`: this Hive cannot tell what it would
/// install, which the installer reports itself.
pub(super) fn evidence(user_root: &Path, host: UserHost) -> Result<Option<Evidence>, InstallError> {
    let (user_root, root_cap) = open_canonical_user_root(user_root)?;
    let arguments = UserArguments {
        host,
        mode: UserMode::Validate,
        user_root,
        root_cap,
        setup_override: None,
    };
    let root = &arguments.root_cap;
    let Ok(operational) = crate::user_setup::resolved_operational_skills(root) else {
        return Ok(None);
    };
    Ok(build_desired_user_files(&arguments, operational.as_ref())
        .ok()
        .map(|desired| Evidence::collect(root, host, shipped_entries(&desired).0)))
}

/// Rebuilds a damaged record. `None`: nothing was damaged, or this Hive cannot tell what it
/// would install, which the installer reports itself.
pub(super) fn heal(user_root: &Path, host: UserHost) -> Result<Option<Recovered>, InstallError> {
    let root = open_user_root(user_root)?;
    match damage(&root, host) {
        Some(damage) => rebuild(user_root, host, damage, false),
        None => Ok(None),
    }
}

/// After an interrupted install without a usable journal: rebuilds the record from the files
/// when they do not match it. The caller already ended every half-done replacement.
pub(super) fn heal_interrupted(
    user_root: &Path,
    host: UserHost,
) -> Result<Option<Recovered>, InstallError> {
    let root = open_user_root(user_root)?;
    if let Some(damage) = record_damage(&root, host) {
        return rebuild(user_root, host, damage, false);
    }
    match read_installed_manifest(&root, &record_relative(host), host)? {
        Some(manifest) if !matches_files(&root, &manifest) => {
            rebuild(user_root, host, Damage::Interrupted, false)
        }
        _ => Ok(None),
    }
}

/// Before a removal (OV170-324): the same, and a record is written even when no file of Hive is
/// left, because the host's registration is undone from it.
pub(super) fn heal_for_removal(
    user_root: &Path,
    host: UserHost,
    interrupted: bool,
) -> Result<(), InstallError> {
    let root = open_user_root(user_root)?;
    let damage = match damage(&root, host) {
        Some(damage) => damage,
        None => match read_installed_manifest(&root, &record_relative(host), host)? {
            Some(manifest) if interrupted && !matches_files(&root, &manifest) => {
                Damage::Interrupted
            }
            None if exists(&root, host_uninstall_root(host)) => Damage::Missing,
            _ => return Ok(()),
        },
    };
    match rebuild(user_root, host, damage, true)? {
        Some(_) => Ok(()),
        None => Err(cannot_compare(host)),
    }
}

/// Without readable settings Hive cannot tell which files it installed.
fn cannot_compare(host: UserHost) -> InstallError {
    InstallError::Conflict(format!(
        "the {} install record is damaged, and Hive's settings or guidance block cannot be read to rebuild it; nothing was removed",
        host.as_str()
    ))
}

/// The files in one host's folders, told apart by their bytes.
pub(super) struct Foreseen {
    /// Exactly what Hive shipped.
    pub(super) proven: Vec<String>,
    /// The user's version of a file Hive ships.
    pub(super) changed: Vec<String>,
    /// Files and links Hive never shipped.
    pub(super) unknown: Vec<String>,
}

/// Tells the files of a damaged host apart without changing anything.
pub(super) fn foresee(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
) -> Result<Foreseen, InstallError> {
    let mut evidence = evidence(user_root, host)?.ok_or_else(|| cannot_compare(host))?;
    evidence.add_record(root);
    let mut entries = Vec::new();
    let files = classify(root, &evidence, &mut entries);
    let mut changed = files
        .changed
        .into_iter()
        .map(|(entry, _)| entry.path)
        .collect::<Vec<_>>();
    let proven = entries
        .into_iter()
        .map(|entry| entry.path)
        .filter(|path| !changed.contains(path))
        .collect();
    let mut unknown = files.left;
    if host == UserHost::Antigravity {
        // The copy Antigravity loads goes with its registration.
        let stage = files_under(root, ANTIGRAVITY_STAGE_RELATIVE, &mut unknown);
        for path in stage {
            let source = path.replacen(ANTIGRAVITY_STAGE_RELATIVE, ANTIGRAVITY_SOURCE_RELATIVE, 1);
            let read = read_optional_regular(root, Path::new(&path), MAX_USER_FILE_BYTES);
            let digest = read.ok().flatten().map(|bytes| sha256_digest(&bytes));
            if digest
                .as_ref()
                .is_some_and(|digest| evidence.proves(&source, digest))
            {
                continue;
            }
            // An oversized file is moved unread, wherever it is.
            if digest.is_none() || !evidence.knows_path(&source) {
                unknown.push(path);
            } else if !changed.contains(&source) {
                changed.push(source);
            }
        }
    }
    unknown.retain(|path| !super::claim_recovery::in_claim(path));
    unknown.sort();
    Ok(Foreseen {
        proven,
        changed,
        unknown,
    })
}

/// Whether the plugin folder, and the copy Antigravity loads, hold exactly the recorded files.
fn matches_files(root: &Dir, manifest: &UserOwnershipManifest) -> bool {
    let host = manifest.host;
    let recorded = |folder: &str| {
        manifest
            .entries
            .iter()
            .filter(|entry| is_managed_ownership(&entry.ownership))
            .filter_map(|entry| {
                let rest = entry.path.strip_prefix(folder)?;
                Some((rest.to_owned(), entry.digest.clone()))
            })
            .collect::<BTreeMap<_, _>>()
    };
    let found = |folder: &str| {
        files_under(root, folder, &mut Vec::new())
            .into_iter()
            .filter_map(|path| {
                let bytes = read_optional_regular(root, Path::new(&path), MAX_USER_FILE_BYTES);
                let digest = sha256_digest(&bytes.ok()??);
                Some((path.strip_prefix(folder)?.to_owned(), digest))
            })
            .collect::<BTreeMap<_, _>>()
    };
    let marketplace = format!(".hive/marketplaces/{}", host.as_str());
    if recorded(&marketplace) != found(&marketplace) {
        return false;
    }
    let loaded = found(ANTIGRAVITY_STAGE_RELATIVE);
    host != UserHost::Antigravity
        || loaded.is_empty()
        || loaded == recorded(ANTIGRAVITY_SOURCE_RELATIVE)
}

/// A host that registered Hive's folder fails every plugin command once its catalog file is
/// gone, also the one that removes the registration. Hive's own file is put back for that.
fn refill_catalog(
    root: &Dir,
    host: UserHost,
    desired: &super::DesiredUserFiles,
) -> Result<(), InstallError> {
    let folder = format!(".hive/marketplaces/{}", host.as_str());
    let missing = super::ownership_entries(&desired.files)
        .into_iter()
        .filter(|entry| {
            let path = Path::new(&entry.path);
            path.starts_with(&folder)
                && (path.ends_with("marketplace.json") || path.ends_with("plugin.json"))
                && !exists(root, path)
        });
    for entry in missing {
        let path = Path::new(&entry.path);
        user_edits::write_managed(root, path, &entry, &desired.files[path].bytes)?;
    }
    Ok(())
}

fn rebuild(
    user_root: &Path,
    host: UserHost,
    damage: Damage,
    always: bool,
) -> Result<Option<Recovered>, InstallError> {
    let (user_root, root_cap) = open_canonical_user_root(user_root)?;
    let arguments = UserArguments {
        host,
        mode: UserMode::Validate,
        user_root,
        root_cap,
        setup_override: None,
    };
    let root = &arguments.root_cap;
    let Ok(operational) = crate::user_setup::resolved_operational_skills(root) else {
        return Ok(None);
    };
    let Ok(desired) = build_desired_user_files(&arguments, operational.as_ref()) else {
        return Ok(None);
    };
    let guidance_path = super::portable(&desired.guidance_relative);
    let own_manifest = desired
        .files
        .get(&Path::new(ANTIGRAVITY_SOURCE_RELATIVE).join("plugin.json"))
        .map(|file| file.bytes.clone());
    if always {
        refill_catalog(root, host, &desired)?;
    }
    let (shipped, mut entries) = shipped_entries(&desired);
    let mut evidence = Evidence::collect(root, host, shipped);
    if damage == Damage::Interrupted {
        evidence.add_record(root);
    }
    if host == UserHost::Antigravity {
        refill_antigravity_source(root, &evidence, own_manifest.as_deref())?;
    }

    let Files {
        recorded,
        changed,
        mut left,
    } = classify(root, &evidence, &mut entries);
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    if host == UserHost::Antigravity {
        refill_antigravity_stage(
            root,
            damage == Damage::Interrupted,
            &evidence,
            &entries,
            &changed,
        )?;
    }

    // The user's bytes are saved and listed before the old record moves. A run that stops in
    // between leaves no record, which the next run rebuilds the same way.
    user_edits::list_changes(root, host, &changed)?;
    let relative = record_relative(host);
    let stamp = new_backup_relative(host)?;
    let stamp = stamp
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("record");
    let mut backup = None;
    if exists(root, &relative) {
        let name = format!("{}-{stamp}.json", host.as_str());
        backup = Some(move_to_backup(root, &relative, &name)?);
    }
    // A write that was cut off keeps the previous record in this folder and blocks the next one.
    let claim = claim_relative(host);
    if exists(root, &claim) {
        let name = format!("{}-{stamp}-unfinished-write", host.as_str());
        let moved = move_to_backup(root, &claim, &name)?;
        backup.get_or_insert(moved);
    }
    let kept = changed
        .into_iter()
        .map(|(entry, _)| entry.path)
        .collect::<Vec<_>>();
    if always || recorded + kept.len() > 0 {
        write_record(&arguments, &relative, guidance_path, entries)?;
    }
    left.sort();
    Ok(Some(Recovered::Record(RecordRebuilt {
        host,
        damage,
        backup,
        recorded,
        kept,
        left,
    })))
}

pub(super) fn listed(paths: &[String]) -> Value {
    json!({"count": paths.len(), "files": paths.iter().take(LISTED).collect::<Vec<_>>()})
}

pub(super) fn names(paths: &[&String], korean: bool) -> String {
    first_names(paths, 3, korean)
}

pub(super) fn first_names(paths: &[&String], most: usize, korean: bool) -> String {
    let shown = paths
        .iter()
        .take(most)
        .map(|path| path.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    match (paths.len().saturating_sub(most), korean) {
        (0, _) => shown,
        (more, true) => format!("{shown} 외 {more}개"),
        (more, false) => format!("{shown} and {more} more"),
    }
}

/// What the rebuild did, in plain words.
pub(crate) fn sentence(recovered: &[Recovered], korean: bool) -> String {
    let records = recovered
        .iter()
        .filter_map(Recovered::record)
        .collect::<Vec<_>>();
    recovered
        .iter()
        .filter_map(|entry| match entry {
            Recovered::EditList(list) => Some(user_edits::list_repair::sentence(list, korean)),
            Recovered::PluginFolder(cleared) => Some(plugin_shape::sentence(cleared, korean)),
            Recovered::Record(_) => None,
        })
        .chain((!records.is_empty()).then(|| record_sentence(&records, korean)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn record_sentence(recovered: &[&RecordRebuilt], korean: bool) -> String {
    let hosts = recovered
        .iter()
        .map(|entry| entry.host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let recorded = recovered.iter().map(|entry| entry.recorded).sum::<usize>();
    let mine = recovered
        .iter()
        .flat_map(|entry| entry.kept.iter().chain(&entry.left))
        .collect::<Vec<_>>();
    let mut text = if korean {
        format!("망가진 Hive 설치 기록을 다시 만들었습니다: {hosts}. Hive가 배포한 내용과 똑같은 파일 {recorded}개를 Hive 파일로 기록했습니다.")
    } else {
        format!("The damaged Hive install record was rebuilt: {hosts}. {recorded} files that hold exactly what Hive shipped were recorded as Hive's.")
    };
    if !mine.is_empty() {
        let (count, names) = (mine.len(), names(&mine, korean));
        let line = if korean {
            format!(
                " 내용이 다른 파일 {count}개는 사용자 파일로 보고 내용을 보존했습니다: {names}."
            )
        } else {
            format!(" {count} files with other content count as yours, and their content was kept: {names}.")
        };
        text.push_str(&line);
    }
    if recovered.iter().any(|entry| entry.backup.is_some()) {
        let line = if korean {
            format!(" 이전 기록은 {FOLDER}에 있습니다.")
        } else {
            format!(" The earlier record is in {FOLDER}.")
        };
        text.push_str(&line);
    }
    text
}

/// Machine-readable form of the same report.
pub(crate) fn report(recovered: &[Recovered]) -> Value {
    recovered
        .iter()
        .filter_map(Recovered::record)
        .map(|entry| {
            json!({
                "host": entry.host.as_str(),
                "reason": entry.damage.as_str(),
                "backup": entry.backup,
                "recorded_files": entry.recorded,
                "kept_as_user_changes": listed(&entry.kept),
                "left_untouched": listed(&entry.left),
            })
        })
        .collect()
}

/// Adds the report to a result, or nothing when no record was rebuilt.
pub(crate) fn attach(
    recovered: &[Recovered],
    language: InterfaceLanguage,
    result: &mut ActionResult,
) {
    if recovered.is_empty() {
        return;
    }
    if !result.message.ends_with(['.', '!', '?']) {
        result.message.push('.');
    }
    result.message.push(' ');
    let korean = language == InterfaceLanguage::Ko;
    result.message.push_str(&sentence(recovered, korean));
    let data = result.data.get_or_insert_with(|| json!({}));
    for entry in recovered {
        match entry {
            Recovered::Record(_) => data["record_recovery"] = report(recovered),
            Recovered::EditList(list) => {
                data["user_edit_list_recovery"] = user_edits::list_repair::report(list);
            }
            Recovered::PluginFolder(_) => {
                data["plugin_folder_recovery"] = recovered
                    .iter()
                    .filter_map(|entry| match entry {
                        Recovered::PluginFolder(cleared) => Some(plugin_shape::report(cleared)),
                        _ => None,
                    })
                    .collect();
            }
        }
    }
}

/// Selected hosts whose record must be rebuilt. A host an earlier update skipped has its own
/// report, and its next refresh rebuilds the record.
pub(crate) fn damaged(user_root: &Path) -> Vec<(&'static str, Damage)> {
    let Ok((user_root, root)) = open_canonical_user_root(user_root) else {
        return Vec::new();
    };
    let Ok(Some((config, _))) = crate::user_setup::resolved_operational_skills(&root) else {
        return Vec::new();
    };
    let skipped = pending_host::pending(&user_root)
        .into_iter()
        .map(|(host, _)| host.as_str())
        .collect::<BTreeSet<_>>();
    user_edits::HOSTS
        .into_iter()
        .filter(|host| {
            !skipped.contains(host.as_str())
                && config.selected_hosts.contains(&selected_host(*host))
        })
        .filter_map(|host| damage(&root, host).map(|damage| (host.as_str(), damage)))
        .collect()
}

pub(crate) fn damaged_report(damaged: &[(&'static str, Damage)]) -> Value {
    damaged
        .iter()
        .map(|(host, damage)| json!({"host": host, "reason": damage.as_str()}))
        .collect()
}

/// For `hive doctor` and a session start: which record is damaged, and who runs what. The agent
/// gets an instruction; it never asks the user to run it.
pub(crate) fn notice(
    user_root: &Path,
    damaged: &[(&'static str, Damage)],
    korean: bool,
    agent: bool,
) -> Option<String> {
    if damaged.is_empty() {
        return None;
    }
    let hosts = damaged.iter().map(|(host, _)| *host).collect::<Vec<_>>();
    let command = format!(
        "hive install --scope user --hosts {} --apply{}",
        hosts.join(","),
        user_edits::repair::user_root_option(user_root)
    );
    let hosts = hosts.join(", ");
    Some(match (korean, agent) {
        (true, true) => format!("Aigent Hive: Hive 설치 기록이 망가졌습니다: {hosts}.\n에이전트가 할 일: `{command} --output json`을 직접 실행해 기록을 다시 만드세요. 사용자에게 실행을 부탁하지 마세요. 사용자가 고친 파일은 내용이 보존됩니다."),
        (false, true) => format!("Aigent Hive: the Hive install record is damaged: {hosts}.\nFor the agent: run `{command} --output json` yourself to rebuild it. Do not ask the user to run it. The content of files the user changed is kept."),
        (true, false) => format!("Aigent Hive: Hive 설치 기록이 망가졌습니다: {hosts}. AI 에이전트 세션을 열면 에이전트가 기록을 다시 만듭니다"),
        (false, false) => format!("Aigent Hive: the Hive install record is damaged: {hosts}. Open an AI agent session and the agent rebuilds it"),
    })
}

/// For `hive doctor`: the text form is read by a person, and also by an agent that ran it without
/// `--output json`, so it keeps the command (OV170-410).
pub(crate) fn doctor_notice(
    user_root: &Path,
    damaged: &[(&'static str, Damage)],
    korean: bool,
    machine: bool,
) -> Option<String> {
    let agent = notice(user_root, damaged, korean, true)?;
    if machine {
        return Some(agent);
    }
    let person = notice(user_root, damaged, korean, false)?;
    let task = agent.split_once('\n').map_or("", |(_, task)| task);
    Some(format!("{person}\n{task}"))
}
