//! OV170-240 A1: a measured value past the user's line stays valid until its window resets.
use super::super::auto_mode::tests::{arguments, capture_aged, fixture, now, Fixture, SESSION};
use super::super::{
    authorize_automatic_dispatch, enforce, AdapterError, AutomaticKind, AutomaticRequest,
};
use crate::ActionResult;
use std::fs;

type Window = (&'static str, u32, f64, u64);

const HOUR: u64 = 3_600;

fn authorize(fixture: &Fixture) -> Result<bool, String> {
    let user = fixture.user.path().to_path_buf();
    let request = AutomaticRequest {
        target: fixture.project.path(),
        host: "claude",
        session_id: SESSION,
        process_id: 1,
        user_root: Some(&user),
        kind: AutomaticKind::Slot,
        task_id: "held:1",
        run_id: None,
        account: None,
    };
    match authorize_automatic_dispatch(&request, |_| Ok(())) {
        Ok(authorization) => Ok(authorization.permit.is_some()),
        Err(AdapterError::Safety(reason)) => Err(reason),
        Err(other) => panic!("{other:?}"),
    }
}

fn check(mode: Option<&str>, windows: &[Window], age: u64) -> (Fixture, ActionResult) {
    let fixture = fixture(mode, None);
    capture_aged(fixture.project.path(), windows, age);
    let result = enforce(&arguments(&fixture)).unwrap();
    (fixture, result)
}

#[test]
fn auto_keeps_a_weekly_floor_crossing_until_its_reset() {
    // Measured two hours ago; the weekly window resets in ten hours, the 5-hour one has reset.
    let windows = [("session", 300, 80.0, 60), ("weekly", 10_080, 3.0, 720)];
    let (fixture, result) = check(Some("auto"), &windows, 2 * HOUR);
    // The typed request continues; only automatic work stops, for the measured reason.
    assert_eq!(result.code, "hive.usage-allowed", "{}", result.message);
    let data = result.data.as_ref().unwrap();
    assert_eq!(
        data["auto"]["reason_code"], "hive.usage-auto-weekly-floor",
        "{data}"
    );
    assert_eq!(data["auto"]["allowed_slots"], 0);
    assert_eq!(data["auto"]["windows"].as_array().unwrap().len(), 1);
    let refused = authorize(&fixture).expect_err("automatic work stops");
    assert!(
        refused.starts_with("hive.usage-auto-weekly-floor"),
        "{refused}"
    );
}

#[test]
fn auto_keeps_a_used_up_limit_until_its_reset() {
    let windows = [("session", 300, 0.0, 240), ("weekly", 10_080, 70.0, 7_200)];
    let (fixture, result) = check(Some("auto"), &windows, 2 * HOUR);
    assert_eq!(result.code, "hive.usage-allowed", "{}", result.message);
    let refused = authorize(&fixture).expect_err("automatic work stops");
    assert!(
        refused.starts_with("hive.usage-auto-exhausted"),
        "{refused}"
    );
}

#[test]
fn an_old_value_above_the_line_or_past_its_reset_is_not_kept() {
    for windows in [
        [("session", 300, 40.0, 240), ("weekly", 10_080, 6.0, 7_200)],
        // Both windows have reset since.
        [("session", 300, 0.0, 60), ("weekly", 10_080, 0.0, 90)],
    ] {
        for mode in ["auto", "hard-cap"] {
            let windows = if mode == "hard-cap" && windows[1].2 > 0.0 {
                [("session", 300, 40.0, 240), ("weekly", 10_080, 40.0, 7_200)]
            } else {
                windows
            };
            let (_fixture, result) = check(Some(mode), &windows, 2 * HOUR);
            assert_eq!(
                result.code, "hive.usage-observation-warning",
                "{mode} {windows:?}"
            );
            assert_eq!(
                result.data.as_ref().unwrap()["observation_cause"],
                "measurement-stale"
            );
        }
    }
}

#[test]
fn hard_cap_keeps_its_stop_until_the_reset() {
    let windows = [("session", 300, 12.0, 240), ("weekly", 10_080, 70.0, 7_200)];
    let (_fixture, result) = check(Some("hard-cap"), &windows, 2 * HOUR);
    assert_eq!(result.exit_code, 3, "{} {}", result.code, result.message);
    let data = result.data.as_ref().unwrap();
    assert_eq!(data["decision"], "halted", "{data}");
    assert_eq!(data["selected_window"], "session", "{data}");
}

#[test]
fn a_relayed_crossing_is_kept_too_and_a_newer_reading_replaces_a_kept_one() {
    let fixture = fixture(Some("auto"), None);
    let user = fixture.user.path();
    fs::write(fixture.project.path().join("hive-source.json"), b"{}\n").unwrap();
    let relay = |used: (u8, u8), at: u64| {
        let result =
            super::super::relay_answer_for_test(fixture.project.path(), user, SESSION, 1, used, at);
        assert_eq!(result.exit_code, 0, "{}", result.message);
    };
    relay((10, 97), now() - 600);
    let refused = authorize(&fixture).expect_err("automatic work stops");
    assert!(
        refused.starts_with("hive.usage-auto-weekly-floor"),
        "{refused}"
    );
    super::super::auto_mode::tests::source_capture(
        fixture.project.path(),
        user,
        &[("session", 300, 90.0, 240), ("weekly", 10_080, 80.0, 7_200)],
    );
    assert_eq!(authorize(&fixture), Ok(true));
}

/// OV170-240 A4: only a refused slot reservation tells an agent to relay usage. The checks an
/// ordinary request or another automatic path runs just report (the claim itself is tested in
/// `session/slot_tests.rs`).
#[test]
fn no_other_usage_answer_asks_for_a_relay() {
    let fixture = fixture(Some("auto"), None);
    let enforced = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(enforced.code, "hive.usage-observation-warning");
    let shown = serde_json::to_string(&enforced).unwrap();
    let refused = authorize(&fixture).expect_err("no measurement");
    assert!(
        refused.starts_with("hive.usage-relay-required"),
        "{refused}"
    );
    for text in [shown.as_str(), refused.as_str()] {
        assert!(!text.contains("usage relay"), "{text}");
        assert!(!text.contains("get_usage"), "{text}");
    }
    // An old relay is not renewed by asking for another one either.
    fs::write(fixture.project.path().join("hive-source.json"), b"{}\n").unwrap();
    let relayed = super::super::relay_answer_for_test(
        fixture.project.path(),
        fixture.user.path(),
        SESSION,
        1,
        (10, 10),
        now() - 600,
    );
    assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
    let refused = authorize(&fixture).expect_err("an old relay");
    assert!(!refused.contains("get_usage"), "{refused}");
}

/// The sentence itself is written once in the program, and no shipped Skill repeats it.
#[test]
fn the_relay_request_is_written_in_one_place() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut folders = vec![root.join("crates/hive-cli/src")];
    let mut users = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !name.ends_with("tests.rs")
            {
                let text = fs::read_to_string(&path).unwrap();
                if text.contains("usage_control::RELAY_STEPS") {
                    users.push(name.clone());
                }
                assert!(
                    name == "relay.rs" || !text.contains("call the get_usage tool"),
                    "{name} repeats the relay request"
                );
            }
        }
    }
    assert_eq!(users, ["slot.rs"]);
    let mut folders = vec![root.join("harness/skills")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "md") {
                let text = fs::read_to_string(&path).unwrap();
                assert!(!text.contains("hive usage relay"), "{}", path.display());
                assert!(!text.contains("get_usage"), "{}", path.display());
            }
        }
    }
}
