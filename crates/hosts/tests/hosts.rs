use std::ffi::OsString;
use std::path::Path;

use hive_hosts::{Event, Tool, all, find, install, uninstall};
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
fn what_an_agent_is_about_to_do_is_read_from_every_host() {
    let read = |host: &str, tool: &str, input: Value| {
        let message = json!({
            "session_id": "s", "conversationId": "s", "cwd": "/p",
            "tool_name": tool, "tool_input": input, "toolCall": {"name": tool, "args": input},
        });
        find(host).unwrap().request(Event::PreTool, &message.to_string()).map(|r| r.tool)
    };
    let shell = Ok(Some(Tool::Shell("git status".into(), None)));
    assert_eq!(read("claude", "PowerShell", json!({"command": "git status"})), shell);
    assert_eq!(read("codex", "Bash", json!({"command": "git status"})), shell);
    assert_eq!(read("antigravity", "run_command", json!({"CommandLine": "git status"})), shell);
    assert!(read("claude", "Bash", json!({})).unwrap_err().contains("did not send"));

    let edit = |path: &str| Ok(Some(Tool::Edit(vec![(path.into(), false)])));
    assert_eq!(read("claude", "Write", json!({"file_path": "/p/a"})), edit("/p/a"));
    assert_eq!(read("claude", "NotebookEdit", json!({"notebook_path": "/p/b"})), edit("/p/b"));
    assert_eq!(read("antigravity", "edit_file", json!({"Path": "/p/c"})), edit("/p/c"));
    let patch =
        "*** Begin Patch\n*** Update File: a.rs\n-x\n+y\n*** Delete File: b c.rs\n*** End Patch";
    let files = vec![("a.rs".into(), false), ("b c.rs".into(), true)];
    assert_eq!(
        read("codex", "apply_patch", json!({"command": patch})),
        Ok(Some(Tool::Edit(files)))
    );

    assert_eq!(read("codex", "spawn_agent", json!({})), Ok(Some(Tool::Spawn)));
    assert!(matches!(read("claude", "AskUserQuestion", json!({})), Ok(Some(Tool::Ask(_)))));
    assert_eq!(read("claude", "Read", json!({"file_path": "/p/a"})), Ok(None));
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
        if host.name == "claude" {
            let note = "<system-reminder>\nnews\n</system-reminder>";
            let both = prompt(&format!("{note}\nfix it {note}")).unwrap();
            assert_eq!(both.trim(), "fix it");
            assert_eq!(prompt(&format!("{note}\n<side-sessions-event>x")), None);
            let open = "why is <system-reminder> here?";
            assert_eq!(prompt(open).as_deref(), Some(open));
        }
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

#[test]
fn limits_are_found_wherever_a_host_puts_them() {
    let host = find("antigravity").unwrap();
    let time = "2027-01-02T00:00:00Z";
    let map = json!({"quota": {"gemini-weekly": {"remaining_fraction": 0.25, "reset_time": time}}});
    let list = json!([{"id": "gemini-5h", "remainingFraction": 1, "resetTime": time}, {"id": "x"}]);
    for (message, name, used) in [(map, "gemini-weekly", 75.0), (list, "gemini-5h", 0.0)] {
        let found = host.usage(&message);
        assert_eq!((found.len(), found[0].name.as_str(), found[0].used), (1, name, used));
        assert_eq!(found[0].resets_at, 1_798_848_000);
    }
}
