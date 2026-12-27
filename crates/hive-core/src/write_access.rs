//! Tell a folder this process may not write from a lock another process holds (OV170-396).
//!
//! A host sandbox may let a session read `~/.hive` and refuse every write there. A command that
//! only answers a question then reads without its lock, and names what it could not refresh.

use std::cell::RefCell;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// What the user can do about a refused write.
pub const NEXT_STEP: &str = "Hive may read its data folder but not change it here. If this session runs in a sandbox, run this command outside it or let the sandbox write to that folder; otherwise check the folder's permissions";

static COUNTER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// One command runs on one thread; its result takes the list when it is printed.
    static SKIPPED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Whether the system refused the operation, as macOS (1), Linux (13, 30) and Windows (5) do.
#[must_use]
pub fn is_refusal(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
    )
}

/// Why this process may not create a file in the existing `folder`, or `None` when it may.
///
/// Only trying tells: permission bits do not show a sandbox. The file name is new, so Windows
/// answering "access denied" cannot mean a lock file that is just being deleted.
#[must_use]
pub fn refusal(folder: &Path) -> Option<io::Error> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = folder.join(format!(
        ".hive-write-check-{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&path);
            None
        }
        Err(error) => is_refusal(&error).then_some(error),
    }
}

/// Remember something this command answered without refreshing it.
pub fn note_skipped(what: &'static str) {
    SKIPPED.with(|slot| {
        let mut slot = slot.borrow_mut();
        if !slot.contains(&what) {
            slot.push(what);
        }
    });
}

/// Everything noted since the last call.
#[must_use]
pub fn take_skipped() -> Vec<&'static str> {
    SKIPPED.with(RefCell::take)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_writable_or_missing_folder_is_no_refusal_and_keeps_no_file() {
        let folder = tempfile::tempdir().unwrap();
        assert!(refusal(folder.path()).is_none());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        assert!(refusal(&folder.path().join("absent")).is_none());
    }

    #[test]
    fn a_skipped_refresh_is_named_once() {
        note_skipped("a");
        note_skipped("b");
        note_skipped("a");
        assert_eq!(take_skipped(), ["a", "b"]);
        assert_eq!(take_skipped(), Vec::<&str>::new());
    }
}
