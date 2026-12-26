//! A file lock that ends the moment its holder gives it back, and the way to open its file.

use std::ffi::OsStr;
use std::fs::{File, TryLockError};
use std::io::{self, ErrorKind};
use std::ops::Deref;

use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};

/// A further turn needs another process to create and remove the file between two calls.
const OPEN_TURNS: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Existing,
    New,
}

/// Open the lock file `name` in `parent`, creating it when missing. Links are not followed.
///
/// Never asks for "create unless it exists" in one call. On macOS that call, made relative to an
/// open folder, fails with "No such file or directory" when another caller creates the same file
/// at that moment: the kernel looks the name up again after losing, but no longer knows the folder
/// (`vn_open_auth` and `namei` in xnu; <https://github.com/golang/go/issues/81246>, OV170-355).
/// Creating exclusively reports the lost race as "already exists", and the file is then opened.
///
/// # Errors
///
/// The system's own error, `NotFound` only when the folder itself is gone.
pub fn open_lock_file(parent: &Dir, name: &OsStr) -> io::Result<File> {
    open_or_create(|how| {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(how == Open::New);
        options.follow(FollowSymlinks::No);
        parent
            .open_with(name, &options)
            .map(cap_std::fs::File::into_std)
    })
}

fn open_or_create<T>(mut open: impl FnMut(Open) -> io::Result<T>) -> io::Result<T> {
    for _ in 0..OPEN_TURNS {
        match open(Open::Existing) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            result => return result,
        }
        match open(Open::New) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            result => return result,
        }
    }
    Err(io::Error::other(
        "other processes kept creating and removing it",
    ))
}

/// An operating-system lock on a file, given back on drop.
///
/// Closing a locked file is not enough. On Linux and macOS the lock (`flock`) belongs to the open
/// file, and a program that another thread starts has a copy of every open file from its `fork`
/// until its `exec` closes them. The copy keeps the lock, so the next taker is refused although
/// nobody works any more (OV170-331, OV170-348). Unlocking ends the lock for every copy.
///
/// A holder that is killed gives nothing back itself; the system then ends the lock with the last
/// copy. On Windows started programs get no copy.
#[derive(Debug)]
pub struct HeldLock(File);

impl HeldLock {
    /// Lock `file` for this holder alone, without waiting.
    ///
    /// # Errors
    ///
    /// `WouldBlock` when another holder has the lock, `Error` when the system cannot lock it.
    pub fn try_exclusive(file: File) -> Result<Self, TryLockError> {
        file.try_lock()?;
        Ok(Self(file))
    }
}

impl Deref for HeldLock {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl Drop for HeldLock {
    fn drop(&mut self) {
        // Should this fail, closing the file still ends the lock with the last copy.
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cap_std::ambient_authority;

    #[test]
    fn everyone_who_opens_a_missing_lock_file_at_once_gets_the_same_file() {
        const OPENERS: usize = 8;
        for round in 0..200 {
            let folder = tempfile::tempdir().unwrap();
            let parent = Dir::open_ambient_dir(folder.path(), ambient_authority()).unwrap();
            let barrier = std::sync::Barrier::new(OPENERS);
            let files: Vec<File> = std::thread::scope(|scope| {
                let openers: Vec<_> = (0..OPENERS)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            open_lock_file(&parent, OsStr::new("lock"))
                        })
                    })
                    .collect();
                openers
                    .into_iter()
                    .map(|opener| opener.join().unwrap())
                    .collect::<io::Result<_>>()
                    .unwrap_or_else(|error| panic!("round {round}: {error}"))
            });
            // One file: a lock through any of them refuses all the others.
            let mut files = files.into_iter();
            let _held = HeldLock::try_exclusive(files.next().unwrap()).unwrap();
            for file in files {
                assert!(matches!(
                    HeldLock::try_exclusive(file),
                    Err(TryLockError::WouldBlock)
                ));
            }
        }
    }

    #[test]
    fn losing_the_creation_opens_the_file_the_winner_made() {
        let mut calls = Vec::new();
        let opened = open_or_create(|how| {
            calls.push(how);
            match calls.len() {
                1 => Err(ErrorKind::NotFound.into()),
                2 => Err(ErrorKind::AlreadyExists.into()),
                _ => Ok("winner's file"),
            }
        });
        assert_eq!(opened.unwrap(), "winner's file");
        assert_eq!(calls, [Open::Existing, Open::New, Open::Existing]);
    }

    #[test]
    fn a_missing_folder_and_endless_removal_end_with_an_error() {
        let mut calls = 0;
        let missing = open_or_create(|_| -> io::Result<()> {
            calls += 1;
            Err(ErrorKind::NotFound.into())
        });
        assert_eq!(missing.unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(calls, 2);
        let removed = open_or_create(|how| -> io::Result<()> {
            Err(match how {
                Open::Existing => ErrorKind::NotFound,
                Open::New => ErrorKind::AlreadyExists,
            }
            .into())
        });
        assert_eq!(removed.unwrap_err().kind(), ErrorKind::Other);
    }

    #[test]
    fn a_released_lock_is_free_while_a_copy_of_its_file_is_open() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let open = || {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(false);
            options.open(&path).unwrap()
        };
        let held = HeldLock::try_exclusive(open()).unwrap();
        let copy = held.try_clone().unwrap();
        assert!(matches!(
            HeldLock::try_exclusive(open()),
            Err(TryLockError::WouldBlock)
        ));
        drop(held);
        HeldLock::try_exclusive(open()).unwrap();
        drop(copy);
    }
}
