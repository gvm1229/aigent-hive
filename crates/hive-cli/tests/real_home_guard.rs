//! OV170-323: this unpublished build leaves a folder that plays the real home folder unchanged.
//! `HIVE_TEST_REAL_HOME` adds a protected folder in debug builds; the test never uses the real one.
mod support;

use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

fn older_installation() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    for (path, text) in [
        (".hive/config/user-setup.yml", "interface_language: en\n"),
        (
            ".hive/install/claude.json",
            r#"{"schema_version":1,"product_version":"0.16.0"}"#,
        ),
        (".claude/CLAUDE.md", "mine\n"),
    ] {
        let path = home.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    home
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.insert(path.clone(), Vec::new());
                folders.push(path);
            } else {
                found.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    found
}

fn run(real: &Path, home: Option<&Path>, arguments: &[&str]) -> Output {
    let mut command = support::hive();
    command.args(arguments).env("HIVE_TEST_REAL_HOME", real);
    if let Some(home) = home {
        command.env("HOME", home).env("USERPROFILE", home);
    }
    command.output().unwrap()
}

fn refused(output: &Output, code: &str) {
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(3), "{text}");
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["code"], code);
    assert_eq!(value["action"], "ProtectRealUserFolder");
    assert!(value["next_action"].as_str().unwrap().contains("temporary"));
}

#[test]
fn an_ordinary_command_no_longer_replaces_the_real_installation() {
    let real = older_installation();
    let before = files(real.path());
    let root = real.path().to_str().unwrap();
    // The command of the incident, then the same folder named by an option.
    for (home, arguments) in [
        (
            Some(real.path()),
            &["knowledge", "subjects", "list", "--output", "json"][..],
        ),
        (Some(real.path()), &["update", "--output", "json"]),
        (
            Some(real.path()),
            &["__complete-user-update", "--output", "json"],
        ),
        (
            None,
            &[
                "install",
                "--host",
                "claude",
                "--apply",
                "--user-root",
                root,
                "--output",
                "json",
            ],
        ),
    ] {
        refused(
            &run(real.path(), home, arguments),
            "hive.unpublished-build-real-home",
        );
        assert_eq!(files(real.path()), before, "{arguments:?}");
    }
}

#[test]
fn looking_works_and_starts_no_automatic_update() {
    let real = older_installation();
    let before = files(real.path());
    let output = run(
        real.path(),
        Some(real.path()),
        &["doctor", "--output", "json"],
    );
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["data"]["published_build"], false);
    assert_eq!(files(real.path()), before);
}

#[test]
fn a_person_reads_why_and_what_to_do_next() {
    let real = older_installation();
    for (language, expected) in [("en", "was not published"), ("ko", "공개되지 않은 개발용")]
    {
        fs::write(
            real.path().join(".hive/config/user-setup.yml"),
            format!("interface_language: {language}\n"),
        )
        .unwrap();
        let output = run(real.path(), Some(real.path()), &["update"]);
        let text = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(3), "{text}");
        assert!(
            text.contains(expected) && text.contains("--user-root"),
            "{text}"
        );
    }
}

/// A test that starts Hive another way could reach the real home folder again.
#[test]
fn every_integration_test_starts_hive_through_the_isolated_helper() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let direct = concat!("CARGO_BIN", "_EXE_hive");
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let text = fs::read_to_string(&path).unwrap();
            assert!(!text.contains(direct), "{}", path.display());
        }
    }
}
