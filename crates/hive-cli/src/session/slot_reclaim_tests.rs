//! OV170-317: reservations whose ticket is lost, and merged branches left after a task.

use super::tests::{code, pid, repo, run_at, Repo, START};
use super::*;
use crate::usage_control::TEST_SESSION;
use serde_json::Value;
use std::fs;

/// The owner's ticketless release of slot 1.
fn give_back(repo: &Repo, session: &str, process: &str, generation: &str, more: &[&str]) -> Value {
    let home = repo.home.to_str().unwrap().to_owned();
    let mut extra = vec![
        "--host",
        "claude",
        "--session-id",
        session,
        "--process-id",
        process,
        "--generation",
        generation,
        "--user-root",
        &home,
        "--slot",
        "1",
        "--worker-ended",
    ];
    extra.extend_from_slice(more);
    run_at("release", &repo.main, &extra, *START)
}

#[test]
fn a_lost_launching_reservation_is_returned_by_its_owner_and_claimed_again() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim(1, "t-1");
    let lost = claimed["data"]["ticket"].clone();
    let released = give_back(
        &repo,
        TEST_SESSION,
        &pid(),
        "1",
        &["--task", "t-1", "--outcome", "never-started"],
    );
    assert_eq!(code(&released), "hive.slot-released", "{released}");
    assert_eq!(
        code(&repo.with_ticket("verify", &lost, &[])),
        "hive.slot-ticket-stale"
    );
    let again = repo.claim(1, "t-1");
    assert_eq!(code(&again), "hive.slot-claimed", "{again}");
    let log = fs::read_to_string(repo.record().join("done/owner-releases.jsonl")).unwrap();
    assert!(
        log.contains("\"t-1\"") && log.contains("never-started"),
        "{log}"
    );
}

#[test]
fn a_running_reservation_is_returned_only_when_everything_matches() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim(1, "t-1");
    repo.with_ticket(
        "confirm-launch",
        &claimed["data"]["ticket"],
        &["--worker", "w"],
    );
    let owner = pid();
    let attempt = |session: &str, process: &str, more: &[&str]| {
        let answer = give_back(&repo, session, process, "1", more);
        assert_eq!(repo.slot_count(), 1, "{answer}");
        code(&answer).to_owned()
    };
    let failed = ["--task", "t-1", "--outcome", "failed", "--worker", "w"];
    assert_eq!(
        attempt("someone-else", &owner, &failed),
        "hive.slot-not-owner"
    );
    assert_eq!(attempt(TEST_SESSION, "1", &failed), "hive.slot-not-owner");
    assert_eq!(
        attempt(
            TEST_SESSION,
            &owner,
            &["--task", "t-2", "--outcome", "failed"]
        ),
        "hive.slot-task-mismatch"
    );
    assert_eq!(
        attempt(
            TEST_SESSION,
            &owner,
            &["--task", "t-1", "--outcome", "failed"]
        ),
        "hive.slot-worker-mismatch"
    );
    assert_eq!(
        attempt(
            TEST_SESSION,
            &owner,
            &[
                "--task",
                "t-1",
                "--outcome",
                "never-started",
                "--worker",
                "w"
            ]
        ),
        "hive.slot-traces-found"
    );
    let released = give_back(&repo, TEST_SESSION, &owner, "1", &failed);
    assert_eq!(code(&released), "hive.slot-released", "{released}");
}

#[test]
fn the_current_owner_returns_a_reservation_of_an_older_generation() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    repo.claim(1, "t-1");
    let path = repo.record().join("slots/slot-1/task.json");
    let before = fs::read(&path).unwrap();
    repo.takeover(TEST_SESSION, 1, false);
    // A reservation the takeover did not carry over.
    fs::write(&path, before).unwrap();
    let released = give_back(
        &repo,
        TEST_SESSION,
        &pid(),
        "2",
        &["--task", "t-1", "--outcome", "failed"],
    );
    assert_eq!(code(&released), "hive.slot-released", "{released}");
}

#[test]
fn the_ticketless_form_asks_for_the_outcome_and_the_worker_statement() {
    let parse_err = |more: &[&str]| {
        let mut arguments = vec![
            "--target",
            ".",
            "--host",
            "claude",
            "--session-id",
            "s",
            "--process-id",
            "1",
            "--generation",
            "1",
            "--slot",
            "1",
            "--task",
            "t",
        ];
        arguments.extend_from_slice(more);
        let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
        parse(Action::Release, &arguments).unwrap_err()
    };
    assert!(parse_err(&["--worker-ended"]).contains("--outcome"));
    assert!(parse_err(&["--outcome", "failed"]).contains("--worker-ended"));
}

fn git(repo: &Repo, arguments: &[&str]) {
    let status = crate::user_install::git_command()
        .arg("-C")
        .arg(&repo.main)
        .args(arguments)
        .status()
        .unwrap();
    assert!(status.success(), "git {arguments:?}");
}

#[test]
fn a_merged_branch_without_an_origin_branch_does_not_hold_a_done_release() {
    let repo = repo();
    fs::remove_dir_all(repo.main.join(".git")).unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch=develop"]);
    git(&repo, &["commit", "--quiet", "--allow-empty", "-m", "base"]);
    git(&repo, &["switch", "--quiet", "-c", "fix/x"]);
    git(&repo, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", "develop"],
    );
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim_from(&repo.main, 1, "t-1", &["--branch", "fix/x"]);
    let ticket = &claimed["data"]["ticket"];
    let done = |more: &[&str]| {
        let mut extra = vec!["--outcome", "done"];
        extra.extend_from_slice(more);
        repo.with_ticket("release", ticket, &extra)
    };
    let pull_request = ["--pull-request", "#7"];
    assert_eq!(
        code(&done(&pull_request)),
        "hive.slot-cleanup-incomplete",
        "unmerged"
    );
    git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", "fix/x"],
    );
    assert_eq!(
        code(&done(&[])),
        "hive.slot-cleanup-incomplete",
        "no pull request"
    );
    git(&repo, &["update-ref", "refs/remotes/origin/fix/x", "fix/x"]);
    assert_eq!(
        code(&done(&pull_request)),
        "hive.slot-cleanup-incomplete",
        "on origin"
    );
    git(&repo, &["update-ref", "-d", "refs/remotes/origin/fix/x"]);
    let released = done(&pull_request);
    assert_eq!(code(&released), "hive.slot-released", "{released}");
    assert_eq!(released["data"]["kept_branch"], "fix/x");
    assert!(released["next_action"]
        .as_str()
        .unwrap()
        .contains("git branch -d fix/x"));
}

#[test]
fn a_claims_human_output_starts_with_its_ticket() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim(1, "t-1");
    let text = crate::human_output::render(
        &claimed,
        crate::user_setup::InterfaceLanguage::En,
        "session",
    );
    let ticket = claimed["data"]["ticket"].as_str().unwrap();
    assert!(text.starts_with(&format!("Ticket: {ticket}\n")), "{text}");
}

/// OV170-356: the first lines of a missing record, added at the same moment, are all kept.
#[test]
fn first_lines_added_to_the_finished_records_at_once_are_all_kept() {
    const WRITERS: usize = 8;
    for round in 0..100 {
        let folder = tempfile::tempdir().unwrap();
        let done = Dir::open_ambient_dir(folder.path(), ambient_authority()).unwrap();
        let barrier = std::sync::Barrier::new(WRITERS);
        std::thread::scope(|scope| {
            for writer in 0..WRITERS {
                let (barrier, done) = (&barrier, &done);
                scope.spawn(move || {
                    barrier.wait();
                    append_done(done, INDEX_FILE, &format!("{writer}\n"))
                        .unwrap_or_else(|error| panic!("round {round}: {error}"));
                });
            }
        });
        let text = done.read_to_string(INDEX_FILE).unwrap();
        let mut lines: Vec<usize> = text.lines().map(|line| line.parse().unwrap()).collect();
        lines.sort_unstable();
        assert_eq!(lines, (0..WRITERS).collect::<Vec<_>>(), "round {round}");
    }
}
