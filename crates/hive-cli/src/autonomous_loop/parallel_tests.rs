//! OV170-159: same-provider critique and the parallel mode through `hive loop` records.
use super::*;

struct Project {
    root: tempfile::TempDir,
    target: PathBuf,
}

fn project(mode: Option<&str>) -> (Project, Value) {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("project");
    std::fs::create_dir_all(target.join(".hive")).unwrap();
    std::fs::write(root.path().join("goal.md"), "# Site\n\n- builds\n").unwrap();
    std::fs::write(
        root.path().join("scorecard.json"),
        r#"{"scorecard":{"items":[{"id":"build","kind":"build","weight":0.7,"pass_threshold":1.0},{"id":"review","kind":"critique","weight":0.3,"pass_threshold":0.8}]},"budget":{"max_iterations":3,"max_wall_seconds":3600,"usage_floor_percent":10,"plateau_iterations":2,"repeated_failure_limit":2},"decision_points":[]}"#,
    )
    .unwrap();
    let project = Project { root, target };
    let goal = project.path("goal.md");
    let scorecard = project.path("scorecard.json");
    let mut start = vec![
        "start",
        "--goal",
        &goal,
        "--scorecard",
        &scorecard,
        "--loop",
        "site",
    ];
    if let Some(mode) = mode {
        start.extend(["--mode", mode]);
    }
    let started = project.run(&start).unwrap();
    (project, started)
}

impl Project {
    fn path(&self, name: &str) -> String {
        self.root.path().join(name).to_str().unwrap().to_owned()
    }

    fn run(&self, values: &[&str]) -> Result<Value, String> {
        let mut all: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
        all.extend([
            "--target".to_owned(),
            self.target.to_str().unwrap().to_owned(),
        ]);
        execute(&all)
    }

    fn record(&self, event: &Value) -> Result<Value, String> {
        let path = self.path("event.json");
        std::fs::write(&path, event.to_string()).unwrap();
        self.run(&["record", "--loop", "site", "--event", &path])
    }
}

fn digest(seed: &str) -> String {
    sha256_digest(seed.as_bytes())
}

#[test]
fn loop_without_another_provider_finishes_with_a_same_provider_critic() {
    let (project, started) = project(None);
    let guidance = &started["data"]["continuation"];
    assert_eq!(guidance["mode"], "single");
    assert!(guidance["critique"]
        .as_str()
        .unwrap()
        .contains("fresh same-provider critic"));
    let key = guidance["next_dedupe_key"].as_str().unwrap().to_owned();
    for event in [
        json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0,"conductor_id":"loop-session"}),
        json!({"event":"planned","plan_digest":digest("plan")}),
        json!({"event":"receipt","dedupe_key":key,"receipt_digest":digest("r"),"changes_digest":digest("c"),"worker_id":"worker-agent"}),
        json!({"event":"checked","scores":{"build":1.0}}),
    ] {
        project.record(&event).unwrap();
    }
    let self_review = project
        .record(&json!({"event":"critiqued","critic":"claude","score":0.9,"severe":0,"critic_id":"worker-agent"}))
        .unwrap_err();
    assert!(self_review.contains("self-review"), "{self_review}");
    project
        .record(&json!({"event":"critiqued","critic":"claude","score":0.9,"severe":0,"critic_id":"critic-agent"}))
        .unwrap();
    let judged = project
        .record(&json!({"event":"judge","remaining_percent":80}))
        .unwrap();
    assert_eq!(judged["data"]["stopped"]["reason"], "passed", "{judged}");
    assert_eq!(
        judged["data"]["loop"]["iterations"][0]["independence"],
        "same-provider-fresh-context"
    );
    let report = judged["data"]["report"].as_str().unwrap();
    assert!(report.contains("same-provider-fresh-context"), "{report}");
    let text = judged.to_string();
    assert!(!text.contains("another provider"), "{text}");
    assert!(!text.contains("다른 제공자 없음"), "{text}");
}

#[test]
#[allow(clippy::too_many_lines)]
fn parallel_loop_records_task_receipts_recovery_and_cancel_per_task() {
    let (project, started) = project(Some("parallel"));
    let (goal, scorecard) = (project.path("goal.md"), project.path("scorecard.json"));
    let invalid = project
        .run(&[
            "start",
            "--goal",
            &goal,
            "--scorecard",
            &scorecard,
            "--loop",
            "other",
            "--mode",
            "both",
        ])
        .unwrap_err();
    assert!(invalid.contains("--mode must be"), "{invalid}");
    assert_eq!(started["data"]["loop"]["mode"], "parallel");
    let continuation = &started["data"]["continuation"];
    assert_eq!(continuation["mode"], "parallel");
    assert!(continuation["parallel"]
        .as_str()
        .unwrap()
        .contains("read the slot records and continue from them"));
    let key = continuation["next_dedupe_key"].as_str().unwrap().to_owned();
    project
        .record(&json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0,"conductor_id":"conductor"}))
        .unwrap();
    let single_plan = project
        .record(&json!({"event":"planned","plan_digest":digest("plan")}))
        .unwrap_err();
    assert!(single_plan.contains("planned-tasks"), "{single_plan}");
    project
        .record(&json!({"event":"planned-tasks","plan_digest":digest("plan"),"tasks":["task-a","task-b","task-c"]}))
        .unwrap();
    let status = project.run(&["status", "--loop", "site"]).unwrap();
    let templates = status["data"]["continuation"]["worker_receipt"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(templates.len(), 3);
    assert_eq!(templates[0]["task_id"], "task-a");
    // A receipt without its task id is rejected; the right one is adopted, not rerun.
    let receipts = project.root.path().join("receipts");
    std::fs::create_dir(&receipts).unwrap();
    let mut untasked = templates[1].clone();
    untasked.as_object_mut().unwrap().remove("task_id");
    std::fs::write(receipts.join("a-untasked.json"), untasked.to_string()).unwrap();
    std::fs::write(receipts.join("b-task.json"), templates[1].to_string()).unwrap();
    let status = project
        .run(&[
            "status",
            "--loop",
            "site",
            "--receipts",
            receipts.to_str().unwrap(),
        ])
        .unwrap();
    assert_eq!(
        status["data"]["recovery"],
        json!({"action":"adopt-task-receipts","iteration":1,"tasks":["task-b"]})
    );
    let rejected = status["data"]["rejected_receipts"].to_string();
    assert!(rejected.contains("task id"), "{rejected}");
    let receipt = |task: &str| {
        json!({"event":"task-receipt","dedupe_key":key,"task_id":task,
            "receipt_digest":digest(task),"changes_digest":digest(task),"worker_id":format!("worker-{task}")})
    };
    project.record(&receipt("task-a")).unwrap();
    let duplicate = project.record(&receipt("task-a")).unwrap_err();
    assert!(duplicate.contains("duplicate"), "{duplicate}");
    // Stop with a cancel receipt for task-b only: task-c becomes uncertain.
    let cancels = project.root.path().join("cancels");
    std::fs::create_dir(&cancels).unwrap();
    let mut cancel = templates[1].clone();
    cancel["kind"] = json!(CANCEL_RECEIPT);
    cancel["fingerprint"] = json!(hive_core::host_receipt::fingerprint(
        CANCEL_RECEIPT,
        "site",
        status["data"]["loop"]["input_digest"].as_str().unwrap(),
        &key,
        "claude",
        Some("task-b"),
    ));
    std::fs::write(cancels.join("task-b.json"), cancel.to_string()).unwrap();
    let stopped = project
        .run(&[
            "stop",
            "--loop",
            "site",
            "--cancel-receipt",
            cancels.to_str().unwrap(),
        ])
        .unwrap();
    assert_eq!(stopped["data"]["cancel_proof"], "unproven", "{stopped}");
    let tasks = &stopped["data"]["loop"]["iterations"][0]["tasks"];
    assert_eq!(tasks[0]["state"], "done");
    assert_eq!(tasks[1]["state"], "cancelled");
    assert_eq!(tasks[2]["state"], "uncertain");
    assert_eq!(
        stopped["data"]["loop"]["iterations"][0]["phase"],
        "incomplete"
    );
    assert_eq!(stopped["data"]["loop"]["status"]["reason"], "cancelled");
}
