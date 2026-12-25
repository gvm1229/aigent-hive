//! OV170-323: a build that was not published never changes the real user folder.
//!
//! A developer build on the maintainer's computer replaced the real Hive installation twice: any
//! ordinary command finishes an older installation, and a test that forgot to isolate one
//! variable reached the real home folder. The rule is therefore checked once, before any command
//! runs, and an unknown command counts as a writing one.
//!
//! - Published: `build.rs` embeds the mark only for `release.yml` on GitHub. Nothing at run time
//!   turns it on, and a published build skips the check, so its behaviour does not change.
//! - Real home folder: the operating system's account record, never `HOME` or `USERPROFILE`.
//! - `HIVE_USER_ROOT_FENCE`: a folder that every build must stay inside. A release candidate has
//!   the same bytes as the later published file, so only its caller can hold it back. The
//!   variable can add a refusal and never removes one.
use crate::human_output;
use crate::user_setup::InterfaceLanguage;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

/// Set by `build.rs`; `published` only in a build made by the release workflow.
pub(crate) const PUBLISHED: bool = matches!(env!("HIVE_BUILD_KIND").as_bytes(), b"published");
/// The same value as text in the program file. The release workflow reads the file, because it
/// cannot run every platform's program on its own runner.
const MARK: &str = concat!("aigent-hive-build-mark:", env!("HIVE_BUILD_KIND"));

/// `published` or `unpublished`, read from the text that the release workflow checks.
pub(crate) fn build_kind() -> &'static str {
    std::hint::black_box(MARK)
        .rsplit(':')
        .next()
        .unwrap_or_default()
}
const FENCE: &str = "HIVE_USER_ROOT_FENCE";
/// Debug builds only: one more folder to protect like the real home folder, for tests.
#[cfg(debug_assertions)]
const PRETEND_HOME: &str = "HIVE_TEST_REAL_HOME";

/// Variables that lead Hive, a host program or npm to a user-level folder.
const FOLDER_VARIABLES: [&str; 11] = [
    "USERPROFILE",
    "HOME",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "GEMINI_CLI_HOME",
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "NPM_CONFIG_PREFIX",
];
/// Folders of a home folder that belong to Hive, a host or an application, with all contents.
const OWNED: [&str; 11] = [
    ".hive",
    ".claude",
    ".codex",
    ".gemini",
    ".agents",
    ".config",
    ".local/share",
    ".local/state",
    "hive-backups",
    "AppData/Roaming",
    "Library/Application Support",
];
/// Protected only as the folder itself: Windows keeps the temporary folder inside it.
const OWNED_EXACT: [&str; 1] = ["AppData/Local"];
/// Project checkouts that the hosts keep inside their own folder.
const WORKTREES: [&str; 2] = [".claude/worktrees", ".codex/worktrees"];

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Access {
    /// Run the command as usual.
    Open,
    /// Run only the command, without the automatic work around it.
    ReadOnly,
    /// Do not run the command.
    Refused(Refusal),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Refusal {
    RealFolder { source: String, path: PathBuf },
    UnknownHome,
    OutsideFence { source: String, path: PathBuf },
    InvalidFence,
}

/// One folder the command could write to, and the option or variable that names it.
type Named = (String, PathBuf);

/// The account's home folder as the operating system records it. The standard library asks the
/// system (`GetUserProfileDirectoryW`, `getpwuid_r`) only when the variable is absent, so the
/// variable is absent during the call. `main` calls this before any thread starts.
fn account_home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let saved = std::env::var_os(name);
    std::env::remove_var(name);
    let home = std::env::home_dir();
    if let Some(saved) = saved {
        std::env::set_var(name, saved);
    }
    home.filter(|path| path.is_absolute())
}

/// A GitHub-hosted runner is deleted after its job, so its home folder is disposable. No variable
/// decides this: the account and the image's tool folder do.
fn disposable_runner(home: &Path) -> bool {
    [
        ("/home/runner", "/opt/hostedtoolcache"),
        ("/Users/runner", "/Users/runner/hostedtoolcache"),
        (r"C:\Users\runneradmin", r"C:\hostedtoolcache"),
    ]
    .iter()
    .any(|(account, tools)| home == Path::new(account) && Path::new(tools).is_dir())
}

/// The real spelling of a path that may not exist yet, comparable on this system.
fn comparable(path: &Path) -> PathBuf {
    let mut missing: Vec<OsString> = Vec::new();
    let mut existing = path;
    let resolved = loop {
        if let Ok(found) = existing.canonicalize() {
            break found;
        }
        match (existing.parent(), existing.components().next_back()) {
            (Some(parent), Some(last)) => {
                missing.push(last.as_os_str().to_owned());
                existing = parent;
            }
            _ => break existing.to_path_buf(),
        }
    };
    let mut full = resolved;
    for part in missing.into_iter().rev() {
        match Path::new(&part).components().next() {
            Some(Component::ParentDir) => {
                full.pop();
            }
            Some(Component::CurDir) => {}
            _ => full.push(part),
        }
    }
    if cfg!(any(windows, target_os = "macos")) {
        PathBuf::from(full.to_string_lossy().to_lowercase())
    } else {
        full
    }
}

/// Whether `path` is `home` itself or one of its user-level folders.
fn is_real_folder(path: &Path, home: &Path) -> bool {
    let path = comparable(path);
    let at = |relative: &str| comparable(&home.join(relative));
    path == comparable(home)
        || OWNED_EXACT.iter().any(|relative| path == at(relative))
        || (OWNED.iter().any(|relative| path.starts_with(at(relative)))
            && !WORKTREES
                .iter()
                .any(|relative| path.starts_with(at(relative)) && path != at(relative)))
}

/// Commands that only look, or that have no user-level folder at all. Everything else writes.
fn read_only(arguments: &[String]) -> bool {
    let Some(first) = arguments.first().map(String::as_str) else {
        return true;
    };
    let second = arguments.get(1).map(String::as_str);
    matches!(
        first,
        "--version" | "-V" | "-v" | "--help" | "-h" | "doctor" | "check-target" | "korean"
    ) || (first == "migration" && second == Some("guide"))
        || (first == "source-wiki" && matches!(second, Some("query" | "lint" | "index" | "graph")))
        || crate::cli_help::help_request(arguments, InterfaceLanguage::En).is_some()
        || crate::family_help_request(arguments).is_some()
}

/// The folders that `arguments` and the environment lead to.
fn named_folders(
    arguments: &[String],
    variable: &dyn Fn(&str) -> Option<OsString>,
    current: Option<&Path>,
) -> (Vec<Named>, Vec<Named>) {
    let absolute = |value: &Path| current.map_or_else(|| value.to_owned(), |dir| dir.join(value));
    let mut user = Vec::new();
    let mut target = Vec::new();
    for pair in arguments.windows(2) {
        match pair[0].as_str() {
            "--user-root" => user.push((pair[0].clone(), absolute(Path::new(&pair[1])))),
            "--target" => target.push((pair[0].clone(), absolute(Path::new(&pair[1])))),
            _ => {}
        }
    }
    if target.is_empty() {
        target.extend(current.map(|dir| ("current folder".to_owned(), dir.to_owned())));
    }
    for name in FOLDER_VARIABLES {
        if let Some(value) = variable(name).filter(|value| !value.is_empty()) {
            user.push((name.to_owned(), absolute(Path::new(&value))));
        }
    }
    (user, target)
}

/// `homes`: `None` for a published build, otherwise the folders to protect. An empty list means
/// that the system did not name the account's home folder.
fn decide(
    arguments: &[String],
    variable: &dyn Fn(&str) -> Option<OsString>,
    current: Option<&Path>,
    homes: Option<&[PathBuf]>,
) -> Access {
    let fence = variable(FENCE);
    if homes.is_none() && fence.is_none() {
        return Access::Open;
    }
    let (user, target) = named_folders(arguments, variable, current);
    let refusal = fence
        .and_then(|fence| {
            let fence = PathBuf::from(fence);
            if !fence.is_absolute() {
                return Some(Refusal::InvalidFence);
            }
            let fence = comparable(&fence);
            user.iter()
                .find(|(_, path)| !comparable(path).starts_with(&fence))
                .map(|(source, path)| Refusal::OutsideFence {
                    source: source.clone(),
                    path: path.clone(),
                })
        })
        .or_else(|| {
            let homes = homes?;
            if homes.is_empty() {
                return Some(Refusal::UnknownHome);
            }
            user.iter()
                .chain(&target)
                .find(|(_, path)| homes.iter().any(|home| is_real_folder(path, home)))
                .map(|(source, path)| Refusal::RealFolder {
                    source: source.clone(),
                    path: path.clone(),
                })
        });
    match refusal {
        None => Access::Open,
        Some(_) if read_only(arguments) => Access::ReadOnly,
        Some(refusal) => Access::Refused(refusal),
    }
}

/// The folders this process must protect, or `None` for a published build.
fn protected_homes() -> Option<Vec<PathBuf>> {
    if PUBLISHED {
        return None;
    }
    let account = account_home();
    #[allow(unused_mut)]
    let mut homes: Vec<PathBuf> = account.iter().cloned().collect();
    #[cfg(debug_assertions)]
    homes.extend(std::env::var_os(PRETEND_HOME).map(PathBuf::from));
    if let Some(home) = account.filter(|home| disposable_runner(home)) {
        homes.retain(|kept| *kept != home);
        if homes.is_empty() {
            return None;
        }
    }
    Some(homes)
}

/// Checked by `main` before every command, the internal workers included.
pub(crate) fn check(arguments: &[String]) -> Access {
    let homes = protected_homes();
    decide(
        arguments,
        &|name| std::env::var_os(name),
        std::env::current_dir().ok().as_deref(),
        homes.as_deref(),
    )
}

fn message(refusal: &Refusal, language: InterfaceLanguage) -> (&'static str, String, String) {
    let ko = language == InterfaceLanguage::Ko;
    let isolate = if ko {
        "이 빌드로 시험하려면 `--user-root`와 HOME·USERPROFILE·APPDATA·LOCALAPPDATA를 모두 임시 폴더로 지정. 실제 설치를 바꾸려면 공개된 Hive를 npm으로 설치해 사용"
    } else {
        "to test this build, point --user-root and HOME, USERPROFILE, APPDATA and LOCALAPPDATA at a temporary folder; to change the real installation, use a published Hive installed with npm"
    };
    match refusal {
        Refusal::RealFolder { source, path } => (
            "hive.unpublished-build-real-home",
            if ko {
                format!("공개되지 않은 개발용 Hive 빌드라서 실제 사용자 폴더를 바꾸는 명령을 거부함. {source}: {}. 바뀐 파일 없음", path.display())
            } else {
                format!("this Hive build was not published, so it refuses a command that can change the real user folder ({source}: {}); nothing was changed", path.display())
            },
            isolate.to_owned(),
        ),
        Refusal::UnknownHome => (
            "hive.unpublished-build-unknown-home",
            if ko {
                "공개되지 않은 개발용 Hive 빌드인데 운영체제에서 실제 사용자 폴더를 확인하지 못해 명령을 거부함. 바뀐 파일 없음".to_owned()
            } else {
                "this Hive build was not published and the system did not name the real user folder, so the command was refused; nothing was changed".to_owned()
            },
            if ko {
                "계정 정보가 있는 사용자로 다시 실행하거나 공개된 Hive를 사용".to_owned()
            } else {
                "run it as a user with an account record, or use a published Hive".to_owned()
            },
        ),
        Refusal::OutsideFence { source, path } => (
            "hive.user-root-outside-fence",
            if ko {
                format!("{FENCE}에 적힌 폴더 밖의 사용자 폴더라서 명령을 거부함. {source}: {}. 바뀐 파일 없음", path.display())
            } else {
                format!("the user folder is outside the folder in {FENCE}, so the command was refused ({source}: {}); nothing was changed", path.display())
            },
            if ko {
                format!("{source}를 그 폴더 안으로 지정. 시험이 아니면 {FENCE} 제거")
            } else {
                format!("point {source} inside that folder, or remove {FENCE} outside a test")
            },
        ),
        Refusal::InvalidFence => (
            "hive.user-root-fence-invalid",
            if ko {
                format!("{FENCE}가 절대 경로가 아니라서 명령을 거부함. 바뀐 파일 없음")
            } else {
                format!("{FENCE} is not an absolute path, so the command was refused; nothing was changed")
            },
            if ko {
                format!("{FENCE}에 시험용 폴더의 절대 경로를 지정")
            } else {
                format!("set {FENCE} to the absolute path of the test folder")
            },
        ),
    }
}

/// The extra `hive doctor` line of a build that was not published.
pub(crate) fn unpublished_line() -> &'static str {
    match human_output::language() {
        InterfaceLanguage::Ko => "공개되지 않은 개발용 빌드: 실제 사용자 폴더 변경 불가",
        InterfaceLanguage::En => {
            "Unpublished developer build: it cannot change the real user folder"
        }
    }
}

/// Report a refusal as an ordinary action result with exit code 3.
pub(crate) fn refuse(refusal: &Refusal) -> ExitCode {
    let (code, message, next) = message(refusal, human_output::language());
    crate::emit_action_result(&crate::ActionResult {
        schema_version: 1,
        action: "ProtectRealUserFolder",
        status: "blocked",
        exit_code: 3,
        code,
        message,
        changed_paths: vec![],
        evidence: vec![],
        next_action: Some(next),
        data: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folders {
        _root: tempfile::TempDir,
        home: PathBuf,
        other: PathBuf,
    }

    fn folders() -> Folders {
        let root = tempfile::tempdir().expect("root");
        let base = hive_core::normalize_platform_root(root.path());
        let (home, other) = (base.join("home"), base.join("other"));
        std::fs::create_dir_all(home.join(".hive")).expect("home");
        std::fs::create_dir_all(&other).expect("other");
        Folders {
            _root: root,
            home,
            other,
        }
    }

    fn decided(
        arguments: &[&str],
        variables: &[(&str, &Path)],
        homes: Option<&[PathBuf]>,
        current: &Path,
    ) -> Access {
        let arguments: Vec<String> = arguments.iter().map(|&text| text.to_owned()).collect();
        let variable = |name: &str| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.as_os_str().to_owned())
        };
        decide(&arguments, &variable, Some(current), homes)
    }

    #[test]
    fn every_way_to_the_real_home_is_refused_and_a_disposable_one_is_open() {
        let at = folders();
        let homes = [at.home.clone()];
        let other = at.other.as_path();
        let write = ["knowledge", "subjects", "list"];
        for name in FOLDER_VARIABLES {
            assert!(
                matches!(
                    decided(&write, &[(name, &at.home)], Some(&homes), other),
                    Access::Refused(Refusal::RealFolder { source, .. }) if source == name
                ),
                "{name}"
            );
            assert_eq!(
                decided(&write, &[(name, other)], Some(&homes), other),
                Access::Open,
                "{name}"
            );
        }
        for inside in OWNED.iter().chain(&OWNED_EXACT) {
            let path = at.home.join(inside);
            assert!(is_real_folder(&path, &at.home), "{inside}");
        }
        let home = at.home.to_str().expect("UTF-8");
        for option in ["--user-root", "--target"] {
            assert!(matches!(
                decided(&["setup", option, home], &[], Some(&homes), other),
                Access::Refused(_)
            ));
        }
        assert!(matches!(
            decided(&["setup"], &[], Some(&homes), &at.home),
            Access::Refused(_)
        ));
    }

    #[test]
    fn projects_and_temporary_folders_inside_the_home_folder_stay_usable() {
        let at = folders();
        for free in [
            "Documents/project",
            "AppData/Local/Temp/work",
            ".codex/worktrees/a/project",
            ".claude/worktrees/b",
        ] {
            assert!(!is_real_folder(&at.home.join(free), &at.home), "{free}");
        }
        // A missing folder and a detour name the same place.
        assert!(is_real_folder(
            &at.home.join("missing/../.hive/new"),
            &at.home
        ));
    }

    #[test]
    fn looking_is_allowed_without_automatic_work_and_unknown_commands_are_not() {
        let at = folders();
        let homes = [at.home.clone()];
        let real: [(&str, &Path); 1] = [("HOME", &at.home)];
        for look in [
            &["--version"][..],
            &["doctor"],
            &["update", "--help"],
            &["source-wiki", "query"],
        ] {
            assert_eq!(
                decided(look, &real, Some(&homes), &at.other),
                Access::ReadOnly,
                "{look:?}"
            );
        }
        for write in [
            &["update"][..],
            &["update", "--check"],
            &["install", "--host", "claude"],
            &["knowledge", "retrieve"],
            &["__complete-user-update"],
            &["__setup-apply-worker"],
            &["added-later"],
        ] {
            assert!(
                matches!(
                    decided(write, &real, Some(&homes), &at.other),
                    Access::Refused(_)
                ),
                "{write:?}"
            );
        }
    }

    #[test]
    fn a_published_build_is_open_and_only_the_fence_holds_it() {
        let at = folders();
        let update = ["update"];
        let real: (&str, &Path) = ("HOME", &at.home);
        // Every command and every variable: exactly as before this check existed, so the
        // automatic work around a command (`Access::Open`) also stays.
        let all: Vec<(&str, &Path)> = FOLDER_VARIABLES
            .iter()
            .map(|name| (*name, at.home.as_path()))
            .collect();
        let home = at.home.to_str().expect("UTF-8");
        for command in [
            &[][..],
            &["--version"],
            &["doctor"],
            &["update"],
            &[
                "install",
                "--host",
                "claude",
                "--apply",
                "--user-root",
                home,
            ],
            &["setup", "--target", home],
            &["knowledge", "subjects", "list"],
            &["__complete-user-update", "--user-root", home],
            &["added-later"],
        ] {
            assert_eq!(
                decided(command, &all, None, &at.home),
                Access::Open,
                "{command:?}"
            );
        }
        assert!(matches!(
            decided(&update, &[real, (FENCE, &at.other)], None, &at.other),
            Access::Refused(Refusal::OutsideFence { .. })
        ));
        assert_eq!(
            decided(
                &update,
                &[("HOME", &at.other), (FENCE, &at.other)],
                None,
                &at.other
            ),
            Access::Open
        );
        assert_eq!(
            decided(
                &update,
                &[real, (FENCE, Path::new("relative"))],
                None,
                &at.other
            ),
            Access::Refused(Refusal::InvalidFence)
        );
        // The fence never opens the real home folder to an unpublished build.
        assert!(matches!(
            decided(
                &update,
                &[real, (FENCE, &at.home)],
                Some(std::slice::from_ref(&at.home)),
                &at.other
            ),
            Access::Refused(Refusal::RealFolder { .. })
        ));
    }

    #[test]
    fn an_unknown_account_home_refuses_writing() {
        let at = folders();
        assert_eq!(
            decided(&["update"], &[], Some(&[]), &at.other),
            Access::Refused(Refusal::UnknownHome)
        );
    }

    /// Run by the next test in a process of its own, because it changes the variables.
    #[test]
    #[ignore = "started by the_account_home_ignores_the_variables"]
    fn account_home_in_its_own_process() {
        let home = account_home().expect("the system names this account's home folder");
        assert!(home.is_dir());
        let pretended = std::env::var_os("HIVE_TEST_PRETENDED").expect("pretended home");
        assert_ne!(comparable(&home), comparable(Path::new(&pretended)));
        let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        assert_eq!(std::env::var_os(name), Some(pretended), "variable restored");
    }

    #[test]
    fn the_account_home_ignores_the_variables() {
        let at = folders();
        let output = std::process::Command::new(std::env::current_exe().expect("test program"))
            .args([
                "--exact",
                "--ignored",
                "--test-threads=1",
                "real_home_guard::tests::account_home_in_its_own_process",
            ])
            .env("HOME", &at.other)
            .env("USERPROFILE", &at.other)
            .env("HIVE_TEST_PRETENDED", &at.other)
            .output()
            .expect("child test");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{text}"
        );
    }

    #[test]
    fn this_test_build_is_not_published_and_the_messages_name_the_next_step() {
        const { assert!(!PUBLISHED) };
        assert_eq!(build_kind(), "unpublished");
        let refusal = Refusal::RealFolder {
            source: "HOME".to_owned(),
            path: PathBuf::from("x"),
        };
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let (code, text, next) = message(&refusal, language);
            assert_eq!(code, "hive.unpublished-build-real-home");
            assert!(text.contains("HOME: x") && next.contains("--user-root"));
        }
    }
}
