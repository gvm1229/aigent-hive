//! Optional, outbound-only Discord notification for usage-guard halts and other notices.
//!
//! Hive uses one Discord bot for every Discord purpose and no webhook. The bot token is read
//! from the fixed `HIVE_DISCORD_BOT_TOKEN` environment variable at the moment of a call and is
//! never persisted, emitted, logged or added to a diagnostic report. The saved settings hold only
//! plain channel IDs (OV170-060): one default channel and, for each message category the user
//! split out, its own channel. Hive imposes no layout. Channel IDs are not secrets. Interactive
//! setup may list the bot's channels by name with read-only calls (`channels`). Delivery is best
//! effort: guard enforcement remains fail-closed even when Discord is unavailable.

pub(crate) mod bot;
pub(crate) mod channels;
pub(crate) mod dashboard;
pub(crate) mod register;

use super::{emit_action_result, ActionResult};
pub(crate) use crate::user_setup::DiscordCategory;
pub(crate) use hive_core::loop_decision::DISCORD_BOT_TOKEN_ENV as BOT_TOKEN_ENV;
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const DISCORD_API: &str = "https://discord.com/api/v10";
const DISCORD_TIMEOUT: Duration = Duration::from_secs(5);
const DELIVERY_ATTEMPTS: usize = 2;
const DISCORD_USAGE: &str = "\
Inspect the host-owned Discord inbound continuation boundary.

USAGE:
    hive discord inbound --host codex|claude|antigravity [--output json]
    hive discord test --category usage-guard|loop|decision|mediation|orchestrator [--user-root <dir>] [--language en|ko] [--fields <field,...>] [--output json]
    hive discord test --channel-id <CHANNEL_ID> [--language en|ko] [--fields <field,...>] [--output json]
    hive discord bot-check [--output json]
    hive discord register [--channel-id <CHANNEL_ID>] [--timeout <seconds>] [--user-root <dir>] [--language en|ko] [--output json]

Hive uses one Discord bot for every Discord purpose. Its token is always read from
the HIVE_DISCORD_BOT_TOKEN environment variable, which you set yourself; Hive never
asks for a variable name. Channel IDs are plain IDs, not secrets.

Message categories: usage-guard (halt notices, missing-measurement warnings,
usage-monitor alerts), loop (autonomous-loop status), decision (questions answered
by an emoji reaction) and mediation (hive msg notices). Each category goes to the
channel you chose for it in setup, otherwise to the default channel. A loop whose
scorecard sets decision_channel.channel_id sends its decisions there.
test --category sends a test notice along that category's saved route.

Interactive setup lists the text channels the bot can see by name (read-only
GET /users/@me/guilds and /guilds/{id}/channels), so you pick channels instead of
typing IDs. Without the token, a network or a visible channel it asks for IDs.

Discord notification delivery remains outbound-only. Claude inbound handling is
delegated to the official Claude Discord Channel plugin. Codex continuation is
unsupported by decision (OV170-192): forwarding Discord text with `codex queue
--resume` or `codex exec resume` would make Hive start a Codex turn from untrusted
remote text, and Hive starts no host or worker. Decision questions are answered by
a reaction (`hive loop ask|answer`); Codex's own remote features stay the user's.

Autonomous-loop decision requests (`hive loop ask|answer`) read one answer only as
a reaction by an allowed user on the request's own message. bot-check checks the
token's shape in HIVE_DISCORD_BOT_TOKEN locally; it never calls Discord and never
prints the token.

register learns who answers those decision questions: the bot posts one message in the
saved decision channel (else the default channel, or --channel-id), adds a check-mark
reaction and waits up to --timeout seconds (default 120, 10 to 600) for the first person
who is not the bot to press it. That user ID is saved as
usage_guard.discord.allowed_user_ids, which a loop uses when its scorecard lists no
decision_channel.allowed_user_ids. Someone else in the channel could press first, so the
found ID is always shown. With no saved channel it refuses before calling Discord.

Setup also saves what a decision question does when nobody answers in time
(usage_guard.discord.no_reply_mode: auto, manual or independent) and the longest wait
(usage_guard.discord.decision_wait_seconds, 60 to 86400, default 1800). With manual,
all loop work holds until the answer; hive loop wait watches the message without a
model, and hive loop resume continues a loop paused by the deadline with the answer
given in the AI agent session. See hive loop --help.
";

/// The line that starts every Hive Discord message, so consecutive messages are easy to tell
/// apart. Discord Markdown has no horizontal rule, so it is a run of heavy box-drawing lines.
pub(crate) const MESSAGE_SEPARATOR: &str = "━━━━━━━━━━━━━━━━━━━━━━━━";
/// Discord's message length limit in characters.
pub(crate) const MAX_MESSAGE_CHARS: usize = 2000;

/// `content` with exactly one [`MESSAGE_SEPARATOR`] line in front, within Discord's limit. A
/// separator already in front is not repeated, so editing a sent message never doubles it; a
/// long body is cut, never the separator.
pub(crate) fn separated(content: &str) -> String {
    let mut body = content;
    while let Some(rest) = body.strip_prefix(MESSAGE_SEPARATOR) {
        body = rest.strip_prefix('\n').unwrap_or(rest);
    }
    let room = MAX_MESSAGE_CHARS - MESSAGE_SEPARATOR.chars().count() - 1;
    format!(
        "{MESSAGE_SEPARATOR}\n{}",
        body.chars().take(room).collect::<String>()
    )
}

/// Non-sensitive halt fields allowed in an outbound notification.
pub(crate) struct UsageHaltNotification<'a> {
    pub(crate) project_name: &'a str,
    pub(crate) host_scope: &'a str,
    pub(crate) selected_window: &'a str,
    /// Why the halt was recorded: it selects the recovery advice.
    pub(crate) decision: &'a str,
    pub(crate) remaining_percent: Option<f64>,
    pub(crate) measured_at: u64,
    pub(crate) evidence_digest: &'a str,
    pub(crate) run_id: Option<&'a str>,
    pub(crate) request_summary: Option<&'a str>,
    pub(crate) progress: Option<&'a str>,
    pub(crate) request_privacy: &'a str,
    pub(crate) interface_language: &'a str,
    pub(crate) message_fields: &'a [String],
}

/// Non-sensitive fields of a missing-measurement warning (OV160-013 U5). Work continues.
pub(crate) struct UsageObservationWarning<'a> {
    pub(crate) project_name: &'a str,
    pub(crate) host_scope: &'a str,
    pub(crate) missing_windows: &'a [&'a str],
    pub(crate) cause: &'a str,
    pub(crate) capture_reason: Option<&'a str>,
    pub(crate) interface_language: &'a str,
}

/// `YYYY-MM-DD HH:MM:SS UTC`, the plain text next to a Discord `<t:N:F>` timestamp.
pub(crate) fn utc_time(at: u64) -> String {
    let days = i64::try_from(at / 86_400).unwrap_or(0);
    let rest = at % 86_400;
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        hive_core::workspace::civil_date(days),
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Localized label of one usage window value.
pub(crate) fn window_display(window: &str, korean: bool) -> &'static str {
    match (window, korean) {
        ("session", true) => "세션(5시간)",
        ("session", false) => "session (5-hour)",
        ("weekly", true) => "주간",
        ("weekly", false) => "weekly",
        ("provider", true) => "제공자 한도",
        ("provider", false) => "provider quota",
        (_, true) => "알 수 없음",
        (_, false) => "unknown",
    }
}

fn host_display(host: &str) -> &str {
    match host {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => other,
    }
}

/// Localized cause of a missing measurement.
pub(crate) fn observation_cause_display(
    cause: &str,
    host: &str,
    capture_reason: Option<&str>,
    korean: bool,
) -> String {
    match (cause, korean) {
        ("no-measurement", true) if host == "claude" => {
            "상태 표시줄 기록 없음(상태 표시줄 연결 없음 또는 첫 응답 전)".to_owned()
        }
        ("no-measurement", false) if host == "claude" => {
            "no status-line capture (status line not connected, or before the first response)"
                .to_owned()
        }
        ("no-measurement", true) if host == "antigravity" => {
            "상태 표시줄 기록 없음(Antigravity CLI 상태 표시줄 연결 없음, 첫 응답 전, 또는 IDE 세션)"
                .to_owned()
        }
        ("no-measurement", false) if host == "antigravity" => {
            "no status-line capture (Antigravity CLI status line not connected, before the first response, or IDE session)"
                .to_owned()
        }
        ("no-measurement", true) => "측정값 없음".to_owned(),
        ("no-measurement", false) => "no measurement".to_owned(),
        ("measurement-stale", true) => "마지막 측정이 오래됨".to_owned(),
        ("measurement-stale", false) => "the last measurement is too old".to_owned(),
        ("relay-required", true) => {
            "데스크톱 앱 사용량 전달이 120초보다 오래됨(get_usage 다시 전달 필요)".to_owned()
        }
        ("relay-required", false) => {
            "the desktop usage relay is older than 120 seconds (relay get_usage again)".to_owned()
        }
        ("window-missing", true) => "호스트가 이 한도를 보고하지 않음".to_owned(),
        ("window-missing", false) => "the host did not report this window".to_owned(),
        ("capture-failed", true) => format!(
            "상태 표시줄 기록 거부({})",
            capture_reason.unwrap_or("capture-failed")
        ),
        ("capture-failed", false) => format!(
            "status-line capture rejected ({})",
            capture_reason.unwrap_or("capture-failed")
        ),
        ("fallback-required", true) => "대체 측정 동의 필요".to_owned(),
        ("fallback-required", false) => "fallback measurement needs consent".to_owned(),
        ("no-measurement-target", true) => {
            "이 계정에는 측정할 구독 사용량 한도가 없음(API 키 등)".to_owned()
        }
        ("no-measurement-target", false) => {
            "this account has no subscription usage limit to measure (such as an API key)".to_owned()
        }
        ("sensor-unavailable", true) => "측정 도구 사용 불가".to_owned(),
        ("sensor-unavailable", false) => "usage sensor unavailable".to_owned(),
        (_, true) => "측정값 확인 불가".to_owned(),
        (_, false) => "measurement could not be verified".to_owned(),
    }
}

/// The one command that makes the host's usage measurable.
pub(crate) fn observation_fix_command(host: &str) -> &'static str {
    match host {
        "claude" => "hive setup --scope user --section usage --claude-statusline preview",
        "codex" => "hive usage probe-native --host codex",
        "antigravity" => "hive setup --scope user --section usage --antigravity-statusline preview",
        _ => "hive setup --scope user --section usage",
    }
}

/// Dedicated missing-measurement notice. It never says that work stopped.
pub(crate) fn observation_warning_content(warning: &UsageObservationWarning<'_>) -> String {
    let korean = warning.interface_language == "ko";
    let windows = warning
        .missing_windows
        .iter()
        .map(|window| window_display(window, korean))
        .collect::<Vec<_>>()
        .join(", ");
    let cause = observation_cause_display(
        warning.cause,
        warning.host_scope,
        warning.capture_reason,
        korean,
    );
    let project = display_project_name(warning.project_name);
    let host = host_display(warning.host_scope);
    let fix = observation_fix_command(warning.host_scope);
    if korean {
        format!(
            "⚠️ **Aigent Hive 사용량 확인 경고**\n사용량을 측정하지 못해 경고 후 작업을 계속합니다.\n\n📊 **빠진 측정**\n한도: {windows}\n원인: {cause}\n\n📋 **작업 정보**\n프로젝트: {project}\n호스트: {host}\n\n🔧 **해결 방법**\n`{fix}`"
        )
    } else {
        format!(
            "⚠️ **Aigent Hive usage check warning**\nUsage could not be measured. Work continues with this warning.\n\n📊 **Missing measurement**\nwindows: {windows}\ncause: {cause}\n\n📋 **Task details**\nproject: {project}\nhost: {host}\n\n🔧 **To fix**\n`{fix}`"
        )
    }
}

/// What happened to a structural-unavailability exception (OV170-173).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StructuralExceptionEvent {
    Granted,
    /// Ended by expiry, a policy change or a measurement that arrived.
    Ended,
    Revoked,
}

/// Non-sensitive fields of a structural-unavailability exception notice (OV170-173).
pub(crate) struct StructuralExceptionNotice<'a> {
    pub(crate) event: StructuralExceptionEvent,
    pub(crate) project_name: &'a str,
    pub(crate) host_scope: &'a str,
    pub(crate) max_slots: u8,
    pub(crate) expires_at: u64,
    /// Why it ended (`expired`, `policy-changed`, `measured`); only for [`StructuralExceptionEvent::Ended`].
    pub(crate) reason: &'a str,
    pub(crate) interface_language: &'a str,
}

/// One notice per grant, end and revoke of the exception. Each names the "usage unconfirmed"
/// state while it lasts.
pub(crate) fn structural_exception_content(notice: &StructuralExceptionNotice<'_>) -> String {
    let korean = notice.interface_language == "ko";
    let project = display_project_name(notice.project_name);
    let host = host_display(notice.host_scope);
    let slots = notice.max_slots;
    let at = notice.expires_at;
    let time = utc_time(at);
    match (notice.event, korean) {
        (StructuralExceptionEvent::Granted, true) => format!(
            "🟡 **Aigent Hive 사용량 미확인 상태 시작**\n사용량을 잴 대상이 없는 계정이라 이번 세션에 한해 자동 작업을 자리 {slots}개까지 허용했습니다.\n\n📋 **작업 정보**\n프로젝트: {project}\n호스트: {host}\n끝나는 때: <t:{at}:F> ({time})\n\n🔧 **취소**\n`hive usage exception revoke`"
        ),
        (StructuralExceptionEvent::Granted, false) => format!(
            "🟡 **Aigent Hive usage unconfirmed: exception granted**\nThis account has no usage limit to measure, so automatic work may use up to {slots} slot(s) in this session only.\n\n📋 **Task details**\nproject: {project}\nhost: {host}\nends: <t:{at}:F> ({time})\n\n🔧 **To cancel**\n`hive usage exception revoke`"
        ),
        (StructuralExceptionEvent::Ended, true) => format!(
            "⏹️ **Aigent Hive 사용량 미확인 예외 종료**\n자동 작업 허용이 끝났습니다(이유: {}). 이제 자동 작업은 일반 규칙을 따릅니다.\n\n📋 **작업 정보**\n프로젝트: {project}\n호스트: {host}",
            match notice.reason {
                "expired" => "허용 시간 만료",
                "policy-changed" => "사용량 보호 설정 변경",
                "measured" => "사용량 측정값 도착",
                other => other,
            }
        ),
        (StructuralExceptionEvent::Ended, false) => format!(
            "⏹️ **Aigent Hive usage-unconfirmed exception ended**\nAutomatic work is no longer allowed by the exception (reason: {}). Automatic work follows the usual rules again.\n\n📋 **Task details**\nproject: {project}\nhost: {host}",
            notice.reason
        ),
        (StructuralExceptionEvent::Revoked, true) => format!(
            "⏹️ **Aigent Hive 사용량 미확인 예외 취소**\n사용자가 자동 작업 허용을 취소했습니다. 이제 자동 작업은 일반 규칙을 따릅니다.\n\n📋 **작업 정보**\n프로젝트: {project}\n호스트: {host}"
        ),
        (StructuralExceptionEvent::Revoked, false) => format!(
            "⏹️ **Aigent Hive usage-unconfirmed exception revoked**\nThe user revoked the exception. Automatic work follows the usual rules again.\n\n📋 **Task details**\nproject: {project}\nhost: {host}"
        ),
    }
}

pub(crate) fn default_message_fields() -> Vec<String> {
    [
        "remaining-usage",
        "project",
        "request",
        "progress",
        "host",
        "resume",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

pub(crate) fn valid_message_fields(fields: &[String]) -> bool {
    !fields.is_empty()
        && fields.len() <= 8
        && fields.iter().all(|field| {
            matches!(
                field.as_str(),
                "remaining-usage"
                    | "project"
                    | "request"
                    | "progress"
                    | "host"
                    | "resume"
                    | "measured-at"
                    | "evidence"
            )
        })
        && fields
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == fields.len()
}

/// Opaque delivery outcome intentionally excluding the token and any response body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NotificationOutcome {
    Disabled,
    /// Discord notices are on, but no alert channel ID is saved yet.
    ChannelNotConfigured,
    InvalidChannelId,
    MissingBotToken,
    InvalidBotToken,
    Sent,
    DeliveryFailed,
}

impl NotificationOutcome {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ChannelNotConfigured => "channel-not-configured",
            Self::InvalidChannelId => "invalid-channel-id",
            Self::MissingBotToken => "missing-bot-token",
            Self::InvalidBotToken => "invalid-bot-token",
            Self::Sent => "sent",
            Self::DeliveryFailed => "delivery-failed",
        }
    }

    /// Nothing could be sent because Discord is off or not set up yet (no network call).
    pub(crate) const fn not_configured(self) -> bool {
        matches!(
            self,
            Self::Disabled | Self::ChannelNotConfigured | Self::MissingBotToken
        )
    }
}

/// The resolved channel per message category (OV170-060) with the one Discord switch. Built
/// from the user setup, where a pre-OV170-060 single `channel_id` already became the default.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DiscordRoutes {
    pub(crate) enabled: bool,
    channels: BTreeMap<DiscordCategory, String>,
    /// Saved people whose reactions answer decision questions (OV170-074).
    allowed_user_ids: Vec<String>,
    /// Saved no-reply mode and longest waiting time for decision questions (OV170-075).
    no_reply_mode: Option<hive_core::loop_decision::NoReplyMode>,
    decision_wait_seconds: Option<u64>,
}

impl DiscordRoutes {
    pub(crate) fn from_preferences(discord: &crate::user_setup::DiscordGuardPreferences) -> Self {
        Self {
            enabled: discord.enabled,
            channels: DiscordCategory::ALL
                .into_iter()
                .filter_map(|category| {
                    discord
                        .channel_for(category)
                        .map(|id| (category, id.to_owned()))
                })
                .collect(),
            allowed_user_ids: discord.allowed_user_ids.clone(),
            no_reply_mode: discord.no_reply_mode,
            decision_wait_seconds: discord.decision_wait_seconds,
        }
    }

    /// The saved no-reply mode for decision questions, only while Discord notices are on.
    pub(crate) fn no_reply_mode(&self) -> Option<hive_core::loop_decision::NoReplyMode> {
        self.no_reply_mode.filter(|_| self.enabled)
    }

    /// The saved longest waiting time for decision questions, only while Discord notices are on.
    pub(crate) fn decision_wait_seconds(&self) -> Option<u64> {
        self.decision_wait_seconds.filter(|_| self.enabled)
    }

    /// The saved people who answer decision questions, only while Discord notices are on.
    pub(crate) fn allowed_users(&self) -> &[String] {
        if self.enabled {
            &self.allowed_user_ids
        } else {
            &[]
        }
    }

    /// The saved channel of one category (its own, else the default). `None` means
    /// `channel-not-configured`; the enabled switch is separate.
    pub(crate) fn channel(&self, category: DiscordCategory) -> Option<&str> {
        self.channels.get(&category).map(String::as_str)
    }

    /// The channel of one category only while Discord notices are on.
    pub(crate) fn active_channel(&self, category: DiscordCategory) -> Option<&str> {
        self.channel(category).filter(|_| self.enabled)
    }
}

/// Read the saved Discord routes from the user root's setup. Never calls Discord. A missing
/// setup reads as nothing saved.
pub(crate) fn saved_routes(user_root: &Path) -> Result<DiscordRoutes, String> {
    let root = crate::user_install::open_user_root_for_setup(user_root)?;
    let config = crate::user_setup::load_operational_config(&root)
        .map_err(|error| error.message().to_owned())?;
    Ok(config.map_or_else(DiscordRoutes::default, |config| {
        DiscordRoutes::from_preferences(&config.usage_guard.discord)
    }))
}

/// A Discord channel ID: a plain snowflake, never a secret.
pub(crate) fn valid_channel_id(value: &str) -> bool {
    hive_core::loop_decision::valid_snowflake(value)
}

/// Return the explicit host boundary for Discord-originated continuation.
pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty() || arguments.iter().any(|argument| argument == "--help") {
        print!("{DISCORD_USAGE}");
        return ExitCode::SUCCESS;
    }
    let result = match arguments.first().map(String::as_str) {
        Some("inbound") => parse_inbound(&arguments[1..]).map(inbound_result),
        Some("test") => parse_test(&arguments[1..])
            .and_then(|parsed| resolve_test_channel(parsed, saved_routes_for_test))
            .map(|parsed| test_result(&parsed)),
        Some("bot-check") => {
            parse_bot_check(&arguments[1..]).map(|()| bot_check_result(BOT_TOKEN_ENV))
        }
        Some("register") => parse_register(&arguments[1..]).map(|parsed| {
            register_result(
                &parsed,
                resolve_user_root,
                register::register_live,
                crate::user_setup::set_discord_allowed_users,
            )
        }),
        Some(action) => Err(format!("unknown Discord action: {action}")),
        None => unreachable!("empty arguments returned above"),
    };
    let result = result.unwrap_or_else(|message| ActionResult {
        schema_version: 1,
        action: "InspectDiscordInbound",
        status: "error",
        exit_code: 2,
        code: "hive.invalid-input",
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    });
    emit_action_result(&result)
}

/// Where a test notice goes: an explicit ID, or the saved route of one category.
#[derive(Debug, Eq, PartialEq)]
enum TestChannel {
    Id(String),
    Saved {
        category: DiscordCategory,
        user_root: Option<PathBuf>,
    },
}

#[derive(Debug)]
struct TestArguments {
    channel: TestChannel,
    language: String,
    fields: Vec<String>,
}

const TEST_USAGE: &str = "Discord test requires --category usage-guard|loop|decision|mediation|orchestrator [--user-root <dir>] or --channel-id <CHANNEL_ID>, then [--language en|ko] [--fields <field,...>] [--output json]";

/// Turn `--category <key>` into that category's saved channel ID (its own, else the default).
/// No saved ID refuses the test before any network call and names the setup command.
fn resolve_test_channel(
    mut arguments: TestArguments,
    load: impl FnOnce(Option<&Path>) -> Result<DiscordRoutes, String>,
) -> Result<TestArguments, String> {
    let TestChannel::Saved {
        category,
        user_root,
    } = &arguments.channel
    else {
        return Ok(arguments);
    };
    let category = *category;
    let routes = load(user_root.as_deref())?;
    let channel = routes.channel(category).ok_or_else(|| {
        format!(
            "no Discord channel is saved for {} (neither its own nor the default); set one with hive setup --scope user --section notifications, or pass --channel-id <CHANNEL_ID>; nothing was sent",
            category.as_str()
        )
    })?;
    arguments.channel = TestChannel::Id(channel.to_owned());
    Ok(arguments)
}

fn saved_routes_for_test(user_root: Option<&Path>) -> Result<DiscordRoutes, String> {
    saved_routes(&resolve_user_root(user_root)?)
}

fn resolve_user_root(user_root: Option<&Path>) -> Result<PathBuf, String> {
    match user_root {
        Some(root) => Ok(root.to_owned()),
        None => crate::user_install::resolve_user_root_path()
            .map_err(|_| "cannot find the Hive user root; pass --user-root <dir>".to_owned()),
    }
}

#[derive(Debug, Eq, PartialEq)]
struct RegisterArguments {
    channel_id: Option<String>,
    timeout_seconds: u64,
    user_root: Option<PathBuf>,
    language: Option<String>,
}

const REGISTER_USAGE: &str = "Discord register takes [--channel-id <CHANNEL_ID>] [--timeout <seconds>] [--user-root <dir>] [--language en|ko] [--output json]";

fn parse_register(arguments: &[String]) -> Result<RegisterArguments, String> {
    let mut parsed = RegisterArguments {
        channel_id: None,
        timeout_seconds: register::DEFAULT_TIMEOUT_SECONDS,
        user_root: None,
        language: None,
    };
    let mut index = 0;
    while index < arguments.len() {
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| REGISTER_USAGE.to_owned())?;
        match arguments[index].as_str() {
            "--channel-id" if valid_channel_id(value) => parsed.channel_id = Some(value.clone()),
            "--channel-id" => {
                return Err(
                    "Discord register --channel-id must be a Discord channel ID (17 to 20 digits)"
                        .to_owned(),
                )
            }
            "--timeout" => {
                parsed.timeout_seconds = value
                    .parse()
                    .ok()
                    .filter(|seconds| {
                        (register::MIN_TIMEOUT_SECONDS..=register::MAX_TIMEOUT_SECONDS)
                            .contains(seconds)
                    })
                    .ok_or_else(|| {
                        format!(
                            "Discord register --timeout must be {} to {} seconds",
                            register::MIN_TIMEOUT_SECONDS,
                            register::MAX_TIMEOUT_SECONDS
                        )
                    })?;
            }
            "--user-root" => parsed.user_root = Some(PathBuf::from(value)),
            "--language" if matches!(value.as_str(), "en" | "ko") => {
                parsed.language = Some(value.clone());
            }
            "--output" if value == "json" => {}
            _ => return Err(REGISTER_USAGE.to_owned()),
        }
        index += 2;
    }
    Ok(parsed)
}

/// One `register` outcome as a result.
fn register_outcome(
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    message: String,
    data: serde_json::Value,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "RegisterDiscordUser",
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

/// `hive discord register` (OV170-074): check the saved setup and the channel before any
/// Discord call, find the first person who presses the reaction, then save that ID as the one
/// allowed user. `find` and `save` are injected so tests never reach Discord.
#[allow(clippy::too_many_lines)]
fn register_result(
    arguments: &RegisterArguments,
    resolve_root: impl FnOnce(Option<&Path>) -> Result<PathBuf, String>,
    find: impl FnOnce(&str, u64, bool) -> Result<register::Registered, register::RegisterError>,
    save: impl FnOnce(&Path, &[String]) -> Result<crate::user_setup::DiscordUsersUpdate, String>,
) -> ActionResult {
    const SETUP: &str = "hive setup --scope user --section notifications";
    // Refusals before any Discord call.
    let refuse = |code: &'static str, outcome: &str, message: String| {
        let mut result = register_outcome(
            "not-configured",
            5,
            code,
            message,
            json!({"outcome": outcome, "user_id": null, "channel_id": arguments.channel_id,
                "token_environment": BOT_TOKEN_ENV, "discord_called": false}),
        );
        result.next_action = Some(SETUP.to_owned());
        result
    };
    let missing = "hive.discord-register-setup-missing";
    let root = match resolve_root(arguments.user_root.as_deref()) {
        Ok(root) => root,
        Err(message) => return refuse(missing, "setup-missing", message),
    };
    let config = crate::user_install::open_user_root_for_setup(&root).and_then(|root| {
        crate::user_setup::load_operational_config(&root)
            .map_err(|error| error.message().to_owned())
    });
    let config = match config {
        Ok(Some(config)) => config,
        Ok(None) => {
            return refuse(
                missing,
                "setup-missing",
                format!("no global Hive setup is saved; run {SETUP} first; Discord was not called"),
            )
        }
        Err(message) => return refuse(missing, "setup-missing", message),
    };
    let discord = &config.usage_guard.discord;
    if !discord.enabled {
        return refuse(
            "hive.discord-register-disabled",
            "discord-disabled",
            format!("Discord notices are off; turn them on with {SETUP}; Discord was not called"),
        );
    }
    let routes = DiscordRoutes::from_preferences(discord);
    let Some(channel_id) = arguments.channel_id.clone().or_else(|| {
        routes
            .active_channel(DiscordCategory::Decision)
            .map(str::to_owned)
    }) else {
        return refuse(
            "hive.discord-register-channel-not-configured",
            "channel-not-configured",
            format!("no Discord channel is saved for decisions (neither its own nor the default); set one with {SETUP}, or pass --channel-id <CHANNEL_ID>; Discord was not called"),
        );
    };
    let korean = arguments.language.as_deref().map_or(
        config.interface_language == crate::user_setup::InterfaceLanguage::Ko,
        |language| language == "ko",
    );
    let data = |outcome: &str, user_id: Option<&str>| {
        json!({"outcome": outcome, "user_id": user_id, "channel_id": channel_id,
            "token_environment": BOT_TOKEN_ENV})
    };
    let registered = match find(&channel_id, arguments.timeout_seconds, korean) {
        Ok(registered) => registered,
        Err(register::RegisterError::TimedOut) => {
            let mut result = register_outcome(
                "verification-failed",
                5,
                "hive.discord-register-timed-out",
                format!(
                    "nobody but the bot pressed the reaction within {} seconds; nothing was saved",
                    arguments.timeout_seconds
                ),
                data(register::RegisterError::TimedOut.as_str(), None),
            );
            result.next_action = Some("hive discord register".to_owned());
            return result;
        }
        Err(register::RegisterError::Bot(error)) => {
            let code = match error {
                bot::BotError::MissingToken => "hive.discord-register-missing-bot-token",
                bot::BotError::InvalidToken => "hive.discord-register-invalid-bot-token",
                _ => "hive.discord-register-unreachable",
            };
            let mut data = data(error.as_str(), None);
            data["http_status"] = json!(error.status());
            return register_outcome(
                "verification-failed",
                5,
                code,
                format!(
                    "{} Nothing was saved.",
                    register::RegisterError::Bot(error).describe(false)
                ),
                data,
            );
        }
    };
    let user_id = registered.user_id;
    match save(&root, std::slice::from_ref(&user_id)) {
        Ok(update) if update.changed_paths.is_empty() => register_outcome(
            "success",
            0,
            "hive.discord-user-already-registered",
            format!(
                "Discord user {user_id} pressed the reaction and was already saved; nothing changed"
            ),
            data("already-registered", Some(&user_id)),
        ),
        Ok(update) => {
            let mut data = data("registered", Some(&user_id));
            data["previous_user_ids"] = json!(update.previous);
            let mut result = register_outcome(
                "success",
                0,
                "hive.discord-user-registered",
                format!("Discord user {user_id} pressed the reaction and now answers decision questions; check that this is you"),
                data,
            );
            result.changed_paths = update.changed_paths;
            result
        }
        Err(message) => register_outcome(
            "error",
            1,
            "hive.discord-register-save-failed",
            format!("Discord user {user_id} pressed the reaction, but saving failed: {message}"),
            data("save-failed", Some(&user_id)),
        ),
    }
}

/// The refusal for a removed option that named an environment variable (webhook or token).
fn fixed_token_refusal(option: &str) -> String {
    format!(
        "{option} was removed: Hive uses one Discord bot and always reads its token from {BOT_TOKEN_ENV}; set that user environment variable instead"
    )
}

fn parse_test(arguments: &[String]) -> Result<TestArguments, String> {
    let mut channel_id = None;
    let mut category = None;
    let mut user_root = None;
    let mut language = "en".to_owned();
    let mut fields = default_message_fields();
    let mut index = 0;
    while index < arguments.len() {
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| "Discord test option requires a value".to_owned())?;
        match arguments[index].as_str() {
            "--channel-id" => channel_id = Some(value.clone()),
            "--category" => {
                category = Some(DiscordCategory::parse(value).ok_or_else(|| {
                    "Discord test --category must be usage-guard, loop, decision or mediation"
                        .to_owned()
                })?);
            }
            "--user-root" => user_root = Some(PathBuf::from(value)),
            "--webhook-env" => return Err(fixed_token_refusal("--webhook-env")),
            "--language" if matches!(value.as_str(), "en" | "ko") => language.clone_from(value),
            "--fields" => fields = value.split(',').map(str::to_owned).collect(),
            "--output" if value == "json" => {}
            _ => return Err(TEST_USAGE.to_owned()),
        }
        index += 2;
    }
    let channel = match (channel_id, category) {
        (Some(channel_id), None) if user_root.is_none() => {
            if !valid_channel_id(&channel_id) {
                return Err(
                    "Discord test --channel-id must be a Discord channel ID (17 to 20 digits)"
                        .to_owned(),
                );
            }
            TestChannel::Id(channel_id)
        }
        (None, Some(category)) => TestChannel::Saved {
            category,
            user_root,
        },
        _ => return Err(TEST_USAGE.to_owned()),
    };
    if !valid_message_fields(&fields) {
        return Err(
            "Discord test requires a valid language, non-empty unique fields, and --output json"
                .to_owned(),
        );
    }
    Ok(TestArguments {
        channel,
        language,
        fields,
    })
}

fn test_result(arguments: &TestArguments) -> ActionResult {
    let TestChannel::Id(channel_id) = &arguments.channel else {
        unreachable!("resolve_test_channel turns a saved category into an ID")
    };
    let payload = payload_for(
        &UsageHaltNotification {
            project_name: "example-project",
            host_scope: "codex",
            selected_window: "session",
            decision: "halted",
            remaining_percent: Some(20.0),
            measured_at: 0,
            evidence_digest: "sha256:test-notification",
            run_id: None,
            request_summary: None,
            progress: None,
            request_privacy: "summary",
            interface_language: &arguments.language,
            message_fields: &arguments.fields,
        },
        true,
    );
    let outcome = deliver_payload(
        true,
        Some(channel_id),
        &payload,
        |name| env::var(name).ok(),
        https_transport,
    );
    let (status, exit_code, code, message) = match outcome {
        NotificationOutcome::Sent => (
            "success",
            0,
            "hive.discord-test-sent",
            "Discord connection test sent",
        ),
        NotificationOutcome::MissingBotToken => (
            "verification-failed",
            5,
            "hive.discord-test-missing-bot-token",
            "Discord connection test found no bot token in HIVE_DISCORD_BOT_TOKEN; nothing was sent",
        ),
        NotificationOutcome::InvalidBotToken => (
            "verification-failed",
            5,
            "hive.discord-test-invalid-bot-token",
            "The value in HIVE_DISCORD_BOT_TOKEN does not look like a bot token; nothing was sent",
        ),
        _ => (
            "verification-failed",
            5,
            "hive.discord-test-delivery-failed",
            "Discord connection test could not be delivered",
        ),
    };
    ActionResult {
        schema_version: 1,
        action: "TestDiscordNotification",
        status,
        exit_code,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({ "outcome": outcome.as_str(), "token_environment": BOT_TOKEN_ENV })),
    }
}

/// `bot-check` takes no name: the token is always in [`BOT_TOKEN_ENV`]. The removed
/// `--token-env` still parses when it names that variable, and is refused clearly otherwise.
fn parse_bot_check(arguments: &[String]) -> Result<(), String> {
    let usage = "Discord bot-check takes no token option: hive discord bot-check [--output json]";
    let rest = match arguments {
        [option, name, rest @ ..] if option == "--token-env" => {
            if name != BOT_TOKEN_ENV {
                return Err(fixed_token_refusal("--token-env"));
            }
            rest
        }
        rest => rest,
    };
    match rest {
        [] => Ok(()),
        [output, json] if output == "--output" && json == "json" => Ok(()),
        _ => Err(usage.to_owned()),
    }
}

/// Check the bot token's shape locally (OV170-005). The token is never printed or sent.
fn bot_check_result(environment_name: &str) -> ActionResult {
    let outcome = bot::token_from_env(environment_name).map(|_| ());
    let (status, exit_code, code, message, outcome) = match outcome {
        Ok(()) => (
            "success",
            0,
            "hive.discord-bot-token-shaped",
            "The bot token in HIVE_DISCORD_BOT_TOKEN has the expected shape; Discord was not called",
            "token-shaped",
        ),
        Err(bot::BotError::MissingToken) => (
            "verification-failed",
            5,
            "hive.discord-bot-token-missing",
            "HIVE_DISCORD_BOT_TOKEN holds no bot token",
            bot::BotError::MissingToken.as_str(),
        ),
        Err(error) => (
            "verification-failed",
            5,
            "hive.discord-bot-token-invalid",
            "The value in HIVE_DISCORD_BOT_TOKEN does not look like a Discord bot token",
            error.as_str(),
        ),
    };
    ActionResult {
        schema_version: 1,
        action: "CheckDiscordBot",
        status,
        exit_code,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "outcome": outcome,
            "environment": environment_name,
            "discord_called": false,
        })),
    }
}

fn parse_inbound(arguments: &[String]) -> Result<&str, String> {
    if !matches!(arguments.len(), 2 | 4)
        || arguments.first().map(String::as_str) != Some("--host")
        || (arguments.len() == 4
            && (arguments.get(2).map(String::as_str) != Some("--output")
                || arguments.get(3).map(String::as_str) != Some("json")))
    {
        return Err("Discord inbound requires --host <host> --output json".to_owned());
    }
    match arguments.get(1).map(String::as_str) {
        Some("codex" | "claude" | "antigravity") => Ok(arguments[1].as_str()),
        _ => Err("Discord inbound host must be codex, claude, or antigravity".to_owned()),
    }
}

fn inbound_result(host: &str) -> ActionResult {
    let (status, exit_code, code, message, owner) = match host {
        "claude" => (
            "success",
            0,
            "hive.discord-inbound-delegated",
            "Claude Discord inbound continuation is owned by the official Claude Discord Channel plugin",
            "claude-official-discord-channel",
        ),
        "codex" => (
            "unsupported",
            4,
            "hive.discord-inbound-unsupported",
            "Codex Discord inbound session continuation is unsupported by decision: forwarding Discord text with `codex queue --resume` or `codex exec resume` would make Hive start a Codex turn from untrusted remote text, and Hive starts no host or worker; answer decision questions by reaction (`hive loop ask|answer`)",
            "none",
        ),
        "antigravity" => (
            "unsupported",
            4,
            "hive.discord-inbound-unsupported",
            "Antigravity Discord inbound session continuation is unsupported",
            "none",
        ),
        _ => unreachable!("parse_inbound validates the host"),
    };
    ActionResult {
        schema_version: 1,
        action: "InspectDiscordInbound",
        status,
        exit_code,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "direction": "inbound",
            "owner": owner,
            "outbound_notification_only": true,
            "decision": if host == "codex" { Some("not-adopted") } else { None },
            "alternative": if host == "codex" { Some("hive loop ask|answer") } else { None },
        })),
    }
}

#[derive(Serialize)]
struct DiscordPayload {
    content: String,
    allowed_mentions: AllowedMentions,
}

#[derive(Serialize)]
struct AllowedMentions {
    parse: Vec<String>,
}

/// The exact text a halt notice would send.
#[cfg(test)]
pub(crate) fn halt_content(halt: &UsageHaltNotification<'_>) -> String {
    payload_for(halt, false).content
}

/// One prepared bot request: `POST /channels/{channel_id}/messages` with `Authorization: Bot`.
///
/// The authorization value is private and hidden from `Debug`, so it can reach only the
/// transport's request header, never a result, log or report.
pub(crate) struct BotPost {
    url: String,
    authorization: String,
    body: Vec<u8>,
}

impl BotPost {
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn body(&self) -> &[u8] {
        &self.body
    }

    fn authorization(&self) -> &str {
        &self.authorization
    }
}

impl std::fmt::Debug for BotPost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BotPost")
            .field("url", &self.url)
            .field("authorization", &"<hidden>")
            .finish_non_exhaustive()
    }
}

/// Deliver one fresh halt notification if the optional integration is enabled.
pub(crate) fn notify_usage_halt(
    enabled: bool,
    channel_id: Option<&str>,
    halt: &UsageHaltNotification<'_>,
) -> NotificationOutcome {
    deliver_payload(
        enabled,
        channel_id,
        &payload_for(halt, false),
        |name| env::var(name).ok(),
        https_transport,
    )
}

/// Deliver one prepared notice (OV160-006 mediation, usage warnings) through the one bot.
///
/// The caller builds the text from bounded, non-secret fields; it is cut to Discord's 2000
/// characters and mentions stay disabled. One call is one delivery attempt in the existing
/// transport sense; the caller records the outcome and never calls again for the same event.
pub(crate) fn notify_content(
    enabled: bool,
    channel_id: Option<&str>,
    content: &str,
) -> NotificationOutcome {
    notify_content_with(
        enabled,
        channel_id,
        content,
        |name| env::var(name).ok(),
        https_transport,
    )
}

/// [`notify_content`] with an injected variable lookup and transport (OV170-053).
///
/// The usage monitor sends its usage-guard notices through this path so tests can use a fake
/// sender. Production callers pass [`std::env::var`] and [`https_transport`].
pub(crate) fn notify_content_with<R, F>(
    enabled: bool,
    channel_id: Option<&str>,
    content: &str,
    resolve: R,
    deliver: F,
) -> NotificationOutcome
where
    R: FnOnce(&str) -> Option<String>,
    F: FnMut(&BotPost) -> Result<(), ()>,
{
    deliver_payload(
        enabled,
        channel_id,
        &content_payload(content),
        resolve,
        deliver,
    )
}

/// Check the settings and token without any network call, then post with one retry.
fn deliver_payload<R, F>(
    enabled: bool,
    channel_id: Option<&str>,
    payload: &DiscordPayload,
    resolve: R,
    mut deliver: F,
) -> NotificationOutcome
where
    R: FnOnce(&str) -> Option<String>,
    F: FnMut(&BotPost) -> Result<(), ()>,
{
    if !enabled {
        return NotificationOutcome::Disabled;
    }
    let Some(channel_id) = channel_id else {
        return NotificationOutcome::ChannelNotConfigured;
    };
    if !valid_channel_id(channel_id) {
        return NotificationOutcome::InvalidChannelId;
    }
    let Some(token) = resolve(BOT_TOKEN_ENV).filter(|token| !token.trim().is_empty()) else {
        return NotificationOutcome::MissingBotToken;
    };
    let token = token.trim();
    if !hive_core::loop_decision::plausible_bot_token(token) {
        return NotificationOutcome::InvalidBotToken;
    }
    // Every message on this path starts with the one separator line and stays in the limit.
    let payload = DiscordPayload {
        content: separated(&payload.content),
        allowed_mentions: AllowedMentions { parse: Vec::new() },
    };
    let Ok(body) = serde_json::to_vec(&payload) else {
        return NotificationOutcome::DeliveryFailed;
    };
    let request = BotPost {
        url: format!("{DISCORD_API}/channels/{channel_id}/messages"),
        authorization: format!("Bot {token}"),
        body,
    };
    for _ in 0..DELIVERY_ATTEMPTS {
        if deliver(&request).is_ok() {
            return NotificationOutcome::Sent;
        }
    }
    NotificationOutcome::DeliveryFailed
}

fn content_payload(content: &str) -> DiscordPayload {
    DiscordPayload {
        content: content.chars().take(2000).collect(),
        allowed_mentions: AllowedMentions { parse: Vec::new() },
    }
}

fn payload_for(halt: &UsageHaltNotification<'_>, test: bool) -> DiscordPayload {
    let korean = halt.interface_language == "ko";
    let request_summary = matches!(halt.request_privacy, "summary" | "raw-prompt")
        .then_some(halt.request_summary)
        .flatten();
    let mut lines = Vec::<String>::new();
    if test {
        lines.push(
            if korean {
                "🧪 **시험 알림**"
            } else {
                "🧪 **Test notification**"
            }
            .to_owned(),
        );
        lines.push(
            if korean {
                "이 형식은 자유롭게 변경을 요청할 수 있습니다."
            } else {
                "You can freely ask to change this format."
            }
            .to_owned(),
        );
        lines.push(String::new());
    }
    lines.push(
        if korean {
            "🚨 **Aigent Hive 사용량 보호 알림**"
        } else {
            "🚨 **Aigent Hive usage guard alert**"
        }
        .to_owned(),
    );
    lines.push(
        if korean {
            "작업이 중단되었습니다."
        } else {
            "Workflow stopped."
        }
        .to_owned(),
    );
    let mut previous_section = None;
    for field in halt.message_fields {
        let Some(line) = notification_field_line(halt, request_summary, field, korean) else {
            continue;
        };
        let section = match field.as_str() {
            "remaining-usage" => "usage",
            "resume" => "resume",
            _ => "task",
        };
        if previous_section != Some(section) {
            lines.push(String::new());
            lines.push(
                match (section, korean) {
                    ("usage", true) => "📊 **사용량**",
                    ("usage", false) => "📊 **Usage**",
                    ("resume", true) => "▶️ **작업을 계속하려면**",
                    ("resume", false) => "▶️ **To continue this task**",
                    (_, true) => "📋 **작업 정보**",
                    (_, false) => "📋 **Task details**",
                }
                .to_owned(),
            );
            previous_section = Some(section);
        }
        lines.push(line);
    }
    DiscordPayload {
        content: lines.join("\n"),
        allowed_mentions: AllowedMentions { parse: Vec::new() },
    }
}

fn notification_field_line(
    halt: &UsageHaltNotification<'_>,
    request_summary: Option<&str>,
    field: &str,
    korean: bool,
) -> Option<String> {
    Some(match field {
        // Claude's own screen counts up (used); Codex and Antigravity count down (remaining).
        "remaining-usage" => {
            let used = crate::usage_control::native_usage_direction(halt.host_scope) == "used";
            let label = match (used, korean) {
                (true, true) => "사용한 양",
                (true, false) => "used",
                (false, true) => "남은 사용량",
                (false, false) => "remaining usage",
            };
            let shown = halt
                .remaining_percent
                .map(|remaining| if used { 100.0 - remaining } else { remaining });
            format!("{label}: {}", display_usage_percent(shown, korean))
        }
        "project" => format!(
            "{}: {}",
            if korean { "프로젝트" } else { "project" },
            display_project_name(halt.project_name)
        ),
        // A start-of-work check has no run plan; say so instead of an empty field.
        "request" if korean && halt.run_id.is_none() => "요청: 실행 계획 없음".to_owned(),
        "request" if halt.run_id.is_none() => "request: no run plan".to_owned(),
        "request" if korean => request_summary.map_or_else(
            || "요청: 공유하지 않음(확인 가능한 작업 요약 없음)".to_owned(),
            |summary| format!("요청: {summary}"),
        ),
        "request" => request_summary.map_or_else(
            || "request: not shared (no canonical request summary is available)".to_owned(),
            |summary| format!("request: {summary}"),
        ),
        "progress" if korean && halt.run_id.is_none() => "진행 상태: 실행 계획 없음".to_owned(),
        "progress" if halt.run_id.is_none() => "progress: no run plan".to_owned(),
        "progress" if korean => halt.progress.map_or_else(
            || "진행 상태: 알 수 없음(확인 가능한 작업 진행 정보 없음)".to_owned(),
            |progress| format!("진행 상태: {progress} 완료 항목"),
        ),
        "progress" => halt.progress.map_or_else(
            || "progress: unknown (no canonical run progress is available)".to_owned(),
            |progress| format!("progress: {progress} checklist items complete"),
        ),
        "host" => format!(
            "{}: {} · {}",
            if korean { "호스트" } else { "host" },
            host_display(halt.host_scope),
            window_display(halt.selected_window, korean)
        ),
        "resume" if halt.decision == "usage-reset" => if korean {
            "사용량 초기화를 감지해 새 할당량을 지키려고 멈췄습니다. 계속하려면 이 프로젝트의 Hive 대화에서 새 요청을 보내세요."
        } else {
            "Hive stopped to protect the quota after a detected reset. To continue, send a new request in this project's Hive conversation."
        }
        .to_owned(),
        // Without a measurement there is nothing to recover above the threshold.
        "resume" if halt.remaining_percent.is_none() => {
            let fix = observation_fix_command(halt.host_scope);
            if korean {
                format!("한도 초과가 아니라 사용량을 읽지 못해 멈췄습니다. 같은 요청을 반복하기 전에 측정을 복구하세요: `{fix}`")
            } else {
                format!("Usage could not be read; this is not a reached limit. Restore the measurement before you repeat the request: `{fix}`")
            }
        }
        "resume" if crate::usage_control::native_usage_direction(halt.host_scope) == "used" => {
            used_direction_resume(halt, korean)
        }
        // Asking to continue before usage recovers only repeats the same stop, so the advice
        // names the recovery condition first.
        "resume" if korean => halt.run_id.map_or_else(
            || "사용량이 기준 위로 회복된 뒤(초기화 뒤) 이 프로젝트의 Hive 대화에서 새 요청을 보내세요. 새 요청마다 사용량을 다시 확인합니다."
                .to_owned(),
            |run_id| {
                format!(
                    "사용량이 기준 위로 회복된 뒤 이 프로젝트의 Hive 대화에서 run `{run_id}` 이어 하기를 요청하세요."
                )
            },
        ),
        "resume" => halt.run_id.map_or_else(
            || "After usage recovers above the threshold (after the reset), send a new request in this project's Hive conversation. Each new request rechecks usage."
                .to_owned(),
            |run_id| {
                format!(
                    "After usage recovers above the threshold, ask this project's Hive conversation to continue run `{run_id}`."
                )
            },
        ),
        "measured-at" => format!(
            "{}: {}",
            if korean {
                "측정 시각"
            } else {
                "measured at"
            },
            halt.measured_at
        ),
        "evidence" => format!(
            "{}: {}",
            if korean {
                "검증 참조"
            } else {
                "evidence reference"
            },
            halt.evidence_digest
        ),
        _ => return None,
    })
}

/// A used number counts up, so recovery means falling below the stop point.
fn used_direction_resume(halt: &UsageHaltNotification<'_>, korean: bool) -> String {
    match (korean, halt.run_id) {
                (true, None) => "사용량이 초기화되어 사용한 양이 멈춤 기준 아래로 내려간 뒤 이 프로젝트의 Hive 대화에서 새 요청을 보내세요. 새 요청마다 사용량을 다시 확인합니다.".to_owned(),
                (true, Some(run_id)) => format!("사용량이 초기화되어 사용한 양이 멈춤 기준 아래로 내려간 뒤 이 프로젝트의 Hive 대화에서 run `{run_id}` 이어 하기를 요청하세요."),
                (false, None) => "After usage resets below the stop point, send a new request in this project's Hive conversation. Each new request rechecks usage.".to_owned(),
                (false, Some(run_id)) => format!("After usage resets below the stop point, ask this project's Hive conversation to continue run `{run_id}`."),
            }
}

fn display_usage_percent(percent: Option<f64>, korean: bool) -> String {
    percent
        .filter(|value| value.is_finite() && (0.0..=100.0).contains(value))
        .map_or_else(
            || {
                if korean {
                    "알 수 없음".to_owned()
                } else {
                    "unknown".to_owned()
                }
            },
            |value| format!("{value:.2}%"),
        )
}

fn display_project_name(value: &str) -> String {
    let allowed = !value.is_empty()
        && value.len() <= 80
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, ' ' | '.' | '_' | '-')
        });
    if allowed {
        value.to_owned()
    } else {
        format!(
            "project-{}",
            &hive_core::sha256_digest(value.as_bytes())[7..19]
        )
    }
}

/// The bounded HTTPS client shared by the notice transport and the setup channel listing:
/// HTTPS only, a short global timeout and Discord's bot user agent.
fn https_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(DISCORD_TIMEOUT))
        .user_agent(concat!(
            "DiscordBot (https://github.com/gvm1229/aigent-hive, ",
            env!("CARGO_PKG_VERSION"),
            ")"
        ))
        .build()
        .into()
}

/// The bounded HTTPS bot transport used by every outbound notice. No gateway connection and
/// no privileged intent: one REST call that creates one message.
pub(crate) fn https_transport(request: &BotPost) -> Result<(), ()> {
    https_agent()
        .post(request.url())
        .header("authorization", request.authorization())
        .header("content-type", "application/json")
        .send(request.body())
        .map(|_| ())
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::{
        bot, content_payload, observation_warning_content, parse_register, register,
        register_result, saved_routes, separated, DiscordPayload, RegisterArguments,
        UsageObservationWarning, MAX_MESSAGE_CHARS, MESSAGE_SEPARATOR,
    };
    use super::{
        bot_check_result, default_message_fields, deliver_payload, display_project_name,
        inbound_result, parse_bot_check, parse_test, payload_for, resolve_test_channel,
        DiscordCategory, DiscordRoutes, NotificationOutcome, TestChannel, UsageHaltNotification,
        BOT_TOKEN_ENV,
    };
    use std::path::{Path, PathBuf};

    const CHANNEL: &str = "123456789012345678";

    /// A token-shaped fake value. It never reaches Discord: every test transport is a closure.
    fn fake_token() -> String {
        format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13))
    }

    #[test]
    fn bot_check_is_local_uses_the_fixed_name_and_never_prints_the_token() {
        let args = |values: &[&str]| values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        assert!(parse_bot_check(&args(&[])).is_ok());
        assert!(parse_bot_check(&args(&["--output", "json"])).is_ok());
        // The removed option still parses when it names the fixed variable.
        assert!(
            parse_bot_check(&args(&["--token-env", BOT_TOKEN_ENV, "--output", "json"])).is_ok()
        );
        let other = parse_bot_check(&args(&["--token-env", "HIVE_BOT"])).unwrap_err();
        assert!(other.contains("HIVE_DISCORD_BOT_TOKEN"), "{other}");
        assert!(parse_bot_check(&args(&["--token-env"])).is_err());
        assert!(parse_bot_check(&args(&["--output", "text"])).is_err());
        let missing = bot_check_result("HIVE_TEST_OV170_005_ABSENT_TOKEN");
        assert_eq!(missing.code, "hive.discord-bot-token-missing");
        let data = missing.data.unwrap();
        assert_eq!(data["discord_called"], false);
        assert_eq!(data["outcome"], "missing-bot-token");
    }

    fn notification(fields: &[String]) -> UsageHaltNotification<'_> {
        UsageHaltNotification {
            project_name: "aigent-hive",
            host_scope: "codex",
            selected_window: "weekly",
            decision: "halted",
            remaining_percent: Some(18.5),
            measured_at: 1_700_000_000,
            evidence_digest: "sha256:allowed-evidence",
            run_id: None,
            request_summary: None,
            progress: None,
            request_privacy: "summary",
            interface_language: "en",
            message_fields: fields,
        }
    }

    #[test]
    fn payload_excludes_session_prompt_and_credentials() {
        let fields = default_message_fields();
        let payload =
            serde_json::to_string(&payload_for(&notification(&fields), false)).expect("payload");

        assert!(payload.contains("allowed_mentions"));
        assert!(!payload.contains("session"));
        assert!(!payload.contains("prompt"));
        assert!(!payload.contains("token"));
        assert!(!payload.contains("webhook"));
        assert!(payload.contains("project: aigent-hive"));
        assert!(payload.contains("progress: no run plan"));
        assert!(payload.contains("request: no run plan"));
        assert!(payload.contains("host: Codex · weekly"));
        assert!(payload.contains("remaining usage: 18.50%"));
        assert!(!payload.contains("continue the task"));
    }

    #[test]
    fn korean_halt_names_the_window_and_drops_the_looping_continue_advice() {
        let fields = default_message_fields();
        let mut notification = notification(&fields);
        notification.interface_language = "ko";
        notification.host_scope = "claude";
        notification.selected_window = "session";
        let payload = payload_for(&notification, false).content;

        assert!(payload.contains("호스트: Claude Code · 세션(5시간)"));
        assert!(payload.contains("요청: 실행 계획 없음"));
        assert!(payload.contains("진행 상태: 실행 계획 없음"));
        assert!(payload.contains("멈춤 기준 아래로 내려간 뒤"));
        assert!(!payload.contains("기준 위로"));
        assert!(!payload.contains("작업을 계속 진행해 주세요"));
        assert!(!payload.contains("unknown"));
    }

    #[test]
    fn claude_halts_show_used_and_unreadable_usage_never_promises_recovery() {
        let fields = default_message_fields();
        let mut notification = notification(&fields);
        notification.interface_language = "ko";
        notification.host_scope = "claude";
        notification.remaining_percent = Some(3.0);
        let limited = payload_for(&notification, false).content;
        assert!(limited.contains("사용한 양: 97.00%"), "{limited}");
        assert!(!limited.contains("남은 사용량"), "{limited}");

        notification.decision = "usage-unknown";
        notification.remaining_percent = None;
        let unknown = payload_for(&notification, false).content;
        assert!(unknown.contains("사용한 양: 알 수 없음"), "{unknown}");
        assert!(unknown.contains("한도 초과가 아니라"), "{unknown}");
        assert!(unknown.contains("--claude-statusline preview"), "{unknown}");
        assert!(!unknown.contains("회복된 뒤"), "{unknown}");

        notification.decision = "usage-reset";
        notification.remaining_percent = Some(100.0);
        let reset = payload_for(&notification, false).content;
        assert!(reset.contains("초기화를 감지해"), "{reset}");
        assert!(!reset.contains("회복된 뒤"), "{reset}");
    }

    #[test]
    fn missing_measurement_notice_is_a_warning_with_windows_cause_and_fix() {
        let windows = ["session", "weekly"];
        let korean = super::observation_warning_content(&super::UsageObservationWarning {
            project_name: "aigent-hive",
            host_scope: "claude",
            missing_windows: &windows,
            cause: "no-measurement",
            capture_reason: None,
            interface_language: "ko",
        });
        assert_eq!(
            korean,
            "⚠️ **Aigent Hive 사용량 확인 경고**\n사용량을 측정하지 못해 경고 후 작업을 계속합니다.\n\n📊 **빠진 측정**\n한도: 세션(5시간), 주간\n원인: 상태 표시줄 기록 없음(상태 표시줄 연결 없음 또는 첫 응답 전)\n\n📋 **작업 정보**\n프로젝트: aigent-hive\n호스트: Claude Code\n\n🔧 **해결 방법**\n`hive setup --scope user --section usage --claude-statusline preview`"
        );
        assert!(!korean.contains("중단"));
        let english = super::observation_warning_content(&super::UsageObservationWarning {
            project_name: "aigent-hive",
            host_scope: "claude",
            missing_windows: &windows[1..],
            cause: "capture-failed",
            capture_reason: Some("user-setup-missing"),
            interface_language: "en",
        });
        assert!(english.starts_with("⚠️ **Aigent Hive usage check warning**\nUsage could not be measured. Work continues with this warning."));
        assert!(english
            .contains("windows: weekly\ncause: status-line capture rejected (user-setup-missing)"));
        assert!(!english.contains("stopped"));
    }

    #[test]
    fn test_payload_matches_the_actual_payload_except_for_the_disclaimer() {
        let fields = default_message_fields();
        let actual = payload_for(&notification(&fields), false).content;
        let test = payload_for(&notification(&fields), true).content;

        assert!(actual.starts_with(
            "🚨 **Aigent Hive usage guard alert**\nWorkflow stopped.\n\n📊 **Usage**"
        ));
        assert!(actual.contains("\n\n📋 **Task details**"));
        assert!(actual.contains("\n\n▶️ **To continue this task**"));
        assert!(!actual.contains("__"));
        assert!(test.starts_with(
            "🧪 **Test notification**\nYou can freely ask to change this format.\n\n"
        ));
        assert_eq!(
            test.strip_prefix(
                "🧪 **Test notification**\nYou can freely ask to change this format.\n\n"
            ),
            Some(actual.as_str())
        );
    }

    #[test]
    fn korean_payload_uses_korean_labels_without_english_label_mixup() {
        let fields = vec!["remaining-usage".to_owned(), "project".to_owned()];
        let mut notification = notification(&fields);
        notification.interface_language = "ko";
        let payload = payload_for(&notification, true).content;

        assert!(payload
            .starts_with("🧪 **시험 알림**\n이 형식은 자유롭게 변경을 요청할 수 있습니다.\n\n"));
        assert!(payload.contains("📊 **사용량**"));
        assert!(payload.contains("📋 **작업 정보**"));
        assert!(payload.contains("남은 사용량: 18.50%"));
        assert!(payload.contains("프로젝트: aigent-hive"));
        assert!(!payload.contains("remaining usage:"));
        assert!(!payload.contains("project:"));
    }

    #[test]
    fn payload_uses_only_canonical_run_summary_and_progress_when_available() {
        let fields = vec![
            "request".to_owned(),
            "progress".to_owned(),
            "resume".to_owned(),
        ];
        let mut notification = notification(&fields);
        notification.run_id = Some("release-verify");
        notification.request_summary = Some("Verify the release package");
        notification.progress = Some("2/3");
        let payload = payload_for(&notification, false).content;

        assert!(payload.contains("request: Verify the release package"));
        assert!(payload.contains("progress: 2/3 checklist items complete"));
        assert!(payload
            .contains("ask this project's Hive conversation to continue run `release-verify`"));
    }

    #[test]
    fn test_command_accepts_the_same_language_and_ordered_fields_as_the_alert() {
        let arguments = [
            "--channel-id",
            CHANNEL,
            "--language",
            "ko",
            "--fields",
            "project,remaining-usage",
            "--output",
            "json",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        let parsed = parse_test(&arguments).expect("test command arguments");

        assert_eq!(parsed.language, "ko");
        assert_eq!(parsed.fields, ["project", "remaining-usage"]);
        assert_eq!(parsed.channel, TestChannel::Id(CHANNEL.to_owned()));

        let args = |values: &[&str]| values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        let legacy = parse_test(&args(&["--webhook-env", "HIVE_DISCORD_WEBHOOK_URL"]))
            .err()
            .unwrap();
        assert!(legacy.contains("HIVE_DISCORD_BOT_TOKEN"), "{legacy}");
        assert!(parse_test(&args(&["--channel-id", "general"])).is_err());
        assert!(parse_test(&args(&["--channel-id", "12345"])).is_err());
        assert!(parse_test(&args(&["--output", "json"])).is_err());
        assert!(parse_test(&args(&["--category", "sessions"])).is_err());
        // A category and an explicit ID together are ambiguous; --user-root needs a category.
        assert!(parse_test(&args(&["--category", "loop", "--channel-id", CHANNEL])).is_err());
        assert!(parse_test(&args(&["--channel-id", CHANNEL, "--user-root", "x"])).is_err());
    }

    /// `hive discord test --category <key>` follows the same route as real notices: the
    /// category's own channel when split out, else the default. Nothing saved never sends.
    #[test]
    fn test_command_resolves_each_category_route_before_any_network_call() {
        use crate::user_setup::{DiscordGuardPreferences, DiscordLayout};
        let args = |values: &[&str]| values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        let mut saved = DiscordGuardPreferences {
            enabled: true,
            layout: DiscordLayout::Split,
            default_channel_id: Some("100000000000000001".to_owned()),
            ..DiscordGuardPreferences::default()
        };
        saved
            .category_channels
            .insert(DiscordCategory::UsageGuard, "200000000000000002".to_owned());
        let routes = DiscordRoutes::from_preferences(&saved);
        for (category, expected) in [
            ("usage-guard", "200000000000000002"),
            ("loop", "100000000000000001"),
            ("decision", "100000000000000001"),
            ("mediation", "100000000000000001"),
        ] {
            let parsed = parse_test(&args(&["--category", category, "--user-root", "u"])).unwrap();
            let resolved = resolve_test_channel(parsed, |root| {
                assert_eq!(root, Some(Path::new("u")));
                Ok(routes.clone())
            })
            .unwrap();
            assert_eq!(
                resolved.channel,
                TestChannel::Id(expected.to_owned()),
                "{category}"
            );
        }
        let parsed = parse_test(&args(&["--category", "loop"])).unwrap();
        let refused = resolve_test_channel(parsed, |_| Ok(DiscordRoutes::default()))
            .err()
            .unwrap();
        assert!(refused.contains("nothing was sent"), "{refused}");
        // An explicit ID never reads the saved routes.
        let parsed = parse_test(&args(&["--channel-id", CHANNEL])).unwrap();
        let direct = resolve_test_channel(parsed, |_| panic!("no setup read")).unwrap();
        assert_eq!(direct.channel, TestChannel::Id(CHANNEL.to_owned()));
    }

    #[test]
    fn unsafe_project_name_is_replaced_with_a_stable_non_path_identifier() {
        assert!(display_project_name("../../secret").starts_with("project-"));
    }

    #[test]
    fn bot_delivery_posts_to_the_channel_with_a_hidden_bot_header() {
        let token = fake_token();
        let mut seen = Vec::new();
        let outcome = deliver_payload(
            true,
            Some(CHANNEL),
            &payload_for(&notification(&default_message_fields()), false),
            |name| (name == "HIVE_DISCORD_BOT_TOKEN").then(|| format!(" {token}\n")),
            |request| {
                assert_eq!(request.authorization(), format!("Bot {token}"));
                seen.push((
                    request.url().to_owned(),
                    String::from_utf8(request.body().to_vec()).unwrap(),
                    format!("{request:?}"),
                ));
                Ok(())
            },
        );
        assert_eq!(outcome, NotificationOutcome::Sent);
        let (url, body, debug) = &seen[0];
        assert_eq!(
            url,
            "https://discord.com/api/v10/channels/123456789012345678/messages"
        );
        let payload: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(payload["allowed_mentions"]["parse"], serde_json::json!([]));
        for shown in [body, debug, &outcome.as_str().to_owned()] {
            assert!(!shown.contains(&token), "{shown}");
        }
        assert!(debug.contains("<hidden>"));
    }

    #[test]
    fn missing_token_or_channel_is_decided_without_any_network_call() {
        let payload = super::content_payload("x");
        let never = |_: &super::BotPost| -> Result<(), ()> { panic!("no transport") };
        let cases = [
            (false, Some(CHANNEL), None, NotificationOutcome::Disabled),
            (
                true,
                None,
                Some(fake_token()),
                NotificationOutcome::ChannelNotConfigured,
            ),
            (
                true,
                Some("general"),
                Some(fake_token()),
                NotificationOutcome::InvalidChannelId,
            ),
            (
                true,
                Some(CHANNEL),
                None,
                NotificationOutcome::MissingBotToken,
            ),
            (
                true,
                Some(CHANNEL),
                Some("  ".to_owned()),
                NotificationOutcome::MissingBotToken,
            ),
            (
                true,
                Some(CHANNEL),
                Some("not a token".to_owned()),
                NotificationOutcome::InvalidBotToken,
            ),
        ];
        for (enabled, channel, token, expected) in cases {
            let outcome = deliver_payload(enabled, channel, &payload, |_| token, never);
            assert_eq!(outcome, expected);
        }
        assert_eq!(
            NotificationOutcome::MissingBotToken.as_str(),
            "missing-bot-token"
        );
        assert!(NotificationOutcome::ChannelNotConfigured.not_configured());
        assert!(!NotificationOutcome::InvalidBotToken.not_configured());
    }

    #[test]
    fn delivery_retries_once_without_exposing_the_token() {
        let mut calls = 0;
        let token = fake_token();
        let outcome = deliver_payload(
            true,
            Some(CHANNEL),
            &payload_for(&notification(&default_message_fields()), false),
            |_| Some(token.clone()),
            |_| {
                calls += 1;
                Err(())
            },
        );

        assert_eq!(outcome, NotificationOutcome::DeliveryFailed);
        assert_eq!(calls, 2);
    }

    #[test]
    fn mediation_notice_uses_the_same_bot_path_without_mentions() {
        let mut sent = Vec::new();
        let long = "가".repeat(2100);
        let token = fake_token();
        let outcome = super::notify_content_with(
            true,
            Some(CHANNEL),
            &long,
            |_| Some(token.clone()),
            |request| {
                sent.push(request.body().to_vec());
                Ok(())
            },
        );
        assert_eq!(outcome, NotificationOutcome::Sent);
        let payload: serde_json::Value = serde_json::from_slice(&sent[0]).unwrap();
        assert_eq!(payload["allowed_mentions"]["parse"], serde_json::json!([]));
        let content = payload["content"].as_str().unwrap();
        assert_eq!(content.chars().count(), 2000);
        // The body is cut, never the separator line in front.
        assert!(content.starts_with(&format!("{MESSAGE_SEPARATOR}\n가")));
        assert_eq!(
            super::notify_content(false, None, "x"),
            NotificationOutcome::Disabled
        );
        assert_eq!(
            super::notify_content(true, None, "x"),
            NotificationOutcome::ChannelNotConfigured
        );
    }

    /// The content of every message one content-path send posts.
    fn sent_contents(payload: &DiscordPayload) -> Vec<String> {
        let token = fake_token();
        let mut sent = Vec::new();
        let outcome = deliver_payload(
            true,
            Some(CHANNEL),
            payload,
            |_| Some(token.clone()),
            |request| {
                let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap();
                assert_eq!(body["allowed_mentions"]["parse"], serde_json::json!([]));
                sent.push(body["content"].as_str().unwrap().to_owned());
                Ok(())
            },
        );
        assert_eq!(outcome, NotificationOutcome::Sent);
        sent
    }

    #[test]
    fn every_message_starts_with_exactly_one_separator_line() {
        let fields = default_message_fields();
        let halt = notification(&fields);
        let warning = UsageObservationWarning {
            project_name: "example",
            host_scope: "claude",
            missing_windows: &["session"],
            cause: "no-measurement",
            capture_reason: None,
            interface_language: "en",
        };
        let already = format!("{MESSAGE_SEPARATOR}\nAlready separated");
        for payload in [
            payload_for(&halt, false),
            payload_for(&halt, true),
            content_payload(&observation_warning_content(&warning)),
            content_payload("mediation notice"),
            content_payload(&already),
        ] {
            for content in sent_contents(&payload) {
                assert!(
                    content.starts_with(&format!("{MESSAGE_SEPARATOR}\n")),
                    "{content}"
                );
                assert_eq!(content.matches(MESSAGE_SEPARATOR).count(), 1, "{content}");
                assert!(content.chars().count() <= MAX_MESSAGE_CHARS);
            }
        }
        // Applying it again (an edit of a sent message) never doubles the line.
        let once = separated("x");
        assert_eq!(separated(&once), once);
        assert_eq!(
            separated(&format!("{MESSAGE_SEPARATOR}{MESSAGE_SEPARATOR}\nx")),
            once
        );
        assert_eq!(MESSAGE_SEPARATOR.chars().count(), 24);
    }

    fn register_arguments(channel: Option<&str>) -> RegisterArguments {
        RegisterArguments {
            channel_id: channel.map(str::to_owned),
            timeout_seconds: 30,
            user_root: Some(PathBuf::from("unused")),
            language: Some("en".to_owned()),
        }
    }

    /// A user root whose setup has Discord on (or off) with an optional default channel.
    fn register_root(enabled: bool, channel: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        let channel = channel.map_or_else(String::new, |id| {
            format!("    default_channel_id: '{id}'\n")
        });
        std::fs::write(
            config.join("user-setup.yml"),
            format!(
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_guard:\n  enabled: true\n  stop_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n    enabled: {enabled}\n{channel}    request_privacy: summary\n    message_fields:\n      - project\n"
            ),
        )
        .unwrap();
        root
    }

    fn never_found(
        _: &str,
        _: u64,
        _: bool,
    ) -> Result<register::Registered, register::RegisterError> {
        panic!("Discord must not be reached")
    }

    fn never_saved(
        _: &Path,
        _: &[String],
    ) -> Result<crate::user_setup::DiscordUsersUpdate, String> {
        panic!("nothing may be saved")
    }

    #[allow(clippy::unnecessary_wraps)]
    fn found(
        channel: &str,
        timeout: u64,
        _: bool,
    ) -> Result<register::Registered, register::RegisterError> {
        assert_eq!((channel, timeout), (CHANNEL, 30));
        Ok(register::Registered {
            user_id: register::tests::PERSON.to_owned(),
            message_id: "500000000000000001".to_owned(),
            message_edited: true,
        })
    }

    #[test]
    fn register_refuses_before_discord_without_a_channel_or_with_discord_off() {
        let empty = register_root(true, None);
        let path = empty.path().to_owned();
        let result = register_result(
            &register_arguments(None),
            |_| Ok(path),
            never_found,
            never_saved,
        );
        assert_eq!(result.code, "hive.discord-register-channel-not-configured");
        assert!(result
            .message
            .contains("hive setup --scope user --section notifications"));
        assert_eq!(result.data.as_ref().unwrap()["discord_called"], false);
        let off = register_root(false, None);
        let path = off.path().to_owned();
        let result = register_result(
            &register_arguments(Some(CHANNEL)),
            |_| Ok(path),
            never_found,
            never_saved,
        );
        assert_eq!(result.code, "hive.discord-register-disabled");
        let missing = tempfile::tempdir().unwrap();
        let path = missing.path().to_owned();
        let result = register_result(
            &register_arguments(Some(CHANNEL)),
            |_| Ok(path),
            never_found,
            never_saved,
        );
        assert_eq!(result.code, "hive.discord-register-setup-missing");
    }

    #[test]
    fn register_reports_a_missing_token_or_timeout_and_saves_nothing() {
        let root = register_root(true, Some(CHANNEL));
        for (error, code) in [
            (
                register::RegisterError::Bot(bot::BotError::MissingToken),
                "hive.discord-register-missing-bot-token",
            ),
            (
                register::RegisterError::TimedOut,
                "hive.discord-register-timed-out",
            ),
        ] {
            let path = root.path().to_owned();
            let result = register_result(
                &register_arguments(None),
                |_| Ok(path),
                |_, _, _| Err(error),
                never_saved,
            );
            assert_eq!(result.code, code);
            assert_eq!(result.exit_code, 5);
            assert_eq!(
                result.data.as_ref().unwrap()["token_environment"],
                BOT_TOKEN_ENV
            );
            assert!(!result.message.contains("Bot "), "{}", result.message);
        }
    }

    #[test]
    fn register_saves_the_found_person_once_with_an_eileithyia_notice() {
        let root = register_root(true, Some(CHANNEL));
        let path = root.path().to_owned();
        let result = register_result(
            &register_arguments(None),
            |_| Ok(path.clone()),
            found,
            crate::user_setup::set_discord_allowed_users,
        );
        assert_eq!(
            result.code, "hive.discord-user-registered",
            "{}",
            result.message
        );
        assert_eq!(
            result.data.as_ref().unwrap()["user_id"],
            register::tests::PERSON
        );
        assert_eq!(result.data.as_ref().unwrap()["channel_id"], CHANNEL);
        assert!(result
            .changed_paths
            .contains(&".hive/config/user-setup.yml".to_owned()));
        let routes = saved_routes(root.path()).unwrap();
        assert_eq!(routes.allowed_users(), [register::tests::PERSON]);
        let line = crate::notice::json_line(&result, "discord").unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["actor"], "Eileithyia");
        assert!(
            value["notice_markdown"]
                .as_str()
                .unwrap()
                .contains("usage\\_guard.discord.allowed\\_user\\_ids: 111111111111111111")
                || value["notice_markdown"]
                    .as_str()
                    .unwrap()
                    .contains("usage_guard.discord.allowed_user_ids: 111111111111111111"),
            "{line}"
        );
        // The same person again changes nothing.
        let again = register_result(
            &register_arguments(None),
            |_| Ok(path.clone()),
            found,
            crate::user_setup::set_discord_allowed_users,
        );
        assert_eq!(again.code, "hive.discord-user-already-registered");
        assert_eq!(again.changed_paths, Vec::<String>::new());
        // A failed save reports the found ID and leaves the setup as it was.
        let before = std::fs::read(root.path().join(".hive/config/user-setup.yml")).unwrap();
        let failed = register_result(
            &register_arguments(None),
            |_| Ok(path.clone()),
            found,
            |_, _| Err("disk full".to_owned()),
        );
        assert_eq!(failed.code, "hive.discord-register-save-failed");
        assert!(failed.message.contains(register::tests::PERSON));
        assert_eq!(
            std::fs::read(root.path().join(".hive/config/user-setup.yml")).unwrap(),
            before
        );
    }

    #[test]
    fn register_options_are_checked_before_anything_runs() {
        let parsed = parse_register(&[
            "--timeout".into(),
            "60".into(),
            "--output".into(),
            "json".into(),
        ])
        .unwrap();
        assert_eq!(parsed.timeout_seconds, 60);
        assert_eq!(parsed.channel_id, None);
        assert!(parse_register(&["--timeout".into(), "5".into()]).is_err());
        assert!(parse_register(&["--channel-id".into(), "general".into()]).is_err());
        assert!(parse_register(&["--token-env".into(), "X".into()]).is_err());
        assert_eq!(
            parse_register(&[]).unwrap().timeout_seconds,
            register::DEFAULT_TIMEOUT_SECONDS
        );
    }

    #[test]
    fn codex_inbound_continuation_is_truthfully_unsupported() {
        let result = inbound_result("codex");

        assert_eq!(result.status, "unsupported");
        assert_eq!(result.code, "hive.discord-inbound-unsupported");
        assert_eq!(result.exit_code, 4);
        assert!(result.message.contains("by decision"), "{}", result.message);
        assert!(!result.message.contains("yet"), "{}", result.message);
        let data = result.data.expect("data");
        assert_eq!(data["decision"], "not-adopted");
        assert_eq!(data["alternative"], "hive loop ask|answer");
        assert_eq!(data["outbound_notification_only"], true);
        assert!(inbound_result("claude").data.expect("data")["decision"].is_null());
    }
}
