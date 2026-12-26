//! Per-tool usage questions: catalog templates repeated once for each selected app.
//!
//! A template key contains `{host}`. Expansion keeps the catalog order and repeats the whole
//! template group for each selected host, in the stored host order (OV170-053 fix 3).
//!
//! Every tool gets a 5-hour and a weekly remaining-quota floor, stored under
//! `usage_monitor.tools.<host>`. Older `host_windows` answers stay stored and still
//! read; a new floor question starts from that older value or the single legacy threshold.
use hive_core::setup::Question;
use serde_json::{json, Value};

const PLACEHOLDER: &str = "{host}";
const FIVE_HOUR_THRESHOLD: &str = "usage-host-five-hour-threshold";
const WEEKLY_THRESHOLD: &str = "usage-host-weekly-threshold";
const TEMPLATES: [&str; 2] = [FIVE_HOUR_THRESHOLD, WEEKLY_THRESHOLD];
const HOSTS: [&str; 3] = ["codex", "claude", "antigravity"];
/// Host whose usage sensor reports provider-defined pools instead of fixed windows.
pub(super) const PROVIDER_ONLY_HOST: &str = "antigravity";

fn is_template(question: &Question) -> bool {
    question.key.contains(PLACEHOLDER)
}

/// Display name used in questions and titles.
pub(super) fn host_label(host: &str) -> &str {
    match host {
        "codex" => "Codex",
        "claude" => "Claude Code",
        "antigravity" => "Antigravity",
        other => other,
    }
}

fn instantiate(template: &Question, host: &str) -> Question {
    let mut question = template.clone();
    question.id = format!("{}-{host}", template.id);
    question.key = template.key.replace(PLACEHOLDER, host);
    for condition in &mut question.when {
        condition.key = condition.key.replace(PLACEHOLDER, host);
    }
    let label = host_label(host);
    question.prompt.ko = template.prompt.ko.replace(PLACEHOLDER, label);
    question.prompt.en = template.prompt.en.replace(PLACEHOLDER, label);
    if host == PROVIDER_ONLY_HOST {
        question.help.ko.push_str(" Antigravity는 사용량 묶음(예: gemini-weekly)으로 알려 주며, 주간 묶음은 주간 기준, 5시간 묶음은 5시간 기준과 비교.");
        question.help.en.push_str(" Antigravity reports quota pools (such as gemini-weekly); weekly pools use the weekly floor and 5-hour pools the 5-hour floor.");
    }
    if matches!(
        hive_core::preferences::HOST_USAGE_SENSORS
            .iter()
            .find(|sensor| sensor.host == host)
            .map(|sensor| sensor.direction),
        Some(hive_core::preferences::UsageDirection::Used)
    ) && [FIVE_HOUR_THRESHOLD, WEEKLY_THRESHOLD].contains(&template.id.as_str())
    {
        question.help.ko.push_str(" 입력값은 저장할 잔여량 기준(96% 사용을 기준으로 하려면 4 입력). 사용한 비율 입력은 hive usage threshold --help 참고.");
        question.help.en.push_str(" This setup field stores a remaining-quota floor (enter 4 for 96% used). For a used percentage, see hive usage threshold --help.");
    }
    question
}

/// Selected hosts in their stored order.
pub(super) fn selected_hosts(answers: &Value) -> Vec<String> {
    answers["selected_hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|host| HOSTS.contains(host))
        .map(str::to_owned)
        .collect()
}

/// The floor a new per-tool question starts from: the older per-app window value, else the
/// single legacy threshold (lossless migration, OV170-053 fix 3).
fn migrated_default(answers: &Value, host: &str, template: &str) -> Option<Value> {
    let prefs = &answers["usage_monitor"];
    let older = match template {
        FIVE_HOUR_THRESHOLD if host == PROVIDER_ONLY_HOST => {
            &prefs["host_windows"][host]["weekly_threshold_remaining_percent"]
        }
        FIVE_HOUR_THRESHOLD => {
            &prefs["host_windows"][host]["five_hour_threshold_remaining_percent"]
        }
        WEEKLY_THRESHOLD => &prefs["host_windows"][host]["weekly_threshold_remaining_percent"],
        _ => return None,
    };
    older
        .as_u64()
        .or_else(|| prefs["threshold_remaining_percent"].as_u64())
        .map(Value::from)
}

/// Replace the template group with one concrete group per selected host.
pub(super) fn expand(questions: &[Question], answers: &Value) -> Vec<Question> {
    let templates: Vec<&Question> = questions.iter().filter(|q| is_template(q)).collect();
    let hosts = selected_hosts(answers);
    let mut expanded = Vec::with_capacity(questions.len() + templates.len() * hosts.len());
    let mut inserted = false;
    for question in questions {
        if !is_template(question) {
            expanded.push(question.clone());
        } else if !inserted {
            inserted = true;
            for host in &hosts {
                expanded.extend(
                    templates
                        .iter()
                        .map(|template| instantiate(template, host))
                        .map(|mut question| {
                            if let Some(default) =
                                instance(&question.id).and_then(|(template, host)| {
                                    migrated_default(answers, host, template)
                                })
                            {
                                question.default = Some(default);
                            }
                            question
                        }),
                );
            }
        }
    }
    expanded
}

/// The template id and host of a concrete question.
pub(super) fn instance(id: &str) -> Option<(&str, &str)> {
    HOSTS.iter().find_map(|host| {
        id.strip_suffix(host)
            .and_then(|prefix| prefix.strip_suffix('-'))
            .filter(|template| TEMPLATES.contains(template))
            .map(|template| (template, *host))
    })
}

/// Create the tool's or the reminder's answer object so that a concrete key has a parent.
pub(super) fn prepare(answers: &mut Value, question: &Question) {
    if let Some((_, host)) = instance(&question.id) {
        let tools = &mut answers["usage_monitor"]["tools"];
        if !tools.is_object() {
            *tools = json!({});
        }
        if !tools[host].is_object() {
            tools[host] = json!({});
        }
    }
    if question.key.starts_with("/usage_monitor/wrap_up_reminder/") {
        let reminder = &mut answers["usage_monitor"]["wrap_up_reminder"];
        if !reminder.is_object() {
            *reminder = json!({});
        }
    }
}

/// Remove tool entries that hold no answer yet. [`prepare`] creates such an entry before its
/// question is asked, and it is not a valid setting, so it never reaches the saved draft
/// (OV170-359).
pub(super) fn drop_empty(answers: &mut Value) {
    retain_tools(answers, |tool| !tool.is_empty());
}

/// Remove tool entries that miss one of the two floors: the person went back and removed the
/// app, so the rest is no longer asked. The older or global threshold applies to that tool.
pub(super) fn drop_unfinished(answers: &mut Value) {
    retain_tools(answers, |tool| {
        ["five_hour_remaining_percent", "weekly_remaining_percent"]
            .iter()
            .all(|floor| tool.contains_key(*floor))
    });
}

fn retain_tools(answers: &mut Value, keep: impl Fn(&serde_json::Map<String, Value>) -> bool) {
    if let Some(tools) = answers
        .pointer_mut("/usage_monitor/tools")
        .and_then(Value::as_object_mut)
    {
        tools.retain(|_, tool| tool.as_object().is_none_or(&keep));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_core::preferences::PreferenceScope;

    fn usage_questions(answers: &Value) -> Vec<Question> {
        expand(&super::super::catalog().unwrap().questions, answers)
            .into_iter()
            .filter(|q| q.scope == PreferenceScope::User && q.applicable(answers))
            .filter(|q| instance(&q.id).is_some())
            .collect()
    }

    #[test]
    fn each_selected_tool_gets_both_floor_questions() {
        let answers = json!({"selected_hosts":["claude","codex","antigravity"],
            "usage_monitor":{"monitor_enabled":true}});
        let ids: Vec<String> = usage_questions(&answers)
            .into_iter()
            .map(|q| q.id)
            .collect();
        assert_eq!(
            ids,
            [
                "usage-host-five-hour-threshold-claude",
                "usage-host-weekly-threshold-claude",
                "usage-host-five-hour-threshold-codex",
                "usage-host-weekly-threshold-codex",
                "usage-host-five-hour-threshold-antigravity",
                "usage-host-weekly-threshold-antigravity",
            ]
        );
        let off = json!({"selected_hosts":["claude"],"usage_monitor":{"monitor_enabled":false}});
        assert_eq!(usage_questions(&off).len(), 0);
    }

    #[test]
    fn setup_threshold_help_matches_each_host_sensor_direction() {
        let answers = json!({"selected_hosts":["claude","codex"],
            "usage_monitor":{"monitor_enabled":true}});
        let questions = usage_questions(&answers);
        let find = |id: &str| questions.iter().find(|q| q.id == id).unwrap();
        assert!(find("usage-host-weekly-threshold-claude")
            .help
            .en
            .contains("used percentage"));
        assert!(!find("usage-host-weekly-threshold-codex")
            .help
            .en
            .contains("used percentage"));
    }

    #[test]
    fn per_tool_floors_start_from_older_values_losslessly() {
        let answers = json!({"selected_hosts":["claude","codex","antigravity"],
            "usage_monitor":{"monitor_enabled":true,"threshold_remaining_percent":10,
                "host_windows":{
                    "claude":{"five_hour_limit":true,"windows":"weekly","weekly_threshold_remaining_percent":30},
                    "antigravity":{"five_hour_limit":false,"windows":"weekly","weekly_threshold_remaining_percent":40}}}});
        let defaults: Vec<(String, Option<Value>)> = usage_questions(&answers)
            .into_iter()
            .map(|q| (q.id, q.default))
            .collect();
        assert_eq!(
            defaults,
            [
                (
                    "usage-host-five-hour-threshold-claude".to_owned(),
                    Some(json!(10))
                ),
                (
                    "usage-host-weekly-threshold-claude".to_owned(),
                    Some(json!(30))
                ),
                (
                    "usage-host-five-hour-threshold-codex".to_owned(),
                    Some(json!(10))
                ),
                (
                    "usage-host-weekly-threshold-codex".to_owned(),
                    Some(json!(10))
                ),
                (
                    "usage-host-five-hour-threshold-antigravity".to_owned(),
                    Some(json!(40))
                ),
                (
                    "usage-host-weekly-threshold-antigravity".to_owned(),
                    Some(json!(40))
                ),
            ]
        );
    }

    #[test]
    fn unfinished_tool_entries_are_dropped_and_answers_stay() {
        let mut answers = json!({"usage_monitor":{"tools":{"codex":{},
            "claude":{"five_hour_remaining_percent":5},
            "antigravity":{"five_hour_remaining_percent":5,"weekly_remaining_percent":6}}}});
        drop_empty(&mut answers);
        let tools = |answers: &Value| {
            let tools = answers["usage_monitor"]["tools"].as_object().unwrap();
            tools.keys().cloned().collect::<Vec<_>>()
        };
        assert_eq!(tools(&answers), ["antigravity", "claude"]);
        drop_unfinished(&mut answers);
        assert_eq!(tools(&answers), ["antigravity"]);
        let mut without = json!({"usage_monitor":{}});
        drop_empty(&mut without);
        assert_eq!(without, json!({"usage_monitor":{}}));
    }

    #[test]
    fn a_concrete_question_knows_its_template_and_stores_under_its_tool() {
        let questions = expand(
            &super::super::catalog().unwrap().questions,
            &json!({"selected_hosts":["codex"]}),
        );
        let weekly = questions
            .iter()
            .find(|q| q.id == "usage-host-weekly-threshold-codex")
            .unwrap();
        let mut answers = json!({"usage_monitor":{}});
        prepare(&mut answers, weekly);
        assert_eq!(answers["usage_monitor"]["tools"]["codex"], json!({}));
        assert_eq!(instance(&weekly.id), Some((WEEKLY_THRESHOLD, "codex")));
        assert_eq!(instance("usage-host-desktop-stop-codex"), None);
        assert_eq!(instance("usage-threshold"), None);
        assert!(weekly.prompt.en.contains("Codex"));
    }
}
