use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const LIST: &str = "list.json";
/// Bytes up to which a copy is kept.
const LARGEST: u64 = 20 * 1024 * 1024;
/// Folders that are not looked into for files with settings and keys.
const SKIPPED: [&str; 5] = [".git", "node_modules", "target", ".venv", "vendor"];
/// How deep and how many entries that search goes.
const DEPTH: usize = 3;
const ENTRIES: usize = 20_000;
/// How many of them may come from one folder.
const IN_ONE: usize = 2000;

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
    pub fn fate(&self) -> Fate {
        match fs::read(&self.path) {
            Ok(text) if print(&text) == self.print => Fate::Same,
            Ok(_) => Fate::Changed,
            // One that cannot be read now is not gone.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Fate::Gone,
            Err(_) => Fate::Same,
        }
    }

    /// Tells the present content from any other.
    pub fn present(&self) -> String {
        fs::read(&self.path).map(|text| print(&text)).unwrap_or_default()
    }
}

/// The protected files of this computer, whatever project they are in, and copies of them. The
/// list holds paths of this computer, so it lies where neither backups nor a sync look.
pub struct Vault {
    folder: PathBuf,
    pub files: Vec<Protected>,
}

impl Vault {
    pub fn open(folder: &Path) -> Result<Self, String> {
        let file = folder.join(LIST);
        let files = match fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| at(&file, e))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(at(&file, error)),
        };
        Ok(Self { folder: folder.to_owned(), files })
    }

    /// Protects the file as it is now. `accepts` says that a change to a protected one was
    /// wanted. A copy is kept unless the file looks like it holds keys: Hive never stores those.
    pub fn add(&mut self, path: &Path, accepts: bool, may_copy: bool) -> Result<(), String> {
        let path = plain(&fs::canonicalize(path).map_err(|e| at(path, e))?);
        let size = fs::metadata(&path).map_err(|e| at(&path, e))?;
        if !size.is_file() {
            return Err(at(&path, "protect files one by one, not a folder"));
        }
        let old = self.files.iter().find(|file| file.path == path);
        if old.is_some_and(|old| old.fate() == Fate::Changed) && !accepts {
            return Err(at(
                &path,
                "it is protected and has changed; restore it, or accept the change",
            ));
        }
        let text = fs::read(&path).map_err(|e| at(&path, e))?;
        let new = Protected { print: print(&text), path };
        self.put_aside(&new)?;
        if may_copy && !holds_keys(&new.path) && size.len() <= LARGEST {
            fs::create_dir_all(&self.folder).map_err(|e| at(&self.folder, e))?;
            // Copying keeps who may read the file.
            fs::copy(&new.path, self.copy(&new)).map_err(|e| at(&new.path, e))?;
        }
        self.files.retain(|file| file.path != new.path);
        self.files.push(new);
        self.write()
    }

    /// Lifts the protection. Returns where the last copy is from now on.
    pub fn remove(&mut self, file: &Protected) -> Result<Option<PathBuf>, String> {
        let aside = self.put_aside(file)?;
        self.files.retain(|one| one.path != file.path);
        self.write()?;
        Ok(aside)
    }

    pub fn has_copy(&self, file: &Protected) -> bool {
        self.copy(file).is_file()
    }

    /// Writes the protected content back. What is there now is kept beside it.
    pub fn restore(&self, file: &Protected) -> Result<Option<PathBuf>, String> {
        let copy = self.copy(file);
        if !copy.is_file() {
            return Err(at(&file.path, "Hive keeps no copy of it"));
        }
        let mut aside = None;
        if file.fate() == Fate::Changed {
            let name = |number: usize| {
                let mut name = file.path.clone().into_os_string();
                name.push(format!(".before-restore-{number}"));
                PathBuf::from(name)
            };
            let free = (1..).map(name).find(|name| !name.exists()).unwrap_or_default();
            fs::copy(&file.path, &free).map_err(|e| at(&free, e))?;
            aside = Some(free);
        }
        if let Some(folder) = file.path.parent() {
            fs::create_dir_all(folder).map_err(|e| at(folder, e))?;
        }
        fs::copy(&copy, &file.path).map_err(|e| at(&file.path, e))?;
        Ok(aside)
    }

    /// An agent may have accepted or lifted too early, so the last copy stays once more.
    fn put_aside(&self, file: &Protected) -> Result<Option<PathBuf>, String> {
        let copy = self.copy(file);
        if !copy.is_file() {
            return Ok(None);
        }
        let old = copy.with_extension("old");
        fs::rename(&copy, &old).map_err(|e| at(&copy, e))?;
        Ok(Some(old))
    }

    fn write(&self) -> Result<(), String> {
        fs::create_dir_all(&self.folder).map_err(|e| at(&self.folder, e))?;
        let text = serde_json::to_string_pretty(&self.files).map_err(|e| e.to_string())?;
        replace(&self.folder.join(LIST), &text)
    }

    fn copy(&self, file: &Protected) -> PathBuf {
        self.folder.join(print(file.path.to_string_lossy().as_bytes()))
    }
}

/// Writes a file in one step, so nobody reads half of it.
pub fn replace(file: &Path, text: &str) -> Result<(), String> {
    let next = file.with_extension(format!("{}.next", std::process::id()));
    fs::write(&next, text).and_then(|()| fs::rename(&next, file)).map_err(|e| at(file, e))
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

/// The files with settings and keys in a project, such as `.env`. They are in no Git history,
/// so one that is deleted is gone.
pub fn key_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = ENTRIES;
    // Near folders first, so a large one deep down hides nothing above it.
    let mut folders = VecDeque::from([(root.to_owned(), DEPTH)]);
    while let Some((folder, depth)) = folders.pop_front() {
        let Ok(entries) = fs::read_dir(folder) else { continue };
        for entry in entries.flatten().take(left.min(IN_ONE)) {
            left -= 1;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            // An empty one has nothing to lose.
            let full = || entry.metadata().is_ok_and(|data| data.len() > 0);
            if kind.is_file() && is_env(&name) && full() {
                found.push(plain(&entry.path()));
            } else if kind.is_dir() && depth > 1 && !SKIPPED.contains(&name.as_str()) {
                folders.push_back((entry.path(), depth - 1));
            }
        }
    }
    found.sort();
    found
}

/// An example is in Git and holds no key.
pub(crate) fn is_env(name: &str) -> bool {
    let example = ["example", "sample", "template"].iter().any(|word| name.ends_with(word));
    (name == ".env" || name.starts_with(".env.")) && !example
}

fn holds_keys(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let ends = [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".keystore",
        ".tfvars",
        ".pgpass",
        ".npmrc",
        ".netrc",
        ".envrc",
        ".pypirc",
    ];
    let has = ["credential", "secret", "token", "password"];
    is_env(&name)
        || ends.iter().any(|end| name.ends_with(end))
        || name.starts_with("id_")
        || has.iter().any(|word| name.contains(word))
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
