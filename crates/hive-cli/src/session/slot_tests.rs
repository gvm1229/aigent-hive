//! `hive session slot` (OV170-157): the design's reservation-table and recovery rows 1–4,
//! concurrent takeovers, the three-slot total across worktrees and the automatic check.

use super::*;
use crate::usage_control::{write_test_capture, TEST_SESSION};
use std::fs;
use std::sync::{Arc, Barrier};

const HEALTHY: &[(&str, u32, f64, u64)] =
    &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)];
/// The test clock starts at the real time, so folder ages read from the file system agree.
pub(in crate::session) static START: std::sync::LazyLock<u64> =
    std::sync::LazyLock::new(super::now);
pub(super) const OTHER: &str = "other-orchestrator";

pub(in crate::session) struct Repo {
    _root: tempfile::TempDir,
    pub(in crate::session) main: PathBuf,
    pub(in crate::session) worktree: PathBuf,
    pub(in crate::session) home: PathBuf,
}

pub(in crate::session) fn hive_project(dir: &Path) {
    fs::create_dir_all(dir.join(".hive/config")).unwrap();
    fs::write(
        dir.join(".hive/config/harness.toml"),
        crate::usage_control::test_installed_config("claude", true, false),
    )
    .unwrap();
    write_test_capture(dir, HEALTHY);
}

/// A main checkout with a `.git` folder and one linked worktree, both Hive projects.
pub(in crate::session) fn repo() -> Repo {
    let root = tempfile::tempdir().unwrap();
    // macOS temporary folders sit under the `/var` link; project writes refuse a linked path.
    let base = hive_core::normalize_platform_root(root.path());
    let main = base.join("main");
    let worktree = base.join("wt-1");
    let home = base.join("home");
    fs::create_dir_all(main.join(".git/refs/heads")).unwrap();
    fs::create_dir_all(main.join(".git/worktrees/wt-1")).unwrap();
    fs::write(main.join(".git/worktrees/wt-1/commondir"), "../..\n").unwrap();
    fs::create_dir_all(&worktree).unwrap();
    fs::write(
        worktree.join(".git"),
        format!("gitdir: {}\n", main.join(".git/worktrees/wt-1").display()),
    )
    .unwrap();
    hive_project(&main);
    hive_project(&worktree);
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::write(
        home.join(".hive/config/user-setup.yml"),
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: individual\n  selected:\n    - user-setup\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
    )
    .unwrap();
    Repo {
        _root: root,
        main,
        worktree,
        home,
    }
}

pub(in crate::session) fn run_at(action: &str, target: &Path, extra: &[&str], now: u64) -> Value {
    let action = parse_action(Some(action)).unwrap();
    let mut arguments = vec!["--target".to_owned(), target.to_str().unwrap().to_owned()];
    arguments.extend(extra.iter().map(|argument| (*argument).to_owned()));
    let parsed = parse(action, &arguments).unwrap();
    serde_json::to_value(execute(action, &parsed, now).unwrap()).unwrap()
}

/// A model no table lists, so no tier is known for it.
pub(in crate::session) const WORKER_MODEL: &str = "test-worker-model";

pub(in crate::session) fn pid() -> String {
    std::process::id().to_string()
}

impl Repo {
    pub(in crate::session) fn takeover(&self, session: &str, seen: u32, ended: bool) -> Value {
        let pid = pid();
        let seen = seen.to_string();
        let mut extra = vec![
            "--host",
            "claude",
            "--session-id",
            session,
            "--process-id",
            &pid,
            "--generation",
            &seen,
        ];
        if ended {
            extra.push("--previous-owner-ended");
        }
        run_at("takeover", &self.main, &extra, *START)
    }

    pub(in crate::session) fn claim_from(
        &self,
        target: &Path,
        generation: u32,
        task: &str,
        more: &[&str],
    ) -> Value {
        let generation = generation.to_string();
        let home = self.home.to_str().unwrap().to_owned();
        let mut extra = vec![
            "--host",
            "claude",
            "--session-id",
            TEST_SESSION,
            "--process-id",
            "1",
            "--user-root",
            &home,
            "--generation",
            &generation,
            "--task",
            task,
        ];
        extra.extend_from_slice(more);
        if !more.contains(&"--model") {
            extra.extend_from_slice(&["--model", WORKER_MODEL]);
        }
        run_at("claim", target, &extra, *START)
    }

    pub(in crate::session) fn claim(&self, generation: u32, task: &str) -> Value {
        self.claim_from(&self.main, generation, task, &[])
    }

    pub(in crate::session) fn with_ticket(
        &self,
        action: &str,
        ticket: &Value,
        more: &[&str],
    ) -> Value {
        let mut extra = vec!["--ticket", ticket.as_str().unwrap()];
        extra.extend_from_slice(more);
        run_at(action, &self.main, &extra, *START)
    }

    pub(in crate::session) fn record(&self) -> PathBuf {
        self.main.join(SLOT_LEDGER_DIRECTORY)
    }

    pub(in crate::session) fn slot_count(&self) -> usize {
        fs::read_dir(self.record().join(SLOTS)).map_or(0, Iterator::count)
    }

    fn permits(target: &Path) -> usize {
        fs::read_dir(target.join(".hive/runtime/usage-permits")).map_or(0, Iterator::count)
    }
}

pub(in crate::session) fn code(value: &Value) -> &str {
    value["code"].as_str().unwrap()
}

#[test]
fn the_first_takeover_starts_generation_one_and_a_second_orchestrator_works_alone() {
    let repo = repo();
    let first = repo.takeover(TEST_SESSION, 0, false);
    assert_eq!(code(&first), "hive.slot-generation-taken", "{first}");
    assert_eq!(first["data"]["generation"], 1);
    assert_eq!(first["data"]["reason"], "first-start");
    // A second session sees a live owner: no new generation, no worker.
    let second = repo.takeover(OTHER, 1, false);
    assert_eq!(code(&second), "hive.slot-generation-owned", "{second}");
    assert!(second["next_action"]
        .as_str()
        .unwrap()
        .contains("single agent"));
    let pid = pid();
    let claim = run_at(
        "claim",
        &repo.main,
        &[
            "--host",
            "claude",
            "--session-id",
            OTHER,
            "--process-id",
            &pid,
            "--generation",
            "1",
            "--task",
            "t-1",
            "--model",
            WORKER_MODEL,
        ],
        *START,
    );
    assert_eq!(code(&claim), "hive.slot-not-owner", "{claim}");
    assert_eq!(repo.slot_count(), 0);
    // Once the host session list shows the owner ended, the takeover goes ahead.
    let taken = repo.takeover(OTHER, 1, true);
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    assert_eq!(taken["data"]["generation"], 2);
    assert_eq!(taken["data"]["reason"], "owner-ended-confirmed");
    // A takeover that names an older generation lost the race.
    let late = repo.takeover(TEST_SESSION, 1, true);
    assert_eq!(code(&late), "hive.slot-generation-changed", "{late}");
}

/// Design test "동시에 넘겨받기 2건": of two takeovers at once exactly one gets the generation.
#[test]
fn of_two_takeovers_at_once_exactly_one_succeeds() {
    for seen in [0u32, 1, 2] {
        let repo = repo();
        for generation in 0..seen {
            let step = repo.takeover(TEST_SESSION, generation, true);
            assert_eq!(code(&step), "hive.slot-generation-taken", "{step}");
        }
        let barrier = Arc::new(Barrier::new(2));
        let main = Arc::new(repo.main.clone());
        let threads: Vec<_> = ["racer-a", "racer-b"]
            .into_iter()
            .map(|session| {
                let barrier = Arc::clone(&barrier);
                let main = Arc::clone(&main);
                std::thread::spawn(move || {
                    let pid = pid();
                    let seen = seen.to_string();
                    barrier.wait();
                    run_at(
                        "takeover",
                        &main,
                        &[
                            "--host",
                            "claude",
                            "--session-id",
                            session,
                            "--process-id",
                            &pid,
                            "--generation",
                            &seen,
                            "--previous-owner-ended",
                        ],
                        *START,
                    )
                })
            })
            .collect();
        let results: Vec<Value> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        let won = results
            .iter()
            .filter(|result| code(result) == "hive.slot-generation-taken")
            .count();
        assert_eq!(won, 1, "{results:?}");
        assert!(results
            .iter()
            .any(|result| code(result) == "hive.slot-generation-changed"));
        let folders = fs::read_dir(repo.record().join(GENERATIONS))
            .unwrap()
            .count();
        assert_eq!(folders, seen as usize + 1);
    }
}

/// Design: "worktree가 여러 개여도 자리 합계 3 이하". Claims from the main checkout and a
/// linked worktree share one record in the main checkout.
#[test]
fn slots_total_three_across_worktrees() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    for (target, task) in [
        (&repo.main, "t-1"),
        (&repo.worktree, "t-2"),
        (&repo.main, "t-3"),
    ] {
        let claimed = repo.claim_from(target, 1, task, &[]);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
    let fourth = repo.claim_from(&repo.worktree, 1, "t-4", &[]);
    assert_eq!(code(&fourth), "hive.slot-full", "{fourth}");
    assert_eq!(
        Repo::permits(&repo.worktree),
        1,
        "a full record spends no permit"
    );
    assert_eq!(repo.slot_count(), 3);
    assert!(!repo.worktree.join(SLOT_LEDGER_DIRECTORY).exists());
    let roundabout = resolve_checkout(&repo.worktree.join("sub/..")).unwrap();
    assert_eq!(roundabout.main, normalize(&repo.main));
    let status = run_at("status", &repo.worktree, &[], *START);
    assert_eq!(status["data"]["occupied"], 3);
    assert_eq!(status["data"]["capacity"], 3);
    assert_eq!(status["data"]["shared_from_main_checkout"], true);

    // A folder without Git has one writing worker.
    let plain_root = tempfile::tempdir().unwrap();
    let plain = hive_core::normalize_platform_root(plain_root.path());
    hive_project(&plain);
    let pid = pid();
    let home = repo.home.to_str().unwrap();
    let take = |seen: &str| {
        run_at(
            "takeover",
            &plain,
            &[
                "--host",
                "claude",
                "--session-id",
                TEST_SESSION,
                "--process-id",
                &pid,
                "--generation",
                seen,
            ],
            *START,
        )
    };
    assert_eq!(code(&take("0")), "hive.slot-generation-taken");
    let claim = |task: &str| {
        run_at(
            "claim",
            &plain,
            &[
                "--host",
                "claude",
                "--session-id",
                TEST_SESSION,
                "--process-id",
                "1",
                "--user-root",
                home,
                "--generation",
                "1",
                "--task",
                task,
                "--model",
                WORKER_MODEL,
            ],
            *START,
        )
    };
    assert_eq!(code(&claim("p-1")), "hive.slot-claimed");
    let second = claim("p-2");
    assert_eq!(code(&second), "hive.slot-full", "{second}");
}

/// Rewrite the fixture's user setup with an optional worker limit.
pub(in crate::session) fn user_setup(repo: &Repo, worker_limit: &str) {
    fs::write(
        repo.home.join(".hive/config/user-setup.yml"),
        format!("schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: individual\n  selected:\n    - user-setup\n{worker_limit}usage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n"),
    )
    .unwrap();
}

/// Claim tasks `w-1`, `w-2`, … and return the codes, stopping at the first refusal.
fn claim_until_refused(repo: &Repo, most: usize) -> Vec<String> {
    let mut codes = Vec::new();
    for task in 1..=most {
        let result = repo.claim(1, &format!("w-{task}"));
        codes.push(code(&result).to_owned());
        if code(&result) != "hive.slot-claimed" {
            break;
        }
    }
    codes
}

/// OV170-187: with the setting N the N+1th claim is refused, and status shows the setting.
#[test]
fn the_worker_limit_setting_bounds_the_claims() {
    let repo = repo();
    user_setup(&repo, "worker_limit:\n  mode: custom\n  count: 2\n");
    repo.takeover(TEST_SESSION, 0, false);
    let codes = claim_until_refused(&repo, 5);
    assert_eq!(
        codes,
        ["hive.slot-claimed", "hive.slot-claimed", "hive.slot-full"]
    );
    let home = repo.home.to_str().unwrap();
    let status = run_at("status", &repo.main, &["--user-root", home], *START);
    assert_eq!(status["data"]["capacity"], 2, "{status}");
    assert_eq!(status["data"]["worker_limit"]["setting"], 2);
    assert_eq!(status["data"]["worker_limit"]["source"], "user-setup");
    // Without the user root the status cannot read the setting and names the default.
    let plain = run_at("status", &repo.main, &[], *START);
    assert_eq!(plain["data"]["worker_limit"]["source"], "default");
}

/// OV170-187: a number above 3 still stops at the slots `auto` allows now (3 at most), and
/// "no limit" claims exactly up to that number.
#[test]
fn usage_monitor_allowed_slots_cap_a_larger_setting() {
    for setting in [
        "worker_limit:\n  mode: custom\n  count: 5\n",
        "worker_limit:\n  mode: unlimited\n",
    ] {
        let repo = repo();
        user_setup(&repo, setting);
        repo.takeover(TEST_SESSION, 0, false);
        let codes = claim_until_refused(&repo, 6);
        assert_eq!(codes.len(), 4, "{setting}: {codes:?}");
        assert_eq!(codes[3], "hive.slot-usage-limit", "{setting}: {codes:?}");
    }
}

/// OV170-187: a setup without the answer keeps 3; a project can lower the user's limit but
/// never raise it; a damaged project value refuses the claim.
#[test]
fn an_older_setup_keeps_three_and_a_project_only_lowers_it() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let codes = claim_until_refused(&repo, 5);
    assert_eq!(codes.len(), 4, "{codes:?}");
    assert_eq!(codes[3], "hive.slot-full");

    let repo = self::repo();
    user_setup(&repo, "worker_limit:\n  mode: custom\n  count: 3\n");
    let answers = repo.main.join(".hive/setup-answers.yml");
    fs::write(&answers, "worker_limit:\n  mode: unlimited\n").unwrap();
    repo.takeover(TEST_SESSION, 0, false);
    let home = repo.home.to_str().unwrap();
    let status = run_at("status", &repo.worktree, &["--user-root", home], *START);
    assert_eq!(status["data"]["capacity"], 3, "a project never raises it");
    assert_eq!(status["data"]["worker_limit"]["source"], "user-setup");
    fs::write(&answers, "worker_limit:\n  mode: custom\n  count: 1\n").unwrap();
    let status = run_at("status", &repo.worktree, &["--user-root", home], *START);
    assert_eq!(status["data"]["capacity"], 1);
    assert_eq!(status["data"]["worker_limit"]["source"], "project");
    let codes = claim_until_refused(&repo, 3);
    assert_eq!(codes, ["hive.slot-claimed", "hive.slot-full"]);
    fs::write(&answers, "worker_limit:\n  mode: custom\n").unwrap();
    let action = parse_action(Some("status")).unwrap();
    let parsed = parse(
        action,
        &[
            "--target".to_owned(),
            repo.main.to_str().unwrap().to_owned(),
        ],
    )
    .unwrap();
    let Err(error) = execute(action, &parsed, *START) else {
        panic!("a damaged project worker_limit must refuse");
    };
    assert!(error.contains("worker_limit"), "{error}");
}

/// Reservation row 1: after a takeover the old ticket's `confirm-launch`, `update` and
/// `release` are all refused and the new owner's reservation is unchanged.
#[test]
fn row_one_stale_tickets_change_nothing_after_a_takeover() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim(1, "t-1");
    let old = &claimed["data"]["ticket"];
    let taken = repo.takeover(OTHER, 1, true);
    assert_eq!(taken["data"]["tickets"].as_array().unwrap().len(), 1);
    let task_file = repo.record().join("slots/slot-1/task.json");
    let before = fs::read(&task_file).unwrap();
    for (action, more) in [
        ("confirm-launch", vec!["--worker", "w-1"]),
        ("update", vec!["--state", "uncertain"]),
        ("release", vec!["--outcome", "cancelled"]),
    ] {
        let answer = repo.with_ticket(action, old, &more);
        assert_eq!(code(&answer), "hive.slot-ticket-stale", "{action} {answer}");
        assert_eq!(answer["exit_code"], 3);
        assert_eq!(fs::read(&task_file).unwrap(), before, "{action}");
    }
    // The carried-over ticket works for the new owner.
    let new = &taken["data"]["tickets"][0]["ticket"];
    let confirmed = repo.with_ticket("confirm-launch", new, &["--worker", "w-1"]);
    assert_eq!(
        code(&confirmed),
        "hive.slot-launch-confirmed",
        "{confirmed}"
    );
    let task: SlotTask = serde_json::from_slice(&fs::read(&task_file).unwrap()).unwrap();
    assert_eq!(task.generation, 2);
    assert_eq!(task.transferred_from_generation, Some(1));
    // The stale orchestrator reserves nothing more.
    let stale = repo.claim(1, "t-2");
    assert_eq!(code(&stale), "hive.slot-generation-stale", "{stale}");
    assert_eq!(repo.slot_count(), 1);
}

/// Reservation row 2: a worker started by an orchestrator that lost its generation stops at
/// `verify` without editing.
#[test]
fn row_two_a_worker_of_a_stale_orchestrator_stops_at_verify() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim(1, "t-1");
    let ticket = &claimed["data"]["ticket"];
    let current = repo.with_ticket("verify", ticket, &[]);
    assert_eq!(code(&current), "hive.slot-ticket-current", "{current}");
    repo.takeover(OTHER, 1, true);
    let stale = repo.with_ticket("verify", ticket, &[]);
    assert_eq!(code(&stale), "hive.slot-ticket-stale", "{stale}");
    assert_eq!(stale["exit_code"], 3);
    assert!(stale["next_action"]
        .as_str()
        .unwrap()
        .contains("stop without editing"));
    let invalid = repo.with_ticket("verify", &json!("not-a-ticket"), &[]);
    assert_eq!(code(&invalid), "hive.slot-ticket-invalid");
}

/// Reservation row 3, the recovery table: an abandoned initialization, a slot folder without
/// `task.json` and a reservation stuck in `launching`; only a reservation without traces
/// becomes `never-started`.
#[test]
#[allow(clippy::too_many_lines)]
fn row_three_recovery_follows_the_table() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    // Recovery row 1: generation 2's folder exists without its owner record.
    fs::create_dir(repo.record().join("generations/gen-0002")).unwrap();
    let young = repo.takeover(TEST_SESSION, 2, false);
    assert_eq!(code(&young), "hive.slot-generation-initializing", "{young}");
    let pid = pid();
    let abandoned = run_at(
        "takeover",
        &repo.main,
        &[
            "--host",
            "claude",
            "--session-id",
            TEST_SESSION,
            "--process-id",
            &pid,
            "--generation",
            "2",
        ],
        *START + 700,
    );
    assert_eq!(
        code(&abandoned),
        "hive.slot-generation-taken",
        "{abandoned}"
    );
    assert_eq!(abandoned["data"]["generation"], 3);
    assert_eq!(abandoned["data"]["abandoned_generations"], json!([2]));
    assert_eq!(
        abandoned["data"]["reason"],
        "after-abandoned-initialization"
    );

    // Recovery row 2: a slot folder without `task.json`.
    fs::create_dir_all(repo.record().join("slots/slot-2")).unwrap();
    let release_orphan = |now: u64| {
        run_at(
            "release",
            &repo.main,
            &[
                "--host",
                "claude",
                "--session-id",
                TEST_SESSION,
                "--generation",
                "3",
                "--slot",
                "2",
            ],
            now,
        )
    };
    let status = run_at("status", &repo.main, &[], *START);
    assert_eq!(
        status["data"]["slots"][0]["recovery"],
        "folder-initializing"
    );
    assert_eq!(code(&release_orphan(*START)), "hive.slot-not-orphan");
    let released = release_orphan(*START + 700);
    assert_eq!(code(&released), "hive.slot-released", "{released}");
    assert_eq!(repo.slot_count(), 0);
    let done = fs::read_dir(repo.record().join(DONE)).unwrap().count();
    assert_eq!(done, 1, "the orphan is recorded as never-started");

    // Recovery row 3: `launching` without `confirm-launch`.
    let worktree = repo.main.parent().unwrap().join("wt-task");
    fs::create_dir_all(&worktree).unwrap();
    let claimed = repo.claim_from(
        &repo.main,
        3,
        "t-launch",
        &[
            "--branch",
            "feature/t-launch",
            "--worktree",
            worktree.to_str().unwrap(),
        ],
    );
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    let ticket = &claimed["data"]["ticket"];
    let status = run_at("status", &repo.main, &[], *START + 700);
    assert_eq!(status["data"]["slots"][0]["recovery"], "launch-unconfirmed");
    // A worktree is a trace: never-started is refused, the slot stays held.
    let traced = repo.with_ticket("release", ticket, &["--outcome", "never-started"]);
    assert_eq!(code(&traced), "hive.slot-traces-found", "{traced}");
    fs::remove_dir(&worktree).unwrap();
    // So is a branch.
    let branch = repo.main.join(".git/refs/heads/feature/t-launch");
    fs::create_dir_all(branch.parent().unwrap()).unwrap();
    fs::write(&branch, "0123456789abcdef0123456789abcdef01234567\n").unwrap();
    let traced = repo.with_ticket("release", ticket, &["--outcome", "never-started"]);
    assert_eq!(code(&traced), "hive.slot-traces-found", "{traced}");
    let uncertain = repo.with_ticket("update", ticket, &["--state", "uncertain"]);
    assert_eq!(code(&uncertain), "hive.slot-updated", "{uncertain}");
    fs::remove_file(&branch).unwrap();
    fs::write(
        repo.main.join(".git/packed-refs"),
        "# pack-refs with: peeled\n0123456789abcdef0123456789abcdef01234567 refs/heads/feature/t-launch\n",
    )
    .unwrap();
    let traced = repo.with_ticket("release", ticket, &["--outcome", "never-started"]);
    assert_eq!(code(&traced), "hive.slot-traces-found", "packed ref");
    fs::remove_file(repo.main.join(".git/packed-refs")).unwrap();
    // No trace left: never-started.
    let released = repo.with_ticket("release", ticket, &["--outcome", "never-started"]);
    assert_eq!(code(&released), "hive.slot-released", "{released}");

    // A reservation with a confirmed worker did start.
    let claimed = repo.claim(3, "t-started");
    let ticket = &claimed["data"]["ticket"];
    repo.with_ticket("confirm-launch", ticket, &["--worker", "w-9"]);
    let refused = repo.with_ticket("release", ticket, &["--outcome", "never-started"]);
    assert_eq!(code(&refused), "hive.slot-traces-found", "{refused}");
    assert_eq!(repo.slot_count(), 1);
}

/// OV170-329: a claim without any measurement succeeds with the label. Only the desktop app, whose
/// agent has the tool, is told how to hand Hive a value; no terminal hears of `get_usage`.
#[test]
fn an_unmeasured_claim_goes_on_with_the_label() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    fs::remove_dir_all(repo.main.join(".hive/runtime/usage-readings")).unwrap();
    for (task, desktop) in [("t-1", true), ("t-2", false)] {
        let shell = crate::usage_control::ClaudeShell {
            session: Some("another-session".to_owned()),
            desktop,
        };
        let claimed = crate::usage_control::from_shell(Some(shell), || repo.claim(1, task));
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        assert_eq!(claimed["data"]["report_label"], "usage unconfirmed");
        let message = claimed["message"].as_str().unwrap();
        assert!(message.starts_with("usage unconfirmed: "), "{message}");
        let next = claimed["data"]["measure_usage"].as_str();
        assert_eq!(
            next.is_some_and(|next| next.contains("hive usage relay")),
            desktop
        );
        assert_eq!(claimed.to_string().contains("get_usage"), desktop);
    }
}

pub(in crate::session) fn store_user_reading(repo: &Repo, age: u64, five_hour: f64, weekly: f64) {
    use crate::usage_tools::reading::{write, Limit, ToolReading};
    let now = super::now();
    let stored = ToolReading::new("claude", "claude-statusline", now - age)
        .with_limit(Limit::FiveHour, five_hour, now + 3 * 3_600)
        .with_limit(Limit::Weekly, weekly, now + 86_400);
    assert!(write(&repo.home, &stored, now).unwrap());
}

/// OV170-329 defect C: a session with hooks off is judged by the user's newest reading. A healthy
/// one lets it claim as measured, one past the line refuses it until the user says to go ahead,
/// and a stale one above the line is unknown.
#[test]
fn a_session_without_its_own_reading_uses_the_users_newest_one() {
    for (age, five_hour, weekly, expected) in [
        (0, 99.0, 100.0, "hive.usage-allowed"),
        (14 * 60, 99.0, 100.0, "hive.usage-allowed"),
        (16 * 60, 99.0, 100.0, "hive.usage-observation-warning"),
        (0, 80.0, 3.0, "hive.usage-auto-weekly-floor"),
        (3_600, 80.0, 3.0, "hive.usage-auto-weekly-floor"),
    ] {
        let repo = repo();
        repo.takeover(TEST_SESSION, 0, false);
        fs::remove_dir_all(repo.main.join(".hive/runtime/usage-readings")).unwrap();
        store_user_reading(&repo, age, five_hour, weekly);
        let mut answer = repo.claim(1, "t-1");
        if expected.starts_with("hive.usage-auto") {
            assert_eq!(code(&answer), expected, "{answer}");
            crate::usage_monitor::reminder::continue_for_test(
                &repo.home,
                TEST_SESSION,
                false,
                super::now(),
            );
            answer = repo.claim(1, "t-1");
            assert_eq!(answer["data"]["usage_code"], "hive.usage-user-go-ahead");
        } else {
            assert_eq!(answer["data"]["usage_code"], expected, "{answer}");
        }
        assert_eq!(code(&answer), "hive.slot-claimed", "{answer}");
        // OV170-372: the field never contradicts the code beside it.
        assert_eq!(
            answer["data"]["user_go_ahead"],
            answer["data"]["usage_code"] == "hive.usage-user-go-ahead"
        );
        assert_eq!(
            answer["data"]["report_label"].is_string(),
            expected == "hive.usage-observation-warning"
        );
    }
}

/// Save `language` as the user's interface language.
pub(in crate::session) fn speak(repo: &Repo, language: &str) {
    let setup = repo.home.join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&setup).unwrap();
    let text = text.replace(
        "interface_language: en",
        &format!("interface_language: {language}"),
    );
    fs::write(&setup, text).unwrap();
}

/// OV170-372: a held claim says when its limit resets, in the saved language.
#[test]
fn a_held_claim_speaks_the_saved_language_and_names_the_reset() {
    for (language, limit, reset) in [
        ("en", "the 5-hour limit has 10% left", "Reset time: 2"),
        ("ko", "5시간 한도가 10% 남아", "초기화 시각: 2"),
    ] {
        let repo = repo();
        speak(&repo, language);
        repo.takeover(TEST_SESSION, 0, false);
        fs::remove_dir_all(repo.main.join(".hive/runtime/usage-readings")).unwrap();
        store_user_reading(&repo, 0, 10.0, 90.0);
        let held = repo.claim(1, "t-1");
        assert_eq!(code(&held), "hive.usage-auto-threshold", "{held}");
        let message = held["message"].as_str().unwrap();
        assert!(
            message.contains(limit) && message.contains(reset),
            "{message}"
        );
    }
}

/// OV170-329 defect C, second case: the session's own folder is not `--target`. The value it
/// relayed from there is found for the claim.
#[test]
fn a_claim_finds_the_reading_its_session_sent_from_another_folder() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    fs::remove_dir_all(repo.main.join(".hive/runtime/usage-readings")).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let relay = |used: u8| {
        let relayed = crate::usage_control::relay_answer_for_test(
            elsewhere.path(),
            &repo.home,
            TEST_SESSION,
            1,
            (10, used),
            super::now(),
        );
        assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
        // Only the session's own copy may answer here.
        let shared = ".hive/runtime/usage-readings/tools/claude.json";
        let _ = fs::remove_file(repo.home.join(shared));
    };
    relay(10);
    let claimed = repo.claim(1, "t-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["usage_code"], "hive.usage-allowed");
    relay(99);
    let refused = repo.claim(1, "t-2");
    assert_eq!(code(&refused), "hive.usage-auto-weekly-floor", "{refused}");
}

/// OV170-329: a refill (reset ticket) keeps the reset time. Through `hive usage relay`: 3% left
/// refuses the claim and the full limit relayed later lets it start, also when another session of the
/// user relayed it and that was more than 15 minutes ago.
#[test]
fn a_refill_with_the_same_reset_lets_a_relaying_session_claim_again() {
    for (other, low_age, full_age, expected) in [
        (false, 60, 0, "hive.usage-allowed"),
        (true, 3_600, 60, "hive.usage-allowed"),
        (true, 3_600, 1_200, "hive.usage-observation-warning"),
    ] {
        let repo = repo();
        repo.takeover(TEST_SESSION, 0, false);
        fs::remove_dir_all(repo.main.join(".hive/runtime/usage-readings")).unwrap();
        let now = super::now();
        let relay = |session: &str, left: u8, age: u64| {
            let relayed = crate::usage_control::relay_answer_until_for_test(
                &repo.main,
                &repo.home,
                session,
                1,
                (10, 100 - left),
                (now - age, now + 3 * 3_600),
            );
            assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
        };
        relay(TEST_SESSION, 3, low_age);
        let refused = repo.claim(1, "t-1");
        assert_eq!(code(&refused), "hive.usage-auto-weekly-floor", "{refused}");
        relay(if other { "another" } else { TEST_SESSION }, 100, full_age);
        let claimed = repo.claim(1, "t-1");
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        assert_eq!(claimed["data"]["usage_code"], expected, "{claimed}");
    }
}

/// OV170-329 defect D: without `--user-root` a claim reads the signed-in user's setup, so every
/// host selected there works in a project whose primary host is another one.
#[test]
fn a_claim_without_user_root_uses_the_signed_in_users_setup() {
    let repo = repo();
    fs::write(
        repo.main.join(".hive/config/harness.toml"),
        crate::usage_control::test_installed_config("codex", true, false),
    )
    .unwrap();
    let pid = pid();
    let session = ["--host", "claude", "--session-id", TEST_SESSION];
    let run = |action: &str, more: &[&str]| {
        let words = [&session[..], more].concat();
        run_at(action, &repo.main, &words, *START)
    };
    let claim = |task: &str| {
        run(
            "claim",
            &[
                "--process-id",
                "1",
                "--generation",
                "1",
                "--task",
                task,
                "--model",
                WORKER_MODEL,
            ],
        )
    };
    crate::usage_control::set_default_user_root(Some(repo.home.clone()));
    let taken = run("takeover", &["--process-id", &pid, "--generation", "0"]);
    assert_eq!(taken["exit_code"], 0, "{taken}");
    let claimed = claim("t-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["usage_code"], "hive.usage-allowed");
    let ticket = &claimed["data"]["ticket"];
    let updated = repo.with_ticket("update", ticket, &["--model", "claude-sonnet-5-5"]);
    assert_eq!(code(&updated), "hive.slot-updated", "{updated}");
    // A host the user did not select stays refused, in words that say so.
    let setup = repo.home.join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&setup).unwrap();
    fs::write(&setup, text.replace("  - claude\n", "  - codex\n")).unwrap();
    let refused = claim("t-2");
    crate::usage_control::set_default_user_root(None);
    assert_eq!(refused["exit_code"], 3, "{refused}");
    let message = refused["message"].as_str().unwrap();
    assert!(message.contains("does not select it"), "{message}");
    assert_eq!(repo.slot_count(), 1);
}

/// OV170-246 (decision D6): a terminal session that nothing can measure reserves its slots with
/// one notice, and the worker limit still refuses the fourth.
#[test]
fn an_unmeasurable_terminal_claims_up_to_the_worker_limit_with_one_notice() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    fs::remove_dir_all(repo.main.join(".hive/runtime/usage-readings")).unwrap();
    let shell = crate::usage_control::ClaudeShell {
        session: Some(TEST_SESSION.to_owned()),
        desktop: false,
    };
    crate::usage_control::from_shell(Some(shell), || {
        for (index, task) in ["t-1", "t-2", "t-3"].into_iter().enumerate() {
            let claimed = repo.claim(1, task);
            assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
            assert_eq!(
                claimed["data"]["usage_code"],
                "hive.usage-observation-warning"
            );
            let notice = claimed["data"]["unmeasured_notice"].as_str();
            assert_eq!(notice.is_some(), index == 0, "{claimed}");
            let message = claimed["message"].as_str().unwrap();
            assert_eq!(message.contains("cannot be measured"), index == 0);
        }
        let refused = repo.claim(1, "t-4");
        assert_eq!(code(&refused), "hive.slot-full", "{refused}");
        assert_eq!(repo.slot_count(), 3);
    });
}

/// OV170-240: a reservation returned as `never-started` ran nothing, so the task is claimed again
/// without `--retry` and uses up no run. `done` and `cancelled` tasks still never run again.
#[test]
fn a_never_started_task_is_claimed_again_without_retry() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let release = |ticket: &Value, outcome: &str| {
        let released = repo.with_ticket("release", ticket, &["--outcome", outcome]);
        assert_eq!(code(&released), "hive.slot-released", "{released}");
    };
    let claimed = repo.claim(1, "t-1");
    release(&claimed["data"]["ticket"], "never-started");
    let again = repo.claim(1, "t-1");
    assert_eq!(code(&again), "hive.slot-claimed", "{again}");
    assert_eq!(again["data"]["attempt"], 1, "{again}");
    // The old ticket stays dead, and a failed run still counts toward the retry limit.
    let old = repo.with_ticket("verify", &claimed["data"]["ticket"], &[]);
    assert_ne!(old["exit_code"], 0, "{old}");
    let ticket = &again["data"]["ticket"];
    repo.with_ticket("confirm-launch", ticket, &["--worker", "w"]);
    release(ticket, "failed");
    assert_eq!(code(&repo.claim(1, "t-1")), "hive.slot-task-done");
    let retry = repo.claim_from(&repo.main, 1, "t-1", &["--retry"]);
    assert_eq!(retry["data"]["attempt"], 2, "{retry}");
    release(&retry["data"]["ticket"], "never-started");
    let again = repo.claim(1, "t-1");
    assert_eq!(code(&again), "hive.slot-claimed", "{again}");
    assert_eq!(again["data"]["attempt"], 2, "the failed run still counts");
    release(&again["data"]["ticket"], "never-started");
    for outcome in ["done", "cancelled"] {
        let claimed = repo.claim(1, outcome);
        let ticket = &claimed["data"]["ticket"];
        repo.with_ticket("confirm-launch", ticket, &["--worker", "w"]);
        release(ticket, outcome);
        for retry in [&[][..], &["--retry"][..]] {
            let refused = repo.claim_from(&repo.main, 1, outcome, retry);
            assert_eq!(code(&refused), "hive.slot-task-done", "{refused}");
        }
    }
    // The same rule holds once the full record has shrunk to an index line.
    let line = |task: &str, outcome: &str| {
        format!(
            "{{\"task_id\":\"{task}\",\"generation\":1,\"outcome\":\"{outcome}\",\"finished_at_unix_seconds\":1}}\n"
        )
    };
    let index = repo.record().join(DONE).join(INDEX_FILE);
    fs::write(
        index,
        line("old-1", "never-started") + &line("old-2", "failed"),
    )
    .unwrap();
    let shown = run_at("status", &repo.main, &["--task", "old-1"], *START);
    assert!(
        shown["message"].as_str().unwrap().contains("claimed again"),
        "{shown}"
    );
    assert_eq!(code(&repo.claim(1, "old-1")), "hive.slot-claimed");
    assert_eq!(code(&repo.claim(1, "old-2")), "hive.slot-task-done");
}

/// Reservation row 4: after more than one hundred finished tasks the oldest shrink to index
/// lines, and a late notice for one of them starts nothing.
#[test]
fn row_four_a_late_notice_for_a_trimmed_task_starts_nothing() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    for index in 0..102 {
        // A measurement is fresh for 120 seconds; a loaded test machine may need longer.
        write_test_capture(&repo.main, HEALTHY);
        let task = format!("task-{index:03}");
        let claimed = repo.claim(1, &task);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        let ticket = &claimed["data"]["ticket"];
        repo.with_ticket("confirm-launch", ticket, &["--worker", "w"]);
        repo.with_ticket("update", ticket, &["--state", "cleanup"]);
        let released = run_at(
            "release",
            &repo.main,
            &["--ticket", ticket.as_str().unwrap(), "--outcome", "done"],
            *START + index,
        );
        assert_eq!(code(&released), "hive.slot-released", "{released}");
    }
    let done = repo.record().join(DONE);
    let full = fs::read_dir(&done)
        .unwrap()
        .filter(|entry| {
            Path::new(&entry.as_ref().unwrap().file_name())
                .extension()
                .is_some_and(|extension| extension == "json")
        })
        .count();
    assert_eq!(full, 100);
    let index = fs::read_to_string(done.join(INDEX_FILE)).unwrap();
    assert_eq!(index.lines().count(), 2);
    assert!(index.contains("\"task-000\""));
    let late = run_at("status", &repo.main, &["--task", "task-000"], *START);
    assert_eq!(late["data"]["task"]["record"], "trimmed", "{late}");
    assert_eq!(late["data"]["task"]["late_notice"], "ignore");
    let full_record = run_at("status", &repo.main, &["--task", "task-101"], *START);
    assert_eq!(full_record["data"]["task"]["record"], "done");
    let permits = Repo::permits(&repo.main);
    let rerun = repo.claim(1, "task-000");
    assert_eq!(code(&rerun), "hive.slot-task-done", "{rerun}");
    assert_eq!(
        Repo::permits(&repo.main),
        permits,
        "no usage check, no permit"
    );
    assert_eq!(repo.slot_count(), 0);
}

/// OV170-368: a permit that cannot be written reserves the slot all the same and says so; a limit
/// past the line still reserves nothing.
#[test]
fn a_claim_goes_on_when_its_usage_permit_cannot_be_written() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let folder = repo.main.join(".hive/runtime/usage-permits");
    let Some(_refused) =
        crate::usage_control::Refused::new(folder, crate::usage_control::NO_NEW_FILE)
    else {
        return;
    };
    write_test_capture(
        &repo.main,
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 1.0, 120)],
    );
    let held = repo.claim(1, "t-1");
    assert_eq!(code(&held), "hive.usage-auto-weekly-floor", "{held}");
    assert_eq!(repo.slot_count(), 0);
    write_test_capture(&repo.main, HEALTHY);
    let claimed = repo.claim(1, "t-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    let data = &claimed["data"];
    assert_eq!(
        data["warning_code"], "hive.usage-permit-unsaved",
        "{claimed}"
    );
    assert_eq!(repo.slot_count(), 1);
}

/// Every claim goes through the automatic check (OV170-172): with a limit past the line nothing
/// is reserved; a reservation spends one `slot` permit, a retry one `retry` permit.
#[test]
fn claims_pass_the_automatic_check_and_retries_are_bounded() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    fs::remove_dir_all(repo.main.join(".hive/runtime/usage")).ok();
    for entry in fs::read_dir(repo.main.join(".hive/runtime")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap() != "orchestrator" {
            if path.is_dir() {
                fs::remove_dir_all(&path).unwrap();
            } else {
                fs::remove_file(&path).unwrap();
            }
        }
    }
    write_test_capture(
        &repo.main,
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 1.0, 120)],
    );
    let held = repo.claim(1, "t-1");
    assert_eq!(held["exit_code"], 3, "{held}");
    assert_eq!(code(&held), "hive.usage-auto-weekly-floor", "{held}");
    assert_eq!(repo.slot_count(), 0);
    write_test_capture(&repo.main, HEALTHY);
    let claimed = repo.claim(1, "t-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    let permit = claimed["data"]["permit_id"].as_str().unwrap();
    let permit_file = repo.main.join(format!(
        ".hive/runtime/usage-permits/{}.json",
        permit.trim_start_matches("sha256:")
    ));
    let permit: Value = serde_json::from_slice(&fs::read(permit_file).unwrap()).unwrap();
    assert_eq!(permit["kind"], "slot");
    assert_eq!(permit["state"], "consumed");
    // A failed run may run twice more, then it is blocked.
    let mut ticket = claimed["data"]["ticket"].clone();
    for attempt in 1..=3 {
        repo.with_ticket("confirm-launch", &ticket, &["--worker", "w"]);
        let failed = repo.with_ticket("release", &ticket, &["--outcome", "failed"]);
        assert_eq!(code(&failed), "hive.slot-released", "{failed}");
        let retry = repo.claim_from(&repo.main, 1, "t-1", &["--retry"]);
        if attempt == 3 {
            assert_eq!(code(&retry), "hive.slot-retry-exhausted", "{retry}");
        } else {
            assert_eq!(code(&retry), "hive.slot-claimed", "{retry}");
            assert_eq!(retry["data"]["attempt"], attempt + 1);
            ticket = retry["data"]["ticket"].clone();
        }
    }
    let fresh = repo.claim_from(&repo.main, 1, "t-new", &["--retry"]);
    assert_eq!(code(&fresh), "hive.slot-retry-without-failure");
    let rerun = repo.claim(1, "t-1");
    assert_eq!(code(&rerun), "hive.slot-task-done");
}

/// Design: "변경이 남은 worktree → 제거 거부, 보존 경로 보고" and "PR 대기 중에는 계속 점유".
#[test]
fn a_slot_stays_held_while_its_worktree_remains() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let claimed = repo.claim_from(&repo.main, 1, "t-1", &["--worktree", "../wt-1"]);
    let ticket = &claimed["data"]["ticket"];
    repo.with_ticket("confirm-launch", ticket, &["--worker", "w"]);
    let open = repo.with_ticket(
        "update",
        ticket,
        &["--state", "pr-open", "--pull-request", "#7"],
    );
    assert_eq!(code(&open), "hive.slot-updated", "{open}");
    let back = repo.with_ticket("update", ticket, &["--state", "uncertain"]);
    assert_eq!(code(&back), "hive.slot-updated");
    let refused = repo.with_ticket("update", ticket, &["--state", "running"]);
    assert_eq!(
        code(&refused),
        "hive.slot-updated",
        "reconciled back to running"
    );
    let kept = repo.with_ticket("release", ticket, &["--outcome", "done"]);
    assert_eq!(code(&kept), "hive.slot-cleanup-incomplete", "{kept}");
    assert!(kept["message"].as_str().unwrap().contains("../wt-1"));
    assert_eq!(repo.slot_count(), 1);
}

#[test]
fn arguments_are_checked_before_anything_runs() {
    let parse_err = |action: &str, arguments: &[&str]| {
        let action = parse_action(Some(action)).unwrap();
        let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
        parse(action, &arguments).unwrap_err()
    };
    assert!(parse_err("verify", &["--target", "."]).contains("--ticket"));
    assert!(parse_err("update", &["--target", ".", "--ticket", "x"]).contains("one change"));
    assert!(parse_err(
        "update",
        &["--target", ".", "--ticket", "x", "--state", "launching"]
    )
    .contains("--state"));
    assert!(parse_err(
        "release",
        &[
            "--target",
            ".",
            "--ticket",
            "x",
            "--slot",
            "1",
            "--outcome",
            "done"
        ]
    )
    .contains("either"));
    assert!(parse_err("claim", &["--target", ".", "--worker", "w"]).contains("unknown"));
    assert!(parse_err(
        "claim",
        &["--target", ".", "--branch", "../x", "--host", "claude"]
    )
    .contains("--branch"));
    assert!(parse_action(Some("reserve")).is_err());
}

#[test]
fn help_fits_eighty_columns_and_names_every_option() {
    assert!(USAGE.lines().all(|line| line.chars().count() <= 80));
    for action in [
        Action::Status,
        Action::Takeover,
        Action::Claim,
        Action::ConfirmLaunch,
        Action::Verify,
        Action::Update,
        Action::Release,
        Action::Permit,
    ] {
        for option in allowed(action) {
            assert!(USAGE.contains(option), "{option}");
        }
    }
    for word in [
        "status",
        "takeover",
        "claim",
        "confirm-launch",
        "verify",
        "update",
        "release",
        "permit",
    ] {
        assert!(
            USAGE.contains(&format!("hive session slot {word}")),
            "{word}"
        );
    }
}

/// OV170-188: below 10% free space, or without a measurement, a claim reserves nothing and
/// spends no permit; at the floor it reserves as before.
#[test]
fn the_disk_floor_refuses_new_claims() {
    use hive_core::disk_floor::DiskSpace;
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let space = |available_bytes| {
        Some(Ok(DiskSpace {
            available_bytes,
            total_bytes: 1_000,
        }))
    };
    crate::disk_space::set_fake(space(99));
    let below = repo.claim(1, "t-disk");
    crate::disk_space::set_fake(Some(Err("no drive".to_owned())));
    let unmeasured = repo.claim(1, "t-disk");
    crate::disk_space::set_fake(space(100));
    let at_floor = repo.claim(1, "t-disk");
    crate::disk_space::set_fake(None);
    assert_eq!(code(&below), "hive.disk-floor", "{below}");
    assert_eq!(below["exit_code"], 3, "{below}");
    assert!(
        below["message"].as_str().unwrap().contains("(9%)"),
        "{below}"
    );
    assert_eq!(code(&unmeasured), "hive.disk-unmeasured", "{unmeasured}");
    assert_eq!(code(&at_floor), "hive.slot-claimed", "{at_floor}");
    assert_eq!(repo.slot_count(), 1);
    assert_eq!(Repo::permits(&repo.main), 1);
}

// ---- OV170-180: per-session context records ----

const DESKTOP_FIXTURE: &[u8] =
    include_bytes!("../../../../tests/fixtures/usage-control/ccd-get-usage-max-2026-12-16.json");
const STATUSLINE_FIXTURE: &[u8] = include_bytes!(
    "../../../../tests/fixtures/usage-control/claude-statusline-2.1.358-input-2026-12-26.json"
);
const CODEX_FIXTURE: &[u8] = include_bytes!(
    "../../../../tests/fixtures/usage-control/codex-0.179.0-thread-token-usage-updated-2026-12-26.json"
);

fn desktop_fixture_reading() -> hive_core::session_context::ContextReading {
    let answer: Value = serde_json::from_slice(DESKTOP_FIXTURE).unwrap();
    let context = &answer["context"];
    hive_core::session_context::desktop_reading(
        context["status"].as_str().unwrap(),
        context["tokensUsed"].as_u64(),
        context["contextWindow"].as_u64(),
        context["percentUsed"].as_f64(),
        context["autoCompactsAtPercent"].as_f64(),
    )
    .unwrap()
}

/// Design test 78: the three sources' fixtures become one record per session in the main
/// checkout, `slot status` shows each worker's value with its source, and no claim decision
/// reads them.
#[test]
fn seventy_eight_three_source_fixtures_record_per_session_and_show_in_slot_status() {
    use hive_core::session_context::{statusline_reading, ContextSource};
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let statusline: Value = serde_json::from_slice(STATUSLINE_FIXTURE).unwrap();
    let statusline_session = statusline["session_id"].as_str().unwrap();
    let codex: Value = serde_json::from_slice(CODEX_FIXTURE).unwrap();
    let codex_thread = codex["params"]["threadId"].as_str().unwrap();
    let desktop_session = "local_desktop-worker";

    // Readings arrive from the linked worktree; the record is the main checkout's.
    let desktop = context::record(
        &repo.worktree,
        ContextSource::DesktopGetUsage,
        desktop_session,
        desktop_fixture_reading(),
        *START,
    );
    assert_eq!(desktop["recorded"], true, "{desktop}");
    let terminal = context::record(
        &repo.worktree,
        ContextSource::ClaudeStatusLine,
        statusline_session,
        statusline_reading(&statusline["context_window"]).unwrap(),
        *START,
    );
    assert_eq!(terminal["recorded"], true, "{terminal}");
    let threads = vec![codex_thread.to_owned()];
    let thread = context::record_codex_notification(&repo.worktree, &codex, &threads, *START);
    assert_eq!(thread["recorded"], true, "{thread}");
    let foreign = context::record_codex_notification(&repo.worktree, &codex, &[], *START);
    assert_eq!(foreign["reason"], "not-a-hive-thread", "{foreign}");
    let folder = repo
        .record()
        .join(hive_core::session_context::CONTEXT_FOLDER);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    assert!(!repo.worktree.join(SLOT_LEDGER_DIRECTORY).exists());
    for file in fs::read_dir(&folder).unwrap() {
        let text = fs::read_to_string(file.unwrap().path()).unwrap();
        for id in [desktop_session, statusline_session, codex_thread] {
            assert!(!text.contains(id), "the session ID itself is never stored");
        }
    }
    // An older reading never replaces a newer one.
    let stale = context::record(
        &repo.main,
        ContextSource::ClaudeStatusLine,
        desktop_session,
        statusline_reading(&statusline["context_window"]).unwrap(),
        *START - 60,
    );
    assert_eq!(stale["recorded"], true);

    // Not used for decisions: three claims with these records pass exactly as without them.
    let permits = Repo::permits(&repo.main);
    let mut tickets = Vec::new();
    for (task, worker) in [
        ("t-1", desktop_session),
        ("t-2", statusline_session),
        ("t-3", codex_thread),
    ] {
        let claimed = repo.claim(1, task);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        let ticket = claimed["data"]["ticket"].clone();
        repo.with_ticket("confirm-launch", &ticket, &["--worker", worker]);
        tickets.push(ticket);
    }
    assert_eq!(Repo::permits(&repo.main), permits + 3);

    let status = run_at("status", &repo.worktree, &[], *START);
    let slots = status["data"]["slots"].as_array().unwrap();
    let context_of =
        |task: &str| slots.iter().find(|slot| slot["task_id"] == task).unwrap()["context"].clone();
    let first = context_of("t-1");
    assert_eq!(first["session"]["source"], "ccd.get_usage", "{first}");
    assert_eq!(first["session"]["tokens"], 97_549);
    assert_eq!(first["session"]["context_window"], 400_000);
    assert_eq!(first["session"]["used_percent"], 24.0);
    assert_eq!(first["used_for_usage_decisions"], false);
    assert_eq!(
        first["display"]["ko"][0],
        "문맥 24% (97,549 / 400,000 토큰, 출처: 데스크톱 get_usage)"
    );
    let second = context_of("t-2");
    assert_eq!(second["session"]["source"], "claude.statusline");
    assert_eq!(second["session"]["tokens"], 67_814);
    assert_eq!(second["session"]["used_percent"], 7.0);
    assert_eq!(
        second["display"]["en"][0],
        "context 7% (67,814 / 1,000,000 tokens, source: terminal status line)"
    );
    let third = context_of("t-3");
    assert_eq!(third["session"]["source"], "codex.thread-token-usage");
    assert_eq!(third["session"]["tokens"], 21_900);
    assert_eq!(third["session"]["used_percent"], Value::Null);
    assert_eq!(
        third["display"]["ko"][0],
        "문맥 (21,900 / 828,400 토큰, 마지막 턴, 출처: Codex 스레드 알림)"
    );
}

/// Design test 29: a worker with a session value shows the number and its source; each subagent
/// is "not measured" and no number is estimated for it or for a worker without a record.
#[test]
fn twenty_nine_session_values_show_with_source_and_subagents_are_not_measured() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    context::record(
        &repo.main,
        hive_core::session_context::ContextSource::DesktopGetUsage,
        "worker-with-value",
        desktop_fixture_reading(),
        *START,
    );
    for (task, worker) in [
        ("t-1", "worker-with-value"),
        ("t-2", "worker-without-value"),
    ] {
        let claimed = repo.claim(1, task);
        repo.with_ticket(
            "confirm-launch",
            &claimed["data"]["ticket"],
            &["--worker", worker],
        );
    }
    let unlaunched = repo.claim(1, "t-3");
    assert_eq!(code(&unlaunched), "hive.slot-claimed", "{unlaunched}");
    let status = run_at("status", &repo.main, &[], *START);
    for slot in status["data"]["slots"].as_array().unwrap() {
        let context = &slot["context"];
        assert_eq!(context["subagents"]["status"], "not-measured", "{slot}");
        for language in ["ko", "en"] {
            let subagent = context["display"][language][1].as_str().unwrap();
            assert!(!subagent.chars().any(|c| c.is_ascii_digit()), "{subagent}");
        }
        if slot["task_id"] == "t-1" {
            assert_eq!(context["session"]["status"], "measured");
            assert!(context["display"]["ko"][0]
                .as_str()
                .unwrap()
                .contains("출처: 데스크톱 get_usage"));
        } else {
            assert_eq!(
                context["session"],
                json!({"status": "not-measured"}),
                "{slot}"
            );
            assert_eq!(context["display"]["ko"][0], "문맥: 측정 없음");
            assert_eq!(context["display"]["en"][0], "context: not measured");
        }
    }
}

/// A folder that is not a Hive project gets no record and no `.hive` folder.
#[test]
fn context_readings_never_create_a_hive_project() {
    let root = tempfile::tempdir().unwrap();
    let plain = hive_core::normalize_platform_root(root.path()).join("plain");
    fs::create_dir_all(plain.join(".git")).unwrap();
    let answer = context::record(
        &plain,
        hive_core::session_context::ContextSource::ClaudeStatusLine,
        "s",
        desktop_fixture_reading(),
        *START,
    );
    assert_eq!(answer["reason"], "no-slot-record", "{answer}");
    assert!(!plain.join(".hive").exists());
}

// OV170-166: what `auto` makes of a claim (design "소비자: orchestrator", tests 13–18, 65, 70).

/// The short limit is low and resets in two hours at a matching pace: `small-only`, 2 slots.
pub(super) const SMALL_ONLY_TWO: &[(&str, u32, f64, u64)] =
    &[("session", 300, 35.0, 120), ("weekly", 10_080, 80.0, 120)];
/// The short limit runs out before its reset: `small-only`, 1 slot. 25% left is still
/// above the saved 20% threshold.
const SMALL_ONLY_ONE: &[(&str, u32, f64, u64)] =
    &[("session", 300, 25.0, 200), ("weekly", 10_080, 80.0, 120)];

pub(super) fn small(repo: &Repo, task: &str, more: &[&str]) -> Value {
    let mut extra = vec!["--size", "small"];
    extra.extend_from_slice(more);
    repo.claim_from(&repo.main, 1, task, &extra)
}

fn task_record(repo: &Repo, slot: &Value) -> Value {
    let path = repo
        .record()
        .join(SLOTS)
        .join(format!("slot-{}", slot.as_u64().unwrap()))
        .join(TASK_FILE);
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Remove every usage reading of the main checkout, keeping the slot record.
pub(crate) fn forget_local_measurement(repo: &Repo) {
    for entry in fs::read_dir(repo.main.join(".hive/runtime")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap() != "orchestrator" {
            if path.is_dir() {
                fs::remove_dir_all(&path).unwrap();
            } else {
                fs::remove_file(&path).unwrap();
            }
        }
    }
}

/// Test 13 and 17: with 2 slots allowed the third claim is refused with its reason code, starts
/// no worker, and the refusal names the `auto` state, its reason and the next reset in one line.
#[test]
fn thirteen_a_third_claim_is_refused_when_two_slots_are_allowed() {
    let repo = repo();
    write_test_capture(&repo.main, SMALL_ONLY_TWO);
    repo.takeover(TEST_SESSION, 0, false);
    for task in ["s-1", "s-2"] {
        let claimed = small(&repo, task, &[]);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        assert_eq!(claimed["data"]["allowed_slots"], 2);
    }
    let third = small(&repo, "s-3", &[]);
    assert_eq!(code(&third), "hive.slot-usage-limit", "{third}");
    assert_eq!(third["exit_code"], 3);
    assert_eq!(repo.slot_count(), 2, "no worker starts");
    let message = third["message"].as_str().unwrap();
    assert!(
        message.contains("allows 2 slots now and 2 are held"),
        "{message}"
    );
    assert!(
        message.contains("resets at 2") && message.contains(" (UTC+09:00)"),
        "{message}"
    );
    assert!(
        message.ends_with("usage auto state small-only (hive.usage-auto-small-only)"),
        "{message}"
    );
    assert_eq!(message.lines().count(), 1, "{message}");
}

/// Test 14: three workers running when the allowed slots drop to 1 keep running; new claims are
/// refused until fewer than 1 slot is held.
#[test]
fn fourteen_running_workers_keep_their_slots_when_the_allowed_number_drops() {
    let repo = repo();
    // A worker limit above 3, so only the usage monitor holds the claims back.
    user_setup(&repo, "worker_limit:\n  mode: custom\n  count: 5\n");
    repo.takeover(TEST_SESSION, 0, false);
    let mut tickets = Vec::new();
    for task in ["r-1", "r-2", "r-3"] {
        let claimed = small(&repo, task, &[]);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        let ticket = claimed["data"]["ticket"].clone();
        let launched = repo.with_ticket("confirm-launch", &ticket, &["--worker", task]);
        assert_eq!(code(&launched), "hive.slot-launch-confirmed", "{launched}");
        tickets.push(ticket);
    }
    write_test_capture(&repo.main, SMALL_ONLY_ONE);
    for (index, ticket) in tickets.iter().enumerate() {
        let refused = small(&repo, &format!("n-{index}"), &[]);
        assert_eq!(code(&refused), "hive.slot-usage-limit", "{refused}");
        assert_eq!(
            repo.slot_count(),
            3 - index,
            "running workers are never stopped"
        );
        let verified = repo.with_ticket("verify", ticket, &[]);
        assert_eq!(
            verified["exit_code"], 0,
            "a running worker stays valid: {verified}"
        );
        let released = repo.with_ticket("release", ticket, &["--outcome", "done"]);
        assert_eq!(code(&released), "hive.slot-released", "{released}");
    }
    let claimed = small(&repo, "n-last", &[]);
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["allowed_slots"], 1);
}

/// Test 15: under `task_size: small` a large task, or one claimed without a size, is never
/// started as it is; the small pieces it is split into start and record their size.
#[test]
fn fifteen_a_large_task_under_small_only_is_split_or_deferred() {
    let repo = repo();
    write_test_capture(&repo.main, SMALL_ONLY_TWO);
    repo.takeover(TEST_SESSION, 0, false);
    for more in [&[][..], &["--size", "large"][..]] {
        let refused = repo.claim_from(&repo.main, 1, "big", more);
        assert_eq!(code(&refused), "hive.slot-task-too-large", "{refused}");
        assert!(
            refused["next_action"].as_str().unwrap().contains("split"),
            "{refused}"
        );
    }
    assert_eq!(repo.slot_count(), 0);
    let piece = small(&repo, "big-part-1", &[]);
    assert_eq!(code(&piece), "hive.slot-claimed", "{piece}");
    assert_eq!(piece["data"]["size"], "small");
    assert_eq!(task_record(&repo, &piece["data"]["slot"])["size"], "small");
    // A plentiful short limit starts the large task as it is.
    let repo = self::repo();
    repo.takeover(TEST_SESSION, 0, false);
    let large = repo.claim_from(&repo.main, 1, "big", &["--size", "large"]);
    assert_eq!(code(&large), "hive.slot-claimed", "{large}");
    assert_eq!(task_record(&repo, &large["data"]["slot"])["size"], "large");
}

/// Test 16: under `tier_bias: lower` an easy task gets the next lighter difficulty key and a
/// hard one is deferred, never lowered; the difficulty is always one of the roster's keys.
#[test]
fn sixteen_tier_bias_lowers_easy_tasks_and_defers_hard_ones() {
    let repo = repo();
    write_test_capture(&repo.main, SMALL_ONLY_TWO);
    repo.takeover(TEST_SESSION, 0, false);
    let hard = small(&repo, "hard", &["--difficulty", "standard", "--hard"]);
    assert_eq!(code(&hard), "hive.slot-task-deferred", "{hard}");
    assert_eq!(repo.slot_count(), 0);
    let easy = small(&repo, "easy", &["--difficulty", "standard"]);
    assert_eq!(code(&easy), "hive.slot-claimed", "{easy}");
    assert_eq!(easy["data"]["difficulty"], "light");
    assert_eq!(easy["data"]["difficulty_lowered"], true);
    // Test 17: a lowered tier is reported in one line with state, reason and next reset.
    let report = easy["data"]["report"].as_str().unwrap();
    assert!(
        report.starts_with("usage auto state small-only (hive.usage-auto-small-only); next reset "),
        "{report}"
    );
    assert_eq!(
        task_record(&repo, &easy["data"]["slot"])["difficulty"],
        "light"
    );
    let lightest = small(&repo, "tiny", &["--difficulty", "trivial"]);
    assert_eq!(lightest["data"]["difficulty"], "trivial");
    assert_eq!(lightest["data"]["difficulty_lowered"], false);
    for claimed in [&easy, &lightest] {
        let difficulty = claimed["data"]["difficulty"].as_str().unwrap();
        assert!(TASK_DIFFICULTIES.contains(&difficulty), "{difficulty}");
    }
    // At the table's tier nothing is lowered, a hard task starts, and nothing is reported.
    let repo = self::repo();
    repo.takeover(TEST_SESSION, 0, false);
    let table = small(&repo, "hard", &["--difficulty", "standard", "--hard"]);
    assert_eq!(code(&table), "hive.slot-claimed", "{table}");
    assert_eq!(table["data"]["difficulty"], "standard");
    assert_eq!(table["data"]["report"], Value::Null);
    let parse_error = parse(
        Action::Claim,
        &[
            "--target".to_owned(),
            ".".to_owned(),
            "--difficulty".to_owned(),
            "hard".to_owned(),
        ],
    )
    .unwrap_err();
    assert!(
        parse_error.contains("standard, light or trivial"),
        "{parse_error}"
    );
}

/// Tests 24 and 65, changed by OV170-329: in the terminal (status line only) no Claude model's own
/// limit can be read. Unknown is no reason to refuse, so one model may hold every slot.
#[test]
fn sixty_five_a_model_with_an_unknown_own_limit_has_no_cap() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    for (task, name) in [
        ("m-1", "claude-opus-5-5"),
        ("m-2", "opus"),
        ("m-3", "claude-opus-5-5"),
    ] {
        let claimed = repo.claim_from(&repo.main, 1, task, &["--size", "large", "--model", name]);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
}

/// Relay a plentiful desktop answer whose `Weekly · Sonnet` limit is `sonnet_used` percent used,
/// with no local measurement, and return the claim answers for Sonnet and for Opus.
fn claim_with_sonnet_limit(sonnet_used: u8) -> (Value, Value) {
    let repo = repo_with_sonnet_limit(sonnet_used);
    let claim = |task: &str, model: &str| {
        repo.claim_from(&repo.main, 1, task, &["--size", "large", "--model", model])
    };
    (
        claim("s-1", "claude-sonnet-5-6"),
        claim("o-1", "claude-opus-5-5"),
    )
}

pub(super) fn repo_with_sonnet_limit(sonnet_used: u8) -> Repo {
    let repo = repo();
    // The owner names the process that relayed, as an orchestrator session does.
    let owner = ["--host", "claude", "--session-id", TEST_SESSION];
    let words = [&owner[..], &["--process-id", "1", "--generation", "0"]].concat();
    run_at("takeover", &repo.main, &words, *START);
    forget_local_measurement(&repo);
    let relayed = crate::usage_control::relay_model_answer_for_test(
        &repo.main,
        &repo.home,
        TEST_SESSION,
        (10, 10, sonnet_used),
        super::now(),
    );
    assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
    repo
}

/// Test 24a: where per-model limits are read (the desktop relay's `Weekly · <model>`), their
/// pace decides. A spare Sonnet limit adds no cap, and Opus, which has no limit of its own in
/// that answer, is not held to the unknown cap.
#[test]
fn twenty_four_a_a_read_spare_model_limit_adds_no_cap() {
    let (sonnet, opus) = claim_with_sonnet_limit(17);
    assert_eq!(code(&sonnet), "hive.slot-claimed", "{sonnet}");
    assert_eq!(code(&opus), "hive.slot-claimed", "{opus}");
}

/// Tests 24a and 25: a tight `Weekly · Sonnet` limit defers work that needs Sonnet and says to
/// take the next allowed tier, with the one-line report; another tier's model still starts.
#[test]
fn twenty_five_a_tight_model_limit_defers_that_model_only() {
    // 97% used with about a day of the week left runs out before the reset.
    let (sonnet, opus) = claim_with_sonnet_limit(97);
    assert_eq!(code(&sonnet), "hive.slot-model-limit", "{sonnet}");
    let message = sonnet["message"].as_str().unwrap();
    assert!(message.contains("tight"), "{sonnet}");
    assert!(message.contains("usage auto state"), "{sonnet}");
    assert!(sonnet.to_string().contains("next allowed tier"), "{sonnet}");
    assert_eq!(code(&opus), "hive.slot-claimed", "{opus}");
}

/// OV170-329 defect A: a measured tight model limit offers the user's go-ahead, obeys it for this
/// session until that limit resets, and asks about paid usage once the limit is used up.
/// Defect B: `update --model` decides the same way.
#[test]
fn a_tight_model_limit_follows_the_users_word_in_claim_and_update() {
    let go_on = |repo: &Repo, session: &str, paid: bool, at: u64| {
        crate::usage_monitor::reminder::continue_for_test(&repo.home, session, paid, at);
    };
    let repo = repo_with_sonnet_limit(97);
    let home = repo.home.to_str().unwrap().to_owned();
    let sonnet = ["--size", "large", "--model", "claude-sonnet-5-6"];
    let refused = repo.claim_from(&repo.main, 1, "s-1", &sonnet);
    assert_eq!(code(&refused), "hive.slot-model-limit", "{refused}");
    let next = refused["next_action"].as_str().unwrap();
    let command = format!("hive usage monitor continue --session {TEST_SESSION}");
    assert!(next.contains(&command), "{next}");
    let other = repo.claim_from(&repo.main, 1, "o-1", &["--model", "claude-opus-5-5"]);
    let ticket = &other["data"]["ticket"];
    let update =
        |model: &str| repo.with_ticket("update", ticket, &["--model", model, "--user-root", &home]);
    let refused = update("claude-sonnet-5-6");
    assert_eq!(code(&refused), "hive.slot-model-limit", "{refused}");
    let slot = &other["data"]["slot"];
    assert_eq!(task_record(&repo, slot)["model"], "claude-opus-5-5");
    assert_eq!(code(&update("claude-haiku-5-5")), "hive.slot-updated");
    // Another session's word changes nothing here.
    go_on(&repo, "another", false, super::now());
    assert_eq!(code(&update("sonnet")), "hive.slot-model-limit");
    go_on(&repo, TEST_SESSION, false, super::now());
    let claimed = repo.claim_from(&repo.main, 1, "s-1", &sonnet);
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["user_go_ahead"], true);
    assert_eq!(code(&update("claude-sonnet-5-6")), "hive.slot-updated");

    // Used up: the plain word is not enough; the answer about paid usage is.
    let repo = repo_with_sonnet_limit(100);
    let claim = || repo.claim_from(&repo.main, 1, "s-1", &sonnet);
    let refused = claim();
    assert!(refused.to_string().contains("paid-ok"), "{refused}");
    go_on(&repo, TEST_SESSION, false, super::now());
    assert_eq!(code(&claim()), "hive.slot-model-limit");
    go_on(&repo, TEST_SESSION, true, super::now());
    assert_eq!(code(&claim()), "hive.slot-claimed");
}

/// The go-ahead for a model limit lasts until that limit's own reset, not only the 5-hour one.
#[test]
fn a_go_ahead_covers_a_model_limit_until_its_reset() {
    let repo = repo();
    let now = super::now();
    let limit = ModelLimit {
        key: "claude:fable".to_owned(),
        resets_at: now + 86_400,
        used_up: false,
    };
    let may = |at: u64| session_choice::model_may_start(Some(&repo.home), TEST_SESSION, &limit, at);
    assert!(!may(now), "the refusal notes the limit");
    crate::usage_monitor::reminder::continue_for_test(&repo.home, TEST_SESSION, false, now);
    assert!(may(now) && may(now + 20 * 3_600));
    assert!(!may(now + 86_401));
}

/// The weekly limit is spent faster than time passes and resets in 100 hours: `defer-large`,
/// 1 slot, while the 5-hour limit has plenty.
pub(super) const WEEKLY_TIGHT: &[(&str, u32, f64, u64)] =
    &[("session", 300, 80.0, 60), ("weekly", 10_080, 30.0, 6_000)];

fn go_on(home: &Path, session: &str, at: u64) {
    crate::usage_monitor::reminder::continue_for_test(home, session, false, at);
}

fn claim_at(repo: &Repo, task: &str, more: &[&str], at: u64) -> Value {
    let home = repo.home.to_str().unwrap();
    // A claim names its model (OV170-335): a tier 2 one of the built-in table.
    let model = crate::roster_models::built_in_names(2).remove(0).1;
    let words = [
        &["--host", "claude", "--session-id", TEST_SESSION][..],
        &["--process-id", "1", "--user-root", home][..],
        &["--generation", "1", "--task", task, "--model", &model][..],
        more,
    ]
    .concat();
    run_at("claim", &repo.main, &words, at)
}

/// OV170-334: each pacing refusal names the limit, what is left and its reset, and offers the
/// user's go-ahead. Another session's word changes nothing; this session's lets the same claim
/// start, at the difficulty it asked for.
#[test]
fn the_three_pacing_refusals_follow_the_users_word() {
    let large = ["--size", "large", "--difficulty", "standard"];
    let hard = ["--size", "small", "--difficulty", "standard", "--hard"];
    let easy = ["--size", "small", "--difficulty", "standard"];
    for (refusal, held, more) in [
        ("hive.slot-task-too-large", 0, &large[..]),
        ("hive.slot-task-deferred", 0, &hard[..]),
        ("hive.slot-usage-limit", 2, &easy[..]),
    ] {
        let repo = repo();
        write_test_capture(&repo.main, SMALL_ONLY_TWO);
        repo.takeover(TEST_SESSION, 0, false);
        for index in 0..held {
            let first = small(&repo, &format!("s-{index}"), &[]);
            assert_eq!(code(&first), "hive.slot-claimed", "{first}");
            assert_eq!(first["data"]["user_go_ahead"], false);
        }
        let claim = || repo.claim_from(&repo.main, 1, "task", more);
        let refused = claim();
        assert_eq!(code(&refused), refusal, "{refused}");
        let message = refused["message"].as_str().unwrap();
        assert!(
            message.contains("held back by the 5-hour limit (session): 35.0% left, resets at 2"),
            "{message}"
        );
        assert_eq!(message.lines().count(), 1, "{message}");
        let command = format!("hive usage monitor continue --session {TEST_SESSION}");
        let next = refused["next_action"].as_str().unwrap();
        assert_eq!(next.matches(&command).count(), 1, "{next}");
        let data = &refused["data"];
        assert_eq!(data["go_ahead_command"], command.as_str());
        assert_eq!(data["held_by"].as_array().unwrap().len(), 1, "{data}");
        assert_eq!(data["held_by"][0]["remaining_percent"], 35.0);
        assert!(data["held_by"][0]["resets_at_unix_seconds"].is_u64());

        go_on(&repo.home, "another", super::now());
        assert_eq!(code(&claim()), refusal);
        go_on(&repo.home, TEST_SESSION, super::now());
        let claimed = claim();
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        assert_eq!(claimed["data"]["user_go_ahead"], true);
        assert_eq!(claimed["data"]["difficulty"], "standard");
        assert_eq!(claimed["data"]["difficulty_lowered"], false);
    }
}

/// OV170-380: the three pacing refusals speak the saved language and name the reset; the English
/// words stay as they were.
#[test]
fn the_three_pacing_refusals_speak_the_saved_language() {
    let large = ["--size", "large", "--difficulty", "standard"];
    let hard = ["--size", "small", "--difficulty", "standard", "--hard"];
    let easy = ["--size", "small", "--difficulty", "standard"];
    for (refusal, held, more, english, korean) in [
        (
            "hive.slot-task-too-large",
            0,
            &large[..],
            (
                "the usage monitor allows small tasks only now and task task is not claimed with --size small",
                "split it into small tasks that merge on their own and claim those with --size small, or defer it and report the reason",
            ),
            (
                "사용량 모니터가 지금은 작은 작업만 허용하는데 task 작업의 예약에 --size small이 없음",
                "따로 병합할 수 있는 작은 작업으로 나눠 --size small로 예약하거나, 작업을 미루고 이유를 보고하기",
            ),
        ),
        (
            "hive.slot-task-deferred",
            0,
            &hard[..],
            (
                "the usage monitor lowers worker tiers now and task task is hard, so it is deferred instead of run a tier lower",
                "defer it until usage allows the table's tier and report the reason",
            ),
            (
                "사용량 모니터가 지금 작업자의 모델 등급을 낮추는 중이라, 어려운 task 작업은 낮은 등급으로 실행하지 않고 미룸",
                "사용량이 원래 등급을 허용할 때까지 작업을 미루고 이유를 보고하기",
            ),
        ),
        (
            "hive.slot-usage-limit",
            2,
            &easy[..],
            (
                "the usage monitor allows 2 slots now and 2 are held; running workers keep their slots",
                "start nothing; wait until a slot is released or usage allows more",
            ),
            (
                "사용량 모니터가 지금 허용하는 자리는 2개이고 2개를 사용 중. 실행 중인 작업자의 자리는 유지",
                "아무것도 시작하지 말고, 자리가 비거나 사용량이 더 허용할 때까지 기다리기",
            ),
        ),
    ] {
        for (language, (words, otherwise)) in [("en", english), ("ko", korean)] {
            let repo = repo();
            speak(&repo, language);
            write_test_capture(&repo.main, SMALL_ONLY_TWO);
            repo.takeover(TEST_SESSION, 0, false);
            for index in 0..held {
                small(&repo, &format!("s-{index}"), &[]);
            }
            let refused = repo.claim_from(&repo.main, 1, "task", more);
            assert_eq!(code(&refused), refusal, "{refused}");
            assert_eq!(refused["exit_code"], 3);
            let data = &refused["data"];
            let reset = data["held_by"][0]["resets_at_unix_seconds"].as_u64();
            let reset = crate::local_time::local_time(reset.unwrap());
            let ending = if language == "ko" {
                format!(". 시작을 막은 한도: 5시간 한도(session) 35% 남음, 초기화 시각 {reset}. 사용량 auto 상태 small-only(hive.usage-auto-small-only)")
            } else {
                format!("; held back by the 5-hour limit (session): 35.0% left, resets at {reset}. usage auto state small-only (hive.usage-auto-small-only)")
            };
            assert_eq!(refused["message"], format!("{words}{ending}"));
            let next = session_choice::next_step("claude", TEST_SESSION, false, language == "ko");
            // OV170-461: an approved task is recorded and goes on without a question.
            let approve = session_choice::approve_step("task", language == "ko");
            let expected = format!("{otherwise}. {approve}. {next}");
            assert_eq!(refused["next_action"], expected);
        }
    }
}

/// OV170-405: a claim the weekly limit holds back names the reset of that limit only, never the
/// 5-hour reset beside it.
#[test]
fn a_refused_claim_names_only_the_reset_of_the_limit_that_held_it() {
    for language in ["en", "ko"] {
        let repo = repo();
        speak(&repo, language);
        // The 5-hour limit is healthy; the weekly one is spent faster than time passes.
        write_test_capture(
            &repo.main,
            &[("session", 300, 90.0, 60), ("weekly", 10_080, 40.0, 7_000)],
        );
        repo.takeover(TEST_SESSION, 0, false);
        let refused = repo.claim_from(&repo.main, 1, "task", &[]);
        assert_eq!(refused["exit_code"], 3, "{refused}");
        let held = refused["data"]["held_by"].as_array().unwrap();
        assert_eq!(held.len(), 1, "{refused}");
        assert_eq!(held[0]["limit"], "weekly");
        let reset = held[0]["resets_at_unix_seconds"].as_u64();
        let message = refused["message"].as_str().unwrap();
        assert_eq!(message.matches("(UTC").count(), 1, "{message}");
        assert!(
            message.contains(&crate::local_time::local_time(reset.unwrap())),
            "{message}"
        );
    }
}

/// OV170-380: a model's own limit speaks the saved language in `claim` and in `update --model`.
#[test]
fn a_model_limit_refusal_speaks_the_saved_language() {
    for (language, used, state, next) in [
        (
            "en",
            97,
            "is tight now and resets at 2",
            "defer the task or claim it for the next allowed tier's model. If the user",
        ),
        (
            "en",
            100,
            "is used up and resets at 2",
            "defer the task or claim it for the next allowed tier's model. Tell the user",
        ),
        (
            "ko",
            97,
            "모델의 별도 한도가 지금 빠듯함. 초기화 시각: 2",
            "작업을 미루거나 다음으로 허용된 등급의 모델로 예약하기. 사용자가",
        ),
        (
            "ko",
            100,
            "모델의 별도 한도를 다 씀. 초기화 시각: 2",
            "작업을 미루거나 다음으로 허용된 등급의 모델로 예약하기. 한도를",
        ),
    ] {
        let repo = repo_with_sonnet_limit(used);
        speak(&repo, language);
        let home = repo.home.to_str().unwrap().to_owned();
        let sonnet = ["--size", "large", "--model", "claude-sonnet-5-6"];
        let claimed = repo.claim_from(&repo.main, 1, "s-1", &sonnet);
        let other = repo.claim_from(&repo.main, 1, "o-1", &["--model", "claude-opus-5-5"]);
        let change = ["--model", "claude-sonnet-5-6", "--user-root", &home];
        let updated = repo.with_ticket("update", &other["data"]["ticket"], &change);
        for refused in [claimed, updated] {
            assert_eq!(code(&refused), "hive.slot-model-limit", "{refused}");
            let message = refused["message"].as_str().unwrap();
            assert!(message.contains(state), "{message}");
            let report = if language == "ko" {
                ". 사용량 auto 상태 "
            } else {
                ". usage auto state "
            };
            assert!(message.contains(report), "{message}");
            assert!(
                refused["next_action"].as_str().unwrap().starts_with(next),
                "{refused}"
            );
        }
    }
}

/// OV170-380: a reset the provider did not report is "unknown" in all four refusals, and the
/// monitor's own maximum and the overclock wording speak the saved language too.
#[test]
fn a_refused_claim_says_when_the_reset_is_unknown() {
    let far = hive_core::usage_policy::UNKNOWN_RESET_UNIX_SECONDS.unsigned_abs();
    let bundle = json!({
        "state": "small-only",
        "reason_code": "hive.usage-auto-small-only",
        "effective": {"large_task_floor": 0.5},
        "windows": [{"name": "session", "length": "5-hour", "cadence": "short", "left": 0.355,
            "resets_at_unix_seconds": far}],
        "model_windows": [{"family": "sonnet", "pace": "tight",
            "tight_until_unix_seconds": far, "used_up": false}],
    });
    let repo = repo();
    for (korean, limit, own, report, maximum) in [
        (
            false,
            "5-hour limit (session): 35.5% left, resets at unknown",
            "is tight now and resets at unknown",
            "next reset unknown",
            "no limit is low",
        ),
        (
            true,
            "5시간 한도(session) 35.5% 남음, 초기화 시각 알 수 없음",
            "초기화 시각: 알 수 없음",
            "다음 초기화 시각 알 수 없음",
            "부족한 한도는 없으며",
        ),
    ] {
        let choice = ModelChoice {
            action: Action::Claim,
            task_id: "t",
            approval: None,
            target: &repo.main,
            user_root: Some(&repo.home),
            host: "claude",
            session_id: TEST_SESSION,
            model: "claude-sonnet-5-6",
            difficulty: None,
            now: *START,
            korean,
        };
        let with_report = |message: String, reset_named: bool| {
            format!("{message}. {}", auto_report(&bundle, reset_named, korean))
        };
        let pacing = Pacing::new(&choice, Some(&bundle), true);
        for (code, (words, next)) in [
            (
                "hive.slot-usage-limit",
                slot_limit_words(2, 2, true, korean),
            ),
            ("hive.slot-task-too-large", too_large_words("t", korean)),
            ("hive.slot-task-deferred", deferred_words("t", korean)),
        ] {
            let message = pacing.refusal(code, &words, next, &with_report).message;
            assert!(message.starts_with(&words), "{message}");
            assert!(message.contains(limit), "{message}");
            assert!(!message.contains(report), "{message}");
        }
        let refused = choice.own_limit(Some(&bundle), &with_report).unwrap_err();
        assert!(refused.message.contains(own), "{}", refused.message);
        assert!(!refused.message.contains(report), "{}", refused.message);
        assert!(auto_report(&bundle, false, korean).ends_with(report));
        let alone = Pacing::new(&choice, None, true).refusal("c", "m", "n", &with_report);
        assert!(alone.message.contains(maximum), "{}", alone.message);
        let (words, _) = slot_limit_words(2, 2, true, korean);
        assert!(words.starts_with("overclock"), "{words}");
    }
}

/// OV170-334: the word lasts until the reset of the limit it was about: the weekly one past the
/// 5-hour reset, the 5-hour one no longer than its own.
#[test]
fn a_pacing_go_ahead_ends_with_the_reset_of_its_limit() {
    // With the weekly limit tight one slot is allowed, so the number of slots refuses the second.
    for (capture, reset_minutes, still, then) in [
        (WEEKLY_TIGHT, 6_000, 20 * 3_600, "hive.slot-usage-limit"),
        (SMALL_ONLY_TWO, 120, 3_600, "hive.slot-task-too-large"),
    ] {
        let repo = repo();
        write_test_capture(&repo.main, capture);
        repo.takeover(TEST_SESSION, 0, false);
        let large = |task: &str, at: u64| claim_at(&repo, task, &["--size", "large"], at);
        let refused = large("a", *START);
        assert_eq!(code(&refused), "hive.slot-task-too-large", "{refused}");
        go_on(&repo.home, TEST_SESSION, super::now());
        let claimed = large("a", *START + still);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        let refused = large("b", super::now() + reset_minutes * 60 + 1);
        assert_eq!(code(&refused), then, "{refused}");
    }
}

/// OV170-334: a word about one limit does not cover another that gets low after the 5-hour
/// reset, and a tier 1 model or a full worker limit still refuses.
#[test]
fn a_pacing_go_ahead_covers_its_own_limit_only() {
    let repo = repo();
    write_test_capture(&repo.main, WEEKLY_TIGHT);
    repo.takeover(TEST_SESSION, 0, false);
    let large = |task: &str, at: u64| claim_at(&repo, task, &["--size", "large"], at);
    assert_eq!(code(&large("a", *START)), "hive.slot-task-too-large");
    go_on(&repo.home, TEST_SESSION, super::now());
    let later = *START + 6 * 3_600;
    assert_eq!(code(&large("a", later)), "hive.slot-claimed");
    write_test_capture(&repo.main, SMALL_ONLY_TWO);
    let refused = large("b", later);
    assert_eq!(code(&refused), "hive.slot-task-too-large", "{refused}");

    // The number of slots goes up to the worker limit, never past it.
    for task in ["b", "c"] {
        assert_eq!(code(&large(task, *START)), "hive.slot-claimed");
    }
    assert_eq!(code(&large("d", *START)), "hive.slot-full");
}

/// OV170-334: a refill before the reset ends the word on pace too, as the reset would.
#[test]
fn a_refill_ends_a_pacing_go_ahead() {
    use crate::usage_tools::reading::{write, ToolReading};
    let repo = repo();
    let now = super::now();
    let reset = now + 3 * 3_600;
    let store = |left: f64, at: u64| {
        let stored = ToolReading::new("claude", "claude-statusline", at).with_limit(
            Limit::FiveHour,
            left,
            reset,
        );
        assert!(write(&repo.home, &stored, at).unwrap());
    };
    let paced = [PacedLimit {
        limit: Some(Limit::FiveHour),
        resets_at: reset,
        used_up: false,
    }];
    let may = || {
        session_choice::paced_may_start(Some(&repo.home), TEST_SESSION, "claude", &paced, now + 60)
    };
    store(35.0, now - 60);
    assert!(!may());
    go_on(&repo.home, TEST_SESSION, now);
    assert!(may());
    store(100.0, now);
    assert!(!may());
}

/// OV170-334: at the monitor's own maximum no limit is low. The word lets the claim start until
/// the 5-hour reset; the automatic limit switched off does the same.
#[test]
fn the_monitors_own_maximum_follows_the_users_word() {
    for switched_off in [false, true] {
        let repo = repo();
        user_setup(&repo, "worker_limit:\n  mode: custom\n  count: 5\n");
        repo.takeover(TEST_SESSION, 0, false);
        let codes = claim_until_refused(&repo, 4);
        assert_eq!(codes.last().unwrap(), "hive.slot-usage-limit");
        let refused = repo.claim(1, "w-4");
        assert!(refused.to_string().contains("no limit is low"), "{refused}");
        if switched_off {
            let off = session_choice::Switches {
                automatic_limit: Some(false),
                ..session_choice::Switches::default()
            };
            let now = super::now();
            crate::usage_monitor::reminder::switch_session(&repo.home, TEST_SESSION, off, now)
                .unwrap();
        } else {
            go_on(&repo.home, TEST_SESSION, super::now());
        }
        assert_eq!(code(&repo.claim(1, "w-4")), "hive.slot-claimed");
    }
}

/// Test 70 (changed by OV170-244): a session whose only measurement is a plentiful relay claims
/// 3 slots, as the same values measured locally do, and the fourth is refused.
#[test]
fn seventy_a_relayed_session_claims_three_slots_like_a_local_one() {
    let repo = repo();
    user_setup(&repo, "worker_limit:\n  mode: custom\n  count: 5\n");
    repo.takeover(TEST_SESSION, 0, false);
    forget_local_measurement(&repo);
    let relayed = crate::usage_control::relay_answer_for_test(
        &repo.main,
        &repo.home,
        TEST_SESSION,
        1,
        (10, 10),
        super::now(),
    );
    assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
    let codes = claim_until_refused(&repo, 4);
    assert_eq!(
        codes,
        [
            "hive.slot-claimed",
            "hive.slot-claimed",
            "hive.slot-claimed",
            "hive.slot-usage-limit"
        ]
    );
    let repo = self::repo();
    user_setup(&repo, "worker_limit:\n  mode: custom\n  count: 5\n");
    repo.takeover(TEST_SESSION, 0, false);
    // Ninety percent left on both limits, as the relay said, measured by the status line.
    write_test_capture(
        &repo.main,
        &[
            ("session", 300, 90.0, 60),
            ("weekly", 10_080, 90.0, 60 * 25),
        ],
    );
    let codes = claim_until_refused(&repo, 4);
    assert_eq!(
        codes,
        [
            "hive.slot-claimed",
            "hive.slot-claimed",
            "hive.slot-claimed",
            "hive.slot-usage-limit"
        ]
    );
}

/// Turn the Discord slot dashboard on in the test user's setup (OV170-169).
fn dashboard_on(repo: &Repo) {
    let path = repo.home.join(".hive/config/user-setup.yml");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("  discord:\n    enabled: true\n    layout: single\n    default_channel_id: \"200000000000000009\"\n    category_channels: {}\n    dashboard: \"on\"\n");
    fs::write(path, text).unwrap();
}

#[test]
fn thirty_one_a_failed_dashboard_edit_is_a_warning_and_the_claim_still_succeeds() {
    if std::env::var(crate::discord::BOT_TOKEN_ENV).is_ok() {
        return; // A real token is never used by tests.
    }
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let quiet = small(&repo, "T-quiet", &[]);
    assert_eq!(quiet["code"], "hive.slot-claimed");
    assert!(quiet["data"].get("discord_dashboard").is_none());
    assert!(!repo.record().join(dashboard::STATE_FILE_NAME).exists());

    dashboard_on(&repo);
    let claimed = small(&repo, "T-dash", &[]);
    assert_eq!(claimed["code"], "hive.slot-claimed", "{claimed}");
    assert_eq!(claimed["data"]["discord_dashboard"]["outcome"], "failed");
    assert!(claimed["data"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains("missing-bot-token")));
    let saved: Value =
        serde_json::from_slice(&fs::read(repo.record().join(dashboard::STATE_FILE_NAME)).unwrap())
            .unwrap();
    assert_eq!(saved["consecutive_failures"], 1);
    assert_eq!(saved["last_error"], "missing-bot-token");
    assert_eq!(saved["generation"], 1);
    assert!(saved["auto"]["state"].is_string(), "{saved}");
}

#[test]
fn the_dashboard_settings_are_validated_with_the_discord_switch() {
    let repo = repo();
    dashboard_on(&repo);
    let path = repo.home.join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&path).unwrap();
    let parsed = crate::user_setup::parse_and_validate_installed_config(text.as_bytes()).unwrap();
    let discord = parsed.usage_monitor.discord;
    assert_eq!(
        discord.dashboard,
        Some(crate::user_setup::DiscordDashboardSwitch::On)
    );
    assert_eq!(
        discord.channel_for(crate::discord::DiscordCategory::Orchestrator),
        Some("200000000000000009")
    );
    let too_fast = format!("{text}    dashboard_min_interval_seconds: 5\n");
    assert!(crate::user_setup::parse_and_validate_installed_config(too_fast.as_bytes()).is_err());
    let fine = format!("{text}    dashboard_min_interval_seconds: 120\n");
    assert!(crate::user_setup::parse_and_validate_installed_config(fine.as_bytes()).is_ok());
    let off = text
        .replace(
            "    enabled: true\n    layout",
            "    enabled: false\n    layout",
        )
        .replace("    default_channel_id: \"200000000000000009\"\n", "");
    assert!(crate::user_setup::parse_and_validate_installed_config(off.as_bytes()).is_err());
}

/// OV170-312: a slot is a worker's, so claim refuses a tier 1 model and reserves nothing.
#[test]
fn claim_refuses_a_tier_1_model() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let table = hive_core::model_table::ModelTable::parse(
        br#"schema_version = 1
serial = 1
published = "2026-12-16"
expires = "2027-04-15"
key_id = "mt-test-a"

[roles]
orchestrator = { tier = 2, effort = "high" }
worker = { tier = 2, effort = "medium" }
advisor = { tier = 2, effort = "high" }

[hosts.claude]
provider = "vendor-a"

[[hosts.claude.models]]
tier = 1
name = "Test One"
model = "test-one"
efforts = ["medium"]

[[hosts.claude.models]]
tier = 2
name = "Test Two"
model = "test-two"
efforts = ["medium"]
"#,
    )
    .unwrap();
    crate::roster_models::TEST_TABLE.set(Some(table));
    let refused = repo.claim_from(&repo.main, 1, "OV-1", &["--model", "test-one"]);
    assert_eq!(code(&refused), "hive.slot-model-top-tier", "{refused}");
    assert!(refused
        .to_string()
        .contains("use test-two (tier 2) instead"));
    let claimed = repo.claim_from(&repo.main, 1, "OV-1", &["--model", "test-two"]);
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    // OV170-329 defect B: `update --model` refuses what claim refuses.
    let ticket = &claimed["data"]["ticket"];
    let home = repo.home.to_str().unwrap();
    let refused = repo.with_ticket(
        "update",
        ticket,
        &["--model", "test-one", "--user-root", home],
    );
    assert_eq!(code(&refused), "hive.slot-model-top-tier", "{refused}");
    crate::roster_models::TEST_TABLE.set(None);
}

/// OV170-335: a worker's slot always records its model.
#[test]
fn a_claim_without_a_model_is_an_error() {
    let words = |more: &[&str]| {
        let all = [
            "--target",
            ".",
            "--host",
            "claude",
            "--session-id",
            TEST_SESSION,
            "--process-id",
            "1",
            "--generation",
            "1",
            "--task",
            "t-1",
        ];
        let all: Vec<String> = all
            .iter()
            .chain(more)
            .map(|word| (*word).to_owned())
            .collect();
        parse(Action::Claim, &all)
    };
    let error = words(&[]).unwrap_err();
    assert!(error.contains("--model"), "{error}");
    assert!(words(&["--model", ""]).is_err());
    assert!(words(&["--model", WORKER_MODEL]).is_ok());
}

/// OV170-335: without any verified table, the names built into Hive still keep every host's
/// tier 1 model out, whichever host the orchestrator runs on.
#[test]
fn claim_refuses_every_hosts_tier_1_model_without_a_table() {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    let top = crate::roster_models::built_in_names(1);
    assert!(top.len() >= 3, "{top:?}");
    for (host, model) in &top {
        for name in [model.clone(), format!("{model}[1m]"), model.to_uppercase()] {
            let refused = repo.claim_from(&repo.main, 1, "OV-1", &["--model", &name]);
            assert_eq!(
                code(&refused),
                "hive.slot-model-top-tier",
                "{name}: {refused}"
            );
            assert!(
                refused.to_string().contains(&format!("--host {host}")),
                "{refused}"
            );
        }
    }
    assert_eq!(repo.slot_count(), 0);
    // What is not known to be tier 1 is never held back.
    for (_, model) in crate::roster_models::built_in_names(2).iter().take(1) {
        let claimed = repo.claim_from(&repo.main, 1, "OV-1", &["--model", model]);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
}
