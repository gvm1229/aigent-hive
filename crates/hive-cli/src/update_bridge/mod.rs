//! Compatibility transport for a frozen updater that pipes the newly installed CLI.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock,
};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod posix;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;

static STARTED: OnceLock<Instant> = OnceLock::new();

pub(crate) fn mark_process_start() {
    STARTED.get_or_init(Instant::now);
}

#[derive(Clone)]
pub(crate) struct LegacyBudget {
    started: Instant,
    connected: Arc<AtomicBool>,
}

impl LegacyBudget {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn current() -> Self {
        Self {
            started: *STARTED.get_or_init(Instant::now),
            connected: Arc::new(AtomicBool::new(true)),
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
    pub(crate) fn question_deadline(&self) -> Instant {
        self.started + Duration::from_mins(7)
    }

    pub(crate) fn overall_deadline(&self) -> Instant {
        self.started + Duration::from_mins(9)
    }

    pub(crate) fn apply_deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        (self.overall_deadline().saturating_duration_since(now) >= Duration::from_mins(2))
            .then_some(now + Duration::from_secs(90))
    }

    /// The same time budget without the parent watch's connection flag. A Windows parent
    /// check closes its helper session, which marks the shared flag disconnected, before an
    /// unproved Hive parent finishes without any watch (OV170-113).
    #[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
    fn unwatched(&self) -> Self {
        Self {
            started: self.started,
            connected: Arc::new(AtomicBool::new(true)),
        }
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
    pub(crate) fn disconnect(&self) {
        self.connected.store(false, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn testing() -> Self {
        Self {
            started: Instant::now(),
            connected: Arc::new(AtomicBool::new(true)),
        }
    }
}

/// Why a parent check stopped before it proved or ruled out an older Hive updater.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unproved {
    /// The platform helper could not start (Windows PowerShell).
    #[cfg(windows)]
    SpawnFailed,
    /// The helper did not answer before its deadline.
    #[cfg(windows)]
    Timeout,
    /// The process query failed before the parent's image name was read.
    QueryFailed,
    /// The parent is a Hive updater image that could not be proved.
    HiveParent,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
impl Unproved {
    fn label(self) -> &'static str {
        match self {
            #[cfg(windows)]
            Self::SpawnFailed => "spawn-failed",
            #[cfg(windows)]
            Self::Timeout => "timeout",
            Self::QueryFailed => "query-failed",
            Self::HiveParent => "hive-parent-unproved",
        }
    }
}

/// What the parent check decided for one `install`/`update --apply` command.
pub(crate) struct Bridge {
    /// The completion an older Hive parent gets instead of the preserving installer.
    pub(crate) result: Option<crate::ActionResult>,
    /// The JSON `parent_check` diagnostic; absent when no check ran or the parent is not Hive.
    pub(crate) parent_check: Option<&'static str>,
}

impl Bridge {
    fn none() -> Self {
        Self {
            result: None,
            parent_check: None,
        }
    }
}

/// OV170-089 3.1 and U7: only a parent proven to be a Hive updater image (0.9.5–0.13.0 have no
/// registry image) finishes from disk without questions. A check that never read the parent's
/// image name proves no older Hive, so the preserving installer runs instead of an update
/// completion that would report a fresh root as pending setup.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn unproved(
    failure: Unproved,
    user_root: &std::path::Path,
    hosts: &[String],
    budget: &LegacyBudget,
) -> Bridge {
    Bridge {
        result: (failure == Unproved::HiveParent)
            .then(|| self_finish(user_root, hosts, &budget.unwatched())),
        parent_check: Some(failure.label()),
    }
}

#[cfg(windows)]
pub(crate) fn maybe_setup(user_root: &std::path::Path, hosts: &[String]) -> Bridge {
    // Unit-level installer calls are not child CLI entrypoints.
    if !std::env::args().any(|argument| argument == "--scope") {
        return Bridge::none();
    }
    let budget = LegacyBudget::current();
    let connection = match windows::connect(user_root, budget.clone()) {
        Ok(Some(connection)) => connection,
        Ok(None) => return Bridge::none(),
        Err(failure) => return unproved(failure, user_root, hosts, &budget),
    };
    let result = match connection {
        windows::Connection::Terminal(reader, writer) => {
            crate::user_setup::update_with_terminal(user_root, reader, writer, budget, hosts)
        }
        windows::Connection::Preserve(watch) => {
            let result = crate::user_setup::update_without_terminal(user_root, hosts, &budget);
            drop(watch);
            result
        }
    };
    Bridge {
        result: Some(result),
        parent_check: Some("proven"),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn maybe_setup(user_root: &std::path::Path, hosts: &[String]) -> Bridge {
    if !std::env::args().any(|argument| argument == "--scope") {
        return Bridge::none();
    }
    let budget = LegacyBudget::current();
    let connection = match platform::connect(user_root, budget.clone()) {
        Ok(Some(connection)) => connection,
        Ok(None) => return Bridge::none(),
        Err(failure) => return unproved(failure, user_root, hosts, &budget),
    };
    let result = match connection {
        posix::Connection::Terminal(reader, writer) => {
            crate::user_setup::update_with_terminal(user_root, reader, writer, budget, hosts)
        }
        posix::Connection::Preserve(watch) => {
            let result = crate::user_setup::update_without_terminal(user_root, hosts, &budget);
            drop(watch);
            result
        }
    };
    Bridge {
        result: Some(result),
        parent_check: Some("proven"),
    }
}

/// The non-interactive completion a verified parent without a console gets, run without a
/// parent watch. The old parent sees `success` with its own action name, or the resume command.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn self_finish(
    user_root: &std::path::Path,
    hosts: &[String],
    budget: &LegacyBudget,
) -> crate::ActionResult {
    crate::user_setup::update_without_terminal(user_root, hosts, budget)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn maybe_setup(_user_root: &std::path::Path, _hosts: &[String]) -> Bridge {
    // POSIX still uses the existing preserving installer until its /dev/tty adapter is qualified.
    Bridge::none()
}

/// Whether a `hive update` process started this command, directly or through its launcher. Older
/// updaters run `install`/`update --scope user --validate` after their update and accept only a
/// success. This names the caller and grants nothing, so no image proof is needed; a process
/// that cannot be read is not an updater.
pub(crate) fn called_by_updater() -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut system = System::new();
    let mut child = Pid::from_u32(std::process::id());
    let mut child_started = u64::MAX;
    for depth in 0..=UPDATER_DEPTH {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[child]),
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cmd(UpdateKind::Always)
                .with_exe(UpdateKind::Always),
        );
        let Some(process) = system.process(child) else {
            return false;
        };
        // A reused process number belongs to a younger process, never to the parent.
        if process.start_time() > child_started {
            return false;
        }
        if depth > 0
            && (is_updater(process.exe(), process.cmd())
                || is_updater(Some(std::path::Path::new(process.name())), process.cmd()))
        {
            return true;
        }
        child_started = process.start_time();
        let Some(parent) = process.parent() else {
            return false;
        };
        child = parent;
    }
    false
}

/// The updater itself, or one launcher between it and this program.
const UPDATER_DEPTH: usize = 2;

fn is_updater(image: Option<&std::path::Path>, arguments: &[std::ffi::OsString]) -> bool {
    let Some(name) = image.and_then(|image| image.file_name()?.to_str()) else {
        return false;
    };
    // Linux names a replaced program `hive (deleted)`.
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    let name = name.to_ascii_lowercase();
    matches!(
        name.strip_suffix(".exe").unwrap_or(&name),
        "hive" | "hive-direct-update-helper"
    ) && arguments
        .get(1)
        .is_some_and(|argument| argument == "update")
}

pub(crate) fn resume_command(root: &std::path::Path) -> String {
    format!("hive update {}", user_root_option(root))
}

/// `--user-root` with the quotes this system's shell takes.
pub(crate) fn user_root_option(root: &std::path::Path) -> String {
    // A Windows `\\?\C:\...` root is shown as the plain path a person would type.
    let root = crate::disk_space::strip_verbatim(root);
    let path = root.to_string_lossy();
    let quoted = if cfg!(windows) {
        path.replace('\'', "''")
    } else {
        path.replace('\'', "'\"'\"'")
    };
    format!("--user-root '{quoted}'")
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn same_installation_path(
    previous: &std::path::Path,
    launch: &str,
    current: &std::path::Path,
) -> Result<bool, String> {
    use std::path::Path;

    let previous_path = previous.canonicalize();
    let current = current
        .canonicalize()
        .map_err(|_| "current install path unavailable")?;
    if previous_path.as_ref().is_ok_and(|path| path == &current) {
        return Ok(true);
    }
    // The caller already verified the running predecessor image and its owner.
    // npm retires that image in a hidden sibling while argv[0] retains the live entry.
    let retired_npm = (|| {
        let native = current.parent()?.parent()?;
        let scope = native.parent()?;
        let bundled = scope.parent()?;
        let package = bundled.parent()?;
        let modules = package.parent()?;
        if scope.file_name()? != "@aigent-hive"
            || bundled.file_name()? != "node_modules"
            || package.file_name()? != "aigent-hive"
            || modules.file_name()? != "node_modules"
        {
            return None;
        }
        let retired = previous.ancestors().nth(5)?;
        let suffix = retired
            .file_name()?
            .to_str()?
            .strip_prefix(".aigent-hive-")?;
        if suffix.len() != 8
            || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
            || std::fs::symlink_metadata(retired).is_ok_and(|m| m.file_type().is_symlink())
            || retired.parent()?.canonicalize().ok()? != modules.canonicalize().ok()?
            || previous.strip_prefix(retired).ok()? != current.strip_prefix(package).ok()?
            || !Path::new(launch).is_absolute()
            || Path::new(launch).canonicalize().ok()? != current
        {
            return None;
        }
        Some(crate::update_activation::is_npm_installation(&current))
    })()
    .unwrap_or(false);
    if retired_npm {
        return Ok(true);
    }
    previous_path
        .map(|_| false)
        .map_err(|_| "legacy install path unavailable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A check that never named a Hive parent keeps the preserving installer and reports why.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn only_an_unproved_hive_parent_finishes_as_an_older_hive() {
        let root = tempfile::tempdir().unwrap();
        let budget = LegacyBudget::testing();
        #[cfg(windows)]
        let failures = [
            (Unproved::SpawnFailed, "spawn-failed"),
            (Unproved::Timeout, "timeout"),
            (Unproved::QueryFailed, "query-failed"),
        ];
        #[cfg(not(windows))]
        let failures = [(Unproved::QueryFailed, "query-failed")];
        for (failure, label) in failures {
            let bridge = unproved(failure, root.path(), &[], &budget);
            assert!(bridge.result.is_none());
            assert_eq!(bridge.parent_check, Some(label));
        }
        assert_eq!(Unproved::HiveParent.label(), "hive-parent-unproved");
    }

    #[test]
    fn only_a_hive_update_process_is_an_updater() {
        let arguments = |second: &str| ["hive", second].map(std::ffi::OsString::from);
        let updater = |image: &str, second: &str| {
            is_updater(Some(std::path::Path::new(image)), &arguments(second))
        };
        for image in [
            "hive",
            "bin/hive",
            "bin/hive (deleted)",
            "hive.exe",
            "Hive.EXE",
            "hive-direct-update-helper.exe",
        ] {
            assert!(updater(image, "update"), "{image}");
            assert!(!updater(image, "install"), "{image}");
        }
        for image in ["bash", "node.exe", "hive-dev", "hive.cmd"] {
            assert!(!updater(image, "update"), "{image}");
        }
        assert!(!is_updater(None, &arguments("update")));
        assert!(!is_updater(Some(std::path::Path::new("hive")), &[]));
        assert!(!called_by_updater(), "a test runner is not an updater");
    }

    /// OV170-113: the closed Windows helper session must not turn an unproved Hive parent's
    /// completion into `hive.update-input-pending` before it starts.
    #[test]
    fn an_unwatched_budget_keeps_the_deadline_without_the_closed_session() {
        let budget = LegacyBudget {
            started: Instant::now().checked_sub(Duration::from_secs(60)).unwrap(),
            connected: Arc::new(AtomicBool::new(true)),
        };
        budget.disconnect();
        let unwatched = budget.unwatched();
        assert!(!budget.is_connected());
        assert!(unwatched.is_connected());
        assert_eq!(unwatched.overall_deadline(), budget.overall_deadline());
        assert!(unwatched.apply_deadline().is_some());
    }

    #[test]
    fn legacy_questions_cannot_consume_the_apply_and_cleanup_reserve() {
        let early = LegacyBudget {
            started: Instant::now()
                .checked_sub(Duration::from_secs(419))
                .unwrap(),
            connected: Arc::new(AtomicBool::new(true)),
        };
        assert!(early.question_deadline() > Instant::now());
        assert!(early.apply_deadline().is_some());
        let late = LegacyBudget {
            started: Instant::now()
                .checked_sub(Duration::from_secs(421))
                .unwrap(),
            connected: Arc::new(AtomicBool::new(true)),
        };
        assert!(late.question_deadline() < Instant::now());
        assert!(late.apply_deadline().is_none());
        assert!(late.overall_deadline() > Instant::now());
    }

    fn npm_paths() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", _) => "win32-x64",
            ("macos", "aarch64") => "darwin-arm64",
            ("macos", _) => "darwin-x64",
            ("linux", "aarch64") => "linux-arm64",
            _ => "linux-x64",
        };
        let executable = if cfg!(windows) { "hive.exe" } else { "hive" };
        let relative = format!("node_modules/@aigent-hive/{platform}/bin/{executable}");
        let modules = root.path().join("node_modules");
        let current = modules.join("aigent-hive").join(&relative);
        let previous = modules.join(".aigent-hive-ABCDEFG1").join(relative);
        std::fs::create_dir_all(current.parent().unwrap()).unwrap();
        std::fs::create_dir_all(previous.parent().unwrap()).unwrap();
        std::fs::write(&current, b"new image").unwrap();
        std::fs::write(&previous, b"verified predecessor image").unwrap();
        let version = env!("CARGO_PKG_VERSION");
        std::fs::write(
            current
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("package.json"),
            serde_json::to_vec(&serde_json::json!({
                "name":format!("@aigent-hive/{platform}"), "version":version,
                "aigentHive":{"productVersion":version}
            }))
            .unwrap(),
        )
        .unwrap();
        (root, previous, current)
    }

    #[test]
    fn same_installation_preserves_direct_paths_and_accepts_retired_npm_images() {
        let (_root, previous, current) = npm_paths();
        let launch = current.to_str().unwrap();
        assert!(same_installation_path(&current, "unused", &current).unwrap());
        assert!(same_installation_path(&previous, launch, &current).unwrap());
        std::fs::remove_file(&previous).unwrap();
        assert!(same_installation_path(&previous, launch, &current).unwrap());
    }

    #[test]
    fn retired_npm_scope_rejects_different_launch_prefix_tail_and_manifest() {
        let (root, previous, current) = npm_paths();
        let launch = current.to_str().unwrap();
        for (old, invoked) in [
            (previous.clone(), "hive"),
            (previous.clone(), previous.to_str().unwrap()),
            (
                root.path()
                    .join("elsewhere")
                    .join(previous.strip_prefix(root.path()).unwrap()),
                launch,
            ),
            (previous.with_file_name("another-program"), launch),
            (
                std::path::PathBuf::from(
                    previous
                        .to_string_lossy()
                        .replace(".aigent-hive-ABCDEFG1", ".foreign-ABCDEFG1"),
                ),
                launch,
            ),
        ] {
            assert!(!same_installation_path(&old, invoked, &current).unwrap_or(false));
        }
        std::fs::write(
            current
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("package.json"),
            b"{}",
        )
        .unwrap();
        assert!(!same_installation_path(&previous, launch, &current).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn retired_npm_scope_rejects_linked_retirement_directory() {
        let (root, previous, current) = npm_paths();
        let retired = previous.ancestors().nth(5).unwrap();
        let linked = root.path().join("node_modules/.aigent-hive-12345678");
        std::os::unix::fs::symlink(retired, &linked).unwrap();
        assert!(!same_installation_path(
            &linked.join(previous.strip_prefix(retired).unwrap()),
            current.to_str().unwrap(),
            &current,
        )
        .unwrap());
    }
}
