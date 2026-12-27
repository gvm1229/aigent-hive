//! Finish only the exact retired image recorded by the Windows direct installer.
use super::retired_images::{self, Item, State, UNFINISHED};
use super::{
    discover_direct, parse_package_version, sha256_digest, MAX_BINARY_BYTES, MAX_MANIFEST_BYTES,
};
use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) const RECORD: &str = "share/aigent-hive/replacement-pending.json";
const RECEIPT: &str = "share/aigent-hive/install-receipt.json";
const INSTALL_PENDING: &str = "share/aigent-hive/install-receipt.pending.json";
/// Records set aside because they could not be finished: another prefix's identity, or a
/// newer install that had to proceed while an older retired image was still locked. Their
/// retired images are removed later, best effort, and never block an update.
pub(super) const RETIRED: &str = "share/aigent-hive/replacement-retired";
#[cfg(windows)]
const LEASE: &str = "share/aigent-hive/replacement-operation.lock";
pub(super) const LIMIT: u64 = 32 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    schema_version: u8,
    prefix_identity: String,
    pub(super) backup_name: String,
    pub(super) before_sha256: String,
    after_sha256: String,
    before_package_version: String,
    after_package_version: String,
}

/// The stored prefix identity (upgrade contract U5): the canonical prefix path only. Device
/// and inode numbers change after an operating system update or a restore.
fn prefix_identity(prefix: &Path) -> Result<String, String> {
    let canonical = prefix
        .canonicalize()
        .map_err(|_| "direct prefix identity unavailable")?;
    serde_json::to_vec(&(
        "direct-replacement-root-v2",
        canonical.as_os_str().as_encoded_bytes(),
    ))
    .map(|bytes| sha256_digest(&bytes))
    .map_err(|_| "cannot encode direct prefix identity".into())
}

/// Read-only compatibility with records that 0.16 and earlier installers wrote. Never
/// written: compared once against the current directory, inside this run.
fn legacy_prefix_identity(root: &Dir) -> Option<String> {
    let metadata = root.dir_metadata().ok()?;
    serde_json::to_vec(&("direct-replacement-root-v1", metadata.dev(), metadata.ino()))
        .ok()
        .map(|bytes| sha256_digest(&bytes))
}

fn prefix_matches(root: &Dir, prefix: &Path, stored: &str) -> bool {
    prefix_identity(prefix).is_ok_and(|identity| identity == stored)
        || legacy_prefix_identity(root).is_some_and(|identity| identity == stored)
}

/// Move an unfinishable record aside. The retired image it names stays until
/// `retired_images::sweep` can remove it; nothing here can fail the update.
fn retire_record(root: &Dir, bytes: &[u8]) {
    let name = format!("{}.json", &sha256_digest(bytes)["sha256:".len()..][..32]);
    let target = Path::new(RETIRED).join(name);
    if crate::user_install::replace_user_setup_file(root, &target, None, Some(bytes)).is_ok()
        || read(root, &target, LIMIT).ok().flatten().as_deref() == Some(bytes)
    {
        let _ = remove(root, Path::new(RECORD), bytes);
    }
}

pub(crate) fn run_scope(arguments: &[String]) -> ExitCode {
    if !cfg!(windows) || arguments.len() != 2 || arguments[0] != "--prefix" {
        return ExitCode::from(2);
    }
    let outcome = crate::run::PinnedTarget::open_usage(Path::new(&arguments[1]))
        .map_err(|e| e.message().to_owned())
        .and_then(|_| prefix_identity(Path::new(&arguments[1])));
    match outcome {
        Ok(identity) => {
            println!("{}", json!({"prefix_identity":identity}));
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::from(2),
    }
}

struct Pending {
    #[cfg(windows)]
    _lease: cap_std::fs::File,
    root: Dir,
    prefix: PathBuf,
    executable: PathBuf,
    record: Record,
    bytes: Vec<u8>,
}

#[cfg(windows)]
fn lease(root: &Dir) -> Result<cap_std::fs::File, String> {
    use cap_std::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    // The kernel removes only this newly created leaf on close or process exit.
    // Never reopen or remove an existing lease: it may belong to a live worker.
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No)
        .share_mode(0)
        .custom_flags(0x0400_0000); // FILE_FLAG_DELETE_ON_CLOSE
    root.open_with(LEASE, &options)
        .map_err(|_| "replacement cleanup is busy or its lease conflicts; preserved".into())
}

pub(super) fn read(root: &Dir, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    crate::user_install::read_user_setup_file(root, path, limit)
}

fn remove(root: &Dir, path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::user_install::replace_user_setup_file(root, path, Some(bytes), None)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Record, String> {
    let record: Record = serde_json::from_slice(bytes).map_err(|_| "invalid replacement record")?;
    let nonce = record
        .backup_name
        .strip_prefix(".hive-replace-backup-")
        .ok_or("unowned replacement backup name")?;
    if record.schema_version != 1
        || !crate::is_sha256_digest(&record.prefix_identity)
        || nonce.len() != 32
        || !nonce.bytes().all(|b| b.is_ascii_hexdigit())
        || !crate::is_sha256_digest(&record.before_sha256)
        || !crate::is_sha256_digest(&record.after_sha256)
        || record.before_sha256 == record.after_sha256
    {
        return Err("invalid replacement scope or digest".into());
    }
    parse_package_version(&record.before_package_version)?;
    parse_package_version(&record.after_package_version)?;
    Ok(record)
}

fn matches_receipt(bytes: &[u8], package: &str, digest: &str) -> Result<(), String> {
    let receipt: super::DirectReceipt =
        serde_json::from_slice(bytes).map_err(|_| "invalid replacement install receipt")?;
    let version = parse_package_version(package)?;
    if receipt.schema_version != 1
        || receipt.owner != "direct"
        || receipt.product != "aigent-hive"
        || receipt.package_version != package
        || receipt.version != version.product.to_string()
        || receipt.artifact_sha256 != digest
    {
        return Err("replacement receipt differs; files preserved".into());
    }
    Ok(())
}

fn recover_claim(
    root: &Dir,
    path: &Path,
    limit: u64,
    validate: impl Fn(&[u8], bool) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(claim) = crate::user_install::inspect_setup_write_claim(root, path, limit)? {
        if let Some(bytes) = &claim.before {
            validate(bytes, false)?;
        }
        if let Some(bytes) = &claim.staged {
            validate(bytes, true)?;
        }
        let before = claim
            .before
            .as_deref()
            .map_or_else(|| "absent".into(), sha256_digest);
        let after = claim
            .staged
            .as_deref()
            .map_or_else(|| "absent".into(), sha256_digest);
        if path == Path::new(RECORD) {
            crate::user_install::recover_user_setup_record(
                root,
                path,
                &before,
                &after,
                claim.before_mode,
            )?;
        } else {
            crate::user_install::recover_user_setup_file(
                root,
                path,
                &before,
                &after,
                claim.before_mode,
            )?;
        }
    }
    Ok(())
}

impl Pending {
    fn backup(&self) -> PathBuf {
        Path::new("bin").join(&self.record.backup_name)
    }

    fn view(&self, state: &str) -> Value {
        json!({"state":state,"scope":"direct-install-prefix","prefix":self.prefix,
            "backup":self.backup(),"record":RECORD,"record_digest":sha256_digest(&self.bytes),
            "from_version":self.record.before_package_version,"to_version":self.record.after_package_version})
    }

    fn verify(&self) -> Result<(), String> {
        let current = crate::run::PinnedTarget::open_usage(&self.prefix)
            .map_err(|error| error.message().to_owned())?;
        if !prefix_matches(
            current.target_dir(),
            &self.prefix,
            &self.record.prefix_identity,
        ) {
            return Err("direct replacement prefix changed; preserved".into());
        }
        if read(&self.root, Path::new(RECORD), LIMIT)?.as_deref() != Some(self.bytes.as_slice()) {
            return Err("replacement record changed; files preserved".into());
        }
        let receipt = read(&self.root, Path::new(RECEIPT), MAX_MANIFEST_BYTES)?
            .ok_or("replacement receipt missing")?;
        matches_receipt(
            &receipt,
            &self.record.after_package_version,
            &self.record.after_sha256,
        )?;
        let package = parse_package_version(&self.record.after_package_version)?;
        discover_direct(&self.executable, &self.prefix, &receipt, package.product)?;
        Ok(())
    }
}

pub(super) fn peek(root: &Dir, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    if let Some(bytes) = read(root, path, limit)? {
        return Ok(Some(bytes));
    }
    Ok(
        crate::user_install::inspect_setup_write_claim(root, path, limit)?
            .and_then(|claim| claim.before),
    )
}

fn authenticate_snapshot(root: &Dir, record: &Record) -> Result<(), String> {
    let active = read(root, Path::new("bin/hive.exe"), MAX_BINARY_BYTES)?
        .ok_or("replacement executable missing")?;
    let receipt =
        peek(root, Path::new(RECEIPT), MAX_MANIFEST_BYTES)?.ok_or("replacement receipt missing")?;
    let pending = peek(root, Path::new(INSTALL_PENDING), MAX_MANIFEST_BYTES)?;
    let backup = peek(
        root,
        &Path::new("bin").join(&record.backup_name),
        MAX_BINARY_BYTES,
    )?;
    if backup
        .as_ref()
        .is_some_and(|bytes| sha256_digest(bytes) != record.before_sha256)
    {
        return Err("replacement backup changed; preserved".into());
    }
    let active_digest = sha256_digest(&active);
    if active_digest == record.before_sha256 && backup.is_none() {
        matches_receipt(
            &receipt,
            &record.before_package_version,
            &record.before_sha256,
        )?;
    } else if active_digest == record.after_sha256 {
        if matches_receipt(
            &receipt,
            &record.after_package_version,
            &record.after_sha256,
        )
        .is_err()
        {
            matches_receipt(
                &receipt,
                &record.before_package_version,
                &record.before_sha256,
            )?;
            matches_receipt(
                pending
                    .as_ref()
                    .ok_or("replacement publication is incomplete")?,
                &record.after_package_version,
                &record.after_sha256,
            )?;
        }
    } else {
        return Err("replacement executable changed; preserved".into());
    }
    if let Some(bytes) = pending {
        matches_receipt(&bytes, &record.after_package_version, &record.after_sha256)?;
    }
    Ok(())
}

/// The cleanup a handoff deferred (see `defer_after_handoff`) is done now: say so.
fn report_swept(removed: &[PathBuf]) {
    if removed.iter().any(|path| path.starts_with("bin")) {
        eprintln!("Old program image cleanup finished (deferred from the previous update).");
    }
}

fn load(executable: &Path, confirmation: Option<&str>) -> Result<Option<Pending>, String> {
    if executable.file_name().and_then(|s| s.to_str()) != Some("hive.exe")
        || executable
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            != Some("bin")
    {
        return Ok(None);
    }
    let executable = executable
        .canonicalize()
        .map_err(|_| "cannot resolve replacement executable")?;
    let prefix = executable
        .parent()
        .and_then(Path::parent)
        .ok_or("replacement prefix missing")?
        .to_path_buf();
    let root = crate::user_install::open_user_root_for_setup(&prefix)?;
    let removed: Vec<PathBuf> = retired_images::sweep(&root, true)
        .into_iter()
        .filter(|item| item.state == State::Removed)
        .map(|item| item.path)
        .collect();
    report_swept(&removed);
    open_record(root, prefix, executable, confirmation)
}

/// The replacement that the record in `root` describes, checked and ready to be finished.
fn open_record(
    root: Dir,
    prefix: PathBuf,
    executable: PathBuf,
    confirmation: Option<&str>,
) -> Result<Option<Pending>, String> {
    if peek(&root, Path::new(RECORD), LIMIT)?.is_none() {
        return Ok(None);
    }
    #[cfg(windows)]
    let lease = lease(&root)?;
    let Some(candidate) = peek(&root, Path::new(RECORD), LIMIT)? else {
        return Ok(None);
    };
    let Ok(record) = decode(&candidate) else {
        // An unreadable record is derived state (U4): set aside, never an update blocker.
        retire_record(&root, &candidate);
        return Ok(None);
    };
    if confirmation.is_some_and(|expected| expected != sha256_digest(&candidate)) {
        return Err("replacement confirmation differs".into());
    }
    if !prefix_matches(&root, &prefix, &record.prefix_identity) {
        // Another prefix's or an unattributable identity (U5): set aside silently.
        retire_record(&root, &candidate);
        return Ok(None);
    }
    authenticate_snapshot(&root, &record)?;
    // A retained CAS record can only restore the same typed installer intent.
    recover_claim(&root, Path::new(RECORD), LIMIT, |bytes, staged| {
        if staged {
            return Err("unexpected replacement record publication claim".into());
        }
        decode(bytes)?;
        if confirmation.is_some_and(|expected| expected != sha256_digest(bytes)) {
            return Err("replacement confirmation differs".into());
        }
        Ok(())
    })?;
    let Some(bytes) = read(&root, Path::new(RECORD), LIMIT)? else {
        return Ok(None);
    };
    if confirmation.is_some_and(|expected| expected != sha256_digest(&bytes)) {
        return Err("replacement confirmation differs".into());
    }
    let record = decode(&bytes)?;
    let backup = Path::new("bin").join(&record.backup_name);
    // The file recovery reads 16 MiB at most, and a program is larger.
    retired_images::finish_interrupted_removal(&root, &backup, &record.before_sha256)?;
    recover_claim(
        &root,
        Path::new(RECEIPT),
        MAX_MANIFEST_BYTES,
        |bytes, staged| {
            if staged {
                matches_receipt(bytes, &record.after_package_version, &record.after_sha256)
            } else {
                matches_receipt(bytes, &record.before_package_version, &record.before_sha256)
            }
        },
    )?;
    recover_claim(
        &root,
        Path::new(INSTALL_PENDING),
        MAX_MANIFEST_BYTES,
        |bytes, staged| {
            if staged {
                return Err("unexpected pending install receipt publication claim".into());
            }
            matches_receipt(bytes, &record.after_package_version, &record.after_sha256)
        },
    )?;
    finish_publication(Pending {
        #[cfg(windows)]
        _lease: lease,
        root,
        prefix,
        executable,
        record,
        bytes,
    })
}

fn finish_publication(transaction: Pending) -> Result<Option<Pending>, String> {
    let root = &transaction.root;
    let record = &transaction.record;
    let bytes = &transaction.bytes;
    let backup = transaction.backup();
    let active = read(root, Path::new("bin/hive.exe"), MAX_BINARY_BYTES)?
        .ok_or("replacement executable missing")?;
    let receipt = read(root, Path::new(RECEIPT), MAX_MANIFEST_BYTES)?
        .ok_or("replacement install receipt missing")?;
    let pending = read(root, Path::new(INSTALL_PENDING), MAX_MANIFEST_BYTES)?;
    if sha256_digest(&active) == record.before_sha256
        && read(root, &backup, MAX_BINARY_BYTES)?.is_none()
    {
        matches_receipt(
            &receipt,
            &record.before_package_version,
            &record.before_sha256,
        )?;
        if let Some(pending) = pending {
            matches_receipt(
                &pending,
                &record.after_package_version,
                &record.after_sha256,
            )?;
            remove(root, Path::new(INSTALL_PENDING), &pending)?;
        }
        remove(root, Path::new(RECORD), bytes)?;
        return Ok(None);
    }
    if sha256_digest(&active) != record.after_sha256 {
        return Err("active replacement changed; files preserved".into());
    }
    if matches_receipt(
        &receipt,
        &record.after_package_version,
        &record.after_sha256,
    )
    .is_err()
    {
        matches_receipt(
            &receipt,
            &record.before_package_version,
            &record.before_sha256,
        )?;
        let pending = pending
            .as_ref()
            .ok_or("replacement install publication is incomplete")?;
        matches_receipt(pending, &record.after_package_version, &record.after_sha256)?;
        crate::user_install::replace_user_setup_file(
            root,
            Path::new(RECEIPT),
            Some(&receipt),
            Some(pending),
        )?;
        interruption("receipt");
    }
    if let Some(pending) = pending {
        matches_receipt(
            &pending,
            &record.after_package_version,
            &record.after_sha256,
        )?;
        remove(root, Path::new(INSTALL_PENDING), &pending)?;
    }
    transaction.verify()?;
    Ok(Some(transaction))
}

/// After an older updater handed the update to this program and the update, the user setup
/// validation and the first-run migration all passed: when the retired image is still the
/// running older updater (locked), set its record aside so that older updater finds nothing
/// left to finish and ends with success. The retired image is removed on the next run, which
/// reports it. Older updaters (0.16 and earlier) cannot read this program's prefix identity,
/// so finishing the record themselves fails (`direct replacement belongs to another prefix`).
///
/// Returns the retired image path when the cleanup was deferred. A retired image that is not
/// locked is left to the ordinary finish; any other failure is returned unchanged.
pub(crate) fn defer_after_handoff(executable: &Path) -> Result<Option<PathBuf>, String> {
    if !cfg!(windows) {
        return Ok(None);
    }
    let Some(pending) = load(executable, None)? else {
        return Ok(None);
    };
    let backup = pending.backup();
    let Some(bytes) = read(&pending.root, &backup, MAX_BINARY_BYTES)? else {
        return Ok(None);
    };
    if sha256_digest(&bytes) != pending.record.before_sha256 {
        return Err("replacement backup changed; preserved".into());
    }
    let mut options = OpenOptions::new();
    options.write(true).follow(FollowSymlinks::No);
    match pending.root.open_with(&backup, &options) {
        Ok(file) => {
            drop(file);
            return Ok(None);
        }
        Err(error) if image_in_use(&error) => {}
        Err(error) => return Err(format!("cannot access exact retired image: {error}")),
    }
    pending.verify()?;
    retire_record(&pending.root, &pending.bytes);
    if read(&pending.root, Path::new(RECORD), LIMIT)?.is_some() {
        return Err("replacement record could not be set aside; preserved".into());
    }
    Ok(Some(pending.prefix.join(backup)))
}

pub(super) fn finish(
    executable: &Path,
    confirmation: Option<&str>,
    wait: bool,
) -> Result<Option<Value>, String> {
    if !cfg!(windows) {
        return Ok(None);
    }
    finish_loaded(load(executable, confirmation)?, wait)
}

fn finish_loaded(pending: Option<Pending>, wait: bool) -> Result<Option<Value>, String> {
    let Some(pending) = pending else {
        return Ok(None);
    };
    let backup = pending.backup();
    if let Some(bytes) = read(&pending.root, &backup, MAX_BINARY_BYTES)? {
        if sha256_digest(&bytes) != pending.record.before_sha256 {
            return Err("replacement backup changed; preserved".into());
        }
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let mut options = OpenOptions::new();
            options.write(true).follow(FollowSymlinks::No);
            match pending.root.open_with(&backup, &options) {
                Ok(file) => {
                    drop(file);
                    break;
                }
                Err(error) if image_in_use(&error) => {
                    if !wait {
                        return Ok(Some(pending.view("after-process-exit")));
                    }
                    if Instant::now() >= until {
                        return Err(
                            "retired image is still in use or not writable; preserved".into()
                        );
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(format!("cannot access exact retired image: {error}")),
            }
        }
        pending.verify()?;
        remove(&pending.root, &backup, &bytes)?;
        interruption("backup");
    }
    pending.verify()?;
    remove(&pending.root, Path::new(RECORD), &pending.bytes)?;
    Ok(Some(pending.view("complete")))
}

/// Whether the installer is done with the replacement of `record`: the program and its receipt are
/// in place and no receipt waits. Until then the record belongs to that installer or, when it was
/// cut off, to the next `hive update`.
fn is_published(root: &Dir, record: &Record) -> bool {
    let waits = !matches!(
        peek(root, Path::new(INSTALL_PENDING), MAX_MANIFEST_BYTES),
        Ok(None)
    );
    !waits
        && matches!(read(root, Path::new(RECEIPT), MAX_MANIFEST_BYTES), Ok(Some(receipt))
            if matches_receipt(&receipt, &record.after_package_version, &record.after_sha256).is_ok())
}

/// The last replacement of the install at `prefix`, for a command that is not an update. An `npx`
/// rescue cannot always remove the old program, and nothing but `hive update` looked for it again
/// (OV170-421). With `apply`, a published replacement is finished like an update finishes it. One
/// that is not published, or whose old program still runs, keeps every file. The caller holds the
/// lock that updates take.
pub(crate) fn settle_at(prefix: &Path, apply: bool) -> Vec<Item> {
    let Ok(prefix) = prefix.canonicalize() else {
        return Vec::new();
    };
    let Ok(root) = crate::user_install::open_user_root_for_setup(&prefix) else {
        return Vec::new();
    };
    let mut entry = Item {
        path: PathBuf::from(RECORD),
        bytes: 0,
        state: State::Kept(UNFINISHED),
    };
    let bytes = match peek(&root, Path::new(RECORD), LIMIT) {
        Ok(None) => return Vec::new(),
        Ok(Some(bytes)) => bytes,
        Err(_) => return vec![entry],
    };
    entry.bytes = bytes.len() as u64;
    let Ok(record) = decode(&bytes) else {
        return vec![entry];
    };
    let mut items = retired_images::images_of(&root, &record);
    let ours = is_published(&root, &record);
    // Asked before any program is read, so waiting for a running one costs nothing.
    if ours && items.iter().any(|item| item.state != State::Removable) {
        items.retain(|item| item.state != State::Removable);
        return items;
    }
    items.push(entry);
    let state = if !ours
        || !prefix_matches(&root, &prefix, &record.prefix_identity)
        || authenticate_snapshot(&root, &record).is_err()
    {
        State::Kept(UNFINISHED)
    } else if !apply {
        State::Removable
    } else {
        // The digest binds this to the record checked above: an installer that started since then
        // wrote another one, which is not touched.
        let program = prefix.join("bin/hive.exe");
        let finished = open_record(root, prefix, program, Some(&sha256_digest(&bytes)))
            .and_then(|pending| finish_loaded(pending, false));
        match finished {
            // Another command was faster.
            Ok(None) => return Vec::new(),
            Ok(Some(view)) if view["state"] == "complete" => State::Removed,
            Ok(Some(_)) => State::Running,
            Err(_) => State::Kept(UNFINISHED),
        }
    };
    for item in &mut items {
        item.state = state;
    }
    items
}

fn image_in_use(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)))
}

fn interruption(point: &str) {
    #[cfg(all(debug_assertions, not(test)))]
    if std::env::var("HIVE_TEST_DIRECT_REPLACEMENT_EXIT_AFTER").as_deref() == Ok(point) {
        std::process::exit(91);
    }
    #[cfg(any(not(debug_assertions), test))]
    let _ = point;
}

pub(super) fn spawn(executable: &Path, view: &Value) -> Result<(), String> {
    let confirmation = view["record_digest"]
        .as_str()
        .filter(|s| crate::is_sha256_digest(s))
        .ok_or("invalid replacement cleanup confirmation")?;
    let mut command = Command::new(executable);
    command
        .args(["__cleanup-direct-replacement", "--confirm", confirmation])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .spawn()
        .map_err(|_| "cannot start retired-image cleanup; resume hive update")?;
    Ok(())
}

pub(crate) fn run_worker(arguments: &[String]) -> ExitCode {
    if !cfg!(windows)
        || arguments.len() != 2
        || arguments[0] != "--confirm"
        || !crate::is_sha256_digest(&arguments[1])
    {
        return ExitCode::from(2);
    }
    let outcome = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|executable| finish(&executable, Some(&arguments[1]), true));
    if matches!(outcome, Ok(Some(value)) if value["state"] == "complete") {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_permission_and_native_sharing_locks_are_pending() {
        assert!(image_in_use(&io::Error::from(
            io::ErrorKind::PermissionDenied
        )));
        for code in [32, 33] {
            assert_eq!(
                image_in_use(&io::Error::from_raw_os_error(code)),
                cfg!(windows)
            );
        }
        for kind in [
            io::ErrorKind::NotFound,
            io::ErrorKind::InvalidInput,
            io::ErrorKind::UnexpectedEof,
        ] {
            assert!(!image_in_use(&io::Error::from(kind)));
        }
    }

    fn receipt(package: &str, digest: &str) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"schema_version":1,"owner":"direct","product":"aigent-hive",
            "version":parse_package_version(package).unwrap().product.to_string(),
            "package_version":package,"artifact_sha256":digest}),
        )
        .unwrap()
    }

    fn fixture() -> (tempfile::TempDir, PathBuf, Record) {
        let temp = crate::test_tempdir();
        let executable = temp.path().join("bin/hive.exe");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::create_dir_all(temp.path().join("share/aigent-hive")).unwrap();
        let record = Record {
            schema_version: 1,
            prefix_identity: prefix_identity(temp.path()).unwrap(),
            backup_name: format!(".hive-replace-backup-{}", "a".repeat(32)),
            before_sha256: sha256_digest(b"old image"),
            after_sha256: sha256_digest(b"new image"),
            before_package_version: "0.13.1".into(),
            after_package_version: env!("CARGO_PKG_VERSION").into(),
        };
        fs::write(&executable, b"new image").unwrap();
        fs::write(
            temp.path().join("bin").join(&record.backup_name),
            b"old image",
        )
        .unwrap();
        fs::write(
            temp.path().join(RECEIPT),
            receipt(&record.after_package_version, &record.after_sha256),
        )
        .unwrap();
        fs::write(
            temp.path().join(RECORD),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        fs::write(
            temp.path().join("bin/neighbor.txt"),
            b"preserve user content",
        )
        .unwrap();
        (temp, executable, record)
    }

    #[test]
    fn exact_retired_image_is_removed_without_touching_the_active_program_or_neighbors() {
        let (temp, executable, record) = fixture();
        let result = finish_loaded(load(&executable, None).unwrap(), false)
            .unwrap()
            .unwrap();
        assert_eq!(result["state"], "complete");
        assert!(!temp.path().join("bin").join(record.backup_name).exists());
        assert!(!temp.path().join(RECORD).exists());
        assert_eq!(fs::read(executable.clone()).unwrap(), b"new image");
        assert_eq!(
            fs::read(temp.path().join("bin/neighbor.txt")).unwrap(),
            b"preserve user content"
        );
        assert!(load(&executable, None).unwrap().is_none());
    }

    /// OV170-085 B6 check: a retired image another process still holds stays pending without an
    /// error, and the next run finishes it once the holder lets go.
    #[cfg(windows)]
    #[test]
    fn a_held_retired_image_stays_pending_and_finishes_after_release() {
        use std::os::windows::fs::OpenOptionsExt;
        let (temp, executable, record) = fixture();
        let backup = temp.path().join("bin").join(&record.backup_name);
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&backup)
            .unwrap();
        let pending = finish_loaded(load(&executable, None).unwrap(), false)
            .unwrap()
            .unwrap();
        assert_eq!(pending["state"], "after-process-exit");
        assert!(backup.exists());
        drop(holder);
        let finished = finish_loaded(load(&executable, None).unwrap(), false)
            .unwrap()
            .unwrap();
        assert_eq!(finished["state"], "complete");
        assert!(!backup.exists());
        assert!(!temp.path().join(RECORD).exists());
    }

    /// A handoff from an older updater whose own image is the retired one (still running):
    /// the cleanup is deferred, so that updater finds no record it cannot read and succeeds; the
    /// next run removes the image. A retired image nobody holds is left to the ordinary finish.
    #[cfg(windows)]
    #[test]
    fn a_handoff_defers_a_locked_retired_image_to_the_next_run() {
        use std::os::windows::fs::OpenOptionsExt;
        let (temp, executable, record) = fixture();
        assert_eq!(defer_after_handoff(&executable).unwrap(), None);
        assert!(
            temp.path().join(RECORD).is_file(),
            "an unlocked image finishes normally"
        );
        let backup = temp.path().join("bin").join(&record.backup_name);
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&backup)
            .unwrap();
        let deferred = defer_after_handoff(&executable).unwrap().unwrap();
        assert!(deferred.ends_with(Path::new("bin").join(&record.backup_name)));
        assert!(
            !temp.path().join(RECORD).exists(),
            "the older updater sees nothing to finish"
        );
        assert!(backup.exists(), "the running image stays");
        assert!(load(&executable, None).unwrap().is_none());
        assert!(backup.exists(), "still held: kept for a later run");
        drop(holder);
        // The next run (any finish) removes the image the record named.
        assert!(load(&executable, None).unwrap().is_none());
        assert!(!backup.exists());
        assert_eq!(fs::read(&executable).unwrap(), b"new image");
    }

    /// Upgrade contract U1 (OV170-090): a pending replacement whose retired image another
    /// process still holds, or a record that cannot be read, never stops `hive update` before
    /// the handoff. The record stays for a later retry.
    #[cfg(windows)]
    #[test]
    fn update_continues_with_a_pending_direct_replacement_record() {
        use std::os::windows::fs::OpenOptionsExt;
        let (temp, executable, record) = fixture();
        let user = crate::test_tempdir();
        let backup = temp.path().join("bin").join(&record.backup_name);
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&backup)
            .unwrap();
        crate::update_activation::resume_direct_replacement(&executable);
        assert!(temp.path().join(RECORD).exists());
        assert!(backup.exists());
        drop(holder);
        fs::write(temp.path().join(RECORD), b"{broken").unwrap();
        crate::update_activation::resume_direct_replacement(&executable);
        // The unreadable record is set aside, not deleted.
        assert!(!temp.path().join(RECORD).exists());
        let retired = fs::read_dir(temp.path().join(RETIRED))
            .unwrap()
            .next()
            .unwrap();
        assert_eq!(fs::read(retired.unwrap().path()).unwrap(), b"{broken");
        assert!(!user.path().join(".hive").exists());
    }

    #[test]
    fn changed_backup_active_image_or_confirmation_is_preserved_and_foreign_records_retire() {
        for change in ["backup", "active", "scope", "confirmation", "root"] {
            let (temp, executable, mut record) = fixture();
            if change == "backup" {
                fs::write(
                    temp.path().join("bin").join(&record.backup_name),
                    b"changed",
                )
                .unwrap();
            }
            if change == "active" {
                fs::write(&executable, b"changed").unwrap();
            }
            if change == "scope" {
                record.backup_name = "../neighbor.txt".into();
                fs::write(
                    temp.path().join(RECORD),
                    serde_json::to_vec(&record).unwrap(),
                )
                .unwrap();
            }
            if change == "root" {
                record.prefix_identity = sha256_digest(b"another prefix");
                fs::write(
                    temp.path().join(RECORD),
                    serde_json::to_vec(&record).unwrap(),
                )
                .unwrap();
            }
            let record_bytes = fs::read(temp.path().join(RECORD)).unwrap();
            let confirmation = (change == "confirmation").then_some("sha256:wrong");
            if matches!(change, "scope" | "root") {
                // Upgrade contract U4/U5: an unreadable or unattributable record is set aside
                // silently and never blocks; its files stay.
                assert!(
                    load(&executable, confirmation).unwrap().is_none(),
                    "{change}"
                );
                assert!(!temp.path().join(RECORD).exists());
                let retired: Vec<_> = fs::read_dir(temp.path().join(RETIRED))
                    .unwrap()
                    .map(|entry| fs::read(entry.unwrap().path()).unwrap())
                    .collect();
                assert_eq!(retired, vec![record_bytes.clone()]);
                assert!(temp
                    .path()
                    .join("bin")
                    .join(".hive-replace-backup-".to_owned() + &"a".repeat(32))
                    .exists());
            } else {
                assert!(load(&executable, confirmation).is_err(), "{change}");
                assert_eq!(fs::read(temp.path().join(RECORD)).unwrap(), record_bytes);
            }
            assert_eq!(
                fs::read(temp.path().join("bin/neighbor.txt")).unwrap(),
                b"preserve user content"
            );
        }
    }

    /// A record written by a 0.16 installer carries the old device and inode identity. It is
    /// still accepted, so the pending cleanup finishes instead of being set aside.
    #[test]
    fn a_legacy_device_bound_prefix_identity_is_still_accepted() {
        let (temp, executable, mut record) = fixture();
        record.prefix_identity = legacy_prefix_identity(
            &crate::user_install::open_user_root_for_setup(temp.path()).unwrap(),
        )
        .unwrap();
        fs::write(
            temp.path().join(RECORD),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        assert!(load(&executable, None).unwrap().is_some());
    }

    /// Retired records are swept once their image is gone or unlocked; a changed image stays.
    #[test]
    fn retired_records_are_swept_best_effort() {
        let (temp, executable, record) = fixture();
        let bytes = fs::read(temp.path().join(RECORD)).unwrap();
        fs::remove_file(temp.path().join(RECORD)).unwrap();
        fs::create_dir_all(temp.path().join(RETIRED)).unwrap();
        fs::write(temp.path().join(RETIRED).join("a.json"), &bytes).unwrap();
        let backup = temp.path().join("bin").join(&record.backup_name);
        fs::write(&backup, b"changed image").unwrap();
        assert!(load(&executable, None).unwrap().is_none());
        assert!(backup.exists());
        assert!(temp.path().join(RETIRED).join("a.json").exists());
        fs::write(&backup, b"old image").unwrap();
        assert!(load(&executable, None).unwrap().is_none());
        assert!(!backup.exists());
        assert!(!temp.path().join(RETIRED).join("a.json").exists());
    }

    #[test]
    fn published_core_finishes_its_exact_pending_install_receipt_before_cleanup() {
        let (temp, executable, record) = fixture();
        let after = fs::read(temp.path().join(RECEIPT)).unwrap();
        fs::write(temp.path().join(INSTALL_PENDING), &after).unwrap();
        fs::write(
            temp.path().join(RECEIPT),
            receipt(&record.before_package_version, &record.before_sha256),
        )
        .unwrap();
        finish_loaded(load(&executable, None).unwrap(), false).unwrap();
        assert_eq!(fs::read(temp.path().join(RECEIPT)).unwrap(), after);
        assert!(!temp.path().join(INSTALL_PENDING).exists());
        assert!(!temp.path().join(RECORD).exists());
    }

    #[test]
    fn an_unpublished_replacement_retires_only_its_preparation_records() {
        let (temp, executable, record) = fixture();
        fs::write(
            temp.path().join(INSTALL_PENDING),
            fs::read(temp.path().join(RECEIPT)).unwrap(),
        )
        .unwrap();
        fs::write(
            temp.path().join(RECEIPT),
            receipt(&record.before_package_version, &record.before_sha256),
        )
        .unwrap();
        fs::write(&executable, b"old image").unwrap();
        fs::remove_file(temp.path().join("bin").join(record.backup_name)).unwrap();
        assert!(load(&executable, None).unwrap().is_none());
        assert_eq!(fs::read(&executable).unwrap(), b"old image");
        assert!(!temp.path().join(INSTALL_PENDING).exists());
        assert!(!temp.path().join(RECORD).exists());
    }

    #[test]
    fn interrupted_backup_and_record_removal_reuse_the_existing_file_recovery() {
        for record_removal in [false, true] {
            let (temp, executable, record) = fixture();
            let cap = crate::user_install::open_user_root_for_setup(temp.path()).unwrap();
            let backup = Path::new("bin").join(&record.backup_name);
            let (path, bytes) = if record_removal {
                fs::remove_file(temp.path().join(&backup)).unwrap();
                (
                    PathBuf::from(RECORD),
                    fs::read(temp.path().join(RECORD)).unwrap(),
                )
            } else {
                (backup.clone(), b"old image".to_vec())
            };
            crate::user_install::interrupt_setup_remove(&cap, &path, &bytes);
            finish_loaded(load(&executable, None).unwrap(), false).unwrap();
            assert!(!temp.path().join(backup).exists());
            assert!(!temp.path().join(RECORD).exists());
            assert!(
                crate::user_install::inspect_setup_write_claim(&cap, &path, MAX_BINARY_BYTES)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_live_cleanup_claim_is_not_recovered_by_a_second_command() {
        let (temp, executable, record) = fixture();
        let pending = load(&executable, None).unwrap().unwrap();
        let backup = pending.backup();
        crate::user_install::interrupt_setup_remove(&pending.root, &backup, b"old image");
        assert!(load(&executable, None).is_err());
        assert!(crate::user_install::inspect_setup_write_claim(
            &pending.root,
            &backup,
            MAX_BINARY_BYTES
        )
        .unwrap()
        .is_some());
        drop(pending);
        assert!(!temp.path().join(LEASE).exists());
        finish_loaded(load(&executable, None).unwrap(), false).unwrap();
        assert!(!temp.path().join("bin").join(record.backup_name).exists());
        assert!(!temp.path().join(RECORD).exists());
        assert!(!temp.path().join(LEASE).exists());
    }

    #[cfg(windows)]
    #[test]
    fn an_existing_lease_leaf_is_preserved_without_recovery() {
        let (temp, executable, _) = fixture();
        fs::write(temp.path().join(LEASE), b"foreign content").unwrap();
        let before = fs::read(temp.path().join(RECORD)).unwrap();
        assert!(load(&executable, None).is_err());
        assert_eq!(
            fs::read(temp.path().join(LEASE)).unwrap(),
            b"foreign content"
        );
        assert_eq!(fs::read(temp.path().join(RECORD)).unwrap(), before);
    }

    fn roots(prefix: &Path) -> crate::cleanup::Roots {
        crate::cleanup::Roots {
            hive: Vec::new(),
            prefix: Some(prefix.to_path_buf()),
            temp: None,
        }
    }

    fn sweep_now(prefix: &Path, apply: bool) -> crate::cleanup::Report {
        crate::cleanup::run(&roots(prefix), std::time::SystemTime::now(), apply, 100)
    }

    /// OV170-421: what an `npx` rescue leaves. The record alone, or with the old program when a
    /// command ran from it. The next ordinary command removes both, also a cut-off removal.
    #[test]
    fn an_ordinary_command_finishes_a_published_replacement() {
        for left in ["record", "program", "claimed program"] {
            let (temp, executable, record) = fixture();
            let backup = temp.path().join("bin").join(&record.backup_name);
            match left {
                "record" => fs::remove_file(&backup).unwrap(),
                "program" => {}
                _ => fs::rename(&backup, claim_of(&temp, &record.backup_name)).unwrap(),
            }
            let shown = sweep_now(temp.path(), false);
            assert!(!shown.candidates.is_empty(), "{left}");
            assert!(shown.pending.is_empty(), "{left}: {:?}", shown.pending);
            assert!(
                temp.path().join(RECORD).exists(),
                "a preview changes nothing"
            );

            let swept = sweep_now(temp.path(), true);
            assert_eq!(swept.removed.len(), shown.candidates.len(), "{left}");
            assert!(!temp.path().join(RECORD).exists(), "{left}");
            let mut names = fs::read_dir(temp.path().join("bin"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["hive.exe", "neighbor.txt"], "{left}");
            assert_eq!(fs::read(&executable).unwrap(), b"new image");
            assert!(sweep_now(temp.path(), true).removed.is_empty(), "{left}");
        }
    }

    /// OV170-421: an installer between its steps, one that was cut off, an update that runs and
    /// files that are not what the record says keep every file.
    #[test]
    fn an_ordinary_command_leaves_an_unfinished_replacement_alone() {
        for case in [
            "before the swap",
            "before the receipt",
            "receipt still waits",
            "running update",
            "changed program",
            "changed old program",
            "another prefix",
            "broken record",
        ] {
            let (temp, executable, mut record) = fixture();
            let share = temp.path().join("share/aigent-hive");
            let backup = temp.path().join("bin").join(&record.backup_name);
            let old = receipt(&record.before_package_version, &record.before_sha256);
            let new = receipt(&record.after_package_version, &record.after_sha256);
            let mut lock = None;
            match case {
                "before the swap" => {
                    fs::rename(&backup, &executable).unwrap();
                    fs::write(temp.path().join(RECEIPT), old).unwrap();
                    fs::write(temp.path().join(INSTALL_PENDING), new).unwrap();
                }
                "before the receipt" => {
                    fs::write(temp.path().join(RECEIPT), old).unwrap();
                    fs::write(temp.path().join(INSTALL_PENDING), new).unwrap();
                }
                "receipt still waits" => fs::write(temp.path().join(INSTALL_PENDING), new).unwrap(),
                "running update" => {
                    let file = fs::File::create(share.join(".aigent-hive-update.lock")).unwrap();
                    file.lock().unwrap();
                    lock = Some(file);
                }
                "changed program" => fs::write(&executable, b"changed").unwrap(),
                "changed old program" => fs::write(&backup, b"changed").unwrap(),
                "another prefix" => {
                    record.prefix_identity = sha256_digest(b"another prefix");
                    let bytes = serde_json::to_vec(&record).unwrap();
                    fs::write(temp.path().join(RECORD), bytes).unwrap();
                }
                _ => fs::write(temp.path().join(RECORD), b"{broken").unwrap(),
            }
            let files = || {
                ["bin", "share/aigent-hive"]
                    .into_iter()
                    .flat_map(|folder| fs::read_dir(temp.path().join(folder)).unwrap())
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| path.extension().is_none_or(|end| end != "lock"))
                    .map(|path| (path.clone(), fs::read(&path).unwrap()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            };
            let before = files();
            let report = sweep_now(temp.path(), true);
            assert!(report.removed.is_empty(), "{case}: {:?}", report.removed);
            assert!(!report.pending.is_empty(), "{case}");
            assert_eq!(files(), before, "{case}");
            drop(lock);
        }
    }

    /// OV170-421: an old program that still runs stays with its record and is listed; the next
    /// command after it ended removes both. A program that runs cannot be opened for writing.
    #[test]
    fn an_old_program_in_use_stays_with_its_record() {
        let (temp, _, record) = fixture();
        let backup = temp.path().join("bin").join(&record.backup_name);
        #[cfg(windows)]
        let holder = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&backup)
                .unwrap()
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&backup, fs::Permissions::from_mode(0o444)).unwrap();
            if fs::OpenOptions::new().write(true).open(&backup).is_ok() {
                eprintln!("skipped: this account (root) writes a file without permission");
                return;
            }
        }
        for apply in [true, false] {
            let report = sweep_now(temp.path(), apply);
            assert!(report.removed.is_empty() && report.candidates.is_empty());
            assert_eq!(report.pending.len(), 1, "{:?}", report.pending);
            assert_eq!(report.pending[0]["running"], true);
            assert_eq!(report.pending[0]["bytes"], 9);
        }
        assert!(backup.exists() && temp.path().join(RECORD).exists());
        #[cfg(windows)]
        drop(holder);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&backup, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(sweep_now(temp.path(), true).removed.len(), 2);
        assert!(!backup.exists() && !temp.path().join(RECORD).exists());
    }

    /// The set-aside record of `fixture` and its image, as an update leaves them.
    fn retired_fixture() -> (tempfile::TempDir, PathBuf, Record, PathBuf) {
        let (temp, executable, record) = fixture();
        let retired = temp.path().join(RETIRED).join("a.json");
        fs::create_dir_all(retired.parent().unwrap()).unwrap();
        fs::rename(temp.path().join(RECORD), &retired).unwrap();
        (temp, executable, record, retired)
    }

    fn claim_of(temp: &tempfile::TempDir, name: &str) -> PathBuf {
        let folder = crate::user_install::claim_name(&Path::new("bin").join(name));
        let folder = temp.path().join("bin").join(folder);
        fs::create_dir_all(&folder).unwrap();
        folder.join("claimed.bin")
    }

    /// OV170-393: a program that runs can be renamed but not deleted. The image stays under its
    /// name with its record, `hive storage` lists it, and a later command removes both.
    #[cfg(windows)]
    #[test]
    fn a_running_retired_image_keeps_its_record_until_a_later_command_removes_both() {
        use std::os::windows::process::CommandExt;
        let (temp, executable, mut record, retired) = retired_fixture();
        let backup = temp.path().join("bin").join(&record.backup_name);
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        fs::copy(system.join("PING.EXE"), &backup).unwrap();
        record.before_sha256 = sha256_digest(&fs::read(&backup).unwrap());
        fs::write(&retired, serde_json::to_vec(&record).unwrap()).unwrap();
        let mut running = Command::new(&backup)
            .args(["-n", "120", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        let roots = crate::cleanup::Roots {
            hive: Vec::new(),
            prefix: Some(temp.path().to_path_buf()),
            temp: None,
        };
        let now = std::time::SystemTime::now();
        let mut listed = Vec::new();
        for _ in 0..2 {
            assert!(load(&executable, None).unwrap().is_none());
            crate::cleanup::run(&roots, now, true, 100);
            listed.push(crate::cleanup::run(&roots, now, false, 100));
        }
        let kept = (backup.exists(), retired.exists());
        running.kill().unwrap();
        running.wait().unwrap();
        assert_eq!(kept, (true, true));
        for report in listed {
            assert_eq!(report.pending.len(), 1, "{:?}", report.pending);
            assert!(report.pending[0]["path"]
                .as_str()
                .unwrap()
                .ends_with(&record.backup_name));
            assert!(report.pending[0]["bytes"].as_u64().unwrap() > 1000);
            assert!(report.candidates.is_empty(), "{:?}", report.candidates);
        }
        // Windows lets go of an ended program a moment later.
        for _ in 0..50 {
            crate::cleanup::run(&roots, now, true, 100);
            if !backup.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(!backup.exists() && !retired.exists());
        assert_eq!(fs::read(&executable).unwrap(), b"new image");
    }

    /// OV170-393: what 0.17.0-test.15 to test.37 left: the image under a claim name, with its
    /// record (right after such an update) or without one (after the next cleanup).
    #[test]
    fn images_that_earlier_versions_renamed_are_found_and_removed() {
        for with_record in [true, false] {
            let (temp, executable, record, retired) = retired_fixture();
            let claimed = claim_of(&temp, &record.backup_name);
            fs::rename(temp.path().join("bin").join(&record.backup_name), &claimed).unwrap();
            if !with_record {
                fs::remove_file(&retired).unwrap();
            }
            let shown = retired_images::sweep_at(temp.path(), false);
            assert!(shown.iter().any(|item| item.path.ends_with("claimed.bin")
                && item.bytes == 9
                && item.state == State::Removable));
            assert!(claimed.exists(), "a preview changes nothing");
            assert!(load(&executable, None).unwrap().is_none());
            assert!(!claimed.parent().unwrap().exists(), "{with_record}");
            assert!(!retired.exists());
            assert_eq!(fs::read(&executable).unwrap(), b"new image");
            assert!(temp.path().join("bin/neighbor.txt").exists());
        }
    }

    /// Only the exact name with nothing but the image inside is Hive's leftover.
    #[test]
    fn anything_else_beside_the_program_stays() {
        let (temp, executable, record, retired) = retired_fixture();
        let bin = temp.path().join("bin");
        // The record says what the image was; these bytes are something else.
        let changed = claim_of(&temp, &record.backup_name);
        fs::write(&changed, b"not the old image").unwrap();
        let shared = claim_of(&temp, "one");
        fs::write(&shared, b"image").unwrap();
        let mine = shared.with_file_name("mine.txt");
        fs::write(&mine, b"mine").unwrap();
        let mut kept = vec![changed, shared, mine];
        for name in [
            ".hive-user-claim-notes".to_owned(),
            format!(".hive-user-claim-{}", "A".repeat(64)),
            format!(".hive-user-claim-{}x", "a".repeat(64)),
        ] {
            fs::create_dir_all(bin.join(&name)).unwrap();
            kept.push(bin.join(name).join("claimed.bin"));
            fs::write(kept.last().unwrap(), b"user").unwrap();
        }
        // A link with Hive's exact name leads to a folder of the user.
        let outside = crate::test_tempdir();
        fs::write(outside.path().join("claimed.bin"), b"user").unwrap();
        let link = claim_of(&temp, "two").parent().unwrap().to_path_buf();
        fs::remove_dir(&link).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        #[cfg(windows)]
        assert!(Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&link, &outside.path().to_path_buf()])
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success());
        kept.push(outside.path().join("claimed.bin"));
        assert!(load(&executable, None).unwrap().is_none());
        for path in &kept {
            assert!(path.exists(), "{}", path.display());
        }
        assert!(fs::symlink_metadata(&link).is_ok());
        assert!(retired.exists(), "its image is not gone");
        let waiting = retired_images::sweep_at(temp.path(), true);
        assert_eq!(waiting.len(), 3, "{waiting:?}");
        assert!(waiting
            .iter()
            .all(|item| matches!(item.state, State::Kept(_))));
    }

    /// OV170-393: the image of a replacement that `hive update` still finishes belongs to that
    /// update, also while it is renamed. Any size of it is finished there.
    #[test]
    fn the_image_of_an_unfinished_replacement_is_left_to_the_update() {
        let (temp, executable, mut record) = fixture();
        let image = vec![7_u8; 17 * 1024 * 1024];
        record.before_sha256 = sha256_digest(&image);
        fs::write(
            temp.path().join(RECORD),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        fs::remove_file(temp.path().join("bin").join(&record.backup_name)).unwrap();
        let claimed = claim_of(&temp, &record.backup_name);
        fs::write(&claimed, &image).unwrap();
        let items = retired_images::sweep_at(temp.path(), true);
        assert!(matches!(items[..], [ref item] if matches!(item.state, State::Kept(_))));
        assert!(claimed.exists());
        let finished = finish_loaded(load(&executable, None).unwrap(), false)
            .unwrap()
            .unwrap();
        assert_eq!(finished["state"], "complete");
        assert!(!claimed.parent().unwrap().exists());
        assert!(!temp.path().join(RECORD).exists());
    }
}
