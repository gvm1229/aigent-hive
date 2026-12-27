//! Session workspace folder rules (0.17.0, OV170-046).
//!
//! Rule 1: a session that starts in the user home folder itself keeps every new item of the
//! task in `~/hive-workspace/<YYYY-MM-DD>-<short-name>/`. Rule 2: any other folder asks once
//! whether to use `<folder>/hive-workspace/`, and the answer is kept per folder in
//! `~/.hive/config/folder-workspaces.toml`. A folder with `.hive/` or the Hive source marker
//! `hive-source.json` in it or above it is a project and is never asked; the home folder's own
//! `~/.hive/` does not count.
//!
//! The functions here only read the file system. Callers own every write.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Name of the workspace folder, below the home folder (rule 1) or the chosen folder (rule 2).
pub const WORKSPACE_DIR: &str = "hive-workspace";
/// Hive backup folder below the home folder; rule 1 allows writes there.
pub const BACKUP_DIR: &str = "hive-backups";
/// Per-folder choices, relative to the user root.
pub const CHOICES_FILE: &str = ".hive/config/folder-workspaces.toml";
/// Largest choice file Hive reads.
pub const MAX_CHOICES_BYTES: u64 = 1024 * 1024;

/// How a path string is compared when the file system cannot answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStyle {
    /// Drive letters, `\` or `/` separators, `\\?\` prefixes, case-insensitive.
    Windows,
    /// `/` separators, `/private/var` equals `/var`, case-insensitive (APFS default).
    MacOs,
    /// `/` separators, case-sensitive.
    Posix,
}

impl PathStyle {
    /// The style of the running platform.
    #[must_use]
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Posix
        }
    }
}

/// Lexical comparison key of `path`. A leading `~` means `home`.
#[must_use]
pub fn path_key(path: &str, home: &str, style: PathStyle) -> String {
    let windows = style == PathStyle::Windows;
    let separator = |character: char| character == '/' || (windows && character == '\\');
    let expanded = match path.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with(separator) => format!("{home}{rest}"),
        _ => path.to_owned(),
    };
    let mut text = expanded.as_str();
    let mut prefix = String::new();
    if windows {
        let unc = text
            .strip_prefix(r"\\?\UNC\")
            .or_else(|| text.strip_prefix("//?/UNC/"));
        if let Some(rest) = unc {
            prefix.push_str(r"\\");
            text = rest;
        } else if let Some(rest) = text
            .strip_prefix(r"\\?\")
            .or_else(|| text.strip_prefix("//?/"))
        {
            text = rest;
        } else if text.starts_with(r"\\") || text.starts_with("//") {
            prefix.push_str(r"\\");
            text = &text[2..];
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in text.split(separator) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > 1 || (parts.len() == 1 && !parts[0].ends_with(':')) {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    let key = if windows {
        let joined = parts.join("\\");
        let rooted = if parts.len() == 1 && parts[0].ends_with(':') {
            format!("{joined}\\")
        } else {
            joined
        };
        format!("{prefix}{rooted}").to_lowercase()
    } else {
        let mut joined = format!("/{}", parts.join("/"));
        if style == PathStyle::MacOs {
            for system in ["/private/var", "/private/tmp", "/private/etc"] {
                if joined == system || joined.starts_with(&format!("{system}/")) {
                    joined = joined["/private".len()..].to_owned();
                    break;
                }
            }
            joined = joined.to_lowercase();
        }
        joined
    };
    key
}

/// Whether `cwd` names the home folder itself, compared as text in `style`.
#[must_use]
pub fn is_user_home_path(cwd: &str, home: &str, style: PathStyle) -> bool {
    !home.is_empty() && path_key(cwd, home, style) == path_key(home, home, style)
}

fn expand_tilde(path: &Path, home: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\')) => {
            home.join(&rest[1..])
        }
        _ => path.to_path_buf(),
    }
}

/// Whether two paths name the same folder: real paths after symbolic links, the same
/// file on Unix, case-insensitive on Windows. A path that does not exist is compared as text.
#[must_use]
pub fn same_folder(left: &Path, right: &Path) -> bool {
    let style = PathStyle::current();
    let (Ok(real_left), Ok(real_right)) = (fs::canonicalize(left), fs::canonicalize(right)) else {
        return is_user_home_path(&left.to_string_lossy(), &right.to_string_lossy(), style);
    };
    if real_left == real_right {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(a), Ok(b)) = (fs::metadata(&real_left), fs::metadata(&real_right)) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    style == PathStyle::Windows
        && path_key(&real_left.to_string_lossy(), "", style)
            == path_key(&real_right.to_string_lossy(), "", style)
}

/// Rule 1 applies when the session folder is the user home folder itself.
/// `~`, symbolic links, letter case on Windows and `/private` on macOS name the same folder.
/// A subfolder such as `Documents` is not the home folder.
#[must_use]
pub fn is_user_home_session(cwd: &Path, home: &Path) -> bool {
    same_folder(&expand_tilde(cwd, home), home)
}

/// The task folder `<base>/hive-workspace/<YYYY-MM-DD>-<short-name>/`.
///
/// # Errors
/// Rejects a date that is not `YYYY-MM-DD` and a name with no letter or digit.
pub fn workspace_dir(base: &Path, date: &str, slug: &str) -> Result<PathBuf, String> {
    validate_date(date)?;
    let slug = short_name(slug).ok_or("the short name needs a letter or digit")?;
    Ok(base.join(WORKSPACE_DIR).join(format!("{date}-{slug}")))
}

/// Archive folder for moved home items: `<home>/hive-workspace/_archive-<date>/`.
///
/// # Errors
/// Rejects a date that is not `YYYY-MM-DD`.
pub fn archive_dir(home: &Path, date: &str) -> Result<PathBuf, String> {
    validate_date(date)?;
    Ok(home.join(WORKSPACE_DIR).join(format!("_archive-{date}")))
}

fn validate_date(date: &str) -> Result<(), String> {
    let bytes = date.as_bytes();
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    let valid = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && (1..=12).contains(&date[5..7].parse::<u8>().unwrap_or(0))
        && (1..=31).contains(&date[8..10].parse::<u8>().unwrap_or(0));
    if valid {
        Ok(())
    } else {
        Err(format!("date must be YYYY-MM-DD: {date}"))
    }
}

/// Lowercase letters and digits joined by `-`, at most 40 characters.
#[must_use]
pub fn short_name(text: &str) -> Option<String> {
    let mut name = String::new();
    for character in text.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            name.push(character);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        if name.chars().count() >= 40 {
            break;
        }
    }
    let name = name.trim_end_matches('-').to_owned();
    (!name.is_empty()).then_some(name)
}

/// Today's date in UTC as `YYYY-MM-DD`.
#[must_use]
pub fn utc_today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    civil_date(i64::try_from(seconds / 86_400).unwrap_or(0))
}

/// Today's date in the computer's local time zone as `YYYY-MM-DD` (OV170-082).
///
/// Users read the workspace folder date as their own calendar date, so a session that starts
/// at 07:25 in Seoul on 12-07 gets `2026-12-07-…`, not the UTC date `2026-12-06`. The offset
/// comes from the operating system: on Windows the registry value `ActiveTimeBias` (daylight
/// saving included), elsewhere `date +%z`. When the offset cannot be read the date is UTC.
#[must_use]
pub fn local_today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    local_date_at(seconds, local_offset_minutes().unwrap_or(0))
}

/// `YYYY-MM-DD` of a Unix time seen from a time zone `offset_minutes` east of UTC.
#[must_use]
pub fn local_date_at(unix_seconds: u64, offset_minutes: i64) -> String {
    let local = i64::try_from(unix_seconds)
        .unwrap_or(i64::MAX)
        .saturating_add(offset_minutes.saturating_mul(60));
    civil_date(local.div_euclid(86_400))
}

/// `YYYY-MM-DD HH:MM` of a Unix time seen from a time zone `offset_minutes` east of UTC.
#[must_use]
pub fn local_minute_at(unix_seconds: u64, offset_minutes: i64) -> String {
    let local = i64::try_from(unix_seconds)
        .unwrap_or(i64::MAX)
        .saturating_add(offset_minutes.saturating_mul(60));
    let rest = local.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}",
        civil_date(local.div_euclid(86_400)),
        rest / 3_600,
        rest % 3_600 / 60
    )
}

/// Minutes east of UTC for the computer's current local time, if the system tells.
#[must_use]
pub fn local_offset_minutes() -> Option<i64> {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("reg");
        command.args([
            "query",
            r"HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation",
            "/v",
            "ActiveTimeBias",
        ]);
        command
    } else {
        let mut command = std::process::Command::new("date");
        command.arg("+%z");
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: a hook must never flash a console window.
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if cfg!(windows) {
        parse_active_time_bias(&text)
    } else {
        parse_numeric_offset(&text)
    }
}

/// `ActiveTimeBias` is UTC minus local time in minutes, a 32-bit two's complement DWORD.
fn parse_active_time_bias(text: &str) -> Option<i64> {
    let line = text
        .lines()
        .find(|line| line.contains("ActiveTimeBias") && line.contains("REG_DWORD"))?;
    let value = line.split_whitespace().last()?;
    let raw = u32::from_str_radix(value.strip_prefix("0x")?, 16).ok()?;
    let bias = i64::from(i32::from_ne_bytes(raw.to_ne_bytes()));
    (bias.abs() <= 24 * 60).then_some(-bias)
}

/// `date +%z` prints `+0900` or `-0430`.
fn parse_numeric_offset(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = digits[2..].parse().ok()?;
    (hours <= 24 && minutes < 60).then_some(sign * (hours * 60 + minutes))
}

/// `YYYY-MM-DD` of a day count since 1970-01-01 (proleptic Gregorian).
#[must_use]
pub fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The answer kept for one folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderChoice {
    /// Results go to `<folder>/hive-workspace/`; existing files are edited in place.
    Workspace,
    /// Work in the folder directly.
    Direct,
    /// The user called the folder a project: work in place, never ask.
    Project,
}

impl FolderChoice {
    /// Parse the CLI word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "workspace" => Some(Self::Workspace),
            "direct" => Some(Self::Direct),
            "project" => Some(Self::Project),
            _ => None,
        }
    }

    /// The CLI and file word.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Direct => "direct",
            Self::Project => "project",
        }
    }
}

/// `~/.hive/config/folder-workspaces.toml`: normalized folder path to choice.
/// Tolerant reader (upgrade contract U3): hooks from an older plugin copy ignore fields a
/// newer Hive adds instead of silently doing nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderChoices {
    /// Always 1.
    pub schema_version: u32,
    /// Normalized folder path to choice.
    #[serde(default)]
    pub folders: BTreeMap<String, FolderChoice>,
}

impl FolderChoices {
    /// An empty choice list.
    #[must_use]
    pub fn new() -> Self {
        Self {
            schema_version: 1,
            folders: BTreeMap::new(),
        }
    }

    /// Parse the TOML file.
    ///
    /// # Errors
    /// Rejects malformed TOML, unknown fields, unknown choices and another schema version.
    pub fn parse(text: &str) -> Result<Self, String> {
        let choices: Self = toml::from_str(text)
            .map_err(|error| format!("{CHOICES_FILE} is not valid: {error}"))?;
        if choices.schema_version != 1 {
            return Err(format!("{CHOICES_FILE} schema_version must be 1"));
        }
        Ok(choices)
    }

    /// TOML bytes with a short header.
    ///
    /// # Errors
    /// Reports a serialization failure.
    pub fn render(&self) -> Result<String, String> {
        let body = toml::to_string(self).map_err(|error| error.to_string())?;
        Ok(format!(
            "# Hive session workspace choices per folder (hive workspace set).\n{body}"
        ))
    }

    /// The recorded choice of exactly `folder`.
    #[must_use]
    pub fn exact(&self, folder: &Path) -> Option<(String, FolderChoice)> {
        self.folders
            .iter()
            .find(|(key, _)| same_folder(Path::new(key), folder))
            .map(|(key, choice)| (key.clone(), *choice))
    }

    /// Record `choice` for `folder`, replacing an entry that names the same folder.
    pub fn set(&mut self, folder: &Path, choice: FolderChoice) -> String {
        if let Some((key, _)) = self.exact(folder) {
            self.folders.remove(&key);
        }
        let key = folder_key(folder);
        self.folders.insert(key.clone(), choice);
        key
    }
}

/// The normalized key of a folder: its real path, without the Windows `\\?\` prefix.
#[must_use]
pub fn folder_key(folder: &Path) -> String {
    let real = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let text = real.to_string_lossy();
    let text = text
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| text.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| text.into_owned());
    crate::normalize_platform_root(Path::new(&text))
        .to_string_lossy()
        .into_owned()
}

/// Largest Hive source marker read while deciding the workspace rule.
const MAX_SOURCE_MARKER_BYTES: u64 = 4096;

/// Folders from `start` upward that may hold a project marker or a saved answer.
///
/// The home folder itself never counts. When `start` lies inside the home folder the walk
/// stops at the home folder, so a `.hive/` above it never makes the home folder's subfolders a
/// project. This also keeps a home folder made inside the real user folder (a test home under
/// the real temporary folder) from seeing the real `~/.hive/` (OV170-091).
fn folders_below_home<'a>(start: &'a Path, home: &'a Path) -> impl Iterator<Item = &'a Path> {
    let inside_home = start.ancestors().any(|folder| same_folder(folder, home));
    start
        .ancestors()
        .take_while(move |folder| !(inside_home && same_folder(folder, home)))
        .filter(move |folder| !same_folder(folder, home))
}

/// Nearest folder at or above `cwd` with a `.hive/` folder or the Hive source marker
/// (`hive-source.json`), never the home folder itself nor a folder above it.
#[must_use]
pub fn hive_project_root(cwd: &Path, home: &Path) -> Option<PathBuf> {
    let start = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let root = folders_below_home(&start, home)
        .find(|folder| {
            fs::symlink_metadata(folder.join(".hive")).is_ok_and(|meta| meta.is_dir())
                || is_hive_source_root(folder)
        })
        .map(Path::to_path_buf);
    root
}

/// `folder` holds a regular `hive-source.json` whose `kind` names the Hive source workspace.
fn is_hive_source_root(folder: &Path) -> bool {
    let marker = folder.join(crate::SOURCE_MARKER_FILE);
    let Ok(metadata) = fs::symlink_metadata(&marker) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > MAX_SOURCE_MARKER_BYTES {
        return false;
    }
    fs::read(&marker)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|value| value["kind"] == "aigent-hive-source-workspace")
}

fn inside_workspace(cwd: &Path) -> bool {
    let start = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    start.components().any(|component| {
        matches!(component, Component::Normal(name)
            if name.to_string_lossy().eq_ignore_ascii_case(WORKSPACE_DIR))
    })
}

/// What a session in one folder does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Rule 1: the home folder itself. Use `~/hive-workspace/` without asking.
    Home,
    /// A `.hive/` project or the Hive source workspace: work in place, never ask, never make a
    /// workspace folder.
    HiveProject {
        /// Folder that holds `.hive/` or `hive-source.json`.
        root: PathBuf,
    },
    /// Already inside a `hive-workspace` folder: work in place.
    InsideWorkspace,
    /// A saved answer for this folder or the nearest folder above it.
    Recorded {
        /// Folder the answer was saved for.
        folder: PathBuf,
        /// The answer.
        choice: FolderChoice,
    },
    /// Rule 2 without an answer: ask once before the first file is created.
    Ask {
        /// Folder to ask about.
        folder: PathBuf,
    },
}

impl Decision {
    /// Short machine word.
    #[must_use]
    pub fn rule(&self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::HiveProject { .. } => "hive-project",
            Self::InsideWorkspace => "inside-workspace",
            Self::Recorded { .. } => "recorded",
            Self::Ask { .. } => "ask",
        }
    }

    /// The base folder whose `hive-workspace/` this session uses, if any.
    #[must_use]
    pub fn workspace_base(&self, home: &Path) -> Option<PathBuf> {
        match self {
            Self::Home => Some(home.to_path_buf()),
            Self::Recorded {
                folder,
                choice: FolderChoice::Workspace,
            } => Some(folder.clone()),
            _ => None,
        }
    }
}

/// Decide the rule for a session started in `cwd`.
#[must_use]
pub fn decide(cwd: &Path, home: &Path, choices: &FolderChoices) -> Decision {
    if is_user_home_session(cwd, home) {
        return Decision::Home;
    }
    if let Some(root) = hive_project_root(cwd, home) {
        return Decision::HiveProject { root };
    }
    if inside_workspace(cwd) {
        return Decision::InsideWorkspace;
    }
    let start = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    for folder in folders_below_home(&start, home) {
        if let Some((key, choice)) = choices.exact(folder) {
            return Decision::Recorded {
                folder: PathBuf::from(key),
                choice,
            };
        }
    }
    Decision::Ask {
        folder: PathBuf::from(folder_key(cwd)),
    }
}

/// Rule 1 answer for one write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteVerdict {
    /// The write may go ahead.
    Allow,
    /// The write would create `name` directly under the home folder.
    Deny {
        /// New item name directly under the home folder.
        name: String,
    },
}

fn lexical_absolute(cwd: &Path, target: &Path, home: &Path) -> PathBuf {
    let target = expand_tilde(target, home);
    let joined = if target.is_absolute() {
        target
    } else {
        cwd.join(target)
    };
    let mut result = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

/// The first component of `target` below the home folder, with that home path.
#[must_use]
pub fn first_component_below_home(
    cwd: &Path,
    target: &Path,
    home: &Path,
) -> Option<(PathBuf, String)> {
    let resolved = lexical_absolute(cwd, target, home);
    let mut child: Option<String> = None;
    for ancestor in resolved.ancestors() {
        if same_folder(ancestor, home) {
            return child.map(|name| (ancestor.to_path_buf(), name));
        }
        child = ancestor
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
    }
    None
}

/// Rule 1: refuse a write that makes a new file or folder directly under the home folder.
/// Existing items, dot-prefixed tool settings, `hive-workspace` and `hive-backups` are allowed.
#[must_use]
pub fn home_write_verdict(cwd: &Path, target: &Path, home: &Path) -> WriteVerdict {
    let Some((base, name)) = first_component_below_home(cwd, target, home) else {
        return WriteVerdict::Allow;
    };
    let allowed = name.starts_with('.')
        || name.eq_ignore_ascii_case(WORKSPACE_DIR)
        || name.eq_ignore_ascii_case(BACKUP_DIR)
        || fs::symlink_metadata(base.join(&name)).is_ok();
    if allowed {
        WriteVerdict::Allow
    } else {
        WriteVerdict::Deny { name }
    }
}

/// Names directly under `folder`, without following links.
///
/// # Errors
/// Reports a folder that cannot be listed.
pub fn top_level_names(folder: &Path) -> io::Result<BTreeSet<String>> {
    fs::read_dir(folder)?
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// New names worth telling the user: not in `known`, not dot-prefixed, not Hive's own folders.
#[must_use]
pub fn reportable_new_items(known: &BTreeSet<String>, current: &BTreeSet<String>) -> Vec<String> {
    current
        .iter()
        .filter(|name| !known.contains(*name))
        .filter(|name| !name.starts_with('.'))
        .filter(|name| {
            !name.eq_ignore_ascii_case(WORKSPACE_DIR) && !name.eq_ignore_ascii_case(BACKUP_DIR)
        })
        .cloned()
        .collect()
}

/// Operating-system and app items that are never home cleanup candidates.
const EXCLUDED_HOME_ITEMS: &[&str] = &[
    // Windows
    "AppData",
    "Application Data",
    "Contacts",
    "Cookies",
    "Desktop",
    "Documents",
    "Downloads",
    "Favorites",
    "Links",
    "Local Settings",
    "Music",
    "My Documents",
    "NetHood",
    "OneDrive",
    "Pictures",
    "PrintHood",
    "Recent",
    "Saved Games",
    "Searches",
    "SendTo",
    "Start Menu",
    "Templates",
    "Videos",
    "3D Objects",
    "IntelGraphicsProfiles",
    "MicrosoftEdgeBackups",
    "Creative Cloud Files",
    "desktop.ini",
    "Thumbs.db",
    // macOS
    "Applications",
    "Library",
    "Movies",
    "Public",
    "Sites",
    // Linux
    "snap",
    // Hive
    WORKSPACE_DIR,
    BACKUP_DIR,
];

/// Prefixes of excluded names (registry hives, business `OneDrive` folders).
const EXCLUDED_HOME_PREFIXES: &[&str] = &["ntuser.", "usrclass.", "onedrive - "];

/// Whether a name directly under the home folder is left out of cleanup candidates.
#[must_use]
pub fn is_cleanup_excluded(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.starts_with('.')
        || EXCLUDED_HOME_ITEMS
            .iter()
            .any(|item| item.to_lowercase() == lower)
        || EXCLUDED_HOME_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix))
}

#[cfg(test)]
mod local_date_tests {
    #[cfg(windows)]
    use super::local_offset_minutes;
    use super::{local_date_at, parse_active_time_bias, parse_numeric_offset};

    #[test]
    fn the_local_date_crosses_midnight_with_the_time_zone() {
        // 2026-12-06 22:25 UTC is 2026-12-07 07:25 in Seoul (+09:00).
        let evening_utc = 1_796_595_900;
        assert_eq!(local_date_at(evening_utc, 0), "2026-12-06");
        assert_eq!(local_date_at(evening_utc, 540), "2026-12-07");
        // 2026-12-07 03:00 UTC is still 2026-12-06 in New York (-05:00).
        let night_utc = 1_796_612_400;
        assert_eq!(local_date_at(night_utc, 0), "2026-12-07");
        assert_eq!(local_date_at(night_utc, -300), "2026-12-06");
        assert_eq!(local_date_at(night_utc, 330), "2026-12-07");
    }

    #[test]
    fn system_offsets_parse_on_every_os() {
        let seoul = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation\r\n    ActiveTimeBias    REG_DWORD    0xfffffde4\r\n";
        assert_eq!(parse_active_time_bias(seoul), Some(540));
        assert_eq!(
            parse_active_time_bias("    ActiveTimeBias    REG_DWORD    0x12c\n"),
            Some(-300)
        );
        assert_eq!(
            parse_active_time_bias("    ActiveTimeBias    REG_DWORD    0x0\n"),
            Some(0)
        );
        assert_eq!(parse_active_time_bias("nothing"), None);
        assert_eq!(parse_numeric_offset("+0900\n"), Some(540));
        assert_eq!(parse_numeric_offset("-0430"), Some(-270));
        assert_eq!(parse_numeric_offset("+0000"), Some(0));
        assert_eq!(parse_numeric_offset("KST"), None);
        assert_eq!(parse_numeric_offset("+9"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_reports_a_local_offset() {
        // CI runners may lack `ActiveTimeBias`; then the date falls back to UTC.
        if let Some(offset) = local_offset_minutes() {
            assert!(offset.abs() <= 24 * 60);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS_HOME: &str = r"C:\Users\Hojin";

    #[test]
    fn windows_home_ignores_case_tilde_separators_and_verbatim_prefix() {
        let style = PathStyle::Windows;
        for same in [
            r"C:\Users\Hojin",
            r"c:\users\hojin",
            r"C:\USERS\HOJIN\",
            "C:/Users/Hojin",
            r"\\?\C:\Users\Hojin",
            "~",
            r"~\",
            "~/",
            r"C:\Users\Hojin\Documents\..",
            r"C:\Users\.\Hojin",
        ] {
            assert!(is_user_home_path(same, WINDOWS_HOME, style), "{same}");
        }
        for other in [
            r"C:\Users\Hojin\Documents",
            r"~\Documents",
            r"C:\Users\Hojin2",
            r"D:\Users\Hojin",
            r"C:\Users",
            r"C:\",
        ] {
            assert!(!is_user_home_path(other, WINDOWS_HOME, style), "{other}");
        }
        assert_eq!(path_key(r"C:\..\..", "", style), r"c:\");
        assert_eq!(
            path_key(r"\\?\UNC\server\share\x", "", style),
            r"\\server\share\x"
        );
    }

    #[test]
    fn macos_home_matches_users_folder_and_private_aliases() {
        let style = PathStyle::MacOs;
        let home = "/Users/hojin";
        for same in ["/Users/hojin", "/Users/hojin/", "/users/Hojin", "~", "~/"] {
            assert!(is_user_home_path(same, home, style), "{same}");
        }
        for other in ["/Users/hojin/Documents", "/Users", "/private/Users/hojin"] {
            assert!(!is_user_home_path(other, home, style), "{other}");
        }
        let temporary_home = "/var/folders/ab/T/home";
        assert!(is_user_home_path(
            "/private/var/folders/ab/T/home",
            temporary_home,
            style
        ));
        assert!(is_user_home_path("/private/tmp/h", "/tmp/h", style));
        assert!(!is_user_home_path(
            "/private/var/other",
            temporary_home,
            style
        ));
    }

    #[test]
    fn posix_home_is_case_sensitive() {
        let style = PathStyle::Posix;
        assert!(is_user_home_path("/home/hojin/", "/home/hojin", style));
        assert!(!is_user_home_path("/home/Hojin", "/home/hojin", style));
        assert!(!is_user_home_path("/home/hojin/src", "/home/hojin", style));
        assert!(!is_user_home_path("/home/hojin", "", style));
    }

    #[test]
    fn real_home_through_symbolic_links_and_tilde() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        fs::create_dir_all(home.join("Documents")).unwrap();
        assert!(is_user_home_session(&home, &home));
        assert!(is_user_home_session(Path::new("~"), &home));
        assert!(is_user_home_session(
            &home.join("Documents").join(".."),
            &home
        ));
        assert!(!is_user_home_session(&home.join("Documents"), &home));
        assert!(!is_user_home_session(Path::new("~/Documents"), &home));
        assert!(!is_user_home_session(root.path(), &home));
        #[cfg(unix)]
        {
            let link = root.path().join("home-link");
            std::os::unix::fs::symlink(&home, &link).unwrap();
            assert!(is_user_home_session(&link, &home));
            assert!(is_user_home_session(&home, &link));
            assert!(!is_user_home_session(&link.join("Documents"), &home));
        }
        #[cfg(windows)]
        {
            let upper = PathBuf::from(home.to_string_lossy().to_uppercase());
            assert!(is_user_home_session(&upper, &home));
        }
    }

    #[test]
    fn workspace_dir_names_one_task_folder() {
        let base = Path::new("/home/u");
        assert_eq!(
            workspace_dir(base, "2026-11-29", "Downloads 정리 plan!").unwrap(),
            base.join("hive-workspace/2026-11-29-downloads-정리-plan")
        );
        assert!(workspace_dir(base, "2026-13-01", "x").is_err());
        assert!(workspace_dir(base, "26-11-29", "x").is_err());
        assert!(workspace_dir(base, "2026-11-29", "--- !").is_err());
        assert_eq!(short_name(&"a".repeat(80)).unwrap().len(), 40);
        assert_eq!(
            archive_dir(base, "2026-11-29").unwrap(),
            base.join("hive-workspace/_archive-2026-11-29")
        );
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(20_786), "2026-11-29");
        assert_eq!(civil_date(11_016), "2000-02-29");
    }

    #[test]
    fn choices_round_trip_and_reject_unknown_values() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("docs");
        fs::create_dir(&folder).unwrap();
        let mut choices = FolderChoices::new();
        let key = choices.set(&folder, FolderChoice::Workspace);
        let text = choices.render().unwrap();
        let parsed = FolderChoices::parse(&text).unwrap();
        assert_eq!(parsed, choices);
        assert_eq!(parsed.exact(&folder), Some((key, FolderChoice::Workspace)));
        let mut changed = parsed;
        changed.set(&folder.join("."), FolderChoice::Direct);
        assert_eq!(changed.folders.len(), 1);
        assert_eq!(changed.exact(&folder).unwrap().1, FolderChoice::Direct);
        assert!(
            FolderChoices::parse("schema_version = 1\n[folders]\n\"/x\" = \"maybe\"\n").is_err()
        );
        assert!(FolderChoices::parse("schema_version = 2\n").is_err());
        // Tolerant reader (U3): a field from a newer Hive is ignored.
        assert_eq!(
            FolderChoices::parse("schema_version = 1\nother = 1\n").unwrap(),
            FolderChoices::new()
        );
        assert_eq!(FolderChoice::parse("project"), Some(FolderChoice::Project));
        assert_eq!(FolderChoice::parse("Project"), None);
    }

    #[test]
    fn hive_projects_never_ask_but_home_hive_does_not_count() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let project = home.join("code/app");
        let plain = home.join("Documents/notes");
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::create_dir_all(project.join(".hive")).unwrap();
        fs::create_dir_all(project.join("src/deep")).unwrap();
        fs::create_dir_all(&plain).unwrap();
        let none = FolderChoices::new();
        assert_eq!(decide(&home, &home, &none), Decision::Home);
        let real_project = fs::canonicalize(&project).unwrap();
        for folder in [&project, &project.join("src/deep")] {
            assert_eq!(
                decide(folder, &home, &none),
                Decision::HiveProject {
                    root: real_project.clone()
                }
            );
        }
        // The home folder's own ~/.hive/ does not make its subfolders a project.
        assert_eq!(hive_project_root(&plain, &home), None);
        assert!(matches!(decide(&plain, &home, &none), Decision::Ask { .. }));
        let mut choices = FolderChoices::new();
        choices.set(&home.join("Documents"), FolderChoice::Project);
        match decide(&plain, &home, &choices) {
            Decision::Recorded { choice, .. } => assert_eq!(choice, FolderChoice::Project),
            other => panic!("{other:?}"),
        }
        let inside = home.join("hive-workspace/2026-11-29-x");
        fs::create_dir_all(&inside).unwrap();
        assert_eq!(decide(&inside, &home, &none), Decision::InsideWorkspace);
    }

    #[test]
    fn a_hive_folder_above_the_home_folder_never_makes_its_subfolders_a_project() {
        // OV170-091: a home folder inside another folder that holds `.hive/` (a test home under
        // the real user folder's temporary folder) must not see that outer `.hive/`.
        let root = tempfile::tempdir().unwrap();
        let outer = root.path().join("outer");
        let home = outer.join("Temp/home");
        let plain = home.join("Documents/notes");
        fs::create_dir_all(outer.join(".hive/config")).unwrap();
        fs::create_dir_all(&plain).unwrap();
        let none = FolderChoices::new();
        assert_eq!(hive_project_root(&plain, &home), None);
        assert!(matches!(decide(&plain, &home, &none), Decision::Ask { .. }));
        let mut choices = FolderChoices::new();
        choices.set(&outer, FolderChoice::Direct);
        assert!(matches!(
            decide(&plain, &home, &choices),
            Decision::Ask { .. }
        ));
        // Outside the home folder the walk still reaches every folder above.
        let elsewhere = outer.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(
            hive_project_root(&elsewhere, &home),
            Some(fs::canonicalize(&outer).unwrap())
        );
    }

    #[test]
    fn outside_the_home_folder_the_walk_reaches_the_root() {
        // OV170-091: stopping at the home folder applies only when it is an ancestor of the
        // session folder. A project elsewhere, or in another user's folder, still finds a
        // `.hive/` any number of folders above.
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let home = top.join("users/me");
        let other_user = top.join("users/other/code/app/src");
        let project = top.join("proj/deep/er/src");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&other_user).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(top.join(".hive")).unwrap();
        let none = FolderChoices::new();
        for folder in [&project, &other_user] {
            assert_eq!(hive_project_root(folder, &home), Some(top.clone()));
            assert_eq!(
                decide(folder, &home, &none),
                Decision::HiveProject { root: top.clone() }
            );
        }
    }

    #[test]
    fn the_walk_lists_every_ancestor_unless_the_home_folder_is_one() {
        let collect = |start: &str, home: &str| {
            folders_below_home(Path::new(start), Path::new(home))
                .map(|folder| folder.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        if cfg!(windows) {
            assert_eq!(
                collect(r"D:\proj\src", r"C:\Users\me"),
                [r"D:\proj\src", r"D:\proj", r"D:\"]
            );
            assert_eq!(
                collect(r"C:\Users\other\code", r"C:\Users\me"),
                [
                    r"C:\Users\other\code",
                    r"C:\Users\other",
                    r"C:\Users",
                    r"C:\"
                ]
            );
            assert_eq!(
                collect(r"C:\Users\me\code\app", r"C:\Users\me"),
                [r"C:\Users\me\code\app", r"C:\Users\me\code"]
            );
            assert_eq!(
                collect(r"C:\Users\me", r"C:\Users\me"),
                Vec::<String>::new()
            );
        } else {
            assert_eq!(
                collect("/opt/proj/src", "/home/me"),
                ["/opt/proj/src", "/opt/proj", "/opt", "/"]
            );
            assert_eq!(
                collect("/home/other/code", "/home/me"),
                ["/home/other/code", "/home/other", "/home", "/"]
            );
            assert_eq!(
                collect("/home/me/code/app", "/home/me"),
                ["/home/me/code/app", "/home/me/code"]
            );
            assert_eq!(collect("/home/me", "/home/me"), Vec::<String>::new());
        }
    }

    #[test]
    fn the_home_folders_own_hive_is_never_a_project() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::create_dir_all(home.join("a/b")).unwrap();
        let none = FolderChoices::new();
        assert_eq!(hive_project_root(&home, &home), None);
        assert_eq!(hive_project_root(&home.join("a/b"), &home), None);
        assert_eq!(decide(&home, &home, &none), Decision::Home);
        assert!(matches!(
            decide(&home.join("a/b"), &home, &none),
            Decision::Ask { .. }
        ));
    }

    #[test]
    fn hive_source_workspace_is_a_project_but_other_markers_are_not() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let source = home.join("code/aigent-hive");
        let fake = home.join("code/fake");
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::create_dir_all(source.join("crates/deep")).unwrap();
        fs::create_dir_all(&fake).unwrap();
        fs::write(
            source.join(crate::SOURCE_MARKER_FILE),
            br#"{"schema_version":1,"kind":"aigent-hive-source-workspace","consumer_setup_allowed":false}"#,
        )
        .unwrap();
        fs::write(fake.join(crate::SOURCE_MARKER_FILE), b"{}").unwrap();
        let none = FolderChoices::new();
        let real_source = fs::canonicalize(&source).unwrap();
        for folder in [&source, &source.join("crates/deep")] {
            assert_eq!(
                decide(folder, &home, &none),
                Decision::HiveProject {
                    root: real_source.clone()
                }
            );
        }
        // A marker without the source kind is not the Hive source workspace.
        assert!(matches!(decide(&fake, &home, &none), Decision::Ask { .. }));
        // A marker in the home folder itself does not make its subfolders a project.
        fs::write(
            home.join(crate::SOURCE_MARKER_FILE),
            br#"{"kind":"aigent-hive-source-workspace"}"#,
        )
        .unwrap();
        assert!(matches!(decide(&fake, &home, &none), Decision::Ask { .. }));
    }

    #[test]
    fn rule_one_refuses_only_new_items_directly_under_home() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        fs::create_dir_all(home.join("Documents")).unwrap();
        fs::write(home.join("notes.md"), "x").unwrap();
        let deny = |target: &str| home_write_verdict(&home, Path::new(target), &home);
        assert_eq!(
            deny("report.md"),
            WriteVerdict::Deny {
                name: "report.md".to_owned()
            }
        );
        assert_eq!(
            deny("newdir/a.txt"),
            WriteVerdict::Deny {
                name: "newdir".to_owned()
            }
        );
        assert!(matches!(deny("~/plan.md"), WriteVerdict::Deny { .. }));
        assert!(matches!(
            home_write_verdict(&home, &home.join("x.ps1"), &home),
            WriteVerdict::Deny { .. }
        ));
        for allowed in [
            "notes.md",
            "Documents/new.md",
            ".gitconfig",
            ".claude/settings.json",
            "hive-workspace/2026-11-29-x/a.md",
            "hive-backups/a",
            "~/.claude/new.md",
        ] {
            assert_eq!(deny(allowed), WriteVerdict::Allow, "{allowed}");
        }
        assert_eq!(
            home_write_verdict(&home, &root.path().join("elsewhere.md"), &home),
            WriteVerdict::Allow
        );
        assert_eq!(
            home_write_verdict(
                &home.join("Documents"),
                Path::new("../Documents/b.md"),
                &home
            ),
            WriteVerdict::Allow
        );
    }

    #[test]
    fn new_items_skip_known_dot_and_hive_folders() {
        let known: BTreeSet<String> = ["a".to_owned()].into();
        let current: BTreeSet<String> = ["a", "b.md", ".cache", "hive-workspace", "c"]
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        assert_eq!(reportable_new_items(&known, &current), ["b.md", "c"]);
    }

    #[test]
    fn cleanup_excludes_system_app_and_dot_items() {
        for excluded in [
            "AppData",
            "appdata",
            "OneDrive",
            "OneDrive - Company",
            "NTUSER.DAT",
            "NTUSER.DAT{016888bd}.TM.blf",
            "ntuser.ini",
            "Library",
            ".claude",
            ".cargo",
            "hive-workspace",
            "Desktop",
        ] {
            assert!(is_cleanup_excluded(excluded), "{excluded}");
        }
        for candidate in [
            "des-temp",
            "hive-012-screen",
            "SCHEDULE_HANDOFF_CC.md",
            "install.ps1",
        ] {
            assert!(!is_cleanup_excluded(candidate), "{candidate}");
        }
    }
}
