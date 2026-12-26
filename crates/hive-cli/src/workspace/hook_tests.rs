use super::*;
use crate::workspace::set;
use hive_core::workspace::{FolderChoice, CHOICES_FILE};
use serde_json::json;
use std::process::Command;

const TODAY: &str = "2026-11-29";

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(root.path()).unwrap().join("home");
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::create_dir_all(home.join("Documents")).unwrap();
    fs::write(home.join("notes.md"), "keep").unwrap();
    Fixture { _root: root, home }
}

fn start_input(id: &str, cwd: &Path) -> Value {
    json!({"session_id": id, "cwd": cwd, "hook_event_name": "SessionStart", "source": "startup"})
}

fn write_input(cwd: &Path, tool: &str, path: &str) -> Value {
    let key = if tool == "NotebookEdit" {
        "notebook_path"
    } else {
        "file_path"
    };
    json!({"session_id": "s", "cwd": cwd, "hook_event_name": "PreToolUse",
           "tool_name": tool, "tool_input": {key: path, "content": "x"}})
}

fn stop_input(id: &str, cwd: &Path) -> Value {
    json!({"session_id": id, "cwd": cwd, "hook_event_name": "Stop", "stop_hook_active": false})
}

fn context(output: &Value) -> &str {
    output["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
}

fn record_exists(home: &Path, id: &str) -> bool {
    home.join(record_relative(id)).exists()
}

#[test]
fn home_session_refuses_only_new_items_directly_under_home() {
    let f = fixture();
    let deny = |tool: &str, path: &str| pre_tool(&write_input(&f.home, tool, path), &f.home, TODAY);
    let refused = deny("Write", "report.md").unwrap();
    let output = &refused["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "PreToolUse");
    assert_eq!(output["permissionDecision"], "deny");
    let reason = output["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("hive-workspace"), "{reason}");
    assert!(reason.contains("2026-11-29-report"), "{reason}");
    let absolute = f.home.join("plan.ps1");
    assert!(deny("Write", absolute.to_str().unwrap()).is_some());
    assert!(deny("NotebookEdit", "analysis.ipynb").is_some());
    assert!(deny("Edit", "new-folder/a.md").is_some());
    let workspace = f.home.join("hive-workspace/2026-11-29-x/a.md");
    for allowed in [
        "notes.md",
        ".gitconfig",
        ".claude/settings.json",
        "hive-backups/a.txt",
        "Documents/new.md",
        workspace.to_str().unwrap(),
    ] {
        assert!(deny("Write", allowed).is_none(), "{allowed}");
        assert!(deny("Edit", allowed).is_none(), "{allowed}");
    }
    assert!(deny("Read", "report.md").is_none());
    assert!(deny("Bash", "report.md").is_none());
}

#[test]
fn rule_two_folders_are_never_blocked() {
    let f = fixture();
    let documents = f.home.join("Documents");
    let project = f.home.join("code/app");
    fs::create_dir_all(project.join(".hive")).unwrap();
    set(&documents, &f.home, FolderChoice::Direct).unwrap();
    let direct = pre_tool(&write_input(&documents, "Write", "new.md"), &f.home, TODAY);
    assert!(direct.is_none());
    let hive = pre_tool(&write_input(&project, "Write", "new.md"), &f.home, TODAY);
    assert!(hive.is_none());
    // A rule 2 folder writing into its parent home is not a rule 1 session.
    let up = pre_tool(&write_input(&documents, "Write", "../x.md"), &f.home, TODAY);
    assert!(up.is_none());
}

#[test]
fn session_start_context_follows_each_rule() {
    let f = fixture();
    let home = session_start(&start_input("home", &f.home), &f.home, TODAY).unwrap();
    assert_eq!(home["hookSpecificOutput"]["hookEventName"], "SessionStart");
    assert!(context(&home).contains("rule 1"));
    assert!(context(&home).contains("2026-11-29-<short-name>"));
    assert!(!context(&home).contains("ask the user"));
    assert!(record_exists(&f.home, "home"));

    let documents = f.home.join("Documents");
    let ask = session_start(&start_input("ask", &documents), &f.home, TODAY).unwrap();
    assert!(context(&ask).contains("ask the user once"));
    assert!(context(&ask).contains("hive workspace set --target"));
    assert!(context(&ask).contains("autonomous-workflow"));

    set(&documents, &f.home, FolderChoice::Workspace).unwrap();
    let chosen = session_start(&start_input("chosen", &documents), &f.home, TODAY).unwrap();
    assert!(!context(&chosen).contains("ask the user"));
    assert!(context(&chosen).contains("hive-workspace"));

    for choice in [FolderChoice::Direct, FolderChoice::Project] {
        set(&documents, &f.home, choice).unwrap();
        let id = format!("quiet-{}", choice.as_str());
        assert!(session_start(&start_input(&id, &documents), &f.home, TODAY).is_none());
        assert!(!record_exists(&f.home, &id));
        let blocked = pre_tool(&write_input(&documents, "Write", "a.md"), &f.home, TODAY);
        assert!(blocked.is_none());
    }
}

#[test]
fn hive_project_session_makes_no_workspace_folder() {
    let f = fixture();
    let project = f.home.join("code/app");
    fs::create_dir_all(project.join(".hive")).unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    for folder in [&project, &project.join("src")] {
        assert!(session_start(&start_input("p", folder), &f.home, TODAY).is_none());
    }
    assert!(!record_exists(&f.home, "p"));
    assert!(!project.join(WORKSPACE_DIR).exists());
    assert!(!project.join("src").join(WORKSPACE_DIR).exists());
    assert!(!f.home.join(CHOICES_FILE).exists());
}

#[test]
fn hive_source_session_makes_no_workspace_folder() {
    let f = fixture();
    let source = f.home.join("code/aigent-hive");
    fs::create_dir_all(source.join("crates")).unwrap();
    fs::write(source.join(hive_core::SOURCE_MARKER_FILE), br#"{"schema_version":1,"kind":"aigent-hive-source-workspace","consumer_setup_allowed":false}"#).unwrap();
    for folder in [&source, &source.join("crates")] {
        assert!(session_start(&start_input("s", folder), &f.home, TODAY).is_none());
    }
    assert!(!record_exists(&f.home, "s"));
    assert!(!source.join(WORKSPACE_DIR).exists());
    assert!(!f.home.join(CHOICES_FILE).exists());
}

fn shell_touch(folder: &Path, name: &str) {
    #[cfg(unix)]
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("echo made > '{name}'"))
        .current_dir(folder)
        .status();
    #[cfg(windows)]
    let status = Command::new("cmd")
        .args(["/C", &format!("echo made > {name}")])
        .current_dir(folder)
        .status();
    assert!(status.unwrap().success());
}

#[test]
fn session_end_check_reports_shell_created_items_once() {
    let f = fixture();
    let start = start_input("s1", &f.home);
    session_start(&start, &f.home, TODAY).unwrap();
    assert!(stop(&stop_input("s1", &f.home), &f.home, TODAY).is_none());
    shell_touch(&f.home, "codex-check.log");
    fs::create_dir(f.home.join(".tool-cache")).unwrap();
    fs::create_dir_all(f.home.join("hive-workspace/2026-11-29-x")).unwrap();
    let reported = stop(&stop_input("s1", &f.home), &f.home, TODAY).unwrap();
    assert_eq!(reported["decision"], "block");
    let reason = reported["reason"].as_str().unwrap();
    assert!(reason.contains("codex-check.log"), "{reason}");
    assert!(!reason.contains(".tool-cache"), "{reason}");
    assert!(!reason.contains("2026-11-29-x"), "{reason}");
    assert!(reason.contains("Do not move or delete"), "{reason}");
    // The same item is not reported twice, and a continued stop is never blocked again.
    assert!(stop(&stop_input("s1", &f.home), &f.home, TODAY).is_none());
    shell_touch(&f.home, "second.txt");
    let mut active = stop_input("s1", &f.home);
    active["stop_hook_active"] = json!(true);
    assert!(stop(&active, &f.home, TODAY).is_none());
    let second = stop(&stop_input("s1", &f.home), &f.home, TODAY).unwrap();
    assert!(second["reason"].as_str().unwrap().contains("second.txt"));
    assert!(!second["reason"]
        .as_str()
        .unwrap()
        .contains("codex-check.log"));
    // Nothing was moved, and session end removes the record.
    assert!(f.home.join("codex-check.log").is_file());
    session_end(&start, &f.home);
    assert!(!record_exists(&f.home, "s1"));
    assert!(stop(&stop_input("s1", &f.home), &f.home, TODAY).is_none());
}

#[test]
fn direct_folder_sessions_keep_no_listing() {
    let f = fixture();
    let documents = f.home.join("Documents");
    set(&documents, &f.home, FolderChoice::Direct).unwrap();
    assert!(session_start(&start_input("d", &documents), &f.home, TODAY).is_none());
    assert!(!record_exists(&f.home, "d"));
    shell_touch(&documents, "out.txt");
    assert!(stop(&stop_input("d", &documents), &f.home, TODAY).is_none());
}

#[test]
fn pending_folder_reports_only_after_choosing_workspace() {
    let f = fixture();
    let documents = f.home.join("Documents");
    session_start(&start_input("q", &documents), &f.home, TODAY).unwrap();
    assert!(record_exists(&f.home, "q"));
    shell_touch(&documents, "draft.md");
    assert!(stop(&stop_input("q", &documents), &f.home, TODAY).is_none());
    set(&documents, &f.home, FolderChoice::Workspace).unwrap();
    let reported = stop(&stop_input("q", &documents), &f.home, TODAY).unwrap();
    assert!(reported["reason"].as_str().unwrap().contains("draft.md"));
    // Choosing direct drops the listing.
    session_start(&start_input("r", &documents), &f.home, TODAY).unwrap();
    set(&documents, &f.home, FolderChoice::Direct).unwrap();
    assert!(stop(&stop_input("r", &documents), &f.home, TODAY).is_none());
    assert!(!record_exists(&f.home, "r"));
}

#[test]
fn hook_input_without_a_safe_session_id_keeps_no_record() {
    let f = fixture();
    let input = json!({"session_id": "../escape", "cwd": f.home});
    assert!(session_start(&input, &f.home, TODAY).is_some());
    assert!(!f.home.join(".hive/runtime/escape.json").exists());
    assert!(session_start(&json!({"cwd": "relative"}), &f.home, TODAY).is_none());
}

fn shell_input(cwd: &Path, tool: &str, command: &str) -> Value {
    json!({"session_id": "s", "cwd": cwd, "hook_event_name": "PreToolUse",
           "tool_name": tool, "tool_input": {"command": command}})
}

#[test]
fn home_session_refuses_shell_commands_that_create_items_directly_under_home() {
    let f = fixture();
    let run =
        |tool: &str, command: &str| pre_tool(&shell_input(&f.home, tool, command), &f.home, TODAY);
    let refused = run("Bash", "mkdir report && echo ok").unwrap();
    let reason = refused["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap();
    assert!(reason.contains("`report`"), "{reason}");
    assert!(run("Bash", "echo hi > summary.txt").is_some());
    assert!(run("PowerShell", "New-Item -ItemType File -Path $HOME/plan.ps1").is_some());
    assert!(run("Bash", "git clone https://example.com/team/tool.git").is_some());
    for allowed in [
        "cd Documents && mkdir x",
        "echo more >> notes.md",
        "mkdir -p hive-workspace/2026-11-29-x",
        "mkdir ~/.cache-tool",
        "ls; cat notes.md",
        "cargo test 2>&1",
        // A temporary folder written as a variable is outside home (OV170-316).
        "echo hi > \"$TMPDIR/check.txt\"",
        "echo hi > \"${TMPDIR}/check.txt\"",
        "echo hi > %TEMP%\\check.txt",
    ] {
        assert!(run("Bash", allowed).is_none(), "{allowed}");
    }
    assert!(run("PowerShell", "Set-Content -Path $env:TEMP\\a.txt -Value x").is_none());
    for refused in [
        "echo hi > \"$HOME/newthing\"",
        "echo hi > ~/newthing",
        "echo hi > \"$PWD/newthing\"",
    ] {
        assert!(run("Bash", refused).is_some(), "{refused}");
    }
    let documents = f.home.join("Documents");
    let elsewhere = pre_tool(
        &shell_input(&documents, "Bash", "mkdir report"),
        &f.home,
        TODAY,
    );
    assert!(elsewhere.is_none());
}

#[test]
fn antigravity_hooks_handle_cli_and_ide_tools_with_protojson() {
    let f = fixture();
    let start = json!({
        "conversationId": "conv-1",
        "workspacePaths": [f.home.to_string_lossy()],
        "hookEventName": "SessionStart"
    });
    let out = antigravity_session_start(&start, &f.home, TODAY).expect("session start");
    assert!(out["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap()
        .contains("rule 1"));
    assert!(record_exists(&f.home, "conv-1"));

    let deny_cli = json!({
        "workspacePaths": [f.home.to_string_lossy()],
        "toolCall": {"name": "write_file", "args": {"Path": "draft.md"}}
    });
    let denied = antigravity_pre_tool(&deny_cli, &f.home, TODAY).expect("deny write_file");
    assert_eq!(denied["decision"], "deny");

    let deny_ide = json!({
        "workspacePaths": [f.home.to_string_lossy()],
        "toolCall": {"name": "replace_file_content", "args": {"TargetFile": "draft.md"}}
    });
    let denied_ide =
        antigravity_pre_tool(&deny_ide, &f.home, TODAY).expect("deny replace_file_content");
    assert_eq!(denied_ide["decision"], "deny");

    let deny_cmd = json!({
        "workspacePaths": [f.home.to_string_lossy()],
        "toolCall": {"name": "run_command", "args": {"CommandLine": "mkdir newdir"}}
    });
    let denied_cmd = antigravity_pre_tool(&deny_cmd, &f.home, TODAY).expect("deny run_command");
    assert_eq!(denied_cmd["decision"], "deny");

    let temp_cmd = json!({
        "workspacePaths": [f.home.to_string_lossy()],
        "toolCall": {"name": "run_command", "args": {"CommandLine": "echo x > $TMPDIR/a.txt"}}
    });
    let allowed_cmd = antigravity_pre_tool(&temp_cmd, &f.home, TODAY);
    assert!(allowed_cmd.is_none_or(|output| output["decision"] != "deny"));
}

#[test]
fn rule_one_names_the_chosen_backup_folder_and_keeps_the_default_words() {
    let f = fixture();
    let refuse = || {
        pre_tool(&write_input(&f.home, "Write", "report.md"), &f.home, TODAY).unwrap()
            ["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let default = refuse();
    assert!(
        default.ends_with("dot-prefixed tool settings and `~/hive-backups/` stay allowed."),
        "{default}"
    );
    // A path over 64 bytes is not printed, and the temporary folder of macOS alone is longer.
    let chosen = std::path::PathBuf::from(if cfg!(windows) {
        r"C:\Backups"
    } else {
        "/Backups"
    });
    fs::write(
        f.home.join(".hive/config/user-setup.yml"),
        format!(
            "schema_version: 1\nbackup:\n  location: '{}'\n",
            chosen.display()
        ),
    )
    .unwrap();
    let custom = refuse();
    assert!(
        custom.contains(&format!(
            "`~/hive-backups/` (earlier backups) and the backup folder `{}` stay allowed",
            chosen.display()
        )),
        "{custom}"
    );
}
