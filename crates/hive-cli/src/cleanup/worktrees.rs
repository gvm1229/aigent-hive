//! Hades lane worktree step: mediation (`hive msg`) lanes run in Git worktrees at
//! `<repo>/.hive-lanes/<lane>` on branches named `hive/lane-<lane>`. Git, not Hive, owns those
//! worktrees, so this step asks Git to remove them, and only when nothing can be lost: the
//! worktree has no changes (untracked files count as changes) and its branch is merged into the
//! base branch, or its folder is already gone, or its last commit is older than the retention
//! with its upstream branch gone. A worktree outside both the path and the branch rule, the main
//! checkout and the worktree holding the current folder always stay.
use super::{pending, show, unix, Report, DAY};
use hive_core::state_registry::{Cleanup, CleanupTarget, LANE_BRANCH_PREFIX, LANE_WORKTREES};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(super) struct Git(pub(super) PathBuf);

impl Git {
    pub(super) fn call(
        &self,
        directory: &Path,
        arguments: &[&str],
    ) -> Result<(Option<i32>, String), String> {
        let output = crate::knowledge_scan::run_hardened_git(&self.0, directory, arguments)
            .map_err(|error| format!("git {}: {error}", arguments.join(" ")))?;
        Ok((
            output.exit_code,
            String::from_utf8_lossy(&output.stdout).into_owned(),
        ))
    }

    /// Standard output of a command that must succeed.
    pub(super) fn ok(&self, directory: &Path, arguments: &[&str]) -> Result<String, String> {
        let output = crate::knowledge_scan::run_hardened_git(&self.0, directory, arguments)
            .map_err(|error| format!("git {}: {error}", arguments.join(" ")))?;
        if output.success {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!(
                "git {} failed: {}",
                arguments.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }

    /// [`Self::ok`] for a slow command, such as removing a large worktree.
    pub(super) fn slow(&self, directory: &Path, arguments: &[&str]) -> Result<String, String> {
        let output = crate::knowledge_scan::run_hardened_git_within(
            &self.0,
            directory,
            arguments,
            std::time::Duration::from_mins(15),
        )
        .map_err(|error| format!("git {}: {error}", arguments.join(" ")))?;
        if output.success {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!(
                "git {} failed: {}",
                arguments.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

pub(super) struct Worktree {
    pub(super) path: PathBuf,
    pub(super) branch: Option<String>,
    pub(super) locked: bool,
    pub(super) prunable: bool,
}

/// `git worktree list --porcelain`, main checkout first.
pub(super) fn list(git: &Git, root: &Path) -> Result<Vec<Worktree>, String> {
    let text = git.ok(root, &["worktree", "list", "--porcelain"])?;
    let mut worktrees = Vec::new();
    for block in text.replace("\r\n", "\n").split("\n\n") {
        let mut worktree: Option<Worktree> = None;
        for line in block.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                worktree = Some(Worktree {
                    path: PathBuf::from(path),
                    branch: None,
                    locked: false,
                    prunable: false,
                });
            } else if let Some(current) = worktree.as_mut() {
                if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                    current.branch = Some(branch.to_owned());
                } else if line == "locked" || line.starts_with("locked ") {
                    current.locked = true;
                } else if line == "prunable" || line.starts_with("prunable ") {
                    current.prunable = true;
                }
            }
        }
        worktrees.extend(worktree);
    }
    Ok(worktrees)
}

/// The canonical form of `path`, or of its parent joined with its name when it is gone.
pub(super) fn canonical(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok().or_else(|| {
        Some(
            fs::canonicalize(path.parent()?)
                .ok()?
                .join(path.file_name()?),
        )
    })
}

/// The lane branch when the worktree matches both rules: a direct child of `lanes` and a
/// branch named `hive/lane-...`.
pub(super) fn lane_branch<'a>(worktree: &'a Worktree, lanes: &Path) -> Option<&'a str> {
    let branch = worktree
        .branch
        .as_deref()
        .filter(|branch| branch.starts_with(LANE_BRANCH_PREFIX))?;
    canonical(&worktree.path)
        .is_some_and(|path| path.parent() == Some(lanes))
        .then_some(branch)
}

/// origin/HEAD's target when set, else `main`, else `develop`.
pub(super) fn base_branch(git: &Git, root: &Path) -> Result<Option<String>, String> {
    let (code, out) = git.call(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )?;
    if code == Some(0) && !out.trim().is_empty() {
        return Ok(Some(out.trim().to_owned()));
    }
    for candidate in ["refs/heads/main", "refs/heads/develop"] {
        let (code, _) = git.call(root, &["rev-parse", "--verify", "--quiet", candidate])?;
        if code == Some(0) {
            return Ok(Some(candidate.to_owned()));
        }
    }
    Ok(None)
}

fn merged(git: &Git, root: &Path, branch: &str, base: Option<&str>) -> Result<bool, String> {
    let Some(base) = base else { return Ok(false) };
    let reference = format!("refs/heads/{branch}");
    match git.call(root, &["merge-base", "--is-ancestor", &reference, base])? {
        (Some(0), _) => Ok(true),
        (Some(1), _) => Ok(false),
        (code, _) => Err(format!(
            "git merge-base --is-ancestor {reference} {base} ended with {code:?}"
        )),
    }
}

/// Last commit older than `keep` seconds and the upstream branch gone.
fn expired(git: &Git, root: &Path, branch: &str, now: u64, keep: u64) -> Result<bool, String> {
    let reference = format!("refs/heads/{branch}");
    let committed: u64 = git
        .ok(root, &["log", "-1", "--format=%ct", &reference])?
        .trim()
        .parse()
        .map_err(|_| format!("cannot read the last commit time of {branch}"))?;
    if now < committed.saturating_add(keep) {
        return Ok(false);
    }
    let track = git.ok(
        root,
        &["for-each-ref", "--format=%(upstream:track)", &reference],
    )?;
    Ok(track.trim() == "[gone]")
}

/// Run the step for one Hive root. A missing Git or any Git error is reported once and stops
/// the step for this root; nothing else is affected.
pub(super) fn sweep(
    target: &CleanupTarget,
    root: &Path,
    now: SystemTime,
    apply: bool,
    limit: usize,
    report: &mut Report,
) {
    let git_entry = root.join(".git");
    if !git_entry.exists() {
        return;
    }
    // Nothing to look at: no lane folder and no linked worktree registered.
    if !root.join(LANE_WORKTREES).exists()
        && git_entry.is_dir()
        && !git_entry.join("worktrees").is_dir()
    {
        return;
    }
    let Some(executable) = crate::knowledge_scan::resolve_git(root) else {
        report.error(format!(
            "Git is not available, so lane worktrees in {} were not checked",
            root.display()
        ));
        return;
    };
    if let Err(error) = sweep_with(&Git(executable), target, root, now, apply, limit, report) {
        report.error(format!(
            "lane worktrees in {} were not checked further: {error}",
            root.display()
        ));
    }
}

#[allow(clippy::too_many_lines)]
fn sweep_with(
    git: &Git,
    target: &CleanupTarget,
    root: &Path,
    now: SystemTime,
    apply: bool,
    limit: usize,
    report: &mut Report,
) -> Result<(), String> {
    let canonical_root = fs::canonicalize(root).map_err(|error| error.to_string())?;
    let lanes = canonical_root.join(LANE_WORKTREES);
    let current = std::env::current_dir()
        .ok()
        .and_then(|directory| fs::canonicalize(directory).ok());
    let days = match target.cleanup {
        Cleanup::RetainDays(days) => days,
        _ => super::STALE_AFTER_DAYS,
    };
    let keep = u64::from(days) * DAY;
    let mut worktrees = list(git, root)?;
    if worktrees.is_empty() {
        return Ok(());
    }
    // The first entry is the main checkout; it is never a candidate.
    let main = canonical(&worktrees.remove(0).path);
    let base = base_branch(git, root)?;
    let gone = |worktree: &Worktree| worktree.prunable || !worktree.path.exists();
    if apply
        && report.removals() < limit
        && worktrees
            .iter()
            .any(|worktree| gone(worktree) && lane_branch(worktree, &lanes).is_some())
    {
        git.ok(root, &["worktree", "prune"])?;
        let left: Vec<PathBuf> = list(git, root)?
            .into_iter()
            .map(|worktree| worktree.path)
            .collect();
        for worktree in &worktrees {
            if let Some(branch) = lane_branch(worktree, &lanes) {
                if gone(worktree) && !left.contains(&worktree.path) {
                    report.removed_because(
                        show(&worktree.path),
                        target.report_name,
                        "its folder was already gone; git worktree prune dropped Git's record",
                    );
                    if merged(git, root, branch, base.as_deref())? {
                        delete_branch(git, root, branch, report);
                    }
                }
            }
        }
        worktrees.retain(|worktree| left.contains(&worktree.path));
    }
    for worktree in &worktrees {
        let Some(branch) = lane_branch(worktree, &lanes) else {
            continue;
        };
        let path = &worktree.path;
        let canonical_path = canonical(path);
        if canonical_path == main || canonical_path.as_deref() == Some(canonical_root.as_path()) {
            continue;
        }
        let keep_because = |report: &mut Report, reason: &str| {
            report.pending.push(pending(path, target, reason, None));
        };
        if worktree.locked {
            keep_because(report, "the lane worktree is locked");
            continue;
        }
        if let (Some(current), Some(worktree_path)) = (&current, &canonical_path) {
            if current.starts_with(worktree_path) {
                keep_because(report, "the current folder is inside this lane worktree");
                continue;
            }
        }
        let removable = if gone(worktree) {
            Some("its folder was already gone")
        } else {
            let changes = git.ok(path, &["status", "--porcelain", "--untracked-files=all"])?;
            if !changes.trim().is_empty() {
                keep_because(
                    report,
                    "the lane worktree has changes or untracked files; Hive never removes them",
                );
                continue;
            }
            if merged(git, root, branch, base.as_deref())? {
                Some("clean, and its branch is merged into the base branch")
            } else if expired(git, root, branch, unix(now), keep)? {
                Some("clean, its last commit is past the retention and its upstream branch is gone")
            } else {
                None
            }
        };
        let Some(why) = removable else {
            keep_because(
                report,
                &format!(
                    "its branch {branch} is not merged into {}; it stays until then, or until its \
                     last commit is {days} day(s) old and its upstream branch is gone",
                    base.as_deref().unwrap_or("the base branch")
                ),
            );
            continue;
        };
        if !apply {
            report.candidates.push(
                json!({"path": show(path), "kind": target.report_name, "branch": branch, "bytes": 0}),
            );
            continue;
        }
        if report.removals() >= limit {
            keep_because(report, "waits for the next run");
            continue;
        }
        let shown = show(path);
        match git.ok(root, &["worktree", "remove", &shown]) {
            Ok(_) => {
                report.removed_because(shown, target.report_name, why);
                if merged(git, root, branch, base.as_deref())? {
                    delete_branch(git, root, branch, report);
                }
            }
            Err(error) => report.skipped_because(&shown, target.report_name, &error),
        }
    }
    Ok(())
}

/// `git branch -d` (never `-D`): Git itself refuses a branch that is not fully merged.
pub(super) fn delete_branch(git: &Git, root: &Path, branch: &str, report: &mut Report) {
    match git.ok(root, &["branch", "-d", branch]) {
        Ok(_) => report
            .branches
            .push(json!({"branch": branch, "repository": show(root)})),
        Err(error) => report
            .skipped
            .push(json!({"path": format!("{} ({branch})", show(root)), "reason": error})),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{notice_text, record, run, take_automatic, Roots};
    use super::*;

    fn git(directory: &Path, arguments: &[&str]) {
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

    fn lane(root: &Path, folder: &str, branch: &str) -> PathBuf {
        let path = root.join(folder);
        git(
            root,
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
        path
    }

    #[test]
    fn merged_clean_lanes_go_and_everything_else_stays() {
        let temporary = tempfile::tempdir().unwrap();
        if crate::knowledge_scan::resolve_git(temporary.path()).is_none() {
            eprintln!("skipped: git is not on PATH");
            return;
        }
        let root = temporary.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        commit(&root, "base.txt");
        // A clean lane whose branch is merged into main.
        let merged_lane = lane(&root, ".hive-lanes/a", "hive/lane-a");
        commit(&merged_lane, "a.txt");
        git(&root, &["merge", "-q", "--ff-only", "hive/lane-a"]);
        // A merged lane with an untracked file.
        let dirty = lane(&root, ".hive-lanes/b", "hive/lane-b");
        fs::write(dirty.join("notes.txt"), b"keep me").unwrap();
        // A recent lane with unmerged work.
        let unmerged = lane(&root, ".hive-lanes/c", "hive/lane-c");
        commit(&unmerged, "c.txt");
        // Right path, other branch name; and lane branch name, other path.
        let other_branch = lane(&root, ".hive-lanes/x", "feature/x");
        let other_path = lane(&root, "elsewhere/d", "hive/lane-d");
        // A lane whose folder is already gone.
        let vanished = lane(&root, ".hive-lanes/e", "hive/lane-e");
        commit(&vanished, "e.txt");
        fs::remove_dir_all(&vanished).unwrap();

        let roots = Roots {
            hive: vec![root.clone()],
            prefix: None,
            temp: None,
        };
        let preview = run(&roots, SystemTime::now(), false, 100);
        assert!(merged_lane.exists() && preview.removed.is_empty());
        assert!(preview
            .candidates
            .iter()
            .any(|item| item["branch"] == "hive/lane-a"));

        let report = run(&roots, SystemTime::now(), true, 100);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(!merged_lane.exists());
        assert!(!exists(&root, "refs/heads/hive/lane-a"));
        assert!(report
            .removed
            .iter()
            .any(|path| canonical(Path::new(path)) == canonical(&merged_lane)));
        assert!(report
            .removed
            .iter()
            .any(|path| canonical(Path::new(path)) == canonical(&vanished)));
        // The unmerged vanished lane keeps its branch: only merged branches are deleted.
        assert!(exists(&root, "refs/heads/hive/lane-e"));
        assert_eq!(report.branches.len(), 1, "{:?}", report.branches);
        for kept in [&dirty, &unmerged, &other_branch, &other_path, &root] {
            assert!(kept.exists(), "{}", kept.display());
        }
        for branch in ["hive/lane-b", "hive/lane-c", "feature/x", "hive/lane-d"] {
            assert!(exists(&root, &format!("refs/heads/{branch}")), "{branch}");
        }
        assert!(dirty.join("notes.txt").exists());

        // The Hades notice names the removed worktree and the deleted branch.
        record(&report);
        let outcome = take_automatic().unwrap();
        let text = notice_text(&outcome, false).unwrap();
        assert!(text.contains("hive/lane-a"), "{text}");
        assert!(text.contains(".hive-lanes"), "{text}");
    }

    /// A clean, unmerged lane whose last commit is older than the 7-day retention and whose
    /// upstream branch is gone loses its folder; its branch stays because it is not merged.
    /// The same lane with a recent commit stays whole.
    #[test]
    fn an_expired_lane_with_its_upstream_gone_loses_its_folder_and_keeps_its_branch() {
        let temporary = tempfile::tempdir().unwrap();
        if crate::knowledge_scan::resolve_git(temporary.path()).is_none() {
            eprintln!("skipped: git is not on PATH");
            return;
        }
        let root = temporary.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        commit(&root, "base.txt");
        let remote = temporary.path().join("remote.git");
        // The remote needs no repository: an upstream is gone when its tracking ref is missing.
        git(
            &root,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        let old = lane(&root, ".hive-lanes/f", "hive/lane-f");
        fs::write(old.join("f.txt"), b"f").unwrap();
        git(&old, &["add", "f.txt"]);
        let ten_days_ago = format!("{} +0000", unix(SystemTime::now()) - 10 * DAY);
        let output = crate::user_install::git_command()
            .arg("-C")
            .arg(&old)
            .args(["commit", "-q", "-m", "f.txt"])
            .env("GIT_AUTHOR_DATE", &ten_days_ago)
            .env("GIT_COMMITTER_DATE", &ten_days_ago)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let recent = lane(&root, ".hive-lanes/g", "hive/lane-g");
        commit(&recent, "g.txt");
        // Each branch tracks an upstream branch that no longer exists on the remote.
        for branch in ["hive/lane-f", "hive/lane-g"] {
            git(
                &root,
                &["config", &format!("branch.{branch}.remote"), "origin"],
            );
            git(
                &root,
                &[
                    "config",
                    &format!("branch.{branch}.merge"),
                    &format!("refs/heads/{branch}"),
                ],
            );
        }

        let roots = Roots {
            hive: vec![root.clone()],
            prefix: None,
            temp: None,
        };
        let report = run(&roots, SystemTime::now(), true, 100);
        assert_eq!(report.errors, Vec::<String>::new());
        assert!(!old.exists(), "{}", old.display());
        assert!(report
            .removed
            .iter()
            .any(|path| canonical(Path::new(path)) == canonical(&old)));
        assert!(exists(&root, "refs/heads/hive/lane-f"));
        assert_eq!(report.branches, Vec::<serde_json::Value>::new());
        assert!(recent.exists());
        assert!(exists(&root, "refs/heads/hive/lane-g"));
    }

    #[test]
    fn a_folder_without_git_is_left_alone() {
        let temporary = tempfile::tempdir().unwrap();
        fs::create_dir_all(temporary.path().join(".hive-lanes/a")).unwrap();
        let roots = Roots {
            hive: vec![temporary.path().to_path_buf()],
            prefix: None,
            temp: None,
        };
        let report = run(&roots, SystemTime::now(), true, 100);
        assert!(report.removed.is_empty() && report.errors.is_empty());
        assert!(temporary.path().join(".hive-lanes/a").exists());
    }
}
