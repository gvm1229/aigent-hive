//! The orchestrator's Discord slot dashboard (OV170-169).
//!
//! One message shows the three worker slots and is edited from then on; a new message, which
//! rings, is posted only when the `auto` state gets worse. Edits go through the existing bot
//! path ([`super::bot::DiscordBot`]), so every post and edit starts with the one separator line
//! and allows no mention. No webhook, new credential or resident process: the slot commands call
//! [`update`] while they hold the slot record lock, and an edit skipped by the shortest interval
//! is sent by the next command.
//!
//! Display only. A failed post or edit never changes a slot command's outcome; it is written to
//! the command's `warnings` and to the dashboard state beside the slot record, and after three
//! failures in a row the orchestrator reports it to the user once.

use super::bot::{BotError, DiscordBot};
use serde::{Deserialize, Serialize};

/// The dashboard state file in the main checkout's slot record folder.
pub(crate) const STATE_FILE: &str = "discord-dashboard.json";
/// Default shortest time between two edits (design "수정 시점").
pub(crate) const DEFAULT_MIN_INTERVAL_SECONDS: u64 = 60;
/// Failures in a row before the orchestrator reports to the user once.
pub(crate) const FAILURES_BEFORE_REPORT: u32 = 3;
const BAR_CELLS: usize = 10;

/// How bad the `auto` state is, mildest first (design "새 메시지(알림 울림)").
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Severity {
    /// `large-now` or `normal`.
    Calm,
    SmallOnly,
    DeferLarge,
    WaitReset,
    /// Measurement unknown, or the weekly floor or an exhausted limit stopped automatic work.
    Stopped,
}

impl Severity {
    /// The severity of one `auto` state name; anything unknown counts as stopped.
    pub(crate) fn of_state(state: &str) -> Self {
        match state {
            "large-now" | "normal" => Self::Calm,
            "small-only" => Self::SmallOnly,
            "defer-large" => Self::DeferLarge,
            "wait-reset" => Self::WaitReset,
            _ => Self::Stopped,
        }
    }
}

/// The last `auto` reading the dashboard shows.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct AutoSnapshot {
    /// An `auto` state name, `unknown` (measurement unknown) or `stopped` (OV170-111 halt).
    pub(crate) state: String,
    pub(crate) reason_code: String,
    /// The weekly floor or an exhausted limit stopped work; OV170-111 sends that notice.
    #[serde(default)]
    pub(crate) halted: bool,
    /// The next reset that matters for the notice, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resets_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) windows: Vec<WindowBar>,
}

impl AutoSnapshot {
    pub(crate) fn severity(&self) -> Severity {
        if self.halted {
            Severity::Stopped
        } else {
            Severity::of_state(&self.state)
        }
    }
}

/// One limit's remaining share and reset time.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct WindowBar {
    /// A short plain name such as `5-hour` or `weekly`.
    pub(crate) label: String,
    pub(crate) remaining_percent: f64,
    pub(crate) resets_at: u64,
}

impl Eq for WindowBar {}

/// One slot row: the task record's fields and the worker's context lines.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct SlotRow {
    pub(crate) slot: u8,
    pub(crate) task_id: String,
    pub(crate) state: String,
    pub(crate) model: Option<String>,
    pub(crate) size: Option<String>,
    pub(crate) elapsed_seconds: u64,
    /// The worker session's context line (with its source) and the subagent line, from the
    /// OV170-180 records only.
    pub(crate) context: Vec<String>,
}

/// Everything one dashboard message shows. No file content, path, account name or brief.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    /// The repository folder's name only.
    pub(crate) repository: String,
    pub(crate) generation: u32,
    pub(crate) capacity: u8,
    pub(crate) slots: Vec<SlotRow>,
    pub(crate) korean: bool,
}

/// The saved dashboard: which message it owns and what it last showed.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DashboardState {
    pub(crate) schema_version: u32,
    /// The generation that owns the message; older generations' edits are refused.
    pub(crate) generation: u32,
    /// Raised under the slot record lock before every send.
    pub(crate) sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_sent_at: Option<u64>,
    /// The sequence the message shows now.
    #[serde(default)]
    pub(crate) sent_sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) auto: Option<AutoSnapshot>,
    /// An edit was skipped by the interval or failed and is still unsent ("미전송").
    #[serde(default)]
    pub(crate) pending: bool,
    #[serde(default)]
    pub(crate) consecutive_failures: u32,
    #[serde(default)]
    pub(crate) failure_reported: bool,
    #[serde(default)]
    pub(crate) not_configured_reported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_error: Option<String>,
}

/// The saved switches that decide whether anything is sent.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Settings {
    /// The one Discord switch.
    pub(crate) discord_enabled: bool,
    /// `discord.dashboard: on`.
    pub(crate) dashboard_on: bool,
    /// The `orchestrator` route: its own channel, else the default channel.
    pub(crate) channel_id: Option<String>,
    pub(crate) min_interval_seconds: u64,
}

/// What made the dashboard change.
#[derive(Clone, Debug, Default)]
pub(crate) struct Trigger {
    /// The generation the command acts for.
    pub(crate) generation: u32,
    /// Send now even inside the interval: the last slot released, a generation ending, a stop
    /// or an expired exception.
    pub(crate) immediate: bool,
    /// A new `auto` reading, when the command made one.
    pub(crate) auto: Option<AutoSnapshot>,
}

/// What one call did, for the slot command's result.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Report {
    /// `off`, `channel-not-configured`, `stale-generation`, `deferred`, `created`, `edited` or
    /// `failed`.
    pub(crate) outcome: &'static str,
    /// Whether a worsening notice was posted.
    pub(crate) notified: bool,
    pub(crate) warnings: Vec<String>,
    /// One line the orchestrator tells the user (not configured, or three failures in a row).
    pub(crate) tell_user: Option<String>,
    /// Whether the state must be saved.
    pub(crate) changed: bool,
}

/// Show `text` as plain characters in Discord: Markdown, mention and link syntax are escaped,
/// and an `@` can never become a mention even if the allow-list were ignored.
pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' | '*' | '_' | '~' | '|' | '`' | '>' | '<' | '[' | ']' | '(' | ')' | '#' | ':' => {
                out.push('\\');
                out.push(character);
            }
            '@' => out.push_str("@\u{200B}"),
            '\n' | '\r' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

fn bar(percent: f64) -> String {
    let clamped = percent.clamp(0.0, 100.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let filled = ((clamped / 100.0) * BAR_CELLS as f64).round() as usize;
    format!(
        "{}{}",
        "▰".repeat(filled),
        "▱".repeat(BAR_CELLS.saturating_sub(filled))
    )
}

fn elapsed(seconds: u64, korean: bool) -> String {
    let minutes = seconds / 60;
    match (minutes / 60, korean) {
        (0, true) => format!("{minutes}분"),
        (0, false) => format!("{minutes}m"),
        (hours, true) => format!("{hours}시간 {}분", minutes % 60),
        (hours, false) => format!("{hours}h {}m", minutes % 60),
    }
}

fn state_line(auto: Option<&AutoSnapshot>, korean: bool) -> String {
    let Some(auto) = auto else {
        return if korean {
            "auto: 아직 읽지 않음".to_owned()
        } else {
            "auto: not read yet".to_owned()
        };
    };
    let meaning = match (auto.severity(), auto.halted, korean) {
        (Severity::Stopped, true, true) => "자동 작업 정지(하한 또는 소진)",
        (Severity::Stopped, true, false) => "automatic work stopped (floor or exhausted)",
        (Severity::Stopped, false, true) => "사용량을 읽지 못해 새 자동 작업 없음",
        (Severity::Stopped, false, false) => "usage unreadable; no new automatic work",
        (Severity::WaitReset, _, true) => "5시간 한도 초기화 대기",
        (Severity::WaitReset, _, false) => "waiting for the 5-hour reset",
        (Severity::DeferLarge, _, true) => "큰 작업 미룸, 작은 작업만 1개씩",
        (Severity::DeferLarge, _, false) => "large tasks deferred, one small task at a time",
        (Severity::SmallOnly, _, true) => "작은 작업만",
        (Severity::SmallOnly, _, false) => "small tasks only",
        (Severity::Calm, _, true) => "평소대로 진행",
        (Severity::Calm, _, false) => "working as usual",
    };
    format!("auto: {} · {meaning}", plain(&auto.state))
}

/// The dashboard text without the separator line, which the bot path adds.
pub(crate) fn content(view: &View, state: &DashboardState, now: u64) -> String {
    let korean = view.korean;
    let mut lines = Vec::new();
    lines.push(if korean {
        format!(
            "**작업자 자리 현황판** · {} · 지휘 세대 {}",
            plain(&view.repository),
            view.generation
        )
    } else {
        format!(
            "**Worker slot dashboard** · {} · generation {}",
            plain(&view.repository),
            view.generation
        )
    });
    lines.push(state_line(state.auto.as_ref(), korean));
    for window in state.auto.iter().flat_map(|auto| auto.windows.iter()) {
        lines.push(format!(
            "{} {} {:.0}% · {} <t:{}:R>",
            plain(&window.label),
            bar(window.remaining_percent),
            window.remaining_percent.clamp(0.0, 100.0),
            if korean { "초기화" } else { "resets" },
            window.resets_at
        ));
    }
    for slot in 1..=view.capacity.max(1) {
        match view.slots.iter().find(|row| row.slot == slot) {
            Some(row) => {
                let mut parts = vec![format!("`{slot}`"), plain(&row.task_id), plain(&row.state)];
                if let Some(model) = &row.model {
                    parts.push(plain(model));
                }
                if let Some(size) = &row.size {
                    parts.push(plain(size));
                }
                parts.push(elapsed(row.elapsed_seconds, korean));
                lines.push(parts.join(" · "));
                for context in &row.context {
                    lines.push(format!("  {}", plain(context)));
                }
            }
            None => lines.push(format!(
                "`{slot}` {}",
                if korean { "비어 있음" } else { "free" }
            )),
        }
    }
    lines.push(if korean {
        format!("마지막 수정: <t:{now}:T>")
    } else {
        format!("Last edit: <t:{now}:T>")
    });
    lines.join("\n")
}

/// The ringing notice for a worse `auto` state (design "알림 문구"). Halts are OV170-111's.
pub(crate) fn notice(auto: &AutoSnapshot, korean: bool) -> String {
    let reset = auto.resets_at;
    let at = |style: char| reset.map_or_else(String::new, |at| format!("<t:{at}:{style}>"));
    match (auto.severity(), korean) {
        (Severity::DeferLarge, true) => format!(
            "주간 한도가 빠듯한 상태. 큰 작업은 미루고 작은 작업만 1개씩 진행. 주간 초기화: {}",
            at('F')
        ),
        (Severity::DeferLarge, false) => format!(
            "The weekly limit is tight. Large tasks wait; one small task at a time. Weekly reset: {}",
            at('F')
        ),
        (Severity::WaitReset, true) => format!(
            "5시간 한도 부족, {} 초기화 예정. 새 작업은 초기화 뒤 자동으로 이어감(실행 중 작업은 계속)",
            at('R')
        ),
        (Severity::WaitReset, false) => format!(
            "The 5-hour limit is low and resets {}. New work continues after the reset (running work goes on)",
            at('R')
        ),
        (Severity::SmallOnly, true) => format!(
            "5시간 한도 부족, 초기화까지 멀어 작은 작업만 진행. 초기화: {}",
            at('F')
        ),
        (Severity::SmallOnly, false) => format!(
            "The 5-hour limit is low and its reset is far off, so only small tasks run. Reset: {}",
            at('F')
        ),
        (_, true) => format!(
            "사용량을 읽지 못해 자동 작업을 새로 시작하지 않는 상태(원인: {}). 직접 시키는 일은 계속 가능",
            plain(&auto.reason_code)
        ),
        (_, false) => format!(
            "Usage could not be read, so no new automatic work starts (cause: {}). Work you ask for directly continues",
            plain(&auto.reason_code)
        ),
    }
}

fn bot_failure(error: BotError) -> String {
    match error.status() {
        Some(status) => format!("{}-{status}", error.as_str()),
        None => error.as_str().to_owned(),
    }
}

/// Bring the dashboard up to date for one slot command. `bot` opens the Hive bot only when
/// something is sent, so a missing token is decided without any network call.
pub(crate) fn update<B, M>(
    state: &mut DashboardState,
    settings: &Settings,
    trigger: &Trigger,
    view: &View,
    now: u64,
    bot: M,
) -> Report
where
    B: DiscordBot,
    M: FnOnce() -> Result<B, BotError>,
{
    let mut report = Report {
        outcome: "off",
        ..Report::default()
    };
    if !settings.discord_enabled || !settings.dashboard_on {
        return report;
    }
    let Some(channel) = settings.channel_id.as_deref() else {
        report.outcome = "channel-not-configured";
        if !state.not_configured_reported {
            state.not_configured_reported = true;
            report.changed = true;
            report.tell_user = Some(
                "the Discord slot dashboard is on but no orchestrator or default channel is saved; the dashboard stays off until one is set with `hive setup`".to_owned(),
            );
        }
        return report;
    };
    state.schema_version = 1;
    if trigger.generation < state.generation {
        report.outcome = "stale-generation";
        report.warnings.push(format!(
            "dashboard edit refused: generation {} no longer owns the dashboard message (generation {} does)",
            trigger.generation, state.generation
        ));
        return report;
    }
    report.changed = true;
    state.not_configured_reported = false;
    // Ownership moves to a newer generation with the message itself (takeover).
    state.generation = trigger.generation;
    if state.channel_id.as_deref() != Some(channel) {
        state.channel_id = Some(channel.to_owned());
        state.message_id = None;
    }
    let (immediate, ring) = take_auto(state, trigger);
    state.sequence += 1;
    let sequence = state.sequence;
    let inside_interval = state.message_id.is_some()
        && state
            .last_sent_at
            .is_some_and(|last| now < last.saturating_add(settings.min_interval_seconds));
    if inside_interval && !immediate && ring.is_none() {
        state.pending = true;
        report.outcome = "deferred";
        return report;
    }
    let mut bot = match bot() {
        Ok(bot) => bot,
        Err(error) => {
            fail(state, &mut report, bot_failure(error));
            return report;
        }
    };
    if let Some(auto) = &ring {
        match bot.create_message(channel, &notice(auto, view.korean)) {
            Ok(_) => report.notified = true,
            Err(error) => report.warnings.push(format!(
                "dashboard worsening notice failed: {}",
                bot_failure(error)
            )),
        }
    }
    let text = content(view, state, now);
    let sent = match state.message_id.clone() {
        Some(message) => match bot.edit_message(channel, &message, &text) {
            // The message was deleted: post one new message and own it.
            Err(BotError::Rejected(404)) => bot.create_message(channel, &text).map(Some),
            other => other.map(|()| None),
        },
        None => bot.create_message(channel, &text).map(Some),
    };
    match sent {
        Ok(created) => {
            report.outcome = if created.is_some() {
                "created"
            } else {
                "edited"
            };
            if let Some(id) = created {
                state.message_id = Some(id);
            }
            state.last_sent_at = Some(now);
            state.sent_sequence = sequence;
            state.pending = false;
            state.consecutive_failures = 0;
            state.failure_reported = false;
            state.last_error = None;
        }
        Err(error) => fail(state, &mut report, bot_failure(error)),
    }
    report
}

/// Store a new `auto` reading. Returns whether to send at once and the worse reading to ring.
/// A halt is OV170-111's notice alone; the dashboard only edits, at once.
fn take_auto(state: &mut DashboardState, trigger: &Trigger) -> (bool, Option<AutoSnapshot>) {
    let Some(auto) = &trigger.auto else {
        return (trigger.immediate, None);
    };
    let before = state
        .auto
        .as_ref()
        .map_or(Severity::Calm, AutoSnapshot::severity);
    state.auto = Some(auto.clone());
    if auto.halted {
        (true, None)
    } else if auto.severity() > before {
        (trigger.immediate, Some(auto.clone()))
    } else {
        (trigger.immediate, None)
    }
}

fn fail(state: &mut DashboardState, report: &mut Report, reason: String) {
    report.outcome = "failed";
    state.pending = true;
    state.consecutive_failures = state.consecutive_failures.saturating_add(1);
    report
        .warnings
        .push(format!("dashboard edit failed: {reason}"));
    state.last_error = Some(reason);
    if state.consecutive_failures >= FAILURES_BEFORE_REPORT && !state.failure_reported {
        state.failure_reported = true;
        report.tell_user = Some(format!(
            "the Discord slot dashboard failed {} times in a row (last: {}); work goes on, check the bot and channel",
            state.consecutive_failures,
            state.last_error.as_deref().unwrap_or("unknown")
        ));
    }
}

#[cfg(test)]
#[path = "dashboard_tests.rs"]
mod tests;
