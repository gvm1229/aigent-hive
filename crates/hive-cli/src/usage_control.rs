mod antigravity;
mod auto_mode;
mod automatic;
#[cfg(test)]
pub(crate) use auto_mode::tests::{
    capture as write_test_capture, source_capture as write_test_source_capture,
    SESSION as TEST_SESSION,
};
pub(crate) use auto_mode::{reset_time, wait_reset_guidance, AutoView};
#[cfg(test)]
pub(crate) use automatic::tests::{Refused, NO_NEW_FILE};
pub(crate) use automatic::{
    authorize_automatic_dispatch, automatic_bundle, automatic_check_host, blocked_words, labelled,
    refusal_parts, spend_hook_permit, usage_view, warn_unsaved, AutomaticAuthorization,
    AutomaticKind, AutomaticRequest, UsageView, USAGE_UNKNOWN, USER_GO_AHEAD,
};
pub(crate) use exception::{STRUCTURALLY_UNAVAILABLE, STRUCTURAL_EXCEPTION};
pub(crate) use relay::relay_steps;
#[cfg(test)]
pub(crate) use relay::{
    relay_answer_for_test, relay_answer_until_for_test, relay_model_answer_for_test,
};
#[cfg(test)]
pub(crate) use tests::installed_config as test_installed_config;
mod capture_failure;
mod disabled;
mod exception;
mod held;
mod manual;
mod notices;
mod observation_warning;
mod recommend;
pub(crate) use recommend::recommend_reading;
mod relay;
pub(crate) use manual::command as manual_usage_command;
mod token_accounting;
mod unmeasured;
mod user_reading;
pub(crate) use unmeasured::{
    after_setup as unmeasured_after_setup, calling_claude_session, can_relay,
    in_claude_desktop_app, speaks_korean,
};
#[cfg(test)]
pub(crate) use unmeasured::{from_shell, ClaudeShell};

use super::{emit_action_result, ActionResult, Evidence};
use crate::run::{portable_relative_path, AdapterError, FileSnapshot, PinnedTarget};
use crate::usage;
use hive_core::sha256_digest;
use hive_core::usage_policy::relay::MAX_FUTURE_SKEW_SECONDS;
use hive_core::usage_policy::{
    evaluate_observation_only, select_checked_snapshots, CheckedWindow, UsageDecision, UsagePolicy,
    UsageUnknownReason, UsageWindow,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_CONFIG_BYTES: usize = 64 * 1024;
const MAX_CONTROL_BYTES: usize = 16 * 1024;
const MAX_CAPTURE_BYTES: usize = 1024 * 1024;
const CLAUDE_CAPTURE_MAX_AGE_SECONDS: u64 = 120;
const CONFIG_PATH: &str = ".hive/config/harness.toml";
const USER_CONFIG_PATH: &str = ".hive/config/user-setup.yml";
const USAGE_CONTROL: &str = "\
Inspect or change the installed usage monitor.

USAGE:
    hive usage show --host codex|claude|antigravity --user-root <dir> [--account-digest <sha256:...>] [--output json]
    hive usage check --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--account-digest <sha256:...>] [--user-root <dir>] [--output json]
    hive usage status --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage threshold (--target <configured-project>|--user-root <home>) --remaining-percent <0..99> [--output json]
    hive usage threshold --user-root <home> --host <codex|claude|antigravity> --window <five-hour|weekly|all> (--threshold-used-percent <1..100>|--threshold-remaining-percent <0..99>) [--confirm] [--output json]
    hive usage session --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--user-root <dir>] --action enable|disable|toggle [--confirm-session-disable] [--output json]
    hive usage capture --host claude|antigravity (--target <dir>|--target-from-stdin) --stdin-json [--user-root <dir>] [--output json]
    hive usage statusline --host claude|antigravity [--user-root <dir>]
    hive usage relay --host claude --source ccd.get_usage --session-id <id> --process-id <positive-u32> --stdin-json [--target <dir>] [--user-root <dir>] [--output json]
    hive usage relay status --session-id <id> --process-id <positive-u32> [--target <dir>] [--user-root <dir>] [--output json]
    hive usage authorize --kind <slot|retry|advisor|loop-iteration|run-resume|lane|scheduled|subagent|delegation> --task-id <id> --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage authorize consume --permit <sha256:...> --kind <kind> --task-id <id> --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage exception grant --kind structural-unavailable (--preview|--confirm <fingerprint>) --session-id <id> --process-id <positive-u32> [--target <dir>] [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage exception revoke --session-id <id> [--process-id <positive-u32>] [--target <dir>] [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage exception status --session-id <id> --process-id <positive-u32> [--target <dir>] [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage summarize-tokens --request <normalized-events.json> [--output json]
";

#[derive(Debug)]
struct StatusArguments {
    target: PathBuf,
    binding: ParsedBinding,
    user_root: Option<PathBuf>,
    host: Option<String>,
}

#[derive(Debug)]
struct CheckArguments {
    target: PathBuf,
    binding: ParsedBinding,
    account_digest: Option<String>,
    user_root: Option<PathBuf>,
    host: Option<String>,
}

#[derive(Debug)]
struct ThresholdArguments {
    target: Option<PathBuf>,
    user_root: Option<PathBuf>,
    remaining_percent: u8,
    host: Option<String>,
    window: Option<String>,
    native_direction: Option<String>,
    native_value: Option<u8>,
}

#[derive(Debug)]
struct SessionArguments {
    target: PathBuf,
    binding: ParsedBinding,
    user_root: Option<PathBuf>,
    host: Option<String>,
    action: SessionAction,
    confirm_disable: bool,
}

#[derive(Debug)]
struct CaptureArguments {
    host: String,
    target: Option<PathBuf>,
    target_from_stdin: bool,
    /// Authenticated user root for a Hive source workspace; defaults to the home directory.
    user_root: Option<PathBuf>,
}

#[derive(Clone, Debug)]
struct SessionBinding {
    host_scope: String,
    session_digest: String,
    process_id: u32,
    runtime_scope: Option<String>,
}

#[derive(Clone, Debug)]
struct ParsedBinding {
    session_id: String,
    process_id: u32,
}

// Independent persisted policy switches, not mutually exclusive execution states.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct InstalledUsageConfig {
    pub(crate) project_name: String,
    pub(crate) project_identity: String,
    pub(crate) interface_language: String,
    pub(crate) threshold: u8,
    pub(crate) global_threshold: Option<u8>,
    pub(crate) project_threshold: Option<u8>,
    pub(crate) primary_host: String,
    pub(crate) threshold_enabled: bool,
    pub(crate) codexbar_fallback_enabled: bool,
    pub(crate) policy: Option<hive_core::preferences::UsageMonitorPolicy>,
    /// The host's chosen windows with their thresholds; `None` keeps the legacy single threshold.
    pub(crate) checked_windows: Option<Vec<CheckedWindow>>,
    pub(crate) discord_notice_enabled: bool,
    /// The usage-monitor alert channel (threshold and reset notices, held-back automatic work).
    pub(crate) discord_channel_id: Option<String>,
    /// The user's saved route per Discord message category (OV170-060). Usage-monitor alerts use
    /// `discord_notice_enabled` and `discord_channel_id` instead, which also cover a project
    /// harness read without the user setup.
    pub(crate) discord_routes: crate::discord::DiscordRoutes,
    pub(crate) discord_request_privacy: String,
    pub(crate) discord_message_fields: Vec<String>,
    pub(crate) bytes: Vec<u8>,
    pub(crate) config_locator: String,
    target_class: UsageTargetClass,
    /// The user root that keeps each session's own readings, whatever folder they came from
    /// (OV170-318).
    session_store: Option<PathBuf>,
    /// The host's `auto` settings and thresholds (OV170-165).
    pub(crate) auto_view: auto_mode::AutoView,
}

pub(crate) use crate::discord::DiscordCategory;

impl InstalledUsageConfig {
    /// The Discord switch and saved channel for one message category (OV170-060): its own
    /// channel when split out, else the default. No channel means the notice reports
    /// `channel-not-configured` without any network call.
    pub(crate) fn discord_route(&self, category: DiscordCategory) -> (bool, Option<&str>) {
        match category {
            DiscordCategory::UsageMonitor => (
                self.discord_notice_enabled,
                self.discord_channel_id.as_deref(),
            ),
            other => (
                self.discord_routes.enabled,
                self.discord_routes.channel(other),
            ),
        }
    }

    fn monitor_disabled(&self) -> bool {
        self.policy
            .as_ref()
            .is_some_and(|policy| !policy.monitor_enabled)
    }

    fn preflight_disabled(&self) -> bool {
        self.policy
            .as_ref()
            .is_some_and(|policy| !policy.observation_required())
    }

    /// Whether an installed check applies while this session is not switched off.
    fn ordinary_enabled(&self) -> bool {
        self.threshold_enabled
            || self
                .policy
                .as_ref()
                .is_some_and(|policy| policy.effective_preflight().reset_enabled)
    }

    /// Whether this session's automatic work needs a measurement. A session the user switched
    /// off needs none. Without a policy, or with the older 0% choice on, a used-up limit holds
    /// automatic work even where the ordinary check is off.
    fn observation_required(&self, control: &LoadedControl) -> bool {
        !session_switched_off(control)
            && (self.ordinary_enabled()
                || self
                    .policy
                    .as_ref()
                    .is_none_or(|policy| policy.effective_preflight().zero_quota_enabled))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UsageTargetClass {
    Project,
    Source,
    /// A folder that is not a Hive project, judged by the user-wide setup (OV170-318).
    Folder,
    NonHive,
}

impl UsageTargetClass {
    const fn is_configured(self) -> bool {
        !matches!(self, Self::NonHive)
    }

    const fn uses_global_runtime(self) -> bool {
        matches!(self, Self::Source | Self::Folder)
    }
}

struct TurnObservation {
    /// No measurement the policy accepts; `cause` and `missing_windows` say why.
    unknown: bool,
    selected_window: &'static str,
    measured_at: u64,
    evidence_digest: String,
    next_action: Option<String>,
    /// Guarded windows without a usable measurement, named for the user.
    missing_windows: Vec<&'static str>,
    /// Why the measurement is unknown (`no-measurement`, `measurement-stale`, ...); empty when known.
    cause: &'static str,
    /// The measurement is absent or old rather than invalid. OV160-013 U1 (maintainer,
    /// 2026-11-21): an absent measurement warns and work continues.
    missing_measurement: bool,
    snapshots: Vec<hive_core::usage_policy::UsageSnapshot>,
    normalized: Option<usage::NormalizedSnapshot>,
}

#[derive(Default)]
struct PolicyTrace {
    normalized: Option<usage::NormalizedSnapshot>,
    policy_digest: String,
    control_digest: String,
    /// The policy that decided, for the `auto` bundle (OV170-165).
    auto: Option<auto_mode::AutoContext>,
    /// The measurement `auto` judges; kept even when the result is only a warning.
    observed: Option<usage::NormalizedSnapshot>,
}

/// One in-memory observation shared with dispatch qualification; never a stored permission cache.
pub(crate) struct DispatchPreflight {
    pub(crate) result: ActionResult,
    /// When the check began. The recheck before the start judges the measurement at this time, so
    /// one that ends between the two does not fail the call that accepted it (OV170-335).
    checked_at: i64,
    arguments: CheckArguments,
    trace: PolicyTrace,
}

impl DispatchPreflight {
    pub(crate) fn snapshot(&self) -> Option<&usage::NormalizedSnapshot> {
        self.trace.normalized.as_ref()
    }

    /// The measurement `auto` judged; present even when the result is only a warning.
    pub(crate) fn observed(&self) -> Option<&usage::NormalizedSnapshot> {
        self.trace
            .observed
            .as_ref()
            .or(self.trace.normalized.as_ref())
    }

    pub(crate) fn policy_digest(&self) -> &str {
        &self.trace.policy_digest
    }

    pub(crate) fn binding_digest(&self) -> String {
        dispatch_binding_digest(
            self.arguments.host.as_deref(),
            &self.arguments.binding,
            &self.trace,
        )
    }
}

fn dispatch_binding_digest(
    host: Option<&str>,
    binding: &ParsedBinding,
    trace: &PolicyTrace,
) -> String {
    sha256_digest(
        json!([
            "hive.dispatch-session.v2",
            host,
            sha256_digest(binding.session_id.as_bytes()),
            binding.process_id,
            trace.policy_digest,
            trace.control_digest
        ])
        .to_string()
        .as_bytes(),
    )
}

/// Revalidate persisted session authority without another sensor call or runtime mutation.
pub(crate) fn current_dispatch_binding(
    target: &PinnedTarget,
    host: &str,
    session_id: &str,
    process_id: u32,
    user_root: Option<&Path>,
) -> Result<String, AdapterError> {
    let config = read_effective_config(target, user_root, Some(host))?;
    if config.primary_host != host || process_id == 0 {
        return Err(AdapterError::OwnerBlocked(
            "the usage check is bound to another host or invalid process".to_owned(),
        ));
    }
    let parsed = ParsedBinding {
        session_id: session_id.to_owned(),
        process_id,
    };
    if config.preflight_disabled() {
        target.verify_current()?;
        return Ok(dispatch_binding_digest(
            Some(host),
            &parsed,
            &disabled::trace(&config)?,
        ));
    }
    let binding = bind_session(&parsed, host);
    let control = load_control(target, &binding)?;
    if control.state == OverrideState::Stale {
        return Err(AdapterError::OwnerBlocked(
            "usage session control is stale, disabled, or incorrectly bound".to_owned(),
        ));
    }
    target.verify_current()?;
    Ok(dispatch_binding_digest(
        Some(host),
        &parsed,
        &PolicyTrace {
            policy_digest: effective_policy_digest(&config)?,
            control_digest: runtime_digest(control.snapshot.bytes()),
            ..PolicyTrace::default()
        },
    ))
}

fn runtime_digest(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| "absent".to_owned(), sha256_digest)
}

/// Run `hive usage check` for automatic work and keep what the permit needs. Only
/// [`automatic::authorize_automatic_dispatch`] calls this; it adds the automatic rules.
#[allow(clippy::too_many_arguments)]
fn dispatch_preflight(
    target: &Path,
    host: &str,
    session: &str,
    process: u32,
    user_root: Option<&Path>,
    account: Option<&str>,
    mut validate_observation: impl FnMut(&usage::NormalizedSnapshot) -> Result<(), AdapterError>,
) -> Result<DispatchPreflight, AdapterError> {
    // A Hive project, or the Hive source repository whose permits live in the user root
    // (OV170-235); any other folder is refused here.
    let _consumer = automatic::permit_runtime(target, user_root)?;
    if process == 0
        || session.is_empty()
        || session.len() > 256
        || session.chars().any(char::is_control)
    {
        return Err(AdapterError::Input(
            "automatic dispatch requires an exact host session and positive process id".to_owned(),
        ));
    }
    let arguments = CheckArguments {
        target: target.to_path_buf(),
        binding: ParsedBinding {
            session_id: session.to_owned(),
            process_id: process,
        },
        account_digest: account.map(str::to_owned),
        user_root: user_root.map(Path::to_path_buf),
        host: Some(host.to_owned()),
    };
    let checked_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .ok_or_else(|| AdapterError::Safety("dispatch clock is invalid".to_owned()))?;
    let mut trace = PolicyTrace::default();
    let result = check_captured(&arguments, &mut trace, &mut validate_observation)?;
    Ok(DispatchPreflight {
        result,
        checked_at,
        arguments,
        trace,
    })
}

/// Reread mutable policy and session records immediately before an authorization is published.
#[allow(clippy::too_many_lines)]
fn verify_dispatch_preflight(preflight: &DispatchPreflight) -> Result<(), AdapterError> {
    if preflight.result.exit_code != 0 {
        return Err(AdapterError::Safety(
            "blocked preflight cannot authorize dispatch".to_owned(),
        ));
    }
    let args = &preflight.arguments;
    // The same target rule as the preflight: a Hive project, or the Hive source repository read
    // the way check read it (OV170-235).
    automatic::permit_runtime(&args.target, args.user_root.as_deref())?;
    let target = PinnedTarget::open_usage(&args.target)?;
    let config = read_effective_config(&target, args.user_root.as_deref(), args.host.as_deref())?;
    if effective_policy_digest(&config)? != preflight.trace.policy_digest {
        return Err(AdapterError::Conflict(
            "usage policy changed before dispatch authorization".to_owned(),
        ));
    }
    if config.preflight_disabled() {
        if !matches!(
            preflight.result.code,
            "hive.usage-disabled" | "hive.usage-preflight-disabled"
        ) {
            return Err(AdapterError::Conflict(
                "the usage check changed before dispatch authorization".to_owned(),
            ));
        }
        return target.verify_current();
    }
    let global = open_global_runtime(&config, args.user_root.as_deref())?;
    let runtime = global.as_ref().unwrap_or(&target);
    let binding = bind_runtime_session(
        &args.binding,
        &config.primary_host,
        &target,
        global.is_some(),
        Some(runtime),
    )?;
    let control = load_control(runtime, &binding)?;
    if effective_policy_digest(&config)? != preflight.trace.policy_digest
        || runtime_digest(control.snapshot.bytes()) != preflight.trace.control_digest
    {
        return Err(AdapterError::Conflict(
            "usage policy or session control changed before dispatch authorization".to_owned(),
        ));
    }
    if config.observation_required(&control) {
        if preflight.result.code == "hive.usage-observation-warning" {
            target.verify_current()?;
            return runtime.verify_current();
        }
        let snapshot = preflight.snapshot().ok_or_else(|| {
            AdapterError::Safety("evaluated dispatch lacks a fresh sensor observation".to_owned())
        })?;
        // A value measured during the check itself is a moment newer than its beginning.
        let now = preflight
            .checked_at
            .max(i64::try_from(snapshot.measured_at).unwrap_or(i64::MAX));
        let policy = UsagePolicy::new(
            &snapshot.sensor_id,
            &snapshot.sensor_version,
            &snapshot.provider,
            &snapshot.account_digest,
        );
        // The thresholds and used-up limits already gave the permit 0 slots; this recheck asks
        // only whether the check accepted a current measurement.
        let snapshots = snapshot.core_snapshots();
        let decision =
            check_observation(&policy, config.checked_windows.as_deref(), &snapshots, now);
        // A kept crossing has only the windows past a line, and the check already accepted it.
        let decision = match decision {
            UsageDecision::Unknown(UsageUnknownReason::MissingWindow { .. }) => {
                check_observation(&policy, None, &snapshots, now)
            }
            decision => decision,
        };
        if !matches!(decision, UsageDecision::Allow(_)) {
            return Err(AdapterError::Safety(
                "usage observation no longer permits dispatch".to_owned(),
            ));
        }
    }
    target.verify_current()?;
    runtime.verify_current()
}

struct RunNotificationContext {
    request_summary: Option<String>,
    progress: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct ClaudeStatusInput {
    session_id: String,
    version: String,
    #[serde(default)]
    workspace: Option<ClaudeWorkspace>,
    /// Absent before the first subscriber response; normalization then names that cause.
    #[serde(default)]
    rate_limits: ClaudeRateLimits,
    /// The session context window (OV170-180), kept beside the slot record for display only.
    /// Read loosely here so a new shape never breaks the usage capture.
    #[serde(default)]
    context_window: Option<Value>,
    /// Session totals; two of them show when `rate_limits` was measured (OV170-332). Read loosely.
    #[serde(default)]
    cost: Option<Value>,
}

#[derive(Clone, Debug, Deserialize)]
struct ClaudeWorkspace {
    #[serde(default)]
    project_dir: Option<String>,
    #[serde(default)]
    current_dir: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ClaudeRateLimits {
    #[serde(default)]
    five_hour: Option<ClaudeStatusWindow>,
    #[serde(default)]
    seven_day: Option<ClaudeStatusWindow>,
    /// Gateway spend limit (Claude Code 2.1.251 or later). `used_percentage` passes 100 once
    /// the limit is exceeded; the dollar fields and `period` are optional and not read.
    #[serde(default)]
    spend_limit: Option<ClaudeStatusWindow>,
}

/// Quota pool of the Claude gateway spend-limit window; same name as the Codex spend window.
const CLAUDE_SPEND_LIMIT_POOL: &str = "spend-limit";

#[derive(Clone, Debug, Deserialize)]
struct ClaudeStatusWindow {
    used_percentage: f64,
    resets_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ClaudeCapture {
    schema_version: u32,
    sensor_id: String,
    sensor_version: String,
    host_scope: String,
    session_id_digest: String,
    received_at_unix_seconds: u64,
    received_at_unix_millis: u128,
    /// When the values were measured: an idle session sends its last ones again. Absent in a
    /// record from before OV170-329.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    measured_at_unix_seconds: Option<u64>,
    expires_at_unix_seconds: u64,
    windows: Vec<ClaudeCaptureWindow>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ClaudeCaptureWindow {
    name: String,
    /// Absent for the spend-limit window, whose period is not a fixed length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window_minutes: Option<u32>,
    remaining_percent: f64,
    resets_at_unix_seconds: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionAction {
    Enable,
    Disable,
    Toggle,
}

/// One session's switch. Fields an older Hive wrote besides these are ignored.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct SessionControl {
    schema_version: u32,
    host_scope: String,
    session_id_digest: String,
    process_id: u32,
    threshold_enabled: bool,
    revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OverrideState {
    Absent,
    Current,
    Stale,
}

struct LoadedControl {
    relative: PathBuf,
    snapshot: FileSnapshot,
    control: Option<SessionControl>,
    state: OverrideState,
}

pub(crate) fn run_usage_control(arguments: &[String]) -> ExitCode {
    if arguments == ["check", "--help"]
        || arguments == ["status", "--help"]
        || arguments == ["show", "--help"]
        || arguments == ["threshold", "--help"]
        || arguments == ["session", "--help"]
        || arguments == ["capture", "--help"]
        || arguments == ["summarize-tokens", "--help"]
        || arguments == ["relay", "--help"]
        || arguments == ["authorize", "--help"]
        || arguments == ["exception", "--help"]
    {
        print!("{USAGE_CONTROL}");
        return ExitCode::SUCCESS;
    }
    if arguments.first().map(String::as_str) == Some("statusline") {
        return statusline(&arguments[1..]);
    }
    let (action, result) = match arguments.first().map(String::as_str) {
        Some("show") => ("ShowUsageStatus", manual::run(&arguments[1..])),
        Some("check") => (
            "CheckUsage",
            parse_check(&arguments[1..]).and_then(|parsed| check(&parsed)),
        ),
        Some("status") => (
            "ShowUsageStatus",
            parse_status(&arguments[1..]).and_then(|parsed| status(&parsed)),
        ),
        Some("threshold") => (
            "SetUsageThreshold",
            parse_threshold(&arguments[1..]).and_then(|parsed| set_threshold(&parsed)),
        ),
        Some("session") => (
            "ControlUsageSession",
            parse_session(&arguments[1..]).and_then(|parsed| control_session(&parsed)),
        ),
        Some("summarize-tokens") => ("CheckUsage", token_accounting::run(&arguments[1..])),
        Some("relay") => ("RelayUsage", relay::run(&arguments[1..])),
        Some("authorize") => ("AuthorizeAutomaticWork", automatic::run(&arguments[1..])),
        Some("exception") => ("ShowUsageException", exception::run(&arguments[1..])),
        Some("capture") => (
            "CaptureUsage",
            parse_capture(&arguments[1..]).and_then(|parsed| {
                if parsed.host == "antigravity" {
                    antigravity::capture(&parsed)
                } else {
                    capture_claude(&parsed)
                }
            }),
        ),
        Some(other) => (
            "CheckUsage",
            Err(AdapterError::Input(format!(
                "unknown usage action: {other}"
            ))),
        ),
        None => (
            "CheckUsage",
            Err(AdapterError::Input("usage requires an action".to_owned())),
        ),
    };
    let result = result.unwrap_or_else(|error| command_failure(action, &error, arguments));
    emit_action_result(&result)
}

/// The failure of one usage command. The two automatic-work commands speak the saved language
/// (OV170-385); the others keep their English text.
fn command_failure(
    action: &'static str,
    error: &AdapterError,
    arguments: &[String],
) -> ActionResult {
    let mut result = failure_result(action, error);
    if matches!(
        arguments.first().map(String::as_str),
        Some("authorize" | "exception" | "relay")
    ) {
        result.message =
            crate::bilingual::error(result.message, crate::bilingual::asks_korean(arguments));
    }
    result
}

fn parse_capture(arguments: &[String]) -> Result<CaptureArguments, AdapterError> {
    let mut target = None;
    let mut host = None;
    let mut output = None;
    let mut user_root = None;
    let mut stdin_json = false;
    let mut target_from_stdin = false;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--stdin-json" if !stdin_json => {
                stdin_json = true;
                index += 1;
            }
            "--stdin-json" => {
                return Err(AdapterError::Input(
                    "duplicate option: --stdin-json".to_owned(),
                ));
            }
            "--target-from-stdin" if !target_from_stdin => {
                target_from_stdin = true;
                index += 1;
            }
            "--target-from-stdin" => {
                return Err(AdapterError::Input(
                    "duplicate option: --target-from-stdin".to_owned(),
                ));
            }
            option @ ("--target" | "--host" | "--output" | "--user-root") => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| AdapterError::Input(format!("missing value for {option}")))?;
                let slot = match option {
                    "--target" => &mut target,
                    "--host" => &mut host,
                    "--output" => &mut output,
                    "--user-root" => &mut user_root,
                    _ => unreachable!(),
                };
                if slot.replace(value.clone()).is_some() {
                    return Err(AdapterError::Input(format!("duplicate option: {option}")));
                }
                index += 2;
            }
            option => {
                return Err(AdapterError::Input(format!("unknown option: {option}")));
            }
        }
    }
    if !matches!(host.as_deref(), Some("claude" | "antigravity")) {
        return Err(AdapterError::Input(
            "usage capture requires --host claude|antigravity".to_owned(),
        ));
    }
    if output.as_deref().is_some_and(|value| value != "json") {
        return Err(AdapterError::Input(
            "usage capture requires --output json".to_owned(),
        ));
    }
    if !stdin_json {
        return Err(AdapterError::Input(
            "usage capture requires --stdin-json".to_owned(),
        ));
    }
    if target.is_some() == target_from_stdin {
        return Err(AdapterError::Input(
            "usage capture requires exactly one of --target or --target-from-stdin".to_owned(),
        ));
    }
    Ok(CaptureArguments {
        host: host.expect("validated capture host"),
        target: target.map(PathBuf::from),
        target_from_stdin,
        user_root: user_root.map(PathBuf::from),
    })
}

fn capture_claude(arguments: &CaptureArguments) -> Result<ActionResult, AdapterError> {
    let user_root = arguments
        .user_root
        .clone()
        .or_else(|| crate::user_install::resolve_user_root_path().ok());
    let mut input = Vec::new();
    let outcome = io::stdin()
        .take(u64::try_from(MAX_CAPTURE_BYTES + 1).expect("capture limit fits u64"))
        .read_to_end(&mut input)
        .map_err(|error| AdapterError::Input(format!("cannot read status-line stdin: {error}")));
    match outcome {
        Ok(_) => capture_and_settle(arguments, user_root.as_deref(), &input),
        Err(error) => {
            capture_failure::record(user_root.as_deref(), None, &error);
            Err(error)
        }
    }
}

fn capture_and_settle(
    arguments: &CaptureArguments,
    user_root: Option<&Path>,
    input: &[u8],
) -> Result<ActionResult, AdapterError> {
    let mut scope = None;
    let outcome = capture_claude_bytes(arguments, user_root, input, &mut scope);
    // OV160-013 U3: a rejected capture is kept with its reason, never silently dropped.
    match &outcome {
        Ok(result) if result.code != "hive.usage-capture-not-configured" => {
            capture_failure::clear(user_root, scope.as_deref());
        }
        Ok(_) => {}
        Err(error) => capture_failure::record(user_root, scope.as_deref(), error),
    }
    outcome
}

/// Host status-line command (OV160-013 U4; Antigravity CLI support in 0.17.0). It records the
/// usage capture and never breaks the host display: no diagnostics, exit 0, and with
/// `--pass-through` the unchanged input goes to stdout for a chained status-line command.
fn statusline(arguments: &[String]) -> ExitCode {
    let mut pass_through = false;
    let mut user_root = None;
    let mut host: Option<&str> = None;
    let mut valid = true;
    let mut index = 0;
    while index < arguments.len() {
        match (arguments[index].as_str(), arguments.get(index + 1)) {
            ("--pass-through", _) => {
                pass_through = true;
                index += 1;
            }
            ("--host", Some(value)) if matches!(value.as_str(), "claude" | "antigravity") => {
                host = Some(value.as_str());
                index += 2;
            }
            ("--user-root", Some(root)) => {
                user_root = Some(PathBuf::from(root));
                index += 2;
            }
            _ => {
                valid = false;
                break;
            }
        }
    }
    let mut input = Vec::new();
    let read = io::stdin()
        .take(u64::try_from(MAX_CAPTURE_BYTES + 1).expect("capture limit fits u64"))
        .read_to_end(&mut input);
    if pass_through {
        let mut stdout = io::stdout().lock();
        let _ = io::Write::write_all(&mut stdout, &input);
        let _ = io::Write::flush(&mut stdout);
    }
    if let (true, Some(host), Ok(_)) = (valid, host, read) {
        let arguments = CaptureArguments {
            host: host.to_owned(),
            target: None,
            target_from_stdin: true,
            user_root,
        };
        let user_root = arguments
            .user_root
            .clone()
            .or_else(|| crate::user_install::resolve_user_root_path().ok());
        if host == "antigravity" {
            let _ = antigravity::capture_bytes(&arguments, user_root.as_deref(), &input);
        } else {
            let _ = capture_and_settle(&arguments, user_root.as_deref(), &input);
        }
    }
    ExitCode::SUCCESS
}

/// Record one status-line payload. A configured project keeps its own runtime; the Hive
/// source workspace writes to the digest-keyed runtime in the user root, where check reads.
#[allow(clippy::too_many_lines)]
fn capture_claude_bytes(
    arguments: &CaptureArguments,
    user_root: Option<&Path>,
    input: &[u8],
    scope: &mut Option<String>,
) -> Result<ActionResult, AdapterError> {
    if input.len() > MAX_CAPTURE_BYTES {
        return Err(AdapterError::Input(
            "Claude status-line JSON exceeds 1 MiB".to_owned(),
        ));
    }
    let parsed = serde_json::from_slice::<ClaudeStatusInput>(input)
        .map_err(|_| AdapterError::Input("Claude status-line JSON is malformed".to_owned()))?;
    // OV170-053 fix 3: the per-tool floors use one user-level Claude reading, from every
    // folder and surface (CLI and desktop Code tab), when Claude is a selected host.
    let mut drawn = Drawn::default();
    if let Some(user_root) = user_root.filter(|root| host_selected(Some(root), "claude")) {
        drawn.shared = crate::usage_tools::reading::read(user_root, "claude");
        if let Some(reading) = claude_tool_reading(&parsed, user_root) {
            drawn.measured_at = Some(reading.observed_at_unix_seconds);
            if !reading.limits.is_empty() {
                crate::usage_tools::record_reading_and_notify(user_root, &reading);
            }
        }
    }
    let target_path = if arguments.target_from_stdin {
        claude_workspace_target(&parsed)?
    } else {
        arguments
            .target
            .clone()
            .ok_or_else(|| AdapterError::Input("capture target is missing".to_owned()))?
    };
    let outcome = capture_claude_folder(&parsed, &drawn, &target_path, user_root, scope);
    if let Some(user_root) = user_root {
        let _ = capture_claude_session(&parsed, &drawn, user_root);
    }
    // OV170-245: a session may start in the main checkout and work in a linked worktree, or the
    // reverse, while worker slots are claimed for the main checkout. The same reading serves
    // each of these folders; the project folder answers.
    let working = parsed
        .workspace
        .as_ref()
        .filter(|_| arguments.target_from_stdin)
        .and_then(|workspace| workspace.current_dir.as_deref())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let mut recorded = vec![target_path.clone()];
    for folder in std::iter::once(target_path).chain(working) {
        for also in crate::session::slot_main_checkout(&folder)
            .into_iter()
            .chain([folder])
        {
            if !recorded.contains(&also) {
                let _ = capture_claude_folder(&parsed, &drawn, &also, user_root, &mut None);
                recorded.push(also);
            }
        }
    }
    outcome
}

/// What one status-line payload meant before its captures are stored.
#[derive(Default)]
struct Drawn {
    /// When its values were measured (OV170-332); `None` counts as its arrival.
    measured_at: Option<u64>,
    /// The user-level reading from before this payload.
    shared: Option<crate::usage_tools::reading::ToolReading>,
}

/// Keep the session's own capture in the user root, so a check of any folder finds it, also
/// when the session runs outside the folder the work is for (OV170-318).
fn capture_claude_session(
    parsed: &ClaudeStatusInput,
    drawn: &Drawn,
    user_root: &Path,
) -> Result<(), AdapterError> {
    if !host_selected(Some(user_root), "claude") {
        return Ok(());
    }
    let store = PinnedTarget::open(user_root)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AdapterError::Internal("system clock is before Unix epoch".to_owned()))?;
    let mut capture = normalize_claude_capture(parsed, now.as_secs(), now.as_millis())?;
    capture.measured_at_unix_seconds = drawn.measured_at;
    let binding = bind_session(
        &ParsedBinding {
            session_id: parsed.session_id.clone(),
            process_id: 1,
        },
        "claude",
    );
    let mut desired = serde_json::to_vec(&capture)
        .map_err(|error| AdapterError::Internal(format!("cannot encode capture: {error}")))?;
    desired.push(b'\n');
    publish_capture::<ClaudeCapture>(
        &store,
        &claude_capture_path_for(&binding)?,
        &desired,
        capture.received_at_unix_millis,
        |old| old.received_at_unix_millis,
    )?;
    Ok(())
}

/// Record one parsed status-line payload for one folder.
fn capture_claude_folder(
    parsed: &ClaudeStatusInput,
    drawn: &Drawn,
    target_path: &Path,
    user_root: Option<&Path>,
    scope: &mut Option<String>,
) -> Result<ActionResult, AdapterError> {
    let Some((inspected, runtime, global_runtime)) = claude_runtime(target_path, user_root, scope)?
    else {
        return Ok(ActionResult {
            schema_version: 1,
            action: "CaptureUsage",
            status: "success",
            exit_code: 0,
            code: "hive.usage-capture-not-configured",
            message: "the status-line folder is not a Hive project; nothing was recorded"
                .to_owned(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({"host_scope": "claude", "raw_input_persisted": false})),
        });
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AdapterError::Internal("system clock is before Unix epoch".to_owned()))?;
    // OV170-180: the context reading is recorded before the usage windows are checked, because
    // a session without plan limits still has a context window. It never changes the capture.
    let session_context = statusline_context(target_path, parsed, now.as_secs());
    let mut capture = normalize_claude_capture(parsed, now.as_secs(), now.as_millis())?;
    capture.measured_at_unix_seconds = drawn.measured_at;
    let binding = bind_runtime_session(
        &ParsedBinding {
            session_id: parsed.session_id.clone(),
            process_id: 1,
        },
        "claude",
        &inspected,
        global_runtime,
        Some(&runtime),
    )?;
    let shared = drawn.shared.as_ref();
    held::keep_omitted(&runtime, &binding, &mut capture, shared, || {
        read_effective_config(&inspected, user_root, Some("claude"))
            .ok()
            .map(|config| config.auto_view)
    });
    let relative = claude_capture_path_for(&binding)?;
    let desired = serde_json::to_vec(&capture)
        .map_err(|error| AdapterError::Internal(format!("cannot encode capture: {error}")))?
        .into_iter()
        .chain(std::iter::once(b'\n'))
        .collect::<Vec<_>>();
    let changed = publish_capture::<ClaudeCapture>(
        &runtime,
        &relative,
        &desired,
        capture.received_at_unix_millis,
        |old| old.received_at_unix_millis,
    )?;
    Ok(ActionResult {
        schema_version: 1,
        action: "CaptureUsage",
        status: "success",
        exit_code: 0,
        code: if changed {
            "hive.usage-capture-recorded"
        } else {
            "hive.usage-capture-current"
        },
        message: "sanitized Claude subscription usage capture is current".to_owned(),
        changed_paths: changed
            .then(|| portable_relative_path(&relative))
            .into_iter()
            .collect(),
        evidence: vec![Evidence {
            kind: "report",
            locator: "claude-statusline-capture:sanitized".to_owned(),
            digest: sha256_digest(&desired),
        }],
        next_action: None,
        data: Some(json!({
            "host_scope": "claude",
            "session_id_digest": capture.session_id_digest,
            "received_at_unix_seconds": capture.received_at_unix_seconds,
            "windows": capture.windows.iter().map(|window| window.name.as_str()).collect::<Vec<_>>(),
            "runtime": if global_runtime { "user-root" } else { "project" },
            "raw_input_persisted": false,
            "session_context": session_context,
        })),
    })
}

/// OV170-180: the status line's `context_window` for this session, beside the slot record.
fn statusline_context(target: &Path, input: &ClaudeStatusInput, now: u64) -> Value {
    use hive_core::session_context::{statusline_reading, ContextSource};
    let source = ContextSource::ClaudeStatusLine;
    match input.context_window.as_ref().map(statusline_reading) {
        None => json!({"recorded": false, "source": source.as_str(), "reason": "absent"}),
        Some(Ok(reading)) => {
            crate::session::slot_context::record(target, source, &input.session_id, reading, now)
        }
        Some(Err(reason)) => crate::session::slot_context::refused(source, &reason),
    }
}

/// Runtime that holds Claude usage records for `target_path`: `None` for a folder that is not a
/// Hive project. A configured project keeps its own runtime; the Hive source workspace uses the
/// digest-keyed runtime in the user root. Shared by the status line and `hive usage relay`.
fn claude_runtime(
    target_path: &Path,
    user_root: Option<&Path>,
    scope: &mut Option<String>,
) -> Result<Option<(PinnedTarget, PinnedTarget, bool)>, AdapterError> {
    let inspected = PinnedTarget::open_usage(target_path)?;
    *scope = Some(target_scope_digest(inspected.requested_path()));
    let source_workspace = inspected
        .read_optional(Path::new("hive-source.json"), 4096)?
        .is_some();
    let configured = inspected
        .read_optional(Path::new(CONFIG_PATH), MAX_CONFIG_BYTES)?
        .is_some();
    if source_workspace {
        let user_root = user_root.ok_or_else(|| {
            AdapterError::Safety(
                "Hive source usage capture requires the authenticated --user-root".to_owned(),
            )
        })?;
        let config = read_effective_config(&inspected, Some(user_root), Some("claude"))?;
        if !config.target_class.uses_global_runtime() {
            return Err(AdapterError::Safety(
                "Hive source usage capture requires the global runtime".to_owned(),
            ));
        }
        let runtime = PinnedTarget::open(user_root)?;
        Ok(Some((inspected, runtime, true)))
    } else if configured {
        let target = PinnedTarget::open(target_path)?;
        let config = read_installed_config(&target)?;
        // OV170-053 fix 5: any selected Claude host may record, not only a Claude-primary one.
        if config.primary_host != "claude" && !host_selected(user_root, "claude") {
            return Err(AdapterError::Safety(
                "Claude usage capture requires Claude as a selected host of the global Hive setup"
                    .to_owned(),
            ));
        }
        Ok(Some((inspected, target, false)))
    } else {
        // A globally wired status line also runs in ordinary folders; they have no usage controls.
        *scope = None;
        Ok(None)
    }
}

/// The per-tool Claude reading: remaining percent of each limit from `rate_limits`, with the time
/// it was measured. An idle session's status line repeats an old value (OV170-332). Without any
/// limit only that time is known.
fn claude_tool_reading(
    input: &ClaudeStatusInput,
    user_root: &Path,
) -> Option<crate::usage_tools::reading::ToolReading> {
    use crate::usage_tools::measured::{observed_at, SessionClock};
    use crate::usage_tools::reading::{Limit, ToolReading};
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let mut reading = ToolReading::new("claude", "claude-statusline", now.as_secs());
    for (limit, window) in [
        (Limit::FiveHour, input.rate_limits.five_hour.as_ref()),
        (Limit::Weekly, input.rate_limits.seven_day.as_ref()),
    ] {
        if let Some(window) = window {
            reading = reading.with_limit(limit, 100.0 - window.used_percentage, window.resets_at);
        }
    }
    let total = |name: &str| {
        let total = input.cost.as_ref()?.get(name)?.as_f64()?;
        std::time::Duration::try_from_secs_f64(total / 1000.0)
            .ok()
            .and_then(|total| u64::try_from(total.as_millis()).ok())
    };
    reading.observed_at_unix_seconds = observed_at(
        user_root,
        "claude",
        &input.session_id,
        SessionClock {
            api_ms: total("total_api_duration_ms"),
            running_ms: total("total_duration_ms"),
        },
        &reading.limits,
        u64::try_from(now.as_millis()).ok()?,
    );
    Some(reading)
}

/// Whether `host` is a selected host of the authenticated global setup in `user_root`.
pub(crate) fn host_selected(user_root: Option<&Path>, host: &str) -> bool {
    user_root
        .and_then(crate::usage_tools::load_config)
        .is_some_and(|config| {
            config
                .selected_hosts
                .iter()
                .any(|selected| selected.as_str() == host)
        })
}

fn publish_capture<T: serde::de::DeserializeOwned>(
    target: &PinnedTarget,
    relative: &Path,
    desired: &[u8],
    received_at_millis: u128,
    timestamp: fn(&T) -> u128,
) -> Result<bool, AdapterError> {
    for attempt in 0..3 {
        let snapshot = target.snapshot_bounded(relative, MAX_CONTROL_BYTES)?;
        if let Some(existing) = snapshot.bytes() {
            let existing = serde_json::from_slice::<T>(existing).map_err(|_| {
                AdapterError::Safety("existing usage capture is malformed".to_owned())
            })?;
            if timestamp(&existing) > received_at_millis {
                return Ok(false);
            }
        }
        match target.publish_runtime(relative, &snapshot, desired) {
            Ok(changed) => return Ok(changed),
            Err(AdapterError::Conflict(_)) if attempt < 2 => {}
            Err(error) => return Err(error),
        }
    }
    Err(AdapterError::Conflict(
        "usage capture changed concurrently".to_owned(),
    ))
}

fn claude_workspace_target(input: &ClaudeStatusInput) -> Result<PathBuf, AdapterError> {
    let workspace = input.workspace.as_ref().ok_or_else(|| {
        AdapterError::Unsupported(
            "Claude status-line workspace path is unavailable; configure an explicit --target wrapper"
                .to_owned(),
        )
    })?;
    let path = workspace
        .project_dir
        .as_deref()
        .or(workspace.current_dir.as_deref())
        .ok_or_else(|| {
            AdapterError::Unsupported(
                "Claude status-line workspace path is unavailable; configure an explicit --target wrapper"
                    .to_owned(),
            )
        })?;
    if path.is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
        return Err(AdapterError::Input(
            "Claude status-line workspace path is invalid".to_owned(),
        ));
    }
    let target = PathBuf::from(path);
    if !target.is_absolute() {
        return Err(AdapterError::Input(
            "Claude status-line workspace path must be absolute".to_owned(),
        ));
    }
    Ok(target)
}

fn normalize_claude_capture(
    input: &ClaudeStatusInput,
    received_at: u64,
    received_at_millis: u128,
) -> Result<ClaudeCapture, AdapterError> {
    if input.session_id.is_empty()
        || input.session_id.len() > 256
        || input.session_id.chars().any(char::is_control)
    {
        return Err(AdapterError::Input(
            "Claude status-line session_id is invalid".to_owned(),
        ));
    }
    if input.version.is_empty()
        || input.version.len() > 64
        || input.version.chars().any(char::is_control)
    {
        return Err(AdapterError::Input(
            "Claude status-line version is invalid".to_owned(),
        ));
    }
    let mut windows = Vec::new();
    if let Some(window) = input.rate_limits.five_hour.as_ref() {
        windows.push(normalize_claude_window(
            window,
            "session",
            300,
            received_at,
        )?);
    }
    if let Some(window) = input.rate_limits.seven_day.as_ref() {
        windows.push(normalize_claude_window(
            window,
            "weekly",
            10_080,
            received_at,
        )?);
    }
    if let Some(window) = input.rate_limits.spend_limit.as_ref() {
        windows.push(normalize_claude_spend_limit(window, received_at)?);
    }
    if windows.is_empty() {
        return Err(AdapterError::Unsupported(
            "Claude rate_limits are unavailable before the first subscriber response".to_owned(),
        ));
    }
    let binding = ParsedBinding {
        session_id: input.session_id.clone(),
        process_id: 1,
    };
    Ok(ClaudeCapture {
        schema_version: 1,
        sensor_id: "claude-statusline".to_owned(),
        sensor_version: input.version.clone(),
        host_scope: "claude".to_owned(),
        session_id_digest: bind_session(&binding, "claude").session_digest,
        received_at_unix_seconds: received_at,
        received_at_unix_millis: received_at_millis,
        measured_at_unix_seconds: None,
        expires_at_unix_seconds: received_at.saturating_add(CLAUDE_CAPTURE_MAX_AGE_SECONDS),
        windows,
    })
}

fn normalize_claude_window(
    window: &ClaudeStatusWindow,
    name: &str,
    window_minutes: u32,
    received_at: u64,
) -> Result<ClaudeCaptureWindow, AdapterError> {
    if !window.used_percentage.is_finite() || !(0.0..=100.0).contains(&window.used_percentage) {
        return Err(AdapterError::Input(
            "Claude rate-limit percentage is invalid".to_owned(),
        ));
    }
    if window.resets_at <= received_at {
        return Err(AdapterError::Input(
            "Claude rate-limit window is stale".to_owned(),
        ));
    }
    Ok(ClaudeCaptureWindow {
        name: name.to_owned(),
        window_minutes: Some(window_minutes),
        remaining_percent: 100.0 - window.used_percentage,
        resets_at_unix_seconds: window.resets_at,
    })
}

/// The gateway spend limit as the `provider` window. Use past 100% is exhaustion (0% left).
fn normalize_claude_spend_limit(
    window: &ClaudeStatusWindow,
    received_at: u64,
) -> Result<ClaudeCaptureWindow, AdapterError> {
    if !window.used_percentage.is_finite() || window.used_percentage < 0.0 {
        return Err(AdapterError::Input(
            "Claude spend-limit percentage is invalid".to_owned(),
        ));
    }
    if window.resets_at <= received_at {
        return Err(AdapterError::Input(
            "Claude spend-limit period is stale".to_owned(),
        ));
    }
    Ok(ClaudeCaptureWindow {
        name: "provider".to_owned(),
        window_minutes: None,
        remaining_percent: (100.0 - window.used_percentage).max(0.0),
        resets_at_unix_seconds: window.resets_at,
    })
}

/// Capture location for one binding: the source workspace runtime is keyed by its target digest.
fn claude_capture_path_for(binding: &SessionBinding) -> Result<PathBuf, AdapterError> {
    let relative = claude_capture_path(&binding.session_digest)?;
    Ok(match binding.runtime_scope.as_deref() {
        Some(scope) => Path::new(".hive/runtime/usage-readings/targets")
            .join(scope.strip_prefix("sha256:").unwrap_or(scope))
            .join("claude")
            .join(relative.file_name().expect("capture file name")),
        None => relative,
    })
}

/// One stable identity for a target folder. Trailing separators and `.` parts do not matter.
/// Disk case is used when available; bindings retain an existing as-given runtime scope.
fn target_scope_digest(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    // Windows `canonicalize` adds a verbatim prefix; drop it so the disk-case path and the
    // same as-given path share one identity.
    let text = resolved.to_string_lossy().into_owned();
    let resolved = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        resolved
    };
    let normalized = resolved.components().collect::<PathBuf>();
    sha256_digest(normalized.to_string_lossy().as_bytes())
}

fn target_scope_digest_as_given(path: &Path) -> String {
    let normalized = path.components().collect::<PathBuf>();
    sha256_digest(normalized.to_string_lossy().as_bytes())
}

fn claude_capture_path(session_digest: &str) -> Result<PathBuf, AdapterError> {
    let digest = session_digest
        .strip_prefix("sha256:")
        .ok_or_else(|| AdapterError::Internal("Claude session digest is malformed".to_owned()))?;
    Ok(PathBuf::from(format!(
        ".hive/runtime/usage-readings/claude/{digest}.json"
    )))
}

fn parse_status(arguments: &[String]) -> Result<StatusArguments, AdapterError> {
    let options = parse_key_value_options(
        arguments,
        &[
            "--target",
            "--session-id",
            "--process-id",
            "--user-root",
            "--host",
        ],
        false,
    )?;
    Ok(StatusArguments {
        target: PathBuf::from(required(&options, "--target")?),
        binding: parse_binding(&options)?,
        user_root: folder_user_root(
            Path::new(required(&options, "--target")?),
            optional(&options, "--user-root").map(PathBuf::from),
        ),
        host: parse_optional_host(&options)?,
    })
}

fn parse_check(arguments: &[String]) -> Result<CheckArguments, AdapterError> {
    let options = parse_key_value_options(
        arguments,
        &[
            "--target",
            "--session-id",
            "--process-id",
            "--account-digest",
            "--user-root",
            "--host",
        ],
        false,
    )?;
    let account_digest = optional(&options, "--account-digest").map(str::to_owned);
    if account_digest
        .as_deref()
        .is_some_and(|value| !is_sha256_digest(value))
    {
        return Err(AdapterError::Input(
            "--account-digest must be sha256 followed by 64 lowercase hex digits".to_owned(),
        ));
    }
    Ok(CheckArguments {
        target: PathBuf::from(required(&options, "--target")?),
        binding: parse_binding(&options)?,
        account_digest,
        user_root: folder_user_root(
            Path::new(required(&options, "--target")?),
            optional(&options, "--user-root").map(PathBuf::from),
        ),
        host: parse_optional_host(&options)?,
    })
}

fn parse_threshold(arguments: &[String]) -> Result<ThresholdArguments, AdapterError> {
    let options = parse_key_value_options(
        arguments,
        &[
            "--target",
            "--user-root",
            "--remaining-percent",
            "--host",
            "--window",
            "--threshold-used-percent",
            "--threshold-remaining-percent",
        ],
        true,
    )?;
    let confirm = optional(&options, "--confirm").is_some();
    if options
        .iter()
        .any(|(option, _)| matches!(*option, "--confirm-session-disable"))
    {
        return Err(AdapterError::Input(
            "usage threshold accepts only --confirm".to_owned(),
        ));
    }
    if let Some(host) = optional(&options, "--host") {
        return parse_host_threshold(&options, host, confirm);
    }
    if optional(&options, "--window").is_some()
        || optional(&options, "--threshold-used-percent").is_some()
        || optional(&options, "--threshold-remaining-percent").is_some()
        || confirm
    {
        return Err(AdapterError::Input(
            "--window, stop-percent options, and --confirm require --host".to_owned(),
        ));
    }
    let raw = required(&options, "--remaining-percent")?;
    let remaining_percent = raw
        .parse::<u8>()
        .ok()
        .filter(|value| (0..=99).contains(value) && value.to_string() == raw)
        .ok_or_else(|| {
            AdapterError::Input(
                "--remaining-percent must be an integer from 0 through 99".to_owned(),
            )
        })?;
    let target = optional(&options, "--target").map(PathBuf::from);
    let user_root = optional(&options, "--user-root").map(PathBuf::from);
    if target.is_some() == user_root.is_some() {
        return Err(AdapterError::Input(
            "usage threshold requires exactly one of --target or --user-root".to_owned(),
        ));
    }
    Ok(ThresholdArguments {
        target,
        user_root,
        remaining_percent,
        host: None,
        window: None,
        native_direction: None,
        native_value: None,
    })
}

fn parse_host_threshold(
    options: &[(&str, &str)],
    host: &str,
    confirm: bool,
) -> Result<ThresholdArguments, AdapterError> {
    let sensor = hive_core::preferences::HOST_USAGE_SENSORS
        .iter()
        .find(|sensor| sensor.host == host)
        .ok_or_else(|| {
            AdapterError::Input("--host must be codex, claude, or antigravity".to_owned())
        })?;
    let user_root = optional(options, "--user-root")
        .map(PathBuf::from)
        .ok_or_else(|| AdapterError::Input("host thresholds require --user-root".to_owned()))?;
    if optional(options, "--target").is_some() || optional(options, "--remaining-percent").is_some()
    {
        return Err(AdapterError::Input(
            "host thresholds cannot be combined with --target or --remaining-percent".to_owned(),
        ));
    }
    let window = required(options, "--window")?;
    if !matches!(window, "five-hour" | "weekly" | "all")
        || (window != "all" && !sensor.windows.contains(&window))
    {
        return Err(AdapterError::Input(format!(
            "--window must be one of: {}",
            sensor.windows.join(", ")
        )));
    }
    let used = optional(options, "--threshold-used-percent");
    let remaining = optional(options, "--threshold-remaining-percent");
    if used.is_some() == remaining.is_some() {
        return Err(AdapterError::Input(
            "provide exactly one of --threshold-used-percent or --threshold-remaining-percent"
                .to_owned(),
        ));
    }
    let (direction, value) = if let Some(raw) = used {
        let value = parse_percent(raw, 1, 100, "--threshold-used-percent")?;
        if value < 50 && !confirm {
            return Err(AdapterError::Input(
                "--threshold-used-percent below 50 requires --confirm".to_owned(),
            ));
        }
        ("used", value)
    } else {
        (
            "remaining",
            parse_percent(
                remaining.unwrap_or_default(),
                0,
                99,
                "--threshold-remaining-percent",
            )?,
        )
    };
    let host_direction = match sensor.direction {
        hive_core::preferences::UsageDirection::Used => "used",
        hive_core::preferences::UsageDirection::Remaining => "remaining",
    };
    if direction != host_direction {
        return Err(AdapterError::Input(format!(
            "{host} sensor input uses --stop-{host_direction}-percent"
        )));
    }
    let remaining_percent = if direction == "used" {
        100 - value
    } else {
        value
    };
    Ok(ThresholdArguments {
        target: None,
        user_root: Some(user_root),
        remaining_percent,
        host: Some(host.to_owned()),
        window: Some(window.to_owned()),
        native_direction: Some(direction.to_owned()),
        native_value: Some(value),
    })
}

fn parse_percent(raw: &str, min: u8, max: u8, option: &str) -> Result<u8, AdapterError> {
    raw.parse::<u8>()
        .ok()
        .filter(|value| (min..=max).contains(value) && value.to_string() == raw)
        .ok_or_else(|| {
            AdapterError::Input(format!(
                "{option} must be an integer from {min} through {max}"
            ))
        })
}

pub(super) fn native_usage_direction(host: &str) -> &'static str {
    match hive_core::preferences::HOST_USAGE_SENSORS
        .iter()
        .find(|sensor| sensor.host == host)
        .map(|sensor| sensor.direction)
    {
        Some(hive_core::preferences::UsageDirection::Used) => "used",
        _ => "remaining",
    }
}

fn native_usage_value(host: &str, remaining: u8) -> u8 {
    if native_usage_direction(host) == "used" {
        100 - remaining
    } else {
        remaining
    }
}

fn parse_optional_host(options: &[(&str, &str)]) -> Result<Option<String>, AdapterError> {
    let Some(host) = optional(options, "--host") else {
        return Ok(None);
    };
    if !matches!(host, "codex" | "claude" | "antigravity") {
        return Err(AdapterError::Input(
            "--host must be codex, claude, or antigravity".to_owned(),
        ));
    }
    Ok(Some(host.to_owned()))
}

fn parse_session(arguments: &[String]) -> Result<SessionArguments, AdapterError> {
    let options = parse_key_value_options(
        arguments,
        &[
            "--target",
            "--session-id",
            "--process-id",
            "--user-root",
            "--host",
            "--action",
        ],
        true,
    )?;
    let action = match required(&options, "--action")? {
        "enable" => SessionAction::Enable,
        "disable" => SessionAction::Disable,
        "toggle" => SessionAction::Toggle,
        _ => {
            return Err(AdapterError::Input(
                "--action must be enable, disable, or toggle".to_owned(),
            ));
        }
    };
    let confirm_disable = options
        .iter()
        .any(|(option, _)| *option == "--confirm-session-disable");
    if action == SessionAction::Disable && !confirm_disable {
        return Err(AdapterError::Input(
            "disabling the current-session usage monitor requires --confirm-session-disable"
                .to_owned(),
        ));
    }
    Ok(SessionArguments {
        target: PathBuf::from(required(&options, "--target")?),
        binding: parse_binding(&options)?,
        user_root: folder_user_root(
            Path::new(required(&options, "--target")?),
            optional(&options, "--user-root").map(PathBuf::from),
        ),
        host: parse_optional_host(&options)?,
        action,
        confirm_disable,
    })
}

fn parse_key_value_options<'a>(
    arguments: &'a [String],
    allowed: &[&str],
    allow_confirmation: bool,
) -> Result<Vec<(&'a str, &'a str)>, AdapterError> {
    let mut options = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        if matches!(option, "--confirm" | "--confirm-session-disable") {
            if !allow_confirmation {
                return Err(AdapterError::Input(format!("unknown option: {option}")));
            }
            if options.iter().any(|(existing, _)| *existing == option) {
                return Err(AdapterError::Input(format!("duplicate option: {option}")));
            }
            options.push((option, "true"));
            index += 1;
            continue;
        }
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| AdapterError::Input(format!("missing value for {option}")))?;
        if option == "--output" {
            if value != "json" {
                return Err(AdapterError::Input(
                    "usage control commands require --output json".to_owned(),
                ));
            }
        } else if !allowed.contains(&option) {
            return Err(AdapterError::Input(format!("unknown option: {option}")));
        }
        if options.iter().any(|(existing, _)| *existing == option) {
            return Err(AdapterError::Input(format!("duplicate option: {option}")));
        }
        options.push((option, value.as_str()));
        index += 2;
    }
    if optional(&options, "--output").is_some_and(|value| value != "json") {
        return Err(AdapterError::Input(
            "usage control commands require --output json".to_owned(),
        ));
    }
    Ok(options)
}

fn parse_binding(options: &[(&str, &str)]) -> Result<ParsedBinding, AdapterError> {
    let session_id = required(options, "--session-id")?;
    if session_id.is_empty() || session_id.len() > 256 || session_id.chars().any(char::is_control) {
        return Err(AdapterError::Input(
            "--session-id must contain 1 through 256 non-control characters".to_owned(),
        ));
    }
    let raw_process_id = required(options, "--process-id")?;
    let process_id = raw_process_id
        .parse::<u32>()
        .ok()
        .filter(|value| *value > 0 && value.to_string() == raw_process_id)
        .ok_or_else(|| {
            AdapterError::Input("--process-id must be a positive decimal u32".to_owned())
        })?;
    Ok(ParsedBinding {
        session_id: session_id.to_owned(),
        process_id,
    })
}

fn bind_session(parsed: &ParsedBinding, primary_host: &str) -> SessionBinding {
    let mut scoped = Vec::with_capacity(primary_host.len() + parsed.session_id.len() + 1);
    scoped.extend_from_slice(primary_host.as_bytes());
    scoped.push(0);
    scoped.extend_from_slice(parsed.session_id.as_bytes());
    SessionBinding {
        host_scope: primary_host.to_owned(),
        session_digest: sha256_digest(&scoped),
        process_id: parsed.process_id,
        runtime_scope: None,
    }
}

fn bind_runtime_session(
    parsed: &ParsedBinding,
    primary_host: &str,
    target: &PinnedTarget,
    global_runtime: bool,
    runtime: Option<&PinnedTarget>,
) -> Result<SessionBinding, AdapterError> {
    let mut binding = bind_session(parsed, primary_host);
    if global_runtime {
        binding.runtime_scope = Some(target_scope_digest(target.requested_path()));
        let legacy_scope = target_scope_digest_as_given(target.requested_path());
        if binding.runtime_scope.as_deref() != Some(legacy_scope.as_str()) {
            if let Some(runtime) = runtime {
                let mut legacy = binding.clone();
                legacy.runtime_scope = Some(legacy_scope);
                let control_exists = runtime
                    .read_optional(&control_path(&legacy), MAX_CONTROL_BYTES)?
                    .is_some();
                let capture_exists = runtime
                    .read_optional(&claude_capture_path_for(&legacy)?, MAX_CAPTURE_BYTES)?
                    .is_some();
                if control_exists || capture_exists {
                    binding.runtime_scope = legacy.runtime_scope;
                }
            }
        }
    }
    Ok(binding)
}

fn required<'a>(options: &[(&'a str, &'a str)], name: &str) -> Result<&'a str, AdapterError> {
    optional(options, name)
        .ok_or_else(|| AdapterError::Input(format!("missing required option {name}")))
}

fn optional<'a>(options: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    options
        .iter()
        .find_map(|(option, value)| (*option == name).then_some(*value))
}

#[allow(clippy::too_many_lines)]
fn status(arguments: &StatusArguments) -> Result<ActionResult, AdapterError> {
    let target = PinnedTarget::open_usage(&arguments.target)?;
    let config = read_effective_config(
        &target,
        arguments.user_root.as_deref(),
        arguments.host.as_deref(),
    )?;
    if !config.target_class.is_configured() {
        return Ok(inactive_target_result("ShowUsageStatus"));
    }
    if config.preflight_disabled() {
        let binding = bind_runtime_session(
            &arguments.binding,
            &config.primary_host,
            &target,
            config.target_class.uses_global_runtime(),
            None,
        )?;
        target.verify_current()?;
        return Ok(disabled::result("ShowUsageStatus", &binding, &config));
    }
    let global_runtime = open_global_runtime(&config, arguments.user_root.as_deref())?;
    let runtime = global_runtime.as_ref().unwrap_or(&target);
    let binding = bind_runtime_session(
        &arguments.binding,
        &config.primary_host,
        &target,
        global_runtime.is_some(),
        Some(runtime),
    )?;
    let loaded = load_control(runtime, &binding)?;
    let mut result = ActionResult {
        schema_version: 1,
        action: "ShowUsageStatus",
        status: "success",
        exit_code: 0,
        code: "hive.usage-status",
        message: "installed usage monitor status is available".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "file",
            locator: config.config_locator.clone(),
            digest: sha256_digest(&config.bytes),
        }],
        next_action: None,
        data: Some(json!({
            "threshold_remaining_percent": config.threshold,
            "native_direction": native_usage_direction(&config.primary_host),
            "native_threshold": native_usage_value(&config.primary_host, config.threshold),
            "global_threshold_remaining_percent": config.global_threshold,
            "project_threshold_remaining_percent": config.project_threshold,
            "checked_windows": config.checked_windows.as_deref().map(checked_windows_json),
            "host_scope": binding.host_scope,
            "threshold_enabled": effective_enabled(&loaded, config.threshold_enabled),
            "policy_schema_version": if config.policy.is_some() {2} else {1},
            "policy_evaluated": true,
            "monitor_enabled": !config.monitor_disabled(),
            "observation_required": config.observation_required(&loaded),
            "session_override": override_name(loaded.state),
            "policy_digest": effective_policy_digest(&config)?,
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "claude_capture_failure": (config.primary_host == "claude")
                .then(|| capture_failure::read(
                    arguments.user_root.as_deref(),
                    &target_scope_digest(target.requested_path()),
                ))
                .flatten()
                .map(|failure| failure.to_json()),
        })),
    };
    // OV170-165: `status` answers what automatic work may start from the current measurement.
    // Reading it changes nothing; the measurement passes the same checks as check (the
    // sensor's freshness, then the policy's windows and expiry), so a reading check
    // would reject never opens a slot here.
    let observation = observe_usage(runtime, &config, &binding, None);
    let context = auto_mode::AutoContext::of(&config);
    if observation.unknown {
        if let Some(data) = result.data.as_mut() {
            data["observation_cause"] = json!(observation.cause);
            data["missing_windows"] = json!(observation.missing_windows);
            let (class, basis) =
                auto_mode::measurement_basis(observation.cause, &config.primary_host);
            data["measurement_class"] = json!(class);
            data["basis"] = json!(basis);
        }
    }
    auto_mode::attach(
        &mut result,
        &context,
        observation
            .normalized
            .as_ref()
            .filter(|_| !observation.unknown),
        crate::usage_tools::now(),
    );
    unmeasured::open_slots(
        arguments.user_root.as_deref(),
        &arguments.binding.session_id,
        &context.view,
        &mut result,
    );
    Ok(result)
}

fn check(arguments: &CheckArguments) -> Result<ActionResult, AdapterError> {
    let mut result = check_captured(arguments, &mut PolicyTrace::default(), &mut |_| Ok(()))?;
    if result.code == "hive.usage-disabled" {
        return Ok(result);
    }
    unmeasured::first_use(arguments.user_root.as_deref(), &mut result);
    Ok(result)
}

/// Check usage, then report what automatic work may start (OV170-165). The check itself never
/// refuses for a measured value or a missing one; the automatic paths read the report.
fn check_captured(
    arguments: &CheckArguments,
    trace: &mut PolicyTrace,
    validate_observation: &mut impl FnMut(&usage::NormalizedSnapshot) -> Result<(), AdapterError>,
) -> Result<ActionResult, AdapterError> {
    let mut result = check_captured_inner(arguments, trace, validate_observation)?;
    if let Some(context) = trace.auto.take() {
        auto_mode::attach(
            &mut result,
            &context,
            trace.observed.as_ref(),
            crate::usage_tools::now(),
        );
        unmeasured::open_slots(
            arguments.user_root.as_deref(),
            &arguments.binding.session_id,
            &context.view,
            &mut result,
        );
        trace.auto = Some(context);
    }
    Ok(result)
}

#[allow(clippy::too_many_lines)]
fn check_captured_inner(
    arguments: &CheckArguments,
    trace: &mut PolicyTrace,
    validate_observation: &mut impl FnMut(&usage::NormalizedSnapshot) -> Result<(), AdapterError>,
) -> Result<ActionResult, AdapterError> {
    let target = PinnedTarget::open_usage(&arguments.target)?;
    let mut config = read_effective_config(
        &target,
        arguments.user_root.as_deref(),
        arguments.host.as_deref(),
    )?;
    if !config.target_class.is_configured() {
        return Ok(inactive_target_result("CheckUsage"));
    }
    if config.preflight_disabled() {
        let binding = bind_runtime_session(
            &arguments.binding,
            &config.primary_host,
            &target,
            config.target_class.uses_global_runtime(),
            None,
        )?;
        *trace = disabled::trace(&config)?;
        target.verify_current()?;
        return Ok(disabled::result("CheckUsage", &binding, &config));
    }
    let global_runtime = open_global_runtime(&config, arguments.user_root.as_deref())?;
    let runtime = global_runtime.as_ref().unwrap_or(&target);
    let binding = bind_runtime_session(
        &arguments.binding,
        &config.primary_host,
        &target,
        global_runtime.is_some(),
        Some(runtime),
    )?;
    let mut policy_digest = effective_policy_digest(&config)?;
    let loaded = load_control(runtime, &binding)?;
    trace.policy_digest.clone_from(&policy_digest);
    trace.control_digest = runtime_digest(loaded.snapshot.bytes());
    if !config.observation_required(&loaded) {
        return Ok(ActionResult {
            schema_version: 1,
            action: "CheckUsage",
            status: "success",
            exit_code: 0,
            code: "hive.usage-session-bypassed",
            message: "usage monitor is explicitly disabled for this session binding".to_owned(),
            changed_paths: Vec::new(),
            evidence: vec![Evidence {
                kind: "file",
                locator: config.config_locator.clone(),
                digest: sha256_digest(&config.bytes),
            }],
            next_action: None,
            data: Some(json!({
                "threshold_enabled": false,
                "policy_evaluated": true,
                "policy_schema_version": if config.policy.is_some() {2} else {1},
                "monitor_enabled": true,
                "evaluated": false,
                "observation_required": false,
                "host_scope": binding.host_scope,
                "session_id_digest": binding.session_digest,
                "process_id": binding.process_id,
                "threshold_remaining_percent": config.threshold,
                "native_direction": native_usage_direction(&config.primary_host),
                "native_threshold": native_usage_value(&config.primary_host, config.threshold),
                "global_threshold_remaining_percent": config.global_threshold,
                "project_threshold_remaining_percent": config.project_threshold,
                "scope": "automatic-dispatch-preflight",
                "authorizes_dispatch": false,
            })),
        });
    }

    let mut attempts = 0_u8;
    let observation = loop {
        attempts += 1;
        let observation = observe_usage(
            runtime,
            &config,
            &binding,
            arguments.account_digest.as_deref(),
        );
        let refreshed = read_effective_config(
            &target,
            arguments.user_root.as_deref(),
            arguments.host.as_deref(),
        )?;
        let refreshed_digest = effective_policy_digest(&refreshed)?;
        if refreshed.preflight_disabled() {
            *trace = disabled::trace(&refreshed)?;
            target.verify_current()?;
            return Ok(disabled::result("CheckUsage", &binding, &refreshed));
        }
        if refreshed_digest == policy_digest {
            trace.auto = Some(auto_mode::AutoContext::of(&config));
            // Only a measurement the policy accepted may answer for `auto`; a rejected one
            // (missing window, expired at the boundary) is no measurement at all.
            trace.observed = observation
                .normalized
                .clone()
                .filter(|_| !observation.unknown);
            break observation;
        }
        if attempts == 3 {
            return Ok(policy_changed_result(&binding, &refreshed));
        }
        config = refreshed;
        policy_digest = refreshed_digest;
    };
    trace.normalized.clone_from(&trace.observed);
    if let Some(snapshot) = &trace.normalized {
        validate_observation(snapshot)?;
    }
    trace.policy_digest.clone_from(&policy_digest);
    let refreshed_control = load_control(runtime, &binding)?;
    if runtime_digest(refreshed_control.snapshot.bytes()) != trace.control_digest {
        return Ok(policy_changed_result(&binding, &config));
    }
    if observation.unknown {
        let mut result = observation_warning::result(&config, &binding, &observation, trace);
        let failure = (config.primary_host == "claude")
            .then(|| {
                capture_failure::read(
                    arguments.user_root.as_deref(),
                    &target_scope_digest(target.requested_path()),
                )
            })
            .flatten();
        let shown = notices::claim_failure(
            arguments.user_root.as_deref(),
            runtime,
            &config,
            arguments.account_digest.as_deref(),
        );
        // The result names the cause and the fix. A failed measurement is never sent to Discord
        // (maintainer, 2026-12-23, OV170-251).
        observation_warning::describe(&mut result, &config, &observation, failure.as_ref(), shown);
        return Ok(result);
    }
    notices::recover_failure(
        arguments.user_root.as_deref(),
        runtime,
        &config,
        arguments.account_digest.as_deref(),
        observation
            .normalized
            .as_ref()
            .map(|snapshot| snapshot.account_digest.as_str()),
    );
    let quota_notices = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .map_or_else(Vec::new, |now| {
            notices::observe_quota(
                arguments.user_root.as_deref(),
                runtime,
                &config,
                &observation.snapshots,
                now,
            )
        });
    let mut result = allowed_result(&binding, &config, &observation);
    if let Some(data) = result
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        data.insert("notices".to_owned(), json!(quota_notices));
        data.insert(
            "threshold_enabled".to_owned(),
            json!(effective_enabled(&loaded, config.threshold_enabled)),
        );
        data.insert("policy_digest".to_owned(), json!(policy_digest));
        insert_model_windows(data, observation.normalized.as_ref());
    }
    Ok(result)
}

fn open_global_runtime(
    config: &InstalledUsageConfig,
    user_root: Option<&Path>,
) -> Result<Option<PinnedTarget>, AdapterError> {
    if !config.target_class.uses_global_runtime() {
        return Ok(None);
    }
    let user_root = user_root.ok_or_else(|| {
        AdapterError::Safety("global usage runtime requires --user-root".to_owned())
    })?;
    PinnedTarget::open(user_root).map(Some)
}

fn inactive_target_result(action: &'static str) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code: "hive.usage-not-configured",
        message: "usage monitor is inactive because the target is not a Hive project".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "threshold_enabled": false,
            "target_class": "non-hive",
            "threshold_remaining_percent": null,
            "runtime_state_created": false,
            "authorizes_dispatch": false,
        })),
    }
}

/// Extract only display-safe, canonical run metadata. The caller may select a run, but never
/// inject text into an outbound alert: Hive reads the run's own bounded PLAN.md instead.
fn read_run_notification_context(
    target: &PinnedTarget,
    run_id: &str,
) -> Result<RunNotificationContext, AdapterError> {
    let plan_path = crate::run::run_path(run_id, "PLAN.md")?;
    let bytes = target
        .read_optional(&plan_path, MAX_CONFIG_BYTES)?
        .ok_or_else(|| {
            AdapterError::Safety("selected run does not have a canonical PLAN.md".to_owned())
        })?;
    let plan = std::str::from_utf8(&bytes)
        .map_err(|_| AdapterError::Safety("canonical run PLAN.md must be UTF-8".to_owned()))?;
    let request_summary = plan
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .chars()
                .filter(|character| !character.is_control())
                .take(160)
                .collect::<String>()
        })
        .filter(|value| !value.is_empty());
    let completed = plan
        .lines()
        .filter(|line| line.contains("[x]") || line.contains("[X]"))
        .count();
    let total = completed + plan.lines().filter(|line| line.contains("[ ]")).count();
    let progress = (total > 0).then(|| format!("{completed}/{total}"));
    Ok(RunNotificationContext {
        request_summary,
        progress,
    })
}

/// Tell Discord once that Hive did not resume `run_id`, because a measured limit holds automatic
/// work back. A failed measurement is never announced (OV170-251).
fn notify_held_run(
    target: &Path,
    user_root: Option<&Path>,
    host: &str,
    run_id: &str,
    preflight: &DispatchPreflight,
) -> Result<(), AdapterError> {
    let Some(snapshot) = preflight.observed() else {
        return Ok(());
    };
    let block = preflight
        .result
        .data
        .as_ref()
        .map_or(&Value::Null, |data| &data["auto"]["block"]);
    let Some(window) = block["window"].as_str() else {
        return Ok(());
    };
    let target = PinnedTarget::open_usage(target)?;
    let config = read_effective_config(&target, user_root, Some(host))?;
    let context = read_run_notification_context(&target, run_id)?;
    let evidence_digest = snapshot.evidence_digest();
    let (enabled, channel) = config.discord_route(DiscordCategory::UsageMonitor);
    crate::discord::notify_held_run(
        enabled,
        channel,
        &crate::discord::HeldRunNotification {
            project_name: &config.project_name,
            host_scope: host,
            selected_window: window,
            // A used-up limit carries no number of its own.
            remaining_percent: Some(block["remaining_percent"].as_f64().unwrap_or(0.0)),
            measured_at: snapshot.measured_at,
            evidence_digest: &evidence_digest,
            run_id,
            request_summary: context.request_summary.as_deref(),
            progress: context.progress.as_deref(),
            request_privacy: &config.discord_request_privacy,
            interface_language: &config.interface_language,
            message_fields: &config.discord_message_fields,
        },
    );
    Ok(())
}

fn observe_usage(
    target: &PinnedTarget,
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    account_digest: Option<&str>,
) -> TurnObservation {
    let sampled_at = SystemTime::now();
    let sampled_at_unix = sampled_at
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok());
    let snapshot = read_usage_snapshot(target, config, binding, account_digest, sampled_at);
    let (snapshot, held) = match snapshot {
        Ok(snapshot) => (
            Ok(user_reading::newest(config, snapshot, sampled_at)),
            false,
        ),
        Err(error) => stand_in(target, config, binding, error, sampled_at),
    };
    let Ok(snapshot) = snapshot else {
        let error = snapshot.expect_err("the failed sensor result was matched");
        let missing_windows = missing_window_labels(config, None);
        let next_action = match error {
            usage::SensorError::FallbackRequired(host) => {
                Some(usage::fallback_install_next_action(host))
            }
            _ => Some(missing_measurement_next_action(config, &missing_windows)),
        };
        let cause = sensor_cause(&error);
        return TurnObservation {
            unknown: true,
            selected_window: "unknown",
            measured_at: sampled_at_unix
                .and_then(|value| u64::try_from(value).ok())
                .unwrap_or(0),
            evidence_digest: sha256_digest(
                format!("usage-sensor-error:{}:{error}", config.primary_host).as_bytes(),
            ),
            next_action,
            missing_windows,
            cause,
            missing_measurement: cause != "measurement-invalid",
            snapshots: Vec::new(),
            normalized: None,
        };
    };
    let core_snapshots = snapshot.core_snapshots();
    let policy = UsagePolicy::new(
        &snapshot.sensor_id,
        &snapshot.sensor_version,
        &snapshot.provider,
        &snapshot.account_digest,
    );
    let decision = sampled_at_unix.map(|now| {
        let decision = check_observation(
            &policy,
            config.checked_windows.as_deref(),
            &core_snapshots,
            now,
        );
        // A held reading has only the windows past a line; it answers for them alone.
        if held
            && matches!(
                decision,
                UsageDecision::Unknown(UsageUnknownReason::MissingWindow { .. })
            )
        {
            return check_observation(&policy, None, &core_snapshots, now);
        }
        decision
    });
    let (unknown, missing) = match decision {
        Some(UsageDecision::Unknown(UsageUnknownReason::MissingWindow { window })) => {
            (true, Some(window))
        }
        Some(UsageDecision::Unknown(_)) | None => (true, None),
        Some(_) => (false, None),
    };
    let missing_windows = missing.map_or_else(Vec::new, |window| {
        missing_window_labels(config, Some(window))
    });
    let cause = match (unknown, missing) {
        (true, Some(_)) => "window-missing",
        (true, None) => "measurement-invalid",
        (false, _) => "",
    };
    TurnObservation {
        unknown,
        selected_window: snapshot.selected_window_label(),
        measured_at: snapshot.measured_at,
        evidence_digest: snapshot.evidence_digest(),
        next_action: (!missing_windows.is_empty())
            .then(|| missing_measurement_next_action(config, &missing_windows)),
        missing_windows,
        cause,
        missing_measurement: cause == "window-missing",
        // A held reading is no fresh value for the notices.
        snapshots: if held {
            held::as_expired(core_snapshots)
        } else {
            core_snapshots
        },
        normalized: Some(snapshot),
    }
}

/// What answers for a session without a current value of its own: the user's newest reading from
/// any screen (OV170-329), or a value of this session past the user's line, which stays valid
/// until its reset (OV170-240) and is marked `true`. The newer one wins.
fn stand_in(
    target: &PinnedTarget,
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    error: usage::SensorError,
    sampled_at: SystemTime,
) -> (Result<usage::NormalizedSnapshot, usage::SensorError>, bool) {
    let shared = user_reading::current(config, binding, &error, sampled_at);
    let kept = held::crossing(target, config, binding, &error, sampled_at);
    match (shared, kept) {
        (Some(shared), Some(kept)) if kept.measured_at > shared.measured_at => (Ok(kept), true),
        (Some(shared), _) => (Ok(shared), false),
        (None, Some(kept)) => (Ok(kept), true),
        (None, None) => (Err(error), false),
    }
}

/// Why a sensor gave no measurement, as reported in `observation_cause`.
fn sensor_cause(error: &usage::SensorError) -> &'static str {
    match error {
        usage::SensorError::NotApplicable => "no-measurement-target",
        usage::SensorError::Unavailable => "no-measurement",
        usage::SensorError::Stale => "measurement-stale",
        usage::SensorError::RelayRequired => "relay-required",
        usage::SensorError::FallbackRequired(_) => "fallback-required",
        usage::SensorError::Unsupported
        | usage::SensorError::Timeout
        | usage::SensorError::Failed => "sensor-unavailable",
        _ => "measurement-invalid",
    }
}

/// Windows to name when a measurement is missing: the stated one, every checked window, or
/// the host's default quota window(s) for a legacy policy.
fn missing_window_labels(
    config: &InstalledUsageConfig,
    window: Option<UsageWindow>,
) -> Vec<&'static str> {
    match (window, config.checked_windows.as_deref()) {
        (Some(window), _) => vec![window_label(window)],
        (None, Some(checked)) => checked
            .iter()
            .map(|entry| window_label(entry.window()))
            .collect(),
        (None, None) if config.primary_host == "antigravity" => vec!["provider"],
        (None, None) => vec!["session", "weekly"],
    }
}

/// Resolution paths for a checked window without a measurement. No path is taken automatically.
fn missing_measurement_next_action(config: &InstalledUsageConfig, windows: &[&str]) -> String {
    let host = config.primary_host.as_str();
    if config.interface_language == "ko" {
        return missing_measurement_next_action_ko(host, windows);
    }
    let capture = match host {
        "claude" => "the Hive plugin records usage by itself in the terminal (Claude Code 2.1.287 or later) and the desktop app (2.1.286 or later); update an older terminal with `claude update` (the desktop app updates itself). The first measurement arrives after the next Claude response. Only for an older version, or where plugin code is blocked, connect the status line instead: `hive setup --scope user --section usage --claude-statusline preview`",
        "codex" => "make the Codex native usage reading available (`hive usage probe-native --host codex`)",
        "antigravity" => "connect the Antigravity CLI status line with `hive setup --scope user --section usage --antigravity-statusline preview`, then apply it with the shown approval digest; the first measurement arrives after the next Antigravity CLI response (Antigravity IDE desktop sessions do not run CLI statusLine callbacks)",
        _ => "enable the host usage capture for this session",
    };
    if host == "antigravity" {
        return format!(
            "no measurement for checked usage window(s): {}. Work continues with a warning. To measure usage: {capture}",
            windows.join(", ")
        );
    }
    format!(
        "no measurement for checked usage window(s): {}. Work continues with a warning. To measure usage: {capture}; or review consented fallback `hive usage fallback-install --host {host} --dry-run --output json`",
        windows.join(", ")
    )
}

/// The same next step in Korean: `authorize` hands it on (OV170-385).
fn missing_measurement_next_action_ko(host: &str, windows: &[&str]) -> String {
    let capture = match host {
        "claude" => "Hive 플러그인이 터미널(Claude Code 2.1.287 이상)과 데스크톱 앱(2.1.286 이상)에서 스스로 사용량을 기록함. 오래된 터미널판은 `claude update`로 업데이트하기(데스크톱 앱은 스스로 업데이트). 첫 측정값은 Claude가 다음에 답한 뒤 도착. 버전이 낮거나 플러그인 코드가 막힌 곳에서만 상태 줄 연결하기: `hive setup --scope user --section usage --claude-statusline preview`",
        "codex" => "Codex가 사용량을 직접 알려 줄 수 있는지 확인하기(`hive usage probe-native --host codex`)",
        "antigravity" => "`hive setup --scope user --section usage --antigravity-statusline preview` 명령으로 Antigravity CLI 상태 줄 연결을 미리 본 뒤, 화면에 나온 승인 지문으로 적용하기. 첫 측정값은 Antigravity CLI가 다음에 답한 뒤 도착(Antigravity IDE 데스크톱 세션은 CLI 상태 줄을 실행하지 않음)",
        _ => "이 세션에서 AI 도구의 사용량 기록 켜기",
    };
    let windows = windows
        .iter()
        .map(|window| crate::discord::window_display(window, true))
        .collect::<Vec<_>>()
        .join(", ");
    let fallback = if host == "antigravity" {
        String::new()
    } else {
        format!(". 동의가 필요한 다른 측정 방법 살펴보기: `hive usage fallback-install --host {host} --dry-run --output json`")
    };
    format!("확인할 사용량 한도의 측정값 없음: {windows}. 경고만 하고 작업은 계속. 사용량을 재는 방법: {capture}{fallback}")
}

/// Whether the measurement of the checked windows is current and complete; `None` checks every
/// window. No threshold is applied here.
fn check_observation(
    policy: &UsagePolicy,
    checked: Option<&[CheckedWindow]>,
    snapshots: &[hive_core::usage_policy::UsageSnapshot],
    now: i64,
) -> UsageDecision {
    let Some(checked) = checked else {
        return evaluate_observation_only(policy, snapshots, now);
    };
    match select_checked_snapshots(checked, snapshots) {
        Ok(selected) => evaluate_observation_only(policy, &selected, now),
        Err(reason) => UsageDecision::Unknown(reason),
    }
}

fn read_usage_snapshot(
    target: &PinnedTarget,
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    account_digest: Option<&str>,
    sampled_at: SystemTime,
) -> Result<usage::NormalizedSnapshot, usage::SensorError> {
    match config.primary_host.as_str() {
        "codex" if config.codexbar_fallback_enabled => match account_digest {
            Some(account_digest) => usage::check_preferred_with_runners(
                &usage::SystemCommandRunner,
                &usage::SystemCommandRunner,
                account_digest,
                sampled_at,
            ),
            None => usage::check_preferred_unique_with_runners(
                &usage::SystemCommandRunner,
                &usage::SystemCommandRunner,
                sampled_at,
            ),
        },
        "codex" => usage::read_codex_native_with_account_recovery(
            &usage::SystemCommandRunner,
            account_digest,
            sampled_at,
        ),
        // OV170-175: an agent relay of the desktop `get_usage` tool fills in for an absent
        // status line and may only lower a local reading.
        "claude" => native_then_consented_fallback(
            usage::UsageHost::Claude,
            relay::combine(
                session_capture(target, config.session_store.as_deref(), binding, sampled_at),
                session_relay(target, config.session_store.as_deref(), binding, sampled_at),
            ),
            config.codexbar_fallback_enabled,
            || match account_digest {
                Some(account_digest) => usage::check_codexbar_provider_with_runner(
                    &usage::SystemCommandRunner,
                    usage::UsageHost::Claude,
                    account_digest,
                    sampled_at,
                ),
                None => usage::check_codexbar_provider_unique_with_runner(
                    &usage::SystemCommandRunner,
                    usage::UsageHost::Claude,
                    sampled_at,
                ),
            },
        ),
        // Only Antigravity's own statusLine callback counts. No third-party reader such as
        // CodexBar accesses Antigravity (Google's Antigravity terms).
        "antigravity" => antigravity::read(target, binding, account_digest, sampled_at),
        _ => Err(usage::SensorError::WrongProvider),
    }
}

fn read_claude_capture_snapshot(
    target: &PinnedTarget,
    binding: &SessionBinding,
    sampled_at: SystemTime,
) -> Result<usage::NormalizedSnapshot, usage::SensorError> {
    read_claude_capture(target, binding, sampled_at, false)
}

#[cfg(test)]
thread_local! {
    /// The signed-in user's root on this test thread.
    static TEST_USER_ROOT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_default_user_root(root: Option<PathBuf>) {
    TEST_USER_ROOT.set(root);
}

/// The signed-in user's root, for a command that named none. Unit tests never read the real one.
fn default_user_root() -> Option<PathBuf> {
    #[cfg(test)]
    return TEST_USER_ROOT.with_borrow(Clone::clone);
    #[cfg(not(test))]
    crate::user_install::resolve_user_root_path().ok()
}

/// The user root of a command: the named one, or the signed-in user's. Only the user-wide setup
/// judges a folder that is not a Hive project (OV170-318) and names every selected host of a
/// project (OV170-329). A project on a computer without that setup keeps its own settings.
pub(crate) fn folder_user_root(target: &Path, named: Option<PathBuf>) -> Option<PathBuf> {
    named.or_else(|| {
        let project = target.join(CONFIG_PATH).is_file();
        default_user_root()
            .filter(|root| !project || crate::usage_tools::load_config(root).is_some())
    })
}

/// Where the user root keeps one Claude session's own readings, whatever folder sent them
/// (OV170-318). `None` when the user root cannot be opened.
fn session_store(
    user_root: Option<&Path>,
    binding: &SessionBinding,
) -> Option<(PinnedTarget, SessionBinding)> {
    let user_root = user_root
        .map(Path::to_path_buf)
        .or_else(default_user_root)?;
    let store = PinnedTarget::open(&user_root).ok()?;
    let mut binding = binding.clone();
    binding.runtime_scope = None;
    Some((store, binding))
}

/// The session's current capture: the target's, or the one another folder of this session sent.
fn session_capture(
    target: &PinnedTarget,
    user_root: Option<&Path>,
    binding: &SessionBinding,
    sampled_at: SystemTime,
) -> Result<usage::NormalizedSnapshot, usage::SensorError> {
    match read_claude_capture_snapshot(target, binding, sampled_at) {
        Err(error @ (usage::SensorError::Unavailable | usage::SensorError::Stale)) => {
            session_store(user_root, binding)
                .and_then(|(store, binding)| {
                    read_claude_capture_snapshot(&store, &binding, sampled_at).ok()
                })
                .ok_or(error)
        }
        answer => answer,
    }
}

/// [`session_capture`] for the relay.
fn session_relay(
    target: &PinnedTarget,
    user_root: Option<&Path>,
    binding: &SessionBinding,
    sampled_at: SystemTime,
) -> Result<Option<usage::NormalizedSnapshot>, usage::SensorError> {
    let own = relay::read_snapshot(target, binding, sampled_at);
    if !matches!(own, Ok(None) | Err(usage::SensorError::RelayRequired)) {
        return own;
    }
    match session_store(user_root, binding) {
        Some((store, binding)) => match relay::read_snapshot(&store, &binding, sampled_at) {
            // Nothing to use there; the target's own answer says what is missing.
            Ok(None) | Err(usage::SensorError::WrongSession) => own,
            answer => answer,
        },
        None => own,
    }
}

/// The session's own capture. `held` ignores its age and leaves out windows that have reset.
fn read_claude_capture(
    target: &PinnedTarget,
    binding: &SessionBinding,
    sampled_at: SystemTime,
    held: bool,
) -> Result<usage::NormalizedSnapshot, usage::SensorError> {
    let relative =
        claude_capture_path_for(binding).map_err(|_| usage::SensorError::FilesystemSafety)?;
    let bytes = target
        .read_optional(&relative, MAX_CONTROL_BYTES)
        .map_err(|error| match error {
            AdapterError::Input(_) => usage::SensorError::OutputTooLarge,
            _ => usage::SensorError::FilesystemSafety,
        })?
        .ok_or(usage::SensorError::Unavailable)?;
    let capture = serde_json::from_value::<ClaudeCapture>(usage::parse_strict_native_json(&bytes)?)
        .map_err(|_| usage::SensorError::Malformed)?;
    let now = sampled_at
        .duration_since(UNIX_EPOCH)
        .map_err(|_| usage::SensorError::ClockInvalid)?
        .as_secs();
    if capture.schema_version != 1 {
        return Err(usage::SensorError::UnsupportedVersion);
    }
    if capture.sensor_id != "claude-statusline" || capture.host_scope != "claude" {
        return Err(usage::SensorError::WrongProvider);
    }
    if capture.session_id_digest != binding.session_digest {
        return Err(usage::SensorError::WrongSession);
    }
    if capture.received_at_unix_millis / 1_000 != u128::from(capture.received_at_unix_seconds) {
        return Err(usage::SensorError::AmbiguousData);
    }
    if capture.received_at_unix_seconds > now.saturating_add(MAX_FUTURE_SKEW_SECONDS)
        || capture.expires_at_unix_seconds
            != capture
                .received_at_unix_seconds
                .saturating_add(CLAUDE_CAPTURE_MAX_AGE_SECONDS)
        || (!held && now > capture.expires_at_unix_seconds)
    {
        return Err(usage::SensorError::Stale);
    }
    let mut session = None;
    let mut weekly = None;
    let mut spend = None;
    for window in &capture.windows {
        if !window.remaining_percent.is_finite()
            || !(0.0..=100.0).contains(&window.remaining_percent)
        {
            return Err(usage::SensorError::Malformed);
        }
        if window.resets_at_unix_seconds <= now {
            if held {
                continue;
            }
            return Err(usage::SensorError::Stale);
        }
        let normalized = usage::NormalizedWindow {
            name: match (window.name.as_str(), window.window_minutes) {
                ("session", Some(300)) => "session",
                ("weekly", Some(10_080)) => "weekly",
                ("provider", None) => "provider",
                _ => return Err(usage::SensorError::WrongWindows),
            },
            quota_pool: (window.name == "provider").then_some(CLAUDE_SPEND_LIMIT_POOL),
            window_minutes: window.window_minutes,
            remaining_percent: window.remaining_percent,
            resets_at: window.resets_at_unix_seconds,
            recovery_signal: None,
        };
        match normalized.name {
            "session" if session.is_none() => session = Some(normalized),
            "weekly" if weekly.is_none() => weekly = Some(normalized),
            "provider" if spend.is_none() => spend = Some(normalized),
            _ => return Err(usage::SensorError::WrongWindows),
        }
    }
    let windows = session
        .into_iter()
        .chain(weekly)
        .chain(spend)
        .collect::<Vec<_>>();
    if windows.is_empty() {
        return Err(usage::SensorError::WrongWindows);
    }
    Ok(usage::NormalizedSnapshot {
        sensor_id: capture.sensor_id,
        sensor_version: capture.sensor_version,
        provider: "claude".to_owned(),
        account_digest: binding.session_digest.clone(),
        measured_at: capture
            .measured_at_unix_seconds
            .unwrap_or(capture.received_at_unix_seconds)
            .min(capture.received_at_unix_seconds),
        expires_at: capture.expires_at_unix_seconds,
        source_confidence: "local".to_owned(),
        windows,
        recovery: None,
        model_windows: Vec::new(),
        model_windows_read: false,
    })
}

/// Show the reading's per-model limits (OV170-178) when the provider reported any. They are
/// informational: no decision in this module reads them.
fn insert_model_windows(
    data: &mut serde_json::Map<String, serde_json::Value>,
    snapshot: Option<&usage::NormalizedSnapshot>,
) {
    if let Some(models) = snapshot
        .map(|snapshot| &snapshot.model_windows)
        .filter(|models| !models.is_empty())
    {
        data.insert("model_windows".to_owned(), json!(models));
    }
}

fn allowed_result(
    binding: &SessionBinding,
    config: &InstalledUsageConfig,
    observation: &TurnObservation,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "success",
        exit_code: 0,
        code: "hive.usage-allowed",
        message: "subscription usage preflight permits automatic dispatch evaluation".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![
            Evidence {
                kind: "file",
                locator: config.config_locator.clone(),
                digest: sha256_digest(&config.bytes),
            },
            Evidence {
                kind: "report",
                locator: "usage-snapshots:normalized".to_owned(),
                digest: observation.evidence_digest.clone(),
            },
        ],
        next_action: None,
        data: Some(json!({
            "threshold_enabled": true,
            "policy_schema_version": if config.policy.is_some() {2} else {1},
            "policy_evaluated":true,"monitor_enabled":true,"evaluated":true,"observation_required":true,
            "host_scope": binding.host_scope,
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "selected_window": observation.selected_window,
            "threshold_remaining_percent": config.threshold,
            "native_direction": native_usage_direction(&config.primary_host),
            "native_threshold": native_usage_value(&config.primary_host, config.threshold),
            "checked_windows": config.checked_windows.as_deref().map(checked_windows_json),
            "measured_at": observation.measured_at,
            "recovery_source": observation
                .normalized
                .as_ref()
                .map_or("inferred", usage::NormalizedSnapshot::recovery_source),
            "recovery": observation.normalized.as_ref().and_then(|snapshot| snapshot.recovery.as_ref()),
            "scope": "automatic-dispatch-preflight",
            "authorizes_dispatch": false,
        })),
    }
}

/// Whether the user switched the usage check off for this session.
fn session_switched_off(loaded: &LoadedControl) -> bool {
    loaded.state == OverrideState::Current
        && loaded
            .control
            .as_ref()
            .is_some_and(|control| !control.threshold_enabled)
}

pub(crate) fn effective_policy_digest(
    config: &InstalledUsageConfig,
) -> Result<String, AdapterError> {
    let target_class = match config.target_class {
        UsageTargetClass::Project => "project",
        UsageTargetClass::Source => "source",
        UsageTargetClass::Folder => "folder",
        UsageTargetClass::NonHive => "non-hive",
    };
    let mut value = json!({
        "schema_version": 1,
        "decision_contract": "remaining-percent-v1",
        "target_class": target_class,
        "project_identity": config.project_identity,
        "primary_host": config.primary_host,
        "threshold_enabled": config.threshold_enabled,
        "threshold_remaining_percent": config.threshold,
        "global_threshold_remaining_percent": config.global_threshold,
        "project_threshold_remaining_percent": config.project_threshold,
        "codexbar_fallback_enabled": config.codexbar_fallback_enabled,
    });
    if let Some(policy) = &config.policy {
        value["decision_contract"] = json!("usage-preferences-v2");
        value["usage_policy"] = json!(policy);
    }
    if let Some(checked) = &config.checked_windows {
        value["checked_windows"] = checked_windows_json(checked);
    }
    value["automatic_work"] = config.auto_view.digest_value();
    let bytes = serde_json_canonicalizer::to_vec(&value).map_err(|error| {
        AdapterError::Internal(format!("cannot encode effective usage policy: {error}"))
    })?;
    Ok(sha256_digest(&bytes))
}

/// The usage settings changed while the check ran; the same check passes when run again.
pub(crate) const POLICY_CHANGED: &str = "hive.usage-policy-changed";

fn policy_changed_result(binding: &SessionBinding, config: &InstalledUsageConfig) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "blocked",
        exit_code: 3,
        code: POLICY_CHANGED,
        message: "the usage policy changed during measurement; retry check for the same session"
            .to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "file",
            locator: config.config_locator.clone(),
            digest: sha256_digest(&config.bytes),
        }],
        next_action: Some("retry hive usage check with the same session binding".to_owned()),
        data: Some(json!({
            "threshold_enabled": config.threshold_enabled,
            "host_scope": binding.host_scope,
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "threshold_remaining_percent": config.threshold,
            "native_direction": native_usage_direction(&config.primary_host),
            "native_threshold": native_usage_value(&config.primary_host, config.threshold),
            "global_threshold_remaining_percent": config.global_threshold,
            "project_threshold_remaining_percent": config.project_threshold,
            "session_recheck_required": true,
            "authorizes_dispatch": false,
        })),
    }
}

fn set_host_threshold(
    arguments: &ThresholdArguments,
    host: &str,
) -> Result<ActionResult, AdapterError> {
    let update = crate::user_setup::set_operational_host_usage_threshold(
        arguments
            .user_root
            .as_deref()
            .expect("host threshold requires user root"),
        host,
        arguments
            .window
            .as_deref()
            .expect("host threshold requires window"),
        arguments.remaining_percent,
    )
    .map_err(AdapterError::Safety)?;
    let changed = !update.changed_paths.is_empty();
    let direction = arguments.native_direction.as_deref().unwrap_or("remaining");
    let native_value = arguments.native_value.unwrap_or(update.current);
    Ok(ActionResult {
        schema_version: 1,
        action: "SetUsageThreshold",
        status: "success",
        exit_code: 0,
        code: if changed {
            "hive.usage-host-threshold-updated"
        } else {
            "hive.usage-host-threshold-unchanged"
        },
        message: if changed {
            format!("{host} {direction} usage threshold updated")
        } else {
            format!("{host} {direction} usage threshold already matched")
        },
        changed_paths: update.changed_paths,
        evidence: vec![Evidence {
            kind: "file",
            locator: USER_CONFIG_PATH.to_owned(),
            digest: sha256_digest(&update.config_bytes),
        }],
        next_action: None,
        data: Some(json!({
            "scope":"host", "host":host, "window":arguments.window,
            "previous_remaining_percent":update.previous,
            "threshold_remaining_percent":update.current,
            "native_direction":direction, "native_threshold":native_value,
            "session_recheck_required":changed
        })),
    })
}

fn set_threshold(arguments: &ThresholdArguments) -> Result<ActionResult, AdapterError> {
    if let Some(host) = arguments.host.as_deref() {
        return set_host_threshold(arguments, host);
    }
    if let Some(user_root) = arguments.user_root.as_deref() {
        return set_global_threshold(user_root, arguments.remaining_percent);
    }
    let project = arguments.target.as_deref().ok_or_else(|| {
        AdapterError::Input("project usage threshold target is missing".to_owned())
    })?;
    let target = PinnedTarget::open(project)?;
    let relative = Path::new(CONFIG_PATH);
    let snapshot = target.snapshot_bounded(relative, MAX_CONFIG_BYTES)?;
    let bytes = snapshot.bytes().ok_or_else(|| {
        AdapterError::Safety("installed .hive/config/harness.toml is required".to_owned())
    })?;
    let config = parse_installed_config(bytes.to_vec())?;
    let (current, range) = threshold_range(bytes)?;
    debug_assert_eq!(current, config.threshold);
    let desired = if current == arguments.remaining_percent {
        bytes.to_vec()
    } else {
        let mut desired = Vec::with_capacity(bytes.len() + 2);
        desired.extend_from_slice(&bytes[..range.start]);
        desired.extend_from_slice(arguments.remaining_percent.to_string().as_bytes());
        desired.extend_from_slice(&bytes[range.end..]);
        desired
    };
    let changed = target.publish(relative, &snapshot, &desired)?;
    let code = if changed {
        "hive.usage-threshold-updated"
    } else {
        "hive.usage-threshold-unchanged"
    };
    Ok(ActionResult {
        schema_version: 1,
        action: "SetUsageThreshold",
        status: "success",
        exit_code: 0,
        code,
        message: if changed {
            "installed usage threshold was updated atomically".to_owned()
        } else {
            "installed usage threshold already matched the requested value".to_owned()
        },
        changed_paths: changed
            .then(|| CONFIG_PATH.to_owned())
            .into_iter()
            .collect(),
        evidence: vec![Evidence {
            kind: "file",
            locator: CONFIG_PATH.to_owned(),
            digest: sha256_digest(&desired),
        }],
        next_action: None,
        data: Some(json!({
            "scope": "project",
            "previous_remaining_percent": current,
            "threshold_remaining_percent": arguments.remaining_percent,
            "stored_project_threshold_remaining_percent": arguments.remaining_percent,
            "session_recheck_required": changed,
        })),
    })
}

fn set_global_threshold(
    user_root: &Path,
    remaining_percent: u8,
) -> Result<ActionResult, AdapterError> {
    let update = crate::user_setup::set_operational_usage_threshold(user_root, remaining_percent)
        .map_err(AdapterError::Safety)?;
    let changed = !update.changed_paths.is_empty();
    Ok(ActionResult {
        schema_version: 1,
        action: "SetUsageThreshold",
        status: "success",
        exit_code: 0,
        code: if changed {
            "hive.usage-global-threshold-updated"
        } else {
            "hive.usage-global-threshold-unchanged"
        },
        message: if changed {
            format!("global usage threshold was updated atomically, including every checked window of: [{}]", update.host_windows_updated.join(", "))
        } else {
            "global usage threshold already matched the requested value".to_owned()
        },
        changed_paths: update.changed_paths,
        evidence: vec![Evidence {
            kind: "file",
            locator: USER_CONFIG_PATH.to_owned(),
            digest: sha256_digest(&update.config_bytes),
        }],
        next_action: None,
        data: Some(json!({
            "scope": "global", "previous_remaining_percent": update.previous,
            "threshold_remaining_percent": update.current,
            "stored_global_threshold_remaining_percent": update.current,
            "host_windows_updated": update.host_windows_updated,
            "applies_to": "legacy-threshold-and-every-checked-host-window",
            "session_recheck_required": changed,
        })),
    })
}

fn control_session(arguments: &SessionArguments) -> Result<ActionResult, AdapterError> {
    let target = PinnedTarget::open_usage(&arguments.target)?;
    let config = read_effective_config(
        &target,
        arguments.user_root.as_deref(),
        arguments.host.as_deref(),
    )?;
    if !config.target_class.is_configured() {
        return Err(AdapterError::Safety(
            "usage session control is unavailable because the target is not a Hive project"
                .to_owned(),
        ));
    }
    let global_runtime = open_global_runtime(&config, arguments.user_root.as_deref())?;
    let runtime = global_runtime.as_ref().unwrap_or(&target);
    let binding = bind_runtime_session(
        &arguments.binding,
        &config.primary_host,
        &target,
        global_runtime.is_some(),
        Some(runtime),
    )?;
    let loaded = load_control(runtime, &binding)?;
    let currently_enabled = effective_enabled(&loaded, config.ordinary_enabled());
    let desired_enabled = match arguments.action {
        SessionAction::Enable => true,
        SessionAction::Disable => false,
        SessionAction::Toggle => !currently_enabled,
    };
    if desired_enabled && !config.ordinary_enabled() {
        return Err(AdapterError::Safety(
            "the installed usage monitor is disabled and cannot be enabled by a session override"
                .to_owned(),
        ));
    }
    if !desired_enabled && !arguments.confirm_disable {
        return Err(AdapterError::Input(
            "disabling the current-session usage monitor requires --confirm-session-disable"
                .to_owned(),
        ));
    }
    let revision = loaded
        .control
        .as_ref()
        .filter(|_| loaded.state == OverrideState::Current)
        .map_or(1, |control| control.revision.saturating_add(1));
    let desired = SessionControl {
        schema_version: 1,
        host_scope: binding.host_scope.clone(),
        session_id_digest: binding.session_digest.clone(),
        process_id: binding.process_id,
        threshold_enabled: desired_enabled,
        revision,
    };
    let desired_bytes = serde_json::to_vec(&desired)
        .map_err(|error| AdapterError::Internal(format!("cannot encode session control: {error}")))?
        .into_iter()
        .chain(std::iter::once(b'\n'))
        .collect::<Vec<_>>();
    let changed = runtime.publish_runtime(&loaded.relative, &loaded.snapshot, &desired_bytes)?;
    let code = if desired_enabled {
        "hive.usage-session-enabled"
    } else {
        "hive.usage-session-disabled"
    };
    let locator = portable_relative_path(&loaded.relative);
    Ok(ActionResult {
        schema_version: 1,
        action: "ControlUsageSession",
        status: "success",
        exit_code: 0,
        code,
        message: if desired_enabled {
            "usage monitor is enabled for the current session binding".to_owned()
        } else {
            "usage monitor is disabled only for the current session binding".to_owned()
        },
        changed_paths: changed.then(|| locator.clone()).into_iter().collect(),
        evidence: vec![Evidence {
            kind: "file",
            locator,
            digest: sha256_digest(&desired_bytes),
        }],
        next_action: None,
        data: Some(json!({
            "threshold_enabled": desired_enabled,
            "authorizes_dispatch": false,
            "session_override": "current",
            "host_scope": binding.host_scope,
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "revision": revision,
        })),
    })
}

pub(crate) fn read_installed_config(
    target: &PinnedTarget,
) -> Result<InstalledUsageConfig, AdapterError> {
    let bytes = target
        .read_optional(Path::new(CONFIG_PATH), MAX_CONFIG_BYTES)?
        .ok_or_else(|| {
            AdapterError::Safety("installed .hive/config/harness.toml is required".to_owned())
        })?;
    parse_installed_config(bytes)
}

/// The policy an autonomous loop applies for `host` (OV170-167); `None` when the folder has no
/// usage policy or the user switched the check off.
pub(crate) fn loop_usage_policy(
    target: &PinnedTarget,
    user_root: Option<&Path>,
    host: &str,
) -> Result<Option<AutoView>, AdapterError> {
    let config = read_effective_config(target, user_root, Some(host))?;
    if !config.target_class.is_configured()
        || config.preflight_disabled()
        || config.monitor_disabled()
        || !config.auto_view.automatic_limit
    {
        return Ok(None);
    }
    Ok(Some(config.auto_view))
}

/// The host a folder that is not a Hive project is judged for: the named one, or the only
/// selected one. `None` without a user-wide setup that selects it (OV170-318).
fn folder_host(user_root: Option<&Path>, requested: Option<&str>) -> Option<String> {
    let config = crate::usage_tools::load_config(user_root?)?;
    let mut selected = config.selected_hosts.iter().map(|host| host.as_str());
    match requested {
        Some(requested) => selected.find(|host| *host == requested),
        None => selected.next().filter(|_| selected.next().is_none()),
    }
    .map(str::to_owned)
}

/// A folder with no usage policy at all: no user-wide setup for its host.
fn unconfigured_config(
    target: &PinnedTarget,
    requested_host: Option<&str>,
) -> InstalledUsageConfig {
    InstalledUsageConfig {
        project_name: target
            .requested_path()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("non-hive-target")
            .to_owned(),
        project_identity: String::new(),
        interface_language: "en".to_owned(),
        threshold: 0,
        global_threshold: None,
        project_threshold: None,
        primary_host: requested_host.unwrap_or("unconfigured").to_owned(),
        threshold_enabled: false,
        codexbar_fallback_enabled: false,
        policy: None,
        checked_windows: None,
        discord_notice_enabled: false,
        discord_channel_id: None,
        discord_routes: crate::discord::DiscordRoutes::default(),
        discord_request_privacy: "summary".to_owned(),
        discord_message_fields: Vec::new(),
        bytes: Vec::new(),
        config_locator: "usage-monitor:not-configured".to_owned(),
        target_class: UsageTargetClass::NonHive,
        session_store: None,
        auto_view: auto_mode::AutoView::from_threshold(None),
    }
}

/// Resolve one policy for a configured Hive project, the Hive source workspace or, from the
/// user-wide setup, any other folder. Without that setup other folders are inactive.
#[allow(clippy::too_many_lines)]
pub(crate) fn read_effective_config(
    target: &PinnedTarget,
    user_root: Option<&Path>,
    requested_host: Option<&str>,
) -> Result<InstalledUsageConfig, AdapterError> {
    let source_workspace = target
        .read_optional(Path::new("hive-source.json"), 4096)?
        .is_some();
    let installed_bytes = target.read_optional(Path::new(CONFIG_PATH), MAX_CONFIG_BYTES)?;
    let mut installed = installed_bytes.map(parse_installed_config).transpose()?;
    let folder = installed.is_none() && !source_workspace;
    let folder_host = if folder {
        let Some(host) = folder_host(user_root, requested_host) else {
            return Ok(unconfigured_config(target, requested_host));
        };
        Some(host)
    } else {
        None
    };
    let requested_host = folder_host.as_deref().or(requested_host);
    if let (Some(config), Some(host)) = (installed.as_ref(), requested_host) {
        // OV170-053 fix 3: every selected host is checked, not only the project's primary one.
        if config.primary_host != host && !host_selected(user_root, host) {
            return Err(AdapterError::Safety(format!(
                "requested host {host} does not match the installed project host {}, and the user's Hive setup does not select it either; select it with `hive setup --scope user`",
                config.primary_host
            )));
        }
    }
    let Some(user_root) = user_root else {
        return installed.ok_or_else(|| {
            AdapterError::Safety(
                "Hive source usage requires the authenticated global --user-root".to_owned(),
            )
        });
    };
    let root =
        crate::user_install::open_user_root_for_setup(user_root).map_err(AdapterError::Safety)?;
    let global_bytes = crate::user_install::read_user_setup_file(
        &root,
        Path::new(USER_CONFIG_PATH),
        crate::user_setup::MAX_USER_SETUP_BYTES,
    )
    .map_err(AdapterError::Safety)?
    .ok_or_else(|| AdapterError::Safety("global Hive setup is required".to_owned()))?;
    let global = crate::user_setup::parse_and_validate_installed_config(&global_bytes)
        .map_err(|error| AdapterError::Safety(error.message().to_owned()))?;
    let prefs = &global.usage_monitor;
    let host = match installed.as_ref() {
        Some(config) => requested_host.map_or_else(|| config.primary_host.clone(), str::to_owned),
        None => requested_host
            .ok_or_else(|| {
                AdapterError::Input(
                    "--host is required for a usage check in the Hive source".to_owned(),
                )
            })?
            .to_owned(),
    };
    if !global
        .selected_hosts
        .iter()
        .any(|selected| selected.as_str() == host)
    {
        return Err(AdapterError::Safety(format!(
            "host {host} is not enabled by the global Hive setup"
        )));
    }
    let project_name = target
        .requested_path()
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && name.len() <= 512)
        .unwrap_or("unregistered-project")
        .to_owned();
    let installed_project = installed.is_some();
    let guarded_host = host.clone();
    let mut effective = installed.take().unwrap_or_else(|| InstalledUsageConfig {
        project_name,
        project_identity: String::new(),
        interface_language: "en".to_owned(),
        threshold: prefs.threshold_remaining_percent,
        global_threshold: Some(prefs.threshold_remaining_percent),
        project_threshold: None,
        primary_host: host,
        threshold_enabled: prefs.threshold_enabled(),
        codexbar_fallback_enabled: prefs.projection_enabled() && prefs.codexbar_fallback_enabled,
        policy: prefs.policy.clone(),
        checked_windows: None,
        discord_notice_enabled: prefs.projection_enabled() && prefs.discord.enabled,
        discord_channel_id: prefs
            .discord
            .channel_for(DiscordCategory::UsageMonitor)
            .map(str::to_owned),
        discord_routes: crate::discord::DiscordRoutes::from_preferences(&prefs.discord),
        discord_request_privacy: "summary".to_owned(),
        discord_message_fields: Vec::new(),
        bytes: global_bytes.clone(),
        config_locator: USER_CONFIG_PATH.to_owned(),
        target_class: UsageTargetClass::Source,
        session_store: None,
        auto_view: auto_mode::AutoView::from_threshold(None),
    });
    // The requested selected host, which may differ from the project's primary host.
    effective.primary_host = guarded_host;
    let configured_project_threshold = (!effective.project_identity.is_empty())
        .then(|| {
            prefs
                .project_overrides
                .get(&effective.project_identity)
                .copied()
        })
        .flatten();
    // A project threshold raises the user's thresholds only when the project raised it: an
    // explicit override, or a project threshold above the global one (OV170-165).
    let project_raise = configured_project_threshold.or_else(|| {
        (installed_project && effective.threshold > prefs.threshold_remaining_percent)
            .then_some(effective.threshold)
    });
    let project_threshold =
        installed_project.then_some(configured_project_threshold.unwrap_or(effective.threshold));
    let thresholds = effective_thresholds(
        prefs,
        &effective.primary_host,
        project_threshold,
        configured_project_threshold,
    )?;
    effective.threshold = thresholds.strictest();
    // Per-window 5-hour thresholds are raised only by an explicit project override.
    let five_hour_raise = if thresholds.windows.is_some() {
        configured_project_threshold
    } else {
        project_raise
    };
    effective.auto_view = auto_mode::AutoView::from_preferences(
        prefs,
        &effective.primary_host,
        project_raise,
        five_hour_raise,
    );
    effective.global_threshold = Some(prefs.threshold_remaining_percent);
    effective.project_threshold = project_threshold;
    effective.checked_windows = thresholds.windows;
    effective.session_store = Some(user_root.to_path_buf());
    effective.threshold_enabled = prefs.threshold_enabled();
    effective.policy.clone_from(&prefs.policy);
    effective.codexbar_fallback_enabled =
        prefs.projection_enabled() && prefs.codexbar_fallback_enabled;
    effective.discord_notice_enabled = prefs.projection_enabled() && prefs.discord.enabled;
    effective.discord_channel_id = prefs
        .discord
        .channel_for(DiscordCategory::UsageMonitor)
        .map(str::to_owned);
    effective.discord_routes = crate::discord::DiscordRoutes::from_preferences(&prefs.discord);
    effective.discord_request_privacy = match prefs.discord.request_privacy {
        crate::user_setup::DiscordRequestPrivacy::Summary => "summary".to_owned(),
        crate::user_setup::DiscordRequestPrivacy::RawPrompt => "raw-prompt".to_owned(),
    };
    effective.discord_message_fields = prefs
        .discord
        .message_fields
        .iter()
        .copied()
        .map(crate::user_setup::DiscordMessageField::as_str)
        .map(str::to_owned)
        .collect();
    effective.interface_language = match global.interface_language {
        crate::user_setup::InterfaceLanguage::En => "en".to_owned(),
        crate::user_setup::InterfaceLanguage::Ko => "ko".to_owned(),
    };
    effective.bytes = global_bytes;
    USER_CONFIG_PATH.clone_into(&mut effective.config_locator);
    effective.target_class = if folder {
        UsageTargetClass::Folder
    } else if source_workspace {
        UsageTargetClass::Source
    } else {
        UsageTargetClass::Project
    };
    Ok(effective)
}

/// One host's effective thresholds. Every reader (check, status, dispatch verification,
/// `setup --show`, the monitor) takes its floors from [`effective_thresholds`].
pub(crate) struct EffectiveThresholds {
    /// The single legacy floor, used only when `windows` is `None`.
    pub(crate) legacy: u8,
    /// The host's checked windows with their floors; `None` keeps the legacy threshold.
    pub(crate) windows: Option<Vec<CheckedWindow>>,
}

impl EffectiveThresholds {
    /// The strictest floor in force, reported as `threshold_remaining_percent`.
    pub(crate) fn strictest(&self) -> u8 {
        self.windows
            .as_deref()
            .and_then(|windows| {
                windows
                    .iter()
                    .map(CheckedWindow::threshold_remaining_percent)
                    .max()
            })
            .unwrap_or(self.legacy)
    }
}

/// Resolve one host's floors from the global legacy threshold, the host's window choice and a
/// project floor. `legacy_project` raises the legacy threshold; `window_project` (an explicit
/// project override) raises every checked window floor.
pub(crate) fn effective_thresholds(
    prefs: &crate::user_setup::UsageMonitorPreferences,
    host: &str,
    legacy_project: Option<u8>,
    window_project: Option<u8>,
) -> Result<EffectiveThresholds, AdapterError> {
    // OV170-053 fix 3: a stored per-tool entry replaces the single floor of that host. Without
    // an older per-window choice, the single-floor check uses the stricter of its two limits.
    let base = prefs
        .tools
        .iter()
        .find_map(|(tool, limits)| (tool.as_str() == host).then_some(limits))
        .map_or(prefs.threshold_remaining_percent, |limits| {
            limits
                .five_hour_remaining_percent
                .max(limits.weekly_remaining_percent)
        });
    Ok(EffectiveThresholds {
        legacy: legacy_project.unwrap_or(base).max(base),
        windows: checked_windows(prefs, host, window_project)?,
    })
}

/// Convert one host's stored window choice. A project override raises every checked floor.
fn checked_windows(
    prefs: &crate::user_setup::UsageMonitorPreferences,
    host: &str,
    project_threshold: Option<u8>,
) -> Result<Option<Vec<CheckedWindow>>, AdapterError> {
    let Some(windows) = prefs
        .host_windows
        .iter()
        .find_map(|(selected, windows)| (selected.as_str() == host).then_some(windows))
    else {
        return Ok(None);
    };
    let floor =
        |threshold: Option<u8>| threshold.map(|value| value.max(project_threshold.unwrap_or(0)));
    // A stored per-tool entry (OV170-053 fix 3) supplies the floors of the windows this older
    // per-window choice checks; the choice of windows stays.
    let tool = prefs
        .tools
        .iter()
        .find_map(|(tool, limits)| (tool.as_str() == host).then_some(limits));
    let (five_hour, weekly) = match tool {
        Some(limits) if host == "antigravity" && !windows.five_hour_limit => (
            None,
            windows.weekly_threshold_remaining_percent.map(|_| {
                limits
                    .five_hour_remaining_percent
                    .max(limits.weekly_remaining_percent)
            }),
        ),
        Some(limits) => (
            windows
                .five_hour_threshold_remaining_percent
                .map(|_| limits.five_hour_remaining_percent),
            windows
                .weekly_threshold_remaining_percent
                .map(|_| limits.weekly_remaining_percent),
        ),
        None => (
            windows.five_hour_threshold_remaining_percent,
            windows.weekly_threshold_remaining_percent,
        ),
    };
    [
        (UsageWindow::Session, floor(five_hour)),
        (UsageWindow::Weekly, floor(weekly)),
    ]
    .into_iter()
    .filter_map(|(window, threshold)| threshold.map(|threshold| (window, threshold)))
    .map(|(window, threshold)| {
        CheckedWindow::new(window, threshold).map_err(|_| {
            AdapterError::Safety("stored usage window threshold is invalid".to_owned())
        })
    })
    .collect::<Result<Vec<_>, _>>()
    .map(Some)
}

/// One host's saved window choice as shown by `setup --show` and monitor status. Project
/// overrides can still raise each floor for a registered project.
pub(crate) fn host_window_summary(
    prefs: &crate::user_setup::UsageMonitorPreferences,
    host: &str,
) -> serde_json::Value {
    let thresholds = effective_thresholds(prefs, host, None, None).unwrap_or(EffectiveThresholds {
        legacy: prefs.threshold_remaining_percent,
        windows: None,
    });
    let Some(checked) = thresholds.windows.as_deref() else {
        return json!({"host":host,"mode":"legacy","selection":"session-then-weekly",
            "threshold_remaining_percent":thresholds.legacy});
    };
    let windows = prefs
        .host_windows
        .iter()
        .find_map(|(selected, windows)| (selected.as_str() == host).then_some(windows));
    if host == "antigravity" && !windows.is_some_and(|windows| windows.five_hour_limit) {
        // Legacy weekly-only Antigravity configuration applies one threshold to each provider pool.
        return json!({"host":host,"mode":"per-window","windows":"provider",
            "windows":[{"window":"provider","threshold_remaining_percent":thresholds.strictest()}]});
    }
    json!({"host":host,"mode":"per-window",
        "five_hour_limit":windows.map(|windows| windows.five_hour_limit),
        "windows":windows.map(|windows| windows.windows),
        "windows":checked_windows_json(checked)})
}

fn window_label(window: UsageWindow) -> &'static str {
    match window {
        UsageWindow::Session => "session",
        UsageWindow::Weekly => "weekly",
        UsageWindow::Provider => "provider",
    }
}

fn checked_windows_json(checked: &[CheckedWindow]) -> serde_json::Value {
    json!(checked
        .iter()
        .map(|entry| json!({"window":window_label(entry.window()),
            "threshold_remaining_percent":entry.threshold_remaining_percent()}))
        .collect::<Vec<_>>())
}

#[allow(clippy::too_many_lines)]
fn parse_installed_config(bytes: Vec<u8>) -> Result<InstalledUsageConfig, AdapterError> {
    validate_config(&bytes)?;
    let (threshold, _) = threshold_range(&bytes)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| AdapterError::Safety("installed harness.toml must be UTF-8".to_owned()))?;
    let text = hive_core::usage_name_migration::project_harness(text);
    let table = toml::from_str::<toml::Table>(&text).map_err(|error| {
        AdapterError::Safety(format!("installed harness.toml is invalid: {error}"))
    })?;
    let project_name = optional_config_string(&table, "project_name")?
        .filter(|value| !value.is_empty() && value.len() <= 512)
        .unwrap_or_else(|| "unknown-project".to_owned());
    let project_identity = optional_config_string(&table, "project_identity")?
        .filter(|value| {
            !value.trim().is_empty()
                && value.trim() == value
                && value.len() <= 160
                && !value.contains(['\r', '\n', '\0'])
        })
        .unwrap_or_else(|| project_name.clone());
    let interface_language = match table.get("interface_language") {
        None => "en".to_owned(),
        Some(value) => value
            .as_str()
            .filter(|language| matches!(*language, "en" | "ko"))
            .ok_or_else(|| {
                AdapterError::Safety(
                    "installed harness.toml interface_language must be en or ko".to_owned(),
                )
            })?
            .to_owned(),
    };
    let primary_host = table
        .get("primary_host")
        .and_then(toml::Value::as_str)
        .filter(|value| matches!(*value, "codex" | "claude" | "antigravity"))
        .ok_or_else(|| {
            AdapterError::Safety(
                "installed harness.toml primary_host must be codex, claude, or antigravity"
                    .to_owned(),
            )
        })?
        .to_owned();
    let threshold_enabled = required_config_bool(&table, "usage_monitor_enabled")?;
    let codexbar_fallback_enabled = required_config_bool(&table, "codexbar_fallback_enabled")?;
    let discord_notice_enabled =
        optional_config_bool(&table, "discord_notice_enabled")?.unwrap_or(false);
    let discord_channel_id = optional_config_string(&table, "discord_channel_id")?;
    let discord_request_privacy = optional_config_string(&table, "discord_request_privacy")?
        .unwrap_or_else(|| "summary".to_owned());
    let discord_message_fields = optional_config_string_array(&table, "discord_message_fields")?
        .unwrap_or_else(crate::discord::default_message_fields);
    if codexbar_fallback_enabled && !threshold_enabled {
        return Err(AdapterError::Safety(
            "installed harness.toml cannot enable CodexBar fallback while the usage monitor is disabled"
                .to_owned(),
        ));
    }
    if discord_notice_enabled && !threshold_enabled {
        return Err(AdapterError::Safety(
            "installed harness.toml cannot enable Discord notification while the usage monitor is disabled"
                .to_owned(),
        ));
    }
    // A legacy `discord_webhook_url_env` from a render before 0.17.0 is ignored: Hive has no
    // webhook path, and Discord stays `channel-not-configured` until a channel ID is saved.
    match (discord_notice_enabled, discord_channel_id.as_deref()) {
        (_, Some(value)) if !crate::discord::valid_channel_id(value) => {
            return Err(AdapterError::Safety(
                "installed harness.toml discord_channel_id must be a Discord channel ID".to_owned(),
            ));
        }
        (false, Some(_)) => {
            return Err(AdapterError::Safety(
                "installed harness.toml discord_channel_id must be absent while notification is disabled"
                    .to_owned(),
            ));
        }
        _ => {}
    }
    if !crate::discord::valid_message_fields(&discord_message_fields) {
        return Err(AdapterError::Safety(
            "installed harness.toml Discord message fields are invalid".to_owned(),
        ));
    }
    if !matches!(discord_request_privacy.as_str(), "summary" | "raw-prompt") {
        return Err(AdapterError::Safety(
            "installed harness.toml Discord request privacy is invalid".to_owned(),
        ));
    }
    Ok(InstalledUsageConfig {
        project_name,
        project_identity,
        interface_language,
        threshold,
        global_threshold: None,
        project_threshold: Some(threshold),
        primary_host,
        threshold_enabled,
        codexbar_fallback_enabled,
        policy: None,
        checked_windows: None,
        discord_notice_enabled,
        discord_channel_id,
        // The project harness stores only the usage-monitor channel; other routes live in the
        // user setup.
        discord_routes: crate::discord::DiscordRoutes::default(),
        discord_request_privacy,
        discord_message_fields,
        bytes,
        config_locator: CONFIG_PATH.to_owned(),
        target_class: UsageTargetClass::Project,
        session_store: None,
        auto_view: auto_mode::AutoView::from_threshold(threshold_enabled.then_some(threshold)),
    })
}

fn required_config_bool(table: &toml::Table, key: &str) -> Result<bool, AdapterError> {
    table
        .get(key)
        .and_then(toml::Value::as_bool)
        .ok_or_else(|| {
            AdapterError::Safety(format!("installed harness.toml {key} must be a boolean"))
        })
}

fn optional_config_bool(table: &toml::Table, key: &str) -> Result<Option<bool>, AdapterError> {
    table
        .get(key)
        .map(|value| {
            value.as_bool().ok_or_else(|| {
                AdapterError::Safety(format!("installed harness.toml {key} must be a boolean"))
            })
        })
        .transpose()
}

fn optional_config_string_array(
    table: &toml::Table,
    key: &str,
) -> Result<Option<Vec<String>>, AdapterError> {
    let Some(value) = table.get(key) else {
        return Ok(None);
    };
    let array = value.as_array().ok_or_else(|| {
        AdapterError::Safety(format!("installed harness.toml {key} must be an array"))
    })?;
    array
        .iter()
        .map(|entry| {
            entry.as_str().map(str::to_owned).ok_or_else(|| {
                AdapterError::Safety(format!("installed harness.toml {key} must contain strings"))
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn optional_config_string(table: &toml::Table, key: &str) -> Result<Option<String>, AdapterError> {
    table
        .get(key)
        .map(|value| {
            value.as_str().map(str::to_owned).ok_or_else(|| {
                AdapterError::Safety(format!("installed harness.toml {key} must be a string"))
            })
        })
        .transpose()
}

fn validate_config(bytes: &[u8]) -> Result<(), AdapterError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| AdapterError::Safety("installed harness.toml must be UTF-8".to_owned()))?;
    let table = toml::from_str::<toml::Table>(text).map_err(|error| {
        AdapterError::Safety(format!("installed harness.toml is invalid: {error}"))
    })?;
    if table
        .get("schema_version")
        .and_then(toml::Value::as_integer)
        != Some(1)
    {
        return Err(AdapterError::Safety(
            "installed harness.toml schema_version must equal 1".to_owned(),
        ));
    }
    let cli_major = semver_major(env!("CARGO_PKG_VERSION"))
        .ok_or_else(|| AdapterError::Internal("Hive CLI package version is invalid".to_owned()))?;
    for key in ["harness_version", "source_release_version"] {
        let version = table
            .get(key)
            .and_then(toml::Value::as_str)
            .ok_or_else(|| {
                AdapterError::Safety(format!("installed harness.toml is missing {key}"))
            })?;
        let installed_major = semver_major(version).ok_or_else(|| {
            AdapterError::Safety(format!("installed {key} is not a valid semantic version"))
        })?;
        if installed_major != cli_major {
            return Err(AdapterError::Safety(format!(
                "installed {key} is not same-major compatible with this Hive CLI"
            )));
        }
    }
    Ok(())
}

fn semver_major(version: &str) -> Option<u64> {
    let mut components = version.split('.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse::<u64>().ok()?;
    let patch_and_suffix = components.next()?;
    if components.next().is_some()
        || patch_and_suffix
            .split_once(['-', '+'])
            .map_or(patch_and_suffix, |(patch, _)| patch)
            .parse::<u64>()
            .is_err()
    {
        return None;
    }
    let _ = minor;
    Some(major)
}

fn threshold_range(bytes: &[u8]) -> Result<(u8, std::ops::Range<usize>), AdapterError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| AdapterError::Safety("installed harness.toml must be UTF-8".to_owned()))?;
    let mut offset = 0;
    let mut found = None;
    let mut entered_table = false;
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let trimmed = content.trim();
        if trimmed.starts_with('[') {
            entered_table = true;
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((raw_key, raw_value)) = content.split_once('=') {
                if raw_key.trim() == "usage_stop_remaining_percent" {
                    if entered_table || found.is_some() {
                        return Err(AdapterError::Safety(
                            "installed usage threshold must be one unique root key".to_owned(),
                        ));
                    }
                    let value_start_in_line = raw_key.len() + 1;
                    let whitespace = raw_value.len() - raw_value.trim_start().len();
                    let digits = raw_value.trim_start();
                    let digit_len = digits.bytes().take_while(u8::is_ascii_digit).count();
                    let remainder = &digits[digit_len..];
                    if digit_len == 0
                        || !remainder.trim().is_empty()
                        || digit_len > 1 && digits[..digit_len].starts_with('0')
                    {
                        return Err(AdapterError::Safety(
                            "installed usage threshold must be a plain integer from 0 to 99"
                                .to_owned(),
                        ));
                    }
                    let raw = &digits[..digit_len];
                    let value = raw
                        .parse::<u8>()
                        .ok()
                        .filter(|value| (0..=99).contains(value))
                        .ok_or_else(|| {
                            AdapterError::Safety(
                                "installed usage threshold must be an integer from 0 to 99"
                                    .to_owned(),
                            )
                        })?;
                    let start = offset + value_start_in_line + whitespace;
                    found = Some((value, start..start + digit_len));
                }
            }
        }
        offset += line.len();
    }
    found.ok_or_else(|| {
        AdapterError::Safety(
            "installed harness.toml is missing usage_stop_remaining_percent".to_owned(),
        )
    })
}

fn control_path(binding: &SessionBinding) -> PathBuf {
    let digest = binding
        .session_digest
        .strip_prefix("sha256:")
        .unwrap_or(&binding.session_digest);
    let base = binding.runtime_scope.as_deref().map_or_else(
        || PathBuf::from(".hive/runtime/usage-readings"),
        |scope| {
            Path::new(".hive/runtime/usage-readings/targets")
                .join(scope.strip_prefix("sha256:").unwrap_or(scope))
        },
    );
    base.join("sessions").join(digest).join("control.json")
}

/// Whether `hive usage session --action disable` turned the check off for this host session in
/// the Hive project or source workspace that holds `cwd` (OV170-234). The host hook knows the
/// session and its folder, not the process, so a control of this session from any process
/// counts. Any error reads as "not disabled".
pub(crate) fn hook_session_disabled(
    cwd: &Path,
    user_root: &Path,
    host: &str,
    session_id: &str,
) -> bool {
    let project = cwd
        .ancestors()
        .take(64)
        .find(|path| path.join(CONFIG_PATH).is_file() || path.join("hive-source.json").is_file())
        .unwrap_or(cwd);
    let Ok(target) = PinnedTarget::open_usage(project) else {
        return false;
    };
    let Ok(config) = read_effective_config(&target, Some(user_root), Some(host)) else {
        return false;
    };
    if !config.target_class.is_configured() {
        return false;
    }
    let Ok(global_runtime) = open_global_runtime(&config, Some(user_root)) else {
        return false;
    };
    let runtime = global_runtime.as_ref().unwrap_or(&target);
    let parsed = ParsedBinding {
        session_id: session_id.to_owned(),
        process_id: 0,
    };
    let Ok(binding) = bind_runtime_session(
        &parsed,
        &config.primary_host,
        &target,
        global_runtime.is_some(),
        Some(runtime),
    ) else {
        return false;
    };
    runtime
        .read_optional(&control_path(&binding), MAX_CONTROL_BYTES)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<SessionControl>(&bytes).ok())
        .is_some_and(|control| {
            control.schema_version == 1
                && control.revision > 0
                && control.host_scope == binding.host_scope
                && control.session_id_digest == binding.session_digest
                && !control.threshold_enabled
        })
}

/// Turn the check off for `session` in a new Hive project at `project` (test helper for the
/// hook, OV170-234).
#[cfg(test)]
pub(crate) fn disable_session_for_test(
    project: &Path,
    user_root: &Path,
    host: &str,
    session: &str,
) {
    let config_dir = project.join(".hive/config");
    std::fs::create_dir_all(&config_dir).expect("project config directory");
    std::fs::write(
        config_dir.join("harness.toml"),
        tests::installed_config(host, true, false),
    )
    .expect("project config");
    control_session(&SessionArguments {
        target: project.to_owned(),
        binding: ParsedBinding {
            session_id: session.to_owned(),
            process_id: 4242,
        },
        user_root: Some(user_root.to_owned()),
        host: Some(host.to_owned()),
        action: SessionAction::Disable,
        confirm_disable: true,
    })
    .expect("disable the session check");
}

fn load_control(
    target: &PinnedTarget,
    binding: &SessionBinding,
) -> Result<LoadedControl, AdapterError> {
    let relative = control_path(binding);
    let snapshot = target.snapshot(&relative)?;
    let Some(bytes) = snapshot.bytes() else {
        return Ok(LoadedControl {
            relative,
            snapshot,
            control: None,
            state: OverrideState::Absent,
        });
    };
    if bytes.len() > MAX_CONTROL_BYTES {
        return Err(AdapterError::Safety(
            "session control exceeds the bounded runtime size".to_owned(),
        ));
    }
    let control: SessionControl = serde_json::from_slice(bytes)
        .map_err(|error| AdapterError::Safety(format!("session control is malformed: {error}")))?;
    if control.schema_version != 1
        || control.revision == 0
        || control.host_scope != binding.host_scope
        || control.session_id_digest != binding.session_digest
    {
        return Err(AdapterError::Safety(
            "session control binding is invalid".to_owned(),
        ));
    }
    let state = if control.process_id == binding.process_id {
        OverrideState::Current
    } else {
        OverrideState::Stale
    };
    Ok(LoadedControl {
        relative,
        snapshot,
        control: Some(control),
        state,
    })
}

fn is_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn effective_enabled(loaded: &LoadedControl, installed_enabled: bool) -> bool {
    installed_enabled && !session_switched_off(loaded)
}

pub(crate) fn native_then_consented_fallback<T>(
    host: usage::UsageHost,
    native: Result<T, usage::SensorError>,
    fallback_enabled: bool,
    fallback: impl FnOnce() -> Result<T, usage::SensorError>,
) -> Result<T, usage::SensorError> {
    if fallback_enabled {
        usage::native_then_fallback(host, native, fallback)
    } else {
        native
    }
}

const fn override_name(state: OverrideState) -> &'static str {
    match state {
        OverrideState::Absent => "absent",
        OverrideState::Current => "current",
        OverrideState::Stale => "stale",
    }
}

fn failure_result(action: &'static str, error: &AdapterError) -> ActionResult {
    let code = match error {
        AdapterError::Input(_) => "hive.invalid-input",
        AdapterError::Safety(_)
        | AdapterError::UpdateRecoveryRequired(_)
        | AdapterError::OwnerBlocked(_) => "hive.usage-control-blocked",
        AdapterError::Conflict(_) => "hive.usage-control-conflict",
        AdapterError::Unsupported(_) | AdapterError::OwnerUnsupported(_) => {
            "hive.usage-control-unsupported"
        }
        AdapterError::Verification(_) => "hive.usage-control-verification-failed",
        AdapterError::Internal(_) | AdapterError::Rollback(_) => "hive.internal-error",
    };
    ActionResult {
        schema_version: 1,
        action,
        status: error.status(),
        exit_code: error.exit_code(),
        code,
        message: error.message().to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::{bind_runtime_session, claude_capture_path_for};
    use super::{
        bind_session, capture_and_settle, check, claude_capture_path, control_path,
        control_session, effective_enabled, native_then_consented_fallback, native_usage_direction,
        native_usage_value, parse_installed_config, parse_threshold, read_claude_capture_snapshot,
        read_effective_config, set_threshold, status, ActionResult, AdapterError, CaptureArguments,
        CheckArguments, FileSnapshot, LoadedControl, OverrideState, ParsedBinding, SessionAction,
        SessionArguments, SessionBinding, SessionControl, StatusArguments, ThresholdArguments,
        MAX_CONTROL_BYTES,
    };
    use crate::run::PinnedTarget;
    use crate::usage::{native_then_fallback, NormalizedSnapshot, SensorError, UsageHost};
    use serde_json::{json, Value};
    use std::cell::Cell;
    use std::fs;
    use std::path::Path;
    #[cfg(windows)]
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const NOW: u64 = 1_000;

    #[cfg(windows)]
    #[test]
    fn target_case_resolution_reuses_an_existing_as_given_fingerprint_location() {
        let project = tempfile::tempdir().unwrap();
        let runtime_dir = tempfile::tempdir().unwrap();
        let alternate = PathBuf::from(project.path().to_string_lossy().to_uppercase());
        let target = PinnedTarget::open_usage(&alternate).unwrap();
        let runtime = PinnedTarget::open_usage(runtime_dir.path()).unwrap();
        let actual = super::target_scope_digest(project.path());
        let as_given = super::target_scope_digest_as_given(&alternate);
        assert_ne!(actual, as_given);
        let parsed = ParsedBinding {
            session_id: "case-test".into(),
            process_id: 1,
        };
        let mut prior = bind_session(&parsed, "codex");
        prior.runtime_scope = Some(as_given.clone());
        for relative in [
            control_path(&prior),
            claude_capture_path_for(&prior).unwrap(),
        ] {
            let path = runtime_dir.path().join(&relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"legacy record").unwrap();
        }
        let selected = bind_runtime_session(&parsed, "codex", &target, true, Some(&runtime))
            .expect("runtime scope");
        assert_eq!(selected.runtime_scope.as_deref(), Some(as_given.as_str()));
    }

    fn binding(session_id: &str) -> SessionBinding {
        bind_session(
            &ParsedBinding {
                session_id: session_id.to_owned(),
                process_id: 1,
            },
            "claude",
        )
    }

    fn valid_capture(binding: &SessionBinding) -> Value {
        json!({
            "schema_version": 1,
            "sensor_id": "claude-statusline",
            "sensor_version": "2.1.0",
            "host_scope": "claude",
            "session_id_digest": binding.session_digest,
            "received_at_unix_seconds": 900,
            "received_at_unix_millis": 900_000,
            "expires_at_unix_seconds": 1_020,
            "windows": [{
                "name": "session",
                "window_minutes": 300,
                "remaining_percent": 75.0,
                "resets_at_unix_seconds": 2_000,
            }],
        })
    }

    fn temporary_target() -> tempfile::TempDir {
        let work = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root")
            .join("tests/work");
        fs::create_dir_all(&work).expect("owned test work directory");
        tempfile::Builder::new()
            .prefix("hive-usage-control-")
            .tempdir_in(work)
            .expect("temporary target should exist")
    }

    #[test]
    fn dispatch_proof_reuses_one_observation_and_rejects_policy_or_control_drift() {
        let root = temporary_target();
        let config_path = root.path().join(".hive/config/harness.toml");
        fs::create_dir_all(config_path.parent().expect("config parent")).expect("config dir");
        let config =
            String::from_utf8(installed_config("claude", true, false)).expect("config text");
        fs::write(&config_path, &config).expect("config");
        let session = "fixture-dispatch-session";
        let binding = binding(session);
        let mut capture = valid_capture(&binding);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs();
        capture["received_at_unix_seconds"] = json!(now);
        capture["received_at_unix_millis"] = json!(now * 1000);
        capture["expires_at_unix_seconds"] = json!(now + 120);
        capture["windows"][0]["resets_at_unix_seconds"] = json!(now + 3600);
        let capture_path = root
            .path()
            .join(claude_capture_path(&binding.session_digest).expect("path"));
        fs::create_dir_all(capture_path.parent().expect("capture parent")).expect("capture dir");
        fs::write(
            &capture_path,
            serde_json::to_vec(&capture).expect("capture bytes"),
        )
        .expect("capture");
        let preflight =
            super::dispatch_preflight(root.path(), "claude", session, 1, None, None, |_| Ok(()));
        let preflight = preflight.expect("preflight");
        assert_eq!(preflight.result.code, "hive.usage-allowed");
        super::verify_dispatch_preflight(&preflight).expect("fresh proof");
        fs::remove_file(&capture_path).expect("remove sensor fixture");
        super::verify_dispatch_preflight(&preflight).expect("no second sensor read");
        assert_eq!(
            super::current_dispatch_binding(
                &PinnedTarget::open(root.path()).expect("consumer"),
                "claude",
                session,
                1,
                None,
            )
            .expect("current observed baseline"),
            preflight.binding_digest(),
        );

        fs::write(
            &config_path,
            config.replace(
                "usage_stop_remaining_percent = 20",
                "usage_stop_remaining_percent = 30",
            ),
        )
        .expect("policy edit");
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
        fs::write(&config_path, config).expect("restore policy");
        control_session(&SessionArguments {
            target: root.path().to_owned(),
            binding: ParsedBinding {
                session_id: session.to_owned(),
                process_id: 1,
            },
            user_root: None,
            host: Some("claude".to_owned()),
            action: SessionAction::Disable,
            confirm_disable: true,
        })
        .expect("disable");
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
    }

    /// OV170-335: a value that ends between the check and the start does not fail the claim.
    #[test]
    fn a_measurement_that_ends_after_the_check_still_spends_its_permit() {
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        capture_from(
            user.path(),
            &status_line_input("ends", source.path(), Some((3.0, 3.0))),
        )
        .unwrap();
        let mut answer = super::authorize_automatic_dispatch(
            &super::AutomaticRequest {
                target: source.path(),
                host: "claude",
                session_id: "ends",
                process_id: 1,
                user_root: Some(user.path()),
                kind: super::AutomaticKind::Slot,
                task_id: "t-1",
                run_id: None,
                account: None,
            },
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(answer.preflight.result.code, "hive.usage-allowed");
        // As if the check had run an hour ago and its value ended just after it.
        let preflight = &mut answer.preflight;
        preflight.checked_at -= 3_600;
        let snapshot = preflight.trace.normalized.as_mut().unwrap();
        snapshot.measured_at -= 3_600;
        snapshot.expires_at -= 3_600;
        answer.spend().expect("the value of the check counts");
    }

    fn read_capture_bytes(
        session_id: &str,
        bytes: Option<&[u8]>,
    ) -> Result<NormalizedSnapshot, SensorError> {
        let directory = temporary_target();
        let binding = binding(session_id);
        if let Some(bytes) = bytes {
            let relative =
                claude_capture_path(&binding.session_digest).expect("capture path should resolve");
            let path = directory.path().join(relative);
            fs::create_dir_all(path.parent().expect("capture parent should exist"))
                .expect("capture parent should be created");
            fs::write(path, bytes).expect("capture fixture should be written");
        }
        let target = PinnedTarget::open(directory.path()).expect("target should pin");
        read_claude_capture_snapshot(&target, &binding, UNIX_EPOCH + Duration::from_secs(NOW))
    }

    fn assert_no_fallback(native: Result<NormalizedSnapshot, SensorError>, expected: SensorError) {
        let calls = Cell::new(0);
        let result = native_then_fallback(UsageHost::Claude, native, || {
            calls.set(calls.get() + 1);
            Err(SensorError::Unavailable)
        });
        assert_eq!(result, Err(expected));
        assert_eq!(calls.get(), 0);
    }

    pub(crate) fn installed_config(host: &str, enabled: bool, fallback_enabled: bool) -> Vec<u8> {
        let version = env!("CARGO_PKG_VERSION");
        format!(
            "schema_version = 1\nharness_version = \"{version}\"\nsource_release_version = \"{version}\"\ninterface_language = \"en\"\nprimary_host = \"{host}\"\nusage_monitor_enabled = {enabled}\ncodexbar_fallback_enabled = {fallback_enabled}\nusage_stop_remaining_percent = 20\n"
        )
        .into_bytes()
    }

    pub(super) fn write_global_config(root: &std::path::Path, threshold: u8) {
        let config = root.join(".hive/config");
        fs::create_dir_all(&config).expect("global config directory");
        fs::write(
            config.join("user-setup.yml"),
            format!(
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: {threshold}\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n    enabled: false\n    request_privacy: summary\n    message_fields:\n      - remaining-usage\n      - project\n"
            ),
        )
        .expect("global setup");
    }

    fn write_disabled_policy(root: &std::path::Path, host: &str) {
        let mut policy = hive_core::preferences::UsageMonitorPolicy::from_legacy(true, true, true);
        policy.monitor_enabled = false;
        write_version_two_policy(root, host, policy);
    }

    #[test]
    fn legacy_migration_preserves_the_same_session_opt_out() {
        let project = temporary_target();
        let user = temporary_target();
        write_global_config(user.path(), 20);
        let global_path = user.path().join(".hive/config/user-setup.yml");
        let mut global: Value = serde_yaml::from_slice(&fs::read(&global_path).unwrap()).unwrap();
        global["selected_hosts"] = json!(["claude"]);
        fs::write(&global_path, serde_yaml::to_string(&global).unwrap()).unwrap();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let parsed = ParsedBinding {
            session_id: "migration-session".into(),
            process_id: 7,
        };
        let bound = bind_session(&parsed, "claude");
        control_session(&SessionArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
            action: SessionAction::Disable,
            confirm_disable: true,
        })
        .unwrap();
        let control_file = project.path().join(control_path(&bound));
        let before = fs::read(&control_file).unwrap();
        write_version_two_policy(
            user.path(),
            "claude",
            hive_core::preferences::UsageMonitorPolicy::from_legacy(true, true, false),
        );
        let shown = status(&StatusArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap();
        let data = shown.data.unwrap();
        assert_eq!(data["threshold_enabled"], false);
        assert_eq!(fs::read(&control_file).unwrap(), before);
        let args = CheckArguments {
            target: project.path().into(),
            binding: parsed,
            account_digest: None,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        };
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        for remaining in [1, 0] {
            write_current_capture(project.path(), &bound, remaining, reset);
            assert_eq!(check(&args).unwrap().code, "hive.usage-session-bypassed");
        }
        assert_eq!(fs::read(&control_file).unwrap(), before);
    }

    fn write_version_two_policy(
        root: &std::path::Path,
        host: &str,
        policy: hive_core::preferences::UsageMonitorPolicy,
    ) {
        write_global_config(root, 20);
        let path = root.join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["schema_version"] = json!(2);
        config["selected_hosts"] = json!([host]);
        config["usage_monitor"]
            .as_object_mut()
            .unwrap()
            .remove("enabled");
        config["usage_monitor"].as_object_mut().unwrap().extend(
            serde_json::to_value(policy)
                .unwrap()
                .as_object()
                .unwrap()
                .clone(),
        );
        fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    }

    fn write_windows(
        root: &std::path::Path,
        bound: &SessionBinding,
        session: Option<f64>,
        weekly: Option<f64>,
    ) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut capture = valid_capture(bound);
        capture["received_at_unix_seconds"] = json!(now);
        capture["received_at_unix_millis"] = json!(now * 1000);
        capture["expires_at_unix_seconds"] = json!(now + 120);
        let mut windows = Vec::new();
        if let Some(remaining) = session {
            windows.push(json!({"name":"session","window_minutes":300,
                "remaining_percent":remaining,"resets_at_unix_seconds":now + 3600}));
        }
        if let Some(remaining) = weekly {
            windows.push(json!({"name":"weekly","window_minutes":10080,
                "remaining_percent":remaining,"resets_at_unix_seconds":now + 7200}));
        }
        capture["windows"] = json!(windows);
        let path = root.join(claude_capture_path(&bound.session_digest).unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(&capture).unwrap()).unwrap();
    }

    fn set_host_windows(root: &std::path::Path, windows: Option<Value>) {
        let path = root.join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        let prefs = config["usage_monitor"].as_object_mut().unwrap();
        match windows {
            Some(windows) => prefs.insert("host_windows".into(), json!({ "claude": windows })),
            None => prefs.remove("host_windows"),
        };
        fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
    }

    #[test]
    fn host_used_threshold_converts_and_requires_confirmation_below_half() {
        let args = |percent: &str, confirm: bool| {
            let mut args = vec![
                "--user-root".into(),
                "C:/unused".into(),
                "--host".into(),
                "claude".into(),
                "--window".into(),
                "weekly".into(),
                "--threshold-used-percent".into(),
                percent.into(),
            ];
            if confirm {
                args.push("--confirm".into());
            }
            args
        };
        let parsed = parse_threshold(&args("61", false)).unwrap();
        assert_eq!(parsed.remaining_percent, 39);
        assert_eq!(parsed.native_direction.as_deref(), Some("used"));
        assert_eq!(parsed.native_value, Some(61));
        assert!(parse_threshold(&args("49", false)).is_err());
        assert_eq!(
            parse_threshold(&args("49", true))
                .unwrap()
                .remaining_percent,
            51
        );
        let mut wrong_direction = args("40", false);
        wrong_direction[6] = "--threshold-remaining-percent".into();
        assert!(parse_threshold(&wrong_direction).is_err());
    }

    #[test]
    fn display_direction_per_host() {
        assert_eq!(native_usage_direction("claude"), "used");
        assert_eq!(native_usage_value("claude", 35), 65);
        assert_eq!(native_usage_direction("codex"), "remaining");
        assert_eq!(native_usage_value("codex", 35), 35);
        assert_eq!(native_usage_direction("antigravity"), "remaining");
    }

    #[test]
    fn host_threshold_requires_saved_window_choice_and_updates_only_selected_window() {
        let user = temporary_target();
        write_version_two_policy(
            user.path(),
            "claude",
            hive_core::preferences::UsageMonitorPolicy::from_legacy(true, false, false),
        );
        assert!(crate::user_setup::set_operational_host_usage_threshold(
            user.path(),
            "claude",
            "weekly",
            35
        )
        .unwrap_err()
        .contains("no per-window usage settings"));
        set_host_windows(
            user.path(),
            Some(
                json!({"five_hour_limit":true,"windows":"both","five_hour_threshold_remaining_percent":20,"weekly_threshold_remaining_percent":30}),
            ),
        );
        let update = crate::user_setup::set_operational_host_usage_threshold(
            user.path(),
            "claude",
            "weekly",
            35,
        )
        .unwrap();
        assert_eq!(update.previous, 30);
        let stored: Value = serde_yaml::from_slice(&update.config_bytes).unwrap();
        assert_eq!(stored["usage_monitor"]["threshold_remaining_percent"], 20);
        assert_eq!(
            stored["usage_monitor"]["host_windows"]["claude"]["weekly_threshold_remaining_percent"],
            35
        );
        assert_eq!(
            stored["usage_monitor"]["host_windows"]["claude"]
                ["five_hour_threshold_remaining_percent"],
            20
        );
    }

    #[test]
    fn antigravity_shows_legacy_provider_and_five_hour_windows() {
        let user = temporary_target();
        write_version_two_policy(
            user.path(),
            "antigravity",
            hive_core::preferences::UsageMonitorPolicy::from_legacy(true, false, false),
        );
        let path = user.path().join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        let parse = |config: &Value| {
            crate::user_setup::parse_and_validate_installed_config(
                serde_yaml::to_string(config).unwrap().as_bytes(),
            )
        };
        config["usage_monitor"]["host_windows"] = json!({"antigravity":{"five_hour_limit":false,
            "windows":"weekly","weekly_threshold_remaining_percent":25}});
        let stored = parse(&config).unwrap();
        assert_eq!(
            super::host_window_summary(&stored.usage_monitor, "antigravity"),
            json!({"host":"antigravity","mode":"per-window","windows":"provider",
                "windows":[{"window":"provider","threshold_remaining_percent":25}]})
        );
        config["usage_monitor"]["host_windows"] = json!({"antigravity":{"five_hour_limit":true,
            "windows":"both","five_hour_threshold_remaining_percent":15,"weekly_threshold_remaining_percent":25}});
        let stored_five = parse(&config).unwrap();
        assert_eq!(
            super::host_window_summary(&stored_five.usage_monitor, "antigravity"),
            json!({"host":"antigravity","mode":"per-window","five_hour_limit":true,"windows":"both",
                "windows":[{"window":"session","threshold_remaining_percent":15},
                    {"window":"weekly","threshold_remaining_percent":25}]})
        );
    }

    #[test]
    fn global_threshold_command_moves_every_guarded_window_and_every_reader_agrees() {
        let project = temporary_target();
        let user = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        write_version_two_policy(
            user.path(),
            "claude",
            hive_core::preferences::UsageMonitorPolicy::from_legacy(true, false, false),
        );
        set_host_windows(
            user.path(),
            Some(json!({"five_hour_limit":true,"windows":"both",
                "five_hour_threshold_remaining_percent":30,"weekly_threshold_remaining_percent":10})),
        );
        let parsed = ParsedBinding {
            session_id: "threshold-command".into(),
            process_id: 9,
        };
        let bound = bind_session(&parsed, "claude");
        let args = CheckArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            account_digest: None,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        };
        write_windows(project.path(), &bound, Some(20.0), Some(50.0));
        let held = |result: &ActionResult| {
            assert_eq!(result.code, "hive.usage-allowed", "{:?}", result.data);
            super::auto_mode::automatic_refusal(result, false).is_some()
        };
        let before = check(&args).unwrap();
        assert!(held(&before));
        assert_eq!(
            before.data.as_ref().unwrap()["threshold_remaining_percent"],
            30
        );
        let set = |percent| {
            set_threshold(&ThresholdArguments {
                target: None,
                user_root: Some(user.path().into()),
                remaining_percent: percent,
                host: None,
                window: None,
                native_direction: None,
                native_value: None,
            })
            .unwrap()
        };
        let updated = set(15);
        assert_eq!(updated.code, "hive.usage-global-threshold-updated");
        assert_eq!(
            updated.data.as_ref().unwrap()["host_windows_updated"],
            json!(["claude"])
        );
        assert!(updated.message.contains("claude"));
        // Check, status, `setup --show` and the stored file now read the same floors.
        let both = json!([{"window":"session","threshold_remaining_percent":15},
            {"window":"weekly","threshold_remaining_percent":15}]);
        let allowed = check(&args).unwrap();
        assert!(!held(&allowed));
        assert_eq!(
            allowed.data.as_ref().unwrap()["threshold_remaining_percent"],
            15
        );
        assert_eq!(allowed.data.as_ref().unwrap()["checked_windows"], both);
        let shown = status(&StatusArguments {
            target: project.path().into(),
            binding: parsed,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap();
        assert_eq!(
            shown.data.as_ref().unwrap()["threshold_remaining_percent"],
            15
        );
        assert_eq!(shown.data.as_ref().unwrap()["checked_windows"], both);
        let stored = crate::user_setup::parse_and_validate_installed_config(
            &fs::read(user.path().join(".hive/config/user-setup.yml")).unwrap(),
        )
        .unwrap();
        assert_eq!(stored.usage_monitor.threshold_remaining_percent, 15);
        assert_eq!(
            super::host_window_summary(&stored.usage_monitor, "claude")["windows"],
            both
        );
        // The weekly floor moved up from 10 to 15 as well.
        write_windows(project.path(), &bound, Some(90.0), Some(12.0));
        assert!(held(&check(&args).unwrap()));
        assert_eq!(set(15).code, "hive.usage-global-threshold-unchanged");
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn per_host_windows_check_only_the_checked_windows_against_their_thresholds() {
        let project = temporary_target();
        let user = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        write_version_two_policy(
            user.path(),
            "claude",
            hive_core::preferences::UsageMonitorPolicy::from_legacy(true, false, false),
        );
        let parsed = ParsedBinding {
            session_id: "host-windows".into(),
            process_id: 9,
        };
        let bound = bind_session(&parsed, "claude");
        let args = CheckArguments {
            target: project.path().into(),
            binding: parsed,
            account_digest: None,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        };
        let check = |windows: Option<Value>, session: Option<f64>, weekly: Option<f64>| {
            set_host_windows(user.path(), windows);
            write_windows(project.path(), &bound, session, weekly);
            check(&args).unwrap()
        };
        // UM-1 and UM-2: the check itself always passes; the thresholds hold automatic work.
        let held = |result: &ActionResult| {
            assert_eq!(result.exit_code, 0, "{:?}", result.data);
            assert_eq!(result.code, "hive.usage-allowed", "{:?}", result.data);
            let auto = &result.data.as_ref().unwrap()["auto"];
            assert_eq!(auto["allowed_slots"] == 0, auto["block"].is_object());
            auto["block"]["window"].as_str().map(str::to_owned)
        };
        let weekly_only = json!({"five_hour_limit":true,"windows":"weekly","weekly_threshold_remaining_percent":10});
        // A checked weekly window at its own threshold.
        let result = check(Some(weekly_only.clone()), Some(50.0), Some(11.0));
        assert_eq!(held(&result), None);
        assert_eq!(
            result.data.as_ref().unwrap()["checked_windows"][0]["window"],
            "weekly"
        );
        assert_eq!(
            check(Some(weekly_only.clone()), None, Some(50.0)).code,
            "hive.usage-allowed"
        );
        let low = check(Some(weekly_only), Some(90.0), Some(10.0));
        assert_eq!(held(&low).as_deref(), Some("weekly"));
        // No 5-hour limit: weekly only.
        let no_limit = json!({"five_hour_limit":false,"windows":"weekly","weekly_threshold_remaining_percent":30});
        assert_eq!(held(&check(Some(no_limit.clone()), None, Some(31.0))), None);
        assert_eq!(
            held(&check(Some(no_limit), None, Some(30.0))).as_deref(),
            Some("weekly")
        );
        // Only the 5-hour window, at its own threshold.
        let five_hour = json!({"five_hour_limit":true,"windows":"five-hour",
            "five_hour_threshold_remaining_percent":40});
        assert_eq!(
            held(&check(Some(five_hour.clone()), Some(41.0), Some(90.0))),
            None
        );
        assert_eq!(
            held(&check(Some(five_hour.clone()), Some(40.0), Some(99.0))).as_deref(),
            Some("session")
        );
        // OV160-013 U1: a missing checked window warns and work continues.
        let missing = check(Some(five_hour), None, Some(80.0));
        assert_eq!(missing.code, "hive.usage-observation-warning");
        assert_eq!(missing.exit_code, 0);
        assert_eq!(
            missing.data.as_ref().unwrap()["missing_windows"],
            json!(["session"])
        );
        assert_eq!(
            missing.data.as_ref().unwrap()["observation_cause"],
            "window-missing"
        );
        assert!(missing.message.contains("session"), "{}", missing.message);
        assert!(missing
            .next_action
            .as_deref()
            .is_some_and(|action| { action.contains("--claude-statusline preview") }));
        // Either window at or under its own threshold holds automatic work.
        let both = json!({"five_hour_limit":true,"windows":"both",
            "five_hour_threshold_remaining_percent":30,"weekly_threshold_remaining_percent":10});
        for (session, weekly, window) in [
            (31.0, 11.0, None),
            (30.0, 90.0, Some("session")),
            (90.0, 10.0, Some("weekly")),
        ] {
            let result = check(Some(both.clone()), Some(session), Some(weekly));
            assert_eq!(held(&result).as_deref(), window);
        }
        assert_eq!(
            check(Some(both), None, Some(90.0)).code,
            "hive.usage-observation-warning"
        );
        // No per-host entry: the single threshold covers both limits.
        for (session, weekly, window) in [
            (50.0, 21.0, None),
            (50.0, 5.0, Some("weekly")),
            (20.0, 50.0, Some("session")),
        ] {
            let result = check(None, Some(session), Some(weekly));
            assert_eq!(held(&result).as_deref(), window);
        }
    }

    #[test]
    fn session_disable_bypasses_a_missing_measurement() {
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let parsed = ParsedBinding {
            session_id: "disabled-unknown".into(),
            process_id: 11,
        };
        let bound = bind_session(&parsed, "claude");
        let args = CheckArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            account_digest: None,
            user_root: None,
            host: Some("claude".into()),
        };
        let unknown = check(&args).unwrap();
        assert_eq!(unknown.code, "hive.usage-observation-warning");
        assert_eq!(unknown.exit_code, 0);
        assert_eq!(
            unknown.data.as_ref().unwrap()["missing_windows"],
            json!(["session", "weekly"])
        );
        assert!(unknown.next_action.is_some());
        control_session(&SessionArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            user_root: None,
            host: Some("claude".into()),
            action: SessionAction::Disable,
            confirm_disable: true,
        })
        .unwrap();
        let shown = status(&StatusArguments {
            target: project.path().into(),
            binding: parsed,
            user_root: None,
            host: Some("claude".into()),
        })
        .unwrap();
        assert_eq!(shown.exit_code, 0, "{:?}", shown.data);
        for _ in 0..2 {
            let result = check(&args).unwrap();
            assert_eq!(result.exit_code, 0);
            assert_eq!(result.code, "hive.usage-session-bypassed");
        }
        // The switch covers a measured value too.
        write_windows(project.path(), &bound, Some(50.0), Some(0.0));
        assert_eq!(check(&args).unwrap().code, "hive.usage-session-bypassed");
    }

    /// Contract between check and dispatch: every exit-0 check code either authorizes
    /// automatic dispatch through `verify_dispatch_preflight` or is rejected by
    /// `dispatch_preflight` itself. A blocked result never passes.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn every_exit_zero_check_code_has_a_matching_dispatch_verification() {
        #[derive(Clone, Copy)]
        enum Setup {
            Measured(f64),
            Missing,
            SessionDisabledMissing,
            SessionDisabledMeasuredZero,
            MasterOff,
            PreflightOff,
            WarnOnMissing,
            NonHive,
        }
        // (setup, check code, exit code, the automatic check permits, verify passes)
        let table = [
            (Setup::Measured(75.0), "hive.usage-allowed", 0, true, true),
            // OV160-013 U1: a missing measurement warns and a run resume goes on.
            (
                Setup::Missing,
                "hive.usage-observation-warning",
                0,
                true,
                true,
            ),
            (
                Setup::SessionDisabledMissing,
                "hive.usage-session-bypassed",
                0,
                true,
                true,
            ),
            (
                Setup::SessionDisabledMeasuredZero,
                "hive.usage-session-bypassed",
                0,
                true,
                true,
            ),
            (Setup::MasterOff, "hive.usage-disabled", 0, true, true),
            (
                Setup::PreflightOff,
                "hive.usage-preflight-disabled",
                0,
                true,
                true,
            ),
            (
                Setup::WarnOnMissing,
                "hive.usage-observation-warning",
                0,
                true,
                true,
            ),
            // OV170-318: a folder that is not a Hive project follows the user-wide setup.
            (
                Setup::NonHive,
                "hive.usage-observation-warning",
                0,
                true,
                true,
            ),
        ];
        for (setup, code, exit, accepted, verified) in table {
            let user = temporary_target();
            let mut policy = hive_core::preferences::UsageMonitorPolicy {
                monitor_enabled: !matches!(setup, Setup::MasterOff),
                ..Default::default()
            };
            if !matches!(setup, Setup::PreflightOff) {
                policy.preflight.threshold_enabled = true;
                policy.preflight.zero_quota_enabled = true;
            }
            policy.preflight.observation_failure = if matches!(setup, Setup::WarnOnMissing) {
                hive_core::preferences::PreflightFailure::Warn
            } else {
                hive_core::preferences::PreflightFailure::Block
            };
            write_version_two_policy(user.path(), "claude", policy);
            let project = temporary_target();
            if !matches!(setup, Setup::NonHive) {
                fs::create_dir_all(project.path().join(".hive/config")).unwrap();
                fs::write(
                    project.path().join(".hive/config/harness.toml"),
                    installed_config("claude", true, false),
                )
                .unwrap();
            }
            let parsed = ParsedBinding {
                session_id: "dispatch-contract".to_owned(),
                process_id: 9,
            };
            let bound = bind_session(&parsed, "claude");
            match setup {
                Setup::Measured(remaining) => {
                    write_windows(project.path(), &bound, Some(remaining), Some(remaining));
                }
                Setup::SessionDisabledMeasuredZero => {
                    write_windows(project.path(), &bound, Some(50.0), Some(0.0));
                }
                _ => {}
            }
            let session = |action| SessionArguments {
                target: project.path().into(),
                binding: parsed.clone(),
                user_root: Some(user.path().to_owned()),
                host: Some("claude".into()),
                action,
                confirm_disable: true,
            };
            if matches!(
                setup,
                Setup::SessionDisabledMissing | Setup::SessionDisabledMeasuredZero
            ) {
                control_session(&session(SessionAction::Disable)).unwrap();
            }
            // OV170-172: the automatic check for `hive run resume`.
            let answer = super::authorize_automatic_dispatch(
                &super::AutomaticRequest {
                    target: project.path(),
                    host: "claude",
                    session_id: "dispatch-contract",
                    process_id: 9,
                    user_root: Some(user.path()),
                    kind: super::AutomaticKind::RunResume,
                    task_id: "no-run:exec",
                    run_id: None,
                    account: None,
                },
                |_| Ok(()),
            );
            let permitted = answer.as_ref().is_ok_and(|answer| answer.permit.is_some());
            assert_eq!(permitted, accepted, "{code}: {:?}", answer.as_ref().err());
            let Some(preflight) = answer
                .ok()
                .filter(|answer| answer.permit.is_some())
                .map(|answer| answer.preflight)
            else {
                let direct = check(&CheckArguments {
                    target: project.path().into(),
                    binding: parsed.clone(),
                    account_digest: None,
                    user_root: Some(user.path().to_owned()),
                    host: Some("claude".into()),
                })
                .unwrap();
                assert_eq!((direct.code, direct.exit_code), (code, exit));
                continue;
            };
            assert_eq!(preflight.result.code, code);
            assert_eq!(preflight.result.exit_code, exit, "{code}");
            assert_eq!(
                super::verify_dispatch_preflight(&preflight).is_ok(),
                verified,
                "{code}: {:?}",
                super::verify_dispatch_preflight(&preflight).err()
            );
            if matches!(setup, Setup::SessionDisabledMissing) {
                // Re-enabling the session invalidates the bypass proof.
                control_session(&session(SessionAction::Enable)).unwrap();
                assert!(super::verify_dispatch_preflight(&preflight).is_err());
            }
        }
    }

    fn write_current_capture(
        root: &std::path::Path,
        bound: &SessionBinding,
        remaining: u8,
        reset: u64,
    ) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut capture = valid_capture(bound);
        capture["received_at_unix_seconds"] = json!(now);
        capture["received_at_unix_millis"] = json!(now * 1000);
        capture["expires_at_unix_seconds"] = json!(now + 120);
        capture["windows"][0]["resets_at_unix_seconds"] = json!(reset);
        capture["windows"][0]["remaining_percent"] = json!(remaining);
        let path = root.join(claude_capture_path(&bound.session_digest).unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(&capture).unwrap()).unwrap();
    }

    /// UM-1: with any combination of the stored checks, the older `block` choice included, no
    /// value, refill or missing measurement refuses a request the user typed.
    #[test]
    fn um_1_no_stored_choice_makes_the_check_refuse_a_request() {
        for bits in 0..16 {
            let user = temporary_target();
            let mut policy = hive_core::preferences::UsageMonitorPolicy {
                monitor_enabled: true,
                ..Default::default()
            };
            policy.preflight.threshold_enabled = bits & 1 != 0;
            policy.preflight.reset_enabled = bits & 2 != 0;
            policy.preflight.zero_quota_enabled = bits & 4 != 0;
            if bits & 8 != 0 {
                policy.preflight.observation_failure =
                    hive_core::preferences::PreflightFailure::Block;
            }
            write_version_two_policy(user.path(), "claude", policy);
            let project = temporary_target();
            fs::create_dir_all(project.path().join(".hive/config")).unwrap();
            fs::write(
                project.path().join(".hive/config/harness.toml"),
                installed_config("claude", true, false),
            )
            .unwrap();
            let parsed = ParsedBinding {
                session_id: "independent-flags".to_owned(),
                process_id: 7,
            };
            let bound = bind_session(&parsed, "claude");
            let args = CheckArguments {
                target: project.path().to_owned(),
                binding: parsed,
                user_root: Some(user.path().to_owned()),
                host: Some("claude".to_owned()),
                account_digest: None,
            };
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let checked = |expected: &str| {
                let result = check(&args).unwrap();
                assert_eq!(result.exit_code, 0, "bits={bits}: {}", result.message);
                let expected = if bits % 8 == 0 {
                    "hive.usage-preflight-disabled"
                } else {
                    expected
                };
                assert_eq!(result.code, expected, "bits={bits}");
            };
            checked("hive.usage-observation-warning");
            for (remaining, reset_at) in [(10, 3_600), (0, 3_600), (100, 7_200), (100, 7_200)] {
                write_current_capture(project.path(), &bound, remaining, now + reset_at);
                checked("hive.usage-allowed");
            }
            // An invalid measurement warns as well.
            let capture = project
                .path()
                .join(claude_capture_path(&bound.session_digest).unwrap());
            fs::write(capture, b"damaged").unwrap();
            checked("hive.usage-observation-warning");
        }
    }

    #[test]
    fn valid_preflight_reports_low_and_zero_notices_without_changing_selected_checks() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageMonitorPolicy {
            monitor_enabled: true,
            ..Default::default()
        };
        policy.preflight.zero_quota_enabled = true;
        write_version_two_policy(user.path(), "claude", policy);
        let project = temporary_target();
        fs::create_dir_all(project.path().join(".hive/config")).unwrap();
        fs::write(
            project.path().join(".hive/config/harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let binding = ParsedBinding {
            session_id: "quota-notice".to_owned(),
            process_id: 7,
        };
        let bound = bind_session(&binding, "claude");
        let arguments = CheckArguments {
            target: project.path().to_owned(),
            binding,
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
        };
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        write_current_capture(project.path(), &bound, 5, reset);
        let first = check(&arguments).unwrap();
        assert_eq!(first.code, "hive.usage-allowed");
        assert_eq!(first.data.unwrap()["notices"][0]["kind"], "quota-low");
        assert_eq!(
            check(&arguments).unwrap().data.unwrap()["notices"],
            json!([])
        );
        write_current_capture(project.path(), &bound, 0, reset);
        let exhausted = check(&arguments).unwrap();
        assert_eq!(exhausted.code, "hive.usage-allowed");
        assert_eq!(exhausted.data.unwrap()["notices"][0]["kind"], "quota-empty");
    }

    #[test]
    fn warning_policy_continues_without_observation_and_deduplicates_across_sessions() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageMonitorPolicy {
            monitor_enabled: true,
            ..Default::default()
        };
        policy.preflight.threshold_enabled = true;
        write_version_two_policy(user.path(), "claude", policy.clone());
        let project = temporary_target();
        fs::create_dir_all(project.path().join(".hive/config")).unwrap();
        fs::write(
            project.path().join(".hive/config/harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let preflight = super::dispatch_preflight(
            project.path(),
            "claude",
            "warning-session",
            7,
            Some(user.path()),
            None,
            |_| panic!("a missing observation was passed as valid"),
        )
        .unwrap();
        assert_eq!(preflight.result.code, "hive.usage-observation-warning");
        assert!(preflight.snapshot().is_none());
        assert!(preflight.result.data.as_ref().unwrap()["notice"].is_object());
        super::verify_dispatch_preflight(&preflight).unwrap();
        let pinned = PinnedTarget::open(project.path()).unwrap();
        assert_eq!(
            super::current_dispatch_binding(
                &pinned,
                "claude",
                "warning-session",
                7,
                Some(user.path())
            )
            .unwrap(),
            preflight.binding_digest()
        );
        for (session, process_id) in [
            ("warning-session", 7),
            ("new-session", 8),
            ("warning-session", 9),
        ] {
            let result = check(&CheckArguments {
                target: project.path().to_owned(),
                binding: ParsedBinding {
                    session_id: session.to_owned(),
                    process_id,
                },
                user_root: Some(user.path().to_owned()),
                host: Some("claude".to_owned()),
                account_digest: None,
            })
            .unwrap();
            assert_eq!(result.code, "hive.usage-observation-warning");
            assert!(result.data.unwrap()["notice"].is_null());
        }
        let view = status(&StatusArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "warning-session".to_owned(),
                process_id: 9,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
        })
        .unwrap();
        assert_eq!(view.exit_code, 0);
        policy.preflight.observation_failure = hive_core::preferences::PreflightFailure::Block;
        write_version_two_policy(user.path(), "claude", policy);
        let blocked = check(&CheckArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "strict-session".to_owned(),
                process_id: 7,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
        })
        .unwrap();
        // OV160-013 U1: the strict choice no longer blocks an absent measurement.
        assert_eq!(blocked.code, "hive.usage-observation-warning");
        assert_eq!(blocked.exit_code, 0);
    }

    #[test]
    fn an_outage_notice_is_shown_again_after_recovery() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageMonitorPolicy {
            monitor_enabled: true,
            ..Default::default()
        };
        policy.preflight.threshold_enabled = true;
        write_version_two_policy(user.path(), "claude", policy);
        let project = temporary_target();
        fs::create_dir_all(project.path().join(".hive/config")).unwrap();
        fs::write(
            project.path().join(".hive/config/harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let args = CheckArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "warning-baseline".to_owned(),
                process_id: 7,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
        };
        let bound = bind_session(&args.binding, "claude");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        write_current_capture(project.path(), &bound, 50, now + 3600);
        assert_eq!(check(&args).unwrap().code, "hive.usage-allowed");
        let capture = project
            .path()
            .join(claude_capture_path(&bound.session_digest).unwrap());
        fs::remove_file(&capture).unwrap();
        let warning = check(&args).unwrap();
        assert_eq!(warning.code, "hive.usage-observation-warning");
        assert!(warning.data.unwrap()["notice"].is_object());
        write_current_capture(project.path(), &bound, 100, now + 7200);
        assert_eq!(check(&args).unwrap().code, "hive.usage-allowed");
        fs::remove_file(&capture).unwrap();
        let next_outage = check(&args).unwrap();
        assert_eq!(next_outage.code, "hive.usage-observation-warning");
        assert!(next_outage.data.unwrap()["notice"].is_object());
    }

    #[test]
    fn warning_notice_opt_out_and_damaged_notice_state_do_not_block_work() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageMonitorPolicy {
            monitor_enabled: true,
            warnings_enabled: false,
            ..Default::default()
        };
        policy.preflight.threshold_enabled = true;
        write_version_two_policy(user.path(), "claude", policy.clone());
        let project = temporary_target();
        fs::create_dir_all(project.path().join(".hive/config")).unwrap();
        fs::write(
            project.path().join(".hive/config/harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let args = CheckArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "notice-disabled".to_owned(),
                process_id: 7,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
        };
        let hidden = check(&args).unwrap();
        assert_eq!(hidden.exit_code, 0);
        assert!(hidden.data.unwrap()["notice"].is_null());
        let notices = user.path().join(".hive/runtime/usage-notices");
        assert!(!notices.exists());
        policy.warnings_enabled = true;
        write_version_two_policy(user.path(), "claude", policy);
        assert!(check(&args).unwrap().data.unwrap()["notice"].is_object());
        let notice = fs::read_dir(notices)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(&notice, b"damaged derived notice state").unwrap();
        let continued = check(&args).unwrap();
        assert_eq!(continued.code, "hive.usage-observation-warning");
        assert!(continued.data.unwrap()["notice"].is_null());
        assert_eq!(fs::read(notice).unwrap(), b"damaged derived notice state");
    }

    #[test]
    fn explicit_master_disable_dominates_legacy_projects_and_damaged_runtime_without_writes() {
        for host in ["codex", "claude", "antigravity"] {
            let user = temporary_target();
            write_disabled_policy(user.path(), host);
            let project = temporary_target();
            fs::create_dir_all(project.path().join(".hive/config")).unwrap();
            let old = String::from_utf8(installed_config(host, true, true))
                .unwrap()
                .replace(env!("CARGO_PKG_VERSION"), "0.13.1");
            fs::write(project.path().join(".hive/config/harness.toml"), old).unwrap();
            let parsed = ParsedBinding {
                session_id: "disabled-policy-test".to_owned(),
                process_id: 7,
            };
            let bound = bind_session(&parsed, host);
            let control = project.path().join(control_path(&bound));
            fs::create_dir_all(control.parent().unwrap()).unwrap();
            fs::write(&control, b"damaged legacy runtime").unwrap();
            let args = CheckArguments {
                target: project.path().to_owned(),
                binding: parsed.clone(),
                account_digest: None,
                user_root: Some(user.path().to_owned()),
                host: Some(host.to_owned()),
            };
            let evaluated = check(&args).unwrap();
            assert_eq!(evaluated.code, "hive.usage-disabled");
            assert_eq!(evaluated.exit_code, 0);
            assert_eq!(evaluated.changed_paths, Vec::<String>::new());
            let data = evaluated.data.unwrap();
            assert_eq!(data["policy_evaluated"], true);
            assert_eq!(data["monitor_enabled"], false);
            assert_eq!(data["observation_required"], false);
            assert_eq!(data["authorizes_dispatch"], false);
            let shown = status(&StatusArguments {
                target: args.target,
                binding: parsed,
                user_root: args.user_root,
                host: args.host,
            })
            .unwrap();
            assert_eq!(shown.code, "hive.usage-disabled");
            assert_eq!(fs::read(control).unwrap(), b"damaged legacy runtime");
            assert!(!user.path().join(".hive/runtime").exists());
        }
    }

    #[test]
    fn disabled_dispatch_evaluates_policy_without_a_sensor_and_detects_reenablement() {
        let user = temporary_target();
        write_disabled_policy(user.path(), "claude");
        let project = temporary_target();
        fs::create_dir_all(project.path().join(".hive/config")).unwrap();
        fs::write(
            project.path().join(".hive/config/harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let preflight = super::dispatch_preflight(
            project.path(),
            "claude",
            "disabled-session",
            7,
            Some(user.path()),
            None,
            |_| panic!("disabled monitor requested an observation"),
        )
        .unwrap();
        assert_eq!(preflight.result.code, "hive.usage-disabled");
        super::verify_dispatch_preflight(&preflight).unwrap();
        let pinned = PinnedTarget::open(project.path()).unwrap();
        assert_eq!(
            super::current_dispatch_binding(
                &pinned,
                "claude",
                "disabled-session",
                7,
                Some(user.path())
            )
            .unwrap(),
            preflight.binding_digest()
        );
        assert!(!project.path().join(".hive/runtime").exists());
        let path = user.path().join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["usage_monitor"]["monitor_enabled"] = json!(true);
        fs::write(path, serde_yaml::to_string(&config).unwrap()).unwrap();
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
    }

    #[test]
    fn installed_usage_consent_is_required_and_validated_for_every_host() {
        for host in ["codex", "claude", "antigravity"] {
            let enabled = parse_installed_config(installed_config(host, true, false))
                .expect("enabled config");
            assert!(enabled.threshold_enabled);
            assert!(!enabled.codexbar_fallback_enabled);

            let disabled = parse_installed_config(installed_config(host, false, false))
                .expect("disabled config");
            assert!(!disabled.threshold_enabled);
            assert!(!disabled.codexbar_fallback_enabled);

            assert!(parse_installed_config(installed_config(host, false, true)).is_err());
        }

        let missing = String::from_utf8(installed_config("codex", true, false))
            .expect("UTF-8 config")
            .replace("usage_monitor_enabled = true\n", "");
        assert!(parse_installed_config(missing.into_bytes()).is_err());
        let malformed = String::from_utf8(installed_config("codex", true, false))
            .expect("UTF-8 config")
            .replace(
                "codexbar_fallback_enabled = false",
                "codexbar_fallback_enabled = \"false\"",
            );
        assert!(parse_installed_config(malformed.into_bytes()).is_err());
    }

    #[test]
    fn installed_discord_notification_requires_a_guard_and_a_plain_channel_id() {
        let with = |extra: &str| {
            String::from_utf8(installed_config("codex", true, false))
                .expect("UTF-8 config")
                .replace(
                    "usage_stop_remaining_percent = 20\n",
                    &format!("usage_stop_remaining_percent = 20\n{extra}"),
                )
                .into_bytes()
        };
        let config = parse_installed_config(with(
            "discord_notice_enabled = true\ndiscord_channel_id = \"123456789012345678\"\n",
        ))
        .expect("Discord config");
        assert!(config.discord_notice_enabled);
        assert_eq!(
            config.discord_channel_id.as_deref(),
            Some("123456789012345678")
        );

        // A render from before 0.17.0 keeps Discord on, drops the webhook name and waits for a
        // channel ID.
        let legacy = parse_installed_config(with(
            "discord_notice_enabled = true\ndiscord_webhook_url_env = \"HIVE_DISCORD_WEBHOOK_URL\"\n",
        ))
        .expect("legacy Discord config");
        assert!(legacy.discord_notice_enabled);
        assert!(legacy.discord_channel_id.is_none());
        // The project harness carries only the usage-monitor channel; other categories have no
        // route without the user setup.
        assert_eq!(
            config.discord_route(crate::discord::DiscordCategory::Mediation),
            (false, None)
        );
        assert_eq!(
            config.discord_route(crate::discord::DiscordCategory::UsageMonitor),
            (true, Some("123456789012345678"))
        );

        for invalid in [
            "discord_notice_enabled = true\ndiscord_channel_id = \"HIVE_DISCORD_WEBHOOK_URL\"\n",
            "discord_notice_enabled = true\ndiscord_channel_id = \"1234\"\n",
            "discord_channel_id = \"123456789012345678\"\n",
        ] {
            assert!(parse_installed_config(with(invalid)).is_err(), "{invalid}");
        }
    }

    /// OV170-060: one bot, one default channel, and an own channel only for split categories.
    /// A pre-OV170-060 single `channel_id` becomes the default, so nothing moves.
    #[test]
    fn effective_discord_routes_each_category_through_the_user_layout() {
        use crate::discord::DiscordCategory::{self, Decision, Loop, Mediation, UsageMonitor};
        let user = temporary_target();
        write_global_config(user.path(), 20);
        let global_path = user.path().join(".hive/config/user-setup.yml");
        let mut global: Value = serde_yaml::from_slice(&fs::read(&global_path).unwrap()).unwrap();
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("codex", true, false),
        )
        .unwrap();
        let target = PinnedTarget::open(project.path()).unwrap();
        let effective = |global: &Value| {
            fs::write(&global_path, serde_yaml::to_string(global).unwrap()).unwrap();
            read_effective_config(&target, Some(user.path()), None).unwrap()
        };

        // Enabled with nothing saved: not configured, and no token lookup or network call.
        global["usage_monitor"]["discord"]["enabled"] = json!(true);
        let none = effective(&global);
        for category in DiscordCategory::ALL {
            let (enabled, channel) = none.discord_route(category);
            assert_eq!((enabled, channel), (true, None));
            assert_eq!(
                crate::discord::notify_content_with(
                    enabled,
                    channel,
                    "notice",
                    |_| panic!("no token lookup"),
                    |_| panic!("no network call"),
                ),
                crate::discord::NotificationOutcome::ChannelNotConfigured
            );
        }

        // The legacy single channel: every category, including mediation, stays in it.
        global["usage_monitor"]["discord"]["channel_id"] = json!("100000000000000001");
        let legacy = effective(&global);
        for category in DiscordCategory::ALL {
            assert_eq!(
                legacy.discord_route(category),
                (true, Some("100000000000000001"))
            );
        }

        // The maintainer's layout: default `sessions`, usage monitor notices split out.
        let discord = &mut global["usage_monitor"]["discord"];
        discord.as_object_mut().unwrap().remove("channel_id");
        discord["default_channel_id"] = json!("100000000000000001");
        discord["layout"] = json!("split");
        discord["category_channels"] = json!({"usage-monitor": "200000000000000002"});
        let partial = effective(&global);
        assert_eq!(
            partial.discord_route(UsageMonitor),
            (true, Some("200000000000000002"))
        );
        for category in [Loop, Decision, Mediation] {
            assert_eq!(
                partial.discord_route(category),
                (true, Some("100000000000000001"))
            );
        }

        // Every category split out: five channels.
        let discord = &mut global["usage_monitor"]["discord"];
        discord["category_channels"] = json!({"usage-monitor": "200000000000000002",
            "loop": "300000000000000003", "decision": "400000000000000004",
            "mediation": "500000000000000005"});
        let full = effective(&global);
        for (category, id) in [
            (UsageMonitor, "200000000000000002"),
            (Loop, "300000000000000003"),
            (Decision, "400000000000000004"),
            (Mediation, "500000000000000005"),
        ] {
            assert_eq!(full.discord_route(category), (true, Some(id)));
        }
    }

    #[test]
    fn an_installed_disable_warns_about_missing_usage_and_holds_nothing() {
        for host in ["claude", "antigravity"] {
            let directory = temporary_target();
            let config = directory.path().join(".hive/config");
            fs::create_dir_all(&config).expect("config directory");
            fs::write(
                config.join("harness.toml"),
                installed_config(host, false, false),
            )
            .expect("installed config");
            let result = check(&CheckArguments {
                target: directory.path().to_owned(),
                binding: ParsedBinding {
                    session_id: format!("{host}-session"),
                    process_id: 7,
                },
                account_digest: None,
                user_root: None,
                host: None,
            })
            .expect("installed disable still checks exhaustion");

            assert_eq!(result.code, "hive.usage-observation-warning");
            assert_eq!(result.exit_code, 0);
            assert_eq!(result.data.unwrap()["threshold_enabled"], false);
        }
    }

    #[test]
    fn installed_disable_dominates_current_session_enable() {
        let loaded = LoadedControl {
            relative: std::path::PathBuf::from("control.json"),
            snapshot: FileSnapshot::Missing,
            control: Some(SessionControl {
                schema_version: 1,
                host_scope: "codex".to_owned(),
                session_id_digest:
                    "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        .to_owned(),
                process_id: 1,
                threshold_enabled: true,
                revision: 1,
            }),
            state: OverrideState::Current,
        };
        assert!(!effective_enabled(&loaded, false));
        assert!(effective_enabled(&loaded, true));
    }

    /// UM-2: a changed threshold applies to the next automatic start; the session's own request
    /// passes before and after. The control file of an earlier Hive is still read.
    #[test]
    fn a_threshold_change_applies_to_the_next_automatic_start() {
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).expect("config directory");
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("claude", true, false),
        )
        .expect("project config");
        let parsed = ParsedBinding {
            session_id: "threshold-recheck".to_owned(),
            process_id: 1,
        };
        let bound = bind_session(&parsed, "claude");
        write_windows(project.path(), &bound, Some(50.0), Some(90.0));
        let old = project.path().join(control_path(&bound));
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(
            &old,
            serde_json::to_vec(&json!({"schema_version":1,"host_scope":"claude",
                "session_id_digest":bound.session_digest,"process_id":1,"threshold_enabled":true,
                "reset_guard_disabled":true,"zero_quota_disabled":true,"revision":2}))
            .unwrap(),
        )
        .unwrap();
        let arguments = CheckArguments {
            target: project.path().to_owned(),
            binding: parsed,
            account_digest: None,
            user_root: None,
            host: Some("claude".to_owned()),
        };
        for (threshold, held) in [(60, true), (10, false), (50, true), (49, false)] {
            set_threshold(&ThresholdArguments {
                target: Some(project.path().to_owned()),
                user_root: None,
                remaining_percent: threshold,
                host: None,
                window: None,
                native_direction: None,
                native_value: None,
            })
            .expect("threshold update");
            let result = check(&arguments).expect("check");
            assert_eq!((result.code, result.exit_code), ("hive.usage-allowed", 0));
            let refusal = super::auto_mode::automatic_refusal(&result, false);
            assert_eq!(refusal.is_some(), held, "{threshold}: {refusal:?}");
            if let Some(refusal) = refusal {
                assert!(
                    refusal.starts_with("hive.usage-auto-threshold"),
                    "{refusal}"
                );
            }
        }
    }

    #[test]
    fn user_policy_uses_global_switch_and_only_raises_a_project_threshold() {
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).expect("project config directory");
        let installed = String::from_utf8(installed_config("codex", true, false))
            .expect("UTF-8 config")
            .replace(
                "interface_language = \"en\"\n",
                "interface_language = \"en\"\nproject_identity = \"project-a\"\n",
            );
        fs::write(config_dir.join("harness.toml"), installed).expect("project config");
        let user = temporary_target();
        let user_config = user.path().join(".hive/config");
        fs::create_dir_all(&user_config).expect("user config directory");
        fs::write(
            user_config.join("user-setup.yml"),
            br"schema_version: 1
interface_language: ko
wiki:
  enabled: true
  language: ko
  backend: markdown
profile:
  contexts:
    - non-developer
persona:
  id: balanced
selected_hosts:
  - codex
skills:
  mode: all
update_check:
  enabled: false
usage_monitor:
  enabled: true
  threshold_remaining_percent: 23
  codexbar_fallback_enabled: false
  project_overrides:
    project-a: 61
  discord:
    enabled: false
    request_privacy: summary
    message_fields:
      - project
      - remaining-usage
",
        )
        .expect("user setup");
        let target = PinnedTarget::open(project.path()).expect("project target");
        let effective =
            read_effective_config(&target, Some(user.path()), None).expect("effective policy");

        assert!(effective.threshold_enabled);
        assert_eq!(effective.threshold, 61);
        assert_eq!(effective.interface_language, "ko");
    }

    #[test]
    fn configured_project_accepts_an_earlier_threshold_but_non_hive_targets_stay_inactive() {
        let user = temporary_target();
        write_global_config(user.path(), 20);

        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).expect("project config directory");
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("codex", true, false),
        )
        .expect("project config");
        let changed = set_threshold(&ThresholdArguments {
            target: Some(project.path().to_owned()),
            user_root: None,
            remaining_percent: 40,
            host: None,
            window: None,
            native_direction: None,
            native_value: None,
        })
        .expect("configured project threshold");
        assert_eq!(changed.code, "hive.usage-threshold-updated");
        let configured = PinnedTarget::open(project.path()).expect("configured project");
        let effective = read_effective_config(&configured, Some(user.path()), None)
            .expect("configured effective threshold");
        assert_eq!(effective.threshold, 40);
        assert!(effective.target_class.is_configured());

        for with_agents in [false, true] {
            let target = temporary_target();
            if with_agents {
                fs::write(target.path().join("AGENTS.md"), b"# Custom project\n")
                    .expect("custom AGENTS");
            }
            let binding = ParsedBinding {
                session_id: format!("non-hive-{with_agents}"),
                process_id: 7,
            };
            let shown = status(&StatusArguments {
                target: target.path().to_owned(),
                binding: binding.clone(),
                user_root: Some(user.path().to_owned()),
                host: Some("codex".to_owned()),
            })
            .expect("inactive status");
            // OV170-318: the user-wide setup judges a folder that is not a Hive project.
            assert_eq!(shown.code, "hive.usage-status");
            let checked = check(&CheckArguments {
                target: target.path().to_owned(),
                binding: binding.clone(),
                account_digest: None,
                user_root: Some(user.path().to_owned()),
                host: Some("codex".to_owned()),
            })
            .expect("inactive check");
            assert_ne!(checked.code, "hive.usage-not-configured");
            let bare = temporary_target();
            let unset = check(&CheckArguments {
                target: bare.path().to_owned(),
                binding: binding.clone(),
                account_digest: None,
                user_root: None,
                host: Some("codex".to_owned()),
            })
            .expect("a folder without any setup");
            assert_eq!(unset.code, "hive.usage-not-configured");
            assert!(!bare.path().join(".hive").exists());
            control_session(&SessionArguments {
                target: target.path().to_owned(),
                binding,
                user_root: Some(user.path().to_owned()),
                host: Some("codex".to_owned()),
                action: SessionAction::Disable,
                confirm_disable: true,
            })
            .expect("this session's check can be switched off anywhere");
            assert!(set_threshold(&ThresholdArguments {
                target: Some(target.path().to_owned()),
                user_root: None,
                remaining_percent: 40,
                host: None,
                window: None,
                native_direction: None,
                native_value: None,
            })
            .is_err());
            assert!(!target.path().join(".hive").exists());
        }
    }

    #[test]
    fn session_control_uses_the_exact_target_despite_an_unrelated_graph_pointer() {
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).expect("project config directory");
        fs::write(
            config_dir.join("harness.toml"),
            installed_config("codex", true, false),
        )
        .expect("project config");
        let stale_pointer = project.path().join(".hive/runs/other-run/graph/CURRENT.md");
        fs::create_dir_all(stale_pointer.parent().expect("graph parent"))
            .expect("graph parent directory");
        fs::write(&stale_pointer, b"foreign stale graph pointer\n").expect("stale pointer");

        let binding = ParsedBinding {
            session_id: "current-session".to_owned(),
            process_id: 7,
        };
        let result = control_session(&SessionArguments {
            target: project.path().to_owned(),
            binding: binding.clone(),
            user_root: None,
            host: Some("codex".to_owned()),
            action: SessionAction::Disable,
            confirm_disable: true,
        })
        .expect("exact target session control");
        assert_eq!(result.code, "hive.usage-session-disabled");
        assert_eq!(
            status(&StatusArguments {
                target: project.path().to_owned(),
                binding,
                user_root: None,
                host: Some("codex".to_owned()),
            })
            .expect("exact target status")
            .data
            .as_ref()
            .map(|data| &data["threshold_enabled"]),
            Some(&json!(false))
        );
        assert_eq!(
            fs::read(&stale_pointer).expect("stale pointer after control"),
            b"foreign stale graph pointer\n"
        );
    }

    #[test]
    fn source_workspace_uses_the_global_policy_without_source_runtime_files() {
        let user = temporary_target();
        write_global_config(user.path(), 5);
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").expect("source marker");
        let shown = status(&StatusArguments {
            target: source.path().to_owned(),
            binding: ParsedBinding {
                session_id: "source-session".to_owned(),
                process_id: 9,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("codex".to_owned()),
        })
        .expect("source global status");
        assert_eq!(shown.code, "hive.usage-status");
        assert_eq!(
            shown
                .data
                .as_ref()
                .map(|data| &data["threshold_remaining_percent"]),
            Some(&json!(5))
        );
        assert!(!source.path().join(".hive").exists());
    }

    fn claude_user_root() -> tempfile::TempDir {
        let user = temporary_target();
        write_global_config(user.path(), 20);
        let path = user.path().join(".hive/config/user-setup.yml");
        let mut global: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        global["selected_hosts"] = json!(["claude"]);
        fs::write(&path, serde_yaml::to_string(&global).unwrap()).unwrap();
        user
    }

    fn status_line_input(session: &str, workspace: &Path, used: Option<(f64, f64)>) -> Vec<u8> {
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let mut input = json!({
            "session_id": session,
            "version": "2.1.0",
            "workspace": {"project_dir": workspace.to_str().unwrap()},
        });
        if let Some((session_used, weekly_used)) = used {
            input["rate_limits"] = json!({
                "five_hour": {"used_percentage": session_used, "resets_at": reset},
                "seven_day": {"used_percentage": weekly_used, "resets_at": reset},
            });
        }
        serde_json::to_vec(&input).unwrap()
    }

    fn capture_from(user: &Path, input: &[u8]) -> Result<ActionResult, AdapterError> {
        capture_and_settle(
            &CaptureArguments {
                host: "claude".into(),
                target: None,
                target_from_stdin: true,
                user_root: Some(user.into()),
            },
            Some(user),
            input,
        )
    }

    fn source_check(source: &Path, user: &Path, session: &str) -> CheckArguments {
        CheckArguments {
            target: source.into(),
            binding: ParsedBinding {
                session_id: session.into(),
                process_id: 41,
            },
            account_digest: None,
            user_root: Some(user.into()),
            host: Some("claude".into()),
        }
    }

    /// OV170-240 A1: a capture that leaves out the weekly limit keeps the session's measured
    /// crossing, and does not carry a value above the line.
    #[test]
    fn a_capture_that_leaves_out_a_limit_keeps_only_its_crossing() {
        for (session, weekly_used, kept) in [("low", 97.0, true), ("healthy", 30.0, false)] {
            // Two values of one second in one user root would contradict each other (OV170-332).
            let user = claude_user_root();
            let source = temporary_target();
            fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
            let full = status_line_input(session, source.path(), Some((10.0, weekly_used)));
            capture_from(user.path(), &full).unwrap();
            let mut partial: Value = serde_json::from_slice(&full).unwrap();
            partial["rate_limits"]
                .as_object_mut()
                .unwrap()
                .remove("seven_day");
            let recorded =
                capture_from(user.path(), &serde_json::to_vec(&partial).unwrap()).unwrap();
            let windows = &recorded.data.as_ref().unwrap()["windows"];
            let expected = if kept {
                json!(["session", "weekly"])
            } else {
                json!(["session"])
            };
            assert_eq!(*windows, expected, "{session}");
            let checked = check(&source_check(source.path(), user.path(), session)).unwrap();
            let block = &checked.data.as_ref().unwrap()["auto"]["block"];
            assert_eq!(block.is_object(), kept, "{:?}", checked.data);
            assert_eq!(checked.exit_code, 0);
        }
    }

    /// OV170-332: an idle session draws its old value again; it does not replace the newer one.
    #[test]
    #[allow(clippy::float_cmp)]
    fn an_idle_status_line_does_not_replace_a_newer_reading() {
        let user = claude_user_root();
        let folder = temporary_target();
        let now = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let reset = now() + 86_400;
        let draw = |session: &str, used: f64, api_ms: f64, running_ms: u64| {
            let input = json!({
                "session_id": session,
                "version": "2.1.0",
                "workspace": {"project_dir": folder.path().to_str().unwrap()},
                "cost": {"total_api_duration_ms": api_ms, "total_duration_ms": running_ms},
                "rate_limits": {"seven_day": {"used_percentage": used, "resets_at": reset}},
            });
            capture_from(user.path(), &serde_json::to_vec(&input).unwrap()).unwrap();
            let stored = crate::usage_tools::reading::read(user.path(), "claude").unwrap();
            (
                stored.limits["weekly"].remaining_percent,
                now() - stored.observed_at_unix_seconds,
            )
        };
        // The first sight of a session proves only that it has been running for ten minutes.
        let (left, age) = draw("old", 87.0, 5_000.0, 600_000);
        assert_eq!(left, 13.0);
        assert!((600..660).contains(&age), "{age}");
        assert_eq!(draw("new", 0.0, 900.5, 2_000).0, 100.0);
        assert_eq!(draw("old", 87.0, 5_000.0, 601_000).0, 100.0);
        // An answer that began five minutes ago is older than the other session's value.
        assert_eq!(draw("old", 87.0, 305_000.0, 602_000).0, 100.0);
    }

    /// OV170-329: an idle session draws its last value again. It is judged by what another screen
    /// measured since, lower or higher, and by its own value once that is the later one.
    #[test]
    fn an_idle_session_is_judged_by_the_later_measurement() {
        use crate::usage_tools::reading::{self, Limit, ToolReading};
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let reset = now + 86_400;
        let draw = |session: &str, left: f64, api_ms: u64| {
            let window = json!({"used_percentage": 100.0 - left, "resets_at": reset});
            let input = json!({
                "session_id": session,
                "version": "2.1.0",
                "workspace": {"project_dir": source.path().to_str().unwrap()},
                "cost": {"total_api_duration_ms": api_ms, "total_duration_ms": 3_600_000},
                "rate_limits": {
                    "five_hour": {"used_percentage": 10, "resets_at": now + 7_200},
                    "seven_day": window,
                },
            });
            capture_from(user.path(), &serde_json::to_vec(&input).unwrap()).unwrap();
            let checked = check(&source_check(source.path(), user.path(), session)).unwrap();
            assert_eq!(checked.code, "hive.usage-allowed", "{:?}", checked.data);
            checked.data.unwrap()["auto"]["block"]["window"]
                .as_str()
                .map(str::to_owned)
        };
        let elsewhere = |left: f64, age: u64| {
            let stored = ToolReading::new("claude", "claude-statusline", now - age)
                .with_limit(Limit::FiveHour, 90.0, now + 7_200)
                .with_limit(Limit::Weekly, left, reset);
            assert!(reading::write(user.path(), &stored, now).unwrap());
        };
        let held = Some("weekly".to_owned());
        assert_eq!(draw("idle", 30.0, 10_000), None);
        elsewhere(2.0, 1_500);
        assert_eq!(draw("idle", 30.0, 10_000), held);
        assert_eq!(draw("low", 2.0, 10_000), held);
        elsewhere(100.0, 1_200);
        assert_eq!(draw("low", 2.0, 10_000), None);
        // A new answer is the later measurement again.
        assert_eq!(draw("low", 2.0, 10_500), held);
    }

    /// OV170-329: a limit the host leaves out does not bring back a crossing from before a refill.
    #[test]
    fn a_left_out_limit_does_not_undo_a_refill() {
        use crate::usage_tools::reading::{self, Limit, ToolReading};
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        let full = status_line_input("one", source.path(), Some((10.0, 97.0)));
        let mut full: Value = serde_json::from_slice(&full).unwrap();
        full["cost"] = json!({"total_api_duration_ms": 5_000, "total_duration_ms": 600_000});
        capture_from(user.path(), &serde_json::to_vec(&full).unwrap()).unwrap();
        let reset = full["rate_limits"]["seven_day"]["resets_at"]
            .as_u64()
            .unwrap();
        let refill = ToolReading::new("claude", "claude-statusline", reset - 3_600 - 60)
            .with_limit(Limit::FiveHour, 90.0, reset)
            .with_limit(Limit::Weekly, 100.0, reset);
        assert!(reading::write(user.path(), &refill, reset - 3_600).unwrap());
        full["rate_limits"]
            .as_object_mut()
            .unwrap()
            .remove("seven_day");
        let recorded = capture_from(user.path(), &serde_json::to_vec(&full).unwrap()).unwrap();
        assert_eq!(recorded.data.unwrap()["windows"], json!(["session"]));
    }

    /// OV160-024: status-line input through to the exact words a person reads.
    #[test]
    fn claude_used_percent_reaches_the_screen_and_discord_in_the_same_direction() {
        use crate::user_setup::InterfaceLanguage;
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();

        // 3% used is 97% remaining: work continues and the screen says 3% used.
        let recorded = capture_from(
            user.path(),
            &status_line_input("direction", source.path(), Some((3.0, 3.0))),
        )
        .unwrap();
        let stored: serde_json::Value = serde_json::from_slice(
            &fs::read(user.path().join(&recorded.changed_paths[0])).unwrap(),
        )
        .unwrap();
        for window in stored["windows"].as_array().unwrap() {
            assert!((window["remaining_percent"].as_f64().unwrap() - 97.0).abs() < 1e-9);
        }
        let allowed = check(&source_check(source.path(), user.path(), "direction")).unwrap();
        assert_eq!(allowed.code, "hive.usage-allowed", "{:?}", allowed.data);
        let screen = crate::human_output::render(
            &json!({"action":"ShowUsageStatus","status":"success","exit_code":0,
                "code":"hive.usage-observed","message":"observed",
                "data":{"host":"claude","snapshot":{"windows":stored["windows"]}}}),
            InterfaceLanguage::Ko,
            "usage",
        );
        assert!(screen.contains("사용한 양(%): 3"), "{screen}");
        assert!(!screen.contains("남은 사용량"), "{screen}");

        // 97% used is 3% remaining: the request goes on and the notice names what is left.
        capture_from(
            user.path(),
            &status_line_input("direction", source.path(), Some((97.0, 97.0))),
        )
        .unwrap();
        let low = check(&source_check(source.path(), user.path(), "direction")).unwrap();
        assert_eq!((low.code, low.exit_code), ("hive.usage-allowed", 0));
        assert!(low.message.contains("3% left"), "{}", low.message);
        assert!(low.message.contains("work you asked for goes on as it is"));
        let notice = crate::discord::held_content(&crate::discord::HeldRunNotification {
            project_name: "project",
            host_scope: "claude",
            selected_window: "weekly",
            remaining_percent: low.data.as_ref().unwrap()["auto"]["block"]["remaining_percent"]
                .as_f64(),
            measured_at: 0,
            evidence_digest: "sha256:x",
            run_id: "run-1",
            request_summary: None,
            progress: None,
            request_privacy: "summary",
            interface_language: "ko",
            message_fields: &crate::discord::default_message_fields(),
        });
        assert!(
            notice.contains("📅 주간  ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ 3%"),
            "{notice}"
        );
    }

    /// The real Claude Code 2.1.358 input. Only the project folder and the reset times change:
    /// the first must exist and the second must lie ahead; their distance stays the real one.
    fn real_status_line_input(project: &Path) -> Value {
        let mut input: Value = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/usage-control/claude-statusline-2.1.358-input-2026-12-26.json"
        ))
        .unwrap();
        for folder in ["project_dir", "current_dir"] {
            assert!(input["workspace"][folder].is_string());
            input["workspace"][folder] = json!(project.to_str().unwrap());
        }
        let ahead = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let first = input["rate_limits"]["five_hour"]["resets_at"]
            .as_u64()
            .unwrap();
        for limit in ["five_hour", "seven_day"] {
            let real = input["rate_limits"][limit]["resets_at"].as_u64().unwrap();
            input["rate_limits"][limit]["resets_at"] = json!(ahead + (real - first));
        }
        input
    }

    /// OV170-180: what one input leaves behind on the production path: the stored windows, the
    /// context record, and how long before its arrival the shared reading was measured.
    fn status_line_outcome(input: &Value, project: &Path) -> Option<(Value, Value, bool)> {
        let user = claude_user_root();
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(project.join(".hive/config")).unwrap();
        fs::write(
            project.join(super::CONFIG_PATH),
            installed_config("claude", true, false),
        )
        .unwrap();
        let recorded = capture_from(user.path(), &serde_json::to_vec(input).unwrap()).ok()?;
        let json = |path: std::path::PathBuf| -> Value {
            fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or(Value::Null)
        };
        let capture = json(project.join(recorded.changed_paths.first()?));
        let context = fs::read_dir(project.join(".hive/runtime/orchestrator/context"))
            .ok()
            .and_then(|mut files| files.next())
            .map_or(Value::Null, |file| {
                json(file.unwrap().path())["reading"].clone()
            });
        let sessions = json(
            user.path()
                .join(".hive/runtime/usage-readings/tools/claude-sessions.json"),
        );
        let clock = sessions["sessions"]
            .as_object()
            .and_then(|sessions| sessions.values().next().cloned())
            .unwrap_or(Value::Null);
        // The session had run for 16.9 seconds, and its API time is known.
        let clocked = clock["api_ms"] == 0
            && clock["seen_at"].as_u64().unwrap_or(0)
                >= clock["measured_at"].as_u64().unwrap_or(0) + 16;
        Some((capture["windows"].clone(), context, clocked))
    }

    /// OV170-180: the real input gives the values Hive recorded on that day, and each field the
    /// parser uses matters: under another name the outcome is no longer the same.
    #[test]
    fn the_real_status_line_input_is_read_and_every_used_field_counts() {
        let root = temporary_target();
        let project = root.path().join("real");
        let input = real_status_line_input(&project);
        let expected = status_line_outcome(&input, &project).expect("the real input is recorded");
        let windows = expected.0.as_array().unwrap();
        assert_eq!(windows.len(), 2);
        for (window, name, left, limit) in [
            (&windows[0], "session", 71.0, "five_hour"),
            (&windows[1], "weekly", 56.0, "seven_day"),
        ] {
            assert_eq!(window["name"], name);
            assert_eq!(window["remaining_percent"], left);
            assert_eq!(
                window["resets_at_unix_seconds"],
                input["rate_limits"][limit]["resets_at"]
            );
        }
        assert_eq!(expected.1["tokens"], 67_814);
        assert_eq!(expected.1["context_window"], 1_000_000);
        assert_eq!(expected.1["used_percent"], 7.0);
        assert!(expected.2, "the session totals date the reading");

        for (index, (parent, field)) in [
            ("", "session_id"),
            ("", "version"),
            ("", "workspace"),
            ("", "rate_limits"),
            ("", "context_window"),
            ("", "cost"),
            ("/rate_limits", "five_hour"),
            ("/rate_limits", "seven_day"),
            ("/rate_limits/five_hour", "used_percentage"),
            ("/rate_limits/five_hour", "resets_at"),
            ("/rate_limits/seven_day", "used_percentage"),
            ("/rate_limits/seven_day", "resets_at"),
            ("/context_window", "total_input_tokens"),
            ("/context_window", "context_window_size"),
            ("/context_window", "used_percentage"),
            ("/cost", "total_api_duration_ms"),
            ("/cost", "total_duration_ms"),
        ]
        .into_iter()
        .enumerate()
        {
            let project = root.path().join(format!("renamed-{index}"));
            let mut renamed = input.clone();
            for folder in ["project_dir", "current_dir"] {
                renamed["workspace"][folder] = json!(project.to_str().unwrap());
            }
            let object = renamed
                .pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap();
            let value = object.remove(field).expect("a field of the real input");
            object.insert(format!("{field}_renamed"), value);
            assert_ne!(
                status_line_outcome(&renamed, &project).as_ref(),
                Some(&expected),
                "{parent}/{field}"
            );
        }
        // Either folder name is enough, so both must be gone before nothing is recorded.
        let mut renamed = input.clone();
        renamed["workspace"] = json!({"project": "x", "current": "x"});
        assert!(status_line_outcome(&renamed, &project).is_none());
    }

    /// OV170-180 (design test 78): the status line's `context_window` is kept for its session
    /// beside the slot record, a broken one is reported without failing the usage capture, and
    /// the usage record is the same either way.
    #[test]
    fn seventy_eight_statusline_context_is_recorded_beside_the_slot_record_only() {
        use hive_core::session_context::{context_file_name, SessionContextRecord};
        let user = claude_user_root();
        let root = temporary_target();
        let project = root.path().join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(project.join(".hive/config")).unwrap();
        fs::write(
            project.join(super::CONFIG_PATH),
            installed_config("claude", true, false),
        )
        .unwrap();
        let mut input = real_status_line_input(&project);
        let session = input["session_id"].as_str().unwrap().to_owned();
        let recorded = capture_from(user.path(), &serde_json::to_vec(&input).unwrap()).unwrap();
        let data = recorded.data.as_ref().unwrap();
        assert_eq!(data["session_context"]["recorded"], true, "{data}");
        let stored = project
            .join(".hive/runtime/orchestrator/context")
            .join(context_file_name(&session));
        let record: SessionContextRecord =
            serde_json::from_slice(&fs::read(&stored).unwrap()).unwrap();
        assert_eq!(record.source.as_str(), "claude.statusline");
        assert_eq!(record.reading.tokens, Some(67_814));
        assert_eq!(record.reading.context_window, Some(1_000_000));
        assert_eq!(record.reading.used_percent, Some(7.0));
        let capture = project.join(&recorded.changed_paths[0]);
        let windows = |path: &Path| {
            let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            value["windows"].clone()
        };
        let before = windows(&capture);
        input["context_window"] = json!("not an object");
        let broken = capture_from(user.path(), &serde_json::to_vec(&input).unwrap()).unwrap();
        let data = broken.data.as_ref().unwrap();
        assert_eq!(data["session_context"]["reason"], "shape-unknown", "{data}");
        assert_eq!(windows(&capture), before);
        // Without plan limits (an API-key session) the context is still recorded.
        input["context_window"] = json!({"total_input_tokens": 0, "context_window_size": 200_000, "used_percentage": null});
        input.as_object_mut().unwrap().remove("rate_limits");
        fs::remove_file(&stored).unwrap();
        let _ = capture_from(user.path(), &serde_json::to_vec(&input).unwrap());
        let record: SessionContextRecord =
            serde_json::from_slice(&fs::read(&stored).unwrap()).unwrap();
        assert_eq!(record.reading.used_percent, None);
    }

    /// OV170-245: a session in a linked worktree also measures for the main checkout, where
    /// worker slots are claimed; another session's own reading still does not count there.
    #[test]
    fn a_worktree_session_reading_also_serves_the_main_checkout() {
        let user = claude_user_root();
        let root = temporary_target();
        let main = root.path().join("main");
        let worktree = root.path().join("wt-1");
        fs::create_dir_all(main.join(".git/worktrees/wt-1")).unwrap();
        fs::create_dir_all(&worktree).unwrap();
        fs::write(main.join(".git/worktrees/wt-1/commondir"), "../..\n").unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", main.join(".git/worktrees/wt-1").display()),
        )
        .unwrap();
        for folder in [&main, &worktree] {
            fs::write(folder.join("hive-source.json"), b"{}\n").unwrap();
        }
        let recorded = capture_from(
            user.path(),
            &status_line_input("worktree-session", &worktree, Some((10.0, 30.0))),
        )
        .expect("worktree capture");
        assert_eq!(recorded.code, "hive.usage-capture-recorded");
        for folder in [&worktree, &main] {
            let allowed = check(&source_check(folder, user.path(), "worktree-session")).unwrap();
            assert_eq!(allowed.code, "hive.usage-allowed", "{:?}", allowed.data);
            assert_eq!(allowed.data.as_ref().unwrap()["selected_window"], "session");
        }
        // The desktop app names the main checkout as the project and the worktree as the folder.
        let mut input: Value = serde_json::from_slice(&status_line_input(
            "desktop-session",
            &main,
            Some((10.0, 30.0)),
        ))
        .unwrap();
        input["workspace"]["current_dir"] = json!(worktree.to_str().unwrap());
        capture_from(user.path(), &serde_json::to_vec(&input).unwrap()).unwrap();
        for folder in [&worktree, &main] {
            let allowed = check(&source_check(folder, user.path(), "desktop-session")).unwrap();
            assert_eq!(allowed.data.as_ref().unwrap()["selected_window"], "session");
        }
        // Only the user's shared reading answers for another session (OV170-329).
        let shared = ".hive/runtime/usage-readings/tools/claude.json";
        fs::remove_file(user.path().join(shared)).unwrap();
        let other = check(&source_check(&main, user.path(), "other-session")).unwrap();
        assert_ne!(other.data.as_ref().unwrap()["selected_window"], "session");
    }

    #[test]
    fn source_workspace_claude_capture_is_read_back_from_the_user_root() {
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        let recorded = capture_from(
            user.path(),
            &status_line_input("source-claude", source.path(), Some((10.0, 30.0))),
        )
        .expect("source capture");
        assert_eq!(recorded.code, "hive.usage-capture-recorded");
        assert_eq!(recorded.data.as_ref().unwrap()["runtime"], "user-root");
        assert!(recorded.changed_paths[0].starts_with(".hive/runtime/usage-readings/targets/"));
        assert!(!source.path().join(".hive").exists());
        // The same folder spelled with a trailing separator resolves to the same runtime.
        let mut spelled = source.path().as_os_str().to_owned();
        spelled.push(std::path::MAIN_SEPARATOR_STR);
        let allowed = check(&source_check(
            Path::new(&spelled),
            user.path(),
            "source-claude",
        ))
        .unwrap();
        assert_eq!(allowed.code, "hive.usage-allowed", "{:?}", allowed.data);
        // Measured usage at the threshold holds automatic work, never this request.
        capture_from(
            user.path(),
            &status_line_input("source-claude", source.path(), Some((85.0, 30.0))),
        )
        .unwrap();
        let low = check(&source_check(source.path(), user.path(), "source-claude")).unwrap();
        assert_eq!((low.code, low.exit_code), ("hive.usage-allowed", 0));
        assert_eq!(
            low.data.unwrap()["auto"]["reason_code"],
            "hive.usage-auto-threshold"
        );
        // An ordinary folder records nothing and is not a failure.
        let plain = temporary_target();
        let skipped = capture_from(
            user.path(),
            &status_line_input("plain", plain.path(), Some((1.0, 1.0))),
        )
        .unwrap();
        assert_eq!(skipped.code, "hive.usage-capture-not-configured");
        assert!(!plain.path().join(".hive").exists());
        assert!(!user
            .path()
            .join(".hive/runtime/usage-readings/claude/capture-failure.json")
            .exists());
    }

    #[test]
    fn antigravity_source_workspace_capture_and_missing_warning_use_provider_window_without_fallback(
    ) {
        let user = claude_user_root();
        let config_path = user.path().join(".hive/config/user-setup.yml");
        let mut global: Value = serde_yaml::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        global["selected_hosts"] = json!(["antigravity"]);
        fs::write(&config_path, serde_yaml::to_string(&global).unwrap()).unwrap();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        let mut args = source_check(source.path(), user.path(), "agy-session-1");
        args.host = Some("antigravity".to_owned());
        let missing = check(&args).unwrap();
        assert_eq!(missing.exit_code, 0);
        assert_eq!(missing.code, "hive.usage-observation-warning");
        let data = missing.data.as_ref().unwrap();
        assert_eq!(data["missing_windows"], json!(["provider"]));
        assert_eq!(
            data["fix_command"],
            "hive setup --scope user --section usage --antigravity-statusline preview"
        );
        assert!(missing
            .next_action
            .as_deref()
            .is_some_and(|action| action.contains("--antigravity-statusline preview")
                && !action.contains("fallback-install")));

        // Capture a valid Antigravity statusLine callback for the Hive source workspace.
        let payload = serde_json::to_vec(&json!({
            "conversation_id": "agy-session-1",
            "version": "1.5.21",
            "email": "user@example.invalid",
            "workspace": { "project_dir": source.path().to_string_lossy() },
            "quota": {
                "gemini-weekly": { "remaining_fraction": 0.8, "reset_time": "2030-01-01T00:00:00Z" }
            }
        }))
        .unwrap();
        let capture_args = CaptureArguments {
            host: "antigravity".to_owned(),
            target: None,
            target_from_stdin: true,
            user_root: Some(user.path().to_path_buf()),
        };
        let recorded =
            super::antigravity::capture_bytes(&capture_args, Some(user.path()), &payload).unwrap();
        assert_eq!(recorded.code, "hive.usage-capture-recorded");
        assert!(recorded.changed_paths[0].starts_with(".hive/runtime/usage-readings/targets/"));
        let allowed = check(&args).unwrap();
        assert_eq!(allowed.exit_code, 0);
        assert_eq!(allowed.code, "hive.usage-allowed");

        // An ordinary unconfigured folder records nothing and succeeds cleanly.
        let plain = temporary_target();
        let plain_payload = serde_json::to_vec(&json!({
            "conversation_id": "agy-plain",
            "version": "1.5.21",
            "email": "user@example.invalid",
            "workspace": { "project_dir": plain.path().to_string_lossy() },
            "quota": {
                "gemini-weekly": { "remaining_fraction": 0.8, "reset_time": "2030-01-01T00:00:00Z" }
            }
        }))
        .unwrap();
        let skipped =
            super::antigravity::capture_bytes(&capture_args, Some(user.path()), &plain_payload)
                .unwrap();
        assert_eq!(skipped.code, "hive.usage-capture-not-configured");
        assert!(!plain.path().join(".hive").exists());
    }

    #[test]
    fn missing_claude_measurement_warns_and_continues_with_windows_cause_and_fix() {
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        let args = source_check(source.path(), user.path(), "no-statusline");
        let result = check(&args).unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.code, "hive.usage-observation-warning");
        let data = result.data.as_ref().unwrap();
        assert_eq!(data["policy_schema_version"], 2);
        assert_eq!(data["policy_evaluated"], true);
        assert_eq!(data["missing_windows"], json!(["session", "weekly"]));
        assert_eq!(data["observation_cause"], "no-measurement");
        assert_eq!(data["fix_command"], "claude update");
        assert!(
            result.message.contains("session (5-hour), weekly"),
            "{}",
            result.message
        );
        assert!(result
            .next_action
            .as_deref()
            .is_some_and(|action| action.contains("--claude-statusline preview")
                && !action.contains("--confirm-session-disable")));
        assert!(data.get("discord_notification").is_none());
        // Status stays usable and a repeated check warns again instead of blocking.
        let shown = status(&StatusArguments {
            target: source.path().into(),
            binding: args.binding.clone(),
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap();
        assert_eq!(shown.exit_code, 0, "{}", shown.message);
        assert_eq!(check(&args).unwrap().code, "hive.usage-observation-warning");
        assert!(!source.path().join(".hive").exists());
    }

    #[test]
    fn rejected_capture_reason_is_kept_and_named_by_warning_and_status() {
        let user = claude_user_root();
        let source = temporary_target();
        fs::write(source.path().join("hive-source.json"), b"{}\n").unwrap();
        let rejected = capture_from(
            user.path(),
            &status_line_input("first-turn", source.path(), None),
        );
        assert!(rejected.is_err());
        let record = user
            .path()
            .join(".hive/runtime/usage-readings/claude/capture-failure.json");
        let stored: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        assert_eq!(stored["reason"], "rate-limits-unavailable");
        assert!(!fs::read_to_string(&record).unwrap().contains("first-turn"));
        let args = source_check(source.path(), user.path(), "first-turn");
        let warned = check(&args).unwrap();
        let data = warned.data.as_ref().unwrap();
        assert_eq!(data["observation_cause"], "capture-failed");
        assert_eq!(data["capture_failure"]["reason"], "rate-limits-unavailable");
        assert!(warned.message.contains("rate-limits-unavailable"));
        let shown = status(&StatusArguments {
            target: source.path().into(),
            binding: args.binding.clone(),
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap();
        assert_eq!(
            shown.data.unwrap()["claude_capture_failure"]["reason"],
            "rate-limits-unavailable"
        );
        // An unconfigured source host is named too, without breaking anything.
        let malformed = capture_from(user.path(), b"{not json");
        assert!(malformed.is_err());
        let stored: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        assert_eq!(stored["reason"], "statusline-input-invalid");
        // A later valid capture clears the failure.
        capture_from(
            user.path(),
            &status_line_input("first-turn", source.path(), Some((5.0, 5.0))),
        )
        .unwrap();
        assert!(!record.exists());
        assert_eq!(check(&args).unwrap().code, "hive.usage-allowed");
    }

    #[test]
    fn fallback_consent_controls_every_host_without_changing_native_results() {
        // Antigravity never uses a third-party fallback, even with consent (Google's terms).
        let calls = Cell::new(0);
        assert_eq!(
            native_then_consented_fallback(
                UsageHost::Antigravity,
                Err::<u8, _>(SensorError::Unsupported),
                true,
                || {
                    calls.set(calls.get() + 1);
                    Ok(7)
                },
            ),
            Err(SensorError::Unsupported)
        );
        assert_eq!(calls.get(), 0);
        for host in [UsageHost::Codex, UsageHost::Claude] {
            let calls = Cell::new(0);
            assert_eq!(
                native_then_consented_fallback(host, Ok(5), true, || {
                    calls.set(calls.get() + 1);
                    Ok(7)
                }),
                Ok(5)
            );
            assert_eq!(calls.get(), 0);

            assert_eq!(
                native_then_consented_fallback(
                    host,
                    Err::<u8, _>(SensorError::Unsupported),
                    false,
                    || {
                        calls.set(calls.get() + 1);
                        Ok(7)
                    },
                ),
                Err(SensorError::Unsupported)
            );
            assert_eq!(calls.get(), 0);

            assert_eq!(
                native_then_consented_fallback(
                    host,
                    Err::<u8, _>(SensorError::Unsupported),
                    true,
                    || {
                        calls.set(calls.get() + 1);
                        Ok(7)
                    },
                ),
                Ok(7)
            );
            assert_eq!(calls.get(), 1);
        }
    }

    #[test]
    fn claude_capture_integrity_errors_preserve_class_and_never_fallback() {
        let session_id = "claude-session";
        let current = binding(session_id);

        let mut wrong_provider = valid_capture(&current);
        wrong_provider["host_scope"] = json!("codex");
        let mut wrong_session = valid_capture(&current);
        wrong_session["session_id_digest"] =
            json!("sha256:0000000000000000000000000000000000000000000000000000000000000000");
        let mut stale = valid_capture(&current);
        stale["received_at_unix_seconds"] = json!(800);
        stale["received_at_unix_millis"] = json!(800_000);
        stale["expires_at_unix_seconds"] = json!(920);
        let mut regressed_clock = valid_capture(&current);
        regressed_clock["received_at_unix_millis"] = json!(800_000);
        let mut wrong_windows = valid_capture(&current);
        wrong_windows["windows"][0]["name"] = json!("daily");
        let mut duplicate_windows = valid_capture(&current);
        duplicate_windows["windows"] = json!([
            {
                "name": "session",
                "window_minutes": 300,
                "remaining_percent": 75.0,
                "resets_at_unix_seconds": 2_000,
            },
            {
                "name": "session",
                "window_minutes": 300,
                "remaining_percent": 74.0,
                "resets_at_unix_seconds": 2_000,
            }
        ]);
        let valid_bytes =
            serde_json::to_string(&valid_capture(&current)).expect("capture should encode");
        let duplicate_json = valid_bytes.replacen(
            "\"schema_version\":1",
            "\"schema_version\":1,\"schema_version\":1",
            1,
        );

        for (bytes, expected) in [
            (
                serde_json::to_vec(&wrong_provider).expect("fixture should encode"),
                SensorError::WrongProvider,
            ),
            (
                serde_json::to_vec(&wrong_session).expect("fixture should encode"),
                SensorError::WrongSession,
            ),
            (
                serde_json::to_vec(&stale).expect("fixture should encode"),
                SensorError::Stale,
            ),
            (
                serde_json::to_vec(&regressed_clock).expect("fixture should encode"),
                SensorError::AmbiguousData,
            ),
            (
                serde_json::to_vec(&wrong_windows).expect("fixture should encode"),
                SensorError::WrongWindows,
            ),
            (
                serde_json::to_vec(&duplicate_windows).expect("fixture should encode"),
                SensorError::WrongWindows,
            ),
            (duplicate_json.into_bytes(), SensorError::DuplicateData),
            (
                vec![b' '; MAX_CONTROL_BYTES + 1],
                SensorError::OutputTooLarge,
            ),
        ] {
            assert_no_fallback(read_capture_bytes(session_id, Some(&bytes)), expected);
        }
    }

    #[test]
    fn claude_allowlisted_native_errors_fallback_once() {
        let session_id = "claude-session";
        let current = binding(session_id);
        let mut unsupported = valid_capture(&current);
        unsupported["schema_version"] = json!(2);
        let cases = [
            read_capture_bytes(session_id, None),
            read_capture_bytes(session_id, Some(b"{")),
            read_capture_bytes(
                session_id,
                Some(&serde_json::to_vec(&unsupported).expect("unsupported fixture should encode")),
            ),
        ];

        for native in cases {
            let calls = Cell::new(0);
            let result = native_then_fallback(UsageHost::Claude, native, || {
                calls.set(calls.get() + 1);
                Err::<NormalizedSnapshot, _>(SensorError::Unavailable)
            });
            assert_eq!(
                result,
                Err(SensorError::FallbackRequired(UsageHost::Claude))
            );
            assert_eq!(calls.get(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_claude_capture_fails_closed_without_fallback() {
        use std::os::unix::fs::symlink;

        let directory = temporary_target();
        let binding = binding("claude-session");
        let relative =
            claude_capture_path(&binding.session_digest).expect("capture path should resolve");
        let path = directory.path().join(&relative);
        fs::create_dir_all(path.parent().expect("capture parent should exist"))
            .expect("capture parent should be created");
        let external = directory.path().join("external-capture.json");
        fs::write(&external, b"{}").expect("external fixture should be written");
        symlink(&external, &path).expect("capture symlink should be created");
        let target = PinnedTarget::open(directory.path()).expect("target should pin");
        let native =
            read_claude_capture_snapshot(&target, &binding, UNIX_EPOCH + Duration::from_secs(NOW));

        assert_no_fallback(native, SensorError::FilesystemSafety);
        assert!(external.exists());
    }

    fn status_input(rate_limits: &Value) -> super::ClaudeStatusInput {
        serde_json::from_value(json!({
            "session_id": "gateway-session",
            "version": "2.1.284",
            "rate_limits": rate_limits,
        }))
        .expect("status-line input parses")
    }

    /// Status-line input to the normalized snapshot the check reads, through the stored capture.
    fn spend_snapshot(rate_limits: &Value) -> Result<NormalizedSnapshot, SensorError> {
        let capture = super::normalize_claude_capture(
            &status_input(rate_limits),
            NOW,
            u128::from(NOW) * 1_000,
        )
        .expect("status-line input normalizes");
        read_capture_bytes(
            "gateway-session",
            Some(&serde_json::to_vec(&capture).expect("capture serializes")),
        )
    }

    fn spend_decision(snapshot: &NormalizedSnapshot) -> hive_core::usage_policy::UsageDecision {
        let policy = hive_core::usage_policy::UsagePolicy::new(
            snapshot.sensor_id.clone(),
            snapshot.sensor_version.clone(),
            snapshot.provider.clone(),
            snapshot.account_digest.clone(),
        );
        hive_core::usage_policy::evaluate_usage(&policy, &snapshot.core_snapshots(), &[], 1_000)
    }

    // Plan test 77 (1/3): the official documentation example, a spend limit next to the cadence
    // windows. The dollar fields and `period` are accepted and not read.
    #[test]
    fn seventy_seven_spend_limit_is_its_own_provider_window() {
        use hive_core::usage_policy::UsageDecision;
        let rate_limits = json!({
            "five_hour": {"used_percentage": 23.5, "resets_at": 5_000},
            "seven_day": {"used_percentage": 41.2, "resets_at": 9_000},
            "spend_limit": {"used_percentage": 62.8, "resets_at": 7_000,
                "used_usd": 314.12, "limit_usd": 500, "period": "monthly"},
        });
        let capture = super::normalize_claude_capture(&status_input(&rate_limits), NOW, 1_000_000)
            .expect("normalizes");
        let stored = serde_json::to_value(&capture).expect("capture serializes");
        assert_eq!(stored["windows"][2]["name"], "provider");
        assert!(stored["windows"][2].get("window_minutes").is_none());
        assert!(stored["windows"][2].get("used_usd").is_none());

        let snapshot = spend_snapshot(&rate_limits).expect("capture reads");
        assert_eq!(snapshot.windows.len(), 3);
        let spend = &snapshot.windows[2];
        assert_eq!(
            (spend.name, spend.quota_pool, spend.window_minutes),
            ("provider", Some(super::CLAUDE_SPEND_LIMIT_POOL), None)
        );
        assert!((spend.remaining_percent - 37.2).abs() < 1e-9);
        assert_eq!(spend.resets_at, 7_000);
        assert!(matches!(spend_decision(&snapshot), UsageDecision::Allow(_)));

        // Gateway shape with only the spend limit and low headroom: no WrongWindows, it blocks.
        let gateway = spend_snapshot(&json!({
            "spend_limit": {"used_percentage": 95.0, "resets_at": 7_000},
        }))
        .expect("spend-only capture reads");
        assert_eq!(gateway.windows.len(), 1);
        assert!(matches!(
            spend_decision(&gateway),
            UsageDecision::Block(block) if block.window == hive_core::usage_policy::UsageWindow::Provider
        ));
    }

    // Plan test 77 (2/3): use past 100% is exhaustion, never a format error.
    #[test]
    fn seventy_seven_spend_limit_over_one_hundred_is_exhausted() {
        use hive_core::usage_policy::{UsageDecision, UsageWindow};
        let snapshot = spend_snapshot(&json!({
            "five_hour": {"used_percentage": 10.0, "resets_at": 5_000},
            "spend_limit": {"used_percentage": 104.5, "resets_at": 7_000},
        }))
        .expect("overrun capture reads");
        let spend = snapshot.windows.last().expect("spend window");
        assert_eq!(spend.remaining_percent.to_bits(), 0.0_f64.to_bits());
        assert!(matches!(
            spend_decision(&snapshot),
            UsageDecision::Block(block) if block.window == UsageWindow::Provider
        ));
        // The cadence windows keep their 0..=100 contract.
        let error = super::normalize_claude_capture(
            &status_input(&json!({"five_hour": {"used_percentage": 104.5, "resets_at": 5_000}})),
            NOW,
            1_000_000,
        )
        .unwrap_err();
        assert!(matches!(error, AdapterError::Input(_)));
        // Negative, non-numeric or stale spend input fails closed.
        for spend_limit in [
            json!({"used_percentage": -1.0, "resets_at": 7_000}),
            json!({"used_percentage": "62", "resets_at": 7_000}),
            json!({"used_percentage": 62.0}),
        ] {
            let parsed = serde_json::from_value::<super::ClaudeStatusInput>(json!({
                "session_id": "gateway-session", "version": "2.1.284",
                "rate_limits": {"spend_limit": spend_limit},
            }));
            assert!(
                parsed.is_err()
                    || super::normalize_claude_capture(&parsed.unwrap(), NOW, 1_000_000).is_err()
            );
        }
        let stale = super::normalize_claude_capture(
            &status_input(&json!({"spend_limit": {"used_percentage": 10.0, "resets_at": NOW}})),
            NOW,
            1_000_000,
        )
        .unwrap_err();
        assert!(matches!(stale, AdapterError::Input(_)));
    }

    // Plan test 77 (3/3): before Claude Code 2.1.251 there is no `spend_limit`; behavior and the
    // stored capture are unchanged. A stored spend window of the wrong shape fails closed.
    #[test]
    fn seventy_seven_absent_spend_limit_keeps_the_existing_behavior() {
        let rate_limits = json!({
            "five_hour": {"used_percentage": 23.5, "resets_at": 5_000},
            "seven_day": {"used_percentage": 41.2, "resets_at": 9_000},
        });
        let capture = super::normalize_claude_capture(&status_input(&rate_limits), NOW, 1_000_000)
            .expect("normalizes");
        let stored = serde_json::to_value(&capture).expect("capture serializes");
        assert_eq!(stored["windows"][0]["window_minutes"], 300);
        assert_eq!(stored["windows"][1]["window_minutes"], 10_080);
        let snapshot = spend_snapshot(&rate_limits).expect("capture reads");
        assert_eq!(
            snapshot
                .windows
                .iter()
                .map(|window| (window.name, window.quota_pool))
                .collect::<Vec<_>>(),
            [("session", None), ("weekly", None)]
        );
        assert!(
            super::normalize_claude_capture(&status_input(&json!({})), NOW, 1_000_000).is_err()
        );

        let binding = binding("claude-session");
        for window in [
            json!({"name":"provider","window_minutes":300,"remaining_percent":50.0,"resets_at_unix_seconds":5_000}),
            json!({"name":"session","remaining_percent":50.0,"resets_at_unix_seconds":5_000}),
        ] {
            let mut capture = valid_capture(&binding);
            capture["windows"] = json!([window]);
            assert_eq!(
                read_capture_bytes(
                    "claude-session",
                    Some(&serde_json::to_vec(&capture).unwrap())
                ),
                Err(SensorError::WrongWindows)
            );
        }
    }
}

#[cfg(test)]
mod tool_floor_capture_tests {
    use super::tests::{installed_config, write_global_config};
    use super::*;
    use serde_json::Value;
    use std::fs;

    fn target() -> tempfile::TempDir {
        let work = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root")
            .join("tests/work");
        fs::create_dir_all(&work).expect("owned test work directory");
        tempfile::Builder::new()
            .prefix("hive-tool-floor-")
            .tempdir_in(work)
            .expect("temporary target")
    }

    fn select(user: &Path, hosts: &[&str]) {
        let path = user.join(".hive/config/user-setup.yml");
        let mut global: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        global["selected_hosts"] = json!(hosts);
        fs::write(&path, serde_yaml::to_string(&global).unwrap()).unwrap();
    }

    fn input(workspace: &Path) -> Vec<u8> {
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        serde_json::to_vec(&json!({
            "session_id": "spec5-session",
            "version": "2.1.0",
            "workspace": {"project_dir": workspace.to_str().unwrap()},
            "rate_limits": {
                "five_hour": {"used_percentage": 40.0, "resets_at": reset},
                "seven_day": {"used_percentage": 85.0, "resets_at": reset},
            },
        }))
        .unwrap()
    }

    /// Spec 5 (OV170-053 fix 3): the real PC had codex+claude+antigravity selected and a
    /// Codex-primary project, and every capture failed with `host-not-enabled`.
    #[test]
    fn spec5_claude_capture_accepts_any_selected_claude_host_with_codex_claude_antigravity() {
        let user = target();
        let project = target();
        write_global_config(user.path(), 20);
        select(user.path(), &["codex", "claude", "antigravity"]);
        let config = project.path().join(".hive/config");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("harness.toml"),
            installed_config("codex", true, false),
        )
        .unwrap();
        let arguments = CaptureArguments {
            host: "claude".into(),
            target: None,
            target_from_stdin: true,
            user_root: Some(user.path().into()),
        };
        let recorded = capture_and_settle(&arguments, Some(user.path()), &input(project.path()))
            .expect("a selected Claude host records in a Codex-primary project");
        assert_eq!(recorded.code, "hive.usage-capture-recorded");
        assert!(
            capture_failure::read(Some(user.path()), &target_scope_digest(project.path()))
                .is_none()
        );
        // The per-tool user-level reading names the source and both limits.
        let reading = crate::usage_tools::reading::read(user.path(), "claude").unwrap();
        assert_eq!(reading.source, "claude-statusline");
        assert_eq!(reading.limits.len(), 2);
        // A Claude host left out of the selection is still refused, with the stable reason.
        select(user.path(), &["codex", "antigravity"]);
        let Err(refused) =
            capture_and_settle(&arguments, Some(user.path()), &input(project.path()))
        else {
            panic!("an unselected Claude host must be refused");
        };
        assert_eq!(capture_failure::reason_code(&refused), "host-not-enabled");
    }

    // Plan test 76: the check answer shows per-model limits only when the reading has some.
    #[test]
    fn seventy_six_check_answer_shows_model_limits_only_when_reported() {
        let window = usage::NormalizedWindow {
            name: "weekly",
            quota_pool: None,
            window_minutes: Some(10_080),
            remaining_percent: 24.5,
            resets_at: 9_500,
            recovery_signal: None,
        };
        let mut snapshot = usage::NormalizedSnapshot {
            sensor_id: "codex-app-server".to_owned(),
            sensor_version: "0.178.0".to_owned(),
            provider: "codex".to_owned(),
            account_digest: "digest".to_owned(),
            measured_at: 1_000,
            expires_at: 1_060,
            source_confidence: "local".to_owned(),
            windows: vec![window.clone()],
            recovery: None,
            model_windows: Vec::new(),
            model_windows_read: false,
        };
        let mut data = serde_json::Map::new();
        super::insert_model_windows(&mut data, None);
        super::insert_model_windows(&mut data, Some(&snapshot));
        assert!(data.is_empty());
        snapshot.model_windows.push(usage::ModelWindow {
            limit_id: "codex_bengalfox".to_owned(),
            limit_name: Some("GPT-5.3-Codex-Spark".to_owned()),
            model: Some("gpt-5.3-codex-spark".to_owned()),
            windows: vec![window],
            rate_limit_reached_type: None,
            spend_control_reached: false,
            unreadable: None,
        });
        super::insert_model_windows(&mut data, Some(&snapshot));
        assert_eq!(
            data["model_windows"],
            json!([{
                "limit_id": "codex_bengalfox",
                "limit_name": "GPT-5.3-Codex-Spark",
                "model": "gpt-5.3-codex-spark",
                "windows": [{"name": "weekly", "quota_pool": null, "window_minutes": 10_080,
                    "remaining_percent": 24.5, "resets_at": 9_500}],
                "rate_limit_reached_type": null,
            }])
        );
    }
}
