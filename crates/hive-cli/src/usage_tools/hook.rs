//! Host hooks for usage (OV170-053 fix 3, ADR-0032).
//!
//! A tool call or prompt the user asked for is never stopped: at or below a threshold it passes
//! with a one-line notice. Only a Claude Code `PreToolUse` call that starts a subagent or a new
//! session (automatic work) is judged (OV170-234, decision D2): a permit from
//! `hive usage authorize --kind subagent` for this session lets it start, and otherwise that one
//! call is denied only when a measured value is past the user's line before that limit resets.
//! The denial never ends the turn. Usage unknown lets it start with a one-line notice. Before
//! that, a worker start goes through the slot check (OV170-247, `session/slot_start.rs`). The
//! hook writes only a spent permit (usage, or the one pre-stable review of OV170-343) and that
//! check's start count; it never senses or sends
//! anything. A Claude hook
//! input that carries `rate_limits` is read as it is; without the field the stored reading
//! answers (OV170-240). A session whose check `hive usage session --action disable` turned off
//! always passes. So does a start the user told to go ahead (`hive usage monitor continue`), and
//! every start while the automatic limit is off (OV170-298).
use super::reading::{self, Limit, ToolReading};
use super::{effective_limits, evaluate, korean, load_config, tool_name, Verdict};
use crate::session::StartGate;
use crate::usage_control::{reset_time, AutoView};
use crate::usage_monitor::session_choice::{self, Choices};
use crate::user_setup::{SelectedHost, UserSetupConfig};
use hive_core::usage_policy::auto::{AutoBlock, AutoDecision, AutoWindow};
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
    AntigravityPreToolUse,
}

impl Event {
    pub(super) fn parse(host: &str, event: &str) -> Option<Self> {
        match (host, event) {
            ("claude", "PreToolUse") => Some(Self::ClaudePreToolUse),
            ("claude", "UserPromptSubmit") => Some(Self::ClaudeUserPromptSubmit),
            ("antigravity", "PreToolUse") => Some(Self::AntigravityPreToolUse),
            _ => None,
        }
    }

    const fn tool(self) -> SelectedHost {
        match self {
            Self::ClaudePreToolUse | Self::ClaudeUserPromptSubmit => SelectedHost::Claude,
            Self::AntigravityPreToolUse => SelectedHost::Antigravity,
        }
    }

    /// Whether this hook call starts a subagent or another session.
    pub(super) fn starts_subagent(self, input: &Value) -> bool {
        self == Self::ClaudePreToolUse
            && input["tool_name"]
                .as_str()
                .is_some_and(|tool| CLAUDE_SUBAGENT_TOOLS.contains(&tool))
    }

    /// Let the call continue with a one-line notice.
    pub(super) fn notice(self, line: &str) -> Value {
        match self {
            Self::ClaudePreToolUse | Self::ClaudeUserPromptSubmit => {
                json!({"systemMessage": line})
            }
            Self::AntigravityPreToolUse => json!({"decision": "ask", "reason": line}),
        }
    }

    /// The host's answer that changes nothing.
    pub(super) fn pass(self) -> Value {
        match self {
            // Antigravity requires a decision; `ask` keeps its own permission review.
            Self::AntigravityPreToolUse => {
                json!({"decision":"ask","reason":"Hive usage monitor: no usage notice"})
            }
            _ => json!({}),
        }
    }
}

/// Deny one Claude tool call. The turn goes on, so the session itself is never stopped.
fn deny(reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        },
    })
}

/// The notice for a direct call at or below a threshold: it continues.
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
/// (OV170-234, decision D2: unknown never holds work back).
fn unknown_notice(event: Event, korean: bool) -> Value {
    event.notice(if korean {
        "Hive 사용량 모니터: 사용량을 아직 재지 못해 하위 에이전트·세션 시작을 그대로 진행함(시작을 막는 것은 실제로 잰 값이 선을 넘었을 때만)"
    } else {
        "Hive usage monitor: usage is not measured yet, so the subagent or session start goes ahead (only a measured value past your line holds it back)"
    })
}

/// The limit a block names and whether it is used up.
pub(crate) fn held_limit(block: &AutoBlock) -> (Option<Limit>, bool) {
    match block {
        AutoBlock::WeeklyFloor { .. } => (Some(Limit::Weekly), false),
        AutoBlock::Threshold { .. } => (Some(Limit::FiveHour), false),
        AutoBlock::Exhausted { window, .. } => (
            Some(if window == "session" {
                Limit::FiveHour
            } else {
                Limit::Weekly
            }),
            true,
        ),
    }
}

/// Why a subagent or session start is held back: the number, the reset time and one command to
/// go on.
fn held_reason(tool: SelectedHost, block: &AutoBlock, korean: bool) -> String {
    let name = tool_name(tool);
    let tool = tool.as_str();
    match block {
        AutoBlock::WeeklyFloor {
            remaining_percent,
            floor_percent,
            resets_at_unix_seconds,
            ..
        } => past_the_line(
            name,
            tool,
            Limit::Weekly,
            *remaining_percent,
            *floor_percent,
            *resets_at_unix_seconds,
            korean,
        ),
        AutoBlock::Threshold {
            remaining_percent,
            floor_percent,
            resets_at_unix_seconds,
            ..
        } => past_the_line(
            name,
            tool,
            Limit::FiveHour,
            *remaining_percent,
            *floor_percent,
            *resets_at_unix_seconds,
            korean,
        ),
        AutoBlock::Exhausted {
            window,
            resets_at_unix_seconds,
        } => {
            let at = reset_time(Some(*resets_at_unix_seconds), korean);
            if korean {
                format!("Hive가 하위 에이전트·세션을 새로 시작하지 않음(hive.usage-auto-exhausted): {name} {window} 한도 0% 남음. 초기화 시각: {at}. 직접 시킨 작업은 그대로 할 수 있음")
            } else {
                format!("Hive starts no new subagent or session (hive.usage-auto-exhausted): {name} {window} limit has 0% left. Reset time: {at}. Work you ask for directly continues")
            }
        }
    }
}

fn past_the_line(
    name: &str,
    tool: &str,
    limit: Limit,
    remaining: f64,
    floor: u8,
    resets_at: u64,
    korean: bool,
) -> String {
    let code = match limit {
        Limit::Weekly => "hive.usage-auto-weekly-floor",
        Limit::FiveHour => "hive.usage-auto-threshold",
    };
    let (label, limit) = (limit.label(korean), limit.as_str());
    let at = reset_time(Some(resets_at), korean);
    if korean {
        format!("Hive가 하위 에이전트·세션을 새로 시작하지 않음({code}): {name} {label} 남은 {remaining:.0}%로 정한 선 {floor}% 이하. 초기화 시각: {at}. 직접 시킨 작업은 그대로 할 수 있음. 선 변경: hive usage monitor set --tool {tool} --limit {limit} --threshold <0..99>")
    } else {
        format!("Hive starts no new subagent or session ({code}): {name} {label} has {remaining:.0}% left, at or below your {floor}% line. Reset time: {at}. Work you ask for directly continues. Change the line: hive usage monitor set --tool {tool} --limit {limit} --threshold <0..99>")
    }
}

/// The automatic judgment for a subagent or session start (OV170-234, decision D2). It is held
/// back only when a measured value is past the user's line and that limit has not reset
/// yet; the reading's age does not matter, because use inside one window only grows. No
/// reading, no limit with a future reset, or a value that cannot be judged passes with a
/// one-line notice. Pacing alone (a low 5-hour limit that resets soon) never holds it back.
fn subagent(
    event: Event,
    config: &UserSetupConfig,
    input: &Value,
    user_root: &Path,
    stored: Option<&ToolReading>,
    choices: &Choices,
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
    let view = AutoView::from_preferences(&config.usage_monitor, tool.as_str(), None, None);
    match judge_stored(config, tool, stored, &view, now) {
        Some(decision) => decision
            .block
            .filter(|block| {
                let (limit, used_up) = held_limit(block);
                !choices.lets_start(limit, used_up, now)
            })
            .map_or_else(
                || event.pass(),
                |block| {
                    let next = input["session_id"].as_str().map_or_else(String::new, |id| {
                        session_choice::next_step(tool.as_str(), id, held_limit(&block).1, korean)
                    });
                    deny(format!("{}. {next}", held_reason(tool, &block, korean)).trim())
                },
            ),
        None if !choices.advice => event.pass(),
        None => unknown_notice(event, korean),
    }
}

/// Whether the stored reading is past the user's line in a limit that has not reset yet; its
/// `block` names the limit. `None` when there is no such limit or it cannot be judged.
pub(crate) fn judge_stored(
    config: &UserSetupConfig,
    tool: SelectedHost,
    stored: Option<&ToolReading>,
    view: &AutoView,
    now: u64,
) -> Option<AutoDecision> {
    let five_hour_checked = config
        .usage_monitor
        .host_windows
        .iter()
        .find_map(|(selected, windows)| (*selected == tool).then_some(windows.five_hour_limit))
        != Some(false);
    let stored = stored?;
    let windows = Limit::ALL
        .into_iter()
        .filter(|limit| *limit != Limit::FiveHour || five_hour_checked)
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
        .collect::<Vec<_>>();
    if windows.is_empty() {
        return None;
    }
    let mut decision = view.judge(&windows, &[], now).ok()?;
    // A wait for the reset is pacing; here only the user's own line counts.
    decision.wait = None;
    Some(decision.hold_at_threshold(&windows, view.five_hour_threshold, None))
}

/// The `rate_limits` of a Claude hook input as a reading (OV170-240). The official hook
/// reference does not list that field (read 2026-12-24), so an absent, unknown or already reset
/// value is ignored.
pub(crate) fn hook_limits(
    tool: SelectedHost,
    rate_limits: &Value,
    now: u64,
) -> Option<ToolReading> {
    if tool != SelectedHost::Claude {
        return None;
    }
    let mut given = ToolReading::new(tool.as_str(), "claude-hook-input", now);
    for (limit, name) in [(Limit::FiveHour, "five_hour"), (Limit::Weekly, "seven_day")] {
        let window = &rate_limits[name];
        let (Some(used), Some(resets_at)) = (
            window["used_percentage"].as_f64(),
            window["resets_at"].as_u64().filter(|reset| *reset > now),
        ) else {
            continue;
        };
        given = given.with_limit(limit, (100.0 - used).max(0.0), resets_at);
    }
    (!given.limits.is_empty()).then_some(given)
}

/// The stored reading with the `rate_limits` of the hook input on top. The hook only uses it for
/// this answer; it stores nothing.
fn with_hook_limits(
    event: Event,
    input: &Value,
    stored: Option<ToolReading>,
    now: u64,
) -> Option<ToolReading> {
    let Some(mut given) = hook_limits(event.tool(), &input["rate_limits"], now) else {
        return stored;
    };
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

/// Decide one hook answer: first the slot check of a worker start (OV170-247), which holds
/// whatever the usage settings are, then the usage judgment.
pub(super) fn decide(event: Event, input: &Value, user_root: &Path, now: u64) -> Value {
    let config = load_config(user_root);
    let sets_model = event == Event::ClaudePreToolUse
        && input["tool_name"].as_str() == Some(crate::session::SET_MODEL_TOOL);
    let gate = if sets_model || event.starts_subagent(input) {
        let korean = config.as_ref().is_some_and(korean);
        crate::session::judge_start(event.tool().as_str(), input, user_root, korean, now)
    } else if event == Event::ClaudePreToolUse {
        // A subagent never records the permit for a tier 1 review (OV170-343).
        let korean = config.as_ref().is_some_and(korean);
        crate::session::subagent_refusal(input, korean).map_or(StartGate::Pass, StartGate::Refuse)
    } else {
        StartGate::Pass
    };
    let say_korean = config.as_ref().is_some_and(korean);
    match gate {
        StartGate::Pass => usage(event, config, input, user_root, now),
        StartGate::Refuse(reason) => deny(&reason),
        gate @ (StartGate::Notice(_) | StartGate::Review(_)) => {
            let mut answer = usage(event, config, input, user_root, now);
            let line = match gate {
                // A start the usage limit holds back keeps its permit.
                StartGate::Review(_)
                    if answer["hookSpecificOutput"]["permissionDecision"] == "deny" =>
                {
                    return answer
                }
                StartGate::Review(review) => match review.spend(say_korean) {
                    Ok(line) => line,
                    Err(reason) => return deny(&reason),
                },
                StartGate::Notice(line) => line,
                StartGate::Pass | StartGate::Refuse(_) => return answer,
            };
            let line = match answer["systemMessage"].as_str() {
                Some(usage) => format!("{line} · {usage}"),
                None => line,
            };
            answer["systemMessage"] = json!(line);
            answer
        }
    }
}

/// The usage judgment from the saved setup, the hook input and the stored reading.
fn usage(
    event: Event,
    config: Option<UserSetupConfig>,
    input: &Value,
    user_root: &Path,
    now: u64,
) -> Value {
    let Some(config) = config else {
        return event.pass();
    };
    let tool = event.tool();
    if !config.selected_hosts.contains(&tool) || !config.usage_monitor.thresholds_enabled() {
        return event.pass();
    }
    // `hive usage session --action disable` turns the check off for that session (OV170-234).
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
    let stored = with_hook_limits(event, input, reading::read(user_root, tool.as_str()), now);
    let choices = Choices::read(&config, user_root, input["session_id"].as_str(), now);
    if event.starts_subagent(input) {
        if !choices.automatic_limit {
            return event.pass();
        }
        return subagent(
            event,
            &config,
            input,
            user_root,
            stored.as_ref(),
            &choices,
            now,
        );
    }
    if !choices.advice {
        return event.pass();
    }
    let limits = effective_limits(&config.usage_monitor, tool);
    match evaluate(&limits, stored.as_ref(), now) {
        // The user already knows and said to go ahead.
        Verdict::Below(crossings)
            if crossings.iter().all(|crossing| {
                choices.lets_start(Some(crossing.limit), crossing.remaining_percent <= 0.0, now)
            }) =>
        {
            event.pass()
        }
        Verdict::Below(crossings) => event.notice(&auto_notice(tool, &crossings, korean(&config))),
        Verdict::Above | Verdict::Unknown(_) => event.pass(),
    }
}

/// `HIVE_USAGE_MONITOR_HOOK=off` makes every hook answer pass.
pub(super) const OFF_SWITCH: &str = "HIVE_USAGE_MONITOR_HOOK";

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
    // folder, `rate_limits` and, for a worker start, its brief are read from it; the brief is
    // searched for a slot ticket and never stored.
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
