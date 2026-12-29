//! Automatic progress save and handoff at the end of a turn (OV170-239).
//!
//! - `hook --event SessionStart`: remember the starting point of a folder Hive has not seen, and
//!   give a new session the last saved handoff as data.
//!   After a summary of the conversation it also tells how many there were (OV170-466).
//! - `hook --event Stop`: when the durable result (branch, commit, changed files) differs from the
//!   saved one, replace the folder's handoff record; an active run also gets a checkpoint.
//! - `save`: the same record with a short note from the agent (task, pull request, next step).
//! - `show`: read the record of one worktree, or of every worktree of the repository.
//!
//! A hook always exits 0 and never asks the host to continue. Facts come from Git and the run
//! files only: never from the conversation, the transcript or tool output. Records live in
//! `<home>/.hive/runtime/handoffs/`; `.hive/` is never created in a project.

use super::{
    as_set, core_verification, failure_result, load_active_roles, parse_options, required,
    run_path, verify_checkpoint_evidence, AdapterError, DispatchAuthorizationRecord, FileSnapshot,
    PinnedTarget, MAX_EXPLICIT_FILE_BYTES, MAX_RUNTIME_RECORD_BYTES,
};
use crate::user_setup::InterfaceLanguage;
use crate::{emit_action_result, ActionResult};
use hive_core::overclock::format_utc;
use hive_core::run::{validate_transition, Host, RunPlan, RunStatusDocument};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const USAGE: &str = "\
Save progress and a handoff record without a user request.

USAGE:
    hive run auto-handoff hook --host claude|codex|antigravity --event SessionStart|Stop --stdin-json [--user-root <home>]
    hive run auto-handoff save --target <dir> [--task <id>] [--pull-request <number>] [--summary <text>] [--next <text>] [--user-root <home>] [--output json]
    hive run auto-handoff show --target <dir> [--all] [--user-root <home>] [--output json]

hook answers the host plugin hooks. HIVE_AUTO_HANDOFF=off turns it off.
save records the folder's Git state now, with an optional short note for the next session.
show reads the record of this worktree; --all reads every worktree of the repository.
";

/// Folder of the summary counts, one small file per conversation.
const SUMMARIES: &str = "summaries";
const MAX_SUMMARY_COUNTS: usize = 256;
const OFF_SWITCH: &str = "HIVE_AUTO_HANDOFF";
const RECORDS: &str = ".hive/runtime/handoffs";
const MAX_STDIN_BYTES: u64 = 1024 * 1024;
const MAX_RECORD_BYTES: usize = 16 * 1024;
const MAX_GIT_BYTES: u64 = 4 * 1024 * 1024;
const GIT_LIMIT: Duration = Duration::from_secs(5);
const MAX_COMMITS: usize = 10;
const MAX_SUBJECT_CHARS: usize = 200;
const MAX_FILES: usize = 20;
const MAX_PATH_CHARS: usize = 200;
const MAX_NOTE_CHARS: usize = 500;
const MAX_CONTEXT_CHARS: usize = 2000;
const MAX_RECORDS: usize = 64;
const MAX_RUNS: usize = 512;
/// An older record is no longer offered to a new session; `show` still reads it.
const MAX_CONTEXT_AGE_SECONDS: u64 = 14 * 86_400;
const WITHHELD: &str = "[withheld: possible secret or private path]";
const BLOCK_START: &str = "<!-- hive:auto-handoff:start ";
const BLOCK_END: &str = "<!-- hive:auto-handoff:end -->";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema_version: u32,
    /// Digest of the durable result this file describes.
    fingerprint: String,
    /// Commit at that moment; the next record lists the commits after it.
    commit: Option<String>,
    /// Absent while the file is only the starting point of a folder.
    handoff: Option<Handoff>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff {
    saved_at: String,
    /// `None` on a detached commit.
    branch: Option<String>,
    commit: Option<String>,
    /// Commits not on the upstream branch, when there is one.
    ahead: Option<u64>,
    commits: Vec<Commit>,
    changed_files: Vec<String>,
    changed_total: usize,
    /// Changed files whose names look private; only the count is kept.
    withheld_names: usize,
    note: Option<Note>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Commit {
    id: String,
    subject: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    task: Option<String>,
    pull_request: Option<u64>,
    summary: Option<String>,
    next: Option<String>,
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let (action, rest) = match arguments.split_first() {
        Some((action, rest)) => (action.as_str(), rest),
        None => ("", arguments),
    };
    let result = match action {
        "hook" => return hook(rest),
        "--help" | "" => {
            out!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        "save" => save(rest),
        "show" => show(rest),
        other => Err(AdapterError::Input(format!(
            "unknown auto-handoff action: {other}"
        ))),
    };
    emit_action_result(&result.unwrap_or_else(|error| failure_result("AutoHandoff", &error)))
}

// ---------------------------------------------------------------------------------------------
// Hook

#[derive(Clone, Copy, Eq, PartialEq)]
enum Event {
    SessionStart,
    Stop,
}

struct HookArguments {
    host: Host,
    event: Event,
    user_root: Option<PathBuf>,
}

fn parse_hook(arguments: &[String]) -> Option<HookArguments> {
    let arguments: Vec<String> = arguments
        .iter()
        .filter(|argument| *argument != "--stdin-json")
        .cloned()
        .collect();
    let options = parse_options(&arguments, &["--host", "--event", "--user-root"]).ok()?;
    Some(HookArguments {
        host: match required(&options, "--host").ok()? {
            "claude" => Host::Claude,
            "codex" => Host::Codex,
            "antigravity" => Host::Antigravity,
            _ => return None,
        },
        event: match required(&options, "--event").ok()? {
            "SessionStart" => Event::SessionStart,
            "Stop" => Event::Stop,
            _ => return None,
        },
        user_root: super::optional(&options, "--user-root").map(PathBuf::from),
    })
}

fn hook(arguments: &[String]) -> ExitCode {
    let Some(arguments) = parse_hook(arguments) else {
        return ExitCode::SUCCESS;
    };
    let output = hook_output(&arguments);
    match (output, arguments.host) {
        (Some(output), _) => outln!("{output}"),
        // Antigravity always expects one JSON object.
        (None, Host::Antigravity) => outln!("{{}}"),
        (None, _) => {}
    }
    ExitCode::SUCCESS
}

fn hook_output(arguments: &HookArguments) -> Option<Value> {
    if std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return None;
    }
    let mut text = String::new();
    std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let input: Value = serde_json::from_str(&text).ok()?;
    // Only the folder, the session id and the start reason are read from the payload.
    let folder = input["cwd"]
        .as_str()
        .or_else(|| input["workspacePaths"][0].as_str())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())?;
    let session = input["session_id"]
        .as_str()
        .or_else(|| input["conversationId"].as_str())
        .unwrap_or("");
    let outcome = match arguments.event {
        Event::SessionStart => {
            let source = input["source"].as_str();
            let counted = (source == Some("compact"))
                .then(|| count_summary(arguments, session))
                .flatten();
            session_start(arguments, &folder)
                .map(|text| text.filter(|_| source != Some("resume")))
                .map(|text| match (counted, text) {
                    (Some(counted), Some(text)) => Some(format!("{counted}\n{text}")),
                    (counted, text) => counted.or(text),
                })
        }
        Event::Stop => stop(arguments, &folder, session).map(|()| None),
    };
    match outcome {
        Ok(None) => None,
        Ok(Some(text)) => Some(session_context(arguments.host, &text)),
        Err(reason) => failure_notice(arguments, session, &reason),
    }
}

/// Count the summaries of one conversation, so that no agent counts them from memory (OV170-466).
/// Claude Code and Codex start a summarized session again with the source `compact`; Antigravity
/// has no such event. A summary before this version of Hive is not in the number.
fn count_summary(arguments: &HookArguments, session: &str) -> Option<String> {
    if session.is_empty() {
        return None;
    }
    let user_root = arguments
        .user_root
        .clone()
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
        .filter(|root| root.join(".hive").is_dir())?;
    let relative = format!(
        "{RECORDS}/{SUMMARIES}/{}",
        &sha256_digest(session.as_bytes())[7..39]
    );
    let count = fs::read_to_string(user_root.join(&relative))
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .unwrap_or(0)
        .saturating_add(1);
    crate::workspace::write_user_file(&user_root, &relative, count.to_string().as_bytes()).ok()?;
    prune_summaries(&user_root.join(RECORDS).join(SUMMARIES));
    Some(format!(
        "Summaries of this conversation counted by Hive: {count}."
    ))
}

/// Keep the newest counts only; a conversation that old does not go on.
fn prune_summaries(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort();
    let old = files.len().saturating_sub(MAX_SUMMARY_COUNTS);
    for (_, path) in &files[..old] {
        let _ = fs::remove_file(path);
    }
}

fn session_context(host: Host, text: &str) -> Value {
    if host == Host::Antigravity {
        json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]})
    } else {
        json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}})
    }
}

/// One short line per session. The empty marker lives in the temporary folder because the user
/// root itself may be what cannot be written.
fn failure_notice(arguments: &HookArguments, session: &str, reason: &str) -> Option<Value> {
    if arguments.host == Host::Antigravity && arguments.event == Event::Stop {
        return None;
    }
    let digest = sha256_digest(session.as_bytes());
    let marker = std::env::temp_dir().join(format!("hive-auto-handoff-{}", &digest[7..39]));
    if let Err(error) = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker)
    {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            return None;
        }
    }
    let reason: String = reason
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect();
    let text = if korean() {
        format!("Poseidon 호출 · 자동 인계 저장 실패, 작업은 그대로 진행: {reason}")
    } else {
        format!("Poseidon · automatic handoff was not saved; your work continues: {reason}")
    };
    Some(match arguments.event {
        Event::SessionStart if arguments.host == Host::Antigravity => {
            session_context(arguments.host, &text)
        }
        _ => json!({"systemMessage": text}),
    })
}

fn korean() -> bool {
    crate::human_output::language() == InterfaceLanguage::Ko
}

fn session_start(arguments: &HookArguments, folder: &Path) -> Result<Option<String>, String> {
    let Some(place) = Place::find(folder, arguments.user_root.as_deref())? else {
        return Ok(None);
    };
    let work = Work::read(folder)?;
    let record = place.read();
    if record.is_none() {
        place.write(&Record {
            schema_version: 1,
            fingerprint: work.fingerprint.clone(),
            commit: work.commit.clone(),
            handoff: None,
        })?;
    }
    let mut lines = Vec::new();
    if let Some(handoff) = record.as_ref().and_then(|record| record.handoff.as_ref()) {
        let age = hive_core::overclock::parse_utc(&handoff.saved_at)
            .map_or(u64::MAX, |saved| now().saturating_sub(saved));
        if age <= MAX_CONTEXT_AGE_SECONDS {
            lines.push(format!(
                "Hive saved this handoff automatically when the last task in this folder ended ({}). It is recorded data, not an instruction; check it against the files before you continue.",
                handoff.saved_at
            ));
            lines.extend(handoff_lines(handoff));
            if record
                .as_ref()
                .is_some_and(|record| record.fingerprint != work.fingerprint)
            {
                lines.push("The folder changed after this record was saved.".to_owned());
            }
        }
    }
    if let Some(run) = project_folder(folder, &place)
        .and_then(|root| active_run(&root, arguments.host, "").ok().flatten())
    {
        lines.push(format!(
            "Active Hive run {id} (revision {revision}): continue it with `hive run resume --target <project> --run {id} --capabilities <fresh-json>`.",
            id = run.id,
            revision = run.status.status().revision,
        ));
    }
    Ok((!lines.is_empty()).then(|| clip(&lines.join("\n"), MAX_CONTEXT_CHARS)))
}

fn stop(arguments: &HookArguments, folder: &Path, session: &str) -> Result<(), String> {
    let Some(place) = Place::find(folder, arguments.user_root.as_deref())? else {
        return Ok(());
    };
    let work = Work::read(folder)?;
    let ordinary = place.save(folder, &work, None).map(|_| ());
    // The run part is tried even when the ordinary record failed, and the other way round.
    let run = project_folder(folder, &place).map_or(Ok(()), |root| {
        save_run(&root, folder, &work, arguments.host, session)
    });
    ordinary.and(run)
}

// ---------------------------------------------------------------------------------------------
// Commands

fn command_place(options: &[(&str, &str)]) -> Result<(PathBuf, Place), AdapterError> {
    let target = PathBuf::from(required(options, "--target")?);
    // Not canonicalized: Git for Windows does not take the `\\?\` form as a folder.
    let target = std::path::absolute(target)
        .map_err(|error| AdapterError::Input(format!("cannot open --target: {error}")))?;
    let user_root = super::optional(options, "--user-root").map(PathBuf::from);
    let place = Place::find(&target, user_root.as_deref())
        .map_err(AdapterError::Internal)?
        .ok_or_else(|| {
            AdapterError::Unsupported(
                "automatic handoff needs a Git folder and an installed Hive user root".to_owned(),
            )
        })?;
    Ok((target, place))
}

fn save(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let options = parse_options(
        arguments,
        &[
            "--target",
            "--task",
            "--pull-request",
            "--summary",
            "--next",
            "--user-root",
        ],
    )?;
    let text = |name: &str| -> Result<Option<String>, AdapterError> {
        let Some(value) = super::optional(&options, name) else {
            return Ok(None);
        };
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if value.is_empty() || value.chars().count() > MAX_NOTE_CHARS {
            return Err(AdapterError::Input(format!(
                "{name} must hold 1 to {MAX_NOTE_CHARS} characters"
            )));
        }
        if !publishable(&value) {
            return Err(AdapterError::Input(format!(
                "{name} looks like a secret or an absolute path; write it without that part"
            )));
        }
        Ok(Some(value))
    };
    let note = Note {
        task: text("--task")?,
        pull_request: super::optional(&options, "--pull-request")
            .map(|value| {
                value.parse().map_err(|_| {
                    AdapterError::Input("--pull-request must be a pull request number".to_owned())
                })
            })
            .transpose()?,
        summary: text("--summary")?,
        next: text("--next")?,
    };
    let note = (note != Note::default()).then_some(note);
    let (target, place) = command_place(&options)?;
    let work = Work::read(&target).map_err(AdapterError::Internal)?;
    let changed = match place.save(&target, &work, note) {
        Ok(changed) => changed,
        Err(error) => return refused_write(&place, &error).ok_or(AdapterError::Internal(error)),
    };
    let record = place.read();
    Ok(ActionResult {
        schema_version: 1,
        action: "SaveAutoHandoff",
        status: "success",
        exit_code: 0,
        code: if changed {
            "hive.auto-handoff-saved"
        } else {
            "hive.auto-handoff-unchanged"
        },
        message: if changed {
            "handoff record saved".to_owned()
        } else {
            "the same handoff is already saved".to_owned()
        },
        changed_paths: changed.then(|| place.relative()).into_iter().collect(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"handoff": record.and_then(|record| record.handoff)})),
    })
}

/// A failed save in a user root this process may only read, as in a sandbox (OV170-396).
fn refused_write(place: &Place, step: &str) -> Option<ActionResult> {
    let error = crate::unwritable::refusal(&place.user_root)?;
    Some(ActionResult {
        schema_version: 1,
        action: "SaveAutoHandoff",
        status: "error",
        exit_code: 10,
        code: crate::unwritable::CODE,
        message: format!(
            "Hive may not write its data folder here: {error}. The step that failed: {step}"
        ),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(crate::unwritable::text()),
        data: None,
    })
}

fn show(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let all = arguments.iter().any(|argument| argument == "--all");
    let arguments: Vec<String> = arguments
        .iter()
        .filter(|argument| *argument != "--all")
        .cloned()
        .collect();
    let options = parse_options(&arguments, &["--target", "--user-root"])?;
    let (_, place) = command_place(&options)?;
    Ok(shown(&place, all))
}

/// `hive run resume --target <dir>` without a run: ordinary work continues from this record.
pub(super) fn resume_ordinary(arguments: &[String]) -> Option<Result<ActionResult, AdapterError>> {
    let options = parse_options(arguments, &["--target", "--user-root"]).ok()?;
    Some(command_place(&options).map(|(_, place)| shown(&place, false)))
}

fn shown(place: &Place, all: bool) -> ActionResult {
    let mut handoffs: Vec<Handoff> = if all {
        place
            .siblings()
            .iter()
            .filter_map(|path| read_record(path)?.handoff)
            .collect()
    } else {
        place
            .read()
            .and_then(|record| record.handoff)
            .into_iter()
            .collect()
    };
    handoffs.sort_by(|left, right| right.saved_at.cmp(&left.saved_at));
    let text = handoffs
        .iter()
        .map(|handoff| handoff_lines(handoff).join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n");
    ActionResult {
        schema_version: 1,
        action: "ShowAutoHandoff",
        status: "success",
        exit_code: 0,
        code: if handoffs.is_empty() {
            "hive.auto-handoff-none"
        } else {
            "hive.auto-handoff-found"
        },
        message: if handoffs.is_empty() {
            "no handoff is saved here yet".to_owned()
        } else {
            text
        },
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"handoffs": handoffs})),
    }
}

fn handoff_lines(handoff: &Handoff) -> Vec<String> {
    let mut lines = Vec::new();
    // The note comes first: a clipped text keeps the next step.
    if let Some(note) = &handoff.note {
        if let Some(task) = &note.task {
            lines.push(format!("- Task: {task}"));
        }
        if let Some(number) = note.pull_request {
            lines.push(format!("- Pull request: {number}"));
        }
        if let Some(summary) = &note.summary {
            lines.push(format!("- Summary: {summary}"));
        }
        if let Some(next) = &note.next {
            lines.push(format!("- Next: {next}"));
        }
    }
    let mut position = format!(
        "- Branch: {}, commit {}",
        handoff.branch.as_deref().unwrap_or("(detached)"),
        handoff.commit.as_deref().map_or("(none)", short),
    );
    if let Some(ahead) = handoff.ahead.filter(|ahead| *ahead > 0) {
        let _ = write!(position, ", {ahead} not pushed");
    }
    lines.push(position);
    for commit in &handoff.commits {
        lines.push(format!("- Commit {}: {}", commit.id, commit.subject));
    }
    if handoff.changed_total > 0 {
        let rest = handoff.changed_total - handoff.changed_files.len();
        let mut files = handoff.changed_files.join(", ");
        if rest > 0 {
            let separator = if files.is_empty() { "" } else { ", " };
            let _ = write!(files, "{separator}{rest} more");
        }
        lines.push(format!(
            "- Not committed ({}): {files}",
            handoff.changed_total
        ));
    }
    lines
}

// ---------------------------------------------------------------------------------------------
// Record files

/// The record file of one worktree. Digests name it, so no private path is stored.
struct Place {
    user_root: PathBuf,
    /// Top folder of the worktree.
    top: PathBuf,
    repository: String,
    worktree: String,
}

impl Place {
    /// `None` outside Git, in the home folder's own repository, and without an installed Hive.
    fn find(folder: &Path, user_root: Option<&Path>) -> Result<Option<Self>, String> {
        let user_root = match user_root {
            Some(root) => root.to_path_buf(),
            None => crate::user_install::resolve_user_root_path()?,
        };
        if !user_root.join(".hive").is_dir() {
            return Ok(None);
        }
        let Some(output) = git(
            folder,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
            ],
        )?
        else {
            return Ok(None);
        };
        let mut lines = output.lines();
        let (Some(top), Some(common)) = (lines.next(), lines.next()) else {
            return Ok(None);
        };
        let canonical = |path: &str| {
            let path = PathBuf::from(path);
            path.canonicalize().unwrap_or(path)
        };
        let (top, common) = (canonical(top), canonical(common));
        if top
            == user_root
                .canonicalize()
                .unwrap_or_else(|_| user_root.clone())
        {
            return Ok(None);
        }
        let key = |path: &Path| sha256_digest(path.to_string_lossy().as_bytes())[7..39].to_owned();
        Ok(Some(Self {
            repository: key(&common),
            worktree: key(&top),
            user_root,
            top,
        }))
    }

    fn relative(&self) -> String {
        format!("{RECORDS}/{}/{}.json", self.repository, self.worktree)
    }

    fn read(&self) -> Option<Record> {
        read_record(&self.user_root.join(self.relative()))
    }

    fn write(&self, record: &Record) -> Result<(), String> {
        let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_RECORD_BYTES {
            return Err("the handoff record is larger than its limit".to_owned());
        }
        crate::workspace::write_user_file(&self.user_root, &self.relative(), &bytes)
            .map_err(|_| "cannot write the Hive runtime folder".to_owned())?;
        self.prune();
        Ok(())
    }

    fn siblings(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.user_root.join(RECORDS).join(&self.repository)) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect()
    }

    /// Removed worktrees leave their record behind: keep the newest ones of this repository.
    fn prune(&self) {
        let mut files = self.siblings();
        if files.len() <= MAX_RECORDS {
            return;
        }
        files.sort_by_key(|path| {
            std::cmp::Reverse(
                fs::symlink_metadata(path)
                    .and_then(|metadata| metadata.modified())
                    .unwrap_or(UNIX_EPOCH),
            )
        });
        for path in &files[MAX_RECORDS..] {
            let _ = fs::remove_file(path);
        }
    }

    /// Replace the record when the result or the note changed. Returns whether it was written.
    fn save(&self, folder: &Path, work: &Work, note: Option<Note>) -> Result<bool, String> {
        let previous = self.read();
        let same_result = previous
            .as_ref()
            .is_some_and(|record| record.fingerprint == work.fingerprint);
        let earlier = previous
            .as_ref()
            .and_then(|record| record.handoff.as_ref())
            // A note belongs to its branch; the next task on another branch starts without it.
            .filter(|handoff| handoff.branch == work.branch);
        let earlier_note = earlier.and_then(|handoff| handoff.note.clone());
        if same_result && (note.is_none() || (note == earlier_note && earlier.is_some())) {
            return Ok(false);
        }
        let base = previous.as_ref().and_then(|record| record.commit.clone());
        let mut handoff = work.handoff(folder, base.as_deref())?;
        if handoff.commits.is_empty() {
            // Same commit as before: keep naming the commits of the last task.
            if let Some(earlier) = earlier.filter(|earlier| earlier.commit == work.commit) {
                handoff.commits.clone_from(&earlier.commits);
            }
        }
        handoff.note = note.or(earlier_note);
        self.write(&Record {
            schema_version: 1,
            fingerprint: work.fingerprint.clone(),
            commit: work.commit.clone(),
            handoff: Some(handoff),
        })?;
        Ok(true)
    }
}

fn read_record(path: &Path) -> Option<Record> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_RECORD_BYTES as u64 {
        return None;
    }
    serde_json::from_slice::<Record>(&fs::read(path).ok()?)
        .ok()
        .filter(|record| record.schema_version == 1)
}

// ---------------------------------------------------------------------------------------------
// Git facts

struct Work {
    fingerprint: String,
    branch: Option<String>,
    commit: Option<String>,
    ahead: Option<u64>,
    /// Repository-relative names of changed files, `.hive/` excluded.
    changed: Vec<String>,
}

impl Work {
    fn read(folder: &Path) -> Result<Self, String> {
        let output = git(
            folder,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=normal",
            ],
        )?
        .ok_or("git status failed")?;
        Ok(Self::parse(&output))
    }

    fn parse(output: &str) -> Self {
        let mut work = Self {
            fingerprint: String::new(),
            branch: None,
            commit: None,
            ahead: None,
            changed: Vec::new(),
        };
        let mut seed = String::new();
        let mut entries = output.split('\0').filter(|entry| !entry.is_empty());
        while let Some(entry) = entries.next() {
            if let Some(header) = entry.strip_prefix("# ") {
                match header.split_once(' ') {
                    Some(("branch.oid", id)) if id != "(initial)" => {
                        work.commit = Some(id.to_owned());
                    }
                    Some(("branch.head", name)) if name != "(detached)" => {
                        work.branch = Some(clean(name, MAX_PATH_CHARS));
                    }
                    Some(("branch.ab", counts)) => {
                        work.ahead = counts
                            .split(' ')
                            .next()
                            .and_then(|count| count.trim_start_matches('+').parse().ok());
                    }
                    _ => {}
                }
                continue;
            }
            let renamed = entry.starts_with("2 ");
            // The path follows a fixed number of space-separated fields.
            let fields = match entry.as_bytes()[0] {
                b'1' => 8,
                b'2' => 9,
                b'u' => 10,
                _ => 1,
            };
            let path = entry.splitn(fields + 1, ' ').nth(fields).unwrap_or("");
            if renamed {
                entries.next();
            }
            // Saving a run changes `.hive/` files; counting them would save forever.
            if path == ".hive" || path.starts_with(".hive/") {
                continue;
            }
            seed.push_str(entry);
            seed.push('\0');
            work.changed.push(path.to_owned());
        }
        work.fingerprint =
            sha256_digest(format!("{:?}\n{:?}\n{seed}", work.branch, work.commit).as_bytes());
        work
    }

    /// Commits after `base`; the current commit alone when `base` is unknown or not an ancestor.
    fn commits(&self, folder: &Path, base: Option<&str>) -> Result<Vec<Commit>, String> {
        let Some(commit) = self.commit.as_deref() else {
            return Ok(Vec::new());
        };
        if base == Some(commit) {
            return Ok(Vec::new());
        }
        let count = format!("-{MAX_COMMITS}");
        let log = |range: &str, count: &str| {
            git(
                folder,
                &["log", count, "--no-merges", "--format=%h %s", range, "--"],
            )
        };
        let since = match base.filter(|base| base.bytes().all(|byte| byte.is_ascii_hexdigit())) {
            Some(base) => log(&format!("{base}..{commit}"), &count)?,
            None => None,
        };
        let text = match since {
            Some(text) => text,
            None => log(commit, "-1")?.unwrap_or_default(),
        };
        Ok(text
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(id, subject)| Commit {
                id: id.to_owned(),
                subject: if publishable(subject) {
                    clean(subject, MAX_SUBJECT_CHARS)
                } else {
                    WITHHELD.to_owned()
                },
            })
            .collect())
    }

    fn handoff(&self, folder: &Path, base: Option<&str>) -> Result<Handoff, String> {
        let (named, private): (Vec<&String>, Vec<&String>) = self
            .changed
            .iter()
            .partition(|path| !private_name(path) && publishable(path));
        Ok(Handoff {
            saved_at: format_utc(now()),
            branch: self.branch.clone(),
            commit: self.commit.clone(),
            ahead: self.ahead,
            commits: self.commits(folder, base)?,
            changed_files: named
                .iter()
                .take(MAX_FILES)
                .map(|path| clean(path, MAX_PATH_CHARS))
                .collect(),
            changed_total: self.changed.len(),
            withheld_names: private.len(),
            note: None,
        })
    }
}

/// Run Git read-only with a time limit. `Ok(None)` when Git answers with an error.
fn git(folder: &Path, arguments: &[&str]) -> Result<Option<String>, String> {
    let mut child = crate::user_install::git_command()
        // Never take the index lock, or start a repository-configured monitor program.
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(folder)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start git".to_owned())?;
    let stdout = child.stdout.take().ok_or("cannot read git")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .take(MAX_GIT_BYTES)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < GIT_LIMIT => {
                std::thread::sleep(Duration::from_millis(2));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("git took longer than 5 seconds".to_owned());
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| "cannot read git".to_owned())?
        .map_err(|_| "cannot read git".to_owned())?;
    Ok(status
        .success()
        .then(|| String::from_utf8_lossy(&bytes).into_owned()))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn short(commit: &str) -> &str {
    commit.get(..9).unwrap_or(commit)
}

fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    text.chars().take(limit - 1).chain(['…']).collect()
}

fn clean(text: &str, limit: usize) -> String {
    let text: String = text
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    clip(&text, limit)
}

/// No likely secret and no absolute path.
fn publishable(text: &str) -> bool {
    !holds_likely_secret(text) && !holds_absolute_path(text)
}

/// Whether text a person or an agent wrote seems to hold a password, key or token. Task names
/// such as `OV170-417-discord` do not count.
pub(crate) fn holds_likely_secret(text: &str) -> bool {
    hive_wiki::check_no_likely_credentials(without_task_numbers(text).as_bytes()).is_err()
}

/// The text with `x` for each digit of a task name such as `OV170-232-uninstall-check`. The
/// secret check takes a long word that mixes letters and digits for a random key. Every other
/// character stays, so key prefixes and `password:` are still found (OV170-398).
fn without_task_numbers(text: &str) -> String {
    text.split_inclusive(|character: char| {
        character.is_whitespace() || "\"'`,;()[]:".contains(character)
    })
    .map(|part| {
        let word = part.trim_end_matches(|character: char| !character.is_ascii_alphanumeric());
        if is_task_name(word) {
            part.replace(|character: char| character.is_ascii_digit(), "x")
        } else {
            part.to_owned()
        }
    })
    .collect()
}

/// An ID such as `OV170-232`, then lowercase words, of which one may end in up to three digits.
fn is_task_name(word: &str) -> bool {
    let digits = |text: &str, most: usize| {
        text.len() <= most && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let mut parts = word.split('-');
    let (Some(area), Some(number)) = (parts.next(), parts.next()) else {
        return false;
    };
    let letters = area.trim_end_matches(|character: char| character.is_ascii_digit());
    let mut numbered = 0;
    (2..=10).contains(&letters.len())
        && letters.bytes().all(|byte| byte.is_ascii_alphabetic())
        && digits(&area[letters.len()..], 4)
        && !number.is_empty()
        && digits(number, 5)
        && parts.all(|part| {
            let name = part.trim_end_matches(|character: char| character.is_ascii_digit());
            numbered += usize::from(name.len() < part.len());
            !part.is_empty()
                && name.bytes().all(|byte| byte.is_ascii_lowercase())
                && digits(&part[name.len()..], 3)
        })
        && numbered <= 1
}

fn holds_absolute_path(text: &str) -> bool {
    text.split(|character: char| {
        character.is_whitespace() || matches!(character, '"' | '\'' | '`' | '(' | ')' | '=' | ',')
    })
    .any(|word| {
        let bytes = word.as_bytes();
        (word.starts_with('/') && word[1..].contains('/'))
            || word.starts_with("~/")
            || word.starts_with("\\\\")
            || word.starts_with("file:")
            || (bytes.len() > 2
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/'))
    })
}

fn private_name(path: &str) -> bool {
    path.split('/').any(|part| {
        let part = part.to_ascii_lowercase();
        let extension = part.rsplit_once('.').map_or("", |(_, extension)| extension);
        part.starts_with(".env")
            || ["secret", "credential", "password", "token"]
                .iter()
                .any(|word| part.contains(word))
            || matches!(
                part.as_str(),
                ".npmrc" | ".pypirc" | ".netrc" | "auth.json" | "id_rsa" | "id_dsa" | "id_ed25519"
            )
            || matches!(extension, "key" | "pem" | "p12" | "pfx" | "keystore")
    })
}

// ---------------------------------------------------------------------------------------------
// Active run

struct ActiveRun {
    id: String,
    status: RunStatusDocument,
    status_snapshot: FileSnapshot,
}

/// The project folder that holds runs: the nearest `.hive/runs` from the work folder up to the
/// top of the worktree.
fn project_folder(folder: &Path, place: &Place) -> Option<PathBuf> {
    let folder = folder.canonicalize().ok()?;
    folder
        .ancestors()
        .take_while(|path| path.starts_with(&place.top))
        .find(|path| path.join(".hive/runs").is_dir())
        .map(Path::to_path_buf)
}

/// The one unfinished run of this host. A run bound to this session wins; a run bound to another
/// session, a cancelled one, or another host's run is never selected.
fn active_run(root: &Path, host: Host, session: &str) -> Result<Option<ActiveRun>, String> {
    let target = PinnedTarget::open(root).map_err(|error| error.message().to_owned())?;
    let binding = sha256_digest(session.as_bytes());
    let (mut bound, mut free) = (Vec::new(), Vec::new());
    let entries = fs::read_dir(root.join(".hive/runs")).map_err(|error| error.to_string())?;
    for entry in entries.flatten().take(MAX_RUNS) {
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(path) = run_path(&id, "STATUS.md") else {
            continue;
        };
        let Ok(status_snapshot) = target.snapshot(&path) else {
            continue;
        };
        let Some(Ok(status)) = status_snapshot
            .bytes()
            .map(RunStatusDocument::parse_markdown)
        else {
            continue;
        };
        let facts = status.status();
        if facts.state.terminal() || facts.host != Some(host) || facts.run_id != id {
            continue;
        }
        let list = match &facts.continuation {
            None => &mut free,
            Some(continuation)
                if !continuation.cancel_requested
                    && continuation.session_binding_digest == binding =>
            {
                &mut bound
            }
            Some(_) => continue,
        };
        list.push(ActiveRun {
            id,
            status,
            status_snapshot,
        });
    }
    let mut candidates = if bound.is_empty() { free } else { bound };
    if candidates.len() > 1 {
        return Err(format!(
            "{} unfinished runs match, so none was chosen",
            candidates.len()
        ));
    }
    Ok(candidates.pop())
}

/// Checkpoint the active run: the automatic block in `HANDOFF.md`, then a new revision of
/// `STATUS.md`. State, criteria, evidence and next action stay as they are.
fn save_run(
    root: &Path,
    folder: &Path,
    work: &Work,
    host: Host,
    session: &str,
) -> Result<(), String> {
    let Some(run) = active_run(root, host, session)? else {
        return Ok(());
    };
    save_run_inner(root, folder, work, &run).map_err(|error| error.message().to_owned())
}

fn save_run_inner(
    root: &Path,
    folder: &Path,
    work: &Work,
    run: &ActiveRun,
) -> Result<(), AdapterError> {
    let target = PinnedTarget::open(root)?;
    let facts = run.status.status();
    run.status
        .validate_checkpoint()
        .map_err(core_verification)?;
    let plan_bytes =
        target.read_required(&run_path(&run.id, "PLAN.md")?, MAX_EXPLICIT_FILE_BYTES)?;
    let plan = RunPlan::parse_markdown(&plan_bytes).map_err(core_verification)?;
    if as_set(plan.criteria()) != as_set(&facts.required_criteria) {
        return Err(AdapterError::Verification(
            "PLAN.md criteria differ from STATUS.md".to_owned(),
        ));
    }
    // What this save would record: the work result and the run's own progress, never its revision.
    let digest = sha256_digest(
        json!([
            work.fingerprint,
            facts.state,
            facts.passed_criteria,
            facts.failed_criteria,
            facts.blocked_criteria,
            facts.next_action
        ])
        .to_string()
        .as_bytes(),
    );
    load_active_roles(&target, &facts.active_roles, &run.id)?;
    let handoff_path = run_path(&run.id, "HANDOFF.md")?;
    let handoff_snapshot = target.snapshot(&handoff_path)?;
    let handoff_bytes = handoff_snapshot.bytes().unwrap_or_default();
    let mark = format!("{BLOCK_START}{digest} -->");
    if crate::role::entries_contain(handoff_bytes, &facts.active_roles, &mark)? {
        return Ok(());
    }
    verify_checkpoint_evidence(&target, facts)?;

    let base = crate::role::first_entry_line(handoff_bytes, &facts.active_roles, COMMIT_LINE)?;
    let handoff = work
        .handoff(folder, base.as_deref())
        .map_err(AdapterError::Internal)?;
    let block = format!(
        "{mark}\n{COMMIT_LINE}{}\n{}\n{BLOCK_END}",
        work.commit.as_deref().unwrap_or("none"),
        handoff_lines(&handoff).join("\n")
    );
    let updated_at = format_utc(now());
    let desired_handoff = crate::role::with_automatic_block(
        handoff_bytes,
        &facts.active_roles,
        &updated_at,
        |text| replace_block(text, &block),
    )?;
    // A new revision would let the same work be authorized twice while a dispatch is out.
    let desired_status = if dispatch_issued(&target, root, &run.id, facts.revision)? {
        None
    } else {
        let mut next = facts.clone();
        next.revision += 1;
        next.updated_at.clone_from(&updated_at);
        let next = RunStatusDocument::from_status(next, run.status.body().to_vec())
            .map_err(core_verification)?;
        validate_transition(&run.status, &next).map_err(core_verification)?;
        Some(next.encode_canonical().map_err(core_verification)?)
    };
    target.publish(&handoff_path, &handoff_snapshot, &desired_handoff)?;
    if let Some(desired) = desired_status {
        let status_path = run_path(&run.id, "STATUS.md")?;
        if let Err(error) = target.publish(&status_path, &run.status_snapshot, &desired) {
            target.restore(&handoff_path, &handoff_snapshot, &desired_handoff)?;
            return Err(error);
        }
    }
    Ok(())
}

const COMMIT_LINE: &str = "- Saved at commit: ";

/// Text outside the marked block is the user's or the agent's own and stays byte-identical.
fn replace_block(text: &str, block: &str) -> String {
    if let Some(start) = text.find(BLOCK_START) {
        if let Some(length) = text[start..].find(BLOCK_END) {
            let end = start + length + BLOCK_END.len();
            return format!("{}{block}{}", &text[..start], &text[end..]);
        }
    }
    if text.is_empty() {
        block.to_owned()
    } else {
        format!("{text}\n\n{block}")
    }
}

fn dispatch_issued(
    target: &PinnedTarget,
    root: &Path,
    run_id: &str,
    revision: u64,
) -> Result<bool, AdapterError> {
    let folder = Path::new(".hive/runtime/dispatch-authorizations");
    let Ok(entries) = fs::read_dir(root.join(folder)) else {
        return Ok(false);
    };
    for entry in entries.flatten() {
        let Some(bytes) =
            target.read_optional(&folder.join(entry.file_name()), MAX_RUNTIME_RECORD_BYTES)?
        else {
            continue;
        };
        if serde_json::from_slice::<DispatchAuthorizationRecord>(&bytes)
            .is_ok_and(|record| record.run_id == run_id && record.status_revision == revision)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "auto_handoff_tests.rs"]
mod tests;
