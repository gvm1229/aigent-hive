//! Copies of the user's data, made before anything that is hard to undo and once a day.
//! Old copies go when there are too many or they take too much space.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use hive_core::Settings;
use hive_knowledge::{Sensitive, sensitive};
use serde_json::Value;

use crate::{Computer, files};

/// What a copy holds from Hive's own folder.
pub(crate) const KEPT: [&str; 5] =
    ["settings.toml", "projects", "knowledge", "private", "checklists"];
const MOST_COPIES: usize = 10;
const DAY: u64 = 24 * 60 * 60;
/// Every copy starts under this name, so only one runs at a time and a broken one never counts.
const UNFINISHED: &str = "copy-unfinished";

/// A complete copy. `time` is when the data was last seen to be the same as in it.
pub(crate) struct Copied {
    pub time: u64,
    pub folder: PathBuf,
}

/// Copies the user's data and the hosts' hook files, then removes copies over the limit.
/// When nothing changed since the newest copy, that one only gets a new date.
/// `None` means there is nothing to copy yet.
pub fn backup(computer: &Computer) -> Result<Option<PathBuf>, String> {
    backup_except(computer, None)
}

/// Like `backup`, and never removes the copy `needed`.
pub(crate) fn backup_except(
    computer: &Computer,
    needed: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    sweep(computer)?;
    let wanted = wanted(computer)?;
    if wanted.is_empty() {
        return Ok(None);
    }
    let parent = parent(computer)?;
    files::make(&parent)?;
    let work = begin(computer, &parent)?;
    let result = finish(computer, &parent, &work, &wanted, needed);
    if result.is_err() {
        // Best effort: the first error is the one to show.
        let _ = fs::remove_dir_all(&work);
    }
    result.map(Some)
}

/// True when the newest copy is more than a day old and there is something to copy.
pub fn backup_due(computer: &Computer) -> Result<bool, String> {
    let newest = copies(&parent(computer)?)?.pop().map_or(0, |copy| copy.time);
    let any = KEPT.iter().any(|name| computer.hive.join(name).exists());
    Ok(any && computer.now.saturating_sub(newest) >= DAY)
}

/// How many copies there are, their size in bytes, and when the newest was made.
pub(crate) fn summary(computer: &Computer) -> Result<Option<(usize, u64, u64)>, String> {
    let copies = copies(&parent(computer)?)?;
    let Some(newest) = copies.last().map(|copy| copy.time) else { return Ok(None) };
    let mut bytes = 0;
    for copy in &copies {
        bytes += size(&copy.folder)?;
    }
    Ok(Some((copies.len(), bytes, newest)))
}

fn begin(computer: &Computer, parent: &Path) -> Result<PathBuf, String> {
    let work = parent.join(UNFINISHED);
    for _ in 0..2 {
        match fs::create_dir(&work) {
            Ok(()) => return Ok(work),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let started = fs::metadata(&work).and_then(|m| m.modified());
                let started = started.map_err(|e| files::at(&work, e))?;
                let now = UNIX_EPOCH + Duration::from_secs(computer.now);
                if now.duration_since(started).is_ok_and(|age| age.as_secs() > 60 * 60) {
                    fs::remove_dir_all(&work).map_err(|e| files::at(&work, e))?;
                } else {
                    return Err(files::at(&work, "another backup is running; try again soon"));
                }
            }
            Err(error) => return Err(files::at(&work, error)),
        }
    }
    Err(files::at(&work, "another backup is running; try again soon"))
}

fn finish(
    computer: &Computer,
    parent: &Path,
    work: &Path,
    wanted: &[PathBuf],
    needed: Option<&Path>,
) -> Result<PathBuf, String> {
    let mut copies = copies(parent)?;
    let mut time = computer.now;
    while parent.join(name(time)).exists() {
        time += 1;
    }
    let folder = parent.join(name(time));
    let ready = match copies.pop() {
        Some(newest) if same(computer, wanted, &newest.folder)? => {
            fs::remove_dir(work).map_err(|e| files::at(work, e))?;
            newest.folder
        }
        newest => {
            copies.extend(newest);
            for file in wanted {
                let to = place(&computer.home, work, file);
                files::make(to.parent().unwrap_or(work))?;
                match fs::copy(file, &to) {
                    Ok(_) => {}
                    // Another session may replace a file while this runs.
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(files::at(file, error)),
                }
            }
            work.to_owned()
        }
    };
    fs::rename(&ready, &folder).map_err(|e| files::at(&ready, e))?;
    copies.retain(|copy| Some(copy.folder.as_path()) != needed);
    let limit = Settings::read(&computer.hive).unwrap_or_default().backup_limit_mb;
    prune(copies, size(&folder)?, limit.saturating_mul(1024 * 1024))?;
    Ok(folder)
}

/// Removes the oldest copies. The one just made, of `used` bytes, always stays.
fn prune(older: Vec<Copied>, mut used: u64, limit: u64) -> Result<(), String> {
    for (index, copy) in older.into_iter().rev().enumerate() {
        used = used.saturating_add(size(&copy.folder)?);
        if index + 1 >= MOST_COPIES || used > limit {
            fs::remove_dir_all(&copy.folder).map_err(|e| files::at(&copy.folder, e))?;
        }
    }
    Ok(())
}

/// Every complete copy, oldest first. Other folders in there are not Hive's to remove.
pub(crate) fn copies(parent: &Path) -> Result<Vec<Copied>, String> {
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(files::at(parent, error)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let folder = entry.map_err(|e| files::at(parent, e))?.path();
        let time = folder.file_name().and_then(|n| n.to_str()?.strip_prefix("copy-")?.parse().ok());
        if let Some(time) = time {
            found.push(Copied { time, folder });
        }
    }
    found.sort_by_key(|copy| copy.time);
    Ok(found)
}

fn name(time: u64) -> String {
    format!("copy-{time}")
}

/// The folder that holds the copies.
pub(crate) fn parent(computer: &Computer) -> Result<PathBuf, String> {
    // Settings that cannot be read must not stop a backup of them.
    let place = Settings::read(&computer.hive).unwrap_or_default().backup_place;
    match place {
        Some(place) if !place.is_dir() => {
            Err(files::at(&place, "the folder for backups is gone; is its drive connected?"))
        }
        Some(place) => Ok(place.join("hive-backups")),
        None => Ok(home_parent(computer)),
    }
}

fn home_parent(computer: &Computer) -> PathBuf {
    computer.home.join("hive-backups")
}

/// Removes files that a broken write left behind a day ago.
fn sweep(computer: &Computer) -> Result<(), String> {
    let mut found = Vec::new();
    for name in KEPT.iter().chain(&["local"]) {
        list(&computer.hive.join(name), &mut found)?;
    }
    for file in found.iter().filter(|file| file.extension().is_some_and(|e| e == "next")) {
        let age = fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|time| {
            (UNIX_EPOCH + Duration::from_secs(computer.now)).duration_since(time).ok()
        });
        if age.is_some_and(|age| age.as_secs() >= DAY) {
            fs::remove_file(file).map_err(|e| files::at(file, e))?;
        }
    }
    Ok(())
}

/// The bytes of everything Hive keeps, without copies.
pub(crate) fn used(computer: &Computer) -> Result<u64, String> {
    size(&computer.hive)
}

fn wanted(computer: &Computer) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let confidential = Settings::read(&computer.hive).unwrap_or_default().backup_confidential;
    for name in KEPT.iter().filter(|name| confidential || **name != "private") {
        list(&computer.hive.join(name), &mut found)?;
    }
    for (host, folder) in computer.hosts() {
        let file = host.hooks_file(&folder);
        if !holds_keys(&file) {
            list(&file, &mut found)?;
        }
    }
    // Locks hold nothing, and Windows does not let others read one that is taken.
    found.retain(|file| !file.ends_with("lock"));
    Ok(found)
}

/// Whether a host's own file has a key or password in it, as some keep them beside the hooks. Such a
/// file is never copied: Hive stores no keys.
pub(crate) fn holds_keys(file: &Path) -> bool {
    fn names_one(value: &Value) -> bool {
        let words = ["token", "secret", "password", "apikey", "api_key", "api-key", "credential"];
        match value {
            Value::Object(fields) => fields.iter().any(|(name, value)| {
                let name = name.to_lowercase();
                let filled = value.as_str().is_some_and(|text| !text.is_empty());
                filled && words.iter().any(|word| name.contains(word)) || names_one(value)
            }),
            Value::Array(items) => items.iter().any(names_one),
            _ => false,
        }
    }
    let Ok(text) = fs::read_to_string(file) else { return false };
    matches!(sensitive(&text), Some(Sensitive::Secret(_)))
        || serde_json::from_str(text.trim_start_matches('\u{feff}')).is_ok_and(|v| names_one(&v))
}

/// Adds every file at or under `path`. Links are left out.
pub(crate) fn list(path: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let kind = match fs::symlink_metadata(path) {
        Ok(kind) => kind,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(files::at(path, error)),
    };
    if kind.is_dir() {
        for entry in fs::read_dir(path).map_err(|e| files::at(path, e))? {
            list(&entry.map_err(|e| files::at(path, e))?.path(), found)?;
        }
    } else if kind.is_file() {
        found.push(path.to_owned());
    }
    Ok(())
}

fn same(computer: &Computer, wanted: &[PathBuf], copy: &Path) -> Result<bool, String> {
    let mut held = Vec::new();
    list(copy, &mut held)?;
    if held.len() != wanted.len() {
        return Ok(false);
    }
    // A file that cannot be compared counts as changed, and the copy then reports the reason.
    let equal = |file: &PathBuf| {
        let old = place(&computer.home, copy, file);
        matches!((fs::read(file), fs::read(old)), (Ok(new), Ok(old)) if new == old)
    };
    Ok(wanted.iter().all(equal))
}

fn size(folder: &Path) -> Result<u64, String> {
    let mut held = Vec::new();
    list(folder, &mut held)?;
    let length =
        |file: &PathBuf| fs::metadata(file).map(|m| m.len()).map_err(|e| files::at(file, e));
    held.iter().map(length).sum()
}

/// Where `path` goes in a backup, whose layout mirrors the home folder.
fn place(home: &Path, backup: &Path, path: &Path) -> PathBuf {
    match path.strip_prefix(home) {
        Ok(inside) => backup.join(inside),
        Err(_) => {
            // Drops the drive or root, so two files of the same name stay apart.
            let parts = path.components().filter(|c| matches!(c, std::path::Component::Normal(_)));
            backup.join("elsewhere").join(parts.collect::<PathBuf>())
        }
    }
}

/// Every entry under a path, links too.
fn count(path: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    found.push(path.to_owned());
    if fs::symlink_metadata(path).is_ok_and(|kind| kind.is_dir()) {
        for entry in fs::read_dir(path).map_err(|e| files::at(path, e))? {
            count(&entry.map_err(|e| files::at(path, e))?.path(), found)?;
        }
    }
    Ok(())
}

/// A folder for things that `import` moves away. It holds the only copy, so Hive never removes it.
pub(crate) struct Moved {
    pub folder: PathBuf,
    home: PathBuf,
}

impl Moved {
    pub fn new(computer: &Computer) -> Result<Self, String> {
        // Always in the home folder: a file cannot simply be moved to another drive.
        let parent = home_parent(computer);
        files::make(&parent)?;
        for attempt in 0..100 {
            let folder = parent.join(format!("moved-{}-{attempt}", computer.now));
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Self { folder, home: computer.home.clone() }),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(files::at(&folder, error)),
            }
        }
        Err(files::at(&parent, "too many backups in one second"))
    }

    pub fn copy(&self, path: &Path) -> Result<(), String> {
        files::copy(path, &place(&self.home, &self.folder, path))
    }

    pub fn take(&self, path: &Path) -> Result<(), String> {
        let place = place(&self.home, &self.folder, path);
        files::make(place.parent().unwrap_or(&self.folder))?;
        if fs::rename(path, &place).is_ok() {
            return Ok(());
        }
        // A project may be on another drive, where nothing can simply be moved from.
        files::copy(path, &place)?;
        let (mut before, mut after) = (Vec::new(), Vec::new());
        count(path, &mut before)?;
        count(&place, &mut after)?;
        if before.len() != after.len() {
            return Err(files::at(path, "holds links, so move it yourself"));
        }
        let kind = fs::symlink_metadata(path).map_err(|e| files::at(path, e))?;
        let gone = if kind.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        gone.map_err(|e| files::at(path, e))
    }
}
