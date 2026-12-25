//! Rebuilds the list of changed files when it cannot be read any more (OV170-337).
//!
//! `record.json` is the only place that says "these bytes are the user's". The install record
//! names the user's bytes as installed, so a damaged list that counted as empty let the next
//! update replace every change without a word.
//!
//! A damaged list never counts as "no changes". [`read`] keeps every entry that still reads.
//! [`find`] adds what the disk proves: a recorded file whose content Hive is not known to have
//! shipped is the user's. [`heal`] saves the damaged list, writes the new one and says so once;
//! until an apply runs it, [`super::overlay`] uses the same findings and writes nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde_json::{json, Value};

use super::{
    claim_recovery, copy_path, find_original, fits, hive_exclusive_entry, is_managed_ownership,
    json_line, keep_copy, listed_path, manifest_relative, plan_digest, read_folder,
    read_installed_manifest, read_optional_regular, read_with_digest, record_recovery, save, store,
    user_bytes, Edit, Ledger, UserHost, UserOwnershipEntry, FOLDER, HOSTS, MAX_USER_FILE_BYTES,
    RECORD,
};
use crate::user_install::record_recovery::Evidence;
use crate::user_install::{new_backup_relative, InstallError};

/// The machine result has an 8 KiB budget, so it names this many files and counts the rest.
const LISTED: usize = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Damage {
    /// Copies of changed files exist, but the list is gone.
    Missing,
    /// Cut off, not JSON, another schema, or no regular file.
    Unreadable,
}

impl Damage {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unreadable => "unreadable",
        }
    }
}

/// What one rebuild did, for the result.
#[derive(Clone, Debug)]
pub(crate) struct Rebuilt {
    damage: Damage,
    backup: Option<String>,
    files: Vec<String>,
    /// Saved copies that no listed file names: older versions, or a second version made in a
    /// host's own copy.
    other_copies: Vec<String>,
}

/// A file whose recorded content is the user's. The entry's digest names the Hive content the
/// change is based on.
pub(super) struct Found {
    pub(super) entry: UserOwnershipEntry,
    pub(super) bytes: Vec<u8>,
    pub(super) in_place: bool,
}

/// Names of the saved copies: sixteen digits of the content's digest, then the file's name.
pub(super) fn copies(root: &Dir) -> BTreeSet<String> {
    read_folder(root, FOLDER)
        .into_iter()
        .filter(|name| {
            name.split_once('-').is_some_and(|(digest, _)| {
                digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        })
        .collect()
}

fn has_copy(copies: &BTreeSet<String>, path: &str, digest: &str) -> bool {
    copy_path(path, digest)
        .rsplit('/')
        .next()
        .is_some_and(|name| copies.contains(name))
}

/// The list, and why it cannot be trusted alone. A damaged list keeps each entry that is still
/// complete and whose content exists.
pub(super) fn read(root: &Dir) -> (Ledger, Option<Damage>) {
    match read_optional_regular(root, Path::new(RECORD), MAX_USER_FILE_BYTES) {
        Ok(Some(bytes)) => match serde_json::from_slice::<Ledger>(&bytes) {
            Ok(ledger) if ledger.schema_version == 1 => (ledger, None),
            _ => (salvage(root, &bytes), Some(Damage::Unreadable)),
        },
        Ok(None) => (
            Ledger::default(),
            (!copies(root).is_empty()).then_some(Damage::Missing),
        ),
        Err(_) => (Ledger::default(), Some(Damage::Unreadable)),
    }
}

/// Whether the list must be rebuilt. Reads only.
pub(super) fn damaged(root: &Dir) -> bool {
    read(root).1.is_some()
}

/// A list that exists but does not read. A list that is only missing may never have existed.
pub(super) fn unreadable(root: &Dir) -> bool {
    read(root).1 == Some(Damage::Unreadable)
}

fn salvage(root: &Dir, bytes: &[u8]) -> Ledger {
    let mut ledger = Ledger::default();
    for (index, _) in bytes.iter().enumerate().filter(|(_, byte)| **byte == b'{') {
        let Some(Ok(edit)) = serde_json::Deserializer::from_slice(&bytes[index..])
            .into_iter::<Edit>()
            .next()
        else {
            continue;
        };
        let entry = UserOwnershipEntry {
            path: edit.path.clone(),
            digest: edit.edited_digest.clone(),
            executable: false,
            unix_mode: None,
            ownership: "immutable-plugin-package".to_owned(),
        };
        if hive_exclusive_entry(edit.host, &entry)
            && !known(&ledger, edit.host, &edit.path)
            && user_bytes(root, &edit).is_some()
        {
            ledger.files.push(edit);
        }
    }
    ledger
}

fn known(ledger: &Ledger, host: UserHost, path: &str) -> bool {
    ledger
        .files
        .iter()
        .any(|edit| edit.host == host && edit.path == path)
}

/// Every managed file of `host` and the content that counts as installed: the install record's,
/// or the bytes on disk when that record is unusable too.
fn installed(root: &Dir, host: UserHost, evidence: &Evidence) -> Vec<(String, String)> {
    if let Ok(Some(manifest)) = read_installed_manifest(root, &manifest_relative(host), host) {
        if manifest.plan_digest == plan_digest(&manifest) {
            return manifest
                .entries
                .into_iter()
                .filter(|entry| {
                    is_managed_ownership(&entry.ownership) && hive_exclusive_entry(host, entry)
                })
                .map(|entry| (entry.path, entry.digest))
                .collect();
        }
    }
    record_recovery::shipped_paths_on_disk(root, evidence)
        .into_iter()
        .filter_map(|path| {
            let bytes = read_optional_regular(root, Path::new(&path), MAX_USER_FILE_BYTES);
            let digest = sha256_digest(&bytes.ok()??);
            Some((path, digest))
        })
        .collect()
}

/// The user's versions of `host`'s files that `ledger` does not list. Reads only. `copies` are
/// the [`copies`] from before anything was repaired.
pub(super) fn find(
    root: &Dir,
    host: UserHost,
    evidence: &Evidence,
    ledger: &Ledger,
    damage: Damage,
    copies: &BTreeSet<String>,
) -> Vec<Found> {
    // An install backup also names the user's versions an install wrote, and only the saved
    // copies tell them apart. Without any copy, a backup proves nothing.
    let proven = |path: &str, digest: &str| {
        if copies.is_empty() {
            evidence.published(path, digest)
        } else {
            evidence.proves(path, digest)
        }
    };
    let mut found = Vec::<Found>::new();
    for (path, digest) in installed(root, host, evidence) {
        let listed = listed_path(host, &path);
        if known(ledger, host, &listed)
            || proven(&path, &digest)
            // A healthy run may keep copies and never write a list, so here only a copy counts.
            || (damage == Damage::Missing && !has_copy(copies, &listed, &digest))
        {
            continue;
        }
        let Some(bytes) = read_with_digest(root, &copy_path(&listed, &digest), &digest)
            .or_else(|| read_with_digest(root, &path, &digest))
        else {
            continue;
        };
        found.push(Found {
            entry: evidence.entry(&path, evidence.base_of(&path, &digest)),
            bytes,
            in_place: true,
        });
    }
    // A manifest the host checks was replaced by Hive's own. The backup of that install names
    // the user's content, which no install ever wrote.
    for (path, digest) in evidence.replaced() {
        if !has_copy(copies, path, digest)
            || evidence.wrote(path, digest)
            || evidence.published(path, digest)
            || known(ledger, host, path)
            || found.iter().any(|seen| seen.entry.path == path)
        {
            continue;
        }
        let entry = evidence.entry(path, evidence.base_of(path, digest));
        let current = read_optional_regular(root, Path::new(path), MAX_USER_FILE_BYTES);
        let (Some(bytes), Ok(Some(current))) = (
            read_with_digest(root, &copy_path(path, digest), digest),
            current,
        ) else {
            continue;
        };
        if hive_exclusive_entry(host, &entry) && !fits(path, &bytes, &current) {
            found.push(Found {
                entry,
                bytes,
                in_place: false,
            });
        }
    }
    found
}

/// One found file as a list entry.
pub(super) fn edit(host: UserHost, found: &Found) -> Edit {
    Edit {
        host,
        path: listed_path(host, &found.entry.path),
        original_digest: found.entry.digest.clone(),
        edited_digest: sha256_digest(&found.bytes),
        waiting: true,
        in_place: found.in_place,
        others: Vec::new(),
        earlier: Vec::new(),
    }
}

/// Saves a list that does not read, so it can be written again: a copy, or the object itself
/// when it is no regular file. Returns where it is, or nothing when the list is fine or absent.
pub(super) fn keep_damaged(root: &Dir) -> Result<Option<String>, InstallError> {
    if !unreadable(root) {
        return Ok(None);
    }
    let stamp = new_backup_relative(UserHost::Codex)?;
    let stamp = stamp
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("list");
    let name = format!("user-edits-{stamp}.json");
    match read_optional_regular(root, Path::new(RECORD), MAX_USER_FILE_BYTES) {
        Ok(Some(bytes)) => {
            let target = format!("{}/{name}", record_recovery::FOLDER);
            save(root, Path::new(&target), &bytes)?;
            Ok(Some(target))
        }
        Ok(None) => Ok(None),
        Err(InstallError::Conflict(_)) => {
            record_recovery::move_to_backup(root, Path::new(RECORD), &name).map(Some)
        }
        Err(error) => Err(error),
    }
}

/// Rebuilds a damaged list. The caller holds the setup lock. Every copy and the damaged list
/// are saved before the new list is written, so a run that stops in between starts over.
pub(in crate::user_install) fn heal(
    user_root: &Path,
    root: &Dir,
) -> Result<Option<Rebuilt>, InstallError> {
    // A list that a killed write moved aside goes back first.
    claim_recovery::settle_shared(root)?;
    let (mut ledger, Some(damage)) = read(root) else {
        return Ok(None);
    };
    // Taken once: the copies this repair adds must not make a backup count as proof.
    let saved = copies(root);
    for edit in &ledger.files {
        if let Some(bytes) = user_bytes(root, edit) {
            keep_copy(root, &edit.path, &bytes)?;
        }
    }
    let mut evidences = Vec::new();
    for host in HOSTS {
        let evidence = record_recovery::evidence(user_root, host)?
            .unwrap_or_else(|| Evidence::of_installs(root, host));
        for found in find(root, host, &evidence, &ledger, damage, &saved) {
            let edit = edit(host, &found);
            if known(&ledger, host, &edit.path) {
                continue;
            }
            keep_copy(root, &edit.path, &found.bytes)?;
            if let Some(original) = find_original(root, &found.entry) {
                keep_copy(root, &edit.path, &original)?;
            }
            ledger.files.push(edit);
        }
        evidences.push(evidence);
    }
    if damage == Damage::Missing && ledger.files.is_empty() {
        // Written down, so the copies are not searched again.
        ledger.schema_version = 1;
        save(root, Path::new(RECORD), &json_line(&ledger)?)?;
        return Ok(None);
    }
    let backup = store(root, &mut ledger)?;
    let named = ledger
        .files
        .iter()
        .flat_map(|edit| {
            [&edit.original_digest, &edit.edited_digest]
                .into_iter()
                .chain(&edit.others)
                .chain(&edit.earlier)
        })
        .filter_map(|digest| digest.strip_prefix("sha256:")?.get(..16))
        .collect::<BTreeSet<_>>();
    let other_copies = copies(root)
        .into_iter()
        .filter(|name| !named.contains(&name[..16]))
        .map(|name| format!("{FOLDER}/{name}"))
        .filter(|path| {
            read_optional_regular(root, &PathBuf::from(path), MAX_USER_FILE_BYTES)
                .ok()
                .flatten()
                .is_some_and(|bytes| {
                    let digest = sha256_digest(&bytes);
                    !evidences
                        .iter()
                        .any(|evidence| evidence.shipped_anywhere(&digest))
                })
        })
        .collect();
    Ok(Some(Rebuilt {
        damage,
        backup,
        files: ledger.files.into_iter().map(|edit| edit.path).collect(),
        other_copies,
    }))
}

/// What the rebuild did, in plain words.
pub(crate) fn sentence(rebuilt: &Rebuilt, korean: bool) -> String {
    let (files, copies) = (rebuilt.files.len(), rebuilt.other_copies.len());
    let mut text = if korean {
        format!("망가진 '직접 고친 파일 목록'을 저장된 사본과 설치된 파일로 다시 만들었습니다: {files}개. 고친 내용은 그대로입니다.")
    } else {
        format!("The damaged list of Hive files you changed was rebuilt from the saved copies and the installed files: {files} file(s). Your content was kept.")
    };
    if copies > 0 {
        let line = if korean {
            format!(" 어느 파일의 것인지 알 수 없는 사본 {copies}개는 {FOLDER}에 그대로 있습니다.")
        } else {
            format!(" {copies} saved copies that belong to no listed file stay in {FOLDER}.")
        };
        text.push_str(&line);
    }
    if let Some(backup) = &rebuilt.backup {
        let line = if korean {
            format!(" 망가진 목록: {backup}.")
        } else {
            format!(" The damaged list: {backup}.")
        };
        text.push_str(&line);
    }
    text
}

/// Machine-readable form of the same report.
pub(crate) fn report(rebuilt: &Rebuilt) -> Value {
    let named = |paths: &[String]| json!({"count": paths.len(), "files": paths.iter().take(LISTED).collect::<Vec<_>>()});
    json!({
        "reason": rebuilt.damage.as_str(),
        "backup": rebuilt.backup,
        "kept_as_user_changes": named(&rebuilt.files),
        "other_saved_copies": named(&rebuilt.other_copies),
    })
}
