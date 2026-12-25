//! OV170-275 with the real program: the hook and a write start the sync as a separate process and
//! do not wait for it. The connection names a Supabase project whose plan was never confirmed, so
//! the sync stops before it opens a connection, starts a program or looks for a key.

mod support;

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n";
const PROJECT: &str = "abcdefghijklmnopqrst";

fn home(connected: bool) -> tempfile::TempDir {
    let root = fs::canonicalize(std::env::temp_dir()).expect("canonical temporary root");
    let home = tempfile::tempdir_in(root).expect("temporary home");
    let config = home.path().join(".hive/config");
    fs::create_dir_all(&config).unwrap();
    let mut setup = SETUP.to_owned();
    if connected {
        setup = setup.replace(
            "  language: both\n",
            &format!("  language: both\n  cloud:\n    provider: supabase\n    target: {PROJECT}\n"),
        );
        let cloud = home.path().join(".hive/runtime/cloud");
        fs::create_dir_all(&cloud).unwrap();
        let connection = json!({
            "schema_version": 1, "provider": "supabase", "computer_id": "0123456789abcdef",
            "project": PROJECT, "confirmed": true,
        });
        fs::write(cloud.join("connection.json"), connection.to_string()).unwrap();
    } else {
        // Answered already, so no session has the question to pass on (OV170-284).
        let answers = "schema_version: 2\ncloud_copy:\n  times_asked: 1\n  asked_in: 0.17.0\n  answer: local\n";
        fs::write(config.join("user-feature-answers.yml"), answers).unwrap();
    }
    fs::write(config.join("user-setup.yml"), setup).unwrap();
    home
}

fn hive(home: &Path, arguments: &[&str], input: &str, delay: &str) -> (Output, Duration) {
    let folder = home.join("folder");
    fs::create_dir_all(&folder).unwrap();
    let started = Instant::now();
    let mut child = support::hive()
        .args(arguments)
        .current_dir(&folder)
        .env("USERPROFILE", home)
        .env("HOME", home)
        .env("HIVE_TEST_CLOUD_DELAY_MS", delay)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("hive runs");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    // Waits until every holder of the pipes is gone, like the hosts do.
    let output = child.wait_with_output().unwrap();
    (output, started.elapsed())
}

fn start_session(home: &Path, host: &str) -> (Value, Duration) {
    start_session_with(home, host, "0")
}

fn start_session_with(home: &Path, host: &str, delay: &str) -> (Value, Duration) {
    let folder = home.join("folder");
    let input = json!({"session_id": "s", "cwd": folder, "hook_event_name": "SessionStart", "source": "startup"});
    let (output, time) = hive(
        home,
        &["project", "sync", "--hook", host, "--stdin-json"],
        &input.to_string(),
        delay,
    );
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).expect("one JSON object")
    };
    (value, time)
}

/// The separate process wrote its result.
fn wait_for_result(home: &Path) -> Value {
    let file = home.join(".hive/runtime/cloud/auto.json");
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let value = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if let Some(value) = value {
            return value;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the background sync left no result");
}

#[test]
fn a_session_start_syncs_in_the_background_and_says_a_problem_once() {
    for host in ["claude", "codex", "antigravity"] {
        let home = home(true);
        let (first, _) = start_session(home.path(), host);
        assert!(!first.to_string().contains("cloud"), "{host}: {first}");
        let result = wait_for_result(home.path());
        assert!(
            result["problems"]["hive.cloud-sync-stopped"].is_object(),
            "{result}"
        );
        // A sync of this start may hold the lock; the news then waits for the next one.
        let mut said = 0;
        for _ in 0..6 {
            let (answer, _) = start_session(home.path(), host);
            said += usize::from(answer.to_string().contains("Aigent Hive cloud sync"));
            std::thread::sleep(Duration::from_millis(300));
        }
        assert_eq!(said, 1, "{host}");
    }
}

#[test]
fn a_session_start_ends_before_a_slow_sync() {
    for host in ["claude", "codex", "antigravity"] {
        let home = home(true);
        let (_, time) = start_session_with(home.path(), host, "8000");
        // The output is complete and closed although the sync has not even begun.
        assert!(
            !home.path().join(".hive/runtime/cloud/auto.json").exists(),
            "{host} waited {time:?}"
        );
        assert!(home
            .path()
            .join(".hive/runtime/cloud/sync-requested")
            .exists());
        wait_for_result(home.path());
    }
}

#[test]
fn recording_knowledge_succeeds_and_starts_a_sync() {
    let home = home(true);
    let root = home.path().to_str().unwrap();
    let remember = |key: &str, fact: &str| {
        let (output, _) = hive(
            home.path(),
            &[
                "knowledge",
                "remember",
                "--user-root",
                root,
                "--scope",
                "global",
                "--user-statement",
                fact,
                "--claim-key",
                key,
                "--kind",
                "preference",
                "--subject",
                "tools/editor",
                "--output",
                "json",
            ],
            "",
            "0",
        );
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["code"], "hive.knowledge-remembered", "{value}");
        value
    };
    remember("editor", "The user prefers a dark editor");
    let result = wait_for_result(home.path());
    assert!(result["problems"]["hive.cloud-sync-stopped"].is_object());
    let connection = fs::read(home.path().join(".hive/runtime/cloud/connection.json")).unwrap();
    let connection: Value = serde_json::from_slice(&connection).unwrap();
    assert_eq!(connection["waiting"], 1);
    std::thread::sleep(Duration::from_millis(500));
    let second = remember("shell", "The user prefers a quiet shell");
    let news = second["data"]["cloud_sync"].as_str().expect("news");
    assert!(news.contains("Waiting to sync: 1."), "{news}");
}

#[test]
fn a_home_without_a_connection_gets_no_cloud_files_and_no_output() {
    let home = home(false);
    for host in ["claude", "codex", "antigravity"] {
        let (answer, _) = start_session(home.path(), host);
        assert!(!answer.to_string().contains("cloud"), "{answer}");
    }
    assert!(!home.path().join(".hive/runtime/cloud").exists());
}
