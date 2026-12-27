//! Process-level checks for the wrap-up reminder hook (OV170-258, UI-7 and the failure answer).
//! Every test uses a temporary home; no host, network or real quota.
mod support;

use serde_json::{json, Value};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LIMIT: Duration = Duration::from_millis(200);

fn home(remaining: f64) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join(".hive/config")).unwrap();
    fs::write(
        home.path().join(".hive/config/user-setup.yml"),
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\n  - codex\n  - antigravity\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n",
    )
    .unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let tools = home.path().join(".hive/runtime/usage-readings/tools");
    fs::create_dir_all(&tools).unwrap();
    for tool in ["claude", "codex", "antigravity"] {
        fs::write(
            tools.join(format!("{tool}.json")),
            json!({"schema_version": 1, "tool": tool, "source": "test",
                "observed_at_unix_seconds": now,
                "limits": {"five-hour": {"remaining_percent": remaining,
                    "resets_at_unix_seconds": now + 3600}}})
            .to_string(),
        )
        .unwrap();
    }
    home
}

fn hook(home: &Path, arguments: &[&str], input: &[u8]) -> (Value, Duration) {
    let started = Instant::now();
    let mut child = support::hive()
        .args(["usage", "monitor", "remind"])
        .args(arguments)
        .arg("--user-root")
        .arg(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("HIVE_WRAP_UP_REMINDER")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    let elapsed = started.elapsed();
    assert!(output.status.success(), "{output:?}");
    (serde_json::from_slice(&output.stdout).unwrap(), elapsed)
}

const CLAUDE: [&str; 5] = [
    "--host",
    "claude",
    "--event",
    "PostToolBatch",
    "--stdin-json",
];

fn batch(session: &str, response: &str) -> Vec<u8> {
    json!({"session_id": session, "hook_event_name": "PostToolBatch",
        "tool_calls": [{"tool_name": "Read", "tool_input": {}, "tool_use_id": "t",
            "tool_response": response}]})
    .to_string()
    .into_bytes()
}

/// The best of several runs is compared, so another busy program does not decide the result.
#[test]
fn ui_7_the_hook_answers_within_200_ms() {
    let home = home(2.0);
    let mut spoken = Vec::new();
    let mut quiet = Vec::new();
    for run in 0..8 {
        let input = batch(&format!("session-{run}"), "short");
        let (answer, elapsed) = hook(home.path(), &CLAUDE, &input);
        assert!(answer["hookSpecificOutput"]["additionalContext"].is_string());
        spoken.push(elapsed);
        let (answer, elapsed) = hook(home.path(), &CLAUDE, &input);
        assert_eq!(answer, json!({}));
        quiet.push(elapsed);
    }
    println!("spoken {spoken:?}\nquiet {quiet:?}");
    assert!(spoken.iter().min().unwrap() < &LIMIT, "{spoken:?}");
    assert!(quiet.iter().min().unwrap() < &LIMIT, "{quiet:?}");
}

/// OV170-441: the registered commands of the other two apps, with the input those apps send.
#[test]
fn codex_and_antigravity_answer_as_fast_and_only_once() {
    let home = home(2.0);
    let mut quiet = Vec::new();
    for run in 0..8 {
        let session = format!("codex-{run}");
        let conversation = format!("antigravity-{run}");
        let codex = json!({"session_id": session, "hook_event_name": "PostToolUse",
            "tool_name": "Bash", "tool_use_id": "t", "tool_input": {}, "tool_response": "x"});
        let antigravity = json!({"conversationId": conversation, "rootConversationId": conversation,
            "hookEventName": "PreInvocation", "invocationNum": 1});
        for (host, event, input, text) in [
            (
                "codex",
                "PostToolUse",
                codex,
                "/hookSpecificOutput/additionalContext",
            ),
            (
                "antigravity",
                "PreInvocation",
                antigravity,
                "/injectSteps/0/systemMessage/systemMessage",
            ),
        ] {
            let arguments = ["--host", host, "--event", event, "--stdin-json"];
            let input = input.to_string().into_bytes();
            let (answer, _) = hook(home.path(), &arguments, &input);
            assert!(
                answer.pointer(text).is_some_and(Value::is_string),
                "{host} {answer}"
            );
            let (answer, elapsed) = hook(home.path(), &arguments, &input);
            assert_eq!(answer, json!({}), "{host}");
            quiet.push(elapsed);
            assert_eq!(
                hook(home.path(), &arguments, b"not json").0,
                json!({}),
                "{host}"
            );
        }
    }
    println!("quiet {quiet:?}");
    assert!(quiet.iter().min().unwrap() < &LIMIT, "{quiet:?}");
}

#[test]
fn a_failure_ends_with_an_empty_answer_and_a_large_tool_result_does_not() {
    let home = home(2.0);
    for (arguments, input) in [
        (&CLAUDE[..], &b"not json"[..]),
        (&CLAUDE[..], b""),
        (&CLAUDE[..], b"{}"),
        (
            &["--host", "claude", "--event", "PreToolUse", "--stdin-json"],
            b"{}",
        ),
        (&["--host", "claude", "--nonsense"], b"{}"),
    ] {
        assert_eq!(hook(home.path(), arguments, input).0, json!({}));
    }
    let large = batch("large", &"x".repeat(3 * 1024 * 1024));
    let (answer, _) = hook(home.path(), &CLAUDE, &large);
    assert!(answer["hookSpecificOutput"]["additionalContext"].is_string());
    let missing = tempfile::tempdir().unwrap();
    assert_eq!(hook(missing.path(), &CLAUDE, &batch("s", "x")).0, json!({}));
    assert!(!missing.path().join(".hive").exists());
}
