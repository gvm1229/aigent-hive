//! OV170-329: the user's newest reading as a measurement, for every tool.
use super::super::auto_mode::tests::{fixture, now, Fixture, SESSION};
use super::super::{
    bind_session, check_observation, read_effective_config, UsageDecision, UsagePolicy,
};
use super::*;
use crate::run::PinnedTarget;
use crate::usage_tools::reading::ToolReading;
use serde_json::{json, Value};
use std::fs;

fn read(fixture: &Fixture, host: &str, error: &SensorError) -> Option<NormalizedSnapshot> {
    let target = PinnedTarget::open_usage(fixture.project.path()).unwrap();
    let config = read_effective_config(&target, Some(fixture.user.path()), Some(host)).unwrap();
    let parsed = super::super::ParsedBinding {
        session_id: SESSION.into(),
        process_id: 1,
    };
    let snapshot = current(
        &config,
        &bind_session(&parsed, host),
        error,
        SystemTime::now(),
    )?;
    let policy = UsagePolicy::new(
        &snapshot.sensor_id,
        &snapshot.sensor_version,
        &snapshot.provider,
        &snapshot.account_digest,
    );
    let decision = check_observation(
        &policy,
        None,
        &snapshot.core_snapshots(),
        i64::try_from(now()).unwrap(),
    );
    assert!(matches!(decision, UsageDecision::Allow(_)), "{decision:?}");
    Some(snapshot)
}

#[test]
fn a_current_reading_of_each_tool_is_a_measurement() {
    let fixture = fixture(None);
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["selected_hosts"] = json!(["codex", "claude", "antigravity"]);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    let store = |host: &str, age: u64, five_hour: (f64, u64)| {
        let stored = ToolReading::new(host, "test-source", now() - age)
            .with_limit(Limit::FiveHour, five_hour.0, five_hour.1)
            .with_limit(Limit::Weekly, 70.0, now() + 86_400);
        assert!(reading::write(fixture.user.path(), &stored, now()).unwrap());
    };
    let missing = SensorError::Unavailable;
    for host in ["codex", "claude", "antigravity"] {
        assert_eq!(read(&fixture, host, &missing), None, "{host}: none stored");
        store(host, STALE_AFTER_SECONDS + 60, (80.0, now() + 3_600));
        assert_eq!(read(&fixture, host, &missing), None, "{host}: stale");
        store(host, 300, (80.0, now() - 10));
        let reset = read(&fixture, host, &missing).unwrap();
        assert_eq!(reset.windows.len(), 1, "{host}: the 5-hour limit has reset");
        store(host, 60, (100.0, 0));
        let snapshot = read(&fixture, host, &missing).unwrap();
        assert_eq!(snapshot.windows.len(), 2, "{host}: a limit not started");
        assert_eq!(snapshot.source_confidence, "local");
        assert_eq!(read(&fixture, host, &SensorError::NotApplicable), None);
    }
}

/// One limit for a time ahead of the clock: such a value is not used and holds back no newer one.
#[test]
fn a_time_ahead_of_the_clock_is_neither_used_nor_kept() {
    let fixture = fixture(None);
    let at = now();
    let stored = |observed: u64, left: f64| {
        ToolReading::new("claude", "test-source", observed)
            .with_limit(Limit::FiveHour, left, at + 3_600)
            .with_limit(Limit::Weekly, left, at + 86_400)
    };
    // Written while the clock was a minute ahead.
    let ahead = at + 60;
    assert!(reading::write(fixture.user.path(), &stored(ahead, 50.0), ahead).unwrap());
    assert_eq!(read(&fixture, "claude", &SensorError::Unavailable), None);
    assert!(reading::write(fixture.user.path(), &stored(at, 48.0), at).unwrap());
    assert!(read(&fixture, "claude", &SensorError::Unavailable).is_some());
}

/// The later measurement judges an Antigravity session too; an earlier one changes nothing.
#[test]
fn an_antigravity_session_takes_the_later_user_level_value() {
    let fixture = fixture(None);
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut setup: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    setup["selected_hosts"] = json!(["claude", "antigravity"]);
    fs::write(&path, serde_yaml::to_string(&setup).unwrap()).unwrap();
    let at = now();
    let stored = ToolReading::new("antigravity", "antigravity-statusline", at - 60).with_limit(
        Limit::Weekly,
        4.0,
        at + 86_400,
    );
    assert!(reading::write(fixture.user.path(), &stored, at).unwrap());
    let target = PinnedTarget::open_usage(fixture.project.path()).unwrap();
    let config =
        read_effective_config(&target, Some(fixture.user.path()), Some("antigravity")).unwrap();
    let own = |measured_at: u64| {
        let window = NormalizedWindow {
            name: "provider",
            quota_pool: Some("gemini-weekly"),
            window_minutes: None,
            remaining_percent: 60.0,
            resets_at: at + 86_400,
            recovery_signal: None,
        };
        let snapshot = NormalizedSnapshot {
            sensor_id: "antigravity-statusline".to_owned(),
            sensor_version: "1.1.18".to_owned(),
            provider: "antigravity".to_owned(),
            account_digest: "sha256:x".to_owned(),
            measured_at,
            expires_at: at + 120,
            source_confidence: "local".to_owned(),
            windows: vec![window],
            recovery: None,
            model_windows: Vec::new(),
            model_windows_read: false,
        };
        let judged = newest(&config, snapshot, SystemTime::now());
        let left: Vec<u8> = judged
            .windows
            .iter()
            .map(|window| {
                if window.remaining_percent < 5.0 {
                    4
                } else {
                    60
                }
            })
            .collect();
        (left, judged.measured_at)
    };
    assert_eq!(own(at - 3_600), (vec![4], at - 60));
    assert_eq!(own(at - 10), (vec![60], at - 10));
}
