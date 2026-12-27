//! Cache, trust state and refresh of the signed model table (OV170-156).
//!
//! Layout under the user root:
//! - `.hive/cache/model-tiers/current/`: the five files of the last verified package
//! - `.hive/cache/model-tiers/staging/`, `previous/`: used only while one refresh swaps the cache
//! - `.hive/cache/model-tiers/.lock`: one refresh or repair at a time
//! - `.hive/state/model-table-trust.json`: highest accepted (trust epoch, serial), its table
//!   fingerprint, the accepted trust document, and the refresh times
//!
//! A refresh writes `staging/`, then a temporary state file, then moves `current/` to
//! `previous/`, `staging/` to `current/`, removes `previous/` and finally renames the state file
//! into place. Each move is one rename. A later load repairs any step that was cut short, and
//! every read verifies the cached bytes again, so an interrupted refresh never leaves an
//! unverified table in use.
//!
//! A read that gets no lock, because another process holds it or because this process may not
//! write under the user root (OV170-396), repairs nothing. Files of two tables never pass the
//! signature and digest checks, so it reads again until one whole table is there.

use crate::write_access;

use super::{
    package_version, parse_day, parse_package_version, Accepted, PackageFiles, Rejected, TrustRoot,
    Verified, Verifier, MAX_FILE_BYTES, PACKAGE_FILES, REGISTRY_LATEST_URL,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Cache folder, relative to the user root.
pub const CACHE_ROOT: &str = ".hive/cache/model-tiers";
/// Trust state, relative to the user root.
pub const TRUST_STATE_PATH: &str = ".hive/state/model-table-trust.json";
const STATE_TEMP_NAME: &str = "model-table-trust.json.tmp";
const CURRENT: &str = "current";
const STAGING: &str = "staging";
const PREVIOUS: &str = "previous";
const LOCK: &str = ".lock";
/// A lock older than this is left over from a stopped process.
const STALE_LOCK_SECONDS: u64 = 60;
/// How long a read without the lock waits for another process to finish its cache swap.
const SETTLE_TIMEOUT: Duration = Duration::from_millis(500);
const SETTLE_PAUSE: Duration = Duration::from_millis(10);
/// Refresh when the last success is older than this.
pub const REFRESH_AFTER_SECONDS: i64 = 24 * 60 * 60;
/// No automatic retry this soon after a failed attempt.
pub const BACKOFF_SECONDS: i64 = 15 * 60;
/// Whole refresh time limit, one attempt.
pub const FETCH_TIMEOUT_SECONDS: u64 = 8;
const STATE_SCHEMA_VERSION: u32 = 1;

/// Fixed-address HTTPS GET with no redirects and a size limit. The request carries no user or
/// project information: only the fixed URL.
pub trait Transport {
    /// # Errors
    /// Network failure, a non-200 status, a redirect or a body over `max` bytes.
    fn get(&self, url: &str, max: usize) -> Result<Vec<u8>, String>;
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Failure {
    pub at_unix: i64,
    pub reason: String,
}

/// Stored trust state. Times are Unix seconds from the Hive clock.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TrustState {
    pub schema_version: u32,
    pub trust_epoch: Option<u64>,
    pub serial: Option<u64>,
    pub version: Option<String>,
    pub table_sha256: Option<String>,
    /// Accepted trust document and its signature, base64 of the exact bytes.
    pub trust: Option<String>,
    pub trust_sig: Option<String>,
    pub last_attempt_unix: Option<i64>,
    pub last_success_unix: Option<i64>,
    pub last_failure: Option<Failure>,
    /// Day (since 1970-01-01) of the last expired-table notice, for the once-a-day notice.
    pub expiry_notice_day: Option<i64>,
}

impl TrustState {
    fn pair(&self) -> Option<(u64, u64, String)> {
        Some((self.trust_epoch?, self.serial?, self.table_sha256.clone()?))
    }

    fn adopt(&mut self, verified: &Verified) {
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        self.schema_version = STATE_SCHEMA_VERSION;
        self.trust_epoch = Some(verified.trust_epoch);
        self.serial = Some(verified.serial);
        self.version = Some(verified.version.clone());
        self.table_sha256 = Some(verified.table_sha256.clone());
        self.trust = Some(b64(&verified.files.trust));
        self.trust_sig = Some(b64(&verified.files.trust_sig));
    }
}

/// When to refresh: `auto` (default) or `off` (only `--refresh`).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RefreshMode {
    #[default]
    Auto,
    Off,
}

/// Why a refresh did or did not run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshDecision {
    Run,
    Off,
    Fresh,
    Backoff,
}

impl RefreshDecision {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Off => "skipped-off",
            Self::Fresh => "skipped-fresh",
            Self::Backoff => "skipped-backoff",
        }
    }
}

/// Automatic refresh rule: off → never; failure in the last 15 minutes → wait; success in the
/// last 24 hours → not yet. `force` (`--refresh`) always runs.
#[must_use]
pub fn decide_refresh(
    state: &TrustState,
    mode: RefreshMode,
    force: bool,
    now: i64,
) -> RefreshDecision {
    if force {
        return RefreshDecision::Run;
    }
    if mode == RefreshMode::Off {
        return RefreshDecision::Off;
    }
    if state
        .last_failure
        .as_ref()
        .is_some_and(|f| now - f.at_unix < BACKOFF_SECONDS)
    {
        return RefreshDecision::Backoff;
    }
    if state
        .last_success_unix
        .is_some_and(|at| now - at < REFRESH_AFTER_SECONDS)
    {
        return RefreshDecision::Fresh;
    }
    RefreshDecision::Run
}

/// Result of one refresh attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RefreshResult {
    Updated {
        version: String,
    },
    Unchanged {
        version: String,
    },
    Failed {
        reason: String,
    },
    /// Another process holds the refresh lock; nothing was fetched.
    Locked,
    /// This process may not write the cache, so nothing was fetched.
    NotWritable {
        reason: String,
    },
}

/// The table to answer from, after load.
#[derive(Debug, Default)]
pub struct Loaded {
    pub table: Option<Verified>,
    pub state: TrustState,
    pub notices: Vec<String>,
}

/// Interrupt points of the cache swap, for the interruption tests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    StagingWritten,
    StateTempWritten,
    CurrentMoved,
    StagingMoved,
    PreviousRemoved,
}

#[cfg(test)]
thread_local! {
    pub(crate) static STOP_AFTER: std::cell::Cell<Option<Step>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn checkpoint(step: Step) -> Result<(), String> {
    if STOP_AFTER.with(std::cell::Cell::get) == Some(step) {
        return Err(format!("stopped after {step:?}"));
    }
    Ok(())
}

#[cfg(not(test))]
#[allow(clippy::unnecessary_wraps)]
fn checkpoint(_step: Step) -> Result<(), String> {
    Ok(())
}

/// What came of asking for the refresh lock.
enum Lease {
    /// Held until the guard drops.
    Held(#[allow(dead_code)] LockGuard),
    /// Another process holds it.
    Busy,
    /// This process may not write the cache folder.
    Refused(String),
}

struct LockGuard(PathBuf);

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The model table store of one user root.
pub struct Store<'a> {
    pub user_root: &'a Path,
    pub root: &'a TrustRoot,
}

impl Store<'_> {
    fn guard(&self, relative: &str) -> Result<PathBuf, String> {
        crate::ensure_no_symlink_ancestors(self.user_root, Path::new(relative))
            .map_err(|e| format!("{relative}: {e}"))?;
        Ok(self.user_root.join(relative))
    }

    fn cache(&self, name: &str) -> Result<PathBuf, String> {
        Ok(self.guard(CACHE_ROOT)?.join(name))
    }

    fn lock(&self) -> Result<Lease, String> {
        let folder = self.guard(CACHE_ROOT)?;
        let path = folder.join(LOCK);
        let refused = |error: &std::io::Error| Lease::Refused(format!("{CACHE_ROOT}: {error}"));
        match fs::create_dir_all(&folder) {
            Err(e) if write_access::is_refusal(&e) => return Ok(refused(&e)),
            result => result.map_err(|e| e.to_string())?,
        }
        for _ in 0..2 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Lease::Held(LockGuard(path)));
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age.as_secs() > STALE_LOCK_SECONDS);
                    if !stale {
                        return Ok(Lease::Busy);
                    }
                    if let Err(e) = fs::remove_file(&path) {
                        if write_access::is_refusal(&e) {
                            return Ok(refused(&e));
                        }
                    }
                }
                // Windows also says "access denied" while a released lock file disappears.
                Err(e) if write_access::is_refusal(&e) => {
                    return Ok(match write_access::refusal(&folder) {
                        Some(e) => refused(&e),
                        None => Lease::Busy,
                    });
                }
                Err(e) => return Err(format!("model table lock: {e}")),
            }
        }
        Ok(Lease::Busy)
    }

    /// Read the trust state. A missing file gives `None`; a damaged one too, with a notice.
    fn read_state(&self, notices: &mut Vec<String>) -> Result<Option<TrustState>, String> {
        let path = self.guard(TRUST_STATE_PATH)?;
        match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<TrustState>(&bytes) {
                Ok(state) if state.schema_version == STATE_SCHEMA_VERSION => Ok(Some(state)),
                _ => {
                    notices.push(format!(
                        "{TRUST_STATE_PATH} is unreadable; the cache is checked again from the built-in trust document"
                    ));
                    Ok(None)
                }
            },
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{TRUST_STATE_PATH}: {e}")),
        }
    }

    fn write_state_temp(&self, state: &TrustState) -> Result<PathBuf, String> {
        let path = self.guard(TRUST_STATE_PATH)?;
        let parent = path.parent().ok_or("state path has no parent")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temp = parent.join(STATE_TEMP_NAME);
        let mut bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let mut file = fs::File::create(&temp).map_err(|e| format!("{TRUST_STATE_PATH}: {e}"))?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("{TRUST_STATE_PATH}: {e}"))?;
        Ok(temp)
    }

    fn write_state(&self, state: &TrustState) -> Result<(), String> {
        let temp = self.write_state_temp(state)?;
        fs::rename(&temp, self.guard(TRUST_STATE_PATH)?)
            .map_err(|e| format!("{TRUST_STATE_PATH}: {e}"))
    }

    fn read_dir_files(dir: &Path) -> Result<Option<PackageFiles>, String> {
        if !dir.is_dir() {
            return Ok(None);
        }
        let mut files = PackageFiles::default();
        for name in PACKAGE_FILES {
            let path = dir.join(name);
            let size = match fs::metadata(&path) {
                Ok(meta) => meta.len(),
                Err(e) if e.kind() == ErrorKind::NotFound => 0,
                Err(e) => return Err(format!("model table cache: {e}")),
            };
            if size == 0 || size > MAX_FILE_BYTES as u64 {
                // Shape errors are reported by the verifier, which sees an empty or long file.
                files.set(
                    name,
                    vec![0; usize::try_from(size.min(MAX_FILE_BYTES as u64 + 1)).unwrap_or(0)],
                );
                continue;
            }
            files.set(
                name,
                fs::read(&path).map_err(|e| format!("model table cache: {e}"))?,
            );
        }
        Ok(Some(files))
    }

    /// The accepted trust document from the state, only if the recovery key signed it.
    fn stored_trust(&self, state: &TrustState, notices: &mut Vec<String>) -> Option<Vec<u8>> {
        let decode = |text: &Option<String>| {
            base64::engine::general_purpose::STANDARD
                .decode(text.as_deref()?)
                .ok()
        };
        let (trust, sig) = (decode(&state.trust)?, decode(&state.trust_sig)?);
        match self.root.verify_trust(&trust, &sig) {
            Ok(_) => Some(trust),
            Err(e) => {
                notices.push(format!(
                    "stored trust document ignored: {e}; the built-in trust document is used"
                ));
                None
            }
        }
    }

    /// Load and verify the cached table, repairing an interrupted refresh when no other
    /// process holds the lock. Every call verifies the cached bytes again.
    /// # Errors
    /// Unsafe paths or file-system errors other than a missing file.
    pub fn load(&self) -> Result<Loaded, String> {
        match self.lock()? {
            Lease::Held(_guard) => self.load_locked(true),
            Lease::Busy | Lease::Refused(_) => self.load_unlocked(),
        }
    }

    /// Read without the lock. A table that verifies is whole. Anything else is the answer only
    /// when no swap ran meanwhile: the lock file is absent and the state, written last, is the
    /// same before and after.
    pub(crate) fn load_unlocked(&self) -> Result<Loaded, String> {
        let started = Instant::now();
        let lock = self.cache(LOCK)?;
        let state = self.guard(TRUST_STATE_PATH)?;
        loop {
            let before = fs::read(&state).ok();
            let loaded = self.load_locked(false);
            if loaded.as_ref().is_ok_and(|loaded| loaded.table.is_some())
                || (!lock.exists() && fs::read(&state).ok() == before)
                || started.elapsed() >= SETTLE_TIMEOUT
            {
                return loaded;
            }
            std::thread::sleep(SETTLE_PAUSE);
        }
    }

    fn remove_dir(path: &Path) -> Result<(), String> {
        match fs::remove_dir_all(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("model table cache: {e}")),
        }
    }

    fn load_locked(&self, repair: bool) -> Result<Loaded, String> {
        let mut loaded = Loaded::default();
        let current = self.cache(CURRENT)?;
        let previous = self.cache(PREVIOUS)?;
        let mut source = current.clone();
        if repair {
            if !current.exists() && previous.is_dir() {
                fs::rename(&previous, &current).map_err(|e| format!("model table cache: {e}"))?;
                loaded
                    .notices
                    .push("restored the model table cache after an interrupted refresh".into());
            }
            Self::remove_dir(&previous)?;
            Self::remove_dir(&self.cache(STAGING)?)?;
            if let Some(parent) = self.guard(TRUST_STATE_PATH)?.parent() {
                let _ = fs::remove_file(parent.join(STATE_TEMP_NAME));
            }
        } else if !current.exists() && previous.is_dir() {
            source = previous;
        }
        let stored = self.read_state(&mut loaded.notices)?;
        let state_missing = stored.is_none();
        let mut state = stored.unwrap_or_default();
        state.schema_version = STATE_SCHEMA_VERSION;
        let accepted = Accepted {
            trust: self.stored_trust(&state, &mut loaded.notices),
            pair: None,
        };
        let Some(files) = Self::read_dir_files(&source)? else {
            loaded.state = state;
            return Ok(loaded);
        };
        let checker = Verifier {
            root: self.root,
            accepted: &accepted,
            expected_version: None,
            today: None,
        };
        let outcome = checker.verify(files).and_then(|cached| {
            if let Some((epoch, serial, sha)) = state.pair() {
                if cached.pair() < (epoch, serial) {
                    return Err(Rejected(format!(
                        "cached table {} is older than the accepted {}",
                        cached.version,
                        package_version(epoch, serial)
                    )));
                }
                if cached.pair() == (epoch, serial) && cached.table_sha256 != sha {
                    return Err(Rejected(
                        "cached table differs from the accepted fingerprint".into(),
                    ));
                }
            }
            Ok(cached)
        });
        match outcome {
            Ok(verified) => {
                let differs = state.pair()
                    != Some((
                        verified.trust_epoch,
                        verified.serial,
                        verified.table_sha256.clone(),
                    ));
                if differs {
                    if state_missing {
                        loaded.notices.push(format!(
                            "{TRUST_STATE_PATH} was missing; rebuilt it from the cache verified against the built-in trust document"
                        ));
                    }
                    state.adopt(&verified);
                    if repair {
                        self.write_state(&state)?;
                    }
                }
                loaded.table = Some(verified);
            }
            Err(reason) => {
                let done = if repair { "discarded" } else { "ignored" };
                loaded
                    .notices
                    .push(format!("{done} the cached model table: {reason}"));
                if repair {
                    Self::remove_dir(&current)?;
                }
            }
        }
        loaded.state = state;
        Ok(loaded)
    }

    /// One refresh attempt: read the latest version, download its five files from the fixed
    /// addresses, verify, and swap the cache. The attempt and its result go to the state.
    /// # Errors
    /// Unsafe paths or file-system errors while recording the state.
    pub fn refresh(&self, transport: &dyn Transport, now: i64) -> Result<RefreshResult, String> {
        let _guard = match self.lock()? {
            Lease::Held(guard) => guard,
            Lease::Busy => return Ok(RefreshResult::Locked),
            Lease::Refused(reason) => return Ok(RefreshResult::NotWritable { reason }),
        };
        let mut loaded = self.load_locked(true)?;
        loaded.state.last_attempt_unix = Some(now);
        self.write_state(&loaded.state)?;
        let accepted = Accepted {
            trust: self.stored_trust(&loaded.state, &mut Vec::new()),
            pair: loaded.state.pair(),
        };
        let outcome = self.fetch_and_install(transport, &loaded, &accepted, now);
        let mut state = match &outcome {
            Ok(RefreshResult::Updated { .. }) => self
                .read_state(&mut Vec::new())?
                .unwrap_or_else(|| loaded.state.clone()),
            _ => loaded.state.clone(),
        };
        match &outcome {
            Ok(_) => {
                state.last_success_unix = Some(now);
                state.last_failure = None;
            }
            Err(reason) => {
                state.last_failure = Some(Failure {
                    at_unix: now,
                    reason: reason.clone(),
                });
            }
        }
        self.write_state(&state)?;
        Ok(outcome.unwrap_or_else(|reason| RefreshResult::Failed { reason }))
    }

    fn fetch_and_install(
        &self,
        transport: &dyn Transport,
        loaded: &Loaded,
        accepted: &Accepted,
        now: i64,
    ) -> Result<RefreshResult, String> {
        let latest = transport.get(REGISTRY_LATEST_URL, MAX_FILE_BYTES)?;
        let version = serde_json::from_slice::<serde_json::Value>(&latest)
            .ok()
            .and_then(|v| v.get("version")?.as_str().map(str::to_owned))
            .ok_or("registry answer has no version string")?;
        let (epoch, serial) = parse_package_version(&version)
            .ok_or_else(|| format!("registry version {version:?} is not <epoch>.0.<serial>"))?;
        if let Some(table) = &loaded.table {
            if table.version == version {
                return Ok(RefreshResult::Unchanged { version });
            }
        }
        if let Some((a_epoch, a_serial, _)) = &accepted.pair {
            if (epoch, serial) < (*a_epoch, *a_serial) {
                return Err(format!(
                    "registry latest {version} is older than the accepted {}",
                    package_version(*a_epoch, *a_serial)
                ));
            }
        }
        let mut files = PackageFiles::default();
        for name in PACKAGE_FILES {
            files.set(
                name,
                transport.get(&super::file_url(&version, name), MAX_FILE_BYTES)?,
            );
        }
        let verified = Verifier {
            root: self.root,
            accepted,
            expected_version: Some(&version),
            today: Some(now.div_euclid(86_400)),
        }
        .verify(files)
        .map_err(|e| e.0)?;
        let mut state = loaded.state.clone();
        state.adopt(&verified);
        state.last_attempt_unix = Some(now);
        state.last_success_unix = Some(now);
        state.last_failure = None;
        self.install(&verified, &state)?;
        Ok(RefreshResult::Updated { version })
    }

    fn install(&self, verified: &Verified, state: &TrustState) -> Result<(), String> {
        let io = |e: std::io::Error| format!("model table cache: {e}");
        let staging = self.cache(STAGING)?;
        let current = self.cache(CURRENT)?;
        let previous = self.cache(PREVIOUS)?;
        Self::remove_dir(&staging)?;
        fs::create_dir_all(&staging).map_err(io)?;
        for name in PACKAGE_FILES {
            let mut file = fs::File::create(staging.join(name)).map_err(io)?;
            file.write_all(verified.files.get(name).unwrap_or_default())
                .and_then(|()| file.sync_all())
                .map_err(io)?;
        }
        checkpoint(Step::StagingWritten)?;
        let temp = self.write_state_temp(state)?;
        checkpoint(Step::StateTempWritten)?;
        if current.exists() {
            fs::rename(&current, &previous).map_err(io)?;
        }
        checkpoint(Step::CurrentMoved)?;
        fs::rename(&staging, &current).map_err(io)?;
        checkpoint(Step::StagingMoved)?;
        Self::remove_dir(&previous)?;
        checkpoint(Step::PreviousRemoved)?;
        fs::rename(&temp, self.guard(TRUST_STATE_PATH)?).map_err(io)?;
        Ok(())
    }

    /// Record that the expired-table notice was shown today; `true` when it was not yet.
    /// # Errors
    /// File-system errors while writing the state.
    pub fn expiry_notice_due(&self, state: &mut TrustState, today: i64) -> Result<bool, String> {
        if state.expiry_notice_day == Some(today) {
            return Ok(false);
        }
        let Lease::Held(_guard) = self.lock()? else {
            return Ok(true);
        };
        state.expiry_notice_day = Some(today);
        if let Some(mut stored) = self.read_state(&mut Vec::new())? {
            stored.expiry_notice_day = Some(today);
            self.write_state(&stored)?;
        }
        Ok(true)
    }
}

/// How the answer uses the table on `today`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableUse {
    /// The verified table, inside its validity or the 14-day grace after `expires`.
    Table { expired: bool },
    /// Past the grace: the seed answers.
    ExpiredFallback,
    /// No verified table was ever received.
    Seed,
}

#[must_use]
pub fn table_use(table: Option<&Verified>, today: i64) -> TableUse {
    let Some(table) = table else {
        return TableUse::Seed;
    };
    let expires = parse_day(&table.manifest.expires).unwrap_or(i64::MIN);
    if today <= expires {
        TableUse::Table { expired: false }
    } else if today <= expires + super::EXPIRY_GRACE_DAYS {
        TableUse::Table { expired: true }
    } else {
        TableUse::ExpiredFallback
    }
}
