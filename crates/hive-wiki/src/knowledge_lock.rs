//! Kernel-backed exclusion with conservative compatibility for predecessor marker locks.
use super::{
    capability_parent, capability_temp_name, WikiError, FOREIGN_LOCK_MESSAGE, LOCK_RELATIVE,
    LOCK_TIMEOUT, LOCK_TIMEOUT_MESSAGE, SHARED_OPERATION_LOCK_RELATIVE,
};
use crate::store::SetAsideIndexFile;
use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use std::{
    cell::{Cell, RefCell},
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod old_owner;
#[cfg(feature = "test-programs")]
pub use old_owner::list_other_programs;
use old_owner::Owner;
pub use old_owner::{know_own_monitor, OwnMonitor};

const MARKER: &[u8] = b"schema_version=2\n";
/// Markers whose owner holds no kernel lock and names no process: earlier Hive versions, and the
/// project index rebuild of an update. [`old_owner`] looks for the owner among the programs.
const LEGACY: [&[u8]; 2] = [b"schema_version=1\n", b"update-index-rebuild\n"];
/// How long the marker of one write stays when the running programs do not tell whether its owner
/// is gone. The published 0.10.1 held it for 6 s with 5,000 pages and an index of 203 MB; no
/// version accepts one over 256 MB (OV170-378).
const OLD_WRITE_LIMIT: Duration = Duration::from_mins(1);
/// The same for the outer lock around a whole mutation, which 0.10.1 held for 53 s there. No
/// update takes this lock.
const OLD_OPERATION_LIMIT: Duration = Duration::from_mins(10);
/// How much longer than usual a command waits for such a marker.
const OLD_WAIT: Duration = OLD_WRITE_LIMIT;
/// Even an older marker is watched this long first: a computer that just woke up lets an owner
/// that slept with it finish.
const OLD_SETTLE: Duration = Duration::from_secs(3);
/// Listing the programs costs far more than reading the marker.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// A shorter wait is not worth a message.
const TELL_AFTER: Duration = Duration::from_secs(1);
/// An earlier version created its marker before writing it; an empty one older than this has
/// no writer left.
const EMPTY_MARKER_GRACE: Duration = Duration::from_secs(1);

thread_local! {
    /// Taken by the command that reports it; one command runs on one thread.
    static SET_ASIDE: RefCell<Vec<SetAsideIndexFile>> = const { RefCell::new(Vec::new()) };
    /// This command already waited in vain for a running earlier Hive, so its next steps do not
    /// wait as long again.
    static GAVE_UP: Cell<bool> = const { Cell::new(false) };
}

static TELL_WAIT: OnceLock<fn(Duration)> = OnceLock::new();

/// Let this process wait until the marker of an earlier Hive is free, instead of failing after
/// the usual few seconds. `tell` gets the longest wait once it begins. Hooks must not call this:
/// their host stops them first.
pub fn wait_for_earlier_hive(tell: fn(Duration)) {
    let _ = TELL_WAIT.set(tell);
}

/// Leftover lock files this thread moved aside since the last call.
#[must_use]
pub fn take_set_aside_locks() -> Vec<SetAsideIndexFile> {
    SET_ASIDE.with(RefCell::take)
}

/// What decides how long one attempt waits. Tests replace the times and the program list.
struct Rules<'a> {
    /// For a lock that another current Hive holds.
    timeout: Duration,
    /// The age at which a marker without a known owner is a leftover.
    limit: Duration,
    /// [`OLD_WAIT`] and [`OLD_SETTLE`].
    wait: Duration,
    settle: Duration,
    look: &'a dyn Fn(Option<SystemTime>) -> Owner,
    /// Set when this command waits for the marker of an earlier Hive to become free.
    tell: Option<fn(Duration)>,
}

impl Rules<'static> {
    fn product(limit: Duration) -> Self {
        Self {
            timeout: LOCK_TIMEOUT,
            limit,
            wait: OLD_WAIT,
            settle: OLD_SETTLE,
            look: &old_owner::look,
            tell: TELL_WAIT.get().copied(),
        }
    }
}

/// One marker file as it was read. A later one differs even when it reuses the file number.
#[derive(Eq, PartialEq)]
struct Marker {
    identity: (u64, u64),
    modified: Option<SystemTime>,
    bytes: Vec<u8>,
}

impl Marker {
    /// How long ago it was written; `None` for a time in the future or one that cannot be read.
    fn age(&self) -> Option<Duration> {
        self.modified?.elapsed().ok()
    }
}

/// A marker of an earlier Hive, watched on this process's own clock.
struct Watch {
    marker: Marker,
    since: Instant,
    looked: Option<Instant>,
    owner: Owner,
}

impl Watch {
    fn new(marker: Marker) -> Self {
        Self {
            marker,
            since: Instant::now(),
            looked: None,
            owner: Owner::Unknown,
        }
    }

    /// Whether its owner is gone: proven by the running programs, or, when they do not tell,
    /// because it is older than any write of such a version. A running owner keeps it.
    fn leftover(&mut self, rules: &Rules) -> bool {
        if self
            .looked
            .is_some_and(|looked| looked.elapsed() < LOOK_EVERY)
        {
            return false;
        }
        self.owner = (rules.look)(self.marker.modified);
        self.looked = Some(Instant::now());
        match self.owner {
            Owner::Gone => true,
            Owner::Running(_) => false,
            Owner::Unknown => self.remaining(rules).is_zero(),
        }
    }

    /// How long until an unknown owner counts as gone. A marker whose time is no use is watched
    /// for the whole wait instead.
    fn remaining(&self, rules: &Rules) -> Duration {
        let watched = self.since.elapsed();
        self.marker
            .age()
            .map_or(rules.wait.saturating_sub(watched), |age| {
                rules
                    .limit
                    .saturating_sub(age)
                    .max(rules.settle.saturating_sub(watched))
            })
    }

    fn reason(&self, rules: &Rules) -> String {
        if let Owner::Running(process) = self.owner {
            return format!(
                "process {process} is an earlier Hive that still runs and may be writing knowledge; run this command again after it ends"
            );
        }
        let remaining = self.remaining(rules);
        if remaining.is_zero() {
            return "another program still holds the lock file an earlier Hive left".to_owned();
        }
        if self.marker.age().is_none() {
            return "an earlier Hive left it; run `hive knowledge subjects list`, which waits until the lock is free".to_owned();
        }
        // The shown minute has passed the moment the marker becomes free.
        let free = SystemTime::now()
            .checked_add(remaining)
            .and_then(|free| free.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |free| free.as_secs() + 59);
        let offset = hive_core::workspace::local_offset_minutes();
        format!(
            "an earlier Hive left it; run this command again at {}{}",
            hive_core::workspace::local_minute_at(free, offset.unwrap_or(0)),
            if offset.is_some() { "" } else { " (UTC)" }
        )
    }
}

enum Attempt {
    Held(CapabilityKnowledgeLock),
    /// A marker of an earlier version, which may still run.
    Old(Marker),
    Busy,
}

pub(super) struct CapabilityKnowledgeLock {
    parent: Dir,
    name: OsString,
    identity: (u64, u64),
    lease: File,
}

impl CapabilityKnowledgeLock {
    pub(super) fn acquire(root: &Dir) -> Result<Self, WikiError> {
        Self::acquire_at(
            root,
            Path::new(LOCK_RELATIVE),
            &Rules::product(OLD_WRITE_LIMIT),
        )
    }

    pub(super) fn acquire_shared_operation(root: &Dir) -> Result<Self, WikiError> {
        Self::acquire_at(
            root,
            Path::new(SHARED_OPERATION_LOCK_RELATIVE),
            &Rules::product(OLD_OPERATION_LIMIT),
        )
    }

    fn acquire_at(root: &Dir, relative: &Path, rules: &Rules) -> Result<Self, WikiError> {
        let started = Instant::now();
        // The last marker of an earlier Hive, and since when something else is in its place.
        let mut watch: Option<Watch> = None;
        let mut busy: Option<Instant> = None;
        let tell = rules.tell.filter(|_| !GAVE_UP.with(Cell::get));
        let longest = rules.timeout + tell.map_or(Duration::ZERO, |_| rules.wait);
        let mut told = false;
        loop {
            match Self::attempt(root, relative, started.elapsed())? {
                Attempt::Held(lock) => return Ok(lock),
                Attempt::Old(marker) => {
                    busy = None;
                    if watch.as_ref().is_none_or(|watch| watch.marker != marker) {
                        watch = Some(Watch::new(marker));
                    }
                }
                Attempt::Busy => {
                    busy.get_or_insert_with(Instant::now);
                }
            }
            if let (Some(watch), None) = (&mut watch, busy) {
                if watch.leftover(rules) {
                    set_aside(root, relative, &watch.marker)?;
                }
                if let Some(tell) = tell.filter(|_| !told && started.elapsed() >= TELL_AFTER) {
                    told = true;
                    tell(longest.saturating_sub(started.elapsed()));
                }
            }
            if busy.is_some_and(|since| since.elapsed() >= rules.timeout)
                || started.elapsed() >= longest
            {
                let reason = watch.filter(|_| busy.is_none()).map_or_else(
                    || "another Hive command still holds it".to_owned(),
                    |watch| watch.reason(rules),
                );
                if tell.is_some() && busy.is_none() {
                    GAVE_UP.with(|gave_up| gave_up.set(true));
                }
                return Err(WikiError::Conflict(format!(
                    "{LOCK_TIMEOUT_MESSAGE}; {reason}"
                )));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn attempt(root: &Dir, relative: &Path, waited: Duration) -> Result<Attempt, WikiError> {
        let (parent, name) = capability_parent(root, relative, true)?
            .ok_or_else(|| WikiError::Io("knowledge lock parent disappeared".into()))?;
        let foreign = || WikiError::Conflict(FOREIGN_LOCK_MESSAGE.to_owned());
        // A link or folder here is refused before anything opens it.
        if parent
            .symlink_metadata(&name)
            .is_ok_and(|metadata| !metadata.is_file())
        {
            return Err(foreign());
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).follow(FollowSymlinks::No);
        let mut opened = match parent.open_with(&name, &options) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self::publish(parent, name)?.map_or(Attempt::Busy, Attempt::Held))
            }
            Err(error) if busy(&error) => return Ok(Attempt::Busy),
            Err(error) => return Err(failure(&error)),
        };
        let metadata = opened.metadata().map_err(|error| failure(&error))?;
        if !metadata.is_file() {
            return Err(foreign());
        }
        let mut bytes = Vec::new();
        match Read::by_ref(&mut opened).take(65).read_to_end(&mut bytes) {
            Ok(_) => {}
            Err(error) if busy(&error) => return Ok(Attempt::Busy),
            Err(error) => return Err(failure(&error)),
        }
        let identity = (metadata.dev(), metadata.ino());
        if bytes != MARKER {
            let marker = Marker {
                identity,
                modified: metadata
                    .modified()
                    .ok()
                    .map(cap_std::time::SystemTime::into_std),
                bytes,
            };
            if LEGACY.contains(&marker.bytes.as_slice()) {
                return Ok(Attempt::Old(marker));
            }
            if !marker.bytes.is_empty() || waited >= EMPTY_MARKER_GRACE {
                // Bytes no Hive version writes (OV170-300).
                drop(opened);
                set_aside(root, relative, &marker)?;
            }
            return Ok(Attempt::Busy);
        }
        let mut lease = opened.into_std();
        if !try_lock(&lease)? {
            return Ok(Attempt::Busy);
        }
        if !current_identity(&parent, &name, identity)? {
            return Ok(Attempt::Busy);
        }
        if !marker_matches(&mut lease)? {
            return Err(WikiError::Conflict(
                "knowledge lock marker changed; preserved".into(),
            ));
        }
        Ok(Attempt::Held(Self {
            parent,
            name,
            identity,
            lease,
        }))
    }

    fn publish(parent: Dir, name: OsString) -> Result<Option<Self>, WikiError> {
        let temporary = capability_temp_name("hive-knowledge-lock");
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        let opened = match parent.open_with(&temporary, &options) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound || busy(&error) => {
                return Ok(None)
            }
            Err(error) => return Err(failure(&error)),
        };
        let metadata = opened.metadata().map_err(|error| failure(&error))?;
        let identity = (metadata.dev(), metadata.ino());
        let mut lease = opened.into_std();
        let prepared = (|| {
            if !try_lock(&lease)? {
                return Ok(false);
            }
            lease
                .write_all(MARKER)
                .and_then(|()| lease.sync_all())
                .map_err(|error| failure(&error))?;
            match parent.hard_link(&temporary, &parent, &name) {
                Ok(()) => Ok(true),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists || busy(&error) => {
                    Ok(false)
                }
                Err(error) => Err(failure(&error)),
            }
        })();
        let _ = parent.remove_file(&temporary);
        match prepared {
            Ok(true) => Ok(Some(Self {
                parent,
                name,
                identity,
                lease,
            })),
            Ok(false) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Move a marker without an owner to quarantine, if it is still the one that was judged. A process
/// that holds the kernel lock is alive, so only a free file moves.
fn set_aside(root: &Dir, relative: &Path, marker: &Marker) -> Result<(), WikiError> {
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(());
    };
    let mut options = OpenOptions::new();
    options.read(true).write(true).follow(FollowSymlinks::No);
    let opened = match parent.open_with(&name, &options) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound || busy(&error) => return Ok(()),
        Err(error) => return Err(failure(&error)),
    };
    let metadata = opened.metadata().map_err(|error| failure(&error))?;
    let same = (metadata.dev(), metadata.ino()) == marker.identity
        && metadata
            .modified()
            .ok()
            .map(cap_std::time::SystemTime::into_std)
            == marker.modified;
    let mut lease = opened.into_std();
    if same
        && try_lock(&lease)?
        && current_identity(&parent, &name, marker.identity)?
        && marker_bytes(&mut lease)? == marker.bytes
    {
        if let Some(moved) = crate::store::index_repair::quarantine(root, relative)? {
            SET_ASIDE.with(|slot| slot.borrow_mut().push(moved));
        }
    }
    Ok(())
}

fn current_identity(parent: &Dir, name: &OsStr, identity: (u64, u64)) -> Result<bool, WikiError> {
    match parent.symlink_metadata(name) {
        Ok(metadata) => Ok(metadata.is_file()
            && !metadata.file_type().is_symlink()
            && (metadata.dev(), metadata.ino()) == identity),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failure(&error)),
    }
}

fn marker_matches(file: &mut File) -> Result<bool, WikiError> {
    Ok(marker_bytes(file)? == MARKER)
}

/// The first 65 bytes, one more than any marker this or an earlier version writes.
fn marker_bytes(file: &mut File) -> Result<Vec<u8>, WikiError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| failure(&error))?;
    let mut bytes = Vec::new();
    file.take(65)
        .read_to_end(&mut bytes)
        .map_err(|error| failure(&error))?;
    Ok(bytes)
}

fn try_lock(file: &File) -> Result<bool, WikiError> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error)) => Err(failure(&error)),
    }
}

fn busy(error: &io::Error) -> bool {
    // Windows reports access denied (5) while a released lock file is still delete-pending;
    // retry within the timeout like a sharing (32) or lock (33) violation.
    error.kind() == io::ErrorKind::WouldBlock
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33)))
}

fn failure(error: &io::Error) -> WikiError {
    WikiError::Io(format!(
        "cannot acquire canonical knowledge integration lock: {error}"
    ))
}

impl Drop for CapabilityKnowledgeLock {
    fn drop(&mut self) {
        if current_identity(&self.parent, &self.name, self.identity).unwrap_or(false)
            && marker_matches(&mut self.lease).unwrap_or(false)
        {
            // Remove only while the lease is still held. Waiters verify the path identity again.
            let _ = self.parent.remove_file(&self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cap_std::ambient_authority;

    #[test]
    fn kernel_lock_excludes_another_writer_and_a_released_marker_can_be_reused() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap();
        let held = CapabilityKnowledgeLock::acquire(&dir).unwrap();
        assert!(acquire(&dir, &rules(&|_| Owner::Gone, Duration::ZERO)).is_err());
        drop(held);
        std::fs::write(root.path().join(LOCK_RELATIVE), MARKER).unwrap();
        drop(CapabilityKnowledgeLock::acquire(&dir).unwrap());
    }

    const MINUTE: Duration = Duration::from_mins(1);

    /// The product's times with a program list that always gives `owner`.
    fn rules(look: &dyn Fn(Option<SystemTime>) -> Owner, timeout: Duration) -> Rules<'_> {
        Rules {
            timeout,
            limit: OLD_WRITE_LIMIT,
            wait: OLD_WAIT,
            settle: Duration::ZERO,
            look,
            tell: None,
        }
    }

    fn acquire(dir: &Dir, rules: &Rules) -> Result<CapabilityKnowledgeLock, WikiError> {
        CapabilityKnowledgeLock::acquire_at(dir, Path::new(LOCK_RELATIVE), rules)
    }

    fn store() -> (tempfile::TempDir, Dir) {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap();
        std::fs::create_dir_all(root.path().join(".hive/index")).unwrap();
        (root, dir)
    }

    /// A marker last written at `time`.
    fn leave_marker(root: &Path, bytes: &[u8], time: SystemTime) {
        let path = root.join(LOCK_RELATIVE);
        std::fs::write(&path, bytes).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn ago(age: Duration) -> SystemTime {
        SystemTime::now() - age
    }

    fn refusal(result: Result<CapabilityKnowledgeLock, WikiError>) -> String {
        let Err(error) = result else {
            panic!("the lock was taken from an earlier Hive");
        };
        assert!(error.is_lock_timeout());
        error.to_string()
    }

    fn marker(root: &Path) -> Vec<u8> {
        std::fs::read(root.join(LOCK_RELATIVE)).unwrap()
    }

    #[test]
    fn a_marker_whose_owner_is_gone_moves_aside_at_once_and_is_reported() {
        let future = SystemTime::now() + Duration::from_hours(48);
        for time in [SystemTime::now(), ago(Duration::from_hours(5)), future] {
            for bytes in LEGACY {
                let (root, dir) = store();
                leave_marker(root.path(), bytes, time);
                let started = Instant::now();
                drop(acquire(&dir, &rules(&|_| Owner::Gone, LOCK_TIMEOUT)).unwrap());
                assert!(started.elapsed() < Duration::from_secs(2));
                let moved = take_set_aside_locks();
                assert_eq!(moved.len(), 1);
                assert_eq!(moved[0].path, LOCK_RELATIVE);
                assert_eq!(
                    std::fs::read(root.path().join(&moved[0].moved_to)).unwrap(),
                    bytes
                );
                assert_eq!(take_set_aside_locks(), []);
            }
        }
    }

    #[test]
    fn a_running_earlier_hive_keeps_its_marker_whatever_its_age() {
        for age in [Duration::ZERO, MINUTE * 2, Duration::from_hours(30)] {
            for bytes in LEGACY {
                let (root, dir) = store();
                leave_marker(root.path(), bytes, ago(age));
                let mut rules = rules(&|_| Owner::Running(4_321), Duration::from_millis(20));
                // Neither the limit nor the longer wait of an update overtakes it.
                rules.limit = Duration::from_millis(200);
                rules.wait = Duration::from_millis(400);
                rules.tell = Some(|_| {});
                GAVE_UP.with(|gave_up| gave_up.set(false));
                let started = Instant::now();
                let message = refusal(acquire(&dir, &rules));
                assert!(started.elapsed() >= rules.wait);
                // The next step of the same command fails after the usual time.
                let started = Instant::now();
                refusal(acquire(&dir, &rules));
                assert!(started.elapsed() < rules.wait);
                assert!(message.contains("process 4321"), "{message}");
                assert_eq!(marker(root.path()), bytes);
                assert!(!root.path().join(".hive/quarantine").exists());
            }
        }
    }

    #[test]
    fn a_slow_earlier_hive_finishes_and_the_waiting_command_goes_on() {
        let (root, dir) = store();
        leave_marker(root.path(), LEGACY[0], SystemTime::now());
        let path = root.path().join(LOCK_RELATIVE);
        let owner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            assert_eq!(std::fs::read(&path).unwrap(), LEGACY[0]);
            std::fs::remove_file(path).unwrap();
        });
        let look = |_| Owner::Running(4_321);
        let mut rules = rules(&look, Duration::from_millis(100));
        rules.tell = Some(|_| {});
        drop(acquire(&dir, &rules).unwrap());
        owner.join().unwrap();
        assert_eq!(take_set_aside_locks(), []);
    }

    #[test]
    fn an_unknown_owner_keeps_its_marker_for_the_longest_write_and_the_message_names_the_time() {
        let look = |_| Owner::Unknown;
        let (root, dir) = store();
        leave_marker(root.path(), LEGACY[0], ago(Duration::from_secs(50)));
        let message = refusal(acquire(&dir, &rules(&look, Duration::ZERO)));
        assert!(
            message.contains("run this command again at 20"),
            "{message}"
        );
        assert_eq!(marker(root.path()), LEGACY[0]);
        leave_marker(root.path(), LEGACY[0], ago(MINUTE));
        drop(acquire(&dir, &rules(&look, LOCK_TIMEOUT)).unwrap());
        assert_eq!(take_set_aside_locks().len(), 1);
    }

    #[test]
    fn an_old_marker_is_watched_before_it_moves_aside() {
        let look = |_| Owner::Unknown;
        let (root, dir) = store();
        leave_marker(root.path(), LEGACY[0], ago(Duration::from_hours(9)));
        let mut rules = rules(&look, LOCK_TIMEOUT);
        rules.settle = Duration::from_millis(600);
        let started = Instant::now();
        drop(acquire(&dir, &rules).unwrap());
        assert!(started.elapsed() >= rules.settle);
        assert_eq!(take_set_aside_locks().len(), 1);
    }

    #[test]
    fn a_marker_from_the_future_is_free_after_it_was_watched_for_the_limit() {
        let look = |_| Owner::Unknown;
        let (root, dir) = store();
        let future = SystemTime::now() + Duration::from_hours(48);
        leave_marker(root.path(), LEGACY[0], future);
        let message = refusal(acquire(&dir, &rules(&look, Duration::ZERO)));
        assert!(message.contains("which waits until"), "{message}");
        assert_eq!(marker(root.path()), LEGACY[0]);
        // Longer than `LOOK_EVERY`, as in the product: a slow computer looks just before the end
        // of the wait and must still get its next look.
        let mut rules = rules(&look, LOCK_TIMEOUT);
        rules.wait = Duration::from_millis(500);
        rules.tell = Some(|_| {});
        let started = Instant::now();
        drop(acquire(&dir, &rules).unwrap());
        assert!(started.elapsed() >= rules.wait);
        assert_eq!(take_set_aside_locks().len(), 1);
        // A time the system does not give at all is treated the same.
        let unreadable = Watch::new(Marker {
            identity: (0, 0),
            modified: None,
            bytes: LEGACY[0].to_vec(),
        });
        assert!(unreadable.remaining(&rules) > Duration::from_millis(400));
    }

    #[test]
    fn a_marker_replaced_during_the_look_belongs_to_its_new_owner() {
        let (root, dir) = store();
        leave_marker(root.path(), LEGACY[0], ago(MINUTE));
        let looks = std::cell::Cell::new(0);
        let look = |_| {
            looks.set(looks.get() + 1);
            if looks.get() == 1 {
                std::fs::remove_file(root.path().join(LOCK_RELATIVE)).unwrap();
                leave_marker(root.path(), LEGACY[0], SystemTime::now());
                return Owner::Gone;
            }
            Owner::Running(4_321)
        };
        refusal(acquire(&dir, &rules(&look, Duration::from_millis(50))));
        assert_eq!(marker(root.path()), LEGACY[0]);
        assert_eq!(take_set_aside_locks(), []);
    }

    #[test]
    fn an_old_marker_stays_while_a_live_process_holds_its_kernel_lock() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap();
        std::fs::create_dir_all(root.path().join(".hive/index")).unwrap();
        leave_marker(root.path(), LEGACY[0], ago(Duration::from_hours(5)));
        let owner = File::options()
            .read(true)
            .write(true)
            .open(root.path().join(LOCK_RELATIVE))
            .unwrap();
        owner.lock().unwrap();
        for owner in [Owner::Gone, Owner::Unknown] {
            let look = |_| owner.clone();
            let message = refusal(acquire(&dir, &rules(&look, Duration::from_millis(50))));
            assert!(message.contains("still holds"), "{message}");
        }
        assert!(!root.path().join(".hive/quarantine").exists());
    }

    #[test]
    fn a_marker_no_hive_wrote_moves_to_quarantine_and_never_stops_a_writer() {
        for bytes in [b"{{{ damaged \x00\xff".as_slice(), b"", &[b'x'; 200]] {
            let root = tempfile::tempdir().unwrap();
            let dir = Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap();
            std::fs::create_dir_all(root.path().join(".hive/index")).unwrap();
            std::fs::write(root.path().join(LOCK_RELATIVE), bytes).unwrap();
            drop(CapabilityKnowledgeLock::acquire(&dir).unwrap());
            let day = std::fs::read_dir(root.path().join(".hive/quarantine"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            let kept = std::fs::read_dir(day.path().join("index"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            assert_eq!(std::fs::read(kept.path()).unwrap(), bytes);
        }
    }

    #[test]
    fn a_damaged_marker_whose_owner_still_holds_the_kernel_lock_stays() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap();
        std::fs::create_dir_all(root.path().join(".hive/index")).unwrap();
        let path = root.path().join(LOCK_RELATIVE);
        std::fs::write(&path, b"foreign lock data").unwrap();
        let owner = File::options().read(true).write(true).open(&path).unwrap();
        owner.lock().unwrap();
        assert!(acquire(&dir, &rules(&|_| Owner::Gone, Duration::from_millis(50))).is_err());
        assert!(!root.path().join(".hive/quarantine").exists());
    }

    #[test]
    fn releasing_a_lock_preserves_a_replacement_at_its_path() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap();
        let held = CapabilityKnowledgeLock::acquire(&dir).unwrap();
        let path = root.path().join(LOCK_RELATIVE);
        std::fs::rename(&path, root.path().join("retained-original.lock")).unwrap();
        std::fs::write(&path, b"foreign replacement").unwrap();
        drop(held);
        assert_eq!(std::fs::read(path).unwrap(), b"foreign replacement");
    }

    #[test]
    fn independent_contenders_never_enter_the_same_critical_section() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let root = tempfile::tempdir().unwrap();
        let dir = Arc::new(Dir::open_ambient_dir(root.path(), ambient_authority()).unwrap());
        let active = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let dir = Arc::clone(&dir);
                let active = Arc::clone(&active);
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        let lock = CapabilityKnowledgeLock::acquire(&dir).unwrap();
                        assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0);
                        std::thread::yield_now();
                        assert_eq!(active.fetch_sub(1, Ordering::SeqCst), 1);
                        drop(lock);
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
}
