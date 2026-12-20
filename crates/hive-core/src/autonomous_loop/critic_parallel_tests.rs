//! OV170-159: independent critique rules (decision 16) and the parallel loop mode.
use super::*;
use crate::host_receipt::{bundle_fingerprint, fingerprint};

fn digest(seed: &str) -> String {
    sha256_digest(seed.as_bytes())
}

fn input(mode: LoopMode) -> LoopInput {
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
            usage_floor_percent: 15,
            plateau_iterations: 3,
            repeated_failure_limit: 3,
            deadline_unix_seconds: None,
        },
        decision_points: Vec::new(),
        decision_channel: None,
        mode,
    }
}

fn continued(run: &mut LoopRun, input: &LoopInput, now: u64) -> String {
    let key = run.next_dedupe_key();
    run.apply(
        input,
        &LoopEvent::Continued {
            dedupe_key: key.clone(),
            worker: Provider::Claude,
            now,
            conductor_id: Some("conductor-1".into()),
        },
    )
    .unwrap();
    key
}

fn checked(run: &mut LoopRun, input: &LoopInput) {
    run.apply(
        input,
        &LoopEvent::Checked {
            scores: BTreeMap::from([("build".into(), 1.0)]),
        },
    )
    .unwrap();
}

fn critique(critic: Provider, critic_id: Option<&str>) -> LoopEvent {
    LoopEvent::Critiqued {
        critic,
        score: 0.9,
        severe: 0,
        critic_id: critic_id.map(str::to_owned),
    }
}

/// A single-mode iteration up to the critique, worked by `worker-1` on Claude.
fn single_until_critique(run: &mut LoopRun, input: &LoopInput, now: u64) {
    let key = continued(run, input, now);
    run.apply(
        input,
        &LoopEvent::Planned {
            plan_digest: digest("plan"),
        },
    )
    .unwrap();
    run.apply(
        input,
        &LoopEvent::Receipt {
            dedupe_key: key,
            receipt_digest: digest("receipt"),
            changes_digest: digest("changes"),
            worker_id: Some("worker-1".into()),
        },
    )
    .unwrap();
    checked(run, input);
}

fn task_receipt(key: &str, task: &str, worker: &str) -> LoopEvent {
    LoopEvent::TaskReceipt {
        dedupe_key: key.to_owned(),
        task_id: task.to_owned(),
        receipt_digest: digest(&format!("receipt-{task}")),
        changes_digest: digest(&format!("changes-{task}")),
        worker_id: Some(worker.to_owned()),
    }
}

fn planned_tasks(run: &mut LoopRun, input: &LoopInput, tasks: &[&str]) {
    run.apply(
        input,
        &LoopEvent::PlannedTasks {
            plan_digest: digest("plan"),
            tasks: tasks.iter().map(|task| (*task).to_owned()).collect(),
        },
    )
    .unwrap();
}

#[test]
fn same_provider_critique_runs_the_loop_to_the_end_without_another_provider() {
    let input = input(LoopMode::Single);
    let mut run = LoopRun::start("same-provider", &input, 1000).unwrap();
    single_until_critique(&mut run, &input, 1000);
    run.apply(&input, &critique(Provider::Claude, Some("critic-1")))
        .unwrap();
    let iteration = &run.iterations[0];
    assert_eq!(
        iteration.independence,
        Some(Independence::SameProviderFreshContext)
    );
    assert_eq!(iteration.critic_id.as_deref(), Some("critic-1"));
    assert_eq!(
        run.judge(&input, 1100, Some(80), None).unwrap(),
        Some(StopReason::Passed)
    );
    let report = morning_report(&run, &input, false, Some(80));
    assert!(report.contains("Critique independence: same-provider-fresh-context"));
    let korean = morning_report(&run, &input, true, Some(80));
    assert!(korean.contains("비평 독립성: same-provider-fresh-context"));
    // No stop or report says that another provider was missing.
    let record = serde_json::to_string(&run).unwrap();
    for text in [&record, &report, &korean] {
        assert!(!text.contains("another provider"), "{text}");
        assert!(!text.contains("다른 제공자 없음"), "{text}");
    }
}

#[test]
fn cross_provider_critique_keeps_the_old_record_bytes() {
    let input = input(LoopMode::Single);
    let mut run = LoopRun::start("cross-provider", &input, 1000).unwrap();
    single_until_critique(&mut run, &input, 1000);
    run.apply(&input, &critique(Provider::Codex, None)).unwrap();
    let iteration = &run.iterations[0];
    assert_eq!(iteration.independence, None);
    assert_eq!(
        iteration.critique_independence(),
        Some(Independence::CrossProvider)
    );
    let stored = serde_json::to_value(iteration).unwrap();
    assert!(stored.get("independence").is_none(), "{stored}");
}

#[test]
fn self_review_and_unconfirmed_identity_are_refused() {
    let input = input(LoopMode::Single);
    for (critic, critic_id, reason) in [
        (Provider::Claude, Some("worker-1"), "self-review"),
        (Provider::Claude, Some("conductor-1"), "self-review"),
        // A cross-provider critic with a worker's id is still the same session.
        (Provider::Codex, Some("worker-1"), "self-review"),
        (Provider::Claude, None, "independence is uncertain"),
    ] {
        let mut run = LoopRun::start("self-review", &input, 1000).unwrap();
        single_until_critique(&mut run, &input, 1000);
        let before = run.clone();
        let error = run.apply(&input, &critique(critic, critic_id)).unwrap_err();
        assert!(error.contains(reason), "{reason}: {error}");
        assert_eq!(run, before, "a refused critique changes nothing");
    }
    // Without the conductor id a same-provider critique cannot be confirmed either.
    let mut run = LoopRun::start("no-conductor", &input, 1000).unwrap();
    let key = run.next_dedupe_key();
    run.apply(
        &input,
        &LoopEvent::Continued {
            dedupe_key: key.clone(),
            worker: Provider::Claude,
            now: 1000,
            conductor_id: None,
        },
    )
    .unwrap();
    run.apply(
        &input,
        &LoopEvent::Planned {
            plan_digest: digest("plan"),
        },
    )
    .unwrap();
    run.apply(
        &input,
        &LoopEvent::Receipt {
            dedupe_key: key,
            receipt_digest: digest("r"),
            changes_digest: digest("c"),
            worker_id: Some("worker-1".into()),
        },
    )
    .unwrap();
    checked(&mut run, &input);
    assert!(run
        .apply(&input, &critique(Provider::Claude, Some("critic-1")))
        .unwrap_err()
        .contains("uncertain"));
}

#[test]
fn single_mode_records_and_receipts_from_before_0_17_still_verify() {
    let input = input(LoopMode::Single);
    let stored = serde_json::to_value(&input).unwrap();
    assert!(stored.get("mode").is_none(), "{stored}");
    let run = LoopRun::start("legacy", &input, 1000).unwrap();
    assert!(serde_json::to_value(&run).unwrap().get("mode").is_none());
    // An iteration written before 0.17.0: no independence, ids or tasks.
    let old = r#"{"number":1,"dedupe_key":"k","phase":"judged","worker":"codex","scores":{},"critic":"claude","severe_critiques":0,"started_at":1}"#;
    let iteration: Iteration = serde_json::from_str(old).unwrap();
    assert_eq!(
        iteration.critique_independence(),
        Some(Independence::CrossProvider)
    );
    assert_eq!(serde_json::to_string(&iteration).unwrap(), old);
    // An old event without the new optional fields still parses.
    let event: LoopEvent =
        serde_json::from_str(r#"{"event":"critiqued","critic":"codex","score":0.9,"severe":0}"#)
            .unwrap();
    assert!(matches!(
        event,
        LoopEvent::Critiqued {
            critic_id: None,
            ..
        }
    ));
    // A single-mode receipt is the same bytes as before: no task id in the fingerprint.
    let mut run = run;
    continued(&mut run, &input, 1000);
    let (key, host) = run.open_receipt().unwrap();
    let print = fingerprint(WORKER_RECEIPT, "legacy", &run.input_digest, key, host, None);
    assert_eq!(run.receipt_fingerprint(WORKER_RECEIPT), Some(print.clone()));
    let receipt = serde_json::json!({
        "schema_version": 1, "kind": WORKER_RECEIPT, "scope_id": "legacy",
        "dedupe_key": key, "host": host, "fingerprint": print,
    });
    run.validate_receipt(WORKER_RECEIPT, receipt.to_string().as_bytes())
        .unwrap();
}

#[test]
fn parallel_iteration_bundles_task_receipts_and_refuses_duplicates() {
    let input = input(LoopMode::Parallel);
    let mut run = LoopRun::start("parallel", &input, 1000).unwrap();
    assert_eq!(run.mode, LoopMode::Parallel);
    let key = continued(&mut run, &input, 1000);
    // Single-mode events and oversized or duplicated task lists are refused.
    for (event, reason) in [
        (
            LoopEvent::Planned {
                plan_digest: digest("plan"),
            },
            "planned-tasks",
        ),
        (
            LoopEvent::PlannedTasks {
                plan_digest: digest("plan"),
                tasks: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            },
            "1 to 3",
        ),
        (
            LoopEvent::PlannedTasks {
                plan_digest: digest("plan"),
                tasks: vec!["a".into(), "a".into()],
            },
            "distinct",
        ),
    ] {
        assert!(run.apply(&input, &event).unwrap_err().contains(reason));
    }
    planned_tasks(&mut run, &input, &["task-a", "task-b"]);
    assert_eq!(run.open_receipt(), None);
    let open = run.open_receipts();
    assert_eq!(open.len(), 2);
    let prints = run.task_receipt_fingerprints(WORKER_RECEIPT);
    assert_eq!(prints.len(), 2);
    // A host receipt without its task id is refused for a parallel task.
    let untasked = serde_json::json!({
        "schema_version": 1, "kind": WORKER_RECEIPT, "scope_id": "parallel",
        "dedupe_key": key, "host": "claude", "fingerprint": prints[0].1,
    });
    assert!(run
        .validate_receipt(WORKER_RECEIPT, untasked.to_string().as_bytes())
        .unwrap_err()
        .contains("task id"));
    let tasked = serde_json::json!({
        "schema_version": 1, "kind": WORKER_RECEIPT, "scope_id": "parallel",
        "dedupe_key": key, "host": "claude", "task_id": prints[0].0,
        "fingerprint": prints[0].1,
    });
    run.validate_receipt(WORKER_RECEIPT, tasked.to_string().as_bytes())
        .unwrap();
    // A single receipt is refused in parallel mode.
    assert!(run
        .apply(
            &input,
            &LoopEvent::Receipt {
                dedupe_key: key.clone(),
                receipt_digest: digest("r"),
                changes_digest: digest("c"),
                worker_id: None,
            },
        )
        .unwrap_err()
        .contains("task-receipt"));
    run.apply(&input, &task_receipt(&key, "task-a", "worker-a"))
        .unwrap();
    assert_eq!(run.iterations[0].phase, Phase::Planned);
    // The same (iteration key, task id) pair twice, or an unknown task, is refused.
    for (event, reason) in [
        (task_receipt(&key, "task-a", "worker-a"), "duplicate"),
        (task_receipt(&key, "task-z", "worker-z"), "not part"),
    ] {
        assert!(run.apply(&input, &event).unwrap_err().contains(reason));
    }
    run.apply(
        &input,
        &LoopEvent::TaskClosed {
            dedupe_key: key.clone(),
            task_id: "task-b".into(),
            state: TaskState::Blocked,
        },
    )
    .unwrap();
    let iteration = &run.iterations[0];
    assert_eq!(iteration.phase, Phase::Worked);
    assert_eq!(
        iteration.receipt_digest.as_deref(),
        Some(
            bundle_fingerprint(&[("task-a", &digest("receipt-task-a")), ("task-b", "blocked")])
                .as_str()
        )
    );
    checked(&mut run, &input);
    // The critic may not be one of the iteration's workers.
    assert!(run
        .apply(&input, &critique(Provider::Claude, Some("worker-a")))
        .unwrap_err()
        .contains("self-review"));
    run.apply(&input, &critique(Provider::Claude, Some("critic-1")))
        .unwrap();
    assert_eq!(
        run.judge(&input, 1100, Some(80), None).unwrap(),
        Some(StopReason::Passed)
    );
    assert!(morning_report(&run, &input, false, None).contains("Mode: parallel"));
}

#[test]
fn interrupted_parallel_iteration_never_reruns_and_reconciles_only_uncertain_tasks() {
    let input = input(LoopMode::Parallel);
    let mut run = LoopRun::start("parallel-recover", &input, 1000).unwrap();
    let key = continued(&mut run, &input, 1000);
    planned_tasks(&mut run, &input, &["task-a", "task-b", "task-c"]);
    run.apply(&input, &task_receipt(&key, "task-a", "worker-a"))
        .unwrap();
    let on_disk = BTreeSet::from([(key.clone(), Some("task-b".to_owned()))]);
    // Inside the lease: adopt what arrived, wait for the rest.
    assert_eq!(
        recover(&run, &on_disk, 1100, 900),
        RecoveryAction::AdoptTaskReceipts {
            iteration: 1,
            tasks: vec!["task-b".into()],
        }
    );
    assert_eq!(
        recover(&run, &BTreeSet::new(), 1100, 900),
        RecoveryAction::WaitForReceipt { iteration: 1 }
    );
    // After the lease: task-c is uncertain, so nothing reruns automatically.
    assert_eq!(
        recover(&run, &on_disk, 3000, 900),
        RecoveryAction::ReconcileTasks {
            iteration: 1,
            uncertain: vec!["task-c".into()],
            adopt: vec!["task-b".into()],
            next_dedupe_key: None,
        }
    );
    run.apply(&input, &task_receipt(&key, "task-b", "worker-b"))
        .unwrap();
    run.apply(
        &input,
        &LoopEvent::TaskClosed {
            dedupe_key: key.clone(),
            task_id: "task-c".into(),
            state: TaskState::Uncertain,
        },
    )
    .unwrap();
    // One uncertain task: the iteration closes incomplete, without a verdict or progress.
    assert_eq!(run.iterations[0].phase, Phase::Incomplete);
    assert!(run
        .apply(
            &input,
            &LoopEvent::Checked {
                scores: BTreeMap::new()
            }
        )
        .is_err());
    let next = run.next_dedupe_key();
    assert_eq!(
        recover(&run, &BTreeSet::new(), 3100, 900),
        RecoveryAction::ReconcileTasks {
            iteration: 1,
            uncertain: vec!["task-c".into()],
            adopt: Vec::new(),
            next_dedupe_key: Some(next.clone()),
        }
    );
    assert_eq!(continued(&mut run, &input, 3200), next);
    assert!(stop_condition(&run, &input, 3200, Some(80), None).is_none());
}

#[test]
fn stopping_a_parallel_iteration_labels_each_running_task() {
    let input = input(LoopMode::Parallel);
    let mut run = LoopRun::start("parallel-stop", &input, 1000).unwrap();
    let key = continued(&mut run, &input, 1000);
    planned_tasks(&mut run, &input, &["task-a", "task-b", "task-c"]);
    run.apply(&input, &task_receipt(&key, "task-a", "worker-a"))
        .unwrap();
    assert_eq!(cancel_proof(&run, false), CancelProof::Unproven);
    let proof = run.cancel_running_tasks(&BTreeSet::from(["task-b".to_owned()]));
    assert_eq!(proof, Some(CancelProof::Unproven));
    let states: Vec<TaskState> = run.iterations[0]
        .tasks
        .iter()
        .map(|task| task.state)
        .collect();
    assert_eq!(
        states,
        [TaskState::Done, TaskState::Cancelled, TaskState::Uncertain]
    );
    assert_eq!(run.iterations[0].phase, Phase::Incomplete);
    assert_eq!(run.cancel_running_tasks(&BTreeSet::new()), None);
    assert_eq!(cancel_proof(&run, false), CancelProof::NothingInFlight);
    run.apply(&input, &LoopEvent::Cancel).unwrap();
    assert_eq!(run.status, LoopStatus::Stopped(StopReason::Cancelled));
}
