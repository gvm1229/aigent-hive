//! Host hooks that stop a tool at its floor (OV170-053 fix 3).
//!
//! Claude Code: `PreToolUse` denies the tool call and `UserPromptSubmit` blocks the prompt; both
//! also return `continue: false` so the turn ends. Antigravity CLI: `PreInvocation` terminates
//! before the model call and `PreToolUse` denies the tool call. A missing or stale reading, a
//! guard that is off, a tool in `auto` mode, or any error returns the host's "no decision" answer: usage unknown never
//! blocks. The hook only reads; it never writes, senses or sends anything. A Claude hook input that carries
//! `rate_limits` is read as it is; without the field the stored reading answers (OV170-240).
//!
//! `auto` mode after the mode is chosen (OV170-172, decision 31): a direct tool call or prompt
//! is never stopped by a floor; it passes with a notice. Only a tool call that starts a
//! subagent or a new session (automatic work) is judged (OV170-234, decision D2): a permit from
//! `hive usage authorize --kind subagent` for this session lets it start, and otherwise it
//! stops only when a measured value is past the user's line before that limit resets. Usage
//! unknown lets it start with a one-line notice. Spending a permit is the one write the hook
//! makes. `hard-cap` and a setup still waiting for the mode question keep the behavior above.
//! A session whose guard `hive usage session --action disable` turned off always passes.
use super::reading::{self, Limit, ToolReading};
use super::{
    effective_limits, evaluate, floor_stop_enabled, korean, load_config, stop_enabled, tool_name,
    Verdict,
};
use crate::user_setup::{ModeSource, SelectedHost, UserSetupConfig};
use hive_core::usage_guard::auto::{evaluate_auto, AutoBlock, AutoWindow, GuardMode};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_INPUT_BYTES: u64 = 1024 * 1024;

/// Claude Code tools that start a subagent or another session: automatic work (design
/// "자동 실행 허가 검사", row "호스트가 만드는 하위 에이전트"). Antigravity names no such tool
/// in its hook documentation, so none of its tool calls are classified as one.
pub(super) const CLAUDE_SUBAGENT_TOOLS: &[&str] = &[
    "Agent",
    "Task",
    "Workflow",
    "mcp__ccd_session__start_session",
    "mcp__ccd_session__hand_off_to_session",
];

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

    /// Whether this hook call starts a subagent or another session.
    pub(super) fn starts_subagent(self, input: &Value) -> bool {
        self == Self::ClaudePreToolUse
            && input["tool_name"]
                .as_str()
                .is_some_and(|tool| CLAUDE_SUBAGENT_TOOLS.contains(&tool))
    }

    /// Let the call continue with a one-line notice where the host can show one.
    pub(super) fn notice(self, line: &str) -> Value {
        match self {
            Self::ClaudePreToolUse | Self::ClaudeUserPromptSubmit => {
                json!({"systemMessage": line})
            }
            Self::AntigravityPreToolUse => json!({"decision": "ask", "reason": line}),
            // `PreInvocation` has no notice field; the call continues unchanged.
            Self::AntigravityPreInvocation => json!({}),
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

/// The notice for a direct call under a floor in `auto`: it continues.
fn auto_notice(tool: SelectedHost, crossings: &[super::Crossing], korean: bool) -> String {
    let detail = crossings
        .iter()
        .map(|crossing| {
            format!(
                "{} {:.0}%",
                crossing.limit.label(korean),
                crossing.remaining_percent
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let name = tool_name(tool);
    if korean {
        format!(
            "Hive 사용량 자동 조절: {name}의 {detail} 남음. 직접 시킨 작업은 계속하며, 하위 에이전트·루프 같은 자동 작업만 새로 시작하지 않음"
        )
    } else {
        format!(
            "Hive auto pacing: {name} has {detail} left. Work you asked for continues; only automatic work such as subagents and loops starts nothing new"
        )
    }
}

/// The one-line notice when a subagent or session start passes without a usable measurement
/// (OV170-234, decision D2: unknown never stops work).
fn unknown_notice(event: Event, korean: bool) -> Value {
    event.notice(if korean {
        "Hive 사용량 보호: 사용량을 아직 재지 못해 하위 에이전트·세션 시작을 그대로 진행함(멈춤은 실제로 잰 값이 선을 넘었을 때만)"
    } else {
        "Hive usage guard: usage is not measured yet, so the subagent or session start goes ahead (it stops only on a measured value past your line)"
    })
}

/// The stop answer for a measured value past the user's line before its reset: the number,
/// the reset time and one command to go on.
fn subagent_stop(event: Event, tool: SelectedHost, block: &AutoBlock, korean: bool) -> Value {
    let name = tool_name(tool);
    let tool = tool.as_str();
    event.stop(&match (block, korean) {
        (AutoBlock::WeeklyFloor { remaining_percent, floor_percent, .. }, true) => format!(
            "Hive 사용량 보호가 하위 에이전트·세션 시작을 멈춤(hive.usage-auto-weekly-floor): {name} 주간 한도 남은 {remaining_percent:.0}%로 정한 선 {floor_percent}% 이하. 직접 시킨 작업은 그대로 할 수 있음. 선 변경: hive usage-guard set --tool {tool} --limit weekly --threshold <0..99>"
        ),
        (AutoBlock::WeeklyFloor { remaining_percent, floor_percent, .. }, false) => format!(
            "Hive usage guard stopped a subagent or session start (hive.usage-auto-weekly-floor): {name} weekly limit has {remaining_percent:.0}% left, at or below your {floor_percent}% line. Work you ask for directly continues. Change the line: hive usage-guard set --tool {tool} --limit weekly --threshold <0..99>"
        ),
        (AutoBlock::Exhausted { window, resets_at_unix_seconds }, true) => format!(
            "Hive 사용량 보호가 하위 에이전트·세션 시작을 멈춤(hive.usage-auto-exhausted): {name} {window} 한도 0% 남음, 초기화 {}. 직접 시킨 작업은 그대로 할 수 있음. 초기화 뒤 다시 시도",
            crate::discord::utc_time(*resets_at_unix_seconds)
        ),
        (AutoBlock::Exhausted { window, resets_at_unix_seconds }, false) => format!(
            "Hive usage guard stopped a subagent or session start (hive.usage-auto-exhausted): {name} {window} limit has 0% left and resets at {}. Work you ask for directly continues. Retry after the reset",
            crate::discord::utc_time(*resets_at_unix_seconds)
        ),
    })
}

/// The automatic judgment for a subagent or session start in `auto` (OV170-234, decision D2).
/// It stops only when a measured value is past the user's line and that limit has not reset
/// yet; the reading's age does not matter, because use inside one window only grows. No
/// reading, no limit with a future reset, or a value that cannot be judged passes with a
/// one-line notice. Pacing alone (a low 5-hour limit that resets soon) never stops it.
fn subagent(
    event: Event,
    config: &UserSetupConfig,
    input: &Value,
    user_root: &Path,
    stored: Option<&ToolReading>,
    now: u64,
) -> Value {
    let tool = event.tool();
    let korean = korean(config);
    if let (Some(session), Some(cwd)) = (input["session_id"].as_str(), input["cwd"].as_str()) {
        if crate::usage_control::spend_hook_permit(
            Path::new(cwd),
            user_root,
            tool.as_str(),
            session,
            now,
        ) {
            return event.pass();
        }
    }
    let guard = &config.usage_guard;
    let five_hour_guarded = guard
        .host_windows
        .iter()
        .find_map(|(selected, windows)| (*selected == tool).then_some(windows.five_hour_limit))
        != Some(false);
    let windows = stored.map_or_else(Vec::new, |stored| {
        Limit::ALL
            .into_iter()
            .filter(|limit| *limit != Limit::FiveHour || five_hour_guarded)
            .filter_map(|limit| {
                let value = stored.limit(limit)?;
                (value.resets_at_unix_seconds > now).then(|| AutoWindow {
                    name: match limit {
                        Limit::FiveHour => "session",
                        Limit::Weekly => "weekly",
                    }
                    .to_owned(),
                    quota_pool: None,
                    window_minutes: Some(match limit {
                        Limit::FiveHour => 300,
                        Limit::Weekly => 10_080,
                    }),
                    remaining_percent: value.remaining_percent,
                    resets_at_unix_seconds: value.resets_at_unix_seconds,
                })
            })
            .collect::<Vec<_>>()
    });
    if windows.is_empty() {
        return unknown_notice(event, korean);
    }
    match evaluate_auto(
        &windows,
        &[],
        now,
        &guard.auto_settings(tool.as_str()),
        guard.weekly_floor(tool.as_str(), None),
    ) {
        Ok(decision) => match decision.block {
            Some(block) => subagent_stop(event, tool, &block, korean),
            None => event.pass(),
        },
        Err(_) => unknown_notice(event, korean),
    }
}

/// The stored reading with the `rate_limits` of the hook input on top (OV170-240). Hive
/// found no official description of that field for hooks, so an absent, unknown or already reset value is
/// ignored. The hook only uses it for this answer; it stores nothing.
fn with_hook_limits(
    event: Event,
    input: &Value,
    stored: Option<ToolReading>,
    now: u64,
) -> Option<ToolReading> {
    if event.tool() != SelectedHost::Claude {
        return stored;
    }
    let mut given = ToolReading::new(event.tool().as_str(), "claude-hook-input", now);
    for (limit, name) in [(Limit::FiveHour, "five_hour"), (Limit::Weekly, "seven_day")] {
        let window = &input["rate_limits"][name];
        let (Some(used), Some(resets_at)) = (
            window["used_percentage"].as_f64(),
            window["resets_at"].as_u64().filter(|reset| *reset > now),
        ) else {
            continue;
        };
        given = given.with_limit(limit, (100.0 - used).max(0.0), resets_at);
    }
    if given.limits.is_empty() {
        return stored;
    }
    // A limit the input leaves out keeps its stored value while that value can still count.
    if let Some(stored) = stored {
        let fresh = !stored.stale(now);
        for (name, value) in stored.limits {
            if fresh || value.resets_at_unix_seconds > now {
                given.limits.entry(name).or_insert(value);
            }
        }
    }
    Some(given)
}

/// Decide one hook answer from the saved setup, the hook input and the stored reading.
pub(super) fn decide(event: Event, input: &Value, user_root: &Path, now: u64) -> Value {
    let Some(config) = load_config(user_root) else {
        return event.pass();
    };
    let tool = event.tool();
    if !config.selected_hosts.contains(&tool) || !stop_enabled(&config.usage_guard) {
        return event.pass();
    }
    // `hive usage session --action disable` turns the guard off for that session (OV170-234).
    if let (Some(session), Some(cwd)) = (input["session_id"].as_str(), input["cwd"].as_str()) {
        if crate::usage_control::hook_session_disabled(
            Path::new(cwd),
            user_root,
            tool.as_str(),
            session,
        ) {
            return event.pass();
        }
    }
    let limits = effective_limits(&config.usage_guard, tool);
    let stored = with_hook_limits(event, input, reading::read(user_root, tool.as_str()), now);
    let (mode, source) = config.usage_guard.effective_mode(tool.as_str());
    // `auto` with a chosen mode judges subagent starts here (OV170-172); every other `auto`
    // stays quiet because `floor_stop_enabled` keeps typed requests from floor stops (OV170-165).
    if mode == GuardMode::Auto && source != ModeSource::PendingQuestion {
        if event.starts_subagent(input) {
            return subagent(event, &config, input, user_root, stored.as_ref(), now);
        }
        return match evaluate(&limits, stored.as_ref(), now) {
            Verdict::Below(crossings) => {
                event.notice(&auto_notice(tool, &crossings, korean(&config)))
            }
            Verdict::Above | Verdict::Unknown(_) => event.pass(),
        };
    }
    if !floor_stop_enabled(&config.usage_guard, tool) {
        return event.pass();
    }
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
    // Drain stdin so the host never blocks on a full pipe. Only the tool name, session ID,
    // folder and `rate_limits` are read from it.
    let mut sink = Vec::new();
    let _ = std::io::stdin()
        .take(MAX_INPUT_BYTES)
        .read_to_end(&mut sink);
    let input = serde_json::from_slice::<Value>(&sink).unwrap_or(Value::Null);
    let Some(event) = event else {
        eprintln!("usage: {}", super::USAGE.lines().last().unwrap_or_default());
        println!("{{}}");
        return ExitCode::SUCCESS;
    };
    // Off switch for the plugin hook, like the other documented plugin hook exceptions.
    let off = std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off"));
    let answer = match root {
        Some(root) if !off => decide(event, &input, &root, super::now()),
        _ => event.pass(),
    };
    println!("{answer}");
    ExitCode::SUCCESS
}
