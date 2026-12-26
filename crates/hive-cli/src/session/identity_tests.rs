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

fn above(names: &[(u32, &str)]) -> Vec<(u32, String)> {
    names
        .iter()
        .map(|(process, name)| (*process, (*name).to_owned()))
        .collect()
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
            45,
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
        let result = identify(None, &look(&values), &programs);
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
    let result = identify(None, &look(&two_hosts), &none);
    assert_eq!(
        (result.code, result.exit_code),
        ("hive.session-host-unknown", 3)
    );

    let result = identify(Some("codex"), &look(&two_hosts), &none);
    assert_eq!(result.code, "hive.session-process-unknown");
    assert_eq!(result.exit_code, 3);
    assert_eq!(
        result.data,
        Some(json!({ "host": "codex", "session_id": TWO, "process_id": null }))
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
            &[],
        );
    }
    assert!(asked.into_inner().iter().all(|name| [
        "ANTIGRAVITY_CONVERSATION_ID",
        "ANTIGRAVITY_ROOT_CONVERSATION_ID",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_PID",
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
