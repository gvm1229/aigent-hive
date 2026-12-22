//! OV170-240 A5: only an environment that cannot measure says so, once at setup and once at
//! first use.
use super::super::auto_mode::tests::{arguments, capture, fixture, Fixture, SESSION};
use super::super::enforce_captured;
use super::*;
use crate::usage_guard_tools::reading::{Limit, ToolReading};
use std::fs;

const LINE: &str = "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음";

fn korean_fixture(mode: Option<&str>) -> Fixture {
    let fixture = fixture(mode, None);
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("interface_language: en", "interface_language: ko");
    fs::write(&path, text).unwrap();
    fs::create_dir_all(fixture.user.path().join(".claude")).unwrap();
    fixture
}

fn settings(fixture: &Fixture, text: &str) {
    fs::write(fixture.user.path().join(".claude/settings.json"), text).unwrap();
}

fn setup(fixture: &Fixture, version: Option<&str>) -> Option<String> {
    setup_notice(fixture.user.path(), || version.map(str::to_owned))
}

fn stored_reading(fixture: &Fixture, age: u64) {
    let stored = ToolReading::new("claude", "claude-statusline", now() - age).with_limit(
        Limit::Weekly,
        80.0,
        now() + 86_400,
    );
    assert!(reading::write(fixture.user.path(), &stored).unwrap());
}

/// A direct `hive usage enforce` from the shell of `caller`.
fn enforce_from(fixture: &Fixture, caller: Option<&str>) -> ActionResult {
    let mut result = enforce_captured(
        &arguments(fixture),
        &mut super::super::EnforcementTrace::default(),
        &mut |_| Ok(()),
    )
    .unwrap();
    first_use(Some(fixture.user.path()), SESSION, caller, &mut result);
    result
}

fn notice(result: &ActionResult) -> Option<&str> {
    result.data.as_ref()?["unmeasured_notice"].as_str()
}

#[test]
fn setup_says_it_once_only_where_nothing_can_measure() {
    let old = korean_fixture(Some("auto"));
    let line = setup(&old, Some("2.1.286")).expect("an old version cannot measure");
    assert!(line.starts_with(LINE), "{line}");
    assert!(line.contains("claude update"), "{line}");
    assert_eq!(setup(&old, Some("2.1.286")), None, "only once");

    let blocked = korean_fixture(Some("auto"));
    settings(&blocked, r#"{"disableAllHooks": true}"#);
    let line = setup(&blocked, Some("2.1.354")).expect("hooks and status line are blocked");
    assert!(line.starts_with(LINE), "{line}");
    assert!(line.contains("disableAllHooks"), "{line}");
    assert_eq!(setup(&blocked, Some("2.1.354")), None, "only once");
}

#[test]
fn setup_stays_quiet_where_something_measures_or_nothing_is_known() {
    let current = korean_fixture(Some("auto"));
    assert_eq!(setup(&current, Some("2.1.287")), None);
    assert_eq!(
        setup(&current, None),
        None,
        "an unknown version is no evidence"
    );
    settings(
        &current,
        r#"{"statusLine": {"type": "command", "command": "hive usage statusline --host claude"}}"#,
    );
    assert_eq!(
        setup(&current, Some("2.1.200")),
        None,
        "the status line measures"
    );
    // Another screen, such as the desktop app, measured lately.
    let desktop = korean_fixture(Some("auto"));
    stored_reading(&desktop, 3_600);
    assert_eq!(setup(&desktop, Some("2.1.200")), None);
    // `hard-cap` and a setup still waiting for the mode question say nothing.
    for mode in [Some("hard-cap"), None] {
        assert_eq!(setup(&korean_fixture(mode), Some("2.1.200")), None);
    }
    // None of these spent the one notice.
    assert!(setup(&korean_fixture(Some("auto")), Some("2.1.200")).is_some());
    fs::remove_file(current.user.path().join(".claude/settings.json")).unwrap();
    assert!(setup(&current, Some("2.1.200")).is_some());
}

#[test]
fn first_use_says_it_once_and_work_continues() {
    let fixture = korean_fixture(Some("auto"));
    let first = enforce_from(&fixture, Some(SESSION));
    assert_eq!(first.exit_code, 0, "{}", first.message);
    let line = notice(&first).expect("shown at first use");
    assert!(line.starts_with(LINE), "{line}");
    assert!(first.message.contains(LINE), "{}", first.message);
    assert!(notice(&enforce_from(&fixture, Some(SESSION))).is_none());
    // Setup and first use each have their own single notice.
    assert!(setup(&fixture, Some("2.1.200")).is_some());
}

#[test]
fn first_use_stays_quiet_without_proof_that_nothing_measures() {
    let fixture = korean_fixture(Some("auto"));
    // Outside this session's own shell a missing value proves nothing.
    for caller in [None, Some("another-session")] {
        assert!(
            notice(&enforce_from(&fixture, caller)).is_none(),
            "{caller:?}"
        );
    }
    // Another screen measured lately.
    stored_reading(&fixture, 3_600);
    assert!(notice(&enforce_from(&fixture, Some(SESSION))).is_none());
    // The plugin or the status line gave this session a value.
    let measured = korean_fixture(Some("auto"));
    capture(
        measured.project.path(),
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)],
    );
    assert!(notice(&enforce_from(&measured, Some(SESSION))).is_none());
    for mode in [Some("hard-cap"), None] {
        let fixture = korean_fixture(mode);
        assert!(
            notice(&enforce_from(&fixture, Some(SESSION))).is_none(),
            "{mode:?}"
        );
    }
}
