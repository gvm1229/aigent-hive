use std::fs;

use hive_hosts::find;
use hive_usage::{notice, read, record};
use serde_json::json;

#[test]
fn claude_limits_come_from_its_status_line() {
    let hive = tempfile::tempdir().unwrap();
    let claude = find("claude").unwrap();
    let input = |five: f64, week: f64| {
        json!({"rate_limits": {
            "five_hour": {"used_percentage": five, "resets_at": 2000},
            "seven_day": {"used_percentage": week, "resets_at": 9000},
        }})
        .to_string()
    };
    let seen = |now| read(hive.path(), &claude, hive.path(), now).unwrap();
    assert!(seen(0).is_empty());
    assert_eq!(
        record(hive.path(), &claude, &input(85.4, 10.0)).unwrap(),
        "5 hours 85%, 7 days 10%"
    );
    assert_eq!(record(hive.path(), &claude, "{}").unwrap(), "");
    assert_eq!(seen(1000).len(), 2);
    let text = notice(&claude, &seen(1000)).unwrap();
    assert!(text.contains("5 hours 85%") && !text.contains("7 days"));
    assert_eq!(seen(3000).len(), 1, "a window that has reset says nothing");
    assert!(notice(&claude, &seen(3000)).is_none());
}

#[test]
fn codex_limits_come_from_the_newest_log_that_has_them() {
    let folder = tempfile::tempdir().unwrap();
    let codex = find("codex").unwrap();
    let day = |name: &str, lines: &[String]| {
        let day = folder.path().join("sessions/2026/12").join(name);
        fs::create_dir_all(&day).unwrap();
        fs::write(day.join("rollout.jsonl"), lines.join("\n")).unwrap();
    };
    let limits = |used: u32| {
        json!({"payload": {"rate_limits": {
            "primary": {"used_percent": used, "resets_at": 2000}, "secondary": null,
        }}})
        .to_string()
    };
    day("01", &[limits(90)]);
    day("02", &[limits(10), limits(20), "{\"cut".to_owned()]);
    day("03", &["{}".to_owned()]);
    let windows = read(folder.path(), &codex, folder.path(), 1000).unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].used, 20.0);
}

#[test]
fn a_codex_limit_is_named_by_its_length_and_not_by_its_place() {
    let codex = find("codex").unwrap();
    let name = |minutes: u64| {
        let limit = json!({"used_percent": 1, "window_minutes": minutes, "resets_at": 2000});
        codex.usage(&json!({"payload": {"rate_limits": {"primary": limit}}})).remove(0).name
    };
    assert_eq!(name(10080), "7 days");
    assert_eq!(name(300), "5 hours");
    assert_eq!(name(1440), "24 hours");
    assert_eq!(name(90), "90 minutes");
}

#[test]
fn a_host_without_a_source_is_unknown_and_never_an_error() {
    let folder = tempfile::tempdir().unwrap();
    for host in hive_hosts::all() {
        assert!(read(folder.path(), &host, folder.path(), 0).unwrap().is_empty());
    }
}
