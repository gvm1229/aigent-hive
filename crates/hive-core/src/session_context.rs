//! Per-session context usage (OV170-180, design "작업자별 문맥 사용량").
//!
//! Three official sources report how full one session's context window is:
//!
//! - the Claude desktop tool `get_usage` (`context`, for this session or `get_usage(session_id)`),
//!   relayed by the agent through `hive usage relay`;
//! - the Claude Code terminal status line input (`context_window`);
//! - the Codex app-server notification `thread/tokenUsage/updated` for threads Hive launched.
//!
//! Each reading is kept per session, next to the shared slot record, with its source named. The
//! value is for display only: it is not a subscription limit, and no usage decision, slot
//! admission or automatic-dispatch check reads it. Each subagent inside one session has no
//! official field in any source, so it is always shown as "not measured"; Hive never derives or
//! estimates a number for it.

use crate::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The folder of context records inside the slot record folder (`.hive/runtime/orchestrator/`).
pub const CONTEXT_FOLDER: &str = "context";
pub const CONTEXT_SCHEMA_VERSION: u8 = 1;
/// The Codex notification method this module reads.
pub const CODEX_TOKEN_USAGE_METHOD: &str = "thread/tokenUsage/updated";

/// Where a reading came from. The name is shown next to every number.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ContextSource {
    #[serde(rename = "ccd.get_usage")]
    DesktopGetUsage,
    #[serde(rename = "claude.statusline")]
    ClaudeStatusLine,
    #[serde(rename = "codex.thread-token-usage")]
    CodexThreadTokenUsage,
}

impl ContextSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DesktopGetUsage => "ccd.get_usage",
            Self::ClaudeStatusLine => "claude.statusline",
            Self::CodexThreadTokenUsage => "codex.thread-token-usage",
        }
    }

    #[must_use]
    pub const fn host(self) -> &'static str {
        match self {
            Self::DesktopGetUsage | Self::ClaudeStatusLine => "claude",
            Self::CodexThreadTokenUsage => "codex",
        }
    }

    const fn label(self, language: DisplayLanguage) -> &'static str {
        match (self, language) {
            (Self::DesktopGetUsage, DisplayLanguage::Korean) => "데스크톱 get_usage",
            (Self::DesktopGetUsage, DisplayLanguage::English) => "desktop get_usage",
            (Self::ClaudeStatusLine, DisplayLanguage::Korean) => "터미널 상태 줄",
            (Self::ClaudeStatusLine, DisplayLanguage::English) => "terminal status line",
            (Self::CodexThreadTokenUsage, DisplayLanguage::Korean) => "Codex 스레드 알림",
            (Self::CodexThreadTokenUsage, DisplayLanguage::English) => "Codex thread notice",
        }
    }
}

/// What the token count means, in the source's own terms.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TokensBasis {
    /// Desktop `context.tokensUsed`: tokens in the session's context window.
    ContextTokens,
    /// Status line `context_window.total_input_tokens`: input tokens now in the context window.
    ContextInputTokens,
    /// Codex `tokenUsage.last.totalTokens`: the tokens of the thread's last turn.
    LastTurnTotalTokens,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContextStatus {
    Measured,
    /// The source answered that it cannot read this session now (desktop `status: unavailable`).
    Unavailable,
}

/// One normalized reading. Every number is copied from the source; none is computed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextReading {
    pub status: ContextStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_basis: Option<TokensBasis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// The percent the source reports; absent when the source reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compacts_at_percent: Option<f64>,
}

/// `context/<digest hex>.json`: the newest reading of one session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionContextRecord {
    pub schema_version: u8,
    pub source: ContextSource,
    pub host: String,
    /// Digest of the host session or thread ID; the ID itself is not stored.
    pub session_digest: String,
    pub received_at_unix_seconds: u64,
    pub reading: ContextReading,
}

impl SessionContextRecord {
    #[must_use]
    pub fn new(source: ContextSource, session_id: &str, now: u64, reading: ContextReading) -> Self {
        Self {
            schema_version: CONTEXT_SCHEMA_VERSION,
            source,
            host: source.host().to_owned(),
            session_digest: session_digest(session_id),
            received_at_unix_seconds: now,
            reading,
        }
    }

    /// Whether `self` may replace `existing`: an older reading never overwrites a newer one.
    #[must_use]
    pub const fn replaces(&self, existing: &Self) -> bool {
        self.received_at_unix_seconds >= existing.received_at_unix_seconds
    }
}

#[must_use]
pub fn session_digest(session_id: &str) -> String {
    sha256_digest(session_id.as_bytes())
}

/// The record file of one session or thread ID.
#[must_use]
pub fn context_file_name(session_id: &str) -> String {
    format!(
        "{}.json",
        session_digest(session_id).trim_start_matches("sha256:")
    )
}

fn check_percent(value: f64, field: &str) -> Result<f64, String> {
    if value.is_finite() && (0.0..=100.0).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{field} is outside 0-100"))
    }
}

fn positive_window(value: u64, field: &str) -> Result<u64, String> {
    if value == 0 {
        Err(format!("{field} is zero"))
    } else {
        Ok(value)
    }
}

/// The desktop `get_usage` `context` object, already checked field by field by the relay.
///
/// # Errors
/// Names the field when a measured context lacks its token count or window, or a percent is out
/// of range.
pub fn desktop_reading(
    status: &str,
    tokens_used: Option<u64>,
    context_window: Option<u64>,
    percent_used: Option<f64>,
    auto_compacts_at_percent: Option<f64>,
) -> Result<ContextReading, String> {
    match status {
        "unavailable" => Ok(ContextReading {
            status: ContextStatus::Unavailable,
            tokens: None,
            tokens_basis: None,
            context_window: None,
            used_percent: None,
            auto_compacts_at_percent: None,
        }),
        "ok" => Ok(ContextReading {
            status: ContextStatus::Measured,
            tokens: Some(tokens_used.ok_or("context tokensUsed is missing")?),
            tokens_basis: Some(TokensBasis::ContextTokens),
            context_window: Some(positive_window(
                context_window.ok_or("context contextWindow is missing")?,
                "context contextWindow",
            )?),
            used_percent: percent_used
                .map(|value| check_percent(value, "context percentUsed"))
                .transpose()?,
            auto_compacts_at_percent: auto_compacts_at_percent
                .map(|value| check_percent(value, "context autoCompactsAtPercent"))
                .transpose()?,
        }),
        other => Err(format!("unknown context status `{other}`")),
    }
}

fn unsigned(object: &Value, field: &str, label: &str) -> Result<u64, String> {
    object
        .get(field)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{label}.{field} is not a whole number"))
}

/// The status line `context_window` object. `used_percentage` may be `null` early in a session;
/// fields this reading does not use (`current_usage`, the output count) are not checked.
///
/// # Errors
/// Names the field that is missing or out of range.
pub fn statusline_reading(context_window: &Value) -> Result<ContextReading, String> {
    let label = "context_window";
    if !context_window.is_object() {
        return Err("context_window is not an object".to_owned());
    }
    let tokens = unsigned(context_window, "total_input_tokens", label)?;
    let window = positive_window(
        unsigned(context_window, "context_window_size", label)?,
        "context_window.context_window_size",
    )?;
    let used_percent = match context_window.get("used_percentage") {
        None | Some(Value::Null) => None,
        Some(value) => Some(check_percent(
            value
                .as_f64()
                .ok_or("context_window.used_percentage is not a number")?,
            "context_window.used_percentage",
        )?),
    };
    Ok(ContextReading {
        status: ContextStatus::Measured,
        tokens: Some(tokens),
        tokens_basis: Some(TokensBasis::ContextInputTokens),
        context_window: Some(window),
        used_percent,
        auto_compacts_at_percent: None,
    })
}

/// One Codex `thread/tokenUsage/updated` notification: the thread ID and its reading. The
/// notification gives no percent, so none is recorded.
///
/// # Errors
/// Names the method or field that does not match the app-server schema.
pub fn codex_reading(notification: &Value) -> Result<(String, ContextReading), String> {
    if notification.get("method").and_then(Value::as_str) != Some(CODEX_TOKEN_USAGE_METHOD) {
        return Err(format!("not a {CODEX_TOKEN_USAGE_METHOD} notification"));
    }
    let params = notification
        .get("params")
        .filter(|params| params.is_object())
        .ok_or("params is not an object")?;
    let thread = params
        .get("threadId")
        .and_then(Value::as_str)
        .filter(|thread| {
            !thread.is_empty() && thread.len() <= 256 && !thread.chars().any(char::is_control)
        })
        .ok_or("params.threadId is missing or invalid")?;
    params
        .get("turnId")
        .and_then(Value::as_str)
        .ok_or("params.turnId is missing")?;
    let usage = params
        .get("tokenUsage")
        .filter(|usage| usage.is_object())
        .ok_or("params.tokenUsage is not an object")?;
    for breakdown in ["total", "last"] {
        let value = usage
            .get(breakdown)
            .filter(|value| value.is_object())
            .ok_or_else(|| format!("tokenUsage.{breakdown} is not an object"))?;
        for field in [
            "totalTokens",
            "inputTokens",
            "cachedInputTokens",
            "outputTokens",
            "reasoningOutputTokens",
        ] {
            unsigned(value, field, &format!("tokenUsage.{breakdown}"))?;
        }
    }
    let last = unsigned(&usage["last"], "totalTokens", "tokenUsage.last")?;
    let window = match usage.get("modelContextWindow") {
        None | Some(Value::Null) => None,
        Some(value) => Some(positive_window(
            value
                .as_u64()
                .ok_or("tokenUsage.modelContextWindow is not a whole number")?,
            "tokenUsage.modelContextWindow",
        )?),
    };
    Ok((
        thread.to_owned(),
        ContextReading {
            status: ContextStatus::Measured,
            tokens: Some(last),
            tokens_basis: Some(TokensBasis::LastTurnTotalTokens),
            context_window: window,
            used_percent: None,
            auto_compacts_at_percent: None,
        },
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayLanguage {
    Korean,
    English,
}

fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(digit);
    }
    output
}

fn percent_text(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

/// One session's context line for a status board. Without a record it says "not measured";
/// every number shown is the source's own, with the source named.
#[must_use]
pub fn session_display(record: Option<&SessionContextRecord>, language: DisplayLanguage) -> String {
    let korean = language == DisplayLanguage::Korean;
    let Some(record) = record else {
        return if korean {
            "문맥: 측정 없음".to_owned()
        } else {
            "context: not measured".to_owned()
        };
    };
    let source = record.source.label(language);
    let reading = &record.reading;
    if reading.status == ContextStatus::Unavailable {
        return if korean {
            format!("문맥: 지금 읽을 수 없음(출처: {source})")
        } else {
            format!("context: unavailable now (source: {source})")
        };
    }
    let tokens = reading.tokens.map_or_default(grouped);
    let amount = match reading.context_window {
        Some(window) => format!("{tokens} / {}", grouped(window)),
        None => tokens,
    };
    let last_turn = reading.tokens_basis == Some(TokensBasis::LastTurnTotalTokens);
    let detail = match (korean, last_turn) {
        (true, true) => format!("{amount} 토큰, 마지막 턴, 출처: {source}"),
        (true, false) => format!("{amount} 토큰, 출처: {source}"),
        (false, true) => format!("{amount} tokens, last turn, source: {source}"),
        (false, false) => format!("{amount} tokens, source: {source}"),
    };
    let prefix = if korean { "문맥" } else { "context" };
    match reading.used_percent {
        Some(percent) => format!("{prefix} {}% ({detail})", percent_text(percent)),
        None => format!("{prefix} ({detail})"),
    }
}

/// The line for each subagent inside one session: no source reports it, so it is never a number.
#[must_use]
pub const fn subagent_display(language: DisplayLanguage) -> &'static str {
    match language {
        DisplayLanguage::Korean => "하위 에이전트 각각: 측정 없음",
        DisplayLanguage::English => "each subagent: not measured",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn desktop() -> SessionContextRecord {
        SessionContextRecord::new(
            ContextSource::DesktopGetUsage,
            "self-session",
            10,
            desktop_reading("ok", Some(97_549), Some(400_000), Some(24.0), Some(92.0)).unwrap(),
        )
    }

    #[test]
    fn readings_copy_the_source_numbers_and_compute_none() {
        let statusline = statusline_reading(&json!({
            "total_input_tokens": 15_500, "total_output_tokens": 1200,
            "context_window_size": 200_000, "used_percentage": 8, "remaining_percentage": 92,
            "current_usage": null
        }))
        .unwrap();
        assert_eq!(statusline.tokens, Some(15_500));
        assert_eq!(statusline.used_percent, Some(8.0));
        let early = statusline_reading(&json!({
            "total_input_tokens": 0, "total_output_tokens": 0,
            "context_window_size": 200_000, "used_percentage": null
        }))
        .unwrap();
        assert_eq!(
            early.used_percent, None,
            "no percent is derived from tokens"
        );
        let (thread, codex) = codex_reading(&json!({
            "method": CODEX_TOKEN_USAGE_METHOD,
            "params": {"threadId": "t", "turnId": "u", "tokenUsage": {
                "total": {"totalTokens": 9, "inputTokens": 5, "cachedInputTokens": 1, "outputTokens": 4, "reasoningOutputTokens": 0},
                "last": {"totalTokens": 7, "inputTokens": 5, "cachedInputTokens": 1, "outputTokens": 2, "reasoningOutputTokens": 0},
                "modelContextWindow": null
            }}
        }))
        .unwrap();
        assert_eq!(thread, "t");
        assert_eq!(codex.tokens, Some(7));
        assert_eq!(codex.used_percent, None);
        assert_eq!(codex.context_window, None);
    }

    #[test]
    fn malformed_inputs_are_refused_with_the_field_named() {
        assert!(desktop_reading("ok", None, Some(1), None, None)
            .unwrap_err()
            .contains("tokensUsed"));
        assert!(desktop_reading("busy", None, None, None, None).is_err());
        assert!(desktop_reading("ok", Some(1), Some(10), Some(140.0), None)
            .unwrap_err()
            .contains("percentUsed"));
        assert!(statusline_reading(&json!({"total_input_tokens": 1}))
            .unwrap_err()
            .contains("context_window_size"));
        assert!(codex_reading(&json!({"method": "turn/started", "params": {}})).is_err());
    }

    #[test]
    fn twenty_nine_numbers_carry_their_source_and_subagents_stay_unmeasured() {
        assert_eq!(
            session_display(Some(&desktop()), DisplayLanguage::Korean),
            "문맥 24% (97,549 / 400,000 토큰, 출처: 데스크톱 get_usage)"
        );
        assert_eq!(
            session_display(Some(&desktop()), DisplayLanguage::English),
            "context 24% (97,549 / 400,000 tokens, source: desktop get_usage)"
        );
        assert_eq!(
            session_display(None, DisplayLanguage::Korean),
            "문맥: 측정 없음"
        );
        let unavailable = SessionContextRecord::new(
            ContextSource::DesktopGetUsage,
            "idle",
            10,
            desktop_reading("unavailable", None, None, None, None).unwrap(),
        );
        let text = session_display(Some(&unavailable), DisplayLanguage::English);
        assert_eq!(text, "context: unavailable now (source: desktop get_usage)");
        for language in [DisplayLanguage::Korean, DisplayLanguage::English] {
            assert!(!subagent_display(language)
                .chars()
                .any(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn records_hold_a_digest_and_newer_readings_win() {
        let record = desktop();
        assert!(record.session_digest.starts_with("sha256:"));
        assert!(!serde_json::to_string(&record)
            .unwrap()
            .contains("self-session"));
        assert_eq!(
            context_file_name("self-session"),
            format!(
                "{}.json",
                session_digest("self-session").trim_start_matches("sha256:")
            )
        );
        let mut older = desktop();
        older.received_at_unix_seconds = 5;
        assert!(!older.replaces(&record));
        assert!(record.replaces(&older));
    }
}
