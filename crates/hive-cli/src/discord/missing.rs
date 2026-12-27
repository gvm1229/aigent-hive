//! OV170-416: Discord that is on but has no bot token, channel or answerer does nothing and says
//! nothing. `hive doctor` and a finished setup name the empty values and how to fill them.
//!
//! Local reads only: Discord is never called, and the token is only checked for being there. Its
//! value never leaves [`token_is_set`].

use super::BOT_TOKEN_ENV;
use crate::usage_tools::{korean, load_config};
use crate::user_setup::DiscordNoticePreferences;
use crate::ActionResult;
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::Path;

/// The values Discord needs that are empty; at least one is `true`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Missing {
    token: bool,
    channel: bool,
    answerers: bool,
}

/// Whether a token value is there: the one judgement of "a token is set". Its shape is
/// `hive discord bot-check`'s business.
pub(crate) fn token_is_set(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.to_string_lossy().trim().is_empty())
}

/// `None` while Discord is off or has everything.
fn check(discord: &DiscordNoticePreferences, token: bool) -> Option<Missing> {
    let missing = Missing {
        token: !token,
        channel: discord.default_channel_id.is_none() && discord.category_channels.is_empty(),
        answerers: discord.allowed_user_ids.is_empty(),
    };
    (discord.enabled && (missing.token || missing.channel || missing.answerers)).then_some(missing)
}

/// What the saved user setup and this command's environment lack.
pub(crate) fn found(user_root: &Path) -> Option<Missing> {
    let config = load_config(user_root)?;
    let token = std::env::var_os(BOT_TOKEN_ENV);
    check(
        &config.usage_monitor.discord,
        token_is_set(token.as_deref()),
    )
}

/// [`found`] for the user this command runs as, for `hive doctor`. Read-only.
pub(crate) fn here() -> Option<Missing> {
    found(&crate::user_install::resolve_user_root_path().ok()?)
}

/// `hive doctor`'s JSON: the names only, `null` when nothing is missing.
pub(crate) fn report(missing: Option<Missing>) -> Value {
    missing.map_or(Value::Null, |missing| json!({"values": missing.values()}))
}

impl Missing {
    /// What the user reads: the effect, then each empty value with the way to fill it.
    pub(crate) fn line(self, korean: bool) -> String {
        let silent = self.token || self.channel;
        let mut text = match (silent, korean) {
            (true, true) => "Aigent Hive: Discord가 켜져 있지만 필요한 값이 비어 있어 메시지를 보내지 못합니다.",
            (true, false) => "Aigent Hive: Discord is on, but it cannot send messages because values it needs are empty.",
            (false, true) => "Aigent Hive: Discord가 켜져 있지만 필요한 값이 비어 있어 이모지로 답하는 질문을 보내지 못합니다.",
            (false, false) => "Aigent Hive: Discord is on, but it cannot send questions answered by emoji because a value they need is empty.",
        }
        .to_owned();
        let steps = [
            (
                self.token,
                "봇 토큰: 이 명령의 환경 변수 `HIVE_DISCORD_BOT_TOKEN`에 없음. 사용자 환경 변수에 직접 넣고 터미널과 앱을 다시 열기. 토큰을 대화에 적지 않기",
                "Bot token: not in this command's `HIVE_DISCORD_BOT_TOKEN` environment variable. Set it yourself as a user environment variable, then reopen the terminal and the app. Never write the token in a chat",
            ),
            (
                self.channel,
                "보낼 채널: 기본 채널도 종류별 채널도 없음. `hive setup --scope user --section notifications`에서 고르기",
                "Channel: neither a default channel nor one for a message kind is set. Choose one in `hive setup --scope user --section notifications`",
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
            (self.token, "bot-token"),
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
    add(user_root, found(user_root), result);
}

fn add(user_root: &Path, missing: Option<Missing>, result: &mut ActionResult) {
    if result.exit_code != 0 || result.code != "hive.user-setup-complete" {
        return;
    }
    let (Some(missing), Some(config)) = (missing, load_config(user_root)) else {
        return;
    };
    let note = missing.line(korean(&config));
    let _ = write!(result.message, "\n{note}");
    result.data.get_or_insert_with(|| json!({}))["discord_missing"] =
        json!({"values": missing.values(), "note": note});
}

/// Every value empty, for the doctor's own test.
#[cfg(test)]
pub(crate) const fn all_missing() -> Missing {
    Missing {
        token: true,
        channel: true,
        answerers: true,
    }
}

#[cfg(test)]
#[path = "missing_tests.rs"]
mod tests;
