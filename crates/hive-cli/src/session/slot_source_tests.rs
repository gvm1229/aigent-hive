//! OV170-235: the slot record in the Hive source repository and the reasons of its refusals.
//!
//! The source repository (`hive-source.json`) never gets a consumer `.hive/` folder, so its
//! record lives in the main checkout's `.agents/work/orchestrator/record/`, which Git ignores.

use super::tests::{code, pid, run_at, START};
use super::*;
use crate::usage_control::{write_test_source_capture, TEST_SESSION};
use std::fs;

const HEALTHY: &[(&str, u32, f64, u64)] =
    &[("session", 300, 80.0, 60), ("weekly", 10_080, 80.0, 120)];

pub(in crate::session) struct Source {
    _root: tempfile::TempDir,
    pub(in crate::session) main: PathBuf,
    pub(in crate::session) worktree: PathBuf,
    pub(in crate::session) home: PathBuf,
}

/// A source repository: a main checkout and one linked worktree, each with the
/// `hive-source.json` marker and no `.hive` folder; the user root holds the usage capture.
pub(in crate::session) fn source_repo() -> Source {
    let root = tempfile::tempdir().unwrap();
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
    for checkout in [&main, &worktree] {
        fs::write(checkout.join("hive-source.json"), "{}\n").unwrap();
    }
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::write(
        home.join(".hive/config/user-setup.yml"),
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: individual\n  selected:\n    - user-setup\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
    )
    .unwrap();
    for checkout in [&main, &worktree] {
        write_test_source_capture(checkout, &home, HEALTHY);
    }
    Source {
        _root: root,
        main,
        worktree,
        home,
    }
}

impl Source {
    pub(in crate::session) fn record(&self) -> PathBuf {
        self.main.join(SOURCE_LEDGER_DIRECTORY)
    }

    pub(in crate::session) fn takeover(&self) -> Value {
        let pid = pid();
        run_at(
            "takeover",
            &self.main,
            &[
                "--host",
                "claude",
                "--session-id",
                TEST_SESSION,
                "--process-id",
                &pid,
                "--generation",
                "0",
            ],
            *START,
        )
    }

    pub(in crate::session) fn claim(&self, target: &Path, task: &str) -> Value {
        let home = self.home.to_str().unwrap().to_owned();
        run_at(
            "claim",
            target,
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
                "1",
                "--task",
                task,
                "--model",
                super::tests::WORKER_MODEL,
            ],
            *START,
        )
    }

    pub(in crate::session) fn assert_no_consumer_folder(&self) {
        assert!(!self.main.join(".hive").exists(), "main checkout got .hive");
        assert!(!self.worktree.join(".hive").exists(), "worktree got .hive");
    }
}

#[test]
fn the_source_repository_keeps_its_slot_record_under_agents_work() {
    let source = source_repo();
    let taken = source.takeover();
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    let claimed = source.claim(&source.main, "s-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    // A linked worktree shares the main checkout's record.
    let second = source.claim(&source.worktree, "s-2");
    assert_eq!(code(&second), "hive.slot-claimed", "{second}");
    assert!(source
        .record()
        .join("generations/gen-0001/owner.json")
        .is_file());
    assert!(source.record().join("slots/slot-1/task.json").is_file());
    assert!(source.record().join("slots/slot-2/task.json").is_file());
    // Every changed path names where the file really is.
    for value in [&taken, &claimed] {
        for path in value["changed_paths"].as_array().unwrap() {
            let path = path.as_str().unwrap();
            assert!(!path.starts_with(".hive/"), "{path}");
        }
    }
    let status = run_at("status", &source.worktree, &[], *START);
    assert_eq!(status["data"]["occupied"], 2, "{status}");
    source.assert_no_consumer_folder();
}

/// The hand-made folder ledger an orchestrator kept before OV170-235 sits beside the record
/// and survives every command, a release included.
#[test]
fn the_hand_made_folder_ledger_beside_the_record_is_left_alone() {
    let source = source_repo();
    let ledger = source.main.join(".agents/work/orchestrator");
    let hand_made = [
        "gen-0001/owner.md",
        "slots/slot-1/task.md",
        "slots/slot-2/task.md",
        "budget.md",
    ];
    for name in hand_made {
        let path = ledger.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "hand-made\n").unwrap();
    }
    assert_eq!(code(&source.takeover()), "hive.slot-generation-taken");
    let claimed = source.claim(&source.main, "s-1");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    let released = run_at(
        "release",
        &source.main,
        &[
            "--ticket",
            claimed["data"]["ticket"].as_str().unwrap(),
            "--outcome",
            "cancelled",
        ],
        *START,
    );
    assert_eq!(code(&released), "hive.slot-released", "{released}");
    for name in hand_made {
        assert_eq!(
            fs::read_to_string(ledger.join(name)).unwrap(),
            "hand-made\n",
            "{name}"
        );
    }
    source.assert_no_consumer_folder();
}

#[test]
fn a_normal_folder_without_hive_is_refused_with_its_own_reason() {
    let root = tempfile::tempdir().unwrap();
    let base = hive_core::normalize_platform_root(root.path());
    fs::create_dir_all(base.join(".git/refs/heads")).unwrap();
    let answer = run_at("status", &base, &[], *START);
    assert_eq!(code(&answer), "hive.slot-record-unavailable", "{answer}");
    assert_eq!(answer["status"], "blocked", "{answer}");
    assert!(
        answer["message"].as_str().unwrap().contains(".hive"),
        "{answer}"
    );
    let next = answer["next_action"].as_str().unwrap();
    assert!(next.contains("hive setup"), "{answer}");
    assert!(!base.join(".hive").exists());
    let korean =
        crate::human_output::render(&answer, crate::user_setup::InterfaceLanguage::Ko, "session");
    assert!(korean.contains("자리 기록"), "{korean}");
    assert!(korean.contains("다음 단계"), "{korean}");
    let english =
        crate::human_output::render(&answer, crate::user_setup::InterfaceLanguage::En, "session");
    assert!(english.contains("slot record"), "{english}");
    assert!(english.contains("Next"), "{english}");
}

/// OV170-334: in a folder that is no Hive project the user's word works the same and leaves no
/// `.hive` folder there.
#[test]
fn a_pacing_go_ahead_works_outside_a_hive_project() {
    let source = source_repo();
    let low = [("session", 300, 35.0, 120), ("weekly", 10_080, 80.0, 120)];
    write_test_source_capture(&source.main, &source.home, &low);
    source.takeover();
    let refused = source.claim(&source.main, "big");
    assert_eq!(code(&refused), "hive.slot-task-too-large", "{refused}");
    crate::usage_monitor::reminder::continue_for_test(
        &source.home,
        TEST_SESSION,
        false,
        super::now(),
    );
    let claimed = source.claim(&source.main, "big");
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    source.assert_no_consumer_folder();
}
