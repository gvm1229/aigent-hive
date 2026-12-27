//! A command named at session start runs as printed from a subfolder of the project (OV170-400).
//! Every test uses a temporary home and project; no host, network or real quota.
mod support;

use serde_json::{json, Value};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

const HOSTS: [&str; 3] = ["claude", "codex", "antigravity"];

/// A Git project whose folder names hold spaces, and a folder two levels down in it.
fn project(damaged: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    // macOS names its temporary folder through the link `/var`, which Hive refuses.
    let base =
        tempfile::tempdir_in(hive_core::normalize_platform_root(&std::env::temp_dir())).unwrap();
    let root = base.path().join("my $project");
    let below = root.join("sub folder").join("deeper");
    fs::create_dir_all(&below).unwrap();
    fs::create_dir_all(root.join(damaged).parent().unwrap()).unwrap();
    fs::write(root.join(damaged), "{broken").unwrap();
    let git = Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&root)
        .status()
        .unwrap();
    assert!(git.success());
    (base, root, below)
}

/// What the project sync start hook of `host` shows for a session opened in `folder`.
fn start(host: &str, folder: &Path) -> String {
    let input = if host == "antigravity" {
        json!({"conversationId": "c-1", "workspacePaths": [folder]})
    } else {
        json!({"session_id": "s-1", "cwd": folder, "hook_event_name": "SessionStart",
            "source": "startup"})
    };
    let mut child = support::hive()
        .args(["project", "sync", "--hook", host, "--stdin-json"])
        .env_remove("HIVE_PROJECT_SYNC")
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
    assert!(output.status.success(), "{host}: {output:?}");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    answer["systemMessage"]
        .as_str()
        .or_else(|| answer["injectSteps"][0]["systemMessage"]["systemMessage"].as_str())
        .unwrap_or_else(|| panic!("{host}: nothing shown in {answer}"))
        .to_owned()
}

/// Runs `command` (`hive ...`) as printed, in the shell an agent uses, from `folder`.
fn follow(command: &str, folder: &Path) -> String {
    let mut hive = support::hive();
    hive.current_dir(folder);
    let program = hive.get_program().to_string_lossy().into_owned();
    let arguments = command.strip_prefix("hive ").unwrap();
    let mut shell = if cfg!(windows) {
        let mut shell = Command::new("powershell.exe");
        shell.args(["-NoProfile", "-NonInteractive", "-Command"]);
        shell.arg(format!("& '{}' {arguments}", program.replace('\'', "''")));
        shell
    } else {
        let mut shell = Command::new("sh");
        shell.args(["-c", &format!("\"$0\" {arguments}"), &program]);
        shell
    };
    for (name, value) in hive.get_envs() {
        match value {
            Some(value) => shell.env(name, value),
            None => shell.env_remove(name),
        };
    }
    let output = shell.current_dir(folder).output().unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The command in backticks that starts with `start`.
fn command<'a>(shown: &'a str, start: &str) -> &'a str {
    shown
        .split('`')
        .skip(1)
        .step_by(2)
        .find(|part| part.starts_with(start))
        .unwrap_or_else(|| panic!("no `{start}` command in {shown}"))
}

#[test]
fn the_sync_command_of_a_session_below_the_root_looks_at_the_project() {
    for host in HOSTS {
        let (_base, _root, below) = project(".hive/config/project-base.json");
        let shown = start(host, &below);
        let printed = command(&shown, "hive project sync");
        assert!(!printed.contains(r"\\?\"), "{host}: {printed}");
        let answer = follow(&format!("{printed} --check --output json"), &below);
        // The project's broken record is found; a subfolder has no `.hive/` to read.
        assert!(
            answer.contains("invalid project base")
                && !answer.contains("hive.project-sync-no-hive"),
            "{host}: {printed}\n{answer}"
        );
    }
}

#[test]
fn the_repair_command_of_a_session_below_the_root_is_a_plain_path() {
    for host in HOSTS {
        let (_base, _root, below) = project(".hive/runtime/project-upgrade-journal.json");
        let shown = start(host, &below);
        let printed = command(&shown, "hive project repair");
        assert!(!printed.contains(r"\\?\"), "{host}: {printed}");
        // It reaches the project: with a damaged record the repair goes on to read the project.
        let answer = follow(printed, &below);
        assert!(
            answer.contains("no project file changed"),
            "{host}: {printed}\n{answer}"
        );
    }
}

/// OV170-425: in a folder without `.hive/`, the Codex start hook names a stopped usage monitor
/// like the Claude workspace hook, the only other place that says it there.
#[test]
fn codex_names_a_stopped_monitor_in_a_folder_without_hive() {
    let base =
        tempfile::tempdir_in(hive_core::normalize_platform_root(&std::env::temp_dir())).unwrap();
    let root = hive_core::normalize_platform_root(&base.path().canonicalize().unwrap());
    let (home, folder) = (root.join("home"), root.join("plain"));
    let monitor = home.join(".hive/runtime/usage-monitor");
    fs::create_dir_all(&monitor).unwrap();
    fs::create_dir_all(&folder).unwrap();
    let config = json!({"schema_version": 1, "enabled": true, "version": "0.17.0",
        "executable": base.path().join("hive"), "executable_digest": "none",
        "task_name": "HiveUsageTest", "arguments": ""});
    fs::write(monitor.join("config.json"), config.to_string()).unwrap();
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::write(home.join(".hive/config/user-setup.yml"), "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {}\n").unwrap();
    let shown = |arguments: &[&str]| {
        let mut child = support::hive()
            .args(arguments)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("HIVE_PROJECT_SYNC")
            .current_dir(&folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({"session_id": "s-1", "cwd": &folder,
            "hook_event_name": "SessionStart", "source": "startup"});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let claude = shown(&["workspace", "hook", "session-start", "--stdin-json"]);
    assert!(claude.contains("HiveUsageTest"), "{claude}");
    let codex = shown(&["project", "sync", "--hook", "codex", "--stdin-json"]);
    assert!(codex.contains("HiveUsageTest"), "{codex}");
}
