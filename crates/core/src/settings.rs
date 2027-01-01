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
    /// How many pieces of work may be started at the same time.
    #[serde(default = "default_slots")]
    pub slots: usize,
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
            slots: default_slots(),
            backup_limit_mb: default_backup_limit(),
            own_browser: false,
            knowledge_folders: Vec::new(),
            usage: Usage::default(),
            backup_place: None,
            backup_confidential: true,
            ai_attribution: false,
            models: BTreeMap::new(),
        }
    }
}

impl Settings {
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
        let next = home.join("settings.toml.next");
        fs::write(&next, text).map_err(at)?;
        fs::rename(&next, &path).map_err(at)
    }
}
