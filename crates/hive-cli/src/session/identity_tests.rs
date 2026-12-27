use super::*;

const ONE: &str = "0f6f107f-c720-4c9a-8e12-7d4b1f9a2c08";
const TWO: &str = "01a2b3c4-d5e6-7f80-9a1b-2c3d4e5f6071";

fn look<'a>(values: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        values
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_owned())
    }
}

/// The number of the `hive` command itself in every made-up process list.
const THIS: u32 = 1000;

/// Rows of number, name, parent and start time.
fn table(rows: &[(u32, &str, u32, u64)]) -> HashMap<u32, Program> {
    rows.iter()
        .map(|(process, name, parent, started)| {
            let program = Program {
                name: (*name).to_owned(),
                parent: Some(*parent),
                started: *started,
            };
            (*process, program)
        })
        .collect()
}

/// An unbroken chain from this command up through `names`.
fn above(names: &[(u32, &str)]) -> HashMap<u32, Program> {
    let mut rows = vec![(THIS, "hive.exe", 0, 100)];
    for (process, name) in names {
        rows.last_mut().unwrap().2 = *process;
        rows.push((*process, name, 0, 50));
    }
    table(&rows)
}

fn codex_process(rows: &[(u32, &str, u32, u64)]) -> SessionResult {
    let lookup = look(&[("CODEX_THREAD_ID", ONE)]);
    identify(Some("codex"), &lookup, &table(rows), THIS)
}

/// The npm script of `hive` in Git Bash: `exec` ended number 90, which the first shell started.
const GIT_BASH: [(u32, &str, u32, u64); 5] = [
    (THIS, "hive.exe", 93, 100),
    (93, "node.exe", 92, 99),
    (92, "sh.exe", 90, 98),
    (80, "bash.exe", 70, 90),
    (70, "powershell.exe", 40, 89),
];

#[test]
fn a_gap_below_the_only_codex_app_does_not_hide_it() {
    // The app, its agent, that agent's helpers, and the Codex that the usage monitor asks.
    let mut rows = GIT_BASH.to_vec();
    rows.extend([
        (30, "Codex.exe", 5, 10),
        (31, "Codex.exe", 30, 11),
        (40, "codex.exe", 30, 12),
        (41, "codex.exe", 40, 13),
        (42, "codex-command-runner.exe", 40, 14),
        (43, "codex-windows-sandbox-service.exe", 2, 1),
        (50, "hive-0.17.0-9e1f1132868e9201.exe", 3, 5),
        (51, "codex.exe", 50, 60),
        (52, "node.exe", 50, 60),
        (53, "codex.exe", 52, 61),
    ]);
    let result = codex_process(&rows);
    assert_eq!(result.code, "hive.session-identified");
    assert_eq!(
        result.data,
        Some(json!({ "host": "codex", "session_id": ONE, "process_id": 30 }))
    );

    // The same number as without the gap.
    rows[2].2 = 80;
    assert_eq!(codex_process(&rows).data.unwrap()["process_id"], 30);
}

#[test]
fn two_agents_beyond_a_gap_are_not_told_apart() {
    for other in [
        // A Codex in a terminal, and one that a Codex session started.
        [(60, "codex.exe", 61, 20), (61, "pwsh.exe", 4, 19)],
        [(60, "codex.exe", 61, 20), (61, "pwsh.exe", 40, 19)],
    ] {
        let mut rows = GIT_BASH.to_vec();
        rows.push((40, "codex.exe", 30, 12));
        rows.extend(other);
        let result = codex_process(&rows);
        assert_eq!(result.code, "hive.session-process-unknown");
        assert_eq!(
            result.data,
            Some(json!({
                "host": "codex",
                "session_id": ONE,
                "process_id": null,
                "programs_above": ["node.exe", "sh.exe"],
                "agents_running": 2,
            }))
        );
        assert!(result
            .next_action
            .unwrap()
            .contains("run hive session id again"));
        // Without the gap the nearest one is still the answer.
        rows[2].2 = 80;
        assert_eq!(codex_process(&rows).data.unwrap()["process_id"], 40);
    }
}

/// The Codex app as read on a real computer: one agent below the main window, one below a helper.
/// The command's chain ends above `pwsh.exe`; the usage monitor asks a Codex of its own.
const APP: [(u32, &str, u32, u64); 11] = [
    (THIS, "hive.exe", 91, 100),
    (91, "node.exe", 90, 99),
    (90, "pwsh.exe", 89, 98),
    (5, "explorer.exe", 4, 2),
    (30, "ChatGPT.exe", 5, 10),
    (31, "ChatGPT.exe", 30, 12),
    (40, "codex.exe", 31, 12),
    (41, "codex.exe", 30, 16),
    (42, "node_repl.exe", 41, 20),
    (50, "hive-0.17.0-9e1f1132868e9201.exe", 3, 5),
    (51, "codex.exe", 50, 26),
];

#[test]
fn one_app_with_two_agents_gives_one_number_with_and_without_a_gap() {
    let mut rows = APP.to_vec();
    assert_eq!(codex_process(&rows).data.unwrap()["process_id"], 30);
    // Whole chains through either agent, a tool process, and the app alone.
    for parent in [40, 41, 42, 30] {
        rows[2].2 = parent;
        assert_eq!(codex_process(&rows).data.unwrap()["process_id"], 30);
    }
}

#[test]
fn a_terminal_codex_beside_the_app_is_told_apart_only_by_proof() {
    let ask = |origin: &str, others: &[(u32, &'static str, u32, u64)]| {
        let mut rows = APP.to_vec();
        rows.extend(others);
        let values = [("CODEX_THREAD_ID", ONE), (CODEX_ORIGIN, origin)];
        let result = identify(Some("codex"), &look(&values), &table(&rows), THIS);
        result.data.unwrap()["process_id"].as_u64()
    };
    let terminal = [(60, "codex.exe", 61, 30), (61, "pwsh.exe", 5, 29)];
    assert_eq!(ask("Codex Desktop", &terminal), Some(30));
    for origin in ["", "codex_vscode", "codex_sdk_ts"] {
        assert_eq!(ask(origin, &terminal), None, "{origin}");
    }
    for others in [
        // Below the app, where the variable is inherited: its terminal, and one of its agents.
        [(60, "codex.exe", 61, 30), (61, "pwsh.exe", 30, 29)],
        [(60, "codex.exe", 61, 30), (61, "pwsh.exe", 41, 29)],
        // Its own chain has a gap, so where it came from is unknown.
        [(60, "codex.exe", 61, 30), (61, "pwsh.exe", 62, 29)],
        // A second app.
        [(60, "codex.exe", 61, 30), (61, "ChatGPT.exe", 5, 29)],
    ] {
        assert_eq!(ask("Codex Desktop", &others), None, "{others:?}");
    }

    // The terminal's own command never gets the app.
    let mut rows = APP.to_vec();
    rows.extend(terminal);
    rows[2].2 = 60;
    assert_eq!(codex_process(&rows).data.unwrap()["process_id"], 60);
}

#[test]
fn a_hidden_start_time_does_not_end_the_chain() {
    let mut rows = vec![
        (THIS, "hive.exe", 71, 100),
        (71, "pwsh.exe", 70, 99),
        (70, "codex-command-runner.exe", 40, 0),
        (40, "codex.exe", 30, 12),
        (60, "codex.exe", 4, 20),
    ];
    assert_eq!(codex_process(&rows).data.unwrap()["process_id"], 40);

    // A number that a later program took over is still no parent.
    rows[2].3 = 98;
    rows[3].3 = 99;
    assert_eq!(codex_process(&rows).code, "hive.session-process-unknown");
}

#[test]
fn a_gap_below_antigravity_and_claude() {
    let values = [
        ("ANTIGRAVITY_CONVERSATION_ID", ONE),
        ("CLAUDE_CODE_SESSION_ID", TWO),
    ];
    let mut rows = GIT_BASH.to_vec();
    rows.extend([
        (30, "Antigravity.exe", 5, 10),
        (31, "Antigravity.exe", 30, 11),
        (40, "language_server_windows_x64.exe", 30, 12),
        // The desktop app and its one session: the names alone do not say which is which.
        (20, "claude.exe", 5, 10),
        (21, "claude.exe", 20, 11),
    ]);
    let ask = |host, rows: &[_]| identify(Some(host), &look(&values), &table(rows), THIS);
    assert_eq!(ask("antigravity", &rows).data.unwrap()["process_id"], 30);
    // One agent for each window of the app.
    rows.push((41, "language_server_windows_x64.exe", 31, 13));
    assert_eq!(ask("antigravity", &rows).data.unwrap()["process_id"], 30);
    assert_eq!(ask("claude", &rows).code, "hive.session-process-unknown");
    rows.push((44, "agy.exe", 6, 13));
    assert_eq!(
        ask("antigravity", &rows).code,
        "hive.session-process-unknown"
    );
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn each_host_gives_its_own_two_numbers() {
    for (values, programs, host, session, process) in [
        (
            vec![("CLAUDE_CODE_SESSION_ID", ONE), ("CLAUDE_PID", "41")],
            above(&[(7, "bash.exe")]),
            "claude",
            ONE,
            41,
        ),
        (
            vec![("CLAUDE_CODE_SESSION_ID", ONE)],
            above(&[(7, "bash"), (42, "claude")]),
            "claude",
            ONE,
            42,
        ),
        (
            vec![("CODEX_THREAD_ID", ONE)],
            above(&[
                (7, "pwsh.exe"),
                (8, "codex-command-runner.exe"),
                (43, "codex.exe"),
            ]),
            "codex",
            ONE,
            43,
        ),
        (
            vec![("ANTIGRAVITY_CONVERSATION_ID", ONE)],
            above(&[(7, "sh"), (44, "agy")]),
            "antigravity",
            ONE,
            44,
        ),
        // A subagent counts as the conversation the user opened, as in Hive's hooks.
        (
            vec![
                ("ANTIGRAVITY_CONVERSATION_ID", ONE),
                ("ANTIGRAVITY_ROOT_CONVERSATION_ID", TWO),
            ],
            above(&[(45, "language_server.exe"), (46, "Antigravity.exe")]),
            "antigravity",
            TWO,
            46,
        ),
        // Codex started from a Claude session inherits Claude's variables.
        (
            vec![
                ("CLAUDE_CODE_SESSION_ID", ONE),
                ("CLAUDE_PID", "41"),
                ("CODEX_THREAD_ID", TWO),
            ],
            above(&[(7, "bash"), (47, "codex"), (41, "claude")]),
            "codex",
            TWO,
            47,
        ),
    ] {
        let result = identify(None, &look(&values), &programs, THIS);
        assert_eq!(result.code, "hive.session-identified");
        assert_eq!(
            result.data,
            Some(json!({ "host": host, "session_id": session, "process_id": process }))
        );
    }
}

#[test]
fn a_missing_number_is_refused_and_never_guessed() {
    let none = above(&[]);
    let two_hosts = [("CLAUDE_CODE_SESSION_ID", ONE), ("CODEX_THREAD_ID", TWO)];
    let result = identify(None, &look(&two_hosts), &none, THIS);
    assert_eq!(
        (result.code, result.exit_code),
        ("hive.session-host-unknown", 3)
    );

    let result = identify(Some("codex"), &look(&two_hosts), &none, THIS);
    assert_eq!(result.code, "hive.session-process-unknown");
    assert_eq!(result.exit_code, 3);
    assert_eq!(
        result.data,
        Some(
            json!({ "host": "codex", "session_id": TWO, "process_id": null, "programs_above": [], "agents_running": 0 })
        )
    );

    for (korean, line) in [
        (true, "프로세스 번호: 알 수 없음"),
        (false, "Process id: unknown"),
    ] {
        let text = human_lines("IdentifySession", result.data.as_ref().unwrap(), korean);
        assert!(text.contains(TWO) && text.contains(line), "{text}");
    }

    // A value that is no session id is not repeated: it may be anything.
    let result = identify(
        Some("claude"),
        &look(&[("CLAUDE_CODE_SESSION_ID", "not-an-id")]),
        &none,
        THIS,
    );
    assert_eq!(result.code, "hive.session-id-unavailable");
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("not-an-id"));
}

#[test]
fn only_the_named_variables_are_read() {
    let asked = std::cell::RefCell::new(std::collections::BTreeSet::new());
    for host in [None, Some("claude"), Some("codex"), Some("antigravity")] {
        identify(
            host,
            &|name| {
                asked.borrow_mut().insert(name.to_owned());
                name.ends_with("_ID").then(|| ONE.to_owned())
            },
            &HashMap::new(),
            THIS,
        );
    }
    assert!(asked.into_inner().iter().all(|name| [
        "ANTIGRAVITY_CONVERSATION_ID",
        "ANTIGRAVITY_ROOT_CONVERSATION_ID",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_PID",
        "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
        "CODEX_THREAD_ID",
    ]
    .contains(&name.as_str())));
}

#[test]
fn a_malformed_session_id_is_refused_where_a_session_is_named() {
    for command in [
        "session begin --session-id",
        "session slot takeover --session-id",
        "usage check --session-id",
        "usage authorize --session-id",
        "usage monitor continue --session",
        "usage monitor set --advice off --session",
        "run resume --session-id",
        "msg flow advance --session-id",
    ] {
        assert_eq!(malformed_option(&words(&format!("{command} {ONE}"))), None);
        assert_eq!(
            malformed_option(&words(&format!("{command} {}", ONE.to_uppercase()))),
            None
        );
        for bad in [
            &ONE[..35],
            &format!("{ONE}0"),
            &ONE.replace('-', ""),
            &ONE.replace('f', "g"),
            "session-a",
            "local_0f6f107f-c720-4c9a-8e12-7d4b1f9a2c08",
        ] {
            assert!(
                malformed_option(&words(&format!("{command} {bad}"))).is_some(),
                "{command} {bad}"
            );
        }
    }
    // What an older version recorded can still be given back; other commands have no session id.
    for command in [
        "session close --session-id old",
        "session slot release --session-id old",
        "loop status --session old",
    ] {
        assert_eq!(malformed_option(&words(command)), None);
    }
}

#[test]
fn only_the_host_and_json_are_accepted() {
    assert_eq!(
        parse(&words("--host codex --output json")),
        Ok(Some("codex".to_owned()))
    );
    for bad in ["--host other", "--host", "--output text", "--all yes"] {
        assert!(parse(&words(bad)).is_err(), "{bad}");
    }
}
