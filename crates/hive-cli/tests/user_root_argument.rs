//! OV170-202: an agent that passes the Hive data folder (`~/.hive`) as `--user-root` gets its
//! command run with the home folder and one notice, never the old setup error.

use std::{fs, path::Path, process::Command};

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: en\nprofile:\n  id: non-developer\npersona:\n  id: strict\nselected_hosts:\n  - codex\nskills:\n  mode: individual\n  selected:\n    - setup-hive\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n";

fn home_with_setup() -> tempfile::TempDir {
    let root = fs::canonicalize(std::env::temp_dir()).expect("canonical temporary root");
    let home = tempfile::tempdir_in(root).expect("temporary home");
    write_setup(&home.path().join(".hive"));
    home
}

fn write_setup(dot_hive: &Path) {
    fs::create_dir_all(dot_hive.join("config")).expect("config folder");
    fs::write(dot_hive.join("config/user-setup.yml"), SETUP).expect("user setup");
}

fn hive(home: &Path, user_root: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(["update", "--check", "--user-root"])
        .arg(user_root)
        .args(["--output", "json"])
        .env("USERPROFILE", home)
        .env("HOME", home)
        .output()
        .expect("hive runs")
}

#[test]
fn dot_hive_user_root_runs_with_the_home_folder_and_one_notice() {
    let home = home_with_setup();
    let output = hive(home.path(), &home.path().join(".hive"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    let result: serde_json::Value = serde_json::from_str(&stdout).expect("JSON stays parseable");
    assert_eq!(result["code"], "hive.update-check-disabled", "{stdout}");
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.starts_with("notice: --user-root named the Hive data folder"))
            .count(),
        1,
        "{stderr}"
    );
    assert!(
        stderr.contains(&home.path().display().to_string()),
        "{stderr}"
    );

    // The home folder itself runs without a notice.
    let direct = hive(home.path(), home.path());
    assert!(direct.status.success());
    assert!(
        !String::from_utf8_lossy(&direct.stderr).contains("notice: --user-root"),
        "{}",
        String::from_utf8_lossy(&direct.stderr)
    );
}

#[test]
fn an_ambiguous_dot_hive_user_root_is_an_input_error_naming_both_folders() {
    let home = home_with_setup();
    let dot_hive = home.path().join(".hive");
    write_setup(&dot_hive.join(".hive"));
    let output = hive(home.path(), &dot_hive);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(2), "{stdout}");
    let result: serde_json::Value = serde_json::from_str(&stdout).expect("JSON error");
    let message = result["message"].as_str().expect("message");
    assert!(message.contains("is ambiguous"), "{message}");
    assert!(
        message.contains(&home.path().display().to_string()),
        "{message}"
    );
}
