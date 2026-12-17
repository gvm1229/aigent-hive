//! Host hooks that stop a tool at its floor (OV170-053 fix 3).
//!
//! Claude Code: `PreToolUse` denies the tool call and `UserPromptSubmit` blocks the prompt; both
//! also return `continue: false` so the turn ends. Antigravity CLI: `PreInvocation` terminates
//! before the model call and `PreToolUse` denies the tool call. A missing or stale reading, a
//! guard that is off, a tool in `auto` mode, or any error returns the host's "no decision" answer: usage unknown never
//! blocks. The hook only reads; it never writes, senses or sends anything.
use super::reading::{self, Limit};
use super::{
    effective_limits, evaluate, floor_stop_enabled, korean, load_config, tool_name, Verdict,
};
use crate::user_setup::SelectedHost;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_INPUT_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Event {
    ClaudePreToolUse,
    ClaudeUserPromptSubmit,
    AntigravityPreInvocation,
    AntigravityPreToolUse,
}

impl Event {
    pub(super) fn parse(host: &str, event: &str) -> Option<Self> {
        match (host, event) {
            ("claude", "PreToolUse") => Some(Self::ClaudePreToolUse),
            ("claude", "UserPromptSubmit") => Some(Self::ClaudeUserPromptSubmit),
            ("antigravity", "PreInvocation") => Some(Self::AntigravityPreInvocation),
            ("antigravity", "PreToolUse") => Some(Self::AntigravityPreToolUse),
            _ => None,
        }
    }

    const fn tool(self) -> SelectedHost {
        match self {
            Self::ClaudePreToolUse | Self::ClaudeUserPromptSubmit => SelectedHost::Claude,
            Self::AntigravityPreInvocation | Self::AntigravityPreToolUse => {
                SelectedHost::Antigravity
            }
        }
    }

    /// The host's answer that changes nothing.
    pub(super) fn pass(self) -> Value {
        match self {
            // Antigravity requires a decision; `ask` keeps its own permission review.
            Self::AntigravityPreToolUse => {
                json!({"decision":"ask","reason":"Hive usage guard: no usage block"})
            }
            _ => json!({}),
        }
    }

    /// The host's stop answer.
    pub(super) fn stop(self, reason: &str) -> Value {
        match self {
            Self::ClaudePreToolUse => json!({
                "continue": false,
                "stopReason": reason,
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                },
            }),
            Self::ClaudeUserPromptSubmit => json!({
                "continue": false,
                "stopReason": reason,
                "decision": "block",
                "reason": reason,
            }),
            Self::AntigravityPreInvocation => json!({
                "injectSteps": [{"errorMessage": {"userMessage": reason}}],
                "terminationBehavior": "terminate",
            }),
            Self::AntigravityPreToolUse => json!({"decision": "deny", "reason": reason}),
        }
    }
}

/// The stop reason: tool, each crossed limit with its remaining percent and floor, the reading's
/// age and source, and how to change the floor.
pub(super) fn reason(
    tool: SelectedHost,
    crossings: &[super::Crossing],
    age_seconds: u64,
    source: &str,
    korean: bool,
) -> String {
    let name = tool_name(tool);
    let detail = crossings
        .iter()
        .map(|crossing| {
            if korean {
                format!(
                    "{} 남은 {:.0}%(하한 {}%)",
                    crossing.limit.label(true),
                    crossing.remaining_percent,
                    crossing.floor
                )
            } else {
                format!(
                    "{} {:.0}% left (floor {}%)",
                    crossing.limit.label(false),
                    crossing.remaining_percent,
                    crossing.floor
                )
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let limit = crossings
        .first()
        .map_or(Limit::Weekly, |crossing| crossing.limit);
    let minutes = age_seconds / 60;
    if korean {
        format!(
            "Hive 사용량 보호가 {name}을(를) 멈춤: {detail}. 기록 {minutes}분 전({source}). 하한 변경: hive usage-guard set --tool {} --limit {} --threshold <0..99>",
            tool.as_str(),
            limit.as_str()
        )
    } else {
        format!(
            "Hive usage guard stopped {name}: {detail}. Reading {minutes} min old ({source}). Change the floor: hive usage-guard set --tool {} --limit {} --threshold <0..99>",
            tool.as_str(),
            limit.as_str()
        )
    }
}

/// Decide one hook answer from the saved setup and the stored reading.
pub(super) fn decide(event: Event, user_root: &Path, now: u64) -> Value {
    let Some(config) = load_config(user_root) else {
        return event.pass();
    };
    let tool = event.tool();
    if !config.selected_hosts.contains(&tool) || !floor_stop_enabled(&config.usage_guard, tool) {
        return event.pass();
    }
    let limits = effective_limits(&config.usage_guard, tool);
    let stored = reading::read(user_root, tool.as_str());
    match evaluate(&limits, stored.as_ref(), now) {
        Verdict::Below(crossings) => {
            let stored = stored.expect("a crossing has a reading");
            event.stop(&reason(
                tool,
                &crossings,
                stored.age(now),
                &stored.source,
                korean(&config),
            ))
        }
        Verdict::Above | Verdict::Unknown(_) => event.pass(),
    }
}

/// `HIVE_USAGE_GUARD_HOOK=off` makes every hook answer pass.
pub(super) const OFF_SWITCH: &str = "HIVE_USAGE_GUARD_HOOK";

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let parsed = super::parse_options(arguments);
    let (event, root) = match parsed {
        Ok(options) if options.stdin_json => {
            let event = options
                .host
                .as_deref()
                .zip(options.event.as_deref())
                .and_then(|(host, event)| Event::parse(host, event));
            (event, super::user_root(&options).ok())
        }
        _ => (None, None),
    };
    // Drain stdin so the host never blocks on a full pipe; its content is not needed.
    let mut sink = Vec::new();
    let _ = std::io::stdin()
        .take(MAX_INPUT_BYTES)
        .read_to_end(&mut sink);
    let Some(event) = event else {
        eprintln!("usage: {}", super::USAGE.lines().last().unwrap_or_default());
        println!("{{}}");
        return ExitCode::SUCCESS;
    };
    // Off switch for the plugin hook, like the other documented plugin hook exceptions.
    let off = std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off"));
    let answer = match root {
        Some(root) if !off => decide(event, &root, super::now()),
        _ => event.pass(),
    };
    println!("{answer}");
    ExitCode::SUCCESS
}
