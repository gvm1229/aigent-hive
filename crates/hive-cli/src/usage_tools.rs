//! Per-tool usage monitor for every selected host (OV170-053 fix 3, sub-function Aither).
//!
//! Each selected tool (Codex, Claude Code, Antigravity) has its own 5-hour and weekly floors.
//! Hive reads each tool's latest usage only from official surfaces:
//!
//! - Claude Code: the status-line `rate_limits` snapshot, written by `hive usage statusline`.
//! - Antigravity CLI: the statusLine `quota` buckets, written by `hive usage capture`.
//! - Codex: the app-server `account/rateLimits/read` answer.
//!
//! A reading older than 15 minutes, or none, means "usage unknown". A reached floor sends a
//! notice and holds back new automatic work; it never stops a running session or work the user
//! asked for (ADR-0032).
mod codex;
mod hook;
pub(crate) mod measured;
mod notice;
pub(crate) mod reading;
mod session_start;
#[cfg(test)]
mod tests;

use crate::user_setup::{SelectedHost, UsageMonitorPreferences, UserSetupConfig};
use crate::ActionResult;
use hive_core::preferences::ToolUsageLimits;
use reading::{Limit, ToolReading};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::usage_monitor::session_choice::Switches;
pub(crate) use hook::{hook_limits, judge_stored};
pub(crate) use notice::{
    notify_passed_resets, notify_stored, record_reading_and_notify, send_pending,
};
#[cfg(test)]
pub(crate) use notice::{
    notify_passed_resets_with, notify_stored_with, record_with as record_with_for_test,
};

pub(crate) use session_start::session_start_line;

pub(crate) const TOOLS: [SelectedHost; 3] = [
    SelectedHost::Codex,
    SelectedHost::Claude,
    SelectedHost::Antigravity,
];

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

pub(crate) fn parse_tool(value: &str) -> Option<SelectedHost> {
    TOOLS.into_iter().find(|tool| tool.as_str() == value)
}

pub(crate) const fn tool_name(tool: SelectedHost) -> &'static str {
    match tool {
        SelectedHost::Codex => "Codex",
        SelectedHost::Claude => "Claude Code",
        SelectedHost::Antigravity => "Antigravity",
    }
}

/// One tool's floors as Hive applies them, with where they came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct EffectiveLimits {
    /// `None` only for an older per-app choice that left this limit unchecked.
    pub(crate) five_hour: Option<u8>,
    pub(crate) weekly: Option<u8>,
    /// `tools`, `host-windows` (older per-app choice) or `single-threshold` (older single floor).
    pub(crate) origin: &'static str,
}

impl EffectiveLimits {
    pub(crate) const fn floor(&self, limit: Limit) -> Option<u8> {
        match limit {
            Limit::FiveHour => self.five_hour,
            Limit::Weekly => self.weekly,
        }
    }
}

/// Read one tool's floors. Lossless migration on read: a `tools` entry wins; otherwise an older
/// per-app window choice (`host_windows`) keeps its checked limits; otherwise the single legacy
/// threshold applies to both limits. Older keys are never rewritten here.
pub(crate) fn effective_limits(
    prefs: &UsageMonitorPreferences,
    tool: SelectedHost,
) -> EffectiveLimits {
    if let Some(limits) = prefs.tools.get(&tool) {
        return EffectiveLimits {
            five_hour: Some(limits.five_hour_remaining_percent),
            weekly: Some(limits.weekly_remaining_percent),
            origin: "tools",
        };
    }
    if let Some(windows) = prefs.host_windows.get(&tool) {
        if tool == SelectedHost::Antigravity {
            // Antigravity's one older threshold applied to every quota pool.
            let floor = windows
                .weekly_threshold_remaining_percent
                .or(windows.five_hour_threshold_remaining_percent);
            return EffectiveLimits {
                five_hour: floor,
                weekly: floor,
                origin: "host-windows",
            };
        }
        return EffectiveLimits {
            five_hour: windows
                .five_hour_checked()
                .then_some(windows.five_hour_threshold_remaining_percent)
                .flatten(),
            weekly: windows
                .weekly_checked()
                .then_some(windows.weekly_threshold_remaining_percent)
                .flatten(),
            origin: "host-windows",
        };
    }
    EffectiveLimits {
        five_hour: Some(prefs.threshold_remaining_percent),
        weekly: Some(prefs.threshold_remaining_percent),
        origin: "single-threshold",
    }
}

/// The values a `tools` entry starts from when one limit is changed: an unchecked older limit
/// takes the single legacy threshold.
pub(crate) fn stored_or_migrated(
    prefs: &UsageMonitorPreferences,
    tool: SelectedHost,
) -> ToolUsageLimits {
    let limits = effective_limits(prefs, tool);
    ToolUsageLimits {
        five_hour_remaining_percent: limits
            .five_hour
            .unwrap_or(prefs.threshold_remaining_percent),
        weekly_remaining_percent: limits.weekly.unwrap_or(prefs.threshold_remaining_percent),
        auto: prefs.tools.get(&tool).and_then(|limits| limits.auto),
    }
}

/// One limit at or below its floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Crossing {
    pub(crate) limit: Limit,
    pub(crate) remaining_percent: f64,
    pub(crate) floor: u8,
}

/// Hive's view of one tool now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Verdict {
    /// At least one limit is at or below its floor.
    Below(Vec<Crossing>),
    /// Every reported, checked limit is above its floor.
    Above,
    /// No reading, a stale reading, or no current value for any checked limit.
    Unknown(&'static str),
}

/// Compare a reading with the floors. A limit whose reset time has passed has no current value.
///
/// Use inside one Claude limit window only grows, so a stale Claude value at or below its floor
/// still counts until the reset the reading names (OV170-240). A stale value above its floor
/// counts for nothing. Other tools keep the age rule: a Codex limit can refill early.
pub(crate) fn evaluate(
    limits: &EffectiveLimits,
    reading: Option<&ToolReading>,
    now: u64,
) -> Verdict {
    let Some(reading) = reading else {
        return Verdict::Unknown("no-reading");
    };
    let stale = reading.stale(now);
    if stale && reading.tool != SelectedHost::Claude.as_str() {
        return Verdict::Unknown("reading-stale");
    }
    let mut known = false;
    let mut crossings = Vec::new();
    for limit in Limit::ALL {
        let (Some(floor), Some(value)) = (limits.floor(limit), reading.limit(limit)) else {
            continue;
        };
        if value.resets_at_unix_seconds <= now && (stale || value.resets_at_unix_seconds != 0) {
            continue;
        }
        known = true;
        if value.remaining_percent <= f64::from(floor) {
            crossings.push(Crossing {
                limit,
                remaining_percent: value.remaining_percent,
                floor,
            });
        }
    }
    if !crossings.is_empty() {
        Verdict::Below(crossings)
    } else if stale {
        Verdict::Unknown("reading-stale")
    } else if known {
        Verdict::Above
    } else {
        Verdict::Unknown("no-checked-limit-reported")
    }
}

/// `newer` with every limit it leaves out whose stored value is past the user's line and has not
/// reset (OV170-240). Claude Code may leave out one limit on its own, and use inside a limit only
/// grows, so the gap does not undo the crossing. An omitted value above the line is not kept.
pub(crate) fn with_omitted_crossings(
    config: &UserSetupConfig,
    user_root: &Path,
    newer: &ToolReading,
    now: u64,
) -> ToolReading {
    let mut merged = newer.clone();
    let tool = SelectedHost::Claude;
    if newer.tool != tool.as_str() || Limit::ALL.iter().all(|limit| newer.limit(*limit).is_some()) {
        return merged;
    }
    let Some(stored) = reading::read(user_root, tool.as_str()) else {
        return merged;
    };
    let floors = effective_limits(&config.usage_monitor, tool);
    let view = crate::usage_control::AutoView::from_preferences(
        &config.usage_monitor,
        "claude",
        None,
        None,
    );
    for limit in Limit::ALL {
        let Some(value) = stored
            .limit(limit)
            .filter(|value| newer.limit(limit).is_none() && value.resets_at_unix_seconds > now)
        else {
            continue;
        };
        let mut alone = stored.clone();
        alone.limits.retain(|name, _| name == limit.as_str());
        if matches!(evaluate(&floors, Some(&alone), now), Verdict::Below(_))
            || judge_stored(config, tool, Some(&alone), &view, now)
                .is_some_and(|decision| decision.block.is_some())
        {
            merged.limits.insert(limit.as_str().to_owned(), *value);
        }
    }
    merged
}

/// Read the authenticated global setup; `None` when there is none.
pub(crate) fn load_config(user_root: &Path) -> Option<UserSetupConfig> {
    let root = crate::user_install::open_user_root_for_setup(user_root).ok()?;
    let bytes = crate::user_install::read_user_setup_file(
        &root,
        Path::new(reading::SETUP_PATH),
        crate::user_setup::MAX_USER_SETUP_BYTES,
    )
    .ok()??;
    crate::user_setup::parse_and_validate_installed_config(&bytes).ok()
}

pub(crate) fn korean(config: &UserSetupConfig) -> bool {
    config.interface_language == crate::user_setup::InterfaceLanguage::Ko
}

/// What Hive can hold back on one host. Work the user asks for is never stopped anywhere.
const fn surfaces(tool: SelectedHost) -> &'static [&'static str] {
    match tool {
        SelectedHost::Claude => &[
            "hive-automatic-work: new worker slots, loops and automatic resumes are held back at the floor",
            "claude-code-subagents: new subagent and session starts are held back by the Hive plugin hook (PreToolUse)",
            "work-you-ask-for: notice only, never stopped",
        ],
        SelectedHost::Codex | SelectedHost::Antigravity => &[
            "hive-automatic-work: new worker slots, loops and automatic resumes are held back at the floor",
            "host-subagents: not held back; no hook reports their start",
            "work-you-ask-for: notice only, never stopped",
        ],
    }
}

/// One tool's status line for `hive usage monitor status` and `hive doctor`.
pub(crate) fn tool_status(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    now: u64,
) -> Value {
    let prefs = &config.usage_monitor;
    let limits = effective_limits(prefs, tool);
    let reading = reading::read(user_root, tool.as_str());
    let verdict = evaluate(&limits, reading.as_ref(), now);
    let mode = if !prefs.projection_enabled() {
        "off"
    } else if matches!(verdict, Verdict::Unknown(_)) {
        "usage-unknown"
    } else {
        "on"
    };
    let recommendation =
        crate::usage_control::recommend_reading(prefs, tool, reading.as_ref(), now, korean(config));
    let (state, reason, crossings) = match &verdict {
        Verdict::Below(crossings) => ("below-floor", None, crossings.clone()),
        Verdict::Above => ("above-floor", None, Vec::new()),
        Verdict::Unknown(reason) => ("unknown", Some(*reason), Vec::new()),
    };
    json!({
        "tool": tool.as_str(),
        "auto": {
            "effective": prefs.auto_settings(tool.as_str()),
            "weekly_floor": prefs.weekly_floor(tool.as_str(), None),
        },
        "mode": mode,
        "state": state,
        "unknown_reason": reason,
        "recommendation": recommendation.map(|advice| json!({
            "state": advice.state.as_str(),
            "line": advice.line(),
        })),
        "source": reading.as_ref().map(|reading| reading.source.clone()),
        "reading_age_seconds": reading.as_ref().map(|reading| reading.age(now)),
        "stale_after_seconds": reading::STALE_AFTER_SECONDS,
        "limits": Limit::ALL.iter().map(|limit| json!({
            "limit": limit.as_str(),
            "floor_remaining_percent": limits.floor(*limit),
            "remaining_percent": reading.as_ref().and_then(|reading| reading.limit(*limit)).map(|value| value.remaining_percent),
        })).collect::<Vec<_>>(),
        "below": crossings.iter().map(|crossing| crossing.limit.as_str()).collect::<Vec<_>>(),
        "floors_origin": limits.origin,
        "surfaces": surfaces(tool),
        "wrap_up_reminder": crate::usage_monitor::reminder::status(config, tool),
    })
}

/// Every selected tool's status. Empty without a global setup.
pub(crate) fn status_report(user_root: &Path) -> Value {
    let Some(config) = load_config(user_root) else {
        return json!({"configured": false, "tools": []});
    };
    let now = now();
    let tools = TOOLS
        .into_iter()
        .filter(|tool| config.selected_hosts.contains(tool))
        .map(|tool| tool_status(&config, user_root, tool, now))
        .collect::<Vec<_>>();
    json!({
        "configured": true,
        "enabled": config.usage_monitor.projection_enabled(),
        "thresholds_enabled": config.usage_monitor.thresholds_enabled(),
        "advice_enabled": config.usage_monitor.advice_on(),
        "automatic_limit_enabled": config.usage_monitor.automatic_limit_on(),
        "tools": tools,
    })
}

/// A short human summary of each tool: `Claude Code: on (claude-statusline, 2 min old)`, then
/// what to do now when a current value gives advice.
pub(crate) fn status_summary(report: &Value, korean: bool) -> String {
    let lines = report["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| {
            let name = parse_tool(tool["tool"].as_str().unwrap_or_default()).map_or("?", tool_name);
            let mode = tool["mode"].as_str().unwrap_or("unknown");
            let source = tool["source"].as_str().unwrap_or(if korean {
                "기록 없음"
            } else {
                "no reading"
            });
            let age = tool["reading_age_seconds"]
                .as_u64()
                .map_or_else(String::new, |age| {
                    if korean {
                        format!(", {}분 전", age / 60)
                    } else {
                        format!(", {} min old", age / 60)
                    }
                });
            let floors = tool["limits"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|limit| {
                    let label = Limit::parse(limit["limit"].as_str().unwrap_or_default())
                        .map_or("?", |l| l.label(korean));
                    let floor = limit["floor_remaining_percent"]
                        .as_u64()
                        .map_or_else(|| "-".to_owned(), |value| format!("{value}%"));
                    let left = limit["remaining_percent"]
                        .as_f64()
                        .map_or_else(|| "?".to_owned(), |value| format!("{value:.0}%"));
                    if korean {
                        format!("{label} 남은 {left}·하한 {floor}")
                    } else {
                        format!("{label} {left} left, floor {floor}")
                    }
                })
                .collect::<Vec<_>>()
                .join("; ");
            let advice = tool["recommendation"]["line"]
                .as_str()
                .map_or_else(String::new, |line| format!("\n  {line}"));
            let reminder =
                crate::usage_monitor::reminder::status_line(&tool["wrap_up_reminder"], korean)
                    .map_or_else(String::new, |line| format!("\n  {line}"));
            format!("{name}: {mode} ({source}{age}) — {floors}{reminder}{advice}")
        })
        .collect::<Vec<_>>();
    lines.join("\n")
}

struct Options {
    user_root: Option<PathBuf>,
    tool: Option<String>,
    limit: Option<String>,
    threshold: Option<String>,
    auto: Option<String>,
    advice: Option<String>,
    automatic_limit: Option<String>,
    session: Option<String>,
    host: Option<String>,
    event: Option<String>,
    stdin_json: bool,
}

fn parse_options(arguments: &[String]) -> Result<Options, String> {
    let mut options = Options {
        user_root: None,
        tool: None,
        limit: None,
        threshold: None,
        auto: None,
        advice: None,
        automatic_limit: None,
        session: None,
        host: None,
        event: None,
        stdin_json: false,
    };
    let mut index = 0;
    while index < arguments.len() {
        let key = arguments[index].as_str();
        if key == "--stdin-json" {
            options.stdin_json = true;
            index += 1;
            continue;
        }
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| format!("{key} requires a value"))?
            .clone();
        let slot = match key {
            "--user-root" => {
                options.user_root = Some(PathBuf::from(value));
                index += 2;
                continue;
            }
            "--tool" => &mut options.tool,
            "--limit" => &mut options.limit,
            "--threshold" => &mut options.threshold,
            "--auto" => &mut options.auto,
            "--advice" => &mut options.advice,
            "--automatic-limit" => &mut options.automatic_limit,
            "--session" => &mut options.session,
            "--host" => &mut options.host,
            "--event" => &mut options.event,
            "--output" if value == "json" => {
                index += 2;
                continue;
            }
            _ => return Err(format!("unknown option: {key}")),
        };
        if slot.replace(value).is_some() {
            return Err(format!("{key} was given twice"));
        }
        index += 2;
    }
    Ok(options)
}

fn user_root(options: &Options) -> Result<PathBuf, String> {
    options
        .user_root
        .clone()
        .map_or_else(crate::user_install::resolve_user_root_path, Ok)
}

pub(crate) const USAGE: &str = "hive usage monitor status [--refresh] [--user-root <dir>] [--output json]
hive usage monitor set --tool <claude|codex|antigravity> --limit <five-hour|weekly> --threshold <0..99> [--user-root <dir>] [--output json]
hive usage monitor set --auto <key>=<value> [--tool <claude|codex|antigravity>] [--user-root <dir>] [--output json]
hive usage monitor set [--advice <on|off>] [--automatic-limit <on|off>] [--session <id>] [--user-root <dir>] [--output json]
hive usage monitor hook --host <claude|antigravity> --event <PreToolUse|UserPromptSubmit> --stdin-json [--user-root <dir>]
";

fn result(
    code: &'static str,
    message: String,
    exit_code: u8,
    data: Value,
    changed: Vec<String>,
    next: Option<String>,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "SetUsageMonitor",
        status: if exit_code == 0 { "success" } else { "error" },
        exit_code,
        code,
        message,
        changed_paths: changed,
        evidence: Vec::new(),
        next_action: next,
        data: Some(data),
    }
}

/// `hive usage monitor hook`.
pub(crate) fn run_hook(arguments: &[String]) -> ExitCode {
    hook::run(arguments)
}

fn invalid(message: String) -> ActionResult {
    result(
        "hive.invalid-input",
        message,
        2,
        json!({"usage": USAGE}),
        Vec::new(),
        None,
    )
}

/// The per-tool half of `hive usage monitor status`; `refresh` reads Codex once first.
pub(crate) fn report(user_root: &Path, refresh: bool) -> Value {
    let refreshed = if refresh {
        codex::refresh_official(user_root, now())
    } else {
        Value::Null
    };
    let mut report = status_report(user_root);
    report["codex_refresh"] = refreshed;
    report
}

/// `hive usage monitor set`.
pub(crate) fn run_set(arguments: &[String]) -> ActionResult {
    let options = match parse_options(arguments) {
        Ok(options) => options,
        Err(message) => return invalid(message),
    };
    if options.advice.is_some() || options.automatic_limit.is_some() {
        return run_set_switches(&options);
    }
    if options.session.is_some() {
        return invalid("--session needs --advice or --automatic-limit".to_owned());
    }
    if let Some(setting) = &options.auto {
        return run_set_auto(&options, setting);
    }
    let Some(tool) = options.tool.as_deref().and_then(parse_tool) else {
        return invalid("--tool must be claude, codex or antigravity".to_owned());
    };
    let (Some(limit), Some(threshold)) = (&options.limit, &options.threshold) else {
        return invalid("give --limit with --threshold, or --auto".to_owned());
    };
    let Some(limit) = Limit::parse(limit) else {
        return invalid("--limit must be five-hour or weekly".to_owned());
    };
    let Some(percent) = threshold.parse::<u8>().ok().filter(|value| *value <= 99) else {
        return invalid("--threshold must be an integer from 0 to 99".to_owned());
    };
    let five_hour = limit == Limit::FiveHour;
    let root = match user_root(&options) {
        Ok(root) => root,
        Err(message) => return invalid(message),
    };
    let korean = load_config(&root).is_some_and(|config| korean(&config));
    match crate::user_setup::set_tool_floor(&root, tool, five_hour, percent) {
        Ok(update) => {
            let name = tool_name(tool);
            let before = if five_hour {
                update.previous.five_hour_remaining_percent
            } else {
                update.previous.weekly_remaining_percent
            };
            let message = if korean {
                format!(
                    "{name} {} 하한: 남은 {before}% → {percent}%",
                    limit.label(true)
                )
            } else {
                format!(
                    "{name} {} floor: {before}% left → {percent}%",
                    limit.label(false)
                )
            };
            result(
                if update.changed_paths.is_empty() {
                    "hive.usage-monitor-unchanged"
                } else {
                    "hive.usage-monitor-updated"
                },
                message,
                0,
                json!({
                    "tool": tool.as_str(),
                    "previous": update.previous,
                    "current": update.current,
                }),
                update.changed_paths,
                None,
            )
        }
        Err(message) => result(
            "hive.usage-monitor-set-failed",
            message,
            3,
            json!({"tool": tool.as_str()}),
            Vec::new(),
            None,
        ),
    }
}

/// `hive usage monitor set --advice|--automatic-limit`: for every session, or for one
/// (OV170-298). It needs no project, so it works in every folder.
fn run_set_switches(options: &Options) -> ActionResult {
    if options.tool.is_some()
        || options.limit.is_some()
        || options.threshold.is_some()
        || options.auto.is_some()
    {
        return invalid(
            "give --advice and --automatic-limit without --tool, --limit, --threshold or --auto"
                .to_owned(),
        );
    }
    let switch = |value: &Option<String>| match value.as_deref() {
        None => Ok(None),
        Some("on") => Ok(Some(true)),
        Some("off") => Ok(Some(false)),
        Some(_) => Err("--advice and --automatic-limit accept on or off".to_owned()),
    };
    let (advice, automatic_limit) =
        match (switch(&options.advice), switch(&options.automatic_limit)) {
            (Ok(advice), Ok(limit)) => (advice, limit),
            (Err(message), _) | (_, Err(message)) => return invalid(message),
        };
    let root = match user_root(options) {
        Ok(root) => root,
        Err(message) => return invalid(message),
    };
    if let Err(message) = crate::user_install::reject_dot_hive_user_root(&root) {
        return invalid(message);
    }
    let korean = load_config(&root).is_some_and(|config| korean(&config));
    let change = Switches {
        advice,
        automatic_limit,
    };
    let changed = match &options.session {
        Some(session) => {
            crate::usage_monitor::reminder::switch_session(&root, session, change, now())
                .map(|path| vec![path])
        }
        None => crate::user_setup::set_usage_switches(&root, advice, automatic_limit),
    };
    let data = json!({
        "scope": if options.session.is_some() { "session" } else { "every-session" },
        "advice": advice,
        "automatic_limit": automatic_limit,
    });
    match changed {
        Ok(paths) => result(
            if paths.is_empty() {
                "hive.usage-monitor-unchanged"
            } else {
                "hive.usage-monitor-updated"
            },
            switch_message(change, options.session.is_some(), korean),
            0,
            data,
            paths,
            None,
        ),
        Err(message) => result(
            "hive.usage-monitor-set-failed",
            message,
            3,
            data,
            Vec::new(),
            None,
        ),
    }
}

fn switch_message(change: Switches, one_session: bool, korean: bool) -> String {
    let word = |on: bool| match (on, korean) {
        (true, true) => "켬",
        (false, true) => "끔",
        (true, false) => "on",
        (false, false) => "off",
    };
    let (advice, limit, scope) = match (korean, one_session) {
        (true, true) => ("사용량 제안", "자동 작업 제한", "이 세션"),
        (true, false) => ("사용량 제안", "자동 작업 제한", "모든 세션"),
        (false, true) => ("usage advice", "automatic work limit", "This session"),
        (false, false) => ("usage advice", "automatic work limit", "Every session"),
    };
    let parts = [(advice, change.advice), (limit, change.automatic_limit)]
        .into_iter()
        .filter_map(|(name, on)| on.map(|on| format!("{name} {}", word(on))))
        .collect::<Vec<_>>();
    format!("{scope}: {}", parts.join(", "))
}

/// `hive usage monitor set --auto` (OV170-165).
fn run_set_auto(options: &Options, setting: &str) -> ActionResult {
    if options.limit.is_some() || options.threshold.is_some() {
        return invalid("give --auto alone, without --limit or --threshold".to_owned());
    }
    let tool = match options.tool.as_deref() {
        None => None,
        Some(value) => match parse_tool(value) {
            Some(tool) => Some(tool),
            None => return invalid("--tool must be claude, codex or antigravity".to_owned()),
        },
    };
    let Some((key, value)) = setting.split_once('=') else {
        return invalid(
            "--auto needs <key>=<value>, for example weekly_floor_percent=10".to_owned(),
        );
    };
    let Some(value) = serde_json::from_str::<Value>(value)
        .ok()
        .filter(Value::is_number)
    else {
        return invalid("--auto value must be a number".to_owned());
    };
    let root = match user_root(options) {
        Ok(root) => root,
        Err(message) => return invalid(message),
    };
    let korean = load_config(&root).is_some_and(|config| korean(&config));
    match crate::user_setup::set_usage_auto(&root, tool, key, &value) {
        Ok(update) => {
            let every = if korean {
                "모든 도구"
            } else {
                "every tool"
            };
            let scope = tool.map_or(every, tool_name);
            result(
                if update.changed_paths.is_empty() {
                    "hive.usage-monitor-unchanged"
                } else {
                    "hive.usage-monitor-updated"
                },
                if korean {
                    format!("{scope} 자동 조절 설정 {key} = {value}")
                } else {
                    format!("{scope} auto pacing setting {key} = {value}")
                },
                0,
                json!({
                    "tool": tool.map(SelectedHost::as_str),
                    "previous": update.previous,
                    "current": update.current,
                }),
                update.changed_paths,
                None,
            )
        }
        Err(message) => result(
            "hive.usage-monitor-set-failed",
            message,
            3,
            json!({"tool": tool.map(SelectedHost::as_str)}),
            Vec::new(),
            None,
        ),
    }
}

/// The whole answer of the Claude `PreToolUse` hook, for tests of the gates it asks.
#[cfg(test)]
pub(crate) fn hook_answer(
    input: &serde_json::Value,
    user_root: &std::path::Path,
    now: u64,
) -> serde_json::Value {
    hook::decide(hook::Event::ClaudePreToolUse, input, user_root, now)
}
