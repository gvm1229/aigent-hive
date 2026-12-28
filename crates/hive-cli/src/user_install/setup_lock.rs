//! The setup lock: only its holder installs, recovers, cleans up claims or applies settings in
//! one user root (OV170-336).
//!
//! The operating system owns the lock ([`LOCK`] is locked, not merely created), so a killed
//! holder releases it at once and no age or process number decides that. [`HOLDER`] only names
//! the holder for people and proves a hand-over; nobody gets the lock because of it.
//!
//! Lock order. A command may wait for a lock further down while it holds one further up, never
//! the other way round, and every wait is bounded. `hive update` takes the lock of its install
//! (`update_activation/turn.rs`, OV170-363) before all of these:
//!
//! 1. first-run migration (`.hive/migrations/<version>.lock`), never waited for
//! 2. this setup lock, then [`WORKER`]
//! 3. setup state (`.hive/config/setup-progress/locks/`), never waited for
//! 4. shared knowledge and index locks
//!
//! No code that holds a lock of step 3 or 4 may ask for the setup lock.
//!
//! A command that finishes an update calls [`hold`], so the setup, recovery and install code it
//! runs on the same thread joins that lock instead of taking and releasing its own. Its apply
//! worker is another process: it locks [`WORKER`] and checks that [`HOLDER`] still carries the
//! token of the command that started it. Whoever takes [`LOCK`] writes its own token first and
//! then looks at [`WORKER`], so when the parent is killed either the worker sees the new token
//! and stops, or the new command sees the worker and waits.

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, Metadata, OpenOptions};
use hive_core::held_lock::{open_lock_file, HeldLock};
use serde::{Deserialize, Serialize};

use super::capability_parent;
use crate::session::{process_liveness, Liveness};
use crate::user_setup::InterfaceLanguage;

const LOCK: &str = ".hive/config/setup-apply.lock";
const WORKER: &str = ".hive/config/setup-apply-worker.lock";
const HOLDER: &str = ".hive/config/setup-apply-holder.lock";
const HOLDER_LIMIT: u64 = 4096;

/// How long a command waits for another one that installs or sets up. One install of every host
/// takes tens of seconds on a slow computer.
#[cfg(not(test))]
pub(crate) const WAIT: Duration = Duration::from_mins(2);
/// Unit tests that hold the lock themselves only check that nothing gets past it.
#[cfg(test)]
pub(crate) const WAIT: Duration = Duration::from_millis(200);
/// How long a lock file that cannot be opened is tried again: another command may be removing
/// or creating its folder.
const TRANSIENT: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(100);

thread_local! {
    /// Roots this thread holds with [`hold`], with the token of the lock.
    static HELD: RefCell<Vec<(RootId, String)>> = const { RefCell::new(Vec::new()) };
}

type RootId = (u64, u64);

#[derive(Deserialize, Serialize)]
struct Holder {
    process_id: u32,
    command: String,
    token: String,
}

/// The lock, or a share of the one this thread or the parent command already holds. Dropping it
/// releases what it owns.
#[must_use]
pub(crate) struct SetupLease {
    owned: Option<Owned>,
    /// The locked [`WORKER`] file of an apply worker.
    _worker: Option<HeldLock>,
}

impl SetupLease {
    const JOINED: Self = Self {
        owned: None,
        _worker: None,
    };

    fn own(owned: Owned) -> Self {
        Self {
            owned: Some(owned),
            _worker: None,
        }
    }
}

/// The lock for a whole command: until it is dropped, [`lock`] on this thread joins it.
#[must_use]
pub(crate) struct SetupHold {
    _lease: SetupLease,
    registered: Option<RootId>,
}

struct Owned {
    root: Dir,
    token: String,
    _file: HeldLock,
}

enum Refused {
    Busy,
    /// The lock file could not be opened just now.
    Transient(String),
    Failed(String),
}

fn root_id(root: &Dir) -> Result<RootId, String> {
    let metadata = root
        .dir_metadata()
        .map_err(|error| format!("cannot inspect the user root: {error}"))?;
    Ok((metadata.dev(), metadata.ino()))
}

/// Takes the setup lock; waits up to [`WAIT`] for another command.
pub(crate) fn lock(root: &Dir) -> Result<SetupLease, String> {
    lock_within(root, WAIT)
}

pub(crate) fn lock_within(root: &Dir, wait: Duration) -> Result<SetupLease, String> {
    if held_token(root)?.is_some() {
        return Ok(SetupLease::JOINED);
    }
    let started = Instant::now();
    let mut told = false;
    let mut unusable_since = None;
    loop {
        let refused = match take(root) {
            Ok(owned) => return Ok(SetupLease::own(owned)),
            Err(refused) => refused,
        };
        let elapsed = started.elapsed();
        // Counted from the first failure in a row, however long the lock was busy before.
        let unusable = if matches!(refused, Refused::Transient(_)) {
            unusable_since.get_or_insert_with(Instant::now).elapsed()
        } else {
            unusable_since = None;
            Duration::ZERO
        };
        match refused {
            Refused::Failed(reason) => return Err(reason),
            Refused::Transient(reason) if unusable >= TRANSIENT => return Err(reason),
            Refused::Transient(_) => {}
            Refused::Busy if elapsed >= wait => return Err(busy(root)),
            Refused::Busy => {
                if !std::mem::replace(&mut told, true) {
                    tell(root);
                }
            }
        }
        std::thread::sleep(POLL.min(wait));
    }
}

/// One attempt, for work that can wait for the next command: a session start or an automatic
/// retry never makes anybody wait.
pub(crate) fn try_lock(root: &Dir) -> Result<SetupLease, String> {
    if held_token(root)?.is_some() {
        return Ok(SetupLease::JOINED);
    }
    match take(root) {
        Ok(owned) => Ok(SetupLease::own(owned)),
        Err(Refused::Busy) => Err(busy(root)),
        Err(Refused::Transient(reason) | Refused::Failed(reason)) => Err(reason),
    }
}

/// Takes the lock for everything this thread does until the result is dropped.
pub(crate) fn hold(root: &Dir, wait: Duration) -> Result<SetupHold, String> {
    let lease = lock_within(root, wait)?;
    let registered = match &lease.owned {
        Some(owned) => {
            let id = root_id(root)?;
            HELD.with_borrow_mut(|held| held.push((id, owned.token.clone())));
            Some(id)
        }
        None => None,
    };
    Ok(SetupHold {
        _lease: lease,
        registered,
    })
}

impl Drop for SetupHold {
    fn drop(&mut self) {
        if let Some(id) = self.registered {
            HELD.with_borrow_mut(|held| held.retain(|(known, _)| *known != id));
        }
    }
}

fn held_token(root: &Dir) -> Result<Option<String>, String> {
    if HELD.with_borrow(Vec::is_empty) {
        return Ok(None);
    }
    let id = root_id(root)?;
    Ok(HELD.with_borrow(|held| {
        held.iter()
            .find(|(known, _)| *known == id)
            .map(|(_, token)| token.clone())
    }))
}

/// What the apply worker gets to prove that the command that started it holds the lock.
pub(crate) fn hand_over(root: &Dir) -> Option<String> {
    held_token(root).ok().flatten()
}

/// The worker's side of [`hand_over`]. Without a token it waits for the lock like any command.
pub(crate) fn join(root: &Dir, token: Option<&str>, wait: Duration) -> Result<SetupLease, String> {
    let Some(token) = token else {
        return lock_within(root, wait);
    };
    let file = open(root, WORKER, true)
        .and_then(|file| file.ok_or_else(|| Refused::Failed("no setup worker lock".into())))
        .and_then(|(file, _)| lock_file(file))
        .map_err(|refused| match refused {
            Refused::Busy => "another setup apply worker is running".to_owned(),
            Refused::Transient(reason) | Refused::Failed(reason) => reason,
        })?;
    // Read only now: a command that takes the setup lock after this sees the worker's lock.
    if holder(root).is_none_or(|holder| holder.token != token) {
        return Err(
            "the command that started this setup worker no longer holds the setup lock; nothing was changed"
                .into(),
        );
    }
    Ok(SetupLease {
        owned: None,
        _worker: Some(file),
    })
}

/// Opens one of the lock files, with its identity. `None`: it does not exist and `create` is off.
fn open(root: &Dir, path: &str, create: bool) -> Result<Option<(File, RootId)>, Refused> {
    // OV170-446: a lock file this account may not use has to be named. Every lock is taken
    // before the first change of its command.
    let transient = |error: std::io::Error| {
        Refused::Transient(format!(
            "cannot open user installation path {path}: {error}; nothing was changed"
        ))
    };
    let Some((parent, name)) = capability_parent(root, Path::new(path), create)
        .map_err(|error| Refused::Transient(error.message().to_owned()))?
    else {
        return Ok(None);
    };
    let opened = if create {
        open_lock_file(&parent, &name)
    } else {
        let mut options = OpenOptions::new();
        options.read(true).write(true).follow(FollowSymlinks::No);
        parent
            .open_with(name, &options)
            .map(cap_std::fs::File::into_std)
    };
    let file = match opened {
        Ok(file) => file,
        Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(transient(error)),
    };
    let metadata = Metadata::from_file(&file).map_err(transient)?;
    if !metadata.is_file() {
        return Err(Refused::Failed("setup lock is not a regular file".into()));
    }
    let id = (metadata.dev(), metadata.ino());
    Ok(Some((file, id)))
}

fn lock_file(file: File) -> Result<HeldLock, Refused> {
    match HeldLock::try_exclusive(file) {
        Ok(held) => Ok(held),
        Err(TryLockError::WouldBlock) => Err(Refused::Busy),
        Err(TryLockError::Error(error)) => Err(Refused::Failed(format!(
            "cannot take the setup lock: {error}"
        ))),
    }
}

fn take(root: &Dir) -> Result<Owned, Refused> {
    let gone = || Refused::Transient("the setup lock was removed by another command".into());
    let (file, id) = open(root, LOCK, true)?.ok_or_else(gone)?;
    let file = lock_file(file)?;
    // A holder that installed nothing removes the file; a lock on the removed file is no lock.
    if open(root, LOCK, false)?.is_none_or(|(_, current)| current != id) {
        return Err(gone());
    }
    let mut random = [0_u8; 32];
    getrandom::fill(&mut random)
        .map_err(|error| Refused::Failed(format!("cannot name the setup lock: {error}")))?;
    let owned = Owned {
        root: root
            .try_clone()
            .map_err(|error| Refused::Failed(format!("cannot clone the user root: {error}")))?,
        token: hive_core::sha256_digest(&random),
        _file: file,
    };
    write_holder(root, &owned.token)?;
    // Only after the token is written (see the module text).
    if let Some((worker, _)) = open(root, WORKER, false)? {
        drop(lock_file(worker)?);
    }
    Ok(owned)
}

impl Drop for Owned {
    fn drop(&mut self) {
        // The lock is still held here, so the holder file is this command's.
        let _ = self.root.remove_file(HOLDER);
        let folder = Path::new(LOCK).parent().unwrap_or(Path::new(""));
        let only = |folder: &Path, name: &str| {
            self.root.read_dir(folder).is_ok_and(|entries| {
                entries
                    .map(|entry| entry.map(|entry| entry.file_name()))
                    .collect::<Result<Vec<_>, _>>()
                    .is_ok_and(|names| names == [OsString::from(name)])
            })
        };
        // A first install that wrote nothing leaves nothing behind.
        if only(Path::new(".hive"), "config") && only(folder, "setup-apply.lock") {
            let _ = self.root.remove_file(LOCK);
            let _ = self.root.remove_dir(folder);
            let _ = self.root.remove_dir(".hive");
        }
    }
}

fn write_holder(root: &Dir, token: &str) -> Result<(), Refused> {
    let holder = Holder {
        process_id: std::process::id(),
        command: command_name(std::env::args().skip(1)),
        token: token.to_owned(),
    };
    let failed = |error: std::io::Error| {
        Refused::Transient(format!("cannot name the setup lock holder: {error}"))
    };
    let (mut file, _) = open(root, HOLDER, true)?
        .ok_or_else(|| Refused::Transient("the setup lock folder disappeared".into()))?;
    file.set_len(0).map_err(failed)?;
    serde_json::to_writer(&mut file, &holder).map_err(|error| failed(error.into()))?;
    file.flush().map_err(failed)
}

/// `None` also for a holder of an older Hive, which writes no name.
fn holder(root: &Dir) -> Option<Holder> {
    let (file, _) = open(root, HOLDER, false).ok()??;
    let mut bytes = Vec::new();
    file.take(HOLDER_LIMIT).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The command words without options, paths or other values.
fn command_name(arguments: impl Iterator<Item = String>) -> String {
    let words = arguments
        .take_while(|word| {
            !word.starts_with('-')
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || matches!(byte, b'-' | b'_'))
        })
        .take(3)
        .collect::<Vec<_>>();
    match words.first().map(String::as_str) {
        None => "hive".into(),
        Some(first) if first.starts_with("__") => "hive update".into(),
        Some(_) => format!("hive {}", words.join(" ")),
    }
}

/// ` (`hive update`, process 1234)`, or nothing when the holder is unknown or its note is left
/// from a command that was killed.
fn holder_label(root: &Dir, korean: bool) -> String {
    let Some(holder) = holder(root) else {
        return String::new();
    };
    if process_liveness(holder.process_id) == Liveness::Dead {
        return String::new();
    }
    let command = holder
        .command
        .chars()
        .filter(|letter| letter.is_ascii_lowercase() || " -_".contains(*letter))
        .take(60)
        .collect::<String>();
    let process = if korean { "프로세스" } else { "process" };
    format!(" (`{command}`, {process} {})", holder.process_id)
}

pub(crate) const BUSY: &str = "another setup apply or recovery is running";

fn busy(root: &Dir) -> String {
    format!("{BUSY}{}", holder_label(root, false))
}

/// Whether this error says that another command holds the lock, not that the lock is unusable.
pub(crate) fn is_busy(reason: &str) -> bool {
    busy_holder(reason).is_some()
}

/// The [`holder_label`] of such an error, which may be empty.
pub(crate) fn busy_holder(reason: &str) -> Option<&str> {
    reason.strip_prefix(BUSY)
}

fn tell(root: &Dir) {
    let korean = crate::human_output::language() == InterfaceLanguage::Ko;
    let label = holder_label(root, korean);
    if korean {
        errln!("Aigent Hive: 다른 Hive 명령{label}이 설치 중이라 끝나기를 기다리는 중");
    } else {
        errln!("Aigent Hive: waiting for another Hive command{label} that is installing");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const CHILD_ROOT: &str = "HIVE_TEST_SETUP_LOCK_ROOT";

    fn open_root(path: &Path) -> Dir {
        Dir::open_ambient_dir(path, cap_std::ambient_authority()).unwrap()
    }

    /// What another process sees: this thread's own hold does not count there.
    fn elsewhere(root: &Dir) -> Result<(), String> {
        let root = root.try_clone().unwrap();
        std::thread::spawn(move || lock_within(&root, WAIT).map(drop))
            .join()
            .unwrap()
    }

    #[test]
    fn first_commands_on_an_empty_home_take_turns_and_leave_nothing() {
        let home = tempfile::tempdir().unwrap();
        let inside = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    let root = open_root(home.path());
                    for _ in 0..15 {
                        let lease = lock_within(&root, Duration::from_mins(1)).unwrap();
                        assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0);
                        std::thread::sleep(Duration::from_millis(1));
                        inside.fetch_sub(1, Ordering::SeqCst);
                        drop(lease);
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
        // An installation that is there stays, and so does the lock file.
        std::fs::create_dir_all(home.path().join(".hive/install")).unwrap();
        drop(lock(&open_root(home.path())).unwrap());
        assert!(home.path().join(LOCK).is_file());
        assert!(!home.path().join(HOLDER).exists());
    }

    #[test]
    fn a_hold_is_shared_by_its_own_thread_only() {
        let home = tempfile::tempdir().unwrap();
        let root = open_root(home.path());
        assert_eq!(hand_over(&root), None);
        let held = hold(&root, WAIT).unwrap();
        drop(lock(&root).unwrap());
        drop(try_lock(&root).unwrap());
        drop(hold(&root, WAIT).unwrap());
        assert!(hand_over(&root).is_some(), "an inner share ends nothing");
        assert!(is_busy(&elsewhere(&root).unwrap_err()));
        let other = tempfile::tempdir().unwrap();
        assert_eq!(hand_over(&open_root(other.path())), None);
        drop(held);
        assert_eq!(hand_over(&root), None);
        elsewhere(&root).unwrap();
        // A plain lease is not shared.
        let lease = lock(&root).unwrap();
        assert!(is_busy(&lock(&root).err().unwrap()));
        drop(lease);
    }

    #[test]
    fn a_worker_joins_only_the_command_that_holds_the_lock() {
        let home = tempfile::tempdir().unwrap();
        let root = open_root(home.path());
        assert!(join(&root, Some("made up"), WAIT).is_err());
        let held = hold(&root, WAIT).unwrap();
        let token = hand_over(&root).unwrap();
        assert!(join(&root, Some("made up"), WAIT).is_err());
        let worker = join(&root, Some(&token), WAIT).unwrap();
        assert!(join(&root, Some(&token), WAIT).is_err(), "one worker");
        // The parent ends first: nobody else gets in while its worker still runs.
        drop(held);
        assert!(is_busy(&elsewhere(&root).unwrap_err()));
        drop(worker);
        elsewhere(&root).unwrap();
        assert!(join(&root, Some(&token), WAIT).is_err(), "an old token");
    }

    /// Does something only as the child of the next test: holds the lock until it is killed.
    #[test]
    fn child_holds_the_lock() {
        let Some(home) = std::env::var_os(CHILD_ROOT) else {
            return;
        };
        let _held = hold(&open_root(Path::new(&home)), WAIT).unwrap();
        std::fs::write(Path::new(&home).join("locked"), "").unwrap();
        std::thread::sleep(Duration::from_mins(2));
    }

    /// OV170-348: what a program that another thread starts has for a moment.
    #[test]
    #[allow(clippy::used_underscore_binding)]
    fn released_locks_are_free_while_a_copy_of_their_file_is_open() {
        let home = tempfile::tempdir().unwrap();
        let root = open_root(home.path());
        let lease = lock(&root).unwrap();
        let copy = lease.owned.as_ref().unwrap()._file.try_clone().unwrap();
        assert!(is_busy(&try_lock(&root).err().unwrap()));
        drop(lease);
        drop(try_lock(&root).unwrap());
        drop(copy);

        let held = hold(&root, WAIT).unwrap();
        let token = hand_over(&root).unwrap();
        let worker = join(&root, Some(&token), WAIT).unwrap();
        let copy = worker._worker.as_ref().unwrap().try_clone().unwrap();
        assert!(join(&root, Some(&token), WAIT).is_err());
        drop(worker);
        drop(join(&root, Some(&token), WAIT).unwrap());
        drop(copy);
        drop(held);

        let scope = "a".repeat(64);
        let state = crate::user_install::lock_setup_state(&root, &scope).unwrap();
        let copy = state.try_clone().unwrap();
        assert!(crate::user_install::lock_setup_state(&root, &scope).is_err());
        drop(state);
        drop(crate::user_install::lock_setup_state(&root, &scope).unwrap());
        drop(copy);
    }

    /// OV170-356: of many first commands one gets each lock and the others are told it is taken.
    #[test]
    fn first_openers_at_once_get_the_lock_or_a_busy_answer() {
        const COMMANDS: usize = 8;
        let home = tempfile::tempdir().unwrap();
        let root = open_root(home.path());
        let folder = Path::new(WORKER).parent().unwrap();
        for round in 0..100 {
            root.create_dir_all(folder).unwrap();
            let scope = format!("{round:064x}");
            let barrier = std::sync::Barrier::new(COMMANDS);
            let results: Vec<_> = std::thread::scope(|threads| {
                let commands: Vec<_> = (0..COMMANDS)
                    .map(|_| {
                        threads.spawn(|| {
                            barrier.wait();
                            let worker = open(&root, WORKER, true);
                            barrier.wait();
                            let state = crate::user_install::lock_setup_state(&root, &scope);
                            // Nobody gives the lock back before everybody has tried.
                            barrier.wait();
                            (worker.map(|file| file.unwrap().1), state.map(drop))
                        })
                    })
                    .collect();
                commands
                    .into_iter()
                    .map(|command| command.join().unwrap())
                    .collect()
            });
            let (workers, states): (Vec<_>, Vec<_>) = results.into_iter().unzip();
            let ids: Vec<_> = workers
                .into_iter()
                .map(|id| match id {
                    Ok(id) => id,
                    Err(Refused::Transient(reason) | Refused::Failed(reason)) => {
                        panic!("round {round}: {reason}")
                    }
                    Err(Refused::Busy) => panic!("round {round}: opening takes no lock"),
                })
                .collect();
            assert!(ids.iter().all(|id| *id == ids[0]), "round {round}");
            let refused: Vec<_> = states.into_iter().filter_map(Result::err).collect();
            assert_eq!(refused.len(), COMMANDS - 1, "round {round}: {refused:?}");
            for reason in refused {
                assert_eq!(reason, "another setup state write is running");
            }
            root.remove_file(WORKER).unwrap();
        }
    }

    #[test]
    fn a_killed_holder_is_named_while_it_lives_and_blocks_nobody_afterwards() {
        let home = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("child_holds_the_lock")
            .env(CHILD_ROOT, home.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let started = Instant::now();
        while !home.path().join("locked").exists() {
            assert!(
                started.elapsed() < Duration::from_mins(1),
                "the child never locked"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let root = open_root(home.path());
        let reason = lock(&root).err().unwrap();
        assert!(
            reason.contains(&format!("process {}", child.id())),
            "{reason}"
        );
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(
            home.path().join(HOLDER).is_file(),
            "the note of a killed command"
        );
        assert_eq!(
            holder_label(&root, false),
            "",
            "a dead process is not named"
        );
        drop(lock(&root).unwrap());
    }

    #[test]
    fn the_holder_note_names_the_command_without_its_values() {
        let name = |text: &str| command_name(text.split_whitespace().map(str::to_owned));
        assert_eq!(
            name("install --scope user --user-root /home/me"),
            "hive install"
        );
        assert_eq!(
            name("storage backup restore --id x"),
            "hive storage backup restore"
        );
        assert_eq!(name("__complete-user-update --user-root /r"), "hive update");
        assert_eq!(name("knowledge /private/path"), "hive knowledge");
        assert_eq!(name(""), "hive");
    }
}
