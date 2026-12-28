//! Where Hive keeps recovery backups (OV170-109).
//!
//! Without a saved choice backups stay in `<home>/hive-backups`, exactly as before. A saved
//! choice is one absolute folder, which may sit on another drive. Every backup path in the
//! product comes from [`BackupLocation`]; no other code spells the folder name.
//!
//! A chosen folder gets the same safety as the user root: an absolute path without `.` or `..`,
//! no symbolic link or junction anywhere on the way, never the user root itself, one of its
//! ancestors, or a folder that Hive or a host manages, and every write is read back.
use super::super::{io_internal, read_optional_regular, InstallError};
use cap_fs_ext::DirExt;
use cap_std::{ambient_authority, fs::Dir};
use std::io;
use std::path::{Component, Path, PathBuf};

/// The default folder name below the user root.
pub(crate) const DEFAULT_DIR: &str = hive_core::workspace::BACKUP_DIR;
/// The saved choice lives in the user setup answers as `backup.location`.
const SETUP: &str = ".hive/config/user-setup.yml";
const SETUP_LIMIT: u64 = 1024 * 1024;
/// Folders below the user root that Hive or a host manages; a backup folder never goes inside.
const MANAGED: &[&str] = &[
    ".hive",
    ".agents",
    ".claude",
    ".codex",
    ".gemini",
    hive_core::workspace::WORKSPACE_DIR,
    DEFAULT_DIR,
];

/// Where backups are written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BackupLocation {
    /// `<home>/hive-backups`.
    Default,
    /// A chosen absolute folder.
    Custom(PathBuf),
}

impl BackupLocation {
    /// The folder as reports show it: `hive-backups` (relative to the user root) or the chosen
    /// absolute path.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Default => DEFAULT_DIR.to_owned(),
            Self::Custom(path) => path.display().to_string(),
        }
    }

    /// The folder on disk.
    pub(crate) fn path(&self, user_root: &Path) -> PathBuf {
        match self {
            Self::Default => user_root.join(DEFAULT_DIR),
            Self::Custom(path) => path.clone(),
        }
    }

    /// One backup inside the folder as reports show it: relative to the user root for the
    /// default folder, absolute otherwise.
    pub(crate) fn entry(&self, name: &str) -> PathBuf {
        match self {
            Self::Default => Path::new(DEFAULT_DIR).join(name),
            Self::Custom(path) => path.join(name),
        }
    }

    /// [`Self::entry`] with `/` separators, as JSON reports show it.
    pub(crate) fn entry_text(&self, name: &str) -> String {
        super::super::portable(&self.entry(name))
    }

    /// Open the folder without following links. `None` when it does not exist and `create` is
    /// false.
    pub(crate) fn open(&self, root: &Dir, create: bool) -> Result<Option<Dir>, InstallError> {
        match self {
            Self::Default => open_default(root, create),
            Self::Custom(path) => open_custom(path, create),
        }
    }

    /// The folder on disk for code that writes with `std::fs`: a chosen folder is checked for
    /// links and created; the default folder is returned as before.
    pub(crate) fn prepare(&self, user_root: &Path) -> Result<PathBuf, String> {
        match self {
            Self::Default => Ok(user_root.join(DEFAULT_DIR)),
            Self::Custom(path) => {
                open_custom(path, true).map_err(|error| error.message().to_owned())?;
                Ok(path.clone())
            }
        }
    }
}

/// The saved location. A missing or unreadable setup file means the default folder, so backups
/// keep working on damaged state (upgrade contract U8).
pub(crate) fn load(root: &Dir) -> Result<BackupLocation, InstallError> {
    let Ok(Some(bytes)) = read_optional_regular(root, Path::new(SETUP), SETUP_LIMIT) else {
        return Ok(BackupLocation::Default);
    };
    let Ok(document) = serde_yaml::from_slice::<serde_yaml::Value>(&bytes) else {
        return Ok(BackupLocation::Default);
    };
    match document
        .get("backup")
        .and_then(|backup| backup.get("location"))
    {
        None | Some(serde_yaml::Value::Null) => Ok(BackupLocation::Default),
        Some(serde_yaml::Value::String(text)) => saved(text),
        Some(_) => Err(InstallError::Conflict(
            "the saved backup folder is not text; nothing was changed".to_owned(),
        )),
    }
}

/// The folder name or path that a preview shows; the default name when the choice cannot be
/// read (the backup itself then reports why it failed).
pub(crate) fn label(root: &Dir) -> String {
    load(root).map_or_else(|_| DEFAULT_DIR.to_owned(), |location| location.label())
}

/// The longest chosen folder, in UTF-8 bytes, that guidance prints in full (OV170-339).
pub(crate) const MAX_GUIDANCE_PATH_BYTES: usize = 64;

/// How guidance names the backup folder in the session workspace rule 1 (OV170-109). The
/// default folder keeps the earlier words exactly. A path over [`MAX_GUIDANCE_PATH_BYTES`] would
/// push the always-read text over its size limit, so the text names the command that shows it.
pub(crate) fn guidance_text(location: &BackupLocation, korean: bool) -> String {
    match location {
        BackupLocation::Default => "`~/hive-backups/`".to_owned(),
        BackupLocation::Custom(path)
            if path.display().to_string().len() > MAX_GUIDANCE_PATH_BYTES =>
        {
            if korean {
                "`~/hive-backups/`(옛 백업)·고른 백업 폴더(확인: `hive storage`)".to_owned()
            } else {
                "`~/hive-backups/` (earlier backups) and the chosen backup folder (see `hive storage`)"
                    .to_owned()
            }
        }
        BackupLocation::Custom(path) if korean => {
            format!("`~/hive-backups/`(옛 백업)·백업 폴더 `{}`", path.display())
        }
        BackupLocation::Custom(path) => format!(
            "`~/hive-backups/` (earlier backups) and the backup folder `{}`",
            path.display()
        ),
    }
}

/// The saved location for a user root path.
pub(crate) fn load_path(user_root: &Path) -> Result<BackupLocation, String> {
    let root =
        super::super::open_user_root(user_root).map_err(|error| error.message().to_owned())?;
    load(&root).map_err(|error| error.message().to_owned())
}

/// A saved value is checked again on every read: a hand edit cannot point backups at a
/// relative path, a `..` path or a Hive state folder.
fn saved(text: &str) -> Result<BackupLocation, InstallError> {
    let path = Path::new(text);
    lexical(path).map_err(|reason| {
        InstallError::Conflict(format!(
            "the saved backup folder {text} is not usable ({reason}); nothing was changed"
        ))
    })?;
    if path
        .components()
        .any(|component| component.as_os_str().eq_ignore_ascii_case(".hive"))
    {
        return Err(InstallError::Conflict(format!(
            "the saved backup folder {text} is inside a .hive folder; nothing was changed"
        )));
    }
    Ok(BackupLocation::Custom(path.to_path_buf()))
}

/// The checks that need no file system: what setup validation and every read apply.
pub(crate) fn check_saved(text: &str) -> Result<(), String> {
    saved(text)
        .map(|_| ())
        .map_err(|error| error.message().to_owned())
}

/// Whether two spellings name the same folder (letter case ignored where the file system
/// ignores it, `/` and `\\` alike, trailing separators ignored).
pub(crate) fn same_folder(left: &Path, right: &Path) -> bool {
    same(&strip_verbatim(left), &strip_verbatim(right))
}

/// An absolute path with a folder name and no `.` or `..` part.
fn lexical(path: &Path) -> Result<(), &'static str> {
    if !path.is_absolute() {
        return Err("it is not an absolute path");
    }
    if path
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return Err("it contains . or ..");
    }
    if path.file_name().is_none() {
        return Err("it is a drive or file system root; choose a folder in it");
    }
    Ok(())
}

/// Check what a person typed and return the folder to save, or `Default` when it is the
/// default folder. Nothing is created.
pub(crate) fn validate_choice(user_root: &Path, text: &str) -> Result<BackupLocation, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("enter an absolute folder path".to_owned());
    }
    let given = Path::new(text);
    lexical(given).map_err(|reason| format!("backup folder {text}: {reason}"))?;
    let given = hive_core::normalize_platform_root(given);
    reject_links(&given).map_err(|error| error.message().to_owned())?;
    let path = canonical_prefix(&given)?;
    let root = user_root.canonicalize().map_err(|error| {
        format!(
            "cannot resolve the user root {}: {error}",
            user_root.display()
        )
    })?;
    let root = strip_verbatim(&hive_core::normalize_platform_root(&root));
    if same(&path, &root.join(DEFAULT_DIR)) {
        return Ok(BackupLocation::Default);
    }
    if same(&path, &root) || within(&root, &path) {
        return Err(format!(
            "backup folder {text} would hold the user root; choose a folder of its own"
        ));
    }
    if let Some(managed) = MANAGED
        .iter()
        .find(|managed| within(&path, &root.join(managed)) || same(&path, &root.join(managed)))
    {
        return Err(format!(
            "backup folder {text} is inside {managed}, which Hive or a host manages; choose another folder"
        ));
    }
    if path
        .components()
        .any(|component| component.as_os_str().eq_ignore_ascii_case(".hive"))
    {
        return Err(format!(
            "backup folder {text} is inside a .hive folder; choose another folder"
        ));
    }
    Ok(BackupLocation::Custom(path))
}

/// Create the chosen folder and prove that a file written there reads back the same.
pub(crate) fn probe_writable(path: &Path) -> Result<(), String> {
    let folder = open_custom(path, true)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| format!("cannot create the backup folder {}", path.display()))?;
    let name = format!(
        ".hive-write-check-{}",
        super::nonce().map_err(|error| error.message().to_owned())?
    );
    let expected = b"hive backup folder check\n";
    let outcome = folder
        .write(&name, expected)
        .and_then(|()| folder.read(&name))
        .map_err(|error| {
            format!(
                "cannot write in the backup folder {}: {error}",
                path.display()
            )
        })
        .and_then(|bytes| {
            if bytes == expected {
                Ok(())
            } else {
                Err(format!(
                    "a file written in the backup folder {} did not read back the same",
                    path.display()
                ))
            }
        });
    let removed = folder.remove_file(&name);
    outcome?;
    removed.map_err(|error| {
        format!(
            "cannot remove the check file in the backup folder {}: {error}",
            path.display()
        )
    })
}

fn open_default(root: &Dir, create: bool) -> Result<Option<Dir>, InstallError> {
    let name = Path::new(DEFAULT_DIR);
    match root.open_dir_nofollow(name) {
        Ok(directory) => Ok(Some(directory)),
        Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
            root.create_dir(name)
                .map_err(|error| io_internal("create", name, error))?;
            root.open_dir_nofollow(name)
                .map(Some)
                .map_err(|error| io_internal("open", name, error))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_internal("open", name, error)),
    }
}

fn open_custom(path: &Path, create: bool) -> Result<Option<Dir>, InstallError> {
    lexical(path).map_err(|reason| {
        InstallError::Conflict(format!(
            "the backup folder {} is not usable ({reason}); nothing was changed",
            path.display()
        ))
    })?;
    reject_links(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
            std::fs::create_dir_all(path).map_err(|error| {
                InstallError::Conflict(format!(
                    "cannot create the backup folder {}; nothing was changed: {error}",
                    path.display()
                ))
            })?;
            // Nothing may have swapped a link in while the folders were made.
            reject_links(path)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(InstallError::Conflict(format!(
                "cannot inspect the backup folder {}; nothing was changed: {error}",
                path.display()
            )))
        }
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(InstallError::Conflict(format!(
            "the backup folder {} has no parent folder",
            path.display()
        )));
    };
    let parent =
        hive_core::dir_open::open_ambient_dir(parent, ambient_authority()).map_err(|error| {
            InstallError::Conflict(format!(
            "cannot open the folder that holds the backup folder {}; nothing was changed: {error}",
            path.display()
        ))
        })?;
    parent.open_dir_nofollow(name).map(Some).map_err(|error| {
        InstallError::Conflict(format!(
            "the backup folder {} must be a folder, not a link; nothing was changed: {error}",
            path.display()
        ))
    })
}

/// Refuse a path when it or any existing folder above it is a symbolic link or a junction.
fn reject_links(path: &Path) -> Result<(), InstallError> {
    for ancestor in path.ancestors() {
        if ancestor.parent().is_none() {
            break;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(InstallError::Conflict(format!(
                    "the backup folder path {} goes through a link or junction at {}; choose a plain folder",
                    path.display(),
                    ancestor.display()
                )))
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(InstallError::Conflict(format!(
                    "the backup folder path {} goes through a file at {}",
                    path.display(),
                    ancestor.display()
                )))
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(InstallError::Conflict(format!(
                    "cannot inspect {} on the backup folder path: {error}",
                    ancestor.display()
                )))
            }
        }
    }
    Ok(())
}

/// The deepest existing folder in its real spelling, followed by the parts that do not exist
/// yet. Links were refused before, so this changes only letter case and prefixes.
fn canonical_prefix(path: &Path) -> Result<PathBuf, String> {
    let mut rest = Vec::new();
    let mut current = path;
    loop {
        match current.canonicalize() {
            Ok(real) => {
                let mut real = strip_verbatim(&hive_core::normalize_platform_root(&real));
                for part in rest.iter().rev() {
                    real.push(part);
                }
                return Ok(real);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
                    return Err(format!(
                        "no part of the backup folder path {} exists",
                        path.display()
                    ));
                };
                rest.push(name.to_os_string());
                current = parent;
            }
            Err(error) => {
                return Err(format!(
                    "cannot resolve the backup folder path {}: {error}",
                    path.display()
                ))
            }
        }
    }
}

/// `\\?\C:\x` to `C:\x`; a UNC path keeps its verbatim form only when it cannot be shortened.
pub(crate) fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    text.strip_prefix(r"\\?\")
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

fn folded(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

fn same(left: &Path, right: &Path) -> bool {
    folded(left) == folded(right)
}

/// Whether `inner` lies below `outer`.
fn within(inner: &Path, outer: &Path) -> bool {
    let (inner, outer) = (folded(inner), folded(outer));
    inner.len() > outer.len() && inner.starts_with(&outer) && inner[outer.len()..].starts_with('/')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn roots() -> (tempfile::TempDir, PathBuf, tempfile::TempDir, PathBuf) {
        let user = tempfile::tempdir().unwrap();
        let user_path = strip_verbatim(&user.path().canonicalize().unwrap());
        let other = tempfile::tempdir().unwrap();
        let other_path = strip_verbatim(&other.path().canonicalize().unwrap());
        (user, user_path, other, other_path)
    }

    fn write_setup(user: &Path, location: &str) {
        fs::create_dir_all(user.join(".hive/config")).unwrap();
        fs::write(
            user.join(SETUP),
            format!("schema_version: 1\nbackup:\n  location: '{location}'\n"),
        )
        .unwrap();
    }

    #[test]
    fn no_saved_choice_keeps_the_default_folder() {
        let (_user, user_path, _other, _) = roots();
        let root = super::super::super::open_user_root(&user_path).unwrap();
        assert_eq!(load(&root).unwrap(), BackupLocation::Default);
        fs::create_dir_all(user_path.join(".hive/config")).unwrap();
        fs::write(user_path.join(SETUP), b"schema_version: 1\n").unwrap();
        assert_eq!(load(&root).unwrap(), BackupLocation::Default);
        // A damaged setup file must not stop a backup.
        fs::write(user_path.join(SETUP), b": : not yaml [").unwrap();
        assert_eq!(load(&root).unwrap(), BackupLocation::Default);
        assert_eq!(BackupLocation::Default.label(), "hive-backups");
        assert_eq!(
            BackupLocation::Default.entry("x"),
            Path::new("hive-backups").join("x")
        );
    }

    #[test]
    fn a_saved_folder_elsewhere_is_read_and_opened() {
        let (_user, user_path, _other, other_path) = roots();
        let target = other_path.join("backups");
        write_setup(&user_path, &target.display().to_string());
        let root = super::super::super::open_user_root(&user_path).unwrap();
        let location = load(&root).unwrap();
        assert_eq!(location, BackupLocation::Custom(target.clone()));
        assert!(location.open(&root, false).unwrap().is_none());
        assert!(location.open(&root, true).unwrap().is_some());
        assert!(target.is_dir());
    }

    #[test]
    fn a_hand_edited_unsafe_value_is_refused() {
        let (_user, user_path, _other, other_path) = roots();
        let root = super::super::super::open_user_root(&user_path).unwrap();
        for bad in [
            "relative/backups".to_owned(),
            other_path
                .join("a")
                .join("..")
                .join("b")
                .display()
                .to_string(),
            other_path.join(".hive").join("b").display().to_string(),
        ] {
            write_setup(&user_path, &bad);
            assert!(load(&root).is_err(), "{bad}");
        }
    }

    #[test]
    fn choices_are_checked_before_saving() {
        let (_user, user_path, _other, other_path) = roots();
        let ok = validate_choice(&user_path, &other_path.join("new").display().to_string());
        assert_eq!(ok, Ok(BackupLocation::Custom(other_path.join("new"))));
        assert_eq!(
            validate_choice(
                &user_path,
                &user_path.join("hive-backups").display().to_string()
            ),
            Ok(BackupLocation::Default)
        );
        for bad in [
            String::new(),
            "relative".to_owned(),
            user_path.display().to_string(),
            user_path.parent().unwrap().display().to_string(),
            user_path.join(".hive").join("b").display().to_string(),
            user_path.join(".claude").display().to_string(),
            user_path
                .join("hive-workspace")
                .join("b")
                .display()
                .to_string(),
            other_path
                .join("x")
                .join("..")
                .join("y")
                .display()
                .to_string(),
        ] {
            assert!(validate_choice(&user_path, &bad).is_err(), "{bad}");
        }
        // A folder of its own below the home folder is fine.
        assert!(
            validate_choice(&user_path, &user_path.join("Backups").display().to_string()).is_ok()
        );
        probe_writable(&other_path.join("new")).unwrap();
        assert_eq!(fs::read_dir(other_path.join("new")).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn links_on_the_way_are_refused() {
        let (_user, user_path, _other, other_path) = roots();
        fs::create_dir_all(other_path.join("real")).unwrap();
        std::os::unix::fs::symlink(other_path.join("real"), other_path.join("link")).unwrap();
        for path in [
            other_path.join("link"),
            other_path.join("link").join("inner"),
        ] {
            assert!(
                validate_choice(&user_path, &path.display().to_string()).is_err(),
                "{}",
                path.display()
            );
            assert!(open_custom(&path, true).is_err());
        }
        assert!(!other_path.join("real").join("inner").exists());
    }

    #[cfg(windows)]
    #[test]
    fn junctions_on_the_way_are_refused() {
        let (_user, user_path, _other, other_path) = roots();
        fs::create_dir_all(other_path.join("real")).unwrap();
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(other_path.join("junction"))
            .arg(other_path.join("real"))
            .output()
            .unwrap();
        assert!(status.status.success());
        for path in [
            other_path.join("junction"),
            other_path.join("junction").join("inner"),
        ] {
            assert!(validate_choice(&user_path, &path.display().to_string()).is_err());
            assert!(open_custom(&path, true).is_err());
        }
        assert!(!other_path.join("real").join("inner").exists());
    }
}
