//! Each safety limit of the agent worktree and scratch folder step has a test here. Every test
//! works only in temporary folders and temporary Git repositories.
use super::super::{run_with, Report, Roots};
use super::*;
use std::time::Duration;

const LATER: Duration = Duration::from_secs(48 * HOUR);

fn git(directory: &Path, arguments: &[&str]) -> String {
    let output = crate::user_install::git_command()
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn exists(root: &Path, reference: &str) -> bool {
    crate::user_install::git_command()
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--verify", "--quiet", reference])
        .output()
        .unwrap()
        .status
        .success()
}

fn commit(directory: &Path, name: &str) {
    fs::write(directory.join(name), name).unwrap();
    git(directory, &["add", name]);
    git(directory, &["commit", "-q", "-m", name]);
}

struct Fixture {
    _temporary: tempfile::TempDir,
    /// User root holding `.hive/`.
    home: PathBuf,
    repo: PathBuf,
}

/// `None` when Git is missing; the test is then skipped.
fn fixture() -> Option<Fixture> {
    let temporary = tempfile::tempdir().unwrap();
    if crate::knowledge_scan::resolve_git(temporary.path()).is_none() {
        eprintln!("skipped: git is not on PATH");
        return None;
    }
    let base = temporary.path().to_path_buf();
    let home = base.join("home");
    fs::create_dir_all(home.join(".hive")).unwrap();
    let repo = base.join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    git(&repo, &["config", "user.name", "Test"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    commit(&repo, "base.txt");
    Some(Fixture {
        _temporary: temporary,
        home,
        repo,
    })
}

impl Fixture {
    /// A worktree at `<repo>/<folder>` on a new branch with one commit.
    fn worktree(&self, folder: &str, branch: &str) -> PathBuf {
        let path = self.repo.join(folder);
        git(
            &self.repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                path.to_str().unwrap(),
                "main",
            ],
        );
        commit(&path, &format!("{}.txt", branch.replace('/', "-")));
        path
    }

    /// A worktree whose branch is merged into main.
    fn merged(&self, folder: &str, branch: &str) -> PathBuf {
        let path = self.worktree(folder, branch);
        git(&self.repo, &["merge", "-q", "--ff-only", branch]);
        path
    }

    fn register(&self, path: &Path) {
        registry::register_worktree(&self.home, path, None, "claude", unix(SystemTime::now()))
            .unwrap();
    }

    fn roots(&self) -> Roots {
        Roots {
            hive: vec![self.home.clone()],
            prefix: None,
            temp: None,
        }
    }

    fn run(&self, now: SystemTime, apply: bool, probes: &Probes) -> Report {
        run_with(&self.roots(), now, apply, 100, probes)
    }
}

#[allow(clippy::unnecessary_wraps)]
fn no_pull_request(_: &Path, _: &str) -> Result<bool, String> {
    Ok(false)
}

#[allow(clippy::unnecessary_wraps)]
fn no_process() -> Option<Vec<PathBuf>> {
    Some(Vec::new())
}

fn quiet() -> Probes<'static> {
    Probes {
        open_pull_request: &no_pull_request,
        working_folders: &no_process,
        remove_folder: &remove_folder,
    }
}

fn reason<'a>(report: &'a Report, path: &Path) -> &'a str {
    report
        .pending
        .iter()
        .find(|item| registry::same(Path::new(item["path"].as_str().unwrap()), path))
        .and_then(|item| item["reason"].as_str())
        .unwrap_or_else(|| panic!("{} is not pending: {:?}", path.display(), report.pending))
}

fn removed(report: &Report, path: &Path) -> bool {
    report
        .removed
        .iter()
        .any(|item| canonical(Path::new(item)) == canonical(path))
}

/// Limit 1: only a registered marker makes a worktree removable. A merged, clean worktree under
/// the host folder `.claude/worktrees/` with no marker stays and is listed for the user; the
/// main checkout and plain folders cannot be registered.
#[test]
fn limit1_only_a_registered_marker_makes_a_worktree_removable() {
    let Some(fixture) = fixture() else { return };
    let marked = fixture.merged(".claude/worktrees/marked", "agent/marked");
    let unmarked = fixture.merged(".claude/worktrees/unmarked", "agent/unmarked");
    fixture.register(&marked);
    assert!(registry::register_worktree(&fixture.home, &fixture.repo, None, "hive", 0).is_err());
    let plain = fixture.home.join("plain");
    fs::create_dir_all(&plain).unwrap();
    assert!(registry::register_worktree(&fixture.home, &plain, None, "hive", 0).is_err());
    assert!(
        registry::register_worktree(&fixture.home, &marked.join("x"), None, "hive", 0).is_err()
    );

    let report = fixture.run(SystemTime::now() + LATER, true, &quiet());
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(!marked.exists());
    assert!(removed(&report, &marked));
    assert!(!exists(&fixture.repo, "refs/heads/agent/marked"));
    assert!(unmarked.exists());
    assert!(exists(&fixture.repo, "refs/heads/agent/unmarked"));
    assert!(report
        .unregistered
        .iter()
        .any(|item| { registry::same(Path::new(item["path"].as_str().unwrap()), &unmarked) }));
    assert!(fixture.repo.join("base.txt").exists());
}

/// Limit 2: every condition must hold. Each worktree below breaks exactly one and stays with
/// its reason; the one that meets them all goes, with `git worktree prune` and `git branch -d`.
/// A worktree whose branch is gone but whose `HEAD` is reachable from the base also goes.
#[test]
#[allow(clippy::too_many_lines)]
fn limit2_each_unmet_condition_keeps_the_worktree() {
    let Some(fixture) = fixture() else { return };
    let ready = fixture.merged("wt/ready", "agent/ready");
    let unmerged = fixture.worktree("wt/unmerged", "agent/unmerged");
    let tracked = fixture.merged("wt/tracked", "agent/tracked");
    fs::write(tracked.join("base.txt"), "changed").unwrap();
    let untracked = fixture.merged("wt/untracked", "agent/untracked");
    fs::write(untracked.join("notes.txt"), "keep me").unwrap();
    let open = fixture.merged("wt/open", "agent/open");
    let unknown = fixture.merged("wt/unknown", "agent/unknown");
    let busy = fixture.merged("wt/busy", "agent/busy");
    let detached = fixture.merged("wt/detached", "agent/detached");
    for path in [
        &ready, &unmerged, &tracked, &untracked, &open, &unknown, &busy, &detached,
    ] {
        fixture.register(path);
    }
    // After registration its branch goes; its HEAD stays reachable from main.
    let head = git(&detached, &["rev-parse", "HEAD"]);
    git(&detached, &["checkout", "-q", head.trim()]);
    git(&fixture.repo, &["branch", "-d", "agent/detached"]);
    let pull_requests = |_: &Path, branch: &str| match branch {
        "agent/open" => Ok(true),
        "agent/unknown" => Err("gh is not available".to_owned()),
        _ => Ok(false),
    };
    let busy_folder = busy.join("sub");
    fs::create_dir_all(&busy_folder).unwrap();
    let folders = || Some(vec![busy_folder.clone()]);
    let probes = Probes {
        open_pull_request: &pull_requests,
        working_folders: &folders,
        remove_folder: &remove_folder,
    };

    // Not yet idle: everything stays, even the ready worktree.
    let early = fixture.run(SystemTime::now(), true, &probes);
    assert!(early.removed.is_empty(), "{:?}", early.removed);
    assert!(reason(&early, &ready).contains("hour(s) unused"));
    assert!(ready.exists());

    let report = fixture.run(SystemTime::now() + LATER, true, &probes);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(!ready.exists() && removed(&report, &ready));
    assert!(!exists(&fixture.repo, "refs/heads/agent/ready"));
    assert!(report
        .branches
        .iter()
        .any(|item| item["branch"] == "agent/ready"));
    assert!(!detached.exists() && removed(&report, &detached));
    assert!(reason(&report, &unmerged).contains("not merged"));
    assert!(reason(&report, &tracked).contains("changes or untracked"));
    assert!(reason(&report, &untracked).contains("changes or untracked"));
    assert!(reason(&report, &open).contains("open pull request"));
    assert!(reason(&report, &unknown).contains("cannot be determined"));
    assert!(reason(&report, &busy).contains("working folder"));
    for kept in [&unmerged, &tracked, &untracked, &open, &unknown, &busy] {
        assert!(kept.exists(), "{}", kept.display());
    }
    for branch in [
        "unmerged",
        "tracked",
        "untracked",
        "open",
        "unknown",
        "busy",
    ] {
        assert!(
            exists(&fixture.repo, &format!("refs/heads/agent/{branch}")),
            "{branch}"
        );
    }
    assert_eq!(
        fs::read_to_string(tracked.join("base.txt")).unwrap(),
        "changed"
    );
    assert!(untracked.join("notes.txt").exists());
    // `git worktree prune` left no record of the removed worktrees.
    let listed = git(&fixture.repo, &["worktree", "list", "--porcelain"]);
    assert!(
        !listed.contains("wt/ready") && !listed.contains("wt/detached"),
        "{listed}"
    );
    // The kept entries stay registered; the removed ones left the registry.
    let registry = registry::load(&fixture.home).unwrap();
    assert_eq!(registry.worktrees.len(), 6);
}

/// Limit 3: a scratch folder goes only when registered against a plan item and only after
/// that item is closed. Unregistered folders are listed and never touched; risky folders
/// cannot be registered.
#[test]
fn limit3_scratch_folders_need_a_registered_closed_plan_item() {
    let temporary = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(temporary.path()).unwrap();
    fs::create_dir_all(home.join(".hive")).unwrap();
    let registered = home.join("hive-workspace/2026-12-11-probe");
    let loose = home.join("hive-workspace/2026-12-11-loose");
    for folder in [&registered, &loose] {
        fs::create_dir_all(folder.join("out")).unwrap();
        fs::write(folder.join("out/a.txt"), "a").unwrap();
    }
    registry::register_scratch(&home, &registered, "HAD-001", 0).unwrap();
    assert!(registry::register_scratch(&home, &home, "HAD-001", 0).is_err());
    assert!(registry::register_scratch(&home, &home.join(".hive"), "HAD-001", 0).is_err());
    assert!(registry::register_scratch(&home, &registered, "bad id", 0).is_err());
    let checkout = home.join("checkout");
    fs::create_dir_all(checkout.join(".git")).unwrap();
    assert!(registry::register_scratch(&home, &checkout, "HAD-001", 0).is_err());
    let roots = Roots {
        hive: vec![home.clone()],
        prefix: None,
        temp: None,
    };

    let open = run_with(&roots, SystemTime::now() + LATER, true, 100, &quiet());
    assert!(registered.exists() && loose.exists());
    assert!(reason(&open, &registered).contains("still open"));
    assert!(open
        .unregistered
        .iter()
        .any(|item| registry::same(Path::new(item["path"].as_str().unwrap()), &loose)));

    assert!(registry::close_plan_item(&home, "HAD-002", 1).is_err());
    registry::close_plan_item(&home, "HAD-001", 1).unwrap();
    let closed = run_with(&roots, SystemTime::now(), true, 100, &quiet());
    assert!(!registered.exists());
    assert!(removed(&closed, &registered));
    assert!(loose.join("out/a.txt").exists());
    assert_eq!(registry::load(&home).unwrap().scratch.len(), 0);
}

/// Limit 4: a removal that fails because something holds the folder is skipped, recorded in
/// the registry and retried on the next run. Nothing is unlocked or stopped.
#[test]
fn limit4_a_held_scratch_folder_is_skipped_recorded_and_retried() {
    let temporary = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(temporary.path()).unwrap();
    fs::create_dir_all(home.join(".hive")).unwrap();
    let folder = home.join("scratch");
    fs::create_dir_all(&folder).unwrap();
    registry::register_scratch(&home, &folder, "HAD-004", 0).unwrap();
    registry::close_plan_item(&home, "HAD-004", 0).unwrap();
    let roots = Roots {
        hive: vec![home.clone()],
        prefix: None,
        temp: None,
    };
    let held = |_: &Path| -> std::io::Result<()> {
        Err(std::io::Error::other(
            "the folder is in use by another process",
        ))
    };
    let probes = Probes {
        open_pull_request: &no_pull_request,
        working_folders: &no_process,
        remove_folder: &held,
    };
    let first = run_with(&roots, SystemTime::now(), true, 100, &probes);
    assert!(folder.exists());
    assert!(first.skipped[0]["reason"]
        .as_str()
        .unwrap()
        .contains("retried on the next run"));
    let failure = registry::load(&home).unwrap().scratch[0]
        .failure
        .clone()
        .unwrap();
    assert_eq!(failure.attempts, 1);
    assert!(failure.reason.contains("in use"));
    let second = run_with(&roots, SystemTime::now(), true, 100, &quiet());
    assert!(!folder.exists() && removed(&second, &folder));
}

/// Hold a file inside `folder` so that `git worktree remove` cannot delete it: on Windows an
/// open handle that shares no deletion, elsewhere a read-only parent folder.
struct Hold {
    #[cfg(windows)]
    _file: fs::File,
    #[cfg(not(windows))]
    folder: PathBuf,
}

impl Hold {
    fn new(worktree: &Path) -> Self {
        let folder = worktree.join("held");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("file.txt"), "held").unwrap();
        git(worktree, &["add", "held/file.txt"]);
        git(worktree, &["commit", "-q", "-m", "held"]);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                // Others may read it but never delete it.
                .share_mode(1)
                .open(folder.join("file.txt"))
                .unwrap();
            Self { _file: file }
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
            Self { folder }
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.folder, fs::Permissions::from_mode(0o755));
        }
    }
}

/// Limit 4 with a real held worktree: the first run fails and records it; once released, the
/// next run finishes the removal Hades started.
#[test]
fn limit4_a_held_worktree_is_skipped_recorded_and_finished_on_the_next_run() {
    let Some(fixture) = fixture() else { return };
    let path = fixture.worktree("wt/held", "agent/held");
    let hold = Hold::new(&path);
    git(&fixture.repo, &["merge", "-q", "--ff-only", "agent/held"]);
    fixture.register(&path);
    #[cfg(not(windows))]
    if fs::write(path.join("held/probe"), "x").is_ok() {
        eprintln!("skipped: this account writes into read-only folders");
        return;
    }
    let first = fixture.run(SystemTime::now() + LATER, true, &quiet());
    assert!(path.join("held/file.txt").exists());
    assert!(
        first.skipped.iter().any(|item| item["reason"]
            .as_str()
            .unwrap()
            .contains("retried on the next run")),
        "{:?} {:?}",
        first.skipped,
        first.pending
    );
    let entry = registry::load(&fixture.home).unwrap().worktrees[0].clone();
    assert_eq!(entry.failure.unwrap().attempts, 1);
    drop(hold);
    let second = fixture.run(SystemTime::now() + LATER, true, &quiet());
    assert!(second.errors.is_empty(), "{:?}", second.errors);
    assert!(!path.exists(), "{:?}", second.pending);
    assert!(removed(&second, &path));
    assert!(!exists(&fixture.repo, "refs/heads/agent/held"));
    assert_eq!(registry::load(&fixture.home).unwrap().worktrees.len(), 0);
}

/// Limit 5: the preview names what would go and why and what stays and why, changing nothing;
/// the applying run writes each removal with its path and reason to the cleanup log.
#[test]
fn limit5_preview_explains_everything_and_each_removal_is_logged() {
    let Some(fixture) = fixture() else { return };
    let ready = fixture.merged("wt/ready", "agent/ready");
    let unmerged = fixture.worktree("wt/unmerged", "agent/unmerged");
    fixture.register(&ready);
    fixture.register(&unmerged);
    let before = fs::read(registry::registry_path(&fixture.home)).unwrap();

    let preview = fixture.run(SystemTime::now() + LATER, false, &quiet());
    assert!(ready.exists() && preview.removed.is_empty());
    let candidate = preview
        .candidates
        .iter()
        .find(|item| item["branch"] == "agent/ready")
        .unwrap();
    assert!(candidate["reason"]
        .as_str()
        .unwrap()
        .contains("merged into"));
    assert!(reason(&preview, &unmerged).contains("not merged"));
    assert_eq!(
        preview.worktree_idle_hours,
        Some(registry::DEFAULT_IDLE_HOURS)
    );
    assert_eq!(
        fs::read(registry::registry_path(&fixture.home)).unwrap(),
        before
    );
    assert!(!under(&fixture.home, super::super::CLEANUP_LOG).exists());

    let report = fixture.run(SystemTime::now() + LATER, true, &quiet());
    assert!(!ready.exists());
    let log = fs::read_to_string(under(&fixture.home, super::super::CLEANUP_LOG)).unwrap();
    let lines: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let entry = lines
        .iter()
        .find(|line| line["action"] == "removed")
        .unwrap();
    assert!(entry["path"].as_str().unwrap().contains("ready"), "{entry}");
    assert!(entry["reason"].as_str().unwrap().contains("merged into"));
    assert!(entry["at_unix"].is_u64());
    assert!(lines.iter().any(|line| line["action"] == "branch-deleted"));
    assert_eq!(report.log.len(), lines.len());
}

/// Limit 6: without a registry nothing new happens and no file is created; a damaged or newer
/// registry stops only this step, is never overwritten, and the other rules still run.
#[test]
fn limit6_a_missing_or_unreadable_registry_changes_nothing_else() {
    let temporary = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(temporary.path()).unwrap();
    let quarantined = home.join(".hive/quarantine/2026-01-01/x.json");
    fs::create_dir_all(quarantined.parent().unwrap()).unwrap();
    fs::write(&quarantined, "{}").unwrap();
    let roots = Roots {
        hive: vec![home.clone()],
        prefix: None,
        temp: None,
    };
    let old = SystemTime::now() + Duration::from_secs(40 * super::super::DAY);
    let report = run_with(&roots, old, true, 100, &quiet());
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(!quarantined.exists());
    assert!(!registry::registry_path(&home).exists());
    assert_eq!(report.worktree_idle_hours, None);

    for damaged in ["{not json", "{\"schema_version\": 2}"] {
        fs::create_dir_all(quarantined.parent().unwrap()).unwrap();
        fs::write(&quarantined, "{}").unwrap();
        fs::create_dir_all(home.join(".hive/state")).unwrap();
        fs::write(registry::registry_path(&home), damaged).unwrap();
        let report = run_with(&roots, old, true, 100, &quiet());
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(
            report.errors[0].contains("removes nothing"),
            "{:?}",
            report.errors
        );
        assert!(!quarantined.exists());
        assert_eq!(
            fs::read_to_string(registry::registry_path(&home)).unwrap(),
            damaged
        );
        assert!(
            registry::register_scratch(&home, &home.join(".hive/quarantine"), "X-1", 0).is_err()
        );
    }
}

/// Limit 2 idle time is configurable and shown; the default is 24 hours.
#[test]
fn the_idle_time_has_a_default_and_can_be_changed() {
    let temporary = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(temporary.path()).unwrap();
    fs::create_dir_all(home.join(".hive")).unwrap();
    let root = home.to_string_lossy().into_owned();
    let config = |extra: &[&str]| {
        let mut arguments: Vec<String> = ["config", "--user-root", root.as_str()]
            .iter()
            .map(|value| (*value).to_owned())
            .collect();
        arguments.extend(extra.iter().map(|value| (*value).to_owned()));
        registry::worktree_command(&arguments)
    };
    let shown = config(&[]).unwrap();
    assert_eq!(shown.data.unwrap()["worktree_idle_hours"], 24);
    let changed = config(&["--idle-hours", "6"]).unwrap();
    assert_eq!(changed.data.unwrap()["worktree_idle_hours"], 6);
    assert_eq!(registry::load(&home).unwrap().idle_hours(), 6);
    assert!(config(&["--idle-hours", "0"]).is_err());
    assert!(config(&["--idle-hours", "x"]).is_err());
    assert!(config(&["--plan-item", "A-1"]).is_err());
}

/// Limit 2, live working folders: the system probe sees a real running process whose working
/// folder is a temporary folder, so such a folder is never removed.
#[test]
fn the_system_probe_sees_a_running_process_working_folder() {
    let temporary = tempfile::tempdir().unwrap();
    let Some(executable) = crate::knowledge_scan::resolve_git(temporary.path()) else {
        eprintln!("skipped: git is not on PATH");
        return;
    };
    git(temporary.path(), &["init", "-q"]);
    // `git cat-file --batch` waits on its input until the pipe closes.
    let mut child = std::process::Command::new(executable)
        .args(["cat-file", "--batch"])
        .current_dir(temporary.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let wanted = fs::canonicalize(temporary.path()).unwrap();
    let mut seen = false;
    for _ in 0..50 {
        let folders = process_working_folders().unwrap_or_default();
        if folders
            .iter()
            .any(|folder| fs::canonicalize(folder).is_ok_and(|folder| folder == wanted))
        {
            seen = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(child.stdin.take());
    let _ = child.wait();
    assert!(seen, "no running process reported {}", wanted.display());
}
