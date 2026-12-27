//! Discord decision questions answered by one reaction on their own message (OV170-005,
//! OV170-432): the token and id checks, the saved no-reply settings, the question record and how
//! an answer is judged.
//!
//! Each question is one message. Every option is one reaction emoji on that message. Only a
//! reaction by an allowed user on that exact message counts; channel messages are never read.
//! After the first valid answer the record is final and later reactions are ignored. With no
//! valid reaction by the deadline, the record's no-reply action applies.
//!
//! Pure data and decisions only: no I/O, no network, no host process and no provider call. The
//! bot token stays in its environment variable; it is never part of a record.

use crate::decision::MAX_OPTION_CHARS;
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
/// Reaction emojis for an approve/reject request without its own labels.
pub const APPROVE_EMOJI: &str = "\u{2705}";
pub const REJECT_EMOJI: &str = "\u{274c}";
/// Most labelled options one request may offer: one keycap each, 1️⃣ to 🔟.
pub const MAX_REACTION_OPTIONS: usize = 10;
/// Keycap numbers 1–10 for labelled options, in order.
const KEYCAPS: [&str; MAX_REACTION_OPTIONS] = [
    "1\u{fe0f}\u{20e3}",
    "2\u{fe0f}\u{20e3}",
    "3\u{fe0f}\u{20e3}",
    "4\u{fe0f}\u{20e3}",
    "5\u{fe0f}\u{20e3}",
    "6\u{fe0f}\u{20e3}",
    "7\u{fe0f}\u{20e3}",
    "8\u{fe0f}\u{20e3}",
    "9\u{fe0f}\u{20e3}",
    "\u{1f51f}",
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

/// What the user chose in setup for decision questions that get no answer in time (OV170-075).
/// Saved as `usage_monitor.discord.no_reply_mode`; absent means [`NoReplyMode::Auto`].
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NoReplyMode {
    /// The AI agent that starts the loop decides per loop through `on_timeout`: `pause` for
    /// important or irreversible decisions, `independent-work` otherwise.
    #[default]
    Auto,
    /// Every request pauses: all work holds until the answer arrives.
    Manual,
    /// Every request keeps working on items that do not depend on the answer.
    Independent,
}

impl NoReplyMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::Independent => "independent",
        }
    }
}

/// The one environment variable that holds Hive's Discord bot token. Hive uses one bot for every
/// Discord purpose, and the user never chooses this name.
pub const DISCORD_BOT_TOKEN_ENV: &str = "HIVE_DISCORD_BOT_TOKEN";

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

/// Check a decision point's own option labels; an empty list means yes/no (✅·❌). Two to ten
/// labels get 1️⃣–🔟; more than ten are refused, so no request ever needs a free-text reply.
///
/// # Errors
///
/// Returns why the labels are refused.
pub fn validate_point_options(labels: &[String]) -> Result<(), String> {
    if labels.is_empty() {
        return Ok(());
    }
    if !(2..=MAX_REACTION_OPTIONS).contains(&labels.len()) {
        return Err(format!(
            "a decision point needs 2 to {MAX_REACTION_OPTIONS} options (one keycap reaction each); got {}",
            labels.len()
        ));
    }
    for (index, label) in labels.iter().enumerate() {
        let count = label.chars().count();
        if count == 0
            || count > MAX_OPTION_CHARS
            || label.trim() != label
            || label.chars().any(|c| c.is_control() || c == '`')
        {
            return Err(format!(
                "option labels must be 1 to {MAX_OPTION_CHARS} characters on one line, without surrounding spaces or backticks"
            ));
        }
        if labels[..index].contains(label) {
            return Err(format!("duplicate option label: {label}"));
        }
    }
    Ok(())
}

/// One answer and the reaction emoji that selects it.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionOption {
    pub label: String,
    pub emoji: String,
}

/// Reaction options for a decision point, in the order the bot pre-attaches them: ✅ then ❌
/// without labels, 1️⃣…🔟 with labels.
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

/// The answer a person gave in the AI agent session after the request timed out and paused the
/// loop (OV170-075, `hive loop resume`). Discord reactions after the deadline stay ignored.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SessionAnswer {
    pub label: String,
    pub emoji: String,
    pub answered_at: u64,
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
    /// The saved no-reply mode this request was asked under (OV170-075). Absent in records
    /// from before the setting, which read as `auto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_reply_mode: Option<NoReplyMode>,
    /// The session answer that resumed a loop paused by this request (OV170-075).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_answer: Option<SessionAnswer>,
}

impl DecisionRecord {
    /// Whether the record still accepts an answer.
    #[must_use]
    pub const fn waiting(&self) -> bool {
        matches!(self.state, RequestState::Waiting)
    }

    /// Whether all loop work holds while this request waits (OV170-075): every waiting request
    /// whose no-reply action is `pause`, whether a saved `manual` or the loop's own `pause`
    /// chose it. Holding ends when the answer arrives or the deadline pauses the loop.
    #[must_use]
    pub const fn holds_work(&self) -> bool {
        self.waiting() && matches!(self.on_timeout, TimeoutAction::Pause)
    }

    /// The option a session answer names, by its label or its emoji.
    #[must_use]
    pub fn option_for(&self, choice: &str) -> Option<&ReactionOption> {
        let choice = choice.trim();
        self.options
            .iter()
            .find(|option| option.label == choice || option.emoji == choice)
    }
}

/// What one poll of the message's reactions means.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum PollOutcome {
    /// The record is already final; nothing is read or changed.
    Final,
    /// No valid reaction yet and the deadline has not passed.
    NoAnswer,
    /// The first option observed with an allowed reaction answers.
    Answered { index: usize, user_id: String },
    /// The deadline passed without a single valid reaction.
    TimedOut,
}

/// Decide one poll. `reactions` lists, in the order they were read (the options' order), the
/// user ids that reacted with each option emoji on this record's own message; the caller has
/// already removed the bot's own id. Emojis that are not options and users that are not allowed
/// are ignored. The first option observed with an allowed reaction wins: Discord gives no
/// reaction time, so inside one poll that is the first in option order, and across polls the
/// earlier poll's answer is already final. A valid reaction seen at the first poll after the
/// deadline still answers.
#[must_use]
pub fn evaluate(
    record: &DecisionRecord,
    reactions: &[(String, Vec<String>)],
    now: u64,
) -> PollOutcome {
    if !record.waiting() {
        return PollOutcome::Final;
    }
    for (emoji, users) in reactions {
        let Some(index) = record
            .options
            .iter()
            .position(|option| option.emoji == *emoji)
        else {
            continue;
        };
        if let Some(user) = users
            .iter()
            .find(|user| record.allowed_user_ids.contains(user))
        {
            return PollOutcome::Answered {
                index,
                user_id: user.clone(),
            };
        }
    }
    if now >= record.deadline {
        PollOutcome::TimedOut
    } else {
        PollOutcome::NoAnswer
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
            no_reply_mode: None,
            session_answer: None,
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
            PollOutcome::Answered {
                index: 0,
                user_id: USER.into()
            }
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
    }

    #[test]
    fn pause_requests_hold_work_only_while_waiting_and_session_choices_match_labels_or_emojis() {
        let mut record = record();
        assert!(!record.holds_work());
        record.on_timeout = TimeoutAction::Pause;
        assert!(record.holds_work());
        assert_eq!(record.option_for("approve").unwrap().emoji, APPROVE_EMOJI);
        assert_eq!(record.option_for(REJECT_EMOJI).unwrap().label, "reject");
        assert!(record.option_for("maybe").is_none());
        settle(&mut record, &PollOutcome::TimedOut, 2000);
        assert!(!record.holds_work());
        // Old records without the new fields read and write unchanged.
        let json = serde_json::to_string(&record).unwrap();
        assert!(!json.contains("no_reply_mode") && !json.contains("session_answer"));
    }

    #[test]
    fn labels_use_keycaps() {
        let yes_no = reaction_options(&[]);
        assert_eq!(
            yes_no.iter().map(|o| o.emoji.as_str()).collect::<Vec<_>>(),
            [APPROVE_EMOJI, REJECT_EMOJI]
        );
        let options = reaction_options(&["small".into(), "medium".into(), "large".into()]);
        assert_eq!(options[2].emoji, "3\u{fe0f}\u{20e3}");
        assert!(validate_point_options(&["only".into()]).is_err());
        let ten: Vec<String> = (1..=10).map(|n| format!("option {n}")).collect();
        assert!(validate_point_options(&ten).is_ok());
        assert_eq!(reaction_options(&ten)[9].emoji, "\u{1f51f}");
        let eleven: Vec<String> = (1..=11).map(|n| format!("option {n}")).collect();
        assert!(validate_point_options(&eleven).is_err());
    }

    #[test]
    fn bot_tokens_are_shape_checked() {
        let token = format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13));
        assert!(plausible_bot_token(&token));
        assert!(!plausible_bot_token("not a token"));
        assert!(!plausible_bot_token(&format!("Bot {token}")));
    }
}
