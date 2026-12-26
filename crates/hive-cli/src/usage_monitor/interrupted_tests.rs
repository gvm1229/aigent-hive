//! A kill is a panic inside the scheduler call: the locks are given back and no code after the
//! call runs, so the files stay exactly as a killed process leaves them.
use super::super::activation;
use super::super::transition::{disable, quiesce_operation, quiesce_to_bring_back};
use super::super::upgrade::tests::{before_the_next_try, enabled, native_ok, running_monitor};
use super::super::upgrade::{
    program_version, refresh_stale_with, restore_with, resume_with, upgrade_existing_with,
    when_free, REFRESH_RETRY_SECONDS,
};
use super::super::{inspect_saved_choice_or_reset, lock, serialize, BUSY};
use super::*;
use hive_core::sha256_digest;
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Duration;

type Called = Result<Value, AdapterError>;
const AT: u64 = 1_000;

fn killed_at(operation: &'static str) -> impl Fn(&Value, Duration) -> Called {
    move |request, limit| {
        assert_ne!(request["operation"], operation, "killed");
        native_ok(request, limit)
    }
}

fn kill<T>(command: impl FnOnce() -> T) {
    assert!(catch_unwind(AssertUnwindSafe(command)).is_err(), "killed");
}

fn refresh(
    root: &PinnedTarget,
    at: u64,
    call: impl Fn(&Value, Duration) -> Called,
) -> Result<Option<Value>, AdapterError> {
    refresh_stale_with(
        root,
        call,
        |_, _| Ok(json!({})),
        || Ok(()),
        (at, program_version()),
    )
}

/// The next command turns the monitor on: registered, started, and nothing left to do.
fn next_command_repairs(root: &PinnedTarget, case: &str) {
    let calls = RefCell::new(Vec::new());
    let result = refresh(root, AT, |request, limit| {
        calls
            .borrow_mut()
            .push(request["operation"].as_str().unwrap().to_owned());
        native_ok(request, limit)
    });
    let result = result.unwrap_or_else(|failure| panic!("{case}: {}", failure.message()));
    assert!(result.is_some(), "{case}: the monitor stayed off");
    let calls = calls.into_inner();
    assert_eq!(calls[calls.len() - 2..], ["register", "start"], "{case}");
    assert!(enabled(root), "{case}");
    nothing_left(root, case);
}

fn nothing_left(root: &PinnedTarget, case: &str) {
    assert!(!find(root).unwrap(), "{case}");
    let again = refresh(root, AT, |_, _| panic!("{case}: nothing is left to do"));
    assert!(again.unwrap().is_none(), "{case}");
}

fn digest(config: &Configuration) -> String {
    sha256_digest(&serialize(config).unwrap())
}

fn stop_for_setup(
    root: &PinnedTarget,
    old: &Configuration,
    call: impl Fn(&Value, Duration) -> Called,
) -> Result<(), AdapterError> {
    quiesce_to_bring_back(root, call, Duration::ZERO, &digest(old), "setup-k").map(drop)
}

fn resume(root: &PinnedTarget, call: &impl Fn(&Value, Duration) -> Called) -> Called {
    resume_with(root, "setup-k", call, &|_, _| Ok(json!({})))
}

/// Every place where a killed setup can leave the monitor off, with the files it leaves.
fn killed_setups() -> Vec<(&'static str, tempfile::TempDir, PinnedTarget, Configuration)> {
    ["stopping", "stopped", "unregister", "register", "start"]
        .into_iter()
        .map(|place| {
            let (directory, root, old) = running_monitor();
            if place == "stopping" {
                kill(|| stop_for_setup(&root, &old, killed_at("unregister")));
            } else {
                stop_for_setup(&root, &old, native_ok).unwrap();
            }
            if !matches!(place, "stopping" | "stopped") {
                kill(|| resume(&root, &killed_at(place)));
            }
            (place, directory, root, old)
        })
        .collect()
}

#[test]
fn a_refresh_killed_during_the_swap_is_finished_by_the_next_command() {
    for place in ["unregister", "register", "start"] {
        let (_directory, root, _old) = running_monitor();
        kill(|| refresh(&root, AT, killed_at(place)));
        assert_eq!(enabled(&root), place != "unregister");
        next_command_repairs(&root, place);
        // Killed again and again: each time the next command goes on.
        let (_directory, root, _old) = running_monitor();
        for _ in 0..2 {
            for again in ["unregister", "register", "start", place] {
                kill(|| refresh(&root, AT, killed_at(again)));
            }
        }
        next_command_repairs(&root, place);
    }
}

#[test]
fn a_monitor_turned_off_after_the_kill_stays_off() {
    let never = |request: &Value, limit: Duration| {
        assert!(!matches!(
            request["operation"].as_str(),
            Some("register" | "start")
        ));
        native_ok(request, limit)
    };
    for place in ["unregister", "register", "start"] {
        let (directory, root, _old) = running_monitor();
        kill(|| refresh(&root, AT, killed_at(place)));
        disable(&root, native_ok, Duration::ZERO).unwrap();
        // It may still follow the program's version, and stays off.
        refresh(&root, AT, never).unwrap();
        assert!(!enabled(&root), "{place}");
        let (choice, _) = inspect_saved_choice_or_reset(directory.path()).unwrap();
        assert!(!choice.enabled, "{place}");
    }
    for (place, directory, root, _old) in killed_setups() {
        disable(&root, native_ok, Duration::ZERO).unwrap();
        refresh(&root, AT, never).unwrap();
        assert!(!enabled(&root), "{place}");
        let (choice, _) = inspect_saved_choice_or_reset(directory.path()).unwrap();
        assert!(!choice.enabled, "{place}");
    }
}

#[test]
fn an_update_after_a_killed_refresh_keeps_the_monitor_on() {
    for place in ["unregister", "register", "start"] {
        let (directory, root, _old) = running_monitor();
        kill(|| refresh(&root, AT, killed_at(place)));
        let (choice, moved) = inspect_saved_choice_or_reset(directory.path()).unwrap();
        assert!(choice.enabled && moved.is_empty(), "{place}");
        // The update stops it, is killed as well, and the next command still brings it back.
        quiesce_to_bring_back(
            &root,
            native_ok,
            Duration::ZERO,
            &choice.config_digest,
            "setup-k",
        )
        .map(drop)
        .unwrap();
        next_command_repairs(&root, place);

        let (_directory, root, _old) = running_monitor();
        kill(|| refresh(&root, AT, killed_at(place)));
        upgrade_existing_with(&root, native_ok, |_, _| Ok(json!({})), || Ok(()))
            .unwrap()
            .unwrap();
        assert!(enabled(&root), "{place}");
        nothing_left(&root, place);
    }
}

#[test]
fn a_killed_setup_is_repaired_by_the_next_command_and_can_still_be_repeated() {
    for (place, _directory, root, old) in killed_setups() {
        next_command_repairs(&root, place);
        if place == "stopping" || place == "stopped" {
            // Its settings were not saved yet: the same setup starts over from its preview.
            stop_for_setup(&root, &old, native_ok)
                .unwrap_or_else(|failure| panic!("{place}: {}", failure.message()));
        }
        if place != "stopping" {
            resume(&root, &native_ok)
                .unwrap_or_else(|failure| panic!("{place}: {}", failure.message()));
            assert!(enabled(&root), "{place}");
        }
    }
    // Without a command in between, the repeated setup starts it itself.
    for (place, _directory, root, old) in killed_setups() {
        if place == "stopping" {
            stop_for_setup(&root, &old, native_ok).unwrap();
        }
        let started = std::cell::Cell::new(false);
        resume(&root, &|request: &Value, limit: Duration| {
            started.set(started.get() || request["operation"] == "start");
            native_ok(request, limit)
        })
        .unwrap();
        assert!(enabled(&root) && started.get(), "{place}");
        nothing_left(&root, place);
    }
    // A new update reads the user's choice as on.
    for (place, directory, _root, _old) in killed_setups() {
        let (choice, _) = inspect_saved_choice_or_reset(directory.path()).unwrap();
        assert!(choice.enabled, "{place}");
    }
}

#[test]
fn a_setup_that_turns_the_monitor_off_is_never_undone() {
    let (directory, root, old) = running_monitor();
    let stop = quiesce_operation(
        &root,
        native_ok,
        Duration::ZERO,
        Some(&digest(&old)),
        Some("setup-off"),
    );
    drop(stop.unwrap());
    assert!(!find(&root).unwrap());
    refresh(&root, AT, |_, _| panic!("the user turned it off")).unwrap();
    assert!(!enabled(&root));
    let (choice, _) = inspect_saved_choice_or_reset(directory.path()).unwrap();
    assert!(!choice.enabled);
}

#[test]
fn a_running_setup_keeps_its_stopped_monitor() {
    let (directory, root, old) = running_monitor();
    stop_for_setup(&root, &old, native_ok).unwrap();
    let before = root.read_required(Path::new(CONFIG), 65536).unwrap();
    let path = directory.path().to_owned();
    let (held, holds) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let setup = std::thread::spawn(move || {
        let cap = crate::user_install::open_user_root_for_setup(&path).unwrap();
        let _hold = crate::user_install::setup_lock::lock(&cap).unwrap();
        held.send(()).unwrap();
        let _ = released.recv();
    });
    holds.recv().unwrap();
    let left = refresh(&root, AT, |_, _| panic!("the setup brings it back itself"));
    assert!(left.unwrap().is_none());
    assert_eq!(
        root.read_required(Path::new(CONFIG), 65536).unwrap(),
        before
    );
    drop(release);
    setup.join().unwrap();
    next_command_repairs(&root, "the setup is gone");
}

#[test]
fn a_repair_that_fails_is_tried_again_after_the_wait() {
    let refuse = |request: &Value, limit: Duration| {
        if request["operation"] == "register" {
            return Err(error("injected scheduler refusal"));
        }
        native_ok(request, limit)
    };
    let (_directory, root, _old) = running_monitor();
    kill(|| refresh(&root, AT, killed_at("unregister")));
    assert!(refresh(&root, AT, refuse).is_err());
    // The record of this try carries the real time, which the next command compares as well.
    let at = now().max(AT);
    note_failure(&root, at);
    let early = refresh(&root, at + REFRESH_RETRY_SECONDS - 1, |_, _| {
        panic!("inside the wait")
    });
    assert!(early.unwrap().is_none());
    assert!(refresh(&root, at + REFRESH_RETRY_SECONDS + 1, native_ok)
        .unwrap()
        .is_some());
    assert!(enabled(&root));
    nothing_left(&root, "after the wait");
}

#[test]
fn a_killed_restart_of_the_prior_monitor_is_finished_too() {
    for place in ["register", "start"] {
        let (_directory, root, mut old) = running_monitor();
        // Of this version, so no later replacement of an older copy hides the problem.
        old.version = program_version().into();
        write(&root, CONFIG, &old).unwrap();
        stop_for_setup(&root, &old, native_ok).unwrap();
        kill(|| {
            restore_with(&root, "setup-k", true, false, &killed_at(place), &|_, _| {
                Ok(json!({}))
            })
        });
        next_command_repairs(&root, place);
    }
}

/// An older Hive wrote neither `swap` nor `stop`, and `started_at` only in whole seconds.
#[test]
fn a_record_of_an_older_hive_is_repaired_only_without_a_later_switch_off() {
    for (stopped_at, repaired) in [(None, true), (Some(4), true), (Some(5), false)] {
        let (_directory, root, _old) = running_monitor();
        kill(|| refresh(&root, AT, killed_at("unregister")));
        let mut record: Value = load(&root, upgrade::JOURNAL).unwrap().unwrap();
        let fields = record.as_object_mut().unwrap();
        fields.remove("swap");
        fields.remove("stop");
        fields.insert("started_at".into(), json!(5));
        write(&root, upgrade::JOURNAL, &record).unwrap();
        if let Some(at) = stopped_at {
            let stop = json!({"schema_version":1,"operation":"disable","operation_id":null,
                "started_at":at,"phase":"complete"});
            write(&root, transition::JOURNAL, &stop).unwrap();
        }
        assert_eq!(find(&root).unwrap(), repaired, "{stopped_at:?}");
    }
}

#[test]
fn a_session_start_does_not_report_a_monitor_that_is_being_repaired() {
    let (directory, root, _old) = running_monitor();
    let reported = || super::super::session_start_line(directory.path(), false);
    assert!(!restart_at_session_start(directory.path()));
    kill(|| refresh(&root, AT, killed_at("register")));
    assert!(restart_at_session_start(directory.path()));
    assert_eq!(reported(), None);
    next_command_repairs(&root, "session");
    assert!(!restart_at_session_start(directory.path()));
}

#[test]
fn a_manual_command_waits_for_a_short_operation_and_then_does_its_work() {
    let (_directory, root, _old) = running_monitor();
    let other = lock(&root, "control.lock").unwrap();
    before_the_next_try(move || drop(other));
    let stopped = when_free(|| disable(&root, native_ok, Duration::ZERO)).unwrap();
    assert_eq!(stopped["controller_stopped"], true);
    assert!(!enabled(&root));

    let (_temp, root, approval) = activation::fixture();
    let other = lock(&root, "control.lock").unwrap();
    before_the_next_try(move || drop(other));
    let on = when_free(|| activation::activate_fixture(&root, &approval)).unwrap();
    assert_eq!(on["activation"], "verified");
}

#[test]
fn a_manual_command_says_what_is_true_when_the_wait_is_over() {
    let (_directory, root, _old) = running_monitor();
    let before = root.read_required(Path::new(CONFIG), 65536).unwrap();
    let other = lock(&root, "control.lock").unwrap();
    let busy = when_free(|| disable(&root, native_ok, Duration::ZERO)).unwrap_err();
    assert!(matches!(busy, AdapterError::Conflict(_)));
    assert!(busy.message().contains("another Hive command"));
    assert_ne!(busy.message(), BUSY);
    assert_eq!(
        root.read_required(Path::new(CONFIG), 65536).unwrap(),
        before
    );
    drop(other);
    // The measurement itself has not ended: that is no other command, and the choice is saved.
    let running = lock(&root, "controller.lock").unwrap();
    let slow = when_free(|| disable(&root, native_ok, Duration::ZERO)).unwrap_err();
    assert!(slow.message().contains("turned off"), "{}", slow.message());
    assert!(!enabled(&root));
    drop(running);
    disable(&root, native_ok, Duration::ZERO).unwrap();
    // Any other failure is reported at once.
    let tries = std::cell::Cell::new(0);
    let refused = when_free(|| -> Result<(), AdapterError> {
        tries.set(tries.get() + 1);
        Err(error("refused"))
    });
    assert_eq!(refused.unwrap_err().message(), "refused");
    assert_eq!(tries.get(), 1);
}
