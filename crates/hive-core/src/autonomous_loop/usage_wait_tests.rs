//! OV170-167: the `auto-wait-reset` pause, the corrected resume threshold and the three loop
//! floors (plan tests 19–21, 62, 63; test 23's real reset is proven here with shifted times).
use super::*;
use crate::usage_policy::RecoverySignal;

fn digest(seed: &str) -> String {
    sha256_digest(seed.as_bytes())
}

fn input(floor: u8) -> LoopInput {
    LoopInput {
        schema_version: 1,
        goal: LoopGoal {
            goal_id: "static-site".into(),
            title: "One static website".into(),
            document_digest: digest("goal"),
            acceptance: vec!["builds".into()],
        },
        scorecard: Scorecard {
            items: vec![
                ScoreItem {
                    id: "build".into(),
                    kind: ScoreKind::Build,
                    weight: 0.5,
                    pass_threshold: 1.0,
                },
                ScoreItem {
                    id: "review".into(),
                    kind: ScoreKind::Critique,
                    weight: 0.5,
                    pass_threshold: 0.8,
                },
            ],
        },
        budget: LoopBudget {
            max_iterations: 10,
            max_wall_seconds: 8 * 60 * 60,
            usage_floor_percent: floor,
            plateau_iterations: 3,
            repeated_failure_limit: 3,
            deadline_unix_seconds: None,
        },
        decision_points: Vec::new(),
        decision_channel: None,
        mode: LoopMode::Single,
    }
}

fn reading(
    host: &str,
    window: &str,
    remaining: f64,
    measured_at: u64,
    resets_at: u64,
) -> UsageReading {
    UsageReading {
        host: host.into(),
        window: window.into(),
        remaining_percent: remaining,
        measured_at,
        resets_at: Some(resets_at),
        recovery_signal: None,
    }
}

/// Run one iteration up to the critique, failing, so the judge decides the stop.
fn critiqued(run: &mut LoopRun, input: &LoopInput, now: u64) {
    let key = run.next_dedupe_key();
    for event in [
        LoopEvent::Continued {
            dedupe_key: key.clone(),
            worker: Provider::Claude,
            now,
            conductor_id: None,
        },
        LoopEvent::Planned {
            plan_digest: digest(&format!("p{now}")),
        },
        LoopEvent::Receipt {
            dedupe_key: key,
            receipt_digest: digest(&format!("r{now}")),
            changes_digest: digest(&format!("c{now}")),
            worker_id: None,
        },
        LoopEvent::Checked {
            scores: BTreeMap::from([("build".into(), 0.0)]),
        },
        LoopEvent::Critiqued {
            critic: Provider::Codex,
            score: 0.1,
            severe: 0,
            critic_id: None,
        },
    ] {
        run.apply(input, &event).unwrap();
    }
}

fn judged(run: &mut LoopRun, input: &LoopInput, now: u64) {
    critiqued(run, input, now);
    assert_eq!(run.judge(input, now, None, None).unwrap(), None);
}

fn wait(host: &str, until: u64, floors: Vec<LoopFloor>) -> ResetWait<'_> {
    ResetWait {
        host,
        window: "session",
        until,
        floors,
    }
}

/// After the reset at `2_000`: a new 5-hour window resets at `20_000`, weekly is healthy.
fn after_reset(at: u64) -> Vec<UsageReading> {
    vec![
        reading("claude", "session", 100.0, at, 20_000),
        reading("claude", "weekly", 60.0, at, 400_000),
    ]
}

#[test]
fn test_19_wait_reset_pauses_with_its_reason_and_resumes_only_when_every_condition_holds() {
    let input = input(10);
    let mut run = LoopRun::start("w19", &input, 0).unwrap();
    judged(&mut run, &input, 100);
    let floors = vec![LoopFloor::loop_budget(10)];
    run.pause_for_reset(&input, wait("claude", 2_000, floors), 1_000)
        .unwrap();
    // The pause record carries the reason value `auto-wait-reset`.
    let pause = run.usage_pause.clone().unwrap();
    assert_eq!(pause.reason, PauseReason::AutoWaitReset);
    assert_eq!(pause.resume_not_before, Some(2_000));
    assert_eq!(pause.window.as_deref(), Some("session"));
    let bytes = serde_json::to_value(&run).unwrap();
    assert_eq!(bytes["usage_pause"]["reason"], "auto-wait-reset");
    assert_eq!(bytes["status"]["reason"], "auto-wait-reset");
    assert_eq!(bytes["status"]["until_unix_seconds"], 2_000);
    // While waiting no new work starts: a continuation is refused.
    let key = run.next_dedupe_key();
    assert!(run
        .apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: key,
                worker: Provider::Claude,
                now: 1_500,
                conductor_id: None,
            },
        )
        .is_err());
    // Before the target time nothing resumes, whatever the gate says.
    assert!(matches!(
        usage_resume_with(&run, &input, &after_reset(1_500), &AutoGate::Clear, 1_500),
        UsageResume::Waiting {
            resume_not_before: Some(2_000),
            ..
        }
    ));
    // After it, the reset is confirmed, but `auto` must allow work again.
    let fresh = after_reset(2_050);
    for gate in [
        AutoGate::NotEvaluated,
        AutoGate::Unknown("usage is not measured".into()),
        AutoGate::Holding("auto still answers wait-reset".into()),
    ] {
        assert!(matches!(
            usage_resume_with(&run, &input, &fresh, &gate, 2_100),
            UsageResume::Waiting { .. }
        ));
    }
    // The plain resume, which has no `auto` answer, never resumes a reset wait.
    assert!(matches!(
        usage_resume(&run, &input, &fresh, 2_100),
        UsageResume::Waiting { .. }
    ));
    // A limit at a loop floor still holds the loop.
    let mut floored = fresh.clone();
    floored[1].remaining_percent = 10.0;
    assert!(matches!(
        usage_resume_with(&run, &input, &floored, &AutoGate::Clear, 2_100),
        UsageResume::Waiting { .. }
    ));
    assert_eq!(
        usage_resume_with(&run, &input, &fresh, &AutoGate::Clear, 2_100),
        UsageResume::Ready
    );
    run.resume_after_usage_reset_with(&input, &fresh, &AutoGate::Clear, 2_100)
        .unwrap();
    assert_eq!(run.status, LoopStatus::Running);
    assert!(run.usage_pause.is_none());
    // The wait does not count toward the time budget.
    assert_eq!(run.paused_seconds, 1_100);
}

#[test]
fn test_20_no_confirmed_reset_after_the_target_means_no_resume_and_a_reason() {
    let input = input(10);
    let mut run = LoopRun::start("w20", &input, 0).unwrap();
    judged(&mut run, &input, 100);
    run.pause_for_reset(&input, wait("claude", 2_000, Vec::new()), 1_000)
        .unwrap();
    let reason_of = |view: UsageResume| match view {
        UsageResume::Waiting { reason, .. } => reason,
        other => panic!("expected waiting, got {other:?}"),
    };
    // No reading after the target time.
    let stale = after_reset(1_900);
    assert!(reason_of(usage_resume_with(
        &run,
        &input,
        &stale,
        &AutoGate::Clear,
        2_100
    ))
    .contains("after the reset"));
    // The reset time was wrong: a reading after it still shows the same window.
    let same_window = vec![
        reading("claude", "session", 20.0, 2_050, 2_000),
        reading("claude", "weekly", 60.0, 2_050, 400_000),
    ];
    assert!(reason_of(usage_resume_with(
        &run,
        &input,
        &same_window,
        &AutoGate::Clear,
        2_100
    ))
    .contains("may have been wrong"));
    // The official recovery signal decides first (OV170-170).
    let mut blocked = after_reset(2_050);
    blocked[0].recovery_signal = Some(RecoverySignal::Blocked);
    assert!(matches!(
        usage_resume_with(&run, &input, &blocked, &AutoGate::Clear, 2_100),
        UsageResume::Waiting { .. }
    ));
    let mut allowed = same_window.clone();
    allowed[0].recovery_signal = Some(RecoverySignal::Allowed);
    allowed[0].remaining_percent = 100.0;
    assert_eq!(
        usage_resume_with(&run, &input, &allowed, &AutoGate::Clear, 2_100),
        UsageResume::Ready
    );
    // Another host's reset proves nothing for the waited host.
    let other_host: Vec<_> = after_reset(2_050)
        .into_iter()
        .map(|mut item| {
            item.host = "codex".into();
            item
        })
        .collect();
    assert!(matches!(
        usage_resume_with(&run, &input, &other_host, &AutoGate::Clear, 2_100),
        UsageResume::Waiting { .. }
    ));
    // Nothing changed while waiting.
    assert!(run
        .resume_after_usage_reset_with(&input, &stale, &AutoGate::Clear, 2_100)
        .is_err());
    assert!(run.usage_pause.is_some());
}

#[test]
fn test_21_no_wait_and_no_resume_when_the_deadline_comes_first_or_a_person_stopped_it() {
    // The deadline comes before the reset: the loop does not wait and stays unchanged.
    let mut late = input(10);
    late.budget.deadline_unix_seconds = Some(1_800);
    let mut run = LoopRun::start("w21", &late, 0).unwrap();
    judged(&mut run, &late, 100);
    let before = run.clone();
    let refused = run
        .pause_for_reset(&late, wait("claude", 2_000, Vec::new()), 1_000)
        .unwrap_err();
    assert!(refused.contains("deadline"), "{refused}");
    assert_eq!(run, before);
    // A deadline exactly at the reset also comes first.
    late.budget.deadline_unix_seconds = Some(2_000);
    let mut run = LoopRun::start("w21b", &late, 0).unwrap();
    judged(&mut run, &late, 100);
    assert!(run
        .pause_for_reset(&late, wait("claude", 2_000, Vec::new()), 1_000)
        .is_err());
    // A person's stop during the wait ends it for good.
    let input = input(10);
    let mut run = LoopRun::start("w21c", &input, 0).unwrap();
    judged(&mut run, &input, 100);
    run.pause_for_reset(&input, wait("claude", 2_000, Vec::new()), 1_000)
        .unwrap();
    run.apply(&input, &LoopEvent::Cancel).unwrap();
    assert_eq!(run.status, LoopStatus::Stopped(StopReason::Cancelled));
    assert_eq!(
        usage_resume_with(&run, &input, &after_reset(2_050), &AutoGate::Clear, 2_100),
        UsageResume::NotPaused
    );
    assert!(run
        .resume_after_usage_reset_with(&input, &after_reset(2_050), &AutoGate::Clear, 2_100)
        .is_err());
    // An iteration in flight is never cut: decide after it ends.
    let mut busy = LoopRun::start("w21d", &input, 0).unwrap();
    critiqued(&mut busy, &input, 100);
    assert!(busy
        .pause_for_reset(&input, wait("claude", 2_000, Vec::new()), 1_000)
        .unwrap_err()
        .contains("still running"));
    // A reset time already past is not waited for.
    let mut past = LoopRun::start("w21e", &input, 0).unwrap();
    assert!(past
        .pause_for_reset(&input, wait("claude", 900, Vec::new()), 1_000)
        .is_err());
    // A loop past its deadline after the wait never resumes.
    let mut ending = input.clone();
    ending.budget.deadline_unix_seconds = Some(3_000);
    let mut run = LoopRun::start("w21f", &ending, 0).unwrap();
    run.pause_for_reset(&ending, wait("claude", 2_000, Vec::new()), 1_000)
        .unwrap();
    assert!(matches!(
        usage_resume_with(&run, &ending, &after_reset(3_050), &AutoGate::Clear, 3_100),
        UsageResume::Never { .. }
    ));
}

#[test]
fn test_62_floor_97_resumes_at_100_only() {
    assert!((resume_needed_percent(97) - 100.0).abs() < f64::EPSILON);
    assert!((resume_needed_percent(15) - 20.0).abs() < f64::EPSILON);
    assert!((resume_needed_percent(99) - 100.0).abs() < f64::EPSILON);
    let input = input(97);
    let mut run = LoopRun::start("f62", &input, 0).unwrap();
    critiqued(&mut run, &input, 100);
    assert!(matches!(
        run.judge(&input, 1_000, Some(96), None).unwrap(),
        Some(StopReason::UsageFloor { .. })
    ));
    run.usage_pause.as_mut().unwrap().resume_not_before = Some(2_000);
    run.usage_pause.as_mut().unwrap().blocked_hosts = vec!["claude".into()];
    let limits = |remaining: f64| {
        vec![
            reading("claude", "session", remaining, 2_050, 20_000),
            reading("claude", "weekly", 100.0, 2_050, 400_000),
        ]
    };
    // Before the fix, 97 + 5 = 102 could never be reached.
    assert!(matches!(
        usage_resume(&run, &input, &limits(99.0), 2_100),
        UsageResume::Waiting { .. }
    ));
    assert_eq!(
        usage_resume(&run, &input, &limits(100.0), 2_100),
        UsageResume::Ready
    );
}

#[test]
fn test_63_the_strictest_of_the_three_floors_applies_and_is_named() {
    // Loop floor 10, weekly floor 5, project threshold 30 (raising the weekly floor in auto).
    let floors = vec![
        LoopFloor::loop_budget(10),
        LoopFloor {
            kind: FloorKind::WeeklyFloor,
            percent: 5,
            long_only: true,
        },
        LoopFloor {
            kind: FloorKind::ProjectThreshold,
            percent: 30,
            long_only: true,
        },
    ];
    // The weekly limit takes the strictest floor, the project threshold; the 5-hour limit only
    // the loop floor, since the other two apply to long limits.
    assert_eq!(
        strictest_floor(&floors, "weekly").unwrap().kind,
        FloorKind::ProjectThreshold
    );
    assert_eq!(
        strictest_floor(&floors, "session").unwrap().kind,
        FloorKind::LoopBudget
    );
    let readings = vec![
        reading("claude", "session", 25.0, 1_000, 5_000),
        reading("claude", "weekly", 28.0, 1_000, 400_000),
    ];
    let hits = floor_hits(&readings, &floors);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].1.kind, FloorKind::ProjectThreshold);
    assert_eq!(usage_blocked_hosts_by(&readings, &floors), ["claude"]);
    assert_eq!(
        usage_resume_not_before_by(&readings, &floors),
        Some(400_000)
    );
    // The judge stops the loop on that floor and the pause names it.
    let input = input(10);
    let mut run = LoopRun::start("f63", &input, 0).unwrap();
    critiqued(&mut run, &input, 100);
    let stopped = run
        .judge_with_floor(&input, 1_000, Some(25), None, Some((hits[0].1, 28)))
        .unwrap();
    assert_eq!(
        stopped,
        Some(StopReason::UsageFloor {
            remaining_percent: 28
        })
    );
    let pause = run.usage_pause.as_mut().unwrap();
    assert_eq!(pause.reason, PauseReason::UsageFloor);
    assert_eq!(
        pause.binding_floor,
        Some(BindingFloor {
            kind: FloorKind::ProjectThreshold,
            percent: 30
        })
    );
    // When the loop floor and another floor are both met, the stricter one is named.
    let mut both = LoopRun::start("f63b", &input, 0).unwrap();
    critiqued(&mut both, &input, 100);
    let weekly = LoopFloor {
        kind: FloorKind::WeeklyFloor,
        percent: 5,
        long_only: true,
    };
    both.judge_with_floor(&input, 1_000, Some(4), None, Some((weekly, 4)))
        .unwrap();
    assert_eq!(
        both.usage_pause
            .as_ref()
            .unwrap()
            .binding_floor
            .unwrap()
            .kind,
        FloorKind::LoopBudget
    );
    // Resume needs each limit at or above its own floor + 5: weekly 35, 5-hour 15.
    pause.floors = floors;
    pause.resume_not_before = Some(2_000);
    pause.blocked_hosts = vec!["claude".into()];
    let limits = |weekly: f64| {
        vec![
            reading("claude", "session", 15.0, 2_050, 20_000),
            reading("claude", "weekly", weekly, 2_050, 400_000),
        ]
    };
    assert!(matches!(
        usage_resume(&run, &input, &limits(34.0), 2_100),
        UsageResume::Waiting { .. }
    ));
    assert_eq!(
        usage_resume(&run, &input, &limits(35.0), 2_100),
        UsageResume::Ready
    );
    // An older record without floors keeps the loop floor only.
    let old: UsagePause = serde_json::from_str(r#"{"paused_at":1,"resume_not_before":2}"#).unwrap();
    assert_eq!(old.reason, PauseReason::UsageFloor);
    assert_eq!(old.floors_or_budget(&input), [LoopFloor::loop_budget(10)]);
    assert_eq!(
        serde_json::to_string(&old).unwrap(),
        r#"{"paused_at":1,"resume_not_before":2}"#
    );
}
