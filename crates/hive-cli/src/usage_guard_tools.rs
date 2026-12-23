//! Per-tool usage guard for every selected host (OV170-053 fix 3, sub-function Aither).
//!
//! Each selected tool (Codex, Claude Code, Antigravity) has its own 5-hour and weekly floors.
//! The guard reads each tool's latest usage only from official surfaces:
//!
//! - Claude Code: the status-line `rate_limits` snapshot, written by `hive usage statusline`.
//! - Antigravity CLI: the statusLine `quota` buckets, written by `hive usage capture`.
//! - Codex: the app-server `account/rateLimits/read` answer.
//!
//! A reading older than 15 minutes, or none, means "usage unknown": nothing is blocked.
//! Stopping uses only official stop paths: Claude Code hooks, Antigravity CLI hooks, and the
//! Codex app-server `turn/interrupt` for turns Hive started. Stopping Codex Desktop work over
//! its private `codex-ipc` protocol is a separate opt-in, off by default.
mod codex;
mod hook;
mod notice;
pub(crate) mod reading;
#[cfg(test)]
mod tests;

use crate::user_setup::{SelectedHost, UsageGuardPreferences, UserSetupConfig};
use crate::{emit_action_result, ActionResult};
use hive_core::preferences::ToolUsageLimits;
use reading::{Limit, ToolReading};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use notice::{
    notify_passed_resets, notify_stored, record_reading_and_notify, record_reading_announced,
};
#[cfg(test)]
pub(crate) use notice::{
    notify_passed_resets_with, notify_stored_with, record_with as record_with_for_test,
};

/// The unofficial-protocol warning shown wherever Codex Desktop stop can be turned on.
pub(crate) const DESKTOP_STOP_WARNING_EN: &str =
    "unofficial: uses Codex Desktop's private local protocol; may break on any app update";
pub(crate) const DESKTOP_STOP_WARNING_KO: &str =
    "비공식: Codex Desktop의 공개되지 않은 로컬 통신 방식을 사용하며, 앱이 갱신될 때마다 작동하지 않을 수 있음";
pub(crate) const DESKTOP_STOP_ENABLE: &str = "hive usage-guard set --tool codex --desktop-stop on";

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

/// One tool's floors as the guard applies them, with where they came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct EffectiveLimits {
    /// `None` only for an older per-app choice that left this limit unguarded.
    pub(crate) five_hour: Option<u8>,
    pub(crate) weekly: Option<u8>,
    pub(crate) desktop_stop: bool,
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
/// per-app window choice (`host_windows`) keeps its guarded limits; otherwise the single legacy
/// threshold applies to both limits. Older keys are never rewritten here.
pub(crate) fn effective_limits(
    guard: &UsageGuardPreferences,
    tool: SelectedHost,
) -> EffectiveLimits {
    if let Some(limits) = guard.tools.get(&tool) {
        return EffectiveLimits {
            five_hour: Some(limits.five_hour_remaining_percent),
            weekly: Some(limits.weekly_remaining_percent),
            desktop_stop: limits.desktop_stop,
            origin: "tools",
        };
    }
    if let Some(windows) = guard.host_windows.get(&tool) {
        if tool == SelectedHost::Antigravity {
            // Antigravity's one older threshold applied to every quota pool.
            let floor = windows
                .weekly_stop_remaining_percent
                .or(windows.five_hour_stop_remaining_percent);
            return EffectiveLimits {
                five_hour: floor,
                weekly: floor,
                desktop_stop: false,
                origin: "host-windows",
            };
        }
        return EffectiveLimits {
            five_hour: windows
                .five_hour_guarded()
                .then_some(windows.five_hour_stop_remaining_percent)
                .flatten(),
            weekly: windows
                .weekly_guarded()
                .then_some(windows.weekly_stop_remaining_percent)
                .flatten(),
            desktop_stop: false,
            origin: "host-windows",
        };
    }
    EffectiveLimits {
        five_hour: Some(guard.stop_remaining_percent),
        weekly: Some(guard.stop_remaining_percent),
        desktop_stop: false,
        origin: "single-threshold",
    }
}

/// The values a `tools` entry starts from when one limit is changed: an unguarded older limit
/// takes the single legacy threshold.
pub(crate) fn stored_or_migrated(
    guard: &UsageGuardPreferences,
    tool: SelectedHost,
) -> ToolUsageLimits {
    let limits = effective_limits(guard, tool);
    let stored = guard.tools.get(&tool);
    ToolUsageLimits {
        five_hour_remaining_percent: limits.five_hour.unwrap_or(guard.stop_remaining_percent),
        weekly_remaining_percent: limits.weekly.unwrap_or(guard.stop_remaining_percent),
        desktop_stop: limits.desktop_stop,
        mode: stored.and_then(|limits| limits.mode),
        auto: stored.and_then(|limits| limits.auto),
    }
}

/// Whether the guard may stop work: the master switch and a threshold check are on.
pub(crate) fn stop_enabled(guard: &UsageGuardPreferences) -> bool {
    guard.projection_enabled()
        && (guard.threshold_enabled()
            || guard
                .policy
                .as_ref()
                .is_some_and(|policy| policy.effective_midway().threshold_enabled))
}

/// Whether the fixed floors may stop this tool: the guard may stop work and the tool's mode is
/// `hard-cap`. In `auto` a request the user typed is never refused (OV170-165), so the host
/// hooks and the Codex interrupt stay quiet; automatic work is held by the dispatch preflight.
pub(crate) fn floor_stop_enabled(guard: &UsageGuardPreferences, tool: SelectedHost) -> bool {
    stop_enabled(guard)
        && guard.effective_mode(tool.as_str()).0 != hive_core::usage_guard::auto::GuardMode::Auto
}

/// One limit at or below its floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Crossing {
    pub(crate) limit: Limit,
    pub(crate) remaining_percent: f64,
    pub(crate) floor: u8,
}

/// The guard's view of one tool now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Verdict {
    /// At least one limit is at or below its floor.
    Below(Vec<Crossing>),
    /// Every reported, guarded limit is above its floor.
    Above,
    /// No reading, a stale reading, or no current value for any guarded limit.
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
        Verdict::Unknown("no-guarded-limit-reported")
    }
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

/// Whether Antigravity global hooks or the Hive plugin hooks file holds the usage-guard hook.
fn antigravity_hook_registered(user_root: &Path) -> bool {
    [
        ".gemini/config/hooks.json",
        ".gemini/config/plugins/aigent-hive/hooks.json",
    ]
    .iter()
    .any(|relative| {
        std::fs::read(user_root.join(relative))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .is_some_and(|text| text.contains("hive usage-guard hook --host antigravity"))
    })
}

/// How the guard can act on one tool, independent of the current reading.
fn stop_path(
    tool: SelectedHost,
    limits: &EffectiveLimits,
    user_root: &Path,
) -> (&'static str, Vec<&'static str>) {
    match tool {
        SelectedHost::Claude => (
            "auto-stop",
            vec![
                "claude-code-cli: auto-stop by Hive plugin hooks (PreToolUse deny, UserPromptSubmit block, continue:false)",
                "claude-desktop-code-tab: auto-stop by the same hooks",
                "claude-desktop-chat-and-web: not covered (no Hive hooks there)",
            ],
        ),
        SelectedHost::Antigravity => {
            let registered = antigravity_hook_registered(user_root);
            (
                if registered { "auto-stop" } else { "notice-only" },
                vec![
                    if registered {
                        "antigravity-cli: auto-stop by hooks (PreInvocation terminate, PreToolUse deny)"
                    } else {
                        "antigravity-cli: notice-only until plugin or ~/.gemini/config/hooks.json registers `hive usage-guard hook --host antigravity`"
                    },
                    if registered {
                        "antigravity-ide-and-app: plugin hooks configured; live PC turn verification pending"
                    } else {
                        "antigravity-ide-and-app: notice-only until hooks are proven to fire there on a real PC"
                    },
                ],
            )
        }
        SelectedHost::Codex => (
            if limits.desktop_stop { "auto-stop" } else { "notice-only" },
            vec![
                "codex-hive-turns: auto-stop by app-server turn/interrupt, only for turns Hive started",
                if limits.desktop_stop {
                    "codex-desktop: auto-stop over codex-ipc (unofficial: uses Codex Desktop's private local protocol; may break on any app update)"
                } else {
                    "codex-desktop: notice-only; enable stop with `hive usage-guard set --tool codex --desktop-stop on` (unofficial protocol)"
                },
                "codex-cli-and-other-turns: notice-only",
            ],
        ),
    }
}

/// One tool's status line for `hive usage-guard status` and `hive doctor`.
pub(crate) fn tool_status(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    now: u64,
) -> Value {
    let guard = &config.usage_guard;
    let limits = effective_limits(guard, tool);
    let reading = reading::read(user_root, tool.as_str());
    let verdict = evaluate(&limits, reading.as_ref(), now);
    let (path_mode, surfaces) = stop_path(tool, &limits, user_root);
    let mode = if !guard.projection_enabled() {
        "off"
    } else if matches!(verdict, Verdict::Unknown(_)) {
        "usage-unknown"
    } else if !floor_stop_enabled(guard, tool) {
        "notice-only"
    } else {
        path_mode
    };
    let (state, reason, crossings) = match &verdict {
        Verdict::Below(crossings) => ("below-floor", None, crossings.clone()),
        Verdict::Above => ("above-floor", None, Vec::new()),
        Verdict::Unknown(reason) => ("unknown", Some(*reason), Vec::new()),
    };
    let (guard_mode, guard_mode_source) = guard.effective_mode(tool.as_str());
    json!({
        "tool": tool.as_str(),
        "guard_mode": guard_mode.as_str(),
        "guard_mode_source": guard_mode_source.as_str(),
        "auto": (guard_mode == hive_core::usage_guard::auto::GuardMode::Auto).then(|| json!({
            "effective": guard.auto_settings(tool.as_str()),
            "weekly_floor": guard.weekly_floor(tool.as_str(), None),
        })),
        "mode": mode,
        "stop_path": path_mode,
        "state": state,
        "unknown_reason": reason,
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
        "desktop_stop": (tool == SelectedHost::Codex).then_some(limits.desktop_stop),
        "surfaces": surfaces,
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
        "guard_mode": config.usage_guard.mode.map(hive_core::usage_guard::auto::GuardMode::as_str),
        "mode_question_pending": config.usage_guard.mode.is_none(),
        "enabled": config.usage_guard.projection_enabled(),
        "stop_enabled": stop_enabled(&config.usage_guard),
        "tools": tools,
    })
}

/// A short human summary of each tool: `Claude Code: auto-stop (claude-statusline, 2 min old)`.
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
            let guard_mode = match (tool["guard_mode"].as_str(), korean) {
                (Some("auto"), true) => "자동 조절",
                (Some("auto"), false) => "auto pacing",
                (_, true) if tool["guard_mode_source"] == "pending-question" => {
                    "고정 하한(방식 선택 대기)"
                }
                (_, false) if tool["guard_mode_source"] == "pending-question" => {
                    "hard cap (mode question pending)"
                }
                (_, true) => "고정 하한",
                (_, false) => "hard cap",
            };
            format!("{name}: {guard_mode}, {mode} ({source}{age}) — {floors}")
        })
        .collect::<Vec<_>>();
    lines.join("\n")
}

/// The update report line (spec 3, codex-ipc): shown once after an update when Codex is
/// selected and its desktop stop is off.
pub(crate) fn desktop_stop_update_line(user_root: &Path) -> Option<String> {
    let config = load_config(user_root)?;
    if !config.selected_hosts.contains(&SelectedHost::Codex)
        || effective_limits(&config.usage_guard, SelectedHost::Codex).desktop_stop
    {
        return None;
    }
    let marker = user_root.join(".hive/state/usage-guard-desktop-stop-default-off");
    if marker.exists() {
        return None;
    }
    std::fs::create_dir_all(marker.parent()?).ok()?;
    std::fs::write(&marker, b"shown\n").ok()?;
    Some(if korean(&config) {
        format!("Codex Desktop 작업 중단(codex-ipc)은 이제 기본으로 꺼져 있음(알림만). 켜기: `{DESKTOP_STOP_ENABLE}` ({DESKTOP_STOP_WARNING_KO})")
    } else {
        format!("Codex Desktop stop (codex-ipc) is now off by default (notice only). Enable: `{DESKTOP_STOP_ENABLE}` ({DESKTOP_STOP_WARNING_EN})")
    })
}

struct Options {
    user_root: Option<PathBuf>,
    tool: Option<String>,
    limit: Option<String>,
    threshold: Option<String>,
    desktop_stop: Option<String>,
    guard_mode: Option<String>,
    auto: Option<String>,
    host: Option<String>,
    event: Option<String>,
    stdin_json: bool,
    refresh: bool,
}

fn parse_options(arguments: &[String]) -> Result<Options, String> {
    let mut options = Options {
        user_root: None,
        tool: None,
        limit: None,
        threshold: None,
        desktop_stop: None,
        guard_mode: None,
        auto: None,
        host: None,
        event: None,
        stdin_json: false,
        refresh: false,
    };
    let mut index = 0;
    while index < arguments.len() {
        let key = arguments[index].as_str();
        match key {
            "--stdin-json" => {
                options.stdin_json = true;
                index += 1;
                continue;
            }
            "--refresh" => {
                options.refresh = true;
                index += 1;
                continue;
            }
            _ => {}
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
            "--desktop-stop" => &mut options.desktop_stop,
            "--mode" => &mut options.guard_mode,
            "--auto" => &mut options.auto,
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

pub(crate) const USAGE: &str = "hive usage-guard status [--refresh] [--user-root <dir>] [--output json]
hive usage-guard set --tool <claude|codex|antigravity> --limit <five-hour|weekly> --threshold <0..99> [--user-root <dir>] [--output json]
hive usage-guard set --tool codex --desktop-stop <on|off> [--user-root <dir>] [--output json]
hive usage-guard set --mode <auto|hard-cap> [--tool <claude|codex|antigravity>] [--user-root <dir>] [--output json]
hive usage-guard set --auto <key>=<value> [--tool <claude|codex|antigravity>] [--user-root <dir>] [--output json]
hive usage-guard hook --host <claude|antigravity> --event <PreToolUse|UserPromptSubmit|PreInvocation> --stdin-json [--user-root <dir>]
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
        action: "UsageGuardTools",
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

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    match arguments.first().map(String::as_str) {
        Some("hook") => hook::run(&arguments[1..]),
        Some("--help" | "-h") | None => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("status") => emit_action_result(&run_status(&arguments[1..])),
        Some("set") => emit_action_result(&run_set(&arguments[1..])),
        Some(other) => emit_action_result(&result(
            "hive.invalid-input",
            format!("unknown usage-guard action: {other}"),
            2,
            json!({"usage": USAGE}),
            Vec::new(),
            None,
        )),
    }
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

fn run_status(arguments: &[String]) -> ActionResult {
    let options = match parse_options(arguments) {
        Ok(options) => options,
        Err(message) => return invalid(message),
    };
    let root = match user_root(&options) {
        Ok(root) => root,
        Err(message) => return invalid(message),
    };
    let mut refreshed = Value::Null;
    if options.refresh {
        refreshed = codex::refresh_official(&root, now());
    }
    let mut report = status_report(&root);
    report["codex_refresh"] = refreshed;
    let korean = load_config(&root).is_some_and(|config| korean(&config));
    let summary = status_summary(&report, korean);
    let configured = report["configured"] == true;
    result(
        if configured {
            "hive.usage-guard-tools-status"
        } else {
            "hive.usage-guard-not-configured"
        },
        if configured {
            summary
        } else if korean {
            "전역 Hive 설정이 없어 사용량 보호 대상 도구가 없음".to_owned()
        } else {
            "no global Hive setup; no tool is guarded".to_owned()
        },
        0,
        report,
        Vec::new(),
        (!configured).then(|| "hive setup --scope user --section usage".to_owned()),
    )
}

fn run_set(arguments: &[String]) -> ActionResult {
    let options = match parse_options(arguments) {
        Ok(options) => options,
        Err(message) => return invalid(message),
    };
    if options.guard_mode.is_some() || options.auto.is_some() {
        return run_set_mode(&options);
    }
    let Some(tool) = options.tool.as_deref().and_then(parse_tool) else {
        return invalid("--tool must be claude, codex or antigravity".to_owned());
    };
    let change = match (&options.limit, &options.threshold, &options.desktop_stop) {
        (Some(limit), Some(threshold), None) => {
            let Some(limit) = Limit::parse(limit) else {
                return invalid("--limit must be five-hour or weekly".to_owned());
            };
            let Some(percent) = threshold.parse::<u8>().ok().filter(|value| *value <= 99) else {
                return invalid("--threshold must be an integer from 0 to 99".to_owned());
            };
            crate::user_setup::ToolGuardChange::Threshold {
                five_hour: limit == Limit::FiveHour,
                percent,
            }
        }
        (None, None, Some(value)) => match value.as_str() {
            "on" => crate::user_setup::ToolGuardChange::DesktopStop(true),
            "off" => crate::user_setup::ToolGuardChange::DesktopStop(false),
            _ => return invalid("--desktop-stop must be on or off".to_owned()),
        },
        _ => {
            return invalid(
                "give either --limit with --threshold, or --desktop-stop (codex only)".to_owned(),
            )
        }
    };
    let root = match user_root(&options) {
        Ok(root) => root,
        Err(message) => return invalid(message),
    };
    let korean = load_config(&root).is_some_and(|config| korean(&config));
    match crate::user_setup::set_tool_guard(&root, tool, change) {
        Ok(update) => {
            let name = tool_name(tool);
            let message = match change {
                crate::user_setup::ToolGuardChange::Threshold { five_hour, percent } => {
                    let limit = if five_hour { Limit::FiveHour } else { Limit::Weekly };
                    let before = if five_hour {
                        update.previous.five_hour_remaining_percent
                    } else {
                        update.previous.weekly_remaining_percent
                    };
                    if korean {
                        format!("{name} {} 하한: 남은 {before}% → {percent}%", limit.label(true))
                    } else {
                        format!("{name} {} floor: {before}% left → {percent}%", limit.label(false))
                    }
                }
                crate::user_setup::ToolGuardChange::DesktopStop(on) => match (on, korean) {
                    (true, true) => format!("Codex Desktop 작업 중단 켬. {DESKTOP_STOP_WARNING_KO}"),
                    (true, false) => format!("Codex Desktop stop is on. {DESKTOP_STOP_WARNING_EN}"),
                    (false, true) => format!("Codex Desktop 작업 중단 끔. Codex Desktop은 알림만. 다시 켜기: `{DESKTOP_STOP_ENABLE}`"),
                    (false, false) => format!("Codex Desktop stop is off; Codex Desktop is notice-only. Enable again: `{DESKTOP_STOP_ENABLE}`"),
                },
            };
            result(
                if update.changed_paths.is_empty() {
                    "hive.usage-guard-unchanged"
                } else {
                    "hive.usage-guard-updated"
                },
                message,
                0,
                json!({
                    "tool": tool.as_str(),
                    "previous": update.previous,
                    "current": update.current,
                    "warning": matches!(change, crate::user_setup::ToolGuardChange::DesktopStop(true))
                        .then_some(json!({"en": DESKTOP_STOP_WARNING_EN, "ko": DESKTOP_STOP_WARNING_KO})),
                }),
                update.changed_paths,
                None,
            )
        }
        Err(message) => result(
            "hive.usage-guard-set-failed",
            message,
            3,
            json!({"tool": tool.as_str()}),
            Vec::new(),
            None,
        ),
    }
}

/// `hive usage-guard set --mode` and `--auto` (OV170-165).
#[allow(clippy::too_many_lines)]
fn run_set_mode(options: &Options) -> ActionResult {
    if options.limit.is_some() || options.threshold.is_some() || options.desktop_stop.is_some() {
        return invalid(
            "give --mode or --auto alone, without --limit, --threshold or --desktop-stop"
                .to_owned(),
        );
    }
    let tool = match options.tool.as_deref() {
        None => None,
        Some(value) => match parse_tool(value) {
            Some(tool) => Some(tool),
            None => return invalid("--tool must be claude, codex or antigravity".to_owned()),
        },
    };
    let change = match (&options.guard_mode, &options.auto) {
        (Some(mode), None) => match hive_core::usage_guard::auto::GuardMode::parse(mode) {
            Some(mode) => crate::user_setup::UsageModeChange::Mode(mode),
            None => return invalid("--mode must be auto or hard-cap".to_owned()),
        },
        (None, Some(setting)) => {
            let Some((key, value)) = setting.split_once('=') else {
                return invalid(
                    "--auto needs <key>=<value>, for example weekly_floor_percent=10".to_owned(),
                );
            };
            let Ok(value) = serde_json::from_str::<Value>(value) else {
                return invalid("--auto value must be a number".to_owned());
            };
            if !value.is_number() {
                return invalid("--auto value must be a number".to_owned());
            }
            crate::user_setup::UsageModeChange::Auto {
                key: key.to_owned(),
                value,
            }
        }
        _ => return invalid("give either --mode or --auto".to_owned()),
    };
    let root = match user_root(options) {
        Ok(root) => root,
        Err(message) => return invalid(message),
    };
    let korean = load_config(&root).is_some_and(|config| korean(&config));
    match crate::user_setup::set_usage_mode(&root, tool, &change) {
        Ok(update) => {
            let scope = tool.map_or(
                if korean {
                    "모든 도구"
                } else {
                    "every tool"
                },
                tool_name,
            );
            let message = match (&change, korean) {
                (crate::user_setup::UsageModeChange::Mode(mode), true) => format!(
                    "{scope} 사용량 보호 방식: {} → {}",
                    mode_label(update.previous["mode"].as_str(), true),
                    mode_label(Some(mode.as_str()), true)
                ),
                (crate::user_setup::UsageModeChange::Mode(mode), false) => format!(
                    "{scope} usage protection mode: {} → {}",
                    mode_label(update.previous["mode"].as_str(), false),
                    mode_label(Some(mode.as_str()), false)
                ),
                (crate::user_setup::UsageModeChange::Auto { key, value }, true) => {
                    format!("{scope} 자동 조절 설정 {key} = {value}")
                }
                (crate::user_setup::UsageModeChange::Auto { key, value }, false) => {
                    format!("{scope} auto pacing setting {key} = {value}")
                }
            };
            let mut answer = result(
                if update.changed_paths.is_empty() {
                    "hive.usage-guard-unchanged"
                } else {
                    "hive.usage-guard-updated"
                },
                message,
                0,
                json!({
                    "tool": tool.map(SelectedHost::as_str),
                    "previous": update.previous,
                    "current": update.current,
                }),
                update.changed_paths,
                None,
            );
            // Choosing the mode is a setup step too (OV170-240).
            if matches!(change, crate::user_setup::UsageModeChange::Mode(_))
                && tool.is_none_or(|tool| tool == SelectedHost::Claude)
            {
                crate::usage_control::unmeasured_after_setup(&root, &mut answer);
            }
            answer
        }
        Err(message) => result(
            "hive.usage-guard-set-failed",
            message,
            3,
            json!({"tool": tool.map(SelectedHost::as_str)}),
            Vec::new(),
            None,
        ),
    }
}

fn mode_label(mode: Option<&str>, korean: bool) -> &'static str {
    match (mode, korean) {
        (Some("auto"), true) => "자동 조절(auto)",
        (Some("auto"), false) => "auto pacing (auto)",
        (_, true) => "고정 하한(hard-cap)",
        (_, false) => "hard cap (hard-cap)",
    }
}
