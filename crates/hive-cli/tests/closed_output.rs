//! OV170-451: a reader that closes Hive's output early ends nothing and causes no panic. The
//! command finishes its work and keeps its own exit code; any other write error stays visible.

mod support;

use std::io::{pipe, Read as _};
use std::process::{Command, Output, Stdio};

/// A pipe whose reader is already gone, so the first write of the program fails.
fn closed() -> Stdio {
    let (reader, writer) = pipe().expect("pipe");
    drop(reader);
    writer.into()
}

fn assert_quiet(output: &Output, expected: i32, what: &str) {
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        !errors.contains("panicked") && !errors.contains("failed printing"),
        "{what}: {errors}"
    );
    assert_eq!(output.status.code(), Some(expected), "{what}: {errors}");
}

fn code(command: &mut Command) -> i32 {
    command.output().unwrap().status.code().unwrap()
}

/// Longer than a pipe buffer once Hive names it in its answer, and within the command line
/// limit of the system.
fn long_word() -> String {
    "x".repeat(if cfg!(windows) { 20_000 } else { 100_000 })
}

#[test]
fn an_output_closed_at_once_ends_quietly_with_the_commands_exit_code() {
    let commands: [&[&str]; 5] = [
        &["--help"],
        &["doctor"],
        &["doctor", "--output", "json"],
        &["no-such-command"],
        &["no-such-command", "--output", "json"],
    ];
    for arguments in commands {
        let expected = code(support::hive().args(arguments));
        for (out, errors) in [(true, false), (false, true), (true, true)] {
            let mut command = support::hive();
            command
                .args(arguments)
                .stdout(if out { closed() } else { Stdio::piped() })
                .stderr(if errors { closed() } else { Stdio::piped() });
            let output = command.spawn().unwrap().wait_with_output().unwrap();
            assert_quiet(&output, expected, &format!("{arguments:?} {out} {errors}"));
        }
    }
}

#[test]
fn an_output_closed_after_ten_bytes_ends_quietly_with_the_commands_exit_code() {
    let word = long_word();
    let commands: [&[&str]; 2] = [&[&word], &[&word, "--output", "json"]];
    for arguments in commands {
        let whole = support::hive().args(arguments).output().unwrap();
        assert!(whole.stdout.len() > word.len());
        let mut child = support::hive()
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut reader = child.stdout.take().unwrap();
        let mut start = [0; 10];
        reader.read_exact(&mut start).unwrap();
        drop(reader);
        // The bytes a reader gets are the same as without the early close.
        assert_eq!(start, whole.stdout[..10]);
        let output = child.wait_with_output().unwrap();
        assert_quiet(&output, whole.status.code().unwrap(), "ten bytes");
    }
}

#[test]
fn a_hook_keeps_its_exit_code_when_its_output_is_closed() {
    let output = support::hive()
        .args(["hook", "--event", "Stop"])
        .stdin(Stdio::null())
        .stdout(closed())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap();
    assert_quiet(&output, 0, "Stop hook");
}

#[test]
fn a_command_finishes_its_writes_after_an_early_line_could_not_be_printed() {
    let home = tempfile::tempdir().unwrap();
    // Below the disposable home, so no real Hive folder of this computer lies above it.
    let folder = home.path().join("work");
    std::fs::create_dir(&folder).unwrap();
    // `--user-root ~/.hive` of a set-up computer prints a correction notice before any work.
    let config = home.path().join(".hive").join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("user-setup.yml"), "schema_version: 1\n").unwrap();
    let status = support::hive()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(["workspace", "set", "--target"])
        .arg(&folder)
        .arg("direct")
        .arg("--user-root")
        .arg(home.path().join(".hive"))
        .stdout(closed())
        .stderr(closed())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));
    let shown = support::hive()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(["workspace", "show", "--target"])
        .arg(&folder)
        .args(["--output", "json"])
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(shown.contains(r#""choice":"direct""#), "{shown}");
    assert!(home
        .path()
        .join(".hive/config/folder-workspaces.toml")
        .is_file());
}

/// `/dev/full` refuses every write as a full disk does. That is no closed reader.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_stays_reported() {
    let full = || -> Stdio {
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap()
            .into()
    };
    let cases: [(&[&str], i32); 6] = [
        (&["doctor"], 10),
        (&["--help"], 10),
        (&["no-such-command"], 2),
        // A hook's exit code is its answer to the host, so only the report is added.
        (&["hook", "--event", "Stop"], 0),
        (
            &[
                "knowledge",
                "rule-reminder",
                "--host",
                "antigravity",
                "--stdin-json",
            ],
            0,
        ),
        (
            &[
                "run",
                "auto-handoff",
                "hook",
                "--host",
                "antigravity",
                "--event",
                "Stop",
                "--stdin-json",
            ],
            0,
        ),
    ];
    for (arguments, expected) in cases {
        let output = support::hive()
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(full())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
            .wait_with_output()
            .unwrap();
        assert_quiet(&output, expected, &format!("{arguments:?}"));
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            errors.contains("cannot write standard output"),
            "{arguments:?}: {errors}"
        );
    }
}
