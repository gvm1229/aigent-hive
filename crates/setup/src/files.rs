//! File steps that name the path in every error and never leave half a file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

/// Reads a text file. A missing one is empty.
pub fn read(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other.map_err(|e| at(path, e)),
    }
}

/// Replaces a file in one step. A linked file keeps its link.
pub fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    let path =
        if path.exists() { fs::canonicalize(path).map_err(|e| at(path, e))? } else { path.into() };
    make(path.parent().unwrap_or(Path::new("")))?;
    let mut next = path.clone().into_os_string();
    next.push(".hive-next");
    let next = PathBuf::from(next);
    fs::write(&next, text.as_ref()).map_err(|e| at(&next, e))?;
    fs::rename(&next, &path).map_err(|e| at(&path, e))
}

pub fn make(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(|e| at(folder, e))
}

/// Copies a file or folder. Links are left out. An existing file must already be the same.
pub fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let kind = fs::symlink_metadata(from).map_err(|e| at(from, e))?;
    if kind.is_dir() {
        make(to)?;
        for entry in fs::read_dir(from).map_err(|e| at(from, e))? {
            let entry = entry.map_err(|e| at(from, e))?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if kind.is_file() {
        if to.exists() {
            let same =
                fs::read(from).map_err(|e| at(from, e))? == fs::read(to).map_err(|e| at(to, e))?;
            return if same { Ok(()) } else { Err(at(to, "already exists with other content")) };
        }
        make(to.parent().unwrap_or(Path::new("")))?;
        fs::copy(from, to).map_err(|e| at(from, e))?;
    }
    Ok(())
}
