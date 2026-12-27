//! Files that another program has open.
//!
//! Windows refuses to read, replace or delete a file that another program opened without sharing
//! it, or replaces or scans at that moment. Most of these programs let go at once, so the access is
//! tried again for a moment; after that the error names the file.

use std::fmt::Display;
use std::io;
use std::time::Duration;

const PAUSE: Duration = Duration::from_millis(10);
/// A virus scanner may hold a file just written for longer than a Hive reader does.
pub const LONG_ATTEMPTS: u32 = 150;
/// The words of every error for a file that stayed open elsewhere.
pub const HELD: &str = "is open in another program";

/// Run `action` again while Windows refuses it because of another program, `attempts` times at most.
///
/// # Errors
///
/// The error of the last attempt.
pub fn while_busy<T>(attempts: u32, mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 1;
    loop {
        match action() {
            Err(error) if cfg!(windows) && attempt < attempts && is_busy(&error) => {
                attempt += 1;
                std::thread::sleep(PAUSE);
            }
            result => return result,
        }
    }
}

/// `ERROR_SHARING_VIOLATION` (32) and `ERROR_LOCK_VIOLATION` (33) have no stable kind.
fn is_busy(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied || is_held(error)
}

fn is_held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}

/// [`while_busy`] for one file of the user: an access that stays refused names the file.
///
/// # Errors
///
/// The error of the last attempt, with its kind; a refused access also names `path`.
pub fn wait_for<T>(path: impl Display, action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    while_busy(LONG_ATTEMPTS, action).map_err(|error| {
        let message = if is_held(&error) {
            format!("{path} {HELD}: {error}")
        } else if error.kind() == io::ErrorKind::PermissionDenied {
            format!("{path}: {error}")
        } else {
            return error;
        };
        io::Error::new(error.kind(), message)
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt as _;

    #[test]
    fn a_short_hold_is_waited_out_and_a_long_one_names_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("held.md");
        std::fs::write(&file, "text").unwrap();
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file)
                .unwrap()
        };
        let held = open();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        assert_eq!(
            wait_for("held.md", || std::fs::read(&file)).unwrap(),
            b"text"
        );
        release.join().unwrap();

        let _held = open();
        let error = wait_for("held.md", || std::fs::read(&file)).unwrap_err();
        assert!(
            error.to_string().contains(&format!("held.md {HELD}")),
            "{error}"
        );
        let missing = wait_for("gone", || std::fs::read(folder.path().join("gone"))).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }
}
