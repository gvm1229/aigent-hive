//! Hades step for folders that carry a Hades marker (see [`super::registry`]): agent worktrees
//! and plan-item scratch folders.
//!
//! An agent worktree is removed only when every condition holds: it is registered, Git still
//! lists it as a linked worktree of the registered repository, it is not locked, no running
//! process uses it as its working folder, it has no changes and no untracked files, its branch
//! is merged into the base branch (or, with its branch gone, its `HEAD` is reachable from the
//! base branch), it has been unused for the idle time, and `gh` reports no open pull request
//! for its branch. Removal is `git worktree remove` (never forced), `git worktree prune` and
//! `git branch -d` (never `-D`). A scratch folder is removed only after its plan item is closed.
//! A removal that fails, such as a Windows folder another program holds, is skipped, recorded
//! in the registry and retried on the next run; Hive never unlocks a file or stops a process.
use super::registry::{self, Failure, Registry, ScratchEntry, WorktreeEntry};
use super::worktrees::{base_branch, canonical, delete_branch, lane_branch, list, Git, Worktree};
use super::{show, under, unix, Report};
use hive_core::state_registry::LANE_WORKTREES;
use serde_json::{json, Value};
use std::cell::OnceCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const HOUR: u64 = 3600;
const WORKTREE: &str = "agent worktree";
const SCRATCH: &str = "scratch folder";
/// Scratch folders the session folder rules create under the user root; listed when no plan
/// item registered them.
const WORKSPACE: &str = "hive-workspace";

/// The checks Hades asks the outside world. Tests replace them.
pub(crate) struct Probes<'a> {
    /// `Ok(true)` when the repository has an open pull request for the branch; `Err` when that
    /// cannot be determined.
    pub(crate) open_pull_request: &'a dyn Fn(&Path, &str) -> Result<bool, String>,
    /// The working folders of running processes; `None` when they cannot be read.
    pub(crate) working_folders: &'a dyn Fn() -> Option<Vec<PathBuf>>,
    /// Remove a whole folder.
    pub(crate) remove_folder: &'a dyn Fn(&Path) -> std::io::Result<()>,
}

impl Probes<'static> {
    pub(crate) fn system() -> Self {
        Self {
            open_pull_request: &gh_open_pull_request,
            working_folders: &process_working_folders,
            remove_folder: &remove_folder,
        }
    }
}

fn remove_folder(path: &Path) -> std::io::Result<()> {
    // `remove_dir_all` removes links inside the folder without following them.
    fs::remove_dir_all(path)
}

/// `gh pr list --head <branch> --state open`, bounded to 30 seconds.
fn gh_open_pull_request(repository: &Path, branch: &str) -> Result<bool, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new("gh")
        .args(["pr", "list", "--head", branch, "--state", "open"])
        .args(["--json", "number", "--limit", "1"])
        .current_dir(repository)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("gh is not available ({error})"))?;
    let mut stdout = child.stdout.take().ok_or("gh output is unavailable")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.by_ref().take(64 * 1024).read_to_string(&mut text);
        text
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() >= deadline => {
                // Our own `gh` child only; never another program.
                let _ = child.kill();
                let _ = child.wait();
                return Err("gh did not answer within 30 seconds".to_owned());
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(error) => return Err(format!("gh could not be waited for ({error})")),
        }
    };
    let text = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(format!("gh ended with {status}"));
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(items)) => Ok(!items.is_empty()),
        _ => Err("gh returned an answer Hive cannot read".to_owned()),
    }
}

/// The working folder of every process this user can read, plus this process's own.
fn process_working_folders() -> Option<Vec<PathBuf>> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cwd(UpdateKind::Always),
    );
    let folders: Vec<PathBuf> = system
        .processes()
        .values()
        .filter_map(|process| process.cwd().map(Path::to_path_buf))
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    (!folders.is_empty()).then_some(folders)
}

struct Context<'a> {
    now: u64,
    apply: bool,
    limit: usize,
    probes: &'a Probes<'a>,
    idle_hours: u32,
    folders: OnceCell<Option<Vec<PathBuf>>>,
}

impl Context<'_> {
    /// A running process whose working folder is `path` or inside it; `Err` when unknown.
    fn holder(&self, path: &Path) -> Result<Option<PathBuf>, ()> {
        let Some(path) = canonical(path) else {
            return Err(());
        };
        let current = std::env::current_dir().ok();
        let folders = self.folders.get_or_init(|| {
            (self.probes.working_folders)().map(|folders| {
                folders
                    .iter()
                    .filter_map(|folder| fs::canonicalize(folder).ok())
                    .collect()
            })
        });
        if let Some(current) = current.as_deref().and_then(canonical) {
            if current.starts_with(&path) {
                return Ok(Some(current));
            }
        }
        let folders = folders.as_ref().ok_or(())?;
        Ok(folders
            .iter()
            .find(|folder| folder.starts_with(&path))
            .cloned())
    }
}

fn pending(report: &mut Report, path: &str, kind: &str, reason: &str, at: Option<u64>) {
    report.pending.push(json!({
        "path": path,
        "kind": kind,
        "reason": reason,
        "removable_after_unix": at,
        "removable_on": at.map(|seconds| hive_core::workspace::civil_date(
            i64::try_from(seconds / super::DAY).unwrap_or(i64::MAX))),
    }));
}

/// Run the step for one Hive root that holds a registry.
pub(super) fn sweep(
    root: &Path,
    now: SystemTime,
    apply: bool,
    limit: usize,
    probes: &Probes,
    report: &mut Report,
) {
    let file = registry::registry_path(root);
    let has_registry = fs::symlink_metadata(&file).is_ok();
    let mut registered: Vec<PathBuf> = Vec::new();
    let mut repositories: Vec<PathBuf> = Vec::new();
    if has_registry {
        let lock = match registry::lock(root, false) {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                pending(
                    report,
                    &show(&file),
                    "Hades registry",
                    "another Hive process is changing the registry; checked on the next run",
                    None,
                );
                return;
            }
            Err(error) => {
                report.error(error);
                return;
            }
        };
        match registry::load(root) {
            Ok(mut loaded) => {
                registered.extend(
                    loaded
                        .worktrees
                        .iter()
                        .map(|entry| PathBuf::from(&entry.path)),
                );
                registered.extend(
                    loaded
                        .scratch
                        .iter()
                        .map(|entry| PathBuf::from(&entry.path)),
                );
                for entry in &loaded.worktrees {
                    let repository = PathBuf::from(&entry.repository);
                    if !repositories
                        .iter()
                        .any(|known| registry::same(known, &repository))
                    {
                        repositories.push(repository);
                    }
                }
                let context = Context {
                    now: unix(now),
                    apply,
                    limit,
                    probes,
                    idle_hours: loaded.idle_hours(),
                    folders: OnceCell::new(),
                };
                report.worktree_idle_hours = Some(context.idle_hours);
                if sweep_registry(&context, &mut loaded, report) && apply {
                    if let Err(error) = registry::save(root, &loaded) {
                        report.error(error);
                    }
                }
            }
            Err(error) => report.error(error),
        }
        drop(lock);
    }
    list_unregistered(root, &registered, &repositories, report);
}

/// Returns whether the registry changed.
fn sweep_registry(context: &Context, registry: &mut Registry, report: &mut Report) -> bool {
    let mut changed = false;
    let mut kept = Vec::new();
    for mut entry in std::mem::take(&mut registry.worktrees) {
        let before = entry.clone();
        if worktree(context, &mut entry, report) {
            changed |= entry != before;
            kept.push(entry);
        } else {
            changed = true;
        }
    }
    registry.worktrees = kept;
    let mut kept = Vec::new();
    for mut entry in std::mem::take(&mut registry.scratch) {
        let before = entry.clone();
        if scratch(context, &mut entry, report) {
            changed |= entry != before;
            kept.push(entry);
        } else {
            changed = true;
        }
    }
    registry.scratch = kept;
    changed
}

fn record_failure(failure: &mut Option<Failure>, reason: &str, now: u64) {
    let attempts = failure.as_ref().map_or(0, |old| old.attempts);
    *failure = Some(Failure {
        reason: reason.to_owned(),
        attempts: attempts + 1,
        last_attempt_unix: now,
    });
}

/// Handle one registered worktree. Returns whether its entry stays in the registry.
#[allow(clippy::too_many_lines)]
fn worktree(context: &Context, entry: &mut WorktreeEntry, report: &mut Report) -> bool {
    let path = entry.path.clone();
    let repository = PathBuf::from(&entry.repository);
    let keep = |report: &mut Report, reason: &str| {
        pending(report, &path, WORKTREE, reason, None);
        true
    };
    let Some(executable) = crate::knowledge_scan::resolve_git(&repository) else {
        return keep(
            report,
            &format!(
                "Git is not available or {} is not readable, so nothing can be checked",
                repository.display()
            ),
        );
    };
    let git = Git(executable);
    let worktrees = match list(&git, &repository) {
        Ok(worktrees) => worktrees,
        Err(error) => return keep(report, &format!("cannot list worktrees: {error}")),
    };
    let Some(main) = worktrees.first() else {
        return keep(report, "Git lists no worktree in the registered repository");
    };
    if registry::same(&main.path, Path::new(&path)) || registry::same(&repository, Path::new(&path))
    {
        return keep(report, "it is the main checkout; Hades never removes it");
    }
    let found = worktrees
        .iter()
        .skip(1)
        .find(|worktree| registry::same(&worktree.path, Path::new(&path)));
    let Some(found) = found else {
        return leftover(context, entry, &git, &repository, report);
    };
    if found.prunable || !found.path.exists() {
        // Its folder is already gone: only Git's record and maybe a merged branch remain.
        if !context.apply {
            report
                .candidates
                .push(json!({"path": path, "kind": WORKTREE, "bytes": 0,
                "reason": "its folder is already gone; git worktree prune drops Git's record"}));
            return true;
        }
        if let Err(error) = git.ok(&repository, &["worktree", "prune"]) {
            report.error(error);
            return true;
        }
        report.removed_because(
            path.clone(),
            WORKTREE,
            "its folder was already gone; git worktree prune dropped Git's record",
        );
        if let Some(branch) = found.branch.as_deref() {
            delete_merged_branch(&git, &repository, branch, entry, report);
        }
        return false;
    }
    if found.locked {
        return keep(report, "the worktree is locked (git worktree lock)");
    }
    match context.holder(&found.path) {
        Ok(Some(holder)) => {
            return keep(
                report,
                &format!(
                    "a running process uses it as its working folder ({})",
                    holder.display()
                ),
            )
        }
        Ok(None) => {}
        Err(()) => {
            return keep(
                report,
                "the working folders of running processes cannot be read, so it may be in use",
            )
        }
    }
    let status = match git.ok(
        &found.path,
        &["status", "--porcelain", "--untracked-files=all"],
    ) {
        Ok(status) => status,
        Err(error) => return keep(report, &format!("cannot read its status: {error}")),
    };
    if !status.trim().is_empty() {
        // A removal Hades started and that stopped halfway leaves only deleted tracked files;
        // those come back from the index, which loses nothing.
        let only_deleted = status.lines().all(|line| line.starts_with(" D "));
        if !(entry.failure.is_some() && only_deleted) {
            return keep(
                report,
                "it has changes or untracked files; Hades never removes it and only reports it",
            );
        }
        if context.apply {
            if let Err(error) = git.ok(&found.path, &["checkout-index", "-a", "-q"]) {
                return keep(report, &format!("cannot restore its files: {error}"));
            }
            match git.ok(
                &found.path,
                &["status", "--porcelain", "--untracked-files=all"],
            ) {
                Ok(status) if status.trim().is_empty() => {}
                _ => return keep(
                    report,
                    "it has changes or untracked files; Hades never removes it and only reports it",
                ),
            }
        }
    }
    let bases = match base_refs(&git, &repository, entry.base.as_deref()) {
        Ok(bases) if !bases.is_empty() => bases,
        Ok(_) => {
            return keep(
                report,
                &format!(
                    "its base branch {} is not found",
                    entry
                        .base
                        .as_deref()
                        .unwrap_or("(origin/HEAD, main or develop)")
                ),
            )
        }
        Err(error) => return keep(report, &error),
    };
    let base_name = bases.join(" or ");
    let branch = found.branch.clone().or_else(|| entry.branch.clone());
    let merged = match merged_state(&git, &repository, found, entry.branch.as_deref(), &bases) {
        Ok(merged) => merged,
        Err(error) => return keep(report, &error),
    };
    if !merged {
        return keep(
            report,
            &format!("it is not merged into {base_name}; Hades never removes unmerged work"),
        );
    }
    let idle = u64::from(context.idle_hours) * HOUR;
    let last = last_used(&git, &found.path, entry);
    // A retry follows a removal that already passed the idle check; touching files while it
    // failed does not restart the wait.
    if entry.failure.is_none() && context.now < last.saturating_add(idle) {
        let at = last.saturating_add(idle);
        pending(
            report,
            &path,
            WORKTREE,
            &format!(
                "used {} hour(s) ago; removed after {} hour(s) unused",
                context.now.saturating_sub(last) / HOUR,
                context.idle_hours
            ),
            Some(at),
        );
        return true;
    }
    let Some(branch) = branch else {
        return keep(
            report,
            "no branch name is known, so an open pull request cannot be ruled out",
        );
    };
    match (context.probes.open_pull_request)(&repository, &branch) {
        Ok(false) => {}
        Ok(true) => return keep(report, &format!("branch {branch} has an open pull request")),
        Err(error) => {
            return keep(
                report,
                &format!(
                    "pull request status of {branch} cannot be determined ({error}); Hades removes nothing then"
                ),
            )
        }
    }
    let reason = format!(
        "registered by {}, merged into {base_name}, clean, no open pull request, not in use and unused for {} hour(s) or more",
        entry.created_by, context.idle_hours
    );
    if !context.apply {
        report
            .candidates
            .push(json!({"path": path, "kind": WORKTREE, "branch": branch,
            "bytes": 0, "reason": reason}));
        return true;
    }
    if report.removals() >= context.limit {
        return keep(report, "waits for the next run");
    }
    match git.slow(&repository, &["worktree", "remove", &path]) {
        Ok(_) => {
            report.removed_because(path.clone(), WORKTREE, &reason);
            if let Err(error) = git.ok(&repository, &["worktree", "prune"]) {
                report.error(error);
            }
            delete_merged_branch(&git, &repository, &branch, entry, report);
            false
        }
        Err(error) => {
            let reason = format!("{error}; retried on the next run");
            record_failure(&mut entry.failure, &reason, context.now);
            report.skipped_because(&path, WORKTREE, &reason);
            true
        }
    }
}

/// A registered worktree Git no longer lists. When Hades's own removal stopped halfway (Git
/// drops its record even when a held file keeps the folder), the rest of the folder goes; any
/// other folder is never touched.
fn leftover(
    context: &Context,
    entry: &mut WorktreeEntry,
    git: &Git,
    repository: &Path,
    report: &mut Report,
) -> bool {
    let path = entry.path.clone();
    let folder = Path::new(&path);
    if fs::symlink_metadata(folder).is_err() {
        if context.apply {
            report.log.push(
                json!({"action": "forgotten", "path": path, "kind": WORKTREE,
                "reason": "the worktree no longer exists; its registration was dropped"}),
            );
        }
        return !context.apply;
    }
    let started_by_hades = entry.failure.is_some()
        && fs::symlink_metadata(folder).is_ok_and(|metadata| metadata.is_dir());
    if !started_by_hades {
        pending(
            report,
            &path,
            WORKTREE,
            "Git no longer lists it as a worktree; Hades never removes it as a plain folder",
            None,
        );
        return true;
    }
    match context.holder(folder) {
        Ok(None) => {}
        Ok(Some(holder)) => {
            pending(
                report,
                &path,
                WORKTREE,
                &format!(
                    "the rest of a stopped removal waits: a running process uses it ({})",
                    holder.display()
                ),
                None,
            );
            return true;
        }
        Err(()) => {
            pending(
                report,
                &path,
                WORKTREE,
                "the rest of a stopped removal waits: running processes cannot be read",
                None,
            );
            return true;
        }
    }
    let reason =
        "the rest of a removal Hades started, after git worktree remove dropped its record";
    if !context.apply {
        report
            .candidates
            .push(json!({"path": path, "kind": WORKTREE, "bytes": 0, "reason": reason}));
        return true;
    }
    match (context.probes.remove_folder)(folder) {
        Ok(()) => {
            report.removed_because(path.clone(), WORKTREE, reason);
            if let Err(error) = git.ok(repository, &["worktree", "prune"]) {
                report.error(error);
            }
            if let Some(branch) = entry.branch.clone() {
                delete_merged_branch(git, repository, &branch, entry, report);
            }
            false
        }
        Err(error) => {
            let reason = format!("{error}; retried on the next run");
            record_failure(&mut entry.failure, &reason, context.now);
            report.skipped_because(&path, WORKTREE, &reason);
            true
        }
    }
}

/// `git branch -d` for the worktree's branch when it still exists and is merged into the base.
fn delete_merged_branch(
    git: &Git,
    repository: &Path,
    branch: &str,
    entry: &WorktreeEntry,
    report: &mut Report,
) {
    let reference = format!("refs/heads/{branch}");
    if !matches!(
        git.call(
            repository,
            &["rev-parse", "--verify", "--quiet", &reference]
        ),
        Ok((Some(0), _))
    ) {
        return;
    }
    let Ok(bases) = base_refs(git, repository, entry.base.as_deref()) else {
        return;
    };
    if bases
        .iter()
        .any(|base| ancestor(git, repository, &reference, base) == Ok(true))
    {
        let before = report.branches.len();
        delete_branch(git, repository, branch, report);
        if report.branches.len() > before {
            report
                .log
                .push(json!({"action": "branch-deleted", "path": show(repository),
                "kind": "merged agent branch", "branch": branch,
                "reason": "merged into the base branch; git branch -d"}));
        }
    }
}

/// The base branch references that exist: the registered base on the remote and locally, else
/// the repository's default branch.
fn base_refs(git: &Git, repository: &Path, base: Option<&str>) -> Result<Vec<String>, String> {
    let Some(base) = base else {
        return Ok(base_branch(git, repository)?.into_iter().collect());
    };
    let mut found = Vec::new();
    for candidate in [
        format!("refs/remotes/origin/{base}"),
        format!("refs/heads/{base}"),
    ] {
        if let (Some(0), _) = git.call(
            repository,
            &["rev-parse", "--verify", "--quiet", &candidate],
        )? {
            found.push(candidate);
        }
    }
    Ok(found)
}

fn ancestor(git: &Git, repository: &Path, commit: &str, base: &str) -> Result<bool, String> {
    match git.call(repository, &["merge-base", "--is-ancestor", commit, base])? {
        (Some(0), _) => Ok(true),
        (Some(1), _) => Ok(false),
        (code, _) => Err(format!(
            "git merge-base --is-ancestor {commit} {base} ended with {code:?}"
        )),
    }
}

/// The branch tip is merged into a base; with no branch checked out, `HEAD` is reachable from a
/// base and the registered branch, when it still exists, is merged too.
fn merged_state(
    git: &Git,
    repository: &Path,
    worktree: &Worktree,
    registered_branch: Option<&str>,
    bases: &[String],
) -> Result<bool, String> {
    let merged_into_any = |commit: &str| -> Result<bool, String> {
        for base in bases {
            if ancestor(git, repository, commit, base)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if let Some(branch) = worktree.branch.as_deref() {
        return merged_into_any(&format!("refs/heads/{branch}"));
    }
    let head = git.ok(&worktree.path, &["rev-parse", "--verify", "HEAD"])?;
    if !merged_into_any(head.trim())? {
        return Ok(false);
    }
    if let Some(branch) = registered_branch {
        let reference = format!("refs/heads/{branch}");
        if let (Some(0), _) = git.call(
            repository,
            &["rev-parse", "--verify", "--quiet", &reference],
        )? {
            return merged_into_any(&reference);
        }
    }
    Ok(true)
}

fn modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_or(0, unix)
}

/// The latest of: registration, the folder's change time, the worktree's `HEAD`, index and
/// reference log, and its last commit.
fn last_used(git: &Git, path: &Path, entry: &WorktreeEntry) -> u64 {
    let mut last = entry.registered_unix.max(modified(path));
    if let Ok(directory) = git.ok(path, &["rev-parse", "--absolute-git-dir"]) {
        let directory = PathBuf::from(directory.trim());
        for name in ["HEAD", "index", "logs/HEAD"] {
            last = last.max(modified(&under(&directory, name)));
        }
    }
    if let Ok(committed) = git.ok(path, &["log", "-1", "--format=%ct", "HEAD"]) {
        last = last.max(committed.trim().parse().unwrap_or(0));
    }
    last
}

/// Handle one registered scratch folder. Returns whether its entry stays in the registry.
fn scratch(context: &Context, entry: &mut ScratchEntry, report: &mut Report) -> bool {
    let path = entry.path.clone();
    let folder = Path::new(&path);
    let keep = |report: &mut Report, reason: &str| {
        pending(report, &path, SCRATCH, reason, None);
        true
    };
    let Some(closed) = entry.closed_unix else {
        return keep(
            report,
            &format!(
                "plan item {0} is still open; `hive storage scratch close --plan-item {0}` marks it closed",
                entry.plan_item
            ),
        );
    };
    let metadata = match fs::symlink_metadata(folder) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if context.apply {
                report
                    .log
                    .push(json!({"action": "forgotten", "path": path, "kind": SCRATCH,
                    "reason": "the folder no longer exists; its registration was dropped"}));
            }
            return !context.apply;
        }
        Err(error) => return keep(report, &format!("cannot read it: {error}")),
    };
    if !metadata.is_dir() {
        return keep(report, "not a folder (links are never followed or removed)");
    }
    if folder.join(".git").exists() {
        return keep(
            report,
            "it holds a Git checkout; Hades removes checkouts only as registered worktrees",
        );
    }
    match context.holder(folder) {
        Ok(None) => {}
        Ok(Some(holder)) => {
            return keep(
                report,
                &format!(
                    "a running process uses it as its working folder ({})",
                    holder.display()
                ),
            )
        }
        Err(()) => {
            return keep(
                report,
                "the working folders of running processes cannot be read, so it may be in use",
            )
        }
    }
    let reason = format!(
        "plan item {} was closed on {}",
        entry.plan_item,
        hive_core::workspace::civil_date(i64::try_from(closed / super::DAY).unwrap_or(i64::MAX))
    );
    if !context.apply {
        report
            .candidates
            .push(json!({"path": path, "kind": SCRATCH, "bytes": 0, "reason": reason}));
        return true;
    }
    if report.removals() >= context.limit {
        return keep(report, "waits for the next run");
    }
    match (context.probes.remove_folder)(folder) {
        Ok(()) => {
            report.removed_because(path, SCRATCH, &reason);
            false
        }
        Err(error) => {
            let reason = format!("{error}; retried on the next run");
            record_failure(&mut entry.failure, &reason, context.now);
            report.skipped_because(&path, SCRATCH, &reason);
            true
        }
    }
}

/// Folders Hades never removes because nothing registered them: scratch folders under the
/// root's `hive-workspace/`, and linked worktrees of registered repositories that carry no
/// marker (team lane worktrees have their own rule and are not listed).
fn list_unregistered(
    root: &Path,
    registered: &[PathBuf],
    repositories: &[PathBuf],
    report: &mut Report,
) {
    let is_registered = |path: &Path| registered.iter().any(|known| registry::same(known, path));
    if let Ok(entries) = fs::read_dir(root.join(WORKSPACE)) {
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with("_archive-"))
            .map(|entry| entry.path())
            .filter(|path| !is_registered(path))
            .collect();
        found.sort();
        for path in found {
            report
                .unregistered
                .push(json!({"path": show(&path), "kind": SCRATCH,
                "reason": "not registered against a plan item; Hades never removes it"}));
        }
    }
    for repository in repositories {
        let Some(executable) = crate::knowledge_scan::resolve_git(repository) else {
            continue;
        };
        let git = Git(executable);
        let Ok(worktrees) = list(&git, repository) else {
            continue;
        };
        let lanes = canonical(repository).map(|root| root.join(LANE_WORKTREES));
        for worktree in worktrees.iter().skip(1) {
            if is_registered(&worktree.path)
                || lanes
                    .as_deref()
                    .is_some_and(|lanes| lane_branch(worktree, lanes).is_some())
            {
                continue;
            }
            report.unregistered.push(json!({"path": show(&worktree.path), "kind": WORKTREE,
                "reason": format!("no Hades marker (register it with `hive storage worktree register --path \"{}\"`); Hades never removes it", show(&worktree.path))}));
        }
    }
}

#[cfg(test)]
#[path = "registered_tests.rs"]
mod tests;
