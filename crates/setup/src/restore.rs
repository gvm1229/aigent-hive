//! Bringing a copy back. That is a change too, so it starts with a copy of the present state.

use std::fs;
use std::path::{Component, Path, PathBuf};

use hive_core::Settings;

use crate::backup::{KEPT, backup_except, copies, list, parent};
use crate::{Computer, files};

/// One copy to choose from.
#[derive(Debug, PartialEq, Eq)]
pub struct Copy {
    pub name: String,
    /// Seconds since 1970.
    pub time: u64,
    pub files: usize,
}

/// Every copy, newest first.
pub fn backups(computer: &Computer) -> Result<Vec<Copy>, String> {
    let mut found = Vec::new();
    for copy in copies(&parent(computer)?)?.into_iter().rev() {
        let mut held = Vec::new();
        list(&copy.folder, &mut held)?;
        let name = copy.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        found.push(Copy { name, time: copy.time, files: held.len() });
    }
    Ok(found)
}

/// Brings Hive's data back as it was in the copy `name`, or only `path`, a file or folder in
/// it. Returns how many files changed and where the state from just before is.
pub fn restore(
    computer: &Computer,
    name: &str,
    path: Option<&Path>,
) -> Result<(usize, Option<PathBuf>), String> {
    let plain = |path: &Path| path.components().all(|c| matches!(c, Component::Normal(_)));
    let copy = parent(computer)?.join(name);
    if !name.starts_with("copy-") || !plain(Path::new(name)) || !copy.is_dir() {
        return Err(format!("there is no copy {name}; see `hive backup list`"));
    }
    let wanted = match path {
        Some(path) if !plain(path) => {
            return Err(files::at(path, "name a file as it is in the copy"));
        }
        Some(path) if !copy.join(path).exists() => {
            return Err(files::at(path, format!("is not in {name}")));
        }
        Some(path) => vec![path.to_owned()],
        None => {
            let hive = computer.hive.strip_prefix(&computer.home);
            let hive = hive.map_err(|_| "HIVE_HOME is outside your home; name a path")?;
            // What the copy leaves out, such as confidential facts, is not old. It is untouched.
            // Nor are confidential facts when no copy of the present ones would be made.
            let settings = Settings::read(&computer.hive).unwrap_or_default();
            KEPT.iter()
                .filter(|name| settings.backup_confidential || **name != "private")
                .map(|name| hive.join(name))
                .filter(|path| copy.join(path).exists())
                .collect()
        }
    };
    let before = backup_except(computer, Some(&copy))?;
    if !copy.is_dir() {
        // The newest copy is the present state, and only got a new date.
        return Ok((0, before));
    }
    let mut changed = 0;
    for path in wanted {
        let (mut old, mut now) = (Vec::new(), Vec::new());
        list(&copy.join(&path), &mut old)?;
        list(&computer.home.join(&path), &mut now)?;
        now.retain(|file| !file.ends_with("lock"));
        for file in &now {
            let inside = file.strip_prefix(&computer.home).unwrap_or(file);
            if !copy.join(inside).exists() {
                fs::remove_file(file).map_err(|e| files::at(file, e))?;
                changed += 1;
            }
        }
        for file in &old {
            let target = computer.home.join(file.strip_prefix(&copy).unwrap_or(file));
            let text = fs::read(file).map_err(|e| files::at(file, e))?;
            if fs::read(&target).is_ok_and(|present| present == text) {
                continue;
            }
            files::write(&target, &text)?;
            changed += 1;
        }
    }
    Ok((changed, before))
}
