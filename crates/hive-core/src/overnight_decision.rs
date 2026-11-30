//! Overnight-loop decision requests answered by one reaction on their own Discord message
//! (OV170-005).
//!
//! Each request is one message. Every option is one reaction emoji on that message, and the
//! record binds the message id to exactly one loop id and one decision id. Only a reaction by an
//! allowed user on that exact message counts; channel messages are never read. After the first
//! valid answer the record is final and later reactions are ignored. With no valid reaction by
//! the deadline, the loop's no-reply path applies: continue independent work or pause.
//!
//! Pure data and decisions only: no I/O, no network, no host process and no provider call. The
//! bot token stays in the environment variable the channel names; it is never part of a record.

use crate::decision::{summarize_untrusted, validate_options};
use serde::{Deserialize, Serialize};

/// Current decision-request record schema version.
pub const DECISION_RECORD_SCHEMA_VERSION: u32 = 1;
/// Shortest and longest time a request waits for its reaction.
pub const MIN_DECISION_TIMEOUT_SECONDS: u64 = 60;
pub const MAX_DECISION_TIMEOUT_SECONDS: u64 = 24 * 60 * 60;
/// Default time a request waits for its reaction.
pub const DEFAULT_DECISION_TIMEOUT_SECONDS: u64 = 30 * 60;
/// Most user ids whose reactions may answer.
pub const MAX_ALLOWED_USERS: usize = 8;
/// Longest question excerpt shown in the Discord message.
pub const QUESTION_EXCERPT_CHARS: usize = 300;
/// Reaction emojis for an approve/reject request without its own labels.
pub const APPROVE_EMOJI: &str = "\u{2705}";
pub const REJECT_EMOJI: &str = "\u{274c}";
/// Keycap digits 1–8 for labelled options.
const KEYCAPS: [&str; 8] = [
    "1\u{fe0f}\u{20e3}",
    "2\u{fe0f}\u{20e3}",
    "3\u{fe0f}\u{20e3}",
    "4\u{fe0f}\u{20e3}",
    "5\u{fe0f}\u{20e3}",
    "6\u{fe0f}\u{20e3}",
    "7\u{fe0f}\u{20e3}",
    "8\u{fe0f}\u{20e3}",
];

/// What the loop does when no valid reaction arrives in time.
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimeoutAction {
    /// Keep working on items that do not depend on this decision.
    #[default]
    IndependentWork,
    /// Stop the loop until a person decides.
    Pause,
}

impl TimeoutAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IndependentWork => "independent-work",
            Self::Pause => "pause",
        }
    }
}

const fn default_timeout() -> u64 {
    DEFAULT_DECISION_TIMEOUT_SECONDS
}

/// Where a loop sends decision requests. The bot token is read from `bot_token_env` at the
/// moment of a call and never stored, printed or reported.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionChannel {
    /// Name of the environment variable that holds the bot token.
    pub bot_token_env: String,
    pub channel_id: String,
    /// Discord user ids whose reactions count as answers. Never the bot's own id.
    pub allowed_user_ids: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    #[serde(default)]
    pub on_timeout: TimeoutAction,
}

/// An upper-case environment-variable name, as the webhook setting uses.
#[must_use]
pub fn valid_environment_name(value: &str) -> bool {
    let mut characters = value.chars();
    matches!(characters.next(), Some('A'..='Z' | '_'))
        && value.len() <= 128
        && characters.all(|character| matches!(character, 'A'..='Z' | '0'..='9' | '_'))
}

/// A Discord snowflake id: 17 to 20 decimal digits.
#[must_use]
pub fn valid_snowflake(value: &str) -> bool {
    (17..=20).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// Local shape check of a bot token: three non-empty base64url parts joined by dots. It never
/// proves the token works; only Discord can, and Hive never calls Discord to check.
#[must_use]
pub fn plausible_bot_token(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    (50..=200).contains(&value.len())
        && parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
}

impl DecisionChannel {
    /// Reject an unsafe environment name, malformed ids or an out-of-range timeout.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason for the first invalid field.
    pub fn validate(&self) -> Result<(), String> {
        if !valid_environment_name(&self.bot_token_env) {
            return Err(
                "decision_channel.bot_token_env must name an upper-case environment variable"
                    .into(),
            );
        }
        if !valid_snowflake(&self.channel_id) {
            return Err("decision_channel.channel_id must be a Discord id".into());
        }
        if self.allowed_user_ids.is_empty()
            || self.allowed_user_ids.len() > MAX_ALLOWED_USERS
            || !self.allowed_user_ids.iter().all(|id| valid_snowflake(id))
        {
            return Err(format!(
                "decision_channel.allowed_user_ids needs 1 to {MAX_ALLOWED_USERS} Discord user ids"
            ));
        }
        if !(MIN_DECISION_TIMEOUT_SECONDS..=MAX_DECISION_TIMEOUT_SECONDS)
            .contains(&self.timeout_seconds)
        {
            return Err(format!(
                "decision_channel.timeout_seconds must be {MIN_DECISION_TIMEOUT_SECONDS} to {MAX_DECISION_TIMEOUT_SECONDS}"
            ));
        }
        Ok(())
    }
}

/// Check a decision point's own option labels; an empty list means approve/reject.
///
/// # Errors
///
/// Returns why the labels are refused.
pub fn validate_point_options(labels: &[String]) -> Result<(), String> {
    if labels.is_empty() {
        return Ok(());
    }
    validate_options(labels, None)
}

/// One answer and the reaction emoji that selects it.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionOption {
    pub label: String,
    pub emoji: String,
}

/// Reaction options for a decision point: ✅/❌ without labels, keycap digits with labels.
#[must_use]
pub fn reaction_options(labels: &[String]) -> Vec<ReactionOption> {
    if labels.is_empty() {
        return vec![
            ReactionOption {
                label: "approve".into(),
                emoji: APPROVE_EMOJI.into(),
            },
            ReactionOption {
                label: "reject".into(),
                emoji: REJECT_EMOJI.into(),
            },
        ];
    }
    labels
        .iter()
        .zip(KEYCAPS)
        .map(|(label, emoji)| ReactionOption {
            label: label.clone(),
            emoji: emoji.into(),
        })
        .collect()
}

/// Lifecycle of one decision request.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "state")]
pub enum RequestState {
    /// Posted; waiting for one valid reaction.
    Waiting,
    /// The first valid reaction answered it. Final.
    Answered {
        label: String,
        emoji: String,
        user_id: String,
        answered_at: u64,
    },
    /// No valid reaction by the deadline; the no-reply path applied. Final.
    TimedOut { action: TimeoutAction, at: u64 },
}

/// Durable binding of one Discord message to one loop and one decision.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRecord {
    pub schema_version: u32,
    pub loop_id: String,
    pub decision_id: String,
    pub channel_id: String,
    pub message_id: String,
    pub options: Vec<ReactionOption>,
    pub allowed_user_ids: Vec<String>,
    pub asked_at: u64,
    pub deadline: u64,
    pub on_timeout: TimeoutAction,
    pub state: RequestState,
    /// Reactions the bot placed; a missing one does not stop a person from adding it.
    pub reactions_added: u32,
    /// Whether the message now shows the final answer or the timeout.
    #[serde(default)]
    pub message_edited: bool,
}

impl DecisionRecord {
    /// Whether the record still accepts an answer.
    #[must_use]
    pub const fn waiting(&self) -> bool {
        matches!(self.state, RequestState::Waiting)
    }
}

/// What one poll of the message's reactions means.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum PollOutcome {
    /// The record is already final; nothing is read or changed.
    Final,
    /// No valid reaction yet and the deadline has not passed.
    NoAnswer,
    /// Allowed users reacted with more than one option before the first answer was seen.
    Ambiguous,
    /// Exactly one option carries an allowed reaction.
    Answered { index: usize, user_id: String },
    /// The deadline passed without a single valid reaction.
    TimedOut,
}

/// Decide one poll. `reactions` lists, per option emoji of this record's own message, the user
/// ids that reacted with it. Emojis that are not options and users that are not allowed are
/// ignored. A valid reaction seen at the first poll after the deadline still answers.
#[must_use]
pub fn evaluate(
    record: &DecisionRecord,
    reactions: &[(String, Vec<String>)],
    now: u64,
) -> PollOutcome {
    if !record.waiting() {
        return PollOutcome::Final;
    }
    let mut answered = Vec::new();
    for (index, option) in record.options.iter().enumerate() {
        let user = reactions
            .iter()
            .filter(|(emoji, _)| *emoji == option.emoji)
            .flat_map(|(_, users)| users)
            .find(|user| record.allowed_user_ids.contains(user));
        if let Some(user) = user {
            answered.push((index, user.clone()));
        }
    }
    match answered.len() {
        1 => {
            let (index, user_id) = answered.remove(0);
            PollOutcome::Answered { index, user_id }
        }
        _ if now >= record.deadline => PollOutcome::TimedOut,
        0 => PollOutcome::NoAnswer,
        _ => PollOutcome::Ambiguous,
    }
}

/// Apply a poll outcome. Only `Answered` and `TimedOut` change a waiting record.
pub fn settle(record: &mut DecisionRecord, outcome: &PollOutcome, now: u64) -> bool {
    if !record.waiting() {
        return false;
    }
    match outcome {
        PollOutcome::Answered { index, user_id } => {
            let Some(option) = record.options.get(*index) else {
                return false;
            };
            record.state = RequestState::Answered {
                label: option.label.clone(),
                emoji: option.emoji.clone(),
                user_id: user_id.clone(),
                answered_at: now,
            };
            true
        }
        PollOutcome::TimedOut => {
            record.state = RequestState::TimedOut {
                action: record.on_timeout,
                at: now,
            };
            true
        }
        _ => false,
    }
}

fn timeout_text(action: TimeoutAction, korean: bool) -> &'static str {
    match (action, korean) {
        (TimeoutAction::IndependentWork, true) => "이 결정과 무관한 작업 계속",
        (TimeoutAction::IndependentWork, false) => "continue work that does not depend on it",
        (TimeoutAction::Pause, true) => "루프 일시 정지",
        (TimeoutAction::Pause, false) => "pause the loop",
    }
}

/// Text of the request message. The question is untrusted data: shown as a bounded excerpt.
#[must_use]
pub fn request_content(record: &DecisionRecord, question: &str, korean: bool) -> String {
    let excerpt = summarize_untrusted(question, QUESTION_EXCERPT_CHARS);
    let minutes = record.deadline.saturating_sub(record.asked_at).div_ceil(60);
    let options = record
        .options
        .iter()
        .map(|option| format!("{} {}", option.emoji, option.label))
        .collect::<Vec<_>>()
        .join("\n");
    let on_timeout = timeout_text(record.on_timeout, korean);
    if korean {
        format!(
            "❓ **Aigent Hive 결정 요청**\n루프: `{}` · 결정: `{}`\n질문: {excerpt}\n\n{options}\n\n이 메시지에 반응 하나로 답하세요. 채널 메시지는 답으로 읽지 않습니다.\n제한 시간: {minutes}분 · 응답 없으면: {on_timeout}",
            record.loop_id, record.decision_id
        )
    } else {
        format!(
            "❓ **Aigent Hive decision request**\nloop: `{}` · decision: `{}`\nquestion: {excerpt}\n\n{options}\n\nAnswer with one reaction on this message. Channel messages are not read as answers.\ntime limit: {minutes} min · with no answer: {on_timeout}",
            record.loop_id, record.decision_id
        )
    }
}

/// Text that replaces the request once it is final, so later reactions visibly change nothing.
#[must_use]
pub fn final_content(record: &DecisionRecord, question: &str, korean: bool) -> Option<String> {
    let excerpt = summarize_untrusted(question, QUESTION_EXCERPT_CHARS);
    let head = match (&record.state, korean) {
        (RequestState::Waiting, _) => return None,
        (RequestState::Answered { label, emoji, .. }, true) => {
            format!("✅ **답 받음**: {emoji} {label}\n이후 반응은 무시합니다.")
        }
        (RequestState::Answered { label, emoji, .. }, false) => {
            format!("✅ **Answered**: {emoji} {label}\nLater reactions are ignored.")
        }
        (RequestState::TimedOut { action, .. }, true) => format!(
            "⏱️ **응답 없음**: {}\n이후 반응은 무시합니다.",
            timeout_text(*action, true)
        ),
        (RequestState::TimedOut { action, .. }, false) => format!(
            "⏱️ **No answer in time**: {}\nLater reactions are ignored.",
            timeout_text(*action, false)
        ),
    };
    Some(if korean {
        format!(
            "{head}\n루프: `{}` · 결정: `{}`\n질문: {excerpt}",
            record.loop_id, record.decision_id
        )
    } else {
        format!(
            "{head}\nloop: `{}` · decision: `{}`\nquestion: {excerpt}",
            record.loop_id, record.decision_id
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "111111111111111111";
    const OTHER: &str = "222222222222222222";

    fn record() -> DecisionRecord {
        DecisionRecord {
            schema_version: DECISION_RECORD_SCHEMA_VERSION,
            loop_id: "site".into(),
            decision_id: "publish".into(),
            channel_id: "333333333333333333".into(),
            message_id: "444444444444444444".into(),
            options: reaction_options(&[]),
            allowed_user_ids: vec![USER.into()],
            asked_at: 100,
            deadline: 1900,
            on_timeout: TimeoutAction::IndependentWork,
            state: RequestState::Waiting,
            reactions_added: 2,
            message_edited: false,
        }
    }

    fn react(emoji: &str, users: &[&str]) -> (String, Vec<String>) {
        (
            emoji.to_owned(),
            users.iter().map(|user| (*user).to_owned()).collect(),
        )
    }

    #[test]
    fn only_allowed_reactions_on_option_emojis_answer() {
        let record = record();
        assert_eq!(
            evaluate(&record, &[react(APPROVE_EMOJI, &[OTHER])], 200),
            PollOutcome::NoAnswer
        );
        assert_eq!(
            evaluate(&record, &[react("👍", &[USER])], 200),
            PollOutcome::NoAnswer
        );
        assert_eq!(
            evaluate(&record, &[react(REJECT_EMOJI, &[OTHER, USER])], 200),
            PollOutcome::Answered {
                index: 1,
                user_id: USER.into()
            }
        );
        assert_eq!(
            evaluate(
                &record,
                &[react(APPROVE_EMOJI, &[USER]), react(REJECT_EMOJI, &[USER])],
                200
            ),
            PollOutcome::Ambiguous
        );
    }

    #[test]
    fn deadline_times_out_and_a_final_record_ignores_everything() {
        let mut record = record();
        assert_eq!(evaluate(&record, &[], 1900), PollOutcome::TimedOut);
        // A valid reaction seen at the first poll after the deadline still answers.
        assert!(matches!(
            evaluate(&record, &[react(APPROVE_EMOJI, &[USER])], 5000),
            PollOutcome::Answered { index: 0, .. }
        ));
        let outcome = evaluate(&record, &[react(APPROVE_EMOJI, &[USER])], 300);
        assert!(settle(&mut record, &outcome, 300));
        assert_eq!(
            evaluate(&record, &[react(REJECT_EMOJI, &[USER])], 400),
            PollOutcome::Final
        );
        assert!(!settle(&mut record, &PollOutcome::TimedOut, 4000));
        assert!(
            matches!(&record.state, RequestState::Answered { label, .. } if label == "approve")
        );
        let text = final_content(&record, "Publish?", false).unwrap();
        assert!(
            text.contains("Answered") && text.contains("approve"),
            "{text}"
        );
    }

    #[test]
    fn labels_use_keycaps_and_channel_settings_are_checked() {
        let options = reaction_options(&["small".into(), "medium".into(), "large".into()]);
        assert_eq!(options[2].emoji, "3\u{fe0f}\u{20e3}");
        assert!(validate_point_options(&["only".into()]).is_err());
        let mut channel = DecisionChannel {
            bot_token_env: "HIVE_DISCORD_BOT_TOKEN".into(),
            channel_id: "333333333333333333".into(),
            allowed_user_ids: vec![USER.into()],
            timeout_seconds: DEFAULT_DECISION_TIMEOUT_SECONDS,
            on_timeout: TimeoutAction::Pause,
        };
        assert!(channel.validate().is_ok());
        channel.bot_token_env = "token".into();
        assert!(channel.validate().is_err());
        channel.bot_token_env = "HIVE_DISCORD_BOT_TOKEN".into();
        channel.allowed_user_ids = vec!["me".into()];
        assert!(channel.validate().is_err());
        let token = format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13));
        assert!(plausible_bot_token(&token));
        assert!(!plausible_bot_token("not a token"));
        assert!(!plausible_bot_token(&format!("Bot {token}")));
    }

    #[test]
    fn request_text_marks_the_reaction_rule_and_bounds_the_question() {
        let record = record();
        let text = request_content(&record, &"x".repeat(1000), true);
        assert!(text.contains("반응 하나로 답하세요"), "{text}");
        assert!(text.contains("제한 시간: 30분"), "{text}");
        assert!(text.chars().count() < 600);
    }
}
