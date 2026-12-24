//! Discord channel layout questions (OV170-060).
//!
//! Interactive setup asks them as one unit: the layout, the default channel, one choice per
//! message category when the person chooses a channel for each kind, then a summary to confirm
//! or go back. When the Hive bot can list its channels, each channel question is a choice by
//! name with a last option to type an ID, so no ID is typed twice. Without a token, a network
//! or a visible channel, setup says so in one line and asks for IDs instead; it never blocks.
//! Answer files and agents give IDs directly through the catalog's text questions.
//!
//! A category that uses the default channel stores no channel of its own. Its choice record
//! holds the cleared value, so a resumed setup does not ask again. Changing an earlier answer
//! drops the later answers it made meaningless.
//!
//! Every screen after the first accepts `<` to return to the previous one, and the summary
//! offers each channel question again by name (OV170-066). A channel already chosen for the
//! default or another kind stays in the list, coloured and marked "already chosen".

use super::interactive::{self, Conversation, Flow, Steps};
use super::layout;
use super::terminal::{Reply, Terminal};
use crate::discord::bot::BotError;
use crate::discord::channels::{ListedChannel, MAX_CHANNELS};
use crate::user_setup::progress_store::ProgressStore;
use crate::user_setup::{DiscordCategory, InterfaceLanguage, SetupError};
use hive_core::preferences::PreferenceScope;
use hive_core::setup::{Choice, InputKind, LocalizedText, Question};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};

/// Lists the channels the bot can post to; production reads Discord, tests pass a fake.
pub(super) type ChannelSource = fn() -> Result<Vec<ListedChannel>, BotError>;

const DISCORD: &str = "/usage_monitor/discord";
const DEFAULT_KEY: &str = "/usage_monitor/discord/default_channel_id";
const LAYOUT: &str = "discord-layout";
const DEFAULT: &str = "discord-channel";
const CATEGORY_PREFIX: &str = "discord-channel-";
const REVIEW: &str = "discord-review";
/// Option values that are never channel IDs (an ID is digits only).
const USE_DEFAULT: &str = "default";
const ENTER_ID: &str = "enter-id";
const CONFIRM: &str = "confirm";
/// The "When nobody answers" question (OV170-075).
const NO_REPLY: &str = "discord-no-reply";
/// The slot dashboard switch (OV170-169).
const DASHBOARD: &str = "discord-dashboard";

/// The category a per-category channel question routes.
pub(super) fn category(id: &str) -> Option<DiscordCategory> {
    id.strip_prefix(CATEGORY_PREFIX)
        .and_then(DiscordCategory::parse)
}

/// Whether the question belongs to the Discord channel unit.
pub(super) fn in_block(id: &str) -> bool {
    id == LAYOUT || id == DEFAULT || category(id).is_some()
}

/// The fake channel source for tests: no token, so setup falls back to IDs.
#[cfg(test)]
pub(super) fn no_channels() -> Result<Vec<ListedChannel>, BotError> {
    Err(BotError::MissingToken)
}

/// Make sure a per-category answer has its parent object before it is stored.
pub(super) fn prepare(answers: &mut Value, question: &Question) {
    if category(&question.id).is_some() {
        if let Some(discord) = answers.pointer_mut(DISCORD) {
            if !discord["category_channels"].is_object() {
                discord["category_channels"] = json!({});
            }
        }
    }
}

/// A category answer naming the default channel stores no channel of its own.
pub(super) fn normalize(answers: &Value, question: &Question, value: Value) -> Value {
    if category(&question.id).is_some()
        && value.as_str().is_some()
        && answers.pointer(DEFAULT_KEY) == Some(&value)
    {
        Value::Null
    } else {
        value
    }
}

/// Drop saved answers that the new answer to `question` made meaningless.
pub(super) fn settle(
    answers: &mut Value,
    answered: &mut BTreeMap<String, u32>,
    question: &Question,
    value: &Value,
) {
    match question.id.as_str() {
        // Discord off: no channel ID, decision answerer or no-reply choice may stay saved.
        "discord-enabled" if value == &json!(false) => {
            drop_answer(answers, answered, "default_channel_id", DEFAULT);
            drop_answer(
                answers,
                answered,
                "allowed_user_ids",
                super::discord_decision_user::ID,
            );
            drop_answer(answers, answered, "no_reply_mode", NO_REPLY);
            drop_answer(
                answers,
                answered,
                "decision_wait_seconds",
                super::discord_decision_wait::ID,
            );
            drop_answer(answers, answered, "dashboard", DASHBOARD);
        }
        LAYOUT if value == &json!("single") => {}
        _ => return,
    }
    for category in DiscordCategory::ALL {
        drop_answer(
            answers,
            answered,
            &format!("category_channels/{}", category.as_str()),
            &format!("{CATEGORY_PREFIX}{}", category.as_str()),
        );
    }
}

fn drop_answer(
    answers: &mut Value,
    answered: &mut BTreeMap<String, u32>,
    relative: &str,
    question_id: &str,
) {
    let pointer = format!("{DISCORD}/{relative}");
    if let Some((parent, key)) = pointer.rsplit_once('/') {
        if let Some(object) = answers.pointer_mut(parent).and_then(Value::as_object_mut) {
            object.remove(key);
        }
    }
    if let Some(records) = answers["preference_decisions"].as_object_mut() {
        records.remove(&pointer);
    }
    answered.remove(question_id);
}

/// How the Discord channel unit is entered.
pub(super) struct Block<'a> {
    /// Lists the bot's channels.
    pub source: ChannelSource,
    /// Step numbers used before the unit.
    pub asked: usize,
    /// Questions planned after the unit with the current answers.
    pub after: &'a dyn Fn(&Conversation) -> usize,
    /// Open the summary first, as when returning to the unit from a later question.
    pub review: bool,
    /// The first screen may go back to the question before the unit.
    pub back: bool,
}

/// Ask the Discord channel unit: layout, default channel, each category when split, then the
/// summary. `<` returns to the previous screen; the summary can reopen any question. Returns the
/// flow and how many step numbers the unit used.
pub(super) fn ask_block<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    questions: &[Question],
    block: &Block<'_>,
    steps: &mut Steps,
    terminal: &mut Terminal<R, W>,
) -> Result<(Flow, usize), SetupError> {
    let mut channels: Option<Vec<ListedChannel>> = None;
    let mut at = usize::MAX;
    if !block.review {
        at = 0;
    }
    loop {
        // The layout answer decides whether the category questions follow, so list them again.
        let unit: Vec<&Question> = questions
            .iter()
            .filter(|q| in_block(&q.id) && q.applicable(&progress.answers))
            .collect();
        if unit.is_empty() {
            return Ok((Flow::Next, 0));
        }
        at = at.min(unit.len());
        // The summary comes after the last channel question, so it counts as one more step.
        let total = block.asked + unit.len() + 1 + (block.after)(progress);
        let step = steps.step(terminal, block.asked + at + 1, total)?;
        if channels.is_none() && (at == unit.len() || unit[at].id != LAYOUT) {
            channels = Some(load(block.source, terminal)?);
        }
        let listed = channels.as_deref().unwrap_or_default();
        if at == unit.len() {
            match review(&progress.answers, listed, &unit, step, terminal)? {
                Reply::Answer { value, .. } if value == json!(CONFIRM) => {
                    return Ok((Flow::Next, unit.len() + 1));
                }
                Reply::Answer { value, .. } => {
                    at = unit
                        .iter()
                        .position(|q| value.as_str() == Some(q.id.as_str()))
                        .unwrap_or(0);
                }
                Reply::Back => at -= 1,
                Reply::Stop => return Ok((Flow::Stop, 0)),
            }
            continue;
        }
        let question = unit[at];
        let back = at > 0 || block.back;
        let flow = if question.id == LAYOUT {
            interactive::ask_flow(store, progress, question, step, back, terminal)?
        } else {
            ask_channel(store, progress, question, listed, step, back, terminal)?
        };
        match flow {
            Flow::Next => at += 1,
            Flow::Back if at == 0 => return Ok((Flow::Back, 0)),
            Flow::Back => at -= 1,
            Flow::Stop => return Ok((Flow::Stop, 0)),
        }
    }
}

/// List the bot's channels once, or say in one line why IDs are asked instead.
fn load<R: BufRead, W: Write>(
    source: ChannelSource,
    terminal: &mut Terminal<R, W>,
) -> Result<Vec<ListedChannel>, SetupError> {
    terminal.say(
        "Hive 봇이 볼 수 있는 Discord 채널 목록을 불러오는 중입니다.",
        "Listing the Discord channels the Hive bot can see.",
    )?;
    let (ko, en) = match source() {
        Ok(listed) if listed.len() >= MAX_CHANNELS => {
            terminal.say(
                &format!("채널이 많아 처음 {MAX_CHANNELS}개만 보여 줍니다. 다른 채널은 \"채널 ID 직접 입력\"을 골라 주세요."),
                &format!("Showing the first {MAX_CHANNELS} channels. For another channel, choose \"Enter a channel ID\"."),
            )?;
            return Ok(listed);
        }
        Ok(listed) if !listed.is_empty() => return Ok(listed),
        Ok(_) => (
            "Hive 봇이 볼 수 있는 텍스트 채널이 없어 채널 ID를 직접 입력받습니다. 봇을 서버에 초대하면 이름으로 고를 수 있습니다.",
            "The Hive bot sees no text channel, so enter channel IDs instead. Invite the bot to your server to choose channels by name.",
        ),
        Err(BotError::MissingToken) => (
            "HIVE_DISCORD_BOT_TOKEN이 없어 채널 목록을 불러오지 못했습니다. 채널 ID를 직접 입력해 주세요.",
            "HIVE_DISCORD_BOT_TOKEN is not set, so Hive cannot list your channels. Enter channel IDs instead.",
        ),
        Err(BotError::InvalidToken) => (
            "HIVE_DISCORD_BOT_TOKEN이 봇 토큰 형식이 아니어서 채널 목록을 불러오지 못했습니다. 채널 ID를 직접 입력해 주세요.",
            "HIVE_DISCORD_BOT_TOKEN does not look like a bot token, so Hive cannot list your channels. Enter channel IDs instead.",
        ),
        Err(_) => (
            "Discord에 연결하지 못해 채널 목록을 불러오지 못했습니다. 채널 ID를 직접 입력해 주세요.",
            "Hive could not reach Discord to list your channels. Enter channel IDs instead.",
        ),
    };
    terminal.say(ko, en)?;
    Ok(Vec::new())
}

/// Ask one channel question: a choice by name when channels are listed, else an ID. A
/// category question always offers "Default" first, so splitting never retypes an ID.
fn ask_channel<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    listed: &[ListedChannel],
    step: Option<(usize, usize)>,
    back: bool,
    terminal: &mut Terminal<R, W>,
) -> Result<Flow, SetupError> {
    let category = category(&question.id);
    if listed.is_empty() && category.is_none() {
        return interactive::ask_flow(store, progress, question, step, back, terminal);
    }
    let korean = terminal.language == InterfaceLanguage::Ko;
    let current = progress
        .answers
        .pointer(&question.key)
        .and_then(Value::as_str)
        .map(str::to_owned);
    let presented = present(
        question,
        category,
        listed,
        current.as_deref(),
        progress
            .answers
            .pointer(DEFAULT_KEY)
            .and_then(Value::as_str),
        &chosen_elsewhere(&progress.answers, category),
        korean,
    );
    interactive::begin(store, progress, question)?;
    // A category without its own channel currently uses the default.
    let shown = current
        .map(Value::String)
        .or_else(|| category.map(|_| json!(USE_DEFAULT)));
    loop {
        let (value, origin) = match terminal.ask_reply(&presented, shown.as_ref(), step, back)? {
            Reply::Answer { value, origin } => (value, origin),
            Reply::Back => return Ok(Flow::Back),
            Reply::Stop => return Ok(Flow::Stop),
        };
        match value.as_str() {
            // `<` on the ID screen returns to this list.
            Some(ENTER_ID) => {
                let flow = interactive::ask_flow(store, progress, question, step, true, terminal)?;
                if flow != Flow::Back {
                    return Ok(flow);
                }
            }
            Some(USE_DEFAULT) => {
                interactive::record(store, progress, question, Value::Null, origin)?;
                return Ok(Flow::Next);
            }
            _ => {
                interactive::record(store, progress, question, value, origin)?;
                return Ok(Flow::Next);
            }
        }
    }
}

/// Channels already chosen outside `category` (the default question when `None`), with the
/// names of what chose them: the default channel and each other kind with its own channel.
fn chosen_elsewhere(
    answers: &Value,
    category: Option<DiscordCategory>,
) -> BTreeMap<String, Vec<(String, String)>> {
    let mut chosen: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    if category.is_some() {
        if let Some(id) = answers.pointer(DEFAULT_KEY).and_then(Value::as_str) {
            chosen
                .entry(id.to_owned())
                .or_default()
                .push(("기본".to_owned(), "default".to_owned()));
        }
    }
    let discord = answers.pointer(DISCORD).unwrap_or(&Value::Null);
    if discord["layout"] != json!("split") {
        return chosen;
    }
    for other in DiscordCategory::ALL {
        if Some(other) == category {
            continue;
        }
        if let Some(id) = discord["category_channels"][other.as_str()].as_str() {
            chosen
                .entry(id.to_owned())
                .or_default()
                .push((other.label(true).to_owned(), other.label(false).to_owned()));
        }
    }
    chosen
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

/// `#name` for a listed channel, else the plain ID.
fn channel_name(listed: &[ListedChannel], id: &str, korean: bool) -> String {
    listed.iter().find(|channel| channel.id == id).map_or_else(
        || {
            if korean {
                format!("채널 ID {id}")
            } else {
                format!("channel ID {id}")
            }
        },
        |channel| format!("#{}", channel.name),
    )
}

/// The choice form of a channel question, built from the listed channels at run time.
fn present(
    question: &Question,
    category: Option<DiscordCategory>,
    listed: &[ListedChannel],
    current: Option<&str>,
    default_id: Option<&str>,
    chosen: &BTreeMap<String, Vec<(String, String)>>,
    korean: bool,
) -> Question {
    let mut presented = question.clone();
    presented.input = InputKind::Choice;
    presented.minimum = None;
    presented.maximum = None;
    presented.default = None;
    let mut options = Vec::new();
    if let Some(category) = category {
        let name = default_id.map_or_else(
            || if korean { "설정 안 됨" } else { "not set" }.to_owned(),
            |id| channel_name(listed, id, korean),
        );
        options.push(choice(
            USE_DEFAULT,
            format!("기본 채널({name}, 권장)"),
            format!("Default ({name}) (recommended)"),
        ));
        presented.prompt = text(
            format!("{}을 받을 채널을 골라 주세요.", category.label(true)),
            format!("Choose the channel for {}.", category.label(false)),
        );
        presented.help = text(
            "기본 채널을 고르면 따로 저장하지 않음. 같은 채널을 여러 종류에 골라도 됨.",
            "Default keeps them in the default channel. You can pick the same channel for several kinds.",
        );
    } else {
        presented.prompt = text(
            "기본 Discord 채널을 골라 주세요.",
            "Choose the default Discord channel.",
        );
        presented.help = text(
            "따로 채널을 정하지 않은 모든 메시지가 이 채널로 옴. 목록은 Hive 봇이 볼 수 있는 텍스트 채널.",
            "Every message without its own channel goes here. The list shows the text channels the Hive bot can see.",
        );
    }
    // Channels chosen elsewhere stay listed, coloured and marked, so any grouping is one pick.
    for channel in listed {
        let label = channel.label();
        options.push(match chosen.get(&channel.id) {
            Some(names) => {
                let mark = |korean: bool| {
                    let names: Vec<&str> = names
                        .iter()
                        .map(|(ko, en)| if korean { ko.as_str() } else { en.as_str() })
                        .collect();
                    if korean {
                        format!("{label} (이미 선택: {})", names.join(", "))
                    } else {
                        format!("{label} (already chosen: {})", names.join(", "))
                    }
                };
                choice(
                    &channel.id,
                    layout::chosen(&mark(true)),
                    layout::chosen(&mark(false)),
                )
            }
            None => choice(&channel.id, label.clone(), label),
        });
    }
    if let Some(current) = current.filter(|id| options.iter().all(|option| option.value != *id)) {
        options.push(choice(
            current,
            format!("채널 ID {current}"),
            format!("Channel ID {current}"),
        ));
    }
    options.push(choice(ENTER_ID, "채널 ID 직접 입력", "Enter a channel ID"));
    presented.options = options;
    presented
}

/// Show where each kind of message goes and ask to use it, or reopen one question of `unit`.
/// An answer is [`CONFIRM`] or the id of the question to reopen; `<` returns to the last one.
fn review<R: BufRead, W: Write>(
    answers: &Value,
    listed: &[ListedChannel],
    unit: &[&Question],
    step: Option<(usize, usize)>,
    terminal: &mut Terminal<R, W>,
) -> Result<Reply, SetupError> {
    let summary = |korean: bool| summary_lines(answers, listed, korean).join("\n");
    let mut options = vec![choice(
        CONFIRM,
        "예, 이대로 사용(권장)",
        "Yes, use these channels (recommended)",
    )];
    for question in unit {
        options.push(choice(
            &question.id,
            format!("다시 고르기: {}", layout::display_title(&question.id, true)),
            format!("Change: {}", layout::display_title(&question.id, false)),
        ));
    }
    let question = Question {
        id: REVIEW.to_owned(),
        revision: 1,
        section: "notifications".to_owned(),
        scope: PreferenceScope::User,
        key: DISCORD.to_owned(),
        input: InputKind::Choice,
        prompt: text(
            "메시지 종류마다 이 채널로 보낼까요?",
            "Send each kind of message to these channels?",
        ),
        help: text(summary(true), summary(false)),
        options,
        default: Some(json!(CONFIRM)),
        minimum: None,
        maximum: None,
        when: Vec::new(),
    };
    terminal.ask_reply(&question, None, step, true)
}

/// One line per category with its own channel, then one line for everything else.
fn summary_lines(answers: &Value, listed: &[ListedChannel], korean: bool) -> Vec<String> {
    let discord = answers.pointer(DISCORD).unwrap_or(&Value::Null);
    let default = discord["default_channel_id"].as_str().map_or_else(
        || if korean { "설정 안 됨" } else { "not set" }.to_owned(),
        |id| channel_name(listed, id, korean),
    );
    if discord["layout"] != json!("split") {
        let all = if korean {
            "모든 Hive Discord 메시지"
        } else {
            "all Hive Discord messages"
        };
        return vec![format!("{all} → {default}")];
    }
    let mut lines = Vec::new();
    let mut rest = false;
    for category in DiscordCategory::ALL {
        match discord["category_channels"][category.as_str()].as_str() {
            Some(id) => lines.push(format!(
                "{} → {}",
                category.label(korean),
                channel_name(listed, id, korean)
            )),
            None => rest = true,
        }
    }
    if rest {
        let others = if korean {
            "그 밖의 모든 메시지"
        } else {
            "everything else"
        };
        lines.push(format!("{others} → {default}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed() -> Vec<ListedChannel> {
        [
            ("100000000000000001", "sessions"),
            ("200000000000000002", "usage-monitor"),
        ]
        .into_iter()
        .map(|(id, name)| ListedChannel {
            id: id.to_owned(),
            name: name.to_owned(),
            server: "Home".to_owned(),
        })
        .collect()
    }

    #[test]
    fn summary_names_each_own_channel_then_everything_else() {
        let mut answers = json!({"usage_monitor": {"discord": {
            "layout": "split", "default_channel_id": "100000000000000001",
            "category_channels": {"usage-monitor": "200000000000000002"}}}});
        assert_eq!(
            summary_lines(&answers, &listed(), false),
            [
                "usage monitor notices → #usage-monitor",
                "everything else → #sessions"
            ]
        );
        assert_eq!(
            summary_lines(&answers, &listed(), true),
            [
                "사용량 모니터 알림 → #usage-monitor",
                "그 밖의 모든 메시지 → #sessions"
            ]
        );
        // An ID typed by hand is shown as the ID; one channel for everything is one line.
        answers["usage_monitor"]["discord"]["category_channels"]["loop"] =
            json!("300000000000000003");
        assert!(summary_lines(&answers, &listed(), false)
            .contains(&"loop notifications → channel ID 300000000000000003".to_owned()));
        answers["usage_monitor"]["discord"]["layout"] = json!("single");
        assert_eq!(
            summary_lines(&answers, &listed(), false),
            ["all Hive Discord messages → #sessions"]
        );
    }

    fn presented_labels(
        id: &str,
        category: Option<DiscordCategory>,
        answers: &Value,
        korean: bool,
    ) -> Vec<(String, String)> {
        let catalog = super::super::catalog().unwrap();
        let question = catalog.questions.iter().find(|q| q.id == id).unwrap();
        present(
            question,
            category,
            &listed(),
            None,
            answers.pointer(DEFAULT_KEY).and_then(Value::as_str),
            &chosen_elsewhere(answers, category),
            korean,
        )
        .options
        .into_iter()
        .map(|option| (option.value, option.label.get(korean).to_owned()))
        .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
            .collect()
    }

    #[test]
    fn category_choice_offers_default_first_and_keeps_chosen_channels_marked() {
        let mut answers = json!({"usage_monitor": {"discord": {
            "layout": "split", "default_channel_id": "100000000000000001",
            "category_channels": {}}}});
        // The default channel stays in the list, marked, instead of disappearing.
        assert_eq!(
            presented_labels(
                "discord-channel-usage-monitor",
                Some(DiscordCategory::UsageMonitor),
                &answers,
                false
            ),
            pairs(&[
                ("default", "Default (#sessions) (recommended)"),
                (
                    "100000000000000001",
                    "#sessions (Home) (already chosen: default)"
                ),
                ("200000000000000002", "#usage-monitor (Home)"),
                ("enter-id", "Enter a channel ID"),
            ])
        );
        // A channel chosen for another kind is marked with that kind; its own pick is not.
        answers["usage_monitor"]["discord"]["category_channels"]["usage-monitor"] =
            json!("200000000000000002");
        assert_eq!(
            presented_labels(
                "discord-channel-loop",
                Some(DiscordCategory::Loop),
                &answers,
                true
            )[1..3],
            pairs(&[
                ("100000000000000001", "#sessions (Home) (이미 선택: 기본)"),
                (
                    "200000000000000002",
                    "#usage-monitor (Home) (이미 선택: 사용량 모니터 알림)"
                ),
            ])[..]
        );
        assert_eq!(
            presented_labels(
                "discord-channel-usage-monitor",
                Some(DiscordCategory::UsageMonitor),
                &answers,
                false
            )[2],
            pairs(&[("200000000000000002", "#usage-monitor (Home)")])[0]
        );
        // The default question marks channels already chosen for a kind.
        assert_eq!(
            presented_labels("discord-channel", None, &answers, false)[..2],
            pairs(&[
                ("100000000000000001", "#sessions (Home)"),
                (
                    "200000000000000002",
                    "#usage-monitor (Home) (already chosen: usage monitor notices)"
                ),
            ])[..]
        );
        assert!(in_block("discord-layout") && in_block("discord-channel"));
        assert!(in_block("discord-channel-mediation") && !in_block("discord-privacy"));
    }

    #[test]
    fn chosen_channels_use_a_colour_on_a_decorated_terminal_and_words_everywhere() {
        let answers = json!({"usage_monitor": {"discord": {
            "layout": "split", "default_channel_id": "100000000000000001"}}});
        layout::force_decoration(true);
        let labels = presented_labels(
            "discord-channel-loop",
            Some(DiscordCategory::Loop),
            &answers,
            false,
        );
        layout::force_decoration(false);
        assert_eq!(
            labels[1].1,
            "\u{1b}[35m#sessions (Home) (already chosen: default)\u{1b}[0m"
        );
        // Unchosen channels stay plain, and colour codes take no columns when wrapping.
        assert_eq!(labels[2].1, "#usage-monitor (Home)");
        assert_eq!(
            layout::width(&labels[1].1),
            layout::width("#sessions (Home) (already chosen: default)")
        );
    }
}
