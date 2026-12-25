//! Who answers autonomous-loop decision questions (OV170-074).
//!
//! Interactive setup asks this right after the Discord channel unit. The recommended choice
//! lets the Hive bot post one message in the decision channel chosen in this setup (else the
//! default channel) with ✅ already attached, and saves the first person who presses it. The
//! found ID is always shown, because someone else in the channel could press first. Without a
//! token or a channel, setup says why in one line and offers only typing IDs or skipping. Answer
//! files and agents give IDs directly through the catalog's list question.

use super::interactive::{self, Conversation, Flow};
use super::terminal::{Reply, Terminal};
use crate::discord::bot::BotError;
use crate::discord::register::RegisterError;
use crate::user_setup::progress_store::ProgressStore;
use crate::user_setup::{InterfaceLanguage, SetupError};
use hive_core::setup::{Choice, InputKind, LocalizedText, Question};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// The catalog question this step answers.
pub(super) const ID: &str = "discord-decision-user";
const DISCORD: &str = "/usage_monitor/discord";
const REACT: &str = "react";
const ENTER_ID: &str = "enter-id";
const SKIP: &str = "skip";

/// How setup reaches Discord for this step; production uses the real bot, tests a fake.
#[derive(Clone, Copy)]
pub(super) struct Registrar {
    /// Whether the bot token can be used, checked locally without calling Discord.
    pub ready: fn() -> Result<(), BotError>,
    /// Post the registration message in the channel and return the first person's ID.
    pub register: fn(&str, bool) -> Result<String, RegisterError>,
}

fn live_ready() -> Result<(), BotError> {
    crate::discord::bot::token_from_env(crate::discord::BOT_TOKEN_ENV).map(|_| ())
}

fn live_register(channel_id: &str, korean: bool) -> Result<String, RegisterError> {
    crate::discord::register::register_live(
        channel_id,
        crate::discord::register::DEFAULT_TIMEOUT_SECONDS,
        korean,
    )
    .map(|registered| registered.user_id)
}

/// The real Hive bot from `HIVE_DISCORD_BOT_TOKEN`.
pub(super) const LIVE: Registrar = Registrar {
    ready: live_ready,
    register: live_register,
};

/// The fake for tests: no token, so only typing IDs or skipping is offered.
#[cfg(test)]
pub(super) const NO_TOKEN: Registrar = Registrar {
    ready: || Err(BotError::MissingToken),
    register: |_, _| panic!("setup must not call Discord without a token"),
};

/// The channel the registration message goes to: the decision channel chosen in this setup
/// when decisions are split out, else the default channel.
fn decision_channel(answers: &Value) -> Option<String> {
    let discord = answers.pointer(DISCORD)?;
    (discord["layout"] == json!("split"))
        .then(|| discord["category_channels"]["decision"].as_str())
        .flatten()
        .or_else(|| discord["default_channel_id"].as_str())
        .map(str::to_owned)
}

/// The IDs saved so far.
fn saved(answers: &Value, question: &Question) -> Vec<String> {
    answers
        .pointer(&question.key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// Why reaction registration is not offered, in Korean and English; `None` when it is.
fn unavailable(
    channel: Option<&str>,
    ready: Result<(), BotError>,
) -> Option<(&'static str, &'static str)> {
    if channel.is_none() {
        return Some((
            "결정 질문을 받을 Discord 채널이 없어 반응으로 등록할 수 없습니다. 사용자 ID를 직접 입력하거나 건너뛸 수 있습니다.",
            "No Discord channel for decision questions is set, so registering by reaction is not available. Enter user IDs or skip.",
        ));
    }
    match ready {
        Ok(()) => None,
        Err(BotError::MissingToken) => Some((
            "HIVE_DISCORD_BOT_TOKEN이 없어 반응으로 등록할 수 없습니다. 사용자 ID를 직접 입력하거나 건너뛸 수 있습니다.",
            "HIVE_DISCORD_BOT_TOKEN is not set, so registering by reaction is not available. Enter user IDs or skip.",
        )),
        Err(BotError::InvalidToken) => Some((
            "HIVE_DISCORD_BOT_TOKEN이 봇 토큰 형식이 아니어서 반응으로 등록할 수 없습니다. 사용자 ID를 직접 입력하거나 건너뛸 수 있습니다.",
            "HIVE_DISCORD_BOT_TOKEN does not look like a bot token, so registering by reaction is not available. Enter user IDs or skip.",
        )),
        Err(_) => Some((
            "Discord 봇을 쓸 수 없어 반응으로 등록할 수 없습니다. 사용자 ID를 직접 입력하거나 건너뛸 수 있습니다.",
            "The Discord bot cannot be used, so registering by reaction is not available. Enter user IDs or skip.",
        )),
    }
}

fn text(ko: impl Into<String>, en: impl Into<String>) -> LocalizedText {
    LocalizedText {
        ko: ko.into(),
        en: en.into(),
    }
}

fn choice(value: &str, ko: impl Into<String>, en: impl Into<String>) -> Choice {
    Choice {
        value: value.to_owned(),
        label: text(ko, en),
    }
}

/// The choice form of the question: register by reaction (when available), type IDs, or skip.
fn present(question: &Question, current: &[String], react: bool) -> Question {
    let mut presented = question.clone();
    presented.input = InputKind::Choice;
    presented.minimum = None;
    presented.maximum = None;
    presented.prompt = text(
        "자율 루프의 결정 질문에 답할 사람을 어떻게 정할까요?",
        "How should Hive learn who answers autonomous-loop decision questions?",
    );
    let now = if current.is_empty() {
        text("지금 저장된 사람: 없음.", "Saved now: nobody.")
    } else {
        text(
            format!("지금 저장된 사용자 ID: {}.", current.join(", ")),
            format!("Saved user IDs now: {}.", current.join(", ")),
        )
    };
    presented.help = text(
        format!("이 사람들의 반응만 결정 질문의 답으로 인정. 반응으로 등록하면 Hive 봇이 결정 질문 채널에 메시지를 올리고, 그 메시지의 ✅를 처음 누른 사람을 저장. {}", now.ko),
        format!("Only these people's reactions answer decision questions. To register by reaction, the Hive bot posts a message in the decision channel and saves the first person who presses ✅ on it. {}", now.en),
    );
    let mut options = Vec::new();
    if react {
        options.push(choice(
            REACT,
            "반응으로 등록(권장)",
            "Register by reaction (recommended)",
        ));
    }
    options.push(choice(ENTER_ID, "사용자 ID 직접 입력", "Enter user IDs"));
    options.push(if current.is_empty() {
        choice(SKIP, "건너뛰기", "Skip")
    } else {
        choice(
            SKIP,
            "건너뛰기(저장된 값 유지)",
            "Skip (keep the saved IDs)",
        )
    });
    presented.default = Some(json!(if react { REACT } else { SKIP }));
    presented.options = options;
    presented
}

/// Ask who answers decision questions. `<` returns to the previous question; a failed
/// registration says why and asks again.
pub(super) fn ask<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    registrar: Registrar,
    step: Option<(usize, usize)>,
    back: bool,
    terminal: &mut Terminal<R, W>,
) -> Result<Flow, SetupError> {
    interactive::begin(store, progress, question)?;
    let korean = terminal.language == InterfaceLanguage::Ko;
    let current = saved(&progress.answers, question);
    let channel = decision_channel(&progress.answers);
    let reason = unavailable(channel.as_deref(), (registrar.ready)());
    if let Some((ko, en)) = reason {
        terminal.say(ko, en)?;
    }
    let presented = present(question, &current, reason.is_none());
    loop {
        let (value, origin) = match terminal.ask_reply(&presented, None, step, back)? {
            Reply::Answer { value, origin } => (value, origin),
            Reply::Back => return Ok(Flow::Back),
            Reply::Stop => return Ok(Flow::Stop),
        };
        match (value.as_str(), channel.as_deref()) {
            (Some(REACT), Some(channel)) => {
                let wait = crate::discord::register::DEFAULT_TIMEOUT_SECONDS;
                terminal.say(
                    &format!("채널 ID {channel}에 등록 메시지를 올립니다. {wait}초 안에 그 메시지의 ✅를 눌러 주세요."),
                    &format!("Posting the registration message in channel ID {channel}. Press ✅ on it within {wait} seconds."),
                )?;
                match (registrar.register)(channel, korean) {
                    Ok(user_id) => {
                        terminal.say(
                            &format!("✅를 누른 사람: 사용자 ID {user_id}. 본인 ID가 아니면 이전 질문으로 돌아가 다시 고르세요."),
                            &format!("Pressed ✅: user ID {user_id}. If this is not your ID, go back and choose again."),
                        )?;
                        interactive::record(store, progress, question, json!([user_id]), origin)?;
                        return Ok(Flow::Next);
                    }
                    Err(error) => terminal.say(&error.describe(true), &error.describe(false))?,
                }
            }
            (Some(ENTER_ID), _) => {
                // `<` on the ID screen returns to these choices.
                let flow = interactive::ask_flow(store, progress, question, step, true, terminal)?;
                if flow != Flow::Back {
                    return Ok(flow);
                }
            }
            _ => {
                let value = if current.is_empty() {
                    Value::Null
                } else {
                    json!(current)
                };
                interactive::record(store, progress, question, value, origin)?;
                return Ok(Flow::Next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registration_channel_is_the_decision_channel_else_the_default() {
        let mut answers = json!({"usage_monitor": {"discord": {
            "layout": "single", "default_channel_id": "100000000000000001",
            "category_channels": {"decision": "400000000000000004"}}}});
        assert_eq!(
            decision_channel(&answers).as_deref(),
            Some("100000000000000001")
        );
        answers["usage_monitor"]["discord"]["layout"] = json!("split");
        assert_eq!(
            decision_channel(&answers).as_deref(),
            Some("400000000000000004")
        );
        assert_eq!(decision_channel(&json!({})), None);
    }

    #[test]
    fn without_a_token_or_channel_only_typing_and_skipping_are_offered() {
        let catalog = super::super::catalog().unwrap();
        let question = catalog.questions.iter().find(|q| q.id == ID).unwrap();
        assert!(unavailable(None, Ok(())).is_some());
        assert!(unavailable(Some("1"), Err(BotError::MissingToken)).is_some());
        assert!(unavailable(Some("1"), Ok(())).is_none());
        let offered: Vec<String> = present(question, &[], false)
            .options
            .into_iter()
            .map(|option| option.value)
            .collect();
        assert_eq!(offered, [ENTER_ID, SKIP]);
        let presented = present(question, &["111111111111111111".to_owned()], true);
        assert_eq!(presented.options[0].value, REACT);
        assert_eq!(presented.default, Some(json!(REACT)));
        assert!(presented.help.ko.contains("111111111111111111"));
        assert!(presented.options[2].label.ko.contains("유지"));
    }
}
