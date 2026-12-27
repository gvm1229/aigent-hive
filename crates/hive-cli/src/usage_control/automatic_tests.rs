//! The one automatic check (OV170-172): plan tests 49, 50, 51 and 71, and one test or more per
//! row of the design table "자동 실행 허가 검사" that runs through this function.

use super::super::auto_mode::tests::{
    arguments, capture, capture_aged, fixture, now, Fixture, SESSION,
};
use super::super::{check, relay};
use super::*;
use crate::usage_tools::reading;
use std::fs;

const HEALTHY: &[(&str, u32, f64, u64)] =
    &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)];

fn request<'a>(
    fixture: &'a Fixture,
    user: &'a Path,
    kind: AutomaticKind,
    task_id: &'a str,
    process_id: u32,
) -> AutomaticRequest<'a> {
    AutomaticRequest {
        target: fixture.project.path(),
        host: "claude",
        session_id: SESSION,
        process_id,
        user_root: Some(user),
        kind,
        task_id,
        run_id: None,
        account: None,
    }
}

fn authorize(
    fixture: &Fixture,
    kind: AutomaticKind,
    task_id: &str,
) -> Result<AutomaticAuthorization, AdapterError> {
    let user = fixture.user.path().to_path_buf();
    authorize_automatic_dispatch(&request(fixture, &user, kind, task_id, 1), |_| Ok(()))
}

fn refusal_code(result: Result<AutomaticAuthorization, AdapterError>) -> String {
    match result {
        Err(AdapterError::Safety(reason)) => reason
            .split_once(": ")
            .map_or(reason.clone(), |(code, _)| code.to_owned()),
        Err(other) => panic!("unexpected error: {other:?}"),
        Ok(answer) => panic!("automatic work passed: {}", answer.preflight.result.code),
    }
}

fn permits(fixture: &Fixture) -> usize {
    fs::read_dir(fixture.project.path().join(PERMITS)).map_or(0, Iterator::count)
}

fn owner<'a>(
    fixture: &'a Fixture,
    user: &'a Path,
    kind: AutomaticKind,
    task_id: &'a str,
    session_id: &'a str,
    process_id: u32,
) -> PermitUse<'a> {
    PermitUse {
        target: fixture.project.path(),
        host: "claude",
        session_id,
        process_id,
        user_root: Some(user),
        kind,
        task_id,
    }
}

fn set_stop_percent(fixture: &Fixture, percent: u8) {
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["usage_monitor"]["threshold_remaining_percent"] = json!(percent);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
}

/// UM-3 and OV170-329: without a measurement a typed request warns, and every automatic kind goes
/// on with a permit that says usage is unconfirmed.
#[test]
fn forty_nine_a_missing_measurement_holds_no_kind_back() {
    let fixture = fixture(None);
    let direct = check(&arguments(&fixture)).unwrap();
    assert_eq!(direct.code, "hive.usage-observation-warning");
    for kind in AutomaticKind::ALL {
        unconfirmed(&authorize(&fixture, kind, "work-1").unwrap());
    }
    assert_eq!(permits(&fixture), AutomaticKind::ALL.len());
}

fn unconfirmed(answer: &AutomaticAuthorization) {
    let permit = answer.permit.as_ref().unwrap();
    assert_eq!(permit.usage_code, "hive.usage-observation-warning");
    assert_eq!(permit.measurement_trust.as_deref(), Some("unmeasured"));
    assert_eq!(permit.report_label.as_deref(), Some("usage unconfirmed"));
    assert_eq!(permit.allowed_slots, Some(3));
}

/// UM-2: every automatic kind is refused at a threshold, and none gets a permit.
#[test]
fn um_2_every_kind_is_refused_at_a_threshold() {
    let fixture = fixture(None);
    for (windows, code) in [
        (
            [("session", 300, 20.0, 120), ("weekly", 10_080, 80.0, 120)],
            "hive.usage-auto-threshold",
        ),
        (
            [("session", 300, 80.0, 120), ("weekly", 10_080, 20.0, 120)],
            "hive.usage-auto-weekly-floor",
        ),
    ] {
        capture(fixture.project.path(), &windows);
        for kind in AutomaticKind::ALL {
            assert_eq!(refusal_code(authorize(&fixture, kind, "work-1")), code);
        }
    }
    assert_eq!(permits(&fixture), 0);
}

/// Plan test 50: a typed request's pass is not a permit for the work it hands on. The
/// delegation is checked again when it starts, by the measurement of that moment.
#[test]
fn fifty_a_typed_request_pass_never_covers_its_delegation() {
    let fixture = fixture(None);
    capture(fixture.project.path(), HEALTHY);
    let direct = check(&arguments(&fixture)).unwrap();
    assert_eq!(direct.code, "hive.usage-allowed");
    assert_eq!(permits(&fixture), 0, "a typed request issues no permit");
    let first = authorize(&fixture, AutomaticKind::Delegation, "handoff-1").unwrap();
    assert!(first.permit.is_some());
    assert_eq!(permits(&fixture), 1);
    capture_aged(fixture.project.path(), HEALTHY, 121);
    let direct = check(&arguments(&fixture)).unwrap();
    assert_eq!(direct.code, "hive.usage-observation-warning");
    unconfirmed(&authorize(&fixture, AutomaticKind::Delegation, "handoff-2").unwrap());
    capture(
        fixture.project.path(),
        &[("session", 300, 80.0, 120), ("weekly", 10_080, 3.0, 120)],
    );
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Delegation, "handoff-3")),
        "hive.usage-auto-weekly-floor"
    );
}

/// Plan test 51: a permit is spent once, by its own session, process, kind and work ID, within
/// 60 seconds and under the same policy.
#[test]
fn fifty_one_reuse_policy_change_expiry_and_other_sessions_are_refused() {
    let fixture = fixture(None);
    let user = fixture.user.path().to_path_buf();
    capture(fixture.project.path(), HEALTHY);
    let answer = authorize(&fixture, AutomaticKind::Slot, "task-a").unwrap();
    let permit = answer.permit.clone().unwrap();
    assert_eq!(permit.allowed_slots, Some(3));
    assert_eq!(permit.state, "issued");
    let code = |result: Result<PermitRecord, AdapterError>| match result {
        Err(AdapterError::Safety(reason) | AdapterError::Conflict(reason)) => {
            reason.split_once(": ").unwrap().0.to_owned()
        }
        other => panic!("unexpected: {other:?}"),
    };
    let issued = permit.issued_at_unix_millis;
    let own = owner(&fixture, &user, AutomaticKind::Slot, "task-a", SESSION, 1);
    // Another session, another process, another kind, another work ID.
    for other in [
        owner(
            &fixture,
            &user,
            AutomaticKind::Slot,
            "task-a",
            "subagent",
            1,
        ),
        owner(&fixture, &user, AutomaticKind::Slot, "task-a", SESSION, 2),
        owner(&fixture, &user, AutomaticKind::Retry, "task-a", SESSION, 1),
        owner(&fixture, &user, AutomaticKind::Slot, "task-b", SESSION, 1),
    ] {
        assert_eq!(
            code(consume_at(&other, &permit.permit_id, issued)),
            PERMIT_MISMATCH
        );
    }
    // 61 seconds later.
    assert_eq!(
        code(consume_at(&own, &permit.permit_id, issued + 61_000)),
        PERMIT_EXPIRED
    );
    // A policy change after the permit.
    set_stop_percent(&fixture, 25);
    assert_eq!(
        code(consume_at(&own, &permit.permit_id, issued)),
        PERMIT_POLICY_CHANGED
    );
    // Under the new policy a new permit is spent once.
    let answer = authorize(&fixture, AutomaticKind::Slot, "task-a").unwrap();
    let fresh = answer.spend().unwrap();
    assert_eq!(fresh.state, "consumed");
    assert_eq!(code(answer.spend()), PERMIT_USED);
    assert_eq!(
        code(consume_automatic_permit(&own, &fresh.permit_id)),
        PERMIT_USED
    );
    assert_eq!(
        code(consume_automatic_permit(
            &own,
            "sha256:0000000000000000000000000000000000000000000000000000000000000000"
        )),
        PERMIT_UNKNOWN
    );
}

/// Plan test 71, changed by OV170-329: no relay is unknown usage and holds nothing back. A relay
/// too old for its own session, or of another process, still judges as the user's newest reading
/// for 15 minutes, with the trust of a relay.
#[test]
fn seventy_one_relay_age_absence_and_other_processes() {
    let fixture = fixture(None);
    let user = fixture.user.path().to_path_buf();
    let project = fixture.project.path();
    unconfirmed(&authorize(&fixture, AutomaticKind::Scheduled, "wake-1").unwrap());
    let recorded = relay::relay_answer_for_test(project, &user, SESSION, 1, (10, 10), now() - 121);
    assert_eq!(recorded.exit_code, 0, "{}", recorded.message);
    let relayed = |answer: AutomaticAuthorization| {
        let permit = answer.permit.unwrap();
        assert_eq!(permit.usage_code, "hive.usage-allowed");
        assert_eq!(permit.measurement_trust.as_deref(), Some("agent-relayed"));
    };
    relayed(authorize(&fixture, AutomaticKind::Slot, "slot-1").unwrap());
    relay::relay_answer_for_test(project, &user, SESSION, 1, (10, 10), now());
    let answer = authorize(&fixture, AutomaticKind::Slot, "slot-1").unwrap();
    let permit = answer.permit.unwrap();
    assert_eq!(permit.measurement_trust.as_deref(), Some("agent-relayed"));
    assert!(permit.allowed_slots.is_some_and(|slots| slots <= 3));
    let other = request(&fixture, &user, AutomaticKind::Slot, "slot-2", 2);
    relayed(authorize_automatic_dispatch(&other, |_| Ok(())).unwrap());
}

/// Design row "루프 시작·반복 이어가기·재개" and `hive run resume`: zero `auto` slots refuse with
/// the `auto` code; a healthy measurement gives a permit bound to the work.
#[test]
fn loop_iteration_and_run_resume_follow_the_auto_answer() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 90.0, 60), ("weekly", 10_080, 4.0, 120)],
    );
    for kind in [AutomaticKind::LoopIteration, AutomaticKind::RunResume] {
        assert_eq!(
            refusal_code(authorize(&fixture, kind, "run-1:exec")),
            "hive.usage-auto-weekly-floor"
        );
    }
    // A refilled limit starts automatic work again in the same session.
    capture(fixture.project.path(), HEALTHY);
    let answer = authorize(&fixture, AutomaticKind::LoopIteration, "run-1:exec").unwrap();
    let permit = answer.permit.unwrap_or_else(|| {
        panic!(
            "{}: {}",
            answer.preflight.result.code, answer.preflight.result.message
        )
    });
    assert_eq!(permit.kind, "loop-iteration");
    assert_eq!(permit.task_id_digest, sha256_digest(b"run-1:exec"));
    assert_eq!(permit.usage_code, "hive.usage-allowed");
}

/// The user's own choices stay passes and are recorded on the permit.
#[test]
fn a_session_opt_out_still_passes_and_is_recorded() {
    let fixture = fixture(None);
    let session = super::super::control_session(&super::super::SessionArguments {
        target: fixture.project.path().into(),
        binding: ParsedBinding {
            session_id: SESSION.into(),
            process_id: 1,
        },
        user_root: Some(fixture.user.path().into()),
        host: Some("claude".into()),
        action: super::super::SessionAction::Disable,
        confirm_disable: true,
    })
    .unwrap();
    assert_eq!(session.exit_code, 0, "{}", session.message);
    let permit = authorize(&fixture, AutomaticKind::Lane, "lane-1")
        .unwrap()
        .permit
        .unwrap();
    assert_eq!(permit.usage_code, "hive.usage-session-bypassed");
}

/// `hive usage authorize` and `consume`: blocked answers have their own code and exit 3.
#[test]
fn the_command_issues_and_spends_one_permit() {
    let fixture = fixture(None);
    let base = |extra: &[&str]| {
        let mut list = extra
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>();
        list.extend(
            [
                "--kind",
                "advisor",
                "--task-id",
                "review-1",
                "--target",
                fixture.project.path().to_str().unwrap(),
                "--session-id",
                SESSION,
                "--process-id",
                "1",
                "--host",
                "claude",
                "--user-root",
                fixture.user.path().to_str().unwrap(),
            ]
            .map(str::to_owned),
        );
        list
    };
    let unknown = run(&base(&[])).unwrap();
    assert_eq!(unknown.code, AUTHORIZED);
    assert!(unknown.message.starts_with("usage unconfirmed: "));
    capture(
        fixture.project.path(),
        &[("session", 300, 15.0, 120), ("weekly", 10_080, 80.0, 120)],
    );
    let refused = run(&base(&[])).unwrap();
    assert_eq!(refused.code, "hive.usage-auto-threshold");
    assert_eq!(refused.exit_code, 3);
    assert_eq!(refused.data.as_ref().unwrap()["started"], false);
    capture(fixture.project.path(), HEALTHY);
    let issued = run(&base(&[])).unwrap();
    assert_eq!(issued.code, AUTHORIZED, "{}", issued.message);
    assert_eq!(
        issued.data.as_ref().unwrap()["usage_code"],
        "hive.usage-allowed"
    );
    let permit_id = issued.data.as_ref().unwrap()["permit"]["permit_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let spent = run(&base(&["consume", "--permit", &permit_id])).unwrap();
    assert_eq!(spent.code, CONSUMED);
    let again = run(&base(&["consume", "--permit", &permit_id])).unwrap();
    assert_eq!(again.code, PERMIT_USED);
    assert_eq!(again.exit_code, 3);
    assert!(run(&{
        let mut list = base(&[]);
        list[1] = "unknown-kind".to_owned();
        list
    })
    .is_err());
}

/// Old permits are removed when a new one is issued; current ones stay.
#[test]
fn permits_an_hour_past_expiry_are_pruned() {
    let fixture = fixture(None);
    capture(fixture.project.path(), HEALTHY);
    let old = authorize(&fixture, AutomaticKind::Slot, "old")
        .unwrap()
        .permit
        .unwrap();
    let path = fixture
        .project
        .path()
        .join(permit_path(&old.permit_id, false).unwrap());
    let mut aged = old.clone();
    aged.expires_at_unix_seconds = now() - PRUNE_AFTER_SECONDS - 10;
    fs::write(&path, serde_json::to_vec(&aged).unwrap()).unwrap();
    let current = authorize(&fixture, AutomaticKind::Slot, "new")
        .unwrap()
        .permit
        .unwrap();
    assert!(!path.exists());
    assert!(fixture
        .project
        .path()
        .join(permit_path(&current.permit_id, false).unwrap())
        .exists());
}

/// Row "호스트가 만드는 하위 에이전트": the hook spends one current `subagent` permit of the
/// session, found from the folder the tool runs in; never one of another session or kind.
#[test]
fn the_hook_spends_one_subagent_permit_of_its_own_session() {
    let fixture = fixture(None);
    let user = fixture.user.path().to_path_buf();
    capture(fixture.project.path(), HEALTHY);
    let nested = fixture.project.path().join("src/deep");
    fs::create_dir_all(&nested).unwrap();
    authorize(&fixture, AutomaticKind::Retry, "retry-1").unwrap();
    assert!(!spend_hook_permit(&nested, &user, "claude", SESSION, now()));
    authorize(&fixture, AutomaticKind::Subagent, "agent-1").unwrap();
    assert!(!spend_hook_permit(
        &nested,
        &user,
        "claude",
        "other-session",
        now()
    ));
    assert!(!spend_hook_permit(
        &nested,
        &user,
        "claude",
        SESSION,
        now() + PERMIT_SECONDS + 1
    ));
    assert!(spend_hook_permit(&nested, &user, "claude", SESSION, now()));
    assert!(!spend_hook_permit(&nested, &user, "claude", SESSION, now()));
}

/// OV170-188: every automatic kind stops below 10% free space and without a measurement, even
/// with healthy usage, and issues no permit; at the floor it passes as before.
#[test]
fn the_disk_floor_refuses_every_automatic_kind() {
    use hive_core::disk_floor::DiskSpace;
    let fixture = super::super::auto_mode::tests::fixture(None);
    capture(fixture.project.path(), HEALTHY);
    let space = |available_bytes| {
        Some(Ok(DiskSpace {
            available_bytes,
            total_bytes: 100,
        }))
    };
    let mut codes = Vec::new();
    for kind in [
        AutomaticKind::Slot,
        AutomaticKind::LoopIteration,
        AutomaticKind::RunResume,
    ] {
        crate::disk_space::set_fake(space(9));
        codes.push(refusal_code(authorize(&fixture, kind, "disk-1")));
        crate::disk_space::set_fake(Some(Err("no drive".to_owned())));
        codes.push(refusal_code(authorize(&fixture, kind, "disk-1")));
    }
    let before = permits(&fixture);
    crate::disk_space::set_fake(space(10));
    let passed = authorize(&fixture, AutomaticKind::LoopIteration, "disk-2");
    crate::disk_space::set_fake(None);
    assert_eq!(
        codes,
        ["hive.disk-floor", "hive.disk-unmeasured"].repeat(3),
        "{codes:?}"
    );
    assert_eq!(before, 0);
    assert!(passed.unwrap().permit.is_some());
}

/// OV170-197 and OV170-244: overclock keeps two measurement-trust limits. An unknown limit
/// length keeps `unknown_pace_slots` and the structural exception keeps its cap; the smallest
/// applies, and a measurement of known lengths keeps none, whatever `auto`'s own count says.
#[test]
fn overclock_keeps_only_the_measurement_trust_limits() {
    let known = json!({"allowed_slots": 1, "effective": {"unknown_pace_slots": 2},
        "windows": [{"cadence": "short"}, {"cadence": "long"}]});
    let unknown = json!({"allowed_slots": 3, "effective": {"unknown_pace_slots": 2},
        "windows": [{"cadence": "unknown"}, {"cadence": "long"}]});
    assert_eq!(kept_cap(None, Some(&known)), None);
    assert_eq!(kept_cap(None, None), None);
    let unmeasured = json!({"allowed_slots": 3, "unmeasurable": "no-current-value", "windows": []});
    assert_eq!(kept_cap(None, Some(&unmeasured)), None);
    assert_eq!(kept_cap(None, Some(&unknown)), Some(2));
    assert_eq!(kept_cap(Some(1), Some(&known)), Some(1));
    assert_eq!(kept_cap(Some(1), Some(&unknown)), Some(1));
}

/// OV170-298 UG-5: the automatic check obeys the user's go-ahead and the switched-off limit for every
/// kind with real slots; another session stays refused.
#[test]
fn ug_5_every_kind_passes_on_the_users_word() {
    // The second value is old and lacks a window, but its crossing holds until the reset.
    let past: &[(&str, u32, f64, u64)] =
        &[("session", 300, 15.0, 120), ("weekly", 10_080, 80.0, 120)];
    for (windows, age) in [(past, 0), (&past[..1], 600)] {
        let fixture = fixture(None);
        let user = fixture.user.path().to_path_buf();
        capture_aged(fixture.project.path(), windows, age);
        let refused = authorize(&fixture, AutomaticKind::Slot, "work-1")
            .err()
            .unwrap();
        assert!(
            refused.message().contains("hive usage monitor continue"),
            "{}",
            refused.message()
        );
        crate::usage_monitor::reminder::continue_for_test(&user, "other", false, now());
        assert!(authorize(&fixture, AutomaticKind::Slot, "work-1").is_err());
        crate::usage_monitor::reminder::continue_for_test(&user, SESSION, false, now());
        for kind in AutomaticKind::ALL {
            let permit = authorize(&fixture, kind, "work-1")
                .unwrap()
                .spend()
                .unwrap();
            assert_eq!(permit.usage_code, USER_GO_AHEAD, "{kind:?}");
            assert_eq!(permit.allowed_slots, Some(3), "{kind:?}");
        }
    }
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 0.0, 120), ("weekly", 10_080, 80.0, 120)],
    );
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "work-1")),
        "hive.usage-auto-exhausted"
    );
    crate::user_setup::set_usage_switches(fixture.user.path(), None, Some(false)).unwrap();
    assert!(authorize(&fixture, AutomaticKind::Slot, "work-1").is_ok());
}

/// OV170-318: a folder that is not a Hive project is judged by the user-wide threshold, the
/// user's word lets work start there, and nothing is written into the folder.
#[test]
fn a_folder_that_is_not_a_project_follows_the_user_setup() {
    let fixture = fixture(None);
    let folder = tempfile::tempdir().unwrap();
    let user = fixture.user.path().to_path_buf();
    let mut asked = request(&fixture, &user, AutomaticKind::Subagent, "work-1", 1);
    asked.target = folder.path();
    let relayed = |used| {
        let answer = super::super::relay_answer_for_test(
            folder.path(),
            &user,
            SESSION,
            1,
            (used, 10),
            now(),
        );
        assert_eq!(
            answer.code, "hive.usage-relay-recorded",
            "{}",
            answer.message
        );
    };
    relayed(90);
    assert_eq!(
        refusal_code(authorize_automatic_dispatch(&asked, |_| Ok(()))),
        "hive.usage-auto-threshold"
    );
    crate::usage_monitor::reminder::continue_for_test(&user, SESSION, false, now());
    let passed = authorize_automatic_dispatch(&asked, |_| Ok(())).unwrap();
    assert_eq!(passed.spend().unwrap().usage_code, USER_GO_AHEAD);
    assert!(!folder.path().join(".hive").exists());
}

/// OV170-318: a value the session sent from another folder counts for the folder the work is
/// for.
#[test]
fn a_session_value_from_another_folder_counts() {
    let fixture = fixture(None);
    let elsewhere = tempfile::tempdir().unwrap();
    unconfirmed(&authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap());
    super::super::relay_answer_for_test(
        elsewhere.path(),
        fixture.user.path(),
        SESSION,
        1,
        (10, 10),
        now(),
    );
    let permit = authorize(&fixture, AutomaticKind::Slot, "work-1")
        .unwrap()
        .permit;
    assert_eq!(permit.unwrap().usage_code, "hive.usage-allowed");
}

/// OV170-318: a check that cannot start automatic work says which answer it got and what next.
#[test]
fn an_unusable_check_names_its_reason_and_next_step() {
    let refused = unusable_refusal(&super::super::inactive_target_result("CheckUsage"), false);
    let (code, reason) = refusal_parts(&refused).unwrap();
    assert_eq!(code, CHECK_NOT_USABLE);
    assert!(reason.contains("hive.usage-not-configured"), "{reason}");
    assert!(reason.contains("not a Hive project"), "{reason}");
    assert!(reason.contains("Next: "), "{reason}");
}

/// OV170-329: the project's own line refused, so the go-ahead lasts until that limit's reset and
/// not only until the 5-hour one.
#[test]
fn a_go_ahead_covers_the_projects_own_line_until_its_reset() {
    // The session's own value refuses, or the user-level one where it has none.
    for own in [true, false] {
        let fixture = fixture(Some(30));
        let user = fixture.user.path();
        let windows: &[(&str, u32, f64, u64)] =
            &[("session", 300, 80.0, 60), ("weekly", 10_080, 25.0, 1_440)];
        if own {
            capture(fixture.project.path(), windows);
        }
        let stored = reading::ToolReading::new("claude", "claude-statusline", now())
            .with_limit(Limit::FiveHour, 80.0, now() + 3_600)
            .with_limit(Limit::Weekly, 25.0, now() + 86_400);
        assert!(reading::write(user, &stored, now()).unwrap());
        assert_eq!(
            refusal_code(authorize(&fixture, AutomaticKind::Slot, "work-1")),
            "hive.usage-auto-weekly-floor"
        );
        crate::usage_monitor::reminder::continue_for_test(user, SESSION, false, now());
        let covers = |limit: Limit, after: u64| {
            let at = now() + after;
            session_choice::read(Some(user), SESSION, at)
                .is_some_and(|choices| choices.lets_start(Some(limit), false, at))
        };
        assert!(covers(Limit::Weekly, 0) && covers(Limit::Weekly, 7_200));
        assert!(!covers(Limit::FiveHour, 7_200), "only the refusing limit");
        assert!(!covers(Limit::Weekly, 86_500), "the reset ends it");
    }
}

/// OV170-329: a refill ends the go-ahead for that limit as its reset would. The next crossing asks
/// again, and a new go-ahead counts.
#[test]
fn a_refill_ends_the_go_ahead_for_its_limit() {
    let fixture = fixture(None);
    let user = fixture.user.path();
    let (start, reset) = (now(), now() + 4 * 3_600);
    let relay = |used: (u8, u8), step: u64| {
        let at = start - 60 + step;
        let relayed = super::super::relay_answer_until_for_test(
            fixture.project.path(),
            user,
            SESSION,
            1,
            used,
            (at, reset),
        );
        assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
    };
    let go = || crate::usage_monitor::reminder::continue_for_test(user, SESSION, false, now());
    let ask = || authorize(&fixture, AutomaticKind::Slot, "work-1");
    // Weekly, then the 5-hour limit: `(used before, used after the refill, refusal)`.
    for (index, (low, code)) in [
        ((10, 97), "hive.usage-auto-weekly-floor"),
        ((90, 10), "hive.usage-auto-threshold"),
    ]
    .into_iter()
    .enumerate()
    {
        let step = index as u64 * 10;
        relay(low, step);
        assert_eq!(refusal_code(ask()), code);
        go();
        assert!(ask().is_ok(), "{code}");
        // A little more use keeps it; the refill and the next crossing do not.
        relay((low.0 + 1, low.1 + 1), step + 1);
        assert!(ask().is_ok(), "{code}");
        relay((0, 0), step + 2);
        assert!(ask().is_ok(), "{code}: full again");
        relay(low, step + 3);
        assert_eq!(refusal_code(ask()), code, "asked again");
        go();
        assert!(ask().is_ok(), "{code}: a new go-ahead");
        relay((0, 0), step + 4);
    }
}

/// A folder that refuses what the Codex app's sandbox may refuse, until it is dropped (OV170-368).
pub(crate) struct Refused(PathBuf);

/// No new file in the folder.
pub(crate) const NO_NEW_FILE: &[&str] = &["(WD)"];
/// Neither a new file, nor a removed or a changed one.
const NOTHING: &[&str] = &["(WD,DC)", "(OI)(IO)(DE,WD)"];

impl Refused {
    /// `None` where the test runs as a user no rule stops, such as root in a container.
    pub(crate) fn new(folder: PathBuf, rights: &[&str]) -> Option<Self> {
        fs::create_dir_all(&folder).unwrap();
        let refused = Self(folder);
        #[cfg(windows)]
        for right in rights {
            refused.icacls(&["/deny", &format!("*S-1-1-0:{right}")]);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = rights;
            fs::set_permissions(&refused.0, fs::Permissions::from_mode(0o555)).unwrap();
        }
        let probe = refused.0.join("probe");
        if fs::write(&probe, b"").is_ok() {
            fs::remove_file(&probe).unwrap();
            let always_holds = cfg!(windows);
            assert!(!always_holds, "the deny rule did not hold");
            return None;
        }
        Some(refused)
    }

    #[cfg(windows)]
    fn icacls(&self, arguments: &[&str]) {
        let output = std::process::Command::new("icacls")
            .arg(&self.0)
            .args(arguments)
            .args(["/T", "/C", "/Q"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

impl Drop for Refused {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            // The rule on the folder first, then what its files took from it.
            let _ = std::process::Command::new("icacls")
                .arg(&self.0)
                .args(["/remove:d", "*S-1-1-0", "/T", "/C", "/Q"])
                .output();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
}

fn change_setup(fixture: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = fixture.user.path().join(".hive/config/user-setup.yml");
    let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    change(&mut config);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
}

/// `hive usage authorize` or, with `permit`, `hive usage authorize consume` for `target`.
fn command(
    fixture: &Fixture,
    target: &Path,
    host: &str,
    kind: AutomaticKind,
    permit: Option<&str>,
) -> ActionResult {
    let mut words = Vec::new();
    if let Some(permit) = permit {
        words.extend(["consume", "--permit", permit]);
    }
    words.extend([
        "--kind",
        kind.as_str(),
        "--task-id",
        "work-1",
        "--host",
        host,
    ]);
    words.extend(["--session-id", SESSION, "--process-id", "1", "--target"]);
    words.push(target.to_str().unwrap());
    words.extend(["--user-root", fixture.user.path().to_str().unwrap()]);
    let words: Vec<String> = words.into_iter().map(str::to_owned).collect();
    run(&words)
        .unwrap_or_else(|error| super::super::failure_result("AuthorizeAutomaticWork", &error))
}

/// OV170-368: on every host and for every kind, a permit that cannot be written leaves the answer
/// as it was. In a folder that is not a Hive project the permit belongs to the user root, and the
/// folder gets no `.hive`. The Codex value needs the Codex program, so its monitor is off here.
#[test]
fn an_unwritable_permit_never_stops_the_work_on_any_host() {
    for (host, monitor) in [("claude", true), ("codex", false), ("antigravity", true)] {
        for language in ["ko", "en"] {
            let fixture = fixture(None);
            change_setup(&fixture, |config| {
                config["selected_hosts"] = json!([host]);
                config["interface_language"] = json!(language);
                config["usage_monitor"]["enabled"] = json!(monitor);
            });
            let folder = tempfile::tempdir().unwrap();
            let permits = fixture.user.path().join(PERMITS);
            let Some(refused) = Refused::new(permits.clone(), NO_NEW_FILE) else {
                return;
            };
            let kinds: &[_] = if language == "ko" {
                &AutomaticKind::ALL
            } else {
                &[AutomaticKind::Subagent]
            };
            for kind in kinds {
                let answer = command(&fixture, folder.path(), host, *kind, None);
                let context = format!("{host} {kind:?}: {}", answer.message);
                assert_eq!(
                    (answer.exit_code, answer.code),
                    (0, AUTHORIZED),
                    "{context}"
                );
                let data = answer.data.as_ref().unwrap();
                assert_eq!(data["warning_code"], PERMIT_UNSAVED, "{context}");
                assert!(data["permit"].is_null(), "{context}");
                assert!(answer.changed_paths.is_empty(), "{context}");
                let direct = if language == "ko" {
                    "`hive usage authorize consume` 없이 바로 시작"
                } else {
                    "without `hive usage authorize consume`"
                };
                assert!(answer.message.contains(direct), "{context}");
                let line = data["warning"].as_str().unwrap();
                assert!(answer.message.contains(line), "{context}");
                assert!(line.contains("usage-permits"), "{context}");
                let words = if language == "ko" {
                    "작업은 시작할 수 있음"
                } else {
                    "the work may start"
                };
                assert!(line.contains(words), "{context}");
            }
            drop(refused);
            assert_eq!(
                permits.read_dir().unwrap().count(),
                0,
                "nothing left behind"
            );
            assert!(!folder.path().join(".hive").exists());
        }
    }
}

/// OV170-368: without a user setup a plain folder gets no permit, and so no `.hive` either.
#[test]
fn a_plain_folder_without_a_user_setup_gets_no_hive_files() {
    let folder = tempfile::tempdir().unwrap();
    let user = tempfile::tempdir().unwrap();
    let asked = AutomaticRequest {
        target: folder.path(),
        host: "claude",
        session_id: SESSION,
        process_id: 1,
        user_root: Some(user.path()),
        kind: AutomaticKind::Subagent,
        task_id: "work-1",
        run_id: None,
        account: None,
    };
    let answer = authorize_automatic_dispatch(&asked, |_| Ok(()));
    assert!(!answer.is_ok_and(|answer| answer.permit.is_some()));
    assert!(!folder.path().join(".hive").exists());
}

/// OV170-368: a measured limit past the user's line still refuses when nothing can be written.
#[test]
fn an_unwritable_permit_never_turns_a_refusal_into_a_start() {
    let fixture = fixture(None);
    capture(
        fixture.project.path(),
        &[("session", 300, 80.0, 120), ("weekly", 10_080, 20.0, 120)],
    );
    let Some(_refused) = Refused::new(fixture.project.path().join(PERMITS), NO_NEW_FILE) else {
        return;
    };
    for kind in AutomaticKind::ALL {
        let answer = command(&fixture, fixture.project.path(), "claude", kind, None);
        assert_eq!(answer.exit_code, 3, "{kind:?}: {}", answer.message);
        assert_eq!(answer.code, "hive.usage-auto-weekly-floor", "{kind:?}");
    }
}

/// OV170-368: a permit that is only in memory keeps its rules: one start, and not after a changed
/// policy.
#[test]
fn an_unsaved_permit_starts_one_piece_of_work() {
    let fixture = fixture(None);
    capture(fixture.project.path(), HEALTHY);
    let Some(_refused) = Refused::new(fixture.project.path().join(PERMITS), NO_NEW_FILE) else {
        return;
    };
    let answer = authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap();
    assert!(answer.permit.as_ref().unwrap().unsaved.is_some());
    assert_eq!(answer.spend().unwrap().state, "consumed");
    assert!(answer.unsaved_warning().is_some());
    let again = answer.spend().err().unwrap();
    assert_eq!(refusal_parts(&again).unwrap().0, PERMIT_USED);

    let mut old = authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap();
    old.permit.as_mut().unwrap().expires_at_unix_seconds = now() - 1;
    let expired = old.spend().err().unwrap();
    assert_eq!(refusal_parts(&expired).unwrap().0, PERMIT_EXPIRED);

    let changed = authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap();
    set_stop_percent(&fixture, 25);
    assert!(changed.spend().is_err());
}

/// OV170-368: a permit that was written but cannot be marked as spent. Where it can be removed it
/// is gone; where nothing can change, the work starts with a warning and the same answer still
/// starts one piece of work only.
#[test]
fn a_permit_that_cannot_be_marked_as_spent_still_starts_its_work() {
    let fixture = fixture(None);
    capture(fixture.project.path(), HEALTHY);
    let folder = fixture.project.path().join(PERMITS);
    let answer = authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap();
    let id = answer.permit.as_ref().unwrap().permit_id.clone();
    let consume = || {
        command(
            &fixture,
            fixture.project.path(),
            "claude",
            AutomaticKind::Slot,
            Some(&id),
        )
    };
    {
        let Some(_refused) = Refused::new(folder.clone(), NOTHING) else {
            return;
        };
        let spent = consume();
        assert_eq!(
            (spent.exit_code, spent.code),
            (0, CONSUMED),
            "{}",
            spent.message
        );
        let data = spent.data.as_ref().unwrap();
        assert_eq!(data["warning_code"], PERMIT_UNSAVED, "{}", spent.message);
        assert_eq!(spent.changed_paths.len(), 0);
        assert!(answer.spend().unwrap().unsaved.is_some());
        assert!(answer.unsaved_warning().is_some());
        let again = answer.spend().err().unwrap();
        assert_eq!(refusal_parts(&again).unwrap().0, PERMIT_USED);
    }
    #[cfg(windows)]
    {
        let _refused = Refused::new(folder, NO_NEW_FILE).unwrap();
        let spent = consume();
        assert_eq!(spent.code, CONSUMED, "{}", spent.message);
        assert!(spent.data.as_ref().unwrap()["warning_code"].is_null());
        assert_eq!(permits(&fixture), 0, "the permit is gone");
        assert_eq!(consume().code, PERMIT_UNKNOWN);
    }
}

/// OV170-368: a folder that refuses hard links but allows a rename keeps every permit rule. The
/// error of the old way is the one the Codex app showed.
#[cfg(windows)]
#[test]
fn a_folder_without_hard_links_still_keeps_the_permit() {
    let fixture = fixture(None);
    capture(fixture.project.path(), HEALTHY);
    let folder = fixture.project.path().join(PERMITS);
    fs::create_dir_all(&folder).unwrap();
    let refused = Refused(folder.clone());
    refused.icacls(&["/deny", "*S-1-1-0:(OI)(IO)(WA)"]);
    fs::write(folder.join("probe"), b"").unwrap();
    let linked = fs::hard_link(folder.join("probe"), folder.join("link"));
    assert_eq!(linked.unwrap_err().raw_os_error(), Some(5));
    fs::remove_file(folder.join("probe")).unwrap();

    let answer = authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap();
    assert_eq!(answer.permit.as_ref().unwrap().unsaved, None);
    assert_eq!(permits(&fixture), 1, "one record and no temporary copy");
    assert_eq!(answer.spend().unwrap().unsaved, None);
    let id = &answer.permit.as_ref().unwrap().permit_id;
    let user = fixture.user.path().to_path_buf();
    let own = owner(&fixture, &user, AutomaticKind::Slot, "work-1", SESSION, 1);
    let again = consume_automatic_permit(&own, id).unwrap_err();
    assert_eq!(refusal_parts(&again).unwrap().0, PERMIT_USED);
}

/// OV170-385: `authorize` and `consume` speak the saved language; their codes stay the same.
#[test]
#[allow(clippy::too_many_lines)]
fn every_authorize_answer_speaks_the_saved_language() {
    use crate::human_output::has_hangul;
    use hive_core::disk_floor::DiskSpace;
    let answers = |language: &str| {
        let fixture = fixture(None);
        change_setup(&fixture, |config| {
            config["interface_language"] = json!(language);
        });
        capture(fixture.project.path(), HEALTHY);
        let ask = |kind, permit: Option<&str>| {
            command(&fixture, fixture.project.path(), "claude", kind, permit)
        };
        let mut all: Vec<ActionResult> = AutomaticKind::ALL
            .into_iter()
            .map(|kind| ask(kind, None))
            .collect();
        let subagent = ask(AutomaticKind::Subagent, None);
        let id = subagent.data.as_ref().unwrap()["permit"]["permit_id"]
            .as_str()
            .unwrap()
            .to_owned();
        all.push(ask(AutomaticKind::Slot, Some(&id)));
        all.push(ask(AutomaticKind::Subagent, Some(&id)));
        all.push(ask(AutomaticKind::Subagent, Some(&id)));
        all.push(ask(AutomaticKind::Subagent, Some("x")));
        let none = format!("sha256:{}", "0".repeat(64));
        all.push(ask(AutomaticKind::Subagent, Some(&none)));
        // Too late, and under another policy.
        let user = fixture.user.path().to_path_buf();
        let fresh = authorize(&fixture, AutomaticKind::Slot, "work-1").unwrap();
        let fresh = fresh.permit.unwrap();
        let own = owner(&fixture, &user, AutomaticKind::Slot, "work-1", SESSION, 1);
        let korean = language == "ko";
        let late = consume_at(&own, &fresh.permit_id, fresh.issued_at_unix_millis + 61_000);
        all.push(refused("ConsumeUsagePermit", &late.unwrap_err(), korean).unwrap());
        set_stop_percent(&fixture, 25);
        all.push(ask(AutomaticKind::Slot, Some(&fresh.permit_id)));
        for space in [
            Ok(DiskSpace {
                available_bytes: 9,
                total_bytes: 100,
            }),
            Err("no drive".to_owned()),
        ] {
            crate::disk_space::set_fake(Some(space));
            all.push(ask(AutomaticKind::Subagent, None));
        }
        crate::disk_space::set_fake(None);
        capture(
            fixture.project.path(),
            &[("session", 300, 5.0, 60), ("weekly", 10_080, 80.0, 120)],
        );
        all.push(ask(AutomaticKind::Subagent, None));
        capture_aged(fixture.project.path(), HEALTHY, 121);
        all.push(ask(AutomaticKind::Subagent, None));
        // A wrong option ends in the shared parser.
        let root = fixture.user.path().display().to_string();
        let words = ["authorize", "--kind", "x", "--user-root", &root].map(str::to_owned);
        let error = run(&words[1..]).err().unwrap();
        all.push(super::super::command_failure(
            "AuthorizeAutomaticWork",
            &error,
            &words,
        ));
        all
    };
    let (english, korean) = (answers("en"), answers("ko"));
    let codes = |all: &[ActionResult]| {
        all.iter()
            .map(|answer| (answer.code, answer.exit_code, answer.next_action.is_some()))
            .collect::<Vec<_>>()
    };
    assert_eq!(codes(&english), codes(&korean));
    for expected in [
        AUTHORIZED,
        CONSUMED,
        PERMIT_MISMATCH,
        PERMIT_USED,
        PERMIT_UNKNOWN,
        PERMIT_EXPIRED,
        PERMIT_POLICY_CHANGED,
        hive_core::disk_floor::DISK_FLOOR_CODE,
        hive_core::disk_floor::DISK_UNMEASURED_CODE,
        "hive.usage-auto-threshold",
        "hive.invalid-input",
    ] {
        assert!(
            english.iter().any(|answer| answer.code == expected),
            "{expected} is not covered"
        );
    }
    for (english, korean) in english.iter().zip(&korean) {
        assert!(!has_hangul(&english.message), "{}", english.message);
        assert!(has_hangul(&korean.message), "{}", korean.message);
        assert!(!korean.message.contains("영문 원문"), "{}", korean.message);
        assert!(!english.next_action.as_deref().is_some_and(has_hangul));
        assert!(
            korean.next_action.as_deref().is_none_or(has_hangul),
            "{:?}",
            korean.next_action
        );
    }
    let subagent = AutomaticKind::ALL
        .iter()
        .position(|kind| *kind == AutomaticKind::Subagent)
        .unwrap();
    assert!(english[subagent]
        .message
        .starts_with("this subagent may start once within 60 seconds; spend the permit with"));
    assert!(korean[subagent].message.starts_with(
        "60초 안에 한 번 시작할 수 있음: 하위 에이전트(subagent). 시작하기 바로 전에"
    ));
}

/// OV170-385: a check that starts nothing keeps its code and gets Korean words by it.
#[test]
fn a_check_that_starts_nothing_has_korean_words() {
    let mut result = super::super::inactive_target_result("CheckUsage");
    let (_, reason) = refusal_parts(&unusable_refusal(&result, true)).unwrap();
    assert!(reason.contains("Hive 프로젝트가 아닌 폴더"), "{reason}");
    assert!(reason.contains("다음 단계: "), "{reason}");
    assert_eq!(blocked_words(&result, false).0, result.message);
    result.code = super::super::POLICY_CHANGED;
    let (message, next) = blocked_words(&result, true);
    assert!(message.contains("사용량 설정이 바뀜"), "{message}");
    assert!(next.unwrap().contains("hive usage check"));
}

/// OV170-385: how usage gets measured has Korean words on every host.
#[test]
fn the_next_step_without_a_measurement_has_korean_words_on_every_host() {
    use crate::human_output::has_hangul;
    let fixture = fixture(None);
    let target = PinnedTarget::open_usage(fixture.project.path()).unwrap();
    for host in ["claude", "codex", "antigravity"] {
        let mut config =
            read_effective_config(&target, Some(fixture.user.path()), Some("claude")).unwrap();
        host.clone_into(&mut config.primary_host);
        for language in ["en", "ko"] {
            language.clone_into(&mut config.interface_language);
            let next = super::super::missing_measurement_next_action(&config, &["session"]);
            assert_eq!(has_hangul(&next), language == "ko", "{next}");
            assert_eq!(next.contains("fallback-install"), host != "antigravity");
        }
    }
}
