//! Files in the knowledge folders that are not Hive knowledge (OV170-361).
//!
//! A person, an editor or a sync tool can leave any file there: a note without the Hive header,
//! a half-written page, a folder in the place of a file. Such an item belongs to the user. It
//! never stops a command: every reader leaves it unchanged where it is, keeps it out of the
//! index and records it here, and the command names it in its result.
//!
//! Only an item in the exact place where Hive must write is moved, unread and as a whole, to
//! [`KEPT_RELATIVE`], which no cleanup removes.

use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::rag::CanonicalClaim;
use crate::store::CLAIMS_RELATIVE;
use crate::{WikiError, WikiPage};

/// Where a user's item goes when Hive needs its place.
pub const KEPT_RELATIVE: &str = ".hive/backups/knowledge-notes";
/// Virus scanners and sync tools hold a file for a moment; wait that long before giving up.
const READ_RETRIES: u32 = 10;
const READ_WAIT: Duration = Duration::from_millis(30);

/// Why an item is not knowledge.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LeftOutReason {
    /// Zero bytes, or a page without text.
    Empty,
    /// No YAML header at the start.
    NoHeader,
    /// The header is cut off, is not valid YAML, or does not fit the content.
    BrokenHeader,
    /// The file name differs from the ID in the header.
    NameMismatch,
    /// Not UTF-8 text.
    NotText,
    /// Above the size limit of one knowledge file.
    TooLarge,
    /// A folder, a link or another object in the place of a file, or the reverse.
    WrongKind,
    /// It looks like a password or another secret.
    LikelySecret,
    /// The system refused to read it.
    Unreadable,
    /// A claim folder of a collection that Hive does not know.
    UnknownCollection,
    /// The same ID exists in another folder.
    DuplicateId,
    /// A file in the source folder that Hive did not store there.
    NotAStoredSource,
}

impl LeftOutReason {
    /// The reason in plain words.
    #[must_use]
    pub const fn text(self, korean: bool) -> &'static str {
        let (ko, en) = match self {
            Self::Empty => ("내용이 비어 있음", "it is empty"),
            Self::NoHeader => (
                "Hive 지식 머리말(---로 감싼 부분)이 없음",
                "it has no Hive knowledge header (the part between --- lines)",
            ),
            Self::BrokenHeader => (
                "머리말이 잘렸거나 틀렸거나 본문과 맞지 않음",
                "its header is cut off, wrong or does not fit the text",
            ),
            Self::NameMismatch => (
                "파일 이름이 머리말의 ID와 다름",
                "its file name differs from the ID in its header",
            ),
            Self::NotText => ("UTF-8 글이 아님", "it is not UTF-8 text"),
            Self::TooLarge => ("파일이 너무 큼", "it is too large"),
            Self::WrongKind => (
                "이 자리에 맞지 않는 종류임(폴더, 링크 또는 파일)",
                "it is the wrong kind of item for this place (a folder, a link or a file)",
            ),
            Self::LikelySecret => (
                "비밀번호 같은 비밀 정보로 보이는 내용이 있음",
                "it seems to hold a password or another secret",
            ),
            Self::Unreadable => ("읽을 수 없음", "it cannot be read"),
            Self::UnknownCollection => (
                "Hive가 모르는 지식 모음의 폴더임",
                "it is a folder of a knowledge collection that Hive does not know",
            ),
            Self::DuplicateId => (
                "같은 ID의 지식이 다른 폴더에 있음",
                "another folder holds knowledge with the same ID",
            ),
            Self::NotAStoredSource => (
                "Hive가 저장한 원본 자료가 아님",
                "it is not a source that Hive stored",
            ),
        };
        if korean {
            ko
        } else {
            en
        }
    }
}

/// One item that is not in the index.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct LeftOutNote {
    /// Path below the user root, or below [`Self::folder`].
    pub path: String,
    /// The attached project or folder it is in; absent for the user root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Why it is not knowledge.
    pub reason: LeftOutReason,
    /// Where it is now, when Hive needed its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
}

thread_local! {
    /// Taken by the command that reports it; one command runs on one thread.
    static LEFT_OUT: RefCell<Vec<LeftOutNote>> = const { RefCell::new(Vec::new()) };
}

/// Items this thread left out of the knowledge since the last call, each once.
#[must_use]
pub fn take_left_out_notes() -> Vec<LeftOutNote> {
    let mut notes = LEFT_OUT.with(RefCell::take);
    notes.sort();
    notes.dedup();
    notes
}

/// Put notes back that were taken only to look at them.
pub fn restore(notes: Vec<LeftOutNote>) {
    notes.into_iter().for_each(record);
}

fn record(note: LeftOutNote) {
    LEFT_OUT.with(|slot| {
        let mut notes = slot.borrow_mut();
        if !notes.contains(&note) {
            notes.push(note);
        }
    });
}

/// Record an item that stays where it is.
pub(crate) fn note(folder: Option<&str>, path: String, reason: LeftOutReason) {
    record(LeftOutNote {
        path,
        folder: folder.map(str::to_owned),
        reason,
        moved_to: None,
    });
}

/// The bytes of one knowledge file. `Ok(None)` means that it is gone since it was listed. A
/// link is never followed.
pub(crate) fn read(
    parent: &Dir,
    name: &OsStr,
    maximum: usize,
) -> Result<Option<Vec<u8>>, LeftOutReason> {
    let mut attempt = 0;
    loop {
        match read_once(parent, name, maximum) {
            Ok(result) => return result.map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error)
                if attempt < READ_RETRIES && error.kind() != io::ErrorKind::PermissionDenied =>
            {
                attempt += 1;
                std::thread::sleep(READ_WAIT);
            }
            Err(_) => return Err(LeftOutReason::Unreadable),
        }
    }
}

fn read_once(
    parent: &Dir,
    name: &OsStr,
    maximum: usize,
) -> io::Result<Result<Vec<u8>, LeftOutReason>> {
    if !parent.symlink_metadata(name)?.is_file() {
        return Ok(Err(LeftOutReason::WrongKind));
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut bytes = Vec::new();
    parent
        .open_with(name, &options)?
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(if bytes.len() > maximum {
        Err(LeftOutReason::TooLarge)
    } else {
        Ok(bytes)
    })
}

/// The text of a knowledge file as its parsers expect it: without a byte order mark and with
/// plain line ends. Editors and Git on Windows change both, and the knowledge stays the same.
pub(crate) fn plain_text(text: &str) -> String {
    text.strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
}

fn header_reason(bytes: &[u8]) -> LeftOutReason {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return LeftOutReason::NotText;
    };
    if text.trim().is_empty() {
        LeftOutReason::Empty
    } else if plain_text(text).starts_with("---\n") {
        LeftOutReason::BrokenHeader
    } else {
        LeftOutReason::NoHeader
    }
}

/// The page in `bytes` when it is one that Hive can index under `locator`.
pub(crate) fn page(bytes: &[u8], locator: &str) -> Result<WikiPage, LeftOutReason> {
    if crate::reject_likely_credentials(bytes).is_err() {
        return Err(LeftOutReason::LikelySecret);
    }
    let page = crate::parse_page_bytes(bytes, locator).map_err(|_| header_reason(bytes))?;
    let stem = Path::new(locator).file_stem().and_then(OsStr::to_str);
    if stem != Some(page.frontmatter.id.as_str()) {
        return Err(LeftOutReason::NameMismatch);
    }
    Ok(page)
}

/// The claim in `bytes` when it is one that Hive can index as `file_name` of `collection_id`.
pub(crate) fn claim(
    bytes: &[u8],
    collection_id: &str,
    file_name: &str,
) -> Result<CanonicalClaim, LeftOutReason> {
    if crate::reject_likely_credentials(bytes).is_err() {
        return Err(LeftOutReason::LikelySecret);
    }
    let locator = format!("{CLAIMS_RELATIVE}/{collection_id}/{file_name}");
    let claim = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| crate::rag::parse_claim_markdown(&locator, text).ok())
        .ok_or_else(|| header_reason(bytes))?;
    if claim.collection_id != collection_id
        || Path::new(file_name).file_stem().and_then(OsStr::to_str) != Some(&claim.claim_id)
    {
        return Err(LeftOutReason::NameMismatch);
    }
    Ok(claim)
}

/// Clear the place of every claim that is about to be written. A readable claim stays for the
/// write to replace; anything else is the user's and moves to [`KEPT_RELATIVE`] first.
pub(crate) fn clear_claim_places<'a>(
    root: &Dir,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), WikiError> {
    for path in paths {
        let Ok(inner) = path.strip_prefix(CLAIMS_RELATIVE) else {
            continue;
        };
        if let Some(blocked) = first_blocked(root, path, u64::MAX)? {
            // The write itself refuses a linked folder.
            if !blocked.linked_folder {
                keep_item(root, &blocked.path, LeftOutReason::WrongKind)?;
            }
            continue;
        }
        let (Some((parent, name)), Some(collection_id)) = (
            crate::capability_parent(root, path, false)?,
            inner.parent().and_then(Path::to_str),
        ) else {
            continue;
        };
        let found = read(&parent, &name, crate::store::MAX_CLAIM_BYTES).and_then(|bytes| {
            bytes.map_or(Ok(()), |bytes| {
                claim(&bytes, collection_id, &name.to_string_lossy()).map(|_| ())
            })
        });
        if let Err(reason) = found {
            keep_item(root, path, reason)?;
        }
    }
    Ok(())
}

/// What sits in the place of something that Hive needs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Blocked {
    /// Path below the user root.
    pub path: PathBuf,
    /// A link in the place of a folder. The user may keep the knowledge behind it, so it is
    /// never moved: that would look like losing all of it.
    pub linked_folder: bool,
}

/// The first part of `file` below `.hive` that cannot be what Hive needs there: a folder on the
/// way, and at the end a plain file of at most `maximum` bytes.
///
/// # Errors
///
/// Returns an error when the folder cannot be inspected.
pub fn first_blocked(root: &Dir, file: &Path, maximum: u64) -> Result<Option<Blocked>, WikiError> {
    let mut path = PathBuf::from(".hive");
    for part in file.components().skip(1) {
        path.push(part);
        let Some((parent, name)) = crate::capability_parent(root, &path, false)? else {
            return Ok(None);
        };
        let found = match parent.symlink_metadata(&name) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(WikiError::Io(format!(
                    "cannot inspect {}: {error}",
                    path.display()
                )))
            }
        };
        let last = path == file;
        let fits = if last {
            found.is_file() && found.len() <= maximum
        } else {
            found.is_dir()
        };
        if !fits {
            return Ok(Some(Blocked {
                path,
                linked_folder: !last && found.file_type().is_symlink(),
            }));
        }
    }
    Ok(None)
}

/// Move the user's item at `relative` out of Hive's way as a whole, without reading it or
/// following a link, and record where it is now.
///
/// # Errors
///
/// Returns an error when the item cannot be moved; it then stays where it was.
pub fn keep_item(
    root: &Dir,
    relative: &Path,
    reason: LeftOutReason,
) -> Result<LeftOutNote, WikiError> {
    let refused = |detail: &dyn std::fmt::Display| {
        WikiError::Conflict(format!("cannot move {}: {detail}", relative.display()))
    };
    let (parent, name) = crate::capability_parent(root, relative, false)?
        .ok_or_else(|| refused(&"its folder is gone"))?;
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut unique = name.clone();
    unique.push(crate::capability_temp_name("kept"));
    let target = Path::new(KEPT_RELATIVE)
        .join(hive_core::workspace::local_date_at(seconds, 0))
        .join(relative.strip_prefix(".hive/knowledge").unwrap_or(relative))
        .with_file_name(unique);
    let (folder, file) = crate::capability_parent(root, &target, true)?
        .ok_or_else(|| refused(&"the backup folder disappeared"))?;
    parent
        .rename(&name, &folder, &file)
        .map_err(|error| refused(&error))?;
    let kept = LeftOutNote {
        path: crate::store::path_to_locator(relative),
        folder: None,
        reason,
        moved_to: Some(crate::store::path_to_locator(&target)),
    };
    record(kept.clone());
    Ok(kept)
}

#[cfg(test)]
#[path = "left_out_tests.rs"]
mod tests;
