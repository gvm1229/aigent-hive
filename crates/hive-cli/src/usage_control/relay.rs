//! `hive usage relay` (OV170-175, decision 35): agent-relayed Claude desktop usage.
//!
//! The Claude Code desktop app gives agents the tool `get_usage`; the desktop Code tab runs no
//! status line, so Hive cannot read the plan limits itself. The agent passes the tool's raw JSON
//! answer on standard input. Hive checks it strictly, stamps it with its own clock, keeps only
//! the fields a decision needs and binds it to one session. A relayed value has lower trust
//! than a local measurement and may only make decisions more cautious. Hive never reads the
//! app's private endpoints, cookies or credential files.

use super::{
    claude_capture_path_for, claude_runtime, optional, parse_binding, parse_key_value_options,
    publish_capture, read_claude_capture_snapshot, required, ParsedBinding, SessionBinding,
    MAX_CONTROL_BYTES,
};
use crate::bilingual::either;
use crate::run::{portable_relative_path, AdapterError, PinnedTarget};
use crate::usage;
use crate::usage_tools::reading::REFILL_POINTS;
use crate::{ActionResult, Evidence};
use hive_core::session_context::{desktop_reading, ContextReading, ContextSource};
use hive_core::sha256_digest;
use hive_core::usage_policy::relay::{
    cap_slots, check_relay_regression, relay_is_fresh, MeasurementTrust, RelayedWindowUse,
    DEFAULT_RELAYED_MAX_SLOTS, LOCAL_MAX_SLOTS, RELAY_MAX_AGE_SECONDS,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The relayed answer has a shape this Hive does not know; nothing is recorded.
pub(super) const SCHEMA_UNKNOWN: &str = "hive.usage-relay-schema-unknown";
/// The session's only measurement is relayed and no relay arrived in the last 120 seconds.
pub(crate) const RELAY_REQUIRED: &str = "hive.usage-relay-required";
pub(crate) const SESSION_MISMATCH: &str = "hive.usage-relay-session-mismatch";
const REGRESSION: &str = "hive.usage-relay-regression";
const RECORDED: &str = "hive.usage-relay-recorded";
const CURRENT: &str = "hive.usage-relay-current";
const LOCAL_MEASUREMENT: &str = "hive.usage-relay-not-needed";
const NOT_CONFIGURED: &str = "hive.usage-relay-not-configured";
const SOURCE: &str = "agent-relayed:ccd.get_usage";
const SENSOR_ID: &str = "ccd.get_usage";
/// Answer shapes of the desktop `get_usage` tool this Hive accepts, newest last. The shape is
/// fixed from a real answer (`tests/fixtures/usage-control/ccd-get-usage-max-2026-12-16.json`); a new shape needs a Hive
/// update, and until then automatic work treats the session as unmeasured.
pub(super) const KNOWN_SCHEMA_REVISIONS: &[&str] = &["ccd.get_usage/2026-12-16"];
const MAX_RELAY_BYTES: usize = 64 * 1024;
const MAX_NOTE_CHARS: usize = 500;
const FIVE_HOUR_LABEL: &str = "5-hour limit";
const WEEKLY_ALL_LABEL: &str = "Weekly \u{b7} all models";
const WEEKLY_MODEL_PREFIX: &str = "Weekly \u{b7} ";

// ---- The tool answer, as the desktop app returns it. Unknown fields are refused. ----

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetUsageAnswer {
    plan: PlanWire,
    /// The session context window. Never part of the usage record; OV170-180 keeps it per
    /// session beside the slot record for display only.
    #[serde(default)]
    context: Option<ContextWire>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PlanWire {
    status: String,
    /// Plan name such as `Max`. Checked, never stored.
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    windows: Option<Vec<WindowWire>>,
    #[serde(default)]
    extra_usage: Option<ExtraUsageWire>,
    /// Explanation for `not_applicable` and `unavailable`; kept verbatim.
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WindowWire {
    label: String,
    percent_used: f64,
    #[serde(default)]
    resets_at: Option<String>,
    #[serde(default)]
    resets_in: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtraUsageWire {
    /// Kept only in the per-tool reading, for the wrap-up reminder (OV170-258).
    enabled: bool,
    #[serde(default)]
    #[allow(dead_code)]
    currency: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ContextWire {
    session: String,
    status: String,
    #[serde(default)]
    tokens_used: Option<u64>,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    percent_used: Option<f64>,
    #[serde(default)]
    auto_compacts_at_percent: Option<f64>,
    /// Checked, never stored.
    #[serde(default)]
    #[allow(dead_code)]
    categories: Option<Vec<CategoryWire>>,
    /// Checked, never stored.
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

/// `context.session` names the relaying session itself with this value.
const CONTEXT_SELF: &str = "self";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct CategoryWire {
    name: String,
    tokens: u64,
    percent: f64,
}

// ---- What Hive stores: only the fields a decision needs. ----

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RelayRecord {
    schema_version: u32,
    schema_revision: String,
    source: String,
    trust: MeasurementTrust,
    host_scope: String,
    session_id_digest: String,
    process_id: u32,
    received_at_unix_seconds: u64,
    received_at_unix_millis: u128,
    expires_at_unix_seconds: u64,
    plan_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    windows: Vec<RelayedWindow>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct RelayedWindow {
    /// `session`, `weekly` or `model-weekly`.
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    window_minutes: u32,
    used_percent: f64,
    remaining_percent: f64,
    /// Absent while the 5-hour window has not started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resets_at_unix_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    not_started: bool,
}

impl RelayedWindow {
    fn key(&self) -> String {
        match &self.model {
            Some(model) => format!("{}:{model}", self.name),
            None => self.name.clone(),
        }
    }

    fn usage(&self) -> RelayedWindowUse {
        RelayedWindowUse {
            key: self.key(),
            used_percent: self.used_percent,
            resets_at_unix_seconds: self.resets_at_unix_seconds,
        }
    }
}

#[derive(Debug, PartialEq)]
struct Validated {
    /// `plan.extraUsage.enabled`; absent when the answer does not say.
    paid_usage_on: Option<bool>,
    plan_status: &'static str,
    note: Option<String>,
    windows: Vec<RelayedWindow>,
    /// The `context` object for OV170-180: the session it names and its reading, or why the
    /// reading was not usable. It never affects the usage record.
    context: Option<Result<(String, ContextReading), String>>,
}

/// Check one raw answer. The error is a short reason naming what is unknown.
fn validate(bytes: &[u8], now: u64) -> Result<Validated, String> {
    if bytes.len() > MAX_RELAY_BYTES {
        return Err("the answer exceeds 64 KiB".to_owned());
    }
    let value = usage::parse_strict_native_json(bytes)
        .map_err(|error| format!("the answer is not one strict JSON object ({error})"))?;
    if !value.is_object() {
        return Err("the answer is not the raw tool JSON object".to_owned());
    }
    let answer = serde_json::from_value::<GetUsageAnswer>(value)
        .map_err(|error| format!("unknown answer shape: {error}"))?;
    if let Some(plan) = &answer.plan.plan {
        bounded_text(plan, 64, "plan name")?;
    }
    let paid_usage_on = answer.plan.extra_usage.as_ref().map(|extra| extra.enabled);
    if let Some(extra) = &answer.plan.extra_usage {
        if let Some(currency) = &extra.currency {
            bounded_text(currency, 16, "extraUsage currency")?;
        }
    }
    if let Some(context) = &answer.context {
        bounded_text(&context.session, 256, "context session")?;
        if !matches!(context.status.as_str(), "ok" | "unavailable") {
            return Err(format!("unknown context status `{}`", context.status));
        }
    }
    let context = answer.context.as_ref().map(|context| {
        desktop_reading(
            &context.status,
            context.tokens_used,
            context.context_window,
            context.percent_used,
            context.auto_compacts_at_percent,
        )
        .map(|reading| (context.session.clone(), reading))
    });
    let note = answer
        .plan
        .note
        .as_deref()
        .map(|note| bounded_text(note, MAX_NOTE_CHARS, "note").map(str::to_owned))
        .transpose()?;
    let windows = answer.plan.windows.unwrap_or_default();
    let plan_status = match answer.plan.status.as_str() {
        "ok" => "ok",
        "not_applicable" => "not_applicable",
        "unavailable" => "unavailable",
        other => return Err(format!("unknown plan status `{other}`")),
    };
    if plan_status != "ok" {
        if !windows.is_empty() {
            return Err(format!("plan status `{plan_status}` carries limit windows"));
        }
        return Ok(Validated {
            paid_usage_on,
            plan_status,
            note,
            windows: Vec::new(),
            context,
        });
    }
    let mut normalized: Vec<RelayedWindow> = Vec::new();
    for window in &windows {
        let window = normalize_window(window, now)?;
        if normalized.iter().any(|seen| seen.key() == window.key()) {
            return Err(format!("limit `{}` appears twice", window.key()));
        }
        normalized.push(window);
    }
    if !normalized
        .iter()
        .any(|window| matches!(window.name.as_str(), "session" | "weekly"))
    {
        return Err("the answer has neither the 5-hour nor the weekly limit".to_owned());
    }
    Ok(Validated {
        paid_usage_on,
        plan_status,
        note,
        windows: normalized,
        context,
    })
}

fn normalize_window(window: &WindowWire, now: u64) -> Result<RelayedWindow, String> {
    let (name, model) = match window.label.as_str() {
        FIVE_HOUR_LABEL => ("session", None),
        WEEKLY_ALL_LABEL => ("weekly", None),
        label => match label.strip_prefix(WEEKLY_MODEL_PREFIX) {
            Some(model) if valid_model_name(model) => ("model-weekly", Some(model.to_owned())),
            _ => return Err(format!("unknown limit name `{}`", printable(label))),
        },
    };
    let window_minutes = if name == "session" { 300 } else { 10_080 };
    if !window.percent_used.is_finite() || !(0.0..=100.0).contains(&window.percent_used) {
        return Err(format!(
            "limit `{}` has a used percent outside 0-100",
            window.label
        ));
    }
    if let Some(resets_in) = &window.resets_in {
        bounded_text(resets_in, 32, "resetsIn")?;
    }
    let resets_at = match &window.resets_at {
        Some(raw) => {
            let resets_at = usage::parse_iso8601_z(raw)
                .map_err(|_| format!("limit `{}` has an unreadable reset time", window.label))?;
            if resets_at <= now {
                return Err(format!(
                    "limit `{}` has a reset time in the past",
                    window.label
                ));
            }
            Some(resets_at)
        }
        None if window.percent_used == 0.0 => None,
        None => {
            return Err(format!(
                "limit `{}` is in use but has no reset time",
                window.label
            ))
        }
    };
    Ok(RelayedWindow {
        name: name.to_owned(),
        model,
        window_minutes,
        used_percent: window.percent_used,
        remaining_percent: 100.0 - window.percent_used,
        not_started: resets_at.is_none(),
        resets_at_unix_seconds: resets_at,
    })
}

fn valid_model_name(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 64
        && model
            .chars()
            .all(|character| character.is_alphanumeric() || " .-_".contains(character))
}

fn bounded_text<'a>(value: &'a str, max_chars: usize, field: &str) -> Result<&'a str, String> {
    if value.chars().count() > max_chars || value.chars().any(char::is_control) {
        return Err(format!("{field} is too long or holds control characters"));
    }
    Ok(value)
}

fn printable(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(64)
        .collect()
}

// ---- Command ----

#[derive(Debug)]
struct RelayArguments {
    target: PathBuf,
    binding: ParsedBinding,
    user_root: Option<PathBuf>,
}

impl RelayArguments {
    /// Whether the answer is in Korean, the user's saved language (OV170-405).
    fn korean(&self) -> bool {
        super::speaks_korean(self.user_root.as_deref())
    }
}

pub(super) fn run(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    if arguments.first().map(String::as_str) == Some("status") {
        let parsed = parse_status(&arguments[1..])?;
        return status(&parsed, now()?.0);
    }
    let parsed = parse_relay(arguments)?;
    let mut input = Vec::new();
    io::stdin()
        .take(u64::try_from(MAX_RELAY_BYTES + 1).expect("relay limit fits u64"))
        .read_to_end(&mut input)
        .map_err(|error| AdapterError::Input(format!("cannot read relay stdin: {error}")))?;
    let (seconds, millis) = now()?;
    relay_bytes(&parsed, &input, seconds, millis)
}

fn now() -> Result<(u64, u128), AdapterError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AdapterError::Internal("system clock is before Unix epoch".to_owned()))?;
    Ok((now.as_secs(), now.as_millis()))
}

fn parse_relay(arguments: &[String]) -> Result<RelayArguments, AdapterError> {
    let flags = arguments
        .iter()
        .filter(|argument| argument.as_str() == "--stdin-json")
        .count();
    if flags != 1 {
        return Err(AdapterError::Input(
            "usage relay requires --stdin-json exactly once".to_owned(),
        ));
    }
    let rest = arguments
        .iter()
        .filter(|argument| argument.as_str() != "--stdin-json")
        .cloned()
        .collect::<Vec<_>>();
    let options = parse_key_value_options(
        &rest,
        &[
            "--host",
            "--source",
            "--session-id",
            "--process-id",
            "--target",
            "--user-root",
        ],
        false,
    )?;
    if required(&options, "--host")? != "claude" {
        return Err(AdapterError::Input(
            "usage relay requires --host claude".to_owned(),
        ));
    }
    if required(&options, "--source")? != SENSOR_ID {
        return Err(AdapterError::Input(format!(
            "usage relay requires --source {SENSOR_ID}"
        )));
    }
    target_arguments(&options)
}

fn parse_status(arguments: &[String]) -> Result<RelayArguments, AdapterError> {
    let options = parse_key_value_options(
        arguments,
        &["--session-id", "--process-id", "--target", "--user-root"],
        false,
    )?;
    target_arguments(&options)
}

fn target_arguments(options: &[(&str, &str)]) -> Result<RelayArguments, AdapterError> {
    let target = match optional(options, "--target") {
        Some(target) => PathBuf::from(target),
        None => std::env::current_dir().map_err(|error| {
            AdapterError::Input(format!("cannot resolve the current folder: {error}"))
        })?,
    };
    Ok(RelayArguments {
        target,
        binding: parse_binding(options)?,
        user_root: optional(options, "--user-root")
            .map(PathBuf::from)
            .or_else(|| crate::user_install::resolve_user_root_path().ok()),
    })
}

struct Located {
    runtime: PinnedTarget,
    binding: SessionBinding,
    relative: PathBuf,
}

fn locate(arguments: &RelayArguments) -> Result<Option<Located>, AdapterError> {
    let mut scope = None;
    let Some((inspected, runtime, global)) = claude_runtime(
        &arguments.target,
        arguments.user_root.as_deref(),
        &mut scope,
    )?
    else {
        // A folder that is not a Hive project keeps the value with the session (OV170-318).
        let user_root = arguments.user_root.as_deref();
        if !super::host_selected(user_root, "claude") {
            return Ok(None);
        }
        let binding = super::bind_session(&arguments.binding, "claude");
        let relative = relay_path_for(&binding)?;
        return Ok(
            super::session_store(user_root, &binding).map(|(runtime, binding)| Located {
                runtime,
                binding,
                relative,
            }),
        );
    };
    let binding = super::bind_runtime_session(
        &arguments.binding,
        "claude",
        &inspected,
        global,
        Some(&runtime),
    )?;
    let relative = relay_path_for(&binding)?;
    Ok(Some(Located {
        runtime,
        binding,
        relative,
    }))
}

/// Relay record of one session, next to that session's status-line capture.
fn relay_path_for(binding: &SessionBinding) -> Result<PathBuf, AdapterError> {
    let capture = claude_capture_path_for(binding)?;
    let parent = capture
        .parent()
        .ok_or_else(|| AdapterError::Internal("capture path has no folder".to_owned()))?;
    let name = capture
        .file_name()
        .ok_or_else(|| AdapterError::Internal("capture path has no name".to_owned()))?;
    Ok(parent.join("relayed").join(name))
}

fn load_record(
    runtime: &PinnedTarget,
    relative: &Path,
) -> Result<Option<RelayRecord>, AdapterError> {
    runtime
        .read_optional(relative, MAX_CONTROL_BYTES)?
        .map(|bytes| {
            serde_json::from_slice::<RelayRecord>(&bytes)
                .map_err(|_| AdapterError::Safety("existing relay record is malformed".to_owned()))
        })
        .transpose()
}

fn relay_bytes(
    arguments: &RelayArguments,
    input: &[u8],
    now: u64,
    now_millis: u128,
) -> Result<ActionResult, AdapterError> {
    let korean = arguments.korean();
    let validated = match validate(input, now) {
        Ok(validated) => validated,
        Err(reason) => return Ok(schema_unknown(&reason, korean)),
    };
    let Some(located) = locate(arguments)? else {
        return Ok(not_configured("RelayUsage", korean));
    };
    let previous = load_record(&located.runtime, &located.relative)?;
    if let Some(previous) = &previous {
        // The first relay of a session binds it; a relay from another process is refused.
        if previous.session_id_digest != located.binding.session_digest
            || previous.process_id != located.binding.process_id
        {
            return Ok(session_mismatch(&located.binding, korean));
        }
        if previous.plan_status == "ok" && validated.plan_status == "ok" {
            let before = previous
                .windows
                .iter()
                .map(RelayedWindow::usage)
                .collect::<Vec<_>>();
            let after = validated
                .windows
                .iter()
                .map(RelayedWindow::usage)
                .collect::<Vec<_>>();
            if let Err(regression) = check_relay_regression(&before, &after, now) {
                return Ok(regression_result(&located.binding, &regression, korean));
            }
        }
    }
    let record = RelayRecord {
        schema_version: 1,
        schema_revision: KNOWN_SCHEMA_REVISIONS[KNOWN_SCHEMA_REVISIONS.len() - 1].to_owned(),
        source: SOURCE.to_owned(),
        trust: MeasurementTrust::AgentRelayed,
        host_scope: "claude".to_owned(),
        session_id_digest: located.binding.session_digest.clone(),
        process_id: located.binding.process_id,
        received_at_unix_seconds: now,
        received_at_unix_millis: now_millis,
        expires_at_unix_seconds: now.saturating_add(RELAY_MAX_AGE_SECONDS),
        plan_status: validated.plan_status.to_owned(),
        note: validated.note,
        windows: validated.windows,
    };
    let desired = serde_json::to_vec(&record)
        .map_err(|error| AdapterError::Internal(format!("cannot encode relay: {error}")))?
        .into_iter()
        .chain(std::iter::once(b'\n'))
        .collect::<Vec<_>>();
    let changed = publish_capture::<RelayRecord>(
        &located.runtime,
        &located.relative,
        &desired,
        now_millis,
        |old| old.received_at_unix_millis,
    )?;
    // The same value under the session alone, so a check of another folder finds it (OV170-318).
    if let Some((store, binding)) =
        super::session_store(arguments.user_root.as_deref(), &located.binding)
    {
        if super::host_selected(arguments.user_root.as_deref(), "claude") {
            let _ = publish_capture::<RelayRecord>(
                &store,
                &relay_path_for(&binding)?,
                &desired,
                now_millis,
                |old| old.received_at_unix_millis,
            );
        }
    }
    if record.plan_status == "ok" {
        if let Some(user_root) = arguments.user_root.as_deref() {
            // OV170-234: the host hook reads only the per-tool reading of the user root. A
            // failed write leaves the hook at "unknown", which never stops work.
            let mut reading = hook_reading(&record, validated.paid_usage_on);
            if let Some(config) = crate::usage_tools::load_config(user_root) {
                reading =
                    crate::usage_tools::with_omitted_crossings(&config, user_root, &reading, now);
            }
            let _ = crate::usage_tools::reading::write(user_root, &reading, now);
        }
    }
    let mut result = recorded_result(&record, &located.relative, changed, &desired, korean);
    if let (Some(context), Some(data)) = (validated.context, result.data.as_mut()) {
        data["session_context"] = record_context(arguments, context, now);
    }
    Ok(result)
}

/// The host hook's reading of a relay: the 5-hour and all-models weekly limits in remaining
/// percent. A 5-hour limit before its start is full with no reset; per-model limits stay out.
fn hook_reading(
    record: &RelayRecord,
    paid_usage_on: Option<bool>,
) -> crate::usage_tools::reading::ToolReading {
    use crate::usage_tools::reading::{Limit, ToolReading};
    let mut reading = record.windows.iter().fold(
        ToolReading::new("claude", SOURCE, record.received_at_unix_seconds),
        |reading, window| {
            let limit = match (window.name.as_str(), &window.model) {
                ("session", None) => Limit::FiveHour,
                ("weekly", None) => Limit::Weekly,
                _ => return reading,
            };
            reading.with_limit(
                limit,
                window.remaining_percent,
                window.resets_at_unix_seconds.unwrap_or(0),
            )
        },
    );
    reading.paid_usage_on = paid_usage_on;
    reading
}

/// OV170-180: keep the answer's `context` for its session beside the slot record. Display only;
/// the usage record above is the same with or without it.
fn record_context(
    arguments: &RelayArguments,
    context: Result<(String, ContextReading), String>,
    now: u64,
) -> serde_json::Value {
    let source = ContextSource::DesktopGetUsage;
    match context {
        Ok((session, reading)) => {
            let session = if session == CONTEXT_SELF {
                arguments.binding.session_id.as_str()
            } else {
                session.as_str()
            };
            crate::session::slot_context::record(&arguments.target, source, session, reading, now)
        }
        Err(reason) => crate::session::slot_context::refused(source, &reason),
    }
}

fn recorded_result(
    record: &RelayRecord,
    relative: &Path,
    changed: bool,
    desired: &[u8],
    korean: bool,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "RelayUsage",
        status: "success",
        exit_code: 0,
        code: RECORDED,
        message: match record.plan_status.as_str() {
            "ok" => either(
                korean,
                "Claude 데스크톱 앱에서 전달받은 사용량을 이 세션의 값으로 120초 동안 기록함",
                "relayed Claude desktop usage is recorded for this session for 120 seconds",
            ),
            "not_applicable" => either(
                korean,
                "이 계정에는 요금제 한도가 없어 측정 대상 아님으로 기록함",
                "plan limits do not apply to this account; recorded as no measurement target",
            ),
            _ => either(
                korean,
                "지금 요금제 한도를 읽지 못해 일시적인 실패로 기록함",
                "plan limits could not be read now; recorded as a temporary failure",
            ),
        }
        .to_owned(),
        changed_paths: changed
            .then(|| portable_relative_path(relative))
            .into_iter()
            .collect(),
        evidence: vec![Evidence {
            kind: "report",
            locator: "claude-desktop-relay:sanitized".to_owned(),
            digest: sha256_digest(desired),
        }],
        next_action: None,
        data: Some(json!({
            "host_scope": "claude",
            "source": SOURCE,
            "trust": MeasurementTrust::AgentRelayed.as_str(),
            "schema_revision": record.schema_revision,
            "plan_status": record.plan_status,
            "measurement": match record.plan_status.as_str() {
                "ok" => "measured",
                "not_applicable" => "no-measurement-target",
                _ => "temporary-failure",
            },
            "note": record.note,
            "basis": format!("claude: ccd.get_usage relay reported plan.status={}", record.plan_status),
            "session_id_digest": record.session_id_digest,
            "process_id": record.process_id,
            "received_at_unix_seconds": record.received_at_unix_seconds,
            "expires_at_unix_seconds": record.expires_at_unix_seconds,
            "windows": record.windows.iter().map(|window| json!({
                "name": window.name,
                "model": window.model,
                "window_minutes": window.window_minutes,
                "remaining_percent": window.remaining_percent,
                "resets_at_unix_seconds": window.resets_at_unix_seconds,
                "not_started": window.not_started,
            })).collect::<Vec<_>>(),
            "raw_input_persisted": false,
        })),
    }
}

// ---- Reading for decisions ----

/// The session's fresh relayed plan measurement as a snapshot, for the Claude read path.
/// `Ok(None)` when the session has no relay record.
pub(super) fn read_snapshot(
    runtime: &PinnedTarget,
    binding: &SessionBinding,
    sampled_at: SystemTime,
) -> Result<Option<usage::NormalizedSnapshot>, usage::SensorError> {
    read_recorded(runtime, binding, sampled_at, false)
}

/// [`read_snapshot`]; `held` ignores the record's age and leaves out windows that have reset or
/// not started (OV170-240).
pub(super) fn read_recorded(
    runtime: &PinnedTarget,
    binding: &SessionBinding,
    sampled_at: SystemTime,
    held: bool,
) -> Result<Option<usage::NormalizedSnapshot>, usage::SensorError> {
    let relative = relay_path_for(binding).map_err(|_| usage::SensorError::FilesystemSafety)?;
    let Some(record) =
        load_record(runtime, &relative).map_err(|_| usage::SensorError::Malformed)?
    else {
        return Ok(None);
    };
    let now = sampled_at
        .duration_since(UNIX_EPOCH)
        .map_err(|_| usage::SensorError::ClockInvalid)?
        .as_secs();
    if record.session_id_digest != binding.session_digest || record.process_id != binding.process_id
    {
        return Err(usage::SensorError::WrongSession);
    }
    if record.schema_version != 1
        || !KNOWN_SCHEMA_REVISIONS.contains(&record.schema_revision.as_str())
    {
        return Err(usage::SensorError::UnsupportedVersion);
    }
    if !held && !relay_is_fresh(record.received_at_unix_seconds, now) {
        return Err(usage::SensorError::RelayRequired);
    }
    match record.plan_status.as_str() {
        "ok" => {}
        "not_applicable" => return Err(usage::SensorError::NotApplicable),
        _ => return Err(usage::SensorError::Unavailable),
    }
    let mut windows = Vec::new();
    let mut model_windows = Vec::new();
    for window in &record.windows {
        let name = match (window.name.as_str(), window.window_minutes) {
            ("session", 300) => "session",
            ("weekly", 10_080) => "weekly",
            // Per-model weekly limits feed the tier choice (OV170-168), never the account
            // decision.
            ("model-weekly", 10_080) => {
                model_windows.push(model_window(window, now));
                continue;
            }
            _ => return Err(usage::SensorError::WrongWindows),
        };
        if !(0.0..=100.0).contains(&window.remaining_percent) {
            return Err(usage::SensorError::Malformed);
        }
        let resets_at = match window.resets_at_unix_seconds {
            Some(resets_at) if resets_at <= now && !held => return Err(usage::SensorError::Stale),
            Some(resets_at) if resets_at > now => resets_at,
            _ if held => continue,
            // A 5-hour window that has not started is full until a full window from now.
            _ => now.saturating_add(u64::from(window.window_minutes) * 60),
        };
        windows.push(usage::NormalizedWindow {
            name,
            quota_pool: None,
            window_minutes: Some(window.window_minutes),
            remaining_percent: window.remaining_percent,
            resets_at,
            recovery_signal: None,
        });
    }
    if windows.is_empty() {
        return Err(usage::SensorError::WrongWindows);
    }
    Ok(Some(usage::NormalizedSnapshot {
        sensor_id: SENSOR_ID.to_owned(),
        sensor_version: record.schema_revision,
        provider: "claude".to_owned(),
        account_digest: binding.session_digest.clone(),
        measured_at: record.received_at_unix_seconds,
        expires_at: record.expires_at_unix_seconds,
        source_confidence: MeasurementTrust::AgentRelayed.as_str().to_owned(),
        windows,
        recovery: None,
        model_windows,
        // The desktop reply lists every per-model limit the plan has, so a model it does not
        // list has no limit of its own.
        model_windows_read: true,
    }))
}

/// One relayed `Weekly · <model>` limit as a per-model limit. A value Hive cannot use keeps
/// the limit with its reason and no windows, so it reads as unknown, never plenty.
fn model_window(window: &RelayedWindow, now: u64) -> usage::ModelWindow {
    let model = window.model.clone().unwrap_or_default();
    let mut result = usage::ModelWindow {
        limit_id: window.key(),
        limit_name: Some(format!("{WEEKLY_MODEL_PREFIX}{model}")),
        model: Some(model),
        windows: Vec::new(),
        rate_limit_reached_type: None,
        spend_control_reached: false,
        unreadable: None,
    };
    let resets_at = match window.resets_at_unix_seconds {
        _ if !(0.0..=100.0).contains(&window.remaining_percent) => Err("malformed"),
        Some(resets_at) if resets_at <= now => Err("stale"),
        Some(resets_at) => Ok(resets_at),
        // An unused limit has not started: full until a full window from now.
        None => Ok(now.saturating_add(u64::from(window.window_minutes) * 60)),
    };
    match resets_at {
        Ok(resets_at) => result.windows.push(usage::NormalizedWindow {
            name: "weekly",
            quota_pool: None,
            window_minutes: Some(window.window_minutes),
            remaining_percent: window.remaining_percent,
            resets_at,
            recovery_signal: None,
        }),
        Err(reason) => result.unreadable = Some(reason),
    }
    result
}

/// Combine the local status-line reading with the session's relay. The local reading leads;
/// a lower relayed remaining percent still applies (decision 35, test 72).
pub(super) fn combine(
    local: Result<usage::NormalizedSnapshot, usage::SensorError>,
    relayed: Result<Option<usage::NormalizedSnapshot>, usage::SensorError>,
) -> Result<usage::NormalizedSnapshot, usage::SensorError> {
    match (local, relayed) {
        (Ok(mut local), Ok(Some(relayed))) => {
            // The status line has no per-model limits; the relay's stand (OV170-168).
            local.model_windows = relayed.model_windows;
            local.model_windows_read = relayed.model_windows_read;
            let earlier = relayed.measured_at < local.measured_at;
            for window in &mut local.windows {
                if let Some(other) = relayed
                    .windows
                    .iter()
                    .find(|other| other.name == window.name)
                    // A relay from before a refill says nothing about now (OV170-329).
                    .filter(|other| {
                        !earlier
                            || window.remaining_percent - other.remaining_percent < REFILL_POINTS
                    })
                {
                    let combined = hive_core::usage_policy::relay::combine_remaining(
                        Some(window.remaining_percent),
                        Some(other.remaining_percent),
                    )
                    .expect("both readings are present");
                    window.remaining_percent = combined.remaining_percent;
                }
            }
            Ok(local)
        }
        (Ok(local), _) => Ok(local),
        // An old local reading no longer counts, so a relay stands in as if there were none
        // (OV170-245).
        (Err(local @ (usage::SensorError::Unavailable | usage::SensorError::Stale)), relayed) => {
            match relayed {
                Ok(Some(relayed)) => Ok(relayed),
                Ok(None) => Err(local),
                Err(error) => Err(error),
            }
        }
        (Err(error), _) => Err(error),
    }
}

// ---- Slot admission (the gate `hive session slot claim` calls, OV170-157/166) ----

/// Measurement that admits automatic slots for one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SlotAdmission {
    pub(crate) trust: MeasurementTrust,
    /// Ceiling of automatic slots this measurement allows before the usage decision.
    pub(crate) max_slots: u8,
}

/// Why a session cannot reserve an automatic slot now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SlotRefusal {
    /// The only measurement is relayed and older than 120 seconds, or there is none.
    RelayRequired,
    /// The relay belongs to another session or process.
    SessionMismatch,
}

/// Before every automatic slot reservation: a fresh local measurement admits up to
/// [`LOCAL_MAX_SLOTS`]; otherwise a relay received in the last 120 seconds admits up to
/// `relayed_max_slots`. Anything else is refused.
pub(crate) fn slot_admission(
    local_fresh: bool,
    relayed: &Result<Option<usage::NormalizedSnapshot>, usage::SensorError>,
    relayed_max_slots: u8,
) -> Result<SlotAdmission, SlotRefusal> {
    if local_fresh {
        return Ok(SlotAdmission {
            trust: MeasurementTrust::Local,
            max_slots: LOCAL_MAX_SLOTS,
        });
    }
    match relayed {
        Ok(Some(_)) => Ok(SlotAdmission {
            trust: MeasurementTrust::AgentRelayed,
            max_slots: cap_slots(
                LOCAL_MAX_SLOTS,
                MeasurementTrust::AgentRelayed,
                relayed_max_slots,
            ),
        }),
        Err(usage::SensorError::WrongSession) => Err(SlotRefusal::SessionMismatch),
        _ => Err(SlotRefusal::RelayRequired),
    }
}

pub(super) fn relayed_max_slots(user_root: Option<&Path>) -> u8 {
    user_root
        .and_then(crate::usage_tools::load_config)
        .and_then(|config| config.usage_monitor.relayed_max_slots)
        .unwrap_or(DEFAULT_RELAYED_MAX_SLOTS)
}

fn status(arguments: &RelayArguments, now: u64) -> Result<ActionResult, AdapterError> {
    let korean = arguments.korean();
    let Some(located) = locate(arguments)? else {
        return Ok(not_configured("CheckUsageRelay", korean));
    };
    let sampled_at = UNIX_EPOCH + std::time::Duration::from_secs(now);
    let local_fresh =
        read_claude_capture_snapshot(&located.runtime, &located.binding, sampled_at).is_ok();
    let relayed = read_snapshot(&located.runtime, &located.binding, sampled_at);
    let max = relayed_max_slots(arguments.user_root.as_deref());
    Ok(match slot_admission(local_fresh, &relayed, max) {
        Ok(admission) => ActionResult {
            schema_version: 1,
            action: "CheckUsageRelay",
            status: "success",
            exit_code: 0,
            code: if admission.trust == MeasurementTrust::Local {
                LOCAL_MEASUREMENT
            } else {
                CURRENT
            },
            message: if admission.trust == MeasurementTrust::Local {
                either(
                    korean,
                    "이 컴퓨터에서 잰 최신 사용량이 있어 전달이 필요 없음",
                    "a local usage measurement is current; no relay is needed",
                )
                .to_owned()
            } else {
                either(
                    korean,
                    format!(
                        "최근 120초 안에 전달된 값으로 자동 작업 자리를 {}개까지 쓸 수 있음",
                        admission.max_slots
                    ),
                    format!(
                        "a relay from the last 120 seconds admits up to {} automatic slots",
                        admission.max_slots
                    ),
                )
            },
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({
                "host_scope": "claude",
                "trust": admission.trust.as_str(),
                "max_slots": admission.max_slots,
                "relayed_max_slots": max,
                "session_id_digest": located.binding.session_digest,
                "process_id": located.binding.process_id,
            })),
        },
        Err(SlotRefusal::SessionMismatch) => session_mismatch(&located.binding, korean),
        Err(SlotRefusal::RelayRequired) => relay_required(&located.binding, korean),
    })
}

// ---- Results ----

/// How an agent relays a measurement, as a command that works from any folder (OV170-318). Only
/// a slot reservation (`hive session slot claim`) made without a usable measurement suggests this,
/// and only in the desktop app, which has the tool (OV170-240, OV170-329). Nothing waits for it.
pub(crate) fn relay_steps(session_id: &str, process_id: u32, user_root: Option<&Path>) -> String {
    let user_root = user_root.map_or_else(String::new, |root| {
        format!(" --user-root \"{}\"", root.display())
    });
    format!(
        "call the get_usage tool, pass its raw JSON to `hive usage relay --host claude --source ccd.get_usage --session-id {session_id} --process-id {process_id} --stdin-json{user_root}`"
    )
}

fn schema_unknown(reason: &str, korean: bool) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "RelayUsage",
        status: "unsupported",
        exit_code: 4,
        code: SCHEMA_UNKNOWN,
        message: either(
            korean,
            format!("전달된 get_usage 답이 이 Hive가 모르는 형식이라 아무것도 기록하지 않음. 원인(영문 원문): {reason}"),
            format!("the relayed get_usage answer has a shape this Hive does not know; nothing was recorded: {reason}"),
        ),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(
            either(
                korean,
                "`hive update --check`로 새 Hive가 있는지 확인하기. 그때까지 자동 작업은 이 세션을 재지 못한 것으로 다룸. 도구가 준 JSON은 요약하지 말고 그대로 전달하기",
                "check for a Hive update with `hive update --check`; until then automatic work treats this session as unmeasured. Pass the tool's raw JSON unchanged, never a summary",
            )
            .to_owned(),
        ),
        data: Some(json!({
            "known_schema_revisions": KNOWN_SCHEMA_REVISIONS,
            "recorded": false,
            "raw_input_persisted": false,
        })),
    }
}

fn session_mismatch(binding: &SessionBinding, korean: bool) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "RelayUsage",
        status: "blocked",
        exit_code: 3,
        code: SESSION_MISMATCH,
        message: either(
            korean,
            "이 세션의 전달 기록은 다른 프로세스에 묶여 있음. 다른 세션이나 보조 에이전트가 전달한 값은 다시 쓰지 않음",
            "this session's relay is bound to another process; relayed values of other sessions or subagents are never reused",
        )
        .to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(
            either(
                korean,
                "작업을 시작한 세션에서 그 세션의 번호와 프로세스 번호로 전달하기",
                "relay from the session that started the work, with its own session id and process id",
            )
            .to_owned(),
        ),
        data: Some(json!({
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "recorded": false,
        })),
    }
}

fn regression_result(
    binding: &SessionBinding,
    regression: &hive_core::usage_policy::relay::RelayRegression,
    korean: bool,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "RelayUsage",
        status: "blocked",
        exit_code: 3,
        code: REGRESSION,
        message: either(
            korean,
            format!(
                "`{}` 한도의 사용량이 초기화 전에 {}%에서 {}%로 줄어 받지 않음. 전달된 값은 판단을 더 조심스럽게만 바꿀 수 있음",
                regression.window, regression.previous_used_percent, regression.current_used_percent
            ),
            format!(
                "limit `{}` fell from {}% to {}% used before its reset; a relay may only make decisions more cautious, so it was rejected",
                regression.window, regression.previous_used_percent, regression.current_used_percent
            ),
        ),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(
            either(
                korean,
                "사용자에게 알리기. 앞서 전달된 값은 기한이 끝날 때까지 그대로 쓰임",
                "report this to the user; the previous relay stays in force until it expires",
            )
            .to_owned(),
        ),
        data: Some(json!({
            "session_id_digest": binding.session_digest,
            "window": regression.window,
            "previous_used_percent": regression.previous_used_percent,
            "relayed_used_percent": regression.current_used_percent,
            "recorded": false,
        })),
    }
}

fn relay_required(binding: &SessionBinding, korean: bool) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsageRelay",
        status: "blocked",
        exit_code: 3,
        code: RELAY_REQUIRED,
        message: either(
            korean,
            "이 세션에는 이 컴퓨터에서 잰 사용량도, 최근 120초 안에 전달된 값도 없음",
            "this session has no local usage measurement and no relay from the last 120 seconds",
        )
        .to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(
            either(
                korean,
                "지금 할 일 없음. 자동 작업은 측정값 없이 계속됨",
                "nothing to do now; automatic work goes on without a measurement",
            )
            .to_owned(),
        ),
        data: Some(json!({
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "max_slots": 0,
        })),
    }
}

fn not_configured(action: &'static str, korean: bool) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code: NOT_CONFIGURED,
        message: either(
            korean,
            "Hive 프로젝트가 아닌 폴더라 아무것도 기록하지 않음",
            "the folder is not a Hive project; nothing was recorded",
        )
        .to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"host_scope": "claude", "raw_input_persisted": false})),
    }
}

/// Record a desktop answer for `session` at `now`, as `hive usage relay` would (test helper
/// for the automatic check, OV170-172). `used` is the 5-hour and weekly used percent.
#[cfg(test)]
pub(crate) fn relay_answer_for_test(
    target: &Path,
    user_root: &Path,
    session: &str,
    process_id: u32,
    used: (u8, u8),
    now: u64,
) -> ActionResult {
    relay_answer_until_for_test(
        target,
        user_root,
        session,
        process_id,
        used,
        (now, now + 3_600),
    )
}

/// [`relay_answer_for_test`] with the time and the reset of both limits.
#[cfg(test)]
pub(crate) fn relay_answer_until_for_test(
    target: &Path,
    user_root: &Path,
    session: &str,
    process_id: u32,
    used: (u8, u8),
    (now, reset): (u64, u64),
) -> ActionResult {
    let arguments = RelayArguments {
        target: target.to_path_buf(),
        binding: ParsedBinding {
            session_id: session.to_owned(),
            process_id,
        },
        user_root: Some(user_root.to_path_buf()),
    };
    relay_bytes(
        &arguments,
        &tests::answer(used.0, used.1, reset),
        now,
        u128::from(now) * 1000,
    )
    .expect("relay result")
}

/// [`relay_answer_for_test`] with a chosen used percent of the `Weekly · Fable` limit.
#[cfg(test)]
pub(crate) fn relay_model_answer_for_test(
    target: &Path,
    user_root: &Path,
    session: &str,
    used: (u8, u8, u8),
    now: u64,
) -> ActionResult {
    relay_raw_for_test(
        target,
        user_root,
        session,
        1,
        // A worker's model: no worker runs on the tier 1 model the fixture names.
        String::from_utf8(tests::answer_with_model(
            used.0,
            used.1,
            used.2,
            now + 3_600,
        ))
        .unwrap()
        .replace("Fable", "Sonnet")
        .as_bytes(),
        now,
    )
}

/// Record a raw desktop answer for `session` at `now` (test helper for the structural
/// exception, OV170-173: `not_applicable`, `unavailable` and `ok` answers).
#[cfg(test)]
pub(super) fn relay_raw_for_test(
    target: &Path,
    user_root: &Path,
    session: &str,
    process_id: u32,
    answer: &[u8],
    now: u64,
) -> ActionResult {
    let arguments = RelayArguments {
        target: target.to_path_buf(),
        binding: ParsedBinding {
            session_id: session.to_owned(),
            process_id,
        },
        user_root: Some(user_root.to_path_buf()),
    };
    relay_bytes(&arguments, answer, now, u128::from(now) * 1000).expect("relay result")
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
