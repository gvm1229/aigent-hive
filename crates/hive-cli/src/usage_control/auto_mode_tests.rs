//! `auto` through `hive usage enforce`, `hive usage status` and the automatic
//! dispatch gate (OV170-165, plan tests 9, 10, 33, 36, 37, 46, 48, 59 and 80).

use super::super::tests::{installed_config, write_global_config};
use super::super::{
    authorize_automatic_dispatch, bind_session, claude_capture_path, enforce, status, AdapterError,
    AutomaticKind, AutomaticRequest, EnforceArguments, ParsedBinding, StatusArguments,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const SESSION: &str = "auto-mode-session";

pub(crate) struct Fixture {
    pub(crate) project: tempfile::TempDir,
    pub(crate) user: tempfile::TempDir,
}

fn temporary() -> tempfile::TempDir {
    let work = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .join("tests/work");
    fs::create_dir_all(&work).expect("owned test work directory");
    tempfile::Builder::new()
        .prefix("hive-usage-auto-")
        .tempdir_in(work)
        .expect("temporary directory")
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
}

/// A Claude project and a user setup with a 20% threshold.
pub(crate) fn fixture(project_override: Option<u8>) -> Fixture {
    let project = temporary();
    let user = temporary();
    write_global_config(user.path(), 20);
    let path = user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["selected_hosts"] = json!(["claude"]);
    if let Some(percent) = project_override {
        config["usage_guard"]["project_overrides"] = json!({ "project-a": percent });
    }
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    let config_dir = project.path().join(".hive/config");
    fs::create_dir_all(&config_dir).unwrap();
    let installed = String::from_utf8(installed_config("claude", true, false))
        .unwrap()
        .replace(
            "interface_language = \"en\"\n",
            "interface_language = \"en\"\nproject_identity = \"project-a\"\n",
        );
    fs::write(config_dir.join("harness.toml"), installed).unwrap();
    Fixture { project, user }
}

/// Write a current status-line capture: `(name, minutes, remaining, reset in minutes)`.
pub(crate) fn capture(root: &Path, windows: &[(&str, u32, f64, u64)]) {
    capture_aged(root, windows, 0);
}

/// The same capture received `age` seconds ago; past 120 seconds it has expired.
pub(crate) fn capture_aged(root: &Path, windows: &[(&str, u32, f64, u64)], age: u64) {
    let received = now() - age;
    let windows = windows
        .iter()
        .map(|(name, minutes, remaining, reset)| {
            json!({"name": name, "window_minutes": minutes, "remaining_percent": remaining,
                "resets_at_unix_seconds": received + reset * 60})
        })
        .collect::<Vec<_>>();
    capture_windows(root, &windows, received);
}

/// The same capture for the Hive source repository `source`: it lives in the user root's
/// runtime, keyed by the source folder (OV170-235).
pub(crate) fn source_capture(source: &Path, user_root: &Path, windows: &[(&str, u32, f64, u64)]) {
    let received = now();
    let windows = windows
        .iter()
        .map(|(name, minutes, remaining, reset)| {
            json!({"name": name, "window_minutes": minutes, "remaining_percent": remaining,
                "resets_at_unix_seconds": received + reset * 60})
        })
        .collect::<Vec<_>>();
    let inspected = crate::run::PinnedTarget::open_usage(source).unwrap();
    let runtime = crate::run::PinnedTarget::open(user_root).unwrap();
    let bound = super::super::bind_runtime_session(
        &ParsedBinding {
            session_id: SESSION.into(),
            process_id: 1,
        },
        "claude",
        &inspected,
        true,
        Some(&runtime),
    )
    .unwrap();
    let capture = json!({
        "schema_version": 1,
        "sensor_id": "claude-statusline",
        "sensor_version": "2.1.0",
        "host_scope": "claude",
        "session_id_digest": bound.session_digest,
        "received_at_unix_seconds": received,
        "received_at_unix_millis": received * 1000,
        "expires_at_unix_seconds": received + 120,
        "windows": windows,
    });
    let path = user_root.join(super::super::claude_capture_path_for(&bound).unwrap());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&capture).unwrap()).unwrap();
}

/// Write a capture with raw window objects, received at `now`.
fn capture_windows(root: &Path, windows: &[Value], now: u64) {
    let bound = bind_session(
        &ParsedBinding {
            session_id: SESSION.into(),
            process_id: 1,
        },
        "claude",
    );
    let capture = json!({
        "schema_version": 1,
        "sensor_id": "claude-statusline",
        "sensor_version": "2.1.0",
        "host_scope": "claude",
        "session_id_digest": bound.session_digest,
        "received_at_unix_seconds": now,
        "received_at_unix_millis": now * 1000,
        "expires_at_unix_seconds": now + 120,
        "windows": windows,
    });
    let path = root.join(claude_capture_path(&bound.session_digest).unwrap());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&capture).unwrap()).unwrap();
}

pub(crate) fn arguments(fixture: &Fixture) -> EnforceArguments {
    EnforceArguments {
        target: fixture.project.path().into(),
        binding: ParsedBinding {
            session_id: SESSION.into(),
            process_id: 1,
        },
        account_digest: None,
        user_root: Some(fixture.user.path().into()),
        host: Some("claude".into()),
    }
}

/// The automatic check for a worker slot.
fn automatic(fixture: &Fixture) -> Result<(), String> {
    let user: PathBuf = fixture.user.path().into();
    match authorize_automatic_dispatch(
        &AutomaticRequest {
            target: fixture.project.path(),
            host: "claude",
            session_id: SESSION,
            process_id: 1,
            user_root: Some(&user),
            kind: AutomaticKind::Slot,
            task_id: "auto-mode-slot",
            run_id: None,
            account: None,
        },
        |_| Ok(()),
    ) {
        // A pass without a permit is a blocked preflight (exit code not 0), not a start.
        Ok(authorization) if authorization.permit.is_some() => Ok(()),
        Ok(_) => Err("blocked without a permit".into()),
        Err(AdapterError::Safety(reason)) => Err(reason),
        Err(other) => panic!("unexpected dispatch error: {other:?}"),
    }
}

#[test]
fn healthy_auto_reports_slots_and_lets_automatic_work_start() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)],
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.code, "hive.usage-allowed");
    let data = result.data.unwrap();
    assert!(data.get("mode").is_none() && data.get("mode_source").is_none());
    let auto = &data["auto"];
    assert_eq!(auto["state"], "large-now");
    assert_eq!(auto["allowed_slots"], 3);
    assert_eq!(auto["applies_to"], "automatic");
    // The saved 20% threshold is stricter than the 5% `auto` floor.
    assert_eq!(auto["effective"]["weekly_floor_percent"], 20);
    assert_eq!(auto["effective"]["weekly_floor_source"], "user");
    assert_eq!(auto["effective"]["five_hour_threshold_percent"], 20);
    assert!(automatic(&fixture).is_ok());
}

/// Plan tests 9 and 10: at the weekly floor a typed request continues with one notice, while
/// automatic work starts nothing. Credits never move the floor.
#[test]
fn weekly_floor_lets_direct_work_continue_and_stops_automatic_work() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 90.0, 60), ("weekly", 10_080, 4.0, 120)],
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.code, "hive.usage-allowed");
    let data = result.data.unwrap();
    assert_eq!(data["auto"]["allowed_slots"], 0);
    assert_eq!(data["auto"]["reason_code"], "hive.usage-auto-weekly-floor");
    assert!(data["auto_notice"].as_str().is_some());
    assert_eq!(result.message, data["auto_notice"].as_str().unwrap());
    let refusal = automatic(&fixture).unwrap_err();
    assert!(
        refusal.starts_with("hive.usage-auto-weekly-floor"),
        "{refusal}"
    );
}

/// Plan test 37: a low 5-hour limit that resets soon makes automatic work wait for the reset.
#[test]
fn low_short_limit_near_reset_waits_for_the_reset() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 10.0, 20), ("weekly", 10_080, 80.0, 120)],
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.code, "hive.usage-allowed");
    let data = result.data.unwrap();
    assert_eq!(data["auto"]["state"], "wait-reset");
    assert_eq!(data["auto"]["allowed_slots"], 0);
    // Plan test 22 (OV170-167): outside a loop the session is told the reset time and the
    // official resume path, never a polling or non-interactive path.
    let resume = data["auto_resume"].as_str().unwrap();
    assert!(resume.contains(" UTC"), "{resume}");
    assert!(!resume.contains("claude -p"), "{resume}");
    let refusal = automatic(&fixture).unwrap_err();
    assert!(
        refusal.starts_with("hive.usage-auto-wait-reset"),
        "{refusal}"
    );
    assert!(
        refusal.contains(" UTC") && refusal.contains(resume),
        "{refusal}"
    );
}

/// Plan tests 46 and 48: a missing measurement warns a typed request
/// and stops automatic work, naming the missing windows.
#[test]
fn a_missing_measurement_stops_only_automatic_work() {
    let fixture = fixture(None);
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.code, "hive.usage-observation-warning");
    assert_eq!(result.exit_code, 0);
    // OV170-172: a Claude session without a local measurement needs a fresh relay.
    let refusal = automatic(&fixture).unwrap_err();
    assert!(
        refusal.starts_with("hive.usage-relay-required"),
        "{refusal}"
    );
}

/// Plan test 10: an expired measurement counts as missing.
#[test]
fn a_stale_measurement_stops_only_automatic_work() {
    let fixture = fixture(None);
    capture_aged(
        fixture.project.path(),
        &[("session", 300, 80.0, 600), ("weekly", 10_080, 80.0, 6_000)],
        600,
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.code, "hive.usage-observation-warning");
    assert_eq!(result.exit_code, 0);
    // OV170-172: a Claude session without a local measurement needs a fresh relay.
    let refusal = automatic(&fixture).unwrap_err();
    assert!(
        refusal.starts_with("hive.usage-relay-required"),
        "{refusal}"
    );
}

/// Plan test 37: in `auto` a used-up limit stops automatic work, while a typed request gets the
/// fact and the reset time and no Hive refusal.
#[test]
fn exhausted_limit_in_auto_reports_the_reset_and_stops_only_automatic_work() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 0.0, 90), ("weekly", 10_080, 60.0, 6_000)],
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.code, "hive.usage-allowed");
    let data = result.data.unwrap();
    assert_eq!(data["auto"]["reason_code"], "hive.usage-auto-exhausted");
    assert_eq!(data["auto"]["block"]["window"], "session");
    assert!(data["auto"]["block"]["resets_at_unix_seconds"]
        .as_u64()
        .is_some());
    assert!(
        result.message.contains("used up") && result.message.contains("It resets in about"),
        "{}",
        result.message
    );
    let refusal = automatic(&fixture).unwrap_err();
    assert!(
        refusal.starts_with("hive.usage-auto-exhausted"),
        "{refusal}"
    );
}

/// UM-11: every judgment lets the typed request go on and says so. UM-12: without a current
/// measurement neither the check nor the status recommends anything.
#[test]
fn um_11_and_um_12_the_check_advises_without_blocking_and_only_from_a_current_value() {
    for (session, weekly, state) in [
        ((90.0, 60), (80.0, 120), "large-now"),
        ((30.0, 200), (80.0, 120), "small-only"),
        ((90.0, 60), (30.0, 9_000), "defer-large"),
        ((25.0, 20), (80.0, 120), "wait-reset"),
    ] {
        let fixture = fixture(None);
        capture(
            fixture.project.path(),
            &[
                ("session", 300, session.0, session.1),
                ("weekly", 10_080, weekly.0, weekly.1),
            ],
        );
        let result = enforce(&arguments(&fixture)).unwrap();
        assert_eq!((result.code, result.exit_code), ("hive.usage-allowed", 0));
        let data = result.data.unwrap();
        assert_eq!(data["auto"]["state"], state);
        let line = data["auto_notice"].as_str().unwrap();
        assert!(line.contains("goes on as it is"), "{line}");
        assert_eq!(status_data(&fixture)["auto_notice"], line);
    }
    // Past 15 minutes; a crossed line still holds automatic work back until its reset.
    for age in [None, Some(1_000)] {
        let fixture = fixture(None);
        if let Some(age) = age {
            capture_aged(
                fixture.project.path(),
                &[("session", 300, 3.0, 600), ("weekly", 10_080, 3.0, 6_000)],
                age,
            );
        }
        let result = enforce(&arguments(&fixture)).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.data.unwrap().get("auto_notice").is_none());
        assert!(status_data(&fixture).get("auto_notice").is_none());
    }
}

/// UM-2: at or below the user's own thresholds no automatic work starts, whichever limit is
/// low; just above them the `auto` pace decides. UM-1: the typed request always passes.
#[test]
fn um_2_automatic_work_starts_nothing_at_or_below_the_threshold() {
    for (session, weekly, code) in [
        (21.0, 21.0, None),
        (20.0, 80.0, Some("hive.usage-auto-threshold")),
        (4.0, 80.0, Some("hive.usage-auto-threshold")),
        (80.0, 20.0, Some("hive.usage-auto-weekly-floor")),
        (0.0, 80.0, Some("hive.usage-auto-exhausted")),
        (80.0, 0.0, Some("hive.usage-auto-exhausted")),
    ] {
        let fixture = fixture(None);
        capture(
            fixture.project.path(),
            &[
                ("session", 300, session, 120),
                ("weekly", 10_080, weekly, 120),
            ],
        );
        let result = enforce(&arguments(&fixture)).unwrap();
        assert_eq!(
            (result.code, result.exit_code),
            ("hive.usage-allowed", 0),
            "{session} {weekly}"
        );
        match (code, automatic(&fixture)) {
            (None, answer) => assert!(answer.is_ok(), "{session} {weekly}: {answer:?}"),
            (Some(code), Err(refusal)) => assert!(refusal.starts_with(code), "{refusal}"),
            (Some(code), Ok(())) => panic!("{session} {weekly} passed; expected {code}"),
        }
    }
}

/// A stored stop choice of an earlier 0.17.0 test changes nothing.
#[test]
fn a_stored_stop_choice_is_ignored() {
    for mode in ["auto", "hard-cap"] {
        let fixture = fixture(None);
        let path = fixture.user.path().join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["usage_guard"]["mode"] = json!(mode);
        fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
        capture(
            fixture.project.path(),
            &[("session", 300, 0.0, 60), ("weekly", 10_080, 0.0, 120)],
        );
        let result = enforce(&arguments(&fixture)).unwrap();
        assert_eq!((result.code, result.exit_code), ("hive.usage-allowed", 0));
        assert!(automatic(&fixture).is_err());
    }
}

/// Plan test 36: a project threshold above the global one raises the weekly floor in `auto`.
#[test]
fn project_threshold_raises_the_weekly_floor() {
    let fixture = fixture(Some(40));
    capture(
        fixture.project.path(),
        &[("session", 300, 90.0, 60), ("weekly", 10_080, 30.0, 120)],
    );
    let data = enforce(&arguments(&fixture)).unwrap().data.unwrap();
    assert_eq!(data["auto"]["effective"]["weekly_floor_percent"], 40);
    assert_eq!(data["auto"]["effective"]["weekly_floor_source"], "project");
    assert_eq!(data["auto"]["reason_code"], "hive.usage-auto-weekly-floor");
    assert!(automatic(&fixture).is_err());
}

fn status_data(fixture: &Fixture) -> Value {
    status(&StatusArguments {
        target: fixture.project.path().into(),
        binding: ParsedBinding {
            session_id: SESSION.into(),
            process_id: 1,
        },
        user_root: Some(fixture.user.path().into()),
        host: Some("claude".into()),
    })
    .unwrap()
    .data
    .unwrap()
}

/// A gateway account has only the spend limit. The guarded session and weekly windows are not
/// required of a provider pool and the policy accepts the capture;
/// `auto` judges the spend pool alone and, its length being unknown, never as plentiful.
#[test]
fn a_gateway_spend_limit_alone_is_judged_as_its_own_pool_in_auto() {
    let fixture = fixture(None);
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["usage_guard"]["host_windows"] = json!({"claude": {"five_hour_limit": true,
        "guard": "both", "five_hour_stop_remaining_percent": 20,
        "weekly_stop_remaining_percent": 20}});
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    let received = now();
    capture_windows(
        fixture.project.path(),
        &[
            json!({"name": "provider", "window_minutes": null, "remaining_percent": 90.0,
            "resets_at_unix_seconds": received + 86_400}),
        ],
        received,
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.code, "hive.usage-allowed");
    let data = result.data.unwrap();
    assert_eq!(data["auto"]["windows"][0]["quota_pool"], "spend-limit");
    assert_eq!(data["auto"]["windows"][0]["pace"], "unknown-cadence");
    assert_eq!(data["auto"]["allowed_slots"], 2, "{data}");
    assert_eq!(status_data(&fixture)["auto"]["allowed_slots"], 2);
    assert_eq!(
        enforce(&arguments(&fixture)).unwrap().code,
        "hive.usage-allowed"
    );
}

/// A capture read at its expiry second: the sensor's `>` lets it through, the policy's `<=`
/// rejects it, and `auto` follows the policy in `enforce` and in `status` alike.
#[test]
fn a_capture_at_its_expiry_second_never_opens_automatic_slots() {
    let fixture = fixture(None);
    let windows = [("session", 300, 80.0, 600), ("weekly", 10_080, 80.0, 6_000)];
    capture_aged(fixture.project.path(), &windows, 120);
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_ne!(result.code, "hive.usage-allowed");
    let data = result.data.unwrap();
    assert_eq!(data["auto"]["allowed_slots"], 0, "{data}");
    assert_eq!(data["auto"]["reason_code"], "hive.usage-unknown-automatic");
    assert!(automatic(&fixture).is_err());
    capture_aged(fixture.project.path(), &windows, 120);
    let status = status_data(&fixture);
    assert_eq!(status["auto"]["allowed_slots"], 0, "{status}");
    assert_eq!(
        status["auto"]["reason_code"],
        "hive.usage-unknown-automatic"
    );
}

/// Plan test 80: status names the measurement class and the evidence behind it.
#[test]
fn status_reports_the_auto_answer_and_the_measurement_basis() {
    let fixture = fixture(None);
    let status_of = || {
        status(&StatusArguments {
            target: fixture.project.path().into(),
            binding: ParsedBinding {
                session_id: SESSION.into(),
                process_id: 1,
            },
            user_root: Some(fixture.user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap()
        .data
        .unwrap()
    };
    let missing = status_of();
    assert!(missing["measurement_class"].as_str().is_some());
    assert!(missing["basis"].as_str().unwrap().starts_with("claude"));
    assert_eq!(
        missing["auto"]["reason_code"],
        "hive.usage-unknown-automatic"
    );

    capture(
        fixture.project.path(),
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)],
    );
    let measured = status_of();
    assert_eq!(measured["auto"]["state"], "large-now");
    assert_eq!(measured["auto"]["allowed_slots"], 3);
}

/// Design test 24: the terminal status line cannot read per-model limits, so `auto` shows one
/// `unknown` entry with the `unknown_pace_slots` cap for every Claude model and never calls
/// that limit plentiful.
#[test]
fn twenty_four_terminal_claude_shows_per_model_limits_as_unknown() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)],
    );
    let result = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(result.code, "hive.usage-allowed");
    let data = result.data.clone().unwrap();
    let auto = &data["auto"];
    assert_eq!(auto["model_windows_readable"], false);
    let models = auto["model_windows"].as_array().unwrap();
    assert_eq!(models.len(), 1, "{auto}");
    assert_eq!(models[0]["pace"], "unknown");
    assert_eq!(models[0]["scope"], "all-models");
    assert_eq!(models[0]["unreadable"], "not-readable-here");
    assert_eq!(models[0]["slot_cap"], 2);
    let shown = format!(
        "{} {}",
        result.message,
        serde_json::to_string(&data).unwrap()
    );
    for plenty in ["넉넉", "plenty", "spare"] {
        assert!(
            !models[0].to_string().contains(plenty),
            "{plenty} in {}",
            models[0]
        );
        assert!(!result.message.contains(plenty), "{plenty} in {shown}");
    }
    let status = status_data(&fixture);
    assert_eq!(status["auto"]["model_windows"][0]["pace"], "unknown");
}

/// Design test 24a for Codex: each per-limit bucket gets its model family and pace; a bucket
/// Hive cannot read is unknown with the slot cap, never plenty.
#[test]
fn twenty_four_a_codex_buckets_are_judged_per_model() {
    use crate::usage::{ModelWindow, NormalizedSnapshot, NormalizedWindow};
    let now = now();
    let weekly = |remaining: f64, days_left: u64| NormalizedWindow {
        name: "weekly",
        quota_pool: None,
        window_minutes: Some(10_080),
        remaining_percent: remaining,
        resets_at: now + days_left * 86_400,
        recovery_signal: None,
    };
    let bucket = |id: &str, model: &str, windows: Vec<NormalizedWindow>| ModelWindow {
        limit_id: id.to_owned(),
        limit_name: None,
        model: Some(model.to_owned()),
        windows,
        rate_limit_reached_type: None,
        spend_control_reached: false,
        unreadable: None,
    };
    let mut unreadable = bucket("codex_other", "gpt-x-mini", Vec::new());
    unreadable.unreadable = Some("malformed");
    let snapshot = NormalizedSnapshot {
        sensor_id: "codex-app-server".to_owned(),
        sensor_version: "test".to_owned(),
        provider: "codex".to_owned(),
        account_digest: "digest".to_owned(),
        measured_at: now,
        expires_at: now + 60,
        source_confidence: "local".to_owned(),
        windows: vec![weekly(80.0, 3)],
        recovery: None,
        model_windows: vec![
            bucket("codex_spark", "GPT-X-Codex-Spark", vec![weekly(5.0, 6)]),
            bucket("codex_plus", "gpt-x-plus", vec![weekly(90.0, 3)]),
            unreadable,
        ],
        model_windows_read: true,
    };
    let view = super::AutoView::from_threshold(None);
    let (models, readable) = super::model_windows(&view, "codex", Some(&snapshot), now);
    assert!(readable);
    let pace = |index: usize| models[index]["pace"].as_str().unwrap().to_owned();
    assert_eq!(models[0]["family"], "gpt-x-codex-spark");
    assert_eq!(pace(0), "tight");
    assert_eq!(pace(1), "spare");
    assert_eq!(pace(2), "unknown");
    assert_eq!(models[2]["slot_cap"], 2);
    assert_eq!(models[2]["unreadable"], "malformed");
    // A host without per-model limits reports none and caps nothing.
    let (none, readable) = super::model_windows(&view, "antigravity", Some(&snapshot), now);
    assert!(none.is_empty() && readable);
}
