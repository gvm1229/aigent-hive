//! `hive session slot`: the shared slot record (OV170-157).
//!
//! The record lives in the main checkout's `.hive/runtime/orchestrator/` (in the Hive source
//! repository, which never gets `.hive/`, `.agents/work/orchestrator/record/`; OV170-235), so every worktree of
//! one repository reads and writes the same copy, one command at a time under the record's
//! lock. Generations, reservations and finished tasks are read and written inside that lock.
//! The record shapes and the pure decisions live in [`hive_core::slot_ledger`].
//!
//! Every claim goes through the automatic-dispatch check (OV170-172) and spends its one-use
//! permit before the reservation exists; a refused check reserves nothing.

use self::approval::TaskApproval;
use super::{
    acquire_named_lock, emit, open_or_create_directory, parse_host, parse_session_id,
    process_liveness, Evidence, Liveness, Lock, SessionResult,
};
use crate::bilingual::{self, either};
use crate::usage_control::{
    authorize_automatic_dispatch, automatic_bundle, blocked_words, next_step_for, refusal_parts,
    reset_time, speaks_korean, warn_unsaved, AutomaticKind, AutomaticRequest, APPROVAL_STOP,
    STRUCTURAL_EXCEPTION, TASK_APPROVED, USER_GO_AHEAD, WAIT_RESET,
};
use crate::usage_monitor::session_choice::{self, ModelLimit, PacedLimit};
use crate::usage_tools::reading::Limit;
use cap_fs_ext::OpenOptionsFollowExt;
use cap_primitives::fs::FollowSymlinks;
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use hive_core::held_lock::open_shared_file;
use hive_core::review_permit::{PermitUse, PERMIT_FOLDER};
use hive_core::slot_ledger::{
    auto_admission, check_field, classify_slot, classify_unowned, done_file_name,
    generation_folder, parse_generation_folder, parse_slot_folder, records_to_trim, slot_folder,
    ticket_digest, writing_capacity, AutoAdmission, DoneRecord, Outcome, OwnerRecord, SlotRecovery,
    SlotState, SlotTask, TaskSize, Ticket, TrimmedRecord, UnownedGeneration, SLOT_LEDGER_DIRECTORY,
    TASK_DIFFICULTIES,
};
use hive_core::{ensure_consumer_target, sha256_digest};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

/// The help text; `slot_help.snap` is checked by the help tests.
pub(crate) const USAGE: &str = include_str!("slot_help.snap");

#[path = "slot_approval.rs"]
pub(crate) mod approval;

#[path = "slot_context.rs"]
pub(crate) mod context;

#[path = "slot_branch.rs"]
mod branch;

#[path = "slot_dashboard.rs"]
mod dashboard;

#[path = "slot_permit.rs"]
pub(crate) mod permit;

#[path = "slot_start.rs"]
pub(crate) mod start;

#[path = "slot_title.rs"]
mod title;

#[path = "slot_watch.rs"]
mod watch;

/// OV170-235: the record's folder in the Hive source repository, which never gets `.hive/`.
/// Git ignores `.agents/work/`; the `record` folder keeps the record apart from any notes an
/// orchestrator kept by hand in `.agents/work/orchestrator/`.
pub(super) const SOURCE_LEDGER_DIRECTORY: &str = ".agents/work/orchestrator/record";
const LOCK_FILE: &str = ".slot-record.lock";
pub(super) const GENERATIONS: &str = "generations";
pub(super) const SLOTS: &str = "slots";
pub(super) const DONE: &str = "done";
const OWNER_FILE: &str = "owner.json";
const TASK_FILE: &str = "task.json";
const INDEX_FILE: &str = "index.jsonl";
const OWNER_RELEASES_FILE: &str = "owner-releases.jsonl";
pub(super) const MAX_RECORD_BYTES: u64 = 16 * 1024;
const MAX_INDEX_BYTES: u64 = 32 * 1024 * 1024;
/// How long a command waits for another command holding the record lock.
const LOCK_ATTEMPTS: u32 = 400;
const LOCK_PAUSE: std::time::Duration = std::time::Duration::from_millis(25);
/// The first run and two more: design "작업당 추가 실행은 합쳐서 2회까지".
const MAX_ATTEMPTS: u8 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Status,
    Takeover,
    Claim,
    ConfirmLaunch,
    Verify,
    Update,
    Release,
    Watch,
    Permit,
}

impl Action {
    const fn result_name(self) -> &'static str {
        match self {
            Self::Status => "SlotStatus",
            Self::Takeover => "SlotTakeover",
            Self::Claim => "SlotClaim",
            Self::ConfirmLaunch => "SlotConfirmLaunch",
            Self::Verify => "SlotVerify",
            Self::Update => "SlotUpdate",
            Self::Release => "SlotRelease",
            Self::Watch => "SlotWatch",
            Self::Permit => "SlotPermit",
        }
    }
}

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // each is one command-line flag
struct Arguments {
    target: PathBuf,
    host: Option<String>,
    session_id: Option<String>,
    process_id: Option<u32>,
    user_root: Option<PathBuf>,
    generation: Option<u32>,
    task: Option<String>,
    ticket: Option<String>,
    worker: Option<String>,
    branch: Option<String>,
    worktree: Option<String>,
    model: Option<String>,
    pull_request: Option<String>,
    state: Option<SlotState>,
    outcome: Option<Outcome>,
    slot: Option<u8>,
    size: Option<TaskSize>,
    difficulty: Option<String>,
    purpose: Option<String>,
    product_version: Option<String>,
    approval: Option<String>,
    review_permit: Option<String>,
    retry: bool,
    hard: bool,
    previous_owner_ended: bool,
    once: bool,
    worker_ended: bool,
}

impl Arguments {
    /// Whether the answer is in Korean, the user's saved language (OV170-385).
    fn korean(&self) -> bool {
        speaks_korean(self.user_root.as_deref())
    }
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty()
        || arguments
            .iter()
            .any(|argument| argument == "--help" || argument == "-h")
    {
        out!("{USAGE}");
        return ExitCode::from(if arguments.is_empty() { 2 } else { 0 });
    }
    let result = answer(arguments, now());
    emit(&result);
    ExitCode::from(result.exit_code)
}

fn answer(arguments: &[String], now: u64) -> SessionResult {
    let action = parse_action(arguments.first().map(String::as_str));
    let named = action.as_ref().ok().copied();
    match action.and_then(|action| parse(action, &arguments[1..]).map(|parsed| (action, parsed))) {
        Ok((action, parsed)) => execute(action, &parsed, now).unwrap_or_else(|message| {
            let korean = parsed.korean();
            let message = if korean {
                format!("작업자 자리 기록을 처리하지 못함. 원인(영문 원문): {message}")
            } else {
                message
            };
            failure(
                action,
                "hive.slot-record-blocked",
                "conflict",
                3,
                message,
                korean,
            )
        }),
        Err(message) => {
            let korean = bilingual::asks_korean(arguments);
            failure(
                named.unwrap_or(Action::Status),
                "hive.invalid-input",
                "error",
                2,
                bilingual::error(message, korean),
                korean,
            )
        }
    }
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn parse_action(value: Option<&str>) -> Result<Action, String> {
    Ok(match value {
        Some("status") => Action::Status,
        Some("takeover") => Action::Takeover,
        Some("claim") => Action::Claim,
        Some("confirm-launch") => Action::ConfirmLaunch,
        Some("verify") => Action::Verify,
        Some("update") => Action::Update,
        Some("release") => Action::Release,
        Some("watch") => Action::Watch,
        Some("permit") => Action::Permit,
        _ => {
            return Err(
                "session slot requires status, takeover, claim, confirm-launch, verify, update, release, watch, or permit"
                    .to_owned(),
            )
        }
    })
}

fn allowed(action: Action) -> &'static [&'static str] {
    match action {
        Action::Status => &["--target", "--task", "--user-root", "--output"],
        Action::Takeover => &[
            "--target",
            "--host",
            "--session-id",
            "--process-id",
            "--user-root",
            "--generation",
            "--previous-owner-ended",
            "--output",
        ],
        Action::Claim => &[
            "--target",
            "--host",
            "--session-id",
            "--process-id",
            "--user-root",
            "--generation",
            "--task",
            "--retry",
            "--branch",
            "--worktree",
            "--model",
            "--size",
            "--difficulty",
            "--hard",
            "--review-permit",
            "--product-version",
            "--output",
        ],
        Action::ConfirmLaunch => &["--target", "--ticket", "--worker", "--output"],
        Action::Verify => &["--target", "--ticket", "--output"],
        Action::Update => &[
            "--target",
            "--ticket",
            "--state",
            "--worker",
            "--branch",
            "--worktree",
            "--model",
            "--pull-request",
            "--user-root",
            "--output",
        ],
        Action::Release => &[
            "--target",
            "--ticket",
            "--outcome",
            "--pull-request",
            "--host",
            "--session-id",
            "--generation",
            "--slot",
            "--process-id",
            "--task",
            "--worker",
            "--worker-ended",
            "--user-root",
            "--output",
        ],
        Action::Watch => &[
            "--target",
            "--host",
            "--session-id",
            "--generation",
            "--user-root",
            "--once",
            "--output",
        ],
        Action::Permit => &[
            "--target",
            "--host",
            "--session-id",
            "--process-id",
            "--generation",
            "--purpose",
            "--product-version",
            "--approval",
            "--user-root",
            "--output",
        ],
    }
}

fn field(name: &str, value: &str) -> Result<String, String> {
    check_field(name, value)?;
    Ok(value.to_owned())
}

fn set<T>(slot: &mut Option<T>, option: &str, value: T) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("duplicate session slot option: {option}"));
    }
    *slot = Some(value);
    Ok(())
}

fn parse_positive<T: std::str::FromStr + Default + PartialEq>(
    option: &str,
    value: &str,
    zero_allowed: bool,
) -> Result<T, String> {
    value
        .parse::<T>()
        .ok()
        .filter(|parsed| zero_allowed || *parsed != T::default())
        .ok_or_else(|| format!("{option} must be a positive whole number"))
}

#[allow(clippy::too_many_lines)]
fn parse(action: Action, arguments: &[String]) -> Result<Arguments, String> {
    let allowed = allowed(action);
    let mut parsed = Arguments::default();
    let mut target = None;
    let mut output = None;
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        if !allowed.contains(&option) {
            return Err(format!(
                "unknown session slot {option} option for this action"
            ));
        }
        if matches!(
            option,
            "--retry" | "--hard" | "--previous-owner-ended" | "--once" | "--worker-ended"
        ) {
            let flag = match option {
                "--retry" => &mut parsed.retry,
                "--hard" => &mut parsed.hard,
                "--once" => &mut parsed.once,
                "--worker-ended" => &mut parsed.worker_ended,
                _ => &mut parsed.previous_owner_ended,
            };
            if *flag {
                return Err(format!("duplicate session slot option: {option}"));
            }
            *flag = true;
            index += 1;
            continue;
        }
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| format!("missing value for {option}"))?;
        match option {
            "--target" => set(&mut target, option, PathBuf::from(value))?,
            "--output" => set(&mut output, option, value.clone())?,
            "--host" => set(&mut parsed.host, option, parse_host(value)?)?,
            "--session-id" => set(&mut parsed.session_id, option, parse_session_id(value)?)?,
            "--process-id" => set(
                &mut parsed.process_id,
                option,
                parse_positive(option, value, false)?,
            )?,
            "--user-root" => set(&mut parsed.user_root, option, PathBuf::from(value))?,
            "--generation" => set(
                &mut parsed.generation,
                option,
                parse_positive(option, value, action == Action::Takeover)?,
            )?,
            "--slot" => set(
                &mut parsed.slot,
                option,
                parse_positive(option, value, false)?,
            )?,
            "--task" => set(&mut parsed.task, option, field("--task", value)?)?,
            "--ticket" => set(&mut parsed.ticket, option, value.clone())?,
            "--worker" => set(&mut parsed.worker, option, field("--worker", value)?)?,
            "--branch" => set(&mut parsed.branch, option, branch_name(value)?)?,
            "--worktree" => set(&mut parsed.worktree, option, field("--worktree", value)?)?,
            "--model" => set(&mut parsed.model, option, field("--model", value)?)?,
            "--size" => set(
                &mut parsed.size,
                option,
                TaskSize::parse(value).ok_or_else(|| "--size must be large or small".to_owned())?,
            )?,
            "--difficulty" => set(
                &mut parsed.difficulty,
                option,
                TASK_DIFFICULTIES
                    .contains(&value.as_str())
                    .then(|| value.clone())
                    .ok_or_else(|| "--difficulty must be standard, light or trivial".to_owned())?,
            )?,
            "--purpose" => set(&mut parsed.purpose, option, field("--purpose", value)?)?,
            "--product-version" => set(
                &mut parsed.product_version,
                option,
                permit::stable_version(value)?,
            )?,
            "--approval" => set(&mut parsed.approval, option, field("--approval", value)?)?,
            "--review-permit" => set(&mut parsed.review_permit, option, value.clone())?,
            "--pull-request" => set(
                &mut parsed.pull_request,
                option,
                field("--pull-request", value)?,
            )?,
            "--state" => set(
                &mut parsed.state,
                option,
                SlotState::parse(value)
                    .filter(|state| *state != SlotState::Launching)
                    .ok_or_else(|| {
                        "--state must be running, pr-open, merging, cleanup, or uncertain"
                            .to_owned()
                    })?,
            )?,
            "--outcome" => set(
                &mut parsed.outcome,
                option,
                Outcome::parse(value).ok_or_else(|| {
                    "--outcome must be done, never-started, failed, or cancelled".to_owned()
                })?,
            )?,
            _ => return Err(format!("unknown session slot option: {option}")),
        }
        index += 2;
    }
    if output.as_deref().is_some_and(|value| value != "json") {
        return Err("session slot requires --output json".to_owned());
    }
    parsed.target = target.ok_or_else(|| "missing required option --target".to_owned())?;
    require(action, &parsed)?;
    parsed.user_root =
        crate::usage_control::folder_user_root(&parsed.target, parsed.user_root.take());
    Ok(parsed)
}

fn require(action: Action, parsed: &Arguments) -> Result<(), String> {
    let missing = |name: &str| Err(format!("missing required option {name}"));
    let identity = |with_process: bool| -> Result<(), String> {
        if parsed.host.is_none() {
            return missing("--host");
        }
        if parsed.session_id.is_none() {
            return missing("--session-id");
        }
        if with_process && parsed.process_id.is_none() {
            return missing("--process-id");
        }
        if parsed.generation.is_none() {
            return missing("--generation");
        }
        Ok(())
    };
    match action {
        Action::Status => Ok(()),
        Action::Takeover => identity(true),
        Action::Watch => identity(false),
        Action::Claim => {
            identity(true)?;
            if parsed.task.is_none() {
                return missing("--task");
            }
            // A slot is a worker's, and its model is what keeps tier 1 out (OV170-335).
            if parsed.model.is_none() {
                return missing("--model");
            }
            permit::claim_options(parsed)
        }
        Action::Permit => identity(true).and_then(|()| permit::required(parsed)),
        Action::ConfirmLaunch | Action::Verify | Action::Update => {
            if parsed.ticket.is_none() {
                return missing("--ticket");
            }
            if action == Action::ConfirmLaunch && parsed.worker.is_none() {
                return missing("--worker");
            }
            if action == Action::Update
                && parsed.state.is_none()
                && parsed.worker.is_none()
                && parsed.branch.is_none()
                && parsed.worktree.is_none()
                && parsed.model.is_none()
                && parsed.pull_request.is_none()
            {
                return Err("session slot update needs at least one change".to_owned());
            }
            Ok(())
        }
        Action::Release => match (&parsed.ticket, parsed.slot) {
            (Some(_), None) => {
                if parsed.outcome.is_none() {
                    return missing("--outcome");
                }
                if parsed.host.is_some()
                    || parsed.session_id.is_some()
                    || parsed.generation.is_some()
                    || parsed.process_id.is_some()
                    || parsed.task.is_some()
                    || parsed.worker.is_some()
                    || parsed.worker_ended
                {
                    return Err(
                        "session slot release with --ticket takes no --host, --session-id, --process-id, --generation, --task, --worker or --worker-ended"
                            .to_owned(),
                    );
                }
                Ok(())
            }
            (None, Some(_)) if parsed.task.is_none() && parsed.outcome.is_none() => {
                if parsed.pull_request.is_some() || parsed.worker.is_some() || parsed.worker_ended {
                    return Err(
                        "session slot release --slot without --task clears a folder that has no record; it takes no --pull-request, --worker or --worker-ended"
                            .to_owned(),
                    );
                }
                identity(false)
            }
            // The owner returns a recorded reservation whose ticket is lost (OV170-317).
            (None, Some(_)) => {
                identity(true)?;
                if parsed.task.is_none() {
                    return missing("--task");
                }
                if parsed.outcome.is_none() {
                    return missing("--outcome");
                }
                if !parsed.worker_ended {
                    return Err(
                        "missing required option --worker-ended: first confirm in the host session list that no worker of this reservation is still running, or stop it"
                            .to_owned(),
                    );
                }
                Ok(())
            }
            _ => Err("session slot release needs either --ticket or --slot".to_owned()),
        },
    }
}

/// A local branch name as Git allows it, kept short; the record compares it with the ref files.
fn branch_name(value: &str) -> Result<String, String> {
    check_field("--branch", value)?;
    let name = value.strip_prefix("refs/heads/").unwrap_or(value);
    let valid = !name.is_empty()
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lock"))
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.'));
    if !valid {
        return Err("--branch must be a plain local branch name".to_owned());
    }
    Ok(name.to_owned())
}

// ---- Where the record lives ----

/// The checkout that holds the shared record and, in a Git repository, its common Git folder.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Checkout {
    /// The target folder as an absolute path.
    pub(super) target: PathBuf,
    /// The main checkout's copy of the target folder.
    pub(super) main: PathBuf,
    /// The repository's common Git folder; `None` outside Git.
    pub(super) git_common: Option<PathBuf>,
}

/// Lexically resolve `.` and `..` without touching the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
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

fn read_small(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("cannot read Git link {}: {error}", path.display()))?;
    let mut text = String::new();
    file.take(MAX_RECORD_BYTES)
        .read_to_string(&mut text)
        .map_err(|error| format!("cannot read Git link {}: {error}", path.display()))?;
    Ok(text)
}

/// Find the main checkout: `git worktree list --porcelain`'s first entry, read from the Git
/// files so no Git program runs. A linked worktree's `.git` file names its Git folder, whose
/// `commondir` names the main `.git`.
pub(super) fn resolve_checkout(target: &Path) -> Result<Checkout, String> {
    let absolute = std::path::absolute(target)
        .map_err(|error| format!("cannot resolve the target folder: {error}"))?;
    let target = normalize(&absolute);
    let target = target.as_path();
    for root in target.ancestors().take(64) {
        let dot_git = root.join(".git");
        let metadata = match std::fs::symlink_metadata(&dot_git) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("cannot inspect {}: {error}", dot_git.display())),
        };
        let relative = target
            .strip_prefix(root)
            .map_err(|_| "the target is outside its repository".to_owned())?
            .to_path_buf();
        if metadata.is_dir() {
            return Ok(Checkout {
                target: target.to_path_buf(),
                main: target.to_path_buf(),
                git_common: Some(dot_git),
            });
        }
        if !metadata.is_file() {
            return Err(format!("{} is not a Git folder or link", dot_git.display()));
        }
        let text = read_small(&dot_git)?;
        let gitdir = text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("gitdir:"))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{} has no gitdir line", dot_git.display()))?;
        let gitdir = normalize(&root.join(gitdir));
        let common = match std::fs::read_to_string(gitdir.join("commondir")) {
            Ok(value) => normalize(&gitdir.join(value.trim())),
            // A submodule's Git folder has no `commondir`: the checkout is its own main.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Checkout {
                    target: target.to_path_buf(),
                    main: target.to_path_buf(),
                    git_common: Some(gitdir),
                });
            }
            Err(error) => return Err(format!("cannot read the worktree's commondir: {error}")),
        };
        let main_root = common
            .file_name()
            .filter(|name| *name == ".git")
            .and(common.parent())
            .ok_or_else(|| {
                "the repository has no main checkout (bare repository); slots need one".to_owned()
            })?;
        return Ok(Checkout {
            target: target.to_path_buf(),
            main: main_root.join(relative),
            git_common: Some(common),
        });
    }
    Ok(Checkout {
        target: target.to_path_buf(),
        main: target.to_path_buf(),
        git_common: None,
    })
}

/// The folder of the shared slot record in the repository around `folder`, whether it exists or not.
fn record_folder(folder: &Path) -> Result<PathBuf, String> {
    let inside = resolve_checkout(folder)?;
    let root = inside
        .git_common
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(&inside.target);
    let checkout = resolve_checkout(root)?;
    Ok(checkout.main.join(checkout.ledger()))
}

/// Whether both paths lie in one repository, whichever worktree, or below one plain folder.
pub(crate) fn same_repository(folder: &Path, plan: &Path) -> bool {
    let common = |path: &Path| {
        resolve_checkout(path)
            .ok()
            .and_then(|checkout| checkout.git_common)
            // Windows folder names may differ in letter case only.
            .map(|common| std::fs::canonicalize(&common).unwrap_or(common))
    };
    let parent = if plan.is_dir() {
        plan
    } else {
        plan.parent().unwrap_or(plan)
    };
    match (common(folder), common(parent)) {
        (Some(here), Some(there)) => here == there,
        (None, None) => parent.starts_with(folder) || folder.starts_with(parent),
        _ => false,
    }
}

/// The session that commands the workers of the repository around `folder`. Writes nothing.
pub(crate) fn commanding_session(folder: &Path) -> Option<String> {
    let generations = record_folder(folder).ok()?.join(GENERATIONS);
    let newest = std::fs::read_dir(&generations)
        .ok()?
        .flatten()
        .filter_map(|entry| parse_generation_folder(entry.file_name().to_str()?))
        .max()?;
    let owner = generations.join(generation_folder(newest)).join(OWNER_FILE);
    let owner: OwnerRecord = serde_json::from_str(&read_small(&owner).ok()?).ok()?;
    Some(owner.session_id)
}

/// The tasks that hold a worker slot in the repository around `folder`. Writes nothing: without a
/// record nobody holds a slot.
pub(crate) fn held_slot_tasks(folder: &Path) -> Result<std::collections::BTreeSet<String>, String> {
    let slots = record_folder(folder)?.join(SLOTS);
    let entries = match std::fs::read_dir(&slots) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(std::collections::BTreeSet::new())
        }
        Err(error) => return Err(format!("cannot read the worker slots: {error}")),
    };
    let mut tasks = std::collections::BTreeSet::new();
    for entry in entries {
        let folder = entry
            .map_err(|error| format!("cannot read the worker slots: {error}"))?
            .path();
        let named = folder.file_name().and_then(|name| name.to_str());
        if named.and_then(parse_slot_folder).is_none() || !folder.join(TASK_FILE).is_file() {
            continue;
        }
        let text = read_small(&folder.join(TASK_FILE))?;
        let task: Value = serde_json::from_str(&text)
            .map_err(|error| format!("a worker slot record is damaged: {error}"))?;
        tasks.extend(task["task_id"].as_str().map(str::to_owned));
    }
    Ok(tasks)
}

/// The main checkout's copy of `target` when `target` is in a linked worktree.
pub(crate) fn main_checkout(target: &Path) -> Option<PathBuf> {
    let checkout = resolve_checkout(target).ok()?;
    (checkout.main != checkout.target).then_some(checkout.main)
}

/// The worker limit in force (OV170-187): `None` is "no limit".
pub(super) struct WorkerLimit {
    pub(super) limit: Option<u8>,
    /// `default` (nothing chosen), `user-setup` or `project` (the project lowered it).
    pub(super) source: &'static str,
}

impl WorkerLimit {
    pub(super) fn json(&self) -> Value {
        json!({
            "setting": self.limit.map_or_else(|| json!("unlimited"), |limit| json!(limit)),
            "source": self.source,
        })
    }
}

/// The project's `.hive/setup-answers.yml` in the main checkout may lower the user's limit.
const PROJECT_ANSWERS: &str = ".hive/setup-answers.yml";
const MAX_PROJECT_ANSWERS_BYTES: usize = 1024 * 1024;

/// Read the worker limit: the user setup's answer under `user_root`, lowered by the project's
/// setup answers. Without either answer it is 3, the limit before the setting existed.
pub(super) fn worker_limit(
    checkout: &Checkout,
    user_root: Option<&Path>,
) -> Result<WorkerLimit, String> {
    let user = match user_root.map(crate::user_install::open_user_root_for_setup) {
        Some(Ok(root)) => crate::user_setup::load_operational_config(&root)
            .map_err(|error| error.message().to_owned())?
            .map(|config| config.worker_limit),
        // An unreadable user root is refused by the usage check of the claim itself.
        Some(Err(_)) | None => None,
    };
    let mut answer = match &user {
        Some(preferences) if preferences.mode.is_some() => WorkerLimit {
            limit: preferences.limit(),
            source: "user-setup",
        },
        _ => WorkerLimit {
            limit: Some(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS),
            source: "default",
        },
    };
    let path = checkout.main.join(PROJECT_ANSWERS);
    if !path.is_file() {
        return Ok(answer);
    }
    let bytes = crate::run::read_explicit_file(&path, MAX_PROJECT_ANSWERS_BYTES)
        .map_err(|error| error.message().to_owned())?;
    let value: serde_yaml::Value = serde_yaml::from_slice(&bytes)
        .map_err(|error| format!("project setup answers are invalid: {error}"))?;
    let project = match value.get("worker_limit") {
        None | Some(serde_yaml::Value::Null) => return Ok(answer),
        Some(group) => {
            serde_yaml::from_value::<crate::user_setup::WorkerLimitPreferences>(group.clone())
                .map_err(|error| format!("project worker_limit is invalid: {error}"))?
        }
    };
    crate::user_setup::validate_worker_limit(&project)
        .map_err(|error| format!("project worker_limit is invalid: {}", error.message()))?;
    if project.mode.is_none() {
        return Ok(answer);
    }
    let lowered = match (answer.limit, project.limit()) {
        (Some(user), Some(project)) => project < user,
        (None, Some(_)) => true,
        (_, None) => false,
    };
    if lowered {
        answer = WorkerLimit {
            limit: project.limit(),
            source: "project",
        };
    }
    Ok(answer)
}

impl Checkout {
    /// The writing slots under `limit`: the setting in a Git repository, one without Git.
    pub(super) fn capacity(&self, limit: &WorkerLimit) -> u8 {
        writing_capacity(self.git_common.is_some(), limit.limit)
    }

    /// Whether `branch` still exists as a local branch.
    fn branch_exists(&self, branch: &str) -> bool {
        let Some(common) = &self.git_common else {
            return false;
        };
        if common.join("refs/heads").join(branch).is_file() {
            return true;
        }
        let suffix = format!(" refs/heads/{branch}");
        std::fs::read_to_string(common.join("packed-refs"))
            .is_ok_and(|text| text.lines().any(|line| line.ends_with(&suffix)))
    }

    fn worktree_exists(&self, worktree: &str) -> bool {
        let path = Path::new(worktree);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.main.join(path)
        };
        std::fs::symlink_metadata(path).is_ok()
    }
}

// ---- Record files ----

/// Why the slot record cannot be used, in plain words with the next step (OV170-235).
#[derive(Debug)]
pub(super) struct RecordProblem {
    pub(super) kind: RecordProblemKind,
    pub(super) reason: String,
    pub(super) next: String,
    /// The same two texts in Korean.
    korean: (String, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecordProblemKind {
    /// There is no place for the record, or it cannot be opened.
    Unavailable,
    /// Another command held the record lock the whole time.
    Locked,
}

impl RecordProblem {
    /// The reason and the next step, in the saved language.
    pub(super) fn words(self, korean: bool) -> (String, String) {
        either(korean, self.korean, (self.reason, self.next))
    }

    fn unavailable(reason: String, next: String, korean: (String, String)) -> Self {
        Self {
            kind: RecordProblemKind::Unavailable,
            reason,
            next,
            korean,
        }
    }
}

impl Checkout {
    /// Whether the main checkout is the Hive source repository (`hive-source.json`).
    pub(super) fn is_source(&self) -> bool {
        std::fs::symlink_metadata(hive_core::source_marker_path(&self.main))
            .is_ok_and(|metadata| metadata.is_file())
    }

    /// The record folder relative to the main checkout, as results name it.
    pub(super) fn ledger(&self) -> &'static str {
        if self.is_source() {
            SOURCE_LEDGER_DIRECTORY
        } else {
            SLOT_LEDGER_DIRECTORY
        }
    }
}

/// Open the record folder in the main checkout: `.hive/runtime/orchestrator/` in a Hive
/// project, `.agents/work/orchestrator/record/` in the Hive source repository, which never
/// gets a `.hive` folder (OV170-235).
pub(super) fn open_record(checkout: &Checkout) -> Result<Dir, RecordProblem> {
    if checkout.is_source() {
        return open_source_record(checkout);
    }
    let main = checkout.main.display();
    ensure_consumer_target(&checkout.main).map_err(|error| {
        RecordProblem::unavailable(
            format!("the slot record's folder could not be checked safely: {error}"),
            "run the command again on the repository's real folder path, with no linked folder in it".to_owned(),
            (
                format!("자리 기록 폴더가 안전한지 확인하지 못함: {error}"),
                "링크된 폴더가 끼지 않은 저장소의 실제 경로로 명령을 다시 실행하기".to_owned(),
            ),
        )
    })?;
    let root = hive_core::dir_open::open_ambient_dir(&checkout.main, ambient_authority()).map_err(|error| {
        RecordProblem::unavailable(
            format!("the main checkout {main} could not be opened: {error}"),
            "check that the main checkout folder exists and can be read, then run the command again".to_owned(),
            (
                format!("주 저장소 폴더를 열지 못함({main}): {error}"),
                "주 저장소 폴더가 있고 읽을 수 있는지 확인한 뒤 명령을 다시 실행하기".to_owned(),
            ),
        )
    })?;
    match root.symlink_metadata(".hive") {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        _ => {
            return Err(RecordProblem::unavailable(
                format!(
                    "{main} is not a Hive project: the shared slot record lives in its .hive folder, and it has none"
                ),
                format!(
                    "set the repository up as a Hive project with `hive setup --scope project --target {main}`, or work as a single agent without workers"
                ),
                (
                    format!("Hive 프로젝트가 아닌 폴더: {main}. 함께 쓰는 자리 기록은 .hive 폴더에 두는데 이 폴더에는 없음"),
                    format!("`hive setup --scope project --target {main}` 명령으로 Hive 프로젝트로 설정하거나, 작업자 없이 혼자 작업하기"),
                ),
            ))
        }
    }
    let unusable = |error: String| {
        RecordProblem::unavailable(
            format!("the slot record folder {SLOT_LEDGER_DIRECTORY} could not be opened: {error}"),
            format!("make sure {SLOT_LEDGER_DIRECTORY} in {main} is an ordinary folder you can write to, then run the command again"),
            (
                format!("자리 기록 폴더({SLOT_LEDGER_DIRECTORY})를 열지 못함: {error}"),
                format!("자리 기록 폴더({main}의 {SLOT_LEDGER_DIRECTORY})가 쓸 수 있는 일반 폴더인지 확인한 뒤 명령을 다시 실행하기"),
            ),
        )
    };
    let hive = root
        .open_dir(".hive")
        .map_err(|error| unusable(error.to_string()))?;
    let runtime = open_or_create_directory(&hive, "runtime").map_err(unusable)?;
    open_or_create_directory(&runtime, "orchestrator").map_err(unusable)
}

fn open_source_record(checkout: &Checkout) -> Result<Dir, RecordProblem> {
    let main = checkout.main.display();
    let unusable = |error: String| {
        RecordProblem::unavailable(
            format!(
                "the Hive source repository keeps the slot record in {SOURCE_LEDGER_DIRECTORY}, which could not be opened: {error}"
            ),
            format!(
                "make sure .agents/work in {main} is an ordinary folder you can write to (not a link or a file), then run the command again"
            ),
            (
                format!("Hive 소스 저장소의 자리 기록 폴더({SOURCE_LEDGER_DIRECTORY})를 열지 못함: {error}"),
                format!("{main}의 .agents/work가 링크나 파일이 아닌, 쓸 수 있는 일반 폴더인지 확인한 뒤 명령을 다시 실행하기"),
            ),
        )
    };
    let mut dir = hive_core::dir_open::open_ambient_dir(&checkout.main, ambient_authority())
        .map_err(|error| unusable(error.to_string()))?;
    for name in SOURCE_LEDGER_DIRECTORY.split('/') {
        dir = open_or_create_directory(&dir, name).map_err(unusable)?;
    }
    Ok(dir)
}

pub(super) fn lock(record: &Dir) -> Result<Lock<'_>, RecordProblem> {
    // Another command may hold the lock, be writing it or have just removed it; each of those
    // reads as an error for a moment, so every lock error is retried for a few seconds.
    let mut last = String::new();
    for _ in 0..LOCK_ATTEMPTS {
        match acquire_named_lock(record, LOCK_FILE) {
            Ok(lock) => return Ok(lock),
            Err(error) => {
                last = error;
                std::thread::sleep(LOCK_PAUSE);
            }
        }
    }
    Err(RecordProblem {
        kind: RecordProblemKind::Locked,
        reason: format!(
            "another Hive command kept the slot record locked for 10 seconds, so nothing changed: {last}"
        ),
        next: "wait a moment and run the command again; if it keeps happening, look for a stuck `hive session slot` or `hive overclock` command and end it".to_owned(),
        korean: (
            format!("다른 Hive 명령이 자리 기록을 10초 동안 잠가 두어 아무것도 바꾸지 않음: {last}"),
            "잠시 뒤 명령을 다시 실행하기. 계속되면 멈춰 있는 `hive session slot`이나 `hive overclock` 명령을 찾아 끝내기".to_owned(),
        ),
    })
}

pub(super) fn read_bounded(dir: &Dir, name: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let file = match dir.open_with(name, &options) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot open slot record {name}: {error}")),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read slot record {name}: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("slot record {name} exceeds its byte limit"));
    }
    Ok(Some(bytes))
}

pub(super) fn read_json<T: DeserializeOwned>(dir: &Dir, name: &str) -> Result<Option<T>, String> {
    read_bounded(dir, name, MAX_RECORD_BYTES)?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|error| format!("slot record {name} is damaged: {error}"))
        })
        .transpose()
}

pub(super) fn render<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("cannot serialize slot record: {error}"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(super) fn create_file(dir: &Dir, name: &str, bytes: &[u8]) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    let mut file = dir
        .open_with(name, &options)
        .map_err(|error| format!("cannot create slot record {name}: {error}"))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot write slot record {name}: {error}"))
}

/// Write `name` whole: a new file beside it, then a rename over it.
pub(super) fn replace_json<T: Serialize>(dir: &Dir, name: &str, value: &T) -> Result<(), String> {
    let bytes = render(value)?;
    let staged = format!(".{name}.{}.tmp", std::process::id());
    let _ = dir.remove_file(&staged);
    create_file(dir, &staged, &bytes)?;
    dir.rename(&staged, dir, name).map_err(|error| {
        let _ = dir.remove_file(&staged);
        format!("cannot replace slot record {name}: {error}")
    })
}

/// Add whole lines to `name` among the finished records, creating the file when missing.
fn append_done(done: &Dir, name: &str, lines: &str) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.append(true).follow(FollowSymlinks::No);
    let mut file = open_shared_file(done, Path::new(name), &options)
        .map_err(|error| format!("cannot open {DONE}/{name}: {error}"))?;
    file.write_all(lines.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot write {DONE}/{name}: {error}"))
}

fn folder_age(dir: &Dir, name: &str, now: u64) -> u64 {
    dir.symlink_metadata(name)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| {
            modified
                .into_std()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
        })
        .map_or(0, |modified| now.saturating_sub(modified.as_secs()))
}

pub(super) fn names(dir: &Dir) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in dir
        .entries()
        .map_err(|error| format!("cannot list the slot record: {error}"))?
    {
        let entry = entry.map_err(|error| format!("cannot list the slot record: {error}"))?;
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// The record folders, opened once per command under the lock.
pub(super) struct Record<'a> {
    pub(super) checkout: &'a Checkout,
    /// The record folder itself, which also holds the overclock switch (OV170-197).
    pub(super) root: &'a Dir,
    pub(super) generations: Dir,
    pub(super) slots: Dir,
    pub(super) done: Dir,
    /// Per-session context records (OV170-180), when the folder exists. Display only.
    context: Option<Dir>,
    pub(super) now: u64,
    /// The `auto` reading a claim's usage check made, for the Discord dashboard (OV170-169).
    auto: std::cell::RefCell<Option<crate::discord::dashboard::AutoSnapshot>>,
}

/// The current generation: the largest folder, with its owner when the record is complete.
pub(super) struct Current {
    pub(super) generation: u32,
    pub(super) owner: Option<OwnerRecord>,
    unowned_age: u64,
}

pub(super) struct SlotEntry {
    slot: u8,
    task: Result<Option<SlotTask>, String>,
    age: u64,
}

pub(super) enum TaskRecord {
    Reserved(Box<SlotTask>),
    Done(Box<DoneRecord>),
    Trimmed(TrimmedRecord),
    Unknown,
}

impl Record<'_> {
    fn generation_numbers(&self) -> Result<Vec<u32>, String> {
        Ok(names(&self.generations)?
            .iter()
            .filter_map(|name| parse_generation_folder(name))
            .collect())
    }

    pub(super) fn current(&self) -> Result<Option<Current>, String> {
        let Some(generation) = self.generation_numbers()?.into_iter().max() else {
            return Ok(None);
        };
        let folder = generation_folder(generation);
        let owner = match self.generations.open_dir(&folder) {
            Ok(dir) => read_json::<OwnerRecord>(&dir, OWNER_FILE)?,
            Err(error) => return Err(format!("cannot open generation {folder}: {error}")),
        };
        if owner
            .as_ref()
            .is_some_and(|owner| owner.generation != generation || owner.schema_version != 1)
        {
            return Err(format!("generation {folder} names another generation"));
        }
        Ok(Some(Current {
            generation,
            owner,
            unowned_age: folder_age(&self.generations, &folder, self.now),
        }))
    }

    pub(super) fn slot_entries(&self) -> Result<Vec<SlotEntry>, String> {
        let mut entries = Vec::new();
        for name in names(&self.slots)? {
            let Some(slot) = parse_slot_folder(&name) else {
                continue;
            };
            let task = self
                .slots
                .open_dir(&name)
                .map_err(|error| format!("cannot open {name}: {error}"))
                .and_then(|dir| read_json::<SlotTask>(&dir, TASK_FILE));
            let task = task.and_then(|task| match task {
                Some(task) if task.slot != slot || task.schema_version != 1 => {
                    Err(format!("{name}/{TASK_FILE} names another slot"))
                }
                other => Ok(other),
            });
            entries.push(SlotEntry {
                slot,
                task,
                age: folder_age(&self.slots, &name, self.now),
            });
        }
        entries.sort_by_key(|entry| entry.slot);
        Ok(entries)
    }

    fn done_records(&self) -> Result<Vec<(String, DoneRecord)>, String> {
        let mut records = Vec::new();
        for name in names(&self.done)? {
            if name == INDEX_FILE
                || name.starts_with('.')
                || !Path::new(&name)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            if let Some(record) = read_json::<DoneRecord>(&self.done, &name)? {
                records.push((name, record));
            }
        }
        Ok(records)
    }

    fn trimmed(&self) -> Result<Vec<TrimmedRecord>, String> {
        let Some(bytes) = read_bounded(&self.done, INDEX_FILE, MAX_INDEX_BYTES)? else {
            return Ok(Vec::new());
        };
        let text =
            String::from_utf8(bytes).map_err(|_| format!("{DONE}/{INDEX_FILE} is not UTF-8"))?;
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str::<TrimmedRecord>(line)
                    .map_err(|error| format!("{DONE}/{INDEX_FILE} is damaged: {error}"))
            })
            .collect()
    }

    pub(super) fn find_task(&self, task_id: &str) -> Result<TaskRecord, String> {
        for entry in self.slot_entries()? {
            if let Ok(Some(task)) = entry.task {
                if task.task_id == task_id {
                    return Ok(TaskRecord::Reserved(Box::new(task)));
                }
            }
        }
        if let Some(record) = read_json::<DoneRecord>(&self.done, &done_file_name(task_id))? {
            if record.task_id == task_id {
                return Ok(TaskRecord::Done(Box::new(record)));
            }
        }
        Ok(self
            .trimmed()?
            .into_iter()
            .rev()
            .find(|record| record.task_id == task_id)
            .map_or(TaskRecord::Unknown, TaskRecord::Trimmed))
    }

    /// Write a finished record, then shrink the oldest past one hundred into the index. The
    /// index line is written before its full record is removed, so nothing is lost.
    fn finish(&self, record: &DoneRecord) -> Result<Vec<String>, String> {
        let name = done_file_name(&record.task_id);
        replace_json(&self.done, &name, record)?;
        let mut changed = vec![format!("{}/{DONE}/{name}", self.checkout.ledger())];
        let records = self.done_records()?;
        let trim = records_to_trim(
            &records
                .iter()
                .map(|(_, record)| record.clone())
                .collect::<Vec<_>>(),
        );
        if trim.is_empty() {
            return Ok(changed);
        }
        let mut lines = String::new();
        for index in &trim {
            lines.push_str(
                &serde_json::to_string(&TrimmedRecord::from(&records[*index].1))
                    .map_err(|error| format!("cannot serialize the index line: {error}"))?,
            );
            lines.push('\n');
        }
        append_done(&self.done, INDEX_FILE, &lines)?;
        changed.push(format!("{}/{DONE}/{INDEX_FILE}", self.checkout.ledger()));
        for index in trim {
            self.done
                .remove_file(&records[index].0)
                .map_err(|error| format!("cannot shrink a finished record: {error}"))?;
        }
        Ok(changed)
    }

    fn remove_slot(&self, slot: u8) -> Result<String, String> {
        let folder = slot_folder(slot);
        if let Ok(dir) = self.slots.open_dir(&folder) {
            for name in names(&dir)? {
                dir.remove_file(&name)
                    .map_err(|error| format!("cannot clear {folder}/{name}: {error}"))?;
            }
        }
        self.slots
            .remove_dir(&folder)
            .map_err(|error| format!("cannot release {folder}: {error}"))?;
        Ok(format!("{}/{SLOTS}/{folder}", self.checkout.ledger()))
    }
}

// ---- Results ----

fn result(
    action: Action,
    code: &'static str,
    message: String,
    changed_paths: Vec<String>,
    next_action: Option<String>,
    data: Value,
) -> SessionResult {
    SessionResult {
        schema_version: 1,
        action: action.result_name(),
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths,
        evidence: Vec::new(),
        next_action,
        data: Some(data),
    }
}

fn refused(action: Action, code: &'static str, message: String, next: &str) -> SessionResult {
    SessionResult {
        schema_version: 1,
        action: action.result_name(),
        status: "blocked",
        exit_code: 3,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(next.to_owned()),
        data: Some(json!({"changed": false, "started": false})),
    }
}

/// A record that cannot be used: its own code, the reason and the next step (OV170-235).
fn record_refusal(action: Action, problem: RecordProblem, korean: bool) -> SessionResult {
    let code = match problem.kind {
        RecordProblemKind::Unavailable => "hive.slot-record-unavailable",
        RecordProblemKind::Locked => "hive.slot-record-locked",
    };
    let (reason, next) = problem.words(korean);
    refused(action, code, reason, &next)
}

fn failure(
    action: Action,
    code: &'static str,
    status: &'static str,
    exit_code: u8,
    message: String,
    korean: bool,
) -> SessionResult {
    SessionResult {
        schema_version: 1,
        action: action.result_name(),
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(
            either(
                korean,
                "작업자를 시작하지 않기. 바뀐 것은 없음. 위에 나온 문제(손상된 기록 파일, 없는 폴더, 잘못된 옵션)를 고친 뒤 `hive session slot status` 명령으로 확인하기",
                "start no worker; nothing changed. Fix the problem the message names (a damaged record file, a missing folder or a wrong option), then check `hive session slot status`",
            )
            .to_owned(),
        ),
        data: None,
    }
}

fn single_agent(korean: bool) -> &'static str {
    either(
        korean,
        "작업자를 시작하지 말고 혼자 작업하기. 지휘는 이전 지휘 세션이 끝난 것을 AI 도구의 세션 목록에서 확인했거나, 사용자가 지휘를 이 세션으로 옮기고 이전 세션도 지휘를 멈췄다고 확인한 뒤에만 넘겨받기",
        "work as a single agent and start no worker; take over only after the host session list shows the owner ended, or the user moved command here and the owner confirmed it stopped commanding",
    )
}

fn stop_worker(korean: bool) -> &'static str {
    either(
        korean,
        "수정하지 말고 멈춘 뒤 보고하기. 이 예약은 지난 지휘 세대의 것이거나 이미 반환됨",
        "stop without editing and report: this reservation belongs to an older generation or was released",
    )
}

// ---- Commands ----

impl<'a> Record<'a> {
    /// The record folders under `root`, which the caller has locked.
    pub(super) fn open(checkout: &'a Checkout, root: &'a Dir, now: u64) -> Result<Self, String> {
        Ok(Record {
            checkout,
            root,
            generations: open_or_create_directory(root, GENERATIONS)?,
            slots: open_or_create_directory(root, SLOTS)?,
            done: open_or_create_directory(root, DONE)?,
            context: context::open_folder(root),
            now,
            auto: std::cell::RefCell::new(None),
        })
    }
}

fn execute(action: Action, arguments: &Arguments, now: u64) -> Result<SessionResult, String> {
    // The watch takes the record lock once per pass, never while it waits.
    if action == Action::Watch {
        return watch::run(arguments);
    }
    let checkout = resolve_checkout(&arguments.target)?;
    let root = match open_record(&checkout) {
        Ok(root) => root,
        Err(problem) => return Ok(record_refusal(action, problem, arguments.korean())),
    };
    let _lock = match lock(&root) {
        Ok(lock) => lock,
        Err(problem) => return Ok(record_refusal(action, problem, arguments.korean())),
    };
    let record = Record::open(&checkout, &root, now)?;
    let mut answer = act(&record, action, arguments)?;
    super::overclock::after_slot_command(
        &record,
        action == Action::Status,
        arguments.user_root.as_deref(),
        command_generation(action, arguments),
        &mut answer,
    );
    dashboard::after_slot_command(&record, action, arguments, &mut answer);
    Ok(answer)
}

/// The generation a slot command acts for, which renews overclock's lease (OV170-197).
fn command_generation(action: Action, arguments: &Arguments) -> Option<u32> {
    match action {
        Action::Status | Action::Takeover | Action::Watch => None,
        Action::Claim | Action::Release | Action::Permit if arguments.ticket.is_none() => {
            arguments.generation
        }
        _ => arguments
            .ticket
            .as_deref()
            .and_then(Ticket::parse)
            .map(|ticket| ticket.generation),
    }
}

fn act(
    record: &Record<'_>,
    action: Action,
    arguments: &Arguments,
) -> Result<SessionResult, String> {
    match action {
        Action::Status => status(record, arguments),
        Action::Takeover => takeover(record, arguments),
        Action::Claim => claim(record, arguments),
        Action::ConfirmLaunch | Action::Verify | Action::Update => {
            with_ticket(record, action, arguments)
        }
        Action::Release if arguments.task.is_some() => release_as_owner(record, arguments),
        Action::Release if arguments.slot.is_some() => release_orphan(record, arguments),
        Action::Release => with_ticket(record, action, arguments),
        Action::Permit => permit::grant(record, arguments),
        Action::Watch => Err("the watch runs without the record lock".to_owned()),
    }
}

fn owner_json(owner: &OwnerRecord) -> Value {
    json!({
        "host": owner.host,
        "session_id": owner.session_id,
        "started_at_unix_seconds": owner.started_at_unix_seconds,
        "reason": owner.reason,
    })
}

fn slot_json(entry: &SlotEntry, current: u32, now: u64, contexts: Option<&Dir>) -> Value {
    match &entry.task {
        Ok(task) => {
            let recovery = classify_slot(task.as_ref(), entry.age, current, now);
            let mut value = task.as_ref().map_or_else(
                || json!({}),
                |task| {
                    json!({
                        "task_id": task.task_id,
                        "generation": task.generation,
                        "state": task.state.as_str(),
                        "attempt": task.attempt,
                        "worker": task.worker,
                        "branch": task.branch,
                        "worktree": task.worktree,
                        "model": task.model,
                        "size": task.size.map(TaskSize::as_str),
                        "difficulty": task.difficulty,
                        "pull_request": task.pull_request,
                        "context": context::slot_context(contexts, task.worker.as_deref()),
                    })
                },
            );
            value["slot"] = json!(entry.slot);
            value["recovery"] = json!(recovery.as_str());
            value
        }
        Err(error) => json!({"slot": entry.slot, "recovery": "damaged", "error": error}),
    }
}

#[allow(clippy::too_many_lines)]
fn status(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let korean = arguments.korean();
    let current = record.current()?;
    let (generation, generation_state, owner) = match &current {
        None => (0, "none", Value::Null),
        Some(Current {
            generation,
            owner: Some(owner),
            ..
        }) => (*generation, "owned", owner_json(owner)),
        Some(Current {
            generation,
            unowned_age,
            ..
        }) => (
            *generation,
            match classify_unowned(*unowned_age) {
                UnownedGeneration::Initializing => "initializing",
                UnownedGeneration::Abandoned => "abandoned",
            },
            Value::Null,
        ),
    };
    let slots: Vec<Value> = record
        .slot_entries()?
        .iter()
        .map(|entry| slot_json(entry, generation, record.now, record.context.as_ref()))
        .collect();
    let limit = worker_limit(record.checkout, arguments.user_root.as_deref())?;
    let capacity = record.checkout.capacity(&limit);
    let unticketed = start::unticketed_starts(
        record.root,
        current.as_ref().and_then(|current| current.owner.as_ref()),
    );
    let mut data = json!({
        "ledger": record.checkout.ledger(),
        "shared_from_main_checkout": record.checkout.main != record.checkout.target,
        "git": record.checkout.git_common.is_some(),
        "capacity": capacity,
        "worker_limit": limit.json(),
        "occupied": slots.len(),
        "generation": generation,
        "generation_state": generation_state,
        "owner": owner,
        "slots": slots,
        "done_full_records": record.done_records()?.len(),
        "done_trimmed_records": record.trimmed()?.len(),
        "unticketed_starts": unticketed,
    });
    let occupied = &data["occupied"];
    let mut message = if korean {
        let state = match generation_state {
            "none" => "지휘 세션 없음",
            "owned" => "지휘 중",
            "initializing" => "시작하는 중",
            _ => "시작하다 중단됨",
        };
        format!("지휘 {generation}세대({state}). 자리 {capacity}개 중 {occupied}개 사용 중")
    } else {
        format!("generation {generation} ({generation_state}); {occupied} of {capacity} slots held")
    };
    // Only a record that ever held a permit shows them (OV170-343).
    let permits = permit::listed(record.root, generation, record.now);
    if !permits.is_empty() {
        if permits.iter().any(|permit| permit["state"] == "open") {
            message.push_str(either(
                korean,
                ". 아직 쓰지 않은 1등급 검토 허가 1건 있음",
                "; one tier 1 review permit is open",
            ));
        }
        data["review_permits"] = json!(permits);
    }
    if let Some(task_id) = &arguments.task {
        let (state, late, outcome) = match record.find_task(task_id)? {
            TaskRecord::Reserved(task) => ("reserved", false, Some(task.state.as_str())),
            TaskRecord::Done(done) => ("done", true, Some(done.outcome.as_str())),
            TaskRecord::Trimmed(line) => ("trimmed", true, Some(line.outcome.as_str())),
            TaskRecord::Unknown => ("unknown", false, None),
        };
        data["task"] = json!({
            "task_id": task_id,
            "record": state,
            "outcome": outcome,
            "late_notice": if late { "ignore" } else { "check" },
        });
        if outcome == Some(Outcome::NeverStarted.as_str()) {
            message = either(
                korean,
                format!("{task_id} 작업은 실행하지 않은 채 반환됨. --retry 없이 다시 예약할 수 있음"),
                format!("task {task_id} was returned without running; it can be claimed again without --retry"),
            );
        } else if late {
            message = either(
                korean,
                format!("{task_id} 작업은 이미 끝남. 늦게 온 알림은 도구를 더 호출하지 말고 무시하기"),
                format!("task {task_id} already finished; ignore any late notice for it without another tool call"),
            );
        }
    }
    Ok(result(
        Action::Status,
        "hive.slot-status",
        message,
        Vec::new(),
        None,
        data,
    ))
}

#[allow(clippy::too_many_lines)]
fn takeover(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let host = arguments.host.as_deref().unwrap_or_default();
    let session_id = arguments.session_id.as_deref().unwrap_or_default();
    let process_id = arguments.process_id.unwrap_or_default();
    let seen = arguments.generation.unwrap_or_default();
    let korean = arguments.korean();
    // Read before anything changes, so an unreadable setting leaves the record as it was.
    let limit = worker_limit(record.checkout, arguments.user_root.as_deref())?;
    let current = record.current()?;
    let latest = current.as_ref().map_or(0, |current| current.generation);
    if seen != latest {
        return Ok(refused(
            Action::Takeover,
            "hive.slot-generation-changed",
            either(
                korean,
                format!("지금은 {seen}세대가 아닌 {latest}세대. 다른 세션이 먼저 지휘를 넘겨받음"),
                format!("the record is at generation {latest}, not {seen}; another session took over first"),
            ),
            single_agent(korean),
        ));
    }
    let mut abandoned = Vec::new();
    let (reason, previous) = match &current {
        None => ("first-start", None),
        Some(current) => match &current.owner {
            None => match classify_unowned(current.unowned_age) {
                UnownedGeneration::Initializing => {
                    return Ok(refused(
                        Action::Takeover,
                        "hive.slot-generation-initializing",
                        either(
                            korean,
                            format!("다른 세션이 {latest}세대를 시작하는 중이며 아직 끝나지 않음"),
                            format!("generation {latest} is being started by another session; it is not complete yet"),
                        ),
                        single_agent(korean),
                    ))
                }
                UnownedGeneration::Abandoned => {
                    abandoned.push(latest);
                    ("after-abandoned-initialization", Some(latest))
                }
            },
            Some(owner) if owner.host == host && owner.session_id == session_id => {
                ("same-session", Some(latest))
            }
            Some(owner) => {
                if process_liveness(owner.process_id) == Liveness::Dead {
                    ("owner-process-ended", Some(latest))
                } else if arguments.previous_owner_ended {
                    ("owner-ended-confirmed", Some(latest))
                } else {
                    return Ok(refused(
                        Action::Takeover,
                        "hive.slot-generation-owned",
                        either(
                            korean,
                            format!(
                                "{latest}세대는 {} 세션 {}의 것이고, 그 세션이 아직 실행 중일 수 있음",
                                owner.host, owner.session_id
                            ),
                            format!(
                                "generation {latest} belongs to {} session {}, which may still run",
                                owner.host, owner.session_id
                            ),
                        ),
                        single_agent(korean),
                    ));
                }
            }
        },
    };
    let next = latest
        .checked_add(1)
        .ok_or_else(|| "the generation number is exhausted".to_owned())?;
    let folder = generation_folder(next);
    match record.generations.create_dir(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Ok(refused(
                Action::Takeover,
                "hive.slot-generation-changed",
                either(
                    korean,
                    format!("같은 순간에 다른 세션이 {next}세대를 만듦"),
                    format!("generation {next} was created by another session at the same moment"),
                ),
                single_agent(korean),
            ))
        }
        Err(error) => return Err(format!("cannot create generation {folder}: {error}")),
    }
    let mut changed = vec![format!(
        "{}/{GENERATIONS}/{folder}",
        record.checkout.ledger()
    )];
    // Carry every reservation over with a new ticket, so the old tickets change nothing.
    let mut tickets = Vec::new();
    let mut transferred = Vec::new();
    for entry in record.slot_entries()? {
        let Ok(Some(mut task)) = entry.task else {
            continue;
        };
        let ticket = new_ticket(next, entry.slot)?;
        task.transferred_from_generation = Some(task.generation);
        task.generation = next;
        task.ticket_digest = ticket_digest(&ticket);
        task.updated_at_unix_seconds = record.now;
        let folder = slot_folder(entry.slot);
        let dir = record
            .slots
            .open_dir(&folder)
            .map_err(|error| format!("cannot open {folder}: {error}"))?;
        replace_json(&dir, TASK_FILE, &task)?;
        changed.push(format!(
            "{}/{SLOTS}/{folder}/{TASK_FILE}",
            record.checkout.ledger()
        ));
        transferred.push(entry.slot);
        tickets.push(json!({
            "slot": entry.slot,
            "task_id": task.task_id,
            "state": task.state.as_str(),
            "ticket": ticket,
            "worktree": task.worktree,
            "transferred_from_generation": task.transferred_from_generation,
        }));
    }
    let owner = OwnerRecord {
        schema_version: 1,
        generation: next,
        host: host.to_owned(),
        session_id: session_id.to_owned(),
        process_id,
        started_at_unix_seconds: record.now,
        reason: reason.to_owned(),
        previous_generation: previous,
        abandoned_generations: abandoned,
        transferred_slots: transferred,
    };
    let dir = record
        .generations
        .open_dir(&folder)
        .map_err(|error| format!("cannot open generation {folder}: {error}"))?;
    create_file(&dir, OWNER_FILE, &render(&owner)?)?;
    changed.push(format!(
        "{}/{GENERATIONS}/{folder}/{OWNER_FILE}",
        record.checkout.ledger()
    ));
    // The same session keeps its overclock: the orchestrator did not change (OV170-317).
    if owner.reason == "same-session" {
        changed.extend(super::overclock::carry_to_generation(record, latest, next)?);
    }
    let next_action = (!tickets.is_empty()).then(|| {
        either(
            korean,
            "이어받은 작업 폴더를 지우기 전에 세션 기록에 \"transferred from <session> gen N\"으로 적고, 자리마다 AI 도구의 세션 목록, `git worktree list`, 브랜치, PR과 맞춰 보기",
            "record the carried-over worktrees as \"transferred from <session> gen N\" in your session record before removing any, then reconcile each slot with host sessions, `git worktree list`, branches and pull requests",
        )
        .to_owned()
    });
    // Said here because a rule that lives only in the Skill text was forgotten (OV170-386).
    let title = title::step(host, crate::usage_control::in_claude_desktop_app(), korean);
    Ok(result(
        Action::Takeover,
        "hive.slot-generation-taken",
        if korean {
            let why = match reason {
                "first-start" => "첫 시작",
                "after-abandoned-initialization" => "시작하다 중단된 세대의 다음",
                "same-session" => "같은 세션",
                "owner-process-ended" => "이전 지휘 세션의 프로세스가 끝남",
                _ => "이전 지휘 세션이 끝난 것을 확인함",
            };
            format!("이 세션이 지휘 {next}세대를 맡음({why})")
        } else {
            format!("this session owns generation {next} ({reason})")
        },
        changed,
        title.before(next_action),
        json!({
            "generation": next,
            "previous_generation": previous,
            "reason": reason,
            "abandoned_generations": owner.abandoned_generations,
            "tickets": tickets,
            "capacity": record.checkout.capacity(&limit),
            "worker_limit": limit.json(),
            "session_title": title.json(),
        }),
    ))
}

/// 32 random hex digits.
fn nonce() -> Result<String, String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|error| format!("cannot draw a ticket: {error}"))?;
    Ok(nonce
        .iter()
        .fold(String::with_capacity(32), |mut text, byte| {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
            text
        }))
}

fn new_ticket(generation: u32, slot: u8) -> Result<String, String> {
    Ok(Ticket {
        generation,
        slot,
        nonce: nonce()?,
    }
    .render())
}

/// The caller owns the current generation it names; `Err` is the refusal.
fn check_owner(
    record: &Record<'_>,
    action: Action,
    arguments: &Arguments,
) -> Result<Result<u32, SessionResult>, String> {
    let korean = arguments.korean();
    let named = arguments.generation.unwrap_or_default();
    let Some(current) = record.current()? else {
        return Ok(Err(refused(
            action,
            "hive.slot-generation-missing",
            either(
                korean,
                "지휘 세대가 아직 없음. 먼저 `hive session slot takeover --generation 0` 실행하기",
                "no orchestrator generation exists; run `hive session slot takeover --generation 0` first",
            )
            .to_owned(),
            either(
                korean,
                "예약하기 전에 지휘 1세대를 맡기",
                "take over generation 1 before reserving",
            ),
        )));
    };
    if current.generation != named {
        return Ok(Err(refused(
            action,
            "hive.slot-generation-stale",
            either(
                korean,
                format!(
                    "{named}세대는 지난 지휘 세대임(지금은 {}세대). 이 지휘 세션은 멈춤",
                    current.generation
                ),
                format!(
                    "generation {named} is no longer current (now {}); this orchestrator stops",
                    current.generation
                ),
            ),
            either(
                korean,
                "지휘를 바로 멈추고 작업자를 시작하지 않기. 이제 다른 세션이 기록을 맡음",
                "stop orchestrating at once and start no worker; another session owns the record",
            ),
        )));
    }
    match &current.owner {
        Some(owner)
            if Some(owner.host.as_str()) == arguments.host.as_deref()
                && Some(owner.session_id.as_str()) == arguments.session_id.as_deref() =>
        {
            Ok(Ok(current.generation))
        }
        _ => Ok(Err(refused(
            action,
            "hive.slot-not-owner",
            either(
                korean,
                format!("{named}세대는 다른 세션의 것이거나 시작이 끝나지 않음"),
                format!("generation {named} belongs to another session or is not complete"),
            ),
            single_agent(korean),
        ))),
    }
}

#[allow(clippy::too_many_lines)]
fn claim(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let generation = match check_owner(record, Action::Claim, arguments)? {
        Ok(generation) => generation,
        Err(refusal) => return Ok(refusal),
    };
    let task_id = arguments.task.as_deref().unwrap_or_default();
    let korean = arguments.korean();
    let approval = approval::read(record.root, task_id);
    let choice = ModelChoice {
        action: Action::Claim,
        task_id,
        approval: approval.as_ref(),
        target: &arguments.target,
        user_root: arguments.user_root.as_deref(),
        host: arguments.host.as_deref().unwrap_or_default(),
        session_id: arguments.session_id.as_deref().unwrap_or_default(),
        model: arguments.model.as_deref().unwrap_or_default(),
        difficulty: arguments.difficulty.as_deref(),
        now: record.now,
        korean,
    };
    // Checked before anything is reserved or spent. Only a review permit lets a tier 1 model
    // through, and the claim spends it together with the reservation (OV170-343).
    let mut review = None;
    if let Some(refusal) = choice.top_tier() {
        let Some(presented) = permit::presented(arguments) else {
            return Ok(refusal);
        };
        match permit::check(record.root, &presented, generation, record.now) {
            Ok(permit) => review = Some(permit),
            Err(problem) => {
                return Ok(permit::refused_answer(Action::Claim, &problem, korean));
            }
        }
    }
    let attempt = match record.find_task(task_id)? {
        TaskRecord::Reserved(_) => {
            return Ok(refused(
                Action::Claim,
                "hive.slot-task-reserved",
                either(
                    korean,
                    format!("{task_id} 작업은 이미 자리를 예약함"),
                    format!("task {task_id} already holds a slot"),
                ),
                either(
                    korean,
                    "다시 시작하지 말고 `hive session slot status` 명령으로 자리 확인하기. 예약표를 잃어버렸고 실행 중인 작업자가 없으면, 지휘 세션이 자기 옵션과 함께 `release --slot <n> --task <id> --outcome <o> --worker-ended` 명령으로 반환한 뒤 다시 예약하기",
                    "do not start it again; check its slot with `hive session slot status`. If its ticket is lost and no worker of it runs, the owner releases it with `release --slot <n> --task <id> --outcome <o> --worker-ended` and its owner options, then claims again",
                ),
            ))
        }
        TaskRecord::Done(done) if arguments.retry && done.outcome == Outcome::Failed => {
            if done.attempt >= MAX_ATTEMPTS {
                return Ok(refused(
                    Action::Claim,
                    "hive.slot-retry-exhausted",
                    either(
                        korean,
                        format!("{task_id} 작업은 이미 {}번 실행함. 막힌 작업으로 기록하기", done.attempt),
                        format!(
                            "task {task_id} already ran {} times; record it as blocked",
                            done.attempt
                        ),
                    ),
                    either(
                        korean,
                        "아무것도 시작하지 말고, 막힌 작업으로 기록한 뒤 보고하기",
                        "start nothing; record the task as blocked and report it",
                    ),
                ));
            }
            done.attempt + 1
        }
        // A reservation returned as `never-started` ran nothing, so it uses up no run.
        TaskRecord::Done(done) if done.outcome == Outcome::NeverStarted => done.attempt,
        // The short index line keeps no run count, so this one starts from the first run.
        TaskRecord::Trimmed(line) if line.outcome == Outcome::NeverStarted => 1,
        TaskRecord::Done(_) | TaskRecord::Trimmed(_) => {
            return Ok(refused(
                Action::Claim,
                "hive.slot-task-done",
                either(
                    korean,
                    format!("{task_id} 작업은 이미 끝나 다시 실행하지 않음"),
                    format!("task {task_id} already finished; it never runs again"),
                ),
                either(
                    korean,
                    "늦게 온 알림은 도구를 더 호출하지 말고 무시하기",
                    "ignore any late notice for it without another tool call",
                ),
            ))
        }
        TaskRecord::Unknown if arguments.retry => {
            return Ok(refused(
                Action::Claim,
                "hive.slot-retry-without-failure",
                either(
                    korean,
                    format!("{task_id} 작업은 실패한 실행이 없어 재시도할 수 없음"),
                    format!("task {task_id} has no failed run to retry"),
                ),
                either(korean, "--retry 없이 예약하기", "claim it without --retry"),
            ))
        }
        TaskRecord::Unknown => 1,
    };
    // The setting is read under the record lock, so every claim uses the value saved now.
    let limit = worker_limit(record.checkout, arguments.user_root.as_deref())?;
    let setting_capacity = record.checkout.capacity(&limit);
    let entries = record.slot_entries()?;
    let occupied = u8::try_from(entries.len()).unwrap_or(u8::MAX);
    // OV170-197: the overclock switch is read again before every claim. A time limit, lease,
    // generation or finished task that ended it is recorded now; the disk floor and the usage
    // monitor are judged by the automatic check below and end it there.
    let evaluation = super::overclock::evaluate(record, &super::overclock::Checks::default())?;
    let switch = evaluation.on;
    let ended = evaluation.ended;
    let with_end = |mut answer: SessionResult, ended: Option<&super::overclock::Ended>| {
        if let Some(ended) = ended {
            super::overclock::attach_end(&mut answer, ended, setting_capacity);
        }
        answer
    };
    let capacity = if switch.is_some() {
        record.checkout.capacity(&WorkerLimit {
            limit: None,
            source: "overclock",
        })
    } else {
        setting_capacity
    };
    if occupied >= capacity {
        return Ok(with_end(
            refused(
                Action::Claim,
                "hive.slot-full",
                either(
                    korean,
                    format!("이 저장소의 모든 작업 폴더를 합쳐 자리 {capacity}개 중 {occupied}개를 사용 중"),
                    format!("{occupied} of {capacity} slots are held across every worktree of this repository"),
                ),
                either(
                    korean,
                    "아무것도 시작하지 말고, 자리가 빌 때까지 기다리기",
                    "start nothing; wait until a slot is released",
                ),
            ),
            ended.as_ref(),
        ));
    }
    // A refusal of the automatic check while overclock is on ends it (`disk-floor` or
    // `usage-stop`) in the same lock, unless it says only that usage is unknown (OV170-311).
    let stop = |answer: SessionResult, code: &str, reason: &str| -> Result<SessionResult, String> {
        Ok(match &switch {
            Some((switch, _)) => {
                let ended = super::overclock::end_for_refusal(record, switch, code, reason)?;
                with_end(answer, ended.as_ref())
            }
            None => with_end(answer, ended.as_ref()),
        })
    };
    let host = arguments.host.as_deref().unwrap_or_default();
    let session_id = arguments.session_id.as_deref().unwrap_or_default();
    let process_id = arguments.process_id.unwrap_or_default();
    let kind = if attempt > 1 {
        AutomaticKind::Retry
    } else {
        AutomaticKind::Slot
    };
    let authorization = match authorize_automatic_dispatch(
        &AutomaticRequest {
            target: &arguments.target,
            host,
            session_id,
            process_id,
            user_root: arguments.user_root.as_deref(),
            kind,
            task_id,
            run_id: None,
            account: None,
        },
        |_| Ok(()),
    ) {
        Ok(authorization) => authorization,
        Err(error) => {
            let (code, reason) = refusal_parts(&error).unwrap_or_else(|| {
                (
                    "hive.slot-usage-check-failed",
                    bilingual::error(error.message().to_owned(), korean),
                )
            });
            record
                .auto
                .replace(Some(dashboard::auto_snapshot(None, code)));
            return stop(
                refused(
                    Action::Claim,
                    code,
                    reason.clone(),
                    if matches!(code, WAIT_RESET | APPROVAL_STOP) {
                        next_step_for(code, korean)
                    } else {
                        either(
                            korean,
                            "자동으로 아무것도 시작하지 말고 이유를 보고하기",
                            "start nothing automatically; report the reason",
                        )
                    },
                ),
                code,
                &reason,
            );
        }
    };
    let Some(permit) = authorization.permit.as_ref() else {
        let usage = &authorization.preflight.result;
        record.auto.replace(Some(dashboard::auto_snapshot(
            usage.data.as_ref().map(|data| &data["auto"]),
            usage.code,
        )));
        let (message, _) = blocked_words(usage, korean);
        return stop(
            refused(
                Action::Claim,
                usage.code,
                message.clone(),
                either(
                    korean,
                    "자동으로 아무것도 시작하지 말고 사용량 때문에 멈춘 이유를 보고하기",
                    "start nothing automatically; report the usage reason",
                ),
            ),
            usage.code,
            &message,
        );
    };
    // The slots the usage monitor allows now: the `auto` number, or 3 for a result without one (design "사용량 모니터의 auto 방식", test 18). A larger
    // setting or "no limit" never passes it (OV170-187). Overclock lifts these count limits
    // and keeps only the measurement-trust limit (OV170-197); the `auto` size, tier and model
    // checks below still apply while it is on (design "상한 계산", "유지").
    let allowed = permit
        .allowed_slots
        .unwrap_or(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS);
    let limit_now = if switch.is_some() {
        authorization.measurement_cap()
    } else {
        Some(allowed)
    };
    // The `auto` bundle; none when the check is off.
    let bundle = authorization
        .preflight
        .result
        .data
        .as_ref()
        .map(|data| &data["auto"])
        .filter(|bundle| bundle["state"].is_string());
    if let Some(bundle) = bundle {
        record.auto.replace(Some(dashboard::auto_snapshot(
            Some(bundle),
            "hive.usage-allowed",
        )));
    }
    let with_report = |message: String, reset_named: bool| match bundle {
        Some(bundle) => format!(
            "{message}. {}",
            auto_report(bundle, reset_named, choice.korean)
        ),
        None => message,
    };
    // OV170-334: the three pacing refusals below obey the user's go-ahead for this session, and
    // the user's approval of this task in any session (OV170-461).
    let over_limit = limit_now.filter(|limit_now| occupied >= *limit_now);
    let mut pacing = Pacing::new(&choice, bundle, over_limit.is_some());
    // The structural exception is its own consent with its own number of slots.
    let exception = permit.usage_code == STRUCTURAL_EXCEPTION;
    if let Some(limit_now) = over_limit.filter(|_| exception || !pacing.may_go_on()) {
        let (message, next) =
            slot_limit_words(limit_now, occupied, switch.is_some(), choice.korean);
        let code = "hive.slot-usage-limit";
        return Ok(with_end(
            if exception {
                refused(Action::Claim, code, with_report(message, false), next)
            } else {
                pacing.refusal(code, &message, next, &with_report)
            },
            ended.as_ref(),
        ));
    }
    let (difficulty, lowered) = match bundle.map(|bundle| {
        auto_admission(
            bundle["task_size"].as_str().unwrap_or_default(),
            bundle["tier_bias"].as_str().unwrap_or_default(),
            arguments.size,
            arguments.difficulty.as_deref(),
            arguments.hard,
        )
    }) {
        None => (arguments.difficulty.clone(), false),
        // What the user let go on runs as it was asked for, never a tier lower.
        Some(_) if pacing.waived() => (arguments.difficulty.clone(), false),
        // An approved task never runs a tier lower either.
        Some(AutoAdmission::Admit { lowered: true, .. }) if pacing.approved() => {
            (arguments.difficulty.clone(), false)
        }
        Some(AutoAdmission::Admit {
            difficulty,
            lowered,
        }) => (difficulty, lowered),
        Some(AutoAdmission::TooLarge | AutoAdmission::Deferred) if pacing.may_go_on() => {
            (arguments.difficulty.clone(), false)
        }
        Some(AutoAdmission::TooLarge) => {
            let (message, next) = too_large_words(task_id, choice.korean);
            let code = "hive.slot-task-too-large";
            return Ok(with_end(
                pacing.refusal(code, &message, next, &with_report),
                ended.as_ref(),
            ));
        }
        Some(AutoAdmission::Deferred) => {
            let (message, next) = deferred_words(task_id, choice.korean);
            let code = "hive.slot-task-deferred";
            return Ok(with_end(
                pacing.refusal(code, &message, next, &with_report),
                ended.as_ref(),
            ));
        }
    };
    let model_waived = match choice.own_limit(bundle, &with_report) {
        Ok(waived) => waived,
        Err(refusal) => return Ok(with_end(*refusal, ended.as_ref())),
    };
    let spent = authorization
        .spend()
        .map_err(|error| format!("cannot spend the usage permit: {}", error.message()))?;
    let slot = (1..=capacity)
        .find(|slot| !entries.iter().any(|entry| entry.slot == *slot))
        .ok_or_else(|| "no free slot number".to_owned())?;
    let folder = slot_folder(slot);
    record
        .slots
        .create_dir(&folder)
        .map_err(|error| format!("cannot reserve {folder}: {error}"))?;
    let ticket = new_ticket(generation, slot)?;
    let mut spent_review = None;
    if let Some(review) = &review {
        let used = PermitUse {
            schema_version: 1,
            id: review.id.clone(),
            gate: permit::CLAIM.to_owned(),
            host: host.to_owned(),
            session_id: session_id.to_owned(),
            model: arguments.model.clone().unwrap_or_default(),
            used_at_unix_seconds: record.now,
            task_id: Some(task_id.to_owned()),
            ticket_digest: Some(ticket_digest(&ticket)),
        };
        match permit::spend_on_claim(record.root, &used) {
            Ok(name) => spent_review = Some(name),
            Err(problem) => {
                let _ = record.slots.remove_dir(&folder);
                return Ok(with_end(
                    permit::refused_answer(Action::Claim, &problem, korean),
                    ended.as_ref(),
                ));
            }
        }
    }
    let task = SlotTask {
        schema_version: 1,
        task_id: task_id.to_owned(),
        generation,
        slot,
        ticket_digest: ticket_digest(&ticket),
        attempt,
        state: SlotState::Launching,
        claimed_at_unix_seconds: record.now,
        updated_at_unix_seconds: record.now,
        permit_id: spent.permit_id.clone(),
        usage_code: spent.usage_code.clone(),
        worker: None,
        branch: arguments.branch.clone(),
        worktree: arguments.worktree.clone(),
        model: arguments.model.clone(),
        pull_request: None,
        transferred_from_generation: None,
        size: arguments.size,
        difficulty: difficulty.clone(),
    };
    let dir = record
        .slots
        .open_dir(&folder)
        .map_err(|error| format!("cannot open {folder}: {error}"))?;
    if let Err(error) = create_file(&dir, TASK_FILE, &render(&task)?) {
        let _ = record.slots.remove_dir(&folder);
        return Err(error);
    }
    let path = format!("{}/{SLOTS}/{folder}/{TASK_FILE}", record.checkout.ledger());
    let mut changed = vec![path.clone()];
    changed.extend(
        spent_review
            .iter()
            .map(|name| format!("{}/{PERMIT_FOLDER}/{name}", record.checkout.ledger())),
    );
    if let Some((switch, _)) = &switch {
        changed.extend(super::overclock::note_peak(
            record,
            switch,
            u32::from(occupied) + 1,
        ));
    }
    let approval_used = spent.usage_code == TASK_APPROVED
        || pacing.by_approval
        || model_waived == Some(Word::Approval);
    let go_ahead = spent.usage_code == USER_GO_AHEAD
        || approval_used
        || pacing.waived()
        || model_waived.is_some();
    let mut answer = result(
        Action::Claim,
        "hive.slot-claimed",
        either(
            korean,
            format!("지휘 {generation}세대에서 {task_id} 작업에 {slot}번 자리를 예약함. 작업자에게 예약표를 전달하기"),
            format!("slot {slot} is reserved for task {task_id} in generation {generation}; give the worker its ticket"),
        ),
        changed,
        Some(
            either(
                korean,
                "예약표를 넣은 작업 안내로 작업자를 시작한 뒤 `hive session slot confirm-launch --ticket <ticket> --worker <id>` 실행하기",
                "start the worker with the ticket in its brief, then run `hive session slot confirm-launch --ticket <ticket> --worker <id>`",
            )
            .to_owned(),
        ),
        json!({
            "ticket": ticket,
            "generation": generation,
            "slot": slot,
            "task_id": task_id,
            "attempt": attempt,
            "capacity": capacity,
            "worker_limit": limit.json(),
            "occupied": occupied + 1,
            "permit_id": spent.permit_id,
            "usage_code": spent.usage_code,
            "allowed_slots": spent.allowed_slots,
            "size": arguments.size.map(TaskSize::as_str),
            "difficulty": difficulty,
            "difficulty_lowered": lowered,
            // The user's go-ahead let this claim past a refusal: a usage line, the pace
            // (OV170-334) or a model's own limit. Never `false` beside its code (OV170-372).
            "user_go_ahead": go_ahead,
            // Reported when `auto` reduced the slots or lowered the tier (design test 17).
            "report": bundle
                .filter(|_| lowered || allowed < hive_core::slot_ledger::DEFAULT_WRITING_SLOTS)
                .map(|bundle| auto_report(bundle, false, choice.korean)),
        }),
    );
    if let Some(approval) = &approval {
        let mut shown = approval.json();
        shown["used"] = json!(approval_used);
        answer.data.get_or_insert_with(|| json!({}))["task_approval"] = shown;
        if approval_used {
            answer.message.push_str(either(
                korean,
                ". 사용자가 이 작업을 승인해 사용량 때문에 미루지 않음",
                ". The user approved this task, so usage did not hold it back",
            ));
        }
    }
    answer.evidence.push(Evidence {
        kind: "slot-reservation",
        locator: path,
        digest: sha256_digest(&render(&task)?),
    });
    if let Some(review) = &review {
        answer.data.get_or_insert_with(|| json!({}))["review_permit"] = json!({
            "id": review.id, "product_version": review.product_version, "state": "used",
        });
    }
    if let Some(label) = &spent.report_label {
        answer.message = crate::usage_control::labelled(label, &answer.message, korean);
        let data = answer.data.get_or_insert_with(|| json!({}));
        data["report_label"] = json!(label);
        // The one place that suggests a relay (OV170-240), and only where the tool exists.
        if host == "claude" && crate::usage_control::can_relay() {
            data["measure_usage"] = json!(crate::usage_control::relay_steps(
                session_id,
                process_id,
                arguments.user_root.as_deref(),
            ));
        }
    }
    if let Some(line) = authorization.unsaved_warning() {
        let data = answer.data.get_or_insert_with(|| json!({}));
        warn_unsaved(&mut answer.message, data, &line);
    }
    if let Some(line) = authorization.unmeasured_notice() {
        answer.message = format!("{}\n{line}", answer.message);
        answer.data.get_or_insert_with(|| json!({}))["unmeasured_notice"] = json!(line);
    }
    Ok(with_end(answer, ended.as_ref()))
}

/// The message and next step of `hive.slot-usage-limit`, in the saved language.
fn slot_limit_words(
    limit: u8,
    occupied: u8,
    overclock: bool,
    korean: bool,
) -> (String, &'static str) {
    if korean {
        let why = if overclock {
            "overclock이 켜져 있지만 사용량 측정값으로 지금 쓸 수 있는 자리는"
        } else {
            "사용량 모니터가 지금 허용하는 자리는"
        };
        return (
            format!("{why} {limit}개이고 {occupied}개를 사용 중. 실행 중인 작업자의 자리는 유지"),
            "아무것도 시작하지 말고, 자리가 비거나 사용량이 더 허용할 때까지 기다리기",
        );
    }
    let why = if overclock {
        "overclock is on, and the usage measurement is trusted for"
    } else {
        "the usage monitor allows"
    };
    (
        format!(
            "{why} {limit} slots now and {occupied} are held; running workers keep their slots"
        ),
        "start nothing; wait until a slot is released or usage allows more",
    )
}

/// The message and next step of `hive.slot-task-too-large`, in the saved language.
fn too_large_words(task_id: &str, korean: bool) -> (String, &'static str) {
    if korean {
        (
            format!("사용량 모니터가 지금은 작은 작업만 허용하는데 {task_id} 작업의 예약에 --size small이 없음"),
            "따로 병합할 수 있는 작은 작업으로 나눠 --size small로 예약하거나, 작업을 미루고 이유를 보고하기",
        )
    } else {
        (
            format!("the usage monitor allows small tasks only now and task {task_id} is not claimed with --size small"),
            "split it into small tasks that merge on their own and claim those with --size small, or defer it and report the reason",
        )
    }
}

/// The message and next step of `hive.slot-task-deferred`, in the saved language.
fn deferred_words(task_id: &str, korean: bool) -> (String, &'static str) {
    if korean {
        (
            format!("사용량 모니터가 지금 작업자의 모델 등급을 낮추는 중이라, 어려운 {task_id} 작업은 낮은 등급으로 실행하지 않고 미룸"),
            "사용량이 원래 등급을 허용할 때까지 작업을 미루고 이유를 보고하기",
        )
    } else {
        (
            format!("the usage monitor lowers worker tiers now and task {task_id} is hard, so it is deferred instead of run a tier lower"),
            "defer it until usage allows the table's tier and report the reason",
        )
    }
}

/// The account limits behind the pacing refusals of one claim (`hive.slot-usage-limit`,
/// `hive.slot-task-too-large`, `hive.slot-task-deferred`) and the user's word on them
/// (OV170-334).
struct Pacing<'a> {
    choice: &'a ModelChoice<'a>,
    held: Vec<PacedLimit>,
    /// The same limits as the refusal shows them.
    shown: Vec<Value>,
    /// The user's answer, once a refusal needed it.
    go_on: Option<bool>,
    /// The answer was the approval of this task.
    by_approval: bool,
}

impl<'a> Pacing<'a> {
    /// `over_limit`: the number of slots refuses too, which a limit of unknown length can lower.
    fn new(choice: &'a ModelChoice<'a>, bundle: Option<&Value>, over_limit: bool) -> Self {
        let mut pacing = Self {
            choice,
            held: Vec::new(),
            shown: Vec::new(),
            go_on: None,
            by_approval: false,
        };
        let Some(bundle) = bundle else {
            return pacing;
        };
        let large = bundle["effective"]["large_task_floor"]
            .as_f64()
            .unwrap_or(1.0);
        for window in bundle["windows"].as_array().into_iter().flatten() {
            let (Some(left), Some(resets_at)) = (
                window["left"].as_f64(),
                window["resets_at_unix_seconds"].as_u64(),
            ) else {
                continue;
            };
            // The same conditions as `evaluate_auto`: a long limit spent faster than time
            // passes, a low 5-hour limit, or a limit whose length nobody knows.
            let limit = match window["cadence"].as_str() {
                Some("long") if window["pace"] == "tight" => Some(Limit::Weekly),
                Some("short") if left < large => Some(Limit::FiveHour),
                Some("unknown") if over_limit => None,
                _ => continue,
            };
            let name = window["quota_pool"]
                .as_str()
                .or_else(|| window["name"].as_str())
                .unwrap_or_default();
            let used_up = left <= 0.0;
            pacing.held.push(PacedLimit {
                limit,
                resets_at,
                used_up,
            });
            pacing.shown.push(json!({
                "limit": window["length"],
                "name": name,
                "remaining_percent": (left * 1_000.0).round() / 10.0,
                "resets_at_unix_seconds": resets_at,
                "used_up": used_up,
            }));
        }
        pacing
    }

    /// Whether the user's approval of this task lets the claim go on. A used-up limit may cost
    /// money, so it needs its own answer.
    fn approved(&mut self) -> bool {
        if self.choice.approval.is_some() && !self.held.iter().any(|limit| limit.used_up) {
            self.by_approval = true;
            self.go_on = Some(true);
        }
        self.by_approval
    }

    /// Whether the user lets the claim go on although pacing refuses it.
    fn may_go_on(&mut self) -> bool {
        if self.approved() {
            return true;
        }
        *self.go_on.get_or_insert_with(|| {
            session_choice::paced_may_start(
                self.choice.user_root,
                self.choice.session_id,
                self.choice.host,
                &self.held,
                self.choice.now,
            )
        })
    }

    fn waived(&self) -> bool {
        self.go_on == Some(true)
    }

    /// The refusal: which limit held the claim back, what is left, its reset and the one question.
    fn refusal(
        &self,
        code: &'static str,
        message: &str,
        otherwise: &str,
        with_report: &dyn Fn(String, bool) -> String,
    ) -> SessionResult {
        let korean = self.choice.korean;
        let limits = self
            .shown
            .iter()
            .map(|limit| {
                let length = limit["limit"].as_str().unwrap_or("unknown");
                let name = limit["name"].as_str().unwrap_or_default();
                let left = &limit["remaining_percent"];
                let reset = reset_time(limit["resets_at_unix_seconds"].as_u64(), korean);
                if korean {
                    let length = match length {
                        "5-hour" => "5시간 한도",
                        "weekly" => "주간 한도",
                        "30-day" => "30일 한도",
                        _ => "기간을 모르는 한도",
                    };
                    let left = crate::usage_notice::percent(left.as_f64().unwrap_or_default());
                    format!("{length}({name}) {left}% 남음, 초기화 시각 {reset}")
                } else {
                    format!("{length} limit ({name}): {left}% left, resets at {reset}")
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
        let message = match (limits.is_empty(), korean) {
            (true, true) => {
                format!("{message}. 부족한 한도는 없으며, 사용량 모니터 자체의 최댓값임")
            }
            (true, false) => {
                format!("{message}; no limit is low; this is the usage monitor's own maximum")
            }
            (false, true) => format!("{message}. 시작을 막은 한도: {limits}"),
            (false, false) => format!("{message}; held back by the {limits}"),
        };
        let used_up = self.held.iter().any(|limit| limit.used_up);
        let (host, session) = (self.choice.host, self.choice.session_id);
        let mut answer = refused(
            self.choice.action,
            code,
            with_report(message, !limits.is_empty()),
            &format!("{otherwise}. {}", self.choice.next_step(used_up)),
        );
        if let Some(data) = &mut answer.data {
            data["held_by"] = json!(self.shown);
            data["go_ahead_command"] = json!(session_choice::command(host, session, used_up));
            if !used_up {
                data["approve_command"] =
                    json!(session_choice::approve_command(self.choice.task_id, korean));
            }
        }
        answer
    }
}

/// The one line `auto` adds when it holds work back (design test 17): its state, its reason code
/// and, only when the refusal names no reset of its own, the reset to wait for (OV170-405).
fn auto_report(bundle: &Value, reset_named: bool, korean: bool) -> String {
    let state = bundle["state"].as_str().unwrap_or("unknown");
    let reason = bundle["reason_code"].as_str().unwrap_or("unknown");
    let line = either(
        korean,
        format!("사용량 auto 상태 {state}({reason})"),
        format!("usage auto state {state} ({reason})"),
    );
    if reset_named {
        return line;
    }
    let reset = bundle["block"]["resets_at_unix_seconds"]
        .as_u64()
        .or_else(|| bundle["wait"]["until_unix_seconds"].as_u64())
        .or_else(|| {
            bundle["windows"]
                .as_array()?
                .iter()
                .filter_map(|window| window["resets_at_unix_seconds"].as_u64())
                .min()
        });
    let reset = reset_time(reset, korean);
    either(
        korean,
        format!("{line}, 다음 초기화 시각 {reset}"),
        format!("{line}; next reset {reset}"),
    )
}

/// Whose word let a model's own limit pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Word {
    Approval,
    Session,
}

/// A worker's model as `claim` and `update --model` judge it: both use the same two rules
/// (OV170-329).
struct ModelChoice<'a> {
    action: Action,
    task_id: &'a str,
    /// The user's approval of this task (OV170-461).
    approval: Option<&'a TaskApproval>,
    target: &'a Path,
    user_root: Option<&'a Path>,
    /// The host and session of the orchestrator that owns the generation.
    host: &'a str,
    session_id: &'a str,
    model: &'a str,
    difficulty: Option<&'a str>,
    now: u64,
    /// Whether the usage refusals speak Korean, the user's saved language (OV170-380).
    korean: bool,
}

impl ModelChoice<'_> {
    /// OV170-312: a slot is a worker's, and no worker runs on tier 1.
    fn top_tier(&self) -> Option<SessionResult> {
        crate::roster_models::top_tier_worker(
            self.user_root,
            self.target,
            self.host,
            self.model,
            self.difficulty,
            i64::try_from(self.now).unwrap_or(i64::MAX),
            self.korean,
        )
        .map(|message| {
            refused(
                self.action,
                "hive.slot-model-top-tier",
                message,
                either(
                    self.korean,
                    "1등급보다 낮은 모델로 작업을 예약하고 그 모델로 작업자를 시작하기",
                    "claim the task with a model below tier 1 and start the worker on it",
                ),
            )
        })
    }

    /// What the agent does after a usage refusal of this task.
    fn next_step(&self, used_up: bool) -> String {
        let go_on = session_choice::next_step(self.host, self.session_id, used_up, self.korean);
        if used_up {
            return go_on;
        }
        let approve = session_choice::approve_step(self.task_id, self.korean);
        format!("{approve}. {go_on}")
    }

    /// The measured tight limit of this model's family.
    fn tight_limit(&self, bundle: Option<&Value>) -> Option<ModelLimit> {
        let family = hive_core::usage_policy::auto::model_family(self.host, self.model)?;
        let tight = bundle?["model_windows"].as_array()?.iter().find(|window| {
            window["family"].as_str() == Some(family.as_str()) && window["pace"] == "tight"
        })?;
        Some(ModelLimit {
            key: format!("{}:{family}", self.host),
            resets_at: tight["tight_until_unix_seconds"].as_u64()?,
            used_up: tight["used_up"] == true,
        })
    }

    /// Per-model limits in `auto` (design "소비자: orchestrator", tests 24, 24a, 25 and 65). The
    /// slot's model is linked to its own limit by model family, the same family `hive roster
    /// models` reports. Only a measured tight limit refuses, until the user says to go ahead or
    /// the limit resets; an unknown one never holds work back (OV170-329). `Ok(Some(_))` when
    /// only the user's word let it pass.
    fn own_limit(
        &self,
        bundle: Option<&Value>,
        with_report: &dyn Fn(String, bool) -> String,
    ) -> Result<Option<Word>, Box<SessionResult>> {
        let Some(limit) = self.tight_limit(bundle) else {
            return Ok(None);
        };
        if self.approval.is_some() && !limit.used_up {
            return Ok(Some(Word::Approval));
        }
        if session_choice::model_may_start(self.user_root, self.session_id, &limit, self.now) {
            return Ok(Some(Word::Session));
        }
        let model = self.model;
        let reset = reset_time(Some(limit.resets_at), self.korean);
        let message = match (limit.used_up, self.korean) {
            (true, true) => {
                format!("{model} 모델의 별도 한도를 다 씀. 초기화 시각: {reset}")
            }
            (false, true) => {
                format!("{model} 모델의 별도 한도가 지금 빠듯함. 초기화 시각: {reset}")
            }
            (true, false) => {
                format!("the own limit of model {model} is used up and resets at {reset}")
            }
            (false, false) => {
                format!("the own limit of model {model} is tight now and resets at {reset}")
            }
        };
        let otherwise = if self.korean {
            "작업을 미루거나 다음으로 허용된 등급의 모델로 예약하기"
        } else {
            "defer the task or claim it for the next allowed tier's model"
        };
        Err(Box::new(refused(
            self.action,
            "hive.slot-model-limit",
            with_report(message, true),
            &format!("{otherwise}. {}", self.next_step(limit.used_up)),
        )))
    }
}

/// The refusal when `update --model` names another model that `claim` would refuse now, judged for
/// the orchestrator that owns the generation.
fn changed_model_refusal(
    record: &Record<'_>,
    arguments: &Arguments,
    task: &SlotTask,
) -> Result<Option<SessionResult>, String> {
    let Some(model) = arguments
        .model
        .as_deref()
        .filter(|model| task.model.as_deref() != Some(*model))
    else {
        return Ok(None);
    };
    let Some(owner) = record.current()?.and_then(|current| current.owner) else {
        return Ok(None);
    };
    let user_root = arguments.user_root.as_deref();
    let approval = approval::read(record.root, &task.task_id);
    let choice = ModelChoice {
        action: Action::Update,
        task_id: &task.task_id,
        approval: approval.as_ref(),
        target: &arguments.target,
        user_root,
        host: &owner.host,
        session_id: &owner.session_id,
        model,
        difficulty: task.difficulty.as_deref(),
        now: record.now,
        korean: speaks_korean(user_root),
    };
    if let Some(refusal) = choice.top_tier() {
        return Ok(Some(refusal));
    }
    let bundle = automatic_bundle(&AutomaticRequest {
        target: &arguments.target,
        host: &owner.host,
        session_id: &owner.session_id,
        process_id: owner.process_id,
        user_root,
        kind: AutomaticKind::Slot,
        task_id: &task.task_id,
        run_id: None,
        account: None,
    });
    Ok(choice
        .own_limit(bundle.as_ref(), &|message, reset_named| match &bundle {
            Some(bundle) => format!(
                "{message}. {}",
                auto_report(bundle, reset_named, choice.korean)
            ),
            None => message,
        })
        .err()
        .map(|refusal| *refusal))
}

/// Check a ticket against the current generation and its reservation; `Err` is the refusal.
fn check_ticket(
    record: &Record<'_>,
    action: Action,
    ticket: &str,
    korean: bool,
) -> Result<Result<(Dir, SlotTask), SessionResult>, String> {
    let stale = |message: String| {
        Ok(Err(refused(
            action,
            "hive.slot-ticket-stale",
            message,
            stop_worker(korean),
        )))
    };
    let Some(parsed) = Ticket::parse(ticket) else {
        return Ok(Err(refused(
            action,
            "hive.slot-ticket-invalid",
            either(
                korean,
                "Hive 자리 예약표가 아님",
                "the ticket is not a Hive slot ticket",
            )
            .to_owned(),
            stop_worker(korean),
        )));
    };
    let current = record.current()?.map_or(0, |current| current.generation);
    if parsed.generation != current {
        let named = parsed.generation;
        return stale(either(
            korean,
            format!("예약표는 {named}세대의 것이고 지금은 {current}세대임"),
            format!("the ticket is from generation {named}, and generation {current} is current"),
        ));
    }
    let folder = slot_folder(parsed.slot);
    let Ok(dir) = record.slots.open_dir(&folder) else {
        return stale(either(
            korean,
            format!("{}번 자리는 이미 반환됨", parsed.slot),
            format!("slot {} was released", parsed.slot),
        ));
    };
    match read_json::<SlotTask>(&dir, TASK_FILE)? {
        Some(task)
            if task.generation == parsed.generation
                && task.slot == parsed.slot
                && task.ticket_digest == ticket_digest(ticket) =>
        {
            Ok(Ok((dir, task)))
        }
        _ => stale(either(
            korean,
            format!("{}번 자리는 이제 다른 예약의 것임", parsed.slot),
            format!("slot {} holds another reservation now", parsed.slot),
        )),
    }
}

fn task_json(task: &SlotTask) -> Value {
    json!({
        "task_id": task.task_id,
        "generation": task.generation,
        "slot": task.slot,
        "state": task.state.as_str(),
        "attempt": task.attempt,
        "worker": task.worker,
        "branch": task.branch,
        "worktree": task.worktree,
        "size": task.size.map(TaskSize::as_str),
        "difficulty": task.difficulty,
        "pull_request": task.pull_request,
    })
}

#[allow(clippy::too_many_lines)]
fn with_ticket(
    record: &Record<'_>,
    action: Action,
    arguments: &Arguments,
) -> Result<SessionResult, String> {
    let ticket = arguments.ticket.as_deref().unwrap_or_default();
    let korean = arguments.korean();
    let (dir, mut task) = match check_ticket(record, action, ticket, korean)? {
        Ok(found) => found,
        Err(refusal) => return Ok(refusal),
    };
    if action == Action::Release {
        // Windows keeps an open folder from being removed.
        drop(dir);
        return release(record, &task, arguments);
    }
    let path = format!(
        "{}/{SLOTS}/{}/{TASK_FILE}",
        record.checkout.ledger(),
        slot_folder(task.slot)
    );
    match action {
        Action::Verify => Ok(result(
            action,
            "hive.slot-ticket-current",
            either(
                korean,
                format!(
                    "{} 작업의 예약이 유효함. 작업자가 계속해도 됨",
                    task.task_id
                ),
                format!(
                    "the reservation for task {} is current; the worker may go on",
                    task.task_id
                ),
            ),
            Vec::new(),
            None,
            task_json(&task),
        )),
        Action::ConfirmLaunch => {
            if task.state != SlotState::Launching
                && !(task.state == SlotState::Uncertain && task.worker.is_none())
            {
                return Ok(refused(
                    action,
                    "hive.slot-state-refused",
                    either(
                        korean,
                        format!(
                            "{}번 자리의 상태는 launching이 아닌 {}",
                            task.slot,
                            task.state.as_str()
                        ),
                        format!(
                            "slot {} is {}, not launching",
                            task.slot,
                            task.state.as_str()
                        ),
                    ),
                    either(
                        korean,
                        "이 예약으로 다른 작업자를 시작하지 않기",
                        "do not start another worker for this reservation",
                    ),
                ));
            }
            task.state = SlotState::Running;
            task.worker.clone_from(&arguments.worker);
            task.updated_at_unix_seconds = record.now;
            replace_json(&dir, TASK_FILE, &task)?;
            Ok(result(
                action,
                "hive.slot-launch-confirmed",
                either(
                    korean,
                    format!(
                        "{}번 자리에서 {} 작업의 작업자가 실행 중",
                        task.slot, task.task_id
                    ),
                    format!("slot {} runs worker for task {}", task.slot, task.task_id),
                ),
                vec![path],
                None,
                task_json(&task),
            ))
        }
        Action::Update => {
            if let Some(refusal) = changed_model_refusal(record, arguments, &task)? {
                return Ok(refusal);
            }
            if let Some(state) = arguments.state {
                if state != task.state && !task.state.may_update_to(state) {
                    return Ok(refused(
                        action,
                        "hive.slot-state-refused",
                        either(
                            korean,
                            format!(
                                "{}번 자리의 상태는 {}에서 {}(으)로 바꿀 수 없음",
                                task.slot,
                                task.state.as_str(),
                                state.as_str()
                            ),
                            format!(
                                "slot {} cannot move from {} to {}",
                                task.slot,
                                task.state.as_str(),
                                state.as_str()
                            ),
                        ),
                        either(
                            korean,
                            "지금 상태를 유지하고, 실제 작업 상황과 먼저 맞춰 보기",
                            "keep the current state; reconcile first",
                        ),
                    ));
                }
                task.state = state;
            }
            for (value, field) in [
                (&arguments.worker, &mut task.worker),
                (&arguments.branch, &mut task.branch),
                (&arguments.worktree, &mut task.worktree),
                (&arguments.model, &mut task.model),
                (&arguments.pull_request, &mut task.pull_request),
            ] {
                if value.is_some() {
                    field.clone_from(value);
                }
            }
            task.updated_at_unix_seconds = record.now;
            replace_json(&dir, TASK_FILE, &task)?;
            Ok(result(
                action,
                "hive.slot-updated",
                either(
                    korean,
                    format!("{}번 자리의 상태: {}", task.slot, task.state.as_str()),
                    format!("slot {} is {}", task.slot, task.state.as_str()),
                ),
                vec![path],
                None,
                task_json(&task),
            ))
        }
        _ => Err("unexpected ticket action".to_owned()),
    }
}

#[allow(clippy::too_many_lines)]
fn release(
    record: &Record<'_>,
    task: &SlotTask,
    arguments: &Arguments,
) -> Result<SessionResult, String> {
    let korean = arguments.korean();
    let outcome = arguments.outcome.unwrap_or(Outcome::Done);
    let mut traces = Vec::new();
    if let Some(worktree) = &task.worktree {
        if record.checkout.worktree_exists(worktree) {
            traces.push(either(
                korean,
                format!("작업 폴더 {worktree}"),
                format!("worktree {worktree}"),
            ));
        }
    }
    let pull_request = arguments
        .pull_request
        .clone()
        .or_else(|| task.pull_request.clone());
    // A finished task's merged branch does not hold the slot (OV170-317).
    let mut kept_branch = None;
    if let Some(branch) = &task.branch {
        if record.checkout.branch_exists(branch) {
            let merged = (outcome == Outcome::Done && pull_request.is_some())
                .then(|| branch::merged_into(record.checkout, branch))
                .flatten();
            match merged {
                Some(base) => kept_branch = Some((branch.clone(), base)),
                None => traces.push(either(
                    korean,
                    format!("브랜치 {branch}"),
                    format!("branch {branch}"),
                )),
            }
        }
    }
    if outcome == Outcome::NeverStarted {
        if !matches!(task.state, SlotState::Launching | SlotState::Uncertain)
            || task.worker.is_some()
        {
            return Ok(refused(
                Action::Release,
                "hive.slot-traces-found",
                either(
                    korean,
                    format!("{} 작업은 작업자가 확인되어 이미 시작한 작업임", task.task_id),
                    format!(
                        "task {} has a confirmed worker, so it did start",
                        task.task_id
                    ),
                ),
                either(
                    korean,
                    "`hive session slot update --state uncertain` 명령으로 확실하지 않은 상태로 표시하고, 작업자를 찾고, 작업 폴더는 유지하기",
                    "mark it uncertain with `hive session slot update --state uncertain`, find the worker, and keep its worktree",
                ),
            ));
        }
        if !traces.is_empty() {
            return Ok(refused(
                Action::Release,
                "hive.slot-traces-found",
                either(
                    korean,
                    format!(
                        "{} 작업의 흔적({})이 남아 있어 이미 시작했을 수 있음",
                        task.task_id,
                        traces.join(", ")
                    ),
                    format!(
                        "task {} left traces ({}), so it may have started",
                        task.task_id,
                        traces.join(", ")
                    ),
                ),
                either(
                    korean,
                    "`hive session slot update --state uncertain` 명령으로 확실하지 않은 상태로 표시하고, 작업 폴더를 유지한 채 보고하기",
                    "mark it uncertain with `hive session slot update --state uncertain`; keep the worktree and report it",
                ),
            ));
        }
    } else if !traces.is_empty() {
        return Ok(refused(
            Action::Release,
            "hive.slot-cleanup-incomplete",
            either(
                korean,
                format!(
                    "{} 작업에 남은 것: {}. 자리는 계속 사용 중으로 유지",
                    task.task_id,
                    traces.join(", ")
                ),
                format!(
                    "task {} still has {}; the slot stays held",
                    task.task_id,
                    traces.join(", ")
                ),
            ),
            either(
                korean,
                "작업 폴더를 제거하고(변경이 남은 폴더는 유지됨) 브랜치를 삭제한 뒤 `git worktree list`를 확인하고 다시 반환하기. 병합된 PR의 브랜치는 `git fetch --prune` 뒤에 그 커밋이 모두 origin/develop이나 origin/main에 있고 origin에 같은 이름의 브랜치가 없으면 `done` 반환을 막지 않음",
                "remove the worktree (it is kept if it holds changes) and delete the branch, check `git worktree list`, then release again. A branch of a merged pull request does not hold a `done` release once `git fetch --prune` shows its commits in origin/develop or origin/main and no origin branch of its name",
            ),
        ));
    }
    let done = DoneRecord {
        schema_version: 1,
        task_id: task.task_id.clone(),
        generation: task.generation,
        slot: task.slot,
        attempt: task.attempt,
        outcome,
        finished_at_unix_seconds: record.now,
        pull_request,
        worker: task.worker.clone(),
    };
    let mut changed = record.finish(&done)?;
    // The approval lasts until the task is done (OV170-461). Before the slot goes, so a failure
    // here can be repeated.
    let ended = if outcome == Outcome::Done {
        approval::end(record.checkout, record.root, &task.task_id)?
    } else {
        None
    };
    changed.push(record.remove_slot(task.slot)?);
    let mut data = json!({"slot": task.slot, "task_id": task.task_id, "outcome": outcome.as_str()});
    if let Some(path) = ended {
        changed.push(path);
        data["approval_ended"] = json!(true);
    }
    let mut next = None;
    if let Some((branch, base)) = kept_branch {
        next = Some(either(
            korean,
            format!("로컬 브랜치 {branch}은(는) 지우지 않음. 커밋은 모두 {base}에 있고 origin에는 같은 이름의 브랜치가 없음. 이 브랜치를 쓰는 작업 폴더가 없어지면 `git branch -d {branch}` 명령으로 삭제하기"),
            format!("local branch {branch} was kept: all its commits are in {base} and origin has no branch of that name. Delete it with `git branch -d {branch}` once no worktree has it checked out"),
        ));
        data["kept_branch"] = json!(branch);
    }
    Ok(result(
        Action::Release,
        "hive.slot-released",
        either(
            korean,
            format!(
                "{}번 자리를 비우고 {} 작업의 결과를 {}(으)로 기록함",
                task.slot,
                task.task_id,
                outcome.as_str()
            ),
            format!(
                "slot {} is free; task {} is recorded as {}",
                task.slot,
                task.task_id,
                outcome.as_str()
            ),
        ),
        changed,
        next,
        data,
    ))
}

/// OV170-317: the owner of the current generation returns a recorded reservation without its
/// ticket, of this or an older generation. The record cannot see whether a worker runs, so the
/// caller names the slot, its task and its recorded worker and states that the worker ended.
fn release_as_owner(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    if let Err(refusal) = check_owner(record, Action::Release, arguments)? {
        return Ok(refusal);
    }
    let korean = arguments.korean();
    let process_id = record
        .current()?
        .and_then(|current| current.owner)
        .map(|owner| owner.process_id);
    if process_id != arguments.process_id {
        return Ok(refused(
            Action::Release,
            "hive.slot-not-owner",
            either(
                korean,
                "지금의 지휘 세대는 이 세션의 다른 프로세스가 맡음",
                "the current generation was taken by another process of this session",
            )
            .to_owned(),
            either(
                korean,
                "이 프로세스에서 `hive session slot takeover`를 먼저 실행하기. 같은 세션이면 자리와 overclock은 그대로 유지",
                "run `hive session slot takeover` from this process first; the same session keeps its slots and overclock",
            ),
        ));
    }
    let slot = arguments.slot.unwrap_or_default();
    let task = record
        .slot_entries()?
        .into_iter()
        .find(|entry| entry.slot == slot)
        .and_then(|entry| entry.task.ok().flatten());
    let Some(task) = task else {
        return Ok(refused(
            Action::Release,
            "hive.slot-not-held",
            either(
                korean,
                format!("{slot}번 자리에는 읽을 수 있는 예약이 없음"),
                format!("slot {slot} holds no readable reservation"),
            ),
            either(
                korean,
                "`hive session slot status` 명령으로 확인하기",
                "check `hive session slot status`",
            ),
        ));
    };
    if arguments.task.as_deref() != Some(task.task_id.as_str()) {
        return Ok(refused(
            Action::Release,
            "hive.slot-task-mismatch",
            either(
                korean,
                format!("{slot}번 자리의 작업은 지정한 작업이 아닌 {}", task.task_id),
                format!("slot {slot} holds task {}, not the named one", task.task_id),
            ),
            either(
                korean,
                "`hive session slot status` 명령으로 확인하고 그 자리의 작업 이름을 지정하기",
                "check `hive session slot status` and name the slot's own task",
            ),
        ));
    }
    if arguments.worker != task.worker {
        return Ok(refused(
            Action::Release,
            "hive.slot-worker-mismatch",
            match (&task.worker, korean) {
                (None, true) => format!("{slot}번 자리에 기록된 작업자가 없음. --worker는 빼기"),
                (None, false) => format!("slot {slot} records no worker; leave out --worker"),
                (Some(worker), true) => format!("{slot}번 자리에 기록된 작업자: {worker}"),
                (Some(worker), false) => format!("slot {slot} records worker {worker}"),
            },
            either(
                korean,
                "기록된 작업자가 끝났는지 확인한 뒤 --worker로 지정하기",
                "confirm that the recorded worker ended, then name it with --worker",
            ),
        ));
    }
    let mut answer = release(record, &task, arguments)?;
    if answer.exit_code == 0 {
        answer
            .changed_paths
            .push(note_owner_release(record, &task, arguments)?);
    }
    Ok(answer)
}

/// One line per release without a ticket, beside the finished records. A separate file, so an
/// older Hive still reads every finished record.
fn note_owner_release(
    record: &Record<'_>,
    task: &SlotTask,
    arguments: &Arguments,
) -> Result<String, String> {
    let line = json!({
        "task_id": task.task_id,
        "slot": task.slot,
        "generation": task.generation,
        "state": task.state.as_str(),
        "worker": task.worker,
        "outcome": arguments.outcome.map(Outcome::as_str),
        "released_by_session": arguments.session_id,
        "released_at_unix_seconds": record.now,
    });
    append_done(&record.done, OWNER_RELEASES_FILE, &format!("{line}\n"))?;
    Ok(format!(
        "{}/{DONE}/{OWNER_RELEASES_FILE}",
        record.checkout.ledger()
    ))
}

/// Recovery row 2: a slot folder without `task.json`, left by a crash, is released as
/// `never-started` by the current owner once it is old enough.
fn release_orphan(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let generation = match check_owner(record, Action::Release, arguments)? {
        Ok(generation) => generation,
        Err(refusal) => return Ok(refusal),
    };
    let korean = arguments.korean();
    let slot = arguments.slot.unwrap_or_default();
    let entry = record
        .slot_entries()?
        .into_iter()
        .find(|entry| entry.slot == slot);
    let Some(entry) = entry else {
        return Ok(refused(
            Action::Release,
            "hive.slot-not-orphan",
            either(
                korean,
                format!("{slot}번 자리는 사용 중이 아님"),
                format!("slot {slot} is not held"),
            ),
            either(korean, "반환할 것 없음", "nothing to release"),
        ));
    };
    let recovery = classify_slot(
        entry.task.as_ref().ok().and_then(Option::as_ref),
        entry.age,
        generation,
        record.now,
    );
    if !matches!(entry.task, Ok(None)) || recovery != SlotRecovery::OrphanFolder {
        return Ok(refused(
            Action::Release,
            "hive.slot-not-orphan",
            either(
                korean,
                format!(
                    "{slot}번 자리에 예약 기록이 있거나 아직 기록하는 중임({})",
                    recovery.as_str()
                ),
                format!(
                    "slot {slot} has a reservation record or is still being written ({})",
                    recovery.as_str()
                ),
            ),
            either(
                korean,
                "기록된 예약은 예약표로 반환하거나, 지휘 세션이 --task, --outcome, --worker-ended로 반환하기",
                "release a recorded reservation with its ticket, or as its owner with --task, --outcome and --worker-ended",
            ),
        ));
    }
    let done = DoneRecord {
        schema_version: 1,
        task_id: format!(
            "unrecorded task in slot-{slot}, generation {generation}, at {}",
            record.now
        ),
        generation,
        slot,
        attempt: 1,
        outcome: Outcome::NeverStarted,
        finished_at_unix_seconds: record.now,
        pull_request: None,
        worker: None,
    };
    let mut changed = record.finish(&done)?;
    changed.push(record.remove_slot(slot)?);
    Ok(result(
        Action::Release,
        "hive.slot-released",
        either(
            korean,
            format!("{slot}번 자리에는 예약 기록이 없었음. 자리를 비우고 never-started로 기록함"),
            format!(
                "slot {slot} had no reservation record; it is free and recorded as never-started"
            ),
        ),
        changed,
        None,
        json!({"slot": slot, "outcome": Outcome::NeverStarted.as_str()}),
    ))
}

#[cfg(test)]
#[path = "slot_approval_tests.rs"]
mod approval_tests;

#[cfg(test)]
#[path = "slot_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "slot_language_tests.rs"]
mod language_tests;

#[cfg(test)]
#[path = "slot_source_tests.rs"]
pub(super) mod source_tests;

#[cfg(test)]
#[path = "slot_reclaim_tests.rs"]
mod reclaim_tests;
