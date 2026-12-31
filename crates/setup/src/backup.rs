use std::fs;
use std::path::{Path, PathBuf};

use crate::{Computer, files};

/// A new, dated folder outside Hive's own. Its layout mirrors the home folder.
pub(crate) struct Backup {
    pub folder: PathBuf,
    home: PathBuf,
}

impl Backup {
    pub fn new(computer: &Computer) -> Result<Self, String> {
        let parent = computer.home.join("hive-backups");
        files::make(&parent)?;
        for attempt in 0..100 {
            let folder = parent.join(format!("backup-{}-{attempt}", computer.now));
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Self { folder, home: computer.home.clone() }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(files::at(&folder, error)),
            }
        }
        Err(files::at(&parent, "too many backups in one second"))
    }

    /// Where `path` goes. A path outside the home folder keeps only its name.
    pub fn place(&self, path: &Path) -> PathBuf {
        match path.strip_prefix(&self.home) {
            Ok(inside) => self.folder.join(inside),
            Err(_) => self.folder.join("elsewhere").join(path.file_name().unwrap_or_default()),
        }
    }

    pub fn copy(&self, path: &Path) -> Result<(), String> {
        if path.exists() { files::copy(path, &self.place(path)) } else { Ok(()) }
    }

    /// Moves `path` here, so taking something away never destroys it.
    pub fn take(&self, path: &Path) -> Result<(), String> {
        let place = self.place(path);
        files::make(place.parent().unwrap_or(&self.folder))?;
        fs::rename(path, &place).map_err(|e| files::at(path, e))
    }
}

/// Copies Hive's data and each host's hook file. Returns the new folder.
pub fn backup(computer: &Computer) -> Result<PathBuf, String> {
    let backup = Backup::new(computer)?;
    for name in ["settings.toml", "projects", "knowledge"] {
        backup.copy(&computer.hive.join(name))?;
    }
    for (host, folder) in computer.hosts() {
        backup.copy(&host.hooks_file(&folder))?;
    }
    Ok(backup.folder)
}
