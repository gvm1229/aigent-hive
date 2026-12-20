//! OV170-167: `auto-wait-reset` and the three floors through `hive loop` records (plan tests
//! 19, 20, 21, 22 and 63). Test 23's real 5-hour reset is proven with shifted times: the pause
//! target in `run.json` is moved into the past instead of waiting five hours.
use super::*;
use crate::usage_control::{LoopUsagePolicy, ModeView};
use crate::user_setup::ModeSource;
use hive_core::usage_guard::auto::{GuardMode, WeeklyFloor, DEFAULT_AUTO_SETTINGS};

struct Project {
    root: tempfile::TempDir,
    target: PathBuf,
    user: tempfile::TempDir,
}

fn auto_policy(project_floor: Option<u8>) -> LoopUsagePolicy {
    LoopUsagePolicy {
        auto: Some(ModeView {
            mode: GuardMode::Auto,
            source: ModeSource::User,
            settings: DEFAULT_AUTO_SETTINGS,
            floor: project_floor.map_or(
                WeeklyFloor {
                    percent: 5,
                    source: FloorSource::Default,
                },
                |percent| WeeklyFloor {
                    percent,
                    source: FloorSource::Project,
                },
            ),
            five_hour_limit: None,
            relayed_max_slots: 2,
        }),
        hard_cap_project: None,
    }
}

fn set_policy(policy: Option<LoopUsagePolicy>) {
    TEST_POLICY.with(|slot| *slot.borrow_mut() = Some(Ok(policy)));
}

fn project(deadline: Option<u64>) -> Project {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("project");
    std::fs::create_dir_all(target.join(".hive")).unwrap();
    std::fs::write(root.path().join("goal.md"), "# Site\n\n- builds\n").unwrap();
    let mut scorecard = json!({"scorecard":{"items":[
            {"id":"build","kind":"build","weight":0.7,"pass_threshold":1.0},
            {"id":"review","kind":"critique","weight":0.3,"pass_threshold":0.8}]},
        "budget":{"max_iterations":3,"max_wall_seconds":3600,"usage_floor_percent":10,
            "plateau_iterations":2,"repeated_failure_limit":2},"decision_points":[]});
    if let Some(deadline) = deadline {
        scorecard["budget"]["deadline_unix_seconds"] = json!(deadline);
    }
    std::fs::write(root.path().join("scorecard.json"), scorecard.to_string()).unwrap();
    let project = Project {
        root,
        target,
        user: tempfile::tempdir().unwrap(),
    };
    let goal = project.path("goal.md");
    let card = project.path("scorecard.json");
    project
        .run(&[
            "start",
            "--goal",
            &goal,
            "--scorecard",
            &card,
            "--loop",
            "site",
        ])
        .unwrap();
    project
}

impl Project {
    fn path(&self, name: &str) -> String {
        self.root.path().join(name).to_str().unwrap().to_owned()
    }

    fn run(&self, values: &[&str]) -> Result<Value, String> {
        let mut all: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
        for extra in [
            "--target",
            self.target.to_str().unwrap(),
            "--user-root",
            self.user.path().to_str().unwrap(),
        ] {
            all.push(extra.to_owned());
        }
        execute(&all)
    }

    fn record(&self, name: &str, event: &Value) -> Result<Value, String> {
        let path = self.path(name);
        std::fs::write(&path, event.to_string()).unwrap();
        self.run(&["record", "--loop", "site", "--event", &path])
    }

    fn continued(&self, worker: &str) -> Result<Value, String> {
        let status = self.run(&["status", "--loop", "site"]).unwrap();
        let key = status["data"]["continuation"]["next_dedupe_key"]
            .as_str()
            .unwrap()
            .to_owned();
        self.record(
            "continued.json",
            &json!({"event":"continued","dedupe_key":key,"worker":worker,"now":0}),
        )
    }

    /// One iteration up to the critique on `worker`, critiqued by the other provider.
    fn critiqued(&self, worker: &str) {
        let critic = if worker == "codex" { "claude" } else { "codex" };
        let answer = self.continued(worker).unwrap();
        assert_eq!(answer["code"], "hive.loop-recorded", "{answer}");
        let key = answer["data"]["loop"]["iterations"][0]["dedupe_key"]
            .as_str()
            .unwrap()
            .to_owned();
        let digest = format!("sha256:{}", "a".repeat(64));
        for (name, event) in [
            ("2", json!({"event":"planned","plan_digest":digest})),
            (
                "3",
                json!({"event":"receipt","dedupe_key":key,"receipt_digest":digest,"changes_digest":digest}),
            ),
            ("4", json!({"event":"checked","scores":{"build":0.5}})),
            (
                "5",
                json!({"event":"critiqued","critic":critic,"score":0.5,"severe":0}),
            ),
        ] {
            self.record(name, &event).unwrap();
        }
    }

    /// Usage monitor readings: (host, window, remaining, `resets_at`).
    fn usage(&self, readings: &[(&str, &str, f64, u64)]) {
        let state = self.user.path().join(".hive/runtime/usage-monitor");
        std::fs::create_dir_all(&state).unwrap();
        let measured = now();
        let baseline: Vec<Value> = readings
            .iter()
            .map(|(host, window, remaining, resets)| {
                json!({"host_scope": host, "quota_window": window,
                    "remaining_percent": remaining, "measured_at_unix_seconds": measured,
                    "expires_at_unix_seconds": measured + 600, "resets_at_unix_seconds": resets})
            })
            .collect();
        std::fs::write(
            state.join("state.json"),
            json!({ "baseline": baseline }).to_string(),
        )
        .unwrap();
    }

    /// Shift the pause into the past, as if the reset time had come (plan test 23's proof).
    fn shift_pause_to(&self, target: u64) {
        let path = self.target.join(".hive/loops/site/run.json");
        let mut run: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        run["usage_pause"]["paused_at"] = json!(target - 600);
        run["usage_pause"]["resume_not_before"] = json!(target);
        run["status"]["until_unix_seconds"] = json!(target);
        std::fs::write(&path, serde_json::to_vec_pretty(&run).unwrap()).unwrap();
    }
}

#[test]
fn test_19_23_wait_reset_pauses_the_loop_and_resumes_after_a_confirmed_reset() {
    set_policy(Some(auto_policy(None)));
    let project = project(None);
    let now = now();
    // Weekly healthy, 5-hour 10% and resetting in 10 minutes: `auto` answers wait-reset.
    project.usage(&[
        ("claude", "session", 10.0, now + 600),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    let paused = project.continued("claude").unwrap();
    assert_eq!(paused["code"], "hive.loop-auto-wait-reset", "{paused}");
    assert_eq!(paused["exit_code"], 3);
    assert_eq!(paused["data"]["launched_processes"], 0);
    assert_eq!(paused["data"]["waiting"], true);
    let run = &paused["data"]["loop"];
    assert_eq!(run["status"]["reason"], "auto-wait-reset");
    assert_eq!(run["usage_pause"]["reason"], "auto-wait-reset");
    assert_eq!(run["usage_pause"]["resume_not_before"], now + 600);
    assert_eq!(run["usage_pause"]["window"], "session");
    // No iteration started: the waiting time makes no model call.
    assert_eq!(run["iterations"], json!([]));
    assert!(paused["data"]["discord"]["outcome"].is_string());
    // Before the reset time: waiting; resume refuses and changes nothing.
    let status = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(status["data"]["usage_resume"]["state"], "waiting");
    let early = project.run(&["resume", "--loop", "site"]).unwrap();
    assert_eq!(early["code"], "hive.loop-usage-resume-not-ready");
    // A further continuation stays refused while the loop waits.
    assert!(project.continued("claude").is_err());

    // Shifted time: the reset time has passed and a fresh reading shows a new window.
    let target = now - 60;
    project.shift_pause_to(target);
    // The reset time was wrong: a reading after it still shows the old window (test 20).
    project.usage(&[
        ("claude", "session", 10.0, target),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    let wrong = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(wrong["data"]["usage_resume"]["state"], "waiting");
    let reason = wrong["data"]["usage_resume"]["reason"].as_str().unwrap();
    assert!(reason.contains("may have been wrong"), "{reason}");
    assert_eq!(
        project.run(&["resume", "--loop", "site"]).unwrap()["code"],
        "hive.loop-usage-resume-not-ready"
    );
    // Reset confirmed, but `auto` still answers wait-reset for the new window: no resume.
    project.usage(&[
        ("claude", "session", 20.0, now + 900),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    let holding = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(holding["data"]["usage_resume"]["state"], "waiting");
    assert!(holding["data"]["usage_resume"]["reason"]
        .as_str()
        .unwrap()
        .contains("wait-reset"));
    // Reset confirmed and `auto` allows work: ready, and resume runs the loop again.
    project.usage(&[
        ("claude", "session", 100.0, now + 18_000),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    let ready = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(ready["data"]["usage_resume"]["state"], "ready", "{ready}");
    let resumed = project.run(&["resume", "--loop", "site"]).unwrap();
    assert_eq!(resumed["code"], "hive.loop-usage-resumed");
    assert_eq!(resumed["data"]["loop"]["status"]["status"], "running");
    assert_eq!(resumed["data"]["launched_processes"], 0);
    // The next iteration starts normally.
    assert_eq!(
        project.continued("claude").unwrap()["code"],
        "hive.loop-recorded"
    );
}

#[test]
fn test_21_no_wait_when_the_deadline_comes_first_and_no_resume_after_a_stop() {
    set_policy(Some(auto_policy(None)));
    let now = now();
    // The deadline (5 minutes) comes before the reset (10 minutes).
    let project = project(Some(now + 300));
    project.usage(&[
        ("claude", "session", 10.0, now + 600),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    let refused = project.continued("claude").unwrap();
    assert_eq!(refused["code"], "hive.usage-auto-wait-reset", "{refused}");
    assert_eq!(refused["data"]["waiting"], false);
    assert_eq!(refused["data"]["loop"]["status"]["status"], "running");
    assert!(refused["data"]["loop"].get("usage_pause").is_none());
    assert_eq!(refused["data"]["loop"]["iterations"], json!([]));
    assert!(refused["message"].as_str().unwrap().contains("deadline"));

    // A person's stop during the wait ends it: no resume after the reset.
    let project = self::project(None);
    project.usage(&[
        ("claude", "session", 10.0, now + 600),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    assert_eq!(
        project.continued("claude").unwrap()["code"],
        "hive.loop-auto-wait-reset"
    );
    let stopped = project.run(&["stop", "--loop", "site"]).unwrap();
    assert_eq!(stopped["data"]["loop"]["status"]["reason"], "cancelled");
    project.usage(&[
        ("claude", "session", 100.0, now + 18_000),
        ("claude", "weekly", 80.0, now + 400_000),
    ]);
    let status = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(status["data"]["usage_resume"]["state"], "not-paused");
    assert_eq!(
        project.run(&["resume", "--loop", "site"]).unwrap()["code"],
        "hive.loop-usage-resume-not-ready"
    );
}

#[test]
fn hard_cap_or_healthy_auto_never_waits() {
    let now = now();
    for policy in [None, Some(auto_policy(None))] {
        let hard_cap = policy.is_none();
        set_policy(policy.or(Some(LoopUsagePolicy {
            auto: None,
            hard_cap_project: None,
        })));
        let project = project(None);
        let session = if hard_cap { 10.0 } else { 90.0 };
        project.usage(&[
            ("claude", "session", session, now + 600),
            ("claude", "weekly", 80.0, now + 400_000),
        ]);
        assert_eq!(
            project.continued("claude").unwrap()["code"],
            "hive.loop-recorded"
        );
    }
}

#[test]
fn test_22_outside_a_loop_wait_reset_names_the_reset_time_and_the_official_resume() {
    let until = 1_765_000_000;
    let forbidden = ["claude -p", "poll", "sleep", "screen"];
    for korean in [true, false] {
        for host in ["claude", "codex"] {
            let text = crate::usage_control::wait_reset_guidance(host, until, korean);
            assert!(text.contains("2025-12-06 05:46:40 UTC"), "{text}");
            for word in forbidden {
                assert!(!text.contains(word), "{host} {korean}: {text}");
            }
        }
    }
    let claude = crate::usage_control::wait_reset_guidance("claude", until, true);
    assert!(
        claude.contains("`/loop`") && claude.contains("직접 재개"),
        "{claude}"
    );
    let claude = crate::usage_control::wait_reset_guidance("claude", until, false);
    assert!(
        claude.contains("`/loop`") && claude.contains("manual resume"),
        "{claude}"
    );
    let codex = crate::usage_control::wait_reset_guidance("codex", until, true);
    assert!(
        codex.contains("알리기만") && !codex.contains("/loop"),
        "{codex}"
    );
    let codex = crate::usage_control::wait_reset_guidance("codex", until, false);
    assert!(
        codex.contains("only notifies") && !codex.contains("/loop"),
        "{codex}"
    );
    // The loop's own pause shows the same guidance in both languages.
    let guidance = wait_guidance("claude", until);
    assert!(guidance["ko"].as_str().unwrap().contains("초기화 예정"));
    assert!(guidance["en"].as_str().unwrap().contains("resets at"));
    // The pause notice says why it waits.
    let pause = UsagePause {
        reason: PauseReason::AutoWaitReset,
        paused_at: 1,
        resume_not_before: Some(until),
        blocked_hosts: vec!["claude".into()],
        window: Some("session".into()),
        ..UsagePause::default()
    };
    assert!(pause_notice_text("site", &pause, true).contains("5시간 한도가 부족해"));
    assert!(pause_notice_text("site", &pause, false).contains("the 5-hour limit is low"));
}

#[test]
fn test_63_the_strictest_floor_stops_the_loop_and_is_named() {
    // Loop floor 10, auto weekly floor 5, project threshold 30 raising the weekly floor.
    set_policy(Some(auto_policy(Some(30))));
    let project = project(None);
    let now = now();
    project.usage(&[
        ("codex", "session", 80.0, now + 9_000),
        ("codex", "weekly", 28.0, now + 400_000),
    ]);
    project.critiqued("codex");
    let judged = project
        .record("judge.json", &json!({"event":"judge"}))
        .unwrap();
    assert_eq!(
        judged["data"]["stopped"]["reason"], "usage-floor",
        "{judged}"
    );
    let pause = &judged["data"]["loop"]["usage_pause"];
    assert_eq!(pause["binding_floor"]["kind"], "project-threshold");
    assert_eq!(pause["binding_floor"]["percent"], 30);
    assert_eq!(pause["resume_not_before"], now + 400_000);
    let kinds: Vec<&str> = judged["data"]["usage"]["floors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|floor| floor["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["loop-budget", "weekly-floor", "project-threshold"]);
    let status = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(
        status["data"]["usage_floors"]["binding"]["kind"],
        "project-threshold"
    );
    assert_eq!(status["data"]["usage_floors"]["floors"][2]["percent"], 30);
    let notice = pause_notice_text(
        "site",
        &serde_json::from_value(pause.clone()).unwrap(),
        true,
    );
    assert!(notice.contains("걸린 하한: 프로젝트 기준 30%"), "{notice}");

    // Without the project threshold, 28% weekly is above every floor: no stop.
    set_policy(Some(auto_policy(None)));
    let project = self::project(None);
    project.usage(&[
        ("codex", "session", 80.0, now + 9_000),
        ("codex", "weekly", 28.0, now + 400_000),
    ]);
    project.critiqued("codex");
    let judged = project
        .record("judge.json", &json!({"event":"judge"}))
        .unwrap();
    assert_eq!(judged["data"]["stopped"], Value::Null, "{judged}");
}
