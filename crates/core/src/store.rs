use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::State;

const SCHEMA: u32 = 1;

/// The state of one project on disk. Reading takes no lock. Writers take turns.
pub struct Store {
    dir: PathBuf,
    local: PathBuf,
    root: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Document<S> {
    schema: u32,
    /// The project folder, so a person can tell the store folders apart.
    project: PathBuf,
    state: S,
}

impl Store {
    /// The store for the project at `root`, kept under Hive's own folder `home`.
    pub fn new(home: &Path, root: &Path) -> Self {
        let name = root.file_name().map_or("root".into(), |n| n.to_string_lossy());
        let name: String =
            name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let key = fnv1a(root.to_string_lossy().as_bytes());
        Self {
            dir: home.join("projects").join(format!("{name}-{key:016x}")),
            local: home.join("local").join(format!("{name}-{key:016x}")),
            root: root.to_owned(),
        }
    }

    /// The folder for what belongs to this computer only. Nothing there is ever copied.
    pub fn local(&self) -> &Path {
        &self.local
    }

    pub fn read(&self) -> Result<State, String> {
        let path = self.file();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            Err(error) => return Err(at(&path, error)),
        };
        // The schema is checked first, so a newer file gives that reason and not a field error.
        let document: Document<serde_json::Value> =
            serde_json::from_slice(&bytes).map_err(|e| at(&path, e))?;
        if document.schema != SCHEMA {
            let found = document.schema;
            return Err(at(&path, format!("schema {found}, this Hive reads schema {SCHEMA}")));
        }
        serde_json::from_value(document.state).map_err(|e| at(&path, e))
    }

    /// Changes the state as one step: other writers wait, and an error leaves the file alone.
    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, String>,
    ) -> Result<T, String> {
        fs::create_dir_all(&self.dir).map_err(|e| at(&self.dir, e))?;
        let lock_path = self.dir.join("lock");
        let lock = File::create(&lock_path).map_err(|e| at(&lock_path, e))?;
        lock.lock().map_err(|e| at(&lock_path, e))?;

        let mut state = self.read()?;
        let result = change(&mut state)?;
        let document = Document { schema: SCHEMA, project: self.root.clone(), state };
        let text = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
        let next = self.dir.join("state.json.next");
        fs::write(&next, text).map_err(|e| at(&next, e))?;
        fs::rename(&next, self.file()).map_err(|e| at(&self.file(), e))?;
        Ok(result)
    }

    fn file(&self) -> PathBuf {
        self.dir.join("state.json")
    }
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

/// A hash that never changes between Rust versions, unlike the standard library's.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
