//! OV170-255: old usage commands name the current one, and the first ordinary command moves the
//! stored settings once.
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

fn hive(home: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(arguments)
        .env("USERPROFILE", home)
        .env("HOME", home)
        .output()
        .unwrap()
}

#[test]
fn an_old_command_does_not_run_and_names_the_current_one() {
    let home = tempfile::tempdir().unwrap();
    for (old, new) in [
        (&["usage-guard", "status"][..], "hive usage monitor status"),
        (&["usage-guard", "set"], "hive usage monitor set"),
        (&["usage", "enforce"], "hive usage check"),
        // OV170-302
        (
            &[
                "usage",
                "threshold",
                "--host",
                "claude",
                "--stop-used-percent",
                "80",
            ],
            "--threshold-used-percent",
        ),
        (
            &["usage", "threshold", "--stop-remaining-percent", "20"],
            "--threshold-remaining-percent",
        ),
    ] {
        let answer = hive(home.path(), old);
        assert_eq!(answer.status.code(), Some(2), "{old:?}");
        let text = String::from_utf8(answer.stderr).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains(new), "{text}");

        let json = hive(home.path(), &[old, &["--output", "json"]].concat());
        let value: Value = serde_json::from_slice(&json.stdout).unwrap();
        assert_eq!(value["code"], "hive.command-renamed");
        assert_eq!(value["data"]["replacement"], new);
    }
    // A session opened before the update still has the old hook. Exit 2 would stop its tool call.
    let hook = hive(
        home.path(),
        &["usage-guard", "hook", "--host", "claude", "--stdin-json"],
    );
    assert_eq!(hook.status.code(), Some(1));
    assert_eq!(hook.stdout, b"");
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

/// UM-5 and UM-6 through the program itself.
#[test]
fn the_first_command_moves_released_settings_once() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let settings = root.join(".hive/config/user-setup.yml");
    let reading = root.join(".hive/runtime/usage-guard/tools/codex.json");
    for file in [&settings, &reading] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    }
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../tests/fixtures/schema-corpus/user-setup/v2/0.17.0-test.28-discord-channels.yml",
        ),
        &settings,
    )
    .unwrap();
    let before = std::fs::read(&settings).unwrap();
    std::fs::write(&reading, "{}").unwrap();
    let command = [
        "usage",
        "monitor",
        "status",
        "--user-root",
        root.to_str().unwrap(),
        "--output",
        "json",
    ];

    let first = hive(&root, &command);
    assert!(first.status.success(), "{first:?}");
    let notice = String::from_utf8(first.stderr).unwrap();
    assert!(notice.contains("usage_monitor"), "{notice}");
    let value: Value = serde_json::from_slice(&first.stdout).unwrap();
    let limits = &value["data"]["usage_tools"]["tools"][0]["limits"];
    assert_eq!(limits[0]["floor_remaining_percent"], 12);
    assert_eq!(limits[1]["floor_remaining_percent"], 36);
    let after = std::fs::read(&settings).unwrap();
    assert!(after.starts_with(b"schema_version: 3\n"));
    let text = String::from_utf8(after.clone()).unwrap();
    assert!(!text.contains("stop_remaining"), "{text}");
    for kept in [
        "\n  threshold_remaining_percent: 17\n",
        "five_hour_threshold_remaining_percent: 12\n",
        "weekly_threshold_remaining_percent: 34\n",
        "/usage_monitor/threshold_remaining_percent:",
    ] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    let backups = root.join("hive-backups");
    let copy = std::fs::read_dir(&backups)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("usage-names-")
        })
        .expect("settings backup")
        .join("files/.hive/config/user-setup.yml");
    assert_eq!(std::fs::read(copy).unwrap(), before);
    assert!(!root.join(".hive/runtime/usage-guard").exists());
    assert!(root
        .join(".hive/runtime/usage-readings/tools/codex.json")
        .is_file());

    let count = std::fs::read_dir(&backups).unwrap().count();
    let second = hive(&root, &command);
    assert!(second.status.success());
    assert_eq!(String::from_utf8(second.stderr).unwrap(), "");
    assert_eq!(std::fs::read(&settings).unwrap(), after);
    assert_eq!(std::fs::read_dir(&backups).unwrap().count(), count);
}

/// OV170-318: in a folder that is not a Hive project the commands an agent runs without
/// `--user-root` are judged by the user-wide setup, find the session's value sent from another
/// folder, follow the user's go-ahead and leave the folder empty.
#[test]
fn a_folder_that_is_not_a_project_is_judged_by_the_user_setup() {
    use std::io::Write as _;
    use std::process::Stdio;
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let settings = root.join(".hive/config/user-setup.yml");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let released = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../tests/fixtures/schema-corpus/user-setup/v2/0.17.0-test.28-discord-channels.yml",
    ))
    .unwrap()
    .replace("\r\n", "\n")
    .replace("- codex\nskills:", "- codex\n- claude\nskills:");
    // No Discord here: the crossing below must not try to send anything.
    let (before, after) = released.split_once("  discord:\n").unwrap();
    let (_, after) = after.split_once("  project_overrides:").unwrap();
    let released = format!("{before}  project_overrides:{after}");
    assert!(released.contains("- claude\n"));
    std::fs::write(&settings, released).unwrap();
    let status = ["usage", "monitor", "status", "--output", "json"];
    assert!(hive(&root, &status).status.success());

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (sent_from, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let sent = serde_json::json!({
        "session_id": "folder-session",
        "version": "2.1.355",
        "workspace": {"project_dir": sent_from.path(), "current_dir": sent_from.path()},
        "rate_limits": {
            "five_hour": {"used_percentage": 20.0, "resets_at": now + 3_600},
            "seven_day": {"used_percentage": 98.0, "resets_at": now + 86_400},
        },
    });
    let mut statusline = Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(["usage", "statusline", "--host", "claude"])
        .env("USERPROFILE", &root)
        .env("HOME", &root)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    statusline
        .stdin
        .take()
        .unwrap()
        .write_all(sent.to_string().as_bytes())
        .unwrap();
    assert!(statusline.wait().unwrap().success());

    let authorize = || {
        let answer = hive(
            &root,
            &[
                "usage",
                "authorize",
                "--target",
                work.path().to_str().unwrap(),
                "--kind",
                "subagent",
                "--task-id",
                "work-1",
                "--host",
                "claude",
                "--session-id",
                "folder-session",
                "--process-id",
                "7",
                "--output",
                "json",
            ],
        );
        serde_json::from_slice::<Value>(&answer.stdout).unwrap()
    };
    let refused = authorize();
    assert_eq!(refused["code"], "hive.usage-auto-weekly-floor", "{refused}");
    let go_ahead = hive(
        &root,
        &[
            "usage",
            "monitor",
            "continue",
            "--session",
            "folder-session",
        ],
    );
    assert!(go_ahead.status.success(), "{go_ahead:?}");
    let allowed = authorize();
    assert_eq!(
        allowed["code"], "hive.usage-automatic-authorized",
        "{allowed}"
    );
    assert_eq!(allowed["data"]["usage_code"], "hive.usage-user-go-ahead");
    for folder in [&sent_from, &work] {
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
