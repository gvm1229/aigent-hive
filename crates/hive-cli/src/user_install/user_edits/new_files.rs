//! The user's own file where this Hive ships a file for the first time (OV170-357).
//!
//! No install record names such a file, so it is no edit of a Hive file, and the install refused
//! to replace it: the program was new, the hosts stayed old and every retry ended the same way.
//!
//! [`make_room`] copies the file to the folder of the changed files, lists it there as
//! [`super::OWN`] and removes it, so the install writes Hive's file. The user's content then
//! waits to be merged like any other change.

use std::collections::BTreeSet;
use std::path::Path;

use hive_core::sha256_digest;

use super::{
    file_permissions, hive_exclusive_entry, is_managed_ownership, list_edit, load,
    manifest_relative, read_installed_manifest, read_optional_regular, remove_regular_if_exists,
    store, InstallError, UserOwnershipEntry, MAX_USER_FILE_BYTES, OWN,
};
use crate::user_install::{build_desired_user_files, ownership_entries, UserArguments};

/// Files on disk at places that this Hive fills and no install record of the host names.
fn found(arguments: &UserArguments) -> Result<Vec<(UserOwnershipEntry, Vec<u8>)>, InstallError> {
    let (root, host) = (&arguments.root_cap, arguments.host);
    let recorded = read_installed_manifest(root, &manifest_relative(host), host)?
        .map_or_else(Vec::new, |manifest| manifest.entries)
        .into_iter()
        .map(|entry| entry.path)
        .collect::<BTreeSet<_>>();
    let saved = crate::user_setup::resolved_operational_skills(root)
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?;
    let operational = arguments.setup_override.as_ref().or(saved.as_ref());
    let mut found = Vec::new();
    for entry in ownership_entries(&build_desired_user_files(arguments, operational)?.files) {
        if recorded.contains(&entry.path)
            || !is_managed_ownership(&entry.ownership)
            || !hive_exclusive_entry(host, &entry)
        {
            continue;
        }
        if let Some(bytes) =
            read_optional_regular(root, Path::new(&entry.path), MAX_USER_FILE_BYTES)?
        {
            found.push((entry, bytes));
        }
    }
    Ok(found)
}

/// Whether an apply would save such files first. Reads only.
pub(in crate::user_install) fn waiting(arguments: &UserArguments) -> Result<bool, InstallError> {
    found(arguments).map(|found| !found.is_empty())
}

/// Saves and removes them. Every copy and the list are written before the first file goes, so a
/// run that stops in between starts over. Returns whether there was anything to do.
pub(in crate::user_install) fn make_room(arguments: &UserArguments) -> Result<bool, InstallError> {
    let (root, host) = (&arguments.root_cap, arguments.host);
    let found = found(arguments)?;
    if found.is_empty() {
        return Ok(false);
    }
    let mut ledger = load(root);
    for (entry, bytes) in &found {
        // A file that already holds what Hive installs there has nothing to merge.
        if sha256_digest(bytes) != entry.digest {
            let entry = UserOwnershipEntry {
                digest: OWN.to_owned(),
                ..entry.clone()
            };
            list_edit(root, &mut ledger, host, &entry, bytes, true)?;
        }
    }
    store(root, &mut ledger)?;
    for (entry, bytes) in &found {
        let path = Path::new(&entry.path);
        let permissions = file_permissions(root, path)?;
        remove_regular_if_exists(root, path, Some(bytes), Some(permissions))?;
    }
    Ok(true)
}
