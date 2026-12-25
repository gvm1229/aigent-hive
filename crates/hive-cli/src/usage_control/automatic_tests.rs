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
        .join(permit_path(&old.permit_id).unwrap());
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
        .join(permit_path(&current.permit_id).unwrap())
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
    let refused = unusable_refusal(&super::super::inactive_target_result("CheckUsage"));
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
