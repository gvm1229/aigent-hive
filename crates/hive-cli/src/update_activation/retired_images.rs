//! Old program images of the Windows direct installer that wait for their removal (OV170-393).
//!
//! A program that runs cannot be deleted, but it can be renamed. The ordinary removal of a Hive
//! file renames it into a claim folder first, so for an image it reported a failure and left the
//! image under a name nobody looked for again: the next cleanup saw no image and dropped its
//! record. 0.17.0-test.15 to test.37 left one image that way after an update.
//!
//! [`sweep`] therefore never renames. An image goes in one step, or it stays where it is with its
//! record. It also ends what those versions left: `bin/.hive-user-claim-<64 hex>/claimed.bin`,
//! with or without a record. Nothing else in `bin` is touched, and no link is followed.
use super::direct_replacement::{decode, peek, read, Record, LIMIT, RECORD, RETIRED};
use super::{sha256_digest, MAX_BINARY_BYTES};
use crate::user_install::{claim_name, remove_emptied_dir};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

const BIN: &str = "bin";
const CLAIM: &str = ".hive-user-claim-";
const CLAIMED: &str = "claimed.bin";

const CHANGED: &str = "its content is not the program Hive set aside; Hive leaves it alone";
const FOREIGN: &str = "a link, or it holds something Hive did not put there; Hive leaves it alone";
pub(crate) const UNFINISHED: &str =
    "the last program replacement is not finished; `hive update` finishes it";
const UNINSTALL: &str = "a program removal was cut off here; `hive uninstall` finishes it";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Removed,
    /// Preview only: the next cleanup removes it.
    Removable,
    /// A program still runs from it. A later command removes it once none does.
    Running,
    Kept(&'static str),
}

#[derive(Debug)]
pub(crate) struct Item {
    /// Relative to the install prefix.
    pub(crate) path: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) state: State,
}

/// The replacement that `hive update` may be finishing right now. Its image is never touched here.
enum Unfinished {
    None,
    Image(String),
    Unreadable,
}

fn unfinished(root: &Dir) -> Unfinished {
    match peek(root, Path::new(RECORD), LIMIT) {
        Ok(None) => Unfinished::None,
        Ok(Some(bytes)) => decode(&bytes).map_or(Unfinished::Unreadable, |record| {
            Unfinished::Image(record.backup_name)
        }),
        Err(_) => Unfinished::Unreadable,
    }
}

/// [`sweep`] for the install at `prefix`.
pub(crate) fn sweep_at(prefix: &Path, apply: bool) -> Vec<Item> {
    crate::user_install::open_user_root_for_setup(prefix)
        .map_or_else(|_| Vec::new(), |root| sweep(&root, apply))
}

/// Every retired image and, with `apply`, its removal. Best effort: nothing here can fail an
/// update, and what stays is tried again by the next command.
pub(super) fn sweep(root: &Dir, apply: bool) -> Vec<Item> {
    let mut items = Vec::new();
    let Ok(bin) = root.open_dir_nofollow(BIN) else {
        return items;
    };
    // Listed before the unfinished replacement is read: its record outlives its image, so a
    // folder seen here either belongs to a record that is still there or to no replacement.
    let claims = claim_folders(&bin);
    let unfinished = unfinished(root);
    let mut settled = BTreeSet::new();
    for relative in records(root) {
        let Ok(Some(bytes)) = read(root, &relative, LIMIT) else {
            continue;
        };
        let Ok(record) = decode(&bytes) else {
            continue;
        };
        if matches!(&unfinished, Unfinished::Image(name) if *name == record.backup_name) {
            continue;
        }
        let image = Path::new(BIN).join(&record.backup_name);
        let claim = claim_name(&image);
        let digest = Some(record.before_sha256.as_str());
        let found = [
            (
                image,
                settle(&bin, OsStr::new(&record.backup_name), digest, apply),
            ),
            (
                claimed_path(&claim),
                settle_claim(&bin, &claim, digest, apply),
            ),
        ];
        settled.insert(claim);
        let mut waits = false;
        for (path, result) in found {
            if let Some((bytes, state)) = result {
                waits |= state != State::Removed;
                items.push(Item { path, bytes, state });
            }
        }
        // The record is the proof of what the image was. It goes only after the image.
        if !waits {
            let state = if !apply {
                State::Removable
            } else if remove_record(root, &relative) {
                State::Removed
            } else {
                State::Running
            };
            items.push(Item {
                path: relative,
                bytes: bytes.len() as u64,
                state,
            });
        }
    }
    for claim in claims {
        if settled.contains(&claim) {
            continue;
        }
        let belongs_to = |name: &str| claim == claim_name(&Path::new(BIN).join(name));
        // A program removal takes the program itself away this way. Once a program is in its
        // place again, no removal needs the old copy.
        let removing = |name: &str| belongs_to(name) && bin.symlink_metadata(name).is_err();
        let owner = if removing("hive.exe") || removing("hive") {
            Some(UNINSTALL)
        } else {
            match &unfinished {
                Unfinished::Image(name) if belongs_to(name) => Some(UNFINISHED),
                Unfinished::Unreadable => Some(UNFINISHED),
                _ => None,
            }
        };
        let result = settle_claim(&bin, &claim, None, apply && owner.is_none());
        if let Some((bytes, state)) = result {
            items.push(Item {
                path: claimed_path(&claim),
                bytes,
                state: owner.map_or(state, State::Kept),
            });
        }
    }
    items
}

/// The old program that `record` names, under its own name or the name of a removal that was cut
/// off. Looks only.
pub(super) fn images_of(root: &Dir, record: &Record) -> Vec<Item> {
    let Ok(bin) = root.open_dir_nofollow(BIN) else {
        return Vec::new();
    };
    let image = Path::new(BIN).join(&record.backup_name);
    let claim = claim_name(&image);
    let digest = Some(record.before_sha256.as_str());
    [
        (
            image,
            settle(&bin, OsStr::new(&record.backup_name), digest, false),
        ),
        (
            claimed_path(&claim),
            settle_claim(&bin, &claim, digest, false),
        ),
    ]
    .into_iter()
    .filter_map(|(path, found)| found.map(|(bytes, state)| Item { path, bytes, state }))
    .collect()
}

/// Ends a removal of `relative` that stopped after the rename: the file must not count as gone
/// while its bytes are still there. `digest` is what the file was.
pub(super) fn finish_interrupted_removal(
    root: &Dir,
    relative: &Path,
    digest: &str,
) -> Result<(), String> {
    let mut parent = root.try_clone().map_err(|error| error.to_string())?;
    for part in relative.parent().into_iter().flat_map(Path::components) {
        parent = match parent.open_dir_nofollow(part) {
            Ok(folder) => folder,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.to_string()),
        };
    }
    match settle_claim(&parent, &claim_name(relative), Some(digest), true) {
        None | Some((_, State::Removed)) => Ok(()),
        Some((_, state)) => Err(format!(
            "the removal of {} is not finished: {}",
            relative.display(),
            match state {
                State::Kept(reason) => reason,
                _ => "a running program still uses it",
            }
        )),
    }
}

fn claimed_path(claim: &OsStr) -> PathBuf {
    Path::new(BIN).join(claim).join(CLAIMED)
}

fn records(root: &Dir) -> Vec<PathBuf> {
    let Ok(entries) = root
        .open_dir_nofollow(RETIRED)
        .and_then(|folder| folder.entries())
    else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| Path::new(RETIRED).join(entry.file_name()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        })
        .collect();
    found.sort();
    found
}

fn claim_folders(bin: &Dir) -> Vec<OsString> {
    let Ok(entries) = bin.entries() else {
        return Vec::new();
    };
    let mut found: Vec<OsString> = entries
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| {
            name.to_str()
                .and_then(|name| name.strip_prefix(CLAIM))
                .is_some_and(|digest| {
                    digest.len() == 64
                        && digest
                            .bytes()
                            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                })
        })
        .collect();
    found.sort();
    found
}

/// The image inside a claim folder. The folder goes with it, and only when it holds nothing else.
fn settle_claim(
    parent: &Dir,
    claim: &OsStr,
    digest: Option<&str>,
    apply: bool,
) -> Option<(u64, State)> {
    let folder = match parent.open_dir_nofollow(claim) {
        Ok(folder) => folder,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => return Some((0, State::Kept(FOREIGN))),
    };
    let only_the_image = folder.entries().is_ok_and(|entries| {
        entries
            .into_iter()
            .all(|entry| entry.is_ok_and(|entry| entry.file_name() == OsStr::new(CLAIMED)))
    });
    if !only_the_image {
        return Some((0, State::Kept(FOREIGN)));
    }
    let result = settle(&folder, OsStr::new(CLAIMED), digest, apply);
    drop(folder);
    if apply && matches!(result, None | Some((_, State::Removed))) {
        let _ = remove_emptied_dir(parent, claim);
    }
    result
}

/// One image. `None`: there is none.
fn settle(folder: &Dir, name: &OsStr, digest: Option<&str>, apply: bool) -> Option<(u64, State)> {
    let metadata = match folder.symlink_metadata(name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => return Some((0, State::Running)),
    };
    let bytes = metadata.len();
    if !metadata.is_file() || bytes > MAX_BINARY_BYTES {
        return Some((bytes, State::Kept(FOREIGN)));
    }
    // Asked before the content is read, so waiting for a running program costs nothing.
    let mut options = OpenOptions::new();
    options.write(true).follow(FollowSymlinks::No);
    if folder.open_with(name, &options).is_err() {
        return Some((bytes, State::Running));
    }
    if digest.is_some_and(|expected| content_digest(folder, name).as_deref() != Some(expected)) {
        return Some((bytes, State::Kept(CHANGED)));
    }
    if !apply {
        return Some((bytes, State::Removable));
    }
    match folder.remove_file(name) {
        Ok(()) => Some((bytes, State::Removed)),
        // Another command was faster.
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some((bytes, State::Running)),
    }
}

fn content_digest(folder: &Dir, name: &OsStr) -> Option<String> {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut bytes = Vec::new();
    folder
        .open_with(name, &options)
        .ok()?
        .take(MAX_BINARY_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(sha256_digest(&bytes))
}

fn remove_record(root: &Dir, relative: &Path) -> bool {
    root.open_dir_nofollow(RETIRED)
        .and_then(|folder| folder.remove_file(relative.file_name().unwrap_or_default()))
        .is_ok()
}
