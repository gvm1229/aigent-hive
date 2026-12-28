//! OV170-416: Discord that is on but has no bot token, channel or answerer does nothing and says
//! nothing. `hive doctor` and a finished setup name the empty values and how to fill them.
//!
//! Discord is never called. Whether there is a token is [`token::find`]'s judgement, the same one
//! the background monitor uses (OV170-418); its value is dropped in [`judge`].

use super::token;
use crate::usage_tools::{korean, load_config};
use crate::user_setup::DiscordNoticePreferences;
use crate::ActionResult;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;

/// What a look for the bot token tells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Token {
    There,
    Empty,
    /// The login shell gave no answer, so nobody knows; the [`token::state`] name of the reason.
    Unchecked(&'static str),
}

/// The values Discord needs that are empty or, for the token, could not be checked; at least one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Missing {
    token: Token,
    channel: bool,
    answerers: bool,
}

/// Its shape is `hive discord bot-check`'s business.
fn judge(result: &Result<token::Found, token::Missing>) -> Token {
    match result {
        Ok(_) => Token::There,
        Err(token::Missing::NotSet) => Token::Empty,
        Err(_) => Token::Unchecked(token::state(result)),
    }
}

/// What a question needs (OV170-417): the token, a channel for questions and someone who answers.
/// `None` when nothing is missing; whether Discord is on is the caller's check.
pub(super) fn for_question(
    channel: bool,
    answerers: bool,
    result: &Result<token::Found, token::Missing>,
) -> Option<Missing> {
    let missing = Missing {
        token: judge(result),
        channel: !channel,
        answerers: !answerers,
    };
    (missing.token != Token::There || missing.channel || missing.answerers).then_some(missing)
}

/// `None` while Discord is off or has everything.
fn check(discord: &DiscordNoticePreferences, token: Token) -> Option<Missing> {
    let missing = Missing {
        token,
        channel: discord.default_channel_id.is_none() && discord.category_channels.is_empty(),
        answerers: discord.allowed_user_ids.is_empty(),
    };
    (discord.enabled && (token != Token::There || missing.channel || missing.answerers))
        .then_some(missing)
}

/// What the saved user setup and the token lookup lack. Only `hive doctor` and a finished setup
/// call this: without a token in the environment it starts the login shell for up to ten seconds,
/// so no hook and no session start may.
fn found(user_root: &Path) -> Option<Missing> {
    found_with(user_root, || judge(&token::find()))
}

/// `look` runs only while Discord is on.
fn found_with(user_root: &Path, look: impl FnOnce() -> Token) -> Option<Missing> {
    let discord = load_config(user_root)?.usage_monitor.discord;
    discord
        .enabled
        .then(look)
        .and_then(|token| check(&discord, token))
}

/// [`found`] for the user this command runs as, for `hive doctor`. Writes nothing.
pub(crate) fn here() -> Option<Missing> {
    found(&crate::user_install::resolve_user_root_path().ok()?)
}

/// `hive doctor`'s JSON: the names only, `null` when nothing is missing.
pub(crate) fn report(missing: Option<Missing>) -> Value {
    missing.map_or(
        Value::Null,
        |missing| json!({"values": missing.values(), "token_unchecked": missing.unchecked()}),
    )
}

impl Missing {
    /// Why nobody knows whether there is a token, by its [`token::state`] name.
    fn unchecked(self) -> Option<&'static str> {
        match self.token {
            Token::Unchecked(reason) => Some(reason),
            Token::There | Token::Empty => None,
        }
    }

    /// Whether a value is known to be empty, not only a token that could not be checked.
    pub(crate) fn any_empty(self) -> bool {
        self.token == Token::Empty || self.channel || self.answerers
    }

    /// What the user reads: the effect, then each empty value with the way to fill it.
    pub(crate) fn line(self, korean: bool) -> String {
        let silent = self.token == Token::Empty || self.channel;
        let mut text = match (silent, korean) {
            _ if !self.any_empty() && korean => "Aigent Hive: Discord가 켜져 있지만 봇 토큰이 있는지 확인하지 못했습니다.",
            _ if !self.any_empty() => "Aigent Hive: Discord is on, but Hive could not check whether there is a bot token.",
            (true, true) => "Aigent Hive: Discord가 켜져 있지만 필요한 값이 비어 있어 메시지를 보내지 못합니다.",
            (true, false) => "Aigent Hive: Discord is on, but it cannot send messages because values it needs are empty.",
            (false, true) => "Aigent Hive: Discord가 켜져 있지만 필요한 값이 비어 있어 이모지로 답하는 질문을 보내지 못합니다.",
            (false, false) => "Aigent Hive: Discord is on, but it cannot send questions answered by emoji because a value they need is empty.",
        }
        .to_owned();
        let steps = [
            (
                self.token == Token::Empty && cfg!(unix),
                "봇 토큰: 환경 변수에도 로그인 셸에도 `HIVE_DISCORD_BOT_TOKEN`이 없음. 셸 설정 파일에 `export` 줄로 직접 넣고 터미널과 앱을 다시 열기. 토큰을 대화에 적지 않기",
                "Bot token: neither the environment nor your login shell has `HIVE_DISCORD_BOT_TOKEN`. Add an `export` line to your shell profile yourself, then reopen the terminal and the app. Never write the token in a chat",
            ),
            (
                self.token == Token::Empty && cfg!(not(unix)),
                "봇 토큰: 이 명령의 환경 변수 `HIVE_DISCORD_BOT_TOKEN`에 없음. 사용자 환경 변수에 직접 넣고 터미널과 앱을 다시 열기. 토큰을 대화에 적지 않기",
                "Bot token: not in this command's `HIVE_DISCORD_BOT_TOKEN` environment variable. Set it yourself as a user environment variable, then reopen the terminal and the app. Never write the token in a chat",
            ),
            (
                self.channel,
                "보낼 채널: 기본 채널도, 이 종류의 메시지에 정한 채널도 없음. `hive setup --scope user --section notifications`에서 고르기",
                "Channel: neither a default channel nor one for this kind of message is set. Choose one in `hive setup --scope user --section notifications`",
            ),
            (
                self.answerers,
                "이모지 질문에 답할 사람(`allowed_user_ids`): 없음. 토큰과 채널을 채운 뒤 `hive discord register`로 등록하기",
                "People who may answer emoji questions (`allowed_user_ids`): none. With the token and a channel in place, register with `hive discord register`",
            ),
        ];
        for (_, ko, en) in steps.into_iter().filter(|(empty, ..)| *empty) {
            let _ = write!(text, " {}.", if korean { ko } else { en });
        }
        if let Some(reason) = self.unchecked() {
            let reason = token::describe(reason, korean);
            let _ = if korean {
                write!(text, " 봇 토큰: {reason}. 토큰이 없다는 뜻은 아님.")
            } else {
                write!(
                    text,
                    " Bot token: {reason}. This does not mean that there is none."
                )
            };
        }
        text.push_str(if korean {
            " Discord를 쓰지 않으려면 `hive setup --scope user --section notifications`에서 끄기"
        } else {
            " If you do not want Discord, turn it off in `hive setup --scope user --section notifications`"
        });
        text
    }

    /// The names of the empty values, for JSON.
    pub(crate) fn values(self) -> Value {
        let names = [
            (self.token == Token::Empty, "bot-token"),
            (self.channel, "channel"),
            (self.answerers, "allowed-user-ids"),
        ];
        json!(names
            .into_iter()
            .filter_map(|(empty, name)| empty.then_some(name))
            .collect::<Vec<_>>())
    }
}

/// After a finished user setup. The exit code stays as it was.
pub(crate) fn after_setup(user_root: &Path, result: &mut ActionResult) {
    add(user_root, || found(user_root), result);
}

/// `look` runs only after a finished setup.
fn add(user_root: &Path, look: impl FnOnce() -> Option<Missing>, result: &mut ActionResult) {
    if result.exit_code != 0 || result.code != "hive.user-setup-complete" {
        return;
    }
    let (Some(missing), Some(config)) = (look(), load_config(user_root)) else {
        return;
    };
    let note = missing.line(korean(&config));
    let _ = write!(result.message, "\n{note}");
    result.data.get_or_insert_with(|| json!({}))["discord_missing"] =
        json!({"values": missing.values(), "token_unchecked": missing.unchecked(), "note": note});
}

/// Every value empty, for the doctor's own test.
#[cfg(test)]
pub(crate) const fn all_missing() -> Missing {
    Missing {
        token: Token::Empty,
        channel: true,
        answerers: true,
    }
}

/// Only a token that could not be checked, for the doctor's own test.
#[cfg(test)]
pub(crate) const fn unchecked_token() -> Missing {
    Missing {
        token: Token::Unchecked("shell-timed-out"),
        channel: false,
        answerers: false,
    }
}

#[cfg(test)]
#[path = "missing_tests.rs"]
mod tests;
