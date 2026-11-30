//! Read-only Discord channel listing for interactive setup (OV170-060).
//!
//! Two kinds of GET call with the one Hive bot: the servers the bot is in
//! (`GET /users/@me/guilds`), then each server's channels (`GET /guilds/{id}/channels`). Only
//! text (type 0) and announcement (type 5) channels are kept, shown as `#name (server)`. The list
//! is only an interactive aid: answer files and agents give channel IDs directly, and a missing
//! token, a network failure or an empty list falls back to typing an ID.
//!
//! The token comes from the fixed `HIVE_DISCORD_BOT_TOKEN` variable at the moment of the call.
//! It is never stored, printed or logged, and `BotGet`'s `Debug` output hides it. Tests use a
//! fake transport; nothing in tests calls Discord.

use super::bot::BotError;
use super::{BOT_TOKEN_ENV, DELIVERY_ATTEMPTS, DISCORD_API};
use serde_json::Value;

/// Servers read at most; a bot in more servers shows the first ones only.
const MAX_SERVERS: usize = 10;
/// Channels shown at most, so one choice list stays readable.
pub(crate) const MAX_CHANNELS: usize = 50;
const MAX_NAME_CHARS: usize = 60;
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
/// Text and announcement channels: the kinds a bot message can be posted to.
const POSTABLE_TYPES: [u64; 2] = [0, 5];

/// One channel the bot can post to, with display names only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListedChannel {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) server: String,
}

impl ListedChannel {
    /// `#name (server)`, as setup shows it.
    pub(crate) fn label(&self) -> String {
        format!("#{} ({})", self.name, self.server)
    }
}

/// One prepared read-only request. The authorization value reaches only the request header.
pub(crate) struct BotGet {
    url: String,
    authorization: String,
}

impl BotGet {
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn authorization(&self) -> &str {
        &self.authorization
    }
}

impl std::fmt::Debug for BotGet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BotGet")
            .field("url", &self.url)
            .field("authorization", &"<hidden>")
            .finish()
    }
}

/// List the channels the bot can post to, reading the token from the environment.
pub(crate) fn list_channels() -> Result<Vec<ListedChannel>, BotError> {
    list_channels_with(|name| std::env::var(name).ok(), https_get)
}

/// [`list_channels`] with an injected variable lookup and transport.
///
/// A failed server list fails the whole listing; a server whose channels cannot be read is
/// skipped. Each call gets one attempt and one retry, like message delivery.
pub(crate) fn list_channels_with<R, F>(
    resolve: R,
    mut get: F,
) -> Result<Vec<ListedChannel>, BotError>
where
    R: FnOnce(&str) -> Option<String>,
    F: FnMut(&BotGet) -> Result<Vec<u8>, BotError>,
{
    let token = resolve(BOT_TOKEN_ENV)
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty())
        .ok_or(BotError::MissingToken)?;
    if !hive_core::overnight_decision::plausible_bot_token(&token) {
        return Err(BotError::InvalidToken);
    }
    let authorization = format!("Bot {token}");
    let mut fetch = |path: &str| -> Result<Value, BotError> {
        let request = BotGet {
            url: format!("{DISCORD_API}{path}"),
            authorization: authorization.clone(),
        };
        let mut failure = BotError::Unavailable;
        for _ in 0..DELIVERY_ATTEMPTS {
            match get(&request) {
                Ok(bytes) => {
                    return serde_json::from_slice(&bytes).map_err(|_| BotError::InvalidResponse)
                }
                Err(error) => failure = error,
            }
        }
        Err(failure)
    };
    let servers = fetch("/users/@me/guilds")?;
    let servers = servers.as_array().ok_or(BotError::InvalidResponse)?;
    let mut listed = Vec::new();
    for server in servers.iter().take(MAX_SERVERS) {
        let Some(server_id) = snowflake(&server["id"]) else {
            continue;
        };
        let server_name = display_name(server["name"].as_str().unwrap_or(server_id));
        let Ok(channels) = fetch(&format!("/guilds/{server_id}/channels")) else {
            continue;
        };
        let mut postable: Vec<(i64, ListedChannel)> = channels
            .as_array()
            .into_iter()
            .flatten()
            .filter(|channel| {
                channel["type"]
                    .as_u64()
                    .is_some_and(|kind| POSTABLE_TYPES.contains(&kind))
            })
            .filter_map(|channel| {
                Some((
                    channel["position"].as_i64().unwrap_or(i64::MAX),
                    ListedChannel {
                        id: snowflake(&channel["id"])?.to_owned(),
                        name: display_name(channel["name"].as_str()?),
                        server: server_name.clone(),
                    },
                ))
            })
            .collect();
        postable.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.name.cmp(&right.1.name))
        });
        listed.extend(postable.into_iter().map(|(_, channel)| channel));
        if listed.len() >= MAX_CHANNELS {
            listed.truncate(MAX_CHANNELS);
            break;
        }
    }
    Ok(listed)
}

fn snowflake(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| hive_core::overnight_decision::valid_snowflake(id))
}

/// A name safe for one terminal line: no control characters, bounded length.
fn display_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    if clean.trim().is_empty() {
        "?".to_owned()
    } else {
        clean.trim().to_owned()
    }
}

/// The bounded HTTPS read used by the listing: the same client as message delivery.
fn https_get(request: &BotGet) -> Result<Vec<u8>, BotError> {
    let mut response = super::https_agent()
        .get(request.url())
        .header("authorization", request.authorization())
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(status) => BotError::Rejected(status),
            _ => BotError::Unavailable,
        })?;
    response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|_| BotError::InvalidResponse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fake_token() -> String {
        format!("{}.{}.{}", "A".repeat(26), "b".repeat(6), "c_-".repeat(13))
    }

    fn reply(request: &BotGet) -> Result<Vec<u8>, BotError> {
        let body = match request.url() {
            "https://discord.com/api/v10/users/@me/guilds" => json!([
                {"id": "900000000000000001", "name": "Home"},
                {"id": "not-a-snowflake", "name": "Broken"},
                {"id": "900000000000000002", "name": "Work\u{7}"}
            ]),
            "https://discord.com/api/v10/guilds/900000000000000001/channels" => json!([
                {"id": "100000000000000003", "type": 0, "name": "usage-guard", "position": 2},
                {"id": "100000000000000004", "type": 2, "name": "voice", "position": 0},
                {"id": "100000000000000005", "type": 4, "name": "category", "position": 0},
                {"id": "100000000000000001", "type": 0, "name": "sessions", "position": 1},
                {"id": "100000000000000006", "type": 5, "name": "news", "position": 3},
                {"id": "100000000000000007", "type": 15, "name": "forum", "position": 4},
                {"id": "100000000000000008", "type": 0, "position": 5}
            ]),
            "https://discord.com/api/v10/guilds/900000000000000002/channels" => {
                return Err(BotError::Rejected(403))
            }
            other => panic!("unexpected request {other}"),
        };
        Ok(serde_json::to_vec(&body).unwrap())
    }

    #[test]
    fn listing_reads_servers_then_channels_with_a_hidden_bot_header() {
        let token = fake_token();
        let mut seen = Vec::new();
        let channels = list_channels_with(
            |name| (name == "HIVE_DISCORD_BOT_TOKEN").then(|| format!(" {token}\n")),
            |request| {
                assert_eq!(request.authorization(), format!("Bot {token}"));
                let debug = format!("{request:?}");
                assert!(!debug.contains(&token) && debug.contains("<hidden>"));
                seen.push(request.url().to_owned());
                reply(request)
            },
        )
        .unwrap();
        // Only text (0) and announcement (5) channels, in channel order; the server the bot
        // cannot read is skipped after one retry.
        assert_eq!(
            channels
                .iter()
                .map(ListedChannel::label)
                .collect::<Vec<_>>(),
            ["#sessions (Home)", "#usage-guard (Home)", "#news (Home)"]
        );
        assert_eq!(channels[0].id, "100000000000000001");
        assert_eq!(
            seen,
            [
                "https://discord.com/api/v10/users/@me/guilds",
                "https://discord.com/api/v10/guilds/900000000000000001/channels",
                "https://discord.com/api/v10/guilds/900000000000000002/channels",
                "https://discord.com/api/v10/guilds/900000000000000002/channels",
            ]
        );
        for channel in &channels {
            assert!(!format!("{channel:?}").contains(&token));
        }
    }

    #[test]
    fn missing_or_bad_token_never_calls_discord_and_failures_retry_once() {
        let never = |_: &BotGet| -> Result<Vec<u8>, BotError> { panic!("no transport") };
        assert_eq!(
            list_channels_with(|_| None, never),
            Err(BotError::MissingToken)
        );
        assert_eq!(
            list_channels_with(|_| Some("  ".into()), never),
            Err(BotError::MissingToken)
        );
        assert_eq!(
            list_channels_with(|_| Some("not a token".into()), never),
            Err(BotError::InvalidToken)
        );
        let mut calls = 0;
        let result = list_channels_with(
            |_| Some(fake_token()),
            |_| {
                calls += 1;
                Err(BotError::Unavailable)
            },
        );
        assert_eq!(result, Err(BotError::Unavailable));
        assert_eq!(calls, 2);
        // A non-list answer is an invalid response, never a guess.
        let result = list_channels_with(
            |_| Some(fake_token()),
            |_| Ok(br#"{"message":"x"}"#.to_vec()),
        );
        assert_eq!(result, Err(BotError::InvalidResponse));
    }

    #[test]
    fn the_list_is_capped_and_names_are_single_line() {
        let many: Vec<Value> = (0..80)
            .map(|index| {
                json!({"id": format!("1000000000000{index:05}"), "type": 0,
                    "name": format!("c{index}\nx"), "position": index})
            })
            .collect();
        let channels = list_channels_with(
            |_| Some(fake_token()),
            |request| {
                Ok(serde_json::to_vec(&if request.url().ends_with("/guilds") {
                    json!([{"id": "900000000000000001", "name": "Home"}])
                } else {
                    Value::Array(many.clone())
                })
                .unwrap())
            },
        )
        .unwrap();
        assert_eq!(channels.len(), MAX_CHANNELS);
        assert_eq!(channels[0].name, "c0x");
    }
}
