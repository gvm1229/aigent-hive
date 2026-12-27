//! Files that the backup before an update could not copy (OV170-394).
//!
//! A record that Hive derives and this account may not read never stops the update: it moves,
//! unread, to `.hive/quarantine/`, and the update writes a new one. The result names every file
//! that is not in the backup. A user's file without read permission still stops the update.
use super::{portable, set_aside_unread, Dir, InstallError};
use crate::user_setup::InterfaceLanguage;
use crate::ActionResult;
use serde::Serialize;
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Why {
    /// This account has no permission to read a record of Hive.
    NoPermission,
    /// A link or a file over the size limit.
    LinkOrTooLarge,
    /// Its running app holds a host file open.
    InUse,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Skipped {
    pub(crate) path: String,
    pub(crate) reason: Why,
    /// Where the unread file is now, or nothing when it stayed in its place.
    pub(crate) moved_to: Option<String>,
    /// Why the system refused to move it (OV170-423).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) move_error: Option<String>,
}

impl Skipped {
    pub(super) fn new(path: &Path, reason: Why) -> Self {
        Self {
            path: portable(path),
            reason,
            moved_to: None,
            move_error: None,
        }
    }
}

/// Whether the system refused access. A file that another process holds open is a different
/// error ([`crate::user_install::file_locked_or_busy`]) and ends by itself.
fn access_denied(message: &str) -> bool {
    let codes: &[&str] = if cfg!(windows) {
        &["(os error 5)"]
    } else {
        &["(os error 13)", "(os error 1)"]
    };
    codes.iter().any(|code| message.contains(code))
}

/// Whether a regular file was found but may not be read.
pub(super) fn unreadable(error: &InstallError) -> bool {
    matches!(error, InstallError::Internal(_)) && access_denied(error.message())
}

/// The file or folder under the user root that a failure names as closed to this account.
pub(crate) fn denied_path(message: &str) -> Option<String> {
    if !access_denied(message) {
        return None;
    }
    ["inspect", "open", "list", "read", "set aside"]
        .iter()
        .find_map(|operation| {
            let start = format!("cannot {operation} user installation path ");
            let (_, rest) = message.split_once(&start)?;
            Some(rest.split_once(": ")?.0.replace('\\', "/"))
        })
        .filter(|path| path.starts_with('.'))
}

/// Moves every record that may not be read out of the way. One that cannot be moved stays.
pub(super) fn set_aside(root: &Dir, skipped: &mut [Skipped]) {
    for file in skipped
        .iter_mut()
        .filter(|file| file.reason == Why::NoPermission)
    {
        match set_aside_unread(root, Path::new(&file.path)) {
            Ok(target) => file.moved_to = target.map(|target| portable(&target)),
            Err(error) => file.move_error = Some(error.message().to_owned()),
        }
    }
}

fn sentence(skipped: &[Skipped], korean: bool) -> String {
    let named = |wanted: fn(&Skipped) -> bool| {
        skipped
            .iter()
            .filter(|file| wanted(file))
            .map(|file| match &file.moved_to {
                Some(target) => format!("{} → {target}", file.path),
                None => file.path.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let moved = named(|file| file.moved_to.is_some());
    let stayed = named(|file| file.reason == Why::NoPermission && file.moved_to.is_none());
    let linked = named(|file| file.reason == Why::LinkOrTooLarge);
    let busy = named(|file| file.reason == Why::InUse);
    let parts = if korean {
        [
            (
                moved,
                "읽을 권한이 없는 Hive 기록이라 읽지 않고 격리 폴더로 옮김",
            ),
            (
                stayed,
                "읽을 권한이 없는 Hive 기록이며 옮길 수도 없어 제자리에 둠",
            ),
            (linked, "링크이거나 너무 큰 파일"),
            (busy, "다른 앱이 사용 중인 파일"),
        ]
    } else {
        [
            (
                moved,
                "Hive records this account may not read, moved unread to the quarantine folder",
            ),
            (
                stayed,
                "Hive records this account may neither read nor move, left in place",
            ),
            (linked, "links or files that are too large"),
            (busy, "files another app is using"),
        ]
    };
    let list = parts
        .iter()
        .filter(|(files, _)| !files.is_empty())
        .map(|(files, why)| format!("{why}: {files}"))
        .collect::<Vec<_>>()
        .join("; ");
    if korean {
        format!("갱신 전 백업에 넣지 못한 파일이 있습니다. {list}.")
    } else {
        format!("The backup made before this update does not hold every file. {list}.")
    }
}

/// Names the files that are not in the backup, in the message and as data.
pub(crate) fn attach(skipped: &[Skipped], language: InterfaceLanguage, result: &mut ActionResult) {
    if skipped.is_empty() {
        return;
    }
    if !result.message.ends_with(['.', '!', '?']) {
        result.message.push('.');
    }
    result.message.push(' ');
    result
        .message
        .push_str(&sentence(skipped, language == InterfaceLanguage::Ko));
    result.data.get_or_insert_with(|| json!({}))["backup_skipped"] = json!(skipped);
}

/// Takes the permission to read a file away for one test and gives it back when dropped, so the
/// temporary folder can be deleted.
#[cfg(test)]
pub(crate) struct NoRead(std::path::PathBuf);

#[cfg(test)]
impl NoRead {
    /// Nothing when this account reads the file anyway, as root does on Unix.
    pub(crate) fn new(path: &Path) -> Option<Self> {
        let guard = Self(path.to_path_buf());
        guard.set(true);
        assert!(path.symlink_metadata().is_ok(), "{}", path.display());
        if std::fs::read(path).is_ok() {
            let system = std::env::consts::OS;
            assert_ne!(system, "windows", "the deny entry had no effect");
            eprintln!("skipped: this account (root) reads a file without permission");
            return None;
        }
        Some(guard)
    }

    #[cfg(windows)]
    fn set(&self, denied: bool) {
        // `*S-1-1-0` is Everyone on every display language; RD is the right to read the data.
        let entry: &[&str] = if denied {
            &["/deny", "*S-1-1-0:(RD)"]
        } else {
            &["/remove:d", "*S-1-1-0"]
        };
        let output = std::process::Command::new("icacls")
            .arg(&self.0)
            .args(entry)
            .output()
            .expect("icacls");
        assert!(output.status.success(), "{output:?}");
    }

    #[cfg(unix)]
    fn set(&self, denied: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if denied { 0o000 } else { 0o600 };
        std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }

    /// Gives the permission back at the place the file was moved to.
    pub(crate) fn moved_to(&mut self, path: std::path::PathBuf) {
        self.0 = path;
    }
}

#[cfg(test)]
impl Drop for NoRead {
    fn drop(&mut self) {
        if self.0.exists() && !std::thread::panicking() {
            self.set(false);
        } else if self.0.exists() {
            // A second panic would abort: restore without asserting.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.set(false)));
        }
    }
}
