//! OV170-425 with the real program: a refusal over a user file Hive cannot read names what to do.

mod support;

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Stdio;

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n";
const BROKEN: &str = "schema_version: 1\nprojects: [\n";

fn refused(home: &Path, arguments: &[&str]) -> Value {
    let output = support::hive()
        .args(arguments)
        .args(["--output", "json"])
        .current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .stdin(Stdio::null())
        .output()
        .expect("hive runs");
    assert!(!output.status.success(), "{arguments:?}");
    serde_json::from_slice(&output.stdout).expect("one JSON result")
}

#[test]
fn an_unreadable_user_file_is_named_in_the_next_action() {
    let base =
        tempfile::tempdir_in(hive_core::normalize_platform_root(&std::env::temp_dir())).unwrap();
    let home = hive_core::normalize_platform_root(&base.path().canonicalize().unwrap());
    let config = home.join(".hive/config");
    fs::create_dir_all(&config).unwrap();
    let root = home.to_str().unwrap();
    let remember = [
        "knowledge",
        "remember",
        "--scope",
        "global",
        "--user-statement",
        "a",
        "--claim-key",
        "a",
        "--kind",
        "preference",
        "--subject",
        "a/b",
        "--user-root",
        root,
    ];
    let list = ["project", "list", "--user-root", root];
    let show = ["setup", "--scope", "user", "--show", "--user-root", root];
    let summary = [
        "setup",
        "--scope",
        "user",
        "--show",
        "--summary",
        "--user-root",
        root,
    ];
    let next = |arguments: &[&str]| {
        let result = refused(&home, arguments);
        let next = result["next_action"].as_str().unwrap_or_default();
        assert!(!next.is_empty(), "{arguments:?}: {result}");
        next.to_owned()
    };

    fs::write(config.join("user-setup.yml"), SETUP).unwrap();
    fs::write(config.join("projects.yml"), BROKEN).unwrap();
    for arguments in [&remember[..], &list[..]] {
        assert!(next(arguments).contains("projects.yml"), "{arguments:?}");
    }
    fs::remove_file(config.join("projects.yml")).unwrap();

    fs::write(config.join("user-setup.yml"), "x: [\n").unwrap();
    for arguments in [&remember[..], &list[..], &show[..], &summary[..]] {
        assert!(next(arguments).contains("user-setup.yml"), "{arguments:?}");
    }
}
