//! `hive session title-hook`: marks a commanding session in Claude Code's session list
//! (OV170-263).
//!
//! The Claude `UserPromptSubmit` hook reads the host-owned JSON on stdin. Only when the submitted
//! text starts with the exact orchestrator Skill command does it answer with
//! `hookSpecificOutput.sessionTitle`; every other prompt, an already marked title and any
//! failure print nothing. It never blocks or changes the prompt, reads no transcript, stores
//! nothing and always exits 0. Codex and Antigravity hook outputs have no session-name field, so
//! no such hook exists for them. The Claude desktop app writes its own title back; there the
//! answer of `hive session slot takeover` asks the session to rename itself with the app's tool
//! (`slot_title`, OV170-386).

use std::io::Read;
use std::process::ExitCode;

const MAX_STDIN_BYTES: u64 = 1024 * 1024;
const HOOK_EVENT: &str = "UserPromptSubmit";
/// Mark shown in front of the title.
const MARK: &str = "[orchestrator]";
/// The Skill as the plugin and as a project copy name it.
const COMMANDS: [&str; 2] = ["/aigent-hive:orchestrator", "/orchestrator"];
/// Longest title made from the request when the session has no custom title.
const MAX_REQUEST_CHARS: usize = 60;

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if arguments != ["--stdin-json"] {
        eprintln!("usage: hive session title-hook --stdin-json");
        return ExitCode::from(2);
    }
    let mut input = String::new();
    if std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut input)
        .is_ok()
    {
        if let Some(output) = title_output(&input) {
            println!("{output}");
        }
    }
    ExitCode::SUCCESS
}

/// The hook answer, or `None` when the title stays as it is.
fn title_output(input: &str) -> Option<String> {
    let event: serde_json::Value = serde_json::from_str(input).ok()?;
    if event["hook_event_name"] != HOOK_EVENT {
        return None;
    }
    let request = orchestrator_request(event["prompt"].as_str()?)?;
    // Claude Code sends `session_title` only for a custom title; a generated one never appears.
    let current = match &event["session_title"] {
        serde_json::Value::Null => "",
        title => title.as_str()?.trim(),
    };
    if current.starts_with(MARK) {
        return None;
    }
    let title = if current.is_empty() {
        fallback_title(request, event["cwd"].as_str().unwrap_or_default())
    } else {
        current.to_owned()
    };
    Some(
        serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": HOOK_EVENT,
                "sessionTitle": format!("{MARK} {title}").trim_end(),
            }
        })
        .to_string(),
    )
}

/// What follows the orchestrator command, or `None` when the prompt is not that command.
fn orchestrator_request(prompt: &str) -> Option<&str> {
    let prompt = prompt.trim_start();
    COMMANDS.iter().find_map(|command| {
        prompt
            .strip_prefix(command)
            .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })
}

/// The first line of the request, shortened, or the folder name when that line is empty.
fn fallback_title(request: &str, cwd: &str) -> String {
    let line = request.lines().next().unwrap_or_default();
    let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return cwd
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or_default()
            .to_owned();
    }
    if words.chars().count() <= MAX_REQUEST_CHARS {
        return words;
    }
    let cut: String = words.chars().take(MAX_REQUEST_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
#[path = "title_hook_tests.rs"]
mod tests;
