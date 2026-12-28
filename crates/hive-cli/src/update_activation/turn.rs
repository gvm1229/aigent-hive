//! One program replacement at a time per install (OV170-363).
//!
//! `npm install -g` and the direct installer fail or leave a half-written program when two of
//! them work on the same folder. The next update waits here until the running one is finished and
//! then finds its work done. The lock is a lock of the operating system on [`LOCK`], so a killed
//! update frees it at once and no age or process number decides that.
//!
//! The files sit beside what is replaced, never inside it: in npm's global `node_modules` folder
//! (npm leaves names with a leading dot alone) or in `share/aigent-hive` of a direct install. So
//! every update of one install meets the same lock, whatever its user root, temporary folder or
//! version is, and no file under the user's `.hive` is touched before the handoff (contract U1).
//!
//! [`NOTE`] exists only while the program itself is replaced and names the process that does it.
//! The npm launcher (`packaging/npm/bin/hive.cjs`) reads it to tell a replacement that is under
//! way from a missing package. A note without a lock is what an update leaves that was killed in
//! that moment: the next one waits for the installer it started and installs the program again.
//!
//! This lock comes before every other lock of Hive (see `setup_lock.rs`): its holder starts the
//! new program, which takes those, and nobody who holds one of them asks for this one.
//!
//! A folder that cannot hold the lock never stops an update: it then runs without a turn.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs::{File, TryLockError};
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use hive_core::held_lock::{open_lock_file, open_shared_file, HeldLock};
use serde::{Deserialize, Serialize};

use super::{Language, INSTALL_TIMEOUT};
use crate::usage::{
    run_program, CommandOutput, CommandRunner, QualifiedExecutable, SensorError,
    SystemCommandRunner,
};

pub(super) const LOCK: &str = ".aigent-hive-update.lock";
const NOTE: &str = ".aigent-hive-update.json";
const NOTE_LIMIT: u64 = 4096;
/// Counted for each update waited for. One update stops itself after [`INSTALL_TIMEOUT`] for the
/// installer and once more for the new program, so only a stuck one is ever given up on.
const WAIT: Duration = Duration::from_secs(INSTALL_TIMEOUT.as_secs() * 2 + 120);
const POLL: Duration = Duration::from_millis(100);
/// How long a lock file that cannot be opened is tried again.
const TRANSIENT: Duration = Duration::from_secs(1);

#[derive(Deserialize, Serialize)]
struct Note {
    process_id: u32,
    /// Seconds; absent in the note of an older Hive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started: Option<u64>,
}

struct Lease {
    folder: Dir,
    /// Whether [`NOTE`] is this update's. The one of a killed update stays until the program was
    /// replaced again.
    noted: bool,
    file: HeldLock,
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Still locked here. Whoever locks the removed file afterwards sees that it is gone.
        if self.noted {
            let _ = self.folder.remove_file(NOTE);
        }
        let _ = self.folder.remove_file(LOCK);
    }
}

enum Refused {
    Busy,
    Unusable(String),
}

/// The turn of one `hive update` or program removal; dropping it lets the next one start.
pub(super) struct Turn {
    folder: Option<Dir>,
    language: Language,
    wait: Duration,
    lease: RefCell<Option<Lease>>,
    waited: Cell<bool>,
    interrupted: Cell<bool>,
}

impl Turn {
    /// `folder`: see `launcher::turn_folder`; without one there is nobody to wait for.
    pub(super) fn new(folder: Option<&Path>, language: Language) -> Self {
        Self {
            folder: folder.and_then(|path| {
                hive_core::dir_open::open_ambient_dir(path, cap_std::ambient_authority()).ok()
            }),
            language,
            wait: WAIT,
            lease: RefCell::new(None),
            waited: Cell::new(false),
            interrupted: Cell::new(false),
        }
    }

    #[cfg(test)]
    pub(super) fn none() -> Self {
        Self::new(None, Language::En)
    }

    #[cfg(test)]
    pub(super) fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// Another update ran while this one waited, so the program may already be the new one.
    pub(super) fn waited(&self) -> bool {
        self.waited.get()
    }

    /// An earlier update was killed while it replaced the program, which may be incomplete.
    pub(super) fn interrupted(&self) -> bool {
        self.interrupted.get()
    }

    /// The turn for a short step that can be left out. `false`: an update runs or was cut off.
    pub(super) fn try_take(&self) -> bool {
        let Some(folder) = &self.folder else {
            return true;
        };
        if self.lease.borrow().is_some() {
            return true;
        }
        match grab(folder) {
            Ok(lease) if !folder.exists(NOTE) => {
                *self.lease.borrow_mut() = Some(lease);
                true
            }
            _ => false,
        }
    }

    /// Waits for the update that runs and takes the turn. `true`: there was one to wait for.
    pub(super) fn take(&self) -> Result<bool, String> {
        let Some(folder) = &self.folder else {
            return Ok(false);
        };
        if self.lease.borrow().is_some() {
            return Ok(false);
        }
        let mut busy_since = Instant::now();
        let mut unusable_since = None;
        let mut running = None;
        let mut waited = false;
        let lease = loop {
            match grab(folder) {
                Ok(lease) => break lease,
                Err(Refused::Busy) => {
                    unusable_since = None;
                    let now = note(folder).map(|note| note.process_id);
                    if now.is_some() && now != running {
                        running = now;
                        busy_since = Instant::now();
                    }
                    if busy_since.elapsed() >= self.wait {
                        return Err(self.gave_up(running));
                    }
                    if !std::mem::replace(&mut waited, true) {
                        self.tell(running);
                    }
                }
                Err(Refused::Unusable(reason)) => {
                    if unusable_since.get_or_insert_with(Instant::now).elapsed() >= TRANSIENT {
                        super::pre_handoff_notice(
                            "updates of this install cannot be put in order",
                            &reason,
                        );
                        return Ok(waited);
                    }
                }
            }
            thread::sleep(POLL.min(self.wait));
        };
        if folder.exists(NOTE) {
            self.interrupted.set(true);
            if let Some(ended) = note(folder) {
                waited |= self.wait_for_installer(&ended);
            }
        }
        if waited {
            self.waited.set(true);
        }
        *self.lease.borrow_mut() = Some(lease);
        Ok(waited)
    }

    /// The program is replaced from now on, until the result is dropped or the turn ends.
    pub(super) fn replacing(&self) -> Replacing<'_> {
        if let (Some(folder), Some(lease)) = (&self.folder, self.lease.borrow_mut().as_mut()) {
            lease.noted = write_note(folder).is_ok();
        }
        Replacing(self)
    }

    /// Lets the next update start, for example while a person reads a question.
    pub(super) fn release(&self) {
        drop(self.lease.borrow_mut().take());
    }

    /// What the installer program gets as its input. On Linux and macOS it is the empty lock
    /// file: reading it gives nothing, and the installer then keeps the lock for as long as it
    /// runs, also after this update was killed. A normal end unlocks it for every copy.
    pub(super) fn installer_input(&self) -> Option<File> {
        if cfg!(windows) {
            return None;
        }
        self.lease.borrow().as_ref()?.file.try_clone().ok()
    }

    /// Windows gives a lock to one process only, so an installer that outlives its killed update
    /// is looked up by its parent. `true`: there was one.
    fn wait_for_installer(&self, ended: &Note) -> bool {
        if !cfg!(windows) || !has_running_child(ended) {
            return false;
        }
        self.tell(None);
        let started = Instant::now();
        while started.elapsed() < INSTALL_TIMEOUT.min(self.wait) && has_running_child(ended) {
            thread::sleep(Duration::from_millis(500));
        }
        true
    }

    fn tell(&self, process: Option<u32>) {
        match self.language {
            Language::Ko => errln!(
                "Aigent Hive: 다른 `hive update`{}가 이 프로그램을 갱신하는 중이라 끝나기를 기다리는 중",
                process.map_or_else(String::new, |id| format!("(프로세스 {id})"))
            ),
            Language::En => errln!(
                "Aigent Hive: waiting for another `hive update`{} that is updating this program",
                process.map_or_else(String::new, |id| format!(" (process {id})"))
            ),
        }
    }

    fn gave_up(&self, process: Option<u32>) -> String {
        let minutes = self.wait.as_secs() / 60;
        match self.language {
            Language::Ko => format!(
                "다른 `hive update`{}가 {minutes}분이 지나도 끝나지 않았습니다. 이 명령은 아무것도 바꾸지 않았습니다. 그 갱신이 끝난 뒤 다시 실행하세요",
                process.map_or_else(String::new, |id| format!("(프로세스 {id})"))
            ),
            Language::En => format!(
                "another `hive update`{} did not finish within {minutes} minutes; this command changed nothing. Run it again after that update ends",
                process.map_or_else(String::new, |id| format!(" (process {id})"))
            ),
        }
    }
}

/// See [`Turn::replacing`].
#[must_use]
pub(super) struct Replacing<'a>(&'a Turn);

impl Drop for Replacing<'_> {
    fn drop(&mut self) {
        if let Some(lease) = self.0.lease.borrow_mut().as_mut() {
            if std::mem::take(&mut lease.noted) {
                let _ = lease.folder.remove_file(NOTE);
            }
        }
    }
}

/// Starts the install owner's program with [`Turn::installer_input`].
pub(super) struct InstallRunner<'a>(pub(super) &'a Turn);

impl CommandRunner for InstallRunner<'_> {
    fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
        SystemCommandRunner.qualify(program)
    }

    fn run(
        &self,
        program: &QualifiedExecutable,
        arguments: &[&str],
        timeout: Duration,
        output_limit: usize,
    ) -> Result<CommandOutput, SensorError> {
        let input = self
            .0
            .installer_input()
            .map_or_else(Stdio::null, Stdio::from);
        run_program(program, arguments, timeout, output_limit, input)
    }
}

type FileId = (u64, u64);

fn open(folder: &Dir) -> Result<(File, FileId), Refused> {
    let unusable = |error: std::io::Error| Refused::Unusable(error.to_string());
    let file = open_lock_file(folder, OsStr::new(LOCK)).map_err(unusable)?;
    let id = file_id(&file).map_err(unusable)?;
    Ok((file, id))
}

fn file_id(file: &File) -> std::io::Result<FileId> {
    let metadata = cap_std::fs::File::from_std(file.try_clone()?).metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

fn grab(folder: &Dir) -> Result<Lease, Refused> {
    let (file, id) = open(folder)?;
    let file = match HeldLock::try_exclusive(file) {
        Ok(file) => file,
        Err(TryLockError::WouldBlock) => return Err(Refused::Busy),
        Err(TryLockError::Error(error)) => return Err(Refused::Unusable(error.to_string())),
    };
    // The last holder removes the file; a lock on the removed file is no lock.
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let current = folder
        .open_with(LOCK, &options)
        .and_then(|file| file_id(&file.into_std()));
    if !current.is_ok_and(|current| current == id) {
        return Err(Refused::Unusable("the lock file was replaced".into()));
    }
    Ok(Lease {
        folder: folder
            .try_clone()
            .map_err(|error| Refused::Unusable(error.to_string()))?,
        noted: false,
        file,
    })
}

fn note(folder: &Dir) -> Option<Note> {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut bytes = Vec::new();
    folder
        .open_with(NOTE, &options)
        .ok()?
        .take(NOTE_LIMIT)
        .read_to_end(&mut bytes)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_note(folder: &Dir) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .truncate(true)
        .follow(FollowSymlinks::No);
    let note = Note {
        process_id: std::process::id(),
        started: own_start(),
    };
    open_shared_file(folder, Path::new(NOTE), &options)?.write_all(&serde_json::to_vec(&note)?)
}

/// When this process started, in seconds, as [`running`] reports it.
fn own_start() -> Option<u64> {
    let found = running().into_iter().find(Running::is_own);
    found.map(|process| process.started)
}

struct Running {
    id: u32,
    parent: Option<u32>,
    started: u64,
}

impl Running {
    fn is_own(&self) -> bool {
        self.id == std::process::id()
    }
}

/// Every process. A list without this one was not read, so it is read again a few times.
fn running() -> Vec<Running> {
    let mut processes = read_processes();
    for _ in 0..3 {
        if processes.iter().any(Running::is_own) {
            break;
        }
        thread::sleep(POLL);
        processes = read_processes();
    }
    processes
}

fn read_processes() -> Vec<Running> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let processes = system.processes().values();
    let processes = processes.map(|process| Running {
        id: process.pid().as_u32(),
        parent: process.parent().map(sysinfo::Pid::as_u32),
        started: process.start_time(),
    });
    processes.collect()
}

/// Whether a program that the update `ended` started still runs. Windows lists an ended process for
/// a moment longer and gives its number to a new one soon; the start time tells them apart.
fn runs_child_of(ended: &Note, processes: &[Running]) -> bool {
    let holder = processes
        .iter()
        .find(|process| process.id == ended.process_id);
    let holder = holder.filter(|holder| ended.started != Some(holder.started));
    processes.iter().any(|process| {
        // What the new holder of the number started began after it.
        process.parent == Some(ended.process_id)
            && holder.is_none_or(|holder| process.started <= holder.started)
    })
}

fn has_running_child(ended: &Note) -> bool {
    runs_child_of(ended, &running())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::{tempdir, TempDir};

    const CHILD: &str = "HIVE_TEST_UPDATE_TURN";
    const INSTALLER: &str = "HIVE_TEST_UPDATE_INSTALLER";

    fn turn(folder: &TempDir, wait: Duration) -> Turn {
        Turn::new(Some(folder.path()), Language::En).with_wait(wait)
    }

    fn noted(turn: &Turn) -> Option<u32> {
        note(turn.folder.as_ref().unwrap()).map(|note| note.process_id)
    }

    #[test]
    fn an_installer_is_found_although_its_update_ended_or_the_number_is_used_again() {
        let process = |id, parent, started| Running {
            id,
            parent: Some(parent),
            started,
        };
        let ended = |started| Note {
            process_id: 7,
            started,
        };
        let installer = process(20, 7, 101);
        let runs = |started, others: Vec<Running>| {
            let mut processes = vec![process(1, 0, 1)];
            processes.extend(others);
            runs_child_of(&ended(started), &processes)
        };
        assert!(!runs(Some(100), vec![]));
        for started in [Some(100), None] {
            assert!(runs(started, vec![process(20, 7, 101)]));
            // Another program has the number now; its own child is no installer.
            assert!(runs(started, vec![process(7, 1, 150), process(20, 7, 101)]));
            assert!(!runs(
                started,
                vec![process(7, 1, 150), process(21, 7, 160)]
            ));
        }
        // Windows still lists the update that was just ended.
        assert!(runs(Some(100), vec![process(7, 1, 100), installer]));
    }

    #[test]
    fn a_note_says_when_its_update_started_and_an_older_one_is_read() {
        let folder = tempdir().unwrap();
        let turn = turn(&folder, WAIT);
        turn.take().unwrap();
        let replacing = turn.replacing();
        let started = note(turn.folder.as_ref().unwrap()).unwrap().started;
        assert!(started.is_some_and(|started| started > 0));
        std::fs::write(folder.path().join(NOTE), "{\"process_id\":7}").unwrap();
        let older = note(turn.folder.as_ref().unwrap()).unwrap();
        assert_eq!((older.process_id, older.started), (7, None));
        drop(replacing);
    }

    #[test]
    fn updates_take_turns_and_leave_nothing_behind() {
        let folder = tempdir().unwrap();
        let inside = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..5 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        let turn = turn(&folder, Duration::from_mins(1));
                        turn.take().unwrap();
                        let replacing = turn.replacing();
                        assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0);
                        assert_eq!(noted(&turn), Some(std::process::id()));
                        assert!(!turn.interrupted(), "every update before it ended normally");
                        thread::sleep(Duration::from_millis(1));
                        drop(replacing);
                        assert_eq!(noted(&turn), None);
                        inside.fetch_sub(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_waiting_update_is_told_and_a_stuck_one_is_given_up_on() {
        let folder = tempdir().unwrap();
        let first = turn(&folder, WAIT);
        assert_eq!(first.take(), Ok(false));
        assert_eq!(first.take(), Ok(false), "the turn is kept");
        let replacing = first.replacing();
        let second = turn(&folder, Duration::from_millis(200));
        assert!(!second.try_take());
        let reason = second.take().unwrap_err();
        assert!(reason.contains("changed nothing"), "{reason}");
        assert!(
            reason.contains(&format!("process {}", std::process::id())),
            "{reason}"
        );
        drop(replacing);
        first.release();
        assert!(second.try_take());
        second.release();
        assert!(!second.waited());
        first.take().unwrap();
        thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                let next = turn(&folder, WAIT);
                (next.take(), next.waited())
            });
            thread::sleep(Duration::from_millis(300));
            first.release();
            assert_eq!(waiting.join().unwrap(), (Ok(true), true));
        });
    }

    #[test]
    fn a_folder_without_the_lock_never_stops_an_update() {
        let folder = tempdir().unwrap();
        let missing = Turn::new(Some(&folder.path().join("missing")), Language::En);
        assert!(missing.try_take());
        assert_eq!(missing.take(), Ok(false));
        std::fs::create_dir(folder.path().join(LOCK)).unwrap();
        assert_eq!(turn(&folder, WAIT).take(), Ok(false));
    }

    /// Does something only as the child of the next test: takes the turn until it is killed and
    /// starts an "installer" that lives longer.
    #[test]
    fn child_takes_the_turn() {
        let Some(folder) = std::env::var_os(CHILD) else {
            return;
        };
        let folder = Path::new(&folder);
        let turn = Turn::new(Some(folder), Language::En);
        turn.take().unwrap();
        let _replacing = turn.replacing();
        let mut installer = Command::new(std::env::current_exe().unwrap())
            .arg("child_installs_until_told")
            .env(INSTALLER, folder)
            .stdin(turn.installer_input().map_or_else(Stdio::null, Stdio::from))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::fs::write(folder.join("ready"), "").unwrap();
        thread::sleep(Duration::from_mins(2));
        installer.wait().unwrap();
    }

    /// The "installer" of the test above: it ends when the test says so, not after a fixed time, so
    /// a busy computer cannot end it too early.
    #[test]
    fn child_installs_until_told() {
        let Some(folder) = std::env::var_os(INSTALLER) else {
            return;
        };
        let told = Path::new(&folder).join("installed");
        let started = Instant::now();
        while !told.exists() && started.elapsed() < Duration::from_mins(2) {
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn killed_update(folder: &TempDir) -> Child {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("child_takes_the_turn")
            .env(CHILD, folder.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let started = Instant::now();
        while !folder.path().join("ready").exists() {
            assert!(started.elapsed() < Duration::from_mins(1), "never ready");
            thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child
    }

    #[test]
    fn a_killed_update_blocks_nobody_once_its_installer_ended() {
        let folder = tempdir().unwrap();
        let mut child = killed_update(&folder);
        child.wait().unwrap();
        let started = Instant::now();
        let next = turn(&folder, WAIT);
        assert!(!next.try_take(), "the installer still runs or was cut off");
        let told = folder.path().join("installed");
        let installer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            std::fs::write(told, "").unwrap();
        });
        assert_eq!(next.take(), Ok(true), "the installer was waited for");
        installer.join().unwrap();
        assert!(next.interrupted());
        assert!(
            started.elapsed() > Duration::from_secs(1),
            "the installer had more to do"
        );
        assert!(started.elapsed() < Duration::from_mins(1));
        // Whoever asks before the program was replaced again learns the same.
        next.release();
        let after = turn(&folder, WAIT);
        assert_eq!(after.take(), Ok(false));
        assert!(after.interrupted());
        drop(after.replacing());
        after.release();
        let last = turn(&folder, WAIT);
        assert_eq!(last.take(), Ok(false));
        assert!(!last.interrupted(), "the note was cleared");
    }
}
