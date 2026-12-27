//! `hive session slot permit` and the gates that spend it (OV170-343, ADR-0035).
//!
//! The commanding session records a permit after the user approved the pre-stable review. The
//! permit's token is drawn here and returned once, so no text, option or variable an agent
//! writes on its own stands in for it. One gate spends it: the Claude start hook, or `claim`,
//! which is the gate on Codex and Antigravity.
//!
//! The record tells sessions apart by what the host reports. It is no wall against a program
//! that writes the record files itself with the same user account.

use super::{
    check_owner, create_file, names, open_or_create_directory, read_json, refused, render, result,
    start::existing_record, Action, Arguments, Checkout, Record,
};
use crate::bilingual::either;
use crate::session::SessionResult;
use cap_std::fs::Dir;
use hive_core::review_permit::{
    is_stable_version, render_token, token_names, PermitProblem, PermitUse, Presented,
    ReviewPermit, PERMIT_FOLDER, PERMIT_SECONDS, PRE_STABLE_REVIEW,
};
use serde_json::{json, Value};
use std::path::Path;

#[path = "slot_permit_shell.rs"]
mod shell;

/// The gate names in a use record.
pub(super) const HOOK: &str = "start-hook";
pub(super) const CLAIM: &str = "slot-claim";
const USED: &str = ".used.json";
const STARTED: &str = ".started.json";
/// Permits `status` lists, newest first.
const SHOWN: usize = 20;
const ASK_USER: &str = "start no tier 1 reviewer. Ask the user to approve the one pre-stable review of this version; after their own answer the commanding session records a new permit with `hive session slot permit`";
const ASK_USER_KO: &str = "1등급 검토자를 시작하지 않기. 이 버전의 정식판 직전 검토 1회를 승인할지 사용자에게 묻기. 사용자가 직접 답한 뒤에만 지휘 세션이 `hive session slot permit` 명령으로 새 허가를 기록하기";

fn folder(root: &Dir) -> Result<Option<Dir>, PermitProblem> {
    match root.symlink_metadata(PERMIT_FOLDER) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => root
            .open_dir(PERMIT_FOLDER)
            .map(Some)
            .map_err(|_| PermitProblem::Unreadable),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(_) | Err(_) => Err(PermitProblem::Unreadable),
    }
}

fn exists(folder: &Dir, name: &str) -> bool {
    !matches!(
        folder.symlink_metadata(name),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

/// The recorded permit that covers what is presented.
pub(super) fn check(
    root: &Dir,
    presented: &Presented,
    generation: u32,
    now: u64,
) -> Result<ReviewPermit, PermitProblem> {
    let (_, id) = token_names(&presented.token).ok_or(PermitProblem::Invalid)?;
    let folder = folder(root)?.ok_or(PermitProblem::Invalid)?;
    let permit = read_json::<ReviewPermit>(&folder, &format!("{id}.json"))
        .map_err(|_| PermitProblem::Unreadable)?
        .ok_or(PermitProblem::Invalid)?;
    let used = exists(&folder, &format!("{id}{USED}"));
    permit.judge(presented, generation, used, now)?;
    Ok(permit)
}

/// The permit `claim` spent for the reservation of this ticket, while its reviewer has not
/// started. `None`: the reservation was made without a permit.
pub(super) fn of_ticket(
    root: &Dir,
    ticket_digest: &str,
    now: u64,
) -> Result<Option<ReviewPermit>, PermitProblem> {
    let Some(folder) = folder(root)? else {
        return Ok(None);
    };
    for name in names(&folder).map_err(|_| PermitProblem::Unreadable)? {
        let Some(id) = name.strip_suffix(USED) else {
            continue;
        };
        let Ok(Some(used)) = read_json::<PermitUse>(&folder, &name) else {
            continue;
        };
        if used.gate != CLAIM || used.ticket_digest.as_deref() != Some(ticket_digest) {
            continue;
        }
        let permit = read_json::<ReviewPermit>(&folder, &format!("{id}.json"))
            .ok()
            .flatten()
            .ok_or(PermitProblem::Unreadable)?;
        if exists(&folder, &format!("{id}{STARTED}")) {
            return Err(PermitProblem::Used);
        }
        if now >= permit.expires_at_unix_seconds {
            return Err(PermitProblem::Expired);
        }
        return Ok(Some(permit));
    }
    Ok(None)
}

/// Spend the permit: the file system creates the use record for one caller only.
fn spend(root: &Dir, ending: &str, used: &PermitUse) -> Result<String, PermitProblem> {
    let folder = folder(root)?.ok_or(PermitProblem::Unreadable)?;
    let name = format!("{}{ending}", used.id);
    let bytes = render(used).map_err(|_| PermitProblem::Unreadable)?;
    match create_file(&folder, &name, &bytes) {
        Ok(()) => Ok(name),
        Err(_) if exists(&folder, &name) => Err(PermitProblem::Used),
        Err(_) => Err(PermitProblem::Unreadable),
    }
}

/// `claim` spends the permit for the reservation it is making.
pub(super) fn spend_on_claim(root: &Dir, used: &PermitUse) -> Result<String, PermitProblem> {
    spend(root, USED, used)
}

/// The one start a permit lets through; the hook spends it when nothing else holds it back.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ReviewStart {
    pub(super) checkout: Checkout,
    pub(super) used: PermitUse,
    pub(super) product_version: String,
    /// `claim` spent the permit already, and this is the start of its slot.
    pub(super) claimed: bool,
}

impl ReviewStart {
    /// The line that goes with the start, or why it is refused after all.
    pub(crate) fn spend(&self, korean: bool) -> Result<String, String> {
        let ending = if self.claimed { STARTED } else { USED };
        existing_record(&self.checkout)
            .ok()
            .flatten()
            .ok_or(PermitProblem::Unreadable)
            .and_then(|root| spend(&root, ending, &self.used))
            .map_err(|problem| refusal(&problem, korean))?;
        let (version, model) = (&self.product_version, &self.used.model);
        Ok(if korean {
            format!("Hive 검토 허가: {version} 정식판 직전 검토 1회를 {model}(으)로 시작함. 허가를 썼으므로 다음 1등급 시작은 다시 거부함")
        } else {
            format!("Hive review permit: the one pre-stable review of {version} starts on {model}. The permit is spent, so the next tier 1 start is refused again")
        })
    }
}

/// The hook's words for a start whose permit does not hold.
pub(super) fn refusal(problem: &PermitProblem, korean: bool) -> String {
    let (code, why) = (problem.code(), problem.say(korean));
    if korean {
        format!("1등급 모델의 시작을 거부함({code}): {why}. 턴은 계속됨. 1등급은 지휘 세션만 사용하며, 예외는 사용자가 승인한 정식판 직전 검토 1회뿐. 새 허가는 사용자의 답을 받은 뒤 지휘 세션이 `hive session slot permit`로 기록할 것")
    } else {
        format!("This tier 1 start is refused ({code}): {why}. The turn goes on. Only the commanding session runs on tier 1; the one exception is a pre-stable review the user approved. Only after the user's own answer does the commanding session record a new permit with `hive session slot permit`")
    }
}

/// The same refusal as a command's answer; its data has both languages.
pub(super) fn refused_answer(
    action: Action,
    problem: &PermitProblem,
    korean: bool,
) -> SessionResult {
    let mut answer = refused(
        action,
        problem.code(),
        problem.say(korean),
        either(korean, ASK_USER_KO, ASK_USER),
    );
    answer.data = Some(json!({
        "changed": false,
        "started": false,
        "display": {"ko": problem.say(true), "en": problem.say(false)},
    }));
    answer
}

/// The permit a `claim` names with its two options.
pub(super) fn presented(arguments: &Arguments) -> Option<Presented> {
    Some(Presented {
        purpose: PRE_STABLE_REVIEW.to_owned(),
        product_version: arguments.product_version.clone()?,
        token: arguments.review_permit.clone()?,
    })
}

/// `hive roster models --pre-stable-review` for a tier 1 model: whether the permit holds now. It
/// starts nothing, so it spends nothing.
pub(crate) fn permit_problem(
    target: &Path,
    product_version: &str,
    token: &str,
    now: u64,
) -> Option<PermitProblem> {
    let presented = Presented {
        purpose: PRE_STABLE_REVIEW.to_owned(),
        product_version: product_version.to_owned(),
        token: token.to_owned(),
    };
    let judge = || {
        let unreadable = |_: String| PermitProblem::Unreadable;
        let checkout = super::resolve_checkout(target).map_err(unreadable)?;
        let root = existing_record(&checkout)
            .map_err(unreadable)?
            .filter(|root| root.symlink_metadata(super::GENERATIONS).is_ok())
            .ok_or(PermitProblem::Invalid)?;
        let record = Record::open(&checkout, &root, now).map_err(unreadable)?;
        let generation = record.current().map_err(unreadable)?;
        let generation = generation.map_or(0, |current| current.generation);
        check(&root, &presented, generation, now)
    };
    judge().err()
}

/// A shell command that would record a permit, as the hook sees it before a subagent runs it.
/// A subagent has the session ID of its parent, so only the hook can tell the two apart.
/// The words alone also stand in file names and texts, so a command that clearly only reads
/// passes (OV170-398).
pub(crate) fn subagent_refusal(input: &Value, korean: bool) -> Option<String> {
    // The terminal panel may run any shell, so its text is never judged as reading.
    let powershell = match input["tool_name"].as_str()? {
        "Bash" => Some(false),
        "PowerShell" => Some(true),
        "mcp__terminal__run_in_terminal" => None,
        _ => return None,
    };
    if input["agent_id"].as_str().is_none_or(str::is_empty) {
        return None;
    }
    let command = input["tool_input"]["command"].as_str()?;
    let words: Vec<&str> = command
        .split(|letter: char| !letter.is_ascii_alphanumeric() && letter != '-')
        .filter(|word| !word.is_empty())
        .collect();
    let named = words
        .windows(3)
        .any(|words| words == ["session", "slot", "permit"]);
    let reads = powershell.is_some_and(|powershell| shell::only_reads(command, powershell));
    (named && !reads).then(|| refusal(&PermitProblem::NotOwner, korean))
}

/// Whether this command runs for a worker: its shell belongs to another session, or its folder
/// is the worktree of a reservation.
fn from_worker(record: &Record<'_>, arguments: &Arguments) -> Result<bool, String> {
    if let Some(session) = crate::usage_control::calling_claude_session() {
        if arguments.host.as_deref() != Some("claude")
            || arguments.session_id.as_deref() != Some(session.as_str())
        {
            return Ok(true);
        }
    }
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let here = [
        std::env::current_dir().ok().and_then(|path| real(&path)),
        real(&record.checkout.target),
    ];
    let main = real(&record.checkout.main);
    for entry in record.slot_entries()? {
        let worktree = entry
            .task
            .ok()
            .flatten()
            .and_then(|task| task.worktree)
            .and_then(|worktree| real(&record.checkout.main.join(worktree)))
            .filter(|worktree| Some(worktree) != main.as_ref());
        if let Some(worktree) = worktree {
            if here
                .iter()
                .flatten()
                .any(|path| path.starts_with(&worktree))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `permit`: record one approval. Only the commanding session of the current generation may.
#[allow(clippy::too_many_lines)]
pub(super) fn grant(record: &Record<'_>, arguments: &Arguments) -> Result<SessionResult, String> {
    let action = Action::Permit;
    let korean = arguments.korean();
    let generation = match check_owner(record, action, arguments)? {
        Ok(generation) => generation,
        Err(refusal) => return Ok(refusal),
    };
    let process_id = arguments.process_id.unwrap_or_default();
    let owner = record.current()?.and_then(|current| current.owner);
    if owner.is_none_or(|owner| owner.process_id != process_id) || from_worker(record, arguments)? {
        return Ok(refused_answer(action, &PermitProblem::NotOwner, korean));
    }
    let purpose = arguments.purpose.as_deref().unwrap_or_default();
    if purpose != PRE_STABLE_REVIEW {
        return Ok(refused_answer(
            action,
            &PermitProblem::Purpose(purpose.to_owned()),
            korean,
        ));
    }
    if let Some(open) = listed(record.root, generation, record.now)
        .iter()
        .find(|permit| permit["state"] == "open")
    {
        let version = open["product_version"].as_str();
        let until = crate::discord::utc_time(open["expires_at_unix_seconds"].as_u64().unwrap_or(0));
        return Ok(refused(
            action,
            "hive.review-permit-open",
            either(
                korean,
                format!(
                    "{} 검토 허가가 아직 열려 있음. 기한: {until}",
                    version.unwrap_or("다른")
                ),
                format!(
                    "a permit for {} is still open until {until}",
                    version.unwrap_or("a review")
                ),
            ),
            either(
                korean,
                "열려 있는 허가로 검토를 시작하기. 허가 번호를 모르면 기한이 지날 때까지 기다리기",
                "start the review with the open permit; without its token, wait until it expires",
            ),
        ));
    }
    let token = render_token(&super::nonce()?);
    let (token_digest, id) =
        token_names(&token).ok_or_else(|| "the drawn permit is invalid".to_owned())?;
    let presented = Presented {
        purpose: purpose.to_owned(),
        product_version: arguments.product_version.clone().unwrap_or_default(),
        token,
    };
    let permit = ReviewPermit {
        schema_version: 1,
        id: id.clone(),
        purpose: presented.purpose.clone(),
        product_version: presented.product_version.clone(),
        token_digest,
        generation,
        host: arguments.host.clone().unwrap_or_default(),
        session_id: arguments.session_id.clone().unwrap_or_default(),
        process_id,
        approval: arguments.approval.clone().unwrap_or_default(),
        recorded_at_unix_seconds: record.now,
        expires_at_unix_seconds: record.now + PERMIT_SECONDS,
    };
    let folder = open_or_create_directory(record.root, PERMIT_FOLDER)?;
    let name = format!("{id}.json");
    create_file(&folder, &name, &render(&permit)?)?;
    let (version, until) = (
        &permit.product_version,
        crate::discord::utc_time(permit.expires_at_unix_seconds),
    );
    Ok(result(
        action,
        "hive.review-permit-recorded",
        either(
            korean,
            format!("{version} 정식판 직전의 1등급 검토를 1회 시작할 수 있음. 기한: {until}"),
            format!("one tier 1 pre-stable review of {version} may start until {until}"),
        ),
        vec![format!(
            "{}/{PERMIT_FOLDER}/{name}",
            record.checkout.ledger()
        )],
        Some(
            either(
                korean,
                "Claude Code: 검토자에게 주는 작업 안내에 `brief_line`을 한 줄로 따로 넣고 1등급 모델을 지정하기. Codex와 Antigravity: 먼저 --review-permit과 --product-version으로 검토자의 자리를 예약하기",
                "Claude Code: put `brief_line` on its own line in the reviewer's brief and name the tier 1 model. Codex and Antigravity: claim the reviewer's slot with --review-permit and --product-version first",
            )
            .to_owned(),
        ),
        json!({
            "id": permit.id,
            "review_permit": presented.token,
            "brief_line": presented.brief_line(),
            "purpose": permit.purpose,
            "product_version": permit.product_version,
            "generation": generation,
            "expires_at_unix_seconds": permit.expires_at_unix_seconds,
        }),
    ))
}

/// Every permit on record, newest first, for `status`. The token is never among them.
pub(super) fn listed(root: &Dir, generation: u32, now: u64) -> Vec<Value> {
    let Ok(Some(folder)) = folder(root) else {
        return Vec::new();
    };
    let mut permits: Vec<(u64, Value)> = names(&folder)
        .unwrap_or_default()
        .iter()
        .filter_map(|name| name.strip_suffix(".json").filter(|id| !id.contains('.')))
        .map(|id| {
            let Ok(Some(permit)) = read_json::<ReviewPermit>(&folder, &format!("{id}.json")) else {
                return (0, json!({"id": id, "state": "damaged"}));
            };
            let spent = exists(&folder, &format!("{id}{USED}"));
            let used = read_json::<PermitUse>(&folder, &format!("{id}{USED}"))
                .ok()
                .flatten();
            let state = if spent {
                "used"
            } else if permit.generation != generation {
                "stale"
            } else if now >= permit.expires_at_unix_seconds {
                "expired"
            } else {
                "open"
            };
            let started = used.as_ref().is_some_and(|used| used.gate == HOOK)
                || exists(&folder, &format!("{id}{STARTED}"));
            (
                permit.recorded_at_unix_seconds,
                json!({
                    "id": id,
                    "state": state,
                    "purpose": permit.purpose,
                    "product_version": permit.product_version,
                    "generation": permit.generation,
                    "recorded_by": {"host": permit.host, "session_id": permit.session_id},
                    "approval": permit.approval,
                    "recorded_at_unix_seconds": permit.recorded_at_unix_seconds,
                    "expires_at_unix_seconds": permit.expires_at_unix_seconds,
                    "used": used.map(|used| json!({
                        "gate": used.gate,
                        "model": used.model,
                        "task_id": used.task_id,
                        "used_at_unix_seconds": used.used_at_unix_seconds,
                    })),
                    // Seen by the Claude hook only; a claim on another host never shows it.
                    "start_seen": started,
                }),
            )
        })
        .collect();
    permits.sort_by_key(|(recorded, _)| std::cmp::Reverse(*recorded));
    permits.truncate(SHOWN);
    permits.into_iter().map(|(_, permit)| permit).collect()
}

/// What `permit` needs besides the owner's identity.
pub(super) fn required(arguments: &Arguments) -> Result<(), String> {
    let blank = |value: &Option<String>| value.as_deref().is_none_or(|it| it.trim().is_empty());
    for (name, value) in [
        ("--purpose", &arguments.purpose),
        ("--product-version", &arguments.product_version),
        ("--approval", &arguments.approval),
    ] {
        if blank(value) {
            return Err(format!("missing required option {name}"));
        }
    }
    Ok(())
}

/// A claim names a permit together with the version it reviews.
pub(super) fn claim_options(arguments: &Arguments) -> Result<(), String> {
    if arguments.review_permit.is_some() == arguments.product_version.is_some() {
        return Ok(());
    }
    Err("session slot claim needs --review-permit and --product-version together".to_owned())
}

/// The reviewed version, checked as it is read.
pub(super) fn stable_version(value: &str) -> Result<String, String> {
    is_stable_version(value)
        .then(|| value.to_owned())
        .ok_or_else(|| "--product-version must be a stable version such as 0.17.0".to_owned())
}

#[cfg(test)]
#[path = "slot_permit_tests.rs"]
mod tests;
