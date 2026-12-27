//! File replacements that a killed process, or a second process, left half done after their
//! transaction journal was gone (OV170-328).
//!
//! Every replacement moves the old file into a claim folder beside it (`claimed.bin`), stages the
//! new one there (`replacement.bin`) and then links it into place. While the journal exists,
//! [`super::recover`] finishes or undoes that from the backup. Without a journal nothing owned the
//! folder: the file could stay missing, and every later install refused the host.
//!
//! [`settle`] ends such a replacement from what is on disk. A file that is in place always
//! stays. A missing file comes back when the claim still holds what the install record names, or
//! holds bytes Hive never shipped (the user's own version, which [`super::user_edits`] lists
//! next). Otherwise it stays missing and the install writes its current file. Copies proven to
//! be Hive's are removed; every other byte moves to `.hive/quarantine/`.
//!
//! The caller holds the setup lock, so no claim of a running process is touched.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::sha256_digest;

use super::record_recovery::{self, Evidence};
use super::{
    capability_parent, claim_name, new_backup_relative, pending_host, portable,
    read_installed_manifest, read_optional_regular, remove_emptied_dir, retained_claim_error,
    selected_host, unix_seconds, user_edits, InstallError, UserHost, ANTIGRAVITY_SOURCE_RELATIVE,
    ANTIGRAVITY_STAGE_RELATIVE, MAX_USER_FILE_BYTES,
};
use crate::user_setup::InterfaceLanguage;

const PREFIX: &str = ".hive-user-claim-";
pub(super) const QUARANTINE: &str = ".hive/quarantine";
const OBJECTS: [&str; 3] = ["claimed.bin", "published.bin", "replacement.bin"];
const UPDATE_CHECK: &str = ".hive/runtime/update-check.json";
/// A check saves its record within milliseconds.
const UPDATE_CHECK_IDLE: std::time::Duration = std::time::Duration::from_secs(60);
/// Folders nest no deeper than this in a plugin copy.
const MAX_DEPTH: usize = 12;

/// Marks one finished file operation of a replacement. Tests stop a run here like a killed
/// process; the product does nothing.
#[cfg(not(test))]
#[inline]
pub(super) fn step(_relative: &Path) {}

#[cfg(test)]
thread_local! {
    static STOP: std::cell::RefCell<Option<(String, usize)>> = const { std::cell::RefCell::new(None) };
    static WATCH: std::cell::RefCell<Option<Watcher>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
type Watcher = Box<dyn FnMut(&str)>;

/// Calls `watcher` with the path at every finished file operation of this thread, while the run
/// goes on.
#[cfg(test)]
pub(super) fn watch(watcher: Option<Watcher>) {
    WATCH.set(watcher);
}

/// Stops the run at the given file operation on this path.
#[cfg(test)]
pub(super) fn stop_at(point: Option<(&str, usize)>) {
    STOP.set(point.map(|(path, count)| (path.to_owned(), count)));
}

#[cfg(test)]
pub(super) fn step(relative: &Path) {
    // Taken out while it runs, so file operations of the watcher itself are not watched.
    if let Some(mut watcher) = WATCH.take() {
        watcher(&portable(relative));
        WATCH.set(Some(watcher));
    }
    let stop = STOP.with_borrow_mut(|point| match point {
        Some((path, left)) if *path == portable(relative) => {
            *left = left.saturating_sub(1);
            *left == 0
        }
        _ => false,
    });
    if stop {
        STOP.set(None);
        panic!("killed while writing {}", relative.display());
    }
}

/// One claim folder and the file it belongs to, when that is known.
struct Claim {
    folder: PathBuf,
    name: OsString,
    path: Option<String>,
}

/// What is known about the content of the file a claim belongs to.
#[derive(Default)]
struct Known<'a> {
    /// Only Hive writes this file. Any other file is put back as it was.
    exclusive: bool,
    /// The digest in the install record.
    recorded: Option<&'a str>,
    evidence: Option<&'a Evidence>,
}

/// What [`settle`] did, for the one line it prints.
#[derive(Default)]
struct Outcome {
    settled: usize,
    set_aside: Vec<String>,
}

fn open_folder(root: &Dir, relative: &Path) -> Option<Dir> {
    let (parent, name) = capability_parent(root, relative, false).ok()??;
    parent.open_dir_nofollow(name).ok()
}

fn walk(directory: &Dir, folder: &Path, depth: usize, found: &mut Vec<(PathBuf, OsString)>) {
    let Ok(entries) = directory.entries() else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !directory
            .symlink_metadata(&name)
            .is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        if name.to_string_lossy().starts_with(PREFIX) {
            found.push((folder.to_path_buf(), name));
        } else if depth < MAX_DEPTH {
            if let Ok(child) = directory.open_dir_nofollow(&name) {
                walk(&child, &folder.join(&name), depth + 1, found);
            }
        }
    }
}

/// Hive's own small files that are replaced outside a transaction, whichever host runs.
fn shared_files() -> [&'static str; 8] {
    [
        pending_host::MARKER,
        pending_host::PACKAGES,
        user_edits::RECORD,
        ".hive/install/user-projection.json",
        ".hive/config/user-active-skills.yml",
        ".agents/directives/00-hive-user.md",
        user_edits::host_copies::SEEN,
        user_edits::saved::LIST,
    ]
}

/// Folders where only Hive writes, so every claim folder in them is Hive's.
fn hive_folders(host: UserHost) -> Vec<String> {
    let mut folders = vec![format!(".hive/marketplaces/{}", host.as_str())];
    if host == UserHost::Antigravity {
        folders.push(ANTIGRAVITY_STAGE_RELATIVE.to_owned());
    }
    folders
}

fn exclusive(host: UserHost, path: &str) -> bool {
    path.starts_with(".hive/plugins/")
        || hive_folders(host)
            .iter()
            .any(|folder| Path::new(path).starts_with(folder))
}

/// The install record names a plugin file at its source; the copy Antigravity loads has the same
/// content.
fn recorded_path(path: &str) -> String {
    path.strip_prefix(ANTIGRAVITY_STAGE_RELATIVE)
        .filter(|rest| rest.starts_with('/'))
        .map_or_else(
            || path.to_owned(),
            |rest| format!("{ANTIGRAVITY_SOURCE_RELATIVE}{rest}"),
        )
}

fn recorded(root: &Dir, host: UserHost) -> BTreeMap<String, String> {
    let Ok(Some(manifest)) =
        read_installed_manifest(root, &user_edits::manifest_relative(host), host)
    else {
        return BTreeMap::new();
    };
    manifest
        .entries
        .into_iter()
        .map(|entry| (entry.path, entry.digest))
        .collect()
}

fn claim_at(root: &Dir, path: &str) -> Option<Claim> {
    let relative = Path::new(path);
    let name = claim_name(relative);
    let folder = relative.parent()?.to_path_buf();
    open_folder(root, &folder.join(&name)).map(|_| Claim {
        folder,
        name,
        path: Some(path.to_owned()),
    })
}

/// Every claim folder left for `host`'s files. The install record's own claim belongs to
/// [`record_recovery`].
fn find(root: &Dir, host: UserHost, recorded: &BTreeMap<String, String>) -> Vec<Claim> {
    let mut found = Vec::new();
    for folder in hive_folders(host)
        .iter()
        .map(String::as_str)
        .chain([user_edits::FOLDER])
    {
        if let Some(directory) = open_folder(root, Path::new(folder)) {
            walk(&directory, Path::new(folder), 0, &mut found);
        }
    }
    let mut claims = found
        .into_iter()
        .map(|(folder, name)| Claim {
            folder,
            name,
            path: None,
        })
        .collect::<Vec<_>>();
    for path in recorded
        .keys()
        .map(String::as_str)
        .filter(|path| !exclusive(host, path))
        .chain(shared_files())
    {
        if let Some(claim) = claim_at(root, path) {
            claims.retain(|known| known.name != claim.name);
            claims.push(claim);
        }
    }
    claims
}

/// Whether an interrupted replacement waits for the next apply. Reads only.
pub(super) fn waiting(root: &Dir, host: UserHost) -> bool {
    !find(root, host, &recorded(root, host)).is_empty()
}

/// Puts Hive's own small files back that a killed write moved aside: without its marker, a host
/// an earlier update skipped would be forgotten.
pub(super) fn settle_shared(root: &Dir) -> Result<(), InstallError> {
    let mut outcome = Outcome::default();
    for path in shared_files() {
        if let Some(claim) = claim_at(root, path) {
            settle_claim(root, &Known::default(), &claim, &mut outcome)?;
        }
    }
    settle_update_check(root, &mut outcome);
    Ok(())
}

/// The record of `hive update --check`. That command only looks, so it leaves a cut-off write of
/// its own record to the commands that write (OV170-421). It also takes no setup lock: a folder
/// that changed a moment ago may belong to a check that is saving right now and stays. The record
/// only spaces the checks, so what cannot be ended here never stops an install.
fn settle_update_check(root: &Dir, outcome: &mut Outcome) {
    let Some(claim) = claim_at(root, UPDATE_CHECK) else {
        return;
    };
    let idle = open_folder(root, &claim.folder.join(&claim.name))
        .and_then(|folder| folder.dir_metadata().ok())
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|changed| changed.into_std().elapsed().ok());
    if idle.is_some_and(|idle| idle >= UPDATE_CHECK_IDLE) {
        let _ = settle_claim(root, &Known::default(), &claim, outcome);
    }
}

/// Names the file of each claim folder: the folder name is a digest of the file's path.
fn name_paths(
    root: &Dir,
    host: UserHost,
    evidence: Option<&Evidence>,
    recorded: &BTreeMap<String, String>,
    claims: &mut [Claim],
) {
    if claims.iter().all(|claim| claim.path.is_some()) {
        return;
    }
    let mut paths = recorded.keys().cloned().collect::<Vec<_>>();
    paths.extend(evidence.map(Evidence::paths).into_iter().flatten());
    if host == UserHost::Antigravity {
        let copies = paths
            .iter()
            .filter_map(|path| path.strip_prefix(ANTIGRAVITY_SOURCE_RELATIVE))
            .map(|rest| format!("{ANTIGRAVITY_STAGE_RELATIVE}{rest}"))
            .collect::<Vec<_>>();
        paths.extend(copies);
    }
    for claim in claims.iter() {
        for sibling in user_edits::read_folder(root, &portable(&claim.folder)) {
            paths.push(portable(&claim.folder.join(sibling)));
        }
    }
    let names = paths
        .into_iter()
        .map(|path| (claim_name(Path::new(&path)), path))
        .collect::<BTreeMap<_, _>>();
    for claim in claims.iter_mut().filter(|claim| claim.path.is_none()) {
        claim.path = names.get(&claim.name).cloned();
    }
}

/// Ends every interrupted replacement of `host`'s files. Returns whether there was one.
pub(super) fn settle(user_root: &Path, root: &Dir, host: UserHost) -> Result<bool, InstallError> {
    let recorded = recorded(root, host);
    let mut claims = find(root, host, &recorded);
    if claims.is_empty() {
        return Ok(false);
    }
    // Half of this repair would leave no claim folder, and so no sign that the files and the
    // install record still have to be brought in line.
    pending_host::refuse_while_in_use(user_root, selected_host(host))?;
    let evidence = record_recovery::evidence(user_root, host)?;
    name_paths(root, host, evidence.as_ref(), &recorded, &mut claims);
    let mut outcome = Outcome::default();
    for claim in &claims {
        let path = claim.path.as_deref();
        let exclusive = path.is_some_and(|path| exclusive(host, path));
        let known = Known {
            exclusive,
            recorded: path
                .and_then(|path| recorded.get(&recorded_path(path)))
                .map(String::as_str),
            evidence: evidence.as_ref().filter(|_| exclusive),
        };
        settle_claim(root, &known, claim, &mut outcome)?;
    }
    report(host, &outcome);
    Ok(true)
}

fn settle_claim(
    root: &Dir,
    known: &Known<'_>,
    claim: &Claim,
    outcome: &mut Outcome,
) -> Result<(), InstallError> {
    let locator = claim.folder.join(&claim.name);
    let Some((parent, claim_folder)) = capability_parent(root, &locator, false)? else {
        return Ok(());
    };
    let directory = parent
        .open_dir_nofollow(&claim_folder)
        .map_err(|error| retained_claim_error(&locator, "open interrupted replacement", error))?;
    outcome.settled += 1;
    if let Some(path) = &claim.path {
        let relative = Path::new(path);
        let name = relative.file_name().unwrap_or(OsStr::new(""));
        let evidence_path = recorded_path(path);
        let proven = |digest: &str| {
            known.recorded == Some(digest)
                || known
                    .evidence
                    .is_some_and(|evidence| evidence.proves(&evidence_path, digest))
        };
        // An object that is no readable regular file is not Hive's and moves with the folder.
        let objects = OBJECTS
            .into_iter()
            .filter_map(|object| {
                read_optional_regular(&directory, Path::new(object), MAX_USER_FILE_BYTES)
                    .ok()
                    .flatten()
                    .map(|bytes| (object, sha256_digest(&bytes)))
            })
            .collect::<Vec<_>>();
        if parent.symlink_metadata(name).is_err() {
            let returns = |object: &str, digest: &str| {
                // The file as it was before the replacement started.
                let before = object == "claimed.bin"
                    && (!known.exclusive || (known.recorded.is_some() && !proven(digest)));
                before || known.recorded == Some(digest)
            };
            if let Some((object, _)) = objects
                .iter()
                .find(|(object, digest)| returns(object, digest))
            {
                directory
                    .hard_link(object, &parent, name)
                    .map_err(|error| {
                        retained_claim_error(relative, "restore interrupted file", error)
                    })?;
                step(relative);
            }
        }
        let current = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)
            .ok()
            .flatten()
            .map(|bytes| sha256_digest(&bytes));
        // `claimed.bin` goes last: until then a second run still finds the file as it was.
        for (object, digest) in objects.iter().rev() {
            if current.as_ref() == Some(digest) || proven(digest) {
                directory.remove_file(object).map_err(|error| {
                    retained_claim_error(relative, "clean interrupted replacement", error)
                })?;
                step(relative);
            }
        }
    }
    let empty = directory
        .entries()
        .map_err(|error| retained_claim_error(&locator, "read interrupted replacement", error))?
        .next()
        .is_none();
    drop(directory);
    if empty {
        return remove_emptied_dir(&parent, &claim_folder).map_err(|error| {
            retained_claim_error(&locator, "clean interrupted replacement folder", error)
        });
    }
    outcome.set_aside.push(set_aside(root, &locator)?);
    Ok(())
}

/// Whether this path lies in the folder of a replacement that was cut off.
pub(super) fn in_claim(path: &str) -> bool {
    path.split('/').any(|part| part.starts_with(PREFIX))
}

/// A new quarantine folder for one run; it is created with its first file.
pub(super) fn quarantine_folder(kind: &str) -> Result<PathBuf, InstallError> {
    let date = hive_core::workspace::civil_date(
        i64::try_from(unix_seconds()? / 86_400).unwrap_or(i64::MAX),
    );
    let stamp = new_backup_relative(UserHost::Codex)?;
    let stamp = stamp.file_name().unwrap_or(OsStr::new("interrupted"));
    Ok(Path::new(QUARANTINE).join(date).join(kind).join(stamp))
}

/// Moves what nobody can name to the quarantine, unchanged.
pub(super) fn set_aside(root: &Dir, locator: &Path) -> Result<String, InstallError> {
    let target =
        quarantine_folder("interrupted-install")?.join(locator.parent().unwrap_or(Path::new("")));
    // Without the leading dot, so a person who looks there sees it.
    move_aside(root, locator, &target.join("interrupted-replacement"))
}

pub(super) fn move_aside(
    root: &Dir,
    locator: &Path,
    target: &Path,
) -> Result<String, InstallError> {
    let (from, name) = capability_parent(root, locator, false)?
        .ok_or_else(|| InstallError::Conflict(format!("{} disappeared", locator.display())))?;
    let (to, new_name) = capability_parent(root, target, true)?
        .ok_or_else(|| InstallError::Internal("the quarantine folder disappeared".to_owned()))?;
    from.rename(name, &to, new_name)
        .map_err(|error| retained_claim_error(locator, "set aside interrupted copy", error))?;
    Ok(portable(target))
}

fn report(host: UserHost, outcome: &Outcome) {
    let (host, settled) = (host.as_str(), outcome.settled);
    let korean = crate::human_output::language() == InterfaceLanguage::Ko;
    let kept = outcome.set_aside.join(", ");
    let kept = match (kept.is_empty(), korean) {
        (true, _) => String::new(),
        (false, true) => {
            format!(" Hive가 만든 것인지 알 수 없는 내용은 지우지 않고 옮겨 둠: {kept}")
        }
        (false, false) => {
            format!(" Content Hive could not identify was kept, not deleted: {kept}")
        }
    };
    if korean {
        eprintln!("Aigent Hive: 도중에 끊긴 {host} 설치를 정리함(파일 {settled}개).{kept}");
    } else {
        eprintln!(
            "Aigent Hive: cleaned up an interrupted {host} install ({settled} file(s)).{kept}"
        );
    }
}
