//! The slot check for worker starts seen by the Claude `PreToolUse` hook (OV170-247).
//!
//! `claim` alone applies the worker cap, so a worker started without it had no cap and no
//! record. The registered orchestrator therefore starts a worker only with the ticket of a
//! reservation that is still `launching`, or with the read-only line in the brief. Any other
//! session is never refused; from its fourth start on it gets a one-line notice.
//!
//! No agent of the orchestrator runs on tier 1 (OV170-335), with or without a slot: a start that
//! names a tier 1 model, names none (the agent would inherit the orchestrator's) or names another
//! model than its slot records is refused.
//!
//! A ticket in the brief makes a local start a worker's, with or without isolation (OV170-370), so
//! its model is compared with the slot's. A subagent with neither a ticket nor isolation passes as
//! a helper: the hook cannot tell whether it will write.
//!
//! The one exception is the review right before a stable release: one start that shows the open
//! permit of the commanding session (OV170-343, `slot_permit.rs`).
//!
//! A record that cannot be read or written never holds a start back: it passes with a notice.
//! Codex and Antigravity are not judged. Codex runs `PreToolUse` for `spawn_agent`, but its
//! `message` is encrypted there, so neither a ticket nor the read-only line can be read;
//! Antigravity documents no tool that opens a session.

use super::permit::{self, ReviewStart};
use super::{
    acquire_named_lock, check_ticket, done_file_name, folder_age, names, open_or_create_directory,
    open_record, read_json, replace_json, resolve_checkout, Action, Checkout, Record, LOCK_PAUSE,
};
use crate::roster_models::KnownModels;
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use hive_core::review_permit::{PermitProblem, PermitUse, Presented};
use hive_core::slot_ledger::{OwnerRecord, SlotState, SlotTask};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

const STARTS: &str = "starts";
const STARTS_LOCK: &str = ".starts.lock";
/// Two seconds: the hook itself ends after ten.
const STARTS_LOCK_ATTEMPTS: u32 = 80;
const KEEP_SECONDS: u64 = 7 * 24 * 60 * 60;
/// An unregistered session is told from this start on.
const NOTICE_FROM: u32 = 4;
/// The brief's line for a session that writes nothing and so needs no slot.
const READ_ONLY_LINE: &str = "hive-slot: read-only";
const TICKET_START: &str = "hive-slot.v1.";
const READ_ATTEMPTS: u32 = 4;
/// Changes the model another session uses from its next turn on.
pub(crate) const SET_MODEL_TOOL: &str = "mcp__ccd_session_mgmt__set_session_model";

/// What the hook does with one tool call.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum StartGate {
    /// Nothing to say.
    Pass,
    /// The start goes on with this line.
    Notice(String),
    /// This one call is refused; the turn goes on.
    Refuse(String),
    /// The one tier 1 start a review permit lets through. The caller spends the permit last, so
    /// a start that something else refuses keeps it.
    Review(Box<ReviewStart>),
}

/// A tool call that starts an agent or changes the model of one.
#[derive(Debug, Eq, PartialEq)]
struct Start<'a> {
    kind: Kind<'a>,
    model: Named<'a>,
    review: Review<'a>,
    /// A subagent makes the call: Claude Code names it, while the session ID stays its parent's.
    subagent: bool,
}

/// Whether this call may start the pre-stable reviewer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Review<'a> {
    /// It starts one new agent now, on the model it names, with this brief.
    One(&'a str),
    /// Its brief reaches the agent another way: a cloud session, or a proposal for later.
    Other(&'a str),
    No,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind<'a> {
    /// A worker session; the call carries the brief (empty when it has none).
    Worker(&'a str),
    /// The user picks an earlier proposal by its ID, so the brief is not in the call.
    Proposal,
    /// Needs no slot: a read-only helper, a cloud session, a proposal without a ticket that the
    /// user has not accepted, or a model change. Only its model is judged.
    Helper,
}

/// What the call says about the model the agent runs on (OV170-335).
#[derive(Debug, Eq, PartialEq)]
enum Named<'a> {
    Models(Vec<&'a str>),
    /// None, or one the host ignores: the agent gets the orchestrator's own model.
    Inherited,
    /// The call cannot say, such as for a cloud session or a saved workflow.
    Unseen,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct StartCount {
    schema_version: u8,
    /// Starts while the session was not the registered orchestrator.
    starts: u32,
    /// Starts of the registered orchestrator whose brief the hook could not see.
    unticketed_starts: u32,
    updated_at_unix_seconds: u64,
}

fn text<'a>(input: &'a Value, name: &str) -> Option<&'a str> {
    input[name]
        .as_str()
        .filter(|value| !value.trim().is_empty())
}

fn named(model: Option<&str>) -> Named<'_> {
    model.map_or(Named::Inherited, |model| Named::Models(vec![model]))
}

/// The models a workflow script names for its agents. A script that starts agents and names none
/// runs them on the session's model.
fn script_models(script: &str) -> Named<'_> {
    let quotes = ['"', '\'', '`'];
    let mut mentioned = false;
    let mut models = Vec::new();
    for (at, word) in script.match_indices("model") {
        let rest = script[at + word.len()..]
            .trim_start_matches(quotes)
            .trim_start();
        let Some(value) = rest.strip_prefix(':') else {
            continue;
        };
        mentioned = true;
        let value = value.trim_start();
        if let Some(quoted) = value.strip_prefix(quotes) {
            models.extend(quoted.split(quotes).next().filter(|name| !name.is_empty()));
        }
    }
    if mentioned || !script.contains("agent(") {
        Named::Models(models)
    } else {
        Named::Inherited
    }
}

fn classify(input: &Value) -> Option<Start<'_>> {
    let call = &input["tool_input"];
    let subagent = text(input, "agent_id").is_some();
    let (kind, model) = match input["tool_name"].as_str()? {
        "mcp__ccd_session__start_session" => {
            let prompt = text(call, "prompt");
            let model = text(call, "model");
            if call["target"] == "cloud" {
                // The host picks a cloud session's model, so a missing one is not inherited.
                let model = model.map_or(Named::Unseen, |model| Named::Models(vec![model]));
                return Some(Start {
                    kind: Kind::Helper,
                    model,
                    review: prompt.map_or(Review::No, Review::Other),
                    subagent,
                });
            }
            if prompt.is_none() && text(call, "proposal_id").is_some() {
                return Some(Start {
                    kind: Kind::Proposal,
                    model: Named::Unseen,
                    review: Review::No,
                    subagent,
                });
            }
            // A fork keeps this session's model whatever the call names.
            let model = named(model.filter(|_| call["context"] != "fork"));
            match call["initiation"].as_str() {
                // Its model is fixed now: the user later starts it exactly as proposed.
                Some("own_initiative") => (by_ticket(prompt.unwrap_or_default()), model),
                Some("offer") if prompt.is_none() => return None,
                _ => (Kind::Worker(prompt.unwrap_or_default()), model),
            }
        }
        "mcp__ccd_session__hand_off_to_session" => (
            Kind::Worker(text(call, "remaining_plan").unwrap_or_default()),
            Named::Inherited,
        ),
        "Agent" | "Task" => {
            let brief = text(call, "prompt").unwrap_or_default();
            let kind = if matches!(call["isolation"].as_str(), Some("worktree" | "remote")) {
                Kind::Worker(brief)
            } else {
                by_ticket(brief)
            };
            let model = text(call, "model").filter(|_| call["subagent_type"] != "fork");
            (kind, named(model))
        }
        "Workflow" => (
            Kind::Helper,
            text(call, "script").map_or(Named::Unseen, script_models),
        ),
        SET_MODEL_TOOL if call["session_id"] != "self" => {
            (Kind::Helper, named(Some(text(call, "model")?)))
        }
        _ => return None,
    };
    let brief = text(call, "prompt").unwrap_or_default();
    let review = match input["tool_name"].as_str()? {
        "mcp__ccd_session__start_session" if call["initiation"] == "own_initiative" => {
            Review::Other(brief)
        }
        "mcp__ccd_session__start_session" | "Agent" | "Task" => Review::One(brief),
        _ => Review::No,
    };
    Some(Start {
        kind,
        model,
        review,
        subagent,
    })
}

/// A start that needs no slot by itself is a worker's once its brief carries a ticket
/// (OV170-370). A digit follows the start of every ticket, even of a cut one, but not of the
/// placeholder `hive-slot.v1...` in a text about tickets.
fn by_ticket(brief: &str) -> Kind<'_> {
    let ticketed = brief
        .split(TICKET_START)
        .skip(1)
        .any(|rest| rest.starts_with(|letter: char| letter.is_ascii_digit()));
    if ticketed && !read_only(brief) {
        Kind::Worker(brief)
    } else {
        Kind::Helper
    }
}

/// Every ticket-shaped word in the brief. Text that touches the ticket, such as a full stop,
/// is left out.
fn tickets(brief: &str) -> Vec<String> {
    brief
        .match_indices(TICKET_START)
        .map(|(start, _)| {
            brief[start..]
                .split(|letter: char| !letter.is_ascii_alphanumeric() && !".-".contains(letter))
                .next()
                .unwrap_or_default()
                .split('.')
                .take(5)
                .collect::<Vec<_>>()
                .join(".")
        })
        .collect()
}

fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn same_folder(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (std::fs::canonicalize(left), std::fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

/// The checkout holding the record of the Hive project or Hive source repository around `cwd`.
/// The user root's own `.hive` is no project.
fn project(cwd: &Path, user_root: &Path) -> Result<Option<Checkout>, String> {
    for folder in cwd.ancestors().take(64) {
        if same_folder(folder, user_root) {
            break;
        }
        match resolve_checkout(folder) {
            Ok(checkout) => {
                let found = checkout.is_source() || is_folder(&checkout.main.join(".hive"));
                if found && !same_folder(&checkout.main, user_root) {
                    return Ok(Some(checkout));
                }
            }
            Err(error) if is_folder(&folder.join(".hive")) => return Err(error),
            Err(_) => {}
        }
        if std::fs::symlink_metadata(folder.join(".git")).is_ok() {
            break;
        }
    }
    Ok(None)
}

/// The record folder when it is there; judging a start never creates it.
pub(super) fn existing_record(checkout: &Checkout) -> Result<Option<Dir>, String> {
    let mut folder = hive_core::dir_open::open_ambient_dir(&checkout.main, ambient_authority())
        .map_err(|error| format!("cannot open the main checkout: {error}"))?;
    for name in checkout.ledger().split('/') {
        match folder.symlink_metadata(name) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err(format!("{name} in the slot record path is not a folder")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot inspect the slot record: {error}")),
        }
        folder = folder
            .open_dir(name)
            .map_err(|error| format!("cannot open the slot record: {error}"))?;
    }
    Ok(Some(folder))
}

/// Why the orchestrator's start has no usable ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Missing {
    NoTicket,
    /// Another generation, a released slot or an unknown ticket.
    Stale,
    /// The reservation already has its worker.
    Used,
}

enum Judged {
    /// Not the registered orchestrator.
    Unregistered,
    Allowed,
    Unseen,
    Missing(Missing, u32),
    Model(ModelProblem),
    Review(PermitUse, String, bool),
    Permit(PermitProblem),
}

/// Why an agent of the orchestrator may not start on the model of its call (OV170-335).
#[derive(Debug, Eq, PartialEq)]
enum ModelProblem {
    TopTier(String),
    /// No model named; the slot's model, when the start has a slot that records one.
    Inherited(Option<String>),
    /// The slot was claimed without a model, by an older Hive.
    NoRecord,
    /// The slot's model and the call's.
    Differs(String, String),
}

/// Judge the model of a start. `slot` is a worker's reservation.
fn model_problem(
    known: &KnownModels,
    host: &str,
    model: &Named<'_>,
    slot: Option<&SlotTask>,
) -> Option<ModelProblem> {
    let slot_model = slot.and_then(|task| task.model.as_deref());
    let models = match model {
        Named::Models(models) => models.as_slice(),
        // The hook input names this session's model but neither the subagent definition's nor
        // `CLAUDE_CODE_SUBAGENT_MODEL`, which come first, so the real one stays unknown.
        Named::Inherited => return Some(ModelProblem::Inherited(slot_model.map(str::to_owned))),
        Named::Unseen => &[],
    };
    if let Some(top) = models
        .iter()
        .copied()
        .chain(slot_model)
        .find(|model| known.top_tier(host, model).is_some())
    {
        return Some(ModelProblem::TopTier(top.to_owned()));
    }
    if slot.is_some() && slot_model.is_none() {
        return Some(ModelProblem::NoRecord);
    }
    let recorded = slot_model?;
    models
        .iter()
        .find(|model| !known.same(host, recorded, model))
        .map(|model| ModelProblem::Differs(recorded.to_owned(), (*model).to_owned()))
}

fn judge(
    checkout: &Checkout,
    host: &str,
    session: &str,
    start: &Start<'_>,
    user_root: &Path,
    now: u64,
) -> Result<Judged, String> {
    let Some(root) = existing_record(checkout)? else {
        return Ok(Judged::Unregistered);
    };
    if root.symlink_metadata(super::GENERATIONS).is_err() {
        return Ok(Judged::Unregistered);
    }
    let record = Record::open(checkout, &root, now)?;
    let Some(generation) = record
        .current()?
        .filter(|current| {
            current
                .owner
                .as_ref()
                .is_some_and(|owner| owner.host == host && owner.session_id == session)
        })
        .map(|current| current.generation)
    else {
        return Ok(Judged::Unregistered);
    };
    let by_model = |slot: Option<&SlotTask>| {
        let known = KnownModels::read(Some(user_root), i64::try_from(now).unwrap_or(i64::MAX));
        match model_problem(&known, host, &start.model, slot) {
            None => Judged::Allowed,
            Some(ModelProblem::TopTier(top)) => {
                review(&root, &known, (host, session), generation, start, slot, now)
                    .unwrap_or(Judged::Model(ModelProblem::TopTier(top)))
            }
            Some(problem) => Judged::Model(problem),
        }
    };
    let brief = match start.kind {
        Kind::Worker(brief) => brief,
        Kind::Proposal => return Ok(Judged::Unseen),
        Kind::Helper => return Ok(by_model(None)),
    };
    if read_only(brief) {
        return Ok(by_model(None));
    }
    let mut missing = Missing::NoTicket;
    let mut damaged = None;
    for ticket in tickets(brief) {
        match check_ticket(&record, Action::Verify, &ticket, false) {
            Ok(Ok((_, task))) if task.state == SlotState::Launching => {
                return Ok(by_model(Some(&task)))
            }
            Ok(Ok(_)) => missing = Missing::Used,
            Ok(Err(_)) if missing == Missing::NoTicket => missing = Missing::Stale,
            Ok(Err(_)) => {}
            Err(error) => damaged = Some(error),
        }
    }
    damaged.map_or(Ok(Judged::Missing(missing, generation)), Err)
}

/// What a review permit makes of a tier 1 start (OV170-343). `None`: it shows no permit, so it is
/// refused like any other.
fn review(
    root: &Dir,
    known: &KnownModels,
    (host, session): (&str, &str),
    generation: u32,
    start: &Start<'_>,
    slot: Option<&SlotTask>,
    now: u64,
) -> Option<Judged> {
    let refused = |problem| Some(Judged::Permit(problem));
    // `claim` spent the permit for a reservation; its ticket stands for it.
    let permit = if let Some(task) = slot {
        permit::of_ticket(root, &task.ticket_digest, now).transpose()?
    } else {
        let (Review::One(brief) | Review::Other(brief)) = start.review else {
            return None;
        };
        Presented::in_brief(brief)?
            .and_then(|presented| permit::check(root, &presented, generation, now))
    };
    let permit = match permit {
        Ok(permit) => permit,
        Err(problem) => return refused(problem),
    };
    if start.subagent {
        return refused(PermitProblem::NotOwner);
    }
    let (Review::One(_), Named::Models(models)) = (start.review, &start.model) else {
        return refused(PermitProblem::Route);
    };
    let [model] = models.as_slice() else {
        return refused(PermitProblem::Route);
    };
    if let Some(recorded) = slot.and_then(|task| task.model.as_deref()) {
        if !known.same(host, recorded, model) {
            let problem = ModelProblem::Differs(recorded.to_owned(), (*model).to_owned());
            return Some(Judged::Model(problem));
        }
    }
    let used = PermitUse {
        schema_version: 1,
        id: permit.id,
        gate: permit::HOOK.to_owned(),
        host: host.to_owned(),
        session_id: session.to_owned(),
        model: (*model).to_owned(),
        used_at_unix_seconds: now,
        task_id: slot.map(|task| task.task_id.clone()),
        ticket_digest: slot.map(|task| task.ticket_digest.clone()),
    };
    Some(Judged::Review(used, permit.product_version, slot.is_some()))
}

fn read_only(brief: &str) -> bool {
    brief.lines().any(|line| line.trim() == READ_ONLY_LINE)
}

/// Add one start to the session's count and answer the new count. Files nobody wrote for seven
/// days go first, so an old count of the same session starts again.
fn count(
    checkout: &Checkout,
    host: &str,
    session: &str,
    registered: bool,
    now: u64,
) -> Result<u32, String> {
    let root = open_record(checkout).map_err(|problem| problem.reason)?;
    let starts = open_or_create_directory(&root, STARTS)?;
    let mut attempt = 0;
    let _lock = loop {
        match acquire_named_lock(&starts, STARTS_LOCK) {
            Ok(lock) => break lock,
            Err(error) if attempt >= STARTS_LOCK_ATTEMPTS => return Err(error),
            Err(_) => {
                attempt += 1;
                std::thread::sleep(LOCK_PAUSE);
            }
        }
    };
    for name in names(&starts)? {
        if name != STARTS_LOCK && folder_age(&starts, &name, now) > KEEP_SECONDS {
            let _ = starts.remove_file(&name);
        }
    }
    let name = count_file(host, session);
    let mut counted = read_json::<StartCount>(&starts, &name)?.unwrap_or_default();
    let value = if registered {
        &mut counted.unticketed_starts
    } else {
        &mut counted.starts
    };
    *value = value.saturating_add(1);
    let total = *value;
    counted.schema_version = 1;
    counted.updated_at_unix_seconds = now;
    replace_json(&starts, &name, &counted)?;
    Ok(total)
}

fn count_file(host: &str, session: &str) -> String {
    done_file_name(&format!("{host}\n{session}"))
}

/// The starts of the registered orchestrator that carried no brief, for `session slot status`.
/// `None` when the count cannot be read.
pub(super) fn unticketed_starts(root: &Dir, owner: Option<&OwnerRecord>) -> Option<u32> {
    let Some(owner) = owner else {
        return Some(0);
    };
    if root.symlink_metadata(STARTS).is_err() {
        return Some(0);
    }
    let starts = root.open_dir(STARTS).ok()?;
    read_json::<StartCount>(&starts, &count_file(&owner.host, &owner.session_id))
        .ok()
        .map(|counted| counted.map_or(0, |counted| counted.unticketed_starts))
}

/// Judge one tool call from the hook input.
pub(crate) fn judge_start(
    host: &str,
    input: &Value,
    user_root: &Path,
    korean: bool,
    now: u64,
) -> StartGate {
    let Some(start) = classify(input) else {
        return StartGate::Pass;
    };
    let (Some(session), Some(cwd)) = (text(input, "session_id"), text(input, "cwd")) else {
        return StartGate::Pass;
    };
    let checkout = match project(Path::new(cwd), user_root) {
        Ok(Some(checkout)) => checkout,
        Ok(None) => return StartGate::Pass,
        Err(_) if start.kind == Kind::Helper => return StartGate::Pass,
        Err(_) => return StartGate::Notice(unreadable(korean)),
    };
    // Another command may be replacing a record file at this moment, so look again first.
    let mut attempt = 0;
    let judged = loop {
        match judge(&checkout, host, session, &start, user_root, now) {
            Ok(judged) => break judged,
            Err(_) if attempt + 1 < READ_ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(LOCK_PAUSE);
            }
            Err(_) if start.kind == Kind::Helper => return StartGate::Pass,
            Err(_) => return StartGate::Notice(unreadable(korean)),
        }
    };
    let registered = match judged {
        Judged::Allowed => return StartGate::Pass,
        Judged::Missing(missing, generation) => {
            return StartGate::Refuse(refusal(missing, generation, host, session, korean))
        }
        Judged::Model(problem) => return StartGate::Refuse(model_refusal(&problem, host, korean)),
        Judged::Permit(problem) => return StartGate::Refuse(permit::refusal(&problem, korean)),
        Judged::Review(used, product_version, claimed) => {
            return StartGate::Review(Box::new(ReviewStart {
                checkout,
                used,
                product_version,
                claimed,
            }))
        }
        Judged::Unseen => true,
        Judged::Unregistered => match start.kind {
            Kind::Helper => return StartGate::Pass,
            Kind::Worker(brief) if read_only(brief) => return StartGate::Pass,
            Kind::Worker(_) | Kind::Proposal => false,
        },
    };
    match count(&checkout, host, session, registered, now) {
        Ok(total) if registered => StartGate::Notice(unseen(total, korean)),
        Ok(total) if total >= NOTICE_FROM => StartGate::Notice(unregistered(total, korean)),
        Ok(_) => StartGate::Pass,
        Err(_) => StartGate::Notice(unreadable(korean)),
    }
}

fn refusal(missing: Missing, generation: u32, host: &str, session: &str, korean: bool) -> String {
    let claim = format!(
        "hive session slot claim --target <project> --host {host} --session-id {session} --process-id <pid> --generation {generation} --task <id> --model <model>"
    );
    if korean {
        let why = match missing {
            Missing::NoTicket => "작업 안내에 번호표가 없음",
            Missing::Stale => "번호표가 지난 세대의 것이거나 반환된 자리의 것임",
            Missing::Used => "이미 작업자가 시작한 자리의 번호표임",
        };
        format!("지휘 세션의 작업자 시작을 이번 한 번 거부함(hive.slot-ticket-required): {why}. 턴은 계속됨. 먼저 `{claim}`로 자리를 예약하고, 받은 번호표(hive-slot.v1...)를 작업 안내(prompt)에 넣고 예약한 모델을 model에 지정해 다시 시작할 것. 예약이 거부되면 시작하지 말 것. 파일을 쓰지 않는 세션이면 작업 안내에 `{READ_ONLY_LINE}` 한 줄만 넣을 것")
    } else {
        let why = match missing {
            Missing::NoTicket => "the brief has no slot ticket",
            Missing::Stale => "the ticket is from an older generation or a released slot",
            Missing::Used => "the ticket's slot already has its worker",
        };
        format!("This worker start of the orchestrator is refused once (hive.slot-ticket-required): {why}. The turn goes on. First reserve a slot with `{claim}`, put the ticket it returns (hive-slot.v1...) in the brief (prompt), name the claimed model as `model` and start again. If claim refuses, start nothing. For a session that writes no files, put the line `{READ_ONLY_LINE}` in the brief instead")
    }
}

fn model_refusal(problem: &ModelProblem, host: &str, korean: bool) -> String {
    let roster = format!(
        "hive roster models --target <project> --user-root <home> --host {host} --role worker"
    );
    let (code, why) = match (problem, korean) {
        (ModelProblem::TopTier(model), true) => (
            "hive.slot-model-top-tier",
            format!("{model}은(는) 1등급 모델이고, 1등급은 지휘 세션만 사용함"),
        ),
        (ModelProblem::TopTier(model), false) => (
            "hive.slot-model-top-tier",
            format!("{model} is a tier 1 model, and only the commanding session runs on tier 1"),
        ),
        (ModelProblem::Inherited(slot), true) => (
            "hive.slot-model-required",
            format!(
                "모델이 지정되지 않아 지휘 세션의 모델을 그대로 물려받음. 이어받은 대화(fork)와 인계 도구는 모델을 지정할 수 없으므로 새 세션(context: fresh)으로 시작할 것{}",
                slot.as_ref().map_or_else(String::new, |slot| format!(". 자리에 기록된 모델은 {slot}"))
            ),
        ),
        (ModelProblem::Inherited(slot), false) => (
            "hive.slot-model-required",
            format!(
                "it names no model, so it would inherit the commanding session's. A fork and the handoff tool cannot set a model: start a new session (context: fresh) instead{}",
                slot.as_ref().map_or_else(String::new, |slot| format!(". The slot records the model {slot}: name that one"))
            ),
        ),
        (ModelProblem::NoRecord, true) => (
            "hive.slot-model-required",
            "예약한 자리에 모델 기록이 없음. `hive session slot update --ticket <번호표> --model <모델>`로 먼저 기록할 것".to_owned(),
        ),
        (ModelProblem::NoRecord, false) => (
            "hive.slot-model-required",
            "the claimed slot records no model. Record it first with `hive session slot update --ticket <ticket> --model <model>`".to_owned(),
        ),
        (ModelProblem::Differs(slot, call), true) => (
            "hive.slot-model-mismatch",
            format!("자리에 기록된 모델은 {slot}, 시작하려는 모델은 {call}. 자리의 모델로 시작하거나 `hive session slot update --ticket <번호표> --model <모델>`로 기록을 바꿀 것"),
        ),
        (ModelProblem::Differs(slot, call), false) => (
            "hive.slot-model-mismatch",
            format!("the slot records the model {slot} and this start names {call}. Start on the slot's model, or change the record with `hive session slot update --ticket <ticket> --model <model>`"),
        ),
    };
    if korean {
        format!("지휘 세션의 시작을 이번 한 번 거부함({code}): {why}. 턴은 계속됨. `{roster}`가 답하는 2등급 이하 모델을 시작 도구의 model에 지정해 다시 시작할 것")
    } else {
        format!("This start of the orchestrator is refused once ({code}): {why}. The turn goes on. Name a model of tier 2 or lower, as `{roster}` answers, in the start tool's `model` and start again")
    }
}

fn unregistered(total: u32, korean: bool) -> String {
    if korean {
        format!("Hive 작업자 자리: 이 세션이 새 작업자 세션을 {total}번째 시작함(동시에 일하는 수가 아닌 시작 시도 횟수). 지휘 등록이 없어 작업자 상한이 적용되지 않음. 상한을 적용하려면 orchestrator Skill을 부르거나 `hive session slot takeover`로 등록")
    } else {
        format!("Hive worker slots: this session is starting worker session number {total} (start attempts, not workers running now). It is not registered as the orchestrator, so no worker cap applies. To apply it, call the orchestrator Skill or register with `hive session slot takeover`")
    }
}

fn unseen(total: u32, korean: bool) -> String {
    if korean {
        format!("Hive 작업자 자리: 제안 번호로 시작해 번호표를 확인하지 못함(이 지휘 세션에서 {total}번째). 자리를 예약하지 않았다면 `hive session slot claim`으로 예약하고 작업자에게 번호표를 전달할 것")
    } else {
        format!("Hive worker slots: this start names only a proposal, so its ticket could not be checked (number {total} in this orchestrator session). If no slot is reserved for it, run `hive session slot claim` and send the worker its ticket")
    }
}

fn unreadable(korean: bool) -> String {
    if korean {
        "Hive 작업자 자리: 자리 기록을 읽거나 쓰지 못해 번호표 확인 없이 시작함. `hive session slot status`로 기록 확인".to_owned()
    } else {
        "Hive worker slots: the slot record could not be read or written, so this start goes on without a ticket check. Look at it with `hive session slot status`".to_owned()
    }
}

#[cfg(test)]
#[path = "slot_start_tests.rs"]
mod tests;
