//! The settings every connected computer of the user shares (OV170-283).
//!
//! `SHARED` names each setting that travels, and nothing else is ever read for sending. `OWN`
//! names every other one with the reason it stays, and a test fails for a setting in neither.
//!
//! The settings are one document at a reserved path of the cloud copy. A sync only compares and
//! sends. A value from another computer changes nothing here before the user agreed to it.

use super::auto;
use super::job::{question, Choice, Job, Stop};
use super::store::{pull_all, CloudStore, PushOutcome};
use super::sync_run::SyncReport;
use crate::user_setup::shared_settings::{accepts_settings, installed_settings, setting_text};
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use hive_core::preferences::{PreferenceDecision, PreferenceScope};
use hive_core::sha256_digest;
use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::bundle_store::cloud_questions::{
    CloudAnswer, CloudQuestion, CloudQuestionKind, CloudQuestionSide,
};
use hive_wiki::cloud_sync::CloudItem;
use hive_wiki::collection::USER_ROOT_COLLECTION_ID;
use hive_wiki::{check_no_likely_credentials, WikiError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The reserved path. `cloud_apply` never sees it: `receive` takes it out first.
pub(super) const PATH: &str = ".hive/portable/settings.json";
/// Raise it when a setting changes its meaning or gains a part. A new setting needs no raise.
const FORMAT: u32 = 1;
const MAX_BYTES: usize = 256 * 1024;
const MAX_SHOWN_CHARS: usize = 200;
const HOST: &str = "{host}";
/// Tells the question about a setting from one about knowledge.
const QUESTION: &str = "setting-";
const BOT_TOKEN: &str = "HIVE_DISCORD_BOT_TOKEN";

/// One value of a setting: its place in the user setup and its name in Korean and English.
type Part = (&'static str, &'static str, &'static str);

/// Values that only make sense together count as one setting.
struct Rule {
    /// Names the setting in the document and in commands.
    key: &'static str,
    ko: &'static str,
    en: &'static str,
    parts: &'static [Part],
}

const SHARED: &[Rule] = &[
    Rule {
        key: "interface_language",
        ko: "화면 언어",
        en: "Interface language",
        parts: &[("/interface_language", "", "")],
    },
    Rule {
        key: "wiki.language",
        ko: "지식 언어",
        en: "Knowledge language",
        parts: &[("/wiki/language", "", "")],
    },
    Rule {
        key: "profile",
        ko: "사용자 소개",
        en: "About you",
        parts: &[
            ("/profile/contexts", "하는 일", "work"),
            ("/profile/description", "설명", "description"),
        ],
    },
    Rule {
        key: "persona",
        ko: "말투",
        en: "Persona",
        parts: &[
            ("/persona/id", "종류", "kind"),
            ("/persona/custom_description", "설명", "description"),
        ],
    },
    Rule {
        key: "work_style",
        ko: "작업 방식",
        en: "Work style",
        parts: &[("/work_style", "", "")],
    },
    Rule {
        key: "skills",
        ko: "사용할 Skill",
        en: "Skills",
        parts: &[
            ("/skills/mode", "방식", "mode"),
            ("/skills/selected", "고른 Skill", "chosen"),
        ],
    },
    Rule {
        key: "update_check",
        ko: "하루 한 번 갱신 확인",
        en: "Daily update check",
        parts: &[("/update_check/enabled", "", "")],
    },
    Rule {
        key: "judge_invocation",
        ko: "별도 검토 시작 방식",
        en: "When a separate review starts",
        parts: &[("/judge_invocation", "", "")],
    },
    Rule {
        key: "ai_coauthor",
        ko: "커밋의 AI 공동 작성자 표시",
        en: "AI co-author in commits",
        parts: &[("/ai_coauthor", "", "")],
    },
    Rule {
        key: "browser.target",
        ko: "미리 보기를 여는 브라우저",
        en: "Browser for previews",
        parts: &[("/browser/target", "", "")],
    },
    Rule {
        key: "browser.reuse_active_tab",
        ko: "브라우저 탭 다시 쓰기",
        en: "Reuse of a browser tab",
        parts: &[("/browser/reuse_active_tab", "", "")],
    },
    Rule {
        key: "design",
        ko: "디자인 자료 묶음",
        en: "Design sources",
        parts: &[("/design/bundle", "", "")],
    },
    Rule {
        key: "usage_monitor.threshold",
        ko: "사용량 모니터 잔여량 기준",
        en: "Usage monitor threshold",
        parts: &[("/usage_monitor/threshold_remaining_percent", "", "")],
    },
    Rule {
        key: "usage_monitor.auto",
        ko: "사용량 모니터 자동 계산 기준",
        en: "Usage monitor automatic thresholds",
        parts: &[
            (
                "/usage_monitor/auto/pace_margin",
                "속도 여유",
                "pace margin",
            ),
            (
                "/usage_monitor/auto/large_task_floor",
                "큰 작업 기준",
                "large task floor",
            ),
            (
                "/usage_monitor/auto/reset_soon_minutes",
                "곧 초기화로 보는 시간(분)",
                "minutes before a reset",
            ),
            (
                "/usage_monitor/auto/weekly_floor_percent",
                "주간 잔여량 기준",
                "weekly floor",
            ),
        ],
    },
    Rule {
        key: "usage_monitor.reminder",
        ko: "마무리 알림 기준",
        en: "Wrap-up reminder thresholds",
        parts: &[
            (
                "/usage_monitor/wrap_up_reminder/slow_down_remaining_percent",
                "속도 줄이기",
                "slow down",
            ),
            (
                "/usage_monitor/wrap_up_reminder/wrap_up_remaining_percent",
                "마무리",
                "wrap up",
            ),
        ],
    },
    Rule {
        key: "usage_monitor.tools.{host}",
        ko: "{host} 잔여량 기준",
        en: "{host} usage thresholds",
        parts: &[
            (
                "/usage_monitor/tools/{host}/five_hour_remaining_percent",
                "5시간",
                "5-hour",
            ),
            (
                "/usage_monitor/tools/{host}/weekly_remaining_percent",
                "주간",
                "weekly",
            ),
            (
                "/usage_monitor/tools/{host}/auto/pace_margin",
                "속도 여유",
                "pace margin",
            ),
            (
                "/usage_monitor/tools/{host}/auto/large_task_floor",
                "큰 작업 기준",
                "large task floor",
            ),
            (
                "/usage_monitor/tools/{host}/auto/reset_soon_minutes",
                "곧 초기화로 보는 시간(분)",
                "minutes before a reset",
            ),
            (
                "/usage_monitor/tools/{host}/auto/weekly_floor_percent",
                "자동 계산의 주간 기준",
                "automatic weekly floor",
            ),
        ],
    },
    Rule {
        key: "usage_monitor.host_windows.{host}",
        ko: "{host} 이전 형식의 잔여량 기준",
        en: "{host} usage thresholds in the older form",
        parts: &[
            (
                "/usage_monitor/host_windows/{host}/five_hour_limit",
                "5시간 한도 있음",
                "has a 5-hour limit",
            ),
            (
                "/usage_monitor/host_windows/{host}/windows",
                "확인하는 한도",
                "checked limits",
            ),
            (
                "/usage_monitor/host_windows/{host}/five_hour_threshold_remaining_percent",
                "5시간",
                "5-hour",
            ),
            (
                "/usage_monitor/host_windows/{host}/weekly_threshold_remaining_percent",
                "주간",
                "weekly",
            ),
        ],
    },
    Rule {
        key: "usage_monitor.discord",
        ko: "Discord 채널 연결",
        en: "Discord channels",
        parts: &[
            ("/usage_monitor/discord/enabled", "사용", "on"),
            ("/usage_monitor/discord/layout", "나누기", "layout"),
            (
                "/usage_monitor/discord/default_channel_id",
                "기본 채널",
                "default channel",
            ),
            (
                "/usage_monitor/discord/category_channels",
                "종류별 채널",
                "channels by kind",
            ),
        ],
    },
];

/// Settings that never leave this computer, each with the reason. `*` stands for a host.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) const OWN: &[(&str, &str)] = &[
    ("/schema_version", "the format of the file"),
    (
        "/preference_decisions",
        "only the records of shared settings travel, with the setting",
    ),
    ("/selected_hosts", "the apps on this computer"),
    ("/available_providers", "the sign-ins on this computer"),
    ("/host_updates/never_ask", "the apps on this computer"),
    ("/browser/detected_default", "read from this computer"),
    ("/backup/mode", "a folder of this computer"),
    ("/backup/location", "a folder of this computer"),
    ("/worker_limit/mode", "the speed of this computer"),
    ("/worker_limit/count", "the speed of this computer"),
    ("/wiki/enabled", "sync itself needs it on"),
    ("/wiki/backend", "sync itself needs it"),
    ("/wiki/cloud/provider", "the connection of this computer"),
    ("/wiki/cloud/target", "the connection of this computer"),
    ("/usage_monitor/enabled", "a switch, no threshold"),
    ("/usage_monitor/monitor_enabled", "a switch, no threshold"),
    ("/usage_monitor/warnings_enabled", "a switch, no threshold"),
    ("/usage_monitor/advice_enabled", "a switch, no threshold"),
    (
        "/usage_monitor/automatic_limit_enabled",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/quota_reset_enabled",
        "a switch, no threshold",
    ),
    ("/usage_monitor/popup_enabled", "windows on this computer"),
    (
        "/usage_monitor/codexbar_fallback_enabled",
        "consent to a program on this computer",
    ),
    (
        "/usage_monitor/preflight/threshold_enabled",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/preflight/reset_enabled",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/preflight/zero_quota_enabled",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/preflight/observation_failure",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/midway/enabled",
        "consent to a background program on this computer",
    ),
    (
        "/usage_monitor/midway/threshold_enabled",
        "part of the background program",
    ),
    (
        "/usage_monitor/midway/reset_enabled",
        "part of the background program",
    ),
    (
        "/usage_monitor/midway/zero_quota_enabled",
        "part of the background program",
    ),
    (
        "/usage_monitor/midway/observation_failure",
        "part of the background program",
    ),
    (
        "/usage_monitor/project_overrides",
        "the projects on this computer",
    ),
    (
        "/usage_monitor/relayed_max_slots",
        "workers, like worker_limit",
    ),
    (
        "/usage_monitor/structural_exception_hours",
        "a duration, no threshold",
    ),
    (
        "/usage_monitor/auto/unknown_pace_slots",
        "workers, like worker_limit",
    ),
    (
        "/usage_monitor/auto/max_slots",
        "workers, like worker_limit",
    ),
    (
        "/usage_monitor/tools/*/auto/unknown_pace_slots",
        "workers, like worker_limit",
    ),
    (
        "/usage_monitor/tools/*/auto/max_slots",
        "workers, like worker_limit",
    ),
    (
        "/usage_monitor/wrap_up_reminder/early_enabled",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/wrap_up_reminder/paid_enabled",
        "a switch, no threshold",
    ),
    (
        "/usage_monitor/wrap_up_reminder/apps",
        "the apps on this computer",
    ),
    (
        "/usage_monitor/discord/request_privacy",
        "what this computer tells, not where",
    ),
    (
        "/usage_monitor/discord/message_fields",
        "what this computer tells, not where",
    ),
    (
        "/usage_monitor/discord/allowed_user_ids",
        "who may answer this computer",
    ),
    (
        "/usage_monitor/discord/no_reply_mode",
        "how this computer goes on",
    ),
    (
        "/usage_monitor/discord/decision_wait_seconds",
        "how this computer goes on",
    ),
    (
        "/usage_monitor/discord/dashboard",
        "the workers of this computer",
    ),
    (
        "/usage_monitor/discord/dashboard_min_interval_seconds",
        "the workers of this computer",
    ),
];

/// A user setup is only valid without these while Discord is off.
const NEEDS_DISCORD: [&str; 5] = [
    "/usage_monitor/discord/allowed_user_ids",
    "/usage_monitor/discord/no_reply_mode",
    "/usage_monitor/discord/decision_wait_seconds",
    "/usage_monitor/discord/dashboard",
    "/usage_monitor/discord/dashboard_min_interval_seconds",
];

/// Value by its place in the user setup. A missing place is a value that is not set.
type Values = BTreeMap<String, Value>;

/// One setting as it travels.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Shared {
    values: Values,
    /// The records of the user's answers, so another computer does not ask again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    decisions: Values,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Document {
    schema_version: u32,
    /// By key. One this Hive does not know stays as it is.
    #[serde(default)]
    settings: BTreeMap<String, Shared>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            schema_version: FORMAT,
            settings: BTreeMap::new(),
        }
    }
}

/// What this computer remembers about the shared settings of one database.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct SettingsState {
    /// Cloud version of `content`; zero while the cloud has none.
    version: u64,
    /// As received, so a later Hive can read what this one cannot.
    #[serde(default)]
    content: Option<String>,
    /// What this computer and the cloud last agreed on.
    #[serde(default)]
    base: BTreeMap<String, Values>,
    /// Settings that follow only this computer.
    #[serde(default)]
    pub(super) kept: BTreeSet<String>,
    /// The cloud refused the version above: read everything again.
    #[serde(default)]
    pub(super) reread: bool,
    #[serde(default)]
    undo: Option<Undo>,
}

/// The last change from another computer, to take it back.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Undo {
    before: BTreeMap<String, Shared>,
    applied: BTreeMap<String, Values>,
}

/// One setting of this computer: a rule with its host filled in.
#[derive(Clone, Debug)]
struct Setting {
    key: String,
    ko: String,
    en: String,
    parts: Vec<(String, &'static str, &'static str)>,
}

impl Setting {
    fn name(&self, ko: bool) -> &str {
        if ko {
            &self.ko
        } else {
            &self.en
        }
    }

    fn read(&self, settings: &Value) -> Values {
        self.parts
            .iter()
            .filter_map(|(at, ..)| Some((at.clone(), settings.pointer(at)?.clone())))
            .filter(|(_, value)| !value.is_null())
            .collect()
    }

    /// Whether the record of an answer about `at` belongs to this setting and to no other.
    fn owns_record(&self, at: &str) -> bool {
        // The only question that sets every part of a setting at once.
        (self.key == "skills" && at == "/skills")
            || self.parts.iter().any(|(part, ..)| {
                at.strip_prefix(part.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    }

    fn read_shared(&self, settings: &Value) -> Shared {
        let records = settings["preference_decisions"].as_object();
        Shared {
            values: self.read(settings),
            decisions: records
                .into_iter()
                .flatten()
                .filter(|(at, _)| self.owns_record(at))
                .map(|(at, record)| (at.clone(), record.clone()))
                .collect(),
        }
    }

    /// `settings` with this setting replaced.
    fn write(&self, settings: &Value, shared: &Shared) -> Value {
        let mut changed = settings.clone();
        for (at, ..) in &self.parts {
            if !shared.values.contains_key(at) {
                remove(&mut changed, at);
            }
        }
        for (at, value) in &shared.values {
            set(&mut changed, at, value.clone());
        }
        if changed.pointer("/usage_monitor/discord/enabled") == Some(&json!(false)) {
            for at in NEEDS_DISCORD {
                remove(&mut changed, at);
            }
        }
        let mut records = changed["preference_decisions"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        records.retain(|at, _| !self.owns_record(at));
        for (at, record) in &shared.decisions {
            let fits =
                serde_json::from_value::<PreferenceDecision>(record.clone()).is_ok_and(|known| {
                    let value = changed.pointer(at).unwrap_or(&Value::Null);
                    known.scope == PreferenceScope::User
                        && known.matches_declaration(value).unwrap_or(false)
                });
            if fits && self.owns_record(at) {
                records.insert(at.clone(), record.clone());
            }
        }
        changed["preference_decisions"] = Value::Object(records);
        changed
    }

    /// Whether this Hive can use what another computer sent. Its places come from the network, so
    /// anything outside this setting is refused.
    fn accepts(&self, settings: &Value, shared: &Shared) -> bool {
        !shared.values.is_empty()
            && shared
                .values
                .keys()
                .all(|at| self.parts.iter().any(|(part, ..)| part == at))
            && !is_private(&shared.values)
            && accepts_settings(&self.write(settings, shared))
    }

    /// The values that differ between two sides, as people read them.
    fn show(&self, values: &Values, other: &Values, ko: bool) -> String {
        let shown = self
            .parts
            .iter()
            .filter(|(at, ..)| values.get(at) != other.get(at))
            .map(|(at, part_ko, part_en)| {
                let value = values.get(at).map_or_else(
                    || if ko { "정하지 않음" } else { "not set" }.to_owned(),
                    |value| plain(at, value, ko),
                );
                let part = if ko { part_ko } else { part_en };
                if part.is_empty() {
                    value
                } else {
                    format!("{part} {value}")
                }
            })
            .collect::<Vec<_>>();
        shown.join(", ")
    }
}

fn plain(at: &str, value: &Value, ko: bool) -> String {
    let text = match value.as_object() {
        Some(entries) if entries.is_empty() => if ko { "없음" } else { "none" }.to_owned(),
        Some(entries) => entries
            .iter()
            .map(|(name, value)| format!("{name}={}", plain("", value, ko)))
            .collect::<Vec<_>>()
            .join(", "),
        None if at.ends_with("_percent") => format!("{value}%"),
        None => setting_text(at, value, ko),
    };
    let mut short: String = text
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_SHOWN_CHARS)
        .collect();
    if text.chars().count() > MAX_SHOWN_CHARS {
        short.push('…');
    }
    short
}

fn set(target: &mut Value, at: &str, value: Value) {
    let mut place = target;
    for name in at.split('/').skip(1) {
        if !place.is_object() {
            *place = Value::Object(Map::new());
        }
        place = place
            .as_object_mut()
            .expect("an object since the line above")
            .entry(name)
            .or_insert(Value::Null);
    }
    *place = value;
}

/// Remove one place, and the groups it leaves empty.
fn remove(target: &mut Value, at: &str) {
    let Some((group, name)) = at.rsplit_once('/') else {
        return;
    };
    let Some(entries) = target.pointer_mut(group).and_then(Value::as_object_mut) else {
        return;
    };
    if entries.remove(name).is_some() && entries.is_empty() && !group.is_empty() {
        remove(target, group);
    }
}

/// Text the user typed can hold a password or a folder of this computer.
fn is_private(values: &Values) -> bool {
    fn texts<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
        match value {
            Value::String(text) => found.push(text),
            Value::Array(list) => list.iter().for_each(|value| texts(value, found)),
            Value::Object(map) => map.values().for_each(|value| texts(value, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for value in values.values() {
        texts(value, &mut found);
    }
    found
        .iter()
        .any(|text| check_no_likely_credentials(text.as_bytes()).is_err() || names_a_folder(text))
}

/// `C:\x`, `C:/x`, `\\server`, `~/x` or `/one/two` anywhere in the text. A web address is none.
fn names_a_folder(text: &str) -> bool {
    let bytes = text.as_bytes();
    let starts = |index: usize| {
        index == 0
            || !(bytes[index - 1].is_ascii_alphanumeric() || b"/:.".contains(&bytes[index - 1]))
    };
    let named = |index: usize| {
        bytes
            .get(index)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte >= 0x80 || *byte == b'.')
    };
    (0..bytes.len()).any(|index| {
        let rest = &bytes[index..];
        match rest {
            [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic() => {
                index == 0 || !bytes[index - 1].is_ascii_alphanumeric()
            }
            [b'\\', b'\\', ..] => named(index + 2),
            [b'~', b'/' | b'\\', ..] => starts(index),
            [b'/', ..] if starts(index) && named(index + 1) => rest[1..]
                .iter()
                .take_while(|byte| !byte.is_ascii_whitespace())
                .any(|byte| *byte == b'/'),
            _ => false,
        }
    })
}

/// Every shared setting that applies here. A setting of one app counts only where the user
/// selected that app, so computers with different apps never take values from each other.
fn all(settings: &Value) -> Vec<Setting> {
    let hosts: Vec<&str> = settings["selected_hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let label = |host: &str| match host {
        "claude" => "Claude Code",
        "codex" => "Codex",
        _ => "Antigravity",
    };
    let fill = |rule: &Rule, host: &str| Setting {
        key: rule.key.replace(HOST, host),
        ko: rule.ko.replace(HOST, label(host)),
        en: rule.en.replace(HOST, label(host)),
        parts: rule
            .parts
            .iter()
            .map(|(at, ko, en)| (at.replace(HOST, host), *ko, *en))
            .collect(),
    };
    SHARED
        .iter()
        .flat_map(|rule| {
            if rule.key.contains(HOST) {
                hosts.iter().map(|host| fill(rule, host)).collect()
            } else {
                vec![fill(rule, "")]
            }
        })
        .collect()
}

/// A setting whose value in the cloud waits for the user.
struct Open {
    setting: Setting,
    here: Values,
    cloud: Shared,
    /// Changed here too since both sides last agreed.
    both: bool,
}

impl Open {
    fn id(&self) -> String {
        let sides = json!([self.setting.key, self.here, self.cloud.values]).to_string();
        let digest = sha256_digest(sides.as_bytes());
        format!("{QUESTION}{}", &digest["sha256:".len()..][..16])
    }
}

#[derive(Default)]
struct Compared {
    open: Vec<Open>,
    send: BTreeMap<String, Shared>,
    agreed: BTreeMap<String, Values>,
    /// Kept back because of a password or folder in the text.
    private: Vec<Setting>,
    /// Values this Hive cannot use.
    refused: Vec<Setting>,
}

fn compare(settings: &Value, state: &SettingsState, document: &Document) -> Compared {
    let mut result = Compared::default();
    for setting in all(settings) {
        if state.kept.contains(&setting.key) {
            continue;
        }
        let here = setting.read(settings);
        if is_private(&here) {
            result.private.push(setting);
            continue;
        }
        let Some(cloud) = document.settings.get(&setting.key) else {
            if !here.is_empty() {
                let shared = setting.read_shared(settings);
                result.send.insert(setting.key, shared);
            }
            continue;
        };
        if cloud.values == here {
            result.agreed.insert(setting.key, here);
            continue;
        }
        let base = state.base.get(&setting.key);
        if base == Some(&cloud.values) {
            // Only this computer changed it. A value taken away here stays elsewhere.
            if !here.is_empty() {
                let shared = setting.read_shared(settings);
                result.send.insert(setting.key, shared);
            }
        } else if setting.accepts(settings, cloud) {
            result.open.push(Open {
                both: base.is_some_and(|base| *base != here),
                here,
                cloud: cloud.clone(),
                setting,
            });
        } else {
            result.refused.push(setting);
        }
    }
    result
}

impl SettingsState {
    /// `None`: a newer Hive wrote it, or it is damaged.
    fn document(&self) -> Option<Document> {
        let Some(content) = &self.content else {
            return Some(Document::default());
        };
        let value: Value = serde_json::from_str(content).ok()?;
        if value["schema_version"] != json!(FORMAT) {
            return None;
        }
        serde_json::from_value(value).ok()
    }

    /// Whether the cloud copy holds a value of this setting, from this or another computer.
    pub(super) fn holds(&self, key: &str) -> bool {
        self.document()
            .is_some_and(|document| document.settings.contains_key(key))
    }

    /// Take the document out of what the cloud sent. Returns its version when there was one.
    pub(super) fn receive(&mut self, pulled: &mut Vec<CloudItem>) -> Option<u64> {
        self.reread = false;
        let mut found = None;
        pulled.retain(|item| {
            if item.path != PATH {
                return true;
            }
            found = found.max(Some(item.version));
            if item.version >= self.version {
                self.version = item.version;
                let sound = item.content.len() <= MAX_BYTES
                    && sha256_digest(item.content.as_bytes()) == item.sha256;
                // Unreadable text is never replaced by the values of this computer.
                self.content = (!item.deleted).then(|| {
                    if sound {
                        item.content.clone()
                    } else {
                        String::new()
                    }
                });
            }
            false
        });
        found
    }
}

/// Compare after the knowledge went through, and send what changed only here. Trouble with the
/// settings never makes the sync of the knowledge fail.
pub(super) fn exchange(
    job: &Job<'_>,
    store: &mut dyn CloudStore,
    cloud: &CloudWikiPreferences,
    mut state: SettingsState,
    may_send: bool,
    report: &mut SyncReport,
) -> Result<(), WikiError> {
    let settings = match installed_settings(job.user_root) {
        Ok(settings) => settings,
        Err(error) => {
            let text = job.say(
                "이 컴퓨터의 Hive 설정을 읽지 못해 설정은 맞추지 않았습니다. 지식은 맞췄습니다.",
                "Hive could not read the settings of this computer, so only the knowledge was synced.",
            );
            note(
                report,
                "hive.cloud-settings-problem",
                format!("{text} ({error})"),
            );
            return job.records.save_settings(cloud, &state);
        }
    };
    // The second round is for another computer that sent its settings in between.
    for round in 0..2 {
        let Some(mut document) = state.document() else {
            let text = job.say(
                "다른 컴퓨터의 새 Hive가 저장한 설정 형식이라 이 Hive는 설정을 건너뜁니다. 지식은 계속 맞춥니다. 설정도 맞추려면 `hive update`로 갱신하세요.",
                "A newer Hive on another computer saved the settings in a form this Hive cannot read, so it skips them. Knowledge keeps syncing. Update with `hive update` to share settings too.",
            );
            note(report, "hive.cloud-settings-newer", text.to_owned());
            break;
        };
        let compared = compare(&settings, &state, &document);
        state.base.extend(compared.agreed);
        if round == 0 {
            note_skipped(job, report, &compared.private, &compared.refused);
        }
        if compared.send.is_empty() || !may_send {
            break;
        }
        let sent = compared.send;
        document.settings.extend(
            sent.iter()
                .map(|(key, shared)| (key.clone(), shared.clone())),
        );
        let content = serde_json::to_string(&document)
            .map_err(|error| WikiError::Io(format!("cannot write shared settings: {error}")))?;
        let upload = CloudUpload {
            path: PATH.to_owned(),
            collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
            sha256: sha256_digest(content.as_bytes()),
            content: content.clone(),
            base_version: state.version,
            deleted: false,
        };
        match store.push(std::slice::from_ref(&upload)).as_deref() {
            Ok([PushOutcome::Stored(version)]) => {
                state.version = *version;
                state.content = Some(content);
                report.settings_sent = sent.len();
                let values = sent.into_iter().map(|(key, shared)| (key, shared.values));
                state.base.extend(values);
                break;
            }
            Ok([PushOutcome::Conflict]) => {
                let newer = pull_all(store, state.version);
                if newer
                    .map_or(None, |mut items| state.receive(&mut items))
                    .is_none()
                {
                    // Nothing newer explains the refusal, so the saved version is wrong.
                    state.reread = true;
                    break;
                }
            }
            _ => {
                let text = job.say(
                    "설정은 아직 올리지 못했습니다. 다음 동기화 때 Hive가 다시 시도합니다.",
                    "The settings could not be sent yet. Hive tries again at the next sync.",
                );
                report.notices.push(text.to_owned());
                break;
            }
        }
    }
    job.records.save_settings(cloud, &state)
}

fn note(report: &mut SyncReport, code: &'static str, text: String) {
    report.problems.push((code, text.clone()));
    report.notices.push(text);
}

fn note_skipped(job: &Job<'_>, report: &mut SyncReport, private: &[Setting], refused: &[Setting]) {
    let ko = job.language == InterfaceLanguage::Ko;
    let names = |settings: &[Setting]| {
        let names: Vec<_> = settings.iter().map(|setting| setting.name(ko)).collect();
        names.join(", ")
    };
    if !private.is_empty() {
        let names = names(private);
        note(
            report,
            "hive.cloud-settings-private",
            if ko {
                format!("비밀번호처럼 보이는 글이나 이 컴퓨터의 폴더 위치가 들어 있어 맞추지 않은 설정: {names}")
            } else {
                format!("Settings that stay here because they hold text like a password or a folder of this computer: {names}")
            },
        );
    }
    if !refused.is_empty() {
        let names = names(refused);
        note(
            report,
            "hive.cloud-settings-unusable",
            if ko {
                format!("다른 컴퓨터의 값을 이 컴퓨터에서 쓸 수 없어 건너뛴 설정: {names}. `hive update`로 갱신하면 쓸 수 있을지도 모릅니다.")
            } else {
                format!("Settings skipped because this computer cannot use the value of another one: {names}. Updating with `hive update` may help.")
            },
        );
    }
}

/// What waits for the user, compared without a connection.
struct Present {
    settings: Value,
    state: SettingsState,
    open: Vec<Open>,
}

fn present(job: &Job<'_>, cloud: &CloudWikiPreferences) -> Result<Present, WikiError> {
    let state = job.records.settings(cloud).unwrap_or_default();
    let settings = installed_settings(job.user_root).map_err(WikiError::InvalidInput)?;
    let document = state.document().unwrap_or_default();
    let open = if state.version == 0 {
        Vec::new()
    } else {
        compare(&settings, &state, &document).open
    };
    Ok(Present {
        settings,
        state,
        open,
    })
}

/// The settings another computer changed and this one did not.
pub(super) struct Offer {
    /// Changes with every value, so an answer never fits another list.
    pub(super) id: String,
    pub(super) count: usize,
}

fn offer_of(open: &[Open]) -> Option<Offer> {
    let ids: Vec<_> = open
        .iter()
        .filter(|open| !open.both)
        .map(Open::id)
        .collect();
    (!ids.is_empty()).then(|| Offer {
        id: sha256_digest(ids.join(",").as_bytes())["sha256:".len()..][..16].to_owned(),
        count: ids.len(),
    })
}

/// The open questions for the notes of the automatic sync: changed elsewhere, then changed on
/// both sides.
pub(super) fn waiting(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
) -> (Option<Offer>, Vec<CloudQuestion>) {
    // Settings that cannot be read must not hide the questions about knowledge.
    let Ok(present) = present(job, cloud) else {
        return (None, Vec::new());
    };
    let ko = job.language == InterfaceLanguage::Ko;
    let questions = present
        .open
        .iter()
        .filter(|open| open.both)
        .map(|open| CloudQuestion {
            id: open.id(),
            kind: CloudQuestionKind::BothChanged,
            name: open.setting.name(ko).to_owned(),
            here: side(open.setting.show(&open.here, &open.cloud.values, ko)),
            cloud: side(open.setting.show(&open.cloud.values, &open.here, ko)),
            answers: vec![CloudAnswer::ThisComputer, CloudAnswer::Cloud],
            paths: Vec::new(),
        })
        .collect();
    (offer_of(&present.open), questions)
}

fn side(text: String) -> CloudQuestionSide {
    CloudQuestionSide {
        text: Some(text),
        ..CloudQuestionSide::default()
    }
}

/// Carry out the answer about a setting both sides changed. `None`: there is no such question.
pub(super) fn settle(
    job: &mut Job<'_>,
    cloud: &CloudWikiPreferences,
    id: &str,
    answer: CloudAnswer,
) -> Result<Option<Done>, Stop> {
    if !id.starts_with(QUESTION) {
        return Ok(None);
    }
    let mut present = present(job, cloud)?;
    let found = present
        .open
        .iter()
        .position(|open| open.both && open.id() == id);
    let Some(found) = found else {
        return Ok(None);
    };
    let open = present.open.swap_remove(found);
    let ko = job.language == InterfaceLanguage::Ko;
    let names = vec![open.setting.name(ko).to_owned()];
    match answer {
        CloudAnswer::ThisComputer => {
            // From now on it counts as changed only here, so the next sync sends it.
            let values = open.cloud.values;
            present.state.base.insert(open.setting.key, values);
            job.records.save_settings(cloud, &present.state)?;
            Ok(Some(Done {
                names,
                ..Done::default()
            }))
        }
        CloudAnswer::Cloud => {
            present.open = vec![open];
            take(job, cloud, present).map(Some)
        }
        CloudAnswer::Both => {
            Err(WikiError::InvalidInput("a setting has one value".to_owned()).into())
        }
    }
}

/// What a command did with the settings of this computer.
#[derive(Default)]
pub(super) struct Done {
    /// Names of the settings, as people read them.
    pub(super) names: Vec<String>,
    pub(super) changed_paths: Vec<String>,
    pub(super) backup: Option<String>,
    /// What the user still has to do or know.
    pub(super) notices: Vec<String>,
}

/// Write settings through the ordinary setup, which backs up, checks and rolls back.
fn write(
    job: &mut Job<'_>,
    settings: &Value,
    changes: &[(Setting, Shared)],
) -> Result<(Done, Value), Stop> {
    let ko = job.language == InterfaceLanguage::Ko;
    let mut after = settings.clone();
    for (setting, shared) in changes {
        after = setting.write(&after, shared);
    }
    let applied = job
        .world
        .apply_settings(job.user_root, settings, &after)
        .map_err(|error| {
            let text = job.say(
                "설정을 적용하지 못했습니다. 이 컴퓨터의 설정은 그대로입니다.",
                "The settings could not be applied. The settings of this computer stay as they were.",
            );
            Stop::Failed {
                code: "hive.cloud-settings-not-applied",
                text: format!("{text} ({error})"),
            }
        })?;
    let mut done = Done {
        names: changes
            .iter()
            .map(|(setting, _)| setting.name(ko).to_owned())
            .collect(),
        changed_paths: applied.changed_paths,
        backup: Some(applied.backup),
        notices: Vec::new(),
    };
    for (host, reason) in applied.unverified {
        let host = host.as_str();
        done.notices.push(if ko {
            format!("{host}에는 아직 반영하지 못했습니다({reason}). 앱을 닫고 `hive update`를 실행하면 반영됩니다.")
        } else {
            format!("{host} does not have the change yet ({reason}). Close the app and run `hive update` to finish it.")
        });
    }
    let discord = changes
        .iter()
        .any(|(setting, _)| setting.key == "usage_monitor.discord");
    if discord
        && after.pointer("/usage_monitor/discord/enabled") == Some(&json!(true))
        && !job.world.has_variable(BOT_TOKEN)
    {
        done.notices.push(if ko {
            format!("Discord 알림을 받으려면 이 컴퓨터의 환경 변수 `{BOT_TOKEN}`에 봇 token을 직접 넣어야 합니다. 비밀값이라 Hive는 컴퓨터 사이에 옮기지 않습니다.")
        } else {
            format!("For Discord notices, put the bot token into the environment variable `{BOT_TOKEN}` on this computer yourself. It is a secret, so Hive never moves it between computers.")
        });
    }
    Ok((done, after))
}

/// Use the cloud values of everything in `present.open`, and remember how to take that back.
fn take(job: &mut Job<'_>, cloud: &CloudWikiPreferences, present: Present) -> Result<Done, Stop> {
    let Present {
        settings,
        mut state,
        open,
    } = present;
    let changes: Vec<_> = open
        .into_iter()
        .map(|open| (open.setting, open.cloud))
        .collect();
    let (done, _) = write(job, &settings, &changes)?;
    let mut undo = Undo {
        before: BTreeMap::new(),
        applied: BTreeMap::new(),
    };
    for (setting, shared) in changes {
        let mut before = setting.read_shared(&settings);
        if setting.key == "usage_monitor.discord" {
            // Turning Discord off also took these away.
            let gone = NEEDS_DISCORD
                .iter()
                .filter_map(|at| Some(((*at).to_owned(), settings.pointer(at)?.clone())));
            before.values.extend(gone);
        }
        undo.before.insert(setting.key.clone(), before);
        undo.applied
            .insert(setting.key.clone(), shared.values.clone());
        state.base.insert(setting.key, shared.values);
    }
    state.undo = Some(undo);
    job.records.save_settings(cloud, &state)?;
    Ok(done)
}

/// The answer to the list of differences.
pub(super) enum Request<'a> {
    Show,
    Apply {
        id: &'a str,
        except: Vec<&'a str>,
    },
    /// These follow only this computer from now on.
    Keep(Vec<&'a str>),
    /// These are shared again.
    Share(Vec<&'a str>),
    Undo,
}

pub(super) struct Answer {
    pub(super) code: &'static str,
    pub(super) text: String,
    pub(super) done: Done,
}

pub(super) fn run(
    job: &mut Job<'_>,
    cloud: &CloudWikiPreferences,
    request: Request<'_>,
) -> Result<Answer, Stop> {
    let present = present(job, cloud)?;
    match request {
        Request::Show => show(job, &present),
        Request::Apply { id, except } => apply(job, cloud, present, id, &except),
        Request::Keep(keys) => mark(job, cloud, present, &keys, true),
        Request::Share(keys) => mark(job, cloud, present, &keys, false),
        Request::Undo => undo(job, cloud, present),
    }
}

/// The settings `keys` names. `all` stands for every one of `known`.
fn chosen(keys: &[&str], known: &[Setting]) -> Result<BTreeSet<String>, WikiError> {
    if keys == ["all"] {
        return Ok(known.iter().map(|setting| setting.key.clone()).collect());
    }
    for key in keys {
        if !known.iter().any(|setting| setting.key == *key) {
            let names: Vec<_> = known.iter().map(|setting| setting.key.as_str()).collect();
            return Err(WikiError::InvalidInput(format!(
                "no such setting: {key}; choose from {}",
                names.join(",")
            )));
        }
    }
    Ok(keys.iter().map(|key| (*key).to_owned()).collect())
}

fn show(job: &Job<'_>, present: &Present) -> Result<Answer, Stop> {
    let ko = job.language == InterfaceLanguage::Ko;
    let Some(offer) = offer_of(&present.open) else {
        let mut lines = vec![if present.state.version == 0 {
            job.say(
                "아직 설정을 맞춘 적이 없습니다. `hive knowledge cloud sync`를 실행하면 비교합니다.",
                "The settings were not compared yet. `hive knowledge cloud sync` does it.",
            )
        } else {
            job.say(
                "이 컴퓨터에 적용할 다른 컴퓨터의 설정이 없습니다.",
                "There are no settings of another computer to apply here.",
            )
        }
        .to_owned()];
        lines.extend(kept(job, present));
        return Ok(Answer {
            code: "hive.cloud-settings-same",
            text: lines.join("\n"),
            done: Done::default(),
        });
    };
    let changed: Vec<_> = present.open.iter().filter(|open| !open.both).collect();
    let mut lines = vec![job
        .say(
            "다른 컴퓨터의 Hive 설정을 이 컴퓨터에도 적용할까요? 고르기 전에는 아무것도 바뀌지 않습니다.",
            "Use the Hive settings of your other computer here too? Nothing changes before you choose.",
        )
        .to_owned()];
    for open in &changed {
        let name = open.setting.name(ko);
        let key = &open.setting.key;
        let here = open.setting.show(&open.here, &open.cloud.values, ko);
        let there = open.setting.show(&open.cloud.values, &open.here, ko);
        lines.push(if ko {
            format!("- {name}(`{key}`): 지금 {here} → 바꾸면 {there}")
        } else {
            format!("- {name} (`{key}`): now {here} → then {there}")
        });
    }
    lines.push(
        job.say(
            "적용하기 전에 지금 설정을 백업하고, 적용한 뒤에도 되돌릴 수 있습니다.",
            "Hive backs up the present settings first, and you can take the change back later.",
        )
        .to_owned(),
    );
    let keys: Vec<_> = changed
        .iter()
        .map(|open| open.setting.key.as_str())
        .collect();
    let mut choices = vec![Choice {
        label: job
            .say("모두 적용(권장)", "Apply all of them (recommended)")
            .to_owned(),
        command: Some(job.command("settings", &[("--apply", &offer.id)])),
    }];
    if keys.len() > 1 {
        choices.push(Choice {
            label: job
                .say(
                    "일부는 빼고 적용(뺄 항목을 알려 주세요)",
                    "Apply all but some (say which ones stay)",
                )
                .to_owned(),
            command: Some(job.command(
                "settings",
                &[("--apply", &offer.id), ("--except", "<settings>")],
            )),
        });
    }
    choices.push(Choice {
        label: job
            .say(
                "이 컴퓨터는 지금 설정을 계속 쓰기",
                "Keep the present settings on this computer",
            )
            .to_owned(),
        command: Some(job.command("settings", &[("--keep", &keys.join(","))])),
    });
    choices.push(Choice {
        label: job
            .say(
                "나중에 정하기(지금은 그대로)",
                "Decide later (nothing changes now)",
            )
            .to_owned(),
        command: None,
    });
    let mut stop = question("hive.cloud-settings-question", lines.join("\n"), choices);
    if let Stop::Next { next, .. } = &mut stop {
        next.push_str(" When the user leaves some out, put their names, as shown in backticks and separated by commas, in place of <settings>.");
    }
    Err(stop)
}

/// The line about settings that follow only this computer.
fn kept(job: &Job<'_>, present: &Present) -> Option<String> {
    if present.state.kept.is_empty() {
        return None;
    }
    let ko = job.language == InterfaceLanguage::Ko;
    let names: Vec<_> = all(&present.settings)
        .into_iter()
        .filter(|setting| present.state.kept.contains(&setting.key))
        .map(|setting| format!("{}(`{}`)", setting.name(ko), setting.key))
        .collect();
    let command = job.command("settings", &[("--share", "all")]);
    let names = names.join(", ");
    Some(if ko {
        format!("이 컴퓨터만 따로 쓰는 설정: {names}. 다시 함께 맞추기: `{command}`")
    } else {
        format!(
            "Settings that follow only this computer: {names}. To share them again: `{command}`"
        )
    })
}

fn apply(
    job: &mut Job<'_>,
    cloud: &CloudWikiPreferences,
    mut present: Present,
    id: &str,
    except: &[&str],
) -> Result<Answer, Stop> {
    if offer_of(&present.open).is_none_or(|offer| offer.id != id) {
        return Err(Stop::Failed {
            code: "hive.cloud-settings-changed",
            text: job
                .say(
                    "그 사이에 설정이 바뀌었거나 이미 적용했습니다. 지금 바뀐 것은 없습니다. `hive knowledge cloud settings`로 다시 확인하세요.",
                    "The settings changed since, or they are applied already. Nothing was changed now. Look again with `hive knowledge cloud settings`.",
                )
                .to_owned(),
        });
    }
    present.open.retain(|open| !open.both);
    let known: Vec<_> = present
        .open
        .iter()
        .map(|open| open.setting.clone())
        .collect();
    let except = chosen(except, &known)?;
    present
        .open
        .retain(|open| !except.contains(&open.setting.key));
    if present.open.is_empty() {
        return Err(WikiError::InvalidInput(
            "--except leaves nothing to apply; use --keep".to_owned(),
        )
        .into());
    }
    for key in &except {
        present.state.base.remove(key);
    }
    present.state.kept.extend(except);
    let done = take(job, cloud, present)?;
    let command = job.command("settings", &[("--undo", "yes")]);
    let backup = done.backup.as_deref().unwrap_or_default();
    let text = if job.language == InterfaceLanguage::Ko {
        format!(
            "다른 컴퓨터의 설정을 적용했습니다. 이전 설정의 백업: {backup}\n되돌리기: `{command}`"
        )
    } else {
        format!("The settings of the other computer are in use here. Backup of the earlier ones: {backup}\nTo take it back: `{command}`")
    };
    Ok(Answer {
        code: "hive.cloud-settings-applied",
        text,
        done,
    })
}

fn mark(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    mut present: Present,
    keys: &[&str],
    keep: bool,
) -> Result<Answer, Stop> {
    let known = all(&present.settings);
    let keys = chosen(keys, &known)?;
    let ko = job.language == InterfaceLanguage::Ko;
    let mut names = Vec::new();
    for setting in known.iter().filter(|setting| keys.contains(&setting.key)) {
        let changed = if keep {
            present.state.kept.insert(setting.key.clone())
        } else {
            present.state.kept.remove(&setting.key)
        };
        if changed {
            // Sharing again starts with a question instead of sending over the cloud value.
            present.state.base.remove(&setting.key);
            names.push(setting.name(ko).to_owned());
        }
    }
    job.records.save_settings(cloud, &present.state)?;
    let text = if keep {
        let command = job.command("settings", &[("--share", "all")]);
        if ko {
            format!("고른 설정은 이제 이 컴퓨터만 따로 씁니다. 값은 바뀌지 않았고, 다른 컴퓨터에도 영향이 없습니다. 다시 함께 맞추기: `{command}`")
        } else {
            format!("The chosen settings now follow only this computer. Their values did not change, and other computers are not affected. To share them again: `{command}`")
        }
    } else {
        job.say(
            "고른 설정을 다시 함께 맞춥니다. 클라우드의 값이 다르면 적용하기 전에 먼저 묻습니다.",
            "The chosen settings are shared again. When the cloud has another value, Hive asks before it applies it.",
        )
        .to_owned()
    };
    Ok(Answer {
        code: if keep {
            "hive.cloud-settings-kept"
        } else {
            "hive.cloud-settings-shared"
        },
        text,
        done: Done {
            names,
            ..Done::default()
        },
    })
}

/// Put the earlier values back on this computer. They then follow only this computer, because
/// sending them would undo the user's choice on the others.
fn undo(job: &mut Job<'_>, cloud: &CloudWikiPreferences, present: Present) -> Result<Answer, Stop> {
    let Present {
        settings,
        mut state,
        ..
    } = present;
    let Some(last) = state.undo.take() else {
        return Ok(Answer {
            code: "hive.cloud-settings-nothing-to-undo",
            text: job
                .say(
                    "되돌릴 설정 변경이 없습니다. 바뀐 것은 없습니다.",
                    "There is no change of settings to take back. Nothing changed.",
                )
                .to_owned(),
            done: Done::default(),
        });
    };
    let ko = job.language == InterfaceLanguage::Ko;
    let mut left = Vec::new();
    let mut changes = Vec::new();
    for setting in all(&settings) {
        let Some(before) = last.before.get(&setting.key) else {
            continue;
        };
        if Some(&setting.read(&settings)) == last.applied.get(&setting.key) {
            changes.push((setting, before.clone()));
        } else {
            left.push(setting.name(ko).to_owned());
        }
    }
    let mut done = Done::default();
    if !changes.is_empty() {
        done = write(job, &settings, &changes)?.0;
        for (setting, _) in changes {
            state.base.remove(&setting.key);
            state.kept.insert(setting.key);
        }
    }
    job.records.save_settings(cloud, &state)?;
    if !left.is_empty() {
        let names = left.join(", ");
        done.notices.push(if ko {
            format!("그 뒤에 다시 바꾼 설정은 그대로 두었습니다: {names}")
        } else {
            format!("Settings you changed again since then stay as they are: {names}")
        });
    }
    let command = job.command("settings", &[("--share", "all")]);
    let text = if ko {
        format!("이 컴퓨터의 설정을 적용 전으로 되돌렸습니다. 되돌린 설정은 이 컴퓨터만 따로 쓰고, 다른 컴퓨터는 그대로입니다. 다시 함께 맞추기: `{command}`")
    } else {
        format!("The settings of this computer are back to what they were. They now follow only this computer, and the others stay as they are. To share them again: `{command}`")
    };
    Ok(Answer {
        code: "hive.cloud-settings-undone",
        text,
        done,
    })
}

/// Bring the notes for the next session in line with what the command just did.
pub(super) fn note_again(job: &Job<'_>, cloud: &CloudWikiPreferences) -> Result<usize, WikiError> {
    let mut notes = job.records.auto();
    auto::note_questions(job, cloud, &mut notes, &[])?;
    if let Some(news) = &mut notes.settings {
        news.told_on = Some(job.today.clone());
    }
    job.records.save_auto(&notes)?;
    Ok(notes.questions.len())
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
