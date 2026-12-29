//! OV170-089 U2: the first command of a newer Hive finishes an older installation.
//!
//! An older Hive reaches this program three ways: a handoff from the old `hive update`, a plain
//! `npm install -g`, or `npx`. Whichever command runs first finds the older installation (an
//! installed host manifest older than this product, a host copy left by an earlier numbered test
//! of the same product (OV170-299), a `pending` marker from an interrupted
//! run, or old structure left in a registered project after the markers were lost), finishes the user-level update without questions, then moves every project registered
//! in `~/.hive/config/projects.yml` to this Hive's structure. `~/.hive/migrations/<version>.done`
//! is written only after everything succeeded; until then the `pending` marker makes the next
//! command resume. Output is one short line on stderr, so JSON on stdout stays unchanged.
use crate::project_upgrade::repair::{project_stall, report_line};
use crate::project_upgrade::{
    first_run_project, mediation_tracked, needs_first_run, FirstRunProject,
};
use crate::session::{process_liveness, process_started, Liveness};
use crate::user_install::pending_host::{self, Behind};
use crate::user_install::setup_lock;
use crate::user_setup::InterfaceLanguage;
use cap_fs_ext::OpenOptionsFollowExt as _;
use cap_primitives::fs::FollowSymlinks;
use cap_std::fs::{Dir, OpenOptions};
use hive_core::held_lock::open_shared_file;
use serde_json::json;
use std::ffi::OsString;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

const MARKERS: &str = ".hive/migrations";
const REGISTRY: &str = ".hive/config/projects.yml";
const MAX_REGISTRY_BYTES: u64 = 1024 * 1024;
/// Turns the first-run migration off for one process (`off`).
pub(crate) const SWITCH: &str = "HIVE_FIRST_RUN_MIGRATION";
/// A lock that names no process (an older Hive wrote it empty) belongs to a run that died once
/// it is this old; the next command takes over.
const STALE_LOCK: Duration = Duration::from_mins(30);
/// No run takes this long, so a live process with the number in a lock that does not say when
/// its process started (an older Hive wrote it) is another one.
const LONGEST_RUN: Duration = Duration::from_hours(24);
/// After a failed attempt, commands wait this long before trying again.
const RETRY_AFTER: Duration = Duration::from_mins(10);
/// How long an ordinary command waits for another one that installs before it leaves the update
/// to the next command.
#[cfg(not(test))]
const INSTALL_WAIT: Duration = Duration::from_secs(10);
#[cfg(test)]
const INSTALL_WAIT: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Never look: help, version, internal workers, uninstall.
    Skip,
    /// Note an older installation, then leave the work to a later command.
    Defer,
    /// Run the whole migration before the command.
    Run,
}

fn classify(arguments: &[String]) -> Kind {
    let Some(first) = arguments.first().map(String::as_str) else {
        return Kind::Skip;
    };
    if first.starts_with("__")
        || matches!(
            first,
            "--version" | "-V" | "version" | "--help" | "-h" | "help" | "uninstall" | "update"
        )
        || arguments.iter().any(|argument| read_only_flag(argument))
        || read_only(arguments)
    {
        return Kind::Skip;
    }
    // Setup and install do the user-level work themselves; hooks must stay fast. A setup that
    // only shows the settings (`setup --show`, the first command after `npm install -g`) is an
    // ordinary first command.
    let shows = first == "setup" && arguments.iter().any(|argument| argument == "--show");
    if (matches!(first, "setup" | "install" | "hook") && !shows)
        || arguments.iter().any(|argument| argument == "--hook")
    {
        return Kind::Defer;
    }
    Kind::Run
}

/// OV170-100: a flag that makes any command only look (help, version, an update check).
fn read_only_flag(argument: &str) -> bool {
    matches!(argument, "--help" | "-h" | "--version" | "-V" | "--check")
}

/// OV170-100: commands that only look never write migration state or convert projects:
/// `doctor`/`check-target`, and the per-prompt hooks `knowledge prompt-context` and
/// `usage monitor hook` (OV170-053 fix 3), which must stay fast and side-effect free.
fn read_only(arguments: &[String]) -> bool {
    let first = arguments.first().map(String::as_str);
    let second = arguments.get(1).map(String::as_str);
    matches!(first, Some("doctor" | "check-target"))
        || (first == Some("knowledge") && second == Some("prompt-context"))
        // Both run around tool calls: the start check of a subagent and, after every tool
        // batch, the wrap-up reminder (OV170-258).
        || (first == Some("usage")
            && second == Some("monitor")
            && matches!(
                arguments.get(2).map(String::as_str),
                Some("remind" | "hook")
            ))
        // The end-of-turn save writes its own handoff record only (OV170-239), and the check of
        // the work left its own count (OV170-468).
        || (first == Some("run")
            && matches!(second, Some("auto-handoff" | "open-work"))
            && arguments.get(2).map(String::as_str) == Some("hook"))
}

/// Ordinary commands: not help, version, internal workers, uninstall, update, setup, install or
/// hooks. The Hades automatic cleanup runs only before these.
pub(crate) fn is_ordinary(arguments: &[String]) -> bool {
    classify(arguments) == Kind::Run
}

/// Commands after which the update just finished the user level in this process.
fn is_update(arguments: &[String]) -> bool {
    match arguments.first().map(String::as_str) {
        Some("__complete-user-update") => true,
        // `update --check` (in any position), `--help` and `--version` only look.
        Some("update") => !arguments.iter().any(|argument| read_only_flag(argument)),
        Some("install") => arguments.iter().any(|argument| argument == "--apply"),
        _ => false,
    }
}

fn disabled() -> bool {
    std::env::var(SWITCH).is_ok_and(|value| value == "off")
}

pub(crate) fn user_root(arguments: &[String]) -> Option<PathBuf> {
    arguments
        .windows(2)
        .find(|pair| pair[0] == "--user-root")
        .map(|pair| PathBuf::from(&pair[1]))
        .filter(|path| path.is_absolute())
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
}

fn product() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn marker(root: &Path, suffix: &str) -> PathBuf {
    root.join(MARKERS).join(format!("{}.{suffix}", product()))
}

/// The marker's folder, held open, and its file name. Like an install, this refuses a link
/// anywhere below the user root: such a marker would be written or removed outside Hive's folder.
fn marker_place(
    root: &Path,
    suffix: &str,
    create: bool,
) -> Result<Option<(Dir, OsString)>, String> {
    // The user root itself may be reached through a link.
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let relative = Path::new(MARKERS).join(format!("{}.{suffix}", product()));
    crate::user_install::no_follow_parent(&root, &relative, create)
}

/// The first marker path that is a link (OV170-338). The first-run step then leaves every marker
/// alone and is skipped; the command itself goes on.
fn linked_marker(root: &Path) -> Option<PathBuf> {
    match marker_place(root, "done", false) {
        Ok(None) => None,
        Ok(Some((folder, _))) => ["done", "pending", "lock", "usage-names"]
            .into_iter()
            .flat_map(|suffix| [suffix.to_owned(), format!("{suffix}.tmp")])
            .find(|suffix| is_link(&folder, format!("{}.{suffix}", product()).as_ref()))
            .map(|suffix| marker(root, &suffix)),
        Err(_) => [".hive", MARKERS]
            .into_iter()
            .map(|folder| root.join(folder))
            .find(|folder| folder.is_symlink())
            .or_else(|| Some(root.join(MARKERS))),
    }
}

fn is_link(folder: &Dir, name: &Path) -> bool {
    folder
        .symlink_metadata(name)
        .is_ok_and(|found| found.file_type().is_symlink())
}

/// Whether the first-run step has to be skipped. `tell` says so once per command, on stderr.
fn skipped_for_a_link(root: &Path, tell: bool) -> bool {
    static TOLD: AtomicBool = AtomicBool::new(false);
    let Some(link) = linked_marker(root) else {
        return false;
    };
    if tell && !unverifiable(root, &link) && !TOLD.swap(true, Ordering::Relaxed) {
        errln!("{}", link_line(&link, crate::human_output::language()));
    }
    true
}

/// OV170-449: on Windows a sandbox that may neither check nor write Hive's folder has found no
/// link. The step is still skipped, without a claim about the folder.
fn unverifiable(root: &Path, path: &Path) -> bool {
    !path.is_symlink() && cannot_write(root)
}

/// Windows only: whether this process is refused a new file in Hive's folder.
fn cannot_write(root: &Path) -> bool {
    cfg!(windows) && hive_core::write_access::refusal(&root.join(".hive")).is_some()
}

fn link_line(path: &Path, language: InterfaceLanguage) -> String {
    let path = path.display();
    if language == InterfaceLanguage::Ko {
        format!("Hive의 이전 설치 마무리를 건너뜀: {path}이(가) 다른 곳을 가리키는 링크이거나 열 수 없는 폴더. 링크를 지우거나 보통 폴더로 바꾸면 다음 명령이 이어서 진행")
    } else {
        format!("Hive skipped finishing the earlier installation: {path} is a link to another place or a folder it cannot open. Remove the link or put an ordinary folder there; the next command continues")
    }
}

fn remove_marker(root: &Path, suffix: &str) {
    if let Ok(Some((folder, name))) = marker_place(root, suffix, false) {
        if !is_link(&folder, name.as_ref()) {
            let _ = folder.remove_file(&name);
        }
    }
}

/// Whether an upgrade still has something to convert here: an earlier installation that no
/// command finished yet, or a project that failed or waits. Reads only.
pub(crate) fn unfinished(root: &Path) -> bool {
    marker(root, "pending").exists() || older_installation(root).is_some()
}

/// The oldest installed host manifest, when it is older than this product.
fn older_installation(root: &Path) -> Option<String> {
    let installed = crate::user_install::oldest_installed_product_version(root)?;
    let older = release(&installed)? < release(product())?;
    older.then_some(installed)
}

/// One host copy and its exact version, for the report and the done marker.
fn host_label(entry: &Behind) -> String {
    format!("{} {}", entry.host.as_str(), entry.installed)
}

/// What the last run that refreshed the hosts could not move, from whichever marker it wrote.
fn hosts_left(root: &Path) -> serde_json::Value {
    ["done", "pending"]
        .iter()
        .filter_map(|suffix| read_marker(&marker(root, suffix)))
        .map(|value| value["hosts_left"].clone())
        .find(|left| !left.is_null())
        .unwrap_or_default()
}

/// OV170-299: hosts whose Hive plugin copy is older than this exact package, also between two
/// numbered tests of one product version, where the done marker already exists. Copies that a
/// finished run of this package left behind are not tried again, so no command repeats it.
fn stale_hosts(root: &Path) -> Vec<Behind> {
    let behind = pending_host::behind(root);
    if behind.is_empty() {
        return behind;
    }
    let left = hosts_left(root);
    if left["package_version"] != env!("HIVE_PACKAGE_VERSION") {
        return behind;
    }
    behind
        .into_iter()
        .filter(|entry| {
            !left["hosts"]
                .as_array()
                .is_some_and(|hosts| hosts.contains(&json!(host_label(entry))))
        })
        .collect()
}

/// `MAJOR.MINOR.PATCH`, ignoring a package suffix such as `-test.2`.
fn release(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split(['-', '+']).next()?.split('.');
    let parsed = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(parsed)
}

/// Before a command: finish an older installation, or note it for a later command. An ordinary
/// command then replaces a monitor copy an older Hive left (`npm install -g` and no update).
pub(crate) fn before_command(arguments: &[String]) {
    let kind = classify(arguments);
    if kind == Kind::Skip || disabled() {
        return;
    }
    migrate_before(arguments, kind);
    if kind == Kind::Run {
        rename_usage_settings(arguments, false);
    }
    if kind == Kind::Run && !monitor_command(arguments) {
        refresh_monitor(arguments);
    }
}

/// `hive usage monitor …` (including the scheduled `run`) never replaces the background
/// measurement it manages. `set` only changes a setting, so it does.
fn monitor_command(arguments: &[String]) -> bool {
    arguments.first().map(String::as_str) == Some("usage")
        && arguments.get(1).map(String::as_str) == Some("monitor")
        && arguments.get(2).map(String::as_str) != Some("set")
}

/// Automatic monitor replacement runs only in a release build: a developer or test build must
/// never replace the monitor of a real user folder it happens to resolve.
const AUTOMATIC_MONITOR_REFRESH: bool = !cfg!(debug_assertions);

/// OV170-053 follow-up: a stale usage monitor copy is replaced on every successful update
/// path and before the first ordinary command, whatever host is selected. Never fails the
/// command; one short stderr line says what happened, so JSON on stdout stays unchanged.
fn refresh_monitor(arguments: &[String]) {
    if !AUTOMATIC_MONITOR_REFRESH {
        return;
    }
    let Some(root) = user_root(arguments) else {
        return;
    };
    let outcome = crate::usage_monitor::refresh_stale(&root);
    // OV170-449: a sandbox cannot replace it, and `hive doctor` still reports the copy.
    if outcome.is_err() && cannot_write(&root) {
        return;
    }
    if let Some(line) = monitor_line(&outcome, crate::human_output::language()) {
        errln!("{line}");
    }
}

/// The hidden command that finishes an interrupted monitor replacement in its own process.
pub(crate) const MONITOR_WORKER: &str = "__refresh-usage-monitor";

/// OV170-349: a session start neither waits for the monitor nor reports it.
pub(crate) fn refresh_monitor_in_background(root: &Path) {
    // An unfinished update brings the monitor back itself.
    if !AUTOMATIC_MONITOR_REFRESH || disabled() || unfinished(root) {
        return;
    }
    if let Ok(program) = std::env::current_exe() {
        let _ = crate::background::spawn(&program, &[MONITOR_WORKER], root);
    }
}

/// The work of that process. Nobody reads its output; a failure is kept in the monitor's record.
pub(crate) fn run_monitor_worker(arguments: &[String]) -> std::process::ExitCode {
    if AUTOMATIC_MONITOR_REFRESH {
        if let Some(root) = user_root(arguments) {
            let _ = crate::usage_monitor::refresh_stale(&root);
        }
    }
    std::process::ExitCode::SUCCESS
}

/// The stderr line for one automatic monitor replacement, or nothing when nothing changed.
fn monitor_line(
    outcome: &Result<Option<serde_json::Value>, crate::run::AdapterError>,
    language: InterfaceLanguage,
) -> Option<String> {
    let ko = language == InterfaceLanguage::Ko;
    match outcome {
        Ok(None) => None,
        Ok(Some(result)) => {
            let version = result["version"].as_str().unwrap_or(product());
            Some(if ko {
                format!("Hive 백그라운드 측정를 {version}(으)로 교체하고 예약 작업을 다시 시작함")
            } else {
                format!("Hive replaced the usage monitor with {version} and restarted its scheduled task")
            })
        }
        Err(failure) => Some(if ko {
            format!(
                "Hive 백그라운드 측정 교체 미완료({}). 확인: `hive usage monitor status`, 다시 시도: `hive update`",
                failure.message()
            )
        } else {
            format!(
                "Hive could not replace the usage monitor ({}). Check: `hive usage monitor status`; retry: `hive update`",
                failure.message()
            )
        }),
    }
}

fn migrate_before(arguments: &[String], kind: Kind) {
    let Some(root) = user_root(arguments) else {
        return;
    };
    if !root.join(".hive").is_dir() {
        return;
    }
    if kind == Kind::Run {
        // A host an earlier update skipped is refreshed once it is usable again. This does not
        // wait for the done marker or for every host record to be current: a project left
        // waiting, or the skipped host's own older record, would otherwise stop the retry
        // forever (#407 defect 9). With nothing pending it returns at once.
        crate::user_setup::retry_pending_hosts(&root);
    }
    // Setup, install and hooks leave the message to an ordinary command.
    if skipped_for_a_link(&root, kind == Kind::Run) {
        return;
    }
    // A command that defers the work (setup, install, hooks) stays fast and reads no copy.
    let stale = if kind == Kind::Run {
        stale_hosts(&root)
    } else {
        Vec::new()
    };
    if stale.is_empty() && marker(&root, "done").exists() {
        // A done marker written over leftover old structure (0.17.0-test.15/16) heals itself:
        // only the current project is checked, with `stat` calls, and only an ordinary command
        // converts it. `hive update` checks every registered project (`after_command`).
        if kind == Kind::Run {
            clear_leftovers(&root);
            if let Some(project) = current_project(arguments) {
                if needs_first_run(&project) && !same_folder(&project, &root) {
                    // The registered spelling, so the done marker lists it as `update` does.
                    if let Some(registered) = registered_projects(&root)
                        .into_iter()
                        .find(|registered| same_folder(registered, &project))
                    {
                        run(&root, false, true, Some(&[registered]));
                    }
                }
            }
        }
        return;
    }
    let older =
        older_installation(&root).or_else(|| stale.first().map(|entry| entry.installed.clone()));
    let pending = marker(&root, "pending");
    if older.is_none() && !pending.exists() {
        // The markers are derived state: if they were lost, leftover old project structure
        // still starts the conversion. With nothing left, nothing is written.
        if !registered_projects(&root)
            .iter()
            .any(|project| needs_first_run(project))
        {
            return;
        }
        let _ = write_marker(
            &root,
            "pending",
            &json!({"schema_version": 1, "to_version": product(),
                "status": "started", "reason": "old project structure left"}),
        );
    }
    if let Some(from) = &older {
        if !pending.exists() {
            let _ = write_marker(
                &root,
                "pending",
                &json!({"schema_version": 1, "to_version": product(), "from_version": from,
                    "status": "started"}),
            );
        }
    }
    if kind == Kind::Defer {
        return;
    }
    let previous = read_marker(&pending);
    let user_failed = previous
        .as_ref()
        .is_some_and(|value| !value["user_failure"].is_null());
    match previous
        .as_ref()
        .and_then(|value| value.get("pending_projects"))
    {
        // A finished run left projects behind. A command elsewhere does not redo the whole
        // migration: only the projects waiting for a merge (checked every run) and, after the
        // retry wait, the current project when it failed. `hive update` retries everything.
        // An older host copy no run tried yet does not wait for those projects.
        Some(left) if !user_failed && stale.is_empty() => {
            let left = projects_in(left);
            let mut subset: Vec<PathBuf> = previous
                .as_ref()
                .map_or_else(Vec::new, |value| projects_in(&value["waiting_for_merge"]));
            // Only a project that itself failed waits out the retry wait; one no run tried yet
            // (OV170-100: left by a run over another project) converts now.
            let failed_before = previous.as_ref().map_or_else(Vec::new, |value| {
                value["failed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry["project"].as_str().map(PathBuf::from))
                    .collect()
            });
            if let Some(project) = current_project(arguments) {
                if let Some(found) = left.iter().find(|path| same_folder(path, &project)) {
                    let waits = failed_before.iter().any(|path| same_folder(path, found))
                        && recently_failed(&pending);
                    if !waits && !subset.iter().any(|path| same_folder(path, found)) {
                        subset.push(found.clone());
                    }
                }
            }
            if !subset.is_empty() {
                run(&root, false, true, Some(&subset));
            }
        }
        _ if (user_failed || stale.is_empty()) && recently_failed(&pending) => {}
        _ => run(&root, older.is_some(), true, None),
    }
}

fn read_marker(path: &Path) -> Option<serde_json::Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn projects_in(value: &serde_json::Value) -> Vec<PathBuf> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(PathBuf::from))
        .collect()
}

/// The project a command works in: its `--target`, or the working folder.
fn current_project(arguments: &[String]) -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let target = arguments
        .windows(2)
        .find(|pair| pair[0] == "--target")
        .map(|pair| PathBuf::from(&pair[1]));
    Some(match target {
        Some(path) if path.is_absolute() => path,
        Some(path) => cwd.join(path),
        None => cwd,
    })
}

/// Two spellings of one folder (case, separators, `..`); read only when leftovers were found.
fn same_folder(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (std::fs::canonicalize(left), std::fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

/// After `update`, `install --apply` or a handoff completion: the user level is current, so
/// move the registered projects and record the migration.
pub(crate) fn after_command(arguments: &[String], succeeded: bool) {
    if !succeeded || !is_update(arguments) || disabled() {
        return;
    }
    migrate_after(arguments);
    rename_usage_settings(arguments, true);
    refresh_monitor(arguments);
}

/// OV170-255: stored settings and measurement records move to the usage monitor's current
/// names. It does not depend on the done marker, so an earlier 0.17.0 test build is covered
/// too. Every reader takes both forms, so a failure loses nothing and never fails the command;
/// it is tried again on an update or after the retry wait.
fn rename_usage_settings(arguments: &[String], update: bool) {
    // Like the monitor refresh: a developer build never rewrites a real user folder it merely
    // happens to resolve.
    if cfg!(debug_assertions) && !arguments.iter().any(|argument| argument == "--user-root") {
        return;
    }
    let Some(root) = user_root(arguments) else {
        return;
    };
    if !root.join(".hive").is_dir() {
        return;
    }
    if skipped_for_a_link(&root, true) {
        return;
    }
    let current = current_project(arguments);
    for folder in std::iter::once(&root).chain(&current) {
        // Only measurement records: what cannot move now is measured again.
        let _ = hive_core::usage_name_migration::runtime_folder(folder);
    }
    let failure = marker(&root, "usage-names");
    if !update && recently_failed(&failure) {
        return;
    }
    let settings = std::fs::read_to_string(root.join(".hive/config/user-setup.yml"));
    if !settings.is_ok_and(|text| hive_core::usage_name_migration::may_need_rename(&text)) {
        return;
    }
    // Another command, such as a status line, may already be at it.
    let Some(_lock) = lock(&root) else {
        return;
    };
    // The settings belong to a running install or setup too; the next command renames them.
    let Ok(_lease) = crate::user_install::open_user_root_for_setup(&root)
        .and_then(|cap| setup_lock::try_lock(&cap))
    else {
        return;
    };
    let ko = crate::human_output::language() == InterfaceLanguage::Ko;
    match crate::user_setup::store_current_usage_names(&root) {
        Ok(moved) => {
            remove_marker(&root, "usage-names");
            if let Some(backup) = moved {
                let backup = backup.display();
                errln!(
                    "{}",
                    if ko {
                        format!("Hive 설정의 사용량 항목을 새 이름(usage_monitor)으로 이전함(백업: {backup})")
                    } else {
                        format!("Hive moved the usage settings to their current name, usage_monitor (backup: {backup})")
                    }
                );
            }
        }
        Err(reason) => {
            let _ = write_marker(
                &root,
                "usage-names",
                &json!({"schema_version": 1, "status": "failed", "reason": reason}),
            );
            errln!(
                "{}",
                if ko {
                    format!("Hive 설정의 사용량 항목 이름 이전 미완료({reason}). 설정은 그대로 적용되며 `hive update` 때 다시 시도")
                } else {
                    format!("Hive did not rename the usage settings ({reason}). They still apply; `hive update` tries again")
                }
            );
        }
    }
}

fn migrate_after(arguments: &[String]) {
    let Some(root) = user_root(arguments) else {
        return;
    };
    if !root.join(".hive").is_dir() {
        return;
    }
    if skipped_for_a_link(&root, true) {
        return;
    }
    // With a done marker, `hive update` still checks every registered project (`stat` calls),
    // so a marker written over leftover old structure heals on the next update.
    if marker(&root, "done").exists()
        && !registered_projects(&root)
            .iter()
            .any(|project| needs_first_run(project))
    {
        return;
    }
    run(&root, false, false, None);
}

fn recently_failed(pending: &Path) -> bool {
    let failed = std::fs::read(pending)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|value| value["status"] == "failed");
    failed
        && std::fs::metadata(pending)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age < RETRY_AFTER)
}

/// The first-run lock: a file that names the process holding it.
struct Lock {
    folder: Dir,
    name: OsString,
    owner: String,
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Another run took it over: then it is not this run's to remove.
        if names(&self.folder, &self.name, &self.owner) {
            let _ = self.folder.remove_file(&self.name);
        }
    }
}

/// Whether the lock file names this owner.
fn names(folder: &Dir, name: &OsString, owner: &str) -> bool {
    let mut text = String::new();
    folder
        .open_with(name, options().read(true))
        .is_ok_and(|mut file| file.read_to_string(&mut text).is_ok() && text == owner)
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.follow(FollowSymlinks::No);
    options
}

/// This process's number and start, as a lock names them.
fn owner() -> String {
    let this = std::process::id();
    process_started(this).map_or_else(|| this.to_string(), |started| format!("{this} {started}"))
}

/// Whether the run that holds a lock with this text is over. A process that cannot be checked,
/// or a lock without a process number, counts as over only after [`STALE_LOCK`].
fn abandoned(text: &str, modified: Option<SystemTime>) -> bool {
    let mut parts = text.split_whitespace();
    let process = parts.next().and_then(|part| part.parse::<u32>().ok());
    let started = parts.next().and_then(|part| part.parse::<u64>().ok());
    let limit = match process.map(process_liveness) {
        Some(Liveness::Dead) => return true,
        // The system gives a dead run's number to another process sooner or later; the start
        // tells them apart.
        Some(Liveness::Live) => match (started, process.and_then(process_started)) {
            (Some(noted), Some(found)) => return noted != found,
            _ => LONGEST_RUN,
        },
        _ => STALE_LOCK,
    };
    modified
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > limit)
}

/// This version is done, so a `started` note or a lock beside its done marker was left by a run
/// that was killed (OV170-328). A run that is still going holds the lock and keeps both.
fn clear_leftovers(root: &Path) {
    let pending = marker(root, "pending");
    let started = read_marker(&pending).is_some_and(|value| value["status"] == "started");
    if !started && !marker(root, "lock").exists() {
        return;
    }
    if let Some(_lock) = lock(root) {
        if started {
            remove_marker(root, "pending");
        }
    }
}

fn lock(root: &Path) -> Option<Lock> {
    if linked_marker(root).is_some() {
        return None;
    }
    let (folder, name) = marker_place(root, "lock", true).ok()??;
    let owner = owner();
    for _ in 0..2 {
        match folder.open_with(&name, options().write(true).create_new(true)) {
            Ok(mut file) => {
                // Without the number the lock still works, with the wait of an empty one.
                let _ = file.write_all(owner.as_bytes());
                return Some(Lock {
                    folder,
                    name,
                    owner,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                match take_over(&folder, &name, &owner) {
                    // Its run ended in between and removed it.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Ok(true) => {
                        return Some(Lock {
                            folder,
                            name,
                            owner,
                        })
                    }
                    Ok(false) | Err(_) => return None,
                }
            }
            Err(_) => return None,
        }
    }
    None
}

/// Makes an abandoned lock this run's. The file is never removed for that: several commands may
/// have seen the same abandoned lock, and one could remove the lock another just took. The
/// system's own lock on the file lets one of them look and write at a time, and ends with its
/// process; the next one then reads the number of a live run (OV170-338).
fn take_over(folder: &Dir, name: &OsString, owner: &str) -> std::io::Result<bool> {
    let mut file = folder
        .open_with(name, options().read(true).write(true))?
        .into_std();
    if file.try_lock().is_err() {
        return Ok(false);
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    if !abandoned(&text, file.metadata()?.modified().ok()) {
        return Ok(false);
    }
    file.rewind()?;
    file.write_all(owner.as_bytes())?;
    file.set_len(owner.len() as u64)?;
    drop(file);
    // The file this run opened may have been removed by its earlier owner meanwhile.
    Ok(names(folder, name, owner))
}

fn write_marker(root: &Path, suffix: &str, value: &serde_json::Value) -> std::io::Result<()> {
    let refused =
        |reason: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, reason);
    if let Some(link) = linked_marker(root) {
        return Err(refused(format!("{} is a link", link.display())));
    }
    let (folder, name) = marker_place(root, suffix, true)
        .map_err(refused)?
        .ok_or(std::io::ErrorKind::NotFound)?;
    let mut temporary = name.clone();
    temporary.push(".tmp");
    let options = options().write(true).truncate(true).clone();
    open_shared_file(&folder, Path::new(&temporary), &options)?
        .write_all(format!("{value}\n").as_bytes())?;
    folder.rename(&temporary, &folder, &name)
}

/// Every registered project root, read leniently so an older registry shape still lists them.
pub(crate) fn registered_projects(root: &Path) -> Vec<PathBuf> {
    let path = root.join(REGISTRY);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > MAX_REGISTRY_BYTES {
        return Vec::new();
    }
    let Ok(value) = std::fs::read(&path)
        .map_err(|_| ())
        .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).map_err(|_| ()))
    else {
        return Vec::new();
    };
    value["projects"]
        .as_sequence()
        .into_iter()
        .flatten()
        .filter_map(|project| project["root"].as_str().map(PathBuf::from))
        .filter(|path| path.is_absolute())
        .collect()
}

pub(crate) fn today() -> String {
    let days = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
    hive_core::workspace::civil_date(i64::try_from(days).unwrap_or(0))
}

/// What one run did, for the report line and the markers.
#[derive(Debug, Default)]
struct Outcome {
    user_updated: bool,
    /// Host copies older than this package when the user level started (`claude 0.17.0-test.1`).
    hosts_before: Vec<String>,
    user_failure: Option<String>,
    migrated: Vec<PathBuf>,
    /// A merge, rebase or cherry-pick is in progress; converts on a later run by itself.
    waiting: Vec<PathBuf>,
    /// Conversion failed after the backup; retried on a later run.
    failed: Vec<(PathBuf, String)>,
    /// Reported as handled, yet old structure is still there; retried on a later run.
    remaining: Vec<PathBuf>,
    /// Still in the old structure, not tried by this run (it covered other projects).
    untried: Vec<PathBuf>,
    /// Per converted project: each individually chosen Skill the rename table moved or dropped.
    skill_changes: Vec<(PathBuf, Vec<String>)>,
    backup: Option<PathBuf>,
    /// ADR-0031 (Q5): readable old-format files left as written, listed once when the run
    /// that writes the done marker finishes (not again by a later self-healing run).
    old_formats: Vec<super::old_formats::OldFormat>,
}

impl Outcome {
    fn complete(&self) -> bool {
        self.user_failure.is_none()
            && self.failed.is_empty()
            && self.waiting.is_empty()
            && self.remaining.is_empty()
            && self.untried.is_empty()
    }
}

/// The projects an earlier done marker recorded, so a self-healing run keeps them listed.
/// A pending marker keeps the same list (`migrated`) while a run is partial.
fn recorded_projects(root: &Path) -> Vec<String> {
    let mut projects = Vec::new();
    for (suffix, key) in [("done", "projects"), ("pending", "migrated")] {
        for project in read_marker(&marker(root, suffix))
            .and_then(|value| value[key].as_array().cloned())
            .into_iter()
            .flatten()
            .filter_map(|project| project.as_str().map(str::to_owned))
        {
            if !projects.contains(&project) {
                projects.push(project);
            }
        }
    }
    projects
}

/// Earlier lists, this run's converted projects and, when nothing is left, every registered
/// Hive project already in the current structure (`stat` calls only).
fn converted_projects(root: &Path, outcome: &Outcome, complete: bool) -> Vec<String> {
    let mut projects = recorded_projects(root);
    let current = complete.then(|| {
        registered_projects(root)
            .into_iter()
            .filter(|project| project.join(".hive").is_dir() && !needs_first_run(project))
    });
    for project in outcome
        .migrated
        .iter()
        .cloned()
        .chain(current.into_iter().flatten())
    {
        let text = project.display().to_string();
        if !projects.contains(&text) {
            projects.push(text);
        }
    }
    projects
}

/// One migration run under the lock. `only` converts the current project alone (the
/// self-healing check of an ordinary command); otherwise every registered project.
///
/// The done marker is written only when nothing is left: a partial run removes it, writes the
/// pending marker with every project still to convert, and the next run resumes.
fn run(root: &Path, user_level: bool, report_always: bool, only: Option<&[PathBuf]>) {
    let Some(_lock) = lock(root) else {
        return;
    };
    let finished_before = marker(root, "done").exists();
    // Another command is installing now. That is no failure of this update: the markers stay as
    // they are, so the next command finishes it without the wait after a failure (OV170-336).
    let Some(mut outcome) = migrate(root, user_level, only) else {
        return;
    };
    if let Some(subset) = only {
        carry_left_projects(root, subset, user_level, &mut outcome);
    }
    let projects = converted_projects(root, &outcome, outcome.complete());
    // Only a run that refreshed the hosts knows what it left; any other keeps the record.
    let hosts_left = if outcome.user_updated {
        json!({"package_version": env!("HIVE_PACKAGE_VERSION"),
            "hosts": pending_host::behind(root).iter().map(host_label).collect::<Vec<_>>()})
    } else {
        hosts_left(root)
    };
    if outcome.complete() {
        // Listed once: a later run over a finished root keeps the earlier record, silently.
        let old_formats = if finished_before {
            read_marker(&marker(root, "done"))
                .map_or(serde_json::Value::Null, |done| done["old_formats"].clone())
        } else {
            outcome.old_formats = super::old_formats::scan(root, &registered_projects(root));
            super::old_formats::report_value(&outcome.old_formats)
        };
        let written = write_marker(
            root,
            "done",
            &json!({"schema_version": 1, "version": product(), "hosts_left": hosts_left,
                "projects_migrated": projects.len(), "projects": projects,
                "skill_changes": skill_change_record(&outcome),
                "old_formats": old_formats}),
        );
        if written.is_ok() {
            remove_marker(root, "pending");
        }
    } else {
        remove_marker(root, "done");
        // Only a failure waits before the next try; a merge in progress is checked every run.
        let status = if outcome.user_failure.is_some()
            || !outcome.failed.is_empty()
            || !outcome.remaining.is_empty()
        {
            "failed"
        } else {
            "waiting"
        };
        let failed: Vec<_> = outcome
            .failed
            .iter()
            .map(|(path, reason)| json!({"project": path, "reason": reason}))
            .collect();
        let pending_projects: Vec<&PathBuf> = outcome
            .failed
            .iter()
            .map(|(path, _)| path)
            .chain(&outcome.waiting)
            .chain(&outcome.remaining)
            .chain(&outcome.untried)
            .collect();
        let _ = write_marker(
            root,
            "pending",
            &json!({"schema_version": 1, "to_version": product(), "status": status,
                "user_failure": outcome.user_failure, "failed": failed,
                "hosts_left": hosts_left,
                "waiting_for_merge": outcome.waiting, "remaining": outcome.remaining,
                "untried": outcome.untried, "pending_projects": pending_projects,
                "migrated": projects, "skill_changes": skill_change_record(&outcome)}),
        );
    }
    let language = crate::human_output::language();
    if let Some(line) = report(&outcome, language, report_always) {
        errln!("{line}");
    }
    // A host this run could not refresh (closed app, locked folder) is named with its next step.
    if outcome.user_updated {
        if let Some(line) = pending_host::notice(root, language == InterfaceLanguage::Ko) {
            errln!("{line}");
        }
    }
}

/// This run's Skill renames and drops per project, for the markers.
fn skill_change_record(outcome: &Outcome) -> serde_json::Value {
    outcome
        .skill_changes
        .iter()
        .map(|(project, changes)| (project.display().to_string(), json!(changes)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// A run over some projects keeps what an earlier run left in the others: their failure,
/// merge wait or old structure (a `stat` per registered project), so the done marker is
/// written only when nothing is left anywhere.
fn carry_left_projects(root: &Path, subset: &[PathBuf], user_level: bool, outcome: &mut Outcome) {
    let previous = read_marker(&marker(root, "pending"));
    if !user_level && outcome.user_failure.is_none() {
        outcome.user_failure = previous
            .as_ref()
            .and_then(|value| value["user_failure"].as_str().map(str::to_owned));
    }
    let failed: Vec<(PathBuf, String)> = previous
        .as_ref()
        .and_then(|value| value["failed"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some((
                PathBuf::from(entry["project"].as_str()?),
                entry["reason"].as_str().unwrap_or_default().to_owned(),
            ))
        })
        .collect();
    let waiting = previous
        .as_ref()
        .map_or_else(Vec::new, |value| projects_in(&value["waiting_for_merge"]));
    for project in registered_projects(root) {
        if subset.iter().any(|path| same_folder(path, &project)) || !needs_first_run(&project) {
            continue;
        }
        if let Some((_, reason)) = failed.iter().find(|(path, _)| same_folder(path, &project)) {
            outcome.failed.push((project, reason.clone()));
        } else if waiting.iter().any(|path| same_folder(path, &project)) {
            outcome.waiting.push(project);
        } else {
            outcome.untried.push(project);
        }
    }
}

/// `None`: another command holds the setup lock, so nothing was changed.
fn migrate(root: &Path, user_level: bool, only: Option<&[PathBuf]>) -> Option<Outcome> {
    let mut outcome = Outcome::default();
    if user_level {
        // A root or a lock that cannot be used is reported by the update itself.
        let _hold = match crate::user_install::open_user_root_for_setup(root) {
            Ok(cap) => match setup_lock::hold(&cap, INSTALL_WAIT) {
                Ok(hold) => Some(hold),
                Err(reason) if setup_lock::is_busy(&reason) => {
                    errln!(
                        "{}",
                        postponed_line(&reason, crate::human_output::language())
                    );
                    return None;
                }
                Err(_) => None,
            },
            Err(_) => None,
        };
        // OV170-345: a command that turns the monitor on or off, or an older Hive's refresh, is
        // the same kind of overlap: nothing failed, and the next command goes on.
        if !crate::usage_monitor::wait_until_free(root, INSTALL_WAIT) {
            let language = crate::human_output::language();
            let reason = if language == InterfaceLanguage::Ko {
                "사용량 모니터를 바꾸는 중"
            } else {
                "it is changing the usage monitor"
            };
            errln!("{}", postponed_line(reason, language));
            return None;
        }
        outcome.hosts_before = pending_host::behind(root).iter().map(host_label).collect();
        let result = crate::user_setup::first_run_update(root);
        if result.exit_code == 0 {
            outcome.user_updated = true;
            // Told once and recorded as told, so this run has to show it (OV170-402).
            for line in result
                .data
                .iter()
                .filter_map(|data| data["host_version_notice"].as_array())
                .flatten()
                .filter_map(serde_json::Value::as_str)
            {
                errln!("{line}");
            }
        } else {
            outcome.user_failure = Some(result.message);
        }
    }
    let projects = only.map_or_else(|| registered_projects(root), <[PathBuf]>::to_vec);
    // The chosen backup folder (OV170-109). When it cannot be opened, such as an unplugged
    // drive, no project changes: each is reported as failed with the reason.
    let backup_root = match crate::user_install::backup::location::load_path(root)
        .and_then(|location| location.prepare(root))
    {
        Ok(folder) => folder
            .join(today())
            .join(format!("first-run-{}", product())),
        Err(reason) => {
            for project in projects {
                if needs_first_run(&project) {
                    outcome.failed.push((project, reason.clone()));
                }
            }
            return Some(outcome);
        }
    };
    for project in projects {
        let changes = skill_changes(&project);
        match first_run_project(&project, root, &backup_root) {
            FirstRunProject::NotHive => continue,
            FirstRunProject::Current => {}
            FirstRunProject::Migrated | FirstRunProject::Rebuilt => {
                outcome.migrated.push(project.clone());
                if !changes.is_empty() {
                    outcome.skill_changes.push((project.clone(), changes));
                }
            }
            FirstRunProject::WaitsForMerge => {
                outcome.waiting.push(project);
                continue;
            }
            FirstRunProject::Failed { reason } => {
                outcome.failed.push((project, reason));
                continue;
            }
        }
        // Never record done over old structure, whatever the conversion reported (U2).
        if needs_first_run(&project) {
            outcome.migrated.retain(|migrated| migrated != &project);
            outcome
                .skill_changes
                .retain(|(changed, _)| changed != &project);
            outcome.remaining.push(project);
        }
    }
    if backup_root.exists() {
        outcome.backup = Some(backup_root);
    }
    // Project catalog (cross-project knowledge): every registered project gets its catalog
    // entry and card. Derived and idempotent: an unchanged installation writes nothing, and
    // a failure here never blocks the conversion (`hive project list` rebuilds on demand).
    // It does nothing while the Markdown global Wiki is off (`catalog_available` says why);
    // user setup runs it when the Wiki is turned on.
    let _ = crate::project_catalog::refresh_all(root);
    Some(outcome)
}

fn postponed_line(reason: &str, language: InterfaceLanguage) -> String {
    if language == InterfaceLanguage::Ko {
        format!("Aigent Hive: 다른 Hive 명령이 설치 중이라 이번 갱신은 다음 Hive 명령 때 이어서 진행({reason})")
    } else {
        format!("Aigent Hive: another Hive command is installing, so the next Hive command finishes this update ({reason})")
    }
}

/// What the conversion does to an individually chosen Skill list, read before it runs:
/// `old -> new` for each renamed Skill and `name (dropped: reason)` for each removed one.
/// The setup answers' list comes first, then names only the installed settings list.
fn skill_changes(project: &Path) -> Vec<String> {
    let answers = std::fs::read(project.join(".hive/setup-answers.yml"))
        .ok()
        .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok());
    let Some(skills) = answers.as_ref().map(|answers| &answers["skills"]) else {
        return Vec::new();
    };
    if skills["mode"].as_str() != Some("individual") {
        return Vec::new();
    }
    let strings = |values: Option<Vec<String>>| values.unwrap_or_default();
    let mut names = strings(skills["selected"].as_sequence().map(|list| {
        list.iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    }));
    let harness = std::fs::read_to_string(project.join(".hive/config/harness.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok());
    for name in strings(harness.as_ref().and_then(|table| {
        table
            .get("selected_project_skills")?
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
    })) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let Ok(mapping) = hive_projection::map_individual_skill_selection(&names) else {
        return Vec::new();
    };
    mapping
        .renamed
        .iter()
        .map(|(old, new)| format!("{old} -> {new}"))
        .chain(
            mapping
                .dropped
                .iter()
                .map(|(name, reason)| format!("{name} (dropped: {reason})")),
        )
        .collect()
}

/// OV170-313: converted projects whose mediation records Git already tracks.
fn tracked_mediation_part(projects: &[PathBuf], ko: bool) -> Option<String> {
    let names = projects
        .iter()
        .filter(|project| mediation_tracked(project))
        .map(|project| project.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if names.is_empty() {
        return None;
    }
    Some(if ko {
        format!("{names}의 .hive/mediation/ 파일이 이미 Git에 추적 중이라 .gitignore로 숨겨지지 않음: 추적 해제 여부를 사용자에게 질문(Hive는 Git을 바꾸지 않음)")
    } else {
        format!("Git already tracks files under .hive/mediation/ in {names}, which .gitignore cannot hide: ask the user whether to untrack them (Hive changed nothing in Git)")
    })
}

/// One part per converted project whose chosen Skills the rename table moved or dropped.
fn skill_change_parts(outcome: &Outcome, ko: bool) -> Vec<String> {
    let mut parts = Vec::new();
    for (project, changes) in &outcome.skill_changes {
        let name = project.file_name().map_or_else(
            || project.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        parts.push(if ko {
            format!(
                "{name} 직접 고른 Skill 유지·이름 변경({})",
                changes.join("; ")
            )
        } else {
            format!(
                "{name} kept its chosen Skills under new names ({})",
                changes.join("; ")
            )
        });
    }
    parts
}

/// ADR-0031 (Q5): the readable old-format files left as written and the command that prints
/// the AI agent prompt for moving them to the current format.
fn old_format_part(files: &[super::old_formats::OldFormat], ko: bool) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let count = files.len();
    let labels = files
        .iter()
        .map(|file| file.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let command = super::old_formats::COMMAND;
    Some(if ko {
        format!("읽을 수 있는 옛 형식 파일 {count}개는 그대로 둠({labels}), 현재 형식으로 바꾸려면 `{command}`가 보여 주는 프롬프트를 AI 에이전트에 입력")
    } else {
        format!("{count} readable old-format file(s) kept as written ({labels}); to move them to the current format, give an AI agent the prompt `{command}` prints")
    })
}

/// The command that finishes a failed user update. `@latest` is older than a numbered test, so a
/// test package, already installed, finishes with its own update.
fn next_command(package: &str) -> &'static str {
    if package.contains("-test") {
        "hive update --non-interactive --confirm"
    } else {
        super::RESCUE_COMMAND
    }
}

/// One short line, or nothing when an update finished with nothing more to move. No line asks
/// the user to do anything except the rescue command when the user level itself failed; the
/// old-format part only names an optional prompt (ADR-0031).
#[allow(clippy::too_many_lines)]
fn report(outcome: &Outcome, language: InterfaceLanguage, always: bool) -> Option<String> {
    let ko = language == InterfaceLanguage::Ko;
    let version = product();
    if let Some(failure) = &outcome.user_failure {
        let rescue = next_command(env!("HIVE_PACKAGE_VERSION"));
        let hosts = if outcome.hosts_before.is_empty() {
            String::new()
        } else if ko {
            format!(
                " 앱에 남은 옛 Hive 파일: {}.",
                outcome.hosts_before.join(", ")
            )
        } else {
            format!(
                " Older Hive files left in: {}.",
                outcome.hosts_before.join(", ")
            )
        };
        return Some(if ko {
            format!("Hive {version} 첫 실행 이전 미완료: 사용자 설정 갱신 실패({failure}).{hosts} 다음: {rescue}")
        } else {
            format!("Hive {version} first-run migration incomplete: the user update failed ({failure}).{hosts} Next: {rescue}")
        });
    }
    let backup = outcome.backup.as_ref().map_or_else(String::new, |path| {
        if ko {
            format!("(백업: {})", path.display())
        } else {
            format!(" (backup: {})", path.display())
        }
    });
    let mut parts: Vec<String> = Vec::new();
    if outcome.user_updated {
        parts.push(
            if ko {
                "사용자 설정 갱신"
            } else {
                "user settings updated"
            }
            .to_owned(),
        );
    }
    let migrated = outcome.migrated.len();
    if migrated > 0 {
        // Each converted project by name; the count equals the list (done marker too).
        let names = outcome
            .migrated
            .iter()
            .map(|project| {
                project.file_name().map_or_else(
                    || project.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        parts.push(if ko {
            format!("프로젝트 {migrated}개 변환({names})")
        } else {
            format!("{migrated} project(s) moved ({names})")
        });
    }
    parts.extend(skill_change_parts(outcome, ko));
    parts.extend(tracked_mediation_part(&outcome.migrated, ko));
    if let Some(project) = outcome.remaining.first() {
        parts.push(if ko {
            format!(
                "{}에 옛 구조가 남아 다음 Hive 실행 때 다시 시도",
                project.display()
            )
        } else {
            format!(
                "{} still has old structure; the next Hive run tries again",
                project.display()
            )
        });
    }
    if let Some(project) = outcome.waiting.first() {
        parts.push(if ko {
            format!(
                "{}은 진행 중인 병합이 끝나면 다음 Hive 실행 때 자동 변환",
                project.display()
            )
        } else {
            format!(
                "{} converts by itself on the next Hive run after its merge finishes",
                project.display()
            )
        });
    }
    // Every stopped project gets its path and command; other failures retry by themselves.
    let (stopped, failed): (Vec<_>, Vec<_>) = outcome
        .failed
        .iter()
        .map(|(project, reason)| (project, reason, project_stall(project)))
        .partition(|(_, _, stall)| stall.is_some());
    for (project, _, stall) in &stopped {
        if let Some(stall) = stall {
            parts.push(report_line(project, stall, ko));
        }
    }
    if let Some((project, reason, _)) = failed.first() {
        parts.push(if ko {
            format!(
                "{} 변환 실패({reason}), 다음 Hive 실행 때 다시 시도",
                project.display()
            )
        } else {
            format!(
                "{} did not convert ({reason}); the next Hive run tries again",
                project.display()
            )
        });
    }
    if parts.is_empty()
        || (!always
            && migrated == 0
            && outcome.waiting.is_empty()
            && outcome.failed.is_empty()
            && outcome.remaining.is_empty())
    {
        return None;
    }
    // Only beside a report of real work: a rerun over lost markers that converts nothing stays
    // silent, and the done marker keeps the list either way.
    parts.extend(old_format_part(&outcome.old_formats, ko));
    Some(if ko {
        format!("Hive {version} 첫 실행 이전: {}{backup}", parts.join(", "))
    } else {
        format!(
            "Hive {version} first-run migration: {}{backup}",
            parts.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn monitor_refresh_runs_only_after_updates_and_before_ordinary_commands() {
        // Read-only commands never replace a monitor copy: they are skipped before any work.
        for read_only in [
            "update --check",
            "knowledge --help",
            "--version",
            "doctor",
            "check-target --target .",
            "knowledge prompt-context --stdin-json",
            "usage monitor hook --host claude --event PreToolUse --stdin-json",
            "usage monitor remind --host claude --event PostToolBatch --stdin-json",
            "usage monitor remind --host codex --event PostToolUse --stdin-json",
            "usage monitor status --help",
        ] {
            assert_eq!(classify(&args(read_only)), Kind::Skip, "{read_only}");
            assert!(!is_update(&args(read_only)), "{read_only}");
        }
        // Hooks stay fast: noted only, never refreshed before the command.
        assert_eq!(classify(&args("project sync --hook claude")), Kind::Defer);
        // An ordinary first command after `npm install -g` refreshes before it runs; the
        // monitor's own commands (the scheduled `run` included) never replace themselves.
        assert_eq!(classify(&args("knowledge retrieve --query x")), Kind::Run);
        assert!(!monitor_command(&args("knowledge retrieve --query x")));
        assert!(monitor_command(&args("usage monitor run --user-root /r")));
        assert!(monitor_command(&args("usage monitor status --output json")));
        // Every successful update path refreshes after it finished.
        for update in [
            "update",
            "update --scope user --apply",
            "__complete-user-update --user-root /r",
            "install --apply",
        ] {
            assert!(is_update(&args(update)), "{update}");
        }
        // Developer and test builds never touch the monitor of a resolved real user folder.
        assert_eq!(AUTOMATIC_MONITOR_REFRESH, !cfg!(debug_assertions));
    }

    #[test]
    fn monitor_refresh_line_names_the_new_version_or_the_failure_in_both_languages() {
        assert_eq!(monitor_line(&Ok(None), InterfaceLanguage::Ko), None);
        let replaced = Ok(Some(json!({"version":"0.17.0-test.19"})));
        let en = monitor_line(&replaced, InterfaceLanguage::En).unwrap();
        assert!(
            en.contains("0.17.0-test.19") && en.contains("restarted"),
            "{en}"
        );
        let ko = monitor_line(&replaced, InterfaceLanguage::Ko).unwrap();
        assert!(
            ko.contains("0.17.0-test.19") && ko.contains("다시 시작"),
            "{ko}"
        );
        let failed = Err(crate::run::AdapterError::Safety("injected".into()));
        let en = monitor_line(&failed, InterfaceLanguage::En).unwrap();
        assert!(
            en.contains("injected") && en.contains("hive update"),
            "{en}"
        );
        let ko = monitor_line(&failed, InterfaceLanguage::Ko).unwrap();
        assert!(
            ko.contains("injected") && ko.contains("hive update"),
            "{ko}"
        );
        assert!(!en.contains('\n') && !ko.contains('\n'));
    }

    #[test]
    fn every_ordinary_command_runs_and_workers_help_and_update_never_do() {
        assert_eq!(classify(&args("knowledge retrieve --query x")), Kind::Run);
        assert_eq!(classify(&args("project sync --target .")), Kind::Run);
        assert_eq!(classify(&args("project sync --hook claude")), Kind::Defer);
        assert_eq!(classify(&args("setup --scope user")), Kind::Defer);
        assert_eq!(
            classify(&args("setup --scope user --show --output json")),
            Kind::Run
        );
        for skipped in [
            "",
            "--version",
            "update",
            "update --check",
            "uninstall --scope user",
            "__setup-apply-worker",
            "__complete-user-update --user-root /r --interaction terminal",
            "knowledge --help",
            "-V",
            "help",
            "doctor",
            "doctor --target .",
            "check-target --target .",
            "knowledge prompt-context --stdin-json",
            "update --user-root /r --check --output json",
        ] {
            assert_eq!(classify(&args(skipped)), Kind::Skip, "{skipped}");
        }
        assert!(is_update(&args("__complete-user-update --user-root /r")));
        assert!(is_update(&args("update")));
        assert!(is_update(&args(
            "install --scope user --hosts codex --apply"
        )));
        assert!(!is_update(&args("update --check")));
        assert!(!is_update(&args(
            "update --user-root /r --check --output json"
        )));
        assert!(!is_update(&args("update --help")));
        assert!(!is_update(&args("install --scope user --validate")));
    }

    #[test]
    fn the_registry_is_read_leniently() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        let project = root.path().join("p");
        std::fs::write(
            config.join("projects.yml"),
            format!(
                "schema_version: 1\nprojects:\n  - id: p\n    root: {}\n    old_field: kept\n  - id: relative\n    root: some/where\n",
                serde_json::to_string(&project).unwrap()
            ),
        )
        .unwrap();
        assert_eq!(registered_projects(root.path()), vec![project]);
    }

    #[test]
    fn a_complete_run_writes_done_and_a_second_run_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".hive/config")).unwrap();
        write_marker(
            root.path(),
            "pending",
            &json!({"schema_version": 1, "status": "started"}),
        )
        .unwrap();
        run(root.path(), false, true, None);
        assert!(marker(root.path(), "done").exists());
        assert!(!marker(root.path(), "pending").exists());
        assert!(!marker(root.path(), "lock").exists());
        let done = std::fs::read(marker(root.path(), "done")).unwrap();
        // The done marker stops the next command before it reads anything.
        after_command(
            &[
                "update".to_owned(),
                "--user-root".to_owned(),
                root.path().display().to_string(),
            ],
            true,
        );
        assert_eq!(std::fs::read(marker(root.path(), "done")).unwrap(), done);
    }

    #[test]
    fn a_live_lock_skips_and_a_failed_run_waits_before_retrying() {
        let root = tempfile::tempdir().unwrap();
        let held = lock(root.path()).unwrap();
        assert!(lock(root.path()).is_none());
        drop(held);
        assert!(lock(root.path()).is_some());
        write_marker(
            root.path(),
            "pending",
            &json!({"schema_version": 1, "status": "failed"}),
        )
        .unwrap();
        assert!(recently_failed(&marker(root.path(), "pending")));
    }

    #[test]
    fn a_dead_runs_lock_is_taken_over_and_a_live_or_new_empty_one_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let path = marker(root.path(), "lock");
        drop(lock(root.path()).unwrap());
        // No system gives out this number (Windows numbers are multiples of four). Starting and
        // ending a real process here would let it inherit another test's lock for a moment.
        let dead = 999_999_997_u32;
        std::fs::write(&path, dead.to_string()).unwrap();
        let held = lock(root.path()).expect("a dead run's lock");
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .starts_with(&format!("{} ", std::process::id())));
        // This process lives, so its lock stays; so does an empty one younger than the wait.
        assert!(lock(root.path()).is_none());
        drop(held);
        std::fs::write(&path, "").unwrap();
        assert!(lock(root.path()).is_none());
        let old = |age: Duration| {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::now() - age)
                .unwrap();
        };
        old(STALE_LOCK + Duration::from_secs(60));
        assert!(lock(root.path()).is_some());
        // A live process that got a dead run's number does not hold the lock forever.
        std::fs::write(&path, std::process::id().to_string()).unwrap();
        old(STALE_LOCK + Duration::from_secs(60));
        assert!(lock(root.path()).is_none());
        old(LONGEST_RUN + Duration::from_secs(60));
        assert!(lock(root.path()).is_some());
    }

    /// OV170-338: the system gave a dead run's number to another live process.
    #[test]
    fn a_reused_process_number_does_not_hold_the_lock() {
        let root = tempfile::tempdir().unwrap();
        let path = marker(root.path(), "lock");
        drop(lock(root.path()).unwrap());
        let this = std::process::id();
        let started = crate::session::process_started(this).expect("this process's start");
        std::fs::write(&path, format!("{this} {}", started - 1)).unwrap();
        let held = lock(root.path()).expect("the lock of a run that is over");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{this} {started}")
        );
        // The same process still runs, however long ago it took the lock.
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - LONGEST_RUN - Duration::from_secs(60))
            .unwrap();
        assert!(lock(root.path()).is_none());
        drop(held);
        assert!(!path.exists());
    }

    /// OV170-338: commands that all see one abandoned lock at the same moment.
    #[test]
    fn only_one_of_many_commands_takes_over_an_abandoned_lock() {
        const COMMANDS: usize = 8;
        let root = tempfile::tempdir().unwrap();
        let path = marker(root.path(), "lock");
        drop(lock(root.path()).unwrap());
        for round in 0..12 {
            std::fs::write(&path, "999999997").unwrap();
            let together = std::sync::Barrier::new(COMMANDS);
            let held = std::thread::scope(|scope| {
                let commands = (0..COMMANDS)
                    .map(|_| {
                        scope.spawn(|| {
                            together.wait();
                            let held = lock(root.path());
                            // Nobody gives the lock back before everybody has tried.
                            together.wait();
                            held.is_some()
                        })
                    })
                    .collect::<Vec<_>>();
                commands
                    .into_iter()
                    .map(|command| command.join().unwrap())
                    .filter(|held| *held)
                    .count()
            });
            assert_eq!(held, 1, "round {round}");
            assert!(!path.exists(), "round {round}");
        }
    }

    /// OV170-356: first notes written at the same moment leave one whole note. A writer whose
    /// temporary file another one already moved into place may fail; the note is there then.
    #[test]
    fn first_notes_written_at_once_leave_one_whole_note() {
        const COMMANDS: usize = 8;
        let value = json!({"schema_version": 1, "status": "started"});
        for round in 0..100 {
            let root = tempfile::tempdir().unwrap();
            let together = std::sync::Barrier::new(COMMANDS);
            let written = std::thread::scope(|scope| {
                let commands: Vec<_> = (0..COMMANDS)
                    .map(|_| {
                        scope.spawn(|| {
                            together.wait();
                            write_marker(root.path(), "pending", &value).is_ok()
                        })
                    })
                    .collect();
                commands
                    .into_iter()
                    .map(|command| command.join().unwrap())
                    .filter(|written| *written)
                    .count()
            });
            assert!(written > 0, "round {round}");
            let note = read_marker(&marker(root.path(), "pending"));
            assert_eq!(note.as_ref(), Some(&value), "round {round}");
        }
    }

    /// A folder link that needs no special right: a junction on Windows.
    fn link_folder(target: &Path, at: &Path) {
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(at)
            .arg(target)
            .output()
            .unwrap()
            .status
            .success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, at).unwrap();
    }

    /// Everything a first run does with its markers, on a root whose markers it must not touch.
    fn use_every_marker(root: &Path) {
        let command = ["knowledge", "status", "--user-root"]
            .map(str::to_owned)
            .into_iter()
            .chain([root.display().to_string()])
            .collect::<Vec<_>>();
        migrate_before(&command, Kind::Defer);
        migrate_before(&command, Kind::Run);
        migrate_after(&command);
        rename_usage_settings(&command, true);
        run(root, false, false, Some(&[]));
        clear_leftovers(root);
        assert!(lock(root).is_none());
        assert!(write_marker(root, "pending", &json!({"status": "started"})).is_err());
    }

    fn files(folder: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                (
                    entry.file_name().into_string().unwrap(),
                    std::fs::read(entry.path()).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        files.sort();
        files
    }

    /// OV170-338: a linked marker folder leads outside Hive's folder.
    #[test]
    fn a_linked_marker_folder_is_left_alone() {
        for present in [&[][..], &["pending", "lock"], &["done", "pending", "lock"]] {
            let root = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(root.path().join(".hive")).unwrap();
            link_folder(
                outside.path(),
                &root.path().join(".hive").join("migrations"),
            );
            for suffix in present {
                let text = if *suffix == "lock" {
                    "999999997"
                } else {
                    r#"{"status":"started"}"#
                };
                std::fs::write(outside.path().join(format!("{}.{suffix}", product())), text)
                    .unwrap();
            }
            let before = files(outside.path());
            use_every_marker(root.path());
            assert_eq!(files(outside.path()), before);
        }
    }

    /// The same for a link in the place of one marker file, to a file or to a folder.
    #[test]
    fn a_link_in_a_markers_place_is_left_alone() {
        let mut skipped = None;
        for suffix in ["done", "pending", "lock", "usage-names", "pending.tmp"] {
            for to_file in [true, false] {
                let root = tempfile::tempdir().unwrap();
                let outside = tempfile::tempdir().unwrap();
                let target = outside.path().join("mine");
                std::fs::write(&target, r#"{"status":"started"}"#).unwrap();
                let folder = root.path().join(".hive").join("migrations");
                std::fs::create_dir_all(&folder).unwrap();
                let at = folder.join(format!("{}.{suffix}", product()));
                if to_file {
                    #[cfg(windows)]
                    let linked = std::os::windows::fs::symlink_file(&target, &at);
                    #[cfg(unix)]
                    let linked = std::os::unix::fs::symlink(&target, &at);
                    if let Err(error) = linked {
                        skipped = Some(error);
                        continue;
                    }
                } else {
                    link_folder(outside.path(), &at);
                }
                let before = files(outside.path());
                use_every_marker(root.path());
                assert_eq!(files(outside.path()), before, "{suffix} {to_file}");
                assert!(at.is_symlink(), "{suffix} {to_file}");
                let left = std::fs::read_dir(&folder).unwrap().count();
                assert_eq!(left, 1, "{suffix} {to_file}");
            }
        }
        if let Some(error) = skipped {
            // Written past the test harness, which hides the output of a passing test.
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED the file link cases: this account cannot create one: {error}"
            );
        }
    }

    #[test]
    fn a_started_note_beside_the_done_marker_is_cleared_unless_a_run_is_going() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".hive")).unwrap();
        let command: Vec<String> = [
            "knowledge",
            "status",
            "--user-root",
            &root.path().display().to_string(),
        ]
        .map(str::to_owned)
        .to_vec();
        let write = |suffix: &str, status: &str| {
            write_marker(root.path(), suffix, &json!({"status": status})).unwrap();
        };
        write("done", "done");
        write("pending", "started");
        let going = lock(root.path()).unwrap();
        migrate_before(&command, Kind::Run);
        assert!(marker(root.path(), "pending").exists());
        drop(going);
        migrate_before(&command, Kind::Run);
        assert!(!marker(root.path(), "pending").exists());
        assert!(!marker(root.path(), "lock").exists());
        // A failed run's note keeps its own retry.
        write("pending", "failed");
        migrate_before(&command, Kind::Run);
        assert!(marker(root.path(), "pending").exists());
    }

    /// The files an install of an earlier numbered test of this product leaves for one host.
    fn earlier_test(root: &Path) -> String {
        let older = format!("{}-test.1", product());
        let write = |path: &str, value: serde_json::Value| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, value.to_string()).unwrap();
        };
        write(
            ".hive/install/claude.json",
            json!({"product_version": product()}),
        );
        write(
            ".hive/marketplaces/claude/plugins/aigent-hive/.claude-plugin/plugin.json",
            json!({"version": older}),
        );
        older
    }

    /// OV170-299: after `npm install -g` between two tests of one product version, the done
    /// marker of that product does not hide the older host copy. A failed refresh names the
    /// host and the next command, and waits before the next try.
    #[test]
    fn an_earlier_test_copy_starts_the_update_although_the_product_is_done() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let older = earlier_test(root);
        write_marker(root, "done", &json!({"schema_version": 1})).unwrap();
        assert_eq!(older_installation(root), None, "same product version");
        let stale = stale_hosts(root);
        assert_eq!(
            stale.iter().map(host_label).collect::<Vec<_>>(),
            vec![format!("claude {older}")]
        );
        let command = |text: &str| {
            let mut command = args(text);
            command.extend(["--user-root".to_owned(), root.display().to_string()]);
            command
        };
        // Hooks and setup leave it to an ordinary command, without writing.
        migrate_before(&command("setup --apply"), Kind::Defer);
        assert!(marker(root, "done").exists() && !marker(root, "pending").exists());
        // This root has no saved settings, so the update cannot finish: nothing says done.
        migrate_before(&command("project list"), Kind::Run);
        assert!(!marker(root, "done").exists());
        let pending = marker(root, "pending");
        assert!(read_marker(&pending).unwrap()["user_failure"].is_string());
        assert!(recently_failed(&pending));
        // A project an earlier run left behind does not hold the host copies back.
        write_marker(
            root,
            "pending",
            &json!({"status": "failed", "user_failure": null, "pending_projects": ["/w/left"]}),
        )
        .unwrap();
        migrate_before(&command("project list"), Kind::Run);
        assert!(read_marker(&pending).unwrap()["user_failure"].is_string());
        // After the wait the user level is tried again, never recorded as done without it.
        std::fs::File::options()
            .write(true)
            .open(&pending)
            .unwrap()
            .set_modified(SystemTime::now() - RETRY_AFTER * 2)
            .unwrap();
        migrate_before(&command("project list"), Kind::Run);
        assert!(!marker(root, "done").exists());
        assert!(read_marker(&pending).unwrap()["user_failure"].is_string());
    }

    /// OV170-299: a copy a finished run could not move is not tried by every later command.
    #[test]
    fn a_copy_left_by_a_finished_run_is_not_tried_again_by_the_same_package() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let label = format!("claude {}", earlier_test(root));
        for (package, hosts, tried) in [
            (env!("HIVE_PACKAGE_VERSION"), json!([label]), false),
            (env!("HIVE_PACKAGE_VERSION"), json!([]), true),
            ("0.0.1-test.1", json!([label]), true),
        ] {
            write_marker(
                root,
                "done",
                &json!({"hosts_left": {"package_version": package, "hosts": hosts}}),
            )
            .unwrap();
            assert_eq!(!stale_hosts(root).is_empty(), tried, "{package} {hosts}");
        }
    }

    #[test]
    fn a_failed_user_update_names_the_old_copies_and_a_command_that_is_not_a_downgrade() {
        let outcome = Outcome {
            user_failure: Some("locked".to_owned()),
            hosts_before: vec!["claude 0.17.0-test.28".to_owned()],
            ..Outcome::default()
        };
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let line = report(&outcome, language, true).unwrap();
            assert!(line.contains("claude 0.17.0-test.28"), "{line}");
            assert!(!line.contains('\n'), "{line}");
        }
        assert_eq!(next_command("0.17.0"), super::super::RESCUE_COMMAND);
        assert_eq!(
            next_command("0.17.0-test.30"),
            "hive update --non-interactive --confirm"
        );
    }

    /// U2 (OV170-099): the line names every converted project; the count matches the list.
    #[test]
    fn the_report_names_each_converted_project() {
        let outcome = Outcome {
            migrated: vec![PathBuf::from("/w/alpha"), PathBuf::from("/w/beta")],
            ..Outcome::default()
        };
        let line = report(&outcome, InterfaceLanguage::En, false).unwrap();
        assert!(line.contains("2 project(s) moved (alpha, beta)"), "{line}");
        let line = report(&outcome, InterfaceLanguage::Ko, false).unwrap();
        assert!(line.contains("프로젝트 2개 변환(alpha, beta)"), "{line}");
    }

    /// U2 (OV170-099): old structure left after a run keeps the run pending: no done marker
    /// (an earlier one is removed), and the pending marker names the project.
    #[test]
    fn leftover_structure_writes_no_done_marker() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        // Not a real project: `.hive` without project files, in a folder sync cannot convert.
        let project = root.path().join("left");
        std::fs::create_dir_all(project.join(".hive")).unwrap();
        std::fs::write(
            config.join("projects.yml"),
            format!(
                "schema_version: 1\nprojects:\n  - id: left\n    root: {}\n",
                serde_json::to_string(&project).unwrap()
            ),
        )
        .unwrap();
        write_marker(
            root.path(),
            "done",
            &json!({"schema_version": 1, "projects_migrated": 0}),
        )
        .unwrap();
        assert!(needs_first_run(&project));
        run(root.path(), false, false, None);
        assert!(!marker(root.path(), "done").exists());
        let pending: serde_json::Value =
            serde_json::from_slice(&std::fs::read(marker(root.path(), "pending")).unwrap())
                .unwrap();
        assert_eq!(pending["pending_projects"], json!([project]));
        assert_eq!(pending["status"], "failed");
    }

    /// U2 (OV170-099): a project that fails every time keeps the run pending, yet a command in
    /// another folder never reruns the migration. Retries happen only in that project (after
    /// the retry wait) and on `hive update`.
    #[test]
    fn a_failing_project_is_retried_only_in_itself_and_on_update() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let config = root.join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        // `.hive` with no project files: the conversion fails on every attempt.
        let failing = root.join("failing");
        std::fs::create_dir_all(failing.join(".hive")).unwrap();
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(
            config.join("projects.yml"),
            format!(
                "schema_version: 1\nprojects:\n  - id: failing\n    root: {}\n",
                serde_json::to_string(&failing).unwrap()
            ),
        )
        .unwrap();
        let pending = marker(&root, "pending");
        let seed = |age: Duration| {
            write_marker(
                &root,
                "pending",
                &json!({"schema_version": 1, "status": "failed", "probe": true,
                    "failed": [{"project": failing, "reason": "locked"}],
                    "waiting_for_merge": [], "remaining": [], "pending_projects": [failing]}),
            )
            .unwrap();
            std::fs::File::options()
                .write(true)
                .open(&pending)
                .unwrap()
                .set_modified(SystemTime::now() - age)
                .unwrap();
        };
        let probed = || read_marker(&pending).unwrap()["probe"] == true;
        let command = |target: &Path| {
            args(&format!(
                "migration guide --target {} --user-root {}",
                target.display(),
                root.display()
            ))
        };
        let hour = Duration::from_secs(3600);

        // Another folder: no migration at all, however old the failure is.
        seed(hour);
        for _ in 0..3 {
            before_command(&command(&elsewhere));
        }
        assert!(probed(), "a command elsewhere reran the migration");
        assert!(!root.join("hive-backups").exists());

        // In the failing project after the retry wait: one retry, which still fails.
        before_command(&command(&failing));
        assert!(!probed(), "the failing project was not retried");
        assert!(!marker(&root, "done").exists());
        let after = read_marker(&pending).unwrap();
        assert_eq!(after["status"], "failed");
        assert_eq!(after["pending_projects"], json!([failing]));

        // Within the retry wait, even the failing project waits.
        seed(Duration::ZERO);
        before_command(&command(&failing));
        assert!(probed(), "retried before the wait was over");

        // `hive update` always retries.
        after_command(
            &args(&format!("update --user-root {}", root.display())),
            true,
        );
        assert!(!probed(), "`hive update` did not retry");
        assert!(!marker(&root, "done").exists());
    }

    /// OV170-100: a project left only because a run covered another project (untried) is not
    /// held by the retry wait: the first command in it converts it right away.
    #[test]
    fn an_untried_project_converts_on_its_first_command() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let config = root.join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        let untried = root.join("untried");
        std::fs::create_dir_all(untried.join(".hive")).unwrap();
        std::fs::write(
            config.join("projects.yml"),
            format!(
                "schema_version: 1\nprojects:\n  - id: untried\n    root: {}\n",
                serde_json::to_string(&untried).unwrap()
            ),
        )
        .unwrap();
        write_marker(
            &root,
            "pending",
            &json!({"schema_version": 1, "status": "waiting", "probe": true, "failed": [],
                "waiting_for_merge": [], "remaining": [], "untried": [untried],
                "pending_projects": [untried]}),
        )
        .unwrap();
        before_command(&args(&format!(
            "migration guide --target {} --user-root {}",
            untried.display(),
            root.display()
        )));
        let pending = read_marker(&marker(&root, "pending")).unwrap();
        assert!(pending.get("probe").is_none(), "the untried project waited");
    }

    #[test]
    fn the_report_names_each_renamed_and_dropped_chosen_skill() {
        let temporary = tempfile::tempdir().unwrap();
        let project = temporary.path().join("chosen");
        std::fs::create_dir_all(project.join(".hive/config")).unwrap();
        // Synthetic older shape: an individual list under names 0.17.0 renamed.
        std::fs::write(
            project.join(".hive/setup-answers.yml"),
            "skills:\n  mode: individual\n  selected:\n  - knowledge-recall\n  - run-checkpoint\n  - run-resume\n  - gone-skill\n",
        )
        .unwrap();
        std::fs::write(
            project.join(".hive/config/harness.toml"),
            "selected_project_skills = [\"judge-evidence\", \"knowledge-recall\"]\n",
        )
        .unwrap();
        let changes = skill_changes(&project);
        assert_eq!(
            changes,
            [
                "run-checkpoint -> athena",
                "run-resume -> athena",
                "judge-evidence -> advisor",
                "gone-skill (dropped: removed, with no replacement in the rename table)",
            ]
        );
        let outcome = Outcome {
            migrated: vec![project.clone()],
            skill_changes: vec![(project, changes)],
            ..Outcome::default()
        };
        let line = report(&outcome, InterfaceLanguage::En, false).unwrap();
        assert!(
            line.contains("run-checkpoint -> athena; run-resume -> athena"),
            "{line}"
        );
        assert!(!line.contains('\n'));
        // A recommended choice is not an individual list: nothing to name.
        std::fs::write(
            temporary.path().join("chosen/.hive/setup-answers.yml"),
            "skills:\n  mode: recommended\n  recommended_suite: daily-work\n",
        )
        .unwrap();
        assert_eq!(
            skill_changes(&temporary.path().join("chosen")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_report_is_one_line() {
        let mut outcome = Outcome {
            user_updated: true,
            ..Outcome::default()
        };
        let line = report(&outcome, InterfaceLanguage::Ko, true).unwrap();
        assert!(line.starts_with("Hive "), "{line}");
        assert!(!line.contains('\n'));
        assert!(report(&outcome, InterfaceLanguage::En, false).is_none());
        outcome.waiting.push(PathBuf::from("/p"));
        let line = report(&outcome, InterfaceLanguage::En, false).unwrap();
        assert!(line.contains("after its merge finishes"), "{line}");
        assert!(
            !line.contains("Next:"),
            "a merge in progress asks nothing: {line}"
        );
        outcome.user_failure = Some("broken".to_owned());
        let line = report(&outcome, InterfaceLanguage::En, false).unwrap();
        assert!(
            line.ends_with("Next: npx -y aigent-hive@latest update --confirm"),
            "{line}"
        );
    }

    #[test]
    fn readable_old_formats_are_listed_once_with_the_prompt_command_and_kept_as_written() {
        let root = tempfile::tempdir().unwrap();
        let setup = root.path().join(".hive/config/user-setup.yml");
        std::fs::create_dir_all(setup.parent().unwrap()).unwrap();
        let old = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/schema-corpus/user-setup/v1/0.13-operational.yml"),
        )
        .unwrap();
        std::fs::write(&setup, &old).unwrap();
        write_marker(
            root.path(),
            "pending",
            &json!({"schema_version": 1, "status": "started"}),
        )
        .unwrap();
        run(root.path(), false, true, None);
        assert_eq!(std::fs::read(&setup).unwrap(), old, "kept as written");
        let done = read_marker(&marker(root.path(), "done")).unwrap();
        let listed = &done["old_formats"];
        assert_eq!(listed["files"][0]["path"], "~/.hive/config/user-setup.yml");
        assert_eq!(listed["files"][0]["schema_version"], 1);
        assert_eq!(listed["command"], super::super::old_formats::COMMAND);
        assert!(listed["agent_prompt"]
            .as_str()
            .unwrap()
            .contains("schemas/user-setup.schema.json"));

        // The report line names the files and the command in both languages, on one line.
        let mut outcome = Outcome {
            old_formats: super::super::old_formats::scan(root.path(), &[]),
            ..Outcome::default()
        };
        assert_eq!(
            report(&outcome, InterfaceLanguage::En, true),
            None,
            "never a line of its own"
        );
        outcome.migrated.push(PathBuf::from("/work/p"));
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let line = report(&outcome, language, false).unwrap();
            assert!(line.contains("~/.hive/config/user-setup.yml"), "{line}");
            assert!(line.contains("`hive migration old-formats`"), "{line}");
            assert!(!line.contains('\n'));
        }
        // A later run over a finished root (self-healing) keeps the record and lists nothing
        // again: the old file is still there, yet only the first finishing run scans.
        run(root.path(), false, true, None);
        let again = read_marker(&marker(root.path(), "done")).unwrap();
        assert_eq!(&again["old_formats"], listed);
        // Without old formats the done marker carries none.
        let clean = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(clean.path().join(".hive/config")).unwrap();
        run(clean.path(), false, true, None);
        let done = read_marker(&marker(clean.path(), "done")).unwrap();
        assert_eq!(done["old_formats"], serde_json::Value::Null);
    }

    /// OV170-336: a busy setup lock leaves the markers as they are, so the next command goes on
    /// at once instead of waiting [`RETRY_AFTER`] after a failure.
    #[test]
    fn a_busy_setup_lock_is_no_failed_update() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        std::fs::create_dir_all(root.join(".hive/config")).unwrap();
        write_marker(
            root,
            "pending",
            &json!({"schema_version": 1, "status": "started"}),
        )
        .unwrap();
        let before = std::fs::read(marker(root, "pending")).unwrap();
        let cap = crate::user_install::open_user_root_for_setup(root).unwrap();
        let lease = setup_lock::lock(&cap).unwrap();
        run(root, true, true, None);
        assert_eq!(std::fs::read(marker(root, "pending")).unwrap(), before);
        assert!(!recently_failed(&marker(root, "pending")));
        assert!(!marker(root, "done").exists());
        assert!(!marker(root, "lock").exists());
        drop(lease);
        // OV170-345: the monitor's own lock, held by a command that does not hold the first one.
        let monitor = root.join(".hive/runtime/usage-monitor/control.lock");
        std::fs::create_dir_all(monitor.parent().unwrap()).unwrap();
        let other = std::fs::File::create(&monitor).unwrap();
        other.try_lock().unwrap();
        run(root, true, true, None);
        assert_eq!(std::fs::read(marker(root, "pending")).unwrap(), before);
        assert!(!recently_failed(&marker(root, "pending")));
        drop(other);
        run(root, true, true, None);
        assert_ne!(std::fs::read(marker(root, "pending")).unwrap(), before);
    }
}
