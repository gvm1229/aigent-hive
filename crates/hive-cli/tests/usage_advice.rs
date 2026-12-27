//! The usage advice of a session start, through the hook commands each host runs (OV170-403).
//! Every test uses a temporary home; no host, network or real quota.
mod support;

use serde_json::{json, Value};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const HOSTS: [&str; 3] = ["claude", "codex", "antigravity"];
const ADVICE: &str = "so now is a good time for large work";

fn home() -> tempfile::TempDir {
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
    let limit =
        |after: u64| json!({"remaining_percent": 90.0, "resets_at_unix_seconds": now + after});
    let tools = home.path().join(".hive/runtime/usage-readings/tools");
    fs::create_dir_all(&tools).unwrap();
    for host in HOSTS {
        fs::write(
            tools.join(format!("{host}.json")),
            json!({"schema_version": 1, "tool": host, "source": "test",
                "observed_at_unix_seconds": now,
                "limits": {"five-hour": limit(3_600), "weekly": limit(86_400)}})
            .to_string(),
        )
        .unwrap();
    }
    home
}

fn hive(home: &Path) -> Command {
    let mut command = support::hive();
    command
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("HIVE_PROJECT_SYNC")
        .env_remove("HIVE_HOME_WORKSPACE");
    command
}

/// What the start hooks of `host` that can give the advice print, in the plugin's order.
fn start(home: &Path, host: &str, folder: &Path, session: &str) -> String {
    let input = if host == "antigravity" {
        json!({"conversationId": session, "workspacePaths": [folder]})
    } else {
        json!({"session_id": session, "cwd": folder, "hook_event_name": "SessionStart",
            "source": "startup"})
    };
    let mut hooks = vec![vec!["project", "sync", "--hook", host, "--stdin-json"]];
    if host != "codex" {
        hooks.push(vec![
            "workspace",
            "hook",
            "session-start",
            "--host",
            host,
            "--stdin-json",
        ]);
    }
    let mut printed = String::new();
    for arguments in hooks {
        let mut child = hive(home)
            .args(&arguments)
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        if !text.trim().is_empty() {
            let answer: Value = serde_json::from_str(&text).unwrap();
            // Claude and Codex show the person `systemMessage`; Antigravity has one message.
            let shown = answer["systemMessage"]
                .as_str()
                .or_else(|| answer["injectSteps"][0]["systemMessage"]["systemMessage"].as_str());
            printed.push_str(shown.unwrap_or_default());
        }
    }
    printed
}

fn set_advice(home: &Path, value: &str, session: Option<&str>) {
    let mut command = hive(home);
    command.args(["usage", "monitor", "set", "--advice", value, "--user-root"]);
    command.arg(home);
    if let Some(session) = session {
        command.args(["--session", session]);
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// A session id in the form all three hosts use, new at every call.
fn session() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("00000000-0000-4000-8000-{number:012x}")
}

/// A folder without `.hive/` and a project, both outside the home folder.
fn folders() -> [tempfile::TempDir; 2] {
    let [plain, project] = [(); 2].map(|()| tempfile::tempdir().unwrap());
    fs::create_dir(project.path().join(".hive")).unwrap();
    [plain, project]
}

#[test]
fn every_host_gives_the_advice_once_in_a_project_and_in_any_other_folder() {
    let home = home();
    for (place, folder) in ["plain", "project"].into_iter().zip(folders()) {
        for host in HOSTS {
            let session = session();
            let first = start(home.path(), host, folder.path(), &session);
            assert_eq!(first.matches(ADVICE).count(), 1, "{place} {host}: {first}");
            let again = start(home.path(), host, folder.path(), &session);
            assert!(!again.contains(ADVICE), "{place} {host}: {again}");
        }
    }
    println!("PASS every host gives the advice once in both kinds of folder");
}

#[test]
fn the_choice_of_a_session_wins_over_the_setting_for_every_session() {
    let home = home();
    let [folder, _] = folders();
    for host in HOSTS {
        let [quiet, other, loud, undecided] = [(); 4].map(|()| session());
        let says =
            |session: &str| start(home.path(), host, folder.path(), session).contains(ADVICE);
        set_advice(home.path(), "on", None);
        set_advice(home.path(), "off", Some(&quiet));
        assert!(!says(&quiet), "{host}: off for this session");
        assert!(says(&other), "{host}: no choice, on for every session");
        set_advice(home.path(), "off", None);
        set_advice(home.path(), "on", Some(&loud));
        assert!(says(&loud), "{host}: on for this session");
        assert!(!says(&undecided), "{host}: off for every session");
    }
    println!("PASS the choice of a session wins in both directions for every host");
}
