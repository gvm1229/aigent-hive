//! OV170-385: every answer of `hive session slot` speaks the saved language, and the language
//! changes nothing else.

use super::tests::{code, pid, repo, run_at, speak, Repo, START, WORKER_MODEL};
use super::*;
use crate::human_output::has_hangul;
use crate::usage_control::{from_shell, set_default_user_root, TEST_SESSION};
use std::fs;

/// Clears the signed-in user's root of this test thread, also after a failure.
struct SignedIn;
impl SignedIn {
    fn new(repo: &Repo) -> Self {
        set_default_user_root(Some(repo.home.clone()));
        Self
    }
}
impl Drop for SignedIn {
    fn drop(&mut self) {
        set_default_user_root(None);
    }
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|word| (*word).to_owned()).collect()
}

/// A command that names the orchestrator, as this process.
fn owned(repo: &Repo, action: &str, generation: &str, more: &[&str]) -> Value {
    let pid = pid();
    let mut all = vec![
        "--host",
        "claude",
        "--session-id",
        TEST_SESSION,
        "--generation",
        generation,
    ];
    if action != "watch" {
        all.extend(["--process-id", &pid]);
    }
    all.extend_from_slice(more);
    run_at(action, &repo.main, &all, *START)
}

/// Each answer of one orchestrator's day, in the order the commands ran.
#[allow(clippy::too_many_lines)]
fn answers(language: &str) -> Vec<Value> {
    let repo = repo();
    speak(&repo, language);
    let _signed_in = SignedIn::new(&repo);
    let mut all = Vec::new();
    let status = |more: &[&str]| run_at("status", &repo.main, more, *START);
    all.push(status(&[]));
    all.push(repo.claim(1, "t-1"));
    all.push(repo.takeover(TEST_SESSION, 4, false));
    all.push(repo.takeover(TEST_SESSION, 0, false));
    all.push(repo.takeover("other", 1, false));
    all.push(repo.claim(2, "t-1"));

    let first = repo.claim_from(&repo.main, 1, "t-1", &["--worktree", "../wt-1"]);
    let ticket = first["data"]["ticket"].clone();
    all.push(first);
    all.push(repo.claim(1, "t-1"));
    all.push(repo.claim_from(&repo.main, 1, "t-9", &["--retry"]));
    let (_, top) = crate::roster_models::built_in_names(1).remove(0);
    all.push(repo.claim_from(&repo.main, 1, "t-9", &["--model", &top]));
    let second = repo.claim(1, "t-2")["data"]["ticket"].clone();
    let third = repo.claim(1, "t-3")["data"]["ticket"].clone();
    all.push(repo.claim(1, "t-4"));
    all.push(repo.with_ticket("verify", &ticket, &[]));
    all.push(repo.with_ticket("verify", &json!("no-ticket"), &[]));
    let never = ["--outcome", "never-started"];
    all.push(repo.with_ticket("release", &ticket, &never));
    all.push(repo.with_ticket("confirm-launch", &ticket, &["--worker", "w-1"]));
    all.push(repo.with_ticket("confirm-launch", &ticket, &["--worker", "w-1"]));
    all.push(repo.with_ticket("release", &ticket, &never));
    all.push(repo.with_ticket("update", &ticket, &["--state", "merging"]));
    all.push(repo.with_ticket("update", &ticket, &["--state", "running"]));
    all.push(repo.with_ticket("release", &ticket, &["--outcome", "done"]));
    all.push(status(&[]));

    // The owner's release without a ticket.
    let named = |task, worker| {
        let more = [
            "--slot",
            "1",
            "--task",
            task,
            "--worker",
            worker,
            "--outcome",
            "failed",
            "--worker-ended",
        ];
        owned(&repo, "release", "1", &more)
    };
    all.push(named("t-7", "w-1"));
    all.push(named("t-1", "w-7"));
    all.push(owned(&repo, "release", "1", &["--slot", "1"]));
    all.push(owned(&repo, "release", "1", &["--slot", "8"]));

    all.push(repo.with_ticket("release", &second, &never));
    all.push(status(&["--task", "t-2"]));
    all.push(repo.with_ticket("release", &third, &["--outcome", "done"]));
    all.push(status(&["--task", "t-3"]));
    all.push(repo.claim(1, "t-3"));
    all.push(repo.with_ticket("verify", &third, &[]));
    for retry in [&[][..], &["--retry"], &["--retry"]] {
        let ticket = repo.claim_from(&repo.main, 1, "t-5", retry)["data"]["ticket"].clone();
        repo.with_ticket("release", &ticket, &["--outcome", "failed"]);
    }
    all.push(repo.claim_from(&repo.main, 1, "t-5", &["--retry"]));

    // The watch.
    all.push(owned(&repo, "watch", "1", &["--once"]));
    let sessions = repo.home.join(".claude/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let running = |session: &str| {
        let value = json!({"sessionId": session, "pid": std::process::id(), "cwd": repo.main});
        fs::write(sessions.join(format!("{session}.json")), value.to_string()).unwrap();
    };
    running(TEST_SESSION);
    all.push(owned(&repo, "watch", "1", &["--once"]));
    running("new-session");
    all.push(owned(&repo, "watch", "1", &["--once"]));

    // A review's approval.
    let approve = |purpose| {
        let more = [
            "--purpose",
            purpose,
            "--product-version",
            "0.17.0",
            "--approval",
            "yes",
        ];
        from_shell(None, || owned(&repo, "permit", "1", &more))
    };
    all.push(approve("other"));
    all.push(approve("pre-stable-review"));
    all.push(approve("pre-stable-review"));
    all.push(status(&[]));

    // The next generation carries the first slot over.
    all.push(repo.takeover(TEST_SESSION, 1, false));
    all.push(repo.with_ticket("verify", &ticket, &[]));

    // Commands that end before or inside the record.
    let target = repo.main.to_str().unwrap();
    let run = |all: &[&str]| serde_json::to_value(answer(&words(all), *START)).unwrap();
    all.push(run(&["reserve"]));
    all.push(run(&["verify", "--target", target]));
    let plain = tempfile::tempdir().unwrap();
    all.push(run(&["status", "--target", plain.path().to_str().unwrap()]));
    let owner = repo.record().join("generations").join(generation_folder(2));
    fs::write(owner.join(OWNER_FILE), "{").unwrap();
    all.push(run(&["status", "--target", target]));
    all
}

#[test]
fn every_slot_answer_speaks_the_saved_language() {
    let (english, korean) = (answers("en"), answers("ko"));
    let codes: Vec<&str> = english.iter().map(code).collect();
    assert_eq!(codes, korean.iter().map(code).collect::<Vec<_>>());
    for expected in [
        "hive.slot-status",
        "hive.slot-generation-missing",
        "hive.slot-generation-changed",
        "hive.slot-generation-taken",
        "hive.slot-generation-owned",
        "hive.slot-generation-stale",
        "hive.slot-claimed",
        "hive.slot-task-reserved",
        "hive.slot-retry-without-failure",
        "hive.slot-model-top-tier",
        "hive.slot-full",
        "hive.slot-ticket-current",
        "hive.slot-ticket-invalid",
        "hive.slot-ticket-stale",
        "hive.slot-traces-found",
        "hive.slot-launch-confirmed",
        "hive.slot-state-refused",
        "hive.slot-updated",
        "hive.slot-cleanup-incomplete",
        "hive.slot-task-mismatch",
        "hive.slot-worker-mismatch",
        "hive.slot-not-orphan",
        "hive.slot-released",
        "hive.slot-task-done",
        "hive.slot-retry-exhausted",
        "hive.session-watch-unavailable",
        "hive.session-watch-clear",
        "hive.session-watch-found",
        "hive.review-permit-purpose",
        "hive.review-permit-recorded",
        "hive.review-permit-open",
        "hive.invalid-input",
        "hive.slot-record-unavailable",
        "hive.slot-record-blocked",
    ] {
        assert!(codes.contains(&expected), "{expected} is not covered");
    }
    for (english, korean) in english.iter().zip(&korean) {
        assert_eq!(english["exit_code"], korean["exit_code"], "{korean}");
        assert_eq!(english["status"], korean["status"], "{korean}");
        for key in ["message", "next_action"] {
            let (en, ko) = (english[key].as_str(), korean[key].as_str());
            assert_eq!(en.is_some(), ko.is_some(), "{key}: {korean}");
            assert!(!en.is_some_and(has_hangul), "{key}: {english}");
            assert!(ko.is_none_or(has_hangul), "{key}: {korean}");
        }
        let keys = |value: &Value| {
            value["data"]
                .as_object()
                .map(|data| data.keys().cloned().collect::<Vec<_>>())
        };
        assert_eq!(keys(english), keys(korean), "{korean}");
    }
}

#[test]
fn the_common_slot_words_are_exact_in_both_languages() {
    let (english, korean) = (answers("en"), answers("ko"));
    for (wanted, en, ko) in [
        (
            "hive.slot-full",
            "3 of 3 slots are held across every worktree of this repository",
            "이 저장소의 모든 작업 폴더를 합쳐 자리 3개 중 3개를 사용 중",
        ),
        (
            "hive.slot-claimed",
            "slot 1 is reserved for task t-1 in generation 1; give the worker its ticket",
            "지휘 1세대에서 t-1 작업에 1번 자리를 예약함. 작업자에게 예약표를 전달하기",
        ),
        (
            "hive.slot-ticket-current",
            "the reservation for task t-1 is current; the worker may go on",
            "t-1 작업의 예약이 유효함. 작업자가 계속해도 됨",
        ),
        (
            "hive.slot-generation-taken",
            "this session owns generation 1 (first-start)",
            "이 세션이 지휘 1세대를 맡음(첫 시작)",
        ),
        (
            "hive.slot-released",
            "slot 2 is free; task t-2 is recorded as never-started",
            "2번 자리를 비우고 t-2 작업의 결과를 never-started(으)로 기록함",
        ),
    ] {
        for (answers, message) in [(&english, en), (&korean, ko)] {
            let answer = answers.iter().find(|answer| code(answer) == wanted);
            assert_eq!(answer.unwrap()["message"], message);
        }
    }
}

/// Each option error of the parser has Korean words of its own, never the quoted English one.
#[test]
fn every_option_error_has_korean_words() {
    let long = "x".repeat(5_000);
    let id = ["--host", "claude", "--session-id", "s", "--process-id", "1"];
    let slot = ["--generation", "1", "--slot", "1"];
    let owner: Vec<&str> = id.iter().chain(&slot).copied().collect();
    let with = |more: &[&'static str]| owner.iter().chain(more).copied().collect::<Vec<_>>();
    let cases: Vec<(&str, Vec<&str>)> = vec![
        ("status", vec!["--output", "text"]),
        ("status", vec!["--task"]),
        ("status", vec!["--task", "a", "--task", "b"]),
        ("status", vec!["--slot", "1"]),
        ("status", vec!["--task", &long]),
        ("takeover", vec![]),
        ("takeover", vec!["--host", "x"]),
        ("takeover", vec!["--session-id", "a b"]),
        ("takeover", vec!["--process-id", "0"]),
        ("claim", vec!["--size", "x"]),
        ("claim", vec!["--difficulty", "x"]),
        ("claim", vec!["--branch", "../x"]),
        ("claim", vec!["--product-version", "x"]),
        ("claim", vec!["--retry", "--retry"]),
        ("update", vec!["--ticket", "x"]),
        ("update", vec!["--state", "x"]),
        ("release", vec![]),
        ("release", vec!["--outcome", "x"]),
        (
            "release",
            vec!["--ticket", "x", "--outcome", "done", "--task", "a"],
        ),
        ("release", with(&["--worker", "w"])),
        ("release", with(&["--task", "a", "--outcome", "done"])),
    ];
    for (action, more) in cases {
        let mut all = vec!["--target", "."];
        all.extend(more);
        let action = parse_action(Some(action)).unwrap();
        let english = parse(action, &words(&all)).unwrap_err();
        let korean = bilingual::error(english.clone(), true);
        assert!(
            has_hangul(&korean) && !korean.contains("영문 원문"),
            "{english}"
        );
    }
    let claim = [
        &["--target", ".", "--generation", "1", "--task", "a"][..],
        &["--model", WORKER_MODEL, "--product-version", "0.17.0"],
        &id,
    ]
    .concat();
    let english = parse(Action::Claim, &words(&claim)).unwrap_err();
    assert!(!bilingual::error(english, true).contains("영문 원문"));
}

/// The human output keeps the detail beside the code's own sentence, and reads a missing option
/// back from the Korean words.
#[test]
fn the_human_output_keeps_the_korean_detail() {
    use crate::human_output::render;
    use crate::user_setup::InterfaceLanguage;
    let korean = answers("ko");
    let shown = |wanted: &str| {
        let answer = korean.iter().find(|answer| code(answer) == wanted).unwrap();
        render(answer, InterfaceLanguage::Ko, "session")
    };
    let full = shown("hive.slot-full");
    assert!(full.contains("세부 내용: 이 저장소의"), "{full}");
    let missing = korean
        .iter()
        .find(|answer| answer["message"] == "필수 옵션 누락: --ticket")
        .unwrap();
    let missing = render(missing, InterfaceLanguage::Ko, "session");
    assert!(missing.contains("필요한 옵션 --ticket"), "{missing}");
}

/// The session number check answers before every command that names a session.
#[test]
fn a_malformed_session_number_is_refused_in_the_saved_language() {
    for (language, message) in [
        ("en", "--session-id must be the host's session id: 36 characters, 8-4-4-4-12 hexadecimal digits"),
        ("ko", "--session-id 값은 AI 도구의 세션 번호여야 함: 8-4-4-4-12자리의 16진수 36글자"),
    ] {
        let repo = repo();
        speak(&repo, language);
        let home = repo.home.to_str().unwrap();
        for command in [["session", "slot"], ["usage", "authorize"]] {
            let named = ["--session-id", "s", "--user-root", home];
            let refused = crate::session::identity::malformed(&words(&[&command[..], &named].concat()));
            let refused = refused.unwrap();
            assert_eq!(refused.message, message);
            assert_eq!(refused.code, "hive.session-id-malformed");
            let next = refused.next_action.unwrap();
            assert_eq!(has_hangul(&next), language == "ko", "{next}");
        }
    }
}
