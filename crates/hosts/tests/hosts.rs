use std::ffi::OsString;
use std::path::Path;

use hive_hosts::{Event, all, find, install, uninstall};
use serde_json::{Value, json};

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn every_host_answers_every_event_in_its_own_format() {
    let reply = |host: &str, event| parse(&find(host).unwrap().reply(event, "a \"b\"\nc"));
    for host in ["claude", "codex"] {
        let context = &reply(host, Event::SessionStart)["hookSpecificOutput"];
        assert_eq!(context["additionalContext"], "a \"b\"\nc");
        let context = &reply(host, Event::Prompt)["hookSpecificOutput"];
        assert_eq!(context["additionalContext"], "a \"b\"\nc");
        assert_eq!(reply(host, Event::Stop), json!({"decision": "block", "reason": "a \"b\"\nc"}));
        let refusal = &reply(host, Event::PreTool)["hookSpecificOutput"];
        assert_eq!(refusal["permissionDecision"], "deny");
        assert_eq!(refusal["permissionDecisionReason"], "a \"b\"\nc");
    }
    let context = reply("antigravity", Event::SessionStart);
    assert_eq!(context["injectSteps"][0]["systemMessage"]["systemMessage"], "a \"b\"\nc");
    assert_eq!(reply("antigravity", Event::Stop)["decision"], "continue");
    assert_eq!(reply("antigravity", Event::PreTool)["decision"], "deny");
}

#[test]
fn an_agent_is_held_once_per_turn() {
    for (host, field) in [
        ("claude", "stop_hook_active"),
        ("codex", "stop_hook_active"),
        ("antigravity", "continuationActive"),
    ] {
        let host = find(host).unwrap();
        let hold = |active: bool, reason: &str| {
            let input = json!({"session_id": "s", "conversationId": "s", "cwd": "/p", field: active, "terminationReason": reason});
            host.request(Event::Stop, &input.to_string()).unwrap().may_hold
        };
        assert!(hold(false, "NO_TOOL_CALL"));
        assert!(!hold(true, "NO_TOOL_CALL"));
        assert_eq!(hold(false, "ERROR"), host.name != "antigravity");
    }
}

#[test]
fn a_shell_command_is_read_and_other_tools_are_not() {
    for (host, shell, other) in [
        ("claude", "PowerShell", "Write"),
        ("codex", "Bash", "apply_patch"),
        ("antigravity", "run_command", "edit_file"),
    ] {
        let host = find(host).unwrap();
        let command = |tool: &str, command: Value| {
            let input = json!({
                "session_id": "s", "conversationId": "s", "cwd": "/p",
                "tool_name": tool, "tool_input": {"command": command},
                "toolCall": {"name": tool, "args": {"CommandLine": command}},
            });
            host.request(Event::PreTool, &input.to_string()).map(|request| request.command)
        };
        assert_eq!(command(shell, json!("git status")).unwrap().as_deref(), Some("git status"));
        assert_eq!(command(other, json!("x")).unwrap(), None);
        assert!(command(shell, json!(1)).unwrap_err().contains("did not send"));
    }
}

#[test]
fn only_what_the_user_wrote_is_a_prompt() {
    for host in all() {
        let prompt = |text: &str| {
            let input = json!({
                "session_id": "s", "conversationId": "s", "cwd": "/p",
                "prompt": text, "lastUserInput": text,
            });
            host.request(Event::Prompt, &input.to_string()).unwrap().prompt
        };
        assert_eq!(prompt("fix it").as_deref(), Some("fix it"));
        let report = prompt("<task-notification>\ndone");
        assert_eq!(report.is_none(), host.name == "claude");
    }
}

#[test]
fn a_changed_host_format_is_an_error() {
    for host in all() {
        assert!(host.request(Event::SessionStart, "{}").unwrap_err().contains("did not send"));
        assert!(
            host.request(Event::Stop, r#"{"session_id":"s","conversationId":"s","cwd":"/p"}"#)
                .is_err()
        );
        assert!(host.request(Event::Stop, "").is_err());
    }
}

#[test]
fn installing_keeps_the_users_file_and_uninstalling_restores_it() {
    let user = json!({
        "zeta": 1,
        "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}], "Other": []},
        "hive": {"PostToolUse": []},
        "alpha": {"b": 1, "a": 2}
    });
    let before = serde_json::to_string_pretty(&user).unwrap() + "\n";
    for host in all() {
        let once = install(&host, &before, "/opt/hive", false).unwrap();
        assert_ne!(once, before);
        assert_eq!(install(&host, &once, "/opt/hive", false).unwrap(), once);
        assert_eq!(uninstall(&host, &once).unwrap(), before);
    }
}

#[test]
fn an_update_replaces_the_hook_in_place() {
    let host = find("codex").unwrap();
    let mut file = parse(&install(&host, "", "/old/hive", false).unwrap());
    let mine = json!({"hooks": [{"type": "command", "command": "mine"}]});
    file["hooks"]["Stop"].as_array_mut().unwrap().push(mine.clone());
    let file = parse(&install(&host, &file.to_string(), "/new/hive", false).unwrap());
    assert_eq!(file["hooks"]["Stop"][0]["hooks"][0]["command"], "\"/new/hive\" hook codex stop");
    assert_eq!(file["hooks"]["Stop"][1], mine);
}

#[test]
fn commands_fit_the_shell_each_host_uses_on_windows() {
    let program = r"C:\Program Files\hive.exe";
    let stop = |host: &str| {
        let host = find(host).unwrap();
        let file = parse(&install(&host, "", program, true).unwrap());
        file.as_object().unwrap().values().next().unwrap()["Stop"][0].clone()
    };
    let claude = &stop("claude")["hooks"][0];
    assert_eq!(claude["command"], program);
    assert_eq!(claude["args"], json!(["hook", "claude", "stop"]));
    let codex = &stop("codex")["hooks"][0];
    assert_eq!(codex["command"], format!("& \"{program}\" hook codex stop"));
    assert_eq!(stop("antigravity")["command"], format!("\"{program}\" hook antigravity stop"));
}

#[test]
fn a_file_hive_does_not_understand_is_refused() {
    for text in ["// note\n{}", "[]", r#"{"hooks": []}"#, r#"{"hooks": {"Stop": {}}}"#] {
        assert!(install(&find("claude").unwrap(), text, "/opt/hive", false).is_err(), "{text}");
    }
    assert!(install(&find("codex").unwrap(), "", "/opt/$(x)/hive", false).is_err());
}

#[test]
fn an_environment_variable_moves_the_host_folder() {
    let claude = find("claude").unwrap();
    let home = Path::new("/home/me");
    assert_eq!(claude.folder(home, |_| None), home.join(".claude"));
    let moved =
        claude.folder(home, |name| (name == "CLAUDE_CONFIG_DIR").then(|| OsString::from("/x")));
    assert_eq!(claude.hooks_file(&moved), Path::new("/x/settings.json"));
}

#[test]
fn a_status_line_of_the_users_own_is_kept() {
    let claude = find("claude").unwrap();
    let mine = r#"{"statusLine": {"type": "command", "command": "mine"}}"#;
    let installed = install(&claude, mine, "/opt/hive", false).unwrap();
    assert_eq!(parse(&installed)["statusLine"]["command"], "mine");
    assert_eq!(parse(&uninstall(&claude, &installed).unwrap()), parse(mine));
    let installed = install(&claude, "", "/opt/hive", false).unwrap();
    assert_eq!(parse(&installed)["statusLine"]["command"], "\"/opt/hive\" status-line claude");
}

#[test]
fn a_sandbox_that_blocks_hive_is_named_with_its_setting() {
    let folder = Path::new("/home/me/.hive/projects");
    let codex = find("codex").unwrap();
    for blocked in [
        "",
        "sandbox_mode = 'workspace-write'",
        "[sandbox_workspace_write]\nwritable_roots = ['/tmp']",
    ] {
        let error = codex.may_write(blocked, folder).unwrap_err();
        assert!(error.contains("writable_roots") && error.contains("/home/me/.hive/projects"));
    }
    for open in [
        "sandbox_mode = 'danger-full-access'",
        "[sandbox_workspace_write]\nwritable_roots = ['/home/me/.hive']",
    ] {
        codex.may_write(open, folder).unwrap();
    }
    assert!(codex.may_write("not toml", folder).is_err());
    find("claude").unwrap().may_write("", folder).unwrap();
}
