//! Tests 66–72 of the orchestrator design ("에이전트 전달 측정", OV170-175).

use super::*;
use crate::usage_control::tests::write_global_config;
use serde_json::{json, Value};
use std::fs;
use std::time::Duration;

const FIXTURE: &[u8] =
    include_bytes!("../../../../tests/fixtures/usage-control/ccd-get-usage-max-2026-12-16.json");
/// 2026-12-16T08:22:00Z, when the fixture was captured.
const FIXTURE_NOW: u64 = 1_797_409_320;

struct Workspace {
    user: tempfile::TempDir,
    source: tempfile::TempDir,
}

fn temporary() -> tempfile::TempDir {
    let work = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .join("tests/work");
    fs::create_dir_all(&work).expect("owned test work directory");
    tempfile::Builder::new()
        .prefix("hive-usage-relay-")
        .tempdir_in(work)
        .expect("temporary folder")
}

/// A Hive source workspace with a Claude-selected global setup, like this repository.
fn workspace() -> Workspace {
    let user = temporary();
    write_global_config(user.path(), 20);
    let path = user.path().join(".hive/config/user-setup.yml");
    let mut global: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    global["selected_hosts"] = json!(["claude"]);
    fs::write(&path, serde_yaml::to_string(&global).unwrap()).unwrap();
    let source = temporary();
    fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
    Workspace { user, source }
}

fn set_relayed_max_slots(workspace: &Workspace, slots: u8) {
    let path = workspace.user.path().join(".hive/config/user-setup.yml");
    let mut global: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    global["usage_monitor"]["relayed_max_slots"] = json!(slots);
    fs::write(&path, serde_yaml::to_string(&global).unwrap()).unwrap();
}

fn arguments(workspace: &Workspace, session: &str, process_id: u32) -> RelayArguments {
    RelayArguments {
        target: workspace.source.path().into(),
        binding: ParsedBinding {
            session_id: session.into(),
            process_id,
        },
        user_root: Some(workspace.user.path().into()),
    }
}

fn relay_at(arguments: &RelayArguments, input: &[u8], now: u64) -> ActionResult {
    relay_bytes(arguments, input, now, u128::from(now) * 1000).expect("relay result")
}

fn iso(unix: u64) -> String {
    let days = i64::try_from(unix / 86_400).unwrap();
    let seconds = unix % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.260Z",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

/// A desktop answer shaped like the fixture, with chosen used percents and reset time.
pub(super) fn answer(five_hour_used: u8, weekly_used: u8, reset: u64) -> Vec<u8> {
    answer_with_model(five_hour_used, weekly_used, 17, reset)
}

/// [`answer`] with a chosen used percent of the `Weekly · Fable` limit (OV170-168).
pub(super) fn answer_with_model(
    five_hour_used: u8,
    weekly_used: u8,
    model_used: u8,
    reset: u64,
) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "plan": {
            "status": "ok",
            "plan": "Max",
            "windows": [
                {"label": "5-hour limit", "percentUsed": five_hour_used, "resetsAt": iso(reset), "resetsIn": "1h"},
                {"label": "Weekly \u{b7} all models", "percentUsed": weekly_used, "resetsAt": iso(reset + 86_400), "resetsIn": "1d 1h"},
                {"label": "Weekly \u{b7} Fable", "percentUsed": model_used, "resetsAt": iso(reset + 86_400), "resetsIn": "1d 1h"}
            ],
            "extraUsage": {"enabled": false, "currency": "USD"}
        }
    }))
    .unwrap()
}

fn record_path(workspace: &Workspace, arguments: &RelayArguments) -> PathBuf {
    let located = locate(arguments)
        .unwrap()
        .expect("source workspace runtime");
    workspace.user.path().join(located.relative)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn iso_helper_matches_the_fixture_clock() {
    assert_eq!(iso(FIXTURE_NOW), "2026-12-16T08:22:00.260Z");
    assert_eq!(
        usage::parse_iso8601_z(&iso(FIXTURE_NOW)).unwrap(),
        FIXTURE_NOW
    );
}

#[test]
fn sixty_six_real_answer_records_three_limits_as_agent_relayed_with_hive_time() {
    let workspace = workspace();
    let arguments = arguments(&workspace, "desktop-session", 4242);
    let result = relay_at(&arguments, FIXTURE, FIXTURE_NOW);
    assert_eq!(result.code, RECORDED, "{}", result.message);
    assert_eq!(result.exit_code, 0);
    let data = result.data.as_ref().unwrap();
    assert_eq!(data["trust"], "agent-relayed");
    assert_eq!(data["source"], "agent-relayed:ccd.get_usage");
    assert_eq!(data["plan_status"], "ok");
    assert_eq!(data["received_at_unix_seconds"], FIXTURE_NOW);
    assert_eq!(data["expires_at_unix_seconds"], FIXTURE_NOW + 120);
    let windows = data["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 3);
    assert_eq!(windows[0]["name"], "session");
    assert_eq!(windows[0]["window_minutes"], 300);
    assert_eq!(windows[0]["remaining_percent"], 70.0);
    assert_eq!(windows[1]["name"], "weekly");
    assert_eq!(windows[1]["window_minutes"], 10_080);
    assert_eq!(windows[1]["remaining_percent"], 63.0);
    assert_eq!(windows[2]["name"], "model-weekly");
    assert_eq!(windows[2]["model"], "Fable");
    // Only decision fields are stored: no plan name, extra usage or context.
    let stored = fs::read_to_string(record_path(&workspace, &arguments)).unwrap();
    for absent in [
        "Max",
        "USD",
        "Messages",
        "tokensUsed",
        "resetsIn",
        "desktop-session",
    ] {
        assert!(!stored.contains(absent), "{absent} leaked into {stored}");
    }
    assert!(stored.contains("\"trust\":\"agent-relayed\""));
    // The receive time is Hive's clock, not a time inside the answer.
    let record: RelayRecord = serde_json::from_str(&stored).unwrap();
    assert_eq!(record.received_at_unix_seconds, FIXTURE_NOW);
}

#[test]
fn sixty_six_five_hour_limit_before_its_start_is_full_and_has_no_rate() {
    let now = now_unix();
    let workspace = workspace();
    let arguments = arguments(&workspace, "fresh-window", 7);
    let input = serde_json::to_vec(&json!({"plan": {"status": "ok", "plan": "Max", "windows": [
        {"label": "5-hour limit", "percentUsed": 0},
        {"label": "Weekly \u{b7} all models", "percentUsed": 12, "resetsAt": iso(now + 86_400), "resetsIn": "1d"}
    ], "extraUsage": {"enabled": false, "currency": "USD"}}}))
    .unwrap();
    let result = relay_at(&arguments, &input, now);
    assert_eq!(result.code, RECORDED, "{}", result.message);
    let window = &result.data.as_ref().unwrap()["windows"][0];
    assert_eq!(window["not_started"], true);
    assert_eq!(window["remaining_percent"], 100.0);
    assert!(window["resets_at_unix_seconds"].is_null());
    let located = locate(&arguments).unwrap().unwrap();
    let snapshot = read_snapshot(
        &located.runtime,
        &located.binding,
        UNIX_EPOCH + Duration::from_secs(now),
    )
    .unwrap()
    .unwrap();
    assert_eq!(snapshot.source_confidence, "agent-relayed");
    assert_eq!(snapshot.windows[0].remaining_percent, 100.0);
    assert_eq!(snapshot.windows[0].resets_at, now + 18_000);
}

#[test]
fn sixty_seven_unknown_shapes_and_summaries_are_refused_without_a_record() {
    let workspace = workspace();
    let arguments = arguments(&workspace, "strict", 9);
    let past = iso(FIXTURE_NOW - 60);
    let fixture: Value = serde_json::from_slice(FIXTURE).unwrap();
    let mut unknown_top = fixture.clone();
    unknown_top["planVersion"] = json!(3);
    let mut unknown_plan = fixture.clone();
    unknown_plan["plan"]["spendLimit"] = json!({"percentUsed": 3});
    let mut unknown_window = fixture.clone();
    unknown_window["plan"]["windows"][0]["severity"] = json!("warning");
    let mut unknown_extra = fixture.clone();
    unknown_extra["plan"]["extraUsage"]["monthlyLimit"] = json!(50);
    let mut unknown_context = fixture.clone();
    unknown_context["context"]["model"] = json!("x");
    let mut over = fixture.clone();
    over["plan"]["windows"][0]["percentUsed"] = json!(101);
    let mut under = fixture.clone();
    under["plan"]["windows"][1]["percentUsed"] = json!(-1);
    let mut stale = fixture.clone();
    stale["plan"]["windows"][0]["resetsAt"] = json!(past);
    let mut unknown_label = fixture.clone();
    unknown_label["plan"]["windows"][0]["label"] = json!("Daily limit");
    let mut unknown_status = fixture.clone();
    unknown_status["plan"]["status"] = json!("degraded");
    let mut in_use_without_reset = fixture.clone();
    in_use_without_reset["plan"]["windows"][0]
        .as_object_mut()
        .unwrap()
        .remove("resetsAt");
    let mut text_percent = fixture.clone();
    text_percent["plan"]["windows"][0]["percentUsed"] = json!("30%");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "unknown top-level field",
            serde_json::to_vec(&unknown_top).unwrap(),
        ),
        (
            "unknown plan field",
            serde_json::to_vec(&unknown_plan).unwrap(),
        ),
        (
            "unknown window field",
            serde_json::to_vec(&unknown_window).unwrap(),
        ),
        (
            "unknown extraUsage field",
            serde_json::to_vec(&unknown_extra).unwrap(),
        ),
        (
            "unknown context field",
            serde_json::to_vec(&unknown_context).unwrap(),
        ),
        ("percent above 100", serde_json::to_vec(&over).unwrap()),
        ("percent below 0", serde_json::to_vec(&under).unwrap()),
        ("past reset", serde_json::to_vec(&stale).unwrap()),
        (
            "unknown limit name",
            serde_json::to_vec(&unknown_label).unwrap(),
        ),
        (
            "unknown plan status",
            serde_json::to_vec(&unknown_status).unwrap(),
        ),
        (
            "used without reset",
            serde_json::to_vec(&in_use_without_reset).unwrap(),
        ),
        (
            "percent as text",
            serde_json::to_vec(&text_percent).unwrap(),
        ),
        (
            "summary object",
            br#"{"five_hour": 30, "weekly": 37}"#.to_vec(),
        ),
        (
            "summary percent",
            br#"{"plan": {"status": "ok", "fiveHour": 30}}"#.to_vec(),
        ),
        ("bare number", b"30".to_vec()),
        ("prose", b"5-hour 30% used, weekly 37% used".to_vec()),
        (
            "duplicate key",
            br#"{"plan": {"status": "ok", "status": "ok"}}"#.to_vec(),
        ),
        ("empty", Vec::new()),
        ("oversized", vec![b' '; MAX_RELAY_BYTES + 1]),
    ];
    for (name, input) in cases {
        let result = relay_at(&arguments, &input, FIXTURE_NOW);
        assert_eq!(result.code, SCHEMA_UNKNOWN, "{name}: {}", result.message);
        assert_eq!(result.exit_code, 4, "{name}");
        assert_eq!(result.data.as_ref().unwrap()["recorded"], false);
        assert!(result
            .next_action
            .as_deref()
            .is_some_and(|action| action.contains("hive update --check")));
        assert!(result.changed_paths.is_empty(), "{name}");
    }
    assert!(!record_path(&workspace, &arguments).exists());
}

#[test]
fn sixty_seven_a_new_field_gets_its_own_code_naming_the_field() {
    let workspace = workspace();
    let arguments = arguments(&workspace, "new-field", 9);
    let mut answer: Value = serde_json::from_slice(FIXTURE).unwrap();
    answer["plan"]["windows"][0]["burnRate"] = json!(1.5);
    let result = relay_at(
        &arguments,
        &serde_json::to_vec(&answer).unwrap(),
        FIXTURE_NOW,
    );
    assert_eq!(result.code, "hive.usage-relay-schema-unknown");
    assert!(result.message.contains("burnRate"), "{}", result.message);
    assert_eq!(
        result.data.as_ref().unwrap()["known_schema_revisions"],
        json!(KNOWN_SCHEMA_REVISIONS)
    );
}

#[test]
fn sixty_eight_not_applicable_and_unavailable_are_recorded_apart() {
    let now = now_unix();
    let workspace = workspace();
    let not_applicable = arguments(&workspace, "api-key-session", 11);
    let result = relay_at(
        &not_applicable,
        br#"{"plan": {"status": "not_applicable", "note": "Plan limits do not apply to API key usage."}}"#,
        now,
    );
    assert_eq!(result.code, RECORDED, "{}", result.message);
    let data = result.data.as_ref().unwrap();
    assert_eq!(data["measurement"], "no-measurement-target");
    assert_eq!(data["note"], "Plan limits do not apply to API key usage.");
    let located = locate(&not_applicable).unwrap().unwrap();
    let sampled = UNIX_EPOCH + Duration::from_secs(now);
    assert_eq!(
        read_snapshot(&located.runtime, &located.binding, sampled),
        Err(usage::SensorError::NotApplicable)
    );

    let unavailable = arguments(&workspace, "flaky-session", 12);
    let result = relay_at(
        &unavailable,
        br#"{"plan": {"status": "unavailable", "note": "Try again shortly."}}"#,
        now,
    );
    assert_eq!(result.code, RECORDED);
    assert_eq!(
        result.data.as_ref().unwrap()["measurement"],
        "temporary-failure"
    );
    let located = locate(&unavailable).unwrap().unwrap();
    assert_eq!(
        read_snapshot(&located.runtime, &located.binding, sampled),
        Err(usage::SensorError::Unavailable)
    );
    // A status other than ok that still carries windows is not a known shape.
    let mixed = relay_at(
        &unavailable,
        br#"{"plan": {"status": "unavailable", "windows": [{"label": "5-hour limit", "percentUsed": 0}]}}"#,
        now,
    );
    assert_eq!(mixed.code, SCHEMA_UNKNOWN);
}

#[test]
fn sixty_nine_a_drop_before_reset_is_rejected_and_exhaustion_applies_at_once() {
    let now = now_unix();
    let reset = now + 3_600;
    let workspace = workspace();
    let arguments = arguments(&workspace, "regression", 13);
    assert_eq!(
        relay_at(&arguments, &answer(40, 50, reset), now).code,
        RECORDED
    );
    let path = record_path(&workspace, &arguments);
    let before = fs::read(&path).unwrap();
    let dropped = relay_at(&arguments, &answer(31, 50, reset), now + 1);
    assert_eq!(dropped.code, REGRESSION, "{}", dropped.message);
    assert_eq!(dropped.exit_code, 3);
    let data = dropped.data.as_ref().unwrap();
    assert_eq!(data["window"], "session");
    assert_eq!(data["previous_used_percent"], 40.0);
    assert_eq!(data["relayed_used_percent"], 31.0);
    assert_eq!(
        fs::read(&path).unwrap(),
        before,
        "a rejected relay keeps the record"
    );
    // Two points of rounding noise pass; exhaustion is applied at once.
    assert_eq!(
        relay_at(&arguments, &answer(38, 50, reset), now + 2).code,
        RECORDED
    );
    let exhausted = relay_at(&arguments, &answer(100, 50, reset), now + 3);
    assert_eq!(exhausted.code, RECORDED);
    assert_eq!(
        exhausted.data.as_ref().unwrap()["windows"][0]["remaining_percent"],
        0.0
    );
}

fn status_at(arguments: &RelayArguments, now: u64) -> ActionResult {
    status(arguments, now).expect("status result")
}

#[test]
fn seventy_a_relay_admits_up_to_its_setting_and_a_local_measurement_three() {
    let now = now_unix();
    let workspace = workspace();
    let arguments = arguments(&workspace, "slots", 21);
    relay_at(&arguments, &answer(10, 10, now + 3_600), now);
    let admitted = status_at(&arguments, now + 1);
    assert_eq!(admitted.code, CURRENT, "{}", admitted.message);
    let data = admitted.data.as_ref().unwrap();
    assert_eq!(data["trust"], "agent-relayed");
    assert_eq!(data["max_slots"], 3);
    set_relayed_max_slots(&workspace, 1);
    assert_eq!(status_at(&arguments, now + 1).data.unwrap()["max_slots"], 1);
    // The same value from a local measurement admits three.
    let local = usage::NormalizedSnapshot {
        sensor_id: "claude-statusline".into(),
        sensor_version: "2.1.0".into(),
        provider: "claude".into(),
        account_digest: "sha256:x".into(),
        measured_at: now,
        expires_at: now + 120,
        source_confidence: "local".into(),
        windows: Vec::new(),
        recovery: None,
        model_windows: Vec::new(),
        model_windows_read: false,
    };
    assert_eq!(
        slot_admission(true, &Ok(Some(local)), 2),
        Ok(SlotAdmission {
            trust: MeasurementTrust::Local,
            max_slots: 3
        })
    );
}

#[test]
fn seventy_relayed_max_slots_setting_accepts_one_to_three_only() {
    let workspace = workspace();
    set_relayed_max_slots(&workspace, 4);
    assert!(crate::usage_tools::load_config(workspace.user.path()).is_none());
    set_relayed_max_slots(&workspace, 3);
    assert_eq!(
        crate::usage_tools::load_config(workspace.user.path())
            .unwrap()
            .usage_monitor
            .relayed_max_slots,
        Some(3)
    );
}

#[test]
fn seventy_one_old_missing_or_foreign_relays_are_refused() {
    let now = now_unix();
    let workspace = workspace();
    let own = arguments(&workspace, "owner", 31);
    // No relay at all.
    let missing = status_at(&own, now);
    assert_eq!(missing.code, RELAY_REQUIRED);
    assert_eq!(missing.exit_code, 3);
    assert_eq!(missing.data.as_ref().unwrap()["max_slots"], 0);
    assert!(missing
        .next_action
        .as_deref()
        .is_some_and(|action| !action.contains("get_usage")));
    // 121 seconds after the relay.
    relay_at(&own, &answer(10, 10, now + 3_600), now);
    assert_eq!(status_at(&own, now + 120).code, CURRENT);
    assert_eq!(status_at(&own, now + 121).code, RELAY_REQUIRED);
    // Another session never reads this relay.
    let other_session = arguments(&workspace, "subagent", 31);
    assert_eq!(status_at(&other_session, now + 1).code, RELAY_REQUIRED);
    // Another process of the same session cannot relay or read it.
    let other_process = arguments(&workspace, "owner", 32);
    assert_eq!(
        relay_at(&other_process, &answer(10, 10, now + 3_600), now + 2).code,
        SESSION_MISMATCH
    );
    assert_eq!(status_at(&other_process, now + 2).code, SESSION_MISMATCH);
}

#[test]
fn seventy_two_local_measurement_leads_and_the_more_cautious_value_applies() {
    let window = |remaining| usage::NormalizedWindow {
        name: "session",
        quota_pool: None,
        window_minutes: Some(300),
        remaining_percent: remaining,
        resets_at: 9_999,
        recovery_signal: None,
    };
    let snapshot = |sensor: &str, confidence: &str, remaining| usage::NormalizedSnapshot {
        sensor_id: sensor.into(),
        sensor_version: "1".into(),
        provider: "claude".into(),
        account_digest: "sha256:x".into(),
        measured_at: 1,
        expires_at: 121,
        source_confidence: confidence.into(),
        windows: vec![window(remaining)],
        recovery: None,
        model_windows: Vec::new(),
        model_windows_read: false,
    };
    let lowered = combine(
        Ok(snapshot("claude-statusline", "local", 60.0)),
        Ok(Some(snapshot(SENSOR_ID, "agent-relayed", 40.0))),
    )
    .unwrap();
    assert_eq!(lowered.sensor_id, "claude-statusline");
    assert_eq!(lowered.source_confidence, "local");
    assert_eq!(lowered.windows[0].remaining_percent, 40.0);
    let kept = combine(
        Ok(snapshot("claude-statusline", "local", 40.0)),
        Ok(Some(snapshot(SENSOR_ID, "agent-relayed", 90.0))),
    )
    .unwrap();
    assert_eq!(kept.windows[0].remaining_percent, 40.0);
    // A broken or old relay never hides a valid local measurement.
    assert_eq!(
        combine(
            Ok(snapshot("claude-statusline", "local", 50.0)),
            Err(usage::SensorError::RelayRequired)
        )
        .unwrap()
        .windows[0]
            .remaining_percent,
        50.0
    );
    // Without a local measurement, an old relay is its own cause.
    assert_eq!(
        combine(
            Err(usage::SensorError::Unavailable),
            Err(usage::SensorError::RelayRequired)
        ),
        Err(usage::SensorError::RelayRequired)
    );
}

#[test]
fn check_reads_a_fresh_relay_and_names_an_old_one() {
    use crate::usage_control::{check, CheckArguments};
    let now = now_unix();
    let workspace = workspace();
    let check_arguments = |session: &str| CheckArguments {
        target: workspace.source.path().into(),
        binding: ParsedBinding {
            session_id: session.into(),
            process_id: 41,
        },
        account_digest: None,
        user_root: Some(workspace.user.path().into()),
        host: Some("claude".into()),
    };
    let fresh = arguments(&workspace, "desktop", 41);
    relay_at(&fresh, &answer(30, 37, now + 3_600), now);
    let allowed = check(&check_arguments("desktop")).unwrap();
    assert_eq!(allowed.code, "hive.usage-allowed", "{}", allowed.message);

    let old = arguments(&workspace, "desktop-old", 41);
    relay_at(&old, &answer(30, 37, now + 3_600), now - 200);
    // The user's newest reading answers for it (OV170-329); without one, the cause is named.
    let shared = check(&check_arguments("desktop-old")).unwrap();
    assert_eq!(shared.code, "hive.usage-allowed", "{}", shared.message);
    let stored = ".hive/runtime/usage-readings/tools/claude.json";
    fs::remove_file(workspace.user.path().join(stored)).unwrap();
    let warned = check(&check_arguments("desktop-old")).unwrap();
    assert_eq!(
        warned.code, "hive.usage-observation-warning",
        "{}",
        warned.message
    );
    assert_eq!(
        warned.data.as_ref().unwrap()["observation_cause"],
        "relay-required"
    );
    assert!(warned
        .next_action
        .as_deref()
        .is_some_and(|action| !action.contains("hive usage relay")));
}

/// OV170-171: the decision never depends on the plan name. A Team or seat-based Enterprise
/// answer with the same limit windows records the same three limits as the Max fixture; the
/// real Team/Enterprise answer shape stays unverified until one is captured.
#[test]
fn team_and_enterprise_plan_names_record_like_max() {
    for plan in ["Team", "Enterprise"] {
        let workspace = workspace();
        let arguments = arguments(&workspace, "desktop-session", 4242);
        let mut value: Value = serde_json::from_slice(FIXTURE).unwrap();
        value["plan"]["plan"] = json!(plan);
        let input = serde_json::to_vec(&value).unwrap();
        let result = relay_at(&arguments, &input, FIXTURE_NOW);
        assert_eq!(result.code, RECORDED, "{plan}: {}", result.message);
        let windows = result.data.as_ref().unwrap()["windows"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(windows, 3, "{plan}");
        let stored = fs::read_to_string(record_path(&workspace, &arguments)).unwrap();
        assert!(!stored.contains(plan), "{plan} leaked into {stored}");
    }
}

/// OV170-171: the real answer for an archived or processless idle session (2026-12-17) keeps
/// the plan limits and reports only the context as unavailable; the plan is still recorded.
#[test]
fn unavailable_context_of_a_processless_session_still_records_the_plan() {
    let workspace = workspace();
    let arguments = arguments(&workspace, "desktop-session", 4242);
    let mut value: Value = serde_json::from_slice(FIXTURE).unwrap();
    value["context"] = json!({
        "session": "local_00000000-0000-0000-0000-000000000000",
        "status": "unavailable",
        "note": "That session has no running Claude Code process (an idle session lets it go, an archived one never has one, a starting one is not ready), so its context window cannot be read until its next message."
    });
    let input = serde_json::to_vec(&value).unwrap();
    let result = relay_at(&arguments, &input, FIXTURE_NOW);
    assert_eq!(result.code, RECORDED, "{}", result.message);
    let windows = result.data.as_ref().unwrap()["windows"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(windows, 3);
}

/// OV170-180 (design test 78): the answer's `context` never changes the usage record or the
/// slot answer; in a folder without a slot record it is reported, not written.
#[test]
fn seventy_eight_the_context_never_changes_the_usage_record() {
    let workspace = workspace();
    let arguments = arguments(&workspace, "desktop-session", 4242);
    let mut stored = Vec::new();
    for (tokens, percent) in [(97_549, 24), (396_000, 99)] {
        let mut value: Value = serde_json::from_slice(FIXTURE).unwrap();
        value["context"]["tokensUsed"] = json!(tokens);
        value["context"]["percentUsed"] = json!(percent);
        let result = relay_at(
            &arguments,
            &serde_json::to_vec(&value).unwrap(),
            FIXTURE_NOW,
        );
        assert_eq!(result.code, RECORDED, "{}", result.message);
        let report = &result.data.as_ref().unwrap()["session_context"];
        assert_eq!(report["source"], "ccd.get_usage", "{report}");
        assert_eq!(report["reason"], "no-slot-record", "{report}");
        let record = fs::read(record_path(&workspace, &arguments)).unwrap();
        let status = status_at(&arguments, FIXTURE_NOW + 1);
        stored.push((record, status.code, status.data));
    }
    assert_eq!(stored[0], stored[1]);
}

/// OV170-180: `"session": "self"` is the relaying session; another session's answer is kept for
/// the session it names. A context the record cannot use is reported, and the plan still counts.
#[test]
fn a_context_is_kept_for_the_session_it_names() {
    use hive_core::session_context::{context_file_name, desktop_reading, SessionContextRecord};
    let root = temporary();
    let project = root.path().join("project");
    fs::create_dir_all(project.join(".git")).unwrap();
    fs::create_dir_all(project.join(".hive")).unwrap();
    let direct = RelayArguments {
        target: project.clone(),
        binding: ParsedBinding {
            session_id: "relaying-session".into(),
            process_id: 7,
        },
        user_root: None,
    };
    let reading = desktop_reading("ok", Some(10), Some(100), Some(10.0), None).unwrap();
    let folder = project.join(".hive/runtime/orchestrator/context");
    for (named, kept) in [
        ("self", "relaying-session"),
        ("local_other-session", "local_other-session"),
    ] {
        let report = record_context(&direct, Ok((named.to_owned(), reading.clone())), 5);
        assert_eq!(report["recorded"], true, "{report}");
        let record: SessionContextRecord =
            serde_json::from_slice(&fs::read(folder.join(context_file_name(kept))).unwrap())
                .unwrap();
        assert_eq!(record.reading, reading);
    }
    let refused = record_context(&direct, Err("context tokensUsed is missing".into()), 5);
    assert_eq!(refused["reason"], "shape-unknown", "{refused}");

    let workspace = workspace();
    let relay = arguments(&workspace, "desktop-session", 4242);
    let mut value: Value = serde_json::from_slice(FIXTURE).unwrap();
    value["context"]
        .as_object_mut()
        .unwrap()
        .remove("tokensUsed");
    let result = relay_at(&relay, &serde_json::to_vec(&value).unwrap(), FIXTURE_NOW);
    assert_eq!(result.code, RECORDED, "{}", result.message);
    assert_eq!(
        result.data.as_ref().unwrap()["session_context"]["reason"],
        "shape-unknown"
    );
}

/// OV170-235: in the Hive source repository a relayed reading admits a worker slot, and the
/// relay and the permit stay in the user root, so the source gets no `.hive` folder.
#[test]
fn a_relay_admits_a_slot_in_the_hive_source_repository() {
    let now = now_unix();
    let workspace = workspace();
    let arguments = arguments(&workspace, "source-slot", 23);
    assert_eq!(
        relay_at(&arguments, &answer(10, 10, now + 3_600), now).code,
        RECORDED
    );
    let request = crate::usage_control::AutomaticRequest {
        target: workspace.source.path(),
        host: "claude",
        session_id: "source-slot",
        process_id: 23,
        user_root: Some(workspace.user.path()),
        kind: crate::usage_control::AutomaticKind::Slot,
        task_id: "s-1",
        run_id: None,
        account: None,
    };
    let authorization =
        crate::usage_control::authorize_automatic_dispatch(&request, |_| Ok(())).expect("judged");
    assert!(
        authorization.permit.is_some(),
        "{}",
        authorization.preflight.result.message
    );
    authorization.spend().expect("spent");
    assert!(!workspace.source.path().join(".hive").exists());
    assert!(workspace
        .user
        .path()
        .join(".hive/runtime/usage-permits")
        .is_dir());
}

/// OV170-245: a session that once had a local reading and then lost it (the mod is off, or the
/// status line stopped) falls back to a fresh relay instead of staying "stale" for good.
#[test]
fn a_fresh_relay_stands_in_for_an_old_local_reading() {
    let now = now_unix();
    let workspace = workspace();
    let arguments = arguments(&workspace, "source-stale", 29);
    assert_eq!(
        relay_at(&arguments, &answer(10, 10, now + 3_600), now).code,
        RECORDED
    );
    let relayed = record_path(&workspace, &arguments);
    let local = relayed
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap()
        .join(relayed.file_name().unwrap());
    let digest: Value = serde_json::from_slice(&fs::read(&relayed).unwrap()).unwrap();
    let received = now - 600;
    let window = |name: &str, minutes: u64| json!({"name": name, "window_minutes": minutes, "remaining_percent": 80.0, "resets_at_unix_seconds": now + 3_600});
    let capture = json!({
        "schema_version": 1,
        "sensor_id": "claude-statusline",
        "sensor_version": "2.1.354",
        "host_scope": "claude",
        "session_id_digest": digest["session_id_digest"],
        "received_at_unix_seconds": received,
        "received_at_unix_millis": received * 1_000,
        "expires_at_unix_seconds": received + 120,
        "windows": [window("session", 300), window("weekly", 10_080)],
    });
    fs::write(&local, serde_json::to_vec(&capture).unwrap()).unwrap();
    let request = |session: &'static str| crate::usage_control::AutomaticRequest {
        target: workspace.source.path(),
        host: "claude",
        session_id: session,
        process_id: 29,
        user_root: Some(workspace.user.path()),
        kind: crate::usage_control::AutomaticKind::Slot,
        task_id: "s-1",
        run_id: None,
        account: None,
    };
    let authorization =
        crate::usage_control::authorize_automatic_dispatch(&request("source-stale"), |_| Ok(()))
            .expect("judged");
    assert!(
        authorization.permit.is_some(),
        "{}",
        authorization.preflight.result.message
    );
    authorization.spend().expect("spent");

    // Without a fresh relay the old local reading stays old, and other local faults still lead.
    assert_eq!(
        combine(Err(usage::SensorError::Stale), Ok(None)),
        Err(usage::SensorError::Stale)
    );
    assert_eq!(
        combine(
            Err(usage::SensorError::Stale),
            Err(usage::SensorError::RelayRequired)
        ),
        Err(usage::SensorError::RelayRequired)
    );
}

/// OV170-234 defect 1: the host hook reads only the user root's per-tool reading, so a relay
/// must also land there; otherwise the desktop app is always "unknown" to the hook. Only the
/// 5-hour and all-models weekly limits are kept, in remaining percent.
#[test]
fn ov170_234_a_relay_also_updates_the_reading_the_host_hook_reads() {
    use crate::usage_tools::reading::{self, Limit};
    let workspace = workspace();
    let arguments = arguments(&workspace, "desktop-hook", 4242);
    let result = relay_at(&arguments, FIXTURE, FIXTURE_NOW);
    assert_eq!(result.code, RECORDED, "{}", result.message);
    let stored = reading::read(workspace.user.path(), "claude").expect("hook reading");
    assert_eq!(stored.source, "agent-relayed:ccd.get_usage");
    assert_eq!(stored.observed_at_unix_seconds, FIXTURE_NOW);
    assert_eq!(
        stored.limit(Limit::FiveHour).unwrap().remaining_percent,
        70.0
    );
    assert_eq!(stored.limit(Limit::Weekly).unwrap().remaining_percent, 63.0);
    assert!(stored.limit(Limit::Weekly).unwrap().resets_at_unix_seconds > FIXTURE_NOW);
    // OV170-258: the wrap-up reminder tells known paid usage from possible paid usage.
    assert_eq!(stored.paid_usage_on, Some(false));
}

fn speak(workspace: &Workspace, language: &str) {
    let path = workspace.user.path().join(".hive/config/user-setup.yml");
    let mut global: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    global["interface_language"] = json!(language);
    fs::write(&path, serde_yaml::to_string(&global).unwrap()).unwrap();
}

/// OV170-405: every relay result speaks the saved language; codes and data stay the same.
#[test]
fn relay_results_speak_the_saved_language() {
    let now = now_unix();
    let reset = now + 3_600;
    for language in ["en", "ko"] {
        let workspace = workspace();
        speak(&workspace, language);
        let own = arguments(&workspace, "spoken", 31);
        let missing = status_at(&own, now);
        let recorded = relay_at(&own, &answer(40, 50, reset), now);
        let results = [
            (missing, RELAY_REQUIRED, "no relay", "전달된 값도 없음"),
            (recorded, RECORDED, "is recorded", "120초 동안"),
            (
                status_at(&own, now + 1),
                CURRENT,
                "admits up to 3",
                "3개까지",
            ),
            (
                relay_at(&own, &answer(31, 50, reset), now + 1),
                REGRESSION,
                "from 40% to 31%",
                "40%에서 31%로",
            ),
            (
                relay_at(
                    &arguments(&workspace, "spoken", 32),
                    &answer(41, 50, reset),
                    now + 1,
                ),
                SESSION_MISMATCH,
                "another process",
                "다른 프로세스",
            ),
            (
                relay_at(&own, br#"{"plan": 1}"#, now),
                SCHEMA_UNKNOWN,
                "does not know",
                "모르는 형식",
            ),
        ];
        for (result, code, english, korean) in results {
            assert_eq!(result.code, code, "{}", result.message);
            let shown = if language == "ko" { korean } else { english };
            assert!(result.message.contains(shown), "{}", result.message);
            for text in [Some(&result.message), result.next_action.as_ref()]
                .into_iter()
                .flatten()
            {
                assert_eq!(
                    crate::human_output::has_hangul(text),
                    language == "ko",
                    "{text}"
                );
            }
        }
    }
}
