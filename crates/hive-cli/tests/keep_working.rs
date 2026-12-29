//! Process-level checks for the check at the end of a turn (OV170-468). Every test uses a
//! temporary home and folder; no host, provider or network is used.
mod support;

use serde_json::{json, Value};
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

const SESSION: &str = "11111111-2222-3333-4444-555555555555";
const OTHER: &str = "99999999-2222-3333-4444-555555555555";

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    work: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temporary = hive_core::normalize_platform_root(&std::env::temp_dir());
        let root = tempfile::tempdir_in(temporary).unwrap();
        let (home, work) = (root.path().join("home"), root.path().join("work"));
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::write(
            home.join(".hive/config/user-setup.yml"),
            "interface_language: en\n",
        )
        .unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("plan.md"), "- [ ] [A] a\n- [ ] [B] b\n").unwrap();
        Self {
            _root: root,
            home,
            work,
        }
    }

    fn hive(
        &self,
        arguments: &[&str],
        stdin: &str,
        extra: &[(&str, &str)],
    ) -> (Option<i32>, String) {
        let mut child = support::hive()
            .args(arguments)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env_remove("CODEX_THREAD_ID")
            .env_remove("HIVE_OPEN_WORK_HOOK")
            .env("CLAUDE_CODE_SESSION_ID", SESSION)
            .envs(extra.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        (output.status.code(), text)
    }

    fn check(&self) -> Value {
        let arguments = [
            "run",
            "open-work",
            "--plan",
            "plan.md",
            "--record",
            "record.md",
            "--output",
            "json",
        ];
        serde_json::from_str(&self.hive(&arguments, "", &[]).1).unwrap()
    }

    fn stop(&self, session: &str, again: bool, extra: &[(&str, &str)]) -> Value {
        let input = json!({
            "session_id": session, "cwd": self.work, "hook_event_name": "Stop",
            "stop_hook_active": again, "last_assistant_message": "private words",
        });
        let host = [
            "run",
            "open-work",
            "hook",
            "--host",
            "claude",
            "--stdin-json",
        ];
        let (exit, answer) = self.hive(&host, &input.to_string(), extra);
        assert_eq!(exit, Some(0), "a hook never fails a turn");
        if answer.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&answer).unwrap()
        }
    }
}

#[test]
fn work_that_is_left_keeps_the_turn_going_until_it_waits_for_something() {
    let fixture = Fixture::new();
    // Nothing is watched before the session itself named its plan.
    assert_eq!(fixture.stop(SESSION, false, &[]), Value::Null);
    let checked = fixture.check();
    assert_eq!(checked["data"]["checked_at_the_end_of_each_turn"], true);
    let answer = fixture.stop(SESSION, false, &[]);
    assert_eq!(answer["decision"], "block");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("Start now: A, B") && reason.contains("--off"),
        "{reason}"
    );
    // Another session, another plan; and the switch.
    assert_eq!(fixture.stop(OTHER, false, &[]), Value::Null);
    let off = [("HIVE_OPEN_WORK_HOOK", "off")];
    assert_eq!(fixture.stop(SESSION, false, &off), Value::Null);
    // The question is written down: the session may rest.
    let record = "- question q since 2026-01-01T00:00:00Z: which\n- A: waits question:q\n- B: waits question:q\n";
    fs::write(fixture.work.join("record.md"), record).unwrap();
    assert_eq!(fixture.stop(SESSION, true, &[]), Value::Null);
}

#[test]
fn the_same_list_lets_go_and_tells_the_user() {
    let fixture = Fixture::new();
    fixture.check();
    assert_eq!(fixture.stop(SESSION, false, &[])["decision"], "block");
    assert_eq!(fixture.stop(SESSION, true, &[])["decision"], "block");
    let last = fixture.stop(SESSION, true, &[]);
    assert_eq!(last["decision"], Value::Null);
    assert!(last["systemMessage"]
        .as_str()
        .unwrap()
        .contains("rests with work left"));
    // Running the command, as the hook asks, starts no new count, and a later turn stays quiet.
    fixture.check();
    for _ in 0..5 {
        assert_eq!(fixture.stop(SESSION, false, &[]), Value::Null);
    }
    fs::write(fixture.work.join("plan.md"), "- [ ] [NEW] n\n").unwrap();
    assert_eq!(fixture.stop(SESSION, false, &[])["decision"], "block");
}

#[test]
fn a_record_that_is_gone_starts_nothing() {
    let fixture = Fixture::new();
    let record = "- question q since 2026-01-01T00:00:00Z: which\n- A: waits question:q\n- B: waits question:q\n";
    fs::write(fixture.work.join("record.md"), record).unwrap();
    fixture.check();
    fs::remove_file(fixture.work.join("record.md")).unwrap();
    assert_eq!(fixture.stop(SESSION, false, &[]), Value::Null);
}

#[test]
fn a_session_that_moved_to_another_folder_is_left_alone() {
    let fixture = Fixture::new();
    fixture.check();
    let elsewhere = fixture.home.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let input = json!({"session_id": SESSION, "cwd": elsewhere, "stop_hook_active": false});
    let hook = [
        "run",
        "open-work",
        "hook",
        "--host",
        "claude",
        "--stdin-json",
    ];
    let answer = fixture.hive(&hook, &input.to_string(), &[]);
    assert_eq!(answer, (Some(0), String::new()));
}

#[test]
fn the_users_word_ends_the_check_until_the_next_one() {
    let fixture = Fixture::new();
    fixture.check();
    let (exit, _) = fixture.hive(
        &["run", "open-work", "--off", "--reason", "stop for today"],
        "",
        &[],
    );
    assert_eq!(exit, Some(0));
    assert_eq!(fixture.stop(SESSION, false, &[]), Value::Null);
    // Not for a day only: the stored time of the check never runs out.
    let folder = fixture.home.join(".hive/runtime/open-work");
    let stored = fs::read_dir(folder).unwrap().next().unwrap().unwrap();
    let stored: Value = serde_json::from_slice(&fs::read(stored.path()).unwrap()).unwrap();
    assert_eq!(stored["checked_at"], u64::MAX, "{stored}");
    assert_eq!(
        fixture.hive(&["run", "open-work", "--off"], "", &[]).0,
        Some(2)
    );
    fixture.check();
    assert_eq!(fixture.stop(SESSION, false, &[])["decision"], "block");
}

#[test]
fn a_commanding_session_that_never_checked_is_told_once() {
    let fixture = Fixture::new();
    let owner = fixture
        .work
        .join(".hive/runtime/orchestrator/generations/gen-0001");
    fs::create_dir_all(&owner).unwrap();
    let record = json!({
        "schema_version": 1, "generation": 1, "host": "claude", "session_id": SESSION,
        "process_id": 1, "started_at_unix_seconds": 1, "reason": "first-start",
    });
    fs::write(owner.join("owner.json"), record.to_string()).unwrap();
    let answer = fixture.stop(SESSION, false, &[]);
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("nobody checked"), "{reason}");
    for again in [true, false, false] {
        assert_eq!(fixture.stop(SESSION, again, &[]), Value::Null);
    }
    assert_eq!(fixture.stop(OTHER, false, &[]), Value::Null);
    // The user's word to stop holds for the commander too.
    fixture.check();
    assert_eq!(fixture.stop(SESSION, false, &[])["decision"], "block");
    let off = ["run", "open-work", "--off", "--reason", "stop for today"];
    assert_eq!(fixture.hive(&off, "", &[]).0, Some(0));
    for again in [true, false, false] {
        assert_eq!(fixture.stop(SESSION, again, &[]), Value::Null);
    }
}

#[test]
fn a_plan_that_is_gone_and_broken_input_let_the_turn_end() {
    let fixture = Fixture::new();
    fixture.check();
    let hook = [
        "run",
        "open-work",
        "hook",
        "--host",
        "claude",
        "--stdin-json",
    ];
    assert_eq!(fixture.hive(&hook, "{", &[]), (Some(0), String::new()));
    let antigravity = [
        "run",
        "open-work",
        "hook",
        "--host",
        "antigravity",
        "--stdin-json",
    ];
    assert_eq!(
        fixture.hive(&antigravity, "{}", &[]),
        (Some(0), String::new())
    );
    fs::remove_file(fixture.work.join("plan.md")).unwrap();
    assert_eq!(fixture.stop(SESSION, false, &[]), Value::Null);
}

/// The usage monitor asks the session to save its work and end the turn; this check must not pull
/// the other way.
#[test]
fn a_wrap_up_for_the_usage_limit_wins() {
    let fixture = Fixture::new();
    fixture.check();
    let reading = |remaining: f64| {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let tools = fixture.home.join(".hive/runtime/usage-readings/tools");
        fs::create_dir_all(&tools).unwrap();
        let limits = json!({"five-hour": {"remaining_percent": remaining,
            "resets_at_unix_seconds": now + 3600}});
        let reading = json!({"schema_version": 1, "tool": "claude", "source": "test",
            "observed_at_unix_seconds": now, "limits": limits});
        fs::write(tools.join("claude.json"), reading.to_string()).unwrap();
    };
    fs::write(
        fixture.home.join(".hive/config/user-setup.yml"),
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n",
    )
    .unwrap();
    reading(60.0);
    assert_eq!(fixture.stop(SESSION, false, &[])["decision"], "block");
    reading(1.0);
    assert_eq!(fixture.stop(SESSION, false, &[]), Value::Null);
    // The user said to go on, and that word wins again.
    let go_on = [
        "usage",
        "monitor",
        "continue",
        "--session",
        SESSION,
        "--host",
        "claude",
    ];
    assert_eq!(fixture.hive(&go_on, "", &[]).0, Some(0));
    assert_eq!(fixture.stop(SESSION, false, &[])["decision"], "block");
}
