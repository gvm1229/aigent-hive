//! Structural-unavailability exception (OV170-173, decision 34 narrowed by decision 35).
//!
//! Some accounts have no subscription limit to measure: a Claude relay answering
//! `not_applicable` (API key, Bedrock, Vertex, a desktop gateway account) or a Codex API-key,
//! Bedrock or Vertex login. Automatic work there is refused by default
//! (`hive.usage-structurally-unavailable`). The user may allow it for the current session only:
//! `hive usage exception grant --preview` shows a confirmation fingerprint, and
//! `grant --confirm <fingerprint>` records the exception. While it lasts, the automatic check
//! passes with `hive.usage-structural-exception` and at most `min(unknown_pace_slots, 2)` slots,
//! and every report names the "사용량 미확인 상태" (usage unconfirmed) state.
//!
//! The verdict uses only what the host reported: the `measurement_class` that
//! `hive usage check` derives from the sensor (`no-measurement-target`). A temporary failure,
//! an old measurement or an unconfirmed environment (Team, Enterprise, Antigravity IDE) is never
//! an exception, and neither is a desktop subscription account, which relays real values.
//!
//! The record lives under the user root (`.hive/runtime/usage-exceptions/`), bound to the host
//! session, its process and the policy digest. It ends on expiry (12 hours by default,
//! `usage_monitor.structural_exception_hours` 1–24), a policy change, a measurement that arrives,
//! or `hive usage exception revoke`. A damaged or missing record grants nothing.

use super::{
    bind_session, dispatch_preflight, inactive_target_result, optional, parse_key_value_options,
    read_effective_config, required, ActionResult, AdapterError, AutomaticKind, AutomaticRequest,
    DispatchPreflight, InstalledUsageConfig, ParsedBinding,
};
use crate::bilingual::either;
use crate::discord::{DiscordCategory, StructuralExceptionEvent, StructuralExceptionNotice};
use crate::run::{portable_relative_path, FileSnapshot, PinnedTarget};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Automatic work is refused: nothing to measure here and no exception for this session.
pub(crate) const STRUCTURALLY_UNAVAILABLE: &str = "hive.usage-structurally-unavailable";
/// Automatic work passes under the user's exception, with the slot cap.
pub(crate) const STRUCTURAL_EXCEPTION: &str = "hive.usage-structural-exception";
/// The environment is measurable, failed for now or is unconfirmed: no exception.
pub(crate) const NOT_ELIGIBLE: &str = "hive.usage-exception-not-eligible";
const REVOKED: &str = "hive.usage-exception-revoked";
const KIND: &str = "structural-unavailable";
const EXCEPTIONS: &str = ".hive/runtime/usage-exceptions";
const MAX_RECORD_BYTES: usize = 16 * 1024;
/// Default hours an exception lasts.
pub(crate) const DEFAULT_HOURS: u8 = 12;
/// The exception never admits more slots than this, whatever `unknown_pace_slots` says.
pub(crate) const MAX_SLOTS: u8 = 2;
/// The words every report carries while the exception lasts.
pub(crate) const REPORT_LABEL_KO: &str = "사용량 미확인 상태";
pub(crate) const REPORT_LABEL_EN: &str = "usage unconfirmed";

/// One session's exception as stored under the user root.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExceptionRecord {
    pub(super) schema_version: u8,
    pub(super) kind: String,
    pub(super) host: String,
    pub(super) session_id_digest: String,
    pub(super) process_id: u32,
    pub(super) policy_digest: String,
    pub(super) basis: String,
    pub(super) granted_at_unix_seconds: u64,
    pub(super) expires_at_unix_seconds: u64,
    pub(super) hours: u8,
    pub(super) max_slots: u8,
    /// Work-ID digests of the `slot` work started under this exception.
    pub(super) slot_tasks: Vec<String>,
    /// `active`, `ended` or `revoked`.
    pub(super) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) ended_reason: Option<String>,
}

/// What the host reported about measurement in this session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Verdict {
    /// Nothing to measure (`no-measurement-target`), with the host's basis.
    Structural { basis: String },
    /// A usage measurement is present: the usual rules apply.
    Measured,
    /// A temporary failure, an old measurement, an unconfirmed environment, or a session the
    /// user already opened fully. Never an exception.
    Other { reason: String },
}

pub(super) fn verdict(preflight: &DispatchPreflight, korean: bool) -> Verdict {
    let result = &preflight.result;
    let data = result.data.as_ref().unwrap_or(&Value::Null);
    if result.code == "hive.usage-observation-warning" {
        let class = data["measurement_class"]
            .as_str()
            .unwrap_or("temporary-failure");
        if class == "no-measurement-target" {
            return Verdict::Structural {
                basis: data["basis"]
                    .as_str()
                    .unwrap_or("the host reported no subscription limit")
                    .to_owned(),
            };
        }
        let cause = data["observation_cause"]
            .as_str()
            .unwrap_or("no-measurement");
        return Verdict::Other {
            reason: either(
                korean,
                format!("지금은 사용량이 측정되지 않음(원인 {cause}, 분류 {class}). 일시적인 실패나 확인되지 않은 환경은 예외 대상이 아님"),
                format!("usage is not measured now (cause {cause}, class {class}); a temporary failure or an unconfirmed environment is never an exception"),
            ),
        };
    }
    if preflight.observed().is_some() {
        return Verdict::Measured;
    }
    Verdict::Other {
        reason: either(
            korean,
            format!(
                "사용량 확인 결과가 `{}`이며, 측정값이 없는 상태가 아님",
                result.code
            ),
            format!(
                "the usage check answered `{}`, not a missing measurement",
                result.code
            ),
        ),
    }
}

fn now() -> Result<u64, AdapterError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| AdapterError::Safety("exception clock is invalid".to_owned()))
}

fn session_digest(host: &str, session_id: &str) -> String {
    bind_session(
        &ParsedBinding {
            session_id: session_id.to_owned(),
            process_id: 0,
        },
        host,
    )
    .session_digest
}

fn record_path(session_digest: &str) -> PathBuf {
    let hex = session_digest
        .strip_prefix("sha256:")
        .unwrap_or(session_digest);
    Path::new(EXCEPTIONS).join(format!("{hex}.json"))
}

/// One session's record on disk: missing, damaged (kept only to be replaced) or readable.
enum Stored {
    Missing,
    Damaged(Vec<u8>),
    Record(Box<ExceptionRecord>, Vec<u8>),
}

impl Stored {
    fn snapshot(&self) -> FileSnapshot {
        match self {
            Self::Missing => FileSnapshot::Missing,
            Self::Damaged(bytes) | Self::Record(_, bytes) => FileSnapshot::File(bytes.clone()),
        }
    }
}

fn load(root: &PinnedTarget, path: &Path) -> Stored {
    match root.read_optional(path, MAX_RECORD_BYTES) {
        Ok(None) => Stored::Missing,
        Ok(Some(bytes)) => match serde_json::from_slice::<ExceptionRecord>(&bytes) {
            Ok(record) if record.schema_version == 1 && record.kind == KIND => {
                Stored::Record(Box::new(record), bytes)
            }
            _ => Stored::Damaged(bytes),
        },
        // An unreadable record (too large, not a regular file) grants nothing.
        Err(_) => Stored::Damaged(Vec::new()),
    }
}

fn store(
    root: &PinnedTarget,
    path: &Path,
    expected: &FileSnapshot,
    record: &ExceptionRecord,
) -> Result<(), AdapterError> {
    let bytes =
        serde_json::to_vec(record).map_err(|error| AdapterError::Internal(error.to_string()))?;
    if root.publish_runtime(path, expected, &bytes)? {
        Ok(())
    } else {
        Err(AdapterError::Conflict(
            "the exception record changed at the same moment; check again".to_owned(),
        ))
    }
}

/// Who asks: one host session and its process, in one project.
struct Caller<'a> {
    target: &'a Path,
    host: &'a str,
    session_id: &'a str,
    process_id: u32,
    user_root: PathBuf,
}

impl Caller<'_> {
    fn korean(&self) -> bool {
        super::speaks_korean(Some(&self.user_root))
    }

    fn digest(&self) -> String {
        session_digest(self.host, self.session_id)
    }

    fn config(&self) -> Result<InstalledUsageConfig, AdapterError> {
        let target = PinnedTarget::open_usage(self.target)?;
        read_effective_config(&target, Some(&self.user_root), Some(self.host))
    }

    fn preflight(&self) -> Result<DispatchPreflight, AdapterError> {
        dispatch_preflight(
            self.target,
            self.host,
            self.session_id,
            self.process_id,
            Some(&self.user_root),
            None,
            |_| Ok(()),
        )
    }
}

fn hours(user_root: &Path) -> u8 {
    crate::usage_tools::load_config(user_root)
        .and_then(|config| config.usage_monitor.structural_exception_hours)
        .filter(|hours| (1..=24).contains(hours))
        .unwrap_or(DEFAULT_HOURS)
}

fn max_slots(config: &InstalledUsageConfig) -> u8 {
    config.auto_view.settings.unknown_pace_slots.min(MAX_SLOTS)
}

pub(crate) fn report_label(interface_language: &str) -> &'static str {
    if interface_language == "ko" {
        REPORT_LABEL_KO
    } else {
        REPORT_LABEL_EN
    }
}

/// Why a stored record no longer covers this session, or `None` while it does.
fn ended_reason(
    record: &ExceptionRecord,
    session: &Caller<'_>,
    policy_digest: &str,
    now: u64,
) -> Option<&'static str> {
    if record.state != "active" {
        return Some("inactive");
    }
    if record.host != session.host
        || record.session_id_digest != session.digest()
        || record.process_id != session.process_id
    {
        return Some("another-session");
    }
    if now >= record.expires_at_unix_seconds {
        return Some("expired");
    }
    if record.policy_digest != policy_digest {
        return Some("policy-changed");
    }
    None
}

/// Send one `usage-monitor` route notice; the outcome is reported, never retried.
fn notify(
    config: &InstalledUsageConfig,
    event: StructuralExceptionEvent,
    record: &ExceptionRecord,
    reason: &str,
) -> &'static str {
    let (enabled, channel) = config.discord_route(DiscordCategory::UsageMonitor);
    crate::discord::notify_content(
        enabled,
        channel,
        &crate::discord::structural_exception_content(&StructuralExceptionNotice {
            event,
            project_name: &config.project_name,
            host_scope: &record.host,
            max_slots: record.max_slots,
            expires_at: record.expires_at_unix_seconds,
            reason,
            interface_language: &config.interface_language,
        }),
    )
    .as_str()
}

/// End an active record of this session for `reason` and send its notice once. A record
/// another process changed meanwhile is left to that process.
fn end(
    root: &PinnedTarget,
    path: &Path,
    stored: &Stored,
    config: &InstalledUsageConfig,
    reason: &str,
) -> Option<&'static str> {
    let Stored::Record(record, _) = stored else {
        return None;
    };
    if record.state != "active" {
        return None;
    }
    let mut ended = record.clone();
    "ended".clone_into(&mut ended.state);
    ended.ended_reason = Some(reason.to_owned());
    store(root, path, &stored.snapshot(), &ended).ok()?;
    Some(notify(
        config,
        StructuralExceptionEvent::Ended,
        &ended,
        reason,
    ))
}

fn refusal(code: &str, reason: impl std::fmt::Display) -> AdapterError {
    AdapterError::Safety(format!("{code}: {reason}"))
}

/// The steps the refusal names: ask the user, preview, then grant with the fingerprint.
pub(super) const GRANT_STEPS: &str = "only if the user explicitly allows automatic work for this session, run `hive usage exception grant --kind structural-unavailable --preview --session-id <id> --process-id <pid>`, show the user what it allows, then `grant ... --confirm <fingerprint>`; continuing, urgency or a goal text is never that permission";
const GRANT_STEPS_KO: &str = "이 세션의 자동 작업을 사용자가 분명히 허락할 때만 `hive usage exception grant --kind structural-unavailable --preview --session-id <id> --process-id <pid>` 명령을 실행하고, 허용되는 내용을 사용자에게 보여 준 뒤 `grant ... --confirm <fingerprint>` 실행하기. 계속하라는 말, 급한 상황, 목표 문구는 그 허락이 아님";

pub(super) fn grant_steps(korean: bool) -> &'static str {
    either(korean, GRANT_STEPS_KO, GRANT_STEPS)
}

/// What the automatic check does about the exception.
pub(super) enum Gate {
    /// The exception plays no part: the usual rules decide.
    Usual,
    /// Pass under the exception with this slot cap.
    Pass { max_slots: u8, label: &'static str },
}

/// The exception step of the automatic check.
pub(super) fn gate(
    request: &AutomaticRequest<'_>,
    preflight: &DispatchPreflight,
) -> Result<Gate, AdapterError> {
    let korean = super::speaks_korean(request.user_root);
    let verdict = verdict(preflight, korean);
    let Some(user_root) = request
        .user_root
        .map(Path::to_path_buf)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
    else {
        return match verdict {
            Verdict::Structural { .. } => Err(refusal(
                STRUCTURALLY_UNAVAILABLE,
                either(
                    korean,
                    "이 계정에는 잴 사용량 한도가 없고, 사용자 폴더를 찾지 못해 예외 기록도 읽을 수 없음",
                    "this account has no usage limit to measure and no exception can be read without the user root",
                ),
            )),
            _ => Ok(Gate::Usual),
        };
    };
    let session = Caller {
        target: request.target,
        host: request.host,
        session_id: request.session_id,
        process_id: request.process_id,
        user_root,
    };
    let root = PinnedTarget::open(&session.user_root)?;
    let path = record_path(&session.digest());
    let stored = load(&root, &path);
    let now = now()?;
    match verdict {
        Verdict::Measured => {
            // A measurement arrived: the usual rules apply from now on.
            if let Stored::Record(record, _) = &stored {
                if ended_reason(record, &session, preflight.policy_digest(), now).is_none() {
                    end(&root, &path, &stored, &session.config()?, "measured");
                }
            }
            Ok(Gate::Usual)
        }
        Verdict::Other { .. } => Ok(Gate::Usual),
        Verdict::Structural { basis } => {
            let config = session.config()?;
            let Stored::Record(record, _) = &stored else {
                return Err(unavailable(&basis, korean));
            };
            match ended_reason(record, &session, preflight.policy_digest(), now) {
                None => {}
                Some(reason @ ("expired" | "policy-changed")) => {
                    end(&root, &path, &stored, &config, reason);
                    return Err(unavailable(&basis, korean));
                }
                Some(_) => return Err(unavailable(&basis, korean)),
            }
            if request.kind == AutomaticKind::Slot {
                let task = sha256_digest(request.task_id.as_bytes());
                if !record.slot_tasks.contains(&task) {
                    if record.slot_tasks.len() >= usize::from(record.max_slots) {
                        return Err(refusal(
                            STRUCTURAL_EXCEPTION,
                            either(
                                korean,
                                format!(
                                    "예외로 이 세션에 허용한 자리 {}개를 모두 사용 중. 자동으로 더 시작하지 않음",
                                    record.max_slots
                                ),
                                format!(
                                    "the exception admits {} slot(s) in this session and all are taken; nothing more starts automatically",
                                    record.max_slots
                                ),
                            ),
                        ));
                    }
                    let mut updated = record.clone();
                    updated.slot_tasks.push(task);
                    // The user allowed a number of slots. An uncounted one would pass it, so this
                    // write, unlike a permit's, decides (OV170-368).
                    store(&root, &path, &stored.snapshot(), &updated).map_err(|error| {
                        match error {
                            AdapterError::Conflict(_) => error,
                            error => {
                                let (slots, error) = (record.max_slots, error.message());
                                let file = session.user_root.join(&path);
                                let file = file.display();
                                refusal(
                                    STRUCTURAL_EXCEPTION,
                                    either(
                                        korean,
                                        format!("자리 사용을 저장하지 못해 사용자가 허용한 자리 {slots}개를 셀 수 없음. 이 파일에 쓸 수 있을 때까지 자동으로 시작하지 않음: {file} (원인: {error})"),
                                        format!("the use of a slot could not be saved, so the {slots} slot(s) the user allowed cannot be counted; nothing starts automatically until this file can be written: {file} (cause: {error})"),
                                    ),
                                )
                            }
                        }
                    })?;
                }
            }
            Ok(Gate::Pass {
                max_slots: record.max_slots,
                label: report_label(&config.interface_language),
            })
        }
    }
}

fn unavailable(basis: &str, korean: bool) -> AdapterError {
    refusal(
        STRUCTURALLY_UNAVAILABLE,
        either(
            korean,
            format!("이 계정에는 잴 사용량 한도가 없어(근거: {basis}) 사용자가 이 세션에 예외를 허락하기 전에는 자동 작업을 시작하지 않음. 해결: {GRANT_STEPS_KO}"),
            format!("this account has no usage limit to measure ({basis}), so automatic work starts nothing without the user's exception for this session. Fix: {GRANT_STEPS}"),
        ),
    )
}

// ---- Command: `hive usage exception grant|revoke|status` ----

struct Arguments {
    target: PathBuf,
    host: Option<String>,
    session_id: String,
    process_id: Option<u32>,
    user_root: PathBuf,
    preview: bool,
    confirm: Option<String>,
}

fn parse(arguments: &[String], action: &str) -> Result<Arguments, AdapterError> {
    let mut preview = false;
    let mut confirm = None;
    let mut rest = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--preview" if action == "grant" && !preview => preview = true,
            "--confirm" if action == "grant" && confirm.is_none() => {
                index += 1;
                confirm = Some(
                    arguments
                        .get(index)
                        .ok_or_else(|| {
                            AdapterError::Input("missing value for --confirm".to_owned())
                        })?
                        .clone(),
                );
            }
            "--preview" | "--confirm" => {
                return Err(AdapterError::Input(format!(
                    "unknown or duplicate option: {}",
                    arguments[index]
                )))
            }
            other => rest.push(other.to_owned()),
        }
        index += 1;
    }
    if action == "grant" && preview == confirm.is_some() {
        return Err(AdapterError::Input(
            "usage exception grant requires exactly one of --preview or --confirm <fingerprint>"
                .to_owned(),
        ));
    }
    let mut allowed = vec![
        "--target",
        "--host",
        "--session-id",
        "--process-id",
        "--user-root",
    ];
    if action == "grant" {
        allowed.push("--kind");
    }
    let options = parse_key_value_options(&rest, &allowed, false)?;
    if action == "grant" && required(&options, "--kind")? != KIND {
        return Err(AdapterError::Input(format!(
            "usage exception grant requires --kind {KIND}"
        )));
    }
    let session_id = required(&options, "--session-id")?;
    if session_id.is_empty() || session_id.len() > 256 || session_id.chars().any(char::is_control) {
        return Err(AdapterError::Input(
            "--session-id must be 1 to 256 bytes without control characters".to_owned(),
        ));
    }
    let process_id = match optional(&options, "--process-id") {
        Some(raw) => Some(
            raw.parse::<u32>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| {
                    AdapterError::Input("--process-id must be a positive integer".to_owned())
                })?,
        ),
        // Revoking is the safer direction; the session alone is enough.
        None if action == "revoke" => None,
        None => {
            return Err(AdapterError::Input(
                "missing required option --process-id".to_owned(),
            ))
        }
    };
    let target = match optional(&options, "--target") {
        Some(target) => PathBuf::from(target),
        None => std::env::current_dir().map_err(|error| {
            AdapterError::Input(format!("cannot resolve the current folder: {error}"))
        })?,
    };
    let user_root = match optional(&options, "--user-root") {
        Some(root) => PathBuf::from(root),
        None => crate::user_install::resolve_user_root_path().map_err(AdapterError::Input)?,
    };
    Ok(Arguments {
        target,
        host: super::parse_optional_host(&options)?,
        session_id: session_id.to_owned(),
        process_id,
        user_root,
        preview,
        confirm,
    })
}

pub(super) fn run(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let (action, rest) = match arguments.first().map(String::as_str) {
        Some(action @ ("grant" | "revoke" | "status")) => (action, &arguments[1..]),
        Some(other) => {
            return Err(AdapterError::Input(format!(
                "unknown usage exception action: {other}; use grant, revoke or status"
            )))
        }
        None => {
            return Err(AdapterError::Input(
                "usage exception requires grant, revoke or status".to_owned(),
            ))
        }
    };
    let parsed = parse(rest, action)?;
    let pinned = PinnedTarget::open_usage(&parsed.target)?;
    let config = read_effective_config(&pinned, Some(&parsed.user_root), parsed.host.as_deref())?;
    let action_name = match action {
        "grant" => "GrantUsageException",
        "revoke" => "RevokeUsageException",
        _ => "ShowUsageException",
    };
    if !config.target_class.is_configured() {
        let mut inactive = inactive_target_result(action_name);
        let korean = super::speaks_korean(Some(&parsed.user_root));
        (inactive.message, inactive.next_action) = super::blocked_words(&inactive, korean);
        return Ok(inactive);
    }
    let host = parsed.host.clone().unwrap_or(config.primary_host.clone());
    let config = read_effective_config(&pinned, Some(&parsed.user_root), Some(&host))?;
    let session = Caller {
        target: &parsed.target,
        host: &host,
        session_id: &parsed.session_id,
        process_id: parsed.process_id.unwrap_or(0),
        user_root: parsed.user_root.clone(),
    };
    match action {
        "grant" => grant(&session, &config, &parsed),
        "revoke" => revoke(&session, &config),
        _ => status(&session, &config),
    }
}

fn fingerprint(session: &Caller<'_>, policy_digest: &str, basis: &str, hours: u8) -> String {
    sha256_digest(
        json!([
            "hive.usage-exception.v1",
            KIND,
            session.host,
            session.digest(),
            session.process_id,
            policy_digest,
            basis,
            hours,
        ])
        .to_string()
        .as_bytes(),
    )
}

fn base_data(session: &Caller<'_>, config: &InstalledUsageConfig) -> Value {
    json!({
        "kind": KIND,
        "host_scope": session.host,
        "session_id_digest": session.digest(),
        "process_id": session.process_id,
        "record": portable_relative_path(&record_path(&session.digest())),
        "report_label": report_label(&config.interface_language),
    })
}

fn result(
    action: &'static str,
    status: &'static str,
    code: &'static str,
    message: String,
    next_action: Option<String>,
    data: Value,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status,
        exit_code: if status == "blocked" { 3 } else { 0 },
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action,
        data: Some(data),
    }
}

fn not_eligible(
    action: &'static str,
    session: &Caller<'_>,
    config: &InstalledUsageConfig,
    verdict: &Verdict,
) -> ActionResult {
    let korean = session.korean();
    let reason = match verdict {
        Verdict::Measured => either(
            korean,
            "이 세션에는 사용량 측정값이 있어 보통 규칙을 적용함. 예외는 필요 없고 주지도 않음",
            "this session has a usage measurement, so the usual rules apply; no exception is needed or given",
        )
        .to_owned(),
        Verdict::Other { reason } => reason.clone(),
        Verdict::Structural { .. } => unreachable!("a structural verdict is eligible"),
    };
    let mut data = base_data(session, config);
    data["eligible"] = json!(false);
    result(
        action,
        "blocked",
        NOT_ELIGIBLE,
        reason,
        Some(
            either(
                korean,
                "예외 대신 측정값 쓰기. Claude가 답하면 Hive 플러그인이 측정값을 기록하며, `hive usage status` 명령으로 확인 가능",
                "use the measurement instead: the Hive plugin records one after a Claude response; check it with `hive usage status`",
            )
            .to_owned(),
        ),
        data,
    )
}

fn grant(
    session: &Caller<'_>,
    config: &InstalledUsageConfig,
    arguments: &Arguments,
) -> Result<ActionResult, AdapterError> {
    let preflight = session.preflight()?;
    let korean = session.korean();
    let verdict = verdict(&preflight, korean);
    let Verdict::Structural { basis } = &verdict else {
        return Ok(not_eligible(
            "GrantUsageException",
            session,
            config,
            &verdict,
        ));
    };
    let hours = hours(&session.user_root);
    let slots = max_slots(config);
    let policy_digest = preflight.policy_digest().to_owned();
    let confirm = fingerprint(session, &policy_digest, basis, hours);
    let mut data = base_data(session, config);
    data["eligible"] = json!(true);
    data["basis"] = json!(basis);
    data["hours"] = json!(hours);
    data["max_slots"] = json!(slots);
    if arguments.preview {
        data["confirm"] = json!(confirm);
        data["preview"] = json!(true);
        return Ok(result(
            "GrantUsageException",
            "success",
            STRUCTURALLY_UNAVAILABLE,
            either(
                korean,
                format!(
                    "이 계정에는 잴 사용량 한도가 없어 사용자가 허락하기 전에는 자동 작업을 거부함. 허락하면 이 세션에서 자동 작업 자리를 {hours}시간 동안 최대 {slots}개 쓸 수 있고, 모든 보고에 \"{}\" 표시",
                    report_label(&config.interface_language)
                ),
                format!(
                    "this account has no usage limit to measure; automatic work is refused until the user allows it. If allowed, this session may run up to {slots} automatic slot(s) for {hours} hour(s), and every report says \"{}\"",
                    report_label(&config.interface_language)
                ),
            ),
            Some(either(
                korean,
                format!("사용자에게 묻기. 이 세션에 대한 분명한 승낙만 인정하며, 계속하라는 말, 급한 상황, 목표 문구는 승낙이 아님. 승낙한 뒤 실행할 명령: `hive usage exception grant --kind {KIND} --session-id <id> --process-id <pid> --confirm {confirm}`"),
                format!("ask the user; only their explicit yes for this session counts (continuing, urgency or a goal text never does). Then: `hive usage exception grant --kind {KIND} --session-id <id> --process-id <pid> --confirm {confirm}`"),
            )),
            data,
        ));
    }
    if arguments.confirm.as_deref() != Some(confirm.as_str()) {
        return Err(AdapterError::Conflict(
            "the confirmation fingerprint does not match the current preview (session, policy or setting changed); preview again".to_owned(),
        ));
    }
    let root = PinnedTarget::open(&session.user_root)?;
    let path = record_path(&session.digest());
    let stored = load(&root, &path);
    let granted = now()?;
    let record = ExceptionRecord {
        schema_version: 1,
        kind: KIND.to_owned(),
        host: session.host.to_owned(),
        session_id_digest: session.digest(),
        process_id: session.process_id,
        policy_digest,
        basis: basis.clone(),
        granted_at_unix_seconds: granted,
        expires_at_unix_seconds: granted + u64::from(hours) * 3_600,
        hours,
        max_slots: slots,
        slot_tasks: Vec::new(),
        state: "active".to_owned(),
        ended_reason: None,
    };
    store(&root, &path, &stored.snapshot(), &record)?;
    data["expires_at_unix_seconds"] = json!(record.expires_at_unix_seconds);
    data["discord_notification"] = json!({
        "outcome": notify(config, StructuralExceptionEvent::Granted, &record, ""),
        "kind": "structural-exception-granted",
    });
    let mut answer = result(
        "GrantUsageException",
        "success",
        STRUCTURAL_EXCEPTION,
        either(
            korean,
            format!(
                "{}: 이 세션의 자동 작업은 {}까지 자리를 최대 {slots}개 쓸 수 있음. 취소 명령: `hive usage exception revoke`",
                report_label(&config.interface_language),
                crate::local_time::local_time(record.expires_at_unix_seconds)
            ),
            format!(
                "{}: automatic work may use up to {slots} slot(s) in this session until unix {}; revoke with `hive usage exception revoke`",
                report_label(&config.interface_language),
                record.expires_at_unix_seconds
            ),
        ),
        None,
        data,
    );
    answer.changed_paths = vec![portable_relative_path(&path)];
    Ok(answer)
}

fn revoke(
    session: &Caller<'_>,
    config: &InstalledUsageConfig,
) -> Result<ActionResult, AdapterError> {
    let root = PinnedTarget::open(&session.user_root)?;
    let path = record_path(&session.digest());
    let stored = load(&root, &path);
    let mut data = base_data(session, config);
    let revoked = match &stored {
        Stored::Record(record, _) if record.state == "active" => {
            let mut revoked = record.clone();
            "revoked".clone_into(&mut revoked.state);
            revoked.ended_reason = Some("revoked".to_owned());
            store(&root, &path, &stored.snapshot(), &revoked)?;
            data["discord_notification"] = json!({
                "outcome": notify(config, StructuralExceptionEvent::Revoked, &revoked, "revoked"),
                "kind": "structural-exception-revoked",
            });
            true
        }
        _ => false,
    };
    data["revoked"] = json!(revoked);
    let mut answer = result(
        "RevokeUsageException",
        "success",
        REVOKED,
        match (revoked, session.korean()) {
            (true, true) => "예외를 취소함. 자동 작업에 다시 보통 규칙을 적용",
            (true, false) => {
                "the exception is revoked; automatic work follows the usual rules again"
            }
            (false, true) => "이 세션에는 켜진 예외가 없어 바뀐 것 없음",
            (false, false) => "this session had no active exception; nothing changed",
        }
        .to_owned(),
        None,
        data,
    );
    if revoked {
        answer.changed_paths = vec![portable_relative_path(&path)];
    }
    Ok(answer)
}

fn status(
    session: &Caller<'_>,
    config: &InstalledUsageConfig,
) -> Result<ActionResult, AdapterError> {
    let preflight = session.preflight()?;
    let korean = session.korean();
    let verdict = verdict(&preflight, korean);
    let root = PinnedTarget::open(&session.user_root)?;
    let path = record_path(&session.digest());
    let stored = load(&root, &path);
    let now = now()?;
    let policy_digest = preflight.policy_digest().to_owned();
    let mut data = base_data(session, config);
    let current = match &stored {
        Stored::Record(record, _) => match ended_reason(record, session, &policy_digest, now) {
            None if matches!(verdict, Verdict::Measured) => {
                data["ended"] = json!(end(&root, &path, &stored, config, "measured"));
                None
            }
            None => Some(record),
            Some(reason @ ("expired" | "policy-changed")) => {
                data["ended"] = json!(end(&root, &path, &stored, config, reason));
                None
            }
            Some(_) => None,
        },
        Stored::Damaged(_) => {
            data["damaged"] = json!(true);
            None
        }
        Stored::Missing => None,
    };
    match (&verdict, current) {
        (Verdict::Structural { basis }, Some(record)) => {
            data["basis"] = json!(basis);
            data["max_slots"] = json!(record.max_slots);
            data["slots_used"] = json!(record.slot_tasks.len());
            data["expires_at_unix_seconds"] = json!(record.expires_at_unix_seconds);
            Ok(result(
                "ShowUsageException",
                "success",
                STRUCTURAL_EXCEPTION,
                either(
                    korean,
                    format!(
                        "{}: 예외로 자동 작업 자리를 {}까지 최대 {}개 허용하며 {}개를 씀",
                        report_label(&config.interface_language),
                        crate::local_time::local_time(record.expires_at_unix_seconds),
                        record.max_slots,
                        record.slot_tasks.len()
                    ),
                    format!(
                        "{}: the exception allows up to {} automatic slot(s), {} used, until unix {}",
                        report_label(&config.interface_language),
                        record.max_slots,
                        record.slot_tasks.len(),
                        record.expires_at_unix_seconds
                    ),
                ),
                None,
                data,
            ))
        }
        (Verdict::Structural { basis }, None) => {
            data["basis"] = json!(basis);
            Ok(result(
                "ShowUsageException",
                "blocked",
                STRUCTURALLY_UNAVAILABLE,
                either(
                    korean,
                    format!("이 계정에는 잴 사용량 한도가 없음(근거: {basis}). 사용자가 이 세션에 예외를 허락하기 전에는 자동 작업을 시작하지 않음"),
                    format!("this account has no usage limit to measure ({basis}); automatic work starts nothing without the user's exception for this session"),
                ),
                Some(grant_steps(korean).to_owned()),
                data,
            ))
        }
        _ => Ok(not_eligible(
            "ShowUsageException",
            session,
            config,
            &verdict,
        )),
    }
}

#[cfg(test)]
#[path = "exception_tests.rs"]
mod tests;
