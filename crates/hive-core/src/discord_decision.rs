//! Discord questions answered by one reaction on their own message (OV170-005, OV170-417): the
//! token and id checks, the saved no-reply settings, the question record, its two messages and
//! how an answer is judged.
//!
//! Each question is one message. Every option is one reaction emoji on that message. Only a
//! reaction by an allowed user on that exact message counts; channel messages are never read.
//! After the first valid answer the record is final and later reactions are ignored. With no
//! valid reaction by the deadline, the saved no-reply mode applies.
//!
//! A record belongs to the computer that asked. Several computers may share one bot, one channel
//! and one person: each reads only the message its own record names, and a record with another
//! computer's mark is refused.
//!
//! An answer picks one option. It never approves a step that needs the user's approval.
//!
//! Pure data and decisions only: no I/O, no network, no host process and no provider call. The
//! bot token stays in its environment variable and the channel id in the user's settings; neither
//! is ever part of a record.

use crate::decision::discord_excerpt;
use serde::{Deserialize, Serialize};

/// Current question record schema version.
pub const QUESTION_RECORD_SCHEMA_VERSION: u32 = 1;
/// Longest question and option label. A longer one is refused, never cut: a cut question could
/// lose the part that matters.
pub const MAX_QUESTION_CHARS: usize = 700;
pub const MAX_LABEL_CHARS: usize = 80;
/// Shortest and longest time a request waits for its reaction.
pub const MIN_DECISION_TIMEOUT_SECONDS: u64 = 60;
pub const MAX_DECISION_TIMEOUT_SECONDS: u64 = 24 * 60 * 60;
/// Default time a request waits for its reaction.
pub const DEFAULT_DECISION_TIMEOUT_SECONDS: u64 = 30 * 60;
/// Most user ids whose reactions may answer.
pub const MAX_ALLOWED_USERS: usize = 8;
/// The reaction that registers the person who answers (`hive discord register`).
pub const APPROVE_EMOJI: &str = "\u{2705}";
/// Fewest options of a question.
pub const MIN_REACTION_OPTIONS: usize = 2;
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

/// What the user chose in setup for decision questions that get no answer in time (OV170-075).
/// Saved as `usage_monitor.discord.no_reply_mode`; absent means [`NoReplyMode::Auto`].
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NoReplyMode {
    /// Other work goes on; the agent stops only when everything left depends on the answer.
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

/// Check a question's option labels: two to ten, one keycap reaction each, so no question ever
/// needs a free-text reply.
///
/// # Errors
///
/// Returns why the labels are refused. It never repeats a label.
pub fn validate_labels(labels: &[String]) -> Result<(), String> {
    if !(MIN_REACTION_OPTIONS..=MAX_REACTION_OPTIONS).contains(&labels.len()) {
        return Err(format!(
            "a question needs {MIN_REACTION_OPTIONS} to {MAX_REACTION_OPTIONS} options; got {}",
            labels.len()
        ));
    }
    for (index, label) in labels.iter().enumerate() {
        let count = label.chars().count();
        if count == 0
            || count > MAX_LABEL_CHARS
            || label.trim() != label
            || label.chars().any(char::is_control)
        {
            return Err(format!(
                "option {} must be 1 to {MAX_LABEL_CHARS} characters on one line, without surrounding spaces",
                index + 1
            ));
        }
        if let Some(first) = labels[..index].iter().position(|other| other == label) {
            return Err(format!(
                "options {} and {} are the same",
                first + 1,
                index + 1
            ));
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

/// The options in the order the bot adds their reactions: 1️⃣ to 🔟.
#[must_use]
pub fn reaction_options(labels: &[String]) -> Vec<ReactionOption> {
    labels
        .iter()
        .zip(KEYCAPS)
        .map(|(label, emoji)| ReactionOption {
            label: label.clone(),
            emoji: emoji.into(),
        })
        .collect()
}

/// Where the answer came from.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnsweredBy {
    /// An allowed person's reaction on the question's message.
    Discord,
    /// The person answered in the AI agent session.
    Session,
}

/// Lifecycle of one question.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "state")]
pub enum QuestionState {
    /// Posted; waiting for one valid reaction or a session answer.
    Waiting,
    /// The first valid answer. Final.
    Answered {
        label: String,
        emoji: String,
        by: AnsweredBy,
        at: u64,
    },
    /// No valid reaction by the deadline. Discord no longer answers it; the session still may.
    TimedOut { at: u64 },
    /// Withdrawn by the session that asked. Final.
    Cancelled { at: u64 },
}

/// One question: which message it is and which computer asked it.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionRecord {
    pub schema_version: u32,
    /// Random, so two computers never share one.
    pub question_id: String,
    /// The random mark of the computer (its Hive user folder) that asked.
    pub computer_id: String,
    /// Names shown to the person who answers.
    pub computer: String,
    pub project: String,
    pub question: String,
    pub options: Vec<ReactionOption>,
    /// The one message whose reactions are read. Empty until Discord accepted the message.
    pub message_id: String,
    /// [`channel_mark`] of the channel; the id itself stays in the settings.
    pub channel_mark: String,
    pub asked_at: u64,
    pub deadline: u64,
    pub no_reply_mode: NoReplyMode,
    pub state: QuestionState,
    /// Whether the message shows the state above.
    pub message_closed: bool,
}

/// Tells whether a saved channel is the one a question was posted in, without storing its id.
#[must_use]
pub fn channel_mark(question_id: &str, channel_id: &str) -> String {
    crate::sha256_digest(format!("{question_id}:{channel_id}").as_bytes())
}

impl QuestionRecord {
    /// Whether a reaction may still answer.
    #[must_use]
    pub const fn waiting(&self) -> bool {
        matches!(self.state, QuestionState::Waiting)
    }

    /// The option a session answer names: its label, its emoji or its number.
    #[must_use]
    pub fn option_for(&self, choice: &str) -> Option<&ReactionOption> {
        let choice = choice.trim();
        self.options
            .iter()
            .find(|option| option.label == choice || option.emoji == choice)
            .or_else(|| {
                let number: usize = choice.parse().ok()?;
                self.options.get(number.checked_sub(1)?)
            })
    }

    /// Move to `next` when the rules allow it: a waiting question takes any end, and one that
    /// timed out still takes the session's answer. Everything else stays as it is, so the first
    /// answer wins. Returns whether the state changed.
    pub fn settle(&mut self, next: QuestionState) -> bool {
        let allowed = match (&self.state, &next) {
            (_, QuestionState::Waiting) => false,
            (QuestionState::Waiting, _) => true,
            (QuestionState::TimedOut { .. }, QuestionState::Answered { by, .. }) => {
                *by == AnsweredBy::Session
            }
            _ => false,
        };
        if allowed {
            self.state = next;
            self.message_closed = false;
        }
        allowed
    }

    /// The option answered by the people who pressed `emoji` on this question's own message, or
    /// `None` when nobody among them is allowed to answer. The caller has already removed the
    /// bot's own id from `allowed`.
    #[must_use]
    pub fn answer_from(
        &self,
        emoji: &str,
        users: &[String],
        allowed: &[String],
    ) -> Option<&ReactionOption> {
        if !self.waiting() || !users.iter().any(|user| allowed.contains(user)) {
            return None;
        }
        self.options.iter().find(|option| option.emoji == emoji)
    }

    /// The lines that tell one computer's question from another's.
    fn source_lines(&self, korean: bool) -> String {
        let (computer, project, id) = if korean {
            ("컴퓨터", "프로젝트", "질문 번호")
        } else {
            ("Computer", "Project", "Question ID")
        };
        format!(
            "💻 {computer}  {}\n📁 {project}  {}\n🆔 {id}  {}",
            discord_excerpt(&self.computer, NAME_CHARS),
            discord_excerpt(&self.project, NAME_CHARS),
            self.question_id
        )
    }

    fn question_text(&self) -> String {
        discord_excerpt(&self.question, MAX_QUESTION_CHARS)
    }

    /// Text of the question message, without the separator line every Hive message starts with.
    #[must_use]
    pub fn request_content(&self, korean: bool) -> String {
        let options = self
            .options
            .iter()
            .map(|option| {
                format!(
                    "{} {}",
                    option.emoji,
                    discord_excerpt(&option.label, MAX_LABEL_CHARS)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let (question, source) = (self.question_text(), self.source_lines(korean));
        let deadline = self.deadline;
        let no_reply = no_reply_text(self.no_reply_mode, korean);
        if korean {
            format!(
                "❓ **Aigent Hive 질문**\n\n💬 {question}\n\n{options}\n\n👆 아래 번호 하나를 눌러 답하기\n🚫 채널에 쓴 글은 답으로 읽지 않음\n⚠️ 이 답은 승인이 아님. 정식판 출시처럼 승인이 필요한 일은 세션에서 따로 승인\n\n⏳ 답할 수 있는 시각  <t:{deadline}:f>까지\n💤 답이 없으면  {no_reply}\n\n{source}"
            )
        } else {
            format!(
                "❓ **Aigent Hive question**\n\n💬 {question}\n\n{options}\n\n👆 Tap one number below to answer\n🚫 Channel messages are not read as answers\n⚠️ This answer is not an approval. A step that needs one, such as a stable release, is approved in the session\n\n⏳ Answer by  <t:{deadline}:f>\n💤 With no answer  {no_reply}\n\n{source}"
            )
        }
    }

    /// Text that replaces the question once it is closed; `None` while it waits.
    #[must_use]
    pub fn closed_content(&self, korean: bool) -> Option<String> {
        let (title, fact) = match &self.state {
            QuestionState::Waiting => return None,
            QuestionState::Answered {
                label, emoji, by, ..
            } => (
                match (by, korean) {
                    (AnsweredBy::Discord, true) => "✅ **답 받음**",
                    (AnsweredBy::Discord, false) => "✅ **Answered**",
                    (AnsweredBy::Session, true) => "✅ **세션에서 답함**",
                    (AnsweredBy::Session, false) => "✅ **Answered in the session**",
                },
                format!("{emoji} {}", discord_excerpt(label, MAX_LABEL_CHARS)),
            ),
            QuestionState::TimedOut { .. } => (
                if korean {
                    "⏱️ **시간 안에 답 없음**"
                } else {
                    "⏱️ **No answer in time**"
                },
                format!(
                    "💤 {}\n👉 {}",
                    no_reply_text(self.no_reply_mode, korean),
                    if korean {
                        "답은 이제 AI 에이전트 세션에서"
                    } else {
                        "Answer in the AI agent session from now on"
                    }
                ),
            ),
            QuestionState::Cancelled { .. } => (
                if korean {
                    "🚫 **질문 취소**"
                } else {
                    "🚫 **Question withdrawn**"
                },
                if korean {
                    "🙅 답할 필요 없음"
                } else {
                    "🙅 No answer needed"
                }
                .to_owned(),
            ),
        };
        let ignored = if korean {
            "🔒 이후 누른 번호는 무시"
        } else {
            "🔒 Later taps are ignored"
        };
        Some(format!(
            "{title}\n\n{fact}\n{ignored}\n\n💬 {}\n\n{}",
            self.question_text(),
            self.source_lines(korean)
        ))
    }
}

/// Longest computer and project name shown.
const NAME_CHARS: usize = 60;

const fn no_reply_text(mode: NoReplyMode, korean: bool) -> &'static str {
    match (mode, korean) {
        (NoReplyMode::Auto, true) => "다른 일은 계속, 남은 일이 모두 막히면 멈춤",
        (NoReplyMode::Auto, false) => "other work goes on, and stops once all of it is blocked",
        (NoReplyMode::Manual, true) => "세션에서 답할 때까지 모든 작업 멈춤",
        (NoReplyMode::Manual, false) => "all work stops until you answer in the session",
        (NoReplyMode::Independent, true) => "답이 필요 없는 일은 계속",
        (NoReplyMode::Independent, false) => "work that does not need the answer goes on",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "111111111111111111";
    const OTHER: &str = "222222222222222222";

    fn labels(count: usize) -> Vec<String> {
        (1..=count).map(|n| format!("option {n}")).collect()
    }

    fn record() -> QuestionRecord {
        QuestionRecord {
            schema_version: QUESTION_RECORD_SCHEMA_VERSION,
            question_id: "q-0123456789abcdef".into(),
            computer_id: "c-1".into(),
            computer: "STUDY-PC".into(),
            project: "aigent-hive".into(),
            question: "어느 색을 쓸까요?".into(),
            options: reaction_options(&["파랑".into(), "초록".into()]),
            message_id: "444444444444444444".into(),
            channel_mark: channel_mark("q-0123456789abcdef", "333333333333333333"),
            asked_at: 100,
            deadline: 1900,
            no_reply_mode: NoReplyMode::Auto,
            state: QuestionState::Waiting,
            message_closed: false,
        }
    }

    fn answered(label: &str, by: AnsweredBy) -> QuestionState {
        QuestionState::Answered {
            label: label.into(),
            emoji: "x".into(),
            by,
            at: 200,
        }
    }

    #[test]
    fn only_an_allowed_person_on_an_option_emoji_answers() {
        let mut record = record();
        let allowed = [USER.to_owned()];
        let first = record.options[0].emoji.clone();
        let both = [OTHER.to_owned(), USER.to_owned()];
        assert!(record.answer_from(&first, &both[..1], &allowed).is_none());
        assert!(record.answer_from("👍", &both, &allowed).is_none());
        assert_eq!(
            record.answer_from(&first, &both, &allowed).unwrap().label,
            "파랑"
        );
        assert!(record.settle(answered("초록", AnsweredBy::Discord)));
        assert!(record.answer_from(&first, &both, &allowed).is_none());
    }

    #[test]
    fn the_first_answer_wins_and_only_a_timeout_still_takes_the_session_answer() {
        let mut first = record();
        assert!(first.settle(answered("파랑", AnsweredBy::Discord)));
        for late in [
            answered("초록", AnsweredBy::Session),
            answered("초록", AnsweredBy::Discord),
            QuestionState::TimedOut { at: 9 },
            QuestionState::Cancelled { at: 9 },
            QuestionState::Waiting,
        ] {
            assert!(!first.settle(late));
        }
        assert_eq!(first.state, answered("파랑", AnsweredBy::Discord));

        let mut late = record();
        assert!(late.settle(QuestionState::TimedOut { at: 1900 }));
        assert!(!late.settle(answered("파랑", AnsweredBy::Discord)));
        assert!(!late.settle(QuestionState::Cancelled { at: 1901 }));
        late.message_closed = true;
        assert!(late.settle(answered("파랑", AnsweredBy::Session)));
        assert!(!late.message_closed, "the message must show the new state");
    }

    #[test]
    fn a_session_choice_is_a_label_an_emoji_or_a_number() {
        let mut record = record();
        for choice in ["초록", " 초록 ", "2", "2\u{fe0f}\u{20e3}"] {
            assert_eq!(record.option_for(choice).unwrap().label, "초록", "{choice}");
        }
        for choice in ["0", "3", "빨강", "", "-1"] {
            assert!(record.option_for(choice).is_none(), "{choice}");
        }
        // A label that is itself a number means that label.
        record.options = reaction_options(&["2".into(), "1".into()]);
        assert_eq!(record.option_for("2").unwrap().emoji, "1\u{fe0f}\u{20e3}");
    }

    #[test]
    fn messages_name_the_computer_and_project_and_say_an_answer_is_no_approval() {
        let mut record = record();
        for (korean, approval) in [(true, "승인이 아님"), (false, "not an approval")] {
            let text = record.request_content(korean);
            for part in ["STUDY-PC", "aigent-hive", "q-0123456789abcdef", approval] {
                assert!(text.contains(part), "{part}: {text}");
            }
            assert!(!text.contains("333333333333333333"), "{text}");
            assert!(record.closed_content(korean).is_none());
        }
        record.question = "@everyone **bold** `x` https://a.b".into();
        let text = record.request_content(true);
        assert!(!text.contains("@everyone") && !text.contains("**bold**"));
        for state in [
            answered("파랑", AnsweredBy::Discord),
            answered("파랑", AnsweredBy::Session),
            QuestionState::TimedOut { at: 1 },
            QuestionState::Cancelled { at: 1 },
        ] {
            record.state = state;
            for korean in [true, false] {
                let text = record.closed_content(korean).unwrap();
                assert!(text.contains("🔒") && text.contains("STUDY"), "{text}");
            }
        }
    }

    #[test]
    fn labels_use_keycaps_and_refusals_never_repeat_them() {
        assert!(validate_labels(&labels(1)).is_err());
        assert!(validate_labels(&labels(10)).is_ok());
        assert_eq!(reaction_options(&labels(10))[9].emoji, "\u{1f51f}");
        assert!(validate_labels(&labels(11)).is_err());
        for bad in ["", " a", "a\nb", &"가".repeat(81)] {
            assert!(validate_labels(&["ok".into(), bad.to_owned()]).is_err());
        }
        let twice = validate_labels(&["same".into(), "same".into()]).unwrap_err();
        assert!(!twice.contains("same,") && twice.contains("1 and 2"));
    }

    #[test]
    fn bot_tokens_are_shape_checked() {
        let token = format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13));
        assert!(plausible_bot_token(&token));
        assert!(!plausible_bot_token("not a token"));
        assert!(!plausible_bot_token(&format!("Bot {token}")));
    }
}
