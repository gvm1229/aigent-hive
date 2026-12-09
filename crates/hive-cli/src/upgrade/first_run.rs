//! OV170-089 U2: the first command of a newer Hive finishes an older installation.
//!
//! An older Hive reaches this program three ways: a handoff from the old `hive update`, a plain
//! `npm install -g`, or `npx`. Whichever command runs first finds the older installation (an
//! installed host manifest older than this product, a `pending` marker from an interrupted
//! run, or old structure left in a registered project after the markers were lost), finishes the user-level update without questions, then moves every project registered
//! in `~/.hive/config/projects.yml` to this Hive's structure. `~/.hive/migrations/<version>.done`
//! is written only after everything succeeded; until then the `pending` marker makes the next
//! command resume. Output is one short line on stderr, so JSON on stdout stays unchanged.
use crate::project_upgrade::{first_run_project, needs_first_run, FirstRunProject};
use crate::user_setup::InterfaceLanguage;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MARKERS: &str = ".hive/migrations";
const REGISTRY: &str = ".hive/config/projects.yml";
const MAX_REGISTRY_BYTES: u64 = 1024 * 1024;
/// Turns the first-run migration off for one process (`off`).
pub(crate) const SWITCH: &str = "HIVE_FIRST_RUN_MIGRATION";
/// A lock older than this belongs to a run that died; the next command takes over.
const STALE_LOCK: Duration = Duration::from_mins(30);
/// After a failed attempt, commands wait this long before trying again.
const RETRY_AFTER: Duration = Duration::from_mins(10);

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
        || arguments.iter().any(|argument| argument == "--help")
    {
        return Kind::Skip;
    }
    // Setup and install do the user-level work themselves; hooks must stay fast.
    if matches!(first, "setup" | "install" | "hook")
        || arguments.iter().any(|argument| argument == "--hook")
    {
        return Kind::Defer;
    }
    Kind::Run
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
        Some("update") => arguments.get(1).map(String::as_str) != Some("--check"),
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

/// The oldest installed host manifest, when it is older than this product.
fn older_installation(root: &Path) -> Option<String> {
    let installed = crate::user_install::oldest_installed_product_version(root)?;
    let older = release(&installed)? < release(product())?;
    older.then_some(installed)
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

/// Before a command: finish an older installation, or note it for a later command.
pub(crate) fn before_command(arguments: &[String]) {
    let kind = classify(arguments);
    if kind == Kind::Skip || disabled() {
        return;
    }
    let Some(root) = user_root(arguments) else {
        return;
    };
    if !root.join(".hive").is_dir() || marker(&root, "done").exists() {
        return;
    }
    let older = older_installation(&root);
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
    if kind == Kind::Defer || recently_failed(&pending) {
        return;
    }
    run(&root, older.is_some(), true);
}

/// After `update`, `install --apply` or a handoff completion: the user level is current, so
/// move the registered projects and record the migration.
pub(crate) fn after_command(arguments: &[String], succeeded: bool) {
    if !succeeded || !is_update(arguments) || disabled() {
        return;
    }
    let Some(root) = user_root(arguments) else {
        return;
    };
    if !root.join(".hive").is_dir() || marker(&root, "done").exists() {
        return;
    }
    run(&root, false, false);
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

struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lock(root: &Path) -> Option<Lock> {
    let path = marker(root, "lock");
    std::fs::create_dir_all(path.parent()?).ok()?;
    for _ in 0..2 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Some(Lock(path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                    .is_some_and(|age| age > STALE_LOCK);
                if !stale || std::fs::remove_file(&path).is_err() {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    None
}

fn write_marker(root: &Path, suffix: &str, value: &serde_json::Value) -> std::io::Result<()> {
    let path = marker(root, suffix);
    std::fs::create_dir_all(path.parent().expect("marker folder"))?;
    let temporary = path.with_extension(format!("{suffix}.tmp"));
    std::fs::write(&temporary, format!("{value}\n"))?;
    std::fs::rename(&temporary, &path)
}

/// Every registered project root, read leniently so an older registry shape still lists them.
fn registered_projects(root: &Path) -> Vec<PathBuf> {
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

fn today() -> String {
    let days = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
    hive_core::workspace::civil_date(i64::try_from(days).unwrap_or(0))
}

/// What one run did, for the report line and the markers.
#[derive(Debug, Default)]
struct Outcome {
    user_updated: bool,
    user_failure: Option<String>,
    migrated: Vec<PathBuf>,
    /// A merge, rebase or cherry-pick is in progress; converts on a later run by itself.
    waiting: Vec<PathBuf>,
    /// Conversion failed after the backup; retried on a later run.
    failed: Vec<(PathBuf, String)>,
    backup: Option<PathBuf>,
}

fn run(root: &Path, user_level: bool, report_always: bool) {
    let Some(_lock) = lock(root) else {
        return;
    };
    let outcome = migrate(root, user_level);
    let complete =
        outcome.user_failure.is_none() && outcome.failed.is_empty() && outcome.waiting.is_empty();
    if complete {
        let written = write_marker(
            root,
            "done",
            &json!({"schema_version": 1, "version": product(),
                "projects_migrated": outcome.migrated.len()}),
        );
        if written.is_ok() {
            let _ = std::fs::remove_file(marker(root, "pending"));
        }
    } else {
        // Only a failure waits before the next try; a merge in progress is checked every run.
        let status = if outcome.user_failure.is_some() || !outcome.failed.is_empty() {
            "failed"
        } else {
            "waiting"
        };
        let failed: Vec<_> = outcome
            .failed
            .iter()
            .map(|(path, reason)| json!({"project": path, "reason": reason}))
            .collect();
        let _ = write_marker(
            root,
            "pending",
            &json!({"schema_version": 1, "to_version": product(), "status": status,
                "user_failure": outcome.user_failure, "failed": failed,
                "waiting_for_merge": outcome.waiting}),
        );
    }
    if let Some(line) = report(&outcome, crate::human_output::language(), report_always) {
        eprintln!("{line}");
    }
}

fn migrate(root: &Path, user_level: bool) -> Outcome {
    let mut outcome = Outcome::default();
    if user_level {
        let result = crate::user_setup::first_run_update(root);
        if result.exit_code == 0 {
            outcome.user_updated = true;
        } else {
            outcome.user_failure = Some(result.message);
        }
    }
    let backup_root = root
        .join("hive-backups")
        .join(today())
        .join(format!("first-run-{}", product()));
    for project in registered_projects(root) {
        match first_run_project(&project, root, &backup_root) {
            FirstRunProject::NotHive | FirstRunProject::Current => {}
            FirstRunProject::Migrated | FirstRunProject::Rebuilt => {
                outcome.migrated.push(project);
            }
            FirstRunProject::WaitsForMerge => outcome.waiting.push(project),
            FirstRunProject::Failed { reason } => outcome.failed.push((project, reason)),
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
    outcome
}

/// One short line, or nothing when an update finished with nothing more to move. No line asks
/// the user to do anything except the rescue command when the user level itself failed.
fn report(outcome: &Outcome, language: InterfaceLanguage, always: bool) -> Option<String> {
    let ko = language == InterfaceLanguage::Ko;
    let version = product();
    let rescue = super::RESCUE_COMMAND;
    if let Some(failure) = &outcome.user_failure {
        return Some(if ko {
            format!("Hive {version} 첫 실행 이전 미완료: 사용자 설정 갱신 실패({failure}). 다음: {rescue}")
        } else {
            format!("Hive {version} first-run migration incomplete: the user update failed ({failure}). Next: {rescue}")
        });
    }
    let backup = outcome.backup.as_ref().map_or_else(String::new, |path| {
        if ko {
            format!("(백업: {})", path.display())
        } else {
            format!(" (backup: {})", path.display())
        }
    });
    let mut parts = Vec::new();
    if outcome.user_updated {
        parts.push(if ko {
            "사용자 설정 갱신".to_owned()
        } else {
            "user settings updated".to_owned()
        });
    }
    let migrated = outcome.migrated.len();
    if migrated > 0 {
        parts.push(if ko {
            format!("프로젝트 {migrated}개 변환")
        } else {
            format!("{migrated} project(s) moved")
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
    if let Some((project, reason)) = outcome.failed.first() {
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
        || (!always && migrated == 0 && outcome.waiting.is_empty() && outcome.failed.is_empty())
    {
        return None;
    }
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
    fn every_ordinary_command_runs_and_workers_help_and_update_never_do() {
        assert_eq!(classify(&args("knowledge retrieve --query x")), Kind::Run);
        assert_eq!(classify(&args("project sync --target .")), Kind::Run);
        assert_eq!(classify(&args("project sync --hook claude")), Kind::Defer);
        assert_eq!(classify(&args("setup --scope user")), Kind::Defer);
        for skipped in [
            "",
            "--version",
            "update",
            "update --check",
            "uninstall --scope user",
            "__setup-apply-worker",
            "__complete-user-update --user-root /r --interaction terminal",
            "knowledge --help",
        ] {
            assert_eq!(classify(&args(skipped)), Kind::Skip, "{skipped}");
        }
        assert!(is_update(&args("__complete-user-update --user-root /r")));
        assert!(is_update(&args("update")));
        assert!(is_update(&args(
            "install --scope user --hosts codex --apply"
        )));
        assert!(!is_update(&args("update --check")));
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
        run(root.path(), false, true);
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
}
