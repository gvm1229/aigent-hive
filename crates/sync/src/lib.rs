//! Carries facts, instructions and settings between the user's computers through a private Git
//! repository of their own.
//!
//! Each round writes what is here as a commit, merges what the others sent, brings that here and
//! then pushes, never with force. A round that stops halfway starts again from the last state
//! that was complete on this computer, so it never takes something missing for deleted. What goes
//! here because another computer removed it stays in the history of the knowledge.

mod private;
mod shared;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use hive_core::Settings;
use hive_knowledge::{Sensitive, sensitive};

pub use shared::instructions_for;

/// Runs Git in a folder and returns what it prints.
pub type Git<'a> = &'a dyn Fn(&Path, &[&str]) -> Result<String, String>;

const BRANCH: &str = "main";
/// Marks the last commit that is complete on this computer.
const APPLIED: &str = "refs/hive/applied";

/// The user's own repository, and the copy of it on this computer.
pub struct Sync<'a> {
    /// Hive's own folder.
    hive: PathBuf,
    git: Git<'a>,
    /// Seconds since 1970.
    now: u64,
}

/// What a round did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Round {
    /// How many files came from other computers.
    pub came: usize,
    /// Keys of facts that two computers changed in different ways. Both versions are kept.
    pub double: Vec<String>,
    /// Facts that stay here because they look personal and confidential facts do not sync.
    pub held: Vec<String>,
    /// Files that this version of Hive cannot read. They stay in the repository as they are.
    pub strange: Vec<String>,
    /// The shared settings of the repository now hold here.
    pub settings: bool,
}

impl<'a> Sync<'a> {
    pub fn new(hive: &Path, git: Git<'a>, now: u64) -> Self {
        Self { hive: hive.to_owned(), git, now }
    }

    /// The address of the repository, if one is connected.
    pub fn address(&self) -> Option<String> {
        let config = fs::read_to_string(self.copy().join(".git").join("config")).ok()?;
        let line = config.lines().find_map(|line| line.trim().strip_prefix("url = "));
        line.map(str::to_owned)
    }

    /// Connects a repository after making sure that not everybody can read it.
    pub fn connect(&self, address: &str) -> Result<Round, String> {
        if let Some(old) = self.address() {
            return Err(format!("{old} is connected; run `hive sync disconnect` first"));
        }
        if address.starts_with('-') || address.contains(char::is_whitespace) {
            return Err(format!("{address} is no address of a repository"));
        }
        // It would stand in a file and on the screen.
        let account = address.split_once("://").and_then(|(_, rest)| rest.split_once('@'));
        let key = account.is_some_and(|(who, _)| who.contains(':'))
            || matches!(sensitive(address), Some(Sensitive::Secret(_)));
        if key {
            return Err(
                "this address has a password or key in it; use the plain address, and let \
                        Git ask for the sign-in once"
                    .to_owned(),
            );
        }
        // Nothing was saved yet on a new computer.
        fs::create_dir_all(&self.hive).map_err(|e| at(&self.hive, e))?;
        private::check(address, &self.hive, self.git)?;
        let copy = self.copy();
        fs::create_dir_all(&copy).map_err(|e| at(&copy, e))?;
        let start = || {
            self.run(&["init", "-q", "-b", BRANCH])?;
            for (name, value) in [
                ("user.name", "Hive"),
                ("user.email", "hive@localhost"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
                ("core.symlinks", "false"),
                ("core.hooksPath", ".git/no-hooks"),
            ] {
                self.run(&["config", name, value])?;
            }
            self.run(&["remote", "add", "origin", address])?;
            self.round(false)
        };
        start().inspect_err(|_: &String| {
            // Nothing half connected stays behind. It holds only copies.
            let _ = fs::remove_dir_all(&copy);
        })
    }

    /// Forgets the repository. Everything on this computer and in the repository stays.
    pub fn disconnect(&self) -> Result<(), String> {
        let copy = self.copy();
        if !copy.exists() {
            return Err("no repository is connected".to_owned());
        }
        fs::remove_dir_all(&copy).map_err(|e| at(&copy, e))
    }

    /// Sends what changed here and brings what changed elsewhere. Where many facts are gone at
    /// once, `deletions` says that this was wanted.
    pub fn round(&self, deletions: bool) -> Result<Round, String> {
        let address = self.address().ok_or("no repository is connected")?;
        let lock = self.hive.join("local").join("sync.lock");
        let lock = File::create(&lock).map_err(|e| at(&lock, e))?;
        // Another round takes seconds. A program that starts at this moment may also hold the lock
        // for an instant on some systems.
        let mut tries = 0;
        while lock.try_lock().is_err() {
            tries += 1;
            if tries > 40 {
                return Err("another sync is running".to_owned());
            }
            thread::sleep(Duration::from_millis(250));
        }
        let settings = Settings::read(&self.hive)?;
        let mut round = Round::default();
        // Another computer may push in between. Then there is something new to merge.
        for attempt in 1.. {
            if self.run(&["rev-parse", "-q", "--verify", APPLIED]).is_ok() {
                self.run(&["reset", "-q", "--hard", APPLIED])?;
            }
            round.held = shared::export(&self.hive, &self.copy(), &settings, deletions)?;
            self.run(&["add", "-A"])?;
            let fresh = self.run(&["rev-parse", "-q", "--verify", "HEAD"]).is_err();
            if fresh || !self.run(&["diff", "--cached", "--name-only"])?.is_empty() {
                let message = "Changes from one computer";
                self.run(&["commit", "-q", "--allow-empty", "-m", message])?;
            }
            let here = self.run(&["rev-parse", "HEAD"])?.trim().to_owned();
            let first = self.run(&["rev-parse", "-q", "--verify", APPLIED]).is_err();
            // This commit is exactly what is here. If this round stops, the next one starts from it.
            self.run(&["update-ref", APPLIED, &here])?;
            let far = self.run(&["ls-remote", "--heads", "origin", BRANCH])?;
            if !far.trim().is_empty() {
                self.run(&["fetch", "-q", "origin", BRANCH])?;
                self.merge(first, &mut round)?;
                let changed = self.run(&["diff", "--name-only", "-z", &here, "HEAD"])?;
                let changed: Vec<&str> = changed.split('\0').filter(|p| !p.is_empty()).collect();
                let before = |path: &str| self.run(&["show", &format!("{here}:{path}")]).ok();
                let day = hive_knowledge::today(self.now);
                let here = shared::Here { hive: &self.hive, copy: &self.copy(), day: &day };
                shared::bring(&here, &changed, &before, &mut round)?;
            }
            self.run(&["update-ref", APPLIED, "HEAD"])?;
            let new = if far.trim().is_empty() {
                true
            } else {
                !self.run(&["diff", "--name-only", "FETCH_HEAD", "HEAD"])?.trim().is_empty()
            };
            if !new {
                break;
            }
            self.no_secrets()?;
            // It may have been opened to others since the last time.
            private::check(&address, &self.hive, self.git)?;
            match self.run(&["push", "-q", "origin", &format!("HEAD:refs/heads/{BRANCH}")]) {
                Ok(_) => break,
                Err(error) if attempt >= 3 => return Err(error),
                Err(_) => {}
            }
        }
        Ok(round)
    }

    /// Joins both sides. Where both changed one file, nothing is thrown away.
    fn merge(&self, first: bool, round: &mut Round) -> Result<(), String> {
        let merge = ["merge", "-q", "-m", "Merge", "--allow-unrelated-histories", "FETCH_HEAD"];
        let Err(error) = self.run(&merge) else { return Ok(()) };
        let open = self.run(&["diff", "--name-only", "-z", "--diff-filter=U"])?;
        let open: Vec<&str> = open.split('\0').filter(|path| !path.is_empty()).collect();
        if open.is_empty() {
            return Err(error);
        }
        for path in open {
            let side = |number: u8| self.run(&["show", &format!(":{number}:{path}")]).ok();
            let file = self.copy().join(path);
            let text = match (side(2), side(3)) {
                (Some(ours), Some(theirs)) if path.ends_with(".json") => {
                    shared::closed(&ours, &theirs)
                }
                // A new computer has nothing to say about settings yet.
                (Some(ours), Some(theirs)) if path == shared::SETTINGS => {
                    // Nor does this version about settings that only a newer one understands.
                    if first || Settings::parse(&theirs).is_err() { theirs } else { ours }
                }
                (Some(ours), Some(theirs)) => {
                    let other = shared::free_name(&file);
                    fs::write(&other, theirs).map_err(|e| at(&other, e))?;
                    let key = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    round.double.push(key);
                    ours
                }
                // Changed on one side and deleted on the other.
                (Some(text), None) | (None, Some(text)) => text,
                (None, None) => continue,
            };
            fs::write(&file, text).map_err(|e| at(&file, e))?;
        }
        self.run(&["add", "-A"])?;
        self.run(&["commit", "-q", "--no-edit"]).map(|_| ())
    }

    /// Hive refuses passwords and keys when it saves a fact, but people edit the files too.
    fn no_secrets(&self) -> Result<(), String> {
        let files = self.run(&["ls-files", "-z"])?;
        for path in files.split('\0').filter(|path| !path.is_empty()) {
            let file = self.copy().join(path);
            let text = fs::read(&file).map_err(|e| at(&file, e))?;
            if let Some(Sensitive::Secret(what)) = sensitive(&String::from_utf8_lossy(&text)) {
                return Err(format!("nothing was sent: {path} looks like it holds {what}"));
            }
        }
        Ok(())
    }

    fn copy(&self) -> PathBuf {
        copy(&self.hive)
    }

    fn run(&self, arguments: &[&str]) -> Result<String, String> {
        (self.git)(&self.copy(), arguments)
    }
}

fn copy(hive: &Path) -> PathBuf {
    hive.join("local").join("sync")
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(at(path, error)),
    }
}
