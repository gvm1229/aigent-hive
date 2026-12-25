//! OV170-247, ST-1 to ST-8 and ST-10; ST-9 is in `usage_tools/tests.rs`.

use super::super::source_tests::source_repo;
use super::super::tests::{repo, run_at, Repo, START};
use super::*;
use crate::usage_control::TEST_SESSION;
use serde_json::json;
use std::fs;

fn call(session: &str, cwd: &Path, tool: &str, tool_input: &Value) -> Value {
    json!({
        "hook_event_name": "PreToolUse", "session_id": session, "cwd": cwd,
        "tool_name": tool, "tool_input": tool_input,
    })
}

fn start(session: &str, cwd: &Path, brief: &str) -> Value {
    call(
        session,
        cwd,
        "mcp__ccd_session__start_session",
        &json!({"initiation": "user_asked", "title": "Task", "prompt": brief}),
    )
}

fn judged(repo: &Repo, input: &Value) -> StartGate {
    judge_start("claude", input, &repo.home, false, *START)
}

fn assert_refused(gate: &StartGate, why: &str) {
    let StartGate::Refuse(reason) = gate else {
        panic!("not refused: {gate:?}");
    };
    assert!(reason.contains("hive.slot-ticket-required"), "{reason}");
    assert!(reason.contains(why), "{reason}");
}

fn assert_notice(gate: &StartGate, words: &str) {
    let StartGate::Notice(line) = gate else {
        panic!("no notice: {gate:?}");
    };
    assert!(line.contains(words) && !line.contains('\n'), "{line}");
}

/// A repository whose registered orchestrator is `TEST_SESSION`, and one launching ticket.
fn commanded() -> (Repo, String) {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim(1, "t-1");
    let ticket = claimed["data"]["ticket"].as_str().unwrap().to_owned();
    (repo, ticket)
}

#[test]
fn st_1_and_2_the_orchestrator_needs_a_launching_ticket_in_the_brief() {
    let (repo, ticket) = commanded();
    let none = judged(&repo, &start(TEST_SESSION, &repo.main, "Write the parser"));
    assert_refused(&none, "the brief has no slot ticket");
    assert_refused(&none, "--generation 1");
    for brief in [
        format!("Slot ticket {ticket}."),
        format!("`{ticket}`\nWrite the parser"),
        format!("old hive-slot.v1.1.1.{} new {ticket}", "0".repeat(32)),
    ] {
        for (tool, input) in [
            (
                "mcp__ccd_session__start_session",
                json!({"initiation": "user_asked", "prompt": brief}),
            ),
            (
                "mcp__ccd_session__hand_off_to_session",
                json!({"title": "t", "remaining_plan": brief}),
            ),
            ("Agent", json!({"isolation": "worktree", "prompt": brief})),
            ("Task", json!({"isolation": "remote", "prompt": brief})),
        ] {
            let input = call(TEST_SESSION, &repo.main, tool, &input);
            assert_eq!(judged(&repo, &input), StartGate::Pass, "{input}");
        }
    }
    // A subfolder and a linked worktree find the same record.
    let inner = repo.main.join("src/deep");
    fs::create_dir_all(&inner).unwrap();
    for cwd in [&inner, &repo.worktree] {
        assert_refused(
            &judged(&repo, &start(TEST_SESSION, cwd, "Write")),
            "no slot ticket",
        );
    }
    // Refusals and passes count nothing.
    assert!(!repo.record().join(STARTS).exists());
}

#[test]
fn st_3_an_old_wrong_or_used_ticket_is_refused() {
    let (repo, ticket) = commanded();
    let brief = start(TEST_SESSION, &repo.main, &ticket);
    let wrong = format!("hive-slot.v1.1.1.{}", "0".repeat(32));
    assert_refused(
        &judged(&repo, &start(TEST_SESSION, &repo.main, &wrong)),
        "older generation or a released slot",
    );
    repo.with_ticket("confirm-launch", &json!(ticket), &["--worker", "w-1"]);
    assert_refused(&judged(&repo, &brief), "already has its worker");
    repo.takeover("next-orchestrator", 1, true);
    let next = start("next-orchestrator", &repo.main, &ticket);
    assert_refused(&judged(&repo, &next), "older generation or a released slot");
    // The replaced session commands no longer, so it is not refused.
    assert_eq!(judged(&repo, &brief), StartGate::Pass);
}

#[test]
fn st_4_the_read_only_line_needs_no_ticket() {
    let (repo, _) = commanded();
    let marked = "Read the docs.\n  hive-slot: read-only\nReport.";
    assert_eq!(
        judged(&repo, &start(TEST_SESSION, &repo.main, marked)),
        StartGate::Pass
    );
    let inside = "Add hive-slot: read-only to the brief";
    assert_refused(
        &judged(&repo, &start(TEST_SESSION, &repo.main, inside)),
        "no slot ticket",
    );
    for _ in 0..5 {
        assert_eq!(
            judged(&repo, &start("other", &repo.main, marked)),
            StartGate::Pass
        );
    }
}

#[test]
fn st_5_an_unregistered_session_is_told_from_its_fourth_start() {
    let repo = repo();
    let input = start("free", &repo.main, "Write the parser");
    for _ in 0..3 {
        assert_eq!(judged(&repo, &input), StartGate::Pass);
    }
    assert_notice(&judged(&repo, &input), "number 4");
    assert_notice(&judged(&repo, &input), "number 5");
    // Each session has its own count, and a file unused for seven days goes.
    let other = start("other", &repo.main, "Write the parser");
    assert_eq!(judged(&repo, &other), StartGate::Pass);
    let starts = repo.record().join(STARTS);
    assert_eq!(fs::read_dir(&starts).unwrap().count(), 2);
    let later = *START + KEEP_SECONDS + 3600;
    let gate = judge_start("claude", &input, &repo.home, false, later);
    assert_eq!(gate, StartGate::Pass);
    assert_eq!(fs::read_dir(&starts).unwrap().count(), 1);
}

#[test]
fn starts_at_the_same_moment_are_all_counted() {
    let repo = repo();
    let input = start("free", &repo.main, "Write the parser");
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| judged(&repo, &input));
        }
    });
    assert_notice(&judged(&repo, &input), "number 5");
}

#[test]
fn st_6_cloud_proposals_and_plain_helpers_are_no_worker_starts() {
    let (repo, _) = commanded();
    let session = "mcp__ccd_session__start_session";
    for (tool, input) in [
        (session, json!({"target": "cloud", "prompt": "Write"})),
        (
            session,
            json!({"initiation": "own_initiative", "prompt": "Write"}),
        ),
        (session, json!({"initiation": "offer", "title": "Write"})),
        ("Agent", json!({"prompt": "Look"})),
        ("Task", json!({"prompt": "Look"})),
        ("Workflow", json!({"script": "x"})),
        ("Bash", json!({"command": "ls"})),
    ] {
        for who in [TEST_SESSION, "free"] {
            let input = call(who, &repo.main, tool, &input);
            assert_eq!(judged(&repo, &input), StartGate::Pass, "{input}");
        }
    }
    assert!(!repo.record().join(STARTS).exists());
    // An accepted offer that carries the brief starts a worker.
    let offer = json!({"initiation": "offer", "prompt": "Write"});
    let offer = call(TEST_SESSION, &repo.main, session, &offer);
    assert_refused(&judged(&repo, &offer), "no slot ticket");
}

#[test]
fn a_picked_proposal_passes_and_shows_in_the_status() {
    let (repo, _) = commanded();
    let status = || run_at("status", &repo.main, &[], *START)["data"]["unticketed_starts"].clone();
    assert_eq!(status(), 0);
    let picked = json!({"proposal_id": "p-1"});
    let input = call(
        TEST_SESSION,
        &repo.main,
        "mcp__ccd_session__start_session",
        &picked,
    );
    assert_notice(&judged(&repo, &input), "number 1");
    assert_notice(&judged(&repo, &input), "number 2");
    assert_eq!(status(), 2);
    let input = start("free", &repo.main, "Write");
    assert_eq!(judged(&repo, &input), StartGate::Pass);
    assert_eq!(status(), 2);
}

#[test]
fn st_7_a_damaged_record_lets_the_start_go_on_with_a_notice() {
    let (repo, ticket) = commanded();
    let owner = repo.record().join("generations/gen-0001/owner.json");
    let saved = fs::read(&owner).unwrap();
    fs::write(&owner, "{").unwrap();
    let input = start(TEST_SESSION, &repo.main, "Write");
    assert_notice(&judged(&repo, &input), "could not be read");
    fs::write(&owner, saved).unwrap();
    fs::write(repo.record().join("slots/slot-1/task.json"), "{").unwrap();
    let input = start(TEST_SESSION, &repo.main, &ticket);
    assert_notice(&judged(&repo, &input), "could not be read");
    // The count cannot be written.
    fs::write(repo.record().join(STARTS), "a file").unwrap();
    let input = start("free", &repo.main, "Write");
    assert_notice(&judged(&repo, &input), "could not be read or written");
}

#[test]
fn st_8_a_folder_without_hive_gets_no_file_and_no_notice() {
    let repo = repo();
    let plain = repo.home.join("notes");
    fs::create_dir_all(plain.join(".git")).unwrap();
    // The user root's own `.hive` is no project either.
    for cwd in [&plain, &repo.home] {
        let before = fs::read_dir(cwd).unwrap().count();
        for _ in 0..5 {
            assert_eq!(judged(&repo, &start("free", cwd, "Write")), StartGate::Pass);
        }
        assert_eq!(fs::read_dir(cwd).unwrap().count(), before);
    }
    assert!(!repo.home.join(".hive/runtime/orchestrator").exists());
}

#[test]
fn st_10_a_linked_worktree_of_the_source_repository_uses_the_main_record() {
    let source = source_repo();
    let gate = |input: &Value| judge_start("claude", input, &source.home, true, *START);
    let free = start("free", &source.worktree, "Write");
    for _ in 0..3 {
        assert_eq!(gate(&free), StartGate::Pass);
    }
    assert_notice(&gate(&free), "4번째");
    assert!(source.record().join(STARTS).is_dir());
    source.takeover();
    let none = start(TEST_SESSION, &source.worktree, "Write");
    assert_refused(&gate(&none), "번호표가 없음");
    let claimed = source.claim(&source.worktree, "s-1");
    let ticket = claimed["data"]["ticket"].as_str().unwrap();
    let with = start(TEST_SESSION, &source.worktree, ticket);
    assert_eq!(gate(&with), StartGate::Pass);
    source.assert_no_consumer_folder();
}
