//! `hive overclock` (OV170-197): the design's tests OC-1–23. The Skill copies (OC-24) are
//! checked by the Python contract tests.

use super::*;
use crate::session::slot::tests::{
    code, forget_local_measurement, hive_project, repo, run_at, speak, Repo, START, WORKER_MODEL,
};
use crate::usage_control::{write_test_capture, TEST_SESSION};
use crate::user_setup::InterfaceLanguage;
use hive_core::disk_floor::DiskSpace;
use hive_core::overclock::OVERCLOCK_HISTORY_DIRECTORY;
use std::fs;

const HOUR: u64 = 3_600;
const MINUTE: u64 = 60;

/// Every test measures a fake drive with 50% free unless it sets another.
fn disk(available_bytes: u64) {
    crate::disk_space::set_fake(Some(Ok(DiskSpace {
        available_bytes,
        total_bytes: 1_000,
    })));
}

fn ready() -> Repo {
    disk(500);
    let repo = repo();
    let taken = repo.takeover(TEST_SESSION, 0, false);
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    repo
}

fn overclock_at(repo: &Repo, target: &Path, words: &[&str], now: u64) -> Value {
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend([
        "--target".to_owned(),
        target.to_str().unwrap().to_owned(),
        "--user-root".to_owned(),
        repo.home.to_str().unwrap().to_owned(),
    ]);
    let (action, parsed) = parse(&arguments).unwrap();
    serde_json::to_value(execute(action, &parsed, now).unwrap()).unwrap()
}

fn overclock(repo: &Repo, words: &[&str], now: u64) -> Value {
    overclock_at(repo, &repo.main, words, now)
}

fn claim_at(repo: &Repo, generation: u32, task: &str, now: u64) -> Value {
    let generation = generation.to_string();
    let home = repo.home.to_str().unwrap().to_owned();
    run_at(
        "claim",
        &repo.main,
        &[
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
            "--model",
            WORKER_MODEL,
        ],
        now,
    )
}

/// Claim one task at the start time with extra `claim` options (`--size`, `--difficulty`, …).
fn claim_with(repo: &Repo, task: &str, more: &[&str]) -> Value {
    let home = repo.home.to_str().unwrap().to_owned();
    let mut words = vec![
        "--host",
        "claude",
        "--session-id",
        TEST_SESSION,
        "--process-id",
        "1",
        "--user-root",
        &home,
        "--generation",
        "1",
        "--task",
        task,
        "--model",
        WORKER_MODEL,
    ];
    words.extend_from_slice(more);
    run_at("claim", &repo.main, &words, *START)
}

/// Claim `first..=last` at the start time and return the codes.
fn claims(repo: &Repo, first: usize, last: usize) -> Vec<String> {
    (first..=last)
        .map(|task| code(&repo.claim(1, &format!("w-{task}"))).to_owned())
        .collect()
}

fn switch_path(repo: &Repo) -> PathBuf {
    repo.main.join(OVERCLOCK_FILE)
}

fn history(repo: &Repo) -> Vec<History> {
    let folder = repo.main.join(OVERCLOCK_HISTORY_DIRECTORY);
    let mut found: Vec<History> = fs::read_dir(folder).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .flatten()
                .map(|entry| serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap())
                .collect()
        },
    );
    found.sort_by(|left: &History, right| left.started_at.cmp(&right.started_at));
    found
}

fn ended(repo: &Repo) -> Option<EndReason> {
    history(repo).last().and_then(|history| history.end_reason)
}

fn turn_on(repo: &Repo, extra: &[&str]) -> Value {
    let mut words = vec!["on"];
    words.extend_from_slice(extra);
    let on = overclock(repo, &words, *START);
    assert_eq!(code(&on), "hive.overclock-on", "{on}");
    on
}

#[test]
fn oc_1_without_overclock_the_fourth_claim_is_refused() {
    let repo = ready();
    assert_eq!(claims(&repo, 1, 3), ["hive.slot-claimed"; 3]);
    assert_eq!(code(&repo.claim(1, "w-4")), "hive.slot-full");
}

#[test]
fn oc_2_overclock_lifts_the_setting_and_auto_count_limits() {
    let repo = ready();
    let on = turn_on(&repo, &[]);
    assert_eq!(on["data"]["workers"]["setting_cap"], 3, "{on}");
    assert_eq!(on["data"]["workers"]["usage_monitor_state"], "large-now");
    assert_eq!(on["data"]["workers"]["usage_monitor_slots"], 3);
    assert!(on["data"]["workers"]["measurement_cap"].is_null(), "{on}");
    assert!(on["data"]["workers"]["effective_cap"].is_null(), "{on}");
    assert_eq!(claims(&repo, 1, 6), ["hive.slot-claimed"; 6]);
    assert_eq!(repo.slot_count(), 6);
    assert_eq!(history(&repo)[0].peak_workers, 6);
}

#[test]
fn oc_2a_the_pacing_slot_count_is_lifted() {
    let repo = ready();
    // A weekly limit spent ahead of its pace: `defer-large` with one slot.
    write_test_capture(
        &repo.main,
        &[("session", 300, 80.0, 60), ("weekly", 10_080, 30.0, 6_000)],
    );
    // `defer-large` starts small tasks only (OV170-166), so every claim here is small.
    let small = |task: &str| claim_with(&repo, task, &["--size", "small"]);
    assert_eq!(code(&small("w-1")), "hive.slot-claimed");
    assert_eq!(code(&small("w-2")), "hive.slot-usage-limit");
    let on = turn_on(&repo, &[]);
    assert_eq!(on["data"]["workers"]["usage_monitor_state"], "defer-large");
    assert_eq!(code(&small("w-2")), "hive.slot-claimed");
}

/// OC-2b: the kept limit itself is `usage_control::automatic::kept_cap` (unknown pace,
/// structural exception); here a measurement-trust refusal leaves overclock on.
#[test]
fn oc_2b_a_measurement_trust_refusal_leaves_overclock_on() {
    let repo = ready();
    turn_on(&repo, &[]);
    assert_eq!(claims(&repo, 1, 4), ["hive.slot-claimed"; 4]);
    let status = overclock(&repo, &["status"], *START);
    assert_eq!(status["data"]["overclock"]["state"], "on", "{status}");
    assert!(
        status["data"]["workers"]["measurement_cap"].is_null(),
        "{status}"
    );
}

/// Relay a plentiful Claude desktop answer received at `now` by the owner's own process.
fn relay(repo: &Repo, now: u64) {
    let relayed = crate::usage_control::relay_answer_for_test(
        &repo.main,
        &repo.home,
        TEST_SESSION,
        std::process::id(),
        (10, 10),
        now,
    );
    assert_eq!(relayed.exit_code, 0, "{}", relayed.message);
}

/// Claim as the owner's own process, the one its relay is bound to.
fn owner_claim(repo: &Repo, task: &str) -> Value {
    let home = repo.home.to_str().unwrap().to_owned();
    let process = std::process::id().to_string();
    let words = [
        "--host",
        "claude",
        "--session-id",
        TEST_SESSION,
        "--process-id",
        &process,
        "--user-root",
        &home,
        "--generation",
        "1",
        "--task",
        task,
        "--model",
        WORKER_MODEL,
    ];
    run_at("claim", &repo.main, &words, *START)
}

/// OC-2f (OV170-244): a Claude desktop session has only relayed usage. Overclock lifts its
/// three-slot limit, and the limit is back once overclock is off.
#[test]
fn oc_2f_overclock_lifts_the_three_slots_of_a_fresh_relay() {
    let repo = ready();
    forget_local_measurement(&repo);
    relay(&repo, *START);
    let on = turn_on(&repo, &[]);
    assert_eq!(on["data"]["workers"]["usage_monitor_slots"], 3, "{on}");
    assert!(on["data"]["workers"]["measurement_cap"].is_null(), "{on}");
    assert!(on["data"]["workers"]["effective_cap"].is_null(), "{on}");
    for task in ["w-1", "w-2", "w-3", "w-4", "w-5"] {
        let claimed = owner_claim(&repo, task);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
    overclock(&repo, &["off"], *START);
    let refused = owner_claim(&repo, "w-6");
    assert_ne!(code(&refused), "hive.slot-claimed", "{refused}");
    assert_eq!(repo.slot_count(), 5);
}

/// OC-2g and OC-2h (OV170-329): an old relay and no reading at all are unknown usage. Claims go
/// on, and unknown usage puts no limit back that the user lifted.
#[test]
fn oc_2g_unknown_usage_refuses_no_claim_under_overclock() {
    for relayed in [true, false] {
        let repo = ready();
        forget_local_measurement(&repo);
        if relayed {
            relay(&repo, *START - 20 * MINUTE);
        }
        let on = turn_on(&repo, &[]);
        assert!(on["data"]["workers"]["measurement_cap"].is_null(), "{on}");
        for task in ["w-1", "w-2", "w-3", "w-4"] {
            let claimed = owner_claim(&repo, task);
            assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
            assert_eq!(claimed["data"]["report_label"], "usage unconfirmed");
        }
    }
}

/// Design "유지": overclock lifts only the count limits. While it is on, `auto` still refuses a
/// large task under `small-only` and defers a hard task while tiers are lowered, and neither
/// refusal ends overclock.
#[test]
fn oc_2e_auto_task_size_and_tier_refusals_stay_while_overclock_is_on() {
    let repo = ready();
    // The short limit runs out before its reset: `small-only` with lowered tiers.
    write_test_capture(
        &repo.main,
        &[("session", 300, 35.0, 120), ("weekly", 10_080, 80.0, 120)],
    );
    turn_on(&repo, &[]);
    for more in [&[][..], &["--size", "large"][..]] {
        let refused = claim_with(&repo, "big", more);
        assert_eq!(code(&refused), "hive.slot-task-too-large", "{refused}");
    }
    let hard = claim_with(
        &repo,
        "hard",
        &["--size", "small", "--difficulty", "standard", "--hard"],
    );
    assert_eq!(code(&hard), "hive.slot-task-deferred", "{hard}");
    assert_eq!(repo.slot_count(), 0);
    let status = overclock(&repo, &["status"], *START);
    assert_eq!(status["data"]["overclock"]["state"], "on", "{status}");
    // The count limit itself is still lifted: more small tasks than `small-only` allows start.
    for task in ["s-1", "s-2", "s-3"] {
        let claimed = claim_with(&repo, task, &["--size", "small"]);
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    }
}

#[test]
fn oc_2c_a_stop_state_refuses_and_ends_overclock() {
    let repo = ready();
    turn_on(&repo, &[]);
    write_test_capture(
        &repo.main,
        &[("session", 300, 10.0, 20), ("weekly", 10_080, 80.0, 120)],
    );
    let refused = repo.claim(1, "w-1");
    assert_eq!(code(&refused), "hive.usage-auto-wait-reset", "{refused}");
    assert_eq!(refused["data"]["overclock"]["ended_reason"], "usage-stop");
    assert!(!switch_path(&repo).exists());
    assert_eq!(ended(&repo), Some(EndReason::UsageStop));
}

#[test]
fn oc_3_after_the_time_limit_the_claim_is_refused_and_the_end_recorded() {
    let repo = ready();
    turn_on(&repo, &["--for", "10m"]);
    assert_eq!(claims(&repo, 1, 3), ["hive.slot-claimed"; 3]);
    let late = claim_at(&repo, 1, "w-4", *START + 10 * MINUTE);
    assert_eq!(code(&late), "hive.slot-full", "{late}");
    assert_eq!(late["data"]["overclock"]["ended_reason"], "time-limit");
    assert_eq!(late["data"]["overclock"]["setting_capacity"], 3);
    assert!(!switch_path(&repo).exists());
    assert_eq!(ended(&repo), Some(EndReason::TimeLimit));
}

#[test]
fn oc_4_without_renewal_the_lease_ends_it() {
    let repo = ready();
    turn_on(&repo, &[]);
    let status = overclock(&repo, &["status"], *START + 30 * MINUTE + 1);
    assert_eq!(code(&status), "hive.overclock-ended", "{status}");
    assert_eq!(status["data"]["overclock"]["state"], "off");
    assert_eq!(status["data"]["overclock"]["end_reason"], "lease-expired");
}

#[test]
fn oc_5_a_slot_command_of_the_same_generation_renews_the_lease() {
    let repo = ready();
    turn_on(&repo, &[]);
    let first = repo.claim(1, "w-1");
    assert_eq!(claims(&repo, 2, 3), ["hive.slot-claimed"; 2]);
    let ticket = first["data"]["ticket"].as_str().unwrap();
    let confirmed = run_at(
        "confirm-launch",
        &repo.main,
        &["--ticket", ticket, "--worker", "worker-1"],
        *START + 25 * MINUTE,
    );
    assert_eq!(
        code(&confirmed),
        "hive.slot-launch-confirmed",
        "{confirmed}"
    );
    assert_eq!(confirmed["data"]["overclock"]["state"], "on", "{confirmed}");
    let fourth = claim_at(&repo, 1, "w-4", *START + 50 * MINUTE);
    assert_eq!(code(&fourth), "hive.slot-claimed", "{fourth}");
}

#[test]
fn oc_6_renewal_stops_at_the_time_limit() {
    let repo = ready();
    let on = turn_on(&repo, &["--for", "20m"]);
    let renewed = overclock(&repo, &["renew"], *START + 5 * MINUTE);
    assert_eq!(code(&renewed), "hive.overclock-on", "{renewed}");
    assert_eq!(
        renewed["data"]["overclock"]["lease_expires_at"],
        on["data"]["overclock"]["expires_at"]
    );
}

#[test]
fn oc_7_a_takeover_ends_overclock_and_the_new_orchestrator_cannot_renew_it() {
    let repo = ready();
    turn_on(&repo, &[]);
    assert_eq!(claims(&repo, 1, 3), ["hive.slot-claimed"; 3]);
    let taken = repo.takeover("new-orchestrator", 1, true);
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    assert_eq!(
        taken["data"]["overclock"]["ended_reason"],
        "generation-changed"
    );
    let pid = crate::session::slot::tests::pid();
    let home = repo.home.to_str().unwrap();
    let claim = run_at(
        "claim",
        &repo.main,
        &[
            "--host",
            "claude",
            "--session-id",
            "new-orchestrator",
            "--process-id",
            &pid,
            "--user-root",
            home,
            "--generation",
            "2",
            "--task",
            "w-4",
            "--model",
            WORKER_MODEL,
        ],
        *START,
    );
    assert_ne!(code(&claim), "hive.slot-claimed", "{claim}");
    let renew = overclock(&repo, &["renew"], *START);
    assert_eq!(code(&renew), "hive.overclock-off", "{renew}");
    assert_eq!(renew["exit_code"], 3);
    assert_eq!(ended(&repo), Some(EndReason::GenerationChanged));
}

#[test]
fn oc_8_the_named_task_finishing_ends_overclock() {
    let repo = ready();
    let first = repo.claim(1, "w-1");
    turn_on(&repo, &["--task", "w-1"]);
    assert_eq!(claims(&repo, 2, 4), ["hive.slot-claimed"; 3]);
    let released = repo.with_ticket("release", &first["data"]["ticket"], &["--outcome", "done"]);
    assert_eq!(code(&released), "hive.slot-released", "{released}");
    assert_eq!(released["data"]["overclock"]["ended_reason"], "task-done");
    assert_eq!(code(&repo.claim(1, "w-5")), "hive.slot-full");
    let history = history(&repo);
    assert_eq!(history[0].end_reason, Some(EndReason::TaskDone));
    assert!(history[0].end_detail.as_deref().unwrap().contains("done/"));
}

#[test]
fn oc_9_and_10_the_disk_floor_and_a_failed_measurement_end_it() {
    for (space, refusal) in [
        (Some(90), "hive.disk-floor"),
        (None, "hive.disk-unmeasured"),
    ] {
        let repo = ready();
        turn_on(&repo, &[]);
        match space {
            Some(available) => disk(available),
            None => crate::disk_space::set_fake(Some(Err("no drive".to_owned()))),
        }
        let refused = repo.claim(1, "w-1");
        disk(500);
        assert_eq!(code(&refused), refusal, "{refused}");
        assert_eq!(refused["data"]["overclock"]["ended_reason"], "disk-floor");
        let history = history(&repo);
        assert_eq!(history[0].end_reason, Some(EndReason::DiskFloor));
        assert!(history[0].end_detail.as_deref().unwrap().contains(refusal));
    }
}

#[test]
fn oc_11_every_usage_monitor_stop_ends_it() {
    // The auto stop state (wait-reset) is OC-2c.
    for (windows, refusal) in [
        (
            [("session", 300, 80.0, 60), ("weekly", 10_080, 3.0, 120)],
            "hive.usage-auto-weekly-floor",
        ),
        (
            [("session", 300, 20.0, 60), ("weekly", 10_080, 80.0, 120)],
            "hive.usage-auto-threshold",
        ),
    ] {
        let repo = ready();
        turn_on(&repo, &[]);
        write_test_capture(&repo.main, &windows);
        let refused = repo.claim(1, "w-1");
        assert_eq!(code(&refused), refusal, "{refused}");
        assert_eq!(ended(&repo), Some(EndReason::UsageStop));
    }
}

/// OC-25 (OV170-329): a missing usage reading refuses no claim and keeps overclock on.
#[test]
fn oc_25_a_missing_measurement_keeps_claims_and_overclock_going() {
    let repo = ready();
    turn_on(&repo, &[]);
    forget_local_measurement(&repo);
    let claimed = owner_claim(&repo, "w-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert!(switch_path(&repo).exists());
    assert_eq!(ended(&repo), None);
}

/// OC-28 (OV170-311): without a usage reading overclock turns on and says so; a limit that a
/// later reading shows ends it at the next claim.
#[test]
fn oc_28_on_without_a_measurement_turns_on_until_a_real_limit_is_seen() {
    let repo = ready();
    forget_local_measurement(&repo);
    let on = turn_on(&repo, &[]);
    assert_eq!(
        on["data"]["workers"]["usage_monitor_state"], "unknown",
        "{on}"
    );
    assert!(
        on["message"]
            .as_str()
            .unwrap()
            .contains("Usage is not known now; claims go on"),
        "{on}"
    );
    let korean = crate::human_output::render(&on, InterfaceLanguage::Ko, "overclock");
    assert!(korean.contains("지금 상태: 아직 모름"), "{korean}");
    let english = crate::human_output::render(&on, InterfaceLanguage::En, "overclock");
    assert!(english.contains("now: not known yet"), "{english}");
    write_test_capture(
        &repo.main,
        &[("session", 300, 10.0, 20), ("weekly", 10_080, 80.0, 120)],
    );
    let refused = repo.claim(1, "w-1");
    assert_eq!(code(&refused), "hive.usage-auto-wait-reset", "{refused}");
    assert_eq!(ended(&repo), Some(EndReason::UsageStop));
}

/// OC-26 (OV170-311): a refusal that names no reached limit keeps overclock on.
#[test]
fn oc_26_each_refusal_code_ends_overclock_or_not() {
    for (code, reason) in [
        ("hive.usage-auto-wait-reset", Some(EndReason::UsageStop)),
        ("hive.usage-auto-weekly-floor", Some(EndReason::UsageStop)),
        ("hive.usage-auto-threshold", Some(EndReason::UsageStop)),
        ("hive.usage-auto-exhausted", Some(EndReason::UsageStop)),
        ("hive.disk-floor", Some(EndReason::DiskFloor)),
        ("hive.disk-unmeasured", Some(EndReason::DiskFloor)),
        ("hive.usage-structurally-unavailable", None),
        ("hive.usage-policy-changed", None),
        ("hive.usage-approval-stop", None),
        // Any unnamed error, file errors included, ends it.
        ("hive.slot-usage-check-failed", Some(EndReason::UsageStop)),
    ] {
        assert_eq!(refusal_end(code), reason, "{code}");
    }
}

#[test]
fn oc_12_running_workers_keep_going_after_the_end() {
    let repo = ready();
    turn_on(&repo, &[]);
    assert_eq!(claims(&repo, 1, 7), ["hive.slot-claimed"; 7]);
    let off = overclock(&repo, &["off"], *START + HOUR);
    assert_eq!(code(&off), "hive.overclock-off", "{off}");
    assert_eq!(off["data"]["workers"]["running"], 7);
    assert_eq!(off["data"]["overclock"]["peak_workers"], 7);
    assert_eq!(repo.slot_count(), 7, "no worker is stopped");
    assert_eq!(code(&repo.claim(1, "w-8")), "hive.slot-full");
    let korean = crate::human_output::render(&off, InterfaceLanguage::Ko, "overclock");
    assert!(
        korean.contains("overclock 꺼짐(이유: 사용자의 끄기)"),
        "{korean}"
    );
    assert!(korean.contains("가장 많을 때 작업자 7개"), "{korean}");
    assert!(
        korean.contains("지금 7개가 일하는 중이라 3개 아래로 줄 때까지 새 작업자 0개"),
        "{korean}"
    );
    let english = crate::human_output::render(&off, InterfaceLanguage::En, "overclock");
    assert!(
        english.contains("Overclock off (reason: turned off by you). Ran 1h 0m, peak 7 workers."),
        "{english}"
    );
    assert!(
        english.contains("7 are running, so no new worker starts until fewer than 3 remain."),
        "{english}"
    );
    assert_eq!(ended(&repo), Some(EndReason::UserOff));
}

#[test]
fn oc_13_durations_outside_ten_minutes_to_a_day_are_refused() {
    for value in ["25h", "5m", "abc"] {
        let arguments = ["on", "--for", value].map(str::to_owned);
        let (action, message) = parse(&arguments).unwrap_err();
        assert_eq!(action, Action::On);
        assert!(message.starts_with("--for "), "{message}");
    }
    let repo = ready();
    assert!(!switch_path(&repo).exists());
}

#[test]
fn oc_14_on_while_on_changes_nothing() {
    let repo = ready();
    turn_on(&repo, &[]);
    let before = fs::read(switch_path(&repo)).unwrap();
    let again = overclock(&repo, &["on", "--for", "8h"], *START + MINUTE);
    assert_eq!(code(&again), "hive.overclock-already-on", "{again}");
    assert_eq!(fs::read(switch_path(&repo)).unwrap(), before);
    assert_eq!(history(&repo).len(), 1);
}

#[test]
fn oc_15_the_disk_floor_and_a_usage_stop_refuse_on_without_files() {
    let repo = ready();
    disk(90);
    let disk_refused = overclock(&repo, &["on"], *START);
    disk(500);
    assert_eq!(
        code(&disk_refused),
        "hive.overclock-blocked-disk",
        "{disk_refused}"
    );
    write_test_capture(
        &repo.main,
        &[("session", 300, 10.0, 20), ("weekly", 10_080, 80.0, 120)],
    );
    let usage_refused = overclock(&repo, &["on"], *START);
    assert_eq!(
        code(&usage_refused),
        "hive.overclock-blocked-usage",
        "{usage_refused}"
    );
    assert!(!switch_path(&repo).exists());
    assert_eq!(history(&repo), Vec::<History>::new());
    let alone = repo_without_orchestrator();
    let refused = overclock(&alone, &["on"], *START);
    assert_eq!(
        code(&refused),
        "hive.overclock-no-orchestrator",
        "{refused}"
    );
    let unknown = overclock(&repo, &["on", "--task", "nobody-knows"], *START);
    assert_eq!(code(&unknown), "hive.overclock-task-unknown", "{unknown}");
}

fn repo_without_orchestrator() -> Repo {
    disk(500);
    repo()
}

#[test]
fn oc_16_a_damaged_switch_is_quarantined_and_treated_as_off() {
    let repo = ready();
    turn_on(&repo, &[]);
    fs::write(switch_path(&repo), b"{ not json").unwrap();
    let status = overclock(&repo, &["status"], *START);
    assert_eq!(code(&status), "hive.overclock-ended", "{status}");
    assert_eq!(status["data"]["overclock"]["end_reason"], "state-damaged");
    assert!(!switch_path(&repo).exists());
    let quarantined = status["changed_paths"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .find(|path| path.starts_with(".hive/quarantine/"))
        .expect("quarantine copy");
    assert!(repo.main.join(quarantined).is_file());
    // `off` works on a damaged switch too.
    fs::write(switch_path(&repo), b"[]").unwrap();
    let off = overclock(&repo, &["off"], *START);
    assert_eq!(off["exit_code"], 0, "{off}");
    assert!(!switch_path(&repo).exists());
    let again = overclock(&repo, &["off"], *START);
    assert_eq!(again["message"], "overclock is already off");
}

#[test]
fn oc_17_a_clock_moved_back_ends_it() {
    let repo = ready();
    turn_on(&repo, &[]);
    let status = overclock(&repo, &["status"], *START - MINUTE);
    assert_eq!(
        status["data"]["overclock"]["end_reason"], "clock-changed",
        "{status}"
    );
}

/// OC-27 (OV170-311): a time sync that sets the clock back a few seconds ends nothing, and a
/// renewal then never moves the recorded time back.
#[test]
fn oc_27_a_clock_set_back_a_few_seconds_keeps_overclock_on() {
    let repo = ready();
    turn_on(&repo, &[]);
    overclock(&repo, &["renew"], *START + 10 * MINUTE);
    let before = fs::read(switch_path(&repo)).unwrap();
    let renewed = overclock(&repo, &["renew"], *START + 10 * MINUTE - 2);
    assert_eq!(code(&renewed), "hive.overclock-on", "{renewed}");
    assert_eq!(fs::read(switch_path(&repo)).unwrap(), before);
}

#[test]
fn oc_18_on_names_all_seven_end_conditions() {
    let repo = ready();
    assert_eq!(code(&repo.claim(1, "w-9")), "hive.slot-claimed");
    let on = turn_on(&repo, &["--task", "w-9"]);
    let conditions = on["data"]["overclock"]["end_conditions"]
        .as_array()
        .unwrap();
    assert_eq!(conditions.len(), 7, "{on}");
    let korean = crate::human_output::render(&on, InterfaceLanguage::Ko, "overclock");
    let english = crate::human_output::render(&on, InterfaceLanguage::En, "overclock");
    for (text, first) in [
        (
            &korean,
            "overclock 켜진 상태: 작업자 수 제한(설정 3개) 잠시 해제.",
        ),
        (
            &english,
            "Overclock on: the worker limit (setting: 3) is lifted for now.",
        ),
    ] {
        assert!(text.starts_with(first), "{text}");
        assert_eq!(
            text.lines().filter(|line| line.starts_with("  - ")).count(),
            7,
            "{text}"
        );
    }
    assert!(korean.contains("- 시간 제한: 4시간 뒤("), "{korean}");
    assert!(korean.contains("- 작업 완료: w-9"), "{korean}");
    assert!(korean.contains("(지금 50%)"), "{korean}");
    assert!(korean.contains("지금 상태: 평소)"), "{korean}");
    assert!(english.contains("- task done: w-9"), "{english}");
    assert!(
        english.contains("- the orchestrator sends no keep-alive for 30 minutes"),
        "{english}"
    );
}

#[test]
fn oc_18_without_task_the_orchestration_ending_is_named() {
    let repo = ready();
    let on = turn_on(&repo, &[]);
    let korean = crate::human_output::render(&on, InterfaceLanguage::Ko, "overclock");
    assert!(korean.contains("- 지휘가 끝날 때"), "{korean}");
}

#[test]
fn oc_19_history_records_the_run_and_hades_removes_it_after_ninety_days() {
    let repo = ready();
    turn_on(&repo, &[]);
    assert_eq!(claims(&repo, 1, 4), ["hive.slot-claimed"; 4]);
    overclock(&repo, &["off"], *START + 2 * HOUR);
    let history = history(&repo);
    assert_eq!(history.len(), 1);
    let record = &history[0];
    assert_eq!(record.started_at, format_utc(*START));
    assert_eq!(
        record.ended_at.as_deref(),
        Some(format_utc(*START + 2 * HOUR).as_str())
    );
    assert_eq!(record.end_reason, Some(EndReason::UserOff));
    assert_eq!(record.peak_workers, 4);
    assert_eq!(record.end_conditions.len(), 7);
    let roots = crate::cleanup::Roots {
        hive: vec![repo.main.clone()],
        prefix: None,
        temp: None,
    };
    let at =
        |days: u64| std::time::SystemTime::now() + std::time::Duration::from_secs(days * 86_400);
    let name = history_file_name(&record.id);
    let soon = crate::cleanup::run(&roots, at(89), false, 100);
    assert!(
        !format!("{:?}", soon.candidates).contains(&name),
        "{:?}",
        soon.candidates
    );
    let later = crate::cleanup::run(&roots, at(91), false, 100);
    assert!(
        format!("{:?}", later.candidates).contains(&name),
        "{:?}",
        later.candidates
    );
    // The switch itself is never swept.
    turn_on(&repo, &[]);
    let swept = crate::cleanup::run(&roots, at(91), false, 100);
    assert!(!format!("{:?}", swept.candidates).contains(SWITCH_NAME));
}

#[test]
fn oc_20_a_folder_without_git_has_no_overclock() {
    disk(500);
    let folder = tempfile::tempdir().unwrap();
    let root = hive_core::normalize_platform_root(folder.path());
    hive_project(&root);
    let arguments = ["on", "--target", root.to_str().unwrap()].map(str::to_owned);
    let (action, parsed) = parse(&arguments).unwrap();
    let refused = serde_json::to_value(execute(action, &parsed, *START).unwrap()).unwrap();
    assert_eq!(code(&refused), "hive.overclock-not-available", "{refused}");
    assert!(!root.join(OVERCLOCK_FILE).exists());
}

#[test]
fn oc_21_every_worktree_shares_the_main_checkouts_switch() {
    let repo = ready();
    let on = overclock_at(&repo, &repo.worktree, &["on"], *START);
    assert_eq!(code(&on), "hive.overclock-on", "{on}");
    assert!(switch_path(&repo).is_file());
    assert!(!repo.worktree.join(OVERCLOCK_FILE).exists());
    let status = overclock(&repo, &["status"], *START);
    assert_eq!(
        status["data"]["overclock"]["id"],
        on["data"]["overclock"]["id"]
    );
}

#[test]
fn oc_22_the_state_registry_classifies_both_paths() {
    use hive_core::state_registry::{classify, Cleanup, Rebuild, StateClass, CLEANUP_TARGETS};
    let switch = classify(OVERCLOCK_FILE).unwrap();
    assert_eq!(
        (switch.class, switch.rebuild, switch.cleanup),
        (StateClass::Derived, Rebuild::StartEmpty, Cleanup::Keep)
    );
    let record = classify(&format!("{OVERCLOCK_HISTORY_DIRECTORY}/x.json")).unwrap();
    assert_eq!(
        (record.class, record.cleanup),
        (StateClass::Derived, Cleanup::RetainDays(90))
    );
    assert!(CLEANUP_TARGETS
        .iter()
        .any(|target| target.folder == OVERCLOCK_HISTORY_DIRECTORY
            && target.cleanup == Cleanup::RetainDays(90)));
}

#[test]
fn oc_23_help_fits_eighty_columns_and_names_every_option() {
    for line in USAGE.lines() {
        assert!(line.chars().count() <= 80, "{line}");
    }
    for option in ["--for", "--task", "--target", "--user-root", "--output"] {
        assert!(USAGE.contains(option), "{option}");
    }
    let registered = crate::cli_help::help_request(
        &["overclock".to_owned(), "--help".to_owned()],
        InterfaceLanguage::En,
    );
    assert_eq!(registered.as_deref(), Some(USAGE));
}

#[test]
fn oc_23_status_and_off_read_in_both_languages() {
    let repo = ready();
    let off = overclock(&repo, &["status"], *START);
    let korean = crate::human_output::render(&off, InterfaceLanguage::Ko, "overclock");
    let english = crate::human_output::render(&off, InterfaceLanguage::En, "overclock");
    assert!(
        korean.starts_with("overclock 꺼진 상태. 작업자 상한 3개(설정값 3개)."),
        "{korean}"
    );
    assert!(
        english.starts_with("Overclock off. Worker limit 3 (setting 3)."),
        "{english}"
    );
    turn_on(&repo, &[]);
    overclock(&repo, &["off"], *START + HOUR);
    let last = overclock(&repo, &["status"], *START + 2 * HOUR);
    let korean = crate::human_output::render(&last, InterfaceLanguage::Ko, "overclock");
    assert!(korean.contains("끝난 이유: 사용자의 끄기."), "{korean}");
    let english = crate::human_output::render(&last, InterfaceLanguage::En, "overclock");
    assert!(english.contains("ended: turned off by you."), "{english}");
}

#[test]
fn a_refused_claim_after_the_end_names_the_limit_in_both_languages() {
    let repo = ready();
    turn_on(&repo, &["--for", "10m"]);
    assert_eq!(claims(&repo, 1, 3), ["hive.slot-claimed"; 3]);
    let late = claim_at(&repo, 1, "w-4", *START + 10 * MINUTE);
    let korean = crate::human_output::render(&late, InterfaceLanguage::Ko, "session");
    assert!(
        korean.contains("overclock이 끝나 상한 3으로 돌아옴(이유: 시간 제한 경과)."),
        "{korean}"
    );
    let english = crate::human_output::render(&late, InterfaceLanguage::En, "session");
    assert!(
        english.contains("Overclock ended, so the limit is back 3 (reason: time limit passed)."),
        "{english}"
    );
}

/// OV170-235: overclock works in the Hive source repository and creates no `.hive/` folder.
#[test]
fn overclock_turns_on_and_off_in_the_hive_source_repository() {
    disk(500);
    let source = crate::session::slot::source_tests::source_repo();
    let taken = source.takeover();
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    let run = |words: &[&str], now: u64| -> Value {
        let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        arguments.extend([
            "--target".to_owned(),
            source.main.to_str().unwrap().to_owned(),
            "--user-root".to_owned(),
            source.home.to_str().unwrap().to_owned(),
        ]);
        let (action, parsed) = parse(&arguments).unwrap();
        serde_json::to_value(execute(action, &parsed, now).unwrap()).unwrap()
    };
    let on = run(&["on"], *START);
    assert_eq!(code(&on), "hive.overclock-on", "{on}");
    assert!(source.record().join(SWITCH_NAME).is_file(), "{on}");
    let status = run(&["status"], *START + MINUTE);
    assert_eq!(code(&status), "hive.overclock-on", "{status}");
    let claimed = source.claim(&source.worktree, "s-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    let off = run(&["off"], *START + 2 * MINUTE);
    assert_eq!(code(&off), "hive.overclock-off", "{off}");
    source.assert_no_consumer_folder();
}

/// OV170-235: a folder without `.hive/` names the reason and the next step, in both languages.
#[test]
fn overclock_names_why_a_folder_without_hive_has_no_record() {
    disk(500);
    let root = tempfile::tempdir().unwrap();
    let base = hive_core::normalize_platform_root(root.path());
    fs::create_dir_all(base.join(".git/refs/heads")).unwrap();
    let arguments = vec![
        "status".to_owned(),
        "--target".to_owned(),
        base.to_str().unwrap().to_owned(),
    ];
    let (action, parsed) = parse(&arguments).unwrap();
    let answer = serde_json::to_value(execute(action, &parsed, *START).unwrap()).unwrap();
    assert_eq!(
        code(&answer),
        "hive.overclock-record-unavailable",
        "{answer}"
    );
    assert!(answer["next_action"]
        .as_str()
        .unwrap()
        .contains("hive setup --scope project"));
    let korean = crate::human_output::render(&answer, InterfaceLanguage::Ko, "overclock");
    assert!(korean.contains("자리 기록"), "{korean}");
    assert!(korean.contains("다음 단계"), "{korean}");
    assert!(!base.join(".hive").exists());
}

#[test]
fn oc_29_the_same_sessions_takeover_keeps_overclock_on() {
    let repo = ready();
    let first = repo.takeover(crate::usage_control::TEST_SESSION, 1, false);
    assert_eq!(code(&first), "hive.slot-generation-taken", "{first}");
    turn_on(&repo, &[]);
    let taken = repo.takeover(crate::usage_control::TEST_SESSION, 2, false);
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    assert_eq!(taken["data"]["overclock"]["state"], "on", "{taken}");
    assert!(switch_path(&repo).exists());
}

/// OV170-405: the message and the next step of every result speak the saved language.
#[test]
fn every_result_speaks_the_saved_language() {
    for (language, texts) in [
        (
            "en",
            [
                "no orchestrator holds the slot record, so there is no worker limit to lift",
                "overclock is already off",
                "overclock is on for 240 minutes; tell the user every end condition",
                "overclock is already on; nothing changed",
                "overclock is on",
                "the overclock lease runs to ",
                "overclock is off (user-off); new workers are limited to 3 again",
                "overclock is off (it was not on); nothing was renewed",
                "overclock is off",
                "task nobody is not in the slot record",
            ],
        ),
        (
            "ko",
            [
                "작업자 자리 기록을 맡은 지휘 세션이 없어 풀 작업자 상한이 없음",
                "overclock은 이미 꺼져 있음",
                "overclock을 240분 동안 켬. 끝나는 조건을 모두 사용자에게 알리기",
                "overclock이 이미 켜져 있어 아무것도 바꾸지 않음",
                "overclock이 켜져 있음",
                "overclock 임대 기한: ",
                "overclock을 끔(이유: 사용자의 끄기). 새 작업자는 다시 3개까지",
                "overclock이 꺼져 있어(이유: 켜져 있지 않았음) 아무것도 갱신하지 않음",
                "overclock이 꺼져 있음",
                "nobody 작업은 자리 기록에 없음",
            ],
        ),
    ] {
        let alone = repo_without_orchestrator();
        speak(&alone, language);
        let repo = ready();
        speak(&repo, language);
        let results = [
            overclock(&alone, &["on"], *START),
            overclock(&repo, &["off"], *START),
            overclock(&repo, &["on"], *START),
            overclock(&repo, &["on"], *START),
            overclock(&repo, &["status"], *START),
            overclock(&repo, &["renew"], *START),
            overclock(&repo, &["off"], *START),
            overclock(&repo, &["renew"], *START),
            overclock(&repo, &["status"], *START),
            overclock(&repo, &["on", "--task", "nobody"], *START),
        ];
        for (result, text) in results.iter().zip(texts) {
            let message = result["message"].as_str().unwrap();
            assert!(message.starts_with(text), "{message}");
            for shown in [&result["message"], &result["next_action"]] {
                if let Some(shown) = shown.as_str() {
                    let korean = crate::human_output::has_hangul(shown);
                    assert_eq!(korean, language == "ko", "{shown}");
                }
            }
        }
    }
}
