use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bytes up to which a copy is kept.
const LARGEST: u64 = 20 * 1024 * 1024;
/// Folders that are not looked into for files with settings and keys.
const SKIPPED: [&str; 5] = [".git", "node_modules", "target", ".venv", "vendor"];
/// How deep and how many entries that search goes.
const DEPTH: usize = 3;
const ENTRIES: usize = 5000;

/// A file the user does not want changed by an agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protected {
    pub path: PathBuf,
    /// Tells this content from any other.
    pub print: String,
}

/// What became of a protected file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Same,
    Changed,
    Gone,
}

impl Protected {
    /// Takes the file as it is now. A copy goes to `copies`, unless the file looks like it holds
    /// keys: Hive never stores those.
    pub fn new(path: &Path, copies: &Path) -> Result<Self, String> {
        let at = |error: io::Error| format!("{}: {error}", path.display());
        let path = plain(&fs::canonicalize(path).map_err(at)?);
        let size = fs::metadata(&path).map_err(at)?;
        if !size.is_file() {
            return Err(format!("{}: protect files one by one, not a folder", path.display()));
        }
        let text = fs::read(&path).map_err(at)?;
        let protected = Self { print: print(&text), path };
        if !holds_keys(&protected.path) && size.len() <= LARGEST {
            fs::create_dir_all(copies).map_err(at)?;
            fs::write(protected.copy(copies), text).map_err(at)?;
        }
        Ok(protected)
    }

    pub fn fate(&self) -> Fate {
        match fs::read(&self.path) {
            Ok(text) if print(&text) == self.print => Fate::Same,
            Ok(_) => Fate::Changed,
            // One that cannot be read now is not gone.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Fate::Gone,
            Err(_) => Fate::Same,
        }
    }

    pub fn has_copy(&self, copies: &Path) -> bool {
        self.copy(copies).is_file()
    }

    /// Writes the protected content back. What is there now is kept beside it.
    pub fn restore(&self, copies: &Path) -> Result<Option<PathBuf>, String> {
        let at = |error: io::Error| format!("{}: {error}", self.path.display());
        let text = fs::read(self.copy(copies))
            .map_err(|_| format!("{}: Hive keeps no copy of it", self.path.display()))?;
        let mut aside = None;
        if self.fate() == Fate::Changed {
            let mut name = self.path.clone().into_os_string();
            name.push(".before-restore");
            fs::copy(&self.path, &name).map_err(at)?;
            aside = Some(name.into());
        }
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder).map_err(at)?;
        }
        fs::write(&self.path, text).map_err(at)?;
        Ok(aside)
    }

    /// Deletes the copy.
    pub fn forget(&self, copies: &Path) -> Result<(), String> {
        match fs::remove_file(self.copy(copies)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    fn copy(&self, copies: &Path) -> PathBuf {
        copies.join(print(self.path.to_string_lossy().as_bytes()))
    }
}

/// The files with settings and keys in a project, such as `.env`. They are in no Git history,
/// so one that is deleted is gone.
pub fn key_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = ENTRIES;
    look(root, DEPTH, &mut left, &mut found);
    found.sort();
    found
}

fn look(folder: &Path, depth: usize, left: &mut usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_file() && is_env(&name) {
            found.push(plain(&entry.path()));
        } else if kind.is_dir() && depth > 1 && !SKIPPED.contains(&name.as_str()) {
            look(&entry.path(), depth - 1, left, found);
        }
    }
}

/// An example is in Git and holds no key.
fn is_env(name: &str) -> bool {
    let example = ["example", "sample", "template"].iter().any(|word| name.contains(word));
    (name == ".env" || name.starts_with(".env.")) && !example
}

fn holds_keys(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let ending = [".pem", ".key", ".p12", ".pfx", ".keystore"].iter().any(|e| name.ends_with(e));
    is_env(&name) || ending || name.starts_with("id_") || name.contains("credential")
}

/// Windows adds a prefix to full paths that no command shows.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").map_or_else(|| path.to_owned(), PathBuf::from)
}

fn print(text: &[u8]) -> String {
    let hash = text.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}-{}", text.len())
}
