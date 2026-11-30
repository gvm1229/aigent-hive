//! Discord channel layout answers (OV170-060): one default channel plus an own channel for each
//! category the user split out. Changing an earlier answer drops the later answers it made
//! meaningless, so re-running setup can change the layout without leaving stale channel IDs.

use hive_core::setup::Question;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const DISCORD: &str = "/usage_guard/discord";
const CATEGORY_PREFIX: &str = "discord-channel-";

/// Make sure a per-category answer has its parent object before it is stored.
pub(super) fn prepare(answers: &mut Value, question: &Question) {
    if question.id.starts_with(CATEGORY_PREFIX) {
        if let Some(discord) = answers.pointer_mut(DISCORD) {
            if !discord["category_channels"].is_object() {
                discord["category_channels"] = json!({});
            }
        }
    }
}

/// Drop saved answers that the new answer to `question` made meaningless.
pub(super) fn settle(
    answers: &mut Value,
    answered: &mut BTreeMap<String, u32>,
    question: &Question,
    value: &Value,
) {
    let keep: Vec<&str> = match question.id.as_str() {
        // Discord off: no channel ID may stay saved.
        "discord-enabled" if value == &json!(false) => {
            drop_answer(answers, answered, "default_channel_id", "discord-channel");
            drop_answer(answers, answered, "split_categories", "discord-split");
            Vec::new()
        }
        "discord-layout" if value == &json!("single") => {
            drop_answer(answers, answered, "split_categories", "discord-split");
            Vec::new()
        }
        "discord-split" => value.as_array().map_or_else(Vec::new, |items| {
            items.iter().filter_map(Value::as_str).collect()
        }),
        _ => return,
    };
    let saved: Vec<String> = answers
        .pointer(&format!("{DISCORD}/category_channels"))
        .and_then(Value::as_object)
        .map_or_else(Vec::new, |channels| channels.keys().cloned().collect());
    for category in saved
        .iter()
        .filter(|category| !keep.contains(&category.as_str()))
    {
        drop_answer(
            answers,
            answered,
            &format!("category_channels/{category}"),
            &format!("{CATEGORY_PREFIX}{category}"),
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
