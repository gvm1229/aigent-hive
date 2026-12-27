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
pub use crate::discord_decision::*;
use serde::{Deserialize, Serialize};

/// Longest question excerpt shown in the Discord message.
pub const QUESTION_EXCERPT_CHARS: usize = 300;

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
    fn channel_settings_are_checked() {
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
}
