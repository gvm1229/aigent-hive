//! OV170-240 A5: only an environment that cannot measure says so, once at setup and once at
//! first use.
use super::super::auto_mode::tests::{arguments, capture, capture_aged, fixture, Fixture, SESSION};
use super::super::{automatic, check};
use super::*;
use crate::usage_tools::reading::{Limit, ToolReading};
use std::fs;

const LINE: &str = "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음";

fn korean_fixture() -> Fixture {
    let fixture = fixture(None);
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

fn setup(fixture: &Fixture) -> Option<String> {
    from_shell(None, || setup_notice(fixture.user.path()))
}

const BLOCKED: &str = r#"{"disableAllHooks": true}"#;

fn stored_reading(fixture: &Fixture, age: u64) {
    let stored = ToolReading::new("claude", "claude-statusline", now() - age).with_limit(
        Limit::Weekly,
        80.0,
        now() + 86_400,
    );
    assert!(reading::write(
        fixture.user.path(),
        &stored,
        stored.observed_at_unix_seconds
    )
    .unwrap());
}

/// A direct `hive usage check` from the shell of `caller`.
fn check_from(fixture: &Fixture, caller: Option<&str>) -> ActionResult {
    from_shell(caller.map(terminal), || check(&arguments(fixture)).unwrap())
}

fn terminal(session: &str) -> ClaudeShell {
    ClaudeShell {
        session: Some(session.to_owned()),
        desktop: false,
    }
}

/// `hive usage authorize` from `shell`.
fn authorize_from(fixture: &Fixture, shell: Option<ClaudeShell>, kind: &str) -> ActionResult {
    let words = [
        "--kind",
        kind,
        "--task-id",
        "work-1",
        "--host",
        "claude",
        "--session-id",
        SESSION,
        "--process-id",
        "1",
        "--target",
        fixture.project.path().to_str().unwrap(),
        "--user-root",
        fixture.user.path().to_str().unwrap(),
    ]
    .map(str::to_owned);
    from_shell(shell, || automatic::run(&words).unwrap())
}

fn notice(result: &ActionResult) -> Option<&str> {
    result.data.as_ref()?["unmeasured_notice"].as_str()
}

#[test]
fn setup_says_it_once_only_where_nothing_can_measure() {
    let blocked = korean_fixture();
    settings(&blocked, BLOCKED);
    let line = setup(&blocked).expect("hooks and status line are blocked");
    assert!(line.starts_with(LINE), "{line}");
    assert!(line.contains("disableAllHooks"), "{line}");
    assert_eq!(setup(&blocked), None, "only once");
}

/// The desktop app still asks for a relay before a new worker, so it never says that automatic
/// work is not stopped.
#[test]
fn setup_in_the_desktop_app_says_what_happens_there() {
    let blocked = korean_fixture();
    settings(&blocked, BLOCKED);
    let shell = ClaudeShell {
        session: Some(SESSION.to_owned()),
        desktop: true,
    };
    let line = from_shell(Some(shell), || setup_notice(blocked.user.path())).unwrap();
    assert!(!line.contains("멈추지 않음"), "{line}");
    assert!(line.contains("새 작업자를 시작할 때만"), "{line}");
    assert!(line.contains("disableAllHooks"), "{line}");
    assert_eq!(setup(&blocked), None, "only once");
}

/// OV170-248: an old Claude Code is still evidence that nothing measures, but only the host
/// version notice says so.
#[test]
fn an_old_version_opens_the_slots_and_leaves_the_notice_to_the_version_table() {
    let old = korean_fixture();
    let cause = |version: &str| setup_cause(old.user.path(), || Some(version.to_owned()));
    assert_eq!(cause("2.1.286"), Some(Cause::OldVersion));
    assert_eq!(cause("2.1.287"), None);
    assert_eq!(text(Cause::OldVersion, true, false), None);
    assert_eq!(text(Cause::OldVersion, false, true), None);
    assert_eq!(setup(&old), None);
}

#[test]
fn setup_stays_quiet_where_something_measures_or_nothing_is_known() {
    let current = korean_fixture();
    assert_eq!(setup(&current), None, "nothing is known");
    settings(
        &current,
        r#"{"statusLine": {"type": "command", "command": "hive usage statusline --host claude"}}"#,
    );
    assert_eq!(setup(&current), None, "the status line measures");
    // Another screen, such as the desktop app, measured lately.
    let desktop = korean_fixture();
    settings(&desktop, BLOCKED);
    stored_reading(&desktop, 3_600);
    assert_eq!(setup(&desktop), None);
    // None of these spent the one notice.
    settings(&current, BLOCKED);
    assert!(setup(&current).is_some());
}

#[test]
fn first_use_says_it_once_and_work_continues() {
    let fixture = korean_fixture();
    let first = check_from(&fixture, Some(SESSION));
    assert_eq!(first.exit_code, 0, "{}", first.message);
    let line = notice(&first).expect("shown at first use");
    assert!(line.starts_with(LINE), "{line}");
    assert!(first.message.contains(LINE), "{}", first.message);
    assert!(notice(&check_from(&fixture, Some(SESSION))).is_none());
    // Setup and first use each have their own single notice.
    settings(&fixture, BLOCKED);
    assert!(setup(&fixture).is_some());
}

#[test]
fn first_use_stays_quiet_without_proof_that_nothing_measures() {
    let fixture = korean_fixture();
    // Outside this session's own shell a missing value proves nothing.
    for caller in [None, Some("another-session")] {
        assert!(
            notice(&check_from(&fixture, caller)).is_none(),
            "{caller:?}"
        );
    }
    // Another screen measured lately.
    stored_reading(&fixture, 3_600);
    assert!(notice(&check_from(&fixture, Some(SESSION))).is_none());
    // The plugin or the status line gave this session a value.
    let measured = korean_fixture();
    capture(
        measured.project.path(),
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)],
    );
    assert!(notice(&check_from(&measured, Some(SESSION))).is_none());
}

/// OV170-246 (decision D6): where nothing can measure, every kind of automatic work gets a
/// permit marked as unmeasured, and only the first start carries the notice.
#[test]
fn automatic_work_passes_with_one_notice_where_nothing_can_measure() {
    let fixture = korean_fixture();
    let mut notices = 0;
    for kind in automatic::AutomaticKind::ALL {
        let passed = authorize_from(&fixture, Some(terminal(SESSION)), kind.as_str());
        assert_eq!(passed.code, automatic::AUTHORIZED, "{}", passed.message);
        let data = passed.data.as_ref().unwrap();
        let permit = &data["permit"];
        assert_eq!(permit["usage_code"], "hive.usage-observation-warning");
        assert_eq!(permit["measurement_digest"], "absent");
        assert_eq!(permit["measurement_trust"], "unmeasured");
        assert_eq!(permit["allowed_slots"], 3, "the usual worker limit");
        assert_eq!(data["auto"]["allowed_slots"], 3);
        if let Some(line) = notice(&passed) {
            notices += 1;
            assert!(line.starts_with(LINE), "{line}");
            assert!(!line.contains("자리"), "{line}");
            assert!(passed.message.ends_with(line), "{}", passed.message);
        }
    }
    assert_eq!(notices, 1);
    assert!(notice(&check_from(&fixture, Some(SESSION))).is_none());
}

/// Another screen's reading keeps `check` quiet, so the first automatic start says it.
#[test]
fn a_reading_from_another_screen_moves_the_notice_to_the_first_start() {
    let fixture = korean_fixture();
    stored_reading(&fixture, 3_600);
    assert!(notice(&check_from(&fixture, Some(SESSION))).is_none());
    let shell = Some(terminal(SESSION));
    assert!(notice(&authorize_from(&fixture, shell.clone(), "slot")).is_some());
    assert!(notice(&authorize_from(&fixture, shell, "slot")).is_none());
}

/// Without that evidence the relay is still required: the desktop app, which has `get_usage`
/// (decision D5), a command outside this session's shell, and an old reading of this session.
#[test]
fn automatic_work_still_asks_for_a_measurement_where_one_can_come() {
    let desktop = ClaudeShell {
        desktop: true,
        ..terminal(SESSION)
    };
    for shell in [Some(desktop.clone()), Some(terminal("another")), None] {
        let fixture = korean_fixture();
        let refused = authorize_from(&fixture, shell.clone(), "slot");
        assert_eq!(refused.code, "hive.usage-relay-required", "{shell:?}");
        assert_eq!(refused.exit_code, 3);
        assert!(notice(&refused).is_none());
    }
    // The notice would be untrue there, and requested work goes on without it.
    let fixture = korean_fixture();
    let direct = from_shell(Some(desktop), || check(&arguments(&fixture)).unwrap());
    assert_eq!(direct.exit_code, 0);
    assert!(notice(&direct).is_none());

    let old = korean_fixture();
    let windows = [("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)];
    capture_aged(old.project.path(), &windows, 121);
    let refused = authorize_from(&old, Some(terminal(SESSION)), "slot");
    assert_eq!(refused.code, "hive.usage-relay-required");
}

/// A version that does not name the session is judged by the Claude settings.
#[test]
fn an_unnamed_session_needs_the_settings_as_evidence() {
    let unnamed = Some(ClaudeShell::default());
    let blocked = korean_fixture();
    settings(&blocked, r#"{"disableAllHooks": true}"#);
    let passed = authorize_from(&blocked, unnamed.clone(), "slot");
    assert_eq!(passed.code, automatic::AUTHORIZED, "{}", passed.message);
    assert!(notice(&passed).unwrap().contains("disableAllHooks"));

    let connected = korean_fixture();
    settings(
        &connected,
        r#"{"statusLine": {"type": "command", "command": "hive usage statusline --host claude"}}"#,
    );
    let refused = authorize_from(&connected, unnamed, "slot");
    assert_eq!(refused.code, "hive.usage-relay-required");
}

/// UM-2 stays: a measured value at or below the line refuses new automatic work in the same
/// terminal, also when only another screen's reading shows it, and requested work goes on.
#[test]
fn a_measured_value_past_the_line_still_refuses_in_a_terminal() {
    let measured = korean_fixture();
    capture(
        measured.project.path(),
        &[("session", 300, 80.0, 120), ("weekly", 10_080, 20.0, 120)],
    );
    let elsewhere = korean_fixture();
    let stored = ToolReading::new("claude", "claude-statusline", now() - 3_600).with_limit(
        Limit::Weekly,
        3.0,
        now() + 86_400,
    );
    assert!(reading::write(
        elsewhere.user.path(),
        &stored,
        stored.observed_at_unix_seconds
    )
    .unwrap());
    for fixture in [&measured, &elsewhere] {
        for kind in automatic::AutomaticKind::ALL {
            let refused = authorize_from(fixture, Some(terminal(SESSION)), kind.as_str());
            assert_eq!(refused.code, "hive.usage-auto-weekly-floor", "{kind:?}");
        }
        let direct = check_from(fixture, Some(SESSION));
        assert_eq!(direct.exit_code, 0);
        assert!(notice(&direct).is_none());
    }
}

/// A warning result as `hive usage check` builds it for `host`, before [`open_slots`].
fn unmeasured_result(host: &str, cause: &str) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "success",
        exit_code: 0,
        code: "hive.usage-observation-warning",
        message: String::new(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "host_scope": host,
            "threshold_enabled": true,
            "observation_cause": cause,
            "auto": {"allowed_slots": 0, "block": null, "effective": {"max_slots": 3}},
        })),
    }
}

fn select_every_host(fixture: &Fixture) {
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: serde_json::Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["selected_hosts"] = json!(["codex", "claude", "antigravity"]);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
}

/// OV170-298 UG-6: Codex and Antigravity start automatic work without a measurement as Claude does,
/// say so once each, and keep refusing damaged values, accounts without a limit and a current
/// value past the line.
#[test]
fn ug_6_codex_and_antigravity_start_without_a_measurement() {
    let fixture = korean_fixture();
    select_every_host(&fixture);
    let user = fixture.user.path();
    let view = AutoView::from_threshold(Some(20));
    let open = |host: &str, cause: &str| {
        let mut result = unmeasured_result(host, cause);
        open_slots(Some(user), SESSION, &view, &mut result);
        result
    };
    for host in ["codex", "antigravity"] {
        for cause in [
            "no-measurement",
            "sensor-unavailable",
            "fallback-required",
            "measurement-stale",
            "window-missing",
        ] {
            let opened = open(host, cause);
            assert!(unmeasurable(&opened), "{host} {cause}");
            let auto = &opened.data.as_ref().unwrap()["auto"];
            assert_eq!(auto["allowed_slots"], 3, "{host} {cause}");
        }
        for cause in [
            "measurement-invalid",
            "no-measurement-target",
            "capture-failed",
        ] {
            assert!(!unmeasurable(&open(host, cause)), "{host} {cause}");
        }
        let line = start_notice(Some(user), &open(host, "no-measurement")).unwrap();
        assert!(line.starts_with(LINE), "{line}");
        assert_eq!(
            start_notice(Some(user), &open(host, "no-measurement")),
            None,
            "{host}: only once"
        );
        let store = |age: u64| {
            let stored = ToolReading::new(host, "test", now() - age)
                .with_limit(Limit::FiveHour, 80.0, now() + 3_600)
                .with_limit(Limit::Weekly, 3.0, now() + 86_400);
            assert!(reading::write(user, &stored, stored.observed_at_unix_seconds).unwrap());
        };
        store(3_600);
        assert!(unmeasurable(&open(host, "no-measurement")), "{host}: old");
        store(10);
        let held = open(host, "no-measurement");
        assert!(!unmeasurable(&held), "{host}: current");
        assert!(held.data.as_ref().unwrap()["auto"]["block"].is_object());
    }
    // Claude still asks for a relay without evidence from its own shell.
    assert!(!unmeasurable(&from_shell(None, || open(
        "claude",
        "no-measurement"
    ))));
}
