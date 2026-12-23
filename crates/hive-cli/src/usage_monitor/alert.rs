//! Usage-guard notices go to Discord only (OV170-053).
//!
//! Hive 0.17.0 removed the Windows `PowerShell` notice window. No usage-guard path opens a
//! window, console, dialog or banner on any OS. This module sends only what the per-tool notices
//! (`usage_guard_tools`) cannot say: that Hive asked Codex to stop work, once per incident, and
//! then what came of it. A failed measurement or a monitor error sends nothing (OV170-251). Delivery runs
//! on its own thread with the bounded Discord transport, so it never delays interruption or the
//! controller heartbeat. When Discord is not configured the notice is recorded in monitor state,
//! shown by `hive usage monitor status`, and named once in the next session-start hook line.

use super::state::{Incident, MonitorState};
use crate::discord::NotificationOutcome;
use crate::usage_notice::{self as text, Low, Stopped, Work};
use hive_core::usage_guard::UsageWindow;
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
    /// Written by older versions only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub control_unavailable: bool,
}

/// The scope the usage monitor protects.
pub(super) const MONITOR_SCOPE: &str = "local-windows-codex";
/// The one host whose running work this monitor can stop.
const HOST: &str = "codex";
/// `Incident::stop_method` once the desktop answered a stop request.
const INTERRUPTED: &str = "desktop-session-interrupt";

/// One notice about a stop Hive asked for, or about a floor only this monitor knows. Errors of
/// the measurement or the monitor never become a notice (OV170-251).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Notice {
    pub incident: String,
    pub reason: String,
    pub stage: Stage,
    pub stop_confirmed: bool,
    pub detected_at: u64,
    body: Body,
}

#[derive(Clone, Debug, PartialEq)]
enum Body {
    Floor(Vec<Low>, Work),
    Reset(Vec<(&'static str, Option<f64>)>, Option<u64>),
    Result(Stopped),
}

fn limit_name(window: UsageWindow) -> &'static str {
    match window {
        UsageWindow::Session => "five-hour",
        UsageWindow::Weekly => "weekly",
        UsageWindow::Provider => "provider",
    }
}

impl Notice {
    /// The first notice of an incident. `stop_requested` says whether Hive really asked for a
    /// stop just now; `state` gives the current values.
    pub(super) fn requested(
        incident: &Incident,
        state: &MonitorState,
        stop_requested: bool,
    ) -> Self {
        let tasks = incident
            .target_sessions
            .as_ref()
            .map_or(state.active_turns, |sessions| {
                u64::try_from(sessions.len()).unwrap_or(u64::MAX)
            });
        let stop = stop_requested.then_some(tasks);
        let body = if super::state::is_reset_reason(&incident.reason) {
            let limits = state
                .baseline
                .iter()
                .map(|sample| {
                    (
                        limit_name(sample.quota_window),
                        Some(sample.remaining_percent),
                    )
                })
                .filter(|(name, _)| incident.reset_windows.iter().any(|reset| reset == name))
                .collect();
            Body::Reset(limits, stop)
        } else {
            let mut limits: Vec<Low> = Vec::new();
            for receipt in &incident.threshold_details {
                let window = limit_name(receipt.window);
                if limits.iter().any(|low| low.window == window) {
                    continue;
                }
                limits.push(Low {
                    window,
                    remaining_percent: receipt.remaining_percent,
                    floor: receipt.threshold_percent,
                    resets_at: state
                        .baseline
                        .iter()
                        .find(|sample| {
                            sample.quota_window == receipt.window && sample.reset_time_known()
                        })
                        .and_then(|sample| u64::try_from(sample.resets_at_unix_seconds).ok()),
                });
            }
            Body::Floor(limits, stop.map_or(Work::NoticeOnly, Work::StopRequested))
        };
        Self::with(incident, Stage::Requested, body)
    }

    /// What came of the stop, from the desktop's own answer.
    fn result(incident: &Incident) -> Self {
        let result = if incident.stop_confirmed {
            Stopped::All(incident.targeted_turns)
        } else if incident.targeted_turns == 0 && incident.stop_error.is_none() {
            Stopped::NoneRunning
        } else {
            Stopped::Unconfirmed
        };
        Self::with(incident, Stage::Result, Body::Result(result))
    }

    fn with(incident: &Incident, stage: Stage, body: Body) -> Self {
        Self {
            incident: incident.digest.clone(),
            reason: incident.reason.clone(),
            stage,
            stop_confirmed: incident.stop_confirmed,
            detected_at: incident.detected_at,
            body,
        }
    }
}

/// The Discord text of one notice.
pub(super) fn content(notice: &Notice, korean: bool) -> String {
    match &notice.body {
        Body::Floor(limits, work) => text::floor(HOST, limits, None, *work, korean),
        Body::Reset(limits, stop) => text::reset(HOST, limits, *stop, korean),
        Body::Result(result) => text::stop_result(HOST, *result, korean),
    }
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
            control_unavailable: false,
        });
    }
}

/// The result notice is due once per incident, only after a delivered first notice and only
/// when the desktop answered a stop request.
pub(super) fn claim_result(state: &mut MonitorState) -> Option<Notice> {
    let incident = state.incident.as_mut().filter(|incident| {
        incident.notification == DELIVERED
            && incident.stop_finished_at.is_some()
            && incident.stop_method == INTERRUPTED
    })?;
    RESULT_REQUESTED.clone_into(&mut incident.notification);
    Some(Notice::result(incident))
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
            "Aigent Hive 사용량 모니터 · 사용량 감시기가 {}실행 중이 아니라 사용량 하한·초기화 알림이 동작하지 않음{}. 다시 시작: `schtasks /Run /TN \"{task}\"`, 상태: `hive usage monitor status`",
            since.map_or_else(String::new, |at| format!("{at}부터 ")),
            error.map_or_else(String::new, |error| format!("(마지막 오류: {error})")),
        )
    } else {
        format!(
            "Aigent Hive usage monitor · the usage monitor is not running{}, so usage-floor and reset notices do not work{}. Restart: `schtasks /Run /TN \"{task}\"`; status: `hive usage monitor status`",
            since.map_or_else(String::new, |at| format!(" since {at}")),
            error.map_or_else(String::new, |error| format!(" (last error: {error})")),
        )
    }
}

/// One session-start line for a running monitor that gets no Codex usage value (OV170-251).
pub(super) fn unmeasured_session_line(since: u64, error: Option<&str>, korean: bool) -> String {
    let since = crate::discord::utc_time(since);
    if korean {
        format!(
            "Aigent Hive 사용량 모니터 · {since}부터 Codex 사용량을 재지 못하고 있음{}. 작업은 멈추지 않음. 상태: `hive usage monitor status`",
            error.map_or_else(String::new, |error| format!("(마지막 오류: {error})")),
        )
    } else {
        format!(
            "Aigent Hive usage monitor · no Codex usage value since {since}{}. Work is not stopped. Status: `hive usage monitor status`",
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
    let what = match (notice.reason.as_str(), notice.stop_confirmed, korean) {
        ("usage-threshold" | "usage-threshold-notice", false, true) => {
            "Codex 사용량이 설정한 기준에 닿음."
        }
        ("usage-threshold" | "usage-threshold-notice", false, false) => {
            "Codex usage reached the floor you set."
        }
        ("usage-threshold" | "usage-threshold-notice", true, true) => {
            "Codex 사용량이 설정한 기준에 닿아 작업을 중단함."
        }
        ("usage-threshold" | "usage-threshold-notice", true, false) => {
            "Codex usage reached the floor you set, and the work was stopped."
        }
        (reason, false, true) if super::state::is_reset_reason(reason) => {
            "Codex 사용량이 초기화됨."
        }
        (reason, false, false) if super::state::is_reset_reason(reason) => "Codex usage was reset.",
        (reason, true, true) if super::state::is_reset_reason(reason) => {
            "Codex 사용량이 초기화되어 작업을 중단함."
        }
        (reason, true, false) if super::state::is_reset_reason(reason) => {
            "Codex usage was reset, and the work was stopped."
        }
        (_, _, true) => "Codex 사용량을 재지 못함.",
        (_, _, false) => "Codex usage could not be measured.",
    };
    let when = crate::discord::utc_time(notice.detected_at);
    let text = match (notice.outcome.as_str(), korean) {
        (NOT_CONFIGURED, true) => format!("Aigent Hive 사용량 모니터 · {when} {what} Discord 사용량 알림이 설정되지 않아 이 알림을 보내지 못함(창은 더 이상 띄우지 않음). 연결: `hive setup --scope user --section notifications`, 기록: `hive usage monitor status --user-root <home>`"),
        (NOT_CONFIGURED, false) => format!("Aigent Hive usage monitor · {when} {what} Discord usage notices are not set up, so this notice was not delivered (Hive no longer opens a window). Connect: `hive setup --scope user --section notifications`; record: `hive usage monitor status --user-root <home>`"),
        (_, true) => format!("Aigent Hive 사용량 모니터 · {when} {what} Discord 전송 실패({}). 기록: `hive usage monitor status --user-root <home>`", notice.outcome),
        (_, false) => format!("Aigent Hive usage monitor · {when} {what} Discord delivery failed ({}). Record: `hive usage monitor status --user-root <home>`", notice.outcome),
    };
    (key, text)
}

#[cfg(test)]
mod tests {
    use super::super::state::MonitorState;
    use super::*;

    fn configured() -> Settings {
        Settings {
            discord_enabled: true,
            channel_id: Some("123456789012345678".to_owned()),
            korean: false,
        }
    }

    /// A token-shaped fake value; every transport in these tests is a closure.
    fn token() -> String {
        format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13))
    }

    fn incident(reason: &str) -> (MonitorState, Incident) {
        let mut state = MonitorState::new();
        state.active_turns = 2;
        state.halt(reason, 1_700_000_000);
        let incident = state.incident.clone().unwrap();
        (state, incident)
    }

    #[test]
    fn a_stop_is_named_only_when_hive_asked_for_it() {
        for reason in ["usage-threshold", "five-hour-reset", "weekly-reset"] {
            let (state, incident) = incident(reason);
            for korean in [true, false] {
                let word = if korean {
                    "중단을 요청"
                } else {
                    "asked Codex to stop"
                };
                let asked = content(&Notice::requested(&incident, &state, true), korean);
                let quiet = content(&Notice::requested(&incident, &state, false), korean);
                assert!(!quiet.contains(word), "{quiet}");
                if reason != "usage-threshold" {
                    assert!(asked.contains(word), "{asked}");
                }
            }
        }
    }

    #[test]
    fn a_result_says_what_the_desktop_answered() {
        let (_, mut incident) = incident("usage-threshold");
        incident.targeted_turns = 2;
        incident.stop_confirmed = true;
        let text = content(&Notice::result(&incident), true);
        assert!(text.contains("Codex 작업 2개를 중단했습니다"), "{text}");
        incident.stop_confirmed = false;
        incident.stop_error = Some("session-stop-unconfirmed".to_owned());
        let text = content(&Notice::result(&incident), true);
        assert!(text.contains("확인하지 못했습니다"), "{text}");
        assert!(!text.contains("session-stop"), "{text}");
        incident.targeted_turns = 0;
        incident.stop_error = None;
        let text = content(&Notice::result(&incident), true);
        assert!(text.contains("중단할 Codex 작업이 없었습니다"), "{text}");
    }

    #[test]
    fn missing_discord_is_recorded_as_undelivered_and_named_at_session_start() {
        let (mut state, incident) = incident("usage-threshold");
        let item = Notice::requested(&incident, &state, true);
        for settings in [
            Settings::default(),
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
            assert_eq!(status(&state)["window"], false);
            let (key, line) = session_line(&saved, false);
            assert!(key.contains(&incident.digest));
            assert!(line.contains("Discord") && line.contains("no longer opens a window"));
            assert!(!line.contains('\n'));
            let (_, ko) = session_line(&saved, true);
            assert!(ko.contains("Discord 사용량 알림이 설정되지 않아"));
            assert!(!ko.contains("중단을 요청"), "{ko}");
        }
        let unset = deliver(&configured(), "x", |_| None, |_| panic!("no transport"));
        assert_eq!(unset, NotificationOutcome::MissingBotToken);
        record(&mut state, &item, NotificationOutcome::Sent, 6);
        assert!(state.undelivered_notice.is_none());
        assert_eq!(state.incident.as_ref().unwrap().notification, DELIVERED);
    }

    #[test]
    fn result_notice_is_claimed_once_and_only_after_an_answered_stop_request() {
        let (mut state, _) = incident("usage-threshold");
        assert!(claim_result(&mut state).is_none());
        let saved = state.incident.as_mut().unwrap();
        saved.notification = DELIVERED.to_owned();
        saved.stop_finished_at = Some(12);
        assert!(claim_result(&mut state).is_none(), "no stop was asked for");
        let saved = state.incident.as_mut().unwrap();
        saved.stop_method = INTERRUPTED.to_owned();
        saved.stop_confirmed = true;
        let result = claim_result(&mut state).unwrap();
        assert_eq!(result.stage, Stage::Result);
        assert!(
            claim_result(&mut state).is_none(),
            "one result per incident"
        );
        record(&mut state, &result, NotificationOutcome::DeliveryFailed, 13);
        assert_eq!(state.incident.as_ref().unwrap().notification, RESULT_FAILED);
        assert_eq!(
            state.undelivered_notice.as_ref().unwrap().outcome,
            "delivery-failed"
        );
    }
}
