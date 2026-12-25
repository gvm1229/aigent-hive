//! One check for every automatic run (OV170-172, design "자동 실행 허가 검사").
//!
//! Every path that spends usage without the user typing the request calls
//! [`authorize_automatic_dispatch`], and nothing automatic starts without its answer. The answer
//! is a one-use permit bound to the host session, process, kind of work, work ID, policy digest
//! and measurement digest, valid for [`PERMIT_SECONDS`]. [`consume_automatic_permit`] spends it
//! once; a changed policy, a passed minute, another session or a second use is refused.
//!
//! Rules on top of `hive usage check` (decision 32, design 7th round):
//! - Without a measurement (`hive.usage-observation-warning`) a run resume and a loop warn and
//!   go on, as in every stable release; every other kind is refused, and so is every kind when
//!   the measurement is damaged.
//! - A terminal Claude session that nothing can measure passes with one notice (OV170-246,
//!   decision D6). The worker limit stays; the desktop app is asked for a relay instead.
//! - A Claude session whose only measurement is a relay needs one from the last 120 seconds
//!   (`hive.usage-relay-required`); another session's relay is refused.
//! - `auto` with zero allowed slots, or a limit at or below the user's threshold, starts nothing.
//! - `hive.usage-session-bypassed` and `hive.usage-disabled` stay passes because the user chose
//!   them; the permit records the code so reports can show it.
//! - An account with nothing to measure is refused (`hive.usage-structurally-unavailable`)
//!   unless the user granted this session the structural exception (OV170-173); then it passes
//!   as `hive.usage-structural-exception` with at most 2 slots and the "usage unconfirmed" label.
//! - The user decides last (OV170-298): a usage refusal passes as `hive.usage-user-go-ahead` when
//!   the user said to go ahead in this session or switched the automatic limit off.
//! - A drive under the work folder or the user root with less free space than 10% of its size
//!   refuses new automatic work (`hive.disk-floor`), and so does a failed measurement
//!   (`hive.disk-unmeasured`, OV170-188). Usage choices never pass this floor.

use super::{
    auto_mode, bind_session, dispatch_preflight, effective_policy_digest, exception,
    read_effective_config, relay, unmeasured, verify_dispatch_preflight, ActionResult,
    AdapterError, DispatchPreflight, ParsedBinding,
};
use crate::run::{FileSnapshot, PinnedTarget};
use crate::usage;
use crate::usage_monitor::session_choice;
use crate::usage_tools::reading::Limit;
use hive_core::sha256_digest;
use hive_core::usage_policy::relay::MeasurementTrust;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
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
pub(crate) const UNKNOWN_AUTOMATIC: &str = "hive.usage-unknown-automatic";
/// The user told this session to go ahead, or switched the automatic limit off (OV170-298).
pub(crate) const USER_GO_AHEAD: &str = "hive.usage-user-go-ahead";
/// The check ran but its answer cannot start automatic work; the reason names that answer.
pub(crate) const CHECK_NOT_USABLE: &str = "hive.usage-check-not-usable";
pub(crate) const PERMIT_UNKNOWN: &str = "hive.usage-permit-unknown";
pub(crate) const PERMIT_USED: &str = "hive.usage-permit-used";
pub(crate) const PERMIT_EXPIRED: &str = "hive.usage-permit-expired";
pub(crate) const PERMIT_MISMATCH: &str = "hive.usage-permit-mismatch";
pub(crate) const PERMIT_POLICY_CHANGED: &str = "hive.usage-permit-policy-changed";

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

    /// Whether an absent or old measurement only warns for this kind (OV160-013 U1).
    const fn goes_on_unmeasured(self) -> bool {
        matches!(self, Self::RunResume | Self::LoopIteration)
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
    /// `local`, `agent-relayed`, or `unmeasured` where nothing can measure (OV170-246).
    pub(crate) measurement_trust: Option<String>,
    pub(crate) issued_at_unix_millis: u64,
    pub(crate) expires_at_unix_seconds: u64,
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) consumed_at_unix_seconds: Option<u64>,
    /// "사용량 미확인 상태" (or its English words) while the structural exception admits this
    /// work; every report of the work shows it (OV170-173).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) report_label: Option<String>,
}

/// The answer of [`authorize_automatic_dispatch`]: the usage check and, when it passed, the
/// permit. A blocked check (the policy changed meanwhile) has no permit.
pub(crate) struct AutomaticAuthorization {
    pub(crate) preflight: DispatchPreflight,
    pub(crate) permit: Option<PermitRecord>,
    owner: PermitOwner,
}

impl AutomaticAuthorization {
    /// Recheck the measurement, then spend the permit. Called right before the work starts.
    pub(crate) fn spend(&self) -> Result<PermitRecord, AdapterError> {
        let permit = self.permit.as_ref().ok_or_else(|| {
            AdapterError::Safety("blocked preflight cannot authorize dispatch".to_owned())
        })?;
        verify_dispatch_preflight(&self.preflight)?;
        consume_at(&self.owner.as_use(), &permit.permit_id, now_millis()?)
    }

    /// The one notice for work that starts where nothing can measure; `None` once shown.
    pub(crate) fn unmeasured_notice(&self) -> Option<String> {
        unmeasured::start_notice(self.owner.user_root.as_deref(), &self.preflight.result)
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

/// The relay rule for a Claude session without a usable measurement (decision 35). A snapshot
/// the policy accepted answers by itself, also one held past its age (OV170-240).
fn relay_refusal(
    request: &AutomaticRequest<'_>,
    snapshot: Option<&usage::NormalizedSnapshot>,
) -> Result<(), AdapterError> {
    if request.host != "claude" || snapshot.is_some() {
        return Ok(());
    }
    let parsed = ParsedBinding {
        session_id: request.session_id.to_owned(),
        process_id: request.process_id,
    };
    // The Hive source repository keeps its relay in the user root, keyed by the folder, where
    // `hive usage relay` writes it (OV170-235).
    let source = PinnedTarget::open_usage(request.target)?
        .read_optional(Path::new("hive-source.json"), 4096)?
        .is_some();
    let (target, binding) = if source {
        let mut scope = None;
        let Some((inspected, runtime, global)) =
            super::claude_runtime(request.target, request.user_root, &mut scope)?
        else {
            return Ok(());
        };
        let binding =
            super::bind_runtime_session(&parsed, "claude", &inspected, global, Some(&runtime))?;
        (runtime, binding)
    } else {
        (
            PinnedTarget::open(request.target)?,
            bind_session(&parsed, "claude"),
        )
    };
    let relayed = super::session_relay(&target, request.user_root, &binding, SystemTime::now());
    match relay::slot_admission(false, &relayed, u8::MAX) {
        Ok(_) => Ok(()),
        Err(relay::SlotRefusal::SessionMismatch) => Err(refusal(
            relay::SESSION_MISMATCH,
            "this session's relay is bound to another process; relayed values of other sessions or subagents are never reused",
        )),
        Err(relay::SlotRefusal::RelayRequired) => Err(refusal(
            relay::RELAY_REQUIRED,
            "this session has no current usage measurement, so automatic work starts nothing. The Hive plugin records one after a Claude response",
        )),
    }
}

/// A check that passed but cannot start automatic work, with its own words (OV170-318).
fn unusable_refusal(result: &ActionResult) -> AdapterError {
    refusal(
        CHECK_NOT_USABLE,
        format!(
            "the usage check answered `{}` ({}), so automatic work starts nothing. Next: {}",
            result.code,
            result.message,
            result
                .next_action
                .as_deref()
                .unwrap_or("run `hive setup --scope user --section usage`, then check again"),
        ),
    )
}

fn unknown_refusal(result: &ActionResult) -> AdapterError {
    if let Some(reason) = auto_mode::automatic_refusal(result) {
        return AdapterError::Safety(reason);
    }
    let data = result.data.as_ref().unwrap_or(&Value::Null);
    refusal(
        UNKNOWN_AUTOMATIC,
        format!(
            "usage is not measured (cause {}), so automatic work starts nothing. Fix: `{}`",
            data["observation_cause"]
                .as_str()
                .unwrap_or("no-measurement"),
            data["fix_command"]
                .as_str()
                .unwrap_or("hive setup --scope user --section usage"),
        ),
    )
}

/// The one check every automatic path calls before it spends usage.
///
/// `Err(Safety)` names the refusal code first (`hive.usage-unknown-automatic: ...`). `Ok` with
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
    let waiver = match usage_refusal(request, &preflight) {
        Ok(()) => None,
        Err(refused) => {
            let waiver = go_ahead(request, result, &refused.error);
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
                return Err(with_next_step(request, refused.error));
            }
            waiver
        }
    };
    Ok(Judged {
        preflight,
        owner,
        verdict: Verdict::Pass { waiver },
    })
}

/// Usage refusals the user's word overrides. A relay bound to another process and the disk floor
/// are not usage choices.
const USER_DECIDES: [&str; 6] = [
    "hive.usage-auto-threshold",
    "hive.usage-auto-weekly-floor",
    "hive.usage-auto-wait-reset",
    EXHAUSTED,
    UNKNOWN_AUTOMATIC,
    relay::RELAY_REQUIRED,
];
const EXHAUSTED: &str = "hive.usage-auto-exhausted";

fn go_ahead(
    request: &AutomaticRequest<'_>,
    result: &ActionResult,
    error: &AdapterError,
) -> Option<Waiver> {
    let (code, _) = refusal_parts(error).filter(|(code, _)| USER_DECIDES.contains(code))?;
    let auto = result.data.as_ref().map(|data| &data["auto"]);
    let limit = auto
        .and_then(|auto| auto["block"]["window"].as_str())
        .map(|window| match window {
            "session" => Limit::FiveHour,
            _ => Limit::Weekly,
        });
    let now = now_millis().ok()? / 1000;
    session_choice::read(request.user_root, request.session_id, now)
        .filter(|choices| choices.lets_start(limit, code == EXHAUSTED, now))
        .map(|_| Waiver {
            code: USER_GO_AHEAD,
            slots: auto
                .and_then(|auto| auto["effective"]["max_slots"].as_u64())
                .and_then(|slots| u8::try_from(slots).ok())
                .unwrap_or(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS),
            label: None,
        })
}

/// Add how the user's go-ahead is recorded to a refusal it overrides.
fn with_next_step(request: &AutomaticRequest<'_>, error: AdapterError) -> AdapterError {
    match refusal_parts(&error).filter(|(code, _)| USER_DECIDES.contains(code)) {
        Some((code, reason)) => refusal(
            code,
            format!(
                "{reason}. {}",
                session_choice::next_step(
                    request.host,
                    request.session_id,
                    code == EXHAUSTED,
                    false
                )
            )
            .trim_end_matches([' ', '.']),
        ),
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

/// The usage rules alone: why a passed check still starts no automatic work.
fn usage_refusal(
    request: &AutomaticRequest<'_>,
    preflight: &DispatchPreflight,
) -> Result<(), Refused> {
    let result = &preflight.result;
    // Behind a missing measurement may be a missing, old or foreign relay; name that rule.
    let unmeasured = result.code == "hive.usage-observation-warning";
    let unmeasurable = unmeasured && unmeasured::unmeasurable(result);
    if unmeasured
        && result
            .data
            .as_ref()
            .is_some_and(|data| data["auto"]["block"].is_object())
    {
        return Err(unknown_refusal(result).into());
    }
    let goes_on = result.data.as_ref().is_some_and(|data| {
        // A damaged or foreign measurement is not a missing one.
        data["threshold_enabled"] == false
            || (request.kind.goes_on_unmeasured() && data["missing_measurement"] == true)
    });
    if result.code == "hive.usage-allowed" || (unmeasured && !goes_on) {
        match relay_refusal(request, preflight.observed()) {
            // No tool here could relay a value; a relay of another process still refuses.
            Err(error)
                if unmeasurable
                    && refusal_parts(&error)
                        .is_some_and(|(code, _)| code == relay::RELAY_REQUIRED) => {}
            answer => answer?,
        }
    }
    if !matches!(
        result.code,
        "hive.usage-allowed"
            | "hive.usage-session-bypassed"
            | "hive.usage-disabled"
            | "hive.usage-preflight-disabled"
            | "hive.usage-observation-warning"
    ) {
        return Err(unusable_refusal(result).into());
    }
    if unmeasured && !goes_on && !unmeasurable {
        return Err(unknown_refusal(result).into());
    }
    if let Some(reason) = auto_mode::automatic_refusal(result).filter(|_| !unmeasured) {
        return Err(Refused {
            error: AdapterError::Safety(reason),
            held: true,
        });
    }
    Ok(())
}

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

/// Overclock keeps these limits (design "사용량 모니터와의 관계"): the structural exception's
/// cap, `unknown_pace_slots` when a limit's length is unknown, and the usual worker limit where
/// nothing can measure (OV170-246). The smallest applies; `None`
/// when none does. A relayed measurement adds none (OV170-244): the automatic check already
/// refuses a relay older than 120 seconds, so every claim still rests on a fresh reading.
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
        if auto["unmeasurable"].is_string() {
            caps.extend(
                auto["allowed_slots"]
                    .as_u64()
                    .and_then(|slots| u8::try_from(slots).ok()),
            );
        }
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
    crate::disk_space::automatic_check(&paths).map_err(|(code, reason)| {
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
/// `.hive` folder. The owner check names the target, so permits
/// of several targets in one user root never mix.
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

fn permit_path(permit_id: &str) -> Result<PathBuf, AdapterError> {
    let hex = permit_id
        .strip_prefix("sha256:")
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| refusal(PERMIT_UNKNOWN, "the permit ID is not a Hive permit"))?;
    Ok(Path::new(PERMITS).join(format!("{hex}.json")))
}

/// Issue the permit. `waiver` is what let it pass a refusal.
fn issue(
    request: &AutomaticRequest<'_>,
    preflight: &DispatchPreflight,
    waiver: Option<Waiver>,
) -> Result<PermitRecord, AdapterError> {
    let issued = now_millis()?;
    let observed = preflight.observed();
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
    let record = PermitRecord {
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
        measurement_trust: observed.map_or_else(
            || unmeasured::unmeasurable(&preflight.result).then(|| "unmeasured".to_owned()),
            |snapshot| {
                Some(
                    if snapshot.source_confidence == MeasurementTrust::AgentRelayed.as_str() {
                        MeasurementTrust::AgentRelayed
                    } else {
                        MeasurementTrust::Local
                    }
                    .as_str()
                    .to_owned(),
                )
            },
        ),
        issued_at_unix_millis: issued,
        expires_at_unix_seconds: issued / 1000 + PERMIT_SECONDS,
        state: "issued".to_owned(),
        consumed_at_unix_seconds: None,
        report_label: waiver.and_then(|waiver| waiver.label).map(str::to_owned),
    };
    let target = permit_runtime(request.target, request.user_root)?;
    prune(&target, issued / 1000);
    let path = permit_path(&record.permit_id)?;
    let bytes =
        serde_json::to_vec(&record).map_err(|error| AdapterError::Internal(error.to_string()))?;
    if !target.publish_runtime(&path, &FileSnapshot::Missing, &bytes)? {
        return Err(AdapterError::Conflict(
            "a permit with the same ID already exists".to_owned(),
        ));
    }
    Ok(record)
}

/// Remove permits that expired more than an hour ago. Best effort: a failure keeps the files.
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
        if record
            .expires_at_unix_seconds
            .saturating_add(PRUNE_AFTER_SECONDS)
            < now
        {
            let _ = target.remove_runtime(&relative, &FileSnapshot::File(bytes));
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
    let target = permit_runtime(owner.target, owner.user_root)?;
    let path = permit_path(permit_id)?;
    let bytes = target
        .read_optional(&path, MAX_PERMIT_BYTES)?
        .ok_or_else(|| refusal(PERMIT_UNKNOWN, "no permit with this ID was issued here"))?;
    let mut record: PermitRecord = serde_json::from_slice(&bytes)
        .map_err(|_| refusal(PERMIT_UNKNOWN, "the permit record is damaged"))?;
    if record.schema_version != 1 || record.permit_id != permit_id {
        return Err(refusal(PERMIT_UNKNOWN, "the permit record is damaged"));
    }
    if record.state != "issued" {
        return Err(refusal(
            PERMIT_USED,
            "this permit was already used; a permit starts one piece of work only",
        ));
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
            "this permit belongs to another session, process, kind of work or work ID",
        ));
    }
    let now = now_millis / 1000;
    if now > record.expires_at_unix_seconds {
        return Err(refusal(
            PERMIT_EXPIRED,
            format!("the permit expired {PERMIT_SECONDS} seconds after it was issued; check again"),
        ));
    }
    // The policy is the target's own, wherever its permits are kept (OV170-235).
    let config = read_effective_config(
        &PinnedTarget::open_usage(owner.target)?,
        owner.user_root,
        Some(owner.host),
    )?;
    if effective_policy_digest(&config)? != record.policy_digest {
        return Err(AdapterError::Conflict(format!(
            "{PERMIT_POLICY_CHANGED}: the usage policy changed after the permit was issued; check again"
        )));
    }
    "consumed".clone_into(&mut record.state);
    record.consumed_at_unix_seconds = Some(now);
    let updated =
        serde_json::to_vec(&record).map_err(|error| AdapterError::Internal(error.to_string()))?;
    match target.publish_runtime(&path, &FileSnapshot::File(bytes), &updated) {
        Ok(true) => Ok(record),
        Ok(false) | Err(AdapterError::Conflict(_)) => Err(refusal(
            PERMIT_USED,
            "this permit was used by another process at the same moment",
        )),
        Err(other) => Err(other),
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
        let Ok(mut record) = serde_json::from_slice::<PermitRecord>(&bytes) else {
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
        "consumed".clone_into(&mut record.state);
        record.consumed_at_unix_seconds = Some(now);
        let Ok(updated) = serde_json::to_vec(&record) else {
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
    let user_root = super::optional(&options, "--user-root").map(PathBuf::from);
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
        UNKNOWN_AUTOMATIC,
        CHECK_NOT_USABLE,
        exception::STRUCTURALLY_UNAVAILABLE,
        exception::STRUCTURAL_EXCEPTION,
        relay::RELAY_REQUIRED,
        relay::SESSION_MISMATCH,
        "hive.usage-auto-wait-reset",
        "hive.usage-auto-weekly-floor",
        "hive.usage-auto-threshold",
        "hive.usage-auto-exhausted",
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
fn next_step_for(code: &str) -> &'static str {
    match code {
        exception::STRUCTURALLY_UNAVAILABLE => exception::GRANT_STEPS,
        relay::RELAY_REQUIRED => "check again with `hive usage authorize` after the next response; if the user says to go ahead, run the command in the message first",
        relay::SESSION_MISMATCH => "check again with the session and process that relayed the value",
        "hive.usage-auto-wait-reset"
        | "hive.usage-auto-weekly-floor"
        | "hive.usage-auto-threshold"
        | EXHAUSTED
        | UNKNOWN_AUTOMATIC => "tell the user the reason and ask once; after their go-ahead run the command in the message, then check again",
        hive_core::disk_floor::DISK_FLOOR_CODE | hive_core::disk_floor::DISK_UNMEASURED_CODE => {
            "free disk space or find why it cannot be measured (`hive storage`), then check again"
        }
        _ => "start nothing automatically; report the reason, and check again with `hive usage authorize` when it changes",
    }
}

fn refused(action: &'static str, error: &AdapterError) -> Option<ActionResult> {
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
        next_action: Some(next_step_for(code).to_owned()),
        data: Some(json!({"started": false})),
    })
}

pub(super) fn run(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    if arguments.first().map(String::as_str) == Some("consume") {
        let parsed = parse(&arguments[1..], true)?;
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
        return match consume_automatic_permit(&owner, permit) {
            Ok(record) => Ok(ActionResult {
                schema_version: 1,
                action: "ConsumeUsagePermit",
                status: "success",
                exit_code: 0,
                code: CONSUMED,
                message: format!("the permit is spent; this {} may start now", record.kind),
                changed_paths: vec![super::portable_relative_path(&permit_path(permit)?)],
                evidence: Vec::new(),
                next_action: None,
                data: Some(json!({"permit": record, "started": true})),
            }),
            Err(error) => refused("ConsumeUsagePermit", &error).ok_or(error),
        };
    }
    let parsed = parse(arguments, false)?;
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
                if let Some(data) = result.data.as_mut() {
                    data["started"] = json!(false);
                }
                return Ok(result);
            };
            let usage_code = permit.usage_code.clone();
            result.code = AUTHORIZED;
            result.message = format!(
                "this {} may start once within {PERMIT_SECONDS} seconds; spend the permit with `hive usage authorize consume --permit {}` right before it starts",
                permit.kind, permit.permit_id
            );
            if let Some(label) = &permit.report_label {
                result.message = format!(
                    "{label}: {}; every report of this work shows \"{label}\"",
                    result.message
                );
            }
            result
                .changed_paths
                .push(super::portable_relative_path(&permit_path(
                    &permit.permit_id,
                )?));
            let data = result.data.get_or_insert_with(|| json!({}));
            data["usage_code"] = json!(usage_code);
            if let Some(label) = &permit.report_label {
                data["report_label"] = json!(label);
                data["allowed_slots"] = json!(permit.allowed_slots);
            }
            data["permit"] = serde_json::to_value(&permit)
                .map_err(|error| AdapterError::Internal(error.to_string()))?;
            if let Some(line) = notice {
                unmeasured::add(&mut result, &line);
            }
            Ok(result)
        }
        Err(error) => refused("AuthorizeAutomaticWork", &error).ok_or(error),
    }
}

#[cfg(test)]
#[path = "automatic_tests.rs"]
mod tests;
