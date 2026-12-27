//! Learn who answers autonomous-loop decision questions by one reaction (OV170-074).
//!
//! The Hive bot posts one message, adds ✅ itself, and polls the users of that one reaction on
//! that one message until a person who is not the bot presses it or the time runs out. The first
//! such person is the result; the message is then edited to a short result line. Someone else in
//! the channel could press first, so the caller always shows the found ID. Channel messages are
//! never read. The token is read by the caller's bot and never appears in a result or error.

use super::bot::{BotError, DiscordBot};
use hive_core::discord_decision::APPROVE_EMOJI;
use std::time::Duration;

/// How often the reaction is read while waiting.
pub(crate) const DEFAULT_POLL: Duration = Duration::from_secs(2);
/// How long a registration waits for a reaction by default.
pub(crate) const DEFAULT_TIMEOUT_SECONDS: u64 = 120;
/// Shortest and longest wait a person may choose.
pub(crate) const MIN_TIMEOUT_SECONDS: u64 = 10;
pub(crate) const MAX_TIMEOUT_SECONDS: u64 = 600;

/// Why a registration found nobody. It never carries the token, a URL or a response body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RegisterError {
    /// The bot could not post, or Discord failed while waiting.
    Bot(BotError),
    /// Nobody but the bot pressed the reaction in time.
    TimedOut,
}

impl RegisterError {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Bot(error) => error.as_str(),
            Self::TimedOut => "timed-out",
        }
    }

    /// One plain line for a person, in the interface language.
    pub(crate) fn describe(self, korean: bool) -> String {
        let token = hive_core::discord_decision::DISCORD_BOT_TOKEN_ENV;
        match (self, korean) {
            (Self::TimedOut, true) => "제한 시간 안에 ✅ 반응이 없어 등록하지 않았습니다.".into(),
            (Self::TimedOut, false) => {
                "Nobody pressed ✅ in time, so nobody was registered.".into()
            }
            (Self::Bot(BotError::MissingToken), true) => {
                format!("{token} 환경 변수에 봇 토큰이 없습니다.")
            }
            (Self::Bot(BotError::MissingToken), false) => {
                format!("{token} holds no bot token.")
            }
            (Self::Bot(BotError::InvalidToken), true) => {
                format!("{token}의 값이 봇 토큰 형식이 아닙니다.")
            }
            (Self::Bot(BotError::InvalidToken), false) => {
                format!("The value in {token} does not look like a bot token.")
            }
            (Self::Bot(BotError::Rejected(status)), true) => {
                format!("Discord가 봇 요청을 거부했습니다(HTTP {status}).")
            }
            (Self::Bot(BotError::Rejected(status)), false) => {
                format!("Discord refused the bot request (HTTP {status}).")
            }
            (Self::Bot(_), true) => "Discord에 연결하지 못했습니다.".into(),
            (Self::Bot(_), false) => "Hive could not reach Discord.".into(),
        }
    }
}

/// One registration request.
#[derive(Clone, Debug)]
pub(crate) struct Request<'a> {
    pub(crate) channel_id: &'a str,
    pub(crate) timeout: Duration,
    pub(crate) poll: Duration,
    pub(crate) korean: bool,
}

impl<'a> Request<'a> {
    pub(crate) fn new(channel_id: &'a str, timeout_seconds: u64, korean: bool) -> Self {
        Self {
            channel_id,
            timeout: Duration::from_secs(timeout_seconds),
            poll: DEFAULT_POLL,
            korean,
        }
    }
}

/// The person found by one registration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Registered {
    pub(crate) user_id: String,
    pub(crate) message_id: String,
    pub(crate) message_edited: bool,
}

fn seconds_text(timeout: Duration, korean: bool) -> String {
    let seconds = timeout.as_secs();
    if korean {
        format!("{seconds}초")
    } else {
        format!("{seconds} seconds")
    }
}

/// The registration message text. Mentions stay disabled by the bot body.
pub(crate) fn request_content(timeout: Duration, korean: bool) -> String {
    let wait = seconds_text(timeout, korean);
    if korean {
        format!(
            "🙋 **Aigent Hive 결정 질문 답변자 등록**\n\n👆 이 메시지의 ✅ 반응 누르기\n🗳️ Hive 결정 질문(자율 루프)에 답하는 사람으로 등록\n\n👤 처음 누른 한 사람만 등록\n⏳ 제한 시간  {wait}"
        )
    } else {
        format!(
            "🙋 **Aigent Hive decision answerer registration**\n\n👆 Press ✅ on this message\n🗳️ You then answer Hive decision questions (autonomous loops)\n\n👤 Only the first person to press it is registered\n⏳ Time limit  {wait}"
        )
    }
}

/// The short text the message becomes after the registration ends.
pub(crate) fn result_content(user_id: Option<&str>, korean: bool) -> String {
    match (user_id, korean) {
        (Some(id), true) => format!("✅ **등록 완료**\n\n👤 <@{id}>\n🆔 사용자 ID  {id}"),
        (Some(id), false) => format!("✅ **Registered**\n\n👤 <@{id}>\n🆔 User ID  {id}"),
        (None, true) => "⌛ **등록하지 않음**\n\n💤 제한 시간 안에 반응 없음\n🔁 다시 시도  `hive discord register`".into(),
        (None, false) => "⌛ **Nobody was registered**\n\n💤 Nobody pressed ✅ in time\n🔁 Try again  `hive discord register`".into(),
    }
}

/// A failure that may pass on the next poll.
const fn transient(error: BotError) -> bool {
    matches!(
        error,
        BotError::Unavailable | BotError::Rejected(429 | 500..=599)
    )
}

/// Post the message, add ✅, wait for the first person who is not the bot, then edit the
/// message. `sleep` waits between polls; tests pass a function that only records the wait, so
/// the elapsed time is the sum of the waits and never reads a clock.
///
/// # Errors
///
/// [`RegisterError::Bot`] when the message cannot be posted or Discord fails for good while
/// waiting; [`RegisterError::TimedOut`] when nobody pressed ✅ in time.
pub(crate) fn register<B: DiscordBot>(
    bot: &mut B,
    request: &Request<'_>,
    sleep: &mut dyn FnMut(Duration),
) -> Result<Registered, RegisterError> {
    let message_id = bot
        .create_message(
            request.channel_id,
            &request_content(request.timeout, request.korean),
        )
        .map_err(RegisterError::Bot)?;
    // A failed pre-attached reaction is not fatal: the person can still add ✅ by hand.
    let _ = bot.add_reaction(request.channel_id, &message_id, APPROVE_EMOJI);
    let own = bot.bot_user_id();
    let poll = request.poll.max(Duration::from_millis(1));
    let mut waited = Duration::ZERO;
    let found = loop {
        match bot.reaction_users(request.channel_id, &message_id, APPROVE_EMOJI) {
            Ok(users) => {
                if let Some(user) = users.into_iter().find(|user| Some(user) != own.as_ref()) {
                    break Some(user);
                }
            }
            Err(error) if transient(error) => {}
            Err(error) => return Err(RegisterError::Bot(error)),
        }
        if waited >= request.timeout {
            break None;
        }
        let step = poll.min(request.timeout.saturating_sub(waited));
        sleep(step);
        waited += step;
    };
    let message_edited = bot
        .edit_message(
            request.channel_id,
            &message_id,
            &result_content(found.as_deref(), request.korean),
        )
        .is_ok();
    found
        .map(|user_id| Registered {
            user_id,
            message_id,
            message_edited,
        })
        .ok_or(RegisterError::TimedOut)
}

/// Register with the real bot from `HIVE_DISCORD_BOT_TOKEN` and real waits.
pub(crate) fn register_live(
    channel_id: &str,
    timeout_seconds: u64,
    korean: bool,
) -> Result<Registered, RegisterError> {
    let mut bot =
        super::bot::RestBot::from_env(super::BOT_TOKEN_ENV).map_err(RegisterError::Bot)?;
    register(
        &mut bot,
        &Request::new(channel_id, timeout_seconds, korean),
        &mut std::thread::sleep,
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

    pub(crate) const BOT: &str = "999999999999999999";
    pub(crate) const PERSON: &str = "111111111111111111";
    pub(crate) const CHANNEL: &str = "333333333333333333";
    const MESSAGE: &str = "500000000000000001";

    /// A fake Discord: reactions appear on the poll numbered by `arrivals`.
    #[derive(Default)]
    pub(crate) struct Fake {
        pub(crate) calls: Vec<String>,
        pub(crate) content: String,
        /// Poll number (0-based) → users present from then on.
        pub(crate) arrivals: BTreeMap<usize, Vec<String>>,
        polls: usize,
        pub(crate) post_error: Option<BotError>,
        pub(crate) poll_errors: BTreeMap<usize, BotError>,
    }

    impl Fake {
        pub(crate) fn person_on_poll(poll: usize) -> Self {
            let mut fake = Self::default();
            fake.arrivals.insert(poll, vec![PERSON.to_owned()]);
            fake
        }
    }

    impl DiscordBot for Fake {
        fn bot_user_id(&self) -> Option<String> {
            Some(BOT.to_owned())
        }

        fn create_message(&mut self, channel_id: &str, content: &str) -> Result<String, BotError> {
            self.calls.push(format!("create:{channel_id}"));
            if let Some(error) = self.post_error {
                return Err(error);
            }
            self.content = content.to_owned();
            Ok(MESSAGE.to_owned())
        }

        fn add_reaction(&mut self, _: &str, message_id: &str, emoji: &str) -> Result<(), BotError> {
            self.calls.push(format!("react:{message_id}:{emoji}"));
            Ok(())
        }

        fn reaction_users(
            &mut self,
            _: &str,
            message_id: &str,
            emoji: &str,
        ) -> Result<Vec<String>, BotError> {
            assert_eq!(emoji, APPROVE_EMOJI);
            self.calls.push(format!("users:{message_id}"));
            let poll = self.polls;
            self.polls += 1;
            if let Some(error) = self.poll_errors.get(&poll) {
                return Err(*error);
            }
            // The bot's own pre-attached reaction is always first.
            let mut users = vec![BOT.to_owned()];
            for (_, arrived) in self.arrivals.range(..=poll) {
                users.extend(arrived.iter().cloned());
            }
            Ok(users)
        }

        fn edit_message(
            &mut self,
            _: &str,
            message_id: &str,
            content: &str,
        ) -> Result<(), BotError> {
            self.calls.push(format!("edit:{message_id}"));
            self.content = content.to_owned();
            Ok(())
        }
    }

    fn request(timeout: u64) -> Request<'static> {
        Request::new(CHANNEL, timeout, false)
    }

    #[test]
    fn the_first_person_who_is_not_the_bot_is_registered_and_the_message_says_so() {
        let mut fake = Fake::person_on_poll(2);
        fake.arrivals
            .insert(3, vec!["222222222222222222".to_owned()]);
        let mut waits = Vec::new();
        let found = register(&mut fake, &request(120), &mut |wait| waits.push(wait)).unwrap();
        assert_eq!(found.user_id, PERSON);
        assert!(found.message_edited);
        assert_eq!(waits, vec![DEFAULT_POLL, DEFAULT_POLL]);
        assert_eq!(
            fake.calls,
            [
                format!("create:{CHANNEL}"),
                format!("react:{MESSAGE}:{APPROVE_EMOJI}"),
                format!("users:{MESSAGE}"),
                format!("users:{MESSAGE}"),
                format!("users:{MESSAGE}"),
                format!("edit:{MESSAGE}"),
            ]
        );
        assert!(fake.content.contains(PERSON), "{}", fake.content);
    }

    #[test]
    fn only_the_bot_reacting_times_out_after_the_chosen_wait() {
        let mut fake = Fake::default();
        let mut waited = Duration::ZERO;
        let error = register(&mut fake, &request(10), &mut |wait| waited += wait).unwrap_err();
        assert_eq!(error, RegisterError::TimedOut);
        assert_eq!(waited, Duration::from_secs(10));
        assert!(fake.content.contains("Nobody pressed"), "{}", fake.content);
        assert_eq!(error.as_str(), "timed-out");
    }

    #[test]
    fn a_passing_discord_failure_keeps_waiting_and_a_refusal_stops() {
        let mut fake = Fake::person_on_poll(1);
        fake.poll_errors.insert(0, BotError::Unavailable);
        let found = register(&mut fake, &request(120), &mut |_| {}).unwrap();
        assert_eq!(found.user_id, PERSON);
        let mut fake = Fake::person_on_poll(1);
        fake.poll_errors.insert(0, BotError::Rejected(403));
        assert_eq!(
            register(&mut fake, &request(120), &mut |_| {}).unwrap_err(),
            RegisterError::Bot(BotError::Rejected(403))
        );
    }

    #[test]
    fn a_post_failure_ends_before_any_wait_and_never_shows_a_token() {
        let mut fake = Fake {
            post_error: Some(BotError::MissingToken),
            ..Fake::default()
        };
        let error = register(&mut fake, &request(120), &mut |_| panic!("no wait")).unwrap_err();
        assert_eq!(error, RegisterError::Bot(BotError::MissingToken));
        for korean in [true, false] {
            let text = error.describe(korean);
            assert!(text.contains("HIVE_DISCORD_BOT_TOKEN"), "{text}");
            assert!(!text.contains("Bot "), "{text}");
        }
        assert_eq!(
            request_content(Duration::from_secs(120), true),
            "🙋 **Aigent Hive 결정 질문 답변자 등록**\n\n👆 이 메시지의 ✅ 반응 누르기\n🗳️ Hive 결정 질문(자율 루프)에 답하는 사람으로 등록\n\n👤 처음 누른 한 사람만 등록\n⏳ 제한 시간  120초"
        );
        assert_eq!(
            request_content(Duration::from_secs(120), false),
            "🙋 **Aigent Hive decision answerer registration**\n\n👆 Press ✅ on this message\n🗳️ You then answer Hive decision questions (autonomous loops)\n\n👤 Only the first person to press it is registered\n⏳ Time limit  120 seconds"
        );
        for korean in [true, false] {
            for text in [
                request_content(Duration::from_secs(120), korean),
                result_content(Some("1"), korean),
                result_content(None, korean),
            ] {
                crate::usage_notice::no_measurement_failure(&text);
            }
        }
        assert_eq!(
            result_content(Some("1"), true),
            "✅ **등록 완료**\n\n👤 <@1>\n🆔 사용자 ID  1"
        );
        assert_eq!(
            result_content(None, true),
            "⌛ **등록하지 않음**\n\n💤 제한 시간 안에 반응 없음\n🔁 다시 시도  `hive discord register`"
        );
    }
}
