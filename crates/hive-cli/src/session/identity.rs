//! `hive session id`: the calling agent's own session and process number, and nothing else
//! (OV170-371). Only the variables named here are read, so no caller has to list its environment.

use super::{emit, failure, parse_host, SessionResult};
use crate::bilingual::{asks_korean, either};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::ExitCode;

const HINT: &str = "run hive session id for the exact numbers of this session; never list the environment, it can hold secrets";
const HINT_KO: &str = "이 세션의 정확한 번호는 hive session id 명령으로 확인하기. 환경 변수 목록에는 비밀 값이 있을 수 있으니 출력하지 않기";

/// Where each host names the conversation that runs a command. Every value is a UUID.
/// Antigravity's root comes first because Hive's own hooks count a subagent's use there.
const SESSION_VARIABLES: [(&str, &[&str]); 3] = [
    ("claude", &["CLAUDE_CODE_SESSION_ID"]),
    ("codex", &["CODEX_THREAD_ID"]),
    (
        "antigravity",
        &[
            "ANTIGRAVITY_ROOT_CONVERSATION_ID",
            "ANTIGRAVITY_CONVERSATION_ID",
        ],
    ),
];

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The 8-4-4-4-12 hexadecimal form that all three hosts use for a session.
fn is_host_session_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// Refuse a command that names a session no host can have. Giving back what an older version
/// recorded under such a number stays possible.
pub(crate) fn refuse_malformed(arguments: &[String]) -> Option<ExitCode> {
    emit(&malformed(arguments)?);
    Some(ExitCode::from(2))
}

pub(super) fn malformed(arguments: &[String]) -> Option<SessionResult> {
    let option = malformed_option(arguments)?;
    let korean = asks_korean(arguments);
    let mut result = failure(
        either(
            korean,
            format!("{option} 값은 AI 도구의 세션 번호여야 함: 8-4-4-4-12자리의 16진수 36글자"),
            format!("{option} must be the host's session id: 36 characters, 8-4-4-4-12 hexadecimal digits"),
        ),
        "hive.session-id-malformed",
        "error",
        2,
    );
    result.next_action = Some(either(korean, HINT_KO, HINT).to_owned());
    Some(result)
}

fn malformed_option(arguments: &[String]) -> Option<&str> {
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["session", "close", ..] | ["session", "slot", "release", ..] => return None,
        ["session" | "usage" | "run" | "msg", ..] => {}
        _ => return None,
    }
    words
        .windows(2)
        .find(|pair| {
            matches!(pair[0], "--session-id" | "--session") && !is_host_session_id(pair[1])
        })
        .map(|pair| pair[0])
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let result = match parse(arguments) {
        Ok(host) => identify(
            host.as_deref(),
            &|name| std::env::var(name).ok(),
            &programs(),
            std::process::id(),
        ),
        Err(message) => {
            let mut result = failure(message, "hive.invalid-input", "error", 2);
            result.next_action = Some("run hive session id --host <host> --output json".to_owned());
            result
        }
    };
    emit(&result);
    ExitCode::from(result.exit_code)
}

fn parse(arguments: &[String]) -> Result<Option<String>, String> {
    let mut host = None;
    for pair in arguments.chunks(2) {
        match pair {
            [option, value] if option == "--host" && host.is_none() => {
                host = Some(parse_host(value)?);
            }
            [option, value] if option == "--output" && value == "json" => {}
            _ => return Err("session id accepts only --host <host> and --output json".to_owned()),
        }
    }
    Ok(host)
}

/// `programs` lists what runs on this computer, `this` command included.
fn identify(
    host: Option<&str>,
    lookup: Lookup,
    programs: &HashMap<u32, Program>,
    this: u32,
) -> SessionResult {
    let above = ancestors(programs, this);
    let nearest = above
        .iter()
        .find_map(|process| program_host(&programs[process].name));
    let Some(host) = host.or(nearest).or_else(|| only_named_host(lookup)) else {
        return refused(
            "hive.session-host-unknown",
            "cannot tell which host runs this command".to_owned(),
            "repeat with --host codex|claude|antigravity",
        );
    };
    let Some(session_id) = session_of(host, lookup) else {
        return refused(
            "hive.session-id-unavailable",
            format!("{host} gave this command no session id"),
            "run the command from the agent's own shell tool; without an id, skip commands that need one and never guess",
        );
    };
    let own = (host == "claude")
        .then(|| lookup("CLAUDE_PID")?.parse::<u32>().ok())
        .flatten()
        .filter(|process| *process > 0);
    let process_id = own
        .or_else(|| {
            above
                .iter()
                .find(|process| program_host(&programs[process].name) == Some(host))
                .copied()
        })
        .or_else(|| only_agent(programs, host));
    let mut data = json!({ "host": host, "session_id": session_id, "process_id": process_id });
    if process_id.is_none() {
        // Program names only: they show where the chain to the host ends.
        data["programs_above"] = above
            .iter()
            .map(|process| programs[process].name.as_str())
            .collect();
        let mut result = refused(
            "hive.session-process-unknown",
            format!("no {host} process above this command is visible, and no single one can be told apart"),
            "run hive session id again as a command of its own in the host's shell tool (PowerShell on Windows), not inside Git Bash, a script or a background job; then use its process id, and never guess one",
        );
        result.data = Some(data);
        return result;
    }
    SessionResult {
        schema_version: 1,
        action: "IdentifySession",
        status: "success",
        exit_code: 0,
        code: "hive.session-identified",
        message: "session id and process id of the calling agent".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

/// The two numbers for a person's screen, whose other results leave such ids out.
pub(crate) fn human_lines(action: &str, data: &Value, korean: bool) -> String {
    let Some(session) = data["session_id"]
        .as_str()
        .filter(|_| action == "IdentifySession")
    else {
        return String::new();
    };
    let process = data["process_id"]
        .as_u64()
        .map(|process| process.to_string());
    if korean {
        let process = process.unwrap_or_else(|| "알 수 없음".to_owned());
        format!("\n세션 번호: {session}\n프로세스 번호: {process}")
    } else {
        let process = process.unwrap_or_else(|| "unknown".to_owned());
        format!("\nSession id: {session}\nProcess id: {process}")
    }
}

fn refused(code: &'static str, message: String, next: &str) -> SessionResult {
    let mut result = failure(message, code, "blocked", 3);
    result.action = "IdentifySession";
    result.next_action = Some(next.to_owned());
    result
}

fn session_of(host: &str, lookup: Lookup) -> Option<String> {
    SESSION_VARIABLES
        .iter()
        .find(|(name, _)| *name == host)?
        .1
        .iter()
        .find_map(|name| lookup(name).filter(|value| is_host_session_id(value)))
}

/// The one host that named a session, when the programs above are not visible.
fn only_named_host(lookup: Lookup) -> Option<&'static str> {
    let mut named = SESSION_VARIABLES
        .iter()
        .filter(|(host, _)| session_of(host, lookup).is_some());
    let (host, _) = named.next()?;
    named.next().is_none().then_some(*host)
}

/// The host whose long-lived program has this name. Helpers such as Codex's sandbox runner end
/// with one command, so their names do not count.
fn program_host(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "agy" | "antigravity" => Some("antigravity"),
        // The Antigravity app runs its agent in `language_server`, with a platform suffix in some.
        name if name.starts_with("language_server") => Some("antigravity"),
        _ => None,
    }
}

/// One running program. `started` is zero when the system does not tell.
struct Program {
    name: String,
    parent: Option<u32>,
    started: u64,
}

/// The running program that started `process`.
fn parent_of(programs: &HashMap<u32, Program>, process: u32) -> Option<u32> {
    let child = programs.get(&process)?;
    let parent = child.parent?;
    let started = programs.get(&parent)?.started;
    // A parent that started later took over the number of an ended one. An unknown time on either
    // side says nothing: Windows hides it for a program of another user.
    (started == 0 || child.started == 0 || started <= child.started).then_some(parent)
}

/// The programs above `process`, the nearest first.
fn ancestors(programs: &HashMap<u32, Program>, process: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let mut child = process;
    while let Some(parent) = parent_of(programs, child) {
        if parent == process || found.len() == 64 || found.contains(&parent) {
            break;
        }
        found.push(parent);
        child = parent;
    }
    found
}

/// The one running agent of `host`, for a command whose chain to it has a gap: Git Bash on
/// Windows ends the program that an `exec` replaces, and the npm `hive` script starts with one
/// (OV170-381). The session's agent is running, so when only one runs, it is that one. With two
/// or more nothing tells them apart.
fn only_agent(programs: &HashMap<u32, Program>, host: &str) -> Option<u32> {
    let mut agents = programs
        .iter()
        .filter(|(_, program)| is_agent(host, &program.name))
        .map(|(process, _)| *process)
        .filter(|process| {
            // An agent's own helper has the same name.
            let helper = parent_of(programs, *process)
                .is_some_and(|parent| is_agent(host, &programs[&parent].name));
            !helper && !started_by_hive(programs, *process)
        });
    let agent = agents.next()?;
    agents.next().is_none().then_some(agent)
}

/// Whether a program of this name runs the agent itself. Case counts: the Codex app's window is
/// `Codex.exe`, its agent `codex.exe`. Claude is absent, because its desktop app gives its window
/// and every session one name; it names its process in `CLAUDE_PID` instead.
fn is_agent(host: &str, name: &str) -> bool {
    let name = name.strip_suffix(".exe").unwrap_or(name);
    match host {
        "codex" => name == "codex",
        "antigravity" => name == "agy" || name.starts_with("language_server"),
        _ => false,
    }
}

/// Hive's usage monitor asks a Codex of its own, directly or through the npm script.
fn started_by_hive(programs: &HashMap<u32, Program>, process: u32) -> bool {
    ancestors(programs, process)
        .iter()
        .map(|above| programs[above].name.to_ascii_lowercase())
        .find(|name| {
            !matches!(
                name.strip_suffix(".exe").unwrap_or(name),
                "node" | "cmd" | "sh"
            )
        })
        .is_some_and(|name| name.starts_with("hive"))
}

fn programs() -> HashMap<u32, Program> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    system
        .processes()
        .iter()
        .map(|(process, program)| {
            let program = Program {
                name: program.name().to_string_lossy().into_owned(),
                parent: program.parent().map(sysinfo::Pid::as_u32),
                started: program.start_time(),
            };
            (process.as_u32(), program)
        })
        .collect()
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
