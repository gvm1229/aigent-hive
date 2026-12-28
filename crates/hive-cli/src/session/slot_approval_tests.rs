//! OV170-461: the user's approval of one task and what it does not reach.

use super::tests::{
    code, repo, repo_with_sonnet_limit, run_at, small, speak, store_user_reading, Repo, OTHER,
    SMALL_ONLY_TWO, START, WEEKLY_TIGHT, WORKER_MODEL,
};
use super::*;
use crate::usage_control::{write_test_capture, TEST_SESSION};
use std::fs;

const LARGE: [&str; 4] = ["--size", "large", "--difficulty", "standard"];
const HARD: [&str; 5] = ["--size", "small", "--difficulty", "standard", "--hard"];
const EASY: [&str; 4] = ["--size", "small", "--difficulty", "standard"];

fn monitor(repo: &Repo, target: &Path, name: &str, more: &[&str]) -> Value {
    let words = [
        &["--target", target.to_str().unwrap()][..],
        &["--user-root", repo.home.to_str().unwrap()][..],
        more,
    ]
    .concat()
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let answer = crate::usage_monitor::approval::answer(name, &words, *START).unwrap();
    serde_json::to_value(answer).unwrap()
}

fn approve(repo: &Repo, task: &str, more: &[&str]) {
    let words = [&["--task", task, "--approval", "0.17.0 진행해"][..], more].concat();
    let answer = monitor(repo, &repo.main, "approve", &words);
    assert_eq!(code(&answer), "hive.usage-task-approved", "{answer}");
}

fn ready(windows: &[(&str, u32, f64, u64)]) -> Repo {
    let repo = repo();
    write_test_capture(&repo.main, windows);
    write_test_capture(&repo.worktree, windows);
    repo.takeover(TEST_SESSION, 0, false);
    repo
}

fn file(repo: &Repo, task: &str) -> PathBuf {
    repo.record().join("approvals").join(done_file_name(task))
}

#[test]
fn an_approved_task_passes_every_pacing_refusal_and_another_task_does_not() {
    for (refusal, held, more) in [
        ("hive.slot-task-too-large", 0, &LARGE[..]),
        ("hive.slot-task-deferred", 0, &HARD[..]),
        ("hive.slot-usage-limit", 2, &EASY[..]),
    ] {
        let repo = ready(SMALL_ONLY_TWO);
        for index in 0..held {
            assert_eq!(
                code(&small(&repo, &format!("s-{index}"), &[])),
                "hive.slot-claimed"
            );
        }
        let claim = |task: &str| repo.claim_from(&repo.main, 1, task, more);
        let refused = claim("task");
        assert_eq!(code(&refused), refusal, "{refused}");
        let next = refused["next_action"].as_str().unwrap();
        let command = refused["data"]["approve_command"].as_str().unwrap();
        assert!(command.contains("--task task "), "{command}");
        assert!(
            next.contains(command) && next.contains("do not ask"),
            "{next}"
        );
        approve(&repo, "task", &[]);
        assert_eq!(code(&claim("other")), refusal);
        let claimed = claim("task");
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        assert_eq!(claimed["data"]["difficulty"], "standard");
        assert_eq!(claimed["data"]["user_go_ahead"], true);
        assert_eq!(claimed["data"]["task_approval"]["used"], true);
        assert_eq!(
            claimed["data"]["task_approval"]["approval"],
            "0.17.0 진행해"
        );
        assert!(claimed["message"]
            .as_str()
            .unwrap()
            .contains("The user approved this task"));
    }
}

#[test]
fn an_approved_task_is_never_lowered_a_tier() {
    let repo = ready(SMALL_ONLY_TWO);
    let lowered = repo.claim_from(&repo.main, 1, "other", &EASY);
    assert_eq!(lowered["data"]["difficulty_lowered"], true, "{lowered}");
    approve(&repo, "task", &[]);
    let claimed = repo.claim_from(&repo.main, 1, "task", &EASY);
    assert_eq!(claimed["data"]["difficulty"], "standard", "{claimed}");
    assert_eq!(claimed["data"]["difficulty_lowered"], false);
    assert_eq!(claimed["data"]["task_approval"]["used"], true);
}

/// Waiting for a near reset is pacing. At or below the user's own floor (20%) the task still
/// stops, with every kind of refusal.
#[test]
fn an_approval_passes_the_wait_for_a_reset_but_not_the_users_floor() {
    let weekly = ("weekly", 10_080, 80.0, 120);
    for (left, minutes, refusal, passes) in [
        (25.0, 20, "hive.usage-auto-wait-reset", true),
        (20.0, 20, "hive.usage-auto-wait-reset", false),
        (15.0, 120, "hive.usage-auto-threshold", false),
        (0.0, 120, "hive.usage-auto-exhausted", false),
    ] {
        let repo = ready(&[("session", 300, left, minutes), weekly]);
        let refused = repo.claim(1, "task");
        assert_eq!(code(&refused), refusal, "{refused}");
        assert_eq!(
            refused.to_string().contains("monitor approve"),
            passes,
            "{refused}"
        );
        approve(&repo, "task", &[]);
        let answer = repo.claim(1, "task");
        if passes {
            assert_eq!(code(&answer), "hive.slot-claimed", "{answer}");
            assert_eq!(answer["data"]["usage_code"], "hive.usage-task-approved");
            assert_eq!(answer["data"]["task_approval"]["used"], true);
            assert_eq!(code(&repo.claim(1, "other")), refusal);
        } else {
            assert_eq!(code(&answer), refusal, "{answer}");
        }
    }
    let repo = ready(&[("session", 300, 80.0, 60), ("weekly", 10_080, 4.0, 120)]);
    approve(&repo, "task", &[]);
    assert_eq!(code(&repo.claim(1, "task")), "hive.usage-auto-weekly-floor");
}

#[test]
fn a_models_own_limit_follows_the_approval_and_paid_use_still_asks() {
    let sonnet = ["--size", "large", "--model", "claude-sonnet-5-6"];
    let repo = repo_with_sonnet_limit(97);
    let home = repo.home.to_str().unwrap().to_owned();
    approve(&repo, "task", &[]);
    let claim = |task: &str| repo.claim_from(&repo.main, 1, task, &sonnet);
    assert_eq!(code(&claim("other")), "hive.slot-model-limit");
    let claimed = repo.claim_from(&repo.main, 1, "task", &["--model", "claude-opus-5-5"]);
    assert_eq!(claimed["data"]["task_approval"]["used"], false, "{claimed}");
    let change = ["--model", "claude-sonnet-5-6", "--user-root", &home];
    let updated = repo.with_ticket("update", &claimed["data"]["ticket"], &change);
    assert_eq!(code(&updated), "hive.slot-updated", "{updated}");
    approve(&repo, "second", &[]);
    let claimed = claim("second");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["task_approval"]["used"], true);

    let repo = repo_with_sonnet_limit(100);
    approve(&repo, "task", &[]);
    let refused = repo.claim_from(&repo.main, 1, "task", &sonnet);
    assert_eq!(code(&refused), "hive.slot-model-limit", "{refused}");
    let next = refused["next_action"].as_str().unwrap();
    assert!(
        next.contains("paid-ok") && !next.contains("monitor approve"),
        "{next}"
    );
}

/// The paid answer is separate for pacing too, when a limit of the account is used up.
#[test]
fn a_used_up_account_limit_is_no_part_of_the_approval() {
    let repo = repo();
    let approval = TaskApproval {
        schema_version: 1,
        task_id: "task".to_owned(),
        approval: "go".to_owned(),
        approved_at_unix_seconds: *START,
        stop_at_remaining_percent: None,
    };
    let choice = ModelChoice {
        action: Action::Claim,
        task_id: "task",
        approval: Some(&approval),
        target: &repo.main,
        user_root: Some(&repo.home),
        host: "claude",
        session_id: TEST_SESSION,
        model: WORKER_MODEL,
        difficulty: None,
        now: *START,
        korean: false,
    };
    for (left, passes) in [(0.0, false), (0.3, true)] {
        let bundle = json!({"effective": {"large_task_floor": 0.5}, "windows": [{
            "name": "session", "cadence": "short", "left": left,
            "resets_at_unix_seconds": *START + 3_600}]});
        let mut pacing = Pacing::new(&choice, Some(&bundle), false);
        assert_eq!(pacing.may_go_on(), passes, "{left}");
    }
}

/// Another session takes command long after every reset and claims from another worktree.
#[test]
fn an_approval_survives_a_reset_a_new_session_and_a_takeover() {
    let repo = ready(SMALL_ONLY_TWO);
    approve(&repo, "task", &[]);
    let taken = repo.takeover(OTHER, 1, true);
    assert_eq!(taken["data"]["generation"], 2, "{taken}");
    store_user_reading(&repo, 0, 35.0, 80.0);
    let home = repo.home.to_str().unwrap();
    let pid = super::tests::pid();
    let claim = |task: &str| {
        let words = [
            &["--host", "claude", "--session-id", OTHER][..],
            &["--process-id", &pid, "--user-root", home][..],
            &["--generation", "2", "--task", task][..],
            &["--model", WORKER_MODEL][..],
            &LARGE[..],
        ]
        .concat();
        run_at("claim", &repo.worktree, &words, *START + 30 * 86_400)
    };
    assert_eq!(code(&claim("other")), "hive.slot-task-too-large");
    let claimed = claim("task");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["task_approval"]["used"], true);
}

#[test]
fn an_approval_ends_with_done_or_when_the_user_takes_it_back() {
    let repo = ready(SMALL_ONLY_TWO);
    approve(&repo, "task", &[]);
    let claimed = repo.claim_from(&repo.main, 1, "task", &LARGE);
    let release = |claimed: &Value, outcome: &str| {
        repo.with_ticket(
            "release",
            &claimed["data"]["ticket"],
            &["--outcome", outcome],
        )
    };
    // A failed run is the same task: its retry needs no new question.
    release(&claimed, "failed");
    assert!(file(&repo, "task").exists());
    let retry = [&LARGE[..], &["--retry"]].concat();
    let claimed = repo.claim_from(&repo.main, 1, "task", &retry);
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    let released = release(&claimed, "done");
    assert_eq!(released["data"]["approval_ended"], true, "{released}");
    assert!(!file(&repo, "task").exists());
    let words = ["--task", "task", "--approval", "go"];
    let late = monitor(&repo, &repo.main, "approve", &words);
    assert_eq!(code(&late), "hive.usage-approval-task-finished", "{late}");

    approve(&repo, "second", &[]);
    let listed = monitor(&repo, &repo.worktree, "approvals", &[]);
    assert_eq!(
        listed["data"]["approvals"][0]["task_id"], "second",
        "{listed}"
    );
    let ended = monitor(&repo, &repo.main, "revoke", &["--task", "second"]);
    assert_eq!(ended["data"]["changed"], true, "{ended}");
    let refused = repo.claim_from(&repo.main, 1, "second", &LARGE);
    assert_eq!(code(&refused), "hive.slot-task-too-large", "{refused}");
    let again = monitor(&repo, &repo.main, "revoke", &["--task", "second"]);
    assert_eq!(again["data"]["changed"], false, "{again}");
}

/// "Go on, but stop at 35% left": at the value the claim is refused, above it nothing is.
#[test]
fn a_stop_value_refuses_the_claim_and_asks_once() {
    for (language, ask) in [("en", "Ask the user once"), ("ko", "한 번만 묻기")] {
        let repo = ready(SMALL_ONLY_TWO);
        speak(&repo, language);
        approve(&repo, "task", &["--stop-at", "35"]);
        let refused = repo.claim_from(&repo.main, 1, "task", &LARGE);
        assert_eq!(code(&refused), "hive.usage-approval-stop", "{refused}");
        let message = refused["message"].as_str().unwrap();
        assert!(
            message.contains(ask) && message.contains("35%"),
            "{message}"
        );
        assert_eq!(repo.slot_count(), 0);
        // The user's new words replace the stop.
        approve(&repo, "task", &["--stop-at", "34"]);
        let claimed = repo.claim_from(&repo.main, 1, "task", &LARGE);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
}

#[test]
fn a_damaged_or_foreign_record_is_no_approval() {
    let repo = ready(SMALL_ONLY_TWO);
    let claim = || repo.claim_from(&repo.main, 1, "task", &LARGE);
    approve(&repo, "task", &[]);
    approve(&repo, "other", &[]);
    let path = file(&repo, "task");
    let good = fs::read_to_string(&path).unwrap();
    for bad in [
        "{".to_owned(),
        String::new(),
        fs::read_to_string(file(&repo, "other")).unwrap(),
        good.replace("0.17.0 진행해", " "),
        good.replace("\"schema_version\": 1", "\"schema_version\": 2"),
    ] {
        fs::write(&path, &bad).unwrap();
        let refused = claim();
        assert_eq!(
            code(&refused),
            "hive.slot-task-too-large",
            "{bad}: {refused}"
        );
        let listed = monitor(&repo, &repo.main, "approvals", &[]);
        assert_eq!(listed["data"]["unreadable"], 1, "{bad}: {listed}");
    }
    fs::write(&path, &good).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(code(&claim()), "hive.slot-task-too-large");
    fs::write(&path, good).unwrap();
    assert_eq!(code(&claim()), "hive.slot-claimed");
}

/// The user's cap and the tier 1 rule are no usage questions.
#[test]
fn an_approval_leaves_the_cap_and_the_tier_rule_alone() {
    let repo = ready(WEEKLY_TIGHT);
    for task in ["a", "b", "c", "d"] {
        approve(&repo, task, &[]);
    }
    let top = crate::roster_models::built_in_names(1).remove(0).1;
    let refused = repo.claim_from(&repo.main, 1, "a", &["--model", &top]);
    assert_eq!(code(&refused), "hive.slot-model-top-tier", "{refused}");
    for task in ["a", "b", "c"] {
        let claimed = repo.claim_from(&repo.main, 1, task, &LARGE);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
    assert_eq!(code(&repo.claim(1, "d")), "hive.slot-full");
}

#[test]
fn the_approval_commands_speak_the_saved_language() {
    for (language, approved, listed, ended, claimed) in [
        (
            "en",
            "is recorded",
            "Tasks the user approved: 1",
            "has ended",
            "The user approved",
        ),
        (
            "ko",
            "승인을 기록함",
            "사용자가 승인한 작업: 1개",
            "승인을 끝냄",
            "사용자가 이 작업을 승인해",
        ),
    ] {
        let repo = ready(SMALL_ONLY_TWO);
        speak(&repo, language);
        let message = |name: &str, more: &[&str]| {
            let answer = monitor(&repo, &repo.main, name, more);
            answer["message"].as_str().unwrap().to_owned()
        };
        let words = ["--task", "task", "--approval", "go\nahead"];
        let text = message("approve", &words);
        assert!(text.contains(approved), "{text}");
        let text = message("approvals", &[]);
        assert!(
            text.contains(listed) && text.contains("): go ahead"),
            "{text}"
        );
        let claim = repo.claim_from(&repo.main, 1, "task", &LARGE);
        assert!(claim.to_string().contains(claimed), "{claim}");
        let text = message("revoke", &["--task", "task"]);
        assert!(text.contains(ended), "{text}");
    }
}

#[test]
fn a_wrong_approval_command_records_nothing() {
    let repo = ready(SMALL_ONLY_TWO);
    let target = repo.main.to_str().unwrap();
    let home = repo.home.to_str().unwrap();
    for more in [
        &["--task", "task"][..],
        &["--approval", "go"],
        &["--task", "task", "--approval", " "],
        &["--task", "task", "--approval", "go", "--stop-at", "100"],
    ] {
        let words = [&["--target", target, "--user-root", home][..], more]
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert!(
            crate::usage_monitor::approval::answer("approve", &words, *START).is_err(),
            "{more:?}"
        );
    }
    assert!(!repo.record().join("approvals").exists());
}
