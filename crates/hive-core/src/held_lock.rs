//! A file lock that ends the moment its holder gives it back.

use std::fs::{File, TryLockError};
use std::ops::Deref;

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
