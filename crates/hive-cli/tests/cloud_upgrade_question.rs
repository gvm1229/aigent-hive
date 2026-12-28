//! OV170-284 with the real program: after an upgrade the next session of every host learns once
//! how to ask about a cloud copy. Nothing here connects to a service.

mod support;

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Output, Stdio};

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\nwork_style: entrust\n";
const CLAIM: &str = "hive setup feature claim --id cloud-copy";

fn home() -> tempfile::TempDir {
    let root = fs::canonicalize(std::env::temp_dir()).expect("canonical temporary root");
    let home = tempfile::tempdir_in(root).expect("temporary home");
    let config = home.path().join(".hive/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("user-setup.yml"), SETUP).unwrap();
    home
}

fn hive(home: &Path, arguments: &[&str], input: &str) -> Output {
    let folder = home.join("folder");
    fs::create_dir_all(&folder).unwrap();
    let mut child = support::hive()
        .args(arguments)
        .current_dir(&folder)
        .env("USERPROFILE", home)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("hive runs");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn session(home: &Path, host: &str) -> String {
    let folder = home.join("folder");
    let input = serde_json::json!({"session_id": "s", "cwd": folder, "hook_event_name": "SessionStart", "source": "startup"});
    let arguments = ["project", "sync", "--hook", host, "--stdin-json"];
    let output = hive(home, &arguments, &input.to_string());
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn feature(home: &Path, action: &[&str]) -> Value {
    let root = home.to_str().unwrap();
    let mut arguments = vec!["setup", "feature"];
    arguments.extend(action);
    arguments.extend([
        "--id",
        "cloud-copy",
        "--user-root",
        root,
        "--output",
        "json",
    ]);
    let output = hive(home, &arguments, "");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    serde_json::from_str(&text).expect("one JSON result")
}

/// SB-41 and SB-42 in the three hosts: named until one session claims it, then never again.
#[test]
fn every_host_names_the_question_until_one_session_asks_it() {
    for host in ["claude", "codex", "antigravity"] {
        let home = home();
        let line = session(home.path(), host);
        assert!(line.contains(CLAIM), "{host}: {line}");
        let asked = feature(home.path(), &["claim"]);
        assert_eq!(asked["data"]["question_required"], true, "{host}");
        assert_eq!(
            asked["data"]["question"]["choices"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        assert!(!session(home.path(), host).contains(CLAIM), "{host}");
        let again = feature(home.path(), &["claim"]);
        assert_eq!(again["data"]["question_required"], false, "{host}");
        let saved = feature(home.path(), &["answer", "--answer", "local"]);
        assert_eq!(saved["data"]["answer"], "local", "{host}");
        assert!(!home
            .path()
            .join(".hive/runtime/cloud/connection.json")
            .exists());
    }
}

/// SB-44: no host names it while a conversion waits.
#[test]
fn no_host_names_it_while_a_conversion_waits() {
    let home = home();
    let markers = home.path().join(".hive/migrations");
    fs::create_dir_all(&markers).unwrap();
    let marker = format!("{}.pending", env!("CARGO_PKG_VERSION"));
    fs::write(markers.join(marker), "{\"status\":\"waiting\"}\n").unwrap();
    for host in ["claude", "codex", "antigravity"] {
        assert!(!session(home.path(), host).contains(CLAIM), "{host}");
    }
}

/// OV170-437: the work style comes before the cloud copy, in every host, also while a project
/// conversion still waits, and one session asks.
#[test]
fn every_host_names_the_work_style_question_first_until_one_session_asks_it() {
    const WORK: &str = "hive setup feature claim --id work-style";
    for host in ["claude", "codex", "antigravity"] {
        let home = home();
        let setup = SETUP.replace("work_style: entrust\n", "");
        fs::write(home.path().join(".hive/config/user-setup.yml"), &setup).unwrap();
        let markers = home.path().join(".hive/migrations");
        fs::create_dir_all(&markers).unwrap();
        let marker = format!("{}.pending", env!("CARGO_PKG_VERSION"));
        fs::write(markers.join(marker), "{\"status\":\"waiting\"}\n").unwrap();
        let line = session(home.path(), host);
        assert!(line.contains(WORK), "{host}: {line}");
        assert!(!line.contains(CLAIM), "{host}: {line}");
        let root = home.path().to_str().unwrap();
        let claim = [
            "setup",
            "feature",
            "claim",
            "--id",
            "work-style",
            "--user-root",
            root,
            "--output",
            "json",
        ];
        for required in [true, false] {
            let output = hive(home.path(), &claim, "");
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(output.status.success(), "{text}");
            let asked: Value = serde_json::from_str(&text).expect("one JSON result");
            assert_eq!(
                asked["data"]["question_required"], required,
                "{host}: {text}"
            );
        }
        assert!(!session(home.path(), host).contains(WORK), "{host}");
        let kept = fs::read_to_string(home.path().join(".hive/config/user-setup.yml"));
        assert_eq!(kept.unwrap(), setup);
    }
}
