//! Rebuilds a damaged or missing `.hive/install/user-projection.json` (OV170-325).
//!
//! The record names the Hive originals of `.agents/directives/00-hive-user.md`, the active Skill
//! list and the Skills under `.agents/skills/`. Without it an update cannot tell Hive's bytes
//! from the user's. It is derived state, so a damaged one never stops a command: the original of
//! every file on disk is found again, and the ordinary three-way merge does the rest. A file
//! that nothing proves to be Hive's keeps its content.
use super::{
    directive_text, parse_projection_manifest, portable, render_user_directive,
    resolved_operational_skills, user_projection_files_with_local_skills,
    valid_user_projection_path, AppliedProjection, SetupError, UserProjectionBaseEntry,
    UserProjectionEntry, UserProjectionManifest, UserSetupConfig, DAMAGED_DERIVED,
    MAX_USER_SETUP_BYTES, USER_PROJECTION_MANIFEST_RELATIVE,
};
use crate::user_install::{self, backup};
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const DIRECTIVE: &str = ".agents/directives/00-hive-user.md";
/// Report reason for a record that is gone although its files are there.
pub(super) const MISSING: &str = "missing-record-rebuilt";
/// Report reason for a record of 0.7.0, or of an early 0.9.0 test, which names digests only.
pub(super) const OLDER: &str = "older-record-converted";

/// The record as this run uses it.
#[derive(Default)]
pub(super) struct Prior {
    /// The bytes on disk, when they can be read.
    pub(super) bytes: Option<Vec<u8>>,
    pub(super) manifest: Option<UserProjectionManifest>,
    /// Why the record was rebuilt, for the report.
    pub(super) damage: Option<&'static str>,
}

/// Reads the record, or rebuilds it in memory from the files on disk. Writes nothing. A record
/// of a newer Hive is refused, not taken over.
pub(super) fn read(
    root: &Dir,
    config: &UserSetupConfig,
    skills: &[String],
    files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<Prior, SetupError> {
    let relative = Path::new(USER_PROJECTION_MANIFEST_RELATIVE);
    let (bytes, damage) =
        match user_install::read_user_setup_file(root, relative, MAX_USER_SETUP_BYTES) {
            Ok(Some(bytes)) => match parse_projection_manifest(&bytes) {
                Ok(manifest) if manifest.schema_version == 1 => {
                    if user_install::record_recovery::from_newer_hive(&bytes) {
                        return Err(SetupError::Conflict(
                            "a newer Hive wrote the user projection record".to_owned(),
                        ));
                    }
                    return Ok(Prior {
                        manifest: rebuild(root, config, skills, files, Some(&manifest))?,
                        bytes: Some(bytes),
                        damage: Some(OLDER),
                    });
                }
                Ok(manifest) => {
                    return Ok(Prior {
                        bytes: Some(bytes),
                        manifest: Some(manifest),
                        damage: None,
                    })
                }
                Err(error) if user_install::record_recovery::from_newer_hive(&bytes) => {
                    return Err(error)
                }
                Err(_) => (Some(bytes), DAMAGED_DERIVED),
            },
            Ok(None) => (None, MISSING),
            // A folder, a link, an oversized or a locked file: applying sets it aside.
            Err(_) => (None, DAMAGED_DERIVED),
        };
    let manifest = rebuild(root, config, skills, files, None)?;
    if manifest.is_none() && damage == MISSING {
        return Ok(Prior::default());
    }
    Ok(Prior {
        bytes,
        manifest,
        damage: Some(damage),
    })
}

/// The record that names the Hive original of every file on disk, or nothing without files.
/// `older` is a readable record that names what Hive wrote by digest only. The settings it was
/// made from are not needed, so it does not matter that they changed since (OV170-344): a file
/// that still has its digest is Hive's, and a Skill that is gone was deleted by the user.
fn rebuild(
    root: &Dir,
    config: &UserSetupConfig,
    skills: &[String],
    files: &BTreeMap<PathBuf, Vec<u8>>,
    older: Option<&UserProjectionManifest>,
) -> Result<Option<UserProjectionManifest>, SetupError> {
    let recorded = older
        .into_iter()
        .flat_map(|record| &record.entries)
        .map(|entry| (PathBuf::from(&entry.path), entry.digest.as_str()))
        .collect::<BTreeMap<_, _>>();
    // Skills that an earlier release wrote here count too: this Hive may no longer ship them.
    let mut paths = files.keys().cloned().collect::<BTreeSet<_>>();
    paths.extend(user_projection_files_with_local_skills(config, skills, true)?.into_keys());
    paths.extend(user_install::historical_user_skill_paths());
    paths.extend(recorded.keys().cloned());
    paths.retain(|path| valid_user_projection_path(path));

    let mut originals = BTreeMap::new();
    for path in paths {
        let Some(local) = user_install::read_user_setup_file(root, &path, MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?
        else {
            if recorded.contains_key(&path) && path.starts_with(".agents/skills/") {
                if let Some(content) = files
                    .get(&path)
                    .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
                {
                    originals.insert(portable(&path), content);
                }
            }
            continue;
        };
        let desired = files.get(&path);
        let proven = desired == Some(&local)
            || recorded.get(&path) == Some(&sha256_digest(&local).as_str())
            || user_install::authentic_historical_user_skill(
                env!("CARGO_PKG_VERSION"),
                &path,
                &local,
            );
        let original = if proven {
            Some(local)
        } else if path == Path::new(DIRECTIVE) {
            Some(directive_original(root, local, desired))
        } else {
            // Not Hive's bytes: compared with this Hive's content, all of it is the user's.
            desired.cloned()
        };
        if let Some(content) = original.and_then(|bytes| String::from_utf8(bytes).ok()) {
            originals.insert(portable(&path), content);
        }
    }
    if originals.is_empty() {
        return Ok(None);
    }
    let (entries, base_entries) = originals
        .into_iter()
        .map(|(path, content)| {
            let digest = sha256_digest(content.as_bytes());
            (
                UserProjectionEntry {
                    path: path.clone(),
                    digest: digest.clone(),
                },
                UserProjectionBaseEntry {
                    path,
                    digest,
                    content,
                },
            )
        })
        .unzip();
    Ok(Some(UserProjectionManifest {
        schema_version: 2,
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        package_version: Some(env!("HIVE_PACKAGE_VERSION").to_owned()),
        setup_digest: sha256_digest(b""),
        entries,
        base_entries,
    }))
}

/// The Hive text behind a directive that differs from the new one: the text for the saved
/// settings, an original named by a record in Hive's own backups, else the newest such original.
/// Without any of them the whole file counts as the user's.
fn directive_original(root: &Dir, local: Vec<u8>, desired: Option<&Vec<u8>>) -> Vec<u8> {
    if resolved_operational_skills(root)
        .ok()
        .flatten()
        .is_some_and(|(saved, skills)| render_user_directive(&saved, &skills) == local)
    {
        return local;
    }
    let known = backup::saved_copies(root, Path::new(USER_PROJECTION_MANIFEST_RELATIVE))
        .iter()
        .filter_map(|bytes| parse_projection_manifest(bytes).ok())
        .filter_map(|record| {
            record
                .base_entries
                .into_iter()
                .find(|entry| entry.path == DIRECTIVE)
                .map(|entry| entry.content.into_bytes())
        })
        .collect::<Vec<_>>();
    if known.contains(&local) {
        return local;
    }
    known
        .into_iter()
        .next()
        .or_else(|| desired.cloned())
        .unwrap_or(local)
}

/// Before the first write: keeps a copy of every damaged file the plan replaces, and names it in
/// the report.
pub(super) fn keep_damaged(root: &Dir, planned: &mut AppliedProjection) -> Result<(), SetupError> {
    set_aside_unreadable(root).map_err(SetupError::Conflict)?;
    for report in &mut planned.reports {
        if report.reason.as_deref() == Some(directive_text::REWRITTEN) {
            let kept = backup::keep_user_file(root, Path::new(&report.path))
                .map_err(SetupError::Conflict)?;
            if let Some(kept) = kept {
                report.reason = Some(format!("{}: backup {kept}", directive_text::REWRITTEN));
            }
            continue;
        }
        if report.reason.as_deref() != Some(DAMAGED_DERIVED)
            || !planned
                .changes
                .iter()
                .any(|change| change.path == Path::new(&report.path))
        {
            continue;
        }
        let kept = backup::keep_damaged_copy(
            root,
            Path::new(&report.path),
            "document",
            "the file does not hold what Hive wrote",
        )
        .map_err(SetupError::Conflict)?;
        if let Some(kept) = kept {
            report.reason = Some(format!(
                "{DAMAGED_DERIVED}: backup {}, copy {}",
                kept.backup, kept.moved_to
            ));
        }
    }
    Ok(())
}

/// Moves a record that cannot be read as a file to `.hive/quarantine/`, so a new one fits.
pub(crate) fn set_aside_unreadable(root: &Dir) -> Result<(), String> {
    let relative = Path::new(USER_PROJECTION_MANIFEST_RELATIVE);
    if user_install::read_user_setup_file(root, relative, MAX_USER_SETUP_BYTES).is_ok() {
        return Ok(());
    }
    backup::set_aside(root, relative)
}

#[cfg(test)]
mod tests;
