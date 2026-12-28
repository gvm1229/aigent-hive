//! One check for every automatic run (OV170-172, design "자동 실행 허가 검사").
//!
//! Every path that spends usage without the user typing the request calls
//! [`authorize_automatic_dispatch`], and nothing automatic starts without its answer. The answer
//! is a one-use permit bound to the host session, process, kind of work, work ID, policy digest
//! and measurement digest, valid for [`PERMIT_SECONDS`]. [`consume_automatic_permit`] spends it
//! once; a changed policy, a passed minute, another session or a second use is refused.
//!
//! Rules on top of `hive usage check` (decision 32, design 7th round):
//! - A session without its own current measurement is judged by the user's newest reading of the
//!   same tool, when that is at most 15 minutes old (OV170-329).
//! - Without any usable measurement every kind goes on with the "usage unconfirmed" label
//!   (`hive.usage-observation-warning`): the usage monitor never acts because usage is unknown.
//! - `auto` with zero allowed slots, or a limit at or below the user's threshold, starts nothing.
//! - `hive.usage-session-bypassed` and `hive.usage-disabled` stay passes because the user chose
//!   them; the permit records the code so reports can show it.
//! - An account with nothing to measure is refused (`hive.usage-structurally-unavailable`)
//!   unless the user granted this session the structural exception (OV170-173); then it passes
//!   as `hive.usage-structural-exception` with at most 2 slots and the "usage unconfirmed" label.
//! - The user decides last (OV170-298): a usage refusal passes as `hive.usage-user-go-ahead` when
//!   the user said to go ahead in this session or switched the automatic limit off.
//! - The user's approval of a task (OV170-461) passes `hive.usage-auto-wait-reset` for that task id
//!   as `hive.usage-task-approved`, never at the user's own floor. Its stop value refuses with
//!   `hive.usage-approval-stop`.
//! - A drive under the work folder or the user root with less free space than 10% of its size
//!   refuses new automatic work (`hive.disk-floor`), and so does a failed measurement
//!   (`hive.disk-unmeasured`, OV170-188). Usage choices never pass this floor.
//! - A permit that cannot be written changes no answer (OV170-368): work the check lets start
//!   starts, and the result says so ([`PERMIT_UNSAVED`]).

use super::{
    auto_mode, bind_session, dispatch_preflight, effective_policy_digest, exception, held,
    read_effective_config, unmeasured, verify_dispatch_preflight, ActionResult, AdapterError,
    DispatchPreflight, ParsedBinding,
};
use crate::bilingual::either;
use crate::run::{FileSnapshot, PinnedTarget};
use crate::session::slot_approval::{self, TaskApproval};
use crate::usage;
use crate::usage_monitor::session_choice;
use crate::usage_tools::reading::Limit;
use hive_core::sha256_digest;
use hive_core::usage_policy::relay::MeasurementTrust;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a permit may wait before it is spent.
pub(crate) const PERMIT_SECONDS: u64 = 60;
const PERMITS: &str = ".hive/runtime/usage-permits";
const MAX_PERMIT_BYTES: usize = 8 * 1024;
const MAX_TASK_ID_BYTES: usize = 256;
/// Permits this long past expiry are removed when a new one is issued; they can never be
/// spent.
const PRUNE_AFTER_SECONDS: u64 = 12 * 3_600;

pub(crate) const AUTHORIZED: &str = "hive.usage-automatic-authorized";
pub(crate) const CONSUMED: &str = "hive.usage-permit-consumed";
/// The user told this session to go ahead, or switched the automatic limit off (OV170-298).
pub(crate) const USER_GO_AHEAD: &str = "hive.usage-user-go-ahead";
/// The user approved this task (OV170-461).
pub(crate) const TASK_APPROVED: &str = "hive.usage-task-approved";
/// A limit reached the stop value the user gave with the approval.
pub(crate) const APPROVAL_STOP: &str = "hive.usage-approval-stop";
/// The check ran but its answer cannot start automatic work; the reason names that answer.
pub(crate) const CHECK_NOT_USABLE: &str = "hive.usage-check-not-usable";
pub(crate) const PERMIT_UNKNOWN: &str = "hive.usage-permit-unknown";
pub(crate) const PERMIT_USED: &str = "hive.usage-permit-used";
pub(crate) const PERMIT_EXPIRED: &str = "hive.usage-permit-expired";
pub(crate) const PERMIT_MISMATCH: &str = "hive.usage-permit-mismatch";
pub(crate) const PERMIT_POLICY_CHANGED: &str = "hive.usage-permit-policy-changed";
/// A warning, never a refusal: the permit, or the note that it is spent, could not be written.
pub(crate) const PERMIT_UNSAVED: &str = "hive.usage-permit-unsaved";

/// The kind of automatic work, named by the command that starts it, never by a model's label.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AutomaticKind {
    /// A worker slot (`hive session slot claim`, OV170-157).
    Slot,
    /// A retry of a failed worker.
    Retry,
    /// A reviewer or read-only agent; it takes no slot but the same check.
    Advisor,
    /// A loop start, its next iteration or its resume.
    LoopIteration,
    /// `hive run resume`.
    RunResume,
    /// A worker of the `hive msg` mediation, including the next step of a `hive msg flow`.
    Lane,
    /// A run woken by a schedule.
    Scheduled,
    /// A subagent or new session the host itself starts (`Agent`, new-session tools).
    Subagent,
    /// Work handed on after a typed request; the request's own pass never covers it.
    Delegation,
}

impl AutomaticKind {
    pub(crate) const ALL: [Self; 9] = [
        Self::Slot,
        Self::Retry,
        Self::Advisor,
        Self::LoopIteration,
        Self::RunResume,
        Self::Lane,
        Self::Scheduled,
        Self::Subagent,
        Self::Delegation,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Slot => "slot",
            Self::Retry => "retry",
            Self::Advisor => "advisor",
            Self::LoopIteration => "loop-iteration",
            Self::RunResume => "run-resume",
            Self::Lane => "lane",
            Self::Scheduled => "scheduled",
            Self::Subagent => "subagent",
            Self::Delegation => "delegation",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

/// One request for automatic work.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AutomaticRequest<'a> {
    pub(crate) target: &'a Path,
    pub(crate) host: &'a str,
    pub(crate) session_id: &'a str,
    pub(crate) process_id: u32,
    pub(crate) user_root: Option<&'a Path>,
    pub(crate) kind: AutomaticKind,
    pub(crate) task_id: &'a str,
    /// The run whose `PLAN.md` describes it in a held-back notice; only `hive run resume` has one.
    pub(crate) run_id: Option<&'a str>,
    pub(crate) account: Option<&'a str>,
}

/// The one-use permit as stored under `.hive/runtime/usage-permits/`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PermitRecord {
    pub(crate) schema_version: u8,
    pub(crate) permit_id: String,
    pub(crate) kind: String,
    pub(crate) task_id_digest: String,
    pub(crate) host: String,
    pub(crate) session_id_digest: String,
    pub(crate) process_id: u32,
    pub(crate) policy_digest: String,
    pub(crate) measurement_digest: String,
    /// The session-policy digest of the same check (policy and control records).
    pub(crate) session_guard_digest: String,
    pub(crate) usage_code: String,
    /// What `auto` allows; `None` when the user switched the usage monitor off.
    pub(crate) allowed_slots: Option<u8>,
    /// `local`, `agent-relayed`, or `unmeasured` without a usable value (OV170-246).
    pub(crate) measurement_trust: Option<String>,
    pub(crate) issued_at_unix_millis: u64,
    pub(crate) expires_at_unix_seconds: u64,
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) consumed_at_unix_seconds: Option<u64>,
    /// "사용량 미확인 상태" (or its English words) while the structural exception admits this work
    /// (OV170-173) or no usable measurement exists (OV170-329); every report of the work shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) report_label: Option<String>,
    /// Why this state of the permit is not on disk, in the user's words; never stored.
    #[serde(skip)]
    pub(crate) unsaved: Option<String>,
}

/// The answer of [`authorize_automatic_dispatch`]: the usage check and, when it passed, the
/// permit. A blocked check (the policy changed meanwhile) has no permit.
pub(crate) struct AutomaticAuthorization {
    pub(crate) preflight: DispatchPreflight,
    pub(crate) permit: Option<PermitRecord>,
    owner: PermitOwner,
    /// Spent through this answer: the only guard for a permit that is not on disk.
    spent: Cell<bool>,
    unsaved: RefCell<Option<String>>,
}

impl AutomaticAuthorization {
    /// Recheck the policy and session, then spend the permit. Called right before the work starts.
    pub(crate) fn spend(&self) -> Result<PermitRecord, AdapterError> {
        let permit = self.permit.as_ref().ok_or_else(|| {
            AdapterError::Safety("blocked preflight cannot authorize dispatch".to_owned())
        })?;
        verify_dispatch_preflight(&self.preflight)?;
        if self.spent.get() {
            return Err(already_used(self.owner.korean()));
        }
        let now = now_millis()?;
        let spent = if permit.unsaved.is_some() {
            still_valid(permit, now / 1000, self.owner.korean())?;
            permit.clone().consumed(now / 1000)
        } else {
            consume_at(&self.owner.as_use(), &permit.permit_id, now)?
        };
        self.spent.set(true);
        self.unsaved.replace(spent.unsaved.clone());
        Ok(spent)
    }

    /// The warning of a spent permit that could not be written, for [`warn_unsaved`]; `None` once
    /// taken.
    pub(crate) fn unsaved_warning(&self) -> Option<String> {
        self.unsaved.take()
    }

    /// The one notice for work that starts where nothing can measure; `None` once shown.
    pub(crate) fn unmeasured_notice(&self) -> Option<String> {
        unmeasured::start_notice(self.owner.user_root.as_deref(), &self.preflight.result)
    }
}

/// Add the warning that a permit could not be written to the result of the work it let start.
pub(crate) fn warn_unsaved(message: &mut String, data: &mut Value, line: &str) {
    message.push('\n');
    message.push_str(line);
    data["warning_code"] = json!(PERMIT_UNSAVED);
    data["warning"] = json!(line);
}

impl PermitRecord {
    fn consumed(mut self, now: u64) -> Self {
        "consumed".clone_into(&mut self.state);
        self.consumed_at_unix_seconds = Some(now);
        self
    }
}

fn already_used(korean: bool) -> AdapterError {
    refusal(
        PERMIT_USED,
        either(
            korean,
            "이미 쓴 허가 표임. 허가 표 하나로는 작업 하나만 시작 가능",
            "this permit was already used; a permit starts one piece of work only",
        ),
    )
}

fn still_valid(record: &PermitRecord, now: u64, korean: bool) -> Result<(), AdapterError> {
    if now > record.expires_at_unix_seconds {
        return Err(refusal(
            PERMIT_EXPIRED,
            either(
                korean,
                format!("허가 표를 받은 지 {PERMIT_SECONDS}초가 지나 만료됨. 다시 확인하기"),
                format!(
                    "the permit expired {PERMIT_SECONDS} seconds after it was issued; check again"
                ),
            ),
        ));
    }
    Ok(())
}

/// What the user reads when `path` could not be written, and what is lost by it.
fn unsaved_line(
    user_root: Option<&Path>,
    target: &PinnedTarget,
    path: &Path,
    error: &AdapterError,
    spending: bool,
) -> String {
    let path = target.requested_path().join(path);
    let (path, error) = (path.display(), error.message());
    match (unmeasured::speaks_korean(user_root), spending) {
        (true, false) => format!(
            "사용량 허가 표를 저장하지 못했지만 작업은 시작할 수 있음. 나중 검사와 훅은 이 표를 볼 수 없음. 파일: {path} (원인: {error})"
        ),
        (true, true) => format!(
            "허가 표를 썼다는 기록을 저장하지 못했지만 작업은 시작할 수 있음. 표가 만료될 때까지 최대 {PERMIT_SECONDS}초 동안 나중 검사에는 쓰지 않은 표로 보임. 파일: {path} (원인: {error})"
        ),
        (false, false) => format!(
            "The usage permit could not be saved, but the work may start. Later checks and hooks cannot see this permit. File: {path} (cause: {error})"
        ),
        (false, true) => format!(
            "The note that this permit is spent could not be saved, but the work may start. For up to {PERMIT_SECONDS} seconds, until it expires, later checks see the permit as unused. File: {path} (cause: {error})"
        ),
    }
}

/// Who may spend a permit: the same session, process, kind and work ID.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PermitUse<'a> {
    pub(crate) target: &'a Path,
    pub(crate) host: &'a str,
    pub(crate) session_id: &'a str,
    pub(crate) process_id: u32,
    pub(crate) user_root: Option<&'a Path>,
    pub(crate) kind: AutomaticKind,
    pub(crate) task_id: &'a str,
}

#[derive(Clone, Debug)]
struct PermitOwner {
    target: PathBuf,
    host: String,
    session_id: String,
    process_id: u32,
    user_root: Option<PathBuf>,
    kind: AutomaticKind,
    task_id: String,
}

impl PermitOwner {
    fn korean(&self) -> bool {
        unmeasured::speaks_korean(self.user_root.as_deref())
    }

    fn as_use(&self) -> PermitUse<'_> {
        PermitUse {
            target: &self.target,
            host: &self.host,
            session_id: &self.session_id,
            process_id: self.process_id,
            user_root: self.user_root.as_deref(),
            kind: self.kind,
            task_id: &self.task_id,
        }
    }
}

fn now_millis() -> Result<u64, AdapterError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .ok_or_else(|| AdapterError::Safety("dispatch clock is invalid".to_owned()))
}

fn check_task_id(task_id: &str) -> Result<(), AdapterError> {
    if task_id.is_empty()
        || task_id.len() > MAX_TASK_ID_BYTES
        || task_id.chars().any(char::is_control)
    {
        return Err(AdapterError::Input(format!(
            "automatic work needs a work ID of 1 to {MAX_TASK_ID_BYTES} bytes without control characters"
        )));
    }
    Ok(())
}

fn session_digest(host: &str, session_id: &str, process_id: u32) -> String {
    bind_session(
        &ParsedBinding {
            session_id: session_id.to_owned(),
            process_id,
        },
        host,
    )
    .session_digest
}

fn refusal(code: &str, reason: impl std::fmt::Display) -> AdapterError {
    AdapterError::Safety(format!("{code}: {reason}"))
}

/// A check that passed but cannot start automatic work, with its own words (OV170-318).
fn unusable_refusal(result: &ActionResult, korean: bool) -> AdapterError {
    let (code, (message, next)) = (result.code, blocked_words(result, korean));
    let next = next.unwrap_or_else(|| {
        either(
            korean,
            "`hive setup --scope user --section usage` 명령을 실행한 뒤 다시 확인하기",
            "run `hive setup --scope user --section usage`, then check again",
        )
        .to_owned()
    });
    refusal(
        CHECK_NOT_USABLE,
        either(
            korean,
            format!("사용량 확인 결과가 `{code}`({message})라서 자동 작업을 시작하지 않음. 다음 단계: {next}"),
            format!("the usage check answered `{code}` ({message}), so automatic work starts nothing. Next: {next}"),
        ),
    )
}

/// The message and next step of a usage check that starts nothing. `hive usage check` itself
/// keeps its English words, so the Korean ones are chosen here by code.
pub(crate) fn blocked_words(result: &ActionResult, korean: bool) -> (String, Option<String>) {
    let ko = match result.code {
        super::POLICY_CHANGED => (
            "사용량을 재는 동안 사용량 설정이 바뀜. 같은 세션으로 다시 확인하기",
            Some("같은 세션 정보로 `hive usage check` 다시 실행하기"),
        ),
        "hive.usage-not-configured" => (
            "Hive 프로젝트가 아닌 폴더라 사용량 모니터를 적용하지 않음",
            None,
        ),
        _ => return (result.message.clone(), result.next_action.clone()),
    };
    if korean {
        (ko.0.to_owned(), ko.1.map(str::to_owned))
    } else {
        (result.message.clone(), result.next_action.clone())
    }
}

/// `message` with the words every report of unconfirmed work shows.
pub(crate) fn labelled(label: &str, message: &str, korean: bool) -> String {
    either(
        korean,
        format!("{label}: {message}. 이 작업의 모든 보고에 \"{label}\" 표시하기"),
        format!("{label}: {message}; every report of this work shows \"{label}\""),
    )
}

/// The one check every automatic path calls before it spends usage.
///
/// `Err(Safety)` names the refusal code first (`hive.usage-auto-threshold: ...`). `Ok` with
/// no permit is a usage block (`exit_code != 0`) the caller reports as before.
pub(crate) fn authorize_automatic_dispatch(
    request: &AutomaticRequest<'_>,
    validate_observation: impl FnMut(&usage::NormalizedSnapshot) -> Result<(), AdapterError>,
) -> Result<AutomaticAuthorization, AdapterError> {
    let judged = judge(request, validate_observation)?;
    let permit = match judged.verdict {
        Verdict::Blocked => None,
        Verdict::Pass { waiver } => Some(issue(request, &judged.preflight, waiver)?),
    };
    Ok(AutomaticAuthorization {
        preflight: judged.preflight,
        permit,
        owner: judged.owner,
        spent: Cell::new(false),
        unsaved: RefCell::new(None),
    })
}

enum Verdict {
    /// The usage result blocks (`exit_code != 0`); no permit.
    Blocked,
    /// A permit may be issued; `waiver` is what let it pass a refusal.
    Pass { waiver: Option<Waiver> },
}

/// Why work passed although the usage rules would refuse it.
#[derive(Clone, Copy, Debug)]
struct Waiver {
    code: &'static str,
    slots: u8,
    /// The structural exception's words for every report.
    label: Option<&'static str>,
}

impl Waiver {
    /// The slot cap overclock keeps: only the structural exception's.
    fn kept_slots(self) -> Option<u8> {
        (self.code == exception::STRUCTURAL_EXCEPTION).then_some(self.slots)
    }
}

struct Judged {
    preflight: DispatchPreflight,
    owner: PermitOwner,
    verdict: Verdict,
}

/// Every rule of [`authorize_automatic_dispatch`] without issuing a permit.
fn judge(
    request: &AutomaticRequest<'_>,
    validate_observation: impl FnMut(&usage::NormalizedSnapshot) -> Result<(), AdapterError>,
) -> Result<Judged, AdapterError> {
    check_task_id(request.task_id)?;
    disk_floor(request)?;
    let preflight = dispatch_preflight(
        request.target,
        request.host,
        request.session_id,
        request.process_id,
        request.user_root,
        request.account,
        validate_observation,
    )?;
    let owner = PermitOwner {
        target: request.target.to_path_buf(),
        host: request.host.to_owned(),
        session_id: request.session_id.to_owned(),
        process_id: request.process_id,
        user_root: request.user_root.map(Path::to_path_buf),
        kind: request.kind,
        task_id: request.task_id.to_owned(),
    };
    let result = &preflight.result;
    // OV170-173: nothing to measure needs the user's exception; a measurement ends it.
    if let exception::Gate::Pass { max_slots, label } = exception::gate(request, &preflight)? {
        return Ok(Judged {
            preflight,
            owner,
            verdict: Verdict::Pass {
                waiver: Some(Waiver {
                    code: exception::STRUCTURAL_EXCEPTION,
                    slots: max_slots,
                    label: Some(label),
                }),
            },
        });
    }
    if result.exit_code != 0 {
        return Ok(Judged {
            preflight,
            owner,
            verdict: Verdict::Blocked,
        });
    }
    let approval = slot_approval::find(request.target, request.task_id);
    let waiver = match usage_refusal(&preflight.result, speaks_korean(&preflight)) {
        Ok(()) => None,
        Err(refused) => {
            let waiver = approved(approval.as_ref(), result, &refused.error)
                .or_else(|| go_ahead(request, result, &refused.error));
            if waiver.is_none() {
                if let Some(run_id) = request.run_id.filter(|_| refused.held) {
                    super::notify_held_run(
                        request.target,
                        request.user_root,
                        request.host,
                        run_id,
                        &preflight,
                    )?;
                }
                return Err(with_next_step(request, &preflight, refused.error));
            }
            waiver
        }
    };
    if let Some(error) = approval
        .as_ref()
        .and_then(|approval| approval_stop(approval, result, speaks_korean(&preflight)))
    {
        return Err(error);
    }
    Ok(Judged {
        preflight,
        owner,
        verdict: Verdict::Pass { waiver },
    })
}

/// Usage refusals the user's word overrides. The disk floor is no usage choice.
const USER_DECIDES: [&str; 4] = [
    "hive.usage-auto-threshold",
    "hive.usage-auto-weekly-floor",
    "hive.usage-auto-wait-reset",
    EXHAUSTED,
];
pub(crate) const WAIT_RESET: &str = "hive.usage-auto-wait-reset";
const EXHAUSTED: &str = "hive.usage-auto-exhausted";

/// Whether a limit without a weekly floor is at or below the user's own threshold. `wait-reset`
/// also covers such a limit, and an approval never passes the floor the user set.
fn at_the_floor(result: &ActionResult) -> bool {
    let Some(auto) = result.data.as_ref().map(|data| &data["auto"]) else {
        return false;
    };
    let Some(floor) = auto["effective"]["five_hour_threshold_percent"].as_f64() else {
        return false;
    };
    auto["windows"].as_array().is_some_and(|windows| {
        windows.iter().any(|window| {
            window["cadence"] != "long"
                && slot_approval::left_percent(window).is_some_and(|left| left <= floor)
        })
    })
}

/// Whether the user's approval of the task answers this refusal: pacing only.
fn approval_answers(result: &ActionResult, code: &str) -> bool {
    code == WAIT_RESET && !at_the_floor(result)
}

fn approved(
    approval: Option<&TaskApproval>,
    result: &ActionResult,
    error: &AdapterError,
) -> Option<Waiver> {
    approval?;
    refusal_parts(error)
        .filter(|(code, _)| approval_answers(result, code))
        .map(|_| Waiver {
            code: TASK_APPROVED,
            slots: waived_slots(result),
            label: None,
        })
}

/// The refusal at the stop value the user gave with the approval.
fn approval_stop(
    approval: &TaskApproval,
    result: &ActionResult,
    korean: bool,
) -> Option<AdapterError> {
    let (window, left) = approval.stopped_by(&result.data.as_ref()?["auto"])?;
    let minutes = window["window_minutes"].as_u64();
    let limit = super::recommend::label(
        window["name"].as_str().unwrap_or_default(),
        minutes.and_then(|minutes| u32::try_from(minutes).ok()),
        korean,
    );
    let stop = approval.stop_at_remaining_percent?;
    let task = &approval.task_id;
    let left = crate::usage_notice::percent(left);
    let reset = super::reset_time(window["resets_at_unix_seconds"].as_u64(), korean);
    let command = session_choice::approve_command(task, korean);
    Some(refusal(
        APPROVAL_STOP,
        either(
            korean,
            format!("사용자가 {task} 작업을 승인하며 정한 멈춤 값 {stop}%에 닿음. {limit} {left}% 남음, 초기화 시각 {reset}. 사용자에게 계속할지 한 번만 묻기. 계속하라고 하면 그 말로 다시 승인하기: `{command}`(새 멈춤 값이 있으면 `--stop-at <0..99>` 추가)"),
            format!("the user approved task {task} down to {stop}% left, and the {limit} has {left}% left; it resets at {reset}. Ask the user once whether to go on. If they say so, record their new words: `{command}` (with `--stop-at <0..99>` when they name a new stop)"),
        ),
    ))
}

fn waived_slots(result: &ActionResult) -> u8 {
    result
        .data
        .as_ref()
        .and_then(|data| data["auto"]["effective"]["max_slots"].as_u64())
        .and_then(|slots| u8::try_from(slots).ok())
        .unwrap_or(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS)
}

fn go_ahead(
    request: &AutomaticRequest<'_>,
    result: &ActionResult,
    error: &AdapterError,
) -> Option<Waiver> {
    let (code, _) = refusal_parts(error).filter(|(code, _)| USER_DECIDES.contains(code))?;
    let auto = result.data.as_ref().map(|data| &data["auto"]);
    let limit = auto
        .and_then(|auto| auto["block"]["window"].as_str())
        .map(window_limit);
    let now = now_millis().ok()? / 1000;
    session_choice::read(request.user_root, request.session_id, now)
        .filter(|choices| choices.lets_start(limit, code == EXHAUSTED, now))
        .map(|_| Waiver {
            code: USER_GO_AHEAD,
            slots: waived_slots(result),
            label: None,
        })
}

/// Note every limit past the line that refused `request`, so a later go-ahead covers it until its
/// reset. That line can be the project's, which the go-ahead command does not see (OV170-329).
fn note_crossed(request: &AutomaticRequest<'_>, preflight: &DispatchPreflight, now: u64) {
    let Some(root) = request
        .user_root
        .map(Path::to_path_buf)
        .or_else(super::default_user_root)
    else {
        return;
    };
    let Some(view) = preflight.trace.auto.as_ref().map(|auto| &auto.view) else {
        return;
    };
    let mut crossed: Vec<(Limit, u64)> = Vec::new();
    if let Some(snapshot) = preflight.observed() {
        for window in &snapshot.windows {
            // A spend limit has no name of its own in a go-ahead.
            if window.quota_pool != Some(super::CLAUDE_SPEND_LIMIT_POOL)
                && held::past_line(view, request.host, snapshot, window, now)
            {
                crossed.push((window_limit(window.name), window.resets_at));
            }
        }
    }
    // The user-level reading answered for a session without a usable value.
    let unknown = preflight
        .result
        .data
        .as_ref()
        .is_some_and(|data| data["auto"]["unknown"].is_object());
    if unknown {
        crossed.extend(unmeasured::crossed_limits(&root, request.host, view, now));
    }
    // Without the note a go-ahead still covers every limit until the 5-hour reset.
    let _ = session_choice::note_limits(&root, request.session_id, request.host, &crossed, now);
}

/// The limit a go-ahead names for a measured window.
fn window_limit(name: &str) -> Limit {
    match name {
        "session" => Limit::FiveHour,
        _ => Limit::Weekly,
    }
}

/// Add how the user's go-ahead is recorded to a refusal it overrides.
fn with_next_step(
    request: &AutomaticRequest<'_>,
    preflight: &DispatchPreflight,
    error: AdapterError,
) -> AdapterError {
    match refusal_parts(&error).filter(|(code, _)| USER_DECIDES.contains(code)) {
        Some((code, reason)) => {
            if let Ok(now) = now_millis() {
                note_crossed(request, preflight, now / 1000);
            }
            let approve = if approval_answers(&preflight.result, code) {
                let step = session_choice::approve_step(request.task_id, speaks_korean(preflight));
                format!("{step}. ")
            } else {
                String::new()
            };
            refusal(
                code,
                format!(
                    "{reason}. {approve}{}",
                    session_choice::next_step(
                        request.host,
                        request.session_id,
                        code == EXHAUSTED,
                        speaks_korean(preflight)
                    )
                )
                .trim_end_matches([' ', '.']),
            )
        }
        None => error,
    }
}

struct Refused {
    error: AdapterError,
    /// A measured value holds the work back, which a run reports once.
    held: bool,
}

impl From<AdapterError> for Refused {
    fn from(error: AdapterError) -> Self {
        Self { error, held: false }
    }
}

/// Whether the policy that decided asks for Korean; the user's setup where none decided.
fn speaks_korean(preflight: &DispatchPreflight) -> bool {
    preflight.trace.auto.as_ref().map_or_else(
        || unmeasured::speaks_korean(preflight.arguments.user_root.as_deref()),
        |auto| auto.korean,
    )
}

/// The usage rules alone: why a passed check still starts no automatic work.
fn usage_refusal(result: &ActionResult, korean: bool) -> Result<(), Refused> {
    if !matches!(
        result.code,
        "hive.usage-allowed"
            | "hive.usage-session-bypassed"
            | "hive.usage-disabled"
            | "hive.usage-preflight-disabled"
            | "hive.usage-observation-warning"
    ) {
        return Err(unusable_refusal(result, korean).into());
    }
    if let Some(reason) = auto_mode::automatic_refusal(result, korean) {
        return Err(Refused {
            error: AdapterError::Safety(reason),
            held: result.code != "hive.usage-observation-warning",
        });
    }
    Ok(())
}

/// The `auto` state while usage is not known.
pub(crate) const USAGE_UNKNOWN: &str = "unknown";

/// What the usage monitor says for overclock (OV170-197): its automatic work limit, its slots and the
/// measurement-trust limit that overclock keeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct UsageView {
    /// `Some((code, reason))` when new automatic work must not start: the disk floor (its own
    /// codes) or any usage refusal.
    pub(crate) stop: Option<(String, String)>,
    /// The `auto` state, such as `normal` or `small-only`; `None` without one.
    pub(crate) state: Option<String>,
    /// The slots the usage monitor allows without overclock.
    pub(crate) slots: Option<u8>,
    /// The measurement-trust limit: unknown pace or the structural exception.
    pub(crate) measurement_cap: Option<u8>,
}

/// Judge `request` without issuing or spending a permit.
pub(crate) fn usage_view(request: &AutomaticRequest<'_>) -> UsageView {
    match judge(request, |_| Ok(())) {
        Err(error) => UsageView {
            stop: Some(refusal_parts(&error).map_or_else(
                || {
                    (
                        "hive.slot-usage-check-failed".to_owned(),
                        error.message().to_owned(),
                    )
                },
                |(code, reason)| (code.to_owned(), reason),
            )),
            ..UsageView::default()
        },
        Ok(judged) => {
            let result = &judged.preflight.result;
            let auto = result.data.as_ref().map(|data| &data["auto"]);
            let state = auto
                .and_then(|auto| auto["state"].as_str())
                .or_else(|| unmeasured::unmeasurable(result).then_some(USAGE_UNKNOWN))
                .map(str::to_owned);
            match judged.verdict {
                Verdict::Blocked => UsageView {
                    stop: Some((result.code.to_owned(), result.message.clone())),
                    state,
                    ..UsageView::default()
                },
                Verdict::Pass { waiver } => UsageView {
                    stop: None,
                    state,
                    slots: Some(waiver.map_or_else(
                        || {
                            auto.and_then(|auto| auto["allowed_slots"].as_u64())
                                .and_then(|slots| u8::try_from(slots).ok())
                                .unwrap_or(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS)
                        },
                        |waiver| waiver.slots,
                    )),
                    measurement_cap: measurement_cap(
                        &judged.preflight,
                        waiver.and_then(Waiver::kept_slots),
                    ),
                },
            }
        }
    }
}

/// The `auto` bundle that judges `request` now, without a permit and without the disk floor.
/// `None` when there is none, such as with the monitor off; a failed check is unknown usage.
pub(crate) fn automatic_bundle(request: &AutomaticRequest<'_>) -> Option<Value> {
    let preflight = dispatch_preflight(
        request.target,
        request.host,
        request.session_id,
        request.process_id,
        request.user_root,
        request.account,
        |_| Ok(()),
    )
    .ok()?;
    preflight
        .result
        .data
        .map(|mut data| data["auto"].take())
        .filter(|auto| auto["state"].is_string())
}

impl AutomaticAuthorization {
    /// The measurement-trust limit of this check, which overclock keeps (OV170-197).
    pub(crate) fn measurement_cap(&self) -> Option<u8> {
        let exception = self.permit.as_ref().and_then(|permit| {
            (permit.usage_code == exception::STRUCTURAL_EXCEPTION)
                .then_some(permit.allowed_slots)
                .flatten()
        });
        measurement_cap(&self.preflight, exception)
    }
}

/// Overclock keeps these limits (design "사용량 모니터와의 관계"): the structural exception's cap
/// and `unknown_pace_slots` when a measured limit's length is unknown. The smallest applies;
/// `None` when none does. A relayed measurement adds none (OV170-244), and neither does unknown
/// usage: the user lifted the worker limit, and Hive never acts because usage is unknown
/// (OV170-329).
fn measurement_cap(preflight: &DispatchPreflight, exception: Option<u8>) -> Option<u8> {
    kept_cap(
        exception,
        preflight.result.data.as_ref().map(|data| &data["auto"]),
    )
}

/// [`measurement_cap`] from its parts: the structural exception and the `auto` bundle of the
/// usage result.
pub(super) fn kept_cap(exception: Option<u8>, auto: Option<&Value>) -> Option<u8> {
    let mut caps = Vec::new();
    caps.extend(exception);
    if let Some(auto) = auto {
        let unknown = auto["windows"].as_array().is_some_and(|windows| {
            windows
                .iter()
                .any(|window| window["cadence"].as_str() == Some("unknown"))
        });
        if unknown {
            caps.extend(
                auto["effective"]["unknown_pace_slots"]
                    .as_u64()
                    .and_then(|slots| u8::try_from(slots).ok()),
            );
        }
    }
    caps.into_iter().min()
}

/// OV170-188: new automatic work needs 10% free space on the drives it writes to.
fn disk_floor(request: &AutomaticRequest<'_>) -> Result<(), AdapterError> {
    let mut paths = vec![request.target];
    paths.extend(request.user_root);
    let korean = || unmeasured::speaks_korean(request.user_root);
    crate::disk_space::automatic_check(&paths, korean).map_err(|(code, reason)| {
        if code == hive_core::disk_floor::DISK_FLOOR_CODE {
            crate::disk_space::notify_floor(request.user_root, &reason);
        }
        refusal(code, reason)
    })
}

static PERMIT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The folder whose `.hive/runtime/` keeps the permits of automatic work started for `target`:
/// the project itself, or the user root for the Hive source repository (`hive-source.json`,
/// OV170-235) and for a folder that is not a Hive project (OV170-318). Neither of those gets a
/// `.hive` folder.
pub(super) fn permit_runtime(
    target: &Path,
    user_root: Option<&Path>,
) -> Result<PinnedTarget, AdapterError> {
    let inspected = PinnedTarget::open_usage(target)?;
    let source = inspected
        .read_optional(Path::new("hive-source.json"), 4096)?
        .is_some();
    let project = inspected
        .read_optional(Path::new(super::CONFIG_PATH), super::MAX_CONFIG_BYTES)?
        .is_some();
    let set_up = user_root.is_some_and(|root| crate::usage_tools::load_config(root).is_some());
    if !source && (project || !set_up) {
        return PinnedTarget::open(target);
    }
    let user_root = match user_root {
        Some(user_root) => user_root.to_path_buf(),
        None => crate::user_install::resolve_user_root_path().map_err(|reason| {
            AdapterError::Input(format!(
                "the Hive source repository keeps usage permits in the user root, which could not be found: {reason}; pass --user-root"
            ))
        })?,
    };
    PinnedTarget::open(&user_root)
}

fn permit_path(permit_id: &str, korean: bool) -> Result<PathBuf, AdapterError> {
    let hex = permit_id
        .strip_prefix("sha256:")
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| {
            refusal(
                PERMIT_UNKNOWN,
                either(
                    korean,
                    "Hive 허가 표의 번호가 아님",
                    "the permit ID is not a Hive permit",
                ),
            )
        })?;
    Ok(Path::new(PERMITS).join(format!("{hex}.json")))
}

/// Issue the permit. `waiver` is what let it pass a refusal. The check has already answered, so a
/// permit that cannot be written is still given, with the reason in `unsaved` (OV170-368).
fn issue(
    request: &AutomaticRequest<'_>,
    preflight: &DispatchPreflight,
    waiver: Option<Waiver>,
) -> Result<PermitRecord, AdapterError> {
    let issued = now_millis()?;
    let observed = preflight.observed();
    let unconfirmed = unmeasured::unmeasurable(&preflight.result);
    let measurement_digest = preflight.snapshot().map_or_else(
        || "absent".to_owned(),
        usage::NormalizedSnapshot::evidence_digest,
    );
    let allowed_slots = waiver.map(|waiver| waiver.slots).or_else(|| {
        preflight
            .result
            .data
            .as_ref()
            .and_then(|data| data["auto"]["allowed_slots"].as_u64())
            .and_then(|slots| u8::try_from(slots).ok())
    });
    let session_id_digest = session_digest(request.host, request.session_id, request.process_id);
    let task_id_digest = sha256_digest(request.task_id.as_bytes());
    let policy_digest = preflight.policy_digest().to_owned();
    let sequence = PERMIT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let permit_id = sha256_digest(
        json!([
            "hive.usage-permit.v1",
            request.kind.as_str(),
            task_id_digest,
            session_id_digest,
            request.process_id,
            policy_digest,
            measurement_digest,
            issued,
            std::process::id(),
            sequence,
        ])
        .to_string()
        .as_bytes(),
    );
    let mut record = PermitRecord {
        schema_version: 1,
        permit_id,
        kind: request.kind.as_str().to_owned(),
        task_id_digest,
        host: request.host.to_owned(),
        session_id_digest,
        process_id: request.process_id,
        policy_digest,
        measurement_digest,
        session_guard_digest: preflight.binding_digest(),
        usage_code: waiver
            .map_or(preflight.result.code, |waiver| waiver.code)
            .to_owned(),
        allowed_slots,
        measurement_trust: if unconfirmed {
            Some("unmeasured".to_owned())
        } else {
            observed.map(|snapshot| {
                if snapshot.source_confidence == MeasurementTrust::AgentRelayed.as_str() {
                    MeasurementTrust::AgentRelayed
                } else {
                    MeasurementTrust::Local
                }
                .as_str()
                .to_owned()
            })
        },
        issued_at_unix_millis: issued,
        expires_at_unix_seconds: issued / 1000 + PERMIT_SECONDS,
        state: "issued".to_owned(),
        consumed_at_unix_seconds: None,
        report_label: waiver
            .and_then(|waiver| waiver.label)
            .or_else(|| unconfirmed.then(|| unmeasured::label(request.user_root)))
            .map(str::to_owned),
        unsaved: None,
    };
    let target = permit_runtime(request.target, request.user_root)?;
    let path = permit_path(&record.permit_id, false)?;
    let bytes =
        serde_json::to_vec(&record).map_err(|error| AdapterError::Internal(error.to_string()))?;
    match target.publish_runtime(&path, &FileSnapshot::Missing, &bytes) {
        Ok(true) => prune(&target, issued / 1000),
        Ok(false) => {
            return Err(AdapterError::Conflict(
                "a permit with the same ID already exists".to_owned(),
            ))
        }
        Err(error) => {
            record.unsaved = Some(unsaved_line(
                request.user_root,
                &target,
                &path,
                &error,
                false,
            ));
        }
    }
    Ok(record)
}

/// Remove permits that expired long ago. Best effort: the first failure ends it, because a folder
/// that refuses one removal makes every other one wait too.
fn prune(target: &PinnedTarget, now: u64) {
    let Ok(entries) = target.requested_path().join(PERMITS).read_dir() else {
        return;
    };
    for entry in entries.flatten().take(256) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let relative = Path::new(PERMITS).join(name);
        let Ok(Some(bytes)) = target.read_optional(&relative, MAX_PERMIT_BYTES) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<PermitRecord>(&bytes) else {
            continue;
        };
        let expired = record
            .expires_at_unix_seconds
            .saturating_add(PRUNE_AFTER_SECONDS)
            < now;
        if expired
            && target
                .remove_runtime(&relative, &FileSnapshot::File(bytes))
                .is_err()
        {
            return;
        }
    }
}

/// Spend one permit once, right before the work starts.
pub(crate) fn consume_automatic_permit(
    owner: &PermitUse<'_>,
    permit_id: &str,
) -> Result<PermitRecord, AdapterError> {
    consume_at(owner, permit_id, now_millis()?)
}

pub(super) fn consume_at(
    owner: &PermitUse<'_>,
    permit_id: &str,
    now_millis: u64,
) -> Result<PermitRecord, AdapterError> {
    check_task_id(owner.task_id)?;
    let korean = unmeasured::speaks_korean(owner.user_root);
    let target = permit_runtime(owner.target, owner.user_root)?;
    let path = permit_path(permit_id, korean)?;
    let damaged = || {
        refusal(
            PERMIT_UNKNOWN,
            either(
                korean,
                "허가 표의 기록이 손상됨",
                "the permit record is damaged",
            ),
        )
    };
    let bytes = target
        .read_optional(&path, MAX_PERMIT_BYTES)?
        .ok_or_else(|| {
            refusal(
                PERMIT_UNKNOWN,
                either(
                    korean,
                    "이 번호의 허가 표는 여기서 발급한 적이 없음",
                    "no permit with this ID was issued here",
                ),
            )
        })?;
    let record: PermitRecord = serde_json::from_slice(&bytes).map_err(|_| damaged())?;
    if record.schema_version != 1 || record.permit_id != permit_id {
        return Err(damaged());
    }
    if record.state != "issued" {
        return Err(already_used(korean));
    }
    if record.kind != owner.kind.as_str()
        || record.task_id_digest != sha256_digest(owner.task_id.as_bytes())
        || record.host != owner.host
        || record.session_id_digest
            != session_digest(owner.host, owner.session_id, owner.process_id)
        || record.process_id != owner.process_id
    {
        return Err(refusal(
            PERMIT_MISMATCH,
            either(
                korean,
                "다른 세션, 프로세스, 작업 종류 또는 작업 번호의 허가 표임",
                "this permit belongs to another session, process, kind of work or work ID",
            ),
        ));
    }
    let now = now_millis / 1000;
    still_valid(&record, now, korean)?;
    // The policy is the target's own, wherever its permits are kept (OV170-235).
    let config = read_effective_config(
        &PinnedTarget::open_usage(owner.target)?,
        owner.user_root,
        Some(owner.host),
    )?;
    if effective_policy_digest(&config)? != record.policy_digest {
        return Err(AdapterError::Conflict(format!(
            "{PERMIT_POLICY_CHANGED}: {}",
            either(
                korean,
                "허가 표를 받은 뒤 사용량 설정이 바뀜. 다시 확인하기",
                "the usage policy changed after the permit was issued; check again",
            )
        )));
    }
    let mut record = record.consumed(now);
    let updated =
        serde_json::to_vec(&record).map_err(|error| AdapterError::Internal(error.to_string()))?;
    let issued = FileSnapshot::File(bytes);
    let used = || {
        refusal(
            PERMIT_USED,
            either(
                korean,
                "같은 순간에 다른 프로세스가 이 허가 표를 씀",
                "this permit was used by another process at the same moment",
            ),
        )
    };
    match target.publish_runtime(&path, &issued, &updated) {
        Ok(true) => Ok(record),
        Ok(false) => Err(used()),
        Err(error) => {
            // A removed permit cannot be spent again either.
            if matches!(target.remove_runtime(&path, &issued), Ok(true)) {
                return Ok(record);
            }
            // Changed or gone: another process spent it. Unchanged: only the note failed, and that
            // never holds the work back (OV170-368).
            let live = target.read_optional(&path, MAX_PERMIT_BYTES);
            if !matches!(&live, Ok(Some(live)) if Some(live.as_slice()) == issued.bytes()) {
                return Err(used());
            }
            record.unsaved = Some(unsaved_line(owner.user_root, &target, &path, &error, true));
            Ok(record)
        }
    }
}

/// The hook's way to honor a permit (OV170-172): a Claude `PreToolUse` hook knows the host
/// session and its folder, not the process. It spends one current `subagent` permit of this
/// session under the current policy, issued for the project that holds `cwd`. Any failure
/// spends nothing and returns `false`.
pub(crate) fn spend_hook_permit(
    cwd: &Path,
    user_root: &Path,
    host: &str,
    session_id: &str,
    now: u64,
) -> bool {
    let project = cwd
        .ancestors()
        .take(64)
        .find(|path| path.join(super::CONFIG_PATH).is_file());
    let Ok(target) = PinnedTarget::open(project.unwrap_or(user_root)) else {
        return false;
    };
    // A folder that is not a Hive project keeps its permits and policy with the user (OV170-318).
    let Ok(policy_folder) = PinnedTarget::open_usage(project.unwrap_or(cwd)) else {
        return false;
    };
    let Ok(entries) = project.unwrap_or(user_root).join(PERMITS).read_dir() else {
        return false;
    };
    let session = session_digest(host, session_id, 0);
    let Some(policy) = read_effective_config(&policy_folder, Some(user_root), Some(host))
        .ok()
        .and_then(|config| effective_policy_digest(&config).ok())
    else {
        return false;
    };
    for entry in entries.flatten().take(256) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let relative = Path::new(PERMITS).join(name);
        let Ok(Some(bytes)) = target.read_optional(&relative, MAX_PERMIT_BYTES) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<PermitRecord>(&bytes) else {
            continue;
        };
        if record.state != "issued"
            || record.kind != AutomaticKind::Subagent.as_str()
            || record.host != host
            || record.session_id_digest != session
            || now > record.expires_at_unix_seconds
            || record.policy_digest != policy
        {
            continue;
        }
        let Ok(updated) = serde_json::to_vec(&record.consumed(now)) else {
            continue;
        };
        if matches!(
            target.publish_runtime(&relative, &FileSnapshot::File(bytes), &updated),
            Ok(true)
        ) {
            return true;
        }
    }
    false
}

// ---- Command: `hive usage authorize` ----

struct AuthorizeArguments {
    target: PathBuf,
    binding: ParsedBinding,
    host: String,
    user_root: Option<PathBuf>,
    kind: AutomaticKind,
    task_id: String,
    permit: Option<String>,
}

fn parse(arguments: &[String], consume: bool) -> Result<AuthorizeArguments, AdapterError> {
    let mut allowed = vec![
        "--target",
        "--session-id",
        "--process-id",
        "--host",
        "--user-root",
        "--kind",
        "--task-id",
    ];
    if consume {
        allowed.push("--permit");
    }
    let options = super::parse_key_value_options(arguments, &allowed, false)?;
    let kind_value = super::required(&options, "--kind")?;
    let kind = AutomaticKind::parse(kind_value).ok_or_else(|| {
        AdapterError::Input(format!(
            "unknown --kind {kind_value}; use one of {}",
            kinds()
        ))
    })?;
    let target = PathBuf::from(super::required(&options, "--target")?);
    let user_root = super::folder_user_root(
        &target,
        super::optional(&options, "--user-root").map(PathBuf::from),
    );
    let host = if let Some(host) = super::parse_optional_host(&options)? {
        host
    } else {
        let pinned = PinnedTarget::open_usage(&target)?;
        let host = read_effective_config(&pinned, user_root.as_deref(), None)?.primary_host;
        if host == "unconfigured" {
            return Err(AdapterError::Input(
                "name the AI tool with --host outside a Hive project".to_owned(),
            ));
        }
        host
    };
    Ok(AuthorizeArguments {
        target,
        binding: super::parse_binding(&options)?,
        host,
        user_root,
        kind,
        task_id: super::required(&options, "--task-id")?.to_owned(),
        permit: consume
            .then(|| super::required(&options, "--permit").map(str::to_owned))
            .transpose()?,
    })
}

/// The Korean name of a kind, with the word the command takes.
fn kind_words(kind: AutomaticKind) -> String {
    let name = match kind {
        AutomaticKind::Slot => "작업자 자리",
        AutomaticKind::Retry => "실패한 작업의 재시도",
        AutomaticKind::Advisor => "검토 작업",
        AutomaticKind::LoopIteration => "반복 작업",
        AutomaticKind::RunResume => "멈춘 실행의 재개",
        AutomaticKind::Lane => "메시지로 맡긴 작업",
        AutomaticKind::Scheduled => "정해진 시각의 작업",
        AutomaticKind::Subagent => "하위 에이전트",
        AutomaticKind::Delegation => "넘겨준 작업",
    };
    format!("{name}({})", kind.as_str())
}

fn kinds() -> String {
    AutomaticKind::ALL
        .iter()
        .map(|kind| kind.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether a session-less command must run the automatic check here, and for which host:
/// `None` when the folder is not a Hive project or the user switched the check off.
pub(crate) fn automatic_check_host(
    target: &PinnedTarget,
    user_root: &Path,
) -> Result<Option<String>, AdapterError> {
    let config = read_effective_config(target, Some(user_root), None)?;
    if !config.target_class.is_configured()
        || config.preflight_disabled()
        || config.monitor_disabled()
    {
        return Ok(None);
    }
    Ok(Some(config.primary_host))
}

/// The refusal code and reason of an automatic check error, for callers with their own result.
pub(crate) fn refusal_parts(error: &AdapterError) -> Option<(&'static str, String)> {
    let (AdapterError::Safety(message) | AdapterError::Conflict(message)) = error else {
        return None;
    };
    let (code, reason) = message.split_once(": ")?;
    let code = known_code(code)?;
    Some((code, reason.to_owned()))
}

fn known_code(code: &str) -> Option<&'static str> {
    [
        CHECK_NOT_USABLE,
        exception::STRUCTURALLY_UNAVAILABLE,
        exception::STRUCTURAL_EXCEPTION,
        "hive.usage-auto-wait-reset",
        "hive.usage-auto-weekly-floor",
        "hive.usage-auto-threshold",
        "hive.usage-auto-exhausted",
        APPROVAL_STOP,
        PERMIT_UNKNOWN,
        PERMIT_USED,
        PERMIT_EXPIRED,
        PERMIT_MISMATCH,
        PERMIT_POLICY_CHANGED,
        hive_core::disk_floor::DISK_FLOOR_CODE,
        hive_core::disk_floor::DISK_UNMEASURED_CODE,
    ]
    .into_iter()
    .find(|known| *known == code)
}

/// What to do after each refusal.
pub(crate) fn next_step_for(code: &str, korean: bool) -> &'static str {
    match code {
        exception::STRUCTURALLY_UNAVAILABLE => exception::grant_steps(korean),
        WAIT_RESET => either(
            korean,
            "메시지에 승인 명령이 있고 사용자가 이 작업을 승인했으면 묻지 말고 그 명령을 실행한 뒤 다시 확인하기. 아니면 이유를 알리고 한 번만 묻기. 진행하라고 하면 메시지의 `continue` 명령을 실행한 뒤 다시 확인하기",
            "if the message has an approval command and the user approved this task, do not ask: run that command, then check again. Otherwise tell the user the reason and ask once; after their go-ahead run the `continue` command in the message, then check again",
        ),
        APPROVAL_STOP
        | "hive.usage-auto-weekly-floor"
        | "hive.usage-auto-threshold"
        | EXHAUSTED => either(
            korean,
            "사용자에게 이유를 알리고 진행할지 한 번만 묻기. 진행하라고 하면 메시지에 있는 명령을 실행한 뒤 다시 확인하기",
            "tell the user the reason and ask once; after their go-ahead run the command in the message, then check again",
        ),
        hive_core::disk_floor::DISK_FLOOR_CODE | hive_core::disk_floor::DISK_UNMEASURED_CODE => {
            either(
                korean,
                "디스크 공간을 비우거나 재지 못한 이유를 찾은 뒤(`hive storage`) 다시 확인하기",
                "free disk space or find why it cannot be measured (`hive storage`), then check again",
            )
        }
        _ => either(
            korean,
            "자동으로 아무것도 시작하지 말고 이유를 보고하기. 상황이 바뀌면 `hive usage authorize` 명령으로 다시 확인하기",
            "start nothing automatically; report the reason, and check again with `hive usage authorize` when it changes",
        ),
    }
}

fn refused(action: &'static str, error: &AdapterError, korean: bool) -> Option<ActionResult> {
    let (code, reason) = refusal_parts(error)?;

    Some(ActionResult {
        schema_version: 1,
        action,
        status: "blocked",
        exit_code: 3,
        code,
        message: reason,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(next_step_for(code, korean).to_owned()),
        data: Some(json!({"started": false})),
    })
}

fn run_consume(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let parsed = parse(arguments, true)?;
    let korean = unmeasured::speaks_korean(parsed.user_root.as_deref());
    let permit = parsed.permit.as_deref().unwrap_or_default();
    let owner = PermitUse {
        target: &parsed.target,
        host: &parsed.host,
        session_id: &parsed.binding.session_id,
        process_id: parsed.binding.process_id,
        user_root: parsed.user_root.as_deref(),
        kind: parsed.kind,
        task_id: &parsed.task_id,
    };
    match consume_automatic_permit(&owner, permit) {
        Ok(record) => {
            let mut message = either(
                korean,
                format!(
                    "허가 표를 씀. 이제 시작할 수 있음: {}",
                    kind_words(parsed.kind)
                ),
                format!("the permit is spent; this {} may start now", record.kind),
            );
            let mut data = json!({"permit": record, "started": true});
            let mut changed_paths = Vec::new();
            if let Some(line) = &record.unsaved {
                warn_unsaved(&mut message, &mut data, line);
            } else {
                changed_paths.push(super::portable_relative_path(&permit_path(permit, korean)?));
            }
            Ok(ActionResult {
                schema_version: 1,
                action: "ConsumeUsagePermit",
                status: "success",
                exit_code: 0,
                code: CONSUMED,
                message,
                changed_paths,
                evidence: Vec::new(),
                next_action: None,
                data: Some(data),
            })
        }
        Err(error) => refused("ConsumeUsagePermit", &error, korean).ok_or(error),
    }
}

pub(super) fn run(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    if arguments.first().map(String::as_str) == Some("consume") {
        return run_consume(&arguments[1..]);
    }
    let parsed = parse(arguments, false)?;
    let korean = unmeasured::speaks_korean(parsed.user_root.as_deref());
    let request = AutomaticRequest {
        target: &parsed.target,
        host: &parsed.host,
        session_id: &parsed.binding.session_id,
        process_id: parsed.binding.process_id,
        user_root: parsed.user_root.as_deref(),
        kind: parsed.kind,
        task_id: &parsed.task_id,
        run_id: None,
        account: None,
    };
    match authorize_automatic_dispatch(&request, |_| Ok(())) {
        Ok(authorization) => {
            let notice = authorization
                .permit
                .as_ref()
                .and_then(|_| authorization.unmeasured_notice());
            let mut result = authorization.preflight.result;
            result.action = "AuthorizeAutomaticWork";
            let Some(permit) = authorization.permit else {
                // A usage block keeps its own code; nothing starts.
                (result.message, result.next_action) = blocked_words(&result, korean);
                if let Some(data) = result.data.as_mut() {
                    data["started"] = json!(false);
                }
                return Ok(result);
            };
            let usage_code = permit.usage_code.clone();
            result.code = AUTHORIZED;
            result.message = if permit.unsaved.is_some() {
                // Nothing on disk to spend: `consume` would refuse work that may start.
                either(
                    korean,
                    format!(
                        "{PERMIT_SECONDS}초 안에 한 번 시작할 수 있음: {}. `hive usage authorize consume` 없이 바로 시작하기",
                        kind_words(parsed.kind)
                    ),
                    format!(
                        "this {} may start once within {PERMIT_SECONDS} seconds; start it without `hive usage authorize consume`",
                        permit.kind
                    ),
                )
            } else {
                either(
                    korean,
                    format!(
                        "{PERMIT_SECONDS}초 안에 한 번 시작할 수 있음: {}. 시작하기 바로 전에 `hive usage authorize consume --permit {}` 명령으로 허가 표 쓰기",
                        kind_words(parsed.kind),
                        permit.permit_id
                    ),
                    format!(
                        "this {} may start once within {PERMIT_SECONDS} seconds; spend the permit with `hive usage authorize consume --permit {}` right before it starts",
                        permit.kind, permit.permit_id
                    ),
                )
            };
            if let Some(label) = &permit.report_label {
                result.message = labelled(label, &result.message, korean);
            }
            if permit.unsaved.is_none() {
                result
                    .changed_paths
                    .push(super::portable_relative_path(&permit_path(
                        &permit.permit_id,
                        korean,
                    )?));
            }
            let data = result.data.get_or_insert_with(|| json!({}));
            data["usage_code"] = json!(usage_code);
            if let Some(label) = &permit.report_label {
                data["report_label"] = json!(label);
                data["allowed_slots"] = json!(permit.allowed_slots);
            }
            if let Some(line) = &permit.unsaved {
                data["permit"] = Value::Null;
                warn_unsaved(&mut result.message, data, line);
            } else {
                data["permit"] = serde_json::to_value(&permit)
                    .map_err(|error| AdapterError::Internal(error.to_string()))?;
            }
            if let Some(line) = notice {
                unmeasured::add(&mut result, &line);
            }
            Ok(result)
        }
        Err(error) => refused("AuthorizeAutomaticWork", &error, korean).ok_or(error),
    }
}

#[cfg(test)]
#[path = "automatic_tests.rs"]
pub(super) mod tests;
