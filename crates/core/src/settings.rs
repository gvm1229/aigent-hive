use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const SCHEMA: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    En,
    Ko,
}

impl Language {
    /// The text in this language.
    pub fn pick<'a>(self, en: &'a str, ko: &'a str) -> &'a str {
        match self {
            Self::En => en,
            Self::Ko => ko,
        }
    }
}

/// How much an agent does before it comes back to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkStyle {
    HandOver,
    Together,
    Short,
}

impl WorkStyle {
    pub const ALL: [Self; 3] = [Self::HandOver, Self::Together, Self::Short];

    pub fn name(self) -> &'static str {
        match self {
            Self::HandOver => "hand-over",
            Self::Together => "together",
            Self::Short => "short",
        }
    }

    /// What an agent is told.
    pub(crate) fn rule(self) -> &'static str {
        match self {
            Self::HandOver => {
                "The user hands work over. Do everything that needs no one, decide small things that \
                 are easy to undo and say so, and ask the real questions together at the end."
            }
            Self::Together => {
                "The user works along. Before each larger step, show in a few lines what you will do \
                 and wait for a yes."
            }
            Self::Short => {
                "The user wants short sessions. Finish one task, check it, run `hive note`, and stop."
            }
        }
    }
}

/// The user's choices, the same in every project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    schema: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// How agents should talk, in the user's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_style: Option<WorkStyle>,
    /// How many pieces of work may be started at the same time.
    #[serde(default = "default_slots")]
    pub slots: usize,
    /// Another number until a moment in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_slots: Option<(usize, u64)>,
    /// Older backups go when all together take more than this.
    #[serde(default = "default_backup_limit", skip_serializing_if = "is_default_backup_limit")]
    pub backup_limit_mb: u64,
    /// Where backups go instead of `hive-backups` in the home folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_place: Option<PathBuf>,
    /// Whether backups hold the confidential facts.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub backup_confidential: bool,
    /// Whether web pages open in the user's own browser and not in the one of the app.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_browser: bool,
    /// Folders of Markdown of the user's own that a search also looks into. Never changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge_folders: Vec<PathBuf>,
    /// When usage is high enough to say or do something.
    #[serde(default, skip_serializing_if = "Usage::is_default")]
    pub usage: Usage,
    /// Whether an agent may credit an AI in commits and pull requests.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ai_attribution: bool,
    /// Whether confidential facts go to the user's private repository as well.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub sync_confidential: bool,
    /// Whether Hive asks npm once a day for a newer version.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub update_check: bool,
    /// Whether the user sees a line when a part of Hive did something.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub notices: bool,
    /// The user's model for a kind of work, then for a host.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, BTreeMap<String, String>>,
}

/// Shares of a limit, in percent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    /// From here on a session is told.
    pub notice: u8,
    /// From here on no extra worker starts.
    pub hold: u8,
    /// Other levels for a notice: by host, then by limit, such as `7 days`. An empty name of a
    /// limit stands for all of that host.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hosts: BTreeMap<String, BTreeMap<String, u8>>,
}

impl Default for Usage {
    fn default() -> Self {
        Self { notice: 80, hold: 90, hosts: BTreeMap::new() }
    }
}

impl Usage {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn notice(&self, host: &str, window: &str) -> u8 {
        let host = self.hosts.get(host);
        host.and_then(|host| host.get(window).or(host.get(""))).copied().unwrap_or(self.notice)
    }
}

fn outside(folder: &Path, home: &Path) -> Result<(), String> {
    let why = if !folder.is_absolute() || !folder.is_dir() {
        "is not the full path of a folder"
    } else if folder.starts_with(home) {
        "holds Hive's own data"
    } else {
        return Ok(());
    };
    Err(format!("{}: {why}", folder.display()))
}

fn yes() -> bool {
    true
}

fn default_slots() -> usize {
    3
}

fn default_backup_limit() -> u64 {
    200
}

fn is_default_backup_limit(limit: &u64) -> bool {
    *limit == default_backup_limit()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            language: None,
            persona: None,
            work_style: None,
            slots: default_slots(),
            more_slots: None,
            backup_limit_mb: default_backup_limit(),
            own_browser: false,
            knowledge_folders: Vec::new(),
            usage: Usage::default(),
            backup_place: None,
            backup_confidential: true,
            ai_attribution: false,
            notices: true,
            update_check: true,
            sync_confidential: true,
            models: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// How many pieces of work may run now. A raised number ends by itself.
    pub fn slots(&self, now: u64) -> usize {
        self.more_slots.filter(|(_, until)| now < *until).map_or(self.slots, |(more, _)| more)
    }

    /// The choices that hold on every computer of the user.
    pub fn shared(&self) -> Self {
        self.clone().with_own(&Self::default())
    }

    /// These choices with what belongs to one computer from `own`: folders, hours, and what of the
    /// confidential facts leaves it.
    pub fn with_own(mut self, own: &Self) -> Self {
        self.sync_confidential = own.sync_confidential;
        self.backup_confidential = own.backup_confidential;
        self.more_slots = own.more_slots;
        own.backup_place.clone_into(&mut self.backup_place);
        own.knowledge_folders.clone_into(&mut self.knowledge_folders);
        self
    }

    /// Sets the usual number of workers. A raised number for some hours ends with it.
    pub fn set_slots(&mut self, slots: usize) -> Result<(), String> {
        if !(1..=100).contains(&slots) {
            return Err(format!("{slots} is no number of workers between 1 and 100"));
        }
        self.slots = slots;
        self.more_slots = None;
        Ok(())
    }

    /// Lets searches look into a folder of the user's own. `home` is Hive's own folder.
    pub fn connect(&mut self, folder: &Path, home: &Path) -> Result<(), String> {
        outside(folder, home)?;
        if home.starts_with(folder) {
            return Err(format!("{}: Hive's own data is in that folder", folder.display()));
        }
        if !self.knowledge_folders.iter().any(|one| one == folder) {
            self.knowledge_folders.push(folder.to_owned());
        }
        Ok(())
    }

    pub fn set_backup_place(&mut self, folder: &Path, home: &Path) -> Result<(), String> {
        outside(folder, home)?;
        self.backup_place = Some(folder.to_owned());
        Ok(())
    }

    pub fn path(home: &Path) -> PathBuf {
        home.join("settings.toml")
    }

    /// Reads the settings under Hive's own folder `home`. No file means the defaults.
    pub fn read(home: &Path) -> Result<Self, String> {
        let path = Self::path(home);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let settings = Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(settings)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Header {
            schema: u32,
        }
        // The schema is checked first, so a newer file gives that reason and not a field error.
        let Header { schema } = toml::from_str(text).map_err(|e| e.to_string())?;
        if schema != SCHEMA {
            return Err(format!("schema {schema}, this Hive reads schema {SCHEMA}"));
        }
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn write(&self, home: &Path) -> Result<(), String> {
        let path = Self::path(home);
        let at = |error: io::Error| format!("{}: {error}", path.display());
        fs::create_dir_all(home).map_err(at)?;
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        let next = home.join(format!("settings.toml.{}.next", std::process::id()));
        fs::write(&next, text).map_err(at)?;
        fs::rename(&next, &path).map_err(at)
    }
}
