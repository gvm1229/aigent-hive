//! What a user and a host can observe, through the real binary.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

struct Computer {
    home: TempDir,
    project: TempDir,
}

impl Computer {
    fn new() -> Self {
        Self { home: tempfile::tempdir().unwrap(), project: tempfile::tempdir().unwrap() }
    }

    fn hive(&self, args: &[&str], input: &str) -> Output {
        // A release build is tested by naming it here.
        let program = std::env::var("HIVE_TEST_PROGRAM");
        let program = program.unwrap_or_else(|_| env!("CARGO_BIN_EXE_hive").to_owned());
        let mut child = Command::new(program)
            .args(args)
            .current_dir(self.project.path())
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env_remove("HIVE_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str], input: &str) -> String {
        let output = self.hive(args, input);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// What a host would send from inside the project.
    fn call(&self, host: &str, event: &str, continued: bool) -> String {
        let input = json!({
            "session_id": "s1",
            "conversationId": "s1",
            "cwd": self.project.path(),
            "stop_hook_active": continued,
            "continuationActive": continued,
            "terminationReason": "NO_TOOL_CALL",
        });
        self.ok(&["hook", host, event], &input.to_string())
    }
}

const HOSTS: [&str; 3] = ["claude", "codex", "antigravity"];

#[test]
fn a_commitment_is_shown_at_the_start_and_holds_a_stop_until_done() {
    let computer = Computer::new();
    for host in HOSTS {
        assert!(!computer.call(host, "session-start", false).contains("테스트를 돌린다"));
        assert_eq!(computer.call(host, "stop", false), "");
    }
    let id = computer.ok(&["commitment", "add", "테스트를 돌린다", "--before-stop"], "");
    for host in HOSTS {
        for event in ["session-start", "stop"] {
            let reply = computer.call(host, event, false);
            serde_json::from_str::<Value>(&reply).unwrap();
            assert!(reply.contains("테스트를 돌린다"), "{host} {event}: {reply}");
        }
        assert_eq!(computer.call(host, "stop", true), "", "{host} must not loop");
    }
    computer.ok(&["commitment", "done", id.trim()], "");
    for host in HOSTS {
        assert_eq!(computer.call(host, "stop", false), "");
    }
}

#[test]
fn a_broken_hook_call_fails_loudly() {
    let computer = Computer::new();
    let output = computer.hive(&["hook", "claude", "stop"], "{}");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr).unwrap().contains("did not send"));
    assert!(output.stdout.is_empty());
}

#[test]
fn install_adds_hooks_to_the_hosts_that_exist_and_uninstall_removes_them() {
    let computer = Computer::new();
    let claude = computer.home.path().join(".claude");
    fs::create_dir(&claude).unwrap();
    let file = claude.join("settings.json");
    let before = "{\n  \"model\": \"opus\"\n}\n";
    fs::write(&file, before).unwrap();

    computer.ok(&["install"], "");
    let settings: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(settings["model"], "opus");
    let handler = &settings["hooks"]["Stop"][0]["hooks"][0];
    assert!(Path::new(handler["command"].as_str().unwrap()).is_absolute());
    assert!(!computer.home.path().join(".codex").exists());

    computer.ok(&["uninstall"], "");
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn an_agent_may_stop_when_only_the_user_can_unblock_its_work() {
    let computer = Computer::new();
    computer.ok(&["work", "add", "Pick a database"], "");
    computer.ok(&["work", "add", "Write docs", "--needs", "w1"], "");
    computer.ok(&["work", "start", "w1", "--session", "s1"], "");
    assert!(computer.call("claude", "stop", false).contains("Pick a database"));
    let ask = ["question", "ask", "Which one?", "--option", "A", "--option", "B", "--holds", "w1"];
    assert!(computer.ok(&ask, "").contains("Holds w1"));
    assert_eq!(computer.call("claude", "stop", false), "");
    let list = computer.ok(&["work", "list"], "");
    assert!(list.contains("0 of 2 done") && list.contains("w2 [waits for w1]"), "{list}");
    computer.ok(&["question", "answer", "q1", "A"], "");
    computer.ok(&["work", "done", "w1"], "");
    assert!(computer.ok(&["work", "list"], "").contains("w2 [ready]"));
    assert!(!computer.hive(&["work", "done", "c1"], "").status.success());
}

#[test]
fn settings_reach_every_session() {
    let computer = Computer::new();
    computer.ok(&["settings", "language", "ko"], "");
    computer.ok(&["settings", "persona", "짧게 말한다"], "");
    for host in HOSTS {
        let briefing = computer.call(host, "session-start", false);
        assert!(briefing.contains("in Korean") && briefing.contains("짧게 말한다"));
    }
}
