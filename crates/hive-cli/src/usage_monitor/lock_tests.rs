//! OV170-348: a monitor lock is free the moment its holder gives it back, also while a program
//! that another thread started still has a copy of the open lock file.
use super::*;

fn root() -> (tempfile::TempDir, PinnedTarget) {
    let home = tempfile::tempdir().unwrap();
    let root = PinnedTarget::open_usage(home.path()).unwrap();
    (home, root)
}

fn is_busy<T>(outcome: &Result<T, AdapterError>) -> bool {
    matches!(outcome, Err(AdapterError::Conflict(_)))
}

#[test]
fn a_released_lock_is_free_while_a_copy_of_its_file_is_open() {
    let (_home, root) = root();
    drop(lock(&root, "control.lock").unwrap());
    for take in [lock, existing_lock] {
        let held = take(&root, "control.lock").unwrap();
        let copy = held.try_clone().unwrap();
        assert!(is_busy(&lock(&root, "control.lock")));
        assert!(is_busy(&existing_lock(&root, "control.lock")));
        drop(held);
        drop(take(&root, "control.lock").expect("the lock was given back"));
        drop(copy);
    }
}

/// The copy is in another living process, as between the `fork` and the `exec` of a program.
#[cfg(unix)]
#[test]
fn a_released_lock_is_free_while_a_running_program_has_its_file() {
    use std::process::{Command, Stdio};
    let (_home, root) = root();
    let held = lock(&root, "control.lock").unwrap();
    let mut program = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::from(held.try_clone().unwrap()))
        .spawn()
        .unwrap();
    let while_held = lock(&root, "control.lock");
    drop(held);
    let after = lock(&root, "control.lock");
    let still_running = program.try_wait().unwrap().is_none();
    program.kill().unwrap();
    program.wait().unwrap();
    assert!(is_busy(&while_held));
    assert!(still_running);
    after.expect("the lock was given back");
}

/// The random CI failure itself: one thread takes and gives back its own lock while others only
/// start programs that have nothing to do with it.
#[cfg(unix)]
#[test]
fn starting_programs_never_makes_an_unrelated_lock_busy() {
    let (_home, root) = root();
    let (tries, refused) = thread::scope(|scope| {
        let starters: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    for _ in 0..200 {
                        let ended = std::process::Command::new("true").status().unwrap();
                        assert!(ended.success());
                    }
                })
            })
            .collect();
        let (mut tries, mut refused) = (0_u32, 0_u32);
        while starters.iter().any(|starter| !starter.is_finished()) {
            tries += 1;
            refused += u32::from(is_busy(&lock(&root, "control.lock")));
        }
        (tries, refused)
    });
    assert_eq!(refused, 0, "refused {refused} of {tries} tries");
}
