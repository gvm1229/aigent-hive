//! `hive session id`: the calling agent's own session and process number, and nothing else
//! (OV170-371). Only the variables named here are read, so no caller has to list its environment.

use super::{emit, failure, parse_host, SessionResult};
use serde_json::{json, Value};
use std::process::ExitCode;

const HINT: &str = "run hive session id for the exact numbers of this session; never list the environment, it can hold secrets";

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
    let option = malformed_option(arguments)?;
    let mut result = failure(
        format!(
            "{option} must be the host's session id: 36 characters, 8-4-4-4-12 hexadecimal digits"
        ),
        "hive.session-id-malformed",
        "error",
        2,
    );
    result.next_action = Some(HINT.to_owned());
    emit(&result);
    Some(ExitCode::from(2))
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
            &ancestors(),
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

/// `ancestors` lists the programs above this command, the nearest first.
fn identify(host: Option<&str>, lookup: Lookup, ancestors: &[(u32, String)]) -> SessionResult {
    let nearest = ancestors.iter().find_map(|(_, name)| program_host(name));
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
    let process_id = own.or_else(|| {
        ancestors
            .iter()
            .find(|(_, name)| program_host(name) == Some(host))
            .map(|(process, _)| *process)
    });
    let data = Some(json!({ "host": host, "session_id": session_id, "process_id": process_id }));
    if process_id.is_none() {
        let mut result = refused(
            "hive.session-process-unknown",
            format!("the {host} process above this command is not visible"),
            "use the session id where no --process-id is needed; never guess a process id",
        );
        result.data = data;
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
        data,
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

/// The programs above this command, the nearest first.
fn ancestors() -> Vec<(u32, String)> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let mut found: Vec<(u32, String)> = Vec::new();
    let mut child = system.process(Pid::from_u32(std::process::id()));
    while let Some(parent) = child.and_then(|child| {
        // A parent that started later took over the number of an ended one.
        system
            .process(child.parent()?)
            .filter(|parent| parent.start_time() <= child.start_time())
    }) {
        let process = parent.pid().as_u32();
        if found.len() == 64 || found.iter().any(|(seen, _)| *seen == process) {
            break;
        }
        found.push((process, parent.name().to_string_lossy().into_owned()));
        child = Some(parent);
    }
    found
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
