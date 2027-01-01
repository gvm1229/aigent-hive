//! Putting Hive on a computer and taking it off: install, doctor, backup and import.

mod backup;
mod clean;
mod convert;
mod doctor;
mod files;
mod import;
mod install;
mod module;
mod ran;
mod restore;
mod skills;
mod update;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use backup::{backup, backup_due};
pub use clean::{Leftovers, clean, leftovers};
pub use convert::{Converted, convert};
pub use doctor::{Finding, doctor};
pub use import::Import;
pub use install::{install, uninstall};
pub use ran::{hook_ran, told, unheard, unhooked};
pub use restore::{Copy, backups, restore};
pub use update::{Npm, behind, check, check_due, news, sweep, update};

/// The computer to work on. Nothing in this crate looks at the real one by itself.
pub struct Computer<'a> {
    /// The user's home folder.
    pub home: PathBuf,
    /// Hive's own folder.
    pub hive: PathBuf,
    /// The running program.
    pub program: PathBuf,
    pub windows: bool,
    pub variable: &'a dyn Fn(&str) -> Option<OsString>,
    /// Seconds since 1970, used to name backups.
    pub now: u64,
}

impl Computer<'_> {
    /// The hosts whose folder exists here.
    fn hosts(&self) -> Vec<(hive_hosts::Host, PathBuf)> {
        let place = |host: &hive_hosts::Host| host.folder(&self.home, self.variable);
        let hosts = hive_hosts::all().into_iter().map(|host| (place(&host), host));
        hosts.filter(|(folder, _)| folder.is_dir()).map(|(folder, host)| (host, folder)).collect()
    }

    /// The hosts that are on this computer.
    pub fn installed(&self) -> Vec<hive_hosts::Host> {
        self.hosts().into_iter().map(|(host, _)| host).collect()
    }

    fn skills_folder(&self, host: &hive_hosts::Host, folder: &Path) -> PathBuf {
        host.skills_folder(&self.home, folder)
    }
}
