//! OV170-371: an agent learns its own two numbers without seeing the environment, and a session
//! id that no host can have is refused.
mod support;

use serde_json::Value;

const SESSION: &str = "0f6f107f-c720-4c9a-8e12-7d4b1f9a2c08";
const CANARY: &str = "canary-value-that-must-stay-hidden";

fn hive(host_variables: &[(&str, &str)], arguments: &[&str]) -> (i32, String) {
    let mut command = support::hive();
    for name in [
        "ANTIGRAVITY_CONVERSATION_ID",
        "ANTIGRAVITY_ROOT_CONVERSATION_ID",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_PID",
        "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
        "CODEX_THREAD_ID",
    ] {
        command.env_remove(name);
    }
    let output = command
        .env("HIVE_TEST_CANARY", CANARY)
        .envs(host_variables.iter().copied())
        .args(arguments)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output.status.code().unwrap(), text)
}

#[test]
fn the_command_prints_the_two_numbers_and_nothing_else_of_the_environment() {
    let claude = [("CLAUDE_CODE_SESSION_ID", SESSION), ("CLAUDE_PID", "4242")];
    let (code, text) = hive(&claude, &["session", "id", "--host", "claude"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(SESSION) && text.contains("4242"), "{text}");
    assert!(!text.contains(CANARY), "{text}");

    let (code, text) = hive(
        &claude,
        &["session", "id", "--host", "claude", "--output", "json"],
    );
    assert_eq!(code, 0, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value["data"],
        serde_json::json!({ "host": "claude", "session_id": SESSION, "process_id": 4242 })
    );

    for host in ["claude", "codex", "antigravity"] {
        let (code, text) = hive(&[], &["session", "id", "--host", host]);
        assert_eq!(code, 3, "{text}");
        assert!(!text.contains(CANARY), "{text}");
    }
}

#[test]
fn a_session_id_that_no_host_can_have_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().to_str().unwrap();
    let short = &SESSION[..35];
    let go_on = |session| {
        hive(
            &[],
            &[
                "usage",
                "monitor",
                "continue",
                "--session",
                session,
                "--user-root",
                root,
                "--output",
                "json",
            ],
        )
    };
    let (code, text) = go_on(short);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("hive.session-id-malformed"), "{text}");
    assert!(text.contains("hive session id"), "{text}");
    assert!(!text.contains(short), "{text}");
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);

    // A real one goes on to the command itself, which has no setup in this folder.
    let (_, text) = go_on(SESSION);
    assert!(text.contains("no global Hive setup"), "{text}");
}
