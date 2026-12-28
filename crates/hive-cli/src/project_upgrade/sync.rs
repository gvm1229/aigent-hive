//! Project sync from the global Hive (OV170-029–032).
//!
//! `.hive/project.toml` is edited by people and holds the version range. `.hive/project.lock`
//! is written by Hive only and records the Hive version, the authenticated project base and
//! the digest of every Hive-managed file. A project without `.hive/` is never touched.
use super::store;
use super::{
    apply, ensure_pinned_consumer_target, failure, ledger_package, open_target_capability,
    package_relation, prepare_project, protection::protection_for, read_base_ledger,
    read_bounded_optional, read_mergeable, BaseLedger, PackageRelation, ProjectEvidence,
    ProjectResult, BASE_PATH, JOURNAL_PATH, MAX_LEDGER_BYTES, MAX_LOCK_BYTES, OVERRIDES_PATH,
};
use crate::user_setup::SelectedHost;
use cap_std::fs::Dir;
use hive_core::held_file;
use hive_core::held_lock::write_shared_file;
use hive_core::project_store::{toml_string, Contents, Home, ANSWERS_PATH, STORED};
use hive_core::sha256_digest;
use hive_update::UpdateError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

pub(super) const PROJECT_TOML: &str = ".hive/project.toml";
pub(super) const PROJECT_LOCK: &str = ".hive/project.lock";
const ACTION: &str = "SyncProjectHarness";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    major: u64,
    minor: u64,
}

impl Range {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.strip_suffix(".x").unwrap_or(text);
        let mut parts = trimmed.split('.');
        let (Some(major), Some(minor), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!(
                "range {text:?} must be MAJOR.MINOR, such as \"0.17\""
            ));
        };
        let number = |part: &str| {
            (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse::<u64>().ok())
                .flatten()
                .ok_or_else(|| format!("range {text:?} must be MAJOR.MINOR, such as \"0.17\""))
        };
        Ok(Self {
            major: number(major)?,
            minor: number(minor)?,
        })
    }

    pub(super) fn of(version: (u64, u64, u64)) -> Self {
        Self {
            major: version.0,
            minor: version.1,
        }
    }

    fn contains(self, version: (u64, u64, u64)) -> bool {
        self.major == version.0 && self.minor == version.1
    }

    pub(super) fn render(self) -> String {
        format!("{}.{}", self.major, self.minor)
    }
}

/// `MAJOR.MINOR.PATCH`, ignoring a pre-release or build suffix.
pub(crate) fn version(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Some(a)), Some(Some(b)), Some(Some(c)), None) => Some((a, b, c)),
        _ => None,
    }
}

/// What the global Hive may do with a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    /// Same version as recorded: only the lock may be refreshed.
    Current,
    /// Newer and inside the range: update automatically.
    Upgrade,
    /// Older than the recorded version: never write (forward only).
    Older,
    /// Outside the range: warn only until a person raises the range.
    OutOfRange,
}

pub(crate) fn gate(range: Range, recorded: (u64, u64, u64), global: (u64, u64, u64)) -> Gate {
    if global < recorded {
        Gate::Older
    } else if !range.contains(global) {
        Gate::OutOfRange
    } else if global == recorded {
        Gate::Current
    } else {
        Gate::Upgrade
    }
}

/// Read after `schema_version`; unknown tables and keys are allowed so a later 0.17.x can add
/// sections without an older 0.17.x failing (OV170-041).
#[derive(Deserialize)]
struct Settings {
    hive: HiveSection,
}

#[derive(Deserialize)]
struct HiveSection {
    range: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    schema_version: u32,
    hive_version: String,
    range: String,
    base_ledger_digest: String,
    #[serde(default)]
    files: Vec<LockFile>,
    #[serde(default)]
    #[allow(dead_code)]
    stored: Vec<LockStored>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LockFile {
    #[allow(dead_code)]
    path: String,
    #[allow(dead_code)]
    digest: String,
}

/// A Hive record moved into the lock (OV170-036); read by `hive_core::project_store`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LockStored {
    #[allow(dead_code)]
    path: String,
    #[allow(dead_code)]
    content: String,
}

/// The part of `project.toml` people own: schema and range.
pub(crate) fn render_settings_head(range: Range) -> String {
    let mut text = String::from(
        "# Aigent Hive project settings. People edit this file.\n\
         # [hive] range: Hive versions that may update this project's Hive files automatically.\n\
         # Raise it by hand (for example to the next MAJOR.MINOR) to accept a larger update.\n\
         schema_version = 1\n\n[hive]\n",
    );
    writeln!(text, "range = \"{}\"", range.render()).expect("formatting a String");
    text
}

/// A new `project.toml` before any setting has moved into it.
#[cfg(test)]
pub(crate) fn render_settings(range: Range) -> String {
    render_settings_head(range) + "\n" + &store::render_region(&Contents::new())
}

/// The exact lock for an authenticated base ledger and range, storing the Hive records
/// (`stored`, by old path) that moved into it (OV170-036).
pub(crate) fn render_lock(
    ledger_version: &str,
    ledger_digest: &str,
    range: Range,
    files: &[(String, String)],
    stored: &Contents,
) -> String {
    let mut text = format!(
        "# Written by Aigent Hive. Do not edit by hand.\n\
         # After a Git conflict in this file, run: hive project sync --target .\n\
         schema_version = 1\nhive_version = \"{ledger_version}\"\nrange = \"{}\"\n\
         base_ledger_digest = \"{ledger_digest}\"\n",
        range.render()
    );
    for (path, digest) in files {
        write!(
            text,
            "\n[[files]]\npath = \"{path}\"\ndigest = \"{digest}\"\n"
        )
        .expect("formatting a String");
    }
    for entry in STORED.iter().filter(|entry| entry.home == Home::Lock) {
        if let Some(content) = stored.get(entry.path) {
            write!(
                text,
                "\n[[stored]]\npath = \"{}\"\ncontent = {}\n",
                entry.path,
                toml_string(content)
            )
            .expect("formatting a String");
        }
    }
    text
}

pub(super) fn expected_lock(ledger: &BaseLedger, range: Range, stored: &Contents) -> String {
    let files: Vec<(String, String)> = ledger
        .files
        .iter()
        .map(|file| (file.path.clone(), file.content_digest.clone()))
        .collect();
    render_lock(
        &ledger.product_version,
        &ledger.ledger_digest,
        range,
        &files,
        stored,
    )
}

/// The Hive records the lock should store: each lock-home setting, wherever it is now.
fn lock_records(dir: &Dir) -> Result<Contents, UpdateError> {
    let mut contents = Contents::new();
    for entry in STORED.iter().filter(|entry| entry.home == Home::Lock) {
        if let Some(bytes) = read_bounded_optional(dir, Path::new(entry.path), MAX_LEDGER_BYTES)? {
            let text = String::from_utf8(bytes)
                .map_err(|_| UpdateError::Verification(format!("{} is not UTF-8", entry.path)))?;
            contents.insert(entry.path, text);
        }
    }
    Ok(contents)
}

pub(crate) fn has_conflict_markers(text: &str) -> bool {
    text.lines().any(|line| {
        line.starts_with("<<<<<<<")
            || line.starts_with(">>>>>>>")
            || line == "======="
            || line.starts_with("======= ")
    })
}

/// Problems the check-only mode reports for a project with `.hive/`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LockIssue {
    MissingSettings,
    InvalidSettings(String),
    MissingLock,
    ConflictMarkers,
    InvalidLock(String),
    /// Hive files and `project.lock` changed in different commits.
    OneSided,
    Stale,
    /// The project base was written by another package of this product (OV170-040).
    PackageMismatch {
        recorded: String,
        current: String,
    },
    /// The project base was written by a later package of this product (OV170-045).
    NewerPackage {
        recorded: String,
        current: String,
    },
    /// A Hive-managed file differs from the lock and from any recorded local override.
    UnrecordedChange(String),
}

impl LockIssue {
    fn message(&self) -> String {
        match self {
            Self::MissingSettings => format!("{PROJECT_TOML} is missing"),
            Self::InvalidSettings(error) => format!("{PROJECT_TOML} is invalid: {error}"),
            Self::MissingLock => format!("{PROJECT_LOCK} is missing"),
            Self::ConflictMarkers => format!("{PROJECT_LOCK} has Git conflict markers"),
            Self::InvalidLock(error) => format!("{PROJECT_LOCK} is invalid: {error}"),
            Self::OneSided => format!(
                "Hive files and {PROJECT_LOCK} changed in different commits; commit them together"
            ),
            Self::Stale => format!("{PROJECT_LOCK} does not match the Hive files"),
            Self::PackageMismatch { recorded, current } => {
                format!("project Hive files were written by {recorded}; this Hive is {current}")
            }
            Self::NewerPackage { recorded, current } => format!(
                "project Hive files were written by {recorded}, newer than this Hive {current}"
            ),
            Self::UnrecordedChange(path) => {
                format!("{path} changed outside Hive and is not recorded in {PROJECT_LOCK}")
            }
        }
    }
}

pub(super) fn parse_settings(text: &str) -> Result<Range, String> {
    // Markers are looked for only after a failed parse: a stored file may hold such lines.
    let table: toml::Table = toml::from_str(text).map_err(|error| {
        if has_conflict_markers(text) {
            "it has Git conflict markers".to_owned()
        } else {
            error.message().to_owned()
        }
    })?;
    match table.get("schema_version") {
        None => {
            return Err(
                "schema_version is missing; add schema_version = 1 as the first line".to_owned(),
            )
        }
        Some(toml::Value::Integer(1)) => {}
        Some(toml::Value::Integer(newer)) if *newer > 1 => {
            return Err(format!(
                "schema_version {newer} was written by a newer Hive; update Hive to read it"
            ))
        }
        Some(_) => return Err("schema_version must be 1".to_owned()),
    }
    let settings: Settings = table
        .try_into()
        .map_err(|error: toml::de::Error| error.message().to_owned())?;
    Range::parse(&settings.hive.range)
}

/// What `--check` found for one Hive-managed file (OV170-041).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FileState {
    /// Equals the authenticated base recorded in the lock.
    Base,
    /// Differs from the base and matches a recorded local override.
    UserModified,
    /// Differs from the base and from every recorded override.
    UnrecordedChange,
    /// Not present: the recorded host plugin provides this Skill (OV170-346).
    PluginProvided,
    /// Not present: the user deleted it, and Hive leaves it deleted (OV170-364). The lock names
    /// the file and the project does not hold it; that pair is the whole record.
    #[serde(rename = "user-deleted")]
    Missing,
}

/// Local digests recorded in the override ledger, by path.
pub(super) fn recorded_overrides(
    dir: &Dir,
) -> Result<std::collections::BTreeMap<String, String>, UpdateError> {
    let Some(bytes) = read_bounded_optional(dir, Path::new(OVERRIDES_PATH), MAX_LEDGER_BYTES)?
    else {
        return Ok(std::collections::BTreeMap::new());
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| UpdateError::Verification(format!("{OVERRIDES_PATH} is invalid")))?;
    Ok(value["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| {
            Some((
                file["path"].as_str()?.to_owned(),
                file["local_digest"].as_str()?.to_owned(),
            ))
        })
        .collect())
}

/// Compare every Hive-managed file on disk with the base and the recorded overrides.
pub(crate) fn file_states(
    dir: &Dir,
    ledger: &BaseLedger,
) -> Result<Vec<(String, FileState)>, UpdateError> {
    let overrides = recorded_overrides(dir)?;
    let provided = hive_render::project_skill_provider_bytes_in(dir)
        .ok()
        .flatten()
        .and_then(|bytes| {
            serde_json::from_slice::<hive_render::skill_delivery::SkillProviders>(&bytes).ok()
        })
        .map_or_else(std::collections::BTreeMap::new, |record| record.skills);
    ledger
        .files
        .iter()
        .map(|entry| {
            let state = match read_mergeable(dir, &entry.path)? {
                None if entry.kind == "skill"
                    && super::skill_of(&entry.path)
                        .is_some_and(|name| provided.contains_key(name)) =>
                {
                    FileState::PluginProvided
                }
                None => FileState::Missing,
                Some(bytes) if bytes == entry.content.as_bytes() => FileState::Base,
                Some(bytes)
                    if overrides.get(&entry.path).map(String::as_str)
                        == Some(sha256_digest(&bytes).as_str()) =>
                {
                    FileState::UserModified
                }
                Some(_) => FileState::UnrecordedChange,
            };
            Ok((entry.path.clone(), state))
        })
        .collect()
}

/// The Hive files the user deleted, by the same judgement for `sync`, `sync --check`,
/// `project upgrade` and `hive doctor` (OV170-364).
pub(crate) fn deleted_files(dir: &Dir) -> Result<Vec<String>, UpdateError> {
    let Some(ledger) = read_base_ledger(dir, None)? else {
        return Ok(Vec::new());
    };
    Ok(file_states(dir, &ledger)?
        .into_iter()
        .filter(|(_, state)| *state == FileState::Missing)
        .map(|(path, _)| path)
        .collect())
}

/// The part of a result message about deleted files; empty without any.
fn deleted_text(deleted: &[String]) -> String {
    const SHOWN: usize = 5;
    if deleted.is_empty() {
        return String::new();
    }
    let more = deleted.len().saturating_sub(SHOWN);
    format!(
        "; Hive files you deleted stay deleted: {}{}. To get one back, restore it from Git",
        deleted[..deleted.len().min(SHOWN)].join(", "),
        if more == 0 {
            String::new()
        } else {
            format!(" and {more} more")
        }
    )
}

/// U3 corpus: what [`recorded_overrides`] reads from the ledger, with its `schema_version`.
#[cfg(test)]
pub(super) fn override_ledger(
    dir: &Dir,
) -> Result<(std::collections::BTreeMap<String, String>, u32), UpdateError> {
    let recorded = recorded_overrides(dir)?;
    let bytes = read_bounded_optional(dir, Path::new(OVERRIDES_PATH), MAX_LEDGER_BYTES)?
        .ok_or_else(|| UpdateError::Verification(format!("{OVERRIDES_PATH} is missing")))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| UpdateError::Verification(format!("{OVERRIDES_PATH} is invalid")))?;
    let version = value["schema_version"]
        .as_u64()
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| {
            UpdateError::Verification(format!("{OVERRIDES_PATH} has no schema_version"))
        })?;
    Ok((recorded, version))
}

/// U3 corpus: the `schema_version` of a `project.lock` this Hive reads.
#[cfg(test)]
pub(super) fn lock_schema_version(text: &str) -> Result<u32, String> {
    parse_lock(text).map(|lock| lock.schema_version)
}

fn parse_lock(text: &str) -> Result<Lock, String> {
    let lock: Lock = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    if lock.schema_version != 1 || version(&lock.hive_version).is_none() {
        return Err("schema_version or hive_version is invalid".to_owned());
    }
    Range::parse(&lock.range)?;
    if lock.files.iter().any(|file| file.path.is_empty()) {
        return Err("file path is empty".to_owned());
    }
    Ok(lock)
}

/// Compares the settings and lock with the authenticated base, without writing.
pub(crate) fn lock_issues(
    settings: Option<&str>,
    lock: Option<&str>,
    ledger_version: &str,
    ledger_digest: &str,
    expected: impl Fn(Range) -> String,
) -> Vec<LockIssue> {
    let mut issues = Vec::new();
    let range = match settings.map(parse_settings) {
        None => {
            issues.push(LockIssue::MissingSettings);
            None
        }
        Some(Err(error)) => {
            issues.push(LockIssue::InvalidSettings(error));
            None
        }
        Some(Ok(range)) => Some(range),
    };
    let Some(lock) = lock else {
        issues.push(LockIssue::MissingLock);
        return issues;
    };
    if has_conflict_markers(lock) {
        issues.push(LockIssue::ConflictMarkers);
        return issues;
    }
    match parse_lock(lock) {
        Err(error) => issues.push(LockIssue::InvalidLock(error)),
        Ok(parsed) => {
            if parsed.base_ledger_digest != ledger_digest || parsed.hive_version != ledger_version {
                issues.push(LockIssue::OneSided);
            } else if range.is_some_and(|range| expected(range) != lock) {
                issues.push(LockIssue::Stale);
            }
        }
    }
    issues
}

/// Reads `project.toml` or `project.lock` for parsing and comparison only, with LF line ends:
/// a `core.autocrlf=true` checkout holds the same text with CRLF, which `sync` already treats as
/// current, so `sync --check` must not call it stale (OV170-084, OV170-091).
fn read_text(dir: &Dir, relative: &str) -> Result<Option<String>, UpdateError> {
    let limit = if relative == PROJECT_LOCK {
        MAX_LOCK_BYTES
    } else {
        store::MAX_SETTINGS_BYTES
    };
    read_bounded_optional(dir, Path::new(relative), limit)?
        .map(|bytes| hive_core::project_store::record_line_ends(Path::new(relative), bytes))
        .map(|bytes| {
            String::from_utf8(bytes)
                .map_err(|_| UpdateError::Verification(format!("{relative} is not UTF-8")))
        })
        .transpose()
}

fn write_text(dir: &Dir, relative: &str, text: &str) -> Result<(), UpdateError> {
    let temporary = format!("{relative}.tmp-sync");
    write_shared_file(dir, Path::new(&temporary), text.as_bytes())
        .and_then(|()| held_file::wait_for(relative, || dir.rename(&temporary, dir, relative)))
        .map_err(|error| {
            let _ = dir.remove_file(&temporary);
            UpdateError::Internal(format!("could not write {relative}: {error}"))
        })
}

/// True only for a real `.hive` directory; a missing or symlinked one means "not a Hive project".
fn has_hive(target: &Path) -> bool {
    std::fs::symlink_metadata(target.join(".hive")).is_ok_and(|meta| meta.is_dir())
}

pub(super) fn git(target: &Path, arguments: &[&str]) -> Option<String> {
    let output = crate::user_install::git_command()
        .arg("-C")
        .arg(target)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The exact bytes the last commit holds for a project file.
pub(super) fn committed_bytes(target: &Path, path: &str) -> Option<Vec<u8>> {
    let output = crate::user_install::git_command()
        .arg("-C")
        .arg(target)
        .args(["show", &format!("HEAD:./{path}")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

/// The Hive records and settings whose uncommitted changes make a sync wait, besides the managed
/// files.
const HIVE_PATHS: [&str; 5] = [
    PROJECT_TOML,
    PROJECT_LOCK,
    BASE_PATH,
    ".hive/config",
    ".hive/setup-answers.yml",
];

/// The paths, relative to the project, behind the `uncommitted-hive-changes` of [`skip_reason`].
pub(super) fn uncommitted_paths(target: &Path, managed: &[String]) -> Vec<String> {
    let mut arguments = vec![
        "diff",
        "--name-only",
        "--no-renames",
        "--relative",
        "-z",
        "HEAD",
        "--",
    ];
    arguments.extend(HIVE_PATHS);
    arguments.extend(managed.iter().map(String::as_str));
    git(target, &arguments)
        .unwrap_or_default()
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Why an automatic sync waits for a later session, if it must.
pub(crate) fn skip_reason(target: &Path, managed: &[String]) -> Option<&'static str> {
    // Without a working Git, uncommitted edits cannot be told apart: wait (OV170-044).
    let Some(git_dir) = git(target, &["rev-parse", "--absolute-git-dir"]) else {
        return Some("git-unavailable");
    };
    let git_dir = PathBuf::from(git_dir);
    for marker in [
        "rebase-merge",
        "rebase-apply",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
    ] {
        if git_dir.join(marker).exists() {
            return Some("rebase-or-merge");
        }
    }
    let mut arguments = vec!["status", "--porcelain", "--untracked-files=no", "--"];
    arguments.extend(HIVE_PATHS);
    arguments.extend(managed.iter().map(String::as_str));
    let Some(status) = git(target, &arguments) else {
        return Some("git-unavailable");
    };
    (!status.is_empty()).then_some("uncommitted-hive-changes")
}

/// The nearest folder at or above `start`, inside its Git work tree, that has `.hive/`. A session
/// opened in a subfolder still finds its project; the walk never leaves the repository, so a
/// user-root `.hive/` above it is never taken for a project (OV170-044).
pub(crate) fn project_root(start: &Path) -> Option<PathBuf> {
    if has_hive(start) {
        return Some(start.to_path_buf());
    }
    let top = PathBuf::from(git(start, &["rev-parse", "--show-toplevel"])?);
    let top = top.canonicalize().unwrap_or(top);
    let start = start.canonicalize().ok()?;
    start
        .ancestors()
        .skip(1)
        .take_while(|folder| folder.starts_with(&top))
        .find(|folder| has_hive(folder))
        .map(Path::to_path_buf)
}

fn result(code: &'static str, message: String, changed: Vec<String>, data: Value) -> ProjectResult {
    ProjectResult {
        schema_version: 1,
        action: ACTION,
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths: changed,
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Apply,
    Check,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hook {
    None,
    Claude,
    Codex,
    Antigravity,
}

pub(super) struct SyncArguments {
    target: PathBuf,
    mode: Mode,
    hook: Hook,
    /// The session the start hook named on standard input.
    session: Option<String>,
}

pub(super) fn parse(arguments: &[String]) -> Result<SyncArguments, UpdateError> {
    let mut target = None;
    let mut mode = Mode::Apply;
    let mut hook = Hook::None;
    let mut stdin_json = false;
    let mut session = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--target" => {
                index += 1;
                target = Some(PathBuf::from(arguments.get(index).ok_or_else(|| {
                    UpdateError::Input("--target requires a directory".to_owned())
                })?));
            }
            "--check" => mode = Mode::Check,
            "--apply" => mode = Mode::Apply,
            "--hook" => {
                index += 1;
                hook = match arguments.get(index).map(String::as_str) {
                    Some("claude") => Hook::Claude,
                    Some("codex") => Hook::Codex,
                    Some("antigravity") => Hook::Antigravity,
                    _ => {
                        return Err(UpdateError::Input(
                            "--hook must be claude, codex, or antigravity".to_owned(),
                        ))
                    }
                };
            }
            "--stdin-json" => stdin_json = true,
            "--output" => index += 1,
            other => {
                return Err(UpdateError::Input(format!(
                    "unknown project sync option {other}"
                )))
            }
        }
        index += 1;
    }
    if target.is_none() && stdin_json {
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin().take(64 * 1024), &mut input)
            .map_err(|error| UpdateError::Input(error.to_string()))?;
        let value: Value = serde_json::from_str(&input).unwrap_or(Value::Null);
        session = value["session_id"]
            .as_str()
            .or_else(|| value["conversationId"].as_str())
            .map(str::to_owned);
        target = value["cwd"]
            .as_str()
            .or_else(|| value["workspacePaths"][0].as_str())
            .map(PathBuf::from);
    }
    let target = match target {
        Some(target) => target,
        None if hook != Hook::None => {
            std::env::current_dir().map_err(|error| UpdateError::Input(error.to_string()))?
        }
        None => {
            return Err(UpdateError::Input(
                "project sync requires --target <dir>".to_owned(),
            ))
        }
    };
    if mode == Mode::Check && hook != Hook::None {
        return Err(UpdateError::Input(
            "--check cannot run as a hook".to_owned(),
        ));
    }
    Ok(SyncArguments {
        target,
        mode,
        hook,
        session,
    })
}

use std::io::Read as _;

/// The outcome of `--check`: a result, or what is wrong and the next step that settles it.
enum Checked {
    Fine(ProjectResult),
    Wrong { message: String, next: String },
}

/// The command line as a person can run it. The path is always quoted: it may hold spaces, and
/// Git Bash drops the backslashes of an unquoted Windows path.
fn command(target: &Path, words: &str, mode: &str) -> String {
    format!(
        "`hive project {words} --target \"{}\"{mode}`",
        target.display()
    )
}

/// What settles the issues. A sync that would only wait or refuse is never the whole advice.
fn next_step(
    target: &Path,
    dir: &Dir,
    ledger: &BaseLedger,
    settings: Option<&str>,
    issues: &[LockIssue],
) -> Result<String, UpdateError> {
    let sync = command(target, "sync", "");
    let any = |wanted: fn(&LockIssue) -> bool| issues.iter().any(wanted);
    if any(|issue| matches!(issue, LockIssue::NewerPackage { .. })) {
        return Ok("update Hive with `hive update`".to_owned());
    }
    if any(|issue| matches!(issue, LockIssue::InvalidSettings(_))) {
        return Ok(format!(
            "correct {PROJECT_TOML} and commit it, then run {sync}"
        ));
    }
    // Once the settings moved into it, a deleted project.toml is refused, not refilled.
    if any(|issue| matches!(issue, LockIssue::MissingSettings))
        && super::read_physical_bounded(dir, Path::new(BASE_PATH), MAX_LEDGER_BYTES)?.is_none()
    {
        return Ok(format!("restore {PROJECT_TOML} from Git, then run {sync}"));
    }
    let global = version(env!("CARGO_PKG_VERSION"));
    let range = settings.and_then(|text| parse_settings(text).ok());
    if let (Some(range), Some(recorded), Some(global)) =
        (range, version(&ledger.product_version), global)
    {
        if gate(range, recorded, global) == Gate::OutOfRange {
            return Ok(format!(
                "to accept this Hive, set [hive] range = \"{}\" in {PROJECT_TOML} and commit it, then run {sync}",
                Range::of(global).render()
            ));
        }
    }
    let managed: Vec<String> = ledger.files.iter().map(|file| file.path.clone()).collect();
    Ok(match skip_reason(target, &managed) {
        None => format!("run {sync}"),
        Some("rebase-or-merge") => {
            format!("finish the merge or rebase in progress, then run {sync}")
        }
        Some("git-unavailable") => {
            format!("run {}", command(target, "upgrade", " --apply"))
        }
        Some(_) => {
            let paths = uncommitted_paths(target, &managed);
            let paths = if paths.is_empty() {
                "the Hive files".to_owned()
            } else {
                paths.join(", ")
            };
            format!("commit or undo the changes in {paths}, then run {sync}")
        }
    })
}

#[cfg(test)]
pub(super) fn check(target: &Path) -> Result<ProjectResult, UpdateError> {
    match inspect(target)? {
        Checked::Fine(result) => Ok(result),
        Checked::Wrong { message, next } => {
            Err(UpdateError::Verification(format!("{message} | {next}")))
        }
    }
}

fn inspect(target: &Path) -> Result<Checked, UpdateError> {
    let dir = open_target_capability(target)?;
    ensure_pinned_consumer_target(&dir)?;
    let Some(ledger) = read_base_ledger(&dir, None)? else {
        return Ok(Checked::Fine(result(
            "hive.project-sync-no-base",
            "project has no Hive base ledger; nothing to check".to_owned(),
            Vec::new(),
            json!({"mode": "check"}),
        )));
    };
    let settings = read_text(&dir, PROJECT_TOML)?;
    let lock = read_text(&dir, PROJECT_LOCK)?;
    let records = lock_records(&dir)?;
    let mut issues = lock_issues(
        settings.as_deref(),
        lock.as_deref(),
        &ledger.product_version,
        &ledger.ledger_digest,
        |range| expected_lock(&ledger, range, &records),
    );
    let recorded = ledger_package(&ledger);
    let current = env!("HIVE_PACKAGE_VERSION").to_owned();
    match package_relation(&ledger, &current) {
        PackageRelation::Prior => issues.push(LockIssue::PackageMismatch { recorded, current }),
        PackageRelation::Newer => issues.push(LockIssue::NewerPackage { recorded, current }),
        PackageRelation::Same => {}
    }
    if sync_reaches_the_records(target, &ledger, settings.as_deref()) {
        store::refuse_two_copies(&dir)?;
    }
    let states = file_states(&dir, &ledger)?;
    let mut deleted = Vec::new();
    for (path, state) in &states {
        match state {
            FileState::UnrecordedChange => issues.push(LockIssue::UnrecordedChange(path.clone())),
            FileState::Missing => deleted.push(path.clone()),
            FileState::Base | FileState::UserModified | FileState::PluginProvided => {}
        }
    }
    let files: Vec<Value> = states
        .iter()
        .map(|(path, state)| json!({"path": path, "state": state}))
        .collect();
    if issues.is_empty() {
        return Ok(Checked::Fine(result(
            "hive.project-sync-checked",
            format!(
                "project Hive files match project.lock{}",
                deleted_text(&deleted)
            ),
            Vec::new(),
            json!({"mode": "check", "hive_version": ledger.product_version,
                "package_version": ledger_package(&ledger), "files": files,
                "deleted_files": deleted}),
        )));
    }
    let messages: Vec<String> = issues.iter().map(LockIssue::message).collect();
    Ok(Checked::Wrong {
        message: messages.join("; "),
        next: next_step(target, &dir, &ledger, settings.as_deref(), &issues)?,
    })
}

/// Whether a sync would get as far as writing the records: the same waits and version gates as
/// [`sync_with`]. Only then does `--check` report what that write refuses (OV170-425).
fn sync_reaches_the_records(target: &Path, ledger: &BaseLedger, settings: Option<&str>) -> bool {
    let (Some(recorded), Some(global)) = (
        version(&ledger.product_version),
        version(env!("CARGO_PKG_VERSION")),
    ) else {
        return false;
    };
    let range = match settings {
        Some(text) => parse_settings(text).ok(),
        None => Some(Range::of(recorded)),
    };
    let managed: Vec<String> = ledger.files.iter().map(|file| file.path.clone()).collect();
    package_relation(ledger, env!("HIVE_PACKAGE_VERSION")) != PackageRelation::Newer
        && range.is_some_and(|range| {
            matches!(gate(range, recorded, global), Gate::Current | Gate::Upgrade)
        })
        && skip_reason(target, &managed).is_none()
}

/// OV170-037: the one gate shared with `project upgrade --apply`. `None` means the plan may
/// apply on its own; otherwise the needs-review result, and nothing is written.
pub(super) fn gate_review(
    plan: &super::UpgradePlan,
    target: &Path,
    data: impl Fn(Value) -> Value,
) -> Option<ProjectResult> {
    needs_review(
        &plan.review_needs(),
        &json!(plan.protection()),
        target,
        data,
    )
}

fn needs_review(
    needs: &super::protection::ReviewNeeds,
    protection_classes: &Value,
    target: &Path,
    data: impl Fn(Value) -> Value,
) -> Option<ProjectResult> {
    if needs.is_empty() {
        return None;
    }
    let message = if needs.protected.is_empty() {
        "overlapping user edits need review; no files changed".to_owned()
    } else {
        format!(
            "the update changes files that hold your answers or approvals ({}); no files changed",
            needs.protected.join(", ")
        )
    };
    let mut needs_review = result(
        "hive.project-sync-needs-review",
        message,
        Vec::new(),
        data(json!({"conflicts": needs.overlapping,
            "protected_changes": needs.protected,
            "protection_classes": protection_classes})),
    );
    needs_review.next_action = Some(format!(
        "review with {}, then run {}",
        command(target, "upgrade", " --dry-run"),
        command(target, "upgrade", " --apply")
    ));
    if let Some(data) = needs_review.data.as_mut() {
        data["migration_guide"] = crate::migration::project_pointer("4.6");
    }
    Some(needs_review)
}

pub(super) fn sync(target: &Path) -> Result<ProjectResult, UpdateError> {
    sync_as(target, env!("HIVE_PACKAGE_VERSION"))
}

/// `sync` as the given running package; tests use it to act as another package of this product.
pub(super) fn sync_as(target: &Path, to_package: &str) -> Result<ProjectResult, UpdateError> {
    super::repair::remove_leftover_materials(target);
    sync_with(target, to_package, None, false, Found::AsLeft)
}

/// What a sync finds in the project.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Found {
    /// The project as somebody left it; a stopped upgrade in it goes to the repair.
    AsLeft,
    /// Files this command itself just recovered, repaired or rebuilt, settings still in their old
    /// files. `copies`: the shared Skill copies of a compact project were on their way back.
    JustSettled { copies: bool },
}

/// What the first-run migration did with one registered project (OV170-089 U2).
#[derive(Debug)]
pub(crate) enum FirstRun {
    /// The folder has no `.hive/`: not a Hive project, never written.
    NotHive,
    /// Already on this Hive's structure: nothing to do.
    Current,
    /// Moved to this Hive's structure after a backup.
    Migrated,
    /// Rebuilt as a fresh structure after a backup, the user's bytes kept (0.8.0–0.9.4 shapes).
    Rebuilt,
    /// A merge, rebase or cherry-pick is in progress: nothing touched. The next Hive run after
    /// it finishes converts the project without asking anything.
    WaitsForMerge,
    /// Conversion failed after the backup; the reason. The next run tries again.
    Failed { reason: String },
}

/// What the first run sees in one project: its base ledger and whether it is already in this
/// Hive's structure (settings present, no old settings file, recorded version not older).
/// `None` when this product's own version cannot be read, an error when another program keeps one of
/// the records open: a record that is only held is not unreadable, and must not start a rebuild.
fn first_run_state(target: &Path) -> Option<Result<(Option<BaseLedger>, bool), String>> {
    let global = version(env!("CARGO_PKG_VERSION"))?;
    let inspected = (|| {
        let dir = open_target_capability(target)?;
        let ledger = read_base_ledger(&dir, None)?;
        let settings = read_text(&dir, PROJECT_TOML)?;
        let lock = read_text(&dir, PROJECT_LOCK)?
            .filter(|text| !has_conflict_markers(text))
            .and_then(|text| parse_lock(&text).ok())
            .and_then(|lock| version(&lock.hive_version));
        Ok::<_, UpdateError>((ledger, settings.is_some(), lock))
    })();
    if let Err(error) = &inspected {
        let error = error.to_string();
        if error.contains(held_file::HELD) {
            return Some(Err(error));
        }
    }
    let old_files = STORED
        .iter()
        .any(|entry| std::fs::symlink_metadata(target.join(entry.path)).is_ok());
    let (ledger, settings_present, lock_version) = inspected.unwrap_or_default();
    let recorded = ledger.as_ref().and_then(|ledger| {
        version(&ledger.product_version)
            .map(|ledger| lock_version.map_or(ledger, |lock| lock.max(ledger)))
    });
    let lock_present = std::fs::symlink_metadata(target.join(PROJECT_LOCK)).is_ok();
    let current = settings_present
        && lock_present
        && !old_files
        && recorded.is_some_and(|recorded| recorded >= global);
    Some(Ok((ledger, current)))
}

/// OV170-089: a Hive project that still needs the first-run conversion. Lets leftover old
/// structure start the conversion even when `~/.hive/migrations/` (derived state) was lost.
/// Runs on every command while no marker exists, and on the current project after one, so it
/// stays cheap: `stat` calls only, no reads and no walks into the project tree. Pure
/// leftover-structure detection: setup, refresh and `hive update --target` all leave the 0.17.0
/// layout, so any old settings file, or a missing `project.toml` or `project.lock`, is old
/// structure whatever version recorded it.
pub(crate) fn needs_first_run(target: &Path) -> bool {
    let exists = |path: &str| std::fs::symlink_metadata(target.join(path)).is_ok();
    has_hive(target)
        && (!exists(PROJECT_TOML)
            || !exists(PROJECT_LOCK)
            || STORED.iter().any(|entry| exists(entry.path)))
}

/// OV170-089 U2: move one registered project to this Hive's structure.
///
/// Rules (reviewer decision a, 2026-12-08): always back up first, convert silently, leave no
/// old structure. A project without `project.toml` gets this Hive's range. Uncommitted Hive
/// edits and changed protected answer or approval files never stop the conversion: edits are
/// carried into the new files and protected bytes stay exactly as they are. Only a merge,
/// rebase or cherry-pick in progress waits. A project the ordinary sync cannot move (no base
/// ledger, an unreadable or unauthenticated old base) is rebuilt from the backup.
pub(crate) fn first_run(target: &Path, user_root: &Path, backup_root: &Path) -> FirstRun {
    if !has_hive(target) {
        return FirstRun::NotHive;
    }
    if merge_in_progress(target) {
        return FirstRun::WaitsForMerge;
    }
    let (Some(global), Some(state)) = (version(env!("CARGO_PKG_VERSION")), first_run_state(target))
    else {
        return FirstRun::Failed {
            reason: "product version is invalid".to_owned(),
        };
    };
    let (ledger, current) = match state {
        Ok(state) => state,
        Err(reason) => return FirstRun::Failed { reason },
    };
    if current {
        return FirstRun::Current;
    }
    let named = |reason: &str| reason.replace("<project>", &target.display().to_string());
    // Files a stopped upgrade left are not the user's edits: the repair takes this project.
    if let Some(ledger) = &ledger {
        let checked = open_target_capability(target).and_then(|dir| {
            if matches!(
                super::repair::journal(&dir),
                super::repair::JournalState::None
            ) {
                super::ensure_not_left_unfolded(&dir, ledger)
            } else {
                Ok(())
            }
        });
        if let Err(error) = checked {
            return FirstRun::Failed {
                reason: named(&error.to_string()),
            };
        }
    }
    let managed: Vec<String> = ledger.as_ref().map_or_else(Vec::new, |ledger| {
        ledger.files.iter().map(|file| file.path.clone()).collect()
    });
    match back_up_project(target, &managed, backup_root) {
        Ok(_) => {}
        Err(error) => {
            return FirstRun::Failed {
                reason: format!("backup failed, nothing changed: {error}"),
            }
        }
    }
    // OV170-100: all or nothing. Every file the conversion can touch is read first; a failed
    // conversion puts the project back exactly as it was (the backup stays as well).
    let mut rollback = match Rollback::take(target, &managed) {
        Ok(rollback) => rollback,
        Err(error) => {
            return FirstRun::Failed {
                reason: format!("reading the project failed, nothing changed: {error}"),
            }
        }
    };
    let outcome = convert(target, user_root, global, ledger.is_some(), &mut rollback);
    #[cfg(test)]
    let outcome = if FAIL_AFTER_CONVERSION.with(std::cell::Cell::get) {
        FirstRun::Failed {
            reason: "injected failure after the conversion wrote its files".to_owned(),
        }
    } else {
        outcome
    };
    match outcome {
        FirstRun::Failed { reason } => match rollback.restore() {
            Ok(()) => FirstRun::Failed {
                reason: named(&reason),
            },
            Err(error) => FirstRun::Failed {
                reason: format!(
                    "{}; putting the project back failed: {error}",
                    named(&reason)
                ),
            },
        },
        outcome => outcome,
    }
}

#[cfg(test)]
thread_local! {
    /// Fail a first-run conversion after it wrote every file, before it reports success.
    pub(super) static FAIL_AFTER_CONVERSION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The conversion itself, after the backup: the ordinary sync, or a rebuild.
fn convert(
    target: &Path,
    user_root: &Path,
    global: (u64, u64, u64),
    has_ledger: bool,
    rollback: &mut Rollback,
) -> FirstRun {
    if !has_ledger {
        return rebuild(target, user_root, global, rollback);
    }
    let mut outcome = sync_with(
        target,
        env!("HIVE_PACKAGE_VERSION"),
        Some(Range::of(global)),
        true,
        Found::AsLeft,
    );
    if matches!(outcome, Err(UpdateError::RecoveryRequired(_))) {
        // A journal left by an interrupted project upgrade: finish it, then convert.
        let recovered = open_target_capability(target).and_then(|dir| super::recover(&dir));
        if let Err(error) = recovered {
            return FirstRun::Failed {
                reason: format!("finishing the interrupted project upgrade failed: {error}"),
            };
        }
        outcome = sync_with(
            target,
            env!("HIVE_PACKAGE_VERSION"),
            Some(Range::of(global)),
            true,
            Found::JustSettled { copies: false },
        );
    }
    match outcome {
        Ok(result)
            if matches!(
                result.code,
                "hive.project-synced" | "hive.project-sync-current" | "hive.project-sync-recorded"
            ) =>
        {
            FirstRun::Migrated
        }
        Ok(result) if result.code == "hive.project-sync-skipped" => FirstRun::WaitsForMerge,
        // Written by a later Hive: this one must not rewrite it, and the project is not current.
        // It stays pending, so the done marker is never written over old structure.
        Ok(result) if result.code == "hive.project-sync-older-hive" => FirstRun::Failed {
            reason: result.message,
        },
        Ok(_) | Err(UpdateError::Verification(_) | UpdateError::Input(_)) => {
            // The ordinary sync may have written part of the conversion before it stopped; the
            // rebuild starts from the original bytes (U2, all or nothing; #407 defect 8).
            if let Err(error) = rollback.restore() {
                return FirstRun::Failed {
                    reason: format!("putting the project back before the rebuild failed: {error}"),
                };
            }
            rebuild(target, user_root, global, rollback)
        }
        Err(error) => FirstRun::Failed {
            reason: error.to_string(),
        },
    }
}

/// A merge, rebase, cherry-pick or revert in progress in the project's Git repository.
pub(super) fn merge_in_progress(target: &Path) -> bool {
    git(target, &["rev-parse", "--absolute-git-dir"]).is_some_and(|git_dir| {
        let git_dir = PathBuf::from(git_dir);
        [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
        ]
        .iter()
        .any(|marker| git_dir.join(marker).exists())
    })
}

/// Top-level host files a project setup writes; backed up even without a base ledger.
const HOST_FILES: [&str; 6] = [
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
    ".agents",
    ".claude",
    ".codex",
];

/// Copy the project's `.hive/`, its Hive-managed files and its host files, byte for byte,
/// before any change. Returns the backup folder.
pub(super) fn back_up_project(
    target: &Path,
    managed: &[String],
    backup_root: &Path,
) -> Result<PathBuf, std::io::Error> {
    let name = target.file_name().map_or_else(
        || "project".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    let digest = sha256_digest(target.to_string_lossy().as_bytes());
    let destination = backup_root.join(format!("{name}-{}", &digest["sha256:".len()..][..12]));
    copy_tree(&target.join(".hive"), &destination.join(".hive"))?;
    let extra = HOST_FILES.iter().map(|path| (*path).to_owned());
    for path in managed.iter().cloned().chain(extra) {
        let relative = Path::new(&path);
        if relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
            || relative.starts_with(".hive")
        {
            continue;
        }
        let source = target.join(relative);
        let Ok(meta) = std::fs::symlink_metadata(&source) else {
            continue;
        };
        let copy = destination.join(relative);
        if meta.is_dir() {
            copy_tree(&source, &copy)?;
        } else if meta.is_file() {
            if let Some(parent) = copy.parent() {
                std::fs::create_dir_all(parent)?;
            }
            held_file::wait_for(&path, || std::fs::copy(&source, &copy))?;
        }
    }
    Ok(destination)
}

/// OV170-089 (reviewer decision b): rebuild a project the ordinary sync cannot move.
///
/// 0.8.0–0.9.4 projects have no authenticated stable base, so no migration link exists. After
/// the byte-for-byte backup this Hive renders a fresh project from the project's own saved
/// answers in a disposable folder, then merges it in:
/// - a file the old Hive wrote and nobody changed (its bytes match the old base ledger) takes
///   the fresh bytes; a Hive file the old base listed that the fresh render no longer has is
///   removed (the backup keeps it);
/// - every other existing file is the user's: its bytes stay exactly as they are;
/// - files only the fresh render has are added, and the fresh base ledger replaces the old one.
///
/// Then the first-run sync moves the settings into `project.toml` and `project.lock` and
/// records the kept user bytes as local overrides.
fn rebuild(
    target: &Path,
    user_root: &Path,
    global: (u64, u64, u64),
    rollback: &mut Rollback,
) -> FirstRun {
    let merged = render_fresh(target, user_root).and_then(|(_stage, stage)| {
        // Whatever the fresh render adds is covered by the rollback before it is written.
        for relative in relative_files(&stage) {
            if let Some(std::path::Component::Normal(top)) = relative.components().next() {
                rollback
                    .cover(Path::new(top))
                    .map_err(|error| format!("reading the project failed: {error}"))?;
            }
        }
        merge_fresh(target, &stage)
    });
    let copies = match merged {
        Ok(copies) => copies,
        Err(reason) => return FirstRun::Failed { reason },
    };
    match sync_with(
        target,
        env!("HIVE_PACKAGE_VERSION"),
        Some(Range::of(global)),
        true,
        Found::JustSettled { copies },
    ) {
        // The fresh render is already merged in: a sync that does not finish the conversion
        // leaves the project as it was before (U2, all or nothing; #407 defect 8).
        Ok(result) if result.code == "hive.project-sync-skipped" => match rollback.restore() {
            Ok(()) => FirstRun::WaitsForMerge,
            Err(error) => FirstRun::Failed {
                reason: format!("putting the project back failed: {error}"),
            },
        },
        // Still outside the recorded range: nothing was converted, so the first run fails and
        // its rollback restores the rebuilt files.
        Ok(result) if result.code == "hive.project-sync-out-of-range" => FirstRun::Failed {
            reason: format!("{}: {}", result.code, result.message),
        },
        Ok(result) if result.status == "success" => FirstRun::Rebuilt,
        Ok(result) => FirstRun::Failed {
            reason: format!("{}: {}", result.code, result.message),
        },
        Err(error) => FirstRun::Failed {
            reason: error.to_string(),
        },
    }
}

const DEFAULT_USER_SETTINGS: &str = r"schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
profile:
  contexts: []
  description: Hive user
persona:
  id: balanced
selected_hosts: [codex]
skills:
  mode: all
usage_monitor:
  enabled: true
  threshold_remaining_percent: 20
  codexbar_fallback_enabled: true
  discord:
    enabled: false
";

/// Minimal answers for a project whose saved answers this Hive cannot read (0.8.0 shapes).
fn default_answers(target: &Path) -> String {
    let name: String = target
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_lowercase())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let name = name.trim_matches('-');
    let name = if name.is_empty() { "project" } else { name };
    format!(
        "schema_version: 1\nproject_name: \"{name}\"\nproject_identity: \"{name}\"\n\
         setup_mode: \"expedited\"\nproject_kind: \"general\"\nprimary_host: \"codex\"\n"
    )
}

/// Render this Hive's project files into a disposable folder from the project's own answers.
/// The render uses a disposable user root holding only a copy of the user's settings, so the
/// disposable folder is never registered as a project.
pub(super) fn render_fresh(
    target: &Path,
    user_root: &Path,
) -> Result<(tempfile::TempDir, PathBuf), String> {
    render_fresh_in(target, user_root, &std::env::temp_dir())
}

/// [`render_fresh`] with disposable folders under `temporary` (tests pass a linked folder).
fn render_fresh_in(
    target: &Path,
    user_root: &Path,
    temporary: &Path,
) -> Result<(tempfile::TempDir, PathBuf), String> {
    let scratch = tempfile::tempdir_in(temporary).map_err(|error| error.to_string())?;
    let stage = tempfile::tempdir_in(temporary).map_err(|error| error.to_string())?;
    // The system temporary folder may sit behind a symbolic link (macOS `/var` ->
    // `/private/var`), and project writes refuse any link in the target path: render into the
    // resolved real folders.
    let scratch_path = scratch
        .path()
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let stage_path = stage
        .path()
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let settings = scratch_path.join(".hive/config");
    std::fs::create_dir_all(&settings).map_err(|error| error.to_string())?;
    // A user who never ran this Hive's user setup still converts: the disposable copy gets the
    // smallest valid settings, and the real user folder stays untouched.
    let user_settings = std::fs::read(user_root.join(".hive/config/user-setup.yml"))
        .unwrap_or_else(|_| DEFAULT_USER_SETTINGS.as_bytes().to_vec());
    std::fs::write(settings.join("user-setup.yml"), user_settings)
        .map_err(|error| error.to_string())?;
    // An upgrade can stop while it holds the answers file in its claim folder (OV170-307).
    let answers = target.join(ANSWERS_PATH);
    let saved = match held_file::wait_for(ANSWERS_PATH, || std::fs::read(&answers)) {
        Err(error) if error.to_string().contains(held_file::HELD) => return Err(error.to_string()),
        read => read.ok(),
    };
    let saved = saved
        .or_else(|| super::repair::claimed_answers(target))
        .map(|saved| at_least_global_threshold(saved, &scratch_path));
    let mut attempts = Vec::new();
    if let Some(saved) = saved {
        attempts.push(saved);
    }
    attempts.push(default_answers(target).into_bytes());
    // The first failure names the real cause; the default answers are only a last resort.
    let mut first = None;
    for answers in attempts {
        let file = scratch_path.as_path().join("answers.yml");
        std::fs::write(&file, &answers).map_err(|error| error.to_string())?;
        let arguments = crate::SetupArguments {
            target: stage_path.as_path().to_path_buf(),
            answers: file,
            capabilities: None,
            user_root: scratch_path.as_path().to_path_buf(),
            mode: hive_render::SetupMode::Apply,
            reconfigure_roles: std::collections::BTreeSet::new(),
            input_channel: hive_core::preferences::PreferenceInput::AnswersFile,
        };
        match crate::user_setup::execute_project_file(&arguments).and_then(|_| {
            // Setup leaves the 0.17.0 layout, but the target still has old files: give the
            // stage its old files back and drop its pair, so the merge copies one copy of each
            // setting; the sync after the merge moves them into project.toml/project.lock.
            unstage_settings(stage_path.as_path()).map_err(|error| {
                hive_render::RenderError::Internal(format!("fresh render settings: {error}"))
            })
        }) {
            Ok(()) => return Ok((stage, stage_path)),
            Err(error) => {
                first.get_or_insert(error.to_string());
            }
        }
        let _ = std::fs::remove_dir_all(stage_path.as_path());
        std::fs::create_dir_all(stage_path.as_path()).map_err(|error| error.to_string())?;
    }
    Err(format!(
        "fresh project render failed: {}",
        first.unwrap_or_else(|| "no answers".to_owned())
    ))
}

/// OV170-346: a project threshold below the global one never lowers it, because the usage monitor
/// applies `max(global, project)`. Setup refuses to choose such a value, but a user who raises the
/// global one later leaves it behind, and it must not stop an upgrade. The disposable copy of the
/// answers gets the value in effect; the project's own answers keep theirs.
fn at_least_global_threshold(saved: Vec<u8>, user_root: &Path) -> Vec<u8> {
    const KEY: &str = "usage_stop_remaining_percent";
    let raised = (|| {
        let global = crate::user_setup::project_preferences(user_root).ok()?;
        let mut answers: serde_yaml::Value = serde_yaml::from_slice(&saved).ok()?;
        let project = answers.get(KEY)?.as_u64()?;
        let global_percent = u64::from(global.usage_stop_remaining_percent);
        if !global.usage_monitor_enabled || project >= global_percent {
            return None;
        }
        answers[KEY] = serde_yaml::Value::from(global_percent);
        serde_yaml::to_string(&answers).ok()
    })();
    raised.map_or(saved, String::into_bytes)
}

/// Old settings files back in a disposable fresh render, without its `project.toml`/`project.lock`.
fn unstage_settings(stage: &Path) -> Result<(), UpdateError> {
    let dir = open_target_capability(stage)?;
    super::store::unfold(&dir)?;
    for path in [PROJECT_TOML, PROJECT_LOCK] {
        match std::fs::remove_file(stage.join(path)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(UpdateError::Internal(error.to_string())),
        }
    }
    Ok(())
}

pub(super) fn relative_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let relative = folder.join(entry.file_name());
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(relative),
                Ok(kind) if kind.is_file() => files.push(relative),
                _ => {}
            }
        }
    }
    files
}

/// Old base ledger entries as (portable path, recorded digest); empty without a readable record.
fn old_ledger_digests(target: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    let ledger = read_file(target, BASE_PATH)?
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let entry = |file: &Value| {
        Some((
            file["path"].as_str()?.to_owned(),
            file["content_digest"].as_str()?.to_owned(),
        ))
    };
    Ok(ledger
        .and_then(|ledger| {
            Some(
                ledger["files"]
                    .as_array()?
                    .iter()
                    .filter_map(entry)
                    .collect(),
            )
        })
        .unwrap_or_default())
}

/// The bytes of a project file; `None` when there is none. Taking a file that cannot be read for a
/// changed one would keep its older Hive text for good (OV170-407).
fn read_file(target: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
    match held_file::wait_for(path, || std::fs::read(target.join(path))) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.to_string().contains(held_file::HELD) => Err(error.to_string()),
        Err(_) => Ok(None),
    }
}

/// Returns whether shared Skill copies were on their way back.
fn merge_fresh(target: &Path, stage: &Path) -> Result<bool, String> {
    let old = old_ledger_digests(target)?;
    // The old base records LF digests; a `core.autocrlf=true` checkout of an unchanged Hive file
    // holds the same text with CRLF line ends (#407 defect 10).
    let untouched_hive_file = |portable: &str| -> Result<bool, String> {
        let Some(digest) = old.get(portable) else {
            return Ok(false);
        };
        Ok(read_file(target, portable)?.is_some_and(|bytes| {
            &sha256_digest(&bytes) == digest
                || &sha256_digest(&super::lf_line_ends(bytes)) == digest
        }))
    };
    let mut fresh: std::collections::BTreeMap<String, PathBuf> = relative_files(stage)
        .into_iter()
        .map(|path| (path.to_string_lossy().replace('\\', "/"), path))
        .collect();
    let fresh_set: std::collections::BTreeSet<String> = fresh.keys().cloned().collect();
    let copies = open_target_capability(target)
        .and_then(|dir| super::RecordedDelivery::strip_fresh(&dir, &mut fresh))
        .map_err(|error| error.to_string())?;
    for (portable, relative) in &fresh {
        let destination = target.join(relative);
        let exists = std::fs::symlink_metadata(&destination).is_ok();
        let take_fresh = portable == BASE_PATH || !exists || untouched_hive_file(portable)?;
        if take_fresh {
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            if portable == BASE_PATH {
                // OV170-100: the disposable render is not this project (other settings, Skill
                // providers), so its base is no authenticated base here. Written without a
                // package, the sync after the merge treats it as an untrusted base: files still
                // equal to it take this project's own bytes, every other file stays.
                let bytes = std::fs::read(stage.join(relative))
                    .map_err(|error| format!("{portable}: {error}"))?;
                let base = untrusted_base(&bytes)?;
                held_file::wait_for(portable, || std::fs::write(&destination, &base))
                    .map_err(|error| format!("{portable}: {error}"))?;
                continue;
            }
            held_file::wait_for(portable, || {
                std::fs::copy(stage.join(relative), &destination)
            })
            .map_err(|error| format!("{portable}: {error}"))?;
        }
    }
    // Hive files the old base listed, unchanged by anyone, that this Hive no longer writes.
    for portable in old.keys() {
        if !fresh_set.contains(portable) && untouched_hive_file(portable)? {
            held_file::wait_for(portable, || std::fs::remove_file(target.join(portable)))
                .map_err(|error| format!("{portable}: {error}"))?;
        }
    }
    Ok(copies)
}

/// A base ledger without its package binding, with its digest recomputed.
pub(super) fn untrusted_base(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut value: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "fresh base ledger is not an object".to_owned())?;
    object.remove("ledger_digest");
    object.remove("package_version");
    let canonical = serde_json_canonicalizer::to_vec(&value).map_err(|error| error.to_string())?;
    value["ledger_digest"] = json!(sha256_digest(&canonical));
    let mut bytes = serde_json_canonicalizer::to_vec(&value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Folders and files a conversion writes, besides the paths the old base lists.
const CONVERSION_ROOTS: [&str; 11] = [
    ".hive",
    ".agents",
    ".claude",
    ".codex",
    ".gemini",
    ".omc",
    ".omx",
    ".prettierignore",
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
];

/// Folders whose existing files a conversion never rewrites: only their names are kept, so a
/// rollback removes new files there without reading large derived state.
const NAMES_ONLY: [&str; 3] = [".hive/index", ".hive/runtime", ".hive/backups"];

/// OV170-100: the exact state of every file and folder a first-run conversion can touch, taken
/// before its first write, and put back when the conversion fails.
pub(super) struct Rollback {
    target: PathBuf,
    roots: std::collections::BTreeSet<PathBuf>,
    /// Relative file -> its bytes (`None`: a file in a [`NAMES_ONLY`] folder, never rewritten).
    files: std::collections::BTreeMap<PathBuf, Option<Vec<u8>>>,
    folders: std::collections::BTreeSet<PathBuf>,
}

impl Rollback {
    pub(super) fn take(target: &Path, managed: &[String]) -> std::io::Result<Self> {
        let mut rollback = Self {
            target: target.to_path_buf(),
            roots: std::collections::BTreeSet::new(),
            files: std::collections::BTreeMap::new(),
            folders: std::collections::BTreeSet::new(),
        };
        let tops = managed
            .iter()
            .filter_map(|path| match Path::new(path).components().next() {
                Some(std::path::Component::Normal(top)) => Some(PathBuf::from(top)),
                _ => None,
            });
        for root in CONVERSION_ROOTS.iter().map(PathBuf::from).chain(tops) {
            rollback.cover(&root)?;
        }
        Ok(rollback)
    }

    /// Add one top-level file or folder of the project.
    pub(super) fn cover(&mut self, root: &Path) -> std::io::Result<()> {
        if !self.roots.insert(root.to_path_buf()) {
            return Ok(());
        }
        let (files, folders) = walk(&self.target, root)?;
        for file in files {
            let bytes = if names_only(&file) {
                None
            } else {
                Some(held_file::wait_for(file.display(), || {
                    std::fs::read(self.target.join(&file))
                })?)
            };
            self.files.insert(file, bytes);
        }
        self.folders.extend(folders);
        Ok(())
    }

    /// Keep one file's exact bytes even inside a [`NAMES_ONLY`] folder (OV170-307).
    pub(super) fn hold(&mut self, file: &str) -> std::io::Result<()> {
        match held_file::wait_for(file, || std::fs::read(self.target.join(file))) {
            Ok(bytes) => {
                self.files.insert(PathBuf::from(file), Some(bytes));
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// The covered files whose bytes changed, came or went since, in path order.
    pub(super) fn changed(&self) -> Vec<String> {
        let mut paths = std::collections::BTreeSet::new();
        for root in &self.roots {
            let (now, _) = walk(&self.target, root).unwrap_or_default();
            paths.extend(now.into_iter().filter(|file| {
                !names_only(file)
                    && self.files.get(file).is_none_or(|before| {
                        std::fs::read(self.target.join(file)).ok().as_ref() != before.as_ref()
                    })
            }));
        }
        paths.extend(
            self.files
                .keys()
                .filter(|file| {
                    !names_only(file) && std::fs::symlink_metadata(self.target.join(file)).is_err()
                })
                .cloned(),
        );
        paths
            .iter()
            .map(|file| file.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    /// Put every covered file back to its bytes, remove files and folders added since. One file that
    /// cannot be put back does not keep the others from it; the error names each.
    pub(super) fn restore(&self) -> std::io::Result<()> {
        let mut failed = Vec::new();
        for root in &self.roots {
            let (files, folders) = walk(&self.target, root)?;
            for file in files {
                if !self.files.contains_key(&file) {
                    let removed = held_file::wait_for(file.display(), || {
                        std::fs::remove_file(self.target.join(&file))
                    });
                    failed.extend(removed.err().map(|error| error.to_string()));
                }
            }
            let mut added: Vec<PathBuf> = folders
                .into_iter()
                .filter(|folder| !self.folders.contains(folder))
                .collect();
            added.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
            for folder in added {
                let _ = std::fs::remove_dir(self.target.join(folder));
            }
        }
        for (file, bytes) in &self.files {
            let Some(bytes) = bytes else {
                continue;
            };
            let path = self.target.join(file);
            let restored = held_file::wait_for(file.display(), || {
                if std::fs::read(&path).ok().as_deref() == Some(bytes.as_slice()) {
                    return Ok(());
                }
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&path, bytes)
            });
            failed.extend(restored.err().map(|error| error.to_string()));
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(std::io::Error::other(failed.join("; ")))
        }
    }
}

fn names_only(relative: &Path) -> bool {
    NAMES_ONLY.iter().any(|folder| relative.starts_with(folder))
}

/// Regular files and folders under one relative root (the root itself when it is a file).
fn walk(target: &Path, root: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut files = Vec::new();
    let mut folders = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(relative) = pending.pop() {
        let meta = match std::fs::symlink_metadata(target.join(&relative)) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if meta.is_dir() {
            for entry in std::fs::read_dir(target.join(&relative))? {
                pending.push(relative.join(entry?.file_name()));
            }
            folders.push(relative);
        } else if meta.is_file() {
            files.push(relative);
        }
    }
    Ok((files, folders))
}

/// Regular files only; symlinks and the disposable `runtime`/`index` folders are skipped.
fn copy_tree(source: &Path, destination: &Path) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name();
        if kind.is_dir() {
            if name == "runtime" || name == "index" {
                continue;
            }
            copy_tree(&entry.path(), &destination.join(&name))?;
        } else if kind.is_file() {
            held_file::wait_for(entry.path().display(), || {
                std::fs::copy(entry.path(), destination.join(&name))
            })?;
        }
    }
    Ok(())
}

/// OV170-089 (reviewer decision a): a path the review gate would stop on (a changed protected
/// answer or approval file, or a user edit that overlaps an incoming change) keeps its current
/// bytes exactly; everything around it converts. The backup already holds the same bytes.
fn keep_user_bytes(dir: &Dir, plan: &mut super::UpgradePlan) -> Result<(), UpdateError> {
    let needs = plan.review_needs();
    let mut kept = std::collections::BTreeMap::new();
    for path in needs.protected.iter().chain(&needs.overlapping) {
        let current = super::read_full_optional(dir, Path::new(path))?;
        let incoming = plan.final_files.get(path).cloned().flatten();
        if incoming != current {
            plan.changed_paths.retain(|changed| changed != path);
            plan.final_files.remove(path);
            plan.expected_before.remove(path);
            if let Some(current) = current {
                kept.insert(path.clone(), current);
            }
        }
    }
    record_kept_overrides(plan, &kept)
}

/// The override ledger records the bytes each overridden file keeps. When the conversion keeps
/// a file's current bytes instead of the merge, its entry records those bytes (LF, like every
/// other digest in the ledger), not the merge it no longer writes (#407 defect 11).
fn record_kept_overrides(
    plan: &mut super::UpgradePlan,
    kept: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Result<(), UpdateError> {
    if kept.is_empty() {
        return Ok(());
    }
    let Some(Some(bytes)) = plan.final_files.get(super::OVERRIDES_PATH) else {
        return Ok(());
    };
    let ledger: Value = serde_json::from_slice(bytes)
        .map_err(|error| UpdateError::Internal(format!("override ledger: {error}")))?;
    let product_version = ledger["product_version"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut files = Vec::new();
    let mut touched = false;
    for file in ledger["files"].as_array().into_iter().flatten() {
        let path = file["path"].as_str().unwrap_or_default().to_owned();
        let mut local_digest = file["local_digest"].as_str().unwrap_or_default().to_owned();
        if let Some(current) = kept.get(&path) {
            let digest = sha256_digest(&super::lf_line_ends(current.clone()));
            touched |= digest != local_digest;
            local_digest = digest;
        }
        files.push(super::OverrideFile {
            path,
            base_digest: file["base_digest"].as_str().unwrap_or_default().to_owned(),
            local_digest,
            omitted_incoming_hunks: file["omitted_incoming_hunks"]
                .as_u64()
                .and_then(|count| usize::try_from(count).ok())
                .unwrap_or_default(),
        });
    }
    if touched {
        let rendered = super::render_override_ledger(&product_version, files)?;
        plan.final_files
            .insert(super::OVERRIDES_PATH.to_owned(), Some(rendered));
    }
    Ok(())
}

/// `sync_as`, with the range a project without `project.toml` takes (the first-run migration
/// passes this Hive's range; a session start passes `None` and keeps the base's range).
#[allow(clippy::too_many_lines)]
pub(super) fn sync_with(
    target: &Path,
    to_package: &str,
    range_when_missing: Option<Range>,
    convert_anyway: bool,
    found: Found,
) -> Result<ProjectResult, UpdateError> {
    // OV170-089 (reviewer decision a): the first-run migration converts after its backup even
    // with uncommitted Hive edits or changed protected files. Only a merge, rebase or
    // cherry-pick in progress waits, because the tree is not the user's settled state.
    let waits = |reason: &str| !convert_anyway || reason == "rebase-or-merge";
    let dir = open_target_capability(target)?;
    ensure_pinned_consumer_target(&dir)?;
    if read_bounded_optional(&dir, Path::new(JOURNAL_PATH), MAX_LEDGER_BYTES)?.is_some() {
        return Err(UpdateError::RecoveryRequired(
            "project upgrade journal requires an explicit recovery".to_owned(),
        ));
    }
    // Old settings files that are already gone: a plan still names them by their old path.
    let gone: Vec<&str> = STORED
        .iter()
        .map(|entry| entry.path)
        .filter(|path| std::fs::symlink_metadata(target.join(path)).is_err())
        .collect();
    // A conflicted lock that stores the base ledger is settled before anything reads it.
    let conflicted = read_bounded_optional(&dir, Path::new(PROJECT_LOCK), MAX_LOCK_BYTES)?
        .is_some_and(|bytes| has_conflict_markers(&String::from_utf8_lossy(&bytes)));
    let mut resolved = false;
    if conflicted {
        if let Some((chosen, managed)) = store::choose_conflicted_lock(&dir)? {
            if let Some(reason) = skip_reason(target, &managed).filter(|reason| waits(reason)) {
                return Ok(result(
                    "hive.project-sync-skipped",
                    format!("project sync waits for a later session: {reason}"),
                    Vec::new(),
                    json!({"reason": reason}),
                ));
            }
            store::write_resolved_lock(&dir, &chosen)?;
            resolved = true;
        }
    }
    let Some(ledger) = read_base_ledger(&dir, None)? else {
        return Ok(result(
            "hive.project-sync-no-base",
            "project has no Hive base ledger; run project setup once to start automatic sync"
                .to_owned(),
            Vec::new(),
            json!({}),
        ));
    };
    let managed: Vec<String> = ledger.files.iter().map(|file| file.path.clone()).collect();
    // The lock just resolved from a conflict is this run's own change, already checked above.
    if let Some(reason) = (!resolved)
        .then(|| skip_reason(target, &managed))
        .flatten()
        .filter(|reason| waits(reason))
    {
        return Ok(result(
            "hive.project-sync-skipped",
            format!("project sync waits for a later session: {reason}"),
            Vec::new(),
            json!({"reason": reason}),
        ));
    }
    let global = env!("CARGO_PKG_VERSION");
    let global_version = version(global)
        .ok_or_else(|| UpdateError::Internal("product version is invalid".to_owned()))?;
    let ledger_version = version(&ledger.product_version)
        .ok_or_else(|| UpdateError::Verification("project base version is invalid".to_owned()))?;
    let settings_text = read_text(&dir, PROJECT_TOML)?;
    let range = match settings_text.as_deref() {
        Some(text) => parse_settings(text)
            .map_err(|error| UpdateError::Input(format!("{PROJECT_TOML} is invalid: {error}")))?,
        None => range_when_missing.unwrap_or_else(|| Range::of(ledger_version)),
    };
    let lock_text = read_text(&dir, PROJECT_LOCK)?;
    let lock_version = lock_text
        .as_deref()
        .filter(|text| !has_conflict_markers(text))
        .and_then(|text| parse_lock(text).ok())
        .and_then(|lock| version(&lock.hive_version));
    let recorded = lock_version.map_or(ledger_version, |lock| lock.max(ledger_version));
    let recorded_text = format!("{}.{}.{}", recorded.0, recorded.1, recorded.2);
    let from_package = ledger_package(&ledger);
    // OV170-040: an earlier package of the same product version (test.1 → test.2, or a test
    // package → stable) is not current until a plan shows nothing would change.
    // OV170-045: a later package (stable read by a test package, any published package read by a
    // `-dev` build) is never rewritten back to this older render.
    let relation = package_relation(&ledger, to_package);
    let package_changed = relation == PackageRelation::Prior;
    let package_newer = relation == PackageRelation::Newer;
    let settings_missing = settings_text.is_none();
    // Between packages of one product version, show the packages (0.17.0-test.1 → test.2).
    let (shown_from, shown_to) = if (package_changed || package_newer) && recorded == global_version
    {
        (from_package.clone(), to_package.to_owned())
    } else {
        (recorded_text.clone(), global.to_owned())
    };
    let data = |extra: Value| {
        let mut value = json!({"from_version": shown_from, "to_version": shown_to,
            "from_package": from_package, "to_package": to_package,
            "range": range.render(), "settings_missing": settings_missing});
        if let (Some(base), Value::Object(extra)) = (value.as_object_mut(), extra) {
            base.extend(extra);
        }
        value
    };
    if package_newer {
        return Ok(result(
            "hive.project-sync-older-hive",
            format!("global Hive {to_package} is older than this project's Hive {from_package}; no files changed"),
            Vec::new(),
            data(json!({})),
        ));
    }
    match gate(range, recorded, global_version) {
        Gate::Older => {
            return Ok(result("hive.project-sync-older-hive", format!(
                "global Hive {global} is older than this project's Hive {recorded_text}; no files changed"),
                Vec::new(), data(json!({}))));
        }
        Gate::OutOfRange => {
            let how = if settings_missing {
                format!("create {PROJECT_TOML} containing schema_version = 1 and [hive] range = \"{}\" to accept it",
                    Range::of(global_version).render())
            } else {
                format!("raise [hive] range in {PROJECT_TOML} to accept it")
            };
            // OV170-052: a project from before 0.17.0 meets this result first, so it carries the
            // migration guide pointer to the part that moves one project (4.3).
            let guided = recorded < (0, 17, 0);
            let extra = if guided {
                json!({"migration_guide": crate::migration::project_pointer("4.3")})
            } else {
                json!({})
            };
            let mut message = format!(
                "global Hive {global} is outside this project's range {}; {how}",
                range.render()
            );
            if guided {
                write!(
                    message,
                    "; `{}` section 4.3 explains moving this project",
                    crate::migration::GUIDE_COMMAND
                )
                .expect("formatting a String");
            }
            return Ok(result(
                "hive.project-sync-out-of-range",
                message,
                Vec::new(),
                data(extra),
            ));
        }
        Gate::Current | Gate::Upgrade => {}
    }
    if found == Found::AsLeft {
        super::ensure_not_left_unfolded(&dir, &ledger)?;
    }
    // OV170-045: a committed local edit that `--check` reports as unrecorded is recorded as a
    // local override by the same plan and gate as an update; a protected path needs review.
    let unrecorded: Vec<String> = file_states(&dir, &ledger)?
        .into_iter()
        .filter(|(_, state)| *state == FileState::UnrecordedChange)
        .map(|(path, _)| path)
        .collect();
    let protected: Vec<String> = unrecorded
        .iter()
        .filter(|path| protection_for(path).needs_approval())
        .cloned()
        .collect();
    let classes: std::collections::BTreeMap<&String, _> = protected
        .iter()
        .map(|path| (path, protection_for(path)))
        .collect();
    let needs = super::protection::ReviewNeeds {
        protected: protected.clone(),
        overlapping: Vec::new(),
    };
    if !convert_anyway {
        if let Some(review) = needs_review(&needs, &json!(classes), target, data) {
            return Ok(review);
        }
    }
    let mut changed = Vec::new();
    let (mut kept_retired, mut brought_forward) = (Vec::new(), Vec::new());
    if gate(range, recorded, global_version) == Gate::Upgrade
        || package_changed
        || super::left_unfolded(&dir)
        || !unrecorded.is_empty()
    {
        let restored = (found == Found::JustSettled { copies: true })
            .then(hive_render::skill_delivery::VerifiedPlugins::default);
        let mut plan = prepare_project(target, &dir, restored.as_ref(), None, convert_anyway)?;
        if convert_anyway {
            keep_user_bytes(&dir, &mut plan)?;
        } else if let Some(review) = gate_review(&plan, target, data) {
            return Ok(review);
        }
        kept_retired = super::kept_retired_files(&plan);
        brought_forward.clone_from(&plan.brought_forward);
        if !plan.changed_paths.is_empty() {
            let applied = apply(&dir, &plan)?;
            changed.extend(applied.changed_paths);
        }
    }
    drop(ledger);
    let applied_any = !changed.is_empty();
    // Old settings files move into project.toml/project.lock (OV170-036); files created for
    // the first time must be committed with the project (OV170-044).
    let recorded = store::record(&dir, range)?;
    let mut created = Vec::new();
    if recorded.settings_created {
        created.push(PROJECT_TOML);
    }
    if recorded.lock_created {
        created.push(PROJECT_LOCK);
    }
    let moved: Vec<String> = recorded
        .changed
        .iter()
        .filter(|path| path.as_str() != PROJECT_TOML && path.as_str() != PROJECT_LOCK)
        .filter(|path| !gone.contains(&path.as_str()))
        .cloned()
        .collect();
    for path in recorded.changed {
        if !changed.contains(&path) {
            changed.push(path);
        }
    }
    // The change is in project.toml or project.lock; the old files did not come back (OV170-364).
    changed.retain(|path| !gone.contains(&path.as_str()));
    // OV170-072: the project roster's old `[gods]` table becomes `[sub_functions]`. It is a
    // people-written file outside the lock, renamed only inside the range like every write here.
    let entries = |names: &[(&str, &str)], status: &str, reason: Option<&str>| {
        let names = if names.is_empty() {
            &[("[gods]", "[sub_functions]")][..]
        } else {
            names
        };
        names
            .iter()
            .map(|(from, to)| {
                let mut entry = json!({"path": store::ROSTER_PATH, "from": from, "to": to,
                    "status": status});
                if let Some(reason) = reason {
                    entry["reason"] = json!(reason);
                }
                entry
            })
            .collect::<Vec<_>>()
    };
    let renamed_settings = match store::rename_roster_table(&dir)? {
        store::RosterRename::Unchanged => Vec::new(),
        store::RosterRename::Renamed(names) => {
            changed.push(store::ROSTER_PATH.to_owned());
            entries(&names, "renamed", None)
        }
        store::RosterRename::Refused(reason, names) => entries(&names, "refused", Some(&reason)),
    };
    let rename_text = renamed_settings
        .iter()
        .map(|entry| {
            format!(
                "{} to {}",
                entry["from"].as_str().unwrap_or(""),
                entry["to"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" and ");
    let old_names = renamed_settings
        .iter()
        .filter_map(|entry| entry["from"].as_str())
        .collect::<Vec<_>>()
        .join(" and ");
    let roster_renamed = renamed_settings
        .iter()
        .any(|entry| entry["status"] == "renamed");
    let expected = recorded.lock;
    let recomputed = conflicted || lock_text.as_deref().is_some_and(has_conflict_markers);
    let code = if applied_any {
        "hive.project-synced"
    } else if changed.is_empty() {
        "hive.project-sync-current"
    } else {
        "hive.project-sync-recorded"
    };
    let mut message = format!("project Hive matches global Hive {to_package}");
    // A file this Hive no longer has is in no record; it is the user's own now.
    let unrecorded: Vec<String> = unrecorded
        .into_iter()
        .filter(|path| !kept_retired.contains(path))
        .collect();
    if applied_any && !unrecorded.is_empty() {
        write!(
            message,
            "; recorded local edits to {} in {PROJECT_LOCK}: commit it with the project",
            unrecorded.join(", ")
        )
        .expect("formatting a String");
    }
    if !kept_retired.is_empty() {
        write!(
            message,
            "; Hive no longer has {}, but you edited it, so your copy stays",
            kept_retired.join(", ")
        )
        .expect("formatting a String");
    }
    if !brought_forward.is_empty() {
        write!(
            message,
            "; brought {} file(s) forward that an earlier repair had left in older Hive text",
            brought_forward.len()
        )
        .expect("formatting a String");
    }
    if !created.is_empty() {
        write!(
            message,
            "; created {}: commit them with the project",
            created.join(" and ")
        )
        .expect("formatting a String");
    }
    if !moved.is_empty() {
        write!(
            message,
            "; moved {} old settings files into {PROJECT_TOML} and {PROJECT_LOCK}: commit the change; `{}` section 4.5 explains the move",
            moved.len(),
            crate::migration::GUIDE_COMMAND
        )
        .expect("formatting a String");
    }
    if roster_renamed {
        write!(
            message,
            "; renamed {rename_text} in {}: commit the change; `{}` section 4.9 explains the rename",
            store::ROSTER_PATH,
            crate::migration::GUIDE_COMMAND
        )
        .expect("formatting a String");
    } else if let Some(reason) = renamed_settings
        .first()
        .and_then(|entry| entry["reason"].as_str())
    {
        write!(
            message,
            "; {} still uses {old_names} and still works: {reason}",
            store::ROSTER_PATH
        )
        .expect("formatting a String");
    }
    let deleted = deleted_files(&dir)?;
    message.push_str(&deleted_text(&deleted));
    if code != "hive.project-sync-current" && super::pages::mediation_tracked(target) {
        message.push_str(super::pages::TRACKED_NOTICE);
    }
    if code == "hive.project-synced" {
        message.push_str("; set HIVE_PROJECT_SYNC=off to turn automatic project sync off");
    }
    let mut extra = json!({"lock_recomputed": recomputed, "created": created,
        "moved_settings": moved, "renamed_settings": renamed_settings,
        "deleted_files": deleted, "kept_retired_files": kept_retired,
        "brought_forward": brought_forward});
    if !moved.is_empty() {
        extra["migration_guide"] = crate::migration::project_pointer("4.5");
    } else if !renamed_settings.is_empty() {
        extra["migration_guide"] = crate::migration::project_pointer("4.9");
    }
    let mut synced = result(code, message, changed, data(extra));
    synced.evidence.push(ProjectEvidence {
        kind: "file",
        locator: PROJECT_LOCK.to_owned(),
        digest: sha256_digest(expected.as_bytes()),
    });
    Ok(synced)
}

/// How often a session start repeats one notice (OV170-039).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// Nothing to say.
    Quiet,
    /// Once per state; the next session with the same state stays quiet.
    Once,
    /// Every time it happens: each sync is a new change.
    Every,
}

/// Last notices shown at session start, kept per project and never committed.
const NOTICE_STATE: &str = ".hive/runtime/project-sync-notice.json";
const NOTICE_HISTORY: usize = 16;

fn one_line(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= 200 {
        return flat;
    }
    let mut cut = flat
        .char_indices()
        .nth(199)
        .map_or(flat.len(), |(at, _)| at);
    // A command in backticks is never cut: it stays whole, past the limit (OV170-425).
    if flat[..cut].matches('`').count() % 2 == 1 {
        cut = match flat[cut..].find('`') {
            Some(end) => cut + end + 1,
            None => flat[..cut].rfind('`').unwrap_or(cut),
        };
    }
    if cut == flat.len() {
        flat
    } else {
        format!("{}…", &flat[..cut])
    }
}

/// The repeat class, state key and line for one result, by result code.
///
/// | code | repeat |
/// | --- | --- |
/// | synced | every |
/// | recorded with created files, needs-review, older, out-of-range | once per version pair |
/// | recovery, invalid settings, failed verification and other errors | once per message |
/// | current, skipped, no base | quiet |
#[allow(clippy::too_many_lines)]
pub(crate) fn hook_notice(result: &ProjectResult) -> (Repeat, String, Option<String>) {
    let ko = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
    let data = result.data.clone().unwrap_or(Value::Null);
    let from = data["from_version"].as_str().unwrap_or("");
    let to = data["to_version"].as_str().unwrap_or("");
    let pair = format!("{}:{from}:{to}", result.code);
    let once = |line: String| (Repeat::Once, pair.clone(), Some(line));
    match result.code {
        "hive.project-synced" => {
            let line = serde_json::to_value(result).ok().and_then(|mut value| {
                crate::notice::decorate(&mut value, "project");
                crate::notice::render(&value, crate::human_output::language())
                    .and_then(|text| text.lines().next().map(str::to_owned))
            });
            (Repeat::Every, pair, line)
        }
        "hive.project-sync-recorded"
            if data["created"]
                .as_array()
                .is_some_and(|created| !created.is_empty()) =>
        {
            (
                Repeat::Once,
                format!("{}:created", result.code),
                Some(if ko {
                    "Eileithyia 호출 · .hive/project.toml·.hive/project.lock을 새로 만듦. 프로젝트와 함께 커밋".to_owned()
                } else {
                    "Eileithyia called · created .hive/project.toml and .hive/project.lock; commit both with the project".to_owned()
                }),
            )
        }
        "hive.project-sync-recorded"
            if data["moved_settings"]
                .as_array()
                .is_some_and(|moved| !moved.is_empty()) =>
        {
            (
                Repeat::Once,
                format!("{}:moved", result.code),
                Some(if ko {
                    "Eileithyia 호출 · 옛 설정 파일을 .hive/project.toml·.hive/project.lock으로 옮김. 프로젝트와 함께 커밋. 안내: `hive migration guide` 4.5".to_owned()
                } else {
                    "Eileithyia called · moved old settings files into .hive/project.toml and .hive/project.lock; commit the change. Guide: `hive migration guide` section 4.5".to_owned()
                }),
            )
        }
        "hive.project-sync-recorded"
            if data["renamed_settings"].as_array().is_some_and(|renamed| {
                renamed.iter().any(|entry| entry["status"] == "renamed")
            }) =>
        {
            let renamed = data["renamed_settings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|entry| entry["status"] == "renamed")
                .map(|entry| {
                    format!(
                        "{} → {}",
                        entry["from"].as_str().unwrap_or(""),
                        entry["to"].as_str().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            (
                Repeat::Once,
                format!("{}:renamed", result.code),
                Some(if ko {
                    format!("Eileithyia 호출 · .hive/roster.toml의 옛 이름을 바꿈({renamed}). 프로젝트와 함께 커밋. 안내: `hive migration guide` 4.9")
                } else {
                    format!("Eileithyia called · renamed old names in .hive/roster.toml ({renamed}); commit the change. Guide: `hive migration guide` section 4.9")
                }),
            )
        }
        "hive.project-sync-needs-review" => once(if ko {
            format!("Eileithyia 호출 · 프로젝트 Hive {from} → {to}: 겹치는 수정이나 답변·승인 파일 변경이 있어 바꾸지 않음. `hive project upgrade --target <project> --dry-run`으로 확인, 승인은 사용자만. 안내: `hive migration guide` 4.6")
        } else {
            format!("Eileithyia called · project Hive {from} → {to}: overlapping edits or changed answer/approval files, nothing changed. Review with `hive project upgrade --target <project> --dry-run`; only the user approves. Guide: `hive migration guide` section 4.6")
        }),
        "hive.project-sync-older-hive" => once(if ko {
            format!("Eileithyia 호출 · 전역 Hive {to}가 이 프로젝트의 {from}보다 오래되어 파일을 바꾸지 않음")
        } else {
            format!("Eileithyia called · global Hive {to} is older than this project's {from}; nothing changed")
        }),
        "hive.project-sync-out-of-range" => {
            let range = data["range"].as_str().unwrap_or("");
            let next = version(to).map_or_else(String::new, |v| Range::of(v).render());
            let mut line = match (data["settings_missing"].as_bool() == Some(true), ko) {
                (true, true) => format!("Eileithyia 호출 · 전역 Hive {to}가 프로젝트 범위 {range} 밖이라 바꾸지 않음. 받으려면 .hive/project.toml에 `schema_version = 1`, `[hive]`, `range = \"{next}\"` 세 줄을 넣고 커밋"),
                (true, false) => format!("Eileithyia called · global Hive {to} is outside the project range {range}; to accept it, create .hive/project.toml with the lines `schema_version = 1`, `[hive]`, `range = \"{next}\"` and commit it"),
                (false, true) => format!("Eileithyia 호출 · 전역 Hive {to}가 프로젝트 범위 {range} 밖이라 바꾸지 않음. .hive/project.toml의 range를 올리면 적용"),
                (false, false) => format!("Eileithyia called · global Hive {to} is outside the project range {range}; raise range in .hive/project.toml to apply it"),
            };
            // OV170-052: a project from before 0.17.0 also gets the guide part that moves it.
            if let Some(section) = data["migration_guide"]["section"].as_str() {
                if ko {
                    write!(
                        line,
                        ". 안내: `{}` {section}",
                        crate::migration::GUIDE_COMMAND
                    )
                } else {
                    write!(
                        line,
                        ". Guide: `{}` section {section}",
                        crate::migration::GUIDE_COMMAND
                    )
                }
                .expect("formatting a String");
            }
            once(line)
        }
        "hive.project-sync-current"
        | "hive.project-sync-recorded"
        | "hive.project-sync-skipped"
        | "hive.project-sync-no-base"
        | "hive.project-sync-checked"
        | "hive.project-sync-no-hive" => (Repeat::Quiet, pair, None),
        code => {
            // Failures never block the session, but they are no longer silent (OV170-039).
            let message = one_line(&result.message);
            let key = format!("{code}:{}", sha256_digest(message.as_bytes()));
            let (ko_next, en_next) = match code {
                "hive.update-recovery-required" => (
                    "`hive project upgrade --target <project> --recover`로 복구",
                    "recover with `hive project upgrade --target <project> --recover`",
                ),
                "hive.update-invalid-input" => (
                    "고친 뒤 `hive project sync --target <project>` 실행",
                    "fix it, then run `hive project sync --target <project>`",
                ),
                _ => (
                    "자세한 내용은 `hive project sync --target <project>`",
                    "details: `hive project sync --target <project>`",
                ),
            };
            let line = if ko {
                format!("Eileithyia 호출 · 프로젝트 맞추기 중단: {message}. {ko_next}")
            } else {
                format!("Eileithyia called · project sync stopped: {message}. Next: {en_next}")
            };
            (Repeat::Once, key, Some(line))
        }
    }
}

fn shown_notices(target: &Path) -> Vec<String> {
    std::fs::read(target.join(NOTICE_STATE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| {
            value["shown"].as_array().map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Record a shown notice; a failure only means the notice may show once more.
fn remember_notice(target: &Path, key: &str) {
    let Ok(dir) = open_target_capability(target) else {
        return;
    };
    let mut shown = shown_notices(target);
    shown.retain(|item| item != key);
    shown.push(key.to_owned());
    let skip = shown.len().saturating_sub(NOTICE_HISTORY);
    let value = json!({"schema_version": 1, "shown": &shown[skip..]});
    if dir.create_dir_all(".hive/runtime").is_ok() {
        let _ = write_text(&dir, NOTICE_STATE, &format!("{value}\n"));
    }
}

/// The line this session start shows, after the repeat rule.
pub(super) fn session_line(target: &Path, result: &ProjectResult) -> Option<String> {
    let (repeat, key, line) = hook_notice(result);
    let line = match repeat {
        Repeat::Quiet => None,
        Repeat::Every => line,
        Repeat::Once => {
            if shown_notices(target).contains(&key) {
                return None;
            }
            remember_notice(target, &key);
            line
        }
    };
    // `.` is the wrong folder in a session below the project root (OV170-400).
    line.map(|line| line.replace("<project>", &super::command_target(target)))
}

/// A usage monitor that is not running or cannot measure, named at every session start until it
/// works again (#484, OV170-230).
fn usage_monitor_line() -> Option<String> {
    let user_root = crate::user_install::resolve_user_root_path().ok()?;
    let ko = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
    crate::usage_monitor::session_start_line(&user_root, ko)
}

/// The hosts the last `hive update` skipped, named at every session start until one refreshes
/// them (OV170-260). A change in a host's own plugin copy is saved first (OV170-315).
fn skipped_host_line() -> Option<String> {
    let user_root = crate::user_install::resolve_user_root_path().ok()?;
    let ko = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
    crate::user_install::user_edits::host_copies::keep_at_session_start(&user_root);
    crate::user_install::pending_host::notice(&user_root, ko)
}

/// A host program too old for a Hive feature, once per version (OV170-248).
fn host_version_line() -> Option<String> {
    let user_root = crate::user_install::resolve_user_root_path().ok()?;
    crate::host_update::session_start(&user_root)
}

/// What to do now with the usage that is left, when that advice changed (OV170-257).
fn usage_advice_line(hook: Hook, session: Option<&str>) -> Option<String> {
    let host = match hook {
        Hook::None => return None,
        Hook::Claude => SelectedHost::Claude,
        Hook::Codex => SelectedHost::Codex,
        Hook::Antigravity => SelectedHost::Antigravity,
    };
    let user_root = crate::user_install::resolve_user_root_path().ok()?;
    crate::usage_tools::session_start_line(&user_root, host, session, crate::usage_tools::now())
}

/// The work style question while nobody answered it (OV170-437), then the cloud line. Every
/// session start has them, in a folder with or without `.hive/`.
fn question_and_cloud_line() -> Option<String> {
    let work_style = crate::user_install::resolve_user_root_path()
        .ok()
        .and_then(|root| crate::user_setup::work_style_question_line(&root));
    let lines: Vec<_> = [work_style, cloud_line()].into_iter().flatten().collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// News of the optional cloud copy. Also starts its sync in the background (OV170-275); without
/// a connection this only looks for one file. Until the user was asked about a cloud copy, it
/// says how to ask (OV170-284).
fn cloud_line() -> Option<String> {
    let user_root = crate::user_install::resolve_user_root_path().ok()?;
    crate::knowledge::cloud_session_start(&user_root)
        .or_else(|| crate::user_setup::cloud_copy_line(&user_root))
}

/// The preview-browser rule, repeated to the Codex model at every session start. Codex adds hook
/// context as developer context, next to the global `AGENTS.md` (OV170-367).
fn codex_browser_line() -> Option<String> {
    let user_root = crate::user_install::resolve_user_root_path().ok()?;
    crate::browser::codex_session_reminder(&user_root)
}

fn hook_line(
    target: &Path,
    result: &ProjectResult,
    hook: Hook,
    session: Option<&str>,
) -> Option<String> {
    let lines = [
        // A stopped upgrade is named every time until an agent repairs it (OV170-306); the
        // sync's own refusal would only repeat it with another command.
        super::repair_notice::session_text(target).or_else(|| session_line(target, result)),
        usage_monitor_line(),
        usage_advice_line(hook, session),
        skipped_host_line(),
        host_version_line(),
        question_and_cloud_line(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let mut parsed = match parse(arguments) {
        Ok(parsed) => parsed,
        Err(error) => {
            let mut failed = failure(&error);
            failed.action = ACTION;
            super::emit(&failed);
            return ExitCode::from(failed.exit_code);
        }
    };
    if parsed.hook != Hook::None
        && std::env::var("HIVE_PROJECT_SYNC").is_ok_and(|value| value == "off")
    {
        // Antigravity hooks always expect one JSON object on stdout.
        if parsed.hook == Hook::Antigravity {
            println!("{{}}");
        }
        return ExitCode::SUCCESS;
    }
    // A session opened in a subfolder still finds its project's `.hive/` (OV170-044).
    if parsed.hook != Hook::None {
        if let Some(root) = project_root(&parsed.target) {
            parsed.target = root;
        }
    }
    // A project without `.hive/` is never written, prompted or offered setup (OV170-032).
    if !has_hive(&parsed.target) {
        match parsed.hook {
            Hook::None => super::emit(&result(
                "hive.project-sync-no-hive",
                "this folder has no .hive/; Hive changes nothing here".to_owned(),
                Vec::new(),
                json!({}),
            )),
            Hook::Antigravity => match question_and_cloud_line() {
                Some(line) => println!("{}", antigravity_session_start_output(&line)),
                None => println!("{{}}"),
            },
            // Codex has no workspace hook, so only this one can give the usage advice (OV170-403)
            // or name a stopped monitor or a skipped or old host here. The session workspace rules
            // of the Claude workspace hook stay out: Codex has no such hook or pre-tool guard.
            Hook::Codex => {
                let lines = [
                    usage_monitor_line(),
                    usage_advice_line(parsed.hook, parsed.session.as_deref()),
                    skipped_host_line(),
                    host_version_line(),
                    question_and_cloud_line(),
                ];
                let lines = lines.into_iter().flatten().collect::<Vec<_>>();
                print_start(Hook::Codex, (!lines.is_empty()).then(|| lines.join("\n")));
            }
            Hook::Claude => print_start(Hook::Claude, question_and_cloud_line()),
        }
        return ExitCode::SUCCESS;
    }
    let outcome = match parsed.mode {
        Mode::Check => inspect(&parsed.target).map(|checked| match checked {
            Checked::Fine(result) => result,
            Checked::Wrong { message, next } => {
                let mut failed = failure(&UpdateError::Verification(message));
                failed.next_action = Some(next);
                failed
            }
        }),
        Mode::Apply => sync(&parsed.target),
    };
    let result = outcome.unwrap_or_else(|error| {
        let mut failed = failure(&error);
        failed.action = ACTION;
        failed
    });
    let mut result = result;
    super::name_target(&parsed.target, &mut result);
    super::repair::point_to_repair(&parsed.target, &mut result);
    match parsed.hook {
        Hook::None => {
            super::settle_next(&parsed.target, &mut result);
            super::emit(&result);
            ExitCode::from(result.exit_code)
        }
        // Hooks never block a session: the line is the whole output.
        Hook::Claude | Hook::Codex => {
            let notice = hook_line(
                &parsed.target,
                &result,
                parsed.hook,
                parsed.session.as_deref(),
            );
            print_start(parsed.hook, notice);
            ExitCode::SUCCESS
        }
        Hook::Antigravity => {
            match hook_line(
                &parsed.target,
                &result,
                parsed.hook,
                parsed.session.as_deref(),
            ) {
                Some(line) => println!("{}", antigravity_session_start_output(&line)),
                None => println!("{{}}"),
            }
            ExitCode::SUCCESS
        }
    }
}

/// The `SessionStart` hook output both hosts read (Claude Code and Codex 0.174 share the schema):
/// `systemMessage` is shown to the user and `additionalContext` reaches the model. Plain text
/// from a Codex hook only reached the model, so the user never saw the notice (OV170-080).
fn session_start_output(line: &str) -> Value {
    json!({"systemMessage": line, "hookSpecificOutput": {
        "hookEventName": "SessionStart", "additionalContext": line}})
}

/// Prints what a Claude or Codex session start has to say, or nothing.
fn print_start(hook: Hook, notice: Option<String>) {
    let output = if hook == Hook::Codex {
        codex_output(notice, codex_browser_line())
    } else {
        notice.map(|line| session_start_output(&line))
    };
    if let Some(output) = output {
        println!("{output}");
    }
}

/// The Codex output: the user sees only the notice, the model also gets the standing reminder.
fn codex_output(notice: Option<String>, reminder: Option<String>) -> Option<Value> {
    match (notice, reminder) {
        (None, None) => None,
        (Some(notice), None) => Some(session_start_output(&notice)),
        (None, Some(reminder)) => Some(json!({"hookSpecificOutput": {
            "hookEventName": "SessionStart", "additionalContext": reminder}})),
        (Some(notice), Some(reminder)) => {
            let mut output = session_start_output(&notice);
            output["hookSpecificOutput"]["additionalContext"] =
                json!(format!("{notice}\n{reminder}"));
            Some(output)
        }
    }
}

fn antigravity_session_start_output(line: &str) -> Value {
    json!({"injectSteps": [{"systemMessage": {"systemMessage": line}}]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_start_notice_reaches_the_user_and_the_model() {
        let output = session_start_output("Eileithyia 호출 · 프로젝트 Hive 0.16.1 → 0.17.0");
        assert_eq!(
            output,
            json!({
                "systemMessage": "Eileithyia 호출 · 프로젝트 Hive 0.16.1 → 0.17.0",
                "hookSpecificOutput": {
                    "hookEventName": "SessionStart",
                    "additionalContext": "Eileithyia 호출 · 프로젝트 Hive 0.16.1 → 0.17.0"
                }
            })
        );
        let keys: Vec<_> = output.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["hookSpecificOutput", "systemMessage"]);
    }

    #[test]
    fn antigravity_session_start_uses_inject_steps_protojson() {
        let output =
            antigravity_session_start_output("Eileithyia 호출 · 프로젝트 Hive 0.16.1 → 0.17.0");
        assert_eq!(
            output,
            json!({
                "injectSteps": [{
                    "systemMessage": {
                        "systemMessage": "Eileithyia 호출 · 프로젝트 Hive 0.16.1 → 0.17.0"
                    }
                }]
            })
        );
    }

    #[test]
    fn range_accepts_major_minor_only() {
        assert_eq!(
            Range::parse("0.17").unwrap(),
            Range {
                major: 0,
                minor: 17
            }
        );
        assert_eq!(
            Range::parse("0.17.x").unwrap(),
            Range {
                major: 0,
                minor: 17
            }
        );
        for bad in ["0", "0.17.1", "^0.17", "0.x", "", "a.b", "0.17 "] {
            assert!(Range::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn gate_is_forward_only_and_range_bound() {
        let range = Range::parse("0.17").unwrap();
        assert_eq!(gate(range, (0, 17, 1), (0, 17, 2)), Gate::Upgrade);
        assert_eq!(gate(range, (0, 17, 2), (0, 17, 2)), Gate::Current);
        assert_eq!(gate(range, (0, 17, 2), (0, 17, 1)), Gate::Older);
        assert_eq!(gate(range, (0, 17, 2), (0, 18, 0)), Gate::OutOfRange);
        assert_eq!(
            gate(Range::parse("0.18").unwrap(), (0, 17, 2), (0, 18, 0)),
            Gate::Upgrade
        );
        assert_eq!(version("0.17.0-test.3"), Some((0, 17, 0)));
        assert_eq!(version("0.17"), None);
    }

    fn lock(version: &str, digest: &str) -> String {
        render_lock(
            version,
            digest,
            Range::parse("0.17").unwrap(),
            &[("AGENTS.md".to_owned(), "sha256:aa".to_owned())],
            &Contents::from([(".hive/config/update-state.json", "{}\n".to_owned())]),
        )
    }

    #[test]
    fn check_detects_missing_conflicted_one_sided_and_stale_locks() {
        let settings = render_settings(Range::parse("0.17").unwrap());
        let good = lock("0.17.1", "sha256:base");
        let expected = |_| good.clone();
        let issues = |settings: Option<&str>, lock: Option<&str>| {
            lock_issues(settings, lock, "0.17.1", "sha256:base", expected)
        };
        assert_eq!(
            issues(Some(&settings), Some(&good)),
            Vec::<LockIssue>::new()
        );
        assert_eq!(issues(None, Some(&good)), vec![LockIssue::MissingSettings]);
        assert_eq!(issues(Some(&settings), None), vec![LockIssue::MissingLock]);
        let conflicted = format!(
            "<<<<<<< ours\n{good}=======\n{}>>>>>>> theirs\n",
            lock("0.17.2", "sha256:x")
        );
        assert_eq!(
            issues(Some(&settings), Some(&conflicted)),
            vec![LockIssue::ConflictMarkers]
        );
        assert_eq!(
            issues(Some(&settings), Some(&lock("0.17.2", "sha256:other"))),
            vec![LockIssue::OneSided]
        );
        let edited = good.replace("sha256:aa", "sha256:bb");
        assert_eq!(
            issues(Some(&settings), Some(&edited)),
            vec![LockIssue::Stale]
        );
        assert!(matches!(
            issues(
                Some("schema_version = 1\n[hive]\nrange = \"latest\"\n"),
                Some(&good)
            )[0],
            LockIssue::InvalidSettings(_)
        ));
    }

    #[test]
    fn settings_and_lock_are_valid_toml_and_name_protection_classes() {
        let settings = render_settings(Range::parse("0.17").unwrap());
        assert_eq!(
            parse_settings(&settings).unwrap(),
            Range::parse("0.17").unwrap()
        );
        assert!(settings.contains("[sections.skills]\npath = \".hive/config/approved-skills.yml\"\nprotection = \"user-consent-protected\""));
        let parsed = parse_lock(&lock("0.17.1", "sha256:base")).unwrap();
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.stored.len(), 1);
        assert!(!has_conflict_markers(&settings));
    }

    #[test]
    fn settings_read_schema_version_first_and_allow_later_sections() {
        let later = "schema_version = 1\n[hive]\nrange = \"0.17\"\nchannel = \"test\"\n\n[future]\nkey = 1\n";
        assert_eq!(
            parse_settings(later).unwrap(),
            Range::parse("0.17").unwrap()
        );
        assert!(parse_settings("[hive]\nrange = \"0.17\"\n")
            .unwrap_err()
            .contains("schema_version is missing"));
        assert!(
            parse_settings("schema_version = 2\n[hive]\nrange = \"0.17\"\n")
                .unwrap_err()
                .contains("newer Hive")
        );
        assert!(parse_settings("schema_version = 0\n[hive]\nrange = \"0.17\"\n").is_err());
    }

    fn outcome(code: &'static str, data: Value) -> ProjectResult {
        result(code, "message".to_owned(), Vec::new(), data)
    }

    #[test]
    fn hook_notices_follow_the_repeat_table() {
        let pair = json!({"from_version": "0.16.1", "to_version": "0.17.0", "range": "0.16",
            "settings_missing": true});
        let (repeat, _, line) = hook_notice(&outcome("hive.project-sync-out-of-range", pair));
        assert_eq!(repeat, Repeat::Once);
        let line = line.unwrap();
        assert!(
            line.contains("schema_version = 1") && line.contains("range = \"0.17\""),
            "{line}"
        );
        assert!(!line.contains('\n'));
        assert!(!line.contains("hive migration guide"), "{line}");
        // OV170-052: a pre-0.17.0 project's out-of-range line points at the guide too.
        let guided = json!({"from_version": "0.16.1", "to_version": "0.17.0", "range": "0.16",
            "settings_missing": false,
            "migration_guide": crate::migration::project_pointer("4.3")});
        let line = hook_notice(&outcome("hive.project-sync-out-of-range", guided))
            .2
            .unwrap();
        assert!(
            line.contains("`hive migration guide`") && line.contains("4.3"),
            "{line}"
        );
        assert!(!line.contains('\n'));
        for code in ["hive.project-sync-current", "hive.project-sync-skipped"] {
            assert_eq!(hook_notice(&outcome(code, json!({}))).0, Repeat::Quiet);
        }
        let created = outcome(
            "hive.project-sync-recorded",
            json!({"created": [PROJECT_TOML, PROJECT_LOCK]}),
        );
        assert!(hook_notice(&created).2.unwrap().contains("commit"));
        let mut failed = failure(&UpdateError::RecoveryRequired("journal".to_owned()));
        failed.action = ACTION;
        let (repeat, _, line) = hook_notice(&failed);
        assert_eq!(repeat, Repeat::Once);
        assert!(line.unwrap().contains("--recover"));
        let mut invalid = failure(&UpdateError::Input(
            ".hive/project.toml is invalid: schema_version is missing".to_owned(),
        ));
        invalid.action = ACTION;
        assert!(hook_notice(&invalid)
            .2
            .unwrap()
            .contains("schema_version is missing"));
    }

    #[test]
    fn once_notices_show_once_per_state() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join(".hive")).unwrap();
        let mut failed = failure(&UpdateError::Verification("base is invalid".to_owned()));
        failed.action = ACTION;
        assert!(session_line(folder.path(), &failed).is_some());
        assert!(
            session_line(folder.path(), &failed).is_none(),
            "second session is quiet"
        );
        let mut other = failure(&UpdateError::Verification("lock is invalid".to_owned()));
        other.action = ACTION;
        assert!(
            session_line(folder.path(), &other).is_some(),
            "a new state shows again"
        );
        assert!(folder.path().join(NOTICE_STATE).is_file());
    }

    /// OV170-099: macOS keeps the system temporary folder behind a link (`/var` ->
    /// `/private/var`). The fresh render must not depend on that: a linked temporary folder
    /// renders on every system (this fails on Linux too without the fix).
    #[test]
    fn a_fresh_render_works_under_a_linked_temporary_folder() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real-temp");
        std::fs::create_dir(&real).unwrap();
        let linked = folder.path().join("linked-temp");
        crate::test_directory_link(&real, &linked);
        let project = folder.path().join("project");
        std::fs::create_dir_all(project.join(".hive")).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/setup/answers-no-role-no-hook.yml"),
            project.join(".hive/setup-answers.yml"),
        )
        .unwrap();
        let home = folder.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let (_stage, stage) = render_fresh_in(&project, &home, &linked).unwrap();
        assert!(stage.join(".hive/setup-answers.yml").is_file());
        assert!(stage.starts_with(real.canonicalize().unwrap()));
    }

    fn git_init(folder: &Path) {
        assert!(git(folder, &["init", "-q"]).is_some());
    }

    #[test]
    fn subfolder_sessions_find_the_project_inside_the_repository_only() {
        let home = tempfile::tempdir().unwrap();
        // A user-root `.hive/` above the repository is never taken for a project.
        std::fs::create_dir(home.path().join(".hive")).unwrap();
        let repository = home.path().join("work");
        std::fs::create_dir_all(repository.join("src/deep")).unwrap();
        git_init(&repository);
        assert_eq!(project_root(&repository.join("src/deep")), None);
        std::fs::create_dir(repository.join(".hive")).unwrap();
        assert_eq!(
            project_root(&repository.join("src/deep")),
            Some(repository.canonicalize().unwrap())
        );
        let plain = home.path().join("plain/sub");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(project_root(&plain), None, "no repository, no walk");
    }

    #[test]
    fn sync_waits_when_git_does_not_work() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(skip_reason(folder.path(), &[]), Some("git-unavailable"));
    }

    /// OV170-367: the reminder reaches the model at every start without a line on the screen.
    #[test]
    fn the_codex_reminder_reaches_the_model_but_not_the_screen() {
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(codex_output(None, None), None);
        let quiet = codex_output(None, some("rule")).unwrap();
        assert!(quiet.get("systemMessage").is_none());
        assert_eq!(quiet["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert_eq!(quiet["hookSpecificOutput"]["additionalContext"], "rule");
        let both = codex_output(some("notice"), some("rule")).unwrap();
        assert_eq!(both["systemMessage"], "notice");
        assert_eq!(
            both["hookSpecificOutput"]["additionalContext"],
            "notice\nrule"
        );
        assert_eq!(
            codex_output(some("notice"), None).unwrap(),
            session_start_output("notice")
        );
    }

    #[test]
    fn folders_without_hive_are_never_written() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!has_hive(folder.path()));
        let status = run(&[
            "--target".to_owned(),
            folder.path().display().to_string(),
            "--hook".to_owned(),
            "claude".to_owned(),
        ]);
        assert_eq!(format!("{status:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert_eq!(
            std::fs::read_dir(folder.path()).unwrap().count(),
            0,
            "no file may appear"
        );
    }

    // #407 결함 10 재현: a CRLF checkout of an unchanged Hive file is still the file the old
    // base recorded (LF digest), so the rebuild takes the fresh bytes and removes retired files.
    #[test]
    fn issue_407_defect_10_merge_fresh_treats_a_crlf_checkout_as_unchanged() {
        let temporary = tempfile::tempdir().unwrap();
        let target = temporary.path().join("project");
        let stage = temporary.path().join("stage");
        let kept = ".agents/directives/01-behavior.md";
        let retired = ".agents/directives/99-retired.md";
        let old_kept = b"old rule\nsecond line\n";
        let old_retired = b"retired rule\n";
        let fresh = b"fresh rule\n";
        std::fs::create_dir_all(target.join(".hive/config")).unwrap();
        std::fs::create_dir_all(target.join(".agents/directives")).unwrap();
        std::fs::create_dir_all(stage.join(".agents/directives")).unwrap();
        std::fs::write(
            target.join(BASE_PATH),
            serde_json::to_vec(&json!({"files": [
                {"path": kept, "content_digest": sha256_digest(old_kept)},
                {"path": retired, "content_digest": sha256_digest(old_retired)},
            ]}))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(target.join(kept), b"old rule\r\nsecond line\r\n").unwrap();
        std::fs::write(target.join(retired), b"retired rule\r\n").unwrap();
        std::fs::write(stage.join(kept), fresh).unwrap();
        merge_fresh(&target, &stage).unwrap();
        assert_eq!(
            std::fs::read(target.join(kept)).unwrap(),
            fresh,
            "an unchanged CRLF Hive file was kept as a user edit"
        );
        assert!(
            !target.join(retired).exists(),
            "an unchanged CRLF retired Hive file was not removed"
        );
    }
    // #407 결함 10 재현 끝

    // #407 결함 11 재현: when the first-run conversion keeps the current bytes of a file with an
    // overlapping edit, the override ledger it writes must record those bytes, not the merge.
    #[test]
    fn issue_407_defect_11_kept_user_bytes_are_the_recorded_override() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let path = ".agents/directives/01-behavior.md";
        let base = b"a\nb\nc\nd\ne\nf\ng\n";
        let incoming = b"a\nB\nc\nd\ne\nf\nG\n";
        let local = b"a\nX\nc\nd\ne\nf\ng\n";
        std::fs::create_dir_all(root.join(".agents/directives")).unwrap();
        std::fs::write(root.join(path), local).unwrap();
        let merged =
            hive_update::three_way_merge(Path::new(path), Some(base), Some(local), Some(incoming))
                .unwrap();
        assert!(merged.omitted_incoming_hunks > 0, "precondition: overlap");
        let merged_bytes = merged.bytes.clone().unwrap();
        assert_ne!(merged_bytes, local, "precondition: a disjoint hunk merged");
        let overrides = super::super::render_override_ledger(
            "0.17.0",
            vec![super::super::OverrideFile {
                path: path.to_owned(),
                base_digest: sha256_digest(incoming),
                local_digest: sha256_digest(&merged_bytes),
                omitted_incoming_hunks: 0,
            }],
        )
        .unwrap();
        let mut plan = super::super::UpgradePlan {
            brought_forward: Vec::new(),
            source_version: "0.16.1".to_owned(),
            source_snapshot_digest: None,
            target_version: "0.17.0".to_owned(),
            migration_id: "test".to_owned(),
            normalized_fields: Vec::new(),
            skill_merges: Vec::new(),
            reports: vec![super::super::PathReport {
                path: path.to_owned(),
                base_digest: Some(sha256_digest(base)),
                local_digest: Some(sha256_digest(local)),
                incoming_digest: Some(sha256_digest(incoming)),
                final_digest: Some(sha256_digest(&merged_bytes)),
                disposition: merged.disposition,
                omitted_incoming_hunks: merged.omitted_incoming_hunks,
                local_priority: merged.local_priority,
            }],
            change_reasons: Vec::new(),
            final_files: std::collections::BTreeMap::from([
                (path.to_owned(), Some(merged_bytes.clone())),
                (OVERRIDES_PATH.to_owned(), Some(overrides)),
            ]),
            expected_before: std::collections::BTreeMap::new(),
            changed_paths: vec![path.to_owned(), OVERRIDES_PATH.to_owned()],
            plan_digest: sha256_digest(b"test-plan"),
        };
        let dir = open_target_capability(root).unwrap();
        keep_user_bytes(&dir, &mut plan).unwrap();
        assert!(
            !plan.final_files.contains_key(path),
            "current bytes are kept"
        );
        let ledger = plan
            .final_files
            .get(OVERRIDES_PATH)
            .cloned()
            .flatten()
            .expect("override ledger still written");
        let ledger: Value = serde_json::from_slice(&ledger).unwrap();
        let recorded = ledger["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == path)
            .and_then(|file| file["local_digest"].as_str())
            .map(str::to_owned);
        assert_eq!(
            recorded,
            Some(sha256_digest(local)),
            "the override ledger records the merge ({}) while the disk keeps the current bytes",
            sha256_digest(&merged_bytes)
        );
    }
    // #407 결함 11 재현 끝
}
