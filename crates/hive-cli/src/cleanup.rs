//! Hades cleanup: Hive removes every temporary item it created once its use is over, on its own
//! and by default, with no separate cleanup command.
//!
//! The rules live in `hive_core::state_registry::CLEANUP_TARGETS`. User data, user-facing
//! backups, items inside their retention window, unfinished records a recovery may need and
//! items another process has locked always stay. One engine serves both callers:
//! [`before_command`] runs it before ordinary commands (bounded, best effort, never failing the
//! command) and the command's result names every removed item in a Hades notice; `hive storage`
//! lists what is still waiting and why, and `hive prune` previews and runs the same rules.
use hive_core::state_registry::{
    Base, Cleanup, CleanupTarget, CLEANUP_TARGETS, REPLACEMENT_PENDING, REPLACEMENT_RETIRED,
    STALE_AFTER_DAYS,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

mod orphans;
mod registered;
pub(crate) mod registry;
mod worktrees;

pub(crate) use registered::Probes;

const DAY: u64 = 86_400;
/// At most this many removals per automatic run; the rest wait for the next command.
const MAX_AUTOMATIC: usize = 100;
/// Folders in one day of `.hive/quarantine/` that hold what the user had in Hive's folders:
/// moved by an update, by a removal, and out of the place of a plugin file.
const USER_FILES: [&str; 3] = [
    crate::user_install::ADDED_FILES_FOLDER,
    crate::user_install::REMOVAL_FOLDER,
    "marketplaces",
];
const MAX_RECORD_BYTES: u64 = 1024 * 1024;

/// What the automatic run before this command removed, for the command's result.
#[cfg(not(test))]
static AUTOMATIC: Mutex<Option<Value>> = Mutex::new(None);
#[cfg(test)]
thread_local! {
    /// Per test thread, so parallel tests never take each other's outcome.
    static AUTOMATIC: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

#[cfg(not(test))]
fn with_automatic<T>(change: impl FnOnce(&mut Option<Value>) -> T) -> Option<T> {
    AUTOMATIC.lock().ok().map(|mut slot| change(&mut slot))
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps)]
fn with_automatic<T>(change: impl FnOnce(&mut Option<Value>) -> T) -> Option<T> {
    Some(AUTOMATIC.with(|slot| change(&mut slot.borrow_mut())))
}

/// The folders the rules apply to.
pub(crate) struct Roots {
    /// User root and project roots that already hold `.hive/`.
    pub(crate) hive: Vec<PathBuf>,
    /// The Windows direct-install prefix, when this program runs from one.
    pub(crate) prefix: Option<PathBuf>,
    /// The temporary folder, only alongside a direct-install prefix.
    pub(crate) temp: Option<PathBuf>,
}

impl Roots {
    pub(crate) fn for_user_root(user_root: &Path) -> Self {
        let prefix = install_prefix();
        Self {
            hive: vec![user_root.to_path_buf()],
            temp: prefix.as_ref().map(|_| std::env::temp_dir()),
            prefix,
        }
    }

    fn of(&self, base: Base) -> Vec<&Path> {
        match base {
            Base::HiveRoot | Base::GitRepository => {
                self.hive.iter().map(PathBuf::as_path).collect()
            }
            Base::InstallPrefix => self.prefix.as_deref().into_iter().collect(),
            Base::TempDir => self.temp.as_deref().into_iter().collect(),
        }
    }
}

/// `<prefix>` when this program is `<prefix>/bin/hive.exe` of a direct install.
fn install_prefix() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
    let bin = executable.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let prefix = bin.parent()?;
    prefix
        .join("share/aigent-hive")
        .is_dir()
        .then(|| prefix.to_path_buf())
}

/// Result of one pass over the rules.
#[derive(Debug, Default)]
pub(crate) struct Report {
    /// Would be removed (preview only).
    pub(crate) candidates: Vec<Value>,
    /// Removed, as exact paths.
    pub(crate) removed: Vec<String>,
    /// Merged lane branches deleted after their worktree was removed.
    pub(crate) branches: Vec<Value>,
    /// Removal was attempted and failed.
    pub(crate) skipped: Vec<Value>,
    /// Still waiting: in use, locked, unfinished or inside a retention window.
    pub(crate) pending: Vec<Value>,
    /// Folders that could not be read, and Git failures; each distinct problem once per run.
    pub(crate) errors: Vec<String>,
    /// Folders Hades never removes because nothing registered them, listed for the user.
    pub(crate) unregistered: Vec<Value>,
    /// Every removal and failed removal with its path, kind and reason; an applying run appends
    /// these to the cleanup log.
    pub(crate) log: Vec<Value>,
    /// The idle time an agent worktree needs before removal, when a registry was read.
    pub(crate) worktree_idle_hours: Option<u32>,
}

impl Report {
    /// Removals so far, counted against the per-run cap.
    fn removals(&self) -> usize {
        self.removed.len() + self.branches.len()
    }

    /// Whether an earlier rule already named this path as removable or waiting.
    fn lists(&self, path: &str) -> bool {
        self.candidates
            .iter()
            .chain(&self.pending)
            .any(|item| item["path"] == path)
    }

    /// Note a problem once, however many rules meet it in this run.
    fn error(&mut self, message: String) {
        if !self.errors.contains(&message) {
            self.errors.push(message);
        }
    }

    /// Record a removal with the reason that allowed it.
    fn removed_because(&mut self, path: String, kind: &str, reason: &str) {
        self.log
            .push(json!({"action": "removed", "path": path, "kind": kind, "reason": reason}));
        self.removed.push(path);
    }

    /// Record a removal that was attempted and failed.
    fn skipped_because(&mut self, path: &str, kind: &str, reason: &str) {
        self.log
            .push(json!({"action": "skipped", "path": path, "kind": kind, "reason": reason}));
        self.skipped.push(json!({"path": path, "reason": reason}));
    }
}

fn product() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `base` joined with a `/`-separated relative path, one component at a time, so reported
/// paths use the platform separator throughout.
fn under(base: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .filter(|part| !part.is_empty())
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

fn show(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn pending(path: &Path, target: &CleanupTarget, reason: &str, at: Option<u64>) -> Value {
    let mut item = json!({
        "path": show(path),
        "kind": target.report_name,
        "reason": reason,
        "removable_after_unix": at,
        "removable_on": at.map(|seconds| hive_core::workspace::civil_date(
            i64::try_from(seconds / DAY).unwrap_or(i64::MAX))),
    });
    // What an installer left can be as large as the program, so its size is shown (OV170-421).
    if target.base == Base::InstallPrefix {
        if let Ok(file) = fs::symlink_metadata(path) {
            item["bytes"] = json!(if file.is_file() { file.len() } else { 0 });
        }
    }
    item
}

/// A folder that exists, or any other entry, counts; an empty folder does not.
fn present(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            fs::read_dir(path).map_or(true, |mut entries| entries.next().is_some())
        }
        Ok(_) => true,
        Err(_) => false,
    }
}

/// `Ok(None)`: no lock file. `Ok(Some)`: held by us until dropped. `Err`: another process.
fn try_lock(path: &Path) -> Result<Option<fs::File>, ()> {
    match fs::OpenOptions::new().read(true).write(true).open(path) {
        // Unix flock: a forked child shares the open file description until exec; tests retry.
        Ok(file) => match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(_) => Err(()),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        // A lease opened without sharing, such as the direct-install replacement lease.
        Err(_) => Err(()),
    }
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn finished(path: &Path, field: &str, value: &str) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.len() <= MAX_RECORD_BYTES)
        && fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|record| record[field] == value)
}

fn remove(path: &Path, directory: bool) -> std::io::Result<()> {
    // `remove_dir_all` removes links inside the folder without following them.
    if directory {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Apply every rule once. With `apply` false nothing changes and removable items are listed as
/// candidates. At most `limit` items are removed.
pub(crate) fn run(roots: &Roots, now: SystemTime, apply: bool, limit: usize) -> Report {
    run_with(roots, now, apply, limit, &Probes::system())
}

/// [`run`] with the outside checks (open pull requests, running processes, folder removal)
/// supplied by the caller; tests replace them.
pub(crate) fn run_with(
    roots: &Roots,
    now: SystemTime,
    apply: bool,
    limit: usize,
    probes: &Probes,
) -> Report {
    let mut report = Report::default();
    for target in CLEANUP_TARGETS {
        if target.cleanup == Cleanup::Keep {
            continue;
        }
        for base in roots.of(target.base) {
            if target.base == Base::GitRepository {
                worktrees::sweep(target, base, now, apply, limit, &mut report);
            } else if target.cleanup == Cleanup::Orphaned {
                orphans::sweep(target, base, apply, limit, &mut report);
            } else if target.folder == REPLACEMENT_PENDING {
                unfinished_replacement(target, base, apply, &mut report);
            } else if target.folder == REPLACEMENT_RETIRED {
                retired_images(target, base, apply, &mut report);
            } else {
                scan(target, base, now, apply, limit, &mut report);
            }
        }
    }
    // Agent worktrees and scratch folders that carry a Hades marker.
    for base in &roots.hive {
        registered::sweep(base, now, apply, limit, probes, &mut report);
    }
    if apply {
        if let Some(root) = roots.hive.first() {
            append_log(root, now, &report.log, &mut report.errors);
        }
    }
    report
}

/// Cleanup log under the user root: one JSON line per removal or failed removal.
pub(crate) const CLEANUP_LOG: &str = ".hive/runtime/hades/cleanup-log.jsonl";
/// The log is moved aside once, to `cleanup-log.1.jsonl`, when it grows past this size.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Append `entries` to the cleanup log. Never creates `.hive/` where it is absent.
fn append_log(root: &Path, now: SystemTime, entries: &[Value], errors: &mut Vec<String>) {
    use std::io::Write;
    if entries.is_empty() || !root.join(".hive").is_dir() {
        return;
    }
    let path = under(root, CLEANUP_LOG);
    let written = (|| -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES) {
            fs::rename(&path, path.with_file_name("cleanup-log.1.jsonl"))?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        let mut text = String::new();
        for entry in entries {
            let mut line = entry.clone();
            line["at_unix"] = json!(unix(now));
            line["product"] = json!(product());
            text.push_str(&line.to_string());
            text.push('\n');
        }
        file.write_all(text.as_bytes())
    })();
    if let Err(error) = written {
        let message = format!("cannot write the cleanup log {}: {error}", path.display());
        if !errors.contains(&message) {
            errors.push(message);
        }
    }
}

/// Since when an item is there. What an installer left can carry the date of its source: npm dates
/// every packaged file 1985, so the date alone calls a file old that was made a second ago
/// (OV170-393). There the newer of that date and the moment the file came to be in its place counts.
fn written(target: &CleanupTarget, metadata: &fs::Metadata) -> std::io::Result<SystemTime> {
    let modified = metadata.modified()?;
    if !matches!(target.base, Base::InstallPrefix | Base::TempDir) {
        return Ok(modified);
    }
    #[cfg(unix)]
    let placed = {
        use std::os::unix::fs::MetadataExt;
        u64::try_from(metadata.ctime())
            .ok()
            .map(|seconds| UNIX_EPOCH + std::time::Duration::from_secs(seconds))
    };
    #[cfg(not(unix))]
    let placed = metadata.created().ok();
    Ok(placed.map_or(modified, |placed| modified.max(placed)))
}

/// What the last program replacement left (OV170-421). An update that runs holds the lock, and
/// then nothing is touched.
fn unfinished_replacement(target: &CleanupTarget, base: &Path, apply: bool, report: &mut Report) {
    let turn = target
        .lock
        .map_or(Ok(None), |lock| try_lock(&under(base, lock)));
    let items = crate::update_activation::settle_replacement(base, apply && turn.is_ok());
    old_programs(target, base, apply, items, report);
}

/// Old program images of the direct installer. No age decides here: an image goes once no program
/// runs from it, and until then it is listed with its size.
fn retired_images(target: &CleanupTarget, base: &Path, apply: bool, report: &mut Report) {
    let free = target
        .lock
        .is_none_or(|lock| try_lock(&under(base, lock)).is_ok());
    let items = crate::update_activation::sweep_retired_images(base, apply && free);
    old_programs(target, base, apply, items, report);
}

/// Reports old programs and their records. A file an earlier rule named is not named again.
fn old_programs(
    target: &CleanupTarget,
    base: &Path,
    apply: bool,
    items: Vec<crate::update_activation::RetiredItem>,
    report: &mut Report,
) {
    use crate::update_activation::{RetiredImage, REPLACEMENT_UNFINISHED};
    for item in items {
        let path = under(base, &item.path.to_string_lossy().replace('\\', "/"));
        if report.lists(&show(&path)) {
            continue;
        }
        match item.state {
            RetiredImage::Removed => report.removed_because(
                show(&path),
                target.report_name,
                "no program runs from it any more",
            ),
            RetiredImage::Removable if !apply => report.candidates.push(json!({
                "path": show(&path), "kind": target.report_name, "bytes": item.bytes})),
            _ => {
                let reason = match item.state {
                    RetiredImage::Kept(reason) => reason,
                    RetiredImage::Running => {
                        "a running program still uses it; a later Hive command removes it once none does"
                    }
                    _ => "in use: another Hive process holds its lock",
                };
                let mut waiting = pending(&path, target, reason, None);
                waiting["bytes"] = json!(item.bytes);
                waiting["running"] = json!(item.state == RetiredImage::Running);
                waiting["update_finishes"] =
                    json!(item.state == RetiredImage::Kept(REPLACEMENT_UNFINISHED));
                report.pending.push(waiting);
            }
        }
    }
}

#[allow(clippy::too_many_lines)]
fn scan(
    target: &CleanupTarget,
    base: &Path,
    now: SystemTime,
    apply: bool,
    limit: usize,
    report: &mut Report,
) {
    let folder = under(base, target.folder);
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            // Report the outermost unreadable folder, so several rules under one unreadable
            // folder share a single message.
            let (mut unreadable, mut error) = (folder.clone(), error);
            while let Some(parent) = unreadable
                .parent()
                .filter(|parent| parent.starts_with(base))
            {
                match fs::read_dir(parent) {
                    Err(outer) if outer.kind() != std::io::ErrorKind::NotFound => {
                        (unreadable, error) = (parent.to_path_buf(), outer);
                    }
                    _ => break,
                }
            }
            report.error(format!("cannot list {}: {error}", unreadable.display()));
            return;
        }
    };
    let own_markers = format!("{}.", product());
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(target.prefix))
        .filter(|name| target.folder != ".hive/migrations" || !name.starts_with(&own_markers))
        .collect();
    names.retain(|name| !report.lists(&show(&folder.join(name))));
    names.sort();
    if names.is_empty() {
        return;
    }
    let all_pending = |report: &mut Report, reason: &str| {
        for name in &names {
            report
                .pending
                .push(pending(&folder.join(name), target, reason, None));
        }
    };
    if target.cleanup == Cleanup::OnSuccess {
        all_pending(
            report,
            "its operation has not finished; that operation removes it when it succeeds",
        );
        return;
    }
    if let Some(blocker) = target
        .kept_while
        .iter()
        .map(|path| under(base, path))
        .find(|path| present(path))
    {
        all_pending(
            report,
            &format!(
                "a recovery may still need it while {} exists",
                blocker.display()
            ),
        );
        return;
    }
    let Ok(_guard) = target
        .lock
        .map_or(Ok(None), |lock| try_lock(&under(base, lock)))
    else {
        all_pending(report, "in use: another Hive process holds its lock");
        return;
    };
    let keep_days = match target.cleanup {
        Cleanup::RetainDays(days) => days,
        _ => STALE_AFTER_DAYS,
    };
    let keep = u64::from(keep_days) * DAY;
    let mut upgrade_unfinished = None;
    for name in names {
        let path = folder.join(&name);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                report
                    .skipped
                    .push(json!({"path": show(&path), "reason": error.to_string()}));
                continue;
            }
        };
        if metadata.file_type().is_symlink() {
            report.pending.push(pending(
                &path,
                target,
                "a link; Hive never follows or removes links here",
                None,
            ));
            continue;
        }
        let at = written(target, &metadata)
            .map_or(u64::MAX, unix)
            .saturating_add(keep);
        if unix(now) < at {
            let reason = if matches!(target.cleanup, Cleanup::RetainDays(_)) {
                format!("kept for {keep_days} day(s) after it was made")
            } else {
                format!("may still be in use until it is {keep_days} day(s) old")
            };
            report
                .pending
                .push(pending(&path, target, &reason, Some(at)));
            continue;
        }
        // OV170-392: a day that holds files of the user is never deleted.
        if target.folder == ".hive/quarantine"
            && USER_FILES.iter().any(|kind| path.join(kind).exists())
        {
            report.pending.push(pending(
                &path,
                target,
                "holds files of yours that Hive moved out of its folders; Hive never deletes them",
                None,
            ));
            continue;
        }
        // Asked only for an expired backup, because it reads the project's records.
        if target.folder == ".hive/backups/project-upgrade"
            && *upgrade_unfinished
                .get_or_insert_with(|| crate::project_upgrade::repair::needs_backups(base))
        {
            report.pending.push(pending(
                &path,
                target,
                "a stopped project upgrade may still need it; removed after that upgrade is finished",
                None,
            ));
            continue;
        }
        if let Some((field, value)) = target.finished {
            if !finished(&path, field, value) {
                report.pending.push(pending(
                    &path,
                    target,
                    "not finished; a recovery may still need it",
                    None,
                ));
                continue;
            }
        }
        if !apply {
            report
                .candidates
                .push(json!({"path": show(&path), "kind": target.report_name,
                "bytes": if metadata.is_file() { metadata.len() } else { 0 }}));
            continue;
        }
        if report.removals() >= limit {
            report
                .pending
                .push(pending(&path, target, "waits for the next run", None));
            continue;
        }
        match remove(&path, metadata.is_dir()) {
            Ok(()) => {
                let reason = if matches!(target.cleanup, Cleanup::RetainDays(_)) {
                    format!("its {keep_days}-day retention has passed")
                } else {
                    format!("older than {keep_days} day(s), finished and not locked")
                };
                report.removed_because(show(&path), target.report_name, &reason);
            }
            Err(error) => {
                report.skipped_because(&show(&path), target.report_name, &error.to_string());
            }
        }
    }
}

/// Before an ordinary command: run the cleanup for the user root (and a `--target` project
/// that already holds `.hive/`). Never fails; what it did waits for the command's result.
pub(crate) fn before_command(arguments: &[String]) {
    if !crate::upgrade::first_run::is_ordinary(arguments)
        || matches!(
            arguments.first().map(String::as_str),
            Some("storage" | "prune" | "hades")
        )
    {
        return;
    }
    let Some(user_root) = crate::upgrade::first_run::user_root(arguments) else {
        return;
    };
    let mut roots = Roots::for_user_root(&user_root);
    if let Some(project) = arguments
        .windows(2)
        .find(|pair| pair[0] == "--target")
        .map(|pair| PathBuf::from(&pair[1]))
        .filter(|path| path.is_absolute() && *path != user_root)
    {
        roots.hive.push(project);
    }
    // Never create `.hive/` where it is absent.
    roots.hive.retain(|root| root.join(".hive").is_dir());
    record(&run(&roots, SystemTime::now(), true, MAX_AUTOMATIC));
}

/// Keep an automatic run's outcome for the command's result when it did anything.
fn record(report: &Report) {
    if report.removed.is_empty()
        && report.branches.is_empty()
        && report.skipped.is_empty()
        && report.errors.is_empty()
    {
        return;
    }
    with_automatic(|slot| {
        *slot = Some(json!({
            "removed": report.removed,
            "deleted_branches": report.branches,
            "skipped": report.skipped,
            "errors": report.errors,
        }));
    });
}

/// The automatic run's outcome, handed to the first result this command prints and to no
/// other: a run's errors appear once, in that one result's `hades_cleanup`.
pub(crate) fn take_automatic() -> Option<Value> {
    with_automatic(Option::take).flatten()
}

/// The Hades notice for an automatic run, naming every removed and skipped item, or `None`
/// when nothing was removed or attempted.
pub(crate) fn notice_text(outcome: &Value, ko: bool) -> Option<String> {
    use crate::notice::{Item, Outcome};
    let mut items: Vec<Item> = outcome["removed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|path| Item::new(crate::notice::display_path(path), Outcome::Done))
        .collect();
    for deleted in outcome["deleted_branches"].as_array().into_iter().flatten() {
        let branch = deleted["branch"].as_str().unwrap_or("");
        let repository = crate::notice::display_path(deleted["repository"].as_str().unwrap_or(""));
        items.push(Item::new(
            if ko {
                format!("브랜치 {branch} ({repository})")
            } else {
                format!("branch {branch} ({repository})")
            },
            Outcome::Done,
        ));
    }
    for skipped in outcome["skipped"].as_array().into_iter().flatten() {
        let item = Item::new(
            crate::notice::display_path(skipped["path"].as_str().unwrap_or("")),
            Outcome::Skipped,
        );
        items.push(match skipped["reason"].as_str() {
            Some(reason) => item.because(reason),
            None => item,
        });
    }
    (!items.is_empty()).then(|| crate::notice::cleanup_notice(&items, ko))
}

impl Report {
    /// The fields `hive prune` and `hive storage` add to their reports.
    pub(crate) fn merge_into(self, report: &mut Value) {
        let extend = |report: &mut Value, key: &str, values: Vec<Value>| {
            if !report[key].is_array() {
                report[key] = json!([]);
            }
            if let Some(list) = report[key].as_array_mut() {
                list.extend(values);
            }
        };
        extend(report, "candidates", self.candidates);
        extend(
            report,
            "removed",
            self.removed.into_iter().map(Value::from).collect(),
        );
        extend(report, "skipped", self.skipped);
        extend(report, "deleted_branches", self.branches);
        report["pending"] = Value::from(self.pending);
        report["cleanup_errors"] = json!(self.errors);
        report["unregistered"] = Value::from(self.unregistered);
        report["removal_log"] = Value::from(self.log);
        if let Some(hours) = self.worktree_idle_hours {
            report["agent_worktree_idle_hours"] = json!(hours);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const OLD: Duration = Duration::from_secs(40 * DAY);

    fn write(root: &Path, relative: &str) -> PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{\"phase\":\"complete\"}").unwrap();
        path
    }

    fn roots(root: &Path) -> Roots {
        Roots {
            hive: vec![root.to_path_buf()],
            prefix: None,
            temp: None,
        }
    }

    fn removed(report: &Report, root: &Path, relative: &str) -> bool {
        report.removed.contains(&show(&under(root, relative)))
    }

    #[test]
    fn each_removal_rule_removes_after_its_trigger_and_keeps_the_rest() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let current = format!(".hive/migrations/{}.done", product());
        for relative in [
            ".hive/backups/project-upgrade/txn-a/files/0000.bin",
            ".hive/quarantine/2026-01-01/x.json",
            ".hive/mediation/quarantine/m-0123.result",
            ".hive/mediation/archive/a1/manifest.json",
            ".hive/config/setup-progress/abandoned/a.yml",
            ".hive/config/setup-progress/cancelled-monitor/op/write.json",
            ".hive/runtime/usage-monitor/upgrade.json",
            ".hive/runtime/usage-monitor/disable.json",
            ".hive/language-packs/.tmpabc/pack.json",
            ".hive/migrations/0.16.0.done",
            current.as_str(),
            ".hive/config/setup-progress/recovery/a.projection.json",
            ".hive/runtime/update-journal.json",
            ".hive/knowledge/Claims/a.md",
            ".hive/backups/user-install/keep.tar",
            "hive-backups/2026-01-01/a.bin",
        ] {
            write(root, relative);
        }
        // Just made: every item is inside its window and stays.
        let early = run(&roots(root), SystemTime::now(), true, 100);
        assert_eq!(early.removed, Vec::<String>::new());
        assert!(early
            .pending
            .iter()
            .any(|item| item["path"].as_str().unwrap().ends_with("txn-a")
                && item["removable_on"].is_string()));
        // After every window has passed.
        let report = run(&roots(root), SystemTime::now() + OLD, true, 100);
        for relative in [
            ".hive/backups/project-upgrade/txn-a",
            ".hive/quarantine/2026-01-01",
            ".hive/mediation/quarantine/m-0123.result",
            ".hive/mediation/archive/a1",
            ".hive/config/setup-progress/abandoned/a.yml",
            ".hive/config/setup-progress/cancelled-monitor/op",
            ".hive/runtime/usage-monitor/upgrade.json",
            ".hive/runtime/usage-monitor/disable.json",
            ".hive/language-packs/.tmpabc",
            ".hive/migrations/0.16.0.done",
        ] {
            assert!(removed(&report, root, relative), "{relative}");
            assert!(!root.join(relative).exists(), "{relative}");
        }
        for kept in [
            current.as_str(),
            ".hive/config/setup-progress/recovery/a.projection.json",
            ".hive/runtime/update-journal.json",
            ".hive/knowledge/Claims/a.md",
            ".hive/backups/user-install/keep.tar",
            "hive-backups/2026-01-01/a.bin",
        ] {
            assert!(root.join(kept).exists(), "{kept}");
        }
        assert!(report.pending.iter().any(|item| item["path"]
            .as_str()
            .unwrap()
            .ends_with("update-journal.json")));
    }

    #[test]
    fn unfinished_locked_or_recovering_items_stay_pending() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let record = root.join(".hive/runtime/usage-monitor/upgrade.json");
        fs::create_dir_all(record.parent().unwrap()).unwrap();
        fs::write(&record, b"{\"phase\":\"stopping\"}").unwrap();
        write(
            root,
            ".hive/config/setup-progress/cancelled-monitor/op/write.json",
        );
        write(root, ".hive/config/setup-progress/monitor-activation.json");
        let pack = write(root, ".hive/language-packs/.tmpxyz");
        let lock = root.join(".hive/language-packs/.lock");
        fs::write(&lock, b"").unwrap();
        let held = fs::OpenOptions::new().write(true).open(&lock).unwrap();
        held.lock().unwrap();
        let report = run(&roots(root), SystemTime::now() + OLD, true, 100);
        assert_eq!(report.removed, Vec::<String>::new());
        assert!(record.exists() && pack.exists());
        let reason = |suffix: &str| {
            report
                .pending
                .iter()
                .find(|item| item["path"].as_str().unwrap().ends_with(suffix))
                .map(|item| item["reason"].as_str().unwrap().to_owned())
                .unwrap()
        };
        assert!(reason("upgrade.json").contains("not finished"));
        assert!(reason("op").contains("recovery"));
        assert!(reason(".tmpxyz").contains("lock"));
        drop(held);
        // On Unix a `flock` belongs to the open file description, and a child process that
        // another test thread forks at this moment shares it until its `exec` closes it. The
        // lock can therefore stay held for a moment after `drop`; the run then correctly
        // reports "in use". Retry briefly instead of depending on that timing.
        let mut cleared = false;
        for _ in 0..50 {
            let report = run(&roots(root), SystemTime::now() + OLD, true, 100);
            if removed(&report, root, ".hive/language-packs/.tmpxyz") {
                cleared = true;
                break;
            }
            assert!(
                pack.exists(),
                "removed but not reported: {:?}",
                report.removed
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(
            cleared,
            "the released lock never let the cleanup remove the stale pack"
        );
    }

    /// OV170-346: recovery and repair put files back from these copies, so they outlive their
    /// seven days until the stopped upgrade is finished.
    #[test]
    fn upgrade_backups_stay_while_a_stopped_upgrade_needs_them() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let backup = write(root, ".hive/backups/project-upgrade/txn-a/files/0000.bin");
        let journal = write(root, ".hive/runtime/project-upgrade-journal.json");
        let report = run(&roots(root), SystemTime::now() + OLD, true, 100);
        assert!(backup.exists(), "{:?}", report.removed);
        assert!(report.pending.iter().any(|item| {
            item["path"].as_str().unwrap().ends_with("txn-a")
                && item["reason"]
                    .as_str()
                    .unwrap()
                    .contains("stopped project upgrade")
        }));
        fs::remove_file(journal).unwrap();
        run(&roots(root), SystemTime::now() + OLD, true, 100);
        assert!(!backup.exists());
    }

    const STAGED: &str = "bin/.hive-install-0d3c1a52-6a51-4b0b-8a0e-3a4f5f0f7a11";

    /// A direct install whose new program was just staged with the date of npm's files, 1985.
    fn staged_1985(root: &Path) -> (PathBuf, Roots) {
        fs::create_dir_all(root.join("share/aigent-hive")).unwrap();
        let staged = write(root, STAGED);
        fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .and_then(|file| {
                file.set_modified(UNIX_EPOCH + std::time::Duration::from_mins(8_319_375))
            })
            .unwrap();
        let roots = Roots {
            hive: Vec::new(),
            prefix: Some(root.to_path_buf()),
            temp: None,
        };
        (staged, roots)
    }

    /// OV170-393: the file was made a moment ago, whatever its date says.
    #[test]
    fn a_staged_program_dated_1985_stays_until_it_is_really_old() {
        let temporary = tempfile::tempdir().unwrap();
        let (staged, roots) = staged_1985(temporary.path());
        let report = run(&roots, SystemTime::now(), true, 100);
        assert_eq!(report.removed, Vec::<String>::new());
        assert!(staged.exists());
        assert_eq!(report.pending.len(), 1);
        let report = run(&roots, SystemTime::now() + OLD, true, 100);
        assert!(removed(&report, temporary.path(), STAGED));
        assert!(!staged.exists());
    }

    /// OV170-393: while an update holds its lock, no age makes its files abandoned.
    #[test]
    fn a_staged_program_stays_while_an_update_holds_the_lock() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let (staged, roots) = staged_1985(root);
        let lock = root.join("share/aigent-hive/.aigent-hive-update.lock");
        fs::write(&lock, b"").unwrap();
        let held = fs::OpenOptions::new().write(true).open(&lock).unwrap();
        held.lock().unwrap();
        let report = run(&roots, SystemTime::now() + OLD, true, 100);
        assert_eq!(report.removed, Vec::<String>::new());
        assert!(staged.exists());
        assert!(report.pending[0]["reason"]
            .as_str()
            .unwrap()
            .contains("lock"));
        drop(held);
        // The file alone, as a killed update leaves it, protects nothing. See the retry note above.
        for _ in 0..50 {
            run(&roots, SystemTime::now() + OLD, true, 100);
            if !staged.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("the abandoned staged program was never removed");
    }

    #[test]
    fn preview_changes_nothing_and_lists_candidates() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        write(root, ".hive/quarantine/2026-01-01/x.json");
        let report = run(&roots(root), SystemTime::now() + OLD, false, 100);
        assert_eq!(report.removed, Vec::<String>::new());
        assert_eq!(report.candidates.len(), 1);
        assert!(root.join(".hive/quarantine/2026-01-01/x.json").exists());
    }

    /// OV170-392: what the user had in Hive's folders is not Hive's to delete.
    #[test]
    fn a_quarantine_day_with_files_of_the_user_is_never_deleted() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        for kind in USER_FILES {
            write(
                root,
                &format!(".hive/quarantine/{kind}-day/{kind}/a/notes.txt"),
            );
        }
        write(root, ".hive/quarantine/2026-01-01/x.json");
        let report = run(&roots(root), SystemTime::now() + OLD, true, 100);
        assert_eq!(report.removed.len(), 1, "{:?}", report.removed);
        for kind in USER_FILES {
            assert!(root
                .join(format!(".hive/quarantine/{kind}-day/{kind}/a/notes.txt"))
                .is_file());
        }
        assert_eq!(report.pending.len(), USER_FILES.len());
    }

    #[test]
    fn automatic_removal_produces_a_hades_notice_naming_every_path() {
        let paths: Vec<String> = (0..12)
            .map(|index| format!("/r/.hive/quarantine/2026-01-{index:02}"))
            .collect();
        let outcome = json!({"removed": paths, "skipped":
            [{"path": "/r/.hive/mediation/archive/a", "reason": "busy"}], "errors": []});
        let text = notice_text(&outcome, true).unwrap();
        assert!(text.starts_with("Hades 호출 · 정리 13개\n> "), "{text}");
        for path in &paths {
            assert!(text.contains(&format!("- {path}\n")), "{path}: {text}");
        }
        assert!(text.contains("- /r/.hive/mediation/archive/a (건너뜀: busy)"));
        assert!(text.ends_with("결과: 삭제 12, 건너뜀 1"), "{text}");
        let markdown = crate::notice::markdown(&text);
        assert!(markdown.contains("# Hades 호출\n\n> "), "{markdown}");
        assert!(markdown.contains("## 정리 13개"), "{markdown}");
        assert!(notice_text(
            &json!({"removed": [], "skipped": [], "errors": ["x"]}),
            true
        )
        .is_none());
    }

    #[test]
    fn an_unreadable_folder_is_reported_once_per_run_and_in_one_result() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        fs::create_dir_all(root.join(".hive/backups")).unwrap();
        fs::write(root.join(".hive/backups/project-upgrade"), b"x").unwrap();
        // Where the platform reports it, every rule under this file meets the same problem.
        fs::create_dir_all(root.join(".hive/config")).unwrap();
        fs::write(root.join(".hive/config/setup-progress"), b"x").unwrap();
        // The same root visited twice meets each problem twice.
        let twice = Roots {
            hive: vec![root.to_path_buf(), root.to_path_buf()],
            prefix: None,
            temp: None,
        };
        let report = run(&twice, SystemTime::now() + OLD, true, 100);
        let unique: std::collections::BTreeSet<&String> = report.errors.iter().collect();
        assert_eq!(unique.len(), report.errors.len(), "{:?}", report.errors);
        let mentions = |part: &str| report.errors.iter().filter(|e| e.contains(part)).count();
        assert_eq!(mentions("project-upgrade"), 1, "{:?}", report.errors);
        assert!(mentions("setup-progress") <= 1, "{:?}", report.errors);
        // Only the first result of the command carries the run's outcome.
        record(&report);
        let first = crate::notice::json_line(&json!({"status": "success"}), "hive").unwrap();
        let second = crate::notice::json_line(&json!({"status": "success"}), "hive").unwrap();
        assert_eq!(first.matches("project-upgrade").count(), 1, "{first}");
        assert!(first.contains("\"hades_cleanup\""), "{first}");
        assert!(!second.contains("hades_cleanup"), "{second}");
    }

    #[test]
    fn a_cleanup_failure_is_reported_and_never_stops_the_pass() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        // A file where a folder is expected cannot be listed; the other rules still run.
        fs::create_dir_all(root.join(".hive/backups")).unwrap();
        fs::write(root.join(".hive/backups/project-upgrade"), b"x").unwrap();
        write(root, ".hive/quarantine/2026-01-01/x.json");
        let report = run(&roots(root), SystemTime::now() + OLD, true, 100);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(removed(&report, root, ".hive/quarantine/2026-01-01"));
        record(&report);
        let outcome = take_automatic().unwrap();
        assert_eq!(outcome["errors"].as_array().unwrap().len(), 1);
        assert!(take_automatic().is_none());
    }
}
