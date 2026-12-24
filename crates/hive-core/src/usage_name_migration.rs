//! The names the usage monitor had before 0.17.0-test.29, and how stored data leaves them.
//!
//! This is the only current code that knows those names (OV170-255). Readers pass stored data
//! through here first, so the rest of Hive sees only the current names. Values never change: the
//! saved remaining percentages stay the notice threshold and the automatic-work floor, and saved
//! Discord channel IDs stay as they are.
use crate::preferences::{declaration_digest, inheritance_declaration};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::io;
use std::path::Path;

/// The user setup `schema_version` that stores the current names.
pub const USER_SETUP_VERSION: u64 = 3;

/// The description of the Windows task that releases before 0.17.0 registered for the
/// background measurement. Hive still owns such a task and may start, replace or remove it.
pub const FORMER_TASK_DESCRIPTION: &str = "Aigent Hive version-bound Codex usage protection";

const GROUP: (&str, &str) = ("usage_guard", "usage_monitor");
const FIELDS: [(&str, &str); 3] = [
    ("enforcement_enabled", "monitor_enabled"),
    ("quota_reset_guard_enabled", "quota_reset_enabled"),
    // The saved percentage never stops work, so its name no longer says so (OV170-302).
    ("stop_remaining_percent", "threshold_remaining_percent"),
];
const HOST_WINDOW: [(&str, &str); 3] = [
    ("guard", "windows"),
    (
        "five_hour_stop_remaining_percent",
        "five_hour_threshold_remaining_percent",
    ),
    (
        "weekly_stop_remaining_percent",
        "weekly_threshold_remaining_percent",
    ),
];
/// Options of `hive usage threshold`.
const OPTIONS: [(&str, &str); 2] = [
    ("--stop-used-percent", "--threshold-used-percent"),
    ("--stop-remaining-percent", "--threshold-remaining-percent"),
];
const DISCORD_CATEGORY: (&str, &str) = ("usage-guard", "usage-monitor");
const QUESTIONS: [(&str, &str); 2] = [
    ("usage-enforcement", "usage-monitor-enabled"),
    (
        "discord-channel-usage-guard",
        "discord-channel-usage-monitor",
    ),
];
const PROJECT_KEYS: [(&str, &str); 2] = [
    ("usage_guard_enabled", "usage_monitor_enabled"),
    ("discord_guard_enabled", "discord_notice_enabled"),
];
const RUNTIME: (&str, &str) = (".hive/runtime/usage-guard", ".hive/runtime/usage-readings");

/// Rename one key in place. A document that already has the current name keeps both, so the
/// strict reader refuses it instead of one value silently winning.
fn rename(map: &mut Map<String, Value>, (old, new): (&str, &str)) -> bool {
    if map.contains_key(new) {
        return false;
    }
    let Some(value) = map.remove(old) else {
        return false;
    };
    map.insert(new.to_owned(), value);
    true
}

fn current_name<'a>(names: &[(&'a str, &'a str)], name: &'a str) -> &'a str {
    names
        .iter()
        .find_map(|(old, new)| (*old == name).then_some(*new))
        .unwrap_or(name)
}

/// The current name of a stored setup question ID.
#[must_use]
pub fn question_id(id: &str) -> &str {
    current_name(&QUESTIONS, id)
}

/// The current form of a stored settings pointer.
#[must_use]
pub fn settings_pointer(key: &str) -> String {
    // Test builds could store the current group with the older field names.
    let Some(rest) = [GROUP.0, GROUP.1]
        .iter()
        .find_map(|group| key.strip_prefix(&format!("/{group}")))
    else {
        return key.to_owned();
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        return key.to_owned();
    }
    let mut parts = rest.split('/').map(str::to_owned).collect::<Vec<_>>();
    if let Some(field) = parts.get_mut(1) {
        let renamed = current_name(&FIELDS, field).to_owned();
        *field = renamed;
    }
    let group = parts.get(1).cloned().unwrap_or_default();
    if group == "host_windows" {
        if let Some(field) = parts.get_mut(3) {
            let renamed = current_name(&HOST_WINDOW, field).to_owned();
            *field = renamed;
        }
    }
    if group == "discord" && parts.get(3).is_some_and(|part| part == DISCORD_CATEGORY.0) {
        DISCORD_CATEGORY.1.clone_into(&mut parts[3]);
    }
    format!("/{}{}", GROUP.1, parts.join("/"))
}

fn rename_group(group: &mut Map<String, Value>) {
    for field in FIELDS {
        rename(group, field);
    }
    for windows in group
        .get_mut("host_windows")
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(Map::values_mut)
        .filter_map(Value::as_object_mut)
    {
        for field in HOST_WINDOW {
            rename(windows, field);
        }
    }
    if let Some(channels) = group
        .get_mut("discord")
        .and_then(|discord| discord.get_mut("category_channels"))
        .and_then(Value::as_object_mut)
    {
        rename(channels, DISCORD_CATEGORY);
    }
}

/// Bring user setup values, or the answers of an unfinished setup, to the current names.
///
/// Returns whether anything changed. A v2 document becomes v3. A v1 document keeps its version:
/// its older on/off choices need the user's own review (`user_setup::migration`). Choice records
/// move with their setting and still match the value they were made for.
pub fn user_setup(value: &mut Value) -> bool {
    let before = value.clone();
    let Some(document) = value.as_object_mut() else {
        return false;
    };
    rename(document, GROUP);
    // Partial answers can hold old inner names under the current group name.
    if let Some(group) = document.get_mut(GROUP.1).and_then(Value::as_object_mut) {
        rename_group(group);
    }
    if document.get("schema_version") == Some(&Value::from(2)) {
        document.insert("schema_version".to_owned(), USER_SETUP_VERSION.into());
    }
    if let Some(Value::Object(records)) = document.remove("preference_decisions") {
        let current = Value::Object(std::mem::take(document));
        let mut moved = Map::new();
        for (key, mut record) in records {
            let new_key = settings_pointer(&key);
            if let Some(id) = record.get("question_id").and_then(Value::as_str) {
                let id = question_id(id).to_owned();
                record["question_id"] = id.into();
            }
            if let (Some(old), Some(new)) = (before.pointer(&key), current.pointer(&new_key)) {
                if old != new
                    && declaration_digest(old)
                        .is_ok_and(|digest| record["value_digest"] == digest.as_str())
                {
                    if let Ok(digest) = declaration_digest(new) {
                        record["value_digest"] = digest.into();
                    }
                }
            }
            moved.insert(new_key, record);
        }
        let Value::Object(mut current) = current else {
            unreachable!("built from an object above");
        };
        current.insert("preference_decisions".to_owned(), Value::Object(moved));
        *document = current;
    }
    *value != before
}

/// A cheap first look before every ordinary command: whether settings text can hold old names.
#[must_use]
pub fn may_need_rename(text: &str) -> bool {
    text.contains(GROUP.0)
}

/// The current text of a stored v2 user setup file, or `None` when the file stays as it is.
///
/// A v1 file stays as written (ADR-0031); [`user_setup`] still reads it.
///
/// # Errors
/// Returns an error when the file is not YAML or cannot be written as YAML again.
pub fn stored_user_setup(text: &str) -> Result<Option<String>, String> {
    let mut value: Value = serde_yaml::from_str(text)
        .map_err(|error| format!("the user setup is not valid YAML: {error}"))?;
    if value["schema_version"] != 2 {
        return Ok(None);
    }
    user_setup(&mut value);
    serde_yaml::to_string(&value)
        .map(Some)
        .map_err(|error| format!("cannot write the user setup: {error}"))
}

/// Bring the references a project's saved answers keep to user settings to the current names.
///
/// Only a new project setup does this. A sync or upgrade leaves the protected answers file as
/// it is: the reference records where a value came from and is not followed there.
pub fn project_answers(value: &mut Value) {
    let Some(records) = value
        .get_mut("preference_decisions")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for record in records.values_mut() {
        let Some(old) = record["inherited_from"]["key"].as_str().map(str::to_owned) else {
            continue;
        };
        let new = settings_pointer(&old);
        if new == old {
            continue;
        }
        let digest = |key: &str| {
            inheritance_declaration(key).and_then(|reference| declaration_digest(&reference))
        };
        if let (Ok(before), Ok(after)) = (digest(&old), digest(&new)) {
            if record["value_digest"] == before.as_str() {
                record["value_digest"] = after.into();
            }
        }
        record["inherited_from"]["key"] = new.into();
    }
}

/// A project's `harness.toml` text with the current key names; every other byte stays.
#[must_use]
pub fn project_harness(text: &str) -> Cow<'_, str> {
    let renamed = |line: &str| {
        PROJECT_KEYS.iter().find_map(|(old, new)| {
            line.strip_prefix(old)
                .filter(|rest| rest.trim_start().starts_with('='))
                .map(|rest| format!("{new}{rest}"))
        })
    };
    if text.lines().all(|line| renamed(line).is_none()) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.split_inclusive('\n')
            .map(|line| renamed(line).unwrap_or_else(|| line.to_owned()))
            .collect(),
    )
}

/// The current command for an older one, by its first words. Older commands do not run.
#[must_use]
pub fn retired_command(arguments: &[String]) -> Option<(String, String)> {
    let word = |index: usize| arguments.get(index).map_or("", String::as_str);
    match (word(0), word(1)) {
        ("usage-guard", action @ ("status" | "set" | "hook")) => Some((
            format!("hive usage-guard {action}"),
            format!("hive usage monitor {action}"),
        )),
        ("usage-guard", _) => Some(("hive usage-guard".into(), "hive usage monitor".into())),
        ("usage", "enforce") => Some(("hive usage enforce".into(), "hive usage check".into())),
        _ => None,
    }
}

/// The current option for an older one of `hive usage threshold`. The older one does not run.
#[must_use]
pub fn retired_option(arguments: &[String]) -> Option<(&'static str, &'static str)> {
    if arguments.first().map(String::as_str) != Some("usage")
        || arguments.get(1).map(String::as_str) != Some("threshold")
    {
        return None;
    }
    OPTIONS
        .into_iter()
        .find(|(old, _)| arguments.iter().any(|argument| argument == old))
}

/// Move the measurement records under `root` to the current folder. A record that already exists
/// there is newer and wins. Returns whether an older folder was there.
///
/// # Errors
/// Returns the file system error that stopped the move; a later run continues it.
pub fn runtime_folder(root: &Path) -> io::Result<bool> {
    let old = root.join(RUNTIME.0);
    match std::fs::symlink_metadata(&old) {
        Ok(metadata) if metadata.is_dir() => {}
        // A link is not Hive's own folder and stays.
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    move_records(&old, &root.join(RUNTIME.1))?;
    Ok(true)
}

fn move_records(old: &Path, new: &Path) -> io::Result<()> {
    if !new.exists() {
        return std::fs::rename(old, new);
    }
    for entry in std::fs::read_dir(old)? {
        let entry = entry?;
        let target = new.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            move_records(&entry.path(), &target)?;
        } else if target.exists() {
            std::fs::remove_file(entry.path())?;
        } else {
            std::fs::rename(entry.path(), target)?;
        }
    }
    std::fs::remove_dir(old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(value: &Value, question: &str) -> Value {
        json!({"origin": "explicit", "question_id": question,
            "value_digest": declaration_digest(value).unwrap()})
    }

    /// Settings as 0.14.0–0.16.1 and the 0.17.0 test builds wrote them, with every old name.
    fn old_setup() -> Value {
        let windows = json!({"codex": {"five_hour_limit": true, "guard": "both",
            "five_hour_stop_remaining_percent": 12, "weekly_stop_remaining_percent": 34}});
        json!({
            "schema_version": 2,
            "usage_guard": {
                "enforcement_enabled": true, "stop_remaining_percent": 17,
                "project_overrides": {"mine": 40}, "host_windows": windows,
                "tools": {"claude": {"five_hour_remaining_percent": 21,
                    "weekly_remaining_percent": 22}},
                "discord": {"enabled": true, "layout": "split",
                    "default_channel_id": "100000000000000001",
                    "category_channels": {"usage-guard": "100000000000000002",
                        "loop": "100000000000000003"}}
            },
            "preference_decisions": {
                "/usage_guard/enforcement_enabled": record(&json!(true), "usage-enforcement"),
                "/usage_guard/host_windows": record(&windows, "usage-host-windows"),
                "/usage_guard/discord/category_channels/usage-guard":
                    record(&json!("100000000000000002"), "discord-channel-usage-guard"),
                "/wiki/language": record(&json!("ko"), "wiki-language"),
            }
        })
    }

    #[test]
    fn um_5_every_value_and_choice_moves_to_the_current_name() {
        let old = old_setup();
        let mut value = old.clone();
        assert!(user_setup(&mut value));
        assert_eq!(value["schema_version"], 3);
        assert!(value.get("usage_guard").is_none());
        let (before, after) = (&old["usage_guard"], &value["usage_monitor"]);
        assert_eq!(after["monitor_enabled"], true);
        assert_eq!(after["threshold_remaining_percent"], 17);
        for same in ["project_overrides", "tools"] {
            assert_eq!(after[same], before[same], "{same}");
        }
        let windows = &after["host_windows"]["codex"];
        assert_eq!(windows["windows"], "both");
        assert_eq!(windows["five_hour_threshold_remaining_percent"], 12);
        assert_eq!(windows["weekly_threshold_remaining_percent"], 34);
        assert!(!value.to_string().contains("stop_remaining"), "{value}");
        assert_eq!(
            after["discord"]["category_channels"],
            json!({"usage-monitor": "100000000000000002", "loop": "100000000000000003"})
        );
        assert_eq!(after["discord"]["default_channel_id"], "100000000000000001");
        let records = value["preference_decisions"].as_object().unwrap();
        assert_eq!(records.len(), 4);
        for (key, record) in records {
            let Some(current) = value.pointer(key) else {
                assert_eq!(key, "/wiki/language");
                continue;
            };
            assert_eq!(
                record["value_digest"],
                declaration_digest(current).unwrap(),
                "{key}"
            );
        }
        assert_eq!(
            records["/usage_monitor/monitor_enabled"]["question_id"],
            "usage-monitor-enabled"
        );
        assert_eq!(
            records["/usage_monitor/discord/category_channels/usage-monitor"]["question_id"],
            "discord-channel-usage-monitor"
        );
    }

    /// A choice record that did not match its value before must not match after the move.
    #[test]
    fn um_5_a_record_of_another_value_is_not_repaired() {
        let mut value = old_setup();
        value["preference_decisions"]["/usage_guard/host_windows"]["value_digest"] =
            json!("sha256:other");
        user_setup(&mut value);
        assert_eq!(
            value["preference_decisions"]["/usage_monitor/host_windows"]["value_digest"],
            "sha256:other"
        );
    }

    #[test]
    fn um_6_a_second_run_changes_nothing() {
        let mut value = old_setup();
        user_setup(&mut value);
        let once = value.clone();
        assert!(!user_setup(&mut value));
        assert_eq!(value, once);

        let text = serde_yaml::to_string(&old_setup()).unwrap();
        let stored = stored_user_setup(&text).unwrap().unwrap();
        assert_eq!(stored_user_setup(&stored).unwrap(), None);
    }

    #[test]
    fn um_5_a_v1_file_reads_with_current_names_and_stays_as_written() {
        let text = "schema_version: 1\nusage_guard:\n  enabled: true\n  quota_reset_guard_enabled: false\n  stop_remaining_percent: 9\n";
        assert_eq!(stored_user_setup(text).unwrap(), None);
        let mut value: Value = serde_yaml::from_str(text).unwrap();
        assert!(user_setup(&mut value));
        assert_eq!(
            value,
            json!({"schema_version": 1, "usage_monitor": {"enabled": true,
                "quota_reset_enabled": false, "threshold_remaining_percent": 9}})
        );
    }

    #[test]
    fn old_threshold_options_name_the_current_one() {
        let ask = |text: &str| {
            let arguments = text.split(' ').map(str::to_owned).collect::<Vec<_>>();
            retired_option(&arguments).map(|(_, new)| new)
        };
        assert_eq!(
            ask("usage threshold --host claude --window weekly --stop-used-percent 80"),
            Some("--threshold-used-percent")
        );
        assert_eq!(
            ask("usage threshold --stop-remaining-percent 20"),
            Some("--threshold-remaining-percent")
        );
        assert_eq!(ask("usage threshold --threshold-used-percent 80"), None);
        assert_eq!(ask("usage check --stop-used-percent 80"), None);
        assert_eq!(
            settings_pointer("/usage_guard/host_windows/codex/weekly_stop_remaining_percent"),
            "/usage_monitor/host_windows/codex/weekly_threshold_remaining_percent"
        );
        assert_eq!(
            settings_pointer("/usage_monitor/stop_remaining_percent"),
            "/usage_monitor/threshold_remaining_percent"
        );
    }

    #[test]
    fn both_names_at_once_are_left_for_the_strict_reader() {
        let mut value = json!({"usage_guard": {"a": 1}, "usage_monitor": {"a": 2}});
        assert!(!user_setup(&mut value));
        assert_eq!(value["usage_guard"]["a"], 1);
    }

    #[test]
    fn um_5_project_files_keep_every_other_byte_and_the_inherited_choice() {
        let text = "a = 1\r\nusage_guard_enabled = true\r\ndiscord_guard_enabled = false\nusage_guard_enabled_note = \"usage_guard_enabled = x\"\n";
        let current = project_harness(text);
        assert_eq!(
            current,
            "a = 1\r\nusage_monitor_enabled = true\r\ndiscord_notice_enabled = false\nusage_guard_enabled_note = \"usage_guard_enabled = x\"\n"
        );
        assert!(matches!(project_harness(&current), Cow::Borrowed(_)));

        let old = "/usage_guard/stop_remaining_percent";
        let new = "/usage_monitor/threshold_remaining_percent";
        let digest = |key| declaration_digest(&inheritance_declaration(key).unwrap()).unwrap();
        let mut answers = json!({"preference_decisions": {"/usage_stop_remaining_percent":
            {"value_digest": digest(old), "inherited_from": {"scope": "user", "key": old}}}});
        project_answers(&mut answers);
        let record = &answers["preference_decisions"]["/usage_stop_remaining_percent"];
        assert_eq!(record["inherited_from"]["key"], new);
        assert_eq!(record["value_digest"], digest(new));
    }

    #[test]
    fn old_commands_name_the_current_one() {
        let ask = |text: &str| {
            let arguments = text.split(' ').map(str::to_owned).collect::<Vec<_>>();
            retired_command(&arguments).map(|(_, new)| new)
        };
        assert_eq!(
            ask("usage-guard set --tool codex").as_deref(),
            Some("hive usage monitor set")
        );
        assert_eq!(ask("usage-guard").as_deref(), Some("hive usage monitor"));
        assert_eq!(
            ask("usage enforce --target .").as_deref(),
            Some("hive usage check")
        );
        assert_eq!(ask("usage monitor status"), None);
        assert_eq!(ask("usage check"), None);
    }

    #[test]
    fn um_6_measurement_records_move_once_and_a_newer_record_wins() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        assert!(!runtime_folder(root).unwrap());
        write(".hive/runtime/usage-guard/tools/codex.json", "old");
        assert!(runtime_folder(root).unwrap());
        assert_eq!(read(".hive/runtime/usage-readings/tools/codex.json"), "old");
        // An older Hive wrote again afterwards.
        write(".hive/runtime/usage-guard/tools/codex.json", "older");
        write(".hive/runtime/usage-guard/tools/claude.json", "kept");
        assert!(runtime_folder(root).unwrap());
        assert_eq!(read(".hive/runtime/usage-readings/tools/codex.json"), "old");
        assert_eq!(
            read(".hive/runtime/usage-readings/tools/claude.json"),
            "kept"
        );
        assert!(!root.join(".hive/runtime/usage-guard").exists());
        assert!(!runtime_folder(root).unwrap());
    }
}
