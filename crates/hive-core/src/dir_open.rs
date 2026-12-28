//! Open a directory capability, also where Windows lets this process list it but no more (OV170-449).
//!
//! `cap-std` opens a Windows directory with `GENERIC_READ`, which includes the rights to read its
//! permissions and extended attributes. A host sandbox may grant only listing on the user folder,
//! so the ordinary open is refused there although every file below is readable. Only then the
//! folder is opened again for listing and attributes alone. Such a handle cannot write, rename or
//! delete, and macOS and Linux always take the ordinary open.

use cap_std::fs::Dir;
use cap_std::AmbientAuthority;
use std::io;
use std::path::Path;

/// `Dir::open_ambient_dir`, with the narrow Windows retry.
///
/// # Errors
/// Returns the error of the ordinary open when the directory cannot be opened.
pub fn open_ambient_dir(path: impl AsRef<Path>, authority: AmbientAuthority) -> io::Result<Dir> {
    let path = path.as_ref();
    #[cfg(not(windows))]
    {
        Dir::open_ambient_dir(path, authority)
    }
    #[cfg(windows)]
    {
        Dir::open_ambient_dir(path, authority)
            .or_else(|refusal| windows::retry(refusal, || windows::ambient(path)))
    }
}

/// `Dir::open_dir_nofollow`, with the narrow Windows retry. A link is refused either way.
///
/// # Errors
/// Returns the error of the ordinary open when `name` is a link, no directory, or cannot be opened.
pub fn open_dir_nofollow(parent: &Dir, name: impl AsRef<Path>) -> io::Result<Dir> {
    use cap_fs_ext::DirExt as _;

    let name = name.as_ref();
    #[cfg(not(windows))]
    {
        parent.open_dir_nofollow(name)
    }
    #[cfg(windows)]
    {
        parent
            .open_dir_nofollow(name)
            .or_else(|refusal| windows::retry(refusal, || windows::nofollow(parent, name)))
    }
}

#[cfg(windows)]
mod windows {
    use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt as _};
    use cap_std::fs::{Dir, OpenOptions, OpenOptionsExt as _};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::Path;

    const ERROR_ACCESS_DENIED: i32 = 5;
    /// `FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE`.
    const LIST_ONLY: u32 = 0x0001 | 0x0080 | 0x0010_0000;
    /// `FILE_SHARE_READ | FILE_SHARE_WRITE`: like `cap-std`, nobody may rename or delete the
    /// directory while it is held.
    const SHARE: u32 = 0x0001 | 0x0002;
    /// `FILE_FLAG_BACKUP_SEMANTICS`, which opening a directory needs.
    const DIRECTORY: u32 = 0x0200_0000;

    /// Run `narrow` after a refused open; any failure reports the first refusal.
    pub(super) fn retry(
        refusal: io::Error,
        narrow: impl FnOnce() -> io::Result<Dir>,
    ) -> io::Result<Dir> {
        if refusal.raw_os_error() != Some(ERROR_ACCESS_DENIED) {
            return Err(refusal);
        }
        narrow().map_err(|_| refusal)
    }

    pub(super) fn ambient(path: &Path) -> io::Result<Dir> {
        let file = std::fs::OpenOptions::new()
            .access_mode(LIST_ONLY)
            .share_mode(SHARE)
            .custom_flags(DIRECTORY)
            .open(path)?;
        directory(file)
    }

    pub(super) fn nofollow(parent: &Dir, name: &Path) -> io::Result<Dir> {
        let mut options = OpenOptions::new();
        options
            .access_mode(LIST_ONLY)
            .share_mode(SHARE)
            .custom_flags(DIRECTORY)
            .follow(FollowSymlinks::No);
        directory(parent.open_with(name, &options)?.into_std())
    }

    fn directory(file: std::fs::File) -> io::Result<Dir> {
        if !file.metadata()?.is_dir() {
            return Err(io::Error::from(io::ErrorKind::NotADirectory));
        }
        Ok(Dir::from_std_file(file))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// The retry itself, which an ordinary folder never reaches.
    #[test]
    fn the_narrow_open_refuses_a_link_and_a_file_and_cannot_rename() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir(root.path().join("real")).expect("folder");
        std::fs::write(root.path().join("file"), b"x").expect("file");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(root.path().join("junction"))
            .arg(root.path().join("real"))
            .stdout(std::process::Stdio::null())
            .status()
            .expect("mklink runs");
        assert!(made.success(), "mklink /J");
        let parent = open_ambient_dir(root.path(), cap_std::ambient_authority()).expect("parent");

        assert!(windows::nofollow(&parent, Path::new("junction")).is_err());
        assert!(windows::nofollow(&parent, Path::new("file")).is_err());
        let held = windows::nofollow(&parent, Path::new("real")).expect("folder");
        std::fs::write(root.path().join("real/below"), b"y").expect("below");
        assert_eq!(held.read("below").expect("read"), b"y");
        assert_eq!(held.entries().expect("list").count(), 1);
        // Held like `cap-std` holds it: nobody moves the folder away meanwhile.
        assert!(std::fs::rename(root.path().join("real"), root.path().join("moved")).is_err());
        drop(held);
        std::fs::remove_dir(root.path().join("junction")).expect("junction only");
    }

    #[test]
    fn only_a_refused_open_is_retried() {
        let missing = io::Error::from(io::ErrorKind::NotFound);
        let retried = windows::retry(missing, || panic!("retried"));
        assert_eq!(
            retried.err().map(|error| error.kind()),
            Some(io::ErrorKind::NotFound)
        );
    }
}
