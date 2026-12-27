//! Moving old settings files into `.hive/project.toml` and `.hive/project.lock` (OV170-036).
//!
//! The upgrade engine keeps speaking in old paths. Reads find a moved setting in its new home
//! first (see `read_bounded_optional`). Before a journaled upgrade writes, [`unfold`] moves the
//! stored bytes back to their old files so exactly one copy exists while the journal runs; after
//! it, [`record`] moves them into the new files again and deletes the old files.
//!
//! Every step only moves bytes. When an old file and its stored copy disagree, nothing moves:
//! choosing one would change what the user answered or approved, so a person decides.
use super::sync::{expected_lock, render_settings_head, Range};
use super::{read_physical_bounded, BaseLedger, UpdateError, MAX_LEDGER_BYTES, MAX_LOCK_BYTES};
use cap_std::fs::Dir;
use hive_core::held_file;
use hive_core::held_lock::write_shared_file;
use hive_core::project_store::{
    self, has_conflict_markers, toml_string, Contents, Home, ANSWERS_PATH, LOCK_PATH,
    SETTINGS_PATH, SETTINGS_REGION_MARKER, STORED,
};
use std::fmt::Write as _;
use std::path::Path;

/// Largest `.hive/project.toml`.
pub(super) const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const BACKUP_ROOT: &str = ".hive/backups/project-store";

#[cfg(test)]
thread_local! {
    /// Fail a move after the new files are written and before any old file is deleted.
    pub(super) static FAIL_BEFORE_DELETE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The exact bytes of every file a move can touch, taken before it starts.
pub(super) struct Snapshot {
    settings: Option<Vec<u8>>,
    lock: Option<Vec<u8>>,
    files: Vec<(&'static str, Option<Vec<u8>>)>,
}

/// The same bytes with LF line ends when they are a Hive record: a CRLF checkout of a record
/// holds the same record (OV170-084). The snapshot itself keeps the exact bytes for restore.
fn lf(path: &str, bytes: Option<&[u8]>) -> Option<Vec<u8>> {
    bytes.map(|bytes| project_store::record_line_ends(Path::new(path), bytes.to_vec()))
}

/// Whether a file Hive is about to rewrite was checked out with CRLF line ends.
fn crlf(bytes: Option<&[u8]>) -> bool {
    bytes.is_some_and(|bytes| bytes.windows(2).any(|pair| pair == b"\r\n"))
}

/// Hive renders its records with LF; a CRLF checkout gets CRLF back, so rewriting a file (or a
/// setup that fails after its settings were unfolded) never changes only its line ends.
fn line_ends(text: &str, crlf: bool) -> Vec<u8> {
    if crlf {
        text.replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .into_bytes()
    } else {
        text.as_bytes().to_vec()
    }
}

fn snapshot(dir: &Dir) -> Result<Snapshot, UpdateError> {
    let files = STORED
        .iter()
        .map(|entry| {
            read_physical_bounded(dir, Path::new(entry.path), MAX_LEDGER_BYTES)
                .map(|bytes| (entry.path, bytes))
        })
        .collect::<Result<_, _>>()?;
    Ok(Snapshot {
        settings: read_physical_bounded(dir, Path::new(SETTINGS_PATH), MAX_SETTINGS_BYTES)?,
        lock: read_physical_bounded(dir, Path::new(LOCK_PATH), MAX_LOCK_BYTES)?,
        files,
    })
}

impl Snapshot {
    fn entries(&self) -> impl Iterator<Item = (&str, Option<&[u8]>)> {
        [
            (SETTINGS_PATH, self.settings.as_deref()),
            (LOCK_PATH, self.lock.as_deref()),
        ]
        .into_iter()
        .chain(
            self.files
                .iter()
                .map(|(path, bytes)| (*path, bytes.as_deref())),
        )
    }
}

fn io(path: &str, error: impl std::fmt::Display) -> UpdateError {
    let message = error.to_string();
    if message.contains(held_file::HELD) {
        return UpdateError::Conflict(message);
    }
    UpdateError::Internal(format!(
        "could not move project settings ({path}): {message}"
    ))
}

fn text(bytes: &[u8], path: &str) -> Result<String, UpdateError> {
    String::from_utf8(bytes.to_vec())
        .map_err(|_| UpdateError::Verification(format!("{path} is not UTF-8")))
}

fn write_file(dir: &Dir, path: &str, bytes: &[u8]) -> Result<(), UpdateError> {
    if let Some(parent) = Path::new(path).parent() {
        dir.create_dir_all(parent)
            .map_err(|error| io(path, error))?;
    }
    let temporary = format!("{path}.tmp-store");
    write_shared_file(dir, Path::new(&temporary), bytes)
        .and_then(|()| held_file::wait_for(path, || dir.rename(&temporary, dir, path)))
        .map_err(|error| {
            let _ = dir.remove_file(&temporary);
            io(path, error)
        })
}

fn remove_file(dir: &Dir, path: &str) -> Result<(), UpdateError> {
    match held_file::wait_for(path, || dir.remove_file(path)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io(path, error)),
    }
}

/// Put every file back exactly as the snapshot found it.
pub(super) fn restore(dir: &Dir, snapshot: &Snapshot) -> Result<(), UpdateError> {
    let mut failures = Vec::new();
    for (path, bytes) in snapshot.entries() {
        let outcome = match bytes {
            Some(bytes) => write_file(dir, path, bytes),
            None => remove_file(dir, path),
        };
        if let Err(error) = outcome {
            failures.push(error.to_string());
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(UpdateError::Rollback(format!(
            "project settings could not be restored; copies are in {BACKUP_ROOT}: {}",
            failures.join("; ")
        )))
    }
}

/// Copy the snapshot under `.hive/backups/` (Git-ignored) before anything moves.
fn backup(dir: &Dir, snapshot: &Snapshot) -> Result<String, UpdateError> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let root = format!("{BACKUP_ROOT}/{stamp}-{}", std::process::id());
    for (path, bytes) in snapshot.entries() {
        if let Some(bytes) = bytes {
            write_file(dir, &format!("{root}/{path}"), bytes)?;
        }
    }
    Ok(root)
}

fn remove_backup(dir: &Dir, root: &str) {
    let _ = dir.remove_dir_all(root);
    let _ = dir.remove_dir(BACKUP_ROOT);
    // Leave no empty `.hive/backups/` behind; `remove_dir` keeps it when other backups exist.
    let _ = dir.remove_dir(".hive/backups");
}

/// Run `change`; on failure restore the snapshot. The backup is removed only after success or
/// a complete restore.
fn guarded(
    dir: &Dir,
    snapshot: &Snapshot,
    change: impl FnOnce() -> Result<(), UpdateError>,
) -> Result<(), UpdateError> {
    let root = backup(dir, snapshot)?;
    match change() {
        Ok(()) => {
            remove_backup(dir, &root);
            Ok(())
        }
        Err(error) => {
            restore(dir, snapshot)?;
            remove_backup(dir, &root);
            Err(error)
        }
    }
}

fn stored_in(snapshot: &Snapshot) -> Result<(Contents, Contents), UpdateError> {
    let settings = match lf(SETTINGS_PATH, snapshot.settings.as_deref()).as_deref() {
        Some(bytes) => project_store::settings_contents(&text(bytes, SETTINGS_PATH)?)
            .map_err(UpdateError::Input)?,
        None => Contents::new(),
    };
    let lock = match lf(LOCK_PATH, snapshot.lock.as_deref()).as_deref() {
        Some(bytes) => {
            let lock = text(bytes, LOCK_PATH)?;
            if has_conflict_markers(&lock) {
                return Err(UpdateError::Verification(format!(
                    "{LOCK_PATH} has Git conflict markers; run `hive project sync --target \"<project>\"`"
                )));
            }
            project_store::lock_contents(&lock).map_err(UpdateError::Verification)?
        }
        None => Contents::new(),
    };
    Ok((settings, lock))
}

/// The `project.toml` region Hive rewrites, holding `contents` of the settings-home files.
pub(super) fn render_region(contents: &Contents) -> String {
    let mut text = format!(
        "{SETTINGS_REGION_MARKER}\n\
         # Each section holds the exact text of the file named by path; that file no longer\n\
         # exists. It keeps that file's protection class: Hive changes an answer- or\n\
         # consent-protected section only with your approval.\n\
         \n[sections.setup]\npath = \"{ANSWERS_PATH}\"\nprotection = \"user-answer-protected\"\n\
         # Kept in its own file: Copier reads it as its answers file.\n"
    );
    for entry in STORED.iter().filter(|entry| entry.home == Home::Settings) {
        let _ = write!(
            text,
            "
[sections.{}]
path = \"{}\"
protection = \"{}\"
",
            entry.name, entry.path, entry.protection
        );
        if let Some(content) = contents.get(entry.path) {
            let _ = writeln!(text, "content = {}", toml_string(content));
        }
    }
    text
}

/// Replace the Hive region of `existing` (or the 0.17.0 sections table written before the move)
/// and prove nothing outside `[sections]` changed.
fn replace_region(existing: &str, contents: &Contents) -> Result<String, UpdateError> {
    let lines: Vec<&str> = existing.split_inclusive('\n').collect();
    let start = lines
        .iter()
        .position(|line| line.trim_end() == SETTINGS_REGION_MARKER)
        .or_else(|| {
            lines
                .iter()
                .position(|line| line.starts_with("# These settings keep their own files"))
        })
        .or_else(|| lines.iter().position(|line| line.starts_with("[sections.")))
        .unwrap_or(lines.len());
    let mut text: String = lines[..start].concat();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if !text.is_empty() && !text.ends_with("\n\n") {
        text.push('\n');
    }
    text.push_str(&render_region(contents));
    let outside = |source: &str| -> Result<toml::Table, String> {
        let mut table: toml::Table = toml::from_str(source).map_err(|e| e.message().to_owned())?;
        table.remove("sections");
        Ok(table)
    };
    let kept = match (outside(existing), outside(&text)) {
        (Ok(before), Ok(after)) => before == after,
        _ => false,
    };
    let stored = project_store::settings_contents(&text).ok();
    let wanted: Contents = contents.clone();
    if !kept || stored.as_ref() != Some(&wanted) {
        return Err(UpdateError::Conflict(format!(
            "{SETTINGS_PATH} cannot be rewritten without changing your own settings; \
             keep your entries above the line {SETTINGS_REGION_MARKER:?}"
        )));
    }
    Ok(text)
}

/// What [`unfold`] leaves of a `project.toml`.
pub(super) fn moved_out(settings: &str) -> Option<String> {
    replace_region(settings, &Contents::new()).ok()
}

/// The lock without stored entries: the part before the first `[[stored]]` line.
fn lock_without_stored(lock: &str) -> Result<String, UpdateError> {
    let cut = lock
        .split_inclusive('\n')
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len();
            Some((start, line))
        })
        .find(|(_, line)| line.trim_end() == "[[stored]]")
        .map_or(lock.len(), |(start, _)| start);
    let head = lock[..cut].trim_end_matches('\n').to_owned() + "\n";
    let parsed = project_store::lock_contents(&head).map_err(UpdateError::Verification)?;
    if !parsed.is_empty() {
        return Err(UpdateError::Verification(format!(
            "{LOCK_PATH} stored entries must come last"
        )));
    }
    Ok(head)
}

/// Move stored bytes back to their old files, so a journaled write sees one copy only.
/// Returns the snapshot to restore if the write fails, or `None` when nothing was stored.
pub(super) fn unfold(dir: &Dir) -> Result<Option<Snapshot>, UpdateError> {
    let snapshot = snapshot(dir)?;
    let (settings, lock) = stored_in(&snapshot)?;
    if settings.is_empty() && lock.is_empty() {
        return Ok(None);
    }
    let stored: Contents = settings
        .iter()
        .chain(lock.iter())
        .map(|(k, v)| (*k, v.clone()))
        .collect();
    // A CRLF checkout of a stored record holds the same record, as in `record()` (#407 defect 10).
    let mut differing = Vec::new();
    let mut crlf_files = std::collections::BTreeSet::new();
    for (path, bytes) in &snapshot.files {
        if let (Some(bytes), Some(content)) = (bytes, stored.get(path)) {
            if lf(path, Some(bytes)).as_deref() != Some(content.as_bytes()) {
                differing.push(*path);
            } else if crlf(Some(bytes)) {
                crlf_files.insert(*path);
            }
        }
    }
    if !differing.is_empty() {
        return Err(two_copies(&differing));
    }
    guarded(dir, &snapshot, || {
        for (path, content) in &stored {
            // A CRLF checkout keeps its line ends; only the region in project.toml moves.
            write_file(dir, path, &line_ends(content, crlf_files.contains(path)))?;
        }
        if let Some(bytes) = lf(SETTINGS_PATH, snapshot.settings.as_deref()) {
            let rewritten = replace_region(&text(&bytes, SETTINGS_PATH)?, &Contents::new())?;
            let crlf = crlf(snapshot.settings.as_deref());
            write_file(dir, SETTINGS_PATH, &line_ends(&rewritten, crlf))?;
        }
        if let Some(bytes) = lf(LOCK_PATH, snapshot.lock.as_deref()) {
            let head = lock_without_stored(&text(&bytes, LOCK_PATH)?)?;
            write_file(
                dir,
                LOCK_PATH,
                &line_ends(&head, crlf(snapshot.lock.as_deref())),
            )?;
        }
        Ok(())
    })?;
    Ok(Some(snapshot))
}

/// The refusal [`record`] and [`unfold`] give for a setting held twice with different text,
/// without moving anything. A record that cannot be read is left to the other checks.
pub(super) fn refuse_two_copies(dir: &Dir) -> Result<(), UpdateError> {
    let snapshot = snapshot(dir)?;
    let Ok((settings, lock)) = stored_in(&snapshot) else {
        return Ok(());
    };
    let differing: Vec<&str> = snapshot
        .files
        .iter()
        .filter(|(path, bytes)| {
            let stored = settings.get(path).or_else(|| lock.get(path));
            matches!((bytes, stored), (Some(bytes), Some(stored))
                if lf(path, Some(bytes)).as_deref() != Some(stored.as_bytes()))
        })
        .map(|(path, _)| *path)
        .collect();
    if differing.is_empty() {
        Ok(())
    } else {
        Err(two_copies(&differing))
    }
}

fn two_copies(paths: &[&str]) -> UpdateError {
    let protected: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| {
            project_store::stored(Path::new(path))
                .is_some_and(|entry| entry.protection.starts_with("user-"))
        })
        .collect();
    let what = if protected.is_empty() {
        "Hive records"
    } else {
        "your answers or approvals"
    };
    UpdateError::Conflict(format!(
        "{} exist both as old files and inside {SETTINGS_PATH} or {LOCK_PATH} with different text; \
         they hold {what}, so Hive changes nothing: move the old file out of .hive/ to keep it as your copy, commit that, then run `hive project sync --target \"<project>\"`",
        paths.join(", ")
    ))
}

/// The project roster, written by people and committed with the project.
pub(super) const ROSTER_PATH: &str = ".hive/roster.toml";

/// What [`rename_roster_table`] did with the project roster.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RosterRename {
    /// No roster, or it already uses `[sub_functions]`.
    Unchanged,
    /// The old `[gods]` name became the new one, listed as `(old, new)`; every other byte is
    /// the same.
    Renamed(Vec<(&'static str, &'static str)>),
    /// Left as it was, with the reason and the old names it holds, for a rename by hand.
    Refused(String, Vec<(&'static str, &'static str)>),
}

/// Rename the old `[gods]` table of the project roster to `[sub_functions]` (OV170-072).
///
/// A copy goes to `.hive/backups/project-store/` first and is removed after the new bytes are
/// read back; a failed write puts the old bytes back.
pub(super) fn rename_roster_table(dir: &Dir) -> Result<RosterRename, UpdateError> {
    let Some(bytes) = read_physical_bounded(dir, Path::new(ROSTER_PATH), MAX_SETTINGS_BYTES)?
    else {
        return Ok(RosterRename::Unchanged);
    };
    let Ok(old) = String::from_utf8(bytes.clone()) else {
        return Ok(RosterRename::Refused(
            format!("{ROSTER_PATH} is not UTF-8"),
            hive_core::roster::legacy_names(&String::from_utf8_lossy(&bytes)),
        ));
    };
    let renamed = match hive_core::roster::rename_legacy_table(&old) {
        Ok(None) => return Ok(RosterRename::Unchanged),
        Ok(Some(renamed)) => renamed,
        Err(reason) => {
            return Ok(RosterRename::Refused(
                reason,
                hive_core::roster::legacy_names(&old),
            ))
        }
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let root = format!("{BACKUP_ROOT}/{stamp}-{}", std::process::id());
    write_file(dir, &format!("{root}/{ROSTER_PATH}"), &bytes)?;
    let written =
        write_file(dir, ROSTER_PATH, renamed.as_bytes()).and_then(
            |()| match read_physical_bounded(dir, Path::new(ROSTER_PATH), MAX_SETTINGS_BYTES)? {
                Some(read) if read == renamed.as_bytes() => Ok(()),
                _ => Err(io(ROSTER_PATH, "the renamed roster did not read back")),
            },
        );
    if let Err(error) = written {
        write_file(dir, ROSTER_PATH, &bytes).map_err(|_| {
            UpdateError::Rollback(format!(
                "{ROSTER_PATH} could not be restored; its copy is in {root}"
            ))
        })?;
        remove_backup(dir, &root);
        return Err(error);
    }
    remove_backup(dir, &root);
    Ok(RosterRename::Renamed(hive_core::roster::legacy_names(&old)))
}

/// What [`record`] wrote.
pub(super) struct Recorded {
    pub(super) changed: Vec<String>,
    pub(super) lock: String,
    pub(super) settings_created: bool,
    pub(super) lock_created: bool,
}

/// Move every old settings file into `project.toml`/`project.lock`, write the exact lock, and
/// delete the old files. `range` is used only when `project.toml` does not exist yet.
#[allow(clippy::too_many_lines)]
pub(super) fn record(dir: &Dir, range: Range) -> Result<Recorded, UpdateError> {
    let snapshot = snapshot(dir)?;
    let (settings_stored, lock_stored) = stored_in(&snapshot)?;
    let mut differing = Vec::new();
    let mut settings_contents = Contents::new();
    let mut lock_contents = Contents::new();
    for (entry, (_, physical)) in STORED.iter().zip(&snapshot.files) {
        let stored = match entry.home {
            Home::Settings => settings_stored.get(entry.path),
            Home::Lock => lock_stored.get(entry.path),
        };
        let physical = lf(entry.path, physical.as_deref());
        let content = match (&physical, stored) {
            (Some(bytes), Some(stored)) if bytes != stored.as_bytes() => {
                differing.push(entry.path);
                continue;
            }
            (Some(bytes), _) => text(bytes, entry.path)?,
            (None, Some(stored)) => stored.clone(),
            (None, None) => continue,
        };
        match entry.home {
            Home::Settings => settings_contents.insert(entry.path, content),
            Home::Lock => lock_contents.insert(entry.path, content),
        };
    }
    if !differing.is_empty() {
        return Err(two_copies(&differing));
    }
    // A moved project whose project.toml was deleted lost its answers and approvals with it;
    // writing a fresh one would silently drop them.
    if snapshot.settings.is_none() && !lock_stored.is_empty() && settings_contents.is_empty() {
        return Err(UpdateError::Conflict(format!(
            "{SETTINGS_PATH} is missing, but this project keeps its answers and approvals in it; \
             restore it from Git (git checkout -- {SETTINGS_PATH}), then run `hive project sync --target \"<project>\"`"
        )));
    }
    let ledger_text = lock_contents.get(super::BASE_PATH).ok_or_else(|| {
        UpdateError::Verification("project base is missing; run project setup once".to_owned())
    })?;
    let ledger: BaseLedger = serde_json::from_str(ledger_text)
        .map_err(|error| UpdateError::Verification(format!("invalid project base: {error}")))?;
    let settings_now = lf(SETTINGS_PATH, snapshot.settings.as_deref());
    let lock_now = lf(LOCK_PATH, snapshot.lock.as_deref());
    let settings = match settings_now.as_deref() {
        Some(bytes) => replace_region(&text(bytes, SETTINGS_PATH)?, &settings_contents)?,
        None => render_settings_head(range) + "\n" + &render_region(&settings_contents),
    };
    let range = super::sync::parse_settings(&settings).map_err(UpdateError::Input)?;
    let lock = expected_lock(&ledger, range, &lock_contents);
    let mut changed = Vec::new();
    if settings_now.as_deref() != Some(settings.as_bytes()) {
        changed.push(SETTINGS_PATH.to_owned());
    }
    if lock_now.as_deref() != Some(lock.as_bytes()) {
        changed.push(LOCK_PATH.to_owned());
    }
    let moved: Vec<&str> = snapshot
        .files
        .iter()
        .filter(|(_, bytes)| bytes.is_some())
        .map(|(path, _)| *path)
        .collect();
    changed.extend(moved.iter().map(|path| (*path).to_owned()));
    if changed.is_empty() {
        return Ok(Recorded {
            changed,
            lock,
            settings_created: false,
            lock_created: false,
        });
    }
    guarded(dir, &snapshot, || {
        let settings_crlf = crlf(snapshot.settings.as_deref());
        write_file(dir, SETTINGS_PATH, &line_ends(&settings, settings_crlf))?;
        write_file(
            dir,
            LOCK_PATH,
            &line_ends(&lock, crlf(snapshot.lock.as_deref())),
        )?;
        // Prove the new homes hold every byte before any old file goes away.
        for entry in STORED {
            let wanted = settings_contents
                .get(entry.path)
                .or_else(|| lock_contents.get(entry.path));
            let found = project_store::read_stored(
                Path::new(entry.path),
                |home| read_physical_bounded(dir, home, MAX_LOCK_BYTES),
                UpdateError::Verification,
            )?;
            if found.as_deref() != wanted.map(String::as_bytes) {
                return Err(UpdateError::Verification(format!(
                    "{} did not move exactly; nothing changed",
                    entry.path
                )));
            }
        }
        #[cfg(test)]
        if FAIL_BEFORE_DELETE.with(std::cell::Cell::get) {
            return Err(UpdateError::Internal(
                "injected project settings move failure".to_owned(),
            ));
        }
        for path in &moved {
            remove_file(dir, path)?;
        }
        Ok(())
    })?;
    Ok(Recorded {
        changed,
        lock,
        settings_created: snapshot.settings.is_none(),
        lock_created: snapshot.lock.is_none(),
    })
}

/// The two sides of a lock with Git conflict markers, as (ours, theirs).
fn conflict_sides(text: &str) -> (String, String) {
    #[derive(PartialEq)]
    enum Part {
        Both,
        Ours,
        Base,
        Theirs,
    }
    let (mut ours, mut theirs, mut part) = (String::new(), String::new(), Part::Both);
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if bare.starts_with("<<<<<<<") {
            part = Part::Ours;
        } else if bare.starts_with("|||||||") && part == Part::Ours {
            part = Part::Base;
        } else if (bare == "=======" || bare.starts_with("======= ")) && part != Part::Both {
            part = Part::Theirs;
        } else if bare.starts_with(">>>>>>>") {
            part = Part::Both;
        } else {
            match part {
                Part::Both => {
                    ours.push_str(line);
                    theirs.push_str(line);
                }
                Part::Ours => ours.push_str(line),
                Part::Theirs => theirs.push_str(line),
                Part::Base => {}
            }
        }
    }
    (ours, theirs)
}

/// A lock with Git conflict markers that stores records cannot be recomputed from the files
/// alone, because it holds the base ledger. Keep the side with the newer Hive version (forward
/// only); with equal versions the sides must store the same records. Returns the chosen side
/// and the paths its base ledger manages, without writing.
pub(super) fn choose_conflicted_lock(
    dir: &Dir,
) -> Result<Option<(String, Vec<String>)>, UpdateError> {
    let Some(bytes) = read_physical_bounded(dir, Path::new(LOCK_PATH), MAX_LOCK_BYTES)? else {
        return Ok(None);
    };
    let lock = text(&bytes, LOCK_PATH)?;
    if !has_conflict_markers(&lock) || !lock.contains("[[stored]]") {
        return Ok(None);
    }
    let (ours, theirs) = conflict_sides(&lock);
    let side = |text: &str| -> Option<((u64, u64, u64), Contents)> {
        let table: toml::Table = toml::from_str(text).ok()?;
        let version = super::sync::version(table.get("hive_version")?.as_str()?)?;
        Some((version, project_store::lock_contents(text).ok()?))
    };
    let chosen = match (side(&ours), side(&theirs)) {
        (Some(a), Some(b)) if a.1 == b.1 || a.0 > b.0 => ours,
        (Some(a), Some(b)) if b.0 > a.0 => theirs,
        _ => {
            return Err(UpdateError::Conflict(format!(
                "{LOCK_PATH} has Git conflict markers and both sides store different Hive records \
                 for the same version; keep one side with git checkout --ours or --theirs {LOCK_PATH}, \
                 then run `hive project sync --target \"<project>\"`"
            )))
        }
    };
    let managed = project_store::lock_contents(&chosen)
        .ok()
        .and_then(|contents| {
            serde_json::from_str::<BaseLedger>(contents.get(super::BASE_PATH)?).ok()
        })
        .map_or_else(Vec::new, |ledger| {
            ledger.files.into_iter().map(|file| file.path).collect()
        });
    Ok(Some((chosen, managed)))
}

/// Replace the lock with the chosen side of a conflict, restoring it if the write fails.
pub(super) fn write_resolved_lock(dir: &Dir, chosen: &str) -> Result<(), UpdateError> {
    let snapshot = snapshot(dir)?;
    guarded(dir, &snapshot, || {
        write_file(dir, LOCK_PATH, chosen.as_bytes())
    })
}

#[cfg(test)]
pub(super) fn resolve_conflicted_lock(dir: &Dir) -> Result<bool, UpdateError> {
    let Some((chosen, _)) = choose_conflicted_lock(dir)? else {
        return Ok(false);
    };
    write_resolved_lock(dir, &chosen)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_replacement_keeps_everything_above_it() {
        let mut contents = Contents::new();
        contents.insert(
            ".hive/config/approved-skills.yml",
            "approved: []\n".to_owned(),
        );
        let old = "# mine\nschema_version = 1\n\n[hive]\nrange = \"0.17\"\nextra = 1\n\n\
                   # These settings keep their own files in 0.17.x. Each keeps its protection class:\n\
                   [sections.skills]\npath = \".hive/config/approved-skills.yml\"\nprotection = \"user-consent-protected\"\n";
        let new = replace_region(old, &contents).unwrap();
        assert!(new
            .starts_with("# mine\nschema_version = 1\n\n[hive]\nrange = \"0.17\"\nextra = 1\n\n"));
        assert_eq!(project_store::settings_contents(&new).unwrap(), contents);
        let again = replace_region(&new, &contents).unwrap();
        assert_eq!(again, new);
        let emptied = replace_region(&new, &Contents::new()).unwrap();
        assert_eq!(
            project_store::settings_contents(&emptied).unwrap(),
            Contents::new()
        );
    }

    #[test]
    fn region_replacement_refuses_to_drop_user_entries_below_the_marker() {
        let old = format!(
            "schema_version = 1\n[hive]\nrange = \"0.17\"\n{SETTINGS_REGION_MARKER}\n[mine]\nkeep = true\n"
        );
        assert!(replace_region(&old, &Contents::new()).is_err());
    }

    #[test]
    fn conflict_sides_split_two_and_three_way_markers() {
        let text = "a\n<<<<<<< ours\nb\n||||||| base\nx\n=======\nc\n>>>>>>> theirs\nd\n";
        assert_eq!(
            conflict_sides(text),
            ("a\nb\nd\n".to_owned(), "a\nc\nd\n".to_owned())
        );
    }

    #[test]
    fn stored_entries_are_cut_from_the_lock() {
        let lock = format!(
            "schema_version = 1\n\n[[files]]\npath = \"a\"\ndigest = \"b\"\n\n[[stored]]\npath = \".hive/config/project-base.json\"\ncontent = {}\n",
            toml_string("{}")
        );
        assert_eq!(
            lock_without_stored(&lock).unwrap(),
            "schema_version = 1\n\n[[files]]\npath = \"a\"\ndigest = \"b\"\n"
        );
    }

    // #407 결함 10 재현: a CRLF checkout of an old settings file next to its LF stored copy is
    // the same record (`record()` compares through `lf`), but `unfold()` compares raw bytes.
    #[test]
    fn issue_407_defect_10_unfold_accepts_a_crlf_copy_of_the_stored_record() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::create_dir_all(root.join(".hive/config")).unwrap();
        let approvals = ".hive/config/approved-skills.yml";
        let mut contents = Contents::new();
        contents.insert(approvals, "schema_version: 1\nskills: []\n".to_owned());
        let head = "schema_version = 1\n\n[hive]\nrange = \"0.17\"\n\n";
        std::fs::write(
            root.join(SETTINGS_PATH),
            replace_region(head, &contents).unwrap(),
        )
        .unwrap();
        std::fs::write(root.join(approvals), b"schema_version: 1\r\nskills: []\r\n").unwrap();
        let dir = super::super::open_target_capability(root).unwrap();
        let unfolded = unfold(&dir);
        assert!(unfolded.is_ok(), "{:?}", unfolded.err());
        assert_eq!(
            std::fs::read(root.join(approvals)).unwrap(),
            b"schema_version: 1\r\nskills: []\r\n",
            "a CRLF checkout keeps its line ends"
        );
    }
    // #407 결함 10 재현 끝
}
