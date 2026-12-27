//! `hive loop start|status|record|stop`: autonomous loop records inside the pinned project.
//!
//! Hive prepares records and host continuation guidance only. It never launches a host or
//! worker process, never calls a provider and never waits, except `hive loop wait`, a model-free
//! poll of one decision message (OV170-075): Claude continues with its official
//! `/loop` or scheduled tasks inside the interactive host, and Codex runs as an official
//! non-interactive worker through a host-owned handler. Antigravity and Gemini are never
//! loop workers (Google's Antigravity terms). Each exit writes a loop report.
mod decision;
#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod parallel_tests;
#[cfg(test)]
mod usage_wait_tests;

use crate::run::{parse_options, read_explicit_file, required, FileSnapshot, PinnedTarget};
use hive_core::autonomous_loop::{
    cancel_proof, floor_hits, morning_report, recover, usage_blocked_hosts_by,
    usage_resume_not_before_by, usage_resume_with, AutoGate, DecisionPoint, FloorKind, LoopBudget,
    LoopEvent, LoopFloor, LoopGoal, LoopInput, LoopMode, LoopRun, LoopStatus, PauseReason,
    ReceiptKey, ResetWait, Scorecard, StopReason, UsagePause, UsageReading, UsageResume,
    CANCEL_RECEIPT, LOOP_SCHEMA_VERSION, WORKER_RECEIPT,
};
use hive_core::roster::Roster;
use hive_core::sha256_digest;
use hive_core::usage_policy::auto::{AutoDecision, AutoState, AutoWindow, FloorSource};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const LOOPS_ROOT: &str = ".hive/loops";
const MAX_FILE_BYTES: usize = 256 * 1024;
const RECEIPT_LEASE_SECONDS: u64 = 15 * 60;
/// Most receipt files `status --receipts` reads from one folder.
const MAX_RECEIPT_FILES: usize = 256;
/// A usage measurement older than this is not used for the floor.
const USAGE_FRESH_SECONDS: u64 = 15 * 60;
/// An `auto` answer for automatic work rests only on a reading this fresh (the short
/// pre-check age), never on the 15-minute one (design "감지기").
const AUTO_FRESH_SECONDS: u64 = 120;

pub(crate) const USAGE: &str = "\
Autonomous loop records: work runs until it is done, not only at night. Hive prepares
envelopes and guidance only; the host runs every model.

USAGE:
    hive loop start --goal <goal.md> --scorecard <scorecard.json> [--loop <id>] [--mode single|parallel] --target <dir> [--output json]
    hive loop status --loop <id> [--receipts <dir>] --target <dir> [--output json]
    hive loop record --loop <id> --event <event.json> [--user-root <dir>] --target <dir> [--output json]
    hive loop stop --loop <id> [--cancel-receipt <host-receipt.json|dir>] --target <dir> [--output json]
    hive loop ask --loop <id> --decision <id> --target <dir> [--output json]
    hive loop answer --loop <id> --decision <id> --target <dir> [--output json]
    hive loop wait --loop <id> --decision <id> [--interval <seconds>] --target <dir> [--output json]
    hive loop resume --loop <id> --decision <id> --choice <label-or-emoji> --target <dir> [--output json]
    hive loop resume --loop <id> [--user-root <dir>] --target <dir> [--output json]

scorecard.json holds {\"scorecard\":{\"items\":[...]},\"budget\":{...},\"decision_points\":[...]}.
An event is one host report: continued, planned, receipt, receipt-missing, checked, critiqued,
or {\"event\":\"judge\",\"remaining_percent\":N,\"host\":\"claude\",\"irreversible_next\":\"<decision>\"}.
Hive reads its own clock and the measured usage (Aither) itself; a host receipt must carry the
fingerprint that status shows for the iteration in flight.
The loop commits only to loop/<id>; push, merge and release need a person.

Critique: another provider is preferred when it is usable; otherwise a fresh same-provider
critic (a separate session or subagent, the advisor role model, given only the results and
check outputs) critiques. No loop stops because no other provider is available. continued
takes \"conductor_id\", receipt and task-receipt take \"worker_id\", critiqued takes
\"critic_id\". A critic whose id equals a worker or the conductor is refused (self-review),
and a same-provider critique without those ids is refused as uncertain. The report shows
cross-provider or same-provider-fresh-context per iteration.

--mode parallel (default single): each iteration is one slot batch of up to 3 tasks on the
host provider. planned-tasks names the task ids, each task returns one task-receipt (or
task-closed with cancelled, blocked or uncertain), and a receipt carries its \"task_id\". A
second receipt for the same (iteration, task) pair is refused. One uncertain task closes the
iteration as incomplete, outside progress; nothing reruns automatically. stop with a folder of
cancel receipts marks those tasks cancelled and the other running tasks uncertain.

Decision requests (needs \"decision_channel\" in scorecard.json): ask posts one Discord
message per decision with one reaction per option; answer polls only that message. Only a
reaction by an allowed user answers; channel messages are ignored and the first valid answer
is final. With no answer by the deadline, the loop continues independent work or pauses.
The bot token is read only from HIVE_DISCORD_BOT_TOKEN, the one Hive Discord bot.
decision_channel.channel_id is optional: without it, requests use the saved Discord
\"decision\" route (its own channel, else the default channel); with no channel at all
ask reports channel-not-configured and never calls Discord.
decision_channel.allowed_user_ids is optional too: without it, the people saved by
hive discord register answer; with nobody saved, ask reports users-not-configured and
never calls Discord.

No answer in time (saved in setup as usage_monitor.discord.no_reply_mode):
  auto (default)  the agent that starts the loop chooses per loop with
                  decision_channel.on_timeout: \"pause\" for important or irreversible
                  decisions, \"independent-work\" otherwise (absent = independent-work).
  manual          every request pauses: from ask until the answer, hold all work, start
                  no background agents and run hive loop wait.
  independent     every request keeps working on items that do not need the answer.
While a \"pause\" request waits (manual, or auto with on_timeout \"pause\"), ask returns
hold_work: true and record refuses continued, planned and critiqued events with
hive.loop-decision-holding. wait polls only that message every --interval seconds
(default 30, 10 to 300) with no model call and ends at the answer or the deadline.
A loop paused by the deadline ignores later reactions; when the person answers in the AI
agent session, resume records that answer and runs the loop again.
decision_channel.timeout_seconds is optional: without it the saved decision_wait_seconds
applies, else 1800; the saved value is the maximum, so a longer loop value is cut to it.
A provider with autonomous_loop = \"deny\" in roster.toml [providers.<name>] gets no loop
work.

Usage-floor pause: a loop stopped at the usage floor resumes only after the blocked limits
reset. Three floors apply and the strictest one wins: the loop budget's usage_floor_percent
(every limit), the weekly floor (long limits; the stricter of the auto floor and your weekly
threshold) and a project threshold, which raises the weekly floor. The pause names the floor it met (usage_pause.binding_floor). status shows usage_resume: the
target time is the latest reset among the limits at or under their floor; after it, every
fresh reading must be at or above min(floor + 5, 100) and the weekly limit must be read.
Readings come only from Hive's usage monitor (Aither). resume without --decision resumes a
ready pause and sends one Discord loop notice. A loop a person stopped, one that met a
budget or stop condition, and one past budget.deadline_unix_seconds never resume. Paused
time does not count toward max_wall_seconds.

Reset wait: when a continued event finds auto answering wait-reset, no
iteration starts and the loop pauses with usage_pause.reason auto-wait-reset until the
5-hour limit's reset time. It resumes only when that time has passed, a fresh reading
confirms the reset (the official recovery signal first, otherwise a new reset time) and auto
no longer answers wait-reset or a block; otherwise status reports why, a wrong reset time
included. The loop does not wait when its deadline comes first (the continuation is refused
and nothing changes). Waiting makes no model call: keep the official /loop or scheduled task
waking, or resume by hand.
";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScorecardFile {
    scorecard: Scorecard,
    budget: LoopBudget,
    #[serde(default)]
    decision_points: Vec<DecisionPoint>,
    #[serde(default)]
    decision_channel: Option<hive_core::loop_decision::DecisionChannel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JudgeEvent {
    #[allow(dead_code)]
    event: String,
    #[serde(default)]
    remaining_percent: Option<u8>,
    #[serde(default)]
    irreversible_next: Option<String>,
    /// Host whose remaining usage `remaining_percent` reports (`claude` or `codex`), so a
    /// usage-floor pause waits for that host's own readings (OV170-008).
    #[serde(default)]
    host: Option<String>,
}

fn now() -> u64 {
    if std::env::var_os("HIVE_TEST_CLOCK").is_some() {
        if let Some(value) = std::env::var("HIVE_TEST_NOW")
            .ok()
            .and_then(|value| value.parse().ok())
        {
            return value;
        }
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// Overclock `--task` (OV170-197): `None` when no loop has this ID, `Some(true)` once it stopped.
pub(crate) fn loop_finished(target: &Path, loop_id: &str) -> Option<bool> {
    let target = PinnedTarget::open(target).ok()?;
    let (_, run, _) = load(&target, loop_id).ok()?;
    Some(!matches!(run.status, LoopStatus::Running))
}

/// Whether the first argument names an autonomous-loop subcommand.
pub(crate) fn handles(arguments: &[String]) -> bool {
    matches!(
        arguments.first().map(String::as_str),
        Some("start" | "status" | "record" | "stop" | "ask" | "answer" | "wait" | "resume")
    )
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.iter().any(|argument| argument == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (value, code) = match execute(arguments) {
        Ok(value) => {
            // A refusal or an unreachable Discord reports its own non-zero exit code.
            let code = value["exit_code"]
                .as_u64()
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(0);
            (value, ExitCode::from(code))
        }
        Err(message) => (
            json!({"schema_version":1,"action":"AutonomousLoop","status":"error","exit_code":2,
                   "code":"hive.loop-invalid-input","message":message}),
            ExitCode::from(2),
        ),
    };
    if !crate::human_output::emit_if_human(&value) {
        println!("{value}");
    }
    code
}

fn execute(arguments: &[String]) -> Result<Value, String> {
    let command = arguments.first().map_or("", String::as_str);
    let options = parse_options(
        &arguments[1..],
        &[
            "--target",
            "--goal",
            "--scorecard",
            "--loop",
            "--event",
            "--receipts",
            "--cancel-receipt",
            "--user-root",
            "--decision",
            "--interval",
            "--choice",
            "--mode",
        ],
    )
    .map_err(|error| error.message().to_owned())?;
    let target = PinnedTarget::open(Path::new(
        required(&options, "--target").map_err(|e| e.message().to_owned())?,
    ))
    .map_err(|error| error.message().to_owned())?;
    match command {
        "start" => start(&target, &options),
        "status" => status(&target, &options),
        "record" => record(&target, &options),
        "stop" => stop(&target, &options),
        "ask" => decision::ask(&target, &options),
        "answer" => decision::answer(&target, &options),
        "wait" => decision::wait(&target, &options),
        "resume" if option(&options, "--decision").is_none() => {
            if option(&options, "--choice").is_some() {
                return Err("--choice answers a decision; add --decision <id>".to_owned());
            }
            usage_reset_resume(&target, &options)
        }
        "resume" => decision::resume(&target, &options),
        _ => {
            Err("loop requires start, status, record, stop, ask, answer, wait or resume".to_owned())
        }
    }
}

fn option<'a>(options: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    options
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value)
}

/// Receipt files of one folder, sorted and bounded.
fn receipt_files(directory: &str) -> Result<Vec<PathBuf>, String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    entries.sort();
    entries.truncate(MAX_RECEIPT_FILES);
    Ok(entries)
}

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    read_explicit_file(Path::new(path), MAX_FILE_BYTES).map_err(|error| error.message().to_owned())
}

fn loop_path(loop_id: &str, name: &str) -> PathBuf {
    Path::new(LOOPS_ROOT).join(loop_id).join(name)
}

fn json_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn write(
    target: &PinnedTarget,
    path: &Path,
    bytes: &[u8],
    expected: &FileSnapshot,
) -> Result<(), String> {
    target
        .ensure_owned_parent(path, Path::new(LOOPS_ROOT))
        .map_err(|error| error.message().to_owned())?;
    target
        .publish(path, expected, bytes)
        .map(|_| ())
        .map_err(|error| error.message().to_owned())
}

fn load(
    target: &PinnedTarget,
    loop_id: &str,
) -> Result<(LoopInput, LoopRun, FileSnapshot), String> {
    if !loop_id
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || loop_id.is_empty()
    {
        return Err("loop id must be a lowercase slug".into());
    }
    let read = |name: &str| -> Result<Vec<u8>, String> {
        target
            .read_optional(&loop_path(loop_id, name), MAX_FILE_BYTES)
            .map_err(|error| error.message().to_owned())?
            .ok_or_else(|| format!("no autonomous loop named {loop_id}"))
    };
    let input: LoopInput =
        serde_json::from_slice(&read("input.json")?).map_err(|error| error.to_string())?;
    input.validate()?;
    let run_bytes = read("run.json")?;
    let run: LoopRun = serde_json::from_slice(&run_bytes).map_err(|error| error.to_string())?;
    if run.input_digest != input.digest()? || run.loop_id != loop_id {
        return Err("loop records do not belong together".into());
    }
    Ok((input, run, FileSnapshot::File(run_bytes)))
}

fn report(
    target: &PinnedTarget,
    run: &LoopRun,
    input: &LoopInput,
    remaining: Option<u8>,
) -> Result<String, String> {
    let korean = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
    let text = morning_report(run, input, korean, remaining);
    let path = loop_path(&run.loop_id, "report.md");
    let current = target
        .snapshot(&path)
        .map_err(|error| error.message().to_owned())?;
    if !matches!(&current, FileSnapshot::File(bytes) if bytes == text.as_bytes()) {
        write(target, &path, text.as_bytes(), &current)?;
    }
    Ok(text)
}

/// The receipt a host returns for the iteration in flight, with the fingerprint to copy. A
/// parallel iteration lists one receipt per running task (OV170-159).
fn receipt_template(run: &LoopRun, kind: &str) -> Value {
    let tasks = run.task_receipt_fingerprints(kind);
    if !tasks.is_empty() {
        let key = run
            .iterations
            .last()
            .map_or("", |last| last.dedupe_key.as_str());
        let host = run
            .iterations
            .last()
            .map_or("", |last| last.worker.as_str());
        return Value::Array(
            tasks
                .into_iter()
                .map(|(task_id, fingerprint)| {
                    json!({
                        "schema_version": hive_core::host_receipt::HOST_RECEIPT_SCHEMA_VERSION,
                        "kind": kind, "scope_id": run.loop_id, "dedupe_key": key, "host": host,
                        "task_id": task_id, "fingerprint": fingerprint,
                    })
                })
                .collect(),
        );
    }
    match (run.open_receipt(), run.receipt_fingerprint(kind)) {
        (Some((key, host)), Some(fingerprint)) => json!({
            "schema_version": hive_core::host_receipt::HOST_RECEIPT_SCHEMA_VERSION,
            "kind": kind, "scope_id": run.loop_id, "dedupe_key": key, "host": host,
            "fingerprint": fingerprint,
        }),
        _ => Value::Null,
    }
}

/// Autonomous-loop policy per provider from `roster.toml` (OV170-005). Loading fails closed.
fn roster(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Roster, String> {
    let user = option(options, "--user-root")
        .map(PathBuf::from)
        .or_else(|| crate::user_install::resolve_user_root_path().ok());
    let project = target.requested_path();
    Roster::load(user.as_deref().unwrap_or(project), project)
}

fn guidance(run: &LoopRun, roster: &Roster) -> Value {
    let claude = roster.autonomous_loop_allowed("claude");
    let codex = roster.autonomous_loop_allowed("codex");
    json!({
        "worker_receipt": receipt_template(run, WORKER_RECEIPT),
        "claude": if claude { format!("In the interactive Claude host, continue with the official /loop or a scheduled task. Each iteration: read `hive loop status --loop {id}`, plan, record events with `hive loop record`, poll waiting decisions with `hive loop answer`, and stop when status is stopped.", id = run.loop_id) } else { "Claude is denied autonomous-loop work by roster.toml; do not schedule or continue it.".to_owned() },
        "codex": if codex { "A host-owned handler runs `codex exec` with the plan envelope and records the receipt with `hive loop record`." } else { "Codex is denied autonomous-loop work by roster.toml; no envelope is prepared for it." },
        "autonomous_loop": {"claude": if claude { "allow" } else { "deny" }, "codex": if codex { "allow" } else { "deny" }},
        "usage_resume": {
            "claude": "After a usage-floor or auto-wait-reset pause, keep the official /loop or scheduled task waking; when status shows usage_resume.state = ready, run `hive loop resume --loop <id> --target .` and continue.",
            "codex": "Codex CLI has no verified built-in schedule, so Hive only notifies: usage recovered, resume manually.",
        },
        "schedule_limits": {
            "claude": "Claude's /loop and session scheduled tasks run only while the interactive Claude session stays open; idle rules and expiry follow the installed Claude Code version's documentation. Hive never extends, recreates or restarts an expired or closed schedule.",
            "codex": "Codex CLI has no verified built-in schedule; Hive claims no schedule support for it. Only a host-owned handler starts a Codex worker.",
        },
        "critique": "Prefer another provider when it is usable; otherwise use a fresh same-provider critic: a separate session or subagent that is neither a worker nor the conductor, on the advisor role model, given only the results and check outputs. Record critic_id, worker_id and conductor_id. No loop stops because no other provider is available.",
        "mode": run.mode.as_str(),
        "parallel": (run.mode == LoopMode::Parallel).then_some("Each iteration is one slot batch of up to 3 tasks on the host provider. Record planned-tasks, then one task-receipt or task-closed per task. When a scheduled wake-up continues this loop, read the slot records and continue from them; you do not need to call the Skill again. Reconcile uncertain tasks before the next iteration; nothing reruns automatically."),
        "next_dedupe_key": run.next_dedupe_key(),
        "branch": run.branch,
        "launched_processes": 0,
    })
}

fn start(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    // OV170-044: a loop belongs to a Hive project; it never creates `.hive/` itself.
    if !std::fs::symlink_metadata(target.requested_path().join(".hive"))
        .is_ok_and(|meta| meta.is_dir())
    {
        return Err(
            "this folder has no .hive/; set the project up with Hive before starting a loop"
                .to_owned(),
        );
    }
    let roster = roster(target, options)?;
    let goal_bytes = read_file(option(options, "--goal").ok_or("--goal is required")?)?;
    let goal_text =
        String::from_utf8(goal_bytes.clone()).map_err(|_| "goal document must be UTF-8")?;
    let title = goal_text
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .unwrap_or("Autonomous loop goal")
        .trim()
        .to_owned();
    let acceptance: Vec<String> = goal_text
        .lines()
        .filter_map(|line| line.strip_prefix("- "))
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .take(32)
        .collect();
    let file: ScorecardFile = serde_json::from_slice(&read_file(
        option(options, "--scorecard").ok_or("--scorecard is required")?,
    )?)
    .map_err(|error| format!("invalid scorecard file: {error}"))?;
    let digest = sha256_digest(&goal_bytes);
    let loop_id = option(options, "--loop").map_or_else(
        || format!("loop-{}", &digest["sha256:".len().."sha256:".len() + 12]),
        str::to_owned,
    );
    let mode = option(options, "--mode")
        .map(LoopMode::parse)
        .transpose()?
        .unwrap_or_default();
    let input = LoopInput {
        schema_version: LOOP_SCHEMA_VERSION,
        goal: LoopGoal {
            goal_id: loop_id.clone(),
            title,
            document_digest: digest,
            acceptance,
        },
        scorecard: file.scorecard,
        budget: file.budget,
        decision_points: file.decision_points,
        decision_channel: file.decision_channel,
        mode,
    };
    let run = LoopRun::start(&loop_id, &input, now())?;
    let input_path = loop_path(&loop_id, "input.json");
    let run_path = loop_path(&loop_id, "run.json");
    let snapshot = |path: &Path| {
        target
            .snapshot(path)
            .map_err(|error| error.message().to_owned())
    };
    let existing_input = snapshot(&input_path)?;
    // OV170-044: an input without its run record is a start that failed midway; the name is
    // not locked by it, and the new start replaces it.
    if !matches!(snapshot(&run_path)?, FileSnapshot::Missing) {
        return Err(format!(
            "autonomous loop {loop_id} already exists; use status or stop"
        ));
    }
    write(target, &input_path, &json_bytes(&input)?, &existing_input)?;
    write(
        target,
        &run_path,
        &json_bytes(&run)?,
        &FileSnapshot::Missing,
    )?;
    let report = report(target, &run, &input, None)?;
    Ok(
        json!({"schema_version":1,"action":"AutonomousLoop","status":"success","exit_code":0,
        "code":"hive.loop-started","message":"autonomous loop prepared; the host continues it",
        "data":{"loop":run,"continuation":guidance(&run, &roster),"report":report}}),
    )
}

fn status(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    let loop_id = option(options, "--loop").ok_or("--loop is required")?;
    let (input, run, _) = load(target, loop_id)?;
    let roster = roster(target, options)?;
    // OV170-042: a receipt counts only when its content matches the run record; a file name
    // or a file's mere presence proves nothing.
    let mut receipts: BTreeSet<ReceiptKey> = BTreeSet::new();
    let mut rejected = Vec::new();
    if let Some(directory) = option(options, "--receipts") {
        for path in receipt_files(directory)? {
            let name = path
                .file_name()
                .map_or_default(|name| name.to_string_lossy().into_owned());
            let checked =
                read_explicit_file(&path, hive_core::host_receipt::MAX_HOST_RECEIPT_BYTES)
                    .map_err(|error| error.message().to_owned())
                    .and_then(|bytes| run.validate_receipt(WORKER_RECEIPT, &bytes));
            match checked {
                Ok(receipt) => {
                    receipts.insert((receipt.dedupe_key, receipt.task_id));
                }
                Err(reason) => rejected.push(json!({"file": name, "reason": reason})),
            }
        }
    }
    let now = now();
    let recovery = recover(&run, &receipts, now, RECEIPT_LEASE_SECONDS);
    let (elapsed, exceeded) = run.time_budget(&input, now);
    let report = report(target, &run, &input, None)?;
    Ok(
        json!({"schema_version":1,"action":"AutonomousLoop","status":"success","exit_code":0,
        "code":"hive.loop-status","message":if exceeded && matches!(run.status, LoopStatus::Running) {
            "autonomous loop status: time budget spent; stop the loop"
        } else {"autonomous loop status"},
        "data":{"loop":run,"recovery":recovery,"rejected_receipts":rejected,
            "budget":{"elapsed_seconds":elapsed,"max_wall_seconds":input.budget.max_wall_seconds,
                "exceeded":exceeded},
            "decisions":decision::records(target, &run, &input),
            "usage_resume":usage_resume_view(target, options, &run, &input, now),
            "usage_floors":status_floors(target, options, &run, &input),
            "continuation":guidance(&run, &roster),"report":report}}),
    )
}

fn record(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    let loop_id = option(options, "--loop").ok_or("--loop is required")?;
    let (input, mut run, snapshot) = load(target, loop_id)?;
    let bytes = read_file(option(options, "--event").ok_or("--event is required")?)?;
    let raw: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("invalid event: {error}"))?;
    let mut remaining = None;
    let mut usage = Value::Null;
    let stopped = if raw.get("event").and_then(Value::as_str) == Some("judge") {
        let judge: JudgeEvent =
            serde_json::from_value(raw).map_err(|error| format!("invalid judge event: {error}"))?;
        let (stopped, used, view) = judge_event(target, options, &input, &mut run, &judge)?;
        remaining = used;
        usage = view;
        stopped
    } else {
        let mut event: LoopEvent =
            serde_json::from_value(raw).map_err(|error| format!("invalid event: {error}"))?;
        // OV170-075: while a "pause" decision request waits, no new work starts. Receipts and
        // checks for work already in flight, the judge and a cancel still record.
        if matches!(
            event,
            LoopEvent::Continued { .. }
                | LoopEvent::Planned { .. }
                | LoopEvent::PlannedTasks { .. }
                | LoopEvent::Critiqued { .. }
        ) {
            if let Some(holding) = decision::holding(target, &run, &input) {
                return Ok(decision::holding_refusal(&holding));
            }
        }
        // OV170-005: a provider with autonomous_loop = "deny" gets no iteration and no critique.
        let provider = match &event {
            LoopEvent::Continued { worker, .. } => Some(*worker),
            LoopEvent::Critiqued { critic, .. } => Some(*critic),
            _ => None,
        };
        if let Some(provider) = provider {
            if !roster(target, options)?.autonomous_loop_allowed(provider.as_str()) {
                return Err(format!(
                    "{} is denied autonomous-loop work (roster.toml [providers.{}] autonomous_loop = \"deny\"); nothing was prepared for it",
                    provider.as_str(),
                    provider.as_str()
                ));
            }
        }
        // OV170-042: Hive's clock decides the time budget, not the host's report.
        if let LoopEvent::Continued { now: reported, .. } = &mut event {
            *reported = now();
        }
        // OV170-167: each iteration start reads the `auto` state; `wait-reset` pauses the loop
        // until the 5-hour limit resets instead of starting the iteration.
        if let LoopEvent::Continued { worker, .. } = &event {
            if let Some(answer) = reset_wait(
                target,
                options,
                &input,
                &mut run,
                &snapshot,
                worker.as_str(),
            )? {
                return Ok(answer);
            }
        }
        run.apply(&input, &event)?;
        None
    };
    write(
        target,
        &loop_path(loop_id, "run.json"),
        &json_bytes(&run)?,
        &snapshot,
    )?;
    let report = report(target, &run, &input, remaining)?;
    // OV170-111: one Discord notice when the loop pauses at the usage floor.
    let discord = match (&stopped, &run.usage_pause) {
        (Some(StopReason::UsageFloor { .. }), Some(pause)) => {
            let pause = pause.clone();
            loop_notice(target, options, |korean| {
                pause_notice_text(loop_id, &pause, korean)
            })
        }
        _ => Value::Null,
    };
    Ok(
        json!({"schema_version":1,"action":"AutonomousLoop","status":"success","exit_code":0,
        "code":"hive.loop-recorded","message":"event recorded",
        "data":{"loop":run,"stopped":stopped,"usage":usage,"discord":discord,"report":report}}),
    )
}

/// Judge the current iteration: the host's report, Hive's own measurement and the loop's three
/// floors (OV170-042, OV170-111, OV170-167). Returns the stop, the remaining percent used and
/// the usage view.
fn judge_event(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    input: &LoopInput,
    run: &mut LoopRun,
    judge: &JudgeEvent,
) -> Result<(Option<StopReason>, Option<u8>, Value), String> {
    // OV170-042: the floor uses Hive's own measurement too; the lower value wins, and a
    // report without a value still meets the floor.
    let measured = measured_remaining(options);
    let remaining = match (judge.remaining_percent, measured) {
        (Some(reported), Some(measured)) => Some(reported.min(measured)),
        (reported, measured) => reported.or(measured),
    };
    // OV170-167: the loop budget's floor, the auto weekly floor and a project threshold;
    // the strictest one applies to each limit of the reporting host.
    let host = judge.host.clone().or_else(|| {
        run.iterations
            .last()
            .map(|iteration| iteration.worker.as_str().to_owned())
    });
    let policy = host
        .as_deref()
        .and_then(|host| usage_policy(target, options, host).ok().flatten());
    let floors = loop_floors(input, policy.as_ref());
    let readings = usage_readings(options);
    let other_floor = other_floor_hit(&readings, &floors, host.as_deref());
    let usage = json!({"reported": judge.remaining_percent, "measured": measured,
        "used": remaining, "floors": floors});
    let stopped = run.judge_with_floor(
        input,
        now(),
        remaining,
        judge.irreversible_next.as_deref(),
        other_floor,
    )?;
    if matches!(stopped, Some(StopReason::UsageFloor { .. })) {
        let floor = input.budget.usage_floor_percent;
        let mut blocked = usage_blocked_hosts_by(&readings, &floors);
        // The host's own report set the floor. When Hive's readings do not show that limit
        // at the floor, they cannot tell when it resets, so only a person resumes the loop
        // (OV170-111 review): a healthy reading of another limit is not a reset.
        if judge.remaining_percent.is_some_and(|reported| {
            reported <= floor && measured.is_none_or(|measured| reported < measured)
        }) {
            let unseen = judge
                .host
                .as_ref()
                .is_none_or(|host| !blocked.contains(host));
            if unseen {
                blocked.push(hive_core::autonomous_loop::UNMEASURED_HOST.to_owned());
            }
        }
        if let Some(pause) = run.usage_pause.as_mut() {
            pause.resume_not_before = usage_resume_not_before_by(&readings, &floors);
            pause.blocked_hosts = blocked;
            pause.floors = floors;
        }
    }
    Ok((stopped, remaining, usage))
}

fn stop(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    let loop_id = option(options, "--loop").ok_or("--loop is required")?;
    let (input, mut run, snapshot) = load(target, loop_id)?;
    // OV170-042: a cancel receipt must match the iteration in flight; any other file is refused.
    // OV170-159: a parallel iteration takes a folder of task cancel receipts.
    let mut cancelled_tasks = BTreeSet::new();
    let receipt = match option(options, "--cancel-receipt") {
        Some(path) => {
            let files = if Path::new(path).is_dir() {
                receipt_files(path)?
            } else {
                vec![PathBuf::from(path)]
            };
            for file in files {
                let bytes = read_explicit_file(&file, MAX_FILE_BYTES)
                    .map_err(|error| error.message().to_owned())?;
                let checked = run
                    .validate_receipt(CANCEL_RECEIPT, &bytes)
                    .map_err(|reason| format!("cancel receipt refused: {reason}"))?;
                cancelled_tasks.extend(checked.task_id);
            }
            true
        }
        None => false,
    };
    let proof = if matches!(run.status, LoopStatus::Running) {
        run.cancel_running_tasks(&cancelled_tasks)
    } else {
        None
    }
    .unwrap_or_else(|| cancel_proof(&run, receipt));
    if matches!(run.status, LoopStatus::Running) || run.usage_pause.is_some() {
        // A stop during a usage-floor pause keeps the paused time out of the worked time.
        if let Some(pause) = &run.usage_pause {
            run.paused_seconds = run
                .paused_seconds
                .saturating_add(now().saturating_sub(pause.paused_at));
        }
        run.apply(&input, &LoopEvent::Cancel)?;
        write(
            target,
            &loop_path(loop_id, "run.json"),
            &json_bytes(&run)?,
            &snapshot,
        )?;
    }
    let report = report(target, &run, &input, None)?;
    Ok(
        json!({"schema_version":1,"action":"AutonomousLoop","status":"success","exit_code":0,
        "code":"hive.loop-stopped","message":"autonomous loop stopped; no new envelope will be prepared",
        "data":{"loop":run,"cancel_proof":proof,"new_envelopes":0,"report":report}}),
    )
}

/// `hive loop resume` without `--decision`: resume a usage-floor pause once it is ready
/// (OV170-008), then send one Discord loop notice. Never starts a host or worker.
fn usage_reset_resume(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    let loop_id = option(options, "--loop").ok_or("--loop is required")?;
    let (input, mut run, snapshot) = load(target, loop_id)?;
    let readings = usage_readings(options);
    let now = now();
    let gate = resume_gate(target, options, &run, &readings, now);
    let view = usage_resume_with(&run, &input, &readings, &gate, now);
    if !matches!(view, UsageResume::Ready) {
        return Ok(
            json!({"schema_version":1,"action":"AutonomousLoop","status":"blocked","exit_code":3,
            "code":"hive.loop-usage-resume-not-ready",
            "message":"the loop is not ready to resume after a usage reset; nothing changed",
            "data":{"loop":run,"usage_resume":view,"launched_processes":0}}),
        );
    }
    run.resume_after_usage_reset_with(&input, &readings, &gate, now)?;
    write(
        target,
        &loop_path(loop_id, "run.json"),
        &json_bytes(&run)?,
        &snapshot,
    )?;
    let report = report(target, &run, &input, None)?;
    let notice = loop_notice(target, options, |korean| {
        resume_notice_text(loop_id, korean)
    });
    Ok(
        json!({"schema_version":1,"action":"AutonomousLoop","status":"success","exit_code":0,
        "code":"hive.loop-usage-resumed",
        "message":"usage recovered; the autonomous loop runs again",
        "data":{"loop":run,"discord":notice,"launched_processes":0,"report":report}}),
    )
}

/// One Discord notice on the saved `loop` route; unconfigured means recorded, not sent.
/// The shared sender puts the separator line in front of every message.
fn loop_notice(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    text: impl FnOnce(bool) -> String,
) -> Value {
    let user_root = option(options, "--user-root")
        .map(PathBuf::from)
        .or_else(|| crate::user_install::resolve_user_root_path().ok());
    let Ok(config) =
        crate::usage_control::read_effective_config(target, user_root.as_deref(), None)
    else {
        return json!({"outcome":"discord-config-unavailable"});
    };
    let (enabled, channel) = config.discord_route(crate::discord::DiscordCategory::Loop);
    let text = text(config.interface_language == "ko");
    json!({"outcome": send_notice(enabled, channel, &text).as_str()})
}

/// The usage-floor pause notice (OV170-111). A known resume time is the large heading, in
/// the reader's own time zone (`<t:N:F>`) with the local time of this computer beside it.
fn pause_notice_text(loop_id: &str, pause: &UsagePause, korean: bool) -> String {
    let manual = pause
        .blocked_hosts
        .iter()
        .any(|host| host == hive_core::autonomous_loop::UNMEASURED_HOST);
    let reset_wait = pause.reason == PauseReason::AutoWaitReset;
    let (title, reason) = match (reset_wait, korean) {
        (true, true) => ("⏸️ **자율 루프 대기**", "5시간 한도가 부족함"),
        (true, false) => ("⏸️ **Autonomous loop waiting**", "The 5-hour limit is low"),
        (false, true) => (
            "⏸️ **자율 루프 일시 정지**",
            "남은 사용량이 설정한 하한에 닿음",
        ),
        (false, false) => (
            "⏸️ **Autonomous loop paused**",
            "Remaining usage reached the floor",
        ),
    };
    let mut facts = vec![loop_line(loop_id, korean), format!("💬 {reason}")];
    if let Some(floor) = pause.binding_floor {
        facts.push(format!(
            "🎯 {}",
            floor_label(floor.kind, floor.percent, korean)
        ));
    }
    let reset = if let Some(at) = pause.resume_not_before {
        vec![
            if korean {
                "🔄 사용량 초기화 예정 시각"
            } else {
                "🔄 Usage resets at"
            }
            .to_owned(),
            format!("# ⏰ <t:{at}:F>"),
            crate::local_time::local_time(at),
        ]
    } else if manual {
        Vec::new()
    } else {
        // A measured limit without a reported reset time (OV170-177).
        vec![if korean {
            "🔄 사용량 초기화 시각 미상"
        } else {
            "🔄 Usage reset time unknown"
        }
        .to_owned()]
    };
    let next: [&str; 2] = match (manual, korean) {
        (false, true) => [
            "▶️ 초기화 뒤 새로 잰 사용량이 넉넉하면 공식 `/loop`·예약 작업이 자동 재개",
            "🔔 재개하면 다시 알림",
        ],
        (false, false) => [
            "▶️ After the reset, once fresh readings have room, the official `/loop` or scheduled task resumes it",
            "🔔 You get another notice then",
        ],
        (true, true) => [
            "✋ 자동으로 재개하지 않음",
            "👉 사용량이 회복되면 AI 에이전트 세션에서 직접 재개",
        ],
        (true, false) => [
            "✋ It will not resume by itself",
            "👉 Once usage recovers, resume it in the AI agent session",
        ],
    };
    crate::usage_notice::groups(&[
        vec![title.to_owned()],
        facts,
        reset,
        next.map(str::to_owned).to_vec(),
    ])
}

fn loop_line(loop_id: &str, korean: bool) -> String {
    format!("🔁 {}  `{loop_id}`", if korean { "루프" } else { "Loop" })
}

/// The resume notice: the reset arrived and the loop runs again (OV170-111).
fn resume_notice_text(loop_id: &str, korean: bool) -> String {
    let (title, line) = if korean {
        ("🎉 **자율 루프 재개**", "✅ 사용량이 초기화되어 다시 실행")
    } else {
        (
            "🎉 **Autonomous loop resumed**",
            "✅ Usage reset, so the loop runs again",
        )
    };
    format!("{title}\n\n{}\n{line}", loop_line(loop_id, korean))
}

#[cfg(not(test))]
fn send_notice(
    enabled: bool,
    channel: Option<&str>,
    text: &str,
) -> crate::discord::NotificationOutcome {
    crate::discord::notify_content(enabled, channel, text)
}

/// Unit tests never reach the network.
#[cfg(test)]
fn send_notice(
    enabled: bool,
    _channel: Option<&str>,
    _text: &str,
) -> crate::discord::NotificationOutcome {
    if enabled {
        crate::discord::NotificationOutcome::Sent
    } else {
        crate::discord::NotificationOutcome::Disabled
    }
}

/// The floor's name in the reader's language (design "한도 길이와 세 가지 하한").
fn floor_label(kind: FloorKind, percent: u8, korean: bool) -> String {
    match (kind, korean) {
        (FloorKind::LoopBudget, true) => format!("걸린 하한  루프 예산 하한 {percent}%"),
        (FloorKind::LoopBudget, false) => format!("Floor met  the loop budget's {percent}% floor"),
        (FloorKind::WeeklyFloor, true) => format!("걸린 하한  자동 조절 주간 하한 {percent}%"),
        (FloorKind::WeeklyFloor, false) => {
            format!("Floor met  the auto weekly floor of {percent}%")
        }
        (FloorKind::ProjectThreshold, true) => format!("걸린 하한  프로젝트 기준 {percent}%"),
        (FloorKind::ProjectThreshold, false) => {
            format!("Floor met  the project threshold of {percent}%")
        }
    }
}

fn user_root_of(options: &[(&str, &str)]) -> Option<PathBuf> {
    option(options, "--user-root")
        .map(PathBuf::from)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
}

#[cfg(test)]
thread_local! {
    /// Tests set the loop's usage policy directly instead of writing a user setup.
    static TEST_POLICY: std::cell::RefCell<Option<Result<Option<crate::usage_control::AutoView>, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// The usage policy the loop applies for `host` (OV170-167). `None`: no usage policy here.
fn usage_policy(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    host: &str,
) -> Result<Option<crate::usage_control::AutoView>, String> {
    #[cfg(test)]
    if let Some(policy) = TEST_POLICY.with(|policy| policy.borrow().clone()) {
        return policy;
    }
    crate::usage_control::loop_usage_policy(target, user_root_of(options).as_deref(), host)
        .map_err(|error| error.message().to_owned())
}

/// The floors a loop applies, the loop budget's first (design "한도 길이와 세 가지 하한").
fn loop_floors(
    input: &LoopInput,
    policy: Option<&crate::usage_control::AutoView>,
) -> Vec<LoopFloor> {
    let mut floors = vec![LoopFloor::loop_budget(input.budget.usage_floor_percent)];
    let Some(view) = policy else {
        return floors;
    };
    let raised = view.floor.source == FloorSource::Project;
    floors.push(LoopFloor {
        kind: FloorKind::WeeklyFloor,
        percent: if raised { view.auto_floor } else { view.floor }.percent,
        long_only: true,
    });
    if raised {
        floors.push(LoopFloor {
            kind: FloorKind::ProjectThreshold,
            percent: view.floor.percent,
            long_only: true,
        });
    }
    floors
}

/// A weekly-floor or project-threshold hit on the reporting host's readings, with the
/// remaining percent (rounded down). The loop budget's floor is judged by the existing path.
fn other_floor_hit(
    readings: &[UsageReading],
    floors: &[LoopFloor],
    host: Option<&str>,
) -> Option<(LoopFloor, u8)> {
    let host = host?;
    let own: Vec<UsageReading> = readings
        .iter()
        .filter(|reading| reading.host == host)
        .cloned()
        .collect();
    floor_hits(&own, floors)
        .into_iter()
        .filter(|(_, floor)| floor.kind != FloorKind::LoopBudget)
        .max_by_key(|(_, floor)| floor.percent)
        .map(|(reading, floor)| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let remaining = reading.remaining_percent.floor().clamp(0.0, 100.0) as u8;
            (floor, remaining)
        })
}

/// The `auto` answer for `host` from the usage monitor's fresh readings. The monitor keeps the
/// window name, so `session` counts as 5 hours and `weekly` as one week.
fn auto_decision(
    view: &crate::usage_control::AutoView,
    host: &str,
    readings: &[UsageReading],
    now: u64,
) -> Result<AutoDecision, String> {
    let windows = readings
        .iter()
        .filter(|reading| {
            reading.host == host && now.saturating_sub(reading.measured_at) <= AUTO_FRESH_SECONDS
        })
        .map(|reading| {
            Ok(AutoWindow {
                name: reading.window.clone(),
                quota_pool: None,
                window_minutes: match reading.window.as_str() {
                    "session" => Some(300),
                    "weekly" => Some(10_080),
                    _ => None,
                },
                remaining_percent: reading.remaining_percent,
                resets_at_unix_seconds: reading
                    .resets_at
                    .ok_or_else(|| format!("the {} limit has no reset time", reading.window))?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    view.judge(&windows, &[], now)
        .map_err(|unknown| format!("the auto state cannot be computed ({})", unknown.cause()))
}

/// The fresh `auto` answer a reset-wait resume needs (design: the new state must not be
/// `wait-reset` or a block).
fn auto_gate(
    policy: Result<Option<crate::usage_control::AutoView>, String>,
    host: &str,
    readings: &[UsageReading],
    now: u64,
) -> AutoGate {
    let view = match policy {
        Err(reason) => return AutoGate::Unknown(reason),
        // With the check switched off there is no reset wait to keep.
        Ok(None) => return AutoGate::Clear,
        Ok(Some(view)) => view,
    };
    match auto_decision(&view, host, readings, now) {
        Err(reason) => AutoGate::Unknown(reason),
        Ok(decision) if decision.state == AutoState::WaitReset => {
            AutoGate::Holding("auto still answers wait-reset".into())
        }
        Ok(decision) if decision.block.is_some() || decision.allowed_slots == 0 => {
            AutoGate::Holding(format!(
                "auto allows no automatic work ({})",
                decision.reason_code
            ))
        }
        Ok(_) => AutoGate::Clear,
    }
}

/// The gate for this loop's pause; a floor pause needs none.
fn resume_gate(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    run: &LoopRun,
    readings: &[UsageReading],
    now: u64,
) -> AutoGate {
    match &run.usage_pause {
        Some(pause) if pause.reason == PauseReason::AutoWaitReset => {
            let host = pause.blocked_hosts.first().map_or("claude", String::as_str);
            auto_gate(usage_policy(target, options, host), host, readings, now)
        }
        _ => AutoGate::NotEvaluated,
    }
}

fn usage_resume_view(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    run: &LoopRun,
    input: &LoopInput,
    now: u64,
) -> UsageResume {
    let readings = usage_readings(options);
    let gate = resume_gate(target, options, run, &readings, now);
    usage_resume_with(run, input, &readings, &gate, now)
}

/// The floors in force, by name: the paused ones, else those of the last worker's host.
fn status_floors(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    run: &LoopRun,
    input: &LoopInput,
) -> Value {
    let floors = run.usage_pause.as_ref().map_or_else(
        || {
            let policy = run.iterations.last().and_then(|iteration| {
                usage_policy(target, options, iteration.worker.as_str())
                    .ok()
                    .flatten()
            });
            loop_floors(input, policy.as_ref())
        },
        |pause| pause.floors_or_budget(input),
    );
    json!({
        "floors": floors,
        "binding": run.usage_pause.as_ref().and_then(|pause| pause.binding_floor),
    })
}

/// OV170-167: at an iteration start, `auto` answering `wait-reset` pauses the loop until the
/// 5-hour limit resets. `None` lets the continuation proceed. Never starts a host or worker.
fn reset_wait(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    input: &LoopInput,
    run: &mut LoopRun,
    snapshot: &FileSnapshot,
    host: &str,
) -> Result<Option<Value>, String> {
    // A stopped loop refuses the continuation itself.
    if !matches!(run.status, LoopStatus::Running) {
        return Ok(None);
    }
    let Ok(Some(view)) = usage_policy(target, options, host) else {
        return Ok(None);
    };
    let now = now();
    let readings = usage_readings(options);
    let Ok(decision) = auto_decision(&view, host, &readings, now) else {
        return Ok(None);
    };
    let (AutoState::WaitReset, Some(wait)) = (decision.state, decision.wait.as_ref()) else {
        return Ok(None);
    };
    let reset = ResetWait {
        host,
        window: &wait.window,
        until: wait.until_unix_seconds,
        floors: loop_floors(input, Some(&view)),
    };
    if let Err(reason) = run.pause_for_reset(input, reset, now) {
        // The deadline comes first (or the loop cannot wait): nothing changes and no iteration
        // starts, since `wait-reset` allows no automatic slot.
        return Ok(Some(
            json!({"schema_version":1,"action":"AutonomousLoop","status":"blocked",
            "exit_code":3,"code":"hive.usage-auto-wait-reset",
            "message":format!("auto answered wait-reset, but {reason}; no iteration starts and the loop is unchanged"),
            "data":{"loop":run,"wait":wait,"waiting":false,"launched_processes":0}}),
        ));
    }
    write(
        target,
        &loop_path(&run.loop_id, "run.json"),
        &json_bytes(run)?,
        snapshot,
    )?;
    let pause = run.usage_pause.clone().unwrap_or_default();
    let loop_id = run.loop_id.clone();
    let discord = loop_notice(target, options, |korean| {
        pause_notice_text(&loop_id, &pause, korean)
    });
    let report = report(target, run, input, None)?;
    Ok(Some(
        json!({"schema_version":1,"action":"AutonomousLoop","status":"blocked",
        "exit_code":3,"code":"hive.loop-auto-wait-reset",
        "message":"the 5-hour limit is low and resets soon; the loop waits for the reset with no model call and started no iteration",
        "data":{"loop":run,"wait":wait,"waiting":true,
            "resume":wait_guidance(host, wait.until_unix_seconds),
            "discord":discord,"launched_processes":0,"report":report}}),
    ))
}

/// The official resume paths for a reset wait, in both languages (plan test 22).
fn wait_guidance(host: &str, until: u64) -> Value {
    json!({
        "en": crate::usage_control::wait_reset_guidance(host, until, false),
        "ko": crate::usage_control::wait_reset_guidance(host, until, true),
    })
}

/// Fresh readings the usage monitor (Aither) recorded; never a provider API.
fn usage_readings(options: &[(&str, &str)]) -> Vec<UsageReading> {
    let root = match option(options, "--user-root") {
        Some(root) => PathBuf::from(root),
        None => match crate::user_install::resolve_user_root_path() {
            Ok(root) => root,
            Err(_) => return Vec::new(),
        },
    };
    readings_at(&root, now())
}

fn readings_at(user_root: &Path, now: u64) -> Vec<UsageReading> {
    let Ok(bytes) = std::fs::read(user_root.join(".hive/runtime/usage-monitor/state.json")) else {
        return Vec::new();
    };
    let Ok(state) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let unsigned = |value: &Value| value.as_i64().and_then(|value| u64::try_from(value).ok());
    state["baseline"].as_array().map_or_default(|items| {
        items
            .iter()
            .filter_map(|snapshot| {
                let measured_at = unsigned(&snapshot["measured_at_unix_seconds"])?;
                let remaining = snapshot["remaining_percent"].as_f64()?;
                ((0.0..=100.0).contains(&remaining)
                    && now.saturating_sub(measured_at) <= USAGE_FRESH_SECONDS)
                    .then(|| UsageReading {
                        host: snapshot["host_scope"].as_str().unwrap_or("").to_owned(),
                        window: snapshot["quota_window"].as_str().unwrap_or("").to_owned(),
                        remaining_percent: remaining,
                        measured_at,
                        // A limit without a reported reset time has none (OV170-177).
                        resets_at: unsigned(&snapshot["resets_at_unix_seconds"]).filter(|at| {
                            i64::try_from(*at).ok()
                                != Some(hive_core::usage_policy::UNKNOWN_RESET_UNIX_SECONDS)
                        }),
                        // An unreadable signal is never read as "no signal": it stays unknown.
                        recovery_signal: snapshot.get("recovery_signal").map(|value| {
                            serde_json::from_value(value.clone())
                                .unwrap_or(hive_core::usage_policy::RecoverySignal::Unknown)
                        }),
                    })
            })
            .collect()
    })
}

/// Lowest fresh remaining percentage the usage monitor (Aither) recorded, if any.
fn measured_remaining(options: &[(&str, &str)]) -> Option<u8> {
    let root = match option(options, "--user-root") {
        Some(root) => PathBuf::from(root),
        None => crate::user_install::resolve_user_root_path().ok()?,
    };
    latest_remaining(&root, now())
}

fn latest_remaining(user_root: &Path, now: u64) -> Option<u8> {
    let bytes = std::fs::read(user_root.join(".hive/runtime/usage-monitor/state.json")).ok()?;
    let state: Value = serde_json::from_slice(&bytes).ok()?;
    let now = i64::try_from(now).ok()?;
    let fresh = i64::try_from(USAGE_FRESH_SECONDS).ok()?;
    state["baseline"]
        .as_array()?
        .iter()
        .filter(|snapshot| {
            let measured = snapshot["measured_at_unix_seconds"].as_i64().unwrap_or(0);
            let expires = snapshot["expires_at_unix_seconds"]
                .as_i64()
                .unwrap_or(i64::MAX);
            now < expires && now.saturating_sub(measured) <= fresh
        })
        .filter_map(|snapshot| snapshot["remaining_percent"].as_f64())
        .filter(|percent| (0.0..=100.0).contains(percent))
        .filter_map(|percent| format!("{:.0}", percent.floor()).parse::<u8>().ok())
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn start_status_record_and_stop_never_launch_a_process() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("project");
        std::fs::create_dir_all(target.join(".hive")).unwrap();
        let goal = root.path().join("goal.md");
        std::fs::write(
            &goal,
            "# One static website\n\n- builds\n- passes accessibility\n",
        )
        .unwrap();
        let scorecard = root.path().join("scorecard.json");
        std::fs::write(&scorecard, r#"{"scorecard":{"items":[{"id":"build","kind":"build","weight":0.7,"pass_threshold":1.0},{"id":"review","kind":"critique","weight":0.3,"pass_threshold":0.8}]},"budget":{"max_iterations":3,"max_wall_seconds":3600,"usage_floor_percent":10,"plateau_iterations":2,"repeated_failure_limit":2},"decision_points":[]}"#).unwrap();
        let target_text = target.to_str().unwrap();
        let started = execute(&arguments(&[
            "start",
            "--goal",
            goal.to_str().unwrap(),
            "--scorecard",
            scorecard.to_str().unwrap(),
            "--loop",
            "site",
            "--target",
            target_text,
        ]))
        .unwrap();
        assert_eq!(started["code"], "hive.loop-started");
        assert_eq!(started["data"]["continuation"]["launched_processes"], 0);
        assert_eq!(started["data"]["loop"]["branch"], "loop/site");
        assert!(target.join(".hive/loops/site/report.md").is_file());
        let again = execute(&arguments(&[
            "start",
            "--goal",
            goal.to_str().unwrap(),
            "--scorecard",
            scorecard.to_str().unwrap(),
            "--loop",
            "site",
            "--target",
            target_text,
        ]));
        assert!(again.unwrap_err().contains("already exists"));
        let key = started["data"]["continuation"]["next_dedupe_key"]
            .as_str()
            .unwrap()
            .to_owned();
        let event = root.path().join("event.json");
        std::fs::write(
            &event,
            json!({"event":"continued","dedupe_key":key,"worker":"codex","now":now()}).to_string(),
        )
        .unwrap();
        let recorded = execute(&arguments(&[
            "record",
            "--loop",
            "site",
            "--event",
            event.to_str().unwrap(),
            "--target",
            target_text,
        ]))
        .unwrap();
        assert_eq!(
            recorded["data"]["loop"]["iterations"][0]["phase"],
            "continued"
        );
        let duplicate = execute(&arguments(&[
            "record",
            "--loop",
            "site",
            "--event",
            event.to_str().unwrap(),
            "--target",
            target_text,
        ]));
        assert!(duplicate.is_err());
        let status = execute(&arguments(&[
            "status",
            "--loop",
            "site",
            "--target",
            target_text,
        ]))
        .unwrap();
        assert_eq!(status["data"]["recovery"]["action"], "wait-for-receipt");
        let stopped = execute(&arguments(&[
            "stop",
            "--loop",
            "site",
            "--target",
            target_text,
        ]))
        .unwrap();
        assert_eq!(stopped["data"]["cancel_proof"], "unproven");
        assert_eq!(stopped["data"]["new_envelopes"], 0);
        assert_eq!(stopped["data"]["loop"]["status"]["reason"], "cancelled");
        let report = std::fs::read_to_string(target.join(".hive/loops/site/report.md")).unwrap();
        assert!(report.contains("cancelled"));
        let after = execute(&arguments(&[
            "record",
            "--loop",
            "site",
            "--event",
            event.to_str().unwrap(),
            "--target",
            target_text,
        ]));
        assert!(after.unwrap_err().contains("already stopped"));
        assert!(execute(&arguments(&[
            "status",
            "--loop",
            "../x",
            "--target",
            target_text
        ]))
        .is_err());
    }
}

#[cfg(test)]
mod review_fix_tests {
    use super::*;

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    struct Fixture {
        root: tempfile::TempDir,
        target: PathBuf,
        goal: PathBuf,
        scorecard: PathBuf,
    }

    fn fixture(with_hive: bool) -> Fixture {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("project");
        std::fs::create_dir_all(&target).unwrap();
        if with_hive {
            std::fs::create_dir(target.join(".hive")).unwrap();
        }
        let goal = root.path().join("goal.md");
        std::fs::write(&goal, "# Site\n\n- builds\n").unwrap();
        let scorecard = root.path().join("scorecard.json");
        std::fs::write(&scorecard, r#"{"scorecard":{"items":[{"id":"build","kind":"build","weight":0.7,"pass_threshold":1.0},{"id":"review","kind":"critique","weight":0.3,"pass_threshold":0.8}]},"budget":{"max_iterations":3,"max_wall_seconds":3600,"usage_floor_percent":10,"plateau_iterations":2,"repeated_failure_limit":2},"decision_points":[]}"#).unwrap();
        Fixture {
            root,
            target,
            goal,
            scorecard,
        }
    }

    impl Fixture {
        fn run(&self, values: &[&str]) -> Result<Value, String> {
            let mut all = arguments(values);
            all.extend(arguments(&["--target", self.target.to_str().unwrap()]));
            execute(&all)
        }

        fn start(&self) -> Result<Value, String> {
            self.run(&[
                "start",
                "--goal",
                self.goal.to_str().unwrap(),
                "--scorecard",
                self.scorecard.to_str().unwrap(),
                "--loop",
                "site",
            ])
        }

        fn file(&self, name: &str, value: &Value) -> String {
            let path = self.root.path().join(name);
            std::fs::write(&path, value.to_string()).unwrap();
            path.to_str().unwrap().to_owned()
        }
    }

    #[test]
    fn start_refuses_a_folder_without_hive_and_recovers_a_half_finished_start() {
        let plain = fixture(false);
        assert!(plain.start().unwrap_err().contains("no .hive/"));
        assert!(!plain.target.join(".hive").exists());
        let project = fixture(true);
        // A start that wrote its input but not its run record does not lock the name.
        std::fs::create_dir_all(project.target.join(".hive/loops/site")).unwrap();
        std::fs::write(project.target.join(".hive/loops/site/input.json"), "{}\n").unwrap();
        assert_eq!(project.start().unwrap()["code"], "hive.loop-started");
        assert!(project.start().unwrap_err().contains("already exists"));
    }

    #[test]
    fn receipts_are_checked_against_the_run_record() {
        let project = fixture(true);
        let started = project.start().unwrap();
        let key = started["data"]["continuation"]["next_dedupe_key"]
            .as_str()
            .unwrap()
            .to_owned();
        let event = project.file(
            "continued.json",
            &json!({"event":"continued","dedupe_key":key,"worker":"codex","now":0}),
        );
        let recorded = project
            .run(&["record", "--loop", "site", "--event", &event])
            .unwrap();
        // Hive's clock replaced the host-reported time.
        assert_ne!(recorded["data"]["loop"]["iterations"][0]["started_at"], 0);
        let status = project.run(&["status", "--loop", "site"]).unwrap();
        let template = status["data"]["continuation"]["worker_receipt"].clone();
        assert_eq!(template["host"], "codex");

        let receipts = project.root.path().join("receipts");
        std::fs::create_dir(&receipts).unwrap();
        // A file named after the key but holding anything else proves nothing.
        std::fs::write(
            receipts.join(format!("{}.json", &key["sha256:".len()..])),
            "{}",
        )
        .unwrap();
        let mut forged = template.clone();
        forged["fingerprint"] = json!("sha256:forged");
        std::fs::write(receipts.join("forged.json"), forged.to_string()).unwrap();
        let status = project
            .run(&[
                "status",
                "--loop",
                "site",
                "--receipts",
                receipts.to_str().unwrap(),
            ])
            .unwrap();
        assert_eq!(status["data"]["recovery"]["action"], "wait-for-receipt");
        assert_eq!(
            status["data"]["rejected_receipts"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(status["data"]["budget"]["exceeded"], false);
        std::fs::write(receipts.join("worker.json"), template.to_string()).unwrap();
        let status = project
            .run(&[
                "status",
                "--loop",
                "site",
                "--receipts",
                receipts.to_str().unwrap(),
            ])
            .unwrap();
        assert_eq!(status["data"]["recovery"]["action"], "adopt-receipt");

        let arbitrary = project.file("cancel.json", &json!({"cancelled": true}));
        let refused = project
            .run(&["stop", "--loop", "site", "--cancel-receipt", &arbitrary])
            .unwrap_err();
        assert!(refused.contains("cancel receipt refused"), "{refused}");
        let mut cancel = template;
        cancel["kind"] = json!(CANCEL_RECEIPT);
        cancel["fingerprint"] = json!(hive_core::host_receipt::fingerprint(
            CANCEL_RECEIPT,
            "site",
            status["data"]["loop"]["input_digest"].as_str().unwrap(),
            &key,
            "codex",
            None,
        ));
        let cancel = project.file("cancel-ok.json", &cancel);
        let stopped = project
            .run(&["stop", "--loop", "site", "--cancel-receipt", &cancel])
            .unwrap();
        assert_eq!(stopped["data"]["cancel_proof"], "receipt");
    }

    /// One iteration up to the critique, ready for the judge.
    fn record_one_iteration(project: &Fixture) {
        let started = project.start().unwrap();
        let key = started["data"]["continuation"]["next_dedupe_key"]
            .as_str()
            .unwrap()
            .to_owned();
        let digest = format!("sha256:{}", "a".repeat(64));
        for (name, event) in [
            (
                "1",
                json!({"event":"continued","dedupe_key":key,"worker":"codex","now":0}),
            ),
            ("2", json!({"event":"planned","plan_digest":digest})),
            (
                "3",
                json!({"event":"receipt","dedupe_key":key,"receipt_digest":digest,"changes_digest":digest}),
            ),
            ("4", json!({"event":"checked","scores":{"build":0.5}})),
            (
                "5",
                json!({"event":"critiqued","critic":"claude","score":0.5,"severe":0}),
            ),
        ] {
            let path = project.file(name, &event);
            project
                .run(&["record", "--loop", "site", "--event", &path])
                .unwrap();
        }
    }

    #[test]
    fn monitor_readings_carry_the_official_recovery_signal() {
        use hive_core::usage_policy::RecoverySignal;
        let user = tempfile::tempdir().unwrap();
        let state = user.path().join(".hive/runtime/usage-monitor");
        std::fs::create_dir_all(&state).unwrap();
        let now = now();
        let snapshot = |window: &str, signal: Option<Value>| {
            let mut value = json!({"host_scope": "codex", "quota_window": window,
                "remaining_percent": 50.0, "measured_at_unix_seconds": now,
                "resets_at_unix_seconds": now + 600});
            if let Some(signal) = signal {
                value["recovery_signal"] = signal;
            }
            value
        };
        std::fs::write(
            state.join("state.json"),
            json!({"baseline": [snapshot("session", Some(json!("blocked"))),
                snapshot("weekly", None), snapshot("provider", Some(json!("bogus")))]})
            .to_string(),
        )
        .unwrap();
        let signals: Vec<_> = readings_at(user.path(), now)
            .into_iter()
            .map(|reading| reading.recovery_signal)
            .collect();
        // An unreadable signal stays unknown rather than counting as "no signal".
        assert_eq!(
            signals,
            [
                Some(RecoverySignal::Blocked),
                None,
                Some(RecoverySignal::Unknown)
            ]
        );
    }

    #[test]
    fn measured_usage_applies_the_floor_when_the_host_reports_none() {
        let user = tempfile::tempdir().unwrap();
        let state = user.path().join(".hive/runtime/usage-monitor");
        std::fs::create_dir_all(&state).unwrap();
        let now = now();
        let snapshot = |percent: f64| {
            json!({"remaining_percent": percent, "measured_at_unix_seconds": now,
                "expires_at_unix_seconds": now + 600})
        };
        std::fs::write(
            state.join("state.json"),
            json!({"baseline": [snapshot(40.0), snapshot(7.5),
                {"remaining_percent": 1.0, "measured_at_unix_seconds": 1,
                 "expires_at_unix_seconds": 2}]})
            .to_string(),
        )
        .unwrap();
        assert_eq!(latest_remaining(user.path(), now), Some(7));
        assert_eq!(latest_remaining(&user.path().join("none"), now), None);

        let project = fixture(true);
        record_one_iteration(&project);
        let judge = project.file("judge.json", &json!({"event":"judge"}));
        let judged = project
            .run(&[
                "record",
                "--loop",
                "site",
                "--event",
                &judge,
                "--user-root",
                user.path().to_str().unwrap(),
            ])
            .unwrap();
        assert_eq!(judged["data"]["usage"]["measured"], 7);
        assert_eq!(judged["data"]["stopped"]["reason"], "usage-floor");
    }

    #[test]
    fn usage_notices_head_a_known_reset_time_and_celebrate_the_resume() {
        use hive_core::autonomous_loop::{UsagePause, UNMEASURED_HOST};
        let timed = UsagePause {
            paused_at: 10,
            resume_not_before: Some(1_765_000_000),
            blocked_hosts: vec!["codex".into()],
            ..UsagePause::default()
        };
        for korean in [true, false] {
            let text = pause_notice_text("site", &timed, korean);
            assert!(text.contains("`site`"), "{text}");
            assert!(
                text.lines().any(|line| line == "# ⏰ <t:1765000000:F>"),
                "{text}"
            );
            assert!(text.contains("2025-12-06 14:46 (UTC+09:00)"), "{text}");
            assert!(!text.contains(crate::discord::MESSAGE_SEPARATOR));
            let resumed = resume_notice_text("site", korean);
            assert!(resumed.starts_with("🎉 **"), "{resumed}");
        }
        assert_eq!(
            pause_notice_text("site", &timed, true),
            "⏸️ **자율 루프 일시 정지**\n\n🔁 루프  `site`\n💬 남은 사용량이 설정한 하한에 닿음\n\n🔄 사용량 초기화 예정 시각\n# ⏰ <t:1765000000:F>\n2025-12-06 14:46 (UTC+09:00)\n\n▶️ 초기화 뒤 새로 잰 사용량이 넉넉하면 공식 `/loop`·예약 작업이 자동 재개\n🔔 재개하면 다시 알림"
        );
        assert_eq!(
            pause_notice_text("site", &timed, false),
            "⏸️ **Autonomous loop paused**\n\n🔁 Loop  `site`\n💬 Remaining usage reached the floor\n\n🔄 Usage resets at\n# ⏰ <t:1765000000:F>\n2025-12-06 14:46 (UTC+09:00)\n\n▶️ After the reset, once fresh readings have room, the official `/loop` or scheduled task resumes it\n🔔 You get another notice then"
        );
        assert_eq!(
            resume_notice_text("site", true),
            "🎉 **자율 루프 재개**\n\n🔁 루프  `site`\n✅ 사용량이 초기화되어 다시 실행"
        );
        assert_eq!(
            resume_notice_text("site", false),
            "🎉 **Autonomous loop resumed**\n\n🔁 Loop  `site`\n✅ Usage reset, so the loop runs again"
        );
        // Without a reset time the notice keeps the plain form: no heading line.
        let untimed = UsagePause {
            paused_at: 10,
            resume_not_before: None,
            blocked_hosts: vec![UNMEASURED_HOST.into()],
            ..UsagePause::default()
        };
        let text = pause_notice_text("site", &untimed, true);
        assert!(!text.lines().any(|line| line.starts_with('#')), "{text}");
        assert!(text.contains("직접 재개"), "{text}");
        assert!(pause_notice_text("site", &untimed, false).contains("will not resume by itself"));
        // The shared sender adds exactly one separator line in front.
        // A measured limit without a reported reset time says so instead of a date (OV170-177).
        let unknown_reset = UsagePause {
            paused_at: 10,
            resume_not_before: None,
            blocked_hosts: vec!["codex".into()],
            ..UsagePause::default()
        };
        let text = pause_notice_text("site", &unknown_reset, true);
        assert!(
            text.lines()
                .any(|line| line == "🔄 사용량 초기화 시각 미상"),
            "{text}"
        );
        assert!(!text.lines().any(|line| line.starts_with('#')), "{text}");
        assert!(
            pause_notice_text("site", &unknown_reset, false).contains("Usage reset time unknown")
        );
        for pause in [&timed, &untimed, &unknown_reset] {
            for korean in [true, false] {
                crate::usage_notice::no_measurement_failure(&pause_notice_text(
                    "site", pause, korean,
                ));
                crate::usage_notice::no_measurement_failure(&resume_notice_text("site", korean));
            }
        }
        let sent = crate::discord::separated(&pause_notice_text("site", &timed, false));
        assert!(sent.starts_with(&format!("{}\n⏸️", crate::discord::MESSAGE_SEPARATOR)));
    }

    /// OV170-111 review: a floor only the host reported is not visible in Hive's readings, so
    /// healthy readings right after the pause are not a reset and never resume it.
    #[test]
    fn a_host_reported_floor_hive_cannot_see_waits_for_a_person() {
        let user = tempfile::tempdir().unwrap();
        let state = user.path().join(".hive/runtime/usage-monitor");
        std::fs::create_dir_all(&state).unwrap();
        let now = now();
        let healthy = |window: &str| {
            json!({"host_scope":"claude","quota_window":window,"remaining_percent":60.0,
                "measured_at_unix_seconds": now,"expires_at_unix_seconds": now + 600,
                "resets_at_unix_seconds": now + 9_000})
        };
        std::fs::write(
            state.join("state.json"),
            json!({"baseline": [healthy("session"), healthy("weekly")]}).to_string(),
        )
        .unwrap();
        let project = fixture(true);
        record_one_iteration(&project);
        let judge = project.file(
            "judge.json",
            &json!({"event":"judge","remaining_percent":10,"host":"claude"}),
        );
        let user_root = user.path().to_str().unwrap();
        let judged = project
            .run(&[
                "record",
                "--loop",
                "site",
                "--event",
                &judge,
                "--user-root",
                user_root,
            ])
            .unwrap();
        assert_eq!(judged["data"]["stopped"]["reason"], "usage-floor");
        assert_eq!(
            judged["data"]["loop"]["usage_pause"]["blocked_hosts"],
            json!([hive_core::autonomous_loop::UNMEASURED_HOST])
        );
        let status = project
            .run(&["status", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(status["data"]["usage_resume"]["state"], "waiting");
        let refused = project
            .run(&["resume", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(refused["code"], "hive.loop-usage-resume-not-ready");
    }

    #[test]
    fn usage_floor_pause_resumes_through_the_cli_only_when_ready() {
        let user = tempfile::tempdir().unwrap();
        let state = user.path().join(".hive/runtime/usage-monitor");
        std::fs::create_dir_all(&state).unwrap();
        let now = now();
        std::fs::write(
            state.join("state.json"),
            json!({"baseline": [{"host_scope":"codex","quota_window":"session",
                "remaining_percent": 5.0, "measured_at_unix_seconds": now,
                "expires_at_unix_seconds": now + 600}]})
            .to_string(),
        )
        .unwrap();
        let project = fixture(true);
        record_one_iteration(&project);
        let judge = project.file("judge.json", &json!({"event":"judge"}));
        let user_root = user.path().to_str().unwrap();
        let judged = project
            .run(&[
                "record",
                "--loop",
                "site",
                "--event",
                &judge,
                "--user-root",
                user_root,
            ])
            .unwrap();
        assert_eq!(judged["data"]["stopped"]["reason"], "usage-floor");
        // OV170-111: the pause sends one loop notice (recorded, never a network call in tests).
        assert!(judged["data"]["discord"]["outcome"].is_string());
        // OV170-008: the pause waits until a reading after it is healthy, weekly included.
        let status = project
            .run(&["status", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(status["data"]["usage_resume"]["state"], "waiting");
        let early = project
            .run(&["resume", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(early["code"], "hive.loop-usage-resume-not-ready");
        assert_eq!(
            judged["data"]["loop"]["usage_pause"]["blocked_hosts"],
            json!(["codex"])
        );
        let missing_decision = project
            .run(&["resume", "--loop", "site", "--choice", "approve"])
            .unwrap_err();
        assert!(
            missing_decision.contains("--decision"),
            "{missing_decision}"
        );
        assert_eq!(early["data"]["launched_processes"], 0);
        let later = super::now() + 1;
        let healthy = |window: &str| {
            json!({"host_scope":"codex","quota_window":window,"remaining_percent":80.0,
                "measured_at_unix_seconds": later,"expires_at_unix_seconds": later + 600,
                "resets_at_unix_seconds": later + 9_000})
        };
        std::fs::write(
            state.join("state.json"),
            json!({"baseline": [healthy("session")]}).to_string(),
        )
        .unwrap();
        let no_weekly = project
            .run(&["status", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(no_weekly["data"]["usage_resume"]["state"], "waiting");
        std::fs::write(
            state.join("state.json"),
            json!({"baseline": [healthy("session"), healthy("weekly")]}).to_string(),
        )
        .unwrap();
        // The resume compares against the clock; wait until the reading is not in the future.
        while super::now() < later {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let ready = project
            .run(&["status", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(ready["data"]["usage_resume"]["state"], "ready");
        assert!(ready["data"]["continuation"]["usage_resume"]["claude"]
            .as_str()
            .unwrap()
            .contains("/loop"));
        assert_eq!(
            ready["data"]["continuation"]["autonomous_loop"]["claude"],
            "allow"
        );
        let resumed = project
            .run(&["resume", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(resumed["code"], "hive.loop-usage-resumed");
        assert_eq!(resumed["data"]["loop"]["status"]["status"], "running");
        assert!(resumed["data"]["discord"]["outcome"].is_string());
        // Running now: nothing to resume.
        let again = project
            .run(&["resume", "--loop", "site", "--user-root", user_root])
            .unwrap();
        assert_eq!(again["code"], "hive.loop-usage-resume-not-ready");
        assert_eq!(again["data"]["usage_resume"]["state"], "not-paused");
    }
}
