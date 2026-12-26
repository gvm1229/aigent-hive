//! OV170-247, ST-1 to ST-8 and ST-10; ST-9 is in `usage_tools/tests.rs`.

use super::super::source_tests::source_repo;
use super::super::tests::{repo, run_at, Repo, START, WORKER_MODEL};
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
        &json!({"initiation": "user_asked", "title": "Task", "prompt": brief, "model": WORKER_MODEL}),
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
                json!({"initiation": "user_asked", "prompt": brief, "model": WORKER_MODEL}),
            ),
            (
                "Agent",
                json!({"isolation": "worktree", "prompt": brief, "model": WORKER_MODEL}),
            ),
            (
                "Task",
                json!({"isolation": "remote", "prompt": brief, "model": WORKER_MODEL}),
            ),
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
            json!({"initiation": "own_initiative", "prompt": "Write", "model": WORKER_MODEL}),
        ),
        (session, json!({"initiation": "offer", "title": "Write"})),
        ("Agent", json!({"prompt": "Look", "model": WORKER_MODEL})),
        ("Task", json!({"prompt": "Look", "model": WORKER_MODEL})),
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

const SESSION: &str = "mcp__ccd_session__start_session";

fn assert_code(gate: &StartGate, code: &str) {
    let StartGate::Refuse(reason) = gate else {
        panic!("not refused: {gate:?}");
    };
    assert!(reason.contains(code), "{code}: {reason}");
}

/// OV170-335: no agent of the orchestrator starts on a tier 1 model, whatever starts it. The
/// names come from the model table source.
#[test]
fn the_orchestrator_starts_nothing_on_a_tier_1_model() {
    let (repo, ticket) = commanded();
    let read_only = "Look.\nhive-slot: read-only";
    for (_, top) in crate::roster_models::built_in_names(1) {
        for (tool, input) in [
            (
                SESSION,
                json!({"initiation": "user_asked", "prompt": ticket, "model": top}),
            ),
            (
                SESSION,
                json!({"initiation": "user_asked", "prompt": read_only, "model": top}),
            ),
            (
                SESSION,
                json!({"initiation": "own_initiative", "prompt": "Write", "model": top}),
            ),
            (
                SESSION,
                json!({"target": "cloud", "prompt": "Write", "model": top}),
            ),
            ("Agent", json!({"prompt": "Look", "model": top})),
            (
                "Agent",
                json!({"isolation": "worktree", "prompt": ticket, "model": top}),
            ),
            (
                "Workflow",
                json!({"script": format!("agent('x', {{model: '{top}'}})")}),
            ),
            (
                SET_MODEL_TOOL,
                json!({"session_id": "local_1", "model": top}),
            ),
        ] {
            let input = call(TEST_SESSION, &repo.main, tool, &input);
            assert_code(&judged(&repo, &input), "hive.slot-model-top-tier");
            // A session that took no command is never refused.
            let mut free = input.clone();
            free["session_id"] = json!("free");
            assert!(
                !matches!(judged(&repo, &free), StartGate::Refuse(_)),
                "{free}"
            );
        }
        let own = json!({"session_id": "self", "model": top});
        let own = call(TEST_SESSION, &repo.main, SET_MODEL_TOOL, &own);
        assert_eq!(judged(&repo, &own), StartGate::Pass);
    }
}

/// OV170-335: without a model the agent inherits the orchestrator's, so the start names one.
#[test]
fn a_start_that_would_inherit_the_orchestrators_model_is_refused() {
    let (repo, ticket) = commanded();
    let read_only = "Look.\nhive-slot: read-only";
    for (tool, input) in [
        (
            SESSION,
            json!({"initiation": "user_asked", "prompt": ticket}),
        ),
        (
            SESSION,
            json!({"initiation": "user_asked", "prompt": read_only}),
        ),
        (
            SESSION,
            json!({"initiation": "own_initiative", "prompt": "Write"}),
        ),
        // A fork ignores the model it is given.
        (
            SESSION,
            json!({"initiation": "user_asked", "context": "fork", "prompt": ticket, "model": WORKER_MODEL}),
        ),
        ("Agent", json!({"prompt": "Look"})),
        (
            "Agent",
            json!({"subagent_type": "fork", "prompt": "Look", "model": WORKER_MODEL}),
        ),
        ("Task", json!({"isolation": "worktree", "prompt": ticket})),
        (
            "mcp__ccd_session__hand_off_to_session",
            json!({"title": "t", "remaining_plan": ticket}),
        ),
        ("Workflow", json!({"script": "await agent('Look')"})),
    ] {
        let input = call(TEST_SESSION, &repo.main, tool, &input);
        let gate = judged(&repo, &input);
        assert_code(&gate, "hive.slot-model-required");
        assert_code(&gate, "hive roster models");
    }
    // The hook cannot see the model of these, and an unknown model holds nothing back.
    for (tool, input) in [
        (SESSION, json!({"target": "cloud", "prompt": "Write"})),
        ("Workflow", json!({"name": "saved"})),
        (
            "Workflow",
            json!({"script": "agent('Look', {model: chosen})"}),
        ),
    ] {
        let input = call(TEST_SESSION, &repo.main, tool, &input);
        assert_eq!(judged(&repo, &input), StartGate::Pass, "{input}");
    }
}

/// OV170-335: a worker runs on the model its slot records, under any of that model's names.
#[test]
fn a_start_on_another_model_than_the_slots_is_refused() {
    let (repo, ticket) = commanded();
    let begin = |ticket: &str, model: &str| {
        let input = json!({"initiation": "user_asked", "prompt": ticket, "model": model});
        judged(&repo, &call(TEST_SESSION, &repo.main, SESSION, &input))
    };
    let gate = begin(&ticket, "another-model");
    assert_code(&gate, "hive.slot-model-mismatch");
    assert_code(&gate, WORKER_MODEL);
    let second = crate::roster_models::built_in_names(2);
    let (_, id) = second.iter().find(|(host, _)| host == "claude").unwrap();
    let alias = hive_core::usage_policy::auto::model_family("claude", id).unwrap();
    repo.with_ticket("update", &json!(ticket), &["--model", id]);
    for name in [id.clone(), alias, format!("{id}[1m]")] {
        assert_eq!(begin(&ticket, &name), StartGate::Pass, "{name}");
    }
    // A reservation of an older Hive has no model on record.
    let path = repo.record().join("slots/slot-1/task.json");
    let mut task: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    task.as_object_mut().unwrap().remove("model");
    fs::write(&path, task.to_string()).unwrap();
    let gate = begin(&ticket, WORKER_MODEL);
    assert_code(&gate, "hive.slot-model-required");
    assert_code(&gate, "update --ticket");
}

/// OV170-370: a ticket in the brief makes the start a worker's, whatever its isolation. The
/// reported case: a slot claimed with one model, started with another and without isolation.
#[test]
fn a_start_with_a_ticket_is_a_workers_whatever_its_isolation() {
    let (repo, ticket) = commanded();
    let line = format!("Write the parser.\nhive-slot: {ticket}\nReport.");
    let judge = |tool: &str, input: &Value| {
        let input = call(TEST_SESSION, &repo.main, tool, input);
        judged(&repo, &input)
    };
    let agent = |brief: &str, isolation: Option<&str>, model: Option<&str>| {
        let mut input = json!({"prompt": brief});
        if let Some(isolation) = isolation {
            input["isolation"] = json!(isolation);
        }
        if let Some(model) = model {
            input["model"] = json!(model);
        }
        input
    };
    let isolations = [None, Some("none"), Some("worktree"), Some("remote")];
    for tool in ["Agent", "Task"] {
        for isolation in isolations {
            let other = judge(tool, &agent(&line, isolation, Some("another-model")));
            assert_code(&other, "hive.slot-model-mismatch");
            let unnamed = judge(tool, &agent(&line, isolation, None));
            assert_code(&unnamed, "hive.slot-model-required");
            assert_code(&unnamed, WORKER_MODEL);
            let right = judge(tool, &agent(&line, isolation, Some(WORKER_MODEL)));
            assert_eq!(right, StartGate::Pass, "{tool} {isolation:?}");
        }
    }
    // A proposal keeps the model it is made with.
    let mut proposal = json!({
        "initiation": "own_initiative", "prompt": line, "model": "another-model",
    });
    assert_code(&judge(SESSION, &proposal), "hive.slot-model-mismatch");
    proposal["model"] = json!(WORKER_MODEL);
    assert_eq!(judge(SESSION, &proposal), StartGate::Pass);
    // An unknown, cut or used ticket is refused.
    let unknown = format!("hive-slot: hive-slot.v1.1.1.{}", "0".repeat(32));
    for brief in [unknown.as_str(), "hive-slot: hive-slot.v1.1.1.0a"] {
        let gate = judge("Agent", &agent(brief, None, Some(WORKER_MODEL)));
        assert_refused(&gate, "older generation or a released slot");
    }
    repo.with_ticket("confirm-launch", &json!(ticket), &["--worker", "w-1"]);
    let again = judge("Agent", &agent(&line, None, Some(WORKER_MODEL)));
    assert_refused(&again, "already has its worker");
}

/// OV170-370: a helper stays a helper without a ticket or with the read-only line.
#[test]
fn a_helper_without_a_ticket_needs_none() {
    let (repo, ticket) = commanded();
    let judge = |input: &Value| judged(&repo, &call(TEST_SESSION, &repo.main, "Agent", input));
    let read_only = format!("Look at {ticket}.\nhive-slot: read-only");
    for brief in [
        "Write the parser",
        "Explain the line `hive-slot: hive-slot.v1...`",
        &read_only,
    ] {
        let named = judge(&json!({"prompt": brief, "model": "another-model"}));
        assert_eq!(named, StartGate::Pass, "{brief}");
        let unnamed = judge(&json!({"prompt": brief}));
        assert_code(&unnamed, "hive.slot-model-required");
    }
}
