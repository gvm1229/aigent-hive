//! Files that the backup before an update could not copy (OV170-394).
//!
//! A record that Hive derives and this account may not read never stops the update: it moves,
//! unread, to `.hive/quarantine/`, and the update writes a new one. The result names every file
//! that is not in the backup. A user's file without read permission still stops the update.
//!
//! A record that cannot be moved either stays as it is (OV170-423). The update goes on without
//! the few it does not need ([`OPTIONAL`]) and stops before any change for every other one.
use super::{portable, read_optional_regular, set_aside_unread, Dir, InstallError, FILE_LIMIT};
use crate::user_setup::InterfaceLanguage;
use crate::ActionResult;
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Hive's guide page. Hive writes it again when it is missing.
pub(crate) const DISCORD_GUIDE: &str = ".hive/guides/discord-usage-notifications.html";

/// Records that an update neither needs to read nor has to replace.
const OPTIONAL: &[&str] = &[
    DISCORD_GUIDE,
    ".hive/config/project-base.json",
    ".hive/config/update-state.json",
];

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
pub(crate) fn access_denied(message: &str) -> bool {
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

/// Whether `relative` is the guide and this account may not read it.
pub(in crate::user_install) fn closed_guide(root: &Dir, relative: &Path) -> bool {
    relative == Path::new(DISCORD_GUIDE)
        && read_optional_regular(root, relative, FILE_LIMIT).is_err_and(|error| unreadable(&error))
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

/// What a command says when it stopped at [`denied_path`] (OV170-446).
pub(crate) fn stopped_line(path: &str, cause: &str, korean: bool) -> String {
    let untouched = cause.contains("nothing was changed");
    if korean {
        let tail = if untouched {
            " 바꾼 것은 없습니다."
        } else {
            ""
        };
        format!("사용자 폴더의 {path}을(를) 이 계정이 쓸 권한이 없어 멈췄습니다.{tail}")
    } else {
        let tail = if untouched {
            " Nothing was changed."
        } else {
            ""
        };
        format!("Stopped: this account may not use {path} in the user folder.{tail}")
    }
}

/// The commands that show and give back the permission on `path` under the user root. Hive
/// itself never changes a permission, so whoever reads this runs them.
pub(crate) fn permission_step(user_root: &Path, path: &str, korean: bool) -> String {
    let full = path
        .split('/')
        .fold(user_root.to_path_buf(), |full, part| full.join(part));
    let text = full.display().to_string();
    let (check, grant) = if cfg!(windows) {
        (
            format!("icacls \"{text}\""),
            format!("icacls \"{text}\" /reset"),
        )
    } else {
        let quoted = format!("'{}'", text.replace('\'', "'\\''"));
        let rights = if full.is_dir() { "u+rwx" } else { "u+rw" };
        (
            format!("ls -ld {quoted}"),
            format!("chmod {rights} {quoted}"),
        )
    };
    if korean {
        format!("사용자 폴더의 {path}에 이 계정의 읽기·쓰기 권한을 주기(그 파일이 든 폴더 포함). Hive는 권한을 바꾸지 않음. `{check}`로 확인하고 `{grant}`로 복구")
    } else {
        format!("give this account permission to read and write {path} in the user folder, and the folder it is in; Hive does not change permissions. Check with `{check}` and restore it with `{grant}`")
    }
}

/// Gives a failure that names a closed file its message and next step, where the command has
/// none of its own, and names the old records a command went past (OV170-446).
pub(crate) fn explain(user_root: Option<&Path>, unread: &[String], result: &mut ActionResult) {
    let korean = result.data.as_ref().map_or_else(
        || crate::human_output::language() == InterfaceLanguage::Ko,
        |data| match data["interface_language"].as_str() {
            Some(language) => language == "ko",
            None => crate::human_output::language() == InterfaceLanguage::Ko,
        },
    );
    if !unread.is_empty() {
        let files = unread.join(", ");
        if !result.message.ends_with(['.', '!', '?']) {
            result.message.push('.');
        }
        result.message.push(' ');
        let line = if korean {
            format!("읽을 권한이 없는 옛 설정 기록은 필요하지 않아 그대로 둠: {files}.")
        } else {
            format!("Old setup records this account may not read are not needed and were left as they are: {files}.")
        };
        result.message.push_str(&line);
        result.data.get_or_insert_with(|| json!({}))["unread_records"] = json!(unread);
    }
    if result.exit_code == 0 || result.next_action.is_some() {
        return;
    }
    let cause = result
        .data
        .as_ref()
        .and_then(|data| data["diagnostic"]["original_message"].as_str())
        .unwrap_or(&result.message)
        .to_owned();
    let (Some(root), Some(path)) = (user_root, denied_path(&cause)) else {
        return;
    };
    // A user folder that takes no write at all is a sandbox, which has its own next step.
    if crate::unwritable::refusal(root).is_some() {
        return;
    }
    if result.message == cause {
        result.message = stopped_line(&path, &cause, korean);
        result.data.get_or_insert_with(|| json!({}))["diagnostic"] =
            json!({"original_message": cause});
    }
    let step = permission_step(root, &path, korean);
    result.next_action = Some(if korean {
        format!("{step}. 그다음 같은 명령 다시 실행")
    } else {
        format!("{step}. Then run the same command again")
    });
}

/// Moves every record that may not be read out of the way. One that cannot be moved stays. When
/// the update needs that one, the others go back, so the refusal changed nothing.
pub(super) fn set_aside(root: &Dir, skipped: &mut [Skipped]) -> Result<(), InstallError> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for file in skipped
        .iter_mut()
        .filter(|file| file.reason == Why::NoPermission)
    {
        let path = PathBuf::from(&file.path);
        match set_aside_unread(root, &path) {
            Ok(target) => {
                file.moved_to = target.as_deref().map(portable);
                moved.extend(target.map(|target| (path, target)));
            }
            Err(error) if OPTIONAL.contains(&file.path.as_str()) => {
                file.move_error = Some(error.message().to_owned());
            }
            Err(error) => {
                let mut kept = String::new();
                for (path, target) in moved.iter().rev() {
                    if super::move_unread(root, target, path).is_err() {
                        kept = format!("{kept}; {} is now {}", portable(path), portable(target));
                    }
                }
                let kept = if kept.is_empty() {
                    "; nothing was changed"
                } else {
                    kept.as_str()
                };
                return Err(error.with_suffix(kept));
            }
        }
    }
    Ok(())
}

/// The Hive files under the user root that this account may not read. Reads only.
pub(crate) fn denied_files(user_root: &Path) -> Vec<String> {
    let Ok((_, root)) = super::open_canonical_user_root(user_root) else {
        return Vec::new();
    };
    let mut paths = super::standard_paths(&root).unwrap_or_default();
    paths.extend([crate::user_setup::USER_PROGRESS, DISCORD_GUIDE].map(PathBuf::from));
    paths
        .iter()
        .filter(|path| path.starts_with(".hive"))
        .filter(|path| {
            read_optional_regular(&root, path, FILE_LIMIT).is_err_and(|error| unreadable(&error))
        })
        .map(|path| portable(path))
        .collect()
}

/// What `hive doctor` says about [`denied_files`].
pub(crate) fn denied_line(files: &[String], korean: bool) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let files = files.join(", ");
    Some(if korean {
        format!("이 계정이 읽을 수 없는 Hive 파일: {files}. 이 계정에 읽기·쓰기 권한을 준 뒤 `hive update` 실행(Hive는 권한을 바꾸지 않음)")
    } else {
        format!("Hive files this account may not read: {files}. Give this account permission to read and write them, then run `hive update`; Hive does not change permissions")
    })
}

fn sentence(skipped: &[Skipped], korean: bool) -> String {
    let named = |wanted: fn(&Skipped) -> bool| {
        skipped
            .iter()
            .filter(|file| wanted(file))
            .map(|file| match (&file.moved_to, &file.move_error) {
                (Some(target), _) => format!("{} → {target}", file.path),
                (None, Some(error)) => {
                    let reason = error.rsplit(": ").next().unwrap_or(error);
                    format!("{} ({reason})", file.path)
                }
                (None, None) => file.path.clone(),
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
                "읽을 수도 옮길 수도 없어 갱신하지 못하고 예전 내용 그대로 둔 Hive 파일. 이 계정에 읽기·쓰기 권한을 준 뒤 `hive update`를 다시 실행하면 갱신됨",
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
                "Hive files this account may neither read nor move, so they keep their old content; give this account permission to read and write them, then run `hive update` again",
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

/// Says that a direct install left the guide as it was, which an update already says itself.
pub(in crate::user_install) fn attach_closed_guide(
    user_root: &Path,
    language: InterfaceLanguage,
    result: &mut ActionResult,
) {
    let closed: Vec<String> = denied_files(user_root)
        .into_iter()
        .filter(|path| path == DISCORD_GUIDE)
        .collect();
    if let Some(line) = denied_line(&closed, language == InterfaceLanguage::Ko) {
        result.message = format!("{}. {line}.", result.message.trim_end_matches('.'));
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

/// OV170-446: a closed file is named with its next step in both languages.
#[cfg(test)]
#[test]
fn a_closed_file_gets_a_message_and_commands_in_both_languages() {
    let root = Path::new("home");
    let tool = if cfg!(windows) { "icacls" } else { "chmod" };
    for korean in [true, false] {
        let line = stopped_line(".hive/x.lock", "cannot open; nothing was changed", korean);
        let untouched = if korean {
            "바꾼 것은 없습니다"
        } else {
            "Nothing was changed"
        };
        assert!(
            line.contains(".hive/x.lock") && line.contains(untouched),
            "{line}"
        );
        assert!(!stopped_line(".hive/x.lock", "cannot open", korean).contains(untouched));
        let step = permission_step(root, ".hive/x.lock", korean);
        assert!(step.contains(tool) && step.contains("x.lock"), "{step}");
        assert!(!step.contains(char::is_control), "{step}");
    }
}

/// Takes the permission to read a file away for one test and gives it back when dropped, so the
/// temporary folder can be deleted.
#[cfg(test)]
pub(crate) struct NoRead {
    path: PathBuf,
    /// Windows: `icacls` right to deny. Unix: whether the folder is closed for changes too.
    rights: &'static str,
}

#[cfg(test)]
impl NoRead {
    /// Nothing when this account reads the file anyway, as root does on Unix.
    pub(crate) fn new(path: &Path) -> Option<Self> {
        Self::deny(path, "RD")
    }

    /// The file can be neither read nor moved, as on Windows after `icacls /deny …:(R)`. On
    /// Unix the folder is closed for changes, so give the file one of its own.
    pub(crate) fn stuck(path: &Path) -> Option<Self> {
        Self::deny(path, "R")
    }

    fn deny(path: &Path, rights: &'static str) -> Option<Self> {
        let guard = Self {
            path: path.to_path_buf(),
            rights,
        };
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
        // `*S-1-1-0` is Everyone on every display language; RD is the right to read the data
        // and R also holds the rights that a rename needs.
        let entry = if denied {
            ["/deny".to_owned(), format!("*S-1-1-0:({})", self.rights)]
        } else {
            ["/remove:d".to_owned(), "*S-1-1-0".to_owned()]
        };
        let output = std::process::Command::new("icacls")
            .arg(&self.path)
            .args(entry)
            .output()
            .expect("icacls");
        assert!(output.status.success(), "{output:?}");
    }

    #[cfg(unix)]
    fn set(&self, denied: bool) {
        use std::os::unix::fs::PermissionsExt;
        let set = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
        };
        let folder = self.path.parent().filter(|_| self.rights == "R");
        if let Some(folder) = folder.filter(|_| !denied) {
            set(folder, 0o700);
        }
        set(&self.path, if denied { 0o000 } else { 0o600 });
        if let Some(folder) = folder.filter(|_| denied) {
            set(folder, 0o500);
        }
    }

    /// Gives the permission back at the place the file was moved to.
    pub(crate) fn moved_to(&mut self, path: std::path::PathBuf) {
        self.path = path;
    }
}

#[cfg(test)]
impl Drop for NoRead {
    fn drop(&mut self) {
        // Windows may hide a stuck file from `exists`, and it never moved.
        let there = self.rights == "R" || self.path.exists();
        if there && !std::thread::panicking() {
            self.set(false);
        } else if there {
            // A second panic would abort: restore without asserting.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.set(false)));
        }
    }
}
