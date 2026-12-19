//! The one automatic check (OV170-172): plan tests 49, 50, 51 and 71, and one test or more per
//! row of the design table "자동 실행 허가 검사" that runs through this function.

use super::super::auto_mode::tests::{
    arguments, capture, capture_aged, fixture, now, Fixture, SESSION,
};
use super::super::{enforce, relay};
use super::*;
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
    config["usage_guard"]["stop_remaining_percent"] = json!(percent);
    fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
}

/// Plan test 49: with no measurement, every automatic kind is refused by this one function and
/// no permit exists, while the same request typed by the user only warns. No automatic path
/// passes on `hive.usage-observation-warning`. A Claude session's fix is a fresh relay.
#[test]
fn forty_nine_every_kind_refuses_a_missing_measurement_in_both_modes() {
    for mode in ["auto", "hard-cap"] {
        let fixture = fixture(Some(mode), None);
        let direct = enforce(&arguments(&fixture)).unwrap();
        assert_eq!(direct.code, "hive.usage-observation-warning", "{mode}");
        for kind in AutomaticKind::ALL {
            let code = refusal_code(authorize(&fixture, kind, "work-1"));
            assert_eq!(code, relay::RELAY_REQUIRED, "{mode} {}", kind.as_str());
        }
        assert_eq!(permits(&fixture), 0, "{mode}");
    }
}

/// Plan tests 33 and 59 with OV170-172: while the mode question waits, the paths that existed
/// before 0.17.0 keep warn-and-continue; the new paths are refused.
#[test]
fn pending_question_keeps_old_paths_and_refuses_new_ones() {
    let fixture = fixture(None, None);
    for kind in AutomaticKind::ALL {
        let answer = authorize(&fixture, kind, "work-1");
        match kind {
            AutomaticKind::RunResume | AutomaticKind::LoopIteration | AutomaticKind::Lane => {
                let answer = answer.unwrap();
                assert_eq!(
                    answer.preflight.result.code,
                    "hive.usage-observation-warning"
                );
                assert_eq!(
                    answer.permit.unwrap().usage_code,
                    "hive.usage-observation-warning"
                );
            }
            _ => assert_eq!(refusal_code(answer), relay::RELAY_REQUIRED, "{kind:?}"),
        }
    }
}

/// Plan test 50: a typed request's pass is not a permit for the work it hands on. The
/// delegation is checked again when it starts and refused once the measurement is old.
#[test]
fn fifty_a_typed_request_pass_never_covers_its_delegation() {
    let fixture = fixture(Some("auto"), None);
    capture(fixture.project.path(), HEALTHY);
    let direct = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(direct.code, "hive.usage-allowed");
    assert_eq!(permits(&fixture), 0, "a typed request issues no permit");
    let first = authorize(&fixture, AutomaticKind::Delegation, "handoff-1").unwrap();
    assert!(first.permit.is_some());
    assert_eq!(permits(&fixture), 1);
    capture_aged(fixture.project.path(), HEALTHY, 121);
    let direct = enforce(&arguments(&fixture)).unwrap();
    assert_eq!(direct.code, "hive.usage-observation-warning");
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Delegation, "handoff-2")),
        relay::RELAY_REQUIRED
    );
}

/// Plan test 51: a permit is spent once, by its own session, process, kind and work ID, within
/// 60 seconds and under the same policy.
#[test]
fn fifty_one_reuse_policy_change_expiry_and_other_sessions_are_refused() {
    let fixture = fixture(Some("auto"), None);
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

/// Plan test 71: a relay 121 seconds old, no relay, and another process's relay are refused.
/// A fresh relay of the own session passes with at most the relayed slot ceiling.
#[test]
fn seventy_one_relay_age_absence_and_other_sessions_are_refused() {
    let fixture = fixture(Some("auto"), None);
    let user = fixture.user.path().to_path_buf();
    let project = fixture.project.path();
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Scheduled, "wake-1")),
        relay::RELAY_REQUIRED
    );
    let recorded = relay::relay_answer_for_test(project, &user, SESSION, 1, (10, 10), now() - 121);
    assert_eq!(recorded.exit_code, 0, "{}", recorded.message);
    assert_eq!(
        refusal_code(authorize(&fixture, AutomaticKind::Slot, "slot-1")),
        relay::RELAY_REQUIRED
    );
    relay::relay_answer_for_test(project, &user, SESSION, 1, (10, 10), now());
    let answer = authorize(&fixture, AutomaticKind::Slot, "slot-1").unwrap();
    let permit = answer.permit.unwrap();
    assert_eq!(permit.measurement_trust.as_deref(), Some("agent-relayed"));
    assert!(permit.allowed_slots.is_some_and(|slots| slots <= 2));
    // The same session from another process never reads this relay.
    assert_eq!(
        refusal_code(authorize_automatic_dispatch(
            &request(&fixture, &user, AutomaticKind::Slot, "slot-2", 2),
            |_| Ok(())
        )),
        relay::SESSION_MISMATCH
    );
}

/// Design row "루프 시작·반복 이어가기·재개" and `hive run resume`: zero `auto` slots refuse with
/// the `auto` code; a healthy measurement gives a permit bound to the work.
#[test]
fn loop_iteration_and_run_resume_follow_the_auto_answer() {
    let fixture = fixture(Some("auto"), None);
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
    // A fresh session: a jump from 4% to 80% left in one session is the reset guard's case.
    let fixture = super::super::auto_mode::tests::fixture(Some("auto"), None);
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
    let fixture = fixture(Some("auto"), None);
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
        confirm_reset_guard_disable: false,
        confirm_zero_quota_guard_disable: false,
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
    let fixture = fixture(Some("auto"), None);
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
    let refused = run(&base(&[])).unwrap();
    assert_eq!(refused.code, relay::RELAY_REQUIRED);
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
    let fixture = fixture(Some("auto"), None);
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
    let fixture = fixture(Some("auto"), None);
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

/// Design "실행 중 감시의 중단 요청": a session that was given an automatic permit is one the
/// live monitor may interrupt in `auto`; a subagent permit or another session does not count.
#[test]
fn a_session_with_an_automatic_permit_is_marked_for_the_monitor() {
    let fixture = fixture(Some("auto"), None);
    capture(fixture.project.path(), HEALTHY);
    let target = PinnedTarget::open(fixture.project.path()).unwrap();
    let digest = session_digest("claude", SESSION, 1);
    assert!(!session_ran_automatic(&target, &digest, now()));
    authorize(&fixture, AutomaticKind::Subagent, "agent-1").unwrap();
    assert!(!session_ran_automatic(&target, &digest, now()));
    authorize(&fixture, AutomaticKind::LoopIteration, "loop-1").unwrap();
    assert!(session_ran_automatic(&target, &digest, now()));
    assert!(!session_ran_automatic(
        &target,
        &session_digest("claude", "other", 1),
        now()
    ));
    assert!(!session_ran_automatic(
        &target,
        &digest,
        now() + PERMIT_SECONDS + PRUNE_AFTER_SECONDS + 1
    ));
}

/// OV170-188: every automatic kind stops below 10% free space and without a measurement, even
/// with healthy usage, and issues no permit; at the floor it passes as before.
#[test]
fn the_disk_floor_refuses_every_automatic_kind() {
    use hive_core::disk_floor::DiskSpace;
    let fixture = super::super::auto_mode::tests::fixture(Some("auto"), None);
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

/// OV170-197 OC-2b: overclock keeps the measurement-trust limits. A relayed measurement keeps
/// `relayed_max_slots` (1 or 2), an unknown limit length keeps `unknown_pace_slots`, the
/// structural exception keeps its cap; the smallest applies, and a local measurement of known
/// lengths keeps none, whatever `auto`'s own count says.
#[test]
fn overclock_keeps_only_the_measurement_trust_limits() {
    let known = json!({"allowed_slots": 1, "effective": {"unknown_pace_slots": 2},
        "windows": [{"cadence": "short"}, {"cadence": "long"}]});
    let unknown = json!({"allowed_slots": 3, "effective": {"unknown_pace_slots": 2},
        "windows": [{"cadence": "unknown"}, {"cadence": "long"}]});
    assert_eq!(kept_cap(None, None, Some(&known)), None);
    assert_eq!(kept_cap(None, None, None), None);
    assert_eq!(kept_cap(None, Some(2), Some(&known)), Some(2));
    assert_eq!(
        kept_cap(None, Some(9), Some(&known)),
        Some(2),
        "clamped to 1–2"
    );
    assert_eq!(kept_cap(None, Some(1), Some(&unknown)), Some(1));
    assert_eq!(kept_cap(None, None, Some(&unknown)), Some(2));
    assert_eq!(kept_cap(Some(1), None, Some(&known)), Some(1));
}
