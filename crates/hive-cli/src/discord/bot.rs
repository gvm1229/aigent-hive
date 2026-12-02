//! Discord bot REST calls for overnight decision requests (OV170-005).
//!
//! Four calls only: create a message, add a reaction, list the users of one reaction on one
//! message, and edit that message. No gateway connection and no channel-message read, so a
//! plain message in the channel can never become an answer. Polling is driven by the host's own
//! loop; Hive never waits.
//!
//! The token comes from the fixed `HIVE_DISCORD_BOT_TOKEN` environment variable (the one Hive
//! bot for every Discord purpose), at the moment of the call. It is never stored, printed, logged or added to a result or report, and
//! `RestBot`'s `Debug` output hides it. Tests use a fake bot; nothing in tests calls Discord.

use std::time::Duration;

const API: &str = "https://discord.com/api/v10";
const TIMEOUT: Duration = Duration::from_secs(10);
/// One reaction page; more pages are read up to `MAX_REACTION_PAGES`.
const REACTION_PAGE: usize = 100;
const MAX_REACTION_PAGES: usize = 5;
const MAX_RESPONSE_BYTES: u64 = 256 * 1024;

/// Why a bot call failed. It never carries the token, a URL or a response body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BotError {
    MissingToken,
    InvalidToken,
    /// Discord answered with this HTTP status (401 bad token, 403 missing permission, 429 rate
    /// limit and so on).
    Rejected(u16),
    Unavailable,
    InvalidResponse,
}

impl BotError {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::MissingToken => "missing-bot-token",
            Self::InvalidToken => "invalid-bot-token",
            Self::Rejected(_) => "discord-rejected",
            Self::Unavailable => "discord-unavailable",
            Self::InvalidResponse => "discord-invalid-response",
        }
    }

    pub(crate) const fn status(self) -> Option<u16> {
        match self {
            Self::Rejected(status) => Some(status),
            _ => None,
        }
    }
}

/// The Discord calls a decision request needs. Tests implement it with a fake Discord.
pub(crate) trait DiscordBot {
    /// Post one message and return its id.
    fn create_message(&mut self, channel_id: &str, content: &str) -> Result<String, BotError>;
    /// Add the bot's own reaction so a person can answer with one tap.
    fn add_reaction(
        &mut self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), BotError>;
    /// User ids that reacted with `emoji` on exactly this message.
    fn reaction_users(
        &mut self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<Vec<String>, BotError>;
    /// Replace the message text.
    fn edit_message(
        &mut self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<(), BotError>;
    /// The bot's own user id, when known without a call. Its reactions never answer.
    fn bot_user_id(&self) -> Option<String> {
        None
    }
}

/// The bot user id a token encodes in its first part, read locally without calling Discord.
pub(crate) fn bot_user_id_from_token(token: &str) -> Option<String> {
    use base64::Engine;
    let first = token.split('.').next()?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(first.trim_end_matches('='))
        .ok()?;
    String::from_utf8(bytes)
        .ok()
        .filter(|id| hive_core::overnight_decision::valid_snowflake(id))
}

/// Real Discord REST client.
pub(crate) struct RestBot {
    token: String,
    agent: ureq::Agent,
}

impl std::fmt::Debug for RestBot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RestBot { token: <hidden> }")
    }
}

/// Read and shape-check the token in `environment_name` without calling Discord.
pub(crate) fn token_from_env(environment_name: &str) -> Result<String, BotError> {
    let token = std::env::var(environment_name).map_err(|_| BotError::MissingToken)?;
    if hive_core::overnight_decision::plausible_bot_token(token.trim()) {
        Ok(token.trim().to_owned())
    } else {
        Err(BotError::InvalidToken)
    }
}

impl RestBot {
    pub(crate) fn from_env(environment_name: &str) -> Result<Self, BotError> {
        let token = token_from_env(environment_name)?;
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(TIMEOUT))
            .user_agent(concat!(
                "DiscordBot (https://github.com/gvm1229/aigent-hive, ",
                env!("CARGO_PKG_VERSION"),
                ")"
            ))
            .build();
        Ok(Self {
            token,
            agent: config.into(),
        })
    }

    fn authorization(&self) -> String {
        format!("Bot {}", self.token)
    }
}

fn status_error(error: &ureq::Error) -> BotError {
    match error {
        ureq::Error::StatusCode(status) => BotError::Rejected(*status),
        _ => BotError::Unavailable,
    }
}

/// Percent-encode an emoji for a reaction path segment.
pub(crate) fn encode_emoji(emoji: &str) -> String {
    emoji
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn digits(value: &str) -> Result<&str, BotError> {
    if hive_core::overnight_decision::valid_snowflake(value) {
        Ok(value)
    } else {
        Err(BotError::InvalidResponse)
    }
}

fn message_body(content: &str) -> Result<Vec<u8>, BotError> {
    serde_json::to_vec(&serde_json::json!({
        // Every bot message, and every edit, starts with exactly one separator line.
        "content": super::separated(content),
        "allowed_mentions": {"parse": []},
    }))
    .map_err(|_| BotError::InvalidResponse)
}

fn read_json(
    response: &mut ureq::http::Response<ureq::Body>,
) -> Result<serde_json::Value, BotError> {
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|_| BotError::InvalidResponse)?;
    serde_json::from_slice(&bytes).map_err(|_| BotError::InvalidResponse)
}

impl DiscordBot for RestBot {
    fn bot_user_id(&self) -> Option<String> {
        bot_user_id_from_token(&self.token)
    }

    fn create_message(&mut self, channel_id: &str, content: &str) -> Result<String, BotError> {
        let url = format!("{API}/channels/{}/messages", digits(channel_id)?);
        let mut response = self
            .agent
            .post(&url)
            .header("authorization", &self.authorization())
            .header("content-type", "application/json")
            .send(&message_body(content)?[..])
            .map_err(|error| status_error(&error))?;
        let value = read_json(&mut response)?;
        value["id"]
            .as_str()
            .filter(|id| hive_core::overnight_decision::valid_snowflake(id))
            .map(str::to_owned)
            .ok_or(BotError::InvalidResponse)
    }

    fn add_reaction(
        &mut self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), BotError> {
        let url = format!(
            "{API}/channels/{}/messages/{}/reactions/{}/@me",
            digits(channel_id)?,
            digits(message_id)?,
            encode_emoji(emoji)
        );
        self.agent
            .put(&url)
            .header("authorization", &self.authorization())
            .send_empty()
            .map(|_| ())
            .map_err(|error| status_error(&error))
    }

    fn reaction_users(
        &mut self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<Vec<String>, BotError> {
        let base = format!(
            "{API}/channels/{}/messages/{}/reactions/{}?limit={REACTION_PAGE}",
            digits(channel_id)?,
            digits(message_id)?,
            encode_emoji(emoji)
        );
        let mut users = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_REACTION_PAGES {
            let url = after
                .as_ref()
                .map_or_else(|| base.clone(), |after| format!("{base}&after={after}"));
            let mut response = self
                .agent
                .get(&url)
                .header("authorization", &self.authorization())
                .call()
                .map_err(|error| status_error(&error))?;
            let value = read_json(&mut response)?;
            let page = value.as_array().ok_or(BotError::InvalidResponse)?;
            let ids: Vec<String> = page
                .iter()
                .filter_map(|user| user["id"].as_str())
                .filter(|id| hive_core::overnight_decision::valid_snowflake(id))
                .map(str::to_owned)
                .collect();
            let full = page.len() == REACTION_PAGE;
            after = ids.last().cloned();
            users.extend(ids);
            if !full || after.is_none() {
                break;
            }
        }
        Ok(users)
    }

    fn edit_message(
        &mut self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<(), BotError> {
        let url = format!(
            "{API}/channels/{}/messages/{}",
            digits(channel_id)?,
            digits(message_id)?
        );
        self.agent
            .patch(&url)
            .header("authorization", &self.authorization())
            .header("content-type", "application/json")
            .send(&message_body(content)?[..])
            .map(|_| ())
            .map_err(|error| status_error(&error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_path_segments_are_percent_encoded() {
        assert_eq!(encode_emoji("\u{2705}"), "%E2%9C%85");
        assert_eq!(encode_emoji("1\u{fe0f}\u{20e3}"), "1%EF%B8%8F%E2%83%A3");
    }

    #[test]
    fn the_bot_user_id_comes_from_the_token_locally() {
        use base64::Engine;
        let first = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("123456789012345678");
        let token = format!("{first}.abcdef.{}", "x".repeat(38));
        assert_eq!(
            bot_user_id_from_token(&token).as_deref(),
            Some("123456789012345678")
        );
        assert_eq!(bot_user_id_from_token("bad.token.value"), None);
    }

    #[test]
    fn token_problems_never_echo_the_value() {
        let name = "HIVE_TEST_OV170_005_TOKEN_ABSENT";
        assert_eq!(token_from_env(name).unwrap_err(), BotError::MissingToken);
        let shown = format!("{:?}", BotError::Rejected(401));
        assert!(!shown.contains("Bot "));
        assert!(message_body("hi").unwrap().starts_with(b"{"));
    }

    #[test]
    fn posts_and_edits_start_with_exactly_one_separator_line_and_no_mentions() {
        let sent = super::super::separated("✅ Registered");
        for content in ["✅ Registered", sent.as_str(), &"x".repeat(2500)] {
            let body: serde_json::Value =
                serde_json::from_slice(&message_body(content).unwrap()).unwrap();
            let text = body["content"].as_str().unwrap();
            assert!(
                text.starts_with(&format!("{}\n", super::super::MESSAGE_SEPARATOR)),
                "{text}"
            );
            assert_eq!(text.matches(super::super::MESSAGE_SEPARATOR).count(), 1);
            assert!(text.chars().count() <= 2000);
            assert_eq!(body["allowed_mentions"]["parse"], serde_json::json!([]));
        }
    }
}
