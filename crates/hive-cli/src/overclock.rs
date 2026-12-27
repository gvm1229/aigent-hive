//! `hive overclock` (OV170-197): lift the orchestrator's worker count limits for a limited time.
//!
//! The switch lives beside the shared slot record in the main checkout and is read and written
//! under the same lock, so every worktree sees one switch. Nothing watches it: `on`, `status`,
//! `renew` and every `hive session slot` command check the end conditions first and record the
//! end they find. The shapes and the pure decisions live in [`hive_core::overclock`].
//!
//! This file is the `overclock` child module of `session` (see `session.rs`), so it shares the
//! slot record's private plumbing.

use super::slot::{
    create_file, lock, names, now, open_record, read_bounded, render, replace_json,
    resolve_checkout, worker_limit, Checkout, Record, RecordProblem, RecordProblemKind, TaskRecord,
    WorkerLimit, MAX_RECORD_BYTES,
};
use super::{emit, open_or_create_directory, SessionResult};
use crate::bilingual::{self, either};
use crate::usage_control::{
    speaks_korean, usage_view, AutomaticKind, AutomaticRequest, UsageView, POLICY_CHANGED,
    STRUCTURALLY_UNAVAILABLE, USAGE_UNKNOWN,
};
use cap_std::fs::Dir;
use hive_core::overclock::{
    end_condition, format_utc, history_file_name, new_id, parse_duration, EndReason, History,
    Surroundings, Switch, SwitchTimes, DEFAULT_LIMIT_SECONDS, HISTORY_NAME, LEASE_SECONDS,
    OVERCLOCK_FILE, RENEW_EVERY_SECONDS, SWITCH_NAME,
};
use hive_core::slot_ledger::Outcome;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The help text; `overclock_help.snap` is checked by the help tests.
pub(crate) const USAGE: &str = include_str!("overclock_help.snap");

const HISTORY_LIMIT_BYTES: u64 = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    On,
    Off,
    Status,
    Renew,
}

impl Action {
    const fn result_name(self) -> &'static str {
        match self {
            Self::On => "OverclockOn",
            Self::Off => "OverclockOff",
            Self::Status => "OverclockStatus",
            Self::Renew => "OverclockRenew",
        }
    }
}

#[derive(Debug, Default)]
struct Arguments {
    target: PathBuf,
    user_root: Option<PathBuf>,
    limit_seconds: Option<u64>,
    task: Option<String>,
}

impl Arguments {
    /// Whether the answer is in Korean, the user's saved language (OV170-405).
    fn korean(&self) -> bool {
        speaks_korean(self.user_root.as_deref())
    }
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty()
        || arguments
            .iter()
            .any(|argument| argument == "--help" || argument == "-h")
    {
        print!("{USAGE}");
        return ExitCode::from(if arguments.is_empty() { 2 } else { 0 });
    }
    let result = match parse(arguments) {
        Ok((action, parsed)) => execute(action, &parsed, now()).unwrap_or_else(|message| {
            let korean = parsed.korean();
            failure(
                action,
                "hive.overclock-blocked",
                "conflict",
                3,
                bilingual::error(message, korean),
                korean,
            )
        }),
        Err((action, message)) => {
            let code = if message.starts_with("--for ") {
                "hive.overclock-duration-invalid"
            } else {
                "hive.invalid-input"
            };
            let korean = bilingual::asks_korean(arguments);
            failure(
                action,
                code,
                "error",
                2,
                bilingual::error(message, korean),
                korean,
            )
        }
    };
    emit(&result);
    ExitCode::from(result.exit_code)
}

fn parse(arguments: &[String]) -> Result<(Action, Arguments), (Action, String)> {
    let action = match arguments.first().map(String::as_str) {
        Some("on") => Action::On,
        Some("off") => Action::Off,
        Some("status") => Action::Status,
        Some("renew") => Action::Renew,
        _ => {
            return Err((
                Action::Status,
                "overclock requires on, off, status, or renew".to_owned(),
            ))
        }
    };
    let fail = |message: String| (action, message);
    let mut parsed = Arguments::default();
    let mut target = None;
    let mut output = None;
    let mut index = 1;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let allowed = matches!(option, "--target" | "--user-root" | "--output")
            || (action == Action::On && matches!(option, "--for" | "--task"));
        if !allowed {
            return Err(fail(format!(
                "unknown overclock {option} option for this action"
            )));
        }
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| fail(format!("missing value for {option}")))?;
        let duplicate = || fail(format!("duplicate overclock option: {option}"));
        match option {
            "--target" if target.is_none() => target = Some(PathBuf::from(value)),
            "--user-root" if parsed.user_root.is_none() => {
                parsed.user_root = Some(PathBuf::from(value));
            }
            "--output" if output.is_none() => output = Some(value.clone()),
            "--for" if parsed.limit_seconds.is_none() => {
                parsed.limit_seconds = Some(parse_duration(value).map_err(fail)?);
            }
            "--task" if parsed.task.is_none() => {
                hive_core::slot_ledger::check_field("--task", value).map_err(fail)?;
                parsed.task = Some(value.clone());
            }
            _ => return Err(duplicate()),
        }
        index += 2;
    }
    if output.as_deref().is_some_and(|value| value != "json") {
        return Err(fail("overclock accepts only --output json".to_owned()));
    }
    parsed.target = target.unwrap_or_else(|| PathBuf::from("."));
    parsed.user_root =
        crate::usage_control::folder_user_root(&parsed.target, parsed.user_root.take());
    Ok((action, parsed))
}

// ---- The switch and its history ----

/// What the switch file holds now.
enum Read {
    Off,
    On(Box<Switch>, SwitchTimes),
    Damaged(String),
}

fn read_switch(root: &Dir) -> Read {
    let bytes = match read_bounded(root, SWITCH_NAME, MAX_RECORD_BYTES) {
        Ok(None) => return Read::Off,
        Ok(Some(bytes)) => bytes,
        Err(error) => return Read::Damaged(error),
    };
    let switch = match serde_json::from_slice::<Switch>(&bytes) {
        Ok(switch) => switch,
        Err(error) => return Read::Damaged(format!("{SWITCH_NAME} is damaged: {error}")),
    };
    match switch.times() {
        Ok(times) => Read::On(Box::new(switch), times),
        Err(error) => Read::Damaged(format!("{SWITCH_NAME} is damaged: {error}")),
    }
}

/// The history file, relative to the main checkout (OV170-235: the source repository keeps
/// the record in `.agents/work/orchestrator/record/`).
fn history_path(ledger: &str, id: &str) -> String {
    format!("{ledger}/{HISTORY_NAME}/{}", history_file_name(id))
}

/// The switch, relative to the main checkout.
fn switch_path(record: &Record<'_>) -> String {
    format!("{}/{SWITCH_NAME}", record.checkout.ledger())
}

fn read_history(root: &Dir, id: &str) -> Option<History> {
    let folder = root.open_dir(HISTORY_NAME).ok()?;
    let bytes = read_bounded(&folder, &history_file_name(id), HISTORY_LIMIT_BYTES).ok()??;
    serde_json::from_slice(&bytes).ok()
}

fn write_history(record: &Record<'_>, history: &History) -> Result<String, String> {
    let folder = open_or_create_directory(record.root, HISTORY_NAME)?;
    replace_json(&folder, &history_file_name(&history.id), history)?;
    Ok(history_path(record.checkout.ledger(), &history.id))
}

/// An overclock this command ended.
#[derive(Clone, Debug)]
pub(super) struct Ended {
    reason: EndReason,
    detail: String,
    history: Option<History>,
    changed: Vec<String>,
    ledger: &'static str,
}

impl Ended {
    fn json(&self) -> Value {
        json!({
            "state": "off",
            "ended_reason": self.reason.as_str(),
            "end_detail": self.detail,
            "history_path": self.history.as_ref().map(|history| history_path(self.ledger, &history.id)),
        })
    }
}

/// End the switch: fill the history's end fields, then remove the switch. Running workers are
/// never stopped.
fn end(
    record: &Record<'_>,
    switch: Option<&Switch>,
    reason: EndReason,
    detail: String,
    running: u32,
) -> Result<Ended, String> {
    let mut changed = Vec::new();
    let history = match switch {
        Some(switch) => {
            let mut history =
                read_history(record.root, &switch.id).unwrap_or_else(|| History::of(switch, 0));
            history.ended_at = Some(format_utc(record.now));
            history.end_reason = Some(reason);
            history.end_detail = Some(detail.clone());
            history.peak_workers = history.peak_workers.max(running);
            changed.push(write_history(record, &history)?);
            Some(history)
        }
        None => None,
    };
    match record.root.remove_file(SWITCH_NAME) {
        Ok(()) => changed.push(switch_path(record)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot remove {}: {error}", switch_path(record))),
    }
    Ok(Ended {
        reason,
        detail,
        history,
        changed,
        ledger: record.checkout.ledger(),
    })
}

/// Move a damaged switch to the project's quarantine (OV170-088), record the end in its
/// history when the ID can still be read, and treat overclock as off.
fn end_damaged(record: &Record<'_>, problem: &str, running: u32) -> Result<Ended, String> {
    let id = read_bounded(record.root, SWITCH_NAME, MAX_RECORD_BYTES)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value["id"].as_str().map(str::to_owned));
    let main = Dir::open_ambient_dir(&record.checkout.main, cap_std::ambient_authority())
        .map_err(|error| format!("cannot open the main checkout: {error}"))?;
    // The source repository has no project quarantine (it never gets `.hive/`), so its damaged
    // switch is removed, as when the quarantine cannot copy it (OV170-235).
    let quarantined = if record.checkout.is_source() {
        Err(String::new())
    } else {
        crate::user_install::backup::quarantine(
            &main,
            Path::new(OVERCLOCK_FILE),
            "document",
            problem,
        )
    };
    let mut changed = Vec::new();
    match quarantined {
        Ok(Some(moved)) => {
            changed.push(switch_path(record));
            changed.push(moved.moved_to);
        }
        Ok(None) => {}
        // A file the quarantine cannot copy is still removed: off is the safe answer.
        Err(_) => {
            let _ = record.root.remove_file(SWITCH_NAME);
            changed.push(switch_path(record));
        }
    }
    let mut history = id.and_then(|id| read_history(record.root, &id));
    if let Some(history) = &mut history {
        history.ended_at = Some(format_utc(record.now));
        history.end_reason = Some(EndReason::StateDamaged);
        history.end_detail = Some(problem.to_owned());
        history.peak_workers = history.peak_workers.max(running);
        changed.push(write_history(record, history)?);
    }
    Ok(Ended {
        reason: EndReason::StateDamaged,
        detail: problem.to_owned(),
        history,
        changed,
        ledger: record.checkout.ledger(),
    })
}

/// The switch after the end check.
pub(super) struct Evaluation {
    pub(super) on: Option<(Box<Switch>, SwitchTimes)>,
    pub(super) ended: Option<Ended>,
    pub(super) changed: Vec<String>,
}

/// What an evaluation checks besides the switch's own times.
#[derive(Default)]
pub(super) struct Checks<'a> {
    /// Measure the disk floor for the target and the user root.
    pub(super) disk: bool,
    pub(super) user_root: Option<&'a Path>,
    /// The usage monitor's automatic work limit, when the caller judged it.
    pub(super) usage_stop: Option<String>,
    /// Renew the lease for this generation when it is the switch's.
    pub(super) renew: Option<u32>,
}

/// Whether the `--task` work is finished: its finished slot record, or a stopped loop.
fn task_done(record: &Record<'_>, task_id: &str) -> Result<Option<String>, String> {
    Ok(match record.find_task(task_id)? {
        TaskRecord::Done(done) if done.outcome == Outcome::Done => Some(format!(
            "{}/done/{} recorded",
            record.checkout.ledger(),
            hive_core::slot_ledger::done_file_name(task_id)
        )),
        TaskRecord::Trimmed(trimmed) if trimmed.outcome == Outcome::Done => Some(format!(
            "{}/done/index.jsonl records {task_id}",
            record.checkout.ledger()
        )),
        TaskRecord::Reserved(_) | TaskRecord::Done(_) | TaskRecord::Trimmed(_) => None,
        TaskRecord::Unknown => {
            match crate::autonomous_loop::loop_finished(&record.checkout.target, task_id) {
                Some(true) => Some(format!("autonomous loop {task_id} stopped")),
                Some(false) | None => None,
            }
        }
    })
}

fn disk_stop(record: &Record<'_>, user_root: Option<&Path>) -> Option<String> {
    let mut paths = vec![record.checkout.target.as_path()];
    paths.extend(user_root);
    crate::disk_space::automatic_check(&paths, || false)
        .err()
        .map(|(code, reason)| format!("{code}: {reason}"))
}

fn running(record: &Record<'_>) -> Result<u32, String> {
    Ok(u32::try_from(record.slot_entries()?.len()).unwrap_or(u32::MAX))
}

/// Check every end condition and record the first that holds; renew the lease when asked.
pub(super) fn evaluate(record: &Record<'_>, checks: &Checks<'_>) -> Result<Evaluation, String> {
    let (switch, times) = match read_switch(record.root) {
        Read::Off => {
            return Ok(Evaluation {
                on: None,
                ended: None,
                changed: Vec::new(),
            })
        }
        Read::Damaged(problem) => {
            let ended = end_damaged(record, &problem, running(record)?)?;
            return Ok(Evaluation {
                on: None,
                changed: ended.changed.clone(),
                ended: Some(ended),
            });
        }
        Read::On(switch, times) => (switch, times),
    };
    let around = Surroundings {
        generation: record.current()?.map(|current| current.generation),
        task_done: match &switch.task_id {
            Some(task_id) => task_done(record, task_id)?,
            None => None,
        },
        disk_stop: if checks.disk {
            disk_stop(record, checks.user_root)
        } else {
            None
        },
        usage_stop: checks.usage_stop.clone(),
    };
    let workers = running(record)?;
    if let Some((reason, detail)) = end_condition(&switch, times, record.now, &around) {
        let ended = end(record, Some(&switch), reason, detail, workers)?;
        return Ok(Evaluation {
            on: None,
            changed: ended.changed.clone(),
            ended: Some(ended),
        });
    }
    let mut changed = Vec::new();
    let mut switch = switch;
    let mut times = times;
    if checks.renew == Some(switch.generation) {
        switch.renew(record.now, times.expires_at);
        times = switch.times()?;
        replace_json(record.root, SWITCH_NAME, &*switch)?;
        changed.push(switch_path(record));
    }
    if let Some(mut history) = read_history(record.root, &switch.id) {
        if workers > history.peak_workers {
            history.peak_workers = workers;
            changed.push(write_history(record, &history)?);
        }
    }
    Ok(Evaluation {
        on: Some((switch, times)),
        ended: None,
        changed,
    })
}

/// OV170-317: the same orchestrator session took the next generation, so a switch of the
/// generation before it moves with it. Another session's takeover still ends it.
pub(super) fn carry_to_generation(
    record: &Record<'_>,
    from: u32,
    to: u32,
) -> Result<Option<String>, String> {
    let Read::On(mut switch, _) = read_switch(record.root) else {
        return Ok(None);
    };
    if switch.generation != from {
        return Ok(None);
    }
    switch.generation = to;
    replace_json(record.root, SWITCH_NAME, &*switch)?;
    Ok(Some(switch_path(record)))
}

/// Which end a refused claim means, or `None` when the refusal says only that the account has no
/// limit to measure or that the check must run again (OV170-311). Unknown usage refuses no claim
/// (OV170-329). Any other code ends overclock, a new one included.
fn refusal_end(code: &str) -> Option<EndReason> {
    match code {
        STRUCTURALLY_UNAVAILABLE | POLICY_CHANGED => None,
        hive_core::disk_floor::DISK_FLOOR_CODE | hive_core::disk_floor::DISK_UNMEASURED_CODE => {
            Some(EndReason::DiskFloor)
        }
        _ => Some(EndReason::UsageStop),
    }
}

/// End a switch that is on because the usage monitor or the disk floor refused a claim; `None`
/// when the refusal leaves it on.
pub(super) fn end_for_refusal(
    record: &Record<'_>,
    switch: &Switch,
    code: &str,
    reason: &str,
) -> Result<Option<Ended>, String> {
    let Some(why) = refusal_end(code) else {
        return Ok(None);
    };
    end(
        record,
        Some(switch),
        why,
        format!("{code}: {reason}"),
        running(record)?,
    )
    .map(Some)
}

/// Record the overclock state on a slot result (`data.overclock`) and renew the lease after a
/// successful command of the switch's generation. Never changes the slot result itself.
pub(super) fn after_slot_command(
    record: &Record<'_>,
    status_only: bool,
    user_root: Option<&Path>,
    generation: Option<u32>,
    answer: &mut SessionResult,
) {
    if answer
        .data
        .as_ref()
        .is_some_and(|data| data.get("overclock").is_some())
    {
        return;
    }
    let checks = Checks {
        disk: true,
        user_root,
        usage_stop: None,
        renew: if status_only || answer.exit_code != 0 {
            None
        } else {
            generation
        },
    };
    let summary = match evaluate(record, &checks) {
        Ok(evaluation) => {
            answer.changed_paths.extend(evaluation.changed);
            match (evaluation.on, evaluation.ended) {
                (Some((switch, times)), _) => Some(json!({
                    "state": "on",
                    "id": switch.id,
                    "expires_at": switch.expires_at,
                    "lease_expires_at": format_utc(times.lease_expires_at),
                })),
                (None, Some(ended)) => Some(ended.json()),
                (None, None) => None,
            }
        }
        Err(error) => Some(json!({"state": "unknown", "error": error})),
    };
    if let Some(summary) = summary {
        if let Some(Value::Object(data)) = answer.data.as_mut() {
            data.insert("overclock".to_owned(), summary);
        } else if answer.data.is_none() {
            answer.data = Some(json!({ "overclock": summary }));
        }
    }
}

/// The ended-overclock fields a claim carries when overclock ended during it: the limit it
/// returned to is `setting_capacity`.
pub(super) fn attach_end(answer: &mut SessionResult, ended: &Ended, setting_capacity: u8) {
    answer.changed_paths.extend(ended.changed.iter().cloned());
    let mut summary = ended.json();
    summary["setting_capacity"] = json!(setting_capacity);
    if let Some(Value::Object(data)) = answer.data.as_mut() {
        data.insert("overclock".to_owned(), summary);
    }
}

/// Raise the history's peak after a claim while overclock is on.
pub(super) fn note_peak(record: &Record<'_>, switch: &Switch, workers: u32) -> Vec<String> {
    match read_history(record.root, &switch.id) {
        Some(mut history) if workers > history.peak_workers => {
            history.peak_workers = workers;
            write_history(record, &history).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

// ---- Commands ----

#[allow(clippy::too_many_arguments)]
fn result(
    action: Action,
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    message: String,
    changed_paths: Vec<String>,
    next_action: Option<String>,
    data: Value,
) -> SessionResult {
    SessionResult {
        schema_version: 1,
        action: action.result_name(),
        status,
        exit_code,
        code,
        message,
        changed_paths,
        evidence: Vec::new(),
        next_action,
        data: Some(data),
    }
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
                "overclock은 그대로 두기. 바뀐 것은 없음. 위에 나온 문제(손상된 기록 파일, 없는 폴더, 잘못된 옵션)를 고친 뒤 `hive overclock status` 명령으로 확인하기",
                "leave overclock as it is; nothing changed. Fix the problem the message names (a damaged record file, a missing folder or a wrong option), then check `hive overclock status`",
            )
            .to_owned(),
        ),
        data: None,
    }
}

/// The usage monitor as the current orchestrator sees it; `None` without an owner record.
fn usage_of(record: &Record<'_>, arguments: &Arguments) -> Result<Option<UsageView>, String> {
    let Some(owner) = record.current()?.and_then(|current| current.owner) else {
        return Ok(None);
    };
    Ok(Some(usage_view(&AutomaticRequest {
        target: &arguments.target,
        host: &owner.host,
        session_id: &owner.session_id,
        process_id: owner.process_id,
        user_root: arguments.user_root.as_deref(),
        kind: AutomaticKind::Slot,
        task_id: "overclock",
        run_id: None,
        account: None,
    })))
}

fn disk_percent(checkout: &Checkout) -> Option<u64> {
    crate::disk_space::measure(&checkout.target)
        .ok()
        .map(|measured| measured.space.free_percent())
}

struct View<'a> {
    /// The record folder relative to the main checkout.
    ledger: &'static str,
    on: Option<&'a (Box<Switch>, SwitchTimes)>,
    ended: Option<&'a Ended>,
    last: Option<History>,
    limit: &'a WorkerLimit,
    capacity: u8,
    workers: u32,
    usage: Option<&'a UsageView>,
    disk: Option<u64>,
}

fn data(view: &View<'_>) -> Value {
    let overclock = match (view.on, view.ended, &view.last) {
        (Some((switch, times)), _, _) => json!({
            "state": "on",
            "id": switch.id,
            "started_at": switch.started_at,
            "expires_at": switch.expires_at,
            "limit_seconds": switch.limit_seconds,
            "task_id": switch.task_id,
            "generation": switch.generation,
            "lease_expires_at": format_utc(times.lease_expires_at),
            "lease_renew_every_seconds": RENEW_EVERY_SECONDS,
            "end_conditions": EndReason::CONDITIONS.map(EndReason::as_str),
            "ended_at": Value::Null,
            "end_reason": Value::Null,
            "history_path": history_path(view.ledger, &switch.id),
        }),
        (None, ended, last) => {
            let history = ended
                .and_then(|ended| ended.history.clone())
                .or_else(|| last.clone());
            json!({
                "state": "off",
                "id": history.as_ref().map(|history| history.id.clone()),
                "started_at": history.as_ref().map(|history| history.started_at.clone()),
                "limit_seconds": history.as_ref().map(|history| history.limit_seconds),
                "task_id": history.as_ref().and_then(|history| history.task_id.clone()),
                "end_conditions": EndReason::CONDITIONS.map(EndReason::as_str),
                "ended_at": history.as_ref().and_then(|history| history.ended_at.clone()),
                "end_reason": ended.map(|ended| ended.reason.as_str()).or_else(|| {
                    history.as_ref().and_then(|history| history.end_reason.map(EndReason::as_str))
                }),
                "end_detail": ended.map(|ended| ended.detail.clone()).or_else(|| {
                    history.as_ref().and_then(|history| history.end_detail.clone())
                }),
                "peak_workers": history.as_ref().map(|history| history.peak_workers),
                "history_path": history.as_ref().map(|history| history_path(view.ledger, &history.id)),
            })
        }
    };
    let measurement_cap = view.usage.and_then(|usage| usage.measurement_cap);
    let usage_slots = view.usage.and_then(|usage| usage.slots);
    let effective_cap = if view.on.is_some() {
        measurement_cap
    } else {
        Some(usage_slots.map_or(view.capacity, |slots| slots.min(view.capacity)))
    };
    json!({
        "overclock": overclock,
        "workers": {
            "running": view.workers,
            "setting_cap": view.limit.limit,
            "effective_cap": effective_cap,
            "usage_monitor_state": view.usage.and_then(|usage| usage.state.clone()),
            "usage_monitor_slots": usage_slots,
            "measurement_cap": measurement_cap,
            "disk_free_percent": view.disk,
        },
    })
}

/// The newest history file, for `status` while off.
fn last_history(root: &Dir) -> Option<History> {
    let folder = root.open_dir(HISTORY_NAME).ok()?;
    let newest = names(&folder)
        .ok()?
        .into_iter()
        .filter(|name| {
            Path::new(name)
                .extension()
                .is_some_and(|extension| extension == "json")
        })
        .max()?;
    let bytes = read_bounded(&folder, &newest, HISTORY_LIMIT_BYTES).ok()??;
    serde_json::from_slice(&bytes).ok()
}

fn execute(action: Action, arguments: &Arguments, now: u64) -> Result<SessionResult, String> {
    let korean = arguments.korean();
    let checkout = resolve_checkout(&arguments.target)?;
    if action == Action::On && checkout.git_common.is_none() {
        return Ok(refused(
            action,
            "hive.overclock-not-available",
            either(
                korean,
                "Git 저장소가 아닌 폴더라 작업자가 1개뿐이므로 overclock으로 풀 상한이 없음",
                "this folder is not a Git repository: it has one writing worker, so overclock has nothing to lift",
            )
            .to_owned(),
            either(
                korean,
                "작업자 1개로 진행하기. overclock에는 Git 저장소가 필요함",
                "work with the one worker; overclock needs a Git repository",
            ),
        ));
    }
    let root = match open_record(&checkout) {
        Ok(root) => root,
        Err(problem) => return Ok(record_refusal(action, problem, korean)),
    };
    let _lock = match lock(&root) {
        Ok(lock) => lock,
        Err(problem) => return Ok(record_refusal(action, problem, korean)),
    };
    let record = Record::open(&checkout, &root, now)?;
    match action {
        Action::Off => off(&record, arguments),
        Action::Status => status(&record, arguments),
        Action::Renew => renew(&record, arguments),
        Action::On => on(&record, arguments),
    }
}

/// The slot record overclock lives in cannot be used: its own code, the reason and the next
/// step (OV170-235).
fn record_refusal(action: Action, problem: RecordProblem, korean: bool) -> SessionResult {
    let code = match problem.kind {
        RecordProblemKind::Unavailable => "hive.overclock-record-unavailable",
        RecordProblemKind::Locked => "hive.overclock-record-locked",
    };
    let (reason, next) = problem.words(korean);
    let message = either(
        korean,
        format!("{reason}. overclock은 바뀌지 않음"),
        format!("{reason}; overclock changed nothing"),
    );
    refused(action, code, message, &next)
}

fn refused(action: Action, code: &'static str, message: String, next: &str) -> SessionResult {
    result(
        action,
        "blocked",
        3,
        code,
        message,
        Vec::new(),
        Some(next.to_owned()),
        json!({"changed": false}),
    )
}

fn off(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let korean = arguments.korean();
    let limit =
        worker_limit(record.checkout, arguments.user_root.as_deref()).unwrap_or(WorkerLimit {
            limit: Some(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS),
            source: "default",
        });
    let capacity = record.checkout.capacity(&limit);
    let workers = running(record).unwrap_or(0);
    // `off` checks nothing else (OV170-088 3.4 escape hatch): a damaged switch is backed up
    // and removed too.
    let ended = match read_switch(record.root) {
        Read::Off => None,
        Read::Damaged(problem) => Some(end_damaged(record, &problem, workers)?),
        Read::On(switch, _) => Some(end(
            record,
            Some(&switch),
            EndReason::UserOff,
            "hive overclock off".to_owned(),
            workers,
        )?),
    };
    let view = View {
        ledger: record.checkout.ledger(),
        on: None,
        ended: ended.as_ref(),
        last: None,
        limit: &limit,
        capacity,
        workers,
        usage: None,
        disk: None,
    };
    let (message, changed) = match &ended {
        Some(ended) => (
            either(
                korean,
                format!(
                    "overclock을 끔(이유: {}). 새 작업자는 다시 {capacity}개까지이고, 일하는 작업자는 계속 진행",
                    ended.reason.words().0
                ),
                format!(
                    "overclock is off ({}); new workers are limited to {capacity} again and running workers go on",
                    ended.reason.as_str()
                ),
            ),
            ended.changed.clone(),
        ),
        None => (
            either(
                korean,
                "overclock은 이미 꺼져 있음",
                "overclock is already off",
            )
            .to_owned(),
            Vec::new(),
        ),
    };
    Ok(result(
        Action::Off,
        "success",
        0,
        "hive.overclock-off",
        message,
        changed,
        None,
        data(&view),
    ))
}

fn status(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let evaluation = evaluate(
        record,
        &Checks {
            disk: true,
            user_root: arguments.user_root.as_deref(),
            ..Checks::default()
        },
    )?;
    let limit = worker_limit(record.checkout, arguments.user_root.as_deref())?;
    let usage = usage_of(record, arguments)?;
    let view = View {
        ledger: record.checkout.ledger(),
        on: evaluation.on.as_ref(),
        ended: evaluation.ended.as_ref(),
        last: last_history(record.root),
        limit: &limit,
        capacity: record.checkout.capacity(&limit),
        workers: running(record)?,
        usage: usage.as_ref(),
        disk: disk_percent(record.checkout),
    };
    let korean = arguments.korean();
    let (code, message) = match (&evaluation.on, &evaluation.ended) {
        (Some(_), _) => (
            "hive.overclock-on",
            either(korean, "overclock이 켜져 있음", "overclock is on").to_owned(),
        ),
        (None, Some(ended)) => (
            "hive.overclock-ended",
            either(
                korean,
                format!("overclock이 방금 끝남(이유: {})", ended.reason.words().0),
                format!("overclock ended now ({})", ended.reason.as_str()),
            ),
        ),
        (None, None) => (
            "hive.overclock-off",
            either(korean, "overclock이 꺼져 있음", "overclock is off").to_owned(),
        ),
    };
    Ok(result(
        Action::Status,
        "success",
        0,
        code,
        message,
        evaluation.changed,
        None,
        data(&view),
    ))
}

fn renew(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let korean = arguments.korean();
    let current = record.current()?.map(|current| current.generation);
    let evaluation = evaluate(
        record,
        &Checks {
            disk: true,
            user_root: arguments.user_root.as_deref(),
            usage_stop: None,
            renew: current,
        },
    )?;
    let limit = worker_limit(record.checkout, arguments.user_root.as_deref())?;
    let view = View {
        ledger: record.checkout.ledger(),
        on: evaluation.on.as_ref(),
        ended: evaluation.ended.as_ref(),
        last: last_history(record.root),
        limit: &limit,
        capacity: record.checkout.capacity(&limit),
        workers: running(record)?,
        usage: None,
        disk: disk_percent(record.checkout),
    };
    if let Some((switch, times)) = &evaluation.on {
        return Ok(result(
            Action::Renew,
            "success",
            0,
            "hive.overclock-on",
            either(
                korean,
                format!(
                    "overclock 임대 기한: {}. {}분 안에 다시 갱신하기",
                    format_utc(times.lease_expires_at),
                    RENEW_EVERY_SECONDS / 60
                ),
                format!(
                    "the overclock lease runs to {}; renew again within {} minutes",
                    format_utc(times.lease_expires_at),
                    RENEW_EVERY_SECONDS / 60
                ),
            ),
            evaluation.changed.clone(),
            None,
            data(&View {
                on: Some(&(switch.clone(), *times)),
                ..view
            }),
        ));
    }
    let reason = evaluation.ended.as_ref().map_or(
        either(korean, "켜져 있지 않았음", "it was not on"),
        |ended| either(korean, ended.reason.words().0, ended.reason.as_str()),
    );
    Ok(result(
        Action::Renew,
        "blocked",
        3,
        "hive.overclock-off",
        either(
            korean,
            format!("overclock이 꺼져 있어(이유: {reason}) 아무것도 갱신하지 않음"),
            format!("overclock is off ({reason}); nothing was renewed"),
        ),
        evaluation.changed.clone(),
        Some(
            either(
                korean,
                "설정한 상한으로 돌아가고 overclock이 끝난 이유를 사용자에게 알리기. 다시 켜는 것은 사용자만 정함",
                "go back to the setting limit and tell the user why overclock ended; only the user turns it on again",
            )
            .to_owned(),
        ),
        data(&view),
    ))
}

/// Why `--task` names no running work: it is finished or unknown.
fn unusable_task(
    record: &Record<'_>,
    task_id: &str,
    korean: bool,
) -> Result<Option<SessionResult>, String> {
    let running = either(
        korean,
        "아직 진행 중인 작업을 적거나 --task를 빼기",
        "name a task that is still running, or leave out --task",
    );
    let (message, next) = match record.find_task(task_id)? {
        TaskRecord::Reserved(_) => return Ok(None),
        TaskRecord::Done(_) | TaskRecord::Trimmed(_) => (
            either(
                korean,
                format!("{task_id} 작업은 이미 끝남"),
                format!("task {task_id} already finished"),
            ),
            running,
        ),
        TaskRecord::Unknown => {
            match crate::autonomous_loop::loop_finished(&record.checkout.target, task_id) {
                Some(false) => return Ok(None),
                Some(true) => (
                    either(
                        korean,
                        format!("자율 루프 {task_id}은(는) 이미 멈춤"),
                        format!("autonomous loop {task_id} already stopped"),
                    ),
                    running,
                ),
                None => (
                    either(
                        korean,
                        format!("{task_id} 작업은 자리 기록에도 자율 루프에도 없음"),
                        format!(
                            "task {task_id} is neither in the slot record nor an autonomous loop"
                        ),
                    ),
                    either(
                        korean,
                        "자리 기록이나 `hive loop status`에 나오는 작업을 적거나 --task를 빼기",
                        "name a task the slot record or `hive loop status` knows, or leave out --task",
                    ),
                ),
            }
        }
    };
    Ok(Some(refused(
        Action::On,
        "hive.overclock-task-unknown",
        message,
        next,
    )))
}

#[allow(clippy::too_many_lines)]
fn on(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let korean = arguments.korean();
    let evaluation = evaluate(
        record,
        &Checks {
            disk: false,
            user_root: arguments.user_root.as_deref(),
            ..Checks::default()
        },
    )?;
    if evaluation.on.is_some() {
        return Ok(refused(
            Action::On,
            "hive.overclock-already-on",
            either(
                korean,
                "overclock이 이미 켜져 있어 아무것도 바꾸지 않음",
                "overclock is already on; nothing changed",
            )
            .to_owned(),
            either(
                korean,
                "바꾸려면 `hive overclock off`를 실행한 뒤 `hive overclock on`을 다시 실행해 끝나는 조건을 다시 보여 주기",
                "to change it, run `hive overclock off`, then `hive overclock on` again so its end conditions are shown again",
            ),
        ));
    }
    let Some(current) = record.current()?.filter(|current| current.owner.is_some()) else {
        return Ok(refused(
            Action::On,
            "hive.overclock-no-orchestrator",
            either(
                korean,
                "작업자 자리 기록을 맡은 지휘 세션이 없어 풀 작업자 상한이 없음",
                "no orchestrator holds the slot record, so there is no worker limit to lift",
            )
            .to_owned(),
            either(
                korean,
                "먼저 지휘를 시작한 뒤(`hive session slot takeover`) overclock 켜기",
                "start orchestrating first (`hive session slot takeover`), then turn overclock on",
            ),
        ));
    };
    if let Some(task_id) = &arguments.task {
        if let Some(refusal) = unusable_task(record, task_id, korean)? {
            return Ok(refusal);
        }
    }
    let user_root = arguments.user_root.as_deref();
    if let Some(stop) = disk_stop(record, user_root) {
        return Ok(refused(
            Action::On,
            "hive.overclock-blocked-disk",
            stop,
            either(
                korean,
                "먼저 디스크 공간을 비우기(`hive storage`, `hive prune --dry-run`). overclock은 디스크 여유 하한을 넘지 않음",
                "free disk space first (`hive storage`, `hive prune --dry-run`); overclock never passes the disk floor",
            ),
        ));
    }
    let mut usage = usage_of(record, arguments)?.unwrap_or_default();
    // Unknown usage is no limit reached (OV170-311): overclock turns on, and the first claim whose
    // reading shows a limit ends it.
    let unknown = usage
        .stop
        .take_if(|(code, _)| refusal_end(code).is_none())
        .map(|(code, _)| code);
    if unknown.is_some() {
        usage.state = Some(USAGE_UNKNOWN.to_owned());
    }
    if let Some((code, reason)) = &usage.stop {
        return Ok(refused(
            Action::On,
            "hive.overclock-blocked-usage",
            format!("{code}: {reason}"),
            either(
                korean,
                "사용량 모니터가 자동 작업을 허용할 때까지 기다리기. overclock은 그 제한을 넘지 않음",
                "wait until the usage monitor allows automatic work; overclock never passes that limit",
            ),
        ));
    }
    let limit = worker_limit(record.checkout, user_root)?;
    let limit_seconds = arguments.limit_seconds.unwrap_or(DEFAULT_LIMIT_SECONDS);
    let id = new_id(record.now, entropy());
    let switch = Switch::start(
        id,
        record.now,
        limit_seconds,
        arguments.task.clone(),
        current.generation,
        limit.limit,
    );
    let workers = running(record)?;
    let history = History::of(&switch, workers);
    let mut changed = vec![write_history(record, &history)?];
    if let Err(error) = create_file(record.root, SWITCH_NAME, &render(&switch)?) {
        let _ = open_or_create_directory(record.root, HISTORY_NAME).and_then(|folder| {
            folder
                .remove_file(history_file_name(&switch.id))
                .map_err(|error| error.to_string())
        });
        return Err(error);
    }
    changed.push(switch_path(record));
    let times = switch.times()?;
    let on = (Box::new(switch), times);
    let view = View {
        ledger: record.checkout.ledger(),
        on: Some(&on),
        ended: None,
        last: None,
        limit: &limit,
        capacity: record.checkout.capacity(&limit),
        workers,
        usage: Some(&usage),
        disk: disk_percent(record.checkout),
    };
    Ok(result(
        Action::On,
        "success",
        0,
        "hive.overclock-on",
        turned_on_words(
            limit_seconds / 60,
            unknown.as_deref(),
            usage.state.as_deref() == Some(USAGE_UNKNOWN),
            korean,
        ),
        changed,
        Some(either(
            korean,
            format!(
                "끝나는 조건을 하나씩 사용자에게 알리고, 지휘하는 동안 적어도 {}분마다 `hive overclock renew` 실행하기",
                RENEW_EVERY_SECONDS / 60
            ),
            format!(
                "tell the user each end condition, then run `hive overclock renew` at least every {} minutes while orchestrating",
                RENEW_EVERY_SECONDS / 60
            ),
        )),
        data(&view),
    ))
}

/// The message of a successful `on`: how long, and what unknown usage means for claims.
fn turned_on_words(
    minutes: u64,
    refused: Option<&str>,
    usage_unknown: bool,
    korean: bool,
) -> String {
    let usage = match refused {
        Some(code) => either(
            korean,
            format!(". 지금은 자리 예약이 거부됨({code})"),
            format!(". Claims are refused for now ({code})"),
        ),
        None if usage_unknown => either(
            korean,
            ". 지금 사용량을 알 수 없음. 자리 예약은 계속되고, 한도에 닿은 값이 처음 재어지면 overclock이 끝남",
            ". Usage is not known now; claims go on, and the first reading that shows a limit ends overclock",
        )
        .to_owned(),
        None => String::new(),
    };
    either(
        korean,
        format!("overclock을 {minutes}분 동안 켬. 끝나는 조건을 모두 사용자에게 알리기{usage}"),
        format!("overclock is on for {minutes} minutes; tell the user every end condition{usage}"),
    )
}

/// Four hex digits for the switch ID, from the clock's nanoseconds and the process.
fn entropy() -> u16 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    let digest = hive_core::sha256_digest(format!("{nanos}-{}", std::process::id()).as_bytes());
    let hex = digest.trim_start_matches("sha256:");
    u16::from_str_radix(hex.get(..4).unwrap_or("0"), 16).unwrap_or(0)
}

// ---- Human output ----

fn local_minute(at: u64) -> String {
    let offset = hive_core::workspace::local_offset_minutes().unwrap_or(0);
    hive_core::workspace::local_minute_at(at, offset)
}

fn hours_words(seconds: u64, korean: bool) -> String {
    let (hours, minutes) = (seconds / 3_600, seconds % 3_600 / 60);
    match (korean, hours, minutes) {
        (true, 0, minutes) => format!("{minutes}분"),
        (true, hours, 0) => format!("{hours}시간"),
        (true, hours, minutes) => format!("{hours}시간 {minutes}분"),
        (false, 0, minutes) => format!("{minutes} minutes"),
        (false, 1, 0) => "1 hour".to_owned(),
        (false, hours, 0) => format!("{hours} hours"),
        (false, hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

fn cap_words(cap: &Value) -> String {
    cap.as_u64()
        .map_or_else(|| "∞".to_owned(), |cap| cap.to_string())
}

fn usage_words(state: &Value, korean: bool) -> String {
    let state = state.as_str();
    match (state, korean) {
        (Some("normal" | "large-now"), true) => "평소".to_owned(),
        (Some("normal" | "large-now"), false) => "normal".to_owned(),
        (Some("small-only"), true) => "작은 작업만".to_owned(),
        (Some("defer-large"), true) => "큰 작업 미룸".to_owned(),
        (Some(USAGE_UNKNOWN), true) => "아직 모름".to_owned(),
        (Some(USAGE_UNKNOWN), false) => "not known yet".to_owned(),
        (Some(other), _) => other.to_owned(),
        (None, true) => "고정 상한 방식".to_owned(),
        (None, false) => "fixed limit".to_owned(),
    }
}

/// The end-condition lines of `on`, in the user's language.
fn condition_lines(overclock: &Value, workers: &Value, korean: bool) -> Vec<String> {
    let expires = overclock["expires_at"]
        .as_str()
        .and_then(hive_core::overclock::parse_utc)
        .unwrap_or_default();
    let limit = overclock["limit_seconds"].as_u64().unwrap_or_default();
    let disk = workers["disk_free_percent"]
        .as_u64()
        .map_or_else(|| "?".to_owned(), |percent| percent.to_string());
    let usage = usage_words(&workers["usage_monitor_state"], korean);
    let task = overclock["task_id"].as_str();
    let lease = LEASE_SECONDS / 60;
    if korean {
        vec![
            format!(
                "- 시간 제한: {} 뒤({}, 이 컴퓨터 시각)",
                hours_words(limit, true),
                local_minute(expires)
            ),
            task.map_or_else(
                || "- 지휘가 끝날 때".to_owned(),
                |task| format!("- 작업 완료: {task}"),
            ),
            "- 사용자가 끌 때: hive overclock off".to_owned(),
            format!("- 디스크 여유 공간이 전체의 10% 아래로 내려갈 때(지금 {disk}%)"),
            format!(
                "- 자동 작업 제한(속도 조절 숫자는 풀리지만 기준선은 그대로. 지금 상태: {usage})"
            ),
            format!("- 지휘 세션이 {lease}분 동안 살아 있다는 신호를 보내지 않을 때"),
            "- 지휘 세션이 바뀔 때".to_owned(),
        ]
    } else {
        vec![
            format!(
                "- time limit: in {} ({} local time)",
                hours_words(limit, false),
                local_minute(expires)
            ),
            task.map_or_else(
                || "- the orchestration ends".to_owned(),
                |task| format!("- task done: {task}"),
            ),
            "- you turn it off: hive overclock off".to_owned(),
            format!("- free disk space falls below 10% of the drive (now {disk}%)"),
            format!("- the automatic work limit (the pacing slot count is lifted, the threshold is not; now: {usage})"),
            format!("- the orchestrator sends no keep-alive for {lease} minutes"),
            "- another orchestrator takes over".to_owned(),
        ]
    }
}

fn ended_lines(overclock: &Value, workers: &Value, korean: bool) -> String {
    let reason = overclock["end_reason"]
        .as_str()
        .and_then(EndReason::parse)
        .map_or(("알 수 없음", "unknown"), EndReason::words);
    let started = overclock["started_at"]
        .as_str()
        .and_then(hive_core::overclock::parse_utc);
    let ended = overclock["ended_at"]
        .as_str()
        .and_then(hive_core::overclock::parse_utc);
    let ran = started
        .zip(ended)
        .map_or(0, |(started, ended)| ended.saturating_sub(started));
    let ran = format!("{}h {}m", ran / 3_600, ran % 3_600 / 60);
    let ran_ko = ran.replace('h', "시간").replace('m', "분");
    let peak = overclock["peak_workers"].as_u64().unwrap_or_default();
    let cap = cap_words(&workers["effective_cap"]);
    let running = workers["running"].as_u64().unwrap_or_default();
    let over = workers["effective_cap"]
        .as_u64()
        .is_some_and(|cap| running >= cap);
    if korean {
        let mut text = format!(
            "overclock 꺼짐(이유: {}). 사용 시간 {ran_ko}, 가장 많을 때 작업자 {peak}개.\n  새 작업자 상한은 다시 {cap}개.",
            reason.0
        );
        if over {
            let _ = write!(
                text,
                " 지금 {running}개가 일하는 중이라 {cap}개 아래로 줄 때까지 새 작업자 0개."
            );
        }
        text
    } else {
        let mut text = format!(
            "Overclock off (reason: {}). Ran {ran}, peak {peak} workers.\n  New workers are limited to {cap} again.",
            reason.1
        );
        if over {
            let _ = write!(
                text,
                " {running} are running, so no new worker starts until fewer than {cap} remain."
            );
        }
        text
    }
}

/// The human text of an `hive overclock` result; `None` keeps the generic rendering.
pub(crate) fn human(value: &Value, korean: bool) -> Option<String> {
    let action = value["action"].as_str()?;
    if !action.starts_with("Overclock")
        || value["exit_code"] != 0 && value["code"] != "hive.overclock-off"
    {
        return None;
    }
    let data = &value["data"];
    let overclock = &data["overclock"];
    let workers = &data["workers"];
    let setting = cap_words(&workers["setting_cap"]);
    if overclock["state"] == "on" {
        if action != "OverclockOn" {
            let left = overclock["expires_at"]
                .as_str()
                .and_then(hive_core::overclock::parse_utc)
                .map_or(0, |expires| expires.saturating_sub(now()));
            let lease = overclock["lease_expires_at"].as_str().unwrap_or("?");
            return Some(if korean {
                format!(
                    "overclock 켜진 상태. 남은 시간 {}, 임대 기한 {lease}, 지금 작업자 {}개(설정 상한 {setting}개는 풀린 상태, 실제 상한 {}).",
                    hours_words(left, true),
                    workers["running"],
                    cap_words(&workers["effective_cap"]),
                )
            } else {
                format!(
                    "Overclock on. {} left, lease until {lease}, {} workers running (the setting limit of {setting} is lifted; actual limit {}).",
                    hours_words(left, false),
                    workers["running"],
                    cap_words(&workers["effective_cap"]),
                )
            });
        }
        let lines = condition_lines(overclock, workers, korean);
        let record = overclock["history_path"].as_str().unwrap_or("");
        return Some(if korean {
            format!(
                "overclock 켜진 상태: 작업자 수 제한(설정 {setting}개) 잠시 해제.\n  끝나는 때(하나라도 먼저 오면 끝):\n  {}\n  끝나도 이미 일하는 작업자는 계속 진행, 새 작업자만 다시 {setting}개까지.\n  기록: {record}",
                lines.join("\n  ")
            )
        } else {
            format!(
                "Overclock on: the worker limit (setting: {setting}) is lifted for now.\n  It ends at the first of:\n  {}\n  Running workers are not stopped when it ends; new workers go back to the limit of {setting}.\n  Record: {record}",
                lines.join("\n  ")
            )
        });
    }
    let just_ended = action == "OverclockOff"
        && !value["changed_paths"].as_array().is_none_or(Vec::is_empty)
        || value["code"] == "hive.overclock-ended";
    if just_ended && overclock["end_reason"].is_string() {
        return Some(ended_lines(overclock, workers, korean));
    }
    let cap = cap_words(&workers["effective_cap"]);
    let mut text = if action == "OverclockOff" {
        if korean {
            format!("overclock 이미 꺼짐. 작업자 상한 {cap}개(설정값 {setting}개).")
        } else {
            format!("Overclock is already off. Worker limit {cap} (setting {setting}).")
        }
    } else if korean {
        format!("overclock 꺼진 상태. 작업자 상한 {cap}개(설정값 {setting}개).")
    } else {
        format!("Overclock off. Worker limit {cap} (setting {setting}).")
    };
    if let (Some(started), Some(ended), Some(reason)) = (
        overclock["started_at"]
            .as_str()
            .and_then(hive_core::overclock::parse_utc),
        overclock["ended_at"]
            .as_str()
            .and_then(hive_core::overclock::parse_utc),
        overclock["end_reason"].as_str().and_then(EndReason::parse),
    ) {
        let (ko, en) = reason.words();
        let (from, to) = (local_minute(started), local_minute(ended));
        let to = to.get(11..).unwrap_or("");
        let _ = if korean {
            write!(text, "\n  마지막 사용: {from}–{to}, 끝난 이유: {ko}.")
        } else {
            write!(text, "\n  Last used: {from}–{to}, ended: {en}.")
        };
    }
    if action == "OverclockRenew" {
        text.push_str(if korean {
            "\n  임대를 갱신하지 않았습니다. 설정 상한으로 돌아가고 끝난 이유를 사용자에게 알리세요."
        } else {
            "\n  Nothing was renewed. Go back to the setting limit and tell the user why it ended."
        });
    }
    Some(text)
}

/// The one line a refused slot claim adds when overclock just ended.
pub(crate) fn slot_notice(value: &Value, korean: bool) -> Option<String> {
    let overclock = &value["data"]["overclock"];
    let reason = overclock["ended_reason"]
        .as_str()
        .and_then(EndReason::parse)?;
    let (ko, en) = reason.words();
    let cap = overclock["setting_capacity"]
        .as_u64()
        .map_or_else(String::new, |cap| format!(" {cap}"));
    Some(if korean {
        format!("overclock이 끝나 상한{cap}으로 돌아옴(이유: {ko}).")
    } else {
        format!("Overclock ended, so the limit is back{cap} (reason: {en}).")
    })
}

#[cfg(test)]
#[path = "overclock_tests.rs"]
mod tests;
