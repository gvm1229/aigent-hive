//! Autonomous-loop decision requests answered by one reaction on their own Discord message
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

use crate::decision::{discord_excerpt, MAX_OPTION_CHARS};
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

/// The waiting time and the no-reply action a new request uses (OV170-075).
///
/// The action: a saved `manual` always pauses, a saved `independent` always keeps working, and
/// `auto` (or nothing saved) uses the loop's own `on_timeout`, else independent work. The time:
/// the loop's own `timeout_seconds`, else the saved `decision_wait_seconds`, else 30 minutes.
/// The saved time is the user's maximum, so a longer loop value is cut to it.
#[must_use]
pub fn resolve_no_reply(
    channel: &DecisionChannel,
    saved_mode: Option<NoReplyMode>,
    saved_wait_seconds: Option<u64>,
) -> (u64, TimeoutAction, NoReplyMode) {
    let mode = saved_mode.unwrap_or_default();
    let action = match mode {
        NoReplyMode::Manual => TimeoutAction::Pause,
        NoReplyMode::Independent => TimeoutAction::IndependentWork,
        NoReplyMode::Auto => channel.on_timeout.unwrap_or_default(),
    };
    let wait = match (channel.timeout_seconds, saved_wait_seconds) {
        (Some(own), Some(saved)) => own.min(saved),
        (Some(own), None) => own,
        (None, Some(saved)) => saved,
        (None, None) => DEFAULT_DECISION_TIMEOUT_SECONDS,
    };
    (wait, action, mode)
}

/// The one environment variable that holds Hive's Discord bot token. Hive uses one bot for every
/// Discord purpose, and the user never chooses this name.
pub const DISCORD_BOT_TOKEN_ENV: &str = "HIVE_DISCORD_BOT_TOKEN";

/// Where a loop sends decision requests. The bot token is read from [`DISCORD_BOT_TOKEN_ENV`] at
/// the moment of a call and never stored, printed or reported.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionChannel {
    /// Legacy field from before the fixed token name. Only [`DISCORD_BOT_TOKEN_ENV`] is accepted
    /// (and ignored); any other name is refused so a different variable is never read silently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_token_env: Option<String>,
    /// The loop's own channel. Absent means the user's saved `decision` route (its own channel
    /// when split out, else the default channel); with neither, nothing is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    /// Discord user ids whose reactions count as answers. Never the bot's own id. Empty (or
    /// absent) means the user's saved `usage_monitor.discord.allowed_user_ids` (OV170-074); with
    /// neither, nothing is sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_user_ids: Vec<String>,
    /// How long a request waits. Absent means the user's saved `decision_wait_seconds`, else
    /// 30 minutes; the saved value also caps a longer loop value (OV170-075). Existing loop
    /// records hold the value explicitly, so their fingerprint stays the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
    /// What happens with no answer in time. Absent means independent work unless the user's
    /// saved `no_reply_mode` decides (OV170-075).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_timeout: Option<TimeoutAction>,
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
    /// Reject a legacy token name other than the fixed one, malformed ids or an out-of-range
    /// timeout.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason for the first invalid field.
    pub fn validate(&self) -> Result<(), String> {
        if self
            .bot_token_env
            .as_deref()
            .is_some_and(|name| name != DISCORD_BOT_TOKEN_ENV)
        {
            return Err(format!(
                "decision_channel.bot_token_env is no longer configurable; remove it and put the bot token in {DISCORD_BOT_TOKEN_ENV}"
            ));
        }
        if self
            .channel_id
            .as_deref()
            .is_some_and(|channel| !valid_snowflake(channel))
        {
            return Err("decision_channel.channel_id must be a Discord id".into());
        }
        if self.allowed_user_ids.len() > MAX_ALLOWED_USERS
            || !self.allowed_user_ids.iter().all(|id| valid_snowflake(id))
        {
            return Err(format!(
                "decision_channel.allowed_user_ids holds 0 to {MAX_ALLOWED_USERS} Discord user ids"
            ));
        }
        if self.timeout_seconds.is_some_and(|seconds| {
            !(MIN_DECISION_TIMEOUT_SECONDS..=MAX_DECISION_TIMEOUT_SECONDS).contains(&seconds)
        }) {
            return Err(format!(
                "decision_channel.timeout_seconds must be {MIN_DECISION_TIMEOUT_SECONDS} to {MAX_DECISION_TIMEOUT_SECONDS}"
            ));
        }
        Ok(())
    }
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

fn timeout_text(action: TimeoutAction, korean: bool) -> &'static str {
    match (action, korean) {
        (TimeoutAction::IndependentWork, true) => "이 결정과 무관한 작업 계속",
        (TimeoutAction::IndependentWork, false) => "continue work that does not depend on it",
        (TimeoutAction::Pause, true) => "루프 일시 정지",
        (TimeoutAction::Pause, false) => "pause the loop",
    }
}

/// The two closing lines that name the loop and the decision.
fn source_lines(record: &DecisionRecord, korean: bool) -> String {
    let (run, decision) = if korean {
        ("루프", "결정")
    } else {
        ("Loop", "Decision")
    };
    format!(
        "🔁 {run}  `{}`\n🗳️ {decision}  `{}`",
        record.loop_id, record.decision_id
    )
}

/// Text of the request message. The question is untrusted data: shown as a bounded excerpt.
#[must_use]
pub fn request_content(record: &DecisionRecord, question: &str, korean: bool) -> String {
    let excerpt = discord_excerpt(question, QUESTION_EXCERPT_CHARS);
    let minutes = record.deadline.saturating_sub(record.asked_at).div_ceil(60);
    let options = record
        .options
        .iter()
        .map(|option| {
            format!(
                "{} {}",
                option.emoji,
                discord_excerpt(&option.label, MAX_OPTION_CHARS)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let on_timeout = timeout_text(record.on_timeout, korean);
    let source = source_lines(record, korean);
    if korean {
        format!(
            "❓ **Aigent Hive 결정 요청**\n\n💬 {excerpt}\n\n{options}\n\n👆 아래 반응 하나를 눌러 답하기\n🚫 채널 메시지는 답으로 읽지 않음\n\n⏳ 제한 시간  {minutes}분\n💤 응답 없으면  {on_timeout}\n\n{source}"
        )
    } else {
        format!(
            "❓ **Aigent Hive decision request**\n\n💬 {excerpt}\n\n{options}\n\n👆 Tap one reaction below to answer\n🚫 Channel messages are not read as answers\n\n⏳ Time limit  {minutes} min\n💤 With no answer  {on_timeout}\n\n{source}"
        )
    }
}

/// Text that replaces the request once it is final, so later reactions visibly change nothing.
#[must_use]
pub fn final_content(record: &DecisionRecord, question: &str, korean: bool) -> Option<String> {
    let excerpt = discord_excerpt(question, QUESTION_EXCERPT_CHARS);
    let (title, mut facts) = match &record.state {
        RequestState::Waiting => return None,
        RequestState::Answered { label, emoji, .. } => (
            if korean {
                "✅ **답 받음**"
            } else {
                "✅ **Answered**"
            },
            vec![format!(
                "{emoji} {}",
                discord_excerpt(label, MAX_OPTION_CHARS)
            )],
        ),
        RequestState::TimedOut { action, .. } => (
            if korean {
                "⏱️ **응답 없음**"
            } else {
                "⏱️ **No answer in time**"
            },
            vec![format!("➡️ {}", timeout_text(*action, korean))],
        ),
    };
    facts.push(
        if korean {
            "🔒 이후 반응은 무시"
        } else {
            "🔒 Later reactions are ignored"
        }
        .to_owned(),
    );
    // A paused loop no longer listens to Discord: say where to continue (OV170-075).
    if matches!(
        record.state,
        RequestState::TimedOut {
            action: TimeoutAction::Pause,
            ..
        }
    ) {
        facts.push(
            if korean {
                "👉 AI 에이전트 세션에서 답하면 이어서 진행"
            } else {
                "👉 Answer in the AI agent session to continue"
            }
            .to_owned(),
        );
    }
    Some(format!(
        "{title}\n\n{}\n\n💬 {excerpt}\n\n{}",
        facts.join("\n"),
        source_lines(record, korean)
    ))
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
        let text = final_content(&record, "Publish?", false).unwrap();
        assert!(
            text.contains("Answered") && text.contains("approve"),
            "{text}"
        );
        assert!(!text.contains("AI agent session"), "{text}");
    }

    /// OV170-373: the exact request and final texts.
    #[test]
    fn decision_messages_have_exact_korean_and_english_words() {
        let mut record = record();
        assert_eq!(
            request_content(&record, "지금 게시할까요?", true),
            "❓ **Aigent Hive 결정 요청**\n\n💬 지금 게시할까요?\n\n✅ approve\n❌ reject\n\n👆 아래 반응 하나를 눌러 답하기\n🚫 채널 메시지는 답으로 읽지 않음\n\n⏳ 제한 시간  30분\n💤 응답 없으면  이 결정과 무관한 작업 계속\n\n🔁 루프  `site`\n🗳️ 결정  `publish`"
        );
        assert_eq!(
            request_content(&record, "Publish now?", false),
            "❓ **Aigent Hive decision request**\n\n💬 Publish now?\n\n✅ approve\n❌ reject\n\n👆 Tap one reaction below to answer\n🚫 Channel messages are not read as answers\n\n⏳ Time limit  30 min\n💤 With no answer  continue work that does not depend on it\n\n🔁 Loop  `site`\n🗳️ Decision  `publish`"
        );
        record.state = RequestState::Answered {
            label: "approve".into(),
            emoji: APPROVE_EMOJI.into(),
            user_id: USER.into(),
            answered_at: 9,
        };
        assert_eq!(
            final_content(&record, "지금 게시할까요?", true).unwrap(),
            "✅ **답 받음**\n\n✅ approve\n🔒 이후 반응은 무시\n\n💬 지금 게시할까요?\n\n🔁 루프  `site`\n🗳️ 결정  `publish`"
        );
        record.state = RequestState::TimedOut {
            action: TimeoutAction::Pause,
            at: 9,
        };
        assert_eq!(
            final_content(&record, "Publish now?", false).unwrap(),
            "⏱️ **No answer in time**\n\n➡️ pause the loop\n🔒 Later reactions are ignored\n👉 Answer in the AI agent session to continue\n\n💬 Publish now?\n\n🔁 Loop  `site`\n🗳️ Decision  `publish`"
        );
    }

    #[test]
    fn hostile_question_and_labels_stay_plain() {
        let hostile = "@everyone <@123> **bold** `code` [a](https://e.example)\n# head";
        let mut record = record();
        record.options = reaction_options(&[hostile.to_owned(), "x".repeat(400)]);
        let text = request_content(&record, &hostile.repeat(50), true);
        for live in ["@everyone", " <@", "**bold**", "`code`", "[a]", "https://"] {
            assert!(!text.contains(live), "{live}: {text}");
        }
        assert!(!text.lines().any(|line| line.starts_with('#')), "{text}");
        assert!(text.chars().count() < 2000);
    }

    #[test]
    fn only_a_paused_timeout_points_to_the_agent_session() {
        let mut paused = record();
        paused.state = RequestState::TimedOut {
            action: TimeoutAction::Pause,
            at: 9,
        };
        let ko = final_content(&paused, "Publish?", true).unwrap();
        assert!(
            ko.contains("AI 에이전트 세션에서 답하면 이어서 진행"),
            "{ko}"
        );
        assert!(
            ko.ends_with("\n\n🔁 루프  `site`\n🗳️ 결정  `publish`"),
            "{ko}"
        );
        let en = final_content(&paused, "Publish?", false).unwrap();
        assert!(
            en.contains("Answer in the AI agent session to continue"),
            "{en}"
        );
        let mut independent = record();
        independent.state = RequestState::TimedOut {
            action: TimeoutAction::IndependentWork,
            at: 9,
        };
        let text = final_content(&independent, "Publish?", false).unwrap();
        assert!(!text.contains("AI agent session"), "{text}");
    }

    #[test]
    fn labels_use_keycaps_and_channel_settings_are_checked() {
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
        let mut channel = DecisionChannel {
            bot_token_env: None,
            channel_id: Some("333333333333333333".into()),
            allowed_user_ids: vec![USER.into()],
            timeout_seconds: Some(DEFAULT_DECISION_TIMEOUT_SECONDS),
            on_timeout: Some(TimeoutAction::Pause),
        };
        assert!(channel.validate().is_ok());
        // A legacy name equal to the fixed one is accepted and ignored; any other is refused.
        channel.bot_token_env = Some(DISCORD_BOT_TOKEN_ENV.into());
        assert!(channel.validate().is_ok());
        channel.bot_token_env = Some("MY_BOT_TOKEN".into());
        let refused = channel.validate().unwrap_err();
        assert!(refused.contains(DISCORD_BOT_TOKEN_ENV), "{refused}");
        channel.bot_token_env = None;
        // No own channel is valid: the loop then uses the user's saved decision route.
        channel.channel_id = None;
        assert!(channel.validate().is_ok());
        channel.channel_id = Some("decisions".into());
        assert!(channel.validate().is_err());
        channel.channel_id = None;
        channel.allowed_user_ids = vec!["me".into()];
        assert!(channel.validate().is_err());
        channel.allowed_user_ids = vec![String::new()];
        assert!(channel.validate().is_err());
        channel.allowed_user_ids = vec![USER.into(); MAX_ALLOWED_USERS + 1];
        assert!(channel.validate().is_err());
        // No own list is valid (OV170-074): the loop then uses the user's saved list.
        channel.allowed_user_ids = Vec::new();
        assert!(channel.validate().is_ok());
        let json = serde_json::to_string(&channel).unwrap();
        assert!(!json.contains("allowed_user_ids"), "{json}");
        let parsed: DecisionChannel = serde_json::from_str(r#"{"timeout_seconds":60}"#).unwrap();
        assert_eq!(parsed.allowed_user_ids, Vec::<String>::new());
        channel.allowed_user_ids = vec![USER.into()];
        let json = serde_json::to_string(&channel).unwrap();
        assert!(json.contains(r#""allowed_user_ids":["#), "{json}");
        let token = format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13));
        assert!(plausible_bot_token(&token));
        assert!(!plausible_bot_token("not a token"));
        assert!(!plausible_bot_token(&format!("Bot {token}")));
    }

    #[test]
    fn request_text_marks_the_reaction_rule_and_bounds_the_question() {
        let record = record();
        let text = request_content(&record, &"x".repeat(1000), true);
        assert!(text.contains("👆 아래 반응 하나를 눌러 답하기"), "{text}");
        assert!(text.contains("⏳ 제한 시간  30분"), "{text}");
        assert!(text.chars().count() < 600);
    }

    fn channel(timeout: Option<u64>, on_timeout: Option<TimeoutAction>) -> DecisionChannel {
        DecisionChannel {
            bot_token_env: None,
            channel_id: None,
            allowed_user_ids: Vec::new(),
            timeout_seconds: timeout,
            on_timeout,
        }
    }

    #[test]
    fn the_saved_mode_decides_the_no_reply_action() {
        use NoReplyMode::{Auto, Independent, Manual};
        use TimeoutAction::{IndependentWork, Pause};
        // Auto (or nothing saved) uses the loop's own choice, else independent work.
        for saved in [None, Some(Auto)] {
            assert_eq!(
                resolve_no_reply(&channel(None, Some(Pause)), saved, None).1,
                Pause
            );
            assert_eq!(
                resolve_no_reply(&channel(None, Some(IndependentWork)), saved, None).1,
                IndependentWork
            );
            assert_eq!(
                resolve_no_reply(&channel(None, None), saved, None).1,
                IndependentWork
            );
            assert_eq!(resolve_no_reply(&channel(None, None), saved, None).2, Auto);
        }
        // Manual always pauses; independent always keeps working.
        for own in [None, Some(Pause), Some(IndependentWork)] {
            assert_eq!(
                resolve_no_reply(&channel(None, own), Some(Manual), None).1,
                Pause
            );
            assert_eq!(
                resolve_no_reply(&channel(None, own), Some(Independent), None).1,
                IndependentWork
            );
        }
    }

    #[test]
    fn the_waiting_time_prefers_the_loop_value_and_the_saved_value_caps_it() {
        let wait = |own, saved| resolve_no_reply(&channel(own, None), None, saved).0;
        assert_eq!(wait(None, None), DEFAULT_DECISION_TIMEOUT_SECONDS);
        assert_eq!(wait(None, Some(3600)), 3600);
        assert_eq!(wait(Some(600), None), 600);
        assert_eq!(wait(Some(600), Some(3600)), 600);
        // A loop value longer than the saved maximum is cut to it.
        assert_eq!(wait(Some(7200), Some(3600)), 3600);
        assert!(channel(Some(59), None).validate().is_err());
        assert!(channel(Some(86_401), None).validate().is_err());
        assert!(channel(None, None).validate().is_ok());
    }

    #[test]
    fn an_explicit_existing_channel_keeps_its_bytes_and_an_absent_one_writes_nothing() {
        let stored = r#"{"channel_id":"333333333333333333","allowed_user_ids":["111111111111111111"],"timeout_seconds":1800,"on_timeout":"independent-work"}"#;
        let parsed: DecisionChannel = serde_json::from_str(stored).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), stored);
        let empty: DecisionChannel = serde_json::from_str("{}").unwrap();
        assert_eq!(serde_json::to_string(&empty).unwrap(), "{}");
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
}
