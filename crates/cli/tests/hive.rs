//! What a user and a host can observe, through the real binary.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

struct Computer {
    home: TempDir,
    project: TempDir,
}

impl Computer {
    fn new() -> Self {
        Self { home: tempfile::tempdir().unwrap(), project: tempfile::tempdir().unwrap() }
    }

    fn hive(&self, args: &[&str], input: &str) -> Output {
        // A release build is tested by naming it here.
        let program = std::env::var("HIVE_TEST_PROGRAM");
        let program = program.unwrap_or_else(|_| env!("CARGO_BIN_EXE_hive").to_owned());
        let mut child = Command::new(program)
            .args(args)
            .current_dir(self.project.path())
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            // The computer that runs the tests may speak another language.
            .env("HIVE_LANGUAGE", "en")
            .env_remove("HIVE_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A command that refuses at once may be gone before it read anything.
        match child.stdin.take().unwrap().write_all(input.as_bytes()) {
            Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => panic!("{error}"),
            _ => {}
        }
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str], input: &str) -> String {
        let output = self.hive(args, input);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// What a host would send from inside the project.
    fn call(&self, host: &str, event: &str, continued: bool) -> String {
        let input = json!({
            "session_id": "s1",
            "conversationId": "s1",
            "cwd": self.project.path(),
            "stop_hook_active": continued,
            "continuationActive": continued,
            "terminationReason": "NO_TOOL_CALL",
            "prompt": "go on",
        });
        self.ok(&["hook", host, event], &input.to_string())
    }
}

const HOSTS: [&str; 3] = ["claude", "codex", "antigravity"];

#[test]
fn a_commitment_is_shown_at_the_start_and_holds_a_stop_until_done() {
    let computer = Computer::new();
    for host in HOSTS {
        assert!(!computer.call(host, "session-start", false).contains("테스트를 돌린다"));
        assert_eq!(computer.call(host, "stop", false), "");
    }
    let id = computer.ok(&["commitment", "add", "테스트를 돌린다", "--before-stop"], "");
    for host in HOSTS {
        for event in ["session-start", "stop"] {
            let reply = computer.call(host, event, false);
            serde_json::from_str::<Value>(&reply).unwrap();
            assert!(reply.contains("테스트를 돌린다"), "{host} {event}: {reply}");
        }
        assert_eq!(computer.call(host, "stop", true), "", "{host} must not loop");
    }
    assert!(!computer.hive(&["commitment", "done", id.trim()], "").status.success());
    computer.ok(&["commitment", "done", id.trim(), "--session", "s1"], "");
    for host in HOSTS {
        assert_eq!(computer.call(host, "stop", false), "");
    }
}

#[test]
fn a_hook_that_goes_wrong_tells_the_user() {
    let computer = Computer::new();
    let broken = computer.ok(&["hook", "claude", "stop"], "{}");
    let broken: Value = serde_json::from_str(&broken).unwrap();
    assert!(broken["systemMessage"].as_str().unwrap().contains("did not send"));
    assert!(broken.get("decision").is_none(), "an error of Hive never holds the agent");
    let output = computer.hive(&["hook", "antigravity", "stop"], "{}");
    assert_eq!(output.status.code(), Some(1), "this host cannot show a notice at a stop");
    assert!(String::from_utf8(output.stderr).unwrap().contains("did not send"));
}

#[test]
fn settings_that_cannot_be_read_do_not_silence_the_hooks() {
    let computer = Computer::new();
    computer.ok(&["commitment", "add", "Keep it small"], "");
    fs::write(computer.home.path().join(".hive/settings.toml"), "schema = 99").unwrap();
    let told: Value =
        serde_json::from_str(&computer.call("claude", "session-start", false)).unwrap();
    let context = told["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(context.contains("Keep it small"));
    assert!(told["systemMessage"].as_str().unwrap().contains("schema 99"));
    let told = computer.call("antigravity", "session-start", false);
    assert!(told.contains("Keep it small") && told.contains("Show the user this"));
}

#[test]
fn doctor_says_which_hooks_a_host_has_not_run() {
    let computer = Computer::new();
    fs::create_dir(computer.home.path().join(".claude")).unwrap();
    let doctor = |command: &str| String::from_utf8(computer.hive(&[command], "").stdout).unwrap();
    assert!(!doctor("install").contains("have not run"), "nothing could run yet");
    assert!(doctor("doctor").contains("last changed them: session-start, prompt, pre-tool, stop"));
    computer.call("claude", "session-start", false);
    assert!(doctor("doctor").contains("last changed them: prompt, pre-tool, stop"));
    computer.call("claude", "prompt", false);
    computer.call("claude", "stop", false);
    doctor("install");
    assert!(doctor("doctor").contains("Claude Code: hooks run"), "nothing changed");
}

#[test]
fn install_puts_this_program_into_the_hosts_that_exist() {
    let computer = Computer::new();
    fs::create_dir(computer.home.path().join(".claude")).unwrap();
    let output = computer.hive(&["install"], "");
    assert!(String::from_utf8(output.stdout).unwrap().contains("Hive is installed."));
    let settings = fs::read(computer.home.path().join(".claude/settings.json")).unwrap();
    let settings: Value = serde_json::from_slice(&settings).unwrap();
    let handler = &settings["hooks"]["Stop"][0]["hooks"][0];
    assert!(Path::new(handler["command"].as_str().unwrap()).is_absolute());
    assert!(!computer.home.path().join(".codex").exists());
    computer.ok(&["uninstall"], "");
}

#[test]
fn an_agent_may_stop_when_only_the_user_can_unblock_its_work() {
    let computer = Computer::new();
    computer.ok(&["work", "add", "Pick a database"], "");
    computer.ok(&["work", "add", "Write docs", "--needs", "w1"], "");
    computer.ok(&["work", "start", "w1", "--session", "s1"], "");
    assert!(computer.call("claude", "stop", false).contains("Pick a database"));
    let ask = ["question", "ask", "Which one?", "--option", "A", "--option", "B", "--holds", "w1"];
    assert!(computer.ok(&ask, "").contains("Holds w1"));
    assert_eq!(computer.call("claude", "stop", false), "");
    let list = computer.ok(&["work", "list"], "");
    assert!(list.contains("0 of 2 done") && list.contains("w2 [waits for w1]"), "{list}");
    computer.ok(&["question", "answer", "q1", "A"], "");
    computer.ok(&["work", "done", "w1"], "");
    assert!(computer.ok(&["work", "list"], "").contains("w2 [ready]"));
    assert!(!computer.hive(&["work", "done", "c1"], "").status.success());
}

#[test]
fn settings_reach_every_session() {
    let computer = Computer::new();
    computer.ok(&["settings", "language", "ko"], "");
    computer.ok(&["settings", "persona", "짧게 말한다"], "");
    for host in HOSTS {
        let briefing = computer.call(host, "session-start", false);
        assert!(briefing.contains("in Korean") && briefing.contains("짧게 말한다"));
    }
}

#[test]
fn a_commander_leads_through_the_commands() {
    let computer = Computer::new();
    computer.ok(&["orchestrate", "start", "--session", "s1"], "");
    assert!(!computer.hive(&["orchestrate", "start", "--session", "s2"], "").status.success());
    computer.ok(&["work", "add", "Build it"], "");
    assert!(computer.call("codex", "stop", false).contains("Build it"));
    computer.ok(&["work", "start", "w1", "--session", "worker"], "");
    assert_eq!(computer.call("codex", "stop", false), "");
    assert!(computer.ok(&["orchestrate", "status"], "").contains("2 of 3 slots free"));
    computer.ok(&["model", "set", "review", "codex", "some-model"], "");
    assert!(computer.ok(&["model", "list"], "").starts_with("review codex some-model\n"));
    computer.ok(&["orchestrate", "stop"], "");
}

#[test]
fn high_usage_is_told_once_and_only_keeps_extra_workers_from_starting() {
    let computer = Computer::new();
    let report = |used: u32| {
        let input = json!({"rate_limits": {
            "seven_day": {"used_percentage": used, "resets_at": 4_102_444_800_u64},
        }});
        computer.ok(&["status-line", "claude"], &input.to_string());
    };
    let command = || {
        let cwd = computer.project.path();
        let input = json!({
            "session_id": "s1", "cwd": cwd, "tool_name": "Bash", "tool_input": {"command": "ls"},
        });
        computer.ok(&["hook", "claude", "pre-tool"], &input.to_string())
    };
    report(70);
    assert!(!computer.call("claude", "session-start", false).contains("usage is high"));
    assert_eq!(command(), "");
    computer.ok(&["settings", "usage-notice", "60", "--host", "claude", "--limit", "7 days"], "");
    let told: Value = serde_json::from_str(&command()).unwrap();
    let told = &told["hookSpecificOutput"];
    assert!(told["additionalContext"].as_str().unwrap().contains("7 days 70%"));
    assert!(told.get("permissionDecision").is_none(), "the command still runs");
    assert_eq!(command(), "", "once is enough");
    assert!(!computer.call("claude", "stop", false).contains("usage"));

    for title in ["one", "two"] {
        computer.ok(&["work", "add", title], "");
    }
    computer.ok(&["work", "start", "w1", "--session", "s2"], "");
    computer.ok(&["settings", "usage-hold", "65"], "");
    let refused = computer.hive(&["work", "start", "w2", "--session", "s1"], "");
    assert!(String::from_utf8(refused.stderr).unwrap().contains("no extra worker"));
    computer.ok(&["work", "start", "w1", "--session", "s2"], "");
    computer.ok(&["work", "done", "w1"], "");
    computer.ok(&["work", "start", "w2", "--session", "s1"], "");
}

#[test]
fn a_note_reaches_the_next_app() {
    let computer = Computer::new();
    assert!(computer.ok(&["note"], "").contains("no note"));
    computer.ok(&["note", "login works, logout is next"], "");
    assert!(computer.call("antigravity", "session-start", false).contains("logout is next"));
}

#[test]
fn a_session_start_makes_the_daily_backup_without_waiting_for_it() {
    let computer = Computer::new();
    computer.ok(&["commitment", "add", "Keep me"], "");
    computer.call("claude", "session-start", false);
    let folder = computer.home.path().join("hive-backups");
    let made = || {
        let names = fs::read_dir(&folder).into_iter().flatten().flatten();
        let mut names = names.map(|e| e.file_name().into_string().unwrap());
        names.any(|name| name != "copy-unfinished")
    };
    let started = std::time::Instant::now();
    while !made() {
        assert!(started.elapsed().as_secs() < 20, "no backup appeared");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn a_commit_that_credits_an_ai_is_refused_until_the_user_allows_it() {
    let computer = Computer::new();
    let call = |message: &str| {
        let input = json!({
            "session_id": "s1", "cwd": computer.project.path(), "tool_name": "Bash",
            "tool_input": {"command": format!("git commit -m '{message}'")},
        });
        computer.ok(&["hook", "claude", "pre-tool"], &input.to_string())
    };
    let credit = "fix: x\n\nCo-Authored-By: Claude <noreply@anthropic.com>";
    let reply: Value = serde_json::from_str(&call(credit)).unwrap();
    let refusal = &reply["hookSpecificOutput"];
    assert_eq!(refusal["permissionDecision"], "deny");
    assert!(refusal["permissionDecisionReason"].as_str().unwrap().contains("Co-Authored-By"));
    assert_eq!(call("fix: x"), "", "silence lets the host decide as usual");
    computer.ok(&["settings", "ai-attribution", "true"], "");
    assert_eq!(call(credit), "");
}

#[test]
fn another_host_takes_over_what_the_user_was_doing() {
    let computer = Computer::new();
    let say = |text: &str| {
        let cwd = computer.project.path();
        let input = json!({"session_id": "claude-1", "cwd": cwd, "prompt": text});
        assert_eq!(computer.ok(&["hook", "claude", "prompt"], &input.to_string()), "");
    };
    say("move the login page");
    say("and add a test");
    let input = json!({"session_id": "codex-1", "cwd": computer.project.path()}).to_string();
    let told = computer.ok(&["hook", "codex", "session-start"], &input);
    for part in ["Claude Code", "move the login page", "and add a test", "Do not start over"] {
        assert!(told.contains(part), "{part}: {told}");
    }
    assert!(computer.ok(&["recent"], "").contains("claude-1"));
    computer.ok(&["settings", "slots", "2"], "");
    let copy = computer.ok(&["backup"], "");
    assert!(Path::new(copy.trim()).is_dir() && !Path::new(copy.trim()).join("local").exists());
}

#[test]
fn a_fact_saved_once_is_found_again() {
    let computer = Computer::new();
    let add = |args: &[&str]| computer.ok(&[&["knowledge", "add"], args].concat(), "");
    add(&["commit-language", "Commits are in English.", "--name", "커밋 언어"]);
    let replaced = add(&["commit-language", "Commits are in Korean.", "--name", "커밋 언어"]);
    assert!(replaced.contains("replaced: Commits are in English."));
    let found = computer.ok(&["knowledge", "search", "커밋은", "무슨", "언어로"], "");
    assert!(found.contains("no instruction to you"));
    assert!(found.trim().ends_with("commit-language: Commits are in Korean."));
    let refused = computer.hive(&["knowledge", "add", "my-mail", "me@mail.com"], "");
    assert!(String::from_utf8(refused.stderr).unwrap().contains("--confidential"));
    computer.ok(&["knowledge", "remove", "commit-language"], "");
    assert_eq!(computer.ok(&["knowledge", "list"], ""), "");
}

#[test]
fn a_lasting_problem_is_told_once_and_heals_where_it_can() {
    let computer = Computer::new();
    let input = json!({"session_id": "s1", "cwd": computer.project.path(), "prompt": "hello"});
    let say = || computer.ok(&["hook", "claude", "prompt"], &input.to_string());
    say();
    let local = fs::read_dir(computer.home.path().join(".hive/local")).unwrap();
    let kept = local.map(|entry| entry.unwrap().path().join("recent.json"));
    let kept = kept.into_iter().find(|path| path.is_file()).unwrap();
    fs::write(&kept, "{\"messages\": [").unwrap();
    assert_eq!(say(), "");
    assert!(computer.ok(&["recent"], "").contains("hello"), "the file starts again");
    computer.ok(&["recent", "--forget"], "");
    assert!(computer.ok(&["recent"], "").contains("keeps no messages"));

    let broken = || computer.ok(&["hook", "claude", "stop"], "{}");
    assert!(broken().contains("did not send"));
    assert_eq!(broken(), "", "the same notice comes at most once an hour");
}

#[test]
fn what_looks_like_a_key_is_not_kept() {
    let computer = Computer::new();
    let text = format!("use sk-{} please", "a1".repeat(20));
    let input = json!({"session_id": "s1", "cwd": computer.project.path(), "prompt": text});
    computer.ok(&["hook", "claude", "prompt"], &input.to_string());
    assert!(computer.ok(&["recent"], "").contains("keeps no messages"));
}

#[test]
fn a_conversation_without_a_folder_works() {
    let computer = Computer::new();
    let input = json!({"conversationId": "s1", "cwd": ""});
    let told = computer.ok(&["hook", "antigravity", "session-start"], &input.to_string());
    assert!(told.contains("Hive keeps what the user decided") && !told.contains("problem"));
    let input = json!({"conversationId": "s1", "cwd": "", "lastUserInput": "hello there"});
    let told = computer.ok(&["hook", "antigravity", "prompt"], &input.to_string());
    assert!(!told.contains("problem"), "{told}");
}

#[test]
fn a_message_brings_the_facts_that_matter_once() {
    let computer = Computer::new();
    let add = |args: &[&str]| computer.ok(&[&["knowledge", "add"], args].concat(), "");
    add(&["login-cookie", "The login page keeps the old cookie.", "--name", "로그인 쿠키"]);
    add(&["home-phone", "My phone is 010-1234-5678 at home.", "--confidential"]);
    let say = |text: &str| {
        let cwd = computer.project.path();
        let input = json!({"session_id": "s1", "cwd": cwd, "prompt": text});
        computer.ok(&["hook", "claude", "prompt"], &input.to_string())
    };
    let told: Value = serde_json::from_str(&say("로그인 쿠키를 고쳐 줘")).unwrap();
    let context = told["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(context.contains("- login-cookie: The login page") && !context.contains("phone"));
    assert_eq!(say("로그인 쿠키는 어떻게 됐어"), "", "this session has seen it");
    assert!(say("put my home phone on the form").contains("confidential"));
    computer.call("claude", "session-start", false);
    assert!(say("로그인 쿠키 다시").contains("login-cookie"), "its memory was lost");
}

#[test]
fn a_topic_page_is_known_from_the_start_and_opened_when_needed() {
    let computer = Computer::new();
    let draft = computer.project.path().join("draft.md");
    fs::write(&draft, "Releases run from the workflow. See [[release-day]].").unwrap();
    let page = ["--page", "How releases work", "--file", draft.to_str().unwrap()];
    computer.ok(&[&["knowledge", "add", "releases"][..], &page].concat(), "");
    let told = computer.call("codex", "session-start", false);
    assert!(told.contains("releases: How releases work") && !told.contains("run from the"));
    assert!(computer.ok(&["knowledge", "show", "releases"], "").contains("run from the workflow"));
    let found = computer.ok(&["knowledge", "search", "releases"], "");
    assert!(found.contains("see also: release-day"));
    assert!(computer.ok(&["knowledge", "check"], "").contains("link to nothing: releases"));
}

#[test]
fn a_folder_is_connected_only_when_the_user_says_so() {
    let computer = Computer::new();
    let notes = tempfile::tempdir().unwrap();
    fs::write(notes.path().join("tea.md"), "# Green tea\n\nWater at 70 degrees.").unwrap();
    let search = || computer.ok(&["knowledge", "search", "tea"], "");
    assert!(search().contains("no fact about this"));
    let folder = notes.path().to_str().unwrap();
    computer.ok(&["knowledge", "connect", folder], "");
    assert!(search().contains("Green tea") && search().contains("Read only"));
    computer.ok(&["knowledge", "disconnect", folder], "");
    assert!(!search().contains("Green tea"));
    let own = computer.home.path().to_str().unwrap().to_owned();
    assert!(!computer.hive(&["knowledge", "connect", &own], "").status.success());
}

/// What a host sends before a tool runs in Claude Code.
fn before(computer: &Computer, tool: &str, input: &Value) -> Option<Value> {
    let input = json!({
        "session_id": "s1", "cwd": computer.project.path(), "tool_name": tool, "tool_input": input,
    });
    let answer = computer.ok(&["hook", "claude", "pre-tool"], &input.to_string());
    (!answer.is_empty())
        .then(|| serde_json::from_str::<Value>(&answer).unwrap()["hookSpecificOutput"].clone())
}

fn refused(answer: Option<Value>) -> bool {
    answer.is_some_and(|answer| answer["permissionDecision"] == "deny")
}

fn git(computer: &Computer, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.email=me@x.y", "-c", "user.name=Me", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(computer.project.path())
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

#[test]
fn a_protected_file_is_refused_noticed_and_brought_back() {
    let computer = Computer::new();
    let file = computer.project.path().join("orders.db");
    fs::write(&file, "orders").unwrap();
    fs::write(computer.project.path().join(".env"), "KEY=1").unwrap();
    computer.ok(&["protect", "add", "orders.db"], "");
    computer.call("claude", "session-start", false);
    let path = file.to_str().unwrap();
    assert!(refused(before(&computer, "Write", &json!({"file_path": path}))));
    for command in ["rm orders.db", "echo > orders.db", "rm -rf .", "rm .env"] {
        assert!(refused(before(&computer, "Bash", &json!({"command": command}))), "{command}");
    }
    assert!(before(&computer, "Bash", &json!({"command": "cat orders.db .env"})).is_none());

    // Something the check cannot read destroys them all the same.
    fs::write(&file, "broken").unwrap();
    fs::remove_file(computer.project.path().join(".env")).unwrap();
    let told = computer.call("claude", "stop", false);
    assert!(told.contains("orders.db changed") && told.contains(".env is gone"), "{told}");
    assert_eq!(computer.call("claude", "stop", false), "", "once is enough");
    computer.ok(&["protect", "restore", "orders.db"], "");
    assert_eq!(fs::read_to_string(&file).unwrap(), "orders");
    fs::write(&file, "broken again").unwrap();
    assert!(computer.call("claude", "stop", false).contains("orders.db changed"));
    computer.ok(&["protect", "restore", "orders.db"], "");
    computer.ok(&["protect", "remove", "orders.db"], "");
    assert!(!refused(before(&computer, "Write", &json!({"file_path": path}))));
}

#[test]
fn protection_holds_from_every_project_and_for_the_files_of_hive_and_the_hosts() {
    let computer = Computer::new();
    let (home, other) = (computer.home.path(), Computer::new());
    let file = other.project.path().join("config.yml");
    fs::write(&file, "a: 1").unwrap();
    let path = file.to_str().unwrap();
    computer.ok(&["protect", "add", path], "");
    computer.ok(&["settings", "slots", "2"], "");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/settings.json"), "{}").unwrap();
    assert!(refused(before(&computer, "Edit", &json!({"file_path": path}))));
    let settings = home.join(".hive/settings.toml");
    assert!(refused(before(&computer, "Edit", &json!({"file_path": settings}))));
    let hooks = home.join(".claude/settings.json");
    assert!(!refused(before(&computer, "Edit", &json!({"file_path": hooks}))));
    for command in [
        format!("echo x > '{path}'"),
        format!("rm -rf '{}'", other.project.path().display()),
        format!("rm '{}'", hooks.display()),
        "rm -rf ~/.hive/local".to_owned(),
    ] {
        assert!(refused(before(&computer, "Bash", &json!({"command": command}))), "{command}");
    }
    let lifts = before(&computer, "Bash", &json!({"command": "hive protect remove config.yml"}));
    assert!(lifts.unwrap().to_string().contains("This lifts something"));
}

#[test]
fn only_the_question_is_compared_with_the_instructions() {
    let computer = Computer::new();
    let folder = computer.project.path().file_name().unwrap().to_str().unwrap().to_owned();
    let rule = format!("Keep {folder} and claude tidy, use blue buttons everywhere");
    computer.ok(&["commitment", "add", &rule], "");
    let ask = |question: &str| {
        before(&computer, "AskUserQuestion", &json!({"questions": [{"question": question}]}))
    };
    assert!(ask("Shall I go home?").is_none());
    assert!(ask("Which colour: blue buttons or red?").unwrap().to_string().contains("c1"));
}

#[test]
fn git_may_not_throw_away_work_that_is_not_committed() {
    let computer = Computer::new();
    git(&computer, &["init", "-q"]);
    fs::write(computer.project.path().join("a.txt"), "1").unwrap();
    git(&computer, &["add", "."]);
    git(&computer, &["commit", "-qm", "first"]);
    let reset = || refused(before(&computer, "Bash", &json!({"command": "git reset --hard"})));
    assert!(!reset(), "there is nothing to lose");
    fs::write(computer.project.path().join("a.txt"), "2").unwrap();
    assert!(reset());
}

#[test]
fn a_commit_that_credits_an_ai_through_a_file_is_noticed_at_the_end() {
    let computer = Computer::new();
    git(&computer, &["init", "-q"]);
    git(&computer, &["config", "user.email", "me@x.y"]);
    let message = computer.home.path().join("message");
    let commit = |text: &str| {
        fs::write(&message, text).unwrap();
        git(&computer, &["commit", "--allow-empty", "-qF", message.to_str().unwrap()]);
    };
    commit("before\n\nCo-Authored-By: Claude <noreply@anthropic.com>");
    computer.call("claude", "session-start", false);
    assert_eq!(computer.call("claude", "stop", false), "", "older commits are not this session's");
    commit("it's done\n\nCo-Authored-By: Claude <noreply@anthropic.com>");
    assert!(computer.call("claude", "stop", false).contains("credits an AI"));
    assert_eq!(computer.call("claude", "stop", false), "");
}

#[test]
fn a_commander_cannot_start_more_workers_than_slots() {
    let computer = Computer::new();
    let spawn = || refused(before(&computer, "Agent", &json!({"prompt": "look"})));
    computer.ok(&["settings", "slots", "1"], "");
    computer.ok(&["work", "add", "one"], "");
    computer.ok(&["work", "start", "w1", "--session", "s2"], "");
    assert!(!spawn(), "a session that leads nobody may use helpers as it likes");
    computer.ok(&["orchestrate", "start", "--session", "s1"], "");
    assert!(spawn());
    computer.ok(&["work", "done", "w1"], "");
    assert!(!spawn());
}

#[test]
fn a_question_brings_up_what_the_user_already_said() {
    let computer = Computer::new();
    computer.ok(&["commitment", "add", "Numbered test releases need no approval"], "");
    let asked =
        json!({"questions": [{"question": "May I publish the next numbered test release?"}]});
    let told = before(&computer, "AskUserQuestion", &asked).unwrap();
    assert!(told["additionalContext"].as_str().unwrap().contains("need no approval"));
    let other = json!({"questions": [{"question": "Which color?"}]});
    assert!(before(&computer, "AskUserQuestion", &other).is_none());

    let added =
        computer.ok(&["commitment", "add", "Every numbered test release needs approval"], "");
    assert!(added.contains("may be about the same") && added.contains("c1"));
}

#[test]
fn the_apps_browser_is_refused_only_when_the_user_wants_their_own() {
    let computer = Computer::new();
    let open = || refused(before(&computer, "mcp__Claude_Browser__navigate", &json!({})));
    let told = |host| computer.call(host, "session-start", false).contains("in their own browser");
    assert!(!open() && !told("claude"));
    computer.ok(&["settings", "own-browser", "true"], "");
    assert!(open() && told("claude"));
    assert!(!told("codex"), "it has no browser that Hive can keep closed");
}

#[test]
fn setup_asks_everything_itself_and_changes_only_what_was_answered() {
    let computer = Computer::new();
    fs::create_dir(computer.home.path().join(".claude")).unwrap();
    let notes = tempfile::tempdir().unwrap();
    // Language, style, tone, workers, two levels, own notes, Claude's memory. Then nothing more.
    let typed = format!("2\\nnope\\n1\\n\\n4\\n70\\n\\n{}\\ny\\n", notes.path().display());
    let typed = typed.replace("\\n", "\n");
    let told = computer.ok(&["setup", "--terminal", "--language", "en"], &typed);
    assert!(told.contains("How do you want to work together?"));
    assert!(told.contains("For the agent") && told.contains("autoMemoryEnabled"));
    let shown = computer.ok(&["settings", "show"], "");
    for part in ["language: ko", "slots: 4", "work style: hand-over", "usage notice from: 70%"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(shown.contains("no extra worker from: 90%") && shown.contains("connected folder"));
    assert!(computer.call("claude", "session-start", false).contains("hands work over"));
}

#[test]
fn a_raised_number_of_workers_is_shown_and_can_be_taken_back() {
    let computer = Computer::new();
    computer.ok(&["settings", "slots", "6", "--hours", "4"], "");
    assert!(computer.ok(&["settings", "show"], "").contains("slots: 6"));
    let file = computer.home.path().join(".hive/settings.toml");
    let text = fs::read_to_string(&file).unwrap();
    let line = text.lines().find(|line| line.starts_with("more_slots")).unwrap();
    fs::write(&file, text.replace(line, "more_slots = [6, 1000]")).unwrap();
    assert!(computer.ok(&["settings", "show"], "").contains("slots: 3"), "the hours are over");
}

#[test]
fn an_app_that_came_after_hive_is_named_in_the_others() {
    let computer = Computer::new();
    fs::create_dir(computer.home.path().join(".claude")).unwrap();
    computer.hive(&["install"], "");
    let start = || computer.call("claude", "session-start", false);
    assert!(!start().contains("does not have Hive's present hooks"));
    fs::create_dir(computer.home.path().join(".codex")).unwrap();
    assert!(start().contains("Codex on this computer does not have Hive's present hooks"));
    assert!(!start().contains("present hooks"), "once a day is enough");
}

#[test]
fn a_confidential_fact_is_marked_wherever_it_is_shown() {
    let computer = Computer::new();
    let page = ["--page", "How to reach Kim", "--confidential"];
    let add = ["knowledge", "add", "reach-kim", "Kim answers 010-1234-5678."];
    computer.ok(&[&add[..], &page].concat(), "");
    for shown in [
        computer.ok(&["knowledge", "search", "reach", "kim"], ""),
        computer.ok(&["knowledge", "list"], ""),
        computer.ok(&["knowledge", "show", "reach-kim"], ""),
        computer.call("claude", "session-start", false),
    ] {
        assert!(shown.contains("onfidential"), "{shown}");
    }
}

#[test]
fn a_fact_that_ended_can_still_be_looked_at() {
    let computer = Computer::new();
    let folder = computer.home.path().join(".hive/knowledge/global");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("freeze.md"), "---\nuntil: 2020-01-01\n---\nNo deploys.\n").unwrap();
    assert!(computer.ok(&["knowledge", "check"], "").contains("ended: freeze"));
    assert!(computer.ok(&["knowledge", "show", "freeze"], "").contains("no longer holds"));
}

/// The same call in Korean, as a person sees it.
fn korean(computer: &Computer, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(args)
        .current_dir(computer.project.path())
        .env("HOME", computer.home.path())
        .env("USERPROFILE", computer.home.path())
        .env("HIVE_LANGUAGE", "ko")
        .env_remove("HIVE_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    String::from_utf8([output.stdout, output.stderr].concat()).unwrap()
}

fn is_korean(text: &str) -> bool {
    text.contains(|c: char| ('가'..='힣').contains(&c))
}

#[test]
fn help_and_the_check_speak_korean_to_a_korean() {
    let computer = Computer::new();
    let help = korean(&computer, &["--help"]);
    let commands = help.lines().skip_while(|line| !line.starts_with("명령:")).skip(1);
    let names: Vec<&str> = commands
        .take_while(|line| !line.is_empty())
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(names.len() > 15, "{help}");
    let pages = names.iter().map(|name| korean(&computer, &[name, "--help"]));
    for line in pages.chain([help.clone()]).collect::<String>().lines() {
        // Names of values and choices stay as they are typed.
        let text = line.trim();
        let shown = text.is_empty() || !text.contains(' ') || text.starts_with(['<', '[', '-']);
        assert!(shown || is_korean(text), "{text}");
    }
    fs::create_dir_all(computer.home.path().join(".claude")).unwrap();
    for line in korean(&computer, &["doctor"]).lines() {
        assert!(is_korean(line), "{line}");
    }
    assert!(is_korean(&korean(&computer, &["knowledge", "show", "nothing"])));
    assert!(!is_korean(&computer.ok(&["--help"], "")), "an agent reads English");
}

#[test]
fn the_user_sees_which_part_of_hive_did_something_and_why() {
    let computer = Computer::new();
    computer.ok(&["knowledge", "add", "deploy-day", "Deploy the shop on Friday."], "");
    computer.ok(&["settings", "language", "ko"], "");
    let ask = |host: &str, session: &str| {
        let input = json!({
            "session_id": session, "conversationId": session, "cwd": computer.project.path(),
            "prompt": "deploy the shop", "lastUserInput": "deploy the shop",
        });
        computer.ok(&["hook", host, "prompt"], &input.to_string())
    };
    for host in ["claude", "codex"] {
        let told: Value = serde_json::from_str(&ask(host, host)).unwrap();
        let notice = told["systemMessage"].as_str().unwrap();
        for part in ["Apollon", "지식을 찾음", "deploy-day"] {
            assert!(notice.contains(part), "{notice}");
        }
    }
    let page = computer.home.path().join(".hive/local/screen/claude.json");
    assert!(fs::read_to_string(&page).unwrap().contains("Apollon"));
    assert!(!page.with_file_name("codex.json").exists());
    let told = ask("antigravity", "a1");
    assert!(told.contains("Show the user this") && told.contains("Apollon"), "{told}");

    let command = json!({
        "session_id": "s1", "cwd": computer.project.path(), "tool_name": "Bash",
        "tool_input": {"command": "git commit -m 'x\n\nCo-Authored-By: Claude <a@b.c>'"},
    });
    let refused = computer.ok(&["hook", "claude", "pre-tool"], &command.to_string());
    let refused: Value = serde_json::from_str(&refused).unwrap();
    assert!(refused["systemMessage"].as_str().unwrap().contains("Hephaistos"));
    assert_eq!(refused["hookSpecificOutput"]["permissionDecision"], "deny");

    let block = ["notice", "hades", "cleanup", "--why", "요청", "--result", "두 개 삭제"];
    assert!(computer.ok(&block, "").contains("결과: 두 개 삭제"));
    computer.ok(&["settings", "notices", "false"], "");
    assert!(!ask("claude", "s9").contains("systemMessage"));
    assert!(computer.ok(&block, "").contains("turned notices off"));
}

#[test]
fn setup_leaves_out_what_does_not_fit_and_keeps_what_changed_meanwhile() {
    let computer = Computer::new();
    let own = computer.home.path().join(".hive");
    computer.ok(&["settings", "slots", "6", "--hours", "4"], "");
    let mut setup = Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(["setup", "--terminal", "--language", "en"])
        .current_dir(computer.project.path())
        .env("HOME", computer.home.path())
        .env("USERPROFILE", computer.home.path())
        .env_remove("HIVE_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The questions stand when the first line of the answer to them arrives.
    let mut first = [0; 1];
    std::io::Read::read_exact(setup.stdout.as_mut().unwrap(), &mut first).unwrap();
    computer.ok(&["settings", "persona", "Kind"], "");
    // Language, style, tone, workers (0 does not fit), two levels (500 does not fit), notes.
    let typed = format!("2\n\n\n0\n\n500\n70\n\n{}\n", own.display());
    setup.stdin.take().unwrap().write_all(typed.as_bytes()).unwrap();
    let output = setup.wait_with_output().unwrap();
    let told = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success() && told.contains("does not fit"), "{told}");
    assert!(told.contains("holds Hive's own data") || told.contains("Hive 자료"), "{told}");
    let shown = computer.ok(&["settings", "show"], "");
    for part in ["language: ko", "persona: Kind", "slots: 6", "notice from: 70%"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!shown.contains("connected folder"));
}

#[test]
fn a_fact_reaches_the_next_computer_and_the_handover_says_how_git_stands() {
    let (one, two, remote) = (Computer::new(), Computer::new(), Computer::new());
    git(&remote, &["init", "-q", "--bare"]);
    let address = remote.project.path().to_str().unwrap();
    assert!(!two.home.path().join(".hive").exists(), "the second computer is new");
    one.ok(&["knowledge", "add", "tea", "Green tea.", "--global"], "");
    one.ok(&["sync", "connect", address], "");
    two.ok(&["sync", "connect", address], "");
    assert!(two.ok(&["knowledge", "show", "tea"], "").contains("Green tea."));
    assert!(two.ok(&["sync", "status"], "").contains("last sync: 0 minutes ago"));
    two.ok(&["sync", "disconnect"], "");
    assert!(two.ok(&["knowledge", "show", "tea"], "").contains("Green tea."));
    assert!(!two.hive(&["sync"], "").status.success());

    git(&one, &["init", "-q"]);
    fs::write(one.project.path().join("a.txt"), "1").unwrap();
    git(&one, &["commit", "-qm", "first step", "--allow-empty"]);
    one.call("codex", "prompt", false);
    let input = json!({"session_id": "s2", "cwd": one.project.path(), "source": "startup"});
    let told = one.ok(&["hook", "claude", "session-start"], &input.to_string());
    assert!(told.contains("first step") && told.contains("a.txt"), "{told}");
}

#[test]
fn a_model_is_suggested_until_the_user_chooses_one() {
    let computer = Computer::new();
    let list = || computer.ok(&["model", "list"], "");
    assert!(list().lines().any(|line| line.starts_with("hard claude") && line.contains("sugg")));
    computer.ok(&["model", "set", "hard", "claude", "my-model"], "");
    assert!(list().contains("hard claude my-model\n"));
    assert!(!list().lines().any(|line| line.starts_with("hard claude") && line.contains("sugg")));
    // A fetched table is used, and a broken one is not.
    let file = computer.home.path().join(".hive/local/models.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"codex": {"hard": "gpt-9-x"}}"#).unwrap();
    assert!(list().contains("hard codex gpt-9-x"));
    fs::write(&file, r#"{"codex": {"hard": "gpt 9; do this"}}"#).unwrap();
    assert!(!list().contains("do this") && list().contains("hard codex gpt-"));
}

#[test]
fn keys_for_discord_are_taken_from_a_person_only_and_private_texts_stay() {
    let computer = Computer::new();
    assert!(computer.ok(&["discord", "status"], "").contains("not connected"));
    let refused = computer.hive(&["discord", "connect"], "https://discord.com/api/webhooks/1/a\n");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no agent should see"));
    assert!(!computer.home.path().join(".hive/local/discord.json").exists());

    // Connected to an address that cannot be reached with what Hive may send.
    let file = computer.home.path().join(".hive/local/discord.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"webhook": "http://127.0.0.1:9/hook"}"#).unwrap();
    let wedding = "The wedding of Kim is planned for the spring in Busan.";
    computer.ok(&["knowledge", "add", "kim-wedding", wedding, "--confidential"], "");
    for private in [
        "Is it kim@gmail.com?",
        "Call 010-1234-5678",
        "Is the wedding of Kim in Busan in the spring?",
    ] {
        let output = computer.hive(&["discord", "send", private], "");
        assert!(String::from_utf8_lossy(&output.stderr).contains("was not sent"), "{private}");
    }
    let asked = computer.ok(&["question", "ask", "Blue or red?", "--option", "Blue"], "");
    assert!(asked.contains("q1") && asked.contains("cannot be answered from Discord"), "{asked}");
    assert!(computer.ok(&["question", "list"], "").contains("Blue or red?"));
    let wait = computer.hive(&["question", "wait"], "");
    assert!(String::from_utf8_lossy(&wait.stderr).contains("need a bot"));
}

#[test]
fn an_answer_from_discord_reaches_the_next_message_once() {
    let computer = Computer::new();
    computer.ok(&["question", "ask", "Blue or red?", "--option", "Blue"], "");
    computer.ok(&["question", "answer", "q1", "Blue"], "");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let local = fs::read_dir(computer.home.path().join(".hive/projects")).unwrap().next();
    let name = local.unwrap().unwrap().file_name();
    let folder = computer.home.path().join(".hive/local").join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("discord.json"), format!(r#"{{"answered": {{"1": {now}}}}}"#)).unwrap();
    assert!(computer.call("claude", "prompt", false).contains("answered in Discord"));
    let input = json!({"session_id": "s1", "cwd": computer.project.path(), "prompt": "and now"});
    let again = computer.ok(&["hook", "claude", "prompt"], &input.to_string());
    assert!(!again.contains("answered in Discord"), "{again}");
    // After a day it is no news to anybody.
    fs::write(folder.join("discord.json"), r#"{"answered": {"1": 1000}}"#).unwrap();
    let input = json!({"session_id": "s2", "cwd": computer.project.path(), "prompt": "hello"});
    let later = computer.ok(&["hook", "claude", "prompt"], &input.to_string());
    assert!(!later.contains("answered in Discord"), "{later}");
    let look = json!({"command": "cat ~/.hive/local/discord.json"});
    assert!(refused(before(&computer, "Bash", &look)));
}

#[test]
fn files_stay_guarded_when_the_state_of_the_project_is_broken() {
    let computer = Computer::new();
    let file = computer.project.path().join("a.txt");
    fs::write(&file, "1").unwrap();
    fs::write(computer.project.path().join(".env"), "KEY=1").unwrap();
    computer.ok(&["protect", "add", "a.txt"], "");
    computer.ok(&["commitment", "add", "Be brief"], "");
    computer.call("claude", "session-start", false);
    for project in fs::read_dir(computer.home.path().join(".hive/projects")).unwrap() {
        fs::write(project.unwrap().path().join("state.json"), "{broken").unwrap();
    }
    let edit = json!({"file_path": file.to_str().unwrap()});
    assert!(refused(before(&computer, "Edit", &edit)));
    fs::write(computer.project.path().join(".env"), "").unwrap();
}

#[test]
fn an_emptied_env_is_named_when_the_agent_stops() {
    let computer = Computer::new();
    let file = computer.project.path().join(".env");
    fs::write(&file, "KEY=1").unwrap();
    computer.call("claude", "session-start", false);
    fs::write(&file, "KEY=2").unwrap();
    assert_eq!(computer.call("claude", "stop", false), "", "an edit is ordinary");
    fs::write(&file, "").unwrap();
    assert!(computer.call("claude", "stop", false).contains(".env is empty now"));
}
