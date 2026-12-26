//! The orchestrator's Discord slot dashboard (OV170-169).
//!
//! One message shows every held worker slot and is edited from then on; a new message, which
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
/// Longest task name shown.
const TASK_NAME_CHARS: usize = 60;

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
    /// The state before an unreadable value. Discord says nothing about a failed measurement, so
    /// the next real value is compared with this one (OV170-373).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_known_state: Option<String>,
}

impl AutoSnapshot {
    /// Usage could not be read. Discord never says so (maintainer rule 2026-12-23); the slot
    /// command, the status command and the session start do.
    fn unreadable(&self) -> bool {
        self.severity() == Severity::Stopped && !self.halted
    }

    /// The severity the reader of the channel knows about.
    fn known_severity(&self) -> Severity {
        if self.unreadable() {
            self.last_known_state
                .as_deref()
                .map_or(Severity::Calm, Severity::of_state)
        } else {
            self.severity()
        }
    }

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
    pub(crate) elapsed_seconds: u64,
    /// The worker session's measured context line with its source, from the OV170-180 records
    /// only. Empty without a measurement: "not measured" tells the reader nothing.
    pub(crate) context: Vec<String>,
}

/// Everything one dashboard message shows. No file content, path, account name or brief.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    /// The repository folder's name only.
    pub(crate) repository: String,
    /// The base worker limit; overclock lifts it, so more slots than this can be held.
    pub(crate) capacity: u8,
    pub(crate) overclock: bool,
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
    /// The `orchestrator` route: its own channel, else the loop, decision or mediation channel,
    /// else the default channel.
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

/// Show untrusted `text` as plain characters in Discord, cut to `max` characters.
fn plain(text: &str, max: usize) -> String {
    hive_core::decision::discord_excerpt(text, max)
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

/// What the `auto` reading means for automatic work.
fn auto_meaning(auto: &AutoSnapshot, korean: bool) -> &'static str {
    match (auto.severity(), korean) {
        (Severity::Stopped, true) => "정지(하한 또는 소진)",
        (Severity::Stopped, false) => "stopped (floor or exhausted)",
        (Severity::WaitReset, true) => "5시간 한도 초기화 대기",
        (Severity::WaitReset, false) => "waiting for the 5-hour reset",
        (Severity::DeferLarge, true) => "큰 작업 미룸, 작은 작업만 1개씩",
        (Severity::DeferLarge, false) => "large tasks deferred, one small task at a time",
        (Severity::SmallOnly, true) => "작은 작업만",
        (Severity::SmallOnly, false) => "small tasks only",
        (Severity::Calm, true) => "평소대로 진행",
        (Severity::Calm, false) => "working as usual",
    }
}

/// The usage group, or nothing before the first reading and while usage cannot be read.
fn usage_lines(auto: Option<&AutoSnapshot>, korean: bool) -> Vec<String> {
    let Some(auto) = auto.filter(|auto| !auto.unreadable()) else {
        return Vec::new();
    };
    let mut lines = vec![format!(
        "🚦 {}  {}",
        if korean {
            "자동 작업"
        } else {
            "Automatic work"
        },
        auto_meaning(auto, korean)
    )];
    for window in &auto.windows {
        let name = crate::usage_notice::known_window(&window.label, korean)
            .map_or_else(|| plain(&window.label, 24), str::to_owned);
        lines.push(format!(
            "{} {name}  {} {}%",
            crate::usage_notice::window_icon(&window.label),
            crate::usage_notice::bar(window.remaining_percent),
            crate::usage_notice::percent(window.remaining_percent.clamp(0.0, 100.0))
        ));
        lines.push(format!(
            "🔄 {name} {}  <t:{}:R>",
            if korean { "초기화" } else { "reset" },
            window.resets_at
        ));
    }
    lines
}

/// `1️⃣` to `🔟`; keycaps end there, so a higher slot is `#️⃣ 11`.
fn slot_number(slot: u8) -> String {
    match slot {
        1..=9 => format!("{slot}\u{fe0f}\u{20e3}"),
        10 => "\u{1f51f}".to_owned(),
        other => format!("#\u{fe0f}\u{20e3} {other}"),
    }
}

/// The icon and words of a slot state ([`hive_core::slot_ledger::SlotState`]).
fn state_words(state: &str, korean: bool) -> String {
    let (icon, ko, en) = match state {
        "launching" => ("🚀", "시작하는 중", "Starting"),
        "running" => ("🏃", "일하는 중", "Working"),
        "pr-open" => ("📬", "PR 열림", "PR open"),
        "merging" => ("🔀", "병합하는 중", "Merging"),
        "cleanup" => ("🧹", "정리하는 중", "Cleaning up"),
        "uncertain" => ("❓", "결과 확인 필요", "Needs a check"),
        other => return format!("▫️ {}", plain(other, 24)),
    };
    format!("{icon} {}", if korean { ko } else { en })
}

/// `claude-opus-5-6` as `Opus 5.6`; any other model name as it was recorded.
fn model_name(model: &str) -> String {
    let mut parts = model.strip_prefix("claude-").unwrap_or_default().split('-');
    let family = parts.next().unwrap_or_default();
    let version = parts.collect::<Vec<_>>();
    let versioned = !version.is_empty()
        && version
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    let mut letters = family.chars();
    match letters.next() {
        Some(first) if versioned && family.bytes().all(|byte| byte.is_ascii_lowercase()) => {
            format!(
                "{}{} {}",
                first.to_ascii_uppercase(),
                letters.as_str(),
                version.join(".")
            )
        }
        _ => plain(model, 40),
    }
}

/// How many workers hold a slot against the base limit.
fn count_line(view: &View) -> String {
    let (held, base) = (view.slots.len(), view.capacity.max(1));
    let over = held > usize::from(base);
    let note = match (view.overclock, over, view.korean) {
        (true, _, true) => ", overclock 켜짐",
        (true, _, false) => ", overclock on",
        (false, true, true) => ", 기본보다 많음",
        (false, true, false) => ", more than the limit",
        (false, false, _) => "",
    };
    match (held, view.korean) {
        (0, true) => format!("💤 일하는 작업자 없음 (기본 {base}명{note})"),
        (0, false) => format!("💤 No workers right now (limit {base}{note})"),
        (_, true) => format!("⚡ {held}명 일하는 중 (기본 {base}명{note})"),
        (1, false) => format!("⚡ 1 worker busy (limit {base}{note})"),
        (_, false) => format!("⚡ {held} workers busy (limit {base}{note})"),
    }
}

/// How much one rendering shows, so a crowded dashboard still fits one message.
#[derive(Clone, Copy)]
struct Detail {
    name_chars: usize,
    context: bool,
    slots: usize,
}

fn render(view: &View, state: &DashboardState, now: u64, detail: Detail) -> String {
    let korean = view.korean;
    let mut groups = vec![vec![
        format!(
            "👷 **{} · {}**",
            if korean {
                "작업자 현황"
            } else {
                "Workers"
            },
            plain(&view.repository, 60)
        ),
        count_line(view),
    ]];
    let mut rows = view.slots.iter().collect::<Vec<_>>();
    rows.sort_by_key(|row| row.slot);
    for row in rows.iter().take(detail.slots) {
        let mut facts = vec![
            state_words(&row.state, korean),
            format!("⏱️ {}", elapsed(row.elapsed_seconds, korean)),
        ];
        facts.extend(
            row.model
                .as_deref()
                .map(|model| format!("🤖 {}", model_name(model))),
        );
        let mut lines = vec![
            format!(
                "{} {}",
                slot_number(row.slot),
                plain(&row.task_id, detail.name_chars)
            ),
            facts.join(" · "),
        ];
        if detail.context {
            lines.extend(
                row.context
                    .iter()
                    .map(|line| format!("🧠 {}", plain(line, 120))),
            );
        }
        groups.push(lines);
    }
    let hidden = rows.len().saturating_sub(detail.slots);
    if hidden > 0 {
        groups.push(vec![if korean {
            format!("➕ 외 {hidden}명")
        } else {
            format!("➕ {hidden} more")
        }]);
    }
    groups.push(usage_lines(state.auto.as_ref(), korean));
    groups.push(vec![if korean {
        format!("🔄 마지막 수정 <t:{now}:t>")
    } else {
        format!("🔄 Last edit <t:{now}:t>")
    }]);
    crate::usage_notice::groups(&groups)
}

/// The dashboard text without the separator line, which the bot path adds. Every held slot is
/// shown, above the base limit too. When Discord's length limit would cut the text, context
/// lines go first, then long names, then the last slots, which are counted instead.
pub(crate) fn content(view: &View, state: &DashboardState, now: u64) -> String {
    let room = super::MAX_MESSAGE_CHARS - super::MESSAGE_SEPARATOR.chars().count() - 1;
    let all = view.slots.len();
    let full = Detail {
        name_chars: TASK_NAME_CHARS,
        context: true,
        slots: all,
    };
    let short = Detail {
        name_chars: 24,
        context: false,
        slots: all,
    };
    [
        full,
        Detail {
            context: false,
            ..full
        },
    ]
    .into_iter()
    .chain((0..=all).rev().map(|slots| Detail { slots, ..short }))
    .map(|detail| render(view, state, now, detail))
    .find(|text| text.chars().count() <= room)
    .unwrap_or_default()
}

/// The ringing notice for a worse `auto` state (design "알림 문구"). Halts are OV170-111's.
/// A known reset is the large heading, in the reader's own time zone. `None` for a state this
/// channel says nothing about: calm, a halt, or usage that could not be read.
pub(crate) fn notice(auto: &AutoSnapshot, korean: bool) -> Option<String> {
    let (title, facts, reset) = match (auto.severity(), korean) {
        (Severity::DeferLarge, true) => (
            "🟠 **주간 한도가 빠듯함**",
            vec!["🐢 큰 작업은 미루고 작은 작업만 1개씩 진행"],
            "주간 초기화",
        ),
        (Severity::DeferLarge, false) => (
            "🟠 **The weekly limit is tight**",
            vec!["🐢 Large tasks wait, one small task at a time"],
            "Weekly reset",
        ),
        (Severity::WaitReset, true) => (
            "⏳ **5시간 한도 부족**",
            vec![
                "▶️ 실행 중인 작업은 계속 진행",
                "🔁 새 작업은 초기화 뒤 자동으로 이어감",
            ],
            "초기화",
        ),
        (Severity::WaitReset, false) => (
            "⏳ **The 5-hour limit is low**",
            vec![
                "▶️ Running work goes on",
                "🔁 New work continues after the reset",
            ],
            "Reset",
        ),
        (Severity::SmallOnly, true) => (
            "🟡 **5시간 한도 부족**",
            vec!["🐢 초기화까지 멀어 작은 작업만 진행"],
            "초기화",
        ),
        (Severity::SmallOnly, false) => (
            "🟡 **The 5-hour limit is low**",
            vec!["🐢 The reset is far off, so only small tasks run"],
            "Reset",
        ),
        (Severity::Calm | Severity::Stopped, _) => return None,
    };
    let reset = auto.resets_at.map_or_else(Vec::new, |at| {
        vec![
            format!("🔄 {reset}  <t:{at}:R>"),
            format!("# ⏰ <t:{at}:F>"),
        ]
    });
    Some(crate::usage_notice::groups(&[
        vec![title.to_owned()],
        facts.into_iter().map(str::to_owned).collect(),
        reset,
    ]))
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
    if let Some(text) = ring.and_then(|auto| notice(&auto, view.korean)) {
        match bot.create_message(channel, &text) {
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
        .map_or(Severity::Calm, AutoSnapshot::known_severity);
    let last_known_state = state.auto.as_ref().and_then(|old| {
        if old.unreadable() {
            old.last_known_state.clone()
        } else {
            Some(old.state.clone())
        }
    });
    state.auto = Some(AutoSnapshot {
        last_known_state: last_known_state.filter(|_| auto.unreadable()),
        ..auto.clone()
    });
    if auto.halted {
        (true, None)
    } else if auto.unreadable() {
        (trigger.immediate, None)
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
