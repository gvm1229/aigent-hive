//! Structural-unavailability exception (OV170-173): plan tests 53–58, 68 and 73 of the
//! orchestrator design ("구조적 측정 불가 예외").

use super::super::auto_mode::tests::{
    capture, capture_aged, fixture as setup, now, Fixture, SESSION,
};
use super::super::{
    authorize_automatic_dispatch, automatic, control_session, relay, ParsedBinding, SessionAction,
    SessionArguments,
};
use super::*;
use std::fs;

const HEALTHY: &[(&str, u32, f64, u64)] =
    &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)];
const NOT_APPLICABLE: &[u8] =
    br#"{"plan": {"status": "not_applicable", "note": "Plan limits do not apply to API key usage."}}"#;
const UNAVAILABLE: &[u8] = br#"{"plan": {"status": "unavailable", "note": "Try again shortly."}}"#;

fn relay_raw(fixture: &Fixture, session: &str, process_id: u32, answer: &[u8]) {
    let result = relay::relay_raw_for_test(
        fixture.project.path(),
        fixture.user.path(),
        session,
        process_id,
        answer,
        now(),
    );
    assert_eq!(
        result.code, "hive.usage-relay-recorded",
        "{}",
        result.message
    );
}

/// A project whose session relayed `not_applicable` (an API-key desktop account).
fn structural() -> Fixture {
    let fixture = setup(None);
    relay_raw(&fixture, SESSION, 1, NOT_APPLICABLE);
    fixture
}

fn command(fixture: &Fixture, action: &str, session: &str, extra: &[&str]) -> ActionResult {
    let mut arguments = vec![
        action.to_owned(),
        "--target".to_owned(),
        fixture.project.path().display().to_string(),
        "--host".to_owned(),
        "claude".to_owned(),
        "--user-root".to_owned(),
        fixture.user.path().display().to_string(),
        "--session-id".to_owned(),
        session.to_owned(),
    ];
    arguments.extend(extra.iter().map(|value| (*value).to_owned()));
    run(&arguments).expect("exception command result")
}

fn preview(fixture: &Fixture) -> ActionResult {
    command(
        fixture,
        "grant",
        SESSION,
        &["--process-id", "1", "--kind", KIND, "--preview"],
    )
}

fn grant(fixture: &Fixture) -> ActionResult {
    let preview = preview(fixture);
    assert_eq!(
        preview.code, STRUCTURALLY_UNAVAILABLE,
        "{}",
        preview.message
    );
    let confirm = preview.data.as_ref().unwrap()["confirm"]
        .as_str()
        .unwrap()
        .to_owned();
    command(
        fixture,
        "grant",
        SESSION,
        &["--process-id", "1", "--kind", KIND, "--confirm", &confirm],
    )
}

fn authorize_as(
    fixture: &Fixture,
    session: &str,
    process_id: u32,
    kind: AutomaticKind,
    task: &str,
) -> Result<automatic::AutomaticAuthorization, AdapterError> {
    let user = fixture.user.path().to_path_buf();
    authorize_automatic_dispatch(
        &AutomaticRequest {
            target: fixture.project.path(),
            host: "claude",
            session_id: session,
            process_id,
            user_root: Some(&user),
            kind,
            task_id: task,
            run_id: None,
            account: None,
        },
        |_| Ok(()),
    )
}

fn authorize(
    fixture: &Fixture,
    kind: AutomaticKind,
    task: &str,
) -> Result<automatic::AutomaticAuthorization, AdapterError> {
    authorize_as(fixture, SESSION, 1, kind, task)
}

fn refusal_code(answer: Result<automatic::AutomaticAuthorization, AdapterError>) -> String {
    match answer {
        Err(AdapterError::Safety(reason)) => reason
            .split_once(": ")
            .map_or(reason.clone(), |(code, _)| code.to_owned()),
        Err(other) => panic!("unexpected error: {other:?}"),
        Ok(answer) => panic!("automatic work passed: {}", answer.preflight.result.code),
    }
}

fn record(fixture: &Fixture, session: &str) -> ExceptionRecord {
    let path = fixture
        .user
        .path()
        .join(record_path(&session_digest("claude", session)));
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn write_record(fixture: &Fixture, record: &ExceptionRecord) {
    let path = fixture
        .user
        .path()
        .join(record_path(&record.session_id_digest));
    fs::write(path, serde_json::to_vec(record).unwrap()).unwrap();
}

fn change_threshold(fixture: &Fixture) {
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["usage_monitor"]["threshold_remaining_percent"] = json!(25);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
}

/// Plan test 53: before the user allows it, an account with nothing to measure starts no
/// automatic work, under its own code, and `status` says the same.
#[test]
fn fifty_three_structural_environment_starts_nothing_before_the_exception() {
    let fixture = structural();
    for kind in AutomaticKind::ALL {
        assert_eq!(
            refusal_code(authorize(&fixture, kind, "work-1")),
            STRUCTURALLY_UNAVAILABLE,
            "{}",
            kind.as_str()
        );
    }
    assert!(!fixture
        .project
        .path()
        .join(".hive/runtime/usage-permits")
        .exists());
    let status = command(&fixture, "status", SESSION, &["--process-id", "1"]);
    assert_eq!(status.code, STRUCTURALLY_UNAVAILABLE, "{}", status.message);
    assert_eq!(status.exit_code, 3);
    assert_eq!(status.next_action.as_deref(), Some(GRANT_STEPS));
    // The refusal names the grant steps through the command result too.
    let refused = automatic::run(&[
        "--kind".to_owned(),
        "slot".to_owned(),
        "--task-id".to_owned(),
        "work-1".to_owned(),
        "--target".to_owned(),
        fixture.project.path().display().to_string(),
        "--session-id".to_owned(),
        SESSION.to_owned(),
        "--process-id".to_owned(),
        "1".to_owned(),
        "--host".to_owned(),
        "claude".to_owned(),
        "--user-root".to_owned(),
        fixture.user.path().display().to_string(),
    ])
    .unwrap();
    assert_eq!(refused.code, STRUCTURALLY_UNAVAILABLE);
    assert_eq!(refused.next_action.as_deref(), Some(GRANT_STEPS));
}

/// Plan test 54: with the confirmation fingerprint, up to two slots start, the third distinct
/// slot is refused, and every answer carries the "usage unconfirmed" label.
#[test]
fn fifty_four_confirmed_exception_admits_two_slots_with_the_label() {
    let fixture = structural();
    // A fingerprint the preview did not show is refused and records nothing.
    let wrong = run(&[
        "grant".to_owned(),
        "--kind".to_owned(),
        KIND.to_owned(),
        "--confirm".to_owned(),
        "sha256:0000".to_owned(),
        "--target".to_owned(),
        fixture.project.path().display().to_string(),
        "--host".to_owned(),
        "claude".to_owned(),
        "--user-root".to_owned(),
        fixture.user.path().display().to_string(),
        "--session-id".to_owned(),
        SESSION.to_owned(),
        "--process-id".to_owned(),
        "1".to_owned(),
    ]);
    assert!(matches!(wrong, Err(AdapterError::Conflict(_))));
    // Exactly one of --preview and --confirm.
    assert!(matches!(
        run(&[
            "grant".to_owned(),
            "--kind".to_owned(),
            KIND.to_owned(),
            "--session-id".to_owned(),
            SESSION.to_owned(),
            "--process-id".to_owned(),
            "1".to_owned(),
        ]),
        Err(AdapterError::Input(_))
    ));
    let preview = preview(&fixture);
    let data = preview.data.as_ref().unwrap();
    assert_eq!(data["max_slots"], 2);
    assert_eq!(data["hours"], 12);
    assert_eq!(data["report_label"], REPORT_LABEL_EN);
    assert!(data["basis"].as_str().unwrap().contains("not_applicable"));
    let granted = grant(&fixture);
    assert_eq!(granted.code, STRUCTURAL_EXCEPTION, "{}", granted.message);
    assert!(granted.message.starts_with(REPORT_LABEL_EN));
    assert_eq!(
        granted.data.as_ref().unwrap()["discord_notification"]["kind"],
        "structural-exception-granted"
    );
    let stored = record(&fixture, SESSION);
    assert_eq!(stored.state, "active");
    assert_eq!(
        stored.expires_at_unix_seconds - stored.granted_at_unix_seconds,
        12 * 3_600
    );

    for task in ["slot-a", "slot-b", "slot-a"] {
        let answer = authorize(&fixture, AutomaticKind::Slot, task).unwrap();
        let permit = answer.permit.as_ref().unwrap();
        assert_eq!(permit.usage_code, STRUCTURAL_EXCEPTION, "{task}");
        assert_eq!(permit.allowed_slots, Some(2));
        assert_eq!(permit.report_label.as_deref(), Some(REPORT_LABEL_EN));
    }
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-c")),
        STRUCTURAL_EXCEPTION
    );
    assert_eq!(record(&fixture, SESSION).slot_tasks.len(), 2);
    // Work that takes no slot still passes under the label.
    let advisor = authorize(&fixture, AutomaticKind::Advisor, "review-1").unwrap();
    assert_eq!(
        advisor.permit.unwrap().report_label.as_deref(),
        Some(REPORT_LABEL_EN)
    );
    let status = command(&fixture, "status", SESSION, &["--process-id", "1"]);
    assert_eq!(status.code, STRUCTURAL_EXCEPTION);
    assert_eq!(status.data.as_ref().unwrap()["slots_used"], 2);
    assert!(status.message.starts_with(REPORT_LABEL_EN));
    assert_eq!(report_label("ko"), "사용량 미확인 상태");
}

/// `unknown_pace_slots` below two lowers the cap; nothing raises it above two.
#[test]
fn fifty_four_slot_cap_follows_unknown_pace_slots_up_to_two() {
    let fixture = structural();
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["usage_monitor"]["auto"] = json!({"unknown_pace_slots": 1});
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    assert_eq!(preview(&fixture).data.unwrap()["max_slots"], 1);
    config["usage_monitor"]["auto"] = json!({"unknown_pace_slots": 3});
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    assert_eq!(preview(&fixture).data.unwrap()["max_slots"], 2);
}

/// Plan test 55: expiry, revoke, a policy change and an arriving measurement each end the
/// exception; afterwards the usual rules decide.
#[test]
fn fifty_five_every_end_condition_ends_the_exception() {
    // Expiry, with a configured length.
    let fixture = structural();
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["usage_monitor"]["structural_exception_hours"] = json!(3);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    grant(&fixture);
    let mut stored = record(&fixture, SESSION);
    assert_eq!(stored.hours, 3);
    stored.expires_at_unix_seconds = now() - 1;
    write_record(&fixture, &stored);
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-a")),
        STRUCTURALLY_UNAVAILABLE
    );
    let ended = record(&fixture, SESSION);
    assert_eq!(ended.state, "ended");
    assert_eq!(ended.ended_reason.as_deref(), Some("expired"));

    // Revoke.
    let fixture = structural();
    grant(&fixture);
    let revoked = command(&fixture, "revoke", SESSION, &[]);
    assert_eq!(revoked.code, REVOKED);
    assert_eq!(revoked.data.as_ref().unwrap()["revoked"], true);
    assert_eq!(record(&fixture, SESSION).state, "revoked");
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-a")),
        STRUCTURALLY_UNAVAILABLE
    );
    let again = command(&fixture, "revoke", SESSION, &[]);
    assert_eq!(again.data.unwrap()["revoked"], false);

    // A policy change.
    let fixture = structural();
    grant(&fixture);
    change_threshold(&fixture);
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-a")),
        STRUCTURALLY_UNAVAILABLE
    );
    assert_eq!(
        record(&fixture, SESSION).ended_reason.as_deref(),
        Some("policy-changed")
    );

    // A measurement arrives: the usual rules from then on, also after it is gone.
    let fixture = structural();
    grant(&fixture);
    capture(fixture.project.path(), HEALTHY);
    let usual = authorize(&fixture, AutomaticKind::Slot, "slot-a").unwrap();
    let permit = usual.permit.unwrap();
    assert_eq!(permit.usage_code, "hive.usage-allowed");
    assert_eq!(permit.report_label, None);
    assert_eq!(
        record(&fixture, SESSION).ended_reason.as_deref(),
        Some("measured")
    );
    fs::remove_file(
        fixture
            .project
            .path()
            .join(super::super::claude_capture_path(&session_digest("claude", SESSION)).unwrap()),
    )
    .unwrap();
    relay_raw(&fixture, SESSION, 1, NOT_APPLICABLE);
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-b")),
        STRUCTURALLY_UNAVAILABLE
    );
}

/// Plan test 56: a temporary failure in an environment that measures is never an exception.
#[test]
fn fifty_six_temporary_failure_is_not_eligible() {
    let fixture = setup(None);
    relay_raw(&fixture, SESSION, 1, UNAVAILABLE);
    let refused = preview(&fixture);
    assert_eq!(refused.code, NOT_ELIGIBLE, "{}", refused.message);
    assert_eq!(refused.exit_code, 3);
    assert!(refused.message.contains("temporary-failure"));
    let unknown = authorize(&fixture, AutomaticKind::Slot, "slot-a").unwrap();
    assert_eq!(
        unknown.permit.unwrap().usage_code,
        "hive.usage-observation-warning"
    );
    // An old status-line reading is a temporary failure too.
    let stale = setup(None);
    capture_aged(stale.project.path(), HEALTHY, 600);
    assert_eq!(preview(&stale).code, NOT_ELIGIBLE);
    assert!(!stale
        .user
        .path()
        .join(".hive/runtime/usage-exceptions")
        .exists());
}

/// Plan test 57: another session or a subagent cannot reuse the record, and a damaged record
/// grants nothing.
#[test]
fn fifty_seven_other_sessions_and_damaged_records_are_refused() {
    let fixture = structural();
    grant(&fixture);
    relay_raw(&fixture, "other-session", 2, NOT_APPLICABLE);
    assert_eq!(
        refusal_code(authorize_as(
            &fixture,
            "other-session",
            2,
            AutomaticKind::Slot,
            "slot-a"
        )),
        STRUCTURALLY_UNAVAILABLE
    );
    // The same session from another process (a subagent) never uses the record; Hive only knows
    // that its usage is unknown (OV170-329).
    let foreign = authorize_as(&fixture, SESSION, 9, AutomaticKind::Slot, "x").unwrap();
    assert_ne!(foreign.permit.unwrap().usage_code, STRUCTURAL_EXCEPTION);
    // A record written for another process of this session does not cover this one.
    let mut moved = record(&fixture, SESSION);
    moved.process_id = 9;
    write_record(&fixture, &moved);
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-a")),
        STRUCTURALLY_UNAVAILABLE
    );
    // Damaged.
    let path = fixture
        .user
        .path()
        .join(record_path(&session_digest("claude", SESSION)));
    fs::write(&path, b"{not json").unwrap();
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-a")),
        STRUCTURALLY_UNAVAILABLE
    );
    let status = command(&fixture, "status", SESSION, &["--process-id", "1"]);
    assert_eq!(status.code, STRUCTURALLY_UNAVAILABLE);
    assert_eq!(status.data.unwrap()["damaged"], true);
}

/// Plan test 58: the full session opt-out and the exception answer with different codes, and
/// only the exception keeps the slot cap.
#[test]
fn fifty_eight_session_bypass_and_exception_are_different() {
    let bypassed = structural();
    let disabled = control_session(&SessionArguments {
        target: bypassed.project.path().into(),
        binding: ParsedBinding {
            session_id: SESSION.into(),
            process_id: 1,
        },
        user_root: Some(bypassed.user.path().into()),
        host: Some("claude".into()),
        action: SessionAction::Disable,
        confirm_disable: true,
    })
    .unwrap();
    assert_eq!(disabled.exit_code, 0, "{}", disabled.message);
    for task in ["slot-a", "slot-b", "slot-c"] {
        let permit = authorize(&bypassed, AutomaticKind::Slot, task)
            .unwrap()
            .permit
            .unwrap();
        assert_eq!(permit.usage_code, "hive.usage-session-bypassed");
        assert_eq!(permit.allowed_slots, None);
        assert_eq!(permit.report_label, None);
    }
    // The opted-out session is not a missing measurement, so it gets no exception.
    assert_eq!(preview(&bypassed).code, NOT_ELIGIBLE);

    let excepted = structural();
    grant(&excepted);
    let permit = authorize(&excepted, AutomaticKind::Slot, "slot-a")
        .unwrap()
        .permit
        .unwrap();
    assert_eq!(permit.usage_code, STRUCTURAL_EXCEPTION);
    assert_eq!(permit.allowed_slots, Some(2));
}

/// Plan test 68: a relayed `not_applicable` is the exception's basis, `unavailable` a
/// temporary failure that is not.
#[test]
fn sixty_eight_not_applicable_is_structural_and_unavailable_is_not() {
    let fixture = structural();
    let preflight = authorize_dispatch_preflight(&fixture, SESSION, 1);
    let Verdict::Structural { basis } = verdict(&preflight, false) else {
        panic!("not_applicable must be structural");
    };
    assert!(basis.contains("plan.status=not_applicable"), "{basis}");

    let flaky = setup(None);
    relay_raw(&flaky, SESSION, 1, UNAVAILABLE);
    assert!(matches!(
        verdict(&authorize_dispatch_preflight(&flaky, SESSION, 1), false),
        Verdict::Other { .. }
    ));
}

/// Plan test 73: once the relay shipped, a desktop subscription account is measurable and
/// gets no exception.
#[test]
fn seventy_three_desktop_subscription_account_gets_no_exception() {
    let fixture = setup(None);
    let result = relay::relay_answer_for_test(
        fixture.project.path(),
        fixture.user.path(),
        SESSION,
        1,
        (10, 10),
        now(),
    );
    assert_eq!(result.code, "hive.usage-relay-recorded");
    let refused = preview(&fixture);
    assert_eq!(refused.code, NOT_ELIGIBLE, "{}", refused.message);
    assert!(refused.message.contains("measurement"));
    let status = command(&fixture, "status", SESSION, &["--process-id", "1"]);
    assert_eq!(status.code, NOT_ELIGIBLE);
}

fn authorize_dispatch_preflight(
    fixture: &Fixture,
    session: &str,
    process_id: u32,
) -> DispatchPreflight {
    dispatch_preflight(
        fixture.project.path(),
        "claude",
        session,
        process_id,
        Some(fixture.user.path()),
        None,
        |_| Ok(()),
    )
    .unwrap()
}

/// Each grant, end and revoke notice names the state in the user's language.
#[test]
fn notices_name_the_usage_unconfirmed_state() {
    use crate::discord::{structural_exception_content, StructuralExceptionEvent as Event};
    let notice = |event, language| {
        structural_exception_content(&StructuralExceptionNotice {
            event,
            project_name: "project-a",
            host_scope: "claude",
            max_slots: 2,
            expires_at: 1_900_000_000,
            reason: "expired",
            interface_language: language,
        })
    };
    for event in [Event::Granted, Event::Ended, Event::Revoked] {
        for language in ["ko", "en"] {
            crate::usage_notice::no_measurement_failure(&notice(event, language));
        }
    }
    let granted = notice(Event::Granted, "ko");
    assert_eq!(
        granted,
        "🟡 **Aigent Hive 사용량 미확인 상태 시작**\n\n🔍 사용량을 잴 대상이 없는 계정\n🤖 이번 세션만 자동 작업 허용\n👷 자리 2개까지\n\n⏰ 끝나는 때\n# <t:1900000000:F>\n2030-03-18 02:46 (UTC+09:00)\n\n📁 프로젝트  project-a\n💻 호스트  Claude Code\n\n🔧 취소  `hive usage exception revoke`"
    );
    assert_eq!(
        notice(Event::Ended, "en"),
        "⏹️ **Aigent Hive usage-unconfirmed exception ended**\n\n💬 Reason  expired\n🤖 Automatic work follows the usual rules again\n\n📁 Project  project-a\n💻 Host  Claude Code"
    );
    assert_eq!(
        notice(Event::Revoked, "ko"),
        "⏹️ **Aigent Hive 사용량 미확인 예외 취소**\n\n🙋 사용자가 자동 작업 허용을 취소함\n🤖 이제 자동 작업은 일반 규칙을 따름\n\n📁 프로젝트  project-a\n💻 호스트  Claude Code"
    );
    assert!(granted.contains("사용량 미확인 상태"), "{granted}");
    assert!(granted.contains("자리 2개"));
    assert!(granted.contains("<t:1900000000:F>"));
    assert!(notice(Event::Ended, "ko").contains("허용 시간 만료"));
    assert!(notice(Event::Revoked, "ko").contains("취소"));
    assert!(notice(Event::Granted, "en").contains("usage unconfirmed"));
    assert!(notice(Event::Ended, "en").contains("Reason  expired"));
}

/// OV170-368: the user allowed a number of slots. Where their use cannot be written the number
/// cannot be kept, so no new slot starts, with a refusal that names the file. Work without a slot
/// goes on.
#[test]
fn an_uncounted_slot_never_starts_under_the_exception() {
    let fixture = structural();
    grant(&fixture);
    let Some(_refused) = super::super::Refused::new(
        fixture.user.path().join(EXCEPTIONS),
        super::super::NO_NEW_FILE,
    ) else {
        return;
    };
    let error = authorize(&fixture, AutomaticKind::Slot, "slot-a")
        .err()
        .unwrap();
    assert_eq!(error.exit_code(), 3);
    let (code, reason) = automatic::refusal_parts(&error).unwrap();
    assert_eq!(code, STRUCTURAL_EXCEPTION);
    assert!(reason.contains("cannot be counted"), "{reason}");
    assert_eq!(record(&fixture, SESSION).slot_tasks.len(), 0);
    assert!(authorize(&fixture, AutomaticKind::Advisor, "review-1").is_ok());
}

/// OV170-385: the exception commands and the refusals around them speak the saved language.
#[test]
fn every_exception_answer_speaks_the_saved_language() {
    use crate::human_output::has_hangul;
    let answers = |language: &str| {
        let speak = |fixture: &Fixture| {
            let path = fixture.user.path().join(".hive/config/user-setup.yml");
            let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
            config["interface_language"] = json!(language);
            fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
        };
        let process = &["--process-id", "1"];
        let measured = setup(None);
        speak(&measured);
        let mut all = vec![command(&measured, "status", SESSION, process)];
        capture(measured.project.path(), HEALTHY);
        all.push(command(&measured, "status", SESSION, process));
        let fixture = setup(None);
        speak(&fixture);
        relay_raw(&fixture, SESSION, 1, NOT_APPLICABLE);
        all.push(command(&fixture, "status", SESSION, process));
        all.push(command(&fixture, "revoke", SESSION, &[]));
        all.push(preview(&fixture));
        all.push(grant(&fixture));
        all.push(command(&fixture, "status", SESSION, process));
        all.push(command(&fixture, "revoke", SESSION, &[]));
        let mut texts: Vec<(String, Option<String>)> = all
            .into_iter()
            .map(|answer| {
                (
                    format!("{}: {}", answer.code, answer.message),
                    answer.next_action,
                )
            })
            .collect();
        let error = authorize(&fixture, AutomaticKind::Slot, "work-1").err();
        texts.push((error.unwrap().message().to_owned(), None));
        grant(&fixture);
        for task in ["a", "b"] {
            assert!(authorize(&fixture, AutomaticKind::Slot, task).is_ok());
        }
        let error = authorize(&fixture, AutomaticKind::Slot, "c").err();
        texts.push((error.unwrap().message().to_owned(), None));
        texts
    };
    let (english, korean) = (answers("en"), answers("ko"));
    for ((en, en_next), (ko, ko_next)) in english.iter().zip(&korean) {
        assert_eq!(
            en.split_once(": ").unwrap().0,
            ko.split_once(": ").unwrap().0
        );
        assert!(!has_hangul(en), "{en}");
        assert!(has_hangul(ko), "{ko}");
        assert_eq!(en_next.is_some(), ko_next.is_some(), "{ko}");
        assert!(ko_next.as_deref().is_none_or(has_hangul), "{ko_next:?}");
    }
}
