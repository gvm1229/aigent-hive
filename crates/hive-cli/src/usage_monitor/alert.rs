//! Usage-guard notices go to Discord only (OV170-053).
//!
//! Hive 0.17.0 removed the Windows `PowerShell` notice window. No usage-guard path opens a
//! window, console, dialog or banner on any OS. Each incident sends at most one "requested"
//! notice and, once the interruption result is known, at most one "result" notice. Delivery runs
//! on its own thread with the bounded Discord transport, so it never delays interruption or the
//! controller heartbeat. When Discord is not configured the notice is recorded in monitor state,
//! shown by `hive usage monitor status`, and named once in the next session-start hook line.

use super::state::{Incident, MonitorState};
use crate::discord::NotificationOutcome;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver};
use std::thread;

/// Where an incident's notice stands, kept in `Incident::notification`.
pub(super) const REQUESTED: &str = "requested";
pub(super) const DELIVERED: &str = "delivered";
pub(super) const FAILED: &str = "failed";
pub(super) const NOT_CONFIGURED: &str = "not-configured";
pub(super) const RESULT_REQUESTED: &str = "result-requested";
pub(super) const RESULT_DELIVERED: &str = "result-delivered";
pub(super) const RESULT_FAILED: &str = "result-failed";

/// Discord settings read from the saved user setup.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Settings {
    pub discord_enabled: bool,
    /// Alert channel ID (a plain ID). The bot token is read from `HIVE_DISCORD_BOT_TOKEN`.
    pub channel_id: Option<String>,
    pub korean: bool,
}

/// Which notice of an incident is sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stage {
    /// The interruption was requested; the result is not known yet.
    Requested,
    /// The interruption finished, confirmed or not.
    Result,
}

impl Stage {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Result => "result",
        }
    }
}

/// A notice that could not reach Discord. Kept until a later notice is delivered.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UndeliveredNotice {
    pub incident: String,
    pub reason: String,
    pub stage: String,
    pub stop_confirmed: bool,
    pub detected_at: u64,
    /// `not-configured`, `invalid-channel-id`, `invalid-bot-token` or `delivery-failed`.
    pub outcome: String,
    pub recorded_at: u64,
    /// The stop was not sent because desktop control was unavailable (absent in older state).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub control_unavailable: bool,
}

/// One threshold line: window, remaining percent, floor percent.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Floor {
    pub window: &'static str,
    pub remaining_percent: f64,
    pub threshold_percent: u8,
}

/// The scope the usage monitor protects. Its last segment names the host app.
pub(super) const MONITOR_SCOPE: &str = "local-windows-codex";

/// The host app a notice talks about, taken from the monitor scope (OV170-078).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Host {
    #[default]
    Codex,
    Claude,
    Antigravity,
}

impl Host {
    pub(super) fn from_scope(scope: &str) -> Self {
        match scope.rsplit('-').next() {
            Some("claude") => Self::Claude,
            Some("antigravity") => Self::Antigravity,
            _ => Self::Codex,
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
        }
    }
}

/// Every fact the removed window showed, without session text or paths.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Notice {
    pub incident: String,
    pub reason: String,
    pub stage: Stage,
    pub stop_confirmed: bool,
    pub stop_error: Option<String>,
    pub detected_at: u64,
    pub app_alive: bool,
    pub floors: Vec<Floor>,
    pub host: Host,
}

impl Notice {
    pub(super) fn from_incident(incident: &Incident, stage: Stage, app_alive: bool) -> Self {
        Self {
            incident: incident.digest.clone(),
            reason: incident.reason.clone(),
            stage,
            stop_confirmed: incident.stop_confirmed,
            stop_error: incident.stop_error.clone(),
            detected_at: incident.detected_at,
            app_alive,
            host: Host::from_scope(MONITOR_SCOPE),
            floors: incident
                .threshold_details
                .iter()
                .map(|receipt| Floor {
                    window: match receipt.window {
                        hive_core::usage_guard::UsageWindow::Session => "session",
                        hive_core::usage_guard::UsageWindow::Weekly => "weekly",
                        hive_core::usage_guard::UsageWindow::Provider => "provider",
                    },
                    remaining_percent: receipt.remaining_percent,
                    threshold_percent: receipt.threshold_percent,
                })
                .collect(),
        }
    }
}

/// Event name of one notice: the eight cases the removed window covered.
#[cfg(test)]
pub(super) fn event(reason: &str, stopped: bool) -> &'static str {
    match (reason, stopped) {
        ("usage-threshold-notice", _) => "threshold-notice",
        ("usage-threshold", false) => "threshold-stop-requested",
        ("usage-threshold", true) => "threshold-stopped",
        ("sensor-unresponsive", false) => "sensor-unresponsive-stop-requested",
        ("sensor-unresponsive", true) => "sensor-unresponsive-stopped",
        ("five-hour-reset", false) => "five-hour-reset-stop-requested",
        ("five-hour-reset", true) => "five-hour-reset-stopped",
        ("weekly-reset", false) => "weekly-reset-stop-requested",
        ("weekly-reset", true) => "weekly-reset-stopped",
        ("usage-reset", false) => "reset-stop-requested",
        ("usage-reset", true) => "reset-stopped",
        (_, false) => "monitor-fault-stop-requested",
        (_, true) => "monitor-fault-stopped",
    }
}

/// The headline: the same sentences the removed window and its fallback text used.
fn headline(reason: &str, stopped: bool, korean: bool, host: Host) -> String {
    let template = match (reason, stopped, korean) {
        ("usage-threshold-notice", _, true) => "사용량 하한에 도달했지만 자동 조절 방식이라 직접 시킨 {host} 작업은 멈추지 않았습니다. 자동 작업은 새로 시작하지 않습니다.",
        ("usage-threshold-notice", _, false) => "The usage floor was reached, but in auto pacing Hive did not stop the {host} work you asked for. No new automatic work starts.",
        ("usage-threshold", false, true) => "설정한 사용량 하한에 도달해 해당 {host} 작업의 중단을 요청했습니다.",
        ("usage-threshold", false, false) => "The usage floor you set was reached, so Hive asked {host} to stop that task.",
        ("usage-threshold", true, true) => "설정한 사용량 하한에 도달해 해당 {host} 작업을 중단했습니다.",
        ("usage-threshold", true, false) => "The usage floor you set was reached, so Hive stopped that {host} task.",
        ("sensor-unresponsive", false, true) => "사용량 감지기가 60초 동안 응답하지 않아 사용량 한도 보호를 우선해 {host} 작업 중단을 요청했습니다.",
        ("sensor-unresponsive", false, false) => "The usage sensor did not answer for 60 seconds, so Hive put usage-limit protection first and asked {host} to stop work.",
        ("sensor-unresponsive", true, true) => "사용량 감지기가 60초 동안 응답하지 않아 사용량 한도 보호를 우선해 {host} 작업을 중단했습니다.",
        ("sensor-unresponsive", true, false) => "The usage sensor did not answer for 60 seconds, so Hive put usage-limit protection first and stopped {host} work.",
        ("five-hour-reset", false, true) => "5시간 한도 초기화를 감지해 새 할당량 보호를 위해 {host} 작업 중단을 요청했습니다.",
        ("five-hour-reset", false, false) => "The 5-hour limit reset, so Hive asked {host} to stop work to protect the new quota.",
        ("five-hour-reset", true, true) => "5시간 한도 초기화를 감지해 새 할당량 보호를 위해 {host} 작업을 중단했습니다.",
        ("five-hour-reset", true, false) => "The 5-hour limit reset, so Hive stopped {host} work to protect the new quota.",
        ("weekly-reset", false, true) => "주간 한도 초기화를 감지해 새 할당량 보호를 위해 {host} 작업 중단을 요청했습니다.",
        ("weekly-reset", false, false) => "The weekly limit reset, so Hive asked {host} to stop work to protect the new quota.",
        ("weekly-reset", true, true) => "주간 한도 초기화를 감지해 새 할당량 보호를 위해 {host} 작업을 중단했습니다.",
        ("weekly-reset", true, false) => "The weekly limit reset, so Hive stopped {host} work to protect the new quota.",
        ("provider-reset", false, true) => "제공자 한도 초기화를 감지해 새 할당량 보호를 위해 {host} 작업 중단을 요청했습니다.",
        ("provider-reset", false, false) => "The provider limit reset, so Hive asked {host} to stop work to protect the new quota.",
        ("provider-reset", true, true) => "제공자 한도 초기화를 감지해 새 할당량 보호를 위해 {host} 작업을 중단했습니다.",
        ("provider-reset", true, false) => "The provider limit reset, so Hive stopped {host} work to protect the new quota.",
        ("usage-reset", false, true) => "사용량 초기화를 감지해 새 할당량 보호를 위해 {host} 작업 중단을 요청했습니다.",
        ("usage-reset", false, false) => "A usage reset was detected, so Hive asked {host} to stop work to protect the new quota.",
        ("usage-reset", true, true) => "사용량 초기화를 감지해 새 할당량 보호를 위해 {host} 작업을 중단했습니다.",
        ("usage-reset", true, false) => "A usage reset was detected, so Hive stopped {host} work to protect the new quota.",
        (_, false, true) => "사용량 감시기 상태를 확인할 수 없어 사용량 한도 보호를 우선해 {host} 작업 중단을 요청했습니다.",
        (_, false, false) => "The usage monitor state could not be verified, so Hive put usage-limit protection first and asked {host} to stop work.",
        (_, true, true) => "사용량 감시기 상태 오류로 사용량 한도 보호를 우선해 {host} 작업을 중단했습니다.",
        (_, true, false) => "A usage monitor fault made Hive put usage-limit protection first and stop {host} work.",
    };
    template.replace("{host}", host.name())
}

/// Headline when the host app's desktop control is not connected: Hive could neither check nor
/// stop work, so it never says it tried to stop (OV170-053 follow-up).
fn unavailable_headline(korean: bool, host: Host, stop_off: bool) -> String {
    let name = host.name();
    if stop_off {
        // OV170-053 fix 3: the user left Codex Desktop stop off; notice only.
        return if korean {
            format!("{name} Desktop 작업 중단이 꺼져 있어(알림만) Hive가 {name} 작업을 확인하거나 중단하지 않았습니다.")
        } else {
            format!("{name} Desktop stop is off (notice only), so Hive did not check or stop {name} work.")
        };
    }
    if korean {
        format!("{name} Desktop 연결이 없어 {name} 작업을 확인하거나 중단하지 못했습니다.")
    } else {
        format!("{name} Desktop is not connected, so Hive could not check or stop {name} work.")
    }
}

fn cause(reason: &str, korean: bool) -> &'static str {
    match (reason, korean) {
        ("usage-threshold-notice", true) => "사용량 하한 도달(자동 조절: 알림만)",
        ("usage-threshold-notice", false) => "usage floor reached (auto pacing: notice only)",
        ("usage-threshold", true) => "설정한 사용량 하한 도달",
        ("usage-threshold", false) => "the usage floor you set was reached",
        ("sensor-unresponsive", true) => "60초 동안 정상 사용량 조회 없음",
        ("sensor-unresponsive", false) => "no successful usage reading for 60 seconds",
        ("five-hour-reset", true) => "5시간 한도 초기화 감지(주간 한도 변화 없음)",
        ("five-hour-reset", false) => "5-hour limit reset detected (weekly limit unchanged)",
        ("weekly-reset", true) => "주간 한도 초기화 감지",
        ("weekly-reset", false) => "weekly limit reset detected",
        ("provider-reset", true) => "제공자 한도 초기화 감지",
        ("provider-reset", false) => "provider limit reset detected",
        ("usage-reset", true) => "사용량 초기화 감지",
        ("usage-reset", false) => "usage reset detected",
        (_, true) => "사용량 보호 상태 확인 필요",
        (_, false) => "usage protection state needs checking",
    }
}

/// Without the host app's desktop control Hive can neither check nor stop; never claim a stop.
fn control_unavailable(notice: &Notice) -> bool {
    !notice.stop_confirmed
        && matches!(
            notice.stop_error.as_deref(),
            Some("desktop-control-unavailable" | super::state::DESKTOP_STOP_OFF)
        )
}

fn stop_off(notice: &Notice) -> bool {
    notice.stop_error.as_deref() == Some(super::state::DESKTOP_STOP_OFF)
}

fn stop_status(notice: &Notice, korean: bool) -> String {
    if control_unavailable(notice) && stop_off(notice) {
        let name = notice.host.name();
        let enable = crate::usage_guard_tools::DESKTOP_STOP_ENABLE;
        return if korean {
            format!("{name} Desktop 작업 중단 꺼짐(알림만). {name}에서 작업 상태를 직접 확인해 주세요. 켜기: `{enable}`({})", crate::usage_guard_tools::DESKTOP_STOP_WARNING_KO)
        } else {
            format!("{name} Desktop stop is off (notice only). Check {name} manually. Enable: `{enable}` ({})", crate::usage_guard_tools::DESKTOP_STOP_WARNING_EN)
        };
    }
    if control_unavailable(notice) {
        let name = notice.host.name();
        return if korean {
            format!("{name} Desktop 연결 없음. 확인·중단 불가. {name}에서 작업 상태를 직접 확인해 주세요.")
        } else {
            format!("{name} Desktop not connected; could not check or stop. Check {name} manually.")
        };
    }
    match (notice.stage, notice.stop_confirmed, korean) {
        (_, true, true) => "중단 확인됨".to_owned(),
        (_, true, false) => "stop confirmed".to_owned(),
        (Stage::Requested, false, true) => {
            "중단 결과 확인 중. 결과는 다음 알림으로 전송".to_owned()
        }
        (Stage::Requested, false, false) => {
            "checking the stop result; a second notice follows".to_owned()
        }
        (Stage::Result, false, true) => format!(
            "중단 확인 못함({}). {}에서 작업 상태를 직접 확인해 주세요.",
            notice.stop_error.as_deref().unwrap_or("unconfirmed"),
            notice.host.name()
        ),
        (Stage::Result, false, false) => format!(
            "stop not confirmed ({}). Check the task in {}.",
            notice.stop_error.as_deref().unwrap_or("unconfirmed"),
            notice.host.name()
        ),
    }
}

fn percent(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

/// The Discord text of one notice. Bounded, non-secret fields only.
pub(super) fn content(notice: &Notice, korean: bool) -> String {
    let stopped = notice.stop_confirmed;
    let mut lines = vec![
        if korean {
            "🛑 **Aigent Hive 사용량 보호**".to_owned()
        } else {
            "🛑 **Aigent Hive usage guard**".to_owned()
        },
        if control_unavailable(notice) {
            unavailable_headline(korean, notice.host, stop_off(notice))
        } else {
            headline(&notice.reason, stopped, korean, notice.host)
        },
        String::new(),
        if korean {
            "📊 **원인**".to_owned()
        } else {
            "📊 **Cause**".to_owned()
        },
        cause(&notice.reason, korean).to_owned(),
    ];
    for floor in &notice.floors {
        let window = crate::discord::window_display(floor.window, korean);
        lines.push(if korean {
            format!(
                "{window}: 남은 사용량 {}% · 설정한 하한 {}%",
                percent(floor.remaining_percent),
                floor.threshold_percent
            )
        } else {
            format!(
                "{window}: {}% left · floor {}%",
                percent(floor.remaining_percent),
                floor.threshold_percent
            )
        });
    }
    let when = if notice.detected_at > 0 {
        format!(
            "<t:{}:F> ({})",
            notice.detected_at,
            crate::discord::utc_time(notice.detected_at)
        )
    } else if korean {
        "확인 중".to_owned()
    } else {
        "checking".to_owned()
    };
    let short = notice
        .incident
        .strip_prefix("sha256:")
        .unwrap_or(&notice.incident)
        .chars()
        .take(12)
        .collect::<String>();
    if korean {
        lines.extend([
            String::new(),
            "📋 **상태**".to_owned(),
            format!("중단: {}", stop_status(notice, true)),
            format!(
                "{} 앱: {}",
                notice.host.name(),
                if notice.app_alive {
                    "열려 있음(앱은 종료하지 않음)"
                } else {
                    "상태 확인 필요"
                }
            ),
            format!("감지 시각: {when}"),
            format!("사건: `{short}`"),
            String::new(),
            "▶️ **다음 단계**".to_owned(),
            format!("{}에서 원하는 대화를 재개하거나 새 메시지를 보내세요. 별도의 확인이나 해제 절차는 없습니다.", notice.host.name()),
            "이전 작업은 자동으로 다시 시작하지 않습니다. 이미 시작한 일반 외부 명령은 계속 실행될 수 있습니다.".to_owned(),
        ]);
    } else {
        lines.extend([
            String::new(),
            "📋 **Status**".to_owned(),
            format!("stop: {}", stop_status(notice, false)),
            format!(
                "{} app: {}",
                notice.host.name(),
                if notice.app_alive {
                    "open (the app is never closed)"
                } else {
                    "check its state"
                }
            ),
            format!("detected: {when}"),
            format!("incident: `{short}`"),
            String::new(),
            "▶️ **Next**".to_owned(),
            format!("Resume the conversation you want in {} or send a new message. There is no unlock step.", notice.host.name()),
            "Earlier work does not restart by itself. Ordinary external commands that already started may keep running.".to_owned(),
        ]);
    }
    lines.join("\n")
}

/// Send one notice through the one Hive bot with injected token lookup and transport.
pub(super) fn deliver<R, F>(
    settings: &Settings,
    content: &str,
    resolve: R,
    transport: F,
) -> NotificationOutcome
where
    R: FnOnce(&str) -> Option<String>,
    F: FnMut(&crate::discord::BotPost) -> Result<(), ()>,
{
    crate::discord::notify_content_with(
        settings.discord_enabled,
        settings.channel_id.as_deref(),
        content,
        resolve,
        transport,
    )
}

/// Deliver on a background thread. The bounded transport times out by itself.
pub(super) fn send(settings: Settings, notice: &Notice) -> Receiver<NotificationOutcome> {
    let text = content(notice, settings.korean);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let outcome = deliver(
            &settings,
            &text,
            |name| std::env::var(name).ok(),
            crate::discord::https_transport,
        );
        let _ = tx.send(outcome);
    });
    rx
}

/// The state word for a finished delivery.
pub(super) fn state_word(stage: Stage, outcome: NotificationOutcome) -> &'static str {
    match (stage, outcome) {
        (Stage::Requested, NotificationOutcome::Sent) => DELIVERED,
        (Stage::Result, NotificationOutcome::Sent) => RESULT_DELIVERED,
        (Stage::Requested, outcome) if outcome.not_configured() => NOT_CONFIGURED,
        (Stage::Requested, _) => FAILED,
        (Stage::Result, _) => RESULT_FAILED,
    }
}

fn outcome_word(outcome: NotificationOutcome) -> &'static str {
    if outcome.not_configured() {
        NOT_CONFIGURED
    } else {
        outcome.as_str()
    }
}

/// Record a finished delivery: the incident word and, when Discord missed it, the notice.
pub(super) fn record(
    state: &mut MonitorState,
    notice: &Notice,
    outcome: NotificationOutcome,
    at: u64,
) {
    if let Some(incident) = state
        .incident
        .as_mut()
        .filter(|incident| incident.digest == notice.incident)
    {
        state_word(notice.stage, outcome).clone_into(&mut incident.notification);
    }
    if outcome == NotificationOutcome::Sent {
        state.undelivered_notice = None;
    } else {
        state.undelivered_notice = Some(UndeliveredNotice {
            incident: notice.incident.clone(),
            reason: notice.reason.clone(),
            stage: notice.stage.as_str().to_owned(),
            stop_confirmed: notice.stop_confirmed,
            detected_at: notice.detected_at,
            outcome: outcome_word(outcome).to_owned(),
            recorded_at: at,
            control_unavailable: control_unavailable(notice),
        });
    }
}

/// The result notice is due once per incident, only after a delivered first notice.
pub(super) fn claim_result(state: &mut MonitorState) -> Option<Notice> {
    let app_alive = state.app_alive;
    let incident = state.incident.as_mut().filter(|incident| {
        incident.notification == DELIVERED && incident.stop_finished_at.is_some()
    })?;
    RESULT_REQUESTED.clone_into(&mut incident.notification);
    Some(Notice::from_incident(incident, Stage::Result, app_alive))
}

/// Whether the monitor gave up or is still retrying its startup checks (#484, OV170-230).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MonitorDown {
    /// Startup checks keep failing; the monitor retries and has not measured yet.
    Retrying,
    /// The monitor process ended with an error; nothing measures until it starts again.
    Exited,
}

/// The Discord text for a monitor that is not measuring. `error` is Hive's own step label,
/// never native error text.
pub(super) fn monitor_down_content(
    down: MonitorDown,
    error: &str,
    at: u64,
    task: &str,
    korean: bool,
) -> String {
    let when = crate::discord::utc_time(at);
    let headline = match (down, korean) {
        (MonitorDown::Retrying, true) => "사용량 감시기가 시작 검사를 계속 통과하지 못해 아직 사용량을 측정하지 못하고 있습니다. 감시기는 계속 다시 시도합니다.",
        (MonitorDown::Retrying, false) => "The usage monitor keeps failing its startup checks and is not measuring usage yet. It keeps retrying.",
        (MonitorDown::Exited, true) => "사용량 감시기가 오류로 멈췄습니다. 다시 시작할 때까지 사용량 하한·초기화 보호가 동작하지 않습니다.",
        (MonitorDown::Exited, false) => "The usage monitor stopped with an error. Usage-floor and reset protection do not work until it starts again.",
    };
    if korean {
        format!(
            "⚠️ **Aigent Hive 사용량 감시기**\n{headline}\n\n📊 **원인**\n{error}\n시각: {when}\n\n🔧 **해결 방법**\n다시 시작: `schtasks /Run /TN \"{task}\"`\n상태 확인: `hive usage monitor status`"
        )
    } else {
        format!(
            "⚠️ **Aigent Hive usage monitor**\n{headline}\n\n📊 **Cause**\n{error}\nTime: {when}\n\n🔧 **Fix**\nRestart: `schtasks /Run /TN \"{task}\"`\nCheck: `hive usage monitor status`"
        )
    }
}

/// Deliver a monitor-down notice on a background thread (bounded transport).
pub(super) fn send_monitor_down(
    settings: Settings,
    down: MonitorDown,
    error: &str,
    at: u64,
    task: &str,
) -> Receiver<NotificationOutcome> {
    let text = monitor_down_content(down, error, at, task, settings.korean);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let outcome = deliver(
            &settings,
            &text,
            |name| std::env::var(name).ok(),
            crate::discord::https_transport,
        );
        let _ = tx.send(outcome);
    });
    rx
}

/// One session-start line for a monitor that is enabled but not running (#484, OV170-230).
pub(super) fn monitor_down_session_line(
    since: Option<u64>,
    error: Option<&str>,
    task: &str,
    korean: bool,
) -> String {
    let since = since.map(crate::discord::utc_time);
    if korean {
        format!(
            "Aigent Hive 사용량 보호 · 사용량 감시기가 {}실행 중이 아니라 사용량 하한·초기화 보호가 동작하지 않음{}. 다시 시작: `schtasks /Run /TN \"{task}\"`, 상태: `hive usage monitor status`",
            since.map_or_else(String::new, |at| format!("{at}부터 ")),
            error.map_or_else(String::new, |error| format!("(마지막 오류: {error})")),
        )
    } else {
        format!(
            "Aigent Hive usage guard · the usage monitor is not running{}, so usage-floor and reset protection do not work{}. Restart: `schtasks /Run /TN \"{task}\"`; status: `hive usage monitor status`",
            since.map_or_else(String::new, |at| format!(" since {at}")),
            error.map_or_else(String::new, |error| format!(" (last error: {error})")),
        )
    }
}

/// The status view of the notice channel.
pub(super) fn status(state: &MonitorState) -> serde_json::Value {
    serde_json::json!({
        "channel": "discord",
        "window": false,
        "undelivered": state.undelivered_notice,
    })
}

/// One session-start line for an undelivered notice: (dedup key, text).
pub(super) fn session_line(notice: &UndeliveredNotice, korean: bool) -> (String, String) {
    let key = format!(
        "usage-guard-undelivered:{}:{}",
        notice.incident, notice.stage
    );
    let host = Host::from_scope(MONITOR_SCOPE);
    // Same headline as the Discord notice: never claim a stop request that was not sent.
    let what = if notice.control_unavailable && !notice.stop_confirmed {
        unavailable_headline(korean, host, false)
    } else {
        headline(&notice.reason, notice.stop_confirmed, korean, host)
    };
    let when = crate::discord::utc_time(notice.detected_at);
    let text = match (notice.outcome.as_str(), korean) {
        (NOT_CONFIGURED, true) => format!("Aigent Hive 사용량 보호 · {when} {what} Discord 사용량 알림이 설정되지 않아 이 알림을 보내지 못함(창은 더 이상 띄우지 않음). 연결: `hive setup --scope user --section notifications`, 기록: `hive usage monitor status --user-root <home>`"),
        (NOT_CONFIGURED, false) => format!("Aigent Hive usage guard · {when} {what} Discord usage notices are not set up, so this notice was not delivered (Hive no longer opens a window). Connect: `hive setup --scope user --section notifications`; record: `hive usage monitor status --user-root <home>`"),
        (_, true) => format!("Aigent Hive 사용량 보호 · {when} {what} Discord 전송 실패({}). 기록: `hive usage monitor status --user-root <home>`", notice.outcome),
        (_, false) => format!("Aigent Hive usage guard · {when} {what} Discord delivery failed ({}). Record: `hive usage monitor status --user-root <home>`", notice.outcome),
    };
    (key, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_desktop_control_the_notice_asks_for_a_manual_check() {
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            for stage in [Stage::Requested, Stage::Result] {
                let mut unavailable = notice("sensor-unresponsive", stage, false);
                unavailable.host = host;
                unavailable.stop_error = Some("desktop-control-unavailable".to_owned());
                let english = stop_status(&unavailable, false);
                let desktop = format!("{} Desktop not connected", host.name());
                assert!(english.contains(&desktop), "{english}");
                assert!(english.contains("could not check or stop"), "{english}");
                assert!(
                    english.contains(&format!("Check {} manually", host.name())),
                    "{english}"
                );
                assert!(!english.contains("a second notice follows"), "{english}");
                let text = content(&unavailable, false);
                assert!(
                    text.contains(&format!(
                        "{0} Desktop is not connected, so Hive could not check or stop {0} work.",
                        host.name()
                    )),
                    "{text}"
                );
                for claim in ["tried", "asked", "no stop was sent"] {
                    assert!(!text.contains(claim), "{claim} in {text}");
                }
                let text = content(&unavailable, true);
                assert!(
                    text.contains(&format!(
                        "{0} Desktop 연결이 없어 {0} 작업을 확인하거나 중단하지 못했습니다.",
                        host.name()
                    )),
                    "{text}"
                );
                for claim in ["시도", "요청했습니다", "요청하지 못했습니다"] {
                    assert!(!text.contains(claim), "{claim} in {text}");
                }
                // The session-start line of an undelivered notice uses the same headline.
                let saved = UndeliveredNotice {
                    incident: "i".to_owned(),
                    reason: unavailable.reason.clone(),
                    stage: unavailable.stage.as_str().to_owned(),
                    stop_confirmed: false,
                    detected_at: 0,
                    outcome: NOT_CONFIGURED.to_owned(),
                    recorded_at: 0,
                    control_unavailable: control_unavailable(&unavailable),
                };
                let (_, line) = session_line(&saved, false);
                assert!(line.contains("Desktop is not connected"), "{line}");
                assert!(!line.contains("tried"), "{line}");
                let (_, line) = session_line(&saved, true);
                assert!(line.contains("Desktop 연결이 없어"), "{line}");
                assert!(!line.contains("시도"), "{line}");
                let korean = stop_status(&unavailable, true);
                assert!(
                    korean.contains(&format!("{} Desktop 연결 없음", host.name())),
                    "{korean}"
                );
                assert!(korean.contains("확인·중단 불가"), "{korean}");
                assert!(korean.contains(&format!("{}에서", host.name())), "{korean}");
                for other in [Host::Codex, Host::Claude, Host::Antigravity] {
                    if other != host {
                        assert!(!english.contains(other.name()), "{english}");
                        assert!(!korean.contains(other.name()), "{korean}");
                    }
                }
            }
        }
    }

    fn notice(reason: &str, stage: Stage, stopped: bool) -> Notice {
        Notice {
            incident: "sha256:0123456789abcdef0123".to_owned(),
            reason: reason.to_owned(),
            stage,
            stop_confirmed: stopped,
            stop_error: (!stopped && stage == Stage::Result)
                .then(|| "session-stop-unconfirmed".to_owned()),
            detected_at: 1_700_000_000,
            app_alive: true,
            host: Host::Codex,
            floors: if reason == "usage-threshold" {
                vec![Floor {
                    window: "weekly",
                    remaining_percent: 18.5,
                    threshold_percent: 20,
                }]
            } else {
                Vec::new()
            },
        }
    }

    fn configured() -> Settings {
        Settings {
            discord_enabled: true,
            channel_id: Some("123456789012345678".to_owned()),
            korean: false,
        }
    }

    const URL: &str = "https://discord.com/api/v10/channels/123456789012345678/messages";

    /// A token-shaped fake value; every transport in these tests is a closure.
    fn token() -> String {
        format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13))
    }

    #[test]
    fn every_former_window_event_has_a_discord_payload_in_both_languages() {
        let reasons = [
            "usage-threshold",
            "sensor-unresponsive",
            "usage-reset",
            "five-hour-reset",
            "weekly-reset",
            "monitor-fault",
        ];
        let mut events = std::collections::BTreeSet::new();
        for reason in reasons {
            for (stage, stopped) in [
                (Stage::Requested, false),
                (Stage::Result, true),
                (Stage::Result, false),
            ] {
                events.insert(event(reason, stopped));
                for korean in [true, false] {
                    let settings = Settings {
                        korean,
                        ..configured()
                    };
                    let mut sent = Vec::new();
                    let outcome = deliver(
                        &settings,
                        &content(&notice(reason, stage, stopped), korean),
                        |name| (name == "HIVE_DISCORD_BOT_TOKEN").then(token),
                        |request| {
                            assert_eq!(request.url(), URL);
                            sent.push(request.body().to_vec());
                            Ok(())
                        },
                    );
                    assert_eq!(outcome, NotificationOutcome::Sent);
                    let payload: serde_json::Value = serde_json::from_slice(&sent[0]).unwrap();
                    let text = payload["content"].as_str().unwrap();
                    assert_eq!(payload["allowed_mentions"]["parse"], serde_json::json!([]));
                    assert!(
                        text.contains(&headline(reason, stopped, korean, Host::Codex)),
                        "{text}"
                    );
                    assert!(text.contains(cause(reason, korean)));
                    assert!(text.contains("<t:1700000000:F>"));
                    assert!(text.contains("0123456789ab"));
                    assert!(!text.contains(&token()));
                    if korean {
                        assert!(text.contains("사용량 보호") && text.contains("다음 단계"));
                    } else {
                        assert!(text.contains("usage guard") && text.contains("Next"));
                    }
                    if reason == "usage-threshold" {
                        assert!(text.contains("18.5") && text.contains("20%"));
                    }
                    if stage == Stage::Result && !stopped {
                        assert!(text.contains("session-stop-unconfirmed"));
                    }
                }
            }
        }
        assert_eq!(events.len(), 12);
    }

    #[test]
    fn notice_names_the_monitored_host_in_both_languages() {
        assert_eq!(Host::from_scope(MONITOR_SCOPE), Host::Codex);
        assert_eq!(Host::from_scope("local-windows-claude"), Host::Claude);
        assert_eq!(
            Host::from_scope("local-macos-antigravity"),
            Host::Antigravity
        );
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            let others: Vec<&str> = [Host::Codex, Host::Claude, Host::Antigravity]
                .into_iter()
                .filter(|other| *other != host)
                .map(Host::name)
                .collect();
            for reason in [
                "usage-threshold",
                "sensor-unresponsive",
                "usage-reset",
                "five-hour-reset",
                "weekly-reset",
                "provider-reset",
                "monitor-fault",
            ] {
                for stage in [Stage::Requested, Stage::Result] {
                    for korean in [true, false] {
                        let mut item = notice(reason, stage, false);
                        item.host = host;
                        let text = content(&item, korean);
                        assert!(text.contains(host.name()), "{text}");
                        for other in &others {
                            assert!(!text.contains(other), "{other} in {text}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reset_notices_name_the_limit_that_reset_in_both_languages() {
        for korean in [true, false] {
            let five = content(&notice("five-hour-reset", Stage::Requested, false), korean);
            let weekly = content(&notice("weekly-reset", Stage::Requested, false), korean);
            if korean {
                assert!(five.contains("5시간 한도 초기화"), "{five}");
                assert!(five.contains("주간 한도 변화 없음"), "{five}");
                assert!(!five.contains("주간 한도 초기화"), "{five}");
                assert!(!five.contains("사용량 초기화"), "{five}");
                assert!(weekly.contains("주간 한도 초기화"), "{weekly}");
                assert!(!weekly.contains("5시간"), "{weekly}");
            } else {
                assert!(five.contains("5-hour limit reset"), "{five}");
                assert!(five.contains("weekly limit unchanged"), "{five}");
                assert!(!five.contains("weekly limit reset"), "{five}");
                assert!(!five.contains("usage reset"), "{five}");
                assert!(weekly.contains("weekly limit reset"), "{weekly}");
                assert!(!weekly.contains("5-hour"), "{weekly}");
            }
        }
    }

    #[test]
    fn requested_notice_never_claims_an_unconfirmed_stop() {
        for reason in [
            "usage-threshold",
            "sensor-unresponsive",
            "usage-reset",
            "five-hour-reset",
            "weekly-reset",
            "provider-reset",
            "x",
        ] {
            let ko = content(&notice(reason, Stage::Requested, false), true);
            assert!(ko.contains("중단을 요청"), "{ko}");
            assert!(!ko.contains("중단했습니다"));
            let en = content(&notice(reason, Stage::Requested, false), false);
            assert!(en.contains("asked Codex to stop"), "{en}");
        }
    }

    #[test]
    fn missing_discord_is_recorded_as_undelivered_and_named_at_session_start() {
        let mut state = MonitorState::new();
        state.halt("usage-reset", 1_700_000_000);
        let digest = state.incident.as_ref().unwrap().digest.clone();
        let mut item = notice("usage-reset", Stage::Requested, false);
        item.incident.clone_from(&digest);
        for settings in [
            Settings::default(),
            // Discord on but no channel ID yet: the migrated webhook state.
            Settings {
                channel_id: None,
                ..configured()
            },
        ] {
            let outcome = deliver(
                &settings,
                "x",
                |_| Some(token()),
                |_| panic!("no transport"),
            );
            record(&mut state, &item, outcome, 5);
            assert_eq!(
                state.incident.as_ref().unwrap().notification,
                NOT_CONFIGURED
            );
            let saved = state.undelivered_notice.clone().unwrap();
            assert_eq!(saved.outcome, NOT_CONFIGURED);
            assert_eq!(saved.incident, digest);
            assert_eq!(status(&state)["window"], false);
            let (key, line) = session_line(&saved, false);
            assert!(key.contains(&digest));
            assert!(line.contains("Discord") && line.contains("no longer opens a window"));
            assert!(!line.contains('\n'));
            let (_, ko) = session_line(&saved, true);
            assert!(ko.contains("Discord 사용량 알림이 설정되지 않아"));
        }
        let unset = deliver(&configured(), "x", |_| None, |_| panic!("no transport"));
        assert_eq!(unset, NotificationOutcome::MissingBotToken);
        record(&mut state, &item, unset, 5);
        assert_eq!(
            state.undelivered_notice.as_ref().unwrap().outcome,
            NOT_CONFIGURED
        );
        record(&mut state, &item, NotificationOutcome::Sent, 6);
        assert!(state.undelivered_notice.is_none());
        assert_eq!(state.incident.as_ref().unwrap().notification, DELIVERED);
    }

    #[test]
    fn result_notice_is_claimed_once_per_incident_after_a_delivered_first_notice() {
        let mut state = MonitorState::new();
        state.halt("usage-threshold", 10);
        assert!(claim_result(&mut state).is_none());
        state.incident.as_mut().unwrap().notification = DELIVERED.to_owned();
        assert!(claim_result(&mut state).is_none(), "result not known yet");
        state.incident.as_mut().unwrap().stop_finished_at = Some(12);
        state.incident.as_mut().unwrap().stop_confirmed = true;
        let result = claim_result(&mut state).unwrap();
        assert_eq!(result.stage, Stage::Result);
        assert!(result.stop_confirmed);
        assert!(
            claim_result(&mut state).is_none(),
            "one result notice per incident"
        );
        record(&mut state, &result, NotificationOutcome::DeliveryFailed, 13);
        assert_eq!(state.incident.as_ref().unwrap().notification, RESULT_FAILED);
        assert!(claim_result(&mut state).is_none());
        assert_eq!(
            state.undelivered_notice.as_ref().unwrap().outcome,
            "delivery-failed"
        );
        state.incident.as_mut().unwrap().notification = NOT_CONFIGURED.to_owned();
        assert!(
            claim_result(&mut state).is_none(),
            "no result without Discord"
        );
    }
}
