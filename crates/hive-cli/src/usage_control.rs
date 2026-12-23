mod antigravity;
mod auto_mode;
mod automatic;
#[cfg(test)]
pub(crate) use auto_mode::tests::{
    capture as write_test_capture, source_capture as write_test_source_capture,
    SESSION as TEST_SESSION,
};
pub(crate) use auto_mode::{wait_reset_guidance, LoopUsagePolicy, ModeView};
pub(crate) use automatic::{
    authorize_automatic_dispatch, automatic_check_host, refusal_parts, spend_hook_permit,
    usage_view, AutomaticAuthorization, AutomaticKind, AutomaticRequest, UsageView,
};
#[cfg(test)]
pub(crate) use relay::{relay_answer_for_test, relay_model_answer_for_test};
pub(crate) use relay::{RELAY_REQUIRED, RELAY_STEPS};
#[cfg(test)]
pub(crate) use tests::installed_config as test_installed_config;
mod capture_failure;
mod disabled;
mod exception;
mod held;
mod manual;
mod monitor;
mod notices;
mod observation_warning;
mod relay;
pub(crate) use manual::command as manual_usage_command;
mod token_accounting;
mod unmeasured;
pub(crate) use monitor::{evaluate_monitor_policy, monitor_policy, MonitorPolicy};
pub(crate) use unmeasured::after_setup as unmeasured_after_setup;

use super::{emit_action_result, ActionResult, Evidence};
use crate::run::{portable_relative_path, AdapterError, FileSnapshot, PinnedTarget};
use crate::usage;
use hive_core::sha256_digest;
use hive_core::usage_guard::{
    detect_usage_reset, evaluate_guarded_usage, evaluate_observation_only, evaluate_usage,
    evaluate_zero_quota, select_guarded_snapshots, GuardedWindow, UsageDecision, UsagePolicy,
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
Inspect or change the installed usage safeguard.

USAGE:
    hive usage show --host codex|claude|antigravity --user-root <dir> [--account-digest <sha256:...>] [--output json]
    hive usage enforce --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--account-digest <sha256:...>] [--user-root <dir>] [--output json]
    hive usage status --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--user-root <dir>] [--output json]
    hive usage threshold (--target <configured-project>|--user-root <home>) --remaining-percent <0..99> [--output json]
    hive usage threshold --user-root <home> --host <codex|claude|antigravity> --window <five-hour|weekly|all> (--stop-used-percent <1..100>|--stop-remaining-percent <0..99>) [--confirm] [--output json]
    hive usage session --target <dir> --session-id <id> --process-id <positive-u32> [--host codex|claude|antigravity] [--user-root <dir>] --action enable|disable|toggle|enable-reset-guard|disable-reset-guard|enable-zero-quota-guard|disable-zero-quota-guard [--confirm-session-disable] [--confirm-reset-guard-disable] [--confirm-zero-quota-guard-disable] [--output json]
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
struct EnforceArguments {
    target: PathBuf,
    binding: ParsedBinding,
    account_digest: Option<String>,
    user_root: Option<PathBuf>,
    host: Option<String>,
    run_id: Option<String>,
    /// Automatic work never reuses a verified monitor stop (OV170-172).
    automatic: bool,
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
    confirm_reset_guard_disable: bool,
    confirm_zero_quota_guard_disable: bool,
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
    pub(crate) guard_enabled: bool,
    pub(crate) codexbar_fallback_enabled: bool,
    pub(crate) quota_reset_guard_enabled: bool,
    pub(crate) policy: Option<hive_core::preferences::UsageProtection>,
    /// The host's chosen windows with their thresholds; `None` keeps the legacy single threshold.
    pub(crate) guarded_windows: Option<Vec<GuardedWindow>>,
    pub(crate) discord_guard_enabled: bool,
    /// The usage-guard alert channel (halt notices, missing-measurement warnings).
    pub(crate) discord_channel_id: Option<String>,
    /// The user's saved route per Discord message category (OV170-060). Usage-guard alerts use
    /// `discord_guard_enabled` and `discord_channel_id` instead, which also cover a project
    /// harness read without the user setup.
    pub(crate) discord_routes: crate::discord::DiscordRoutes,
    pub(crate) discord_request_privacy: String,
    pub(crate) discord_message_fields: Vec<String>,
    pub(crate) bytes: Vec<u8>,
    pub(crate) config_locator: String,
    target_class: UsageTargetClass,
    /// The host's protection mode and `auto` settings (OV170-165).
    pub(crate) mode_view: auto_mode::ModeView,
}

pub(crate) use crate::discord::DiscordCategory;

impl InstalledUsageConfig {
    /// The Discord switch and saved channel for one message category (OV170-060): its own
    /// channel when split out, else the default. No channel means the notice reports
    /// `channel-not-configured` without any network call.
    pub(crate) fn discord_route(&self, category: DiscordCategory) -> (bool, Option<&str>) {
        match category {
            DiscordCategory::UsageGuard => (
                self.discord_guard_enabled,
                self.discord_channel_id.as_deref(),
            ),
            other => (
                self.discord_routes.enabled,
                self.discord_routes.channel(other),
            ),
        }
    }

    fn enforcement_disabled(&self) -> bool {
        self.policy
            .as_ref()
            .is_some_and(|policy| !policy.enforcement_enabled)
    }

    fn preflight_disabled(&self) -> bool {
        self.policy
            .as_ref()
            .is_some_and(|policy| !policy.observation_required())
    }

    fn preflight_reset_enabled(&self, control: &LoadedControl) -> bool {
        let configured = self
            .policy
            .as_ref()
            .map_or(self.quota_reset_guard_enabled, |policy| {
                policy.effective_preflight().reset_enabled
            });
        effective_reset_enabled(control, configured)
            && effective_enabled(control, self.ordinary_enabled())
    }

    fn ordinary_enabled(&self) -> bool {
        self.guard_enabled
            || self
                .policy
                .as_ref()
                .is_some_and(|policy| policy.effective_preflight().reset_enabled)
    }

    fn preflight_zero_enabled(&self, control: &LoadedControl) -> bool {
        self.policy
            .as_ref()
            .is_none_or(|policy| policy.effective_preflight().zero_quota_enabled)
            && effective_zero_quota_enabled(control)
    }

    fn observation_required(&self, control: &LoadedControl) -> bool {
        effective_enabled(control, self.guard_enabled)
            || self.preflight_zero_enabled(control)
            || self.preflight_reset_enabled(control)
    }

    fn warn_on_observation_failure(&self) -> bool {
        self.policy.as_ref().is_some_and(|policy| {
            policy.effective_preflight().observation_failure
                == hive_core::preferences::PreflightFailure::Warn
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UsageTargetClass {
    Project,
    Source,
    NonHive,
}

impl UsageTargetClass {
    const fn is_configured(self) -> bool {
        !matches!(self, Self::NonHive)
    }

    const fn uses_global_runtime(self) -> bool {
        matches!(self, Self::Source)
    }
}

struct TurnObservation {
    decision: Option<&'static str>,
    selected_window: &'static str,
    measured_at: u64,
    evidence_digest: String,
    remaining_percent: Option<f64>,
    next_action: Option<String>,
    /// Guarded windows without a usable measurement, named for the user.
    missing_windows: Vec<&'static str>,
    /// Why the measurement is unknown (`no-measurement`, `measurement-stale`, ...); empty when known.
    cause: &'static str,
    /// The measurement is absent or old rather than invalid. OV160-013 U1 (maintainer,
    /// 2026-11-21): an absent measurement warns and work continues.
    missing_measurement: bool,
    snapshots: Vec<hive_core::usage_guard::UsageSnapshot>,
    normalized: Option<usage::NormalizedSnapshot>,
}

#[derive(Default)]
struct EnforcementTrace {
    normalized: Option<usage::NormalizedSnapshot>,
    policy_digest: String,
    control_digest: String,
    halt_digest: String,
    /// The mode of the policy that decided, for the `auto` bundle (OV170-165).
    auto: Option<auto_mode::AutoContext>,
    /// The measurement `auto` judges; kept even when the result is only a warning.
    observed: Option<usage::NormalizedSnapshot>,
}

/// One in-memory observation shared with dispatch qualification; never a stored permission cache.
pub(crate) struct DispatchPreflight {
    pub(crate) result: ActionResult,
    arguments: EnforceArguments,
    trace: EnforcementTrace,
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
    trace: &EnforcementTrace,
) -> String {
    sha256_digest(
        json!([
            "hive.dispatch-session.v1",
            host,
            sha256_digest(binding.session_id.as_bytes()),
            binding.process_id,
            trace.policy_digest,
            trace.control_digest,
            trace.halt_digest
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
            "usage guard is bound to another host or invalid process".to_owned(),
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
    if matches!(control.state, OverrideState::Stale | OverrideState::Damaged) {
        return Err(AdapterError::OwnerBlocked(
            "usage session control is stale, disabled, or incorrectly bound".to_owned(),
        ));
    }
    if !config.observation_required(&control) {
        target.verify_current()?;
        return Ok(dispatch_binding_digest(
            Some(host),
            &parsed,
            &EnforcementTrace {
                normalized: None,
                policy_digest: effective_policy_digest(&config)?,
                control_digest: runtime_digest(control.snapshot.bytes()),
                halt_digest: "absent".to_owned(),
                auto: None,
                observed: None,
            },
        ));
    }
    let halt = load_halt(target, &binding)?;
    let warning = observation_warning::is_current(&config, &halt)?;
    if matches!(halt.state, OverrideState::Stale | OverrideState::Damaged)
        || halt.marker.as_ref().is_some_and(|marker| {
            marker.decision != "observed"
                    && !warning
                    // Same rule as status: a session opt-out ignores an old missing-measurement halt.
                    && !(marker.decision == "usage-unknown" && session_disabled(&config, &control))
        })
    {
        return Err(AdapterError::OwnerBlocked(
            "usage session is halted and cannot authorize loop preparation".to_owned(),
        ));
    }
    target.verify_current()?;
    Ok(dispatch_binding_digest(
        Some(host),
        &parsed,
        &EnforcementTrace {
            normalized: None,
            policy_digest: effective_policy_digest(&config)?,
            control_digest: runtime_digest(control.snapshot.bytes()),
            halt_digest: runtime_digest(halt.snapshot.bytes()),
            auto: None,
            observed: None,
        },
    ))
}

fn runtime_digest(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| "absent".to_owned(), sha256_digest)
}

/// Run `hive usage enforce` for automatic work and keep what the permit needs. Only
/// [`automatic::authorize_automatic_dispatch`] calls this; it adds the automatic rules.
#[allow(clippy::too_many_arguments)]
fn dispatch_preflight(
    target: &Path,
    host: &str,
    session: &str,
    process: u32,
    user_root: Option<&Path>,
    run_id: Option<&str>,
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
    let arguments = EnforceArguments {
        target: target.to_path_buf(),
        binding: ParsedBinding {
            session_id: session.to_owned(),
            process_id: process,
        },
        account_digest: account.map(str::to_owned),
        user_root: user_root.map(Path::to_path_buf),
        host: Some(host.to_owned()),
        run_id: run_id.map(str::to_owned),
        automatic: true,
    };
    let mut trace = EnforcementTrace::default();
    let result = enforce_captured(&arguments, &mut trace, &mut validate_observation)?;
    Ok(DispatchPreflight {
        result,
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
    // the way enforcement read it (OV170-235).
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
                "usage enforcement changed before dispatch authorization".to_owned(),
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
        let halt = load_halt(runtime, &binding)?;
        if runtime_digest(halt.snapshot.bytes()) != preflight.trace.halt_digest {
            return Err(AdapterError::Conflict(
                "usage halt changed before dispatch authorization".to_owned(),
            ));
        }
        if preflight.result.code == "hive.usage-observation-warning" {
            if !observation_warning::is_current(&config, &halt)? {
                return Err(AdapterError::Conflict(
                    "the warning policy evaluation changed before dispatch".to_owned(),
                ));
            }
            target.verify_current()?;
            return runtime.verify_current();
        }
        // After a session opt-out a missing measurement is bypassed without a halt, so there is
        // no observation to recheck. The proof holds only while the same binding stays disabled;
        // any measurement that enforce did take is rechecked below, so a measured 0% still blocks.
        if preflight.result.code == "hive.usage-session-bypassed" && preflight.snapshot().is_none()
        {
            if !session_disabled(&config, &control) {
                return Err(AdapterError::Conflict(
                    "usage session control changed before dispatch authorization".to_owned(),
                ));
            }
            target.verify_current()?;
            return runtime.verify_current();
        }
        let snapshot = preflight.snapshot().ok_or_else(|| {
            AdapterError::Safety("enforced dispatch lacks a fresh sensor observation".to_owned())
        })?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_secs()).ok())
            .ok_or_else(|| AdapterError::Safety("dispatch clock is invalid".to_owned()))?;
        let policy = UsagePolicy::new(
            &snapshot.sensor_id,
            &snapshot.sensor_version,
            &snapshot.provider,
            &snapshot.account_digest,
        )
        .with_stop_remaining_percent(config.threshold)
        .map_err(|_| AdapterError::Safety("dispatch usage policy is invalid".to_owned()))?;
        // `auto` has no stop point and no 0% stop of its own; enforcement skipped both, so the
        // recheck does too. Its floor and used-up limits already gave the permit 0 slots.
        let auto = config.mode_view.is_auto();
        if !matches!(
            evaluate_host_decision(
                &policy,
                config.guarded_windows.as_deref(),
                &snapshot.core_snapshots(),
                now,
                effective_enabled(&control, config.guard_enabled) && !auto,
                config.preflight_zero_enabled(&control) && !auto
            ),
            UsageDecision::Allow(_)
        ) {
            return Err(AdapterError::Safety(
                "usage observation no longer permits dispatch".to_owned(),
            ));
        }
    }
    target.verify_current()?;
    runtime.verify_current()
}

#[derive(Default)]
struct RunNotificationContext {
    run_id: Option<String>,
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
    EnableResetGuard,
    DisableResetGuard,
    EnableZeroQuotaGuard,
    DisableZeroQuotaGuard,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionControl {
    schema_version: u32,
    host_scope: String,
    session_id_digest: String,
    process_id: u32,
    guard_enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reset_guard_disabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    zero_quota_guard_disabled: bool,
    revision: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HaltMarker {
    schema_version: u32,
    host_scope: String,
    session_id_digest: String,
    process_id: u32,
    decision: String,
    selected_window: String,
    threshold_remaining_percent: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy_digest: Option<String>,
    #[serde(default)]
    remaining_percent: Option<f64>,
    measured_at: u64,
    evidence_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<String>,
    revision: u64,
    #[serde(default)]
    snapshots: Vec<hive_core::usage_guard::UsageSnapshot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OverrideState {
    Absent,
    Current,
    Stale,
    Damaged,
}

struct LoadedControl {
    relative: PathBuf,
    snapshot: FileSnapshot,
    control: Option<SessionControl>,
    state: OverrideState,
}

struct LoadedHalt {
    relative: PathBuf,
    snapshot: FileSnapshot,
    bytes: Option<Vec<u8>>,
    marker: Option<HaltMarker>,
    state: OverrideState,
}

pub(crate) fn run_usage_control(arguments: &[String]) -> ExitCode {
    if arguments == ["enforce", "--help"]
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
        Some("enforce") => (
            "CheckUsage",
            parse_enforce(&arguments[1..]).and_then(|parsed| enforce(&parsed)),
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
    let result = result.unwrap_or_else(|error| failure_result(action, &error));
    emit_action_result(&result)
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
/// source workspace writes to the digest-keyed runtime in the user root, where enforce reads.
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
    // OV170-053 fix 3: the per-tool guard keeps one user-level Claude reading, from every
    // folder and surface (CLI and desktop Code tab), when Claude is a selected host.
    if let Some(user_root) = user_root {
        if let Some(reading) = claude_tool_reading(&parsed) {
            crate::usage_guard_tools::record_reading_and_notify(user_root, &reading);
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
    let outcome = capture_claude_folder(&parsed, &target_path, user_root, scope);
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
                let _ = capture_claude_folder(&parsed, &also, user_root, &mut None);
                recorded.push(also);
            }
        }
    }
    outcome
}

/// Record one parsed status-line payload for one folder.
fn capture_claude_folder(
    parsed: &ClaudeStatusInput,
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
    let capture = normalize_claude_capture(parsed, now.as_secs(), now.as_millis())?;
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

/// The per-tool guard's Claude reading: remaining percent of each limit from `rate_limits`.
fn claude_tool_reading(
    input: &ClaudeStatusInput,
) -> Option<crate::usage_guard_tools::reading::ToolReading> {
    use crate::usage_guard_tools::reading::{Limit, ToolReading};
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let mut reading = ToolReading::new("claude", "claude-statusline", now);
    for (limit, window) in [
        (Limit::FiveHour, input.rate_limits.five_hour.as_ref()),
        (Limit::Weekly, input.rate_limits.seven_day.as_ref()),
    ] {
        if let Some(window) = window {
            reading = reading.with_limit(limit, 100.0 - window.used_percentage, window.resets_at);
        }
    }
    (!reading.limits.is_empty()).then_some(reading)
}

/// Whether `host` is a selected host of the authenticated global setup in `user_root`.
pub(crate) fn host_selected(user_root: Option<&Path>, host: &str) -> bool {
    user_root
        .and_then(crate::usage_guard_tools::load_config)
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
        Some(scope) => Path::new(".hive/runtime/usage-guard/targets")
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
        ".hive/runtime/usage-guard/claude/{digest}.json"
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
        user_root: optional(&options, "--user-root").map(PathBuf::from),
        host: parse_optional_host(&options)?,
    })
}

fn parse_enforce(arguments: &[String]) -> Result<EnforceArguments, AdapterError> {
    let options = parse_key_value_options(
        arguments,
        &[
            "--target",
            "--session-id",
            "--process-id",
            "--account-digest",
            "--user-root",
            "--host",
            "--run",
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
    Ok(EnforceArguments {
        target: PathBuf::from(required(&options, "--target")?),
        binding: parse_binding(&options)?,
        account_digest,
        user_root: optional(&options, "--user-root").map(PathBuf::from),
        host: parse_optional_host(&options)?,
        run_id: optional(&options, "--run").map(str::to_owned),
        automatic: false,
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
            "--stop-used-percent",
            "--stop-remaining-percent",
        ],
        true,
    )?;
    let confirm = optional(&options, "--confirm").is_some();
    if options.iter().any(|(option, _)| {
        matches!(
            *option,
            "--confirm-session-disable"
                | "--confirm-reset-guard-disable"
                | "--confirm-zero-quota-guard-disable"
        )
    }) {
        return Err(AdapterError::Input(
            "usage threshold accepts only --confirm".to_owned(),
        ));
    }
    if let Some(host) = optional(&options, "--host") {
        return parse_host_threshold(&options, host, confirm);
    }
    if optional(&options, "--window").is_some()
        || optional(&options, "--stop-used-percent").is_some()
        || optional(&options, "--stop-remaining-percent").is_some()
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
    let used = optional(options, "--stop-used-percent");
    let remaining = optional(options, "--stop-remaining-percent");
    if used.is_some() == remaining.is_some() {
        return Err(AdapterError::Input(
            "provide exactly one of --stop-used-percent or --stop-remaining-percent".to_owned(),
        ));
    }
    let (direction, value) = if let Some(raw) = used {
        let value = parse_percent(raw, 1, 100, "--stop-used-percent")?;
        if value < 50 && !confirm {
            return Err(AdapterError::Input(
                "--stop-used-percent below 50 requires --confirm".to_owned(),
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
                "--stop-remaining-percent",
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
        "enable-reset-guard" => SessionAction::EnableResetGuard,
        "disable-reset-guard" => SessionAction::DisableResetGuard,
        "enable-zero-quota-guard" => SessionAction::EnableZeroQuotaGuard,
        "disable-zero-quota-guard" => SessionAction::DisableZeroQuotaGuard,
        _ => {
            return Err(AdapterError::Input(
                "--action must be enable, disable, toggle, enable-reset-guard, disable-reset-guard, enable-zero-quota-guard, or disable-zero-quota-guard".to_owned(),
            ));
        }
    };
    let confirm_disable = options
        .iter()
        .any(|(option, _)| *option == "--confirm-session-disable");
    if action == SessionAction::Disable && !confirm_disable {
        return Err(AdapterError::Input(
            "disabling the current-session usage safeguard requires --confirm-session-disable"
                .to_owned(),
        ));
    }
    let confirm_zero_quota_guard_disable = options
        .iter()
        .any(|(option, _)| *option == "--confirm-zero-quota-guard-disable");
    if (action == SessionAction::DisableZeroQuotaGuard) != confirm_zero_quota_guard_disable
        || (matches!(
            action,
            SessionAction::EnableZeroQuotaGuard | SessionAction::DisableZeroQuotaGuard
        ) && confirm_disable)
    {
        return Err(AdapterError::Input(
            "disable-zero-quota-guard requires only --confirm-zero-quota-guard-disable".to_owned(),
        ));
    }
    let confirm_reset_guard_disable = options
        .iter()
        .any(|(option, _)| *option == "--confirm-reset-guard-disable");
    if (action == SessionAction::DisableResetGuard) != confirm_reset_guard_disable
        || (matches!(
            action,
            SessionAction::EnableResetGuard | SessionAction::DisableResetGuard
        ) && confirm_disable)
    {
        return Err(AdapterError::Input(
            "disable-reset-guard requires only --confirm-reset-guard-disable; other actions cannot use this confirmation".to_owned(),
        ));
    }
    Ok(SessionArguments {
        target: PathBuf::from(required(&options, "--target")?),
        binding: parse_binding(&options)?,
        user_root: optional(&options, "--user-root").map(PathBuf::from),
        host: parse_optional_host(&options)?,
        action,
        confirm_disable,
        confirm_reset_guard_disable,
        confirm_zero_quota_guard_disable,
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
        if matches!(
            option,
            "--confirm"
                | "--confirm-session-disable"
                | "--confirm-reset-guard-disable"
                | "--confirm-zero-quota-guard-disable"
        ) {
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
                let halt_exists = runtime
                    .read_optional(&halt_path(&legacy), MAX_CONTROL_BYTES)?
                    .is_some();
                if control_exists || capture_exists || halt_exists {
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
    let halt = load_halt(runtime, &binding)?;
    let guard_enabled = effective_enabled(&loaded, config.guard_enabled);
    let policy_digest = effective_policy_digest(&config)?;
    let override_state_name = override_name(loaded.state);
    let current_halt = halt.state == OverrideState::Current;
    let current_policy = halt
        .marker
        .as_ref()
        .and_then(|marker| marker.policy_digest.as_deref())
        == Some(policy_digest.as_str());
    let warning = observation_warning::is_current(&config, &halt)?;
    let pending_reset = config.preflight_reset_enabled(&loaded)
        && halt
            .marker
            .as_ref()
            .is_some_and(|marker| marker.decision == "usage-reset");
    let halted = config.observation_required(&loaded)
        && (pending_reset
            || (current_halt
                && current_policy
                && halt.marker.as_ref().is_some_and(|marker| {
                    marker.decision != "observed"
                        && !warning
                        // Enforce no longer blocks on a missing measurement after a session opt-out.
                        && !(marker.decision == "usage-unknown" && session_disabled(&config, &loaded))
                })));
    let recheck_required = config.observation_required(&loaded)
        && !pending_reset
        && (halt.state == OverrideState::Damaged || (current_halt && !current_policy));
    let mut evidence = vec![Evidence {
        kind: "file",
        locator: config.config_locator.clone(),
        digest: sha256_digest(&config.bytes),
    }];
    if let Some(bytes) = halt.bytes.as_deref() {
        evidence.push(Evidence {
            kind: "file",
            locator: portable_relative_path(&halt.relative),
            digest: sha256_digest(bytes),
        });
    }
    let mut result = ActionResult {
        schema_version: 1,
        action: "ShowUsageStatus",
        status: if halted || recheck_required {
            "blocked"
        } else {
            "success"
        },
        exit_code: if halted || recheck_required { 3 } else { 0 },
        code: if recheck_required {
            "hive.usage-recheck-required"
        } else if halted {
            "hive.usage-session-halted"
        } else {
            "hive.usage-status"
        },
        message: if halt.state == OverrideState::Damaged {
            "the stored usage halt is damaged; run enforce to collect current usage".to_owned()
        } else if recheck_required {
            "the usage threshold changed; run enforce for this session without disabling the safeguard"
                .to_owned()
        } else if halted && pending_reset {
            "the quota reset stopped the previous request; a new request rechecks fresh usage"
                .to_owned()
        } else if halted {
            "run enforce to recheck current usage without disabling the safeguard".to_owned()
        } else {
            "installed usage safeguard status is available".to_owned()
        },
        changed_paths: Vec::new(),
        evidence,
        next_action: None,
        data: Some(json!({
            "threshold_remaining_percent": config.threshold,
            "native_direction": native_usage_direction(&config.primary_host),
            "native_threshold": native_usage_value(&config.primary_host, config.threshold),
            "global_threshold_remaining_percent": config.global_threshold,
            "project_threshold_remaining_percent": config.project_threshold,
            "guarded_windows": config.guarded_windows.as_deref().map(guarded_windows_json),
            "host_scope": binding.host_scope,
            "guard_enabled": guard_enabled,
            "zero_quota_guard_enabled": config.preflight_zero_enabled(&loaded),
            "policy_schema_version": if config.policy.is_some() {2} else {1},
            "policy_evaluated": true,
            "enforcement_enabled": !config.enforcement_disabled(),
            "observation_required": config.observation_required(&loaded),
            "zero_quota_guard_scope": "hive-dispatch-preflight",
            "active_turn_interruption_verified": false,
            "quota_reset_guard_enabled": config.preflight_reset_enabled(&loaded),
            "quota_reset_guard_installed_enabled": config.quota_reset_guard_enabled,
            "quota_reset_guard_monitoring": false,
            "quota_reset_guard_monitoring_reason": "host-bound periodic interruption is unsupported",
            "session_override": override_state_name,
            "halt_marker": override_name(halt.state),
            "halt_decision": halt.marker.as_ref().map(|marker| marker.decision.as_str()),
            "halt_digest": halt.bytes.as_deref().map(sha256_digest),
            "policy_digest": policy_digest,
            "halt_policy_digest": halt.marker.as_ref().and_then(|marker| marker.policy_digest.as_deref()),
            "session_recheck_required": recheck_required,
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
    // Reading it changes nothing; the measurement passes the same checks as enforcement (the
    // sensor's freshness, then the policy's windows and expiry), so a reading enforcement
    // would reject never opens a slot here.
    let observation = config
        .mode_view
        .is_auto()
        .then(|| observe_usage(runtime, &config, &binding, None, false, false, false, &[]));
    let context = auto_mode::AutoContext::of(&config);
    let accepted = observation.as_ref().and_then(|observation| {
        if observation.decision == Some("usage-unknown") {
            if let Some(data) = result.data.as_mut() {
                data["observation_cause"] = json!(observation.cause);
                data["missing_windows"] = json!(observation.missing_windows);
                let (class, basis) =
                    auto_mode::measurement_basis(observation.cause, &config.primary_host);
                data["measurement_class"] = json!(class);
                data["basis"] = json!(basis);
            }
            None
        } else {
            observation.normalized.as_ref()
        }
    });
    auto_mode::attach(
        &mut result,
        &context,
        accepted,
        crate::usage_guard_tools::now(),
    );
    Ok(result)
}

fn enforce(arguments: &EnforceArguments) -> Result<ActionResult, AdapterError> {
    let mut result =
        enforce_captured(arguments, &mut EnforcementTrace::default(), &mut |_| Ok(()))?;
    if result.code == "hive.usage-disabled" {
        return Ok(result);
    }
    if let Ok(Some(path)) = monitor::register_for_arguments(arguments) {
        result.changed_paths.push(path);
    }
    unmeasured::first_use(
        arguments.user_root.as_deref(),
        &arguments.binding.session_id,
        unmeasured::calling_session().as_deref(),
        &mut result,
    );
    Ok(result)
}

/// Enforce, then report the mode and, in `auto`, what automatic work may start (OV170-165).
fn enforce_captured(
    arguments: &EnforceArguments,
    trace: &mut EnforcementTrace,
    validate_observation: &mut impl FnMut(&usage::NormalizedSnapshot) -> Result<(), AdapterError>,
) -> Result<ActionResult, AdapterError> {
    let mut result = enforce_captured_inner(arguments, trace, validate_observation)?;
    if let Some(context) = trace.auto.take() {
        auto_mode::attach(
            &mut result,
            &context,
            trace.observed.as_ref(),
            crate::usage_guard_tools::now(),
        );
    }
    Ok(result)
}

#[allow(clippy::too_many_lines)]
fn enforce_captured_inner(
    arguments: &EnforceArguments,
    trace: &mut EnforcementTrace,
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
    "absent".clone_into(&mut trace.halt_digest);
    if !config.observation_required(&loaded) {
        return Ok(ActionResult {
            schema_version: 1,
            action: "CheckUsage",
            status: "success",
            exit_code: 0,
            code: "hive.usage-session-bypassed",
            message: "usage safeguard is explicitly disabled for this session binding".to_owned(),
            changed_paths: Vec::new(),
            evidence: vec![Evidence {
                kind: "file",
                locator: config.config_locator.clone(),
                digest: sha256_digest(&config.bytes),
            }],
            next_action: None,
            data: Some(json!({
                "guard_enabled": false,
                "policy_evaluated": true,
                "policy_schema_version": if config.policy.is_some() {2} else {1},
                "enforcement_enabled": true,
                "enforced": false,
                "observation_required": false,
                "zero_quota_guard_enabled": false,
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

    // Every new request remeasures. A previous reset is history, not a resume lock.
    let halt = load_halt(runtime, &binding)?;
    trace.halt_digest = runtime_digest(halt.snapshot.bytes());

    let mut attempts = 0_u8;
    let mut observation = loop {
        attempts += 1;
        // OV170-165: `auto` never refuses the request itself for a floor or a used-up limit
        // (decision 31); it reports them and limits automatic work instead.
        let auto = config.mode_view.is_auto();
        let observation = observe_usage(
            runtime,
            &config,
            &binding,
            arguments.account_digest.as_deref(),
            effective_enabled(&loaded, config.guard_enabled) && !auto,
            config.preflight_zero_enabled(&loaded) && !auto,
            config.preflight_reset_enabled(&loaded),
            if config.preflight_reset_enabled(&loaded) {
                halt.marker
                    .as_ref()
                    .filter(|_| halt.state == OverrideState::Current)
                    .map_or(&[], |marker| marker.snapshots.as_slice())
            } else {
                &[]
            },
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
                .filter(|_| observation.decision != Some("usage-unknown"));
            break observation;
        }
        if attempts == 3 {
            return Ok(policy_changed_result(&binding, &refreshed));
        }
        config = refreshed;
        policy_digest = refreshed_digest;
    };
    let warning_only = observation.decision == Some("usage-unknown")
        && (observation.missing_measurement || config.warn_on_observation_failure());
    if !warning_only {
        if let Some(snapshot) = &observation.normalized {
            validate_observation(snapshot)?;
        }
    }
    trace.normalized = if warning_only {
        None
    } else {
        observation.normalized.clone()
    };
    trace.policy_digest.clone_from(&policy_digest);
    // A reset-only opt-out may not authorize a measurement after its binding changed.
    let refreshed_control = load_control(runtime, &binding)?;
    if runtime_digest(refreshed_control.snapshot.bytes()) != trace.control_digest {
        return Ok(policy_changed_result(&binding, &config));
    }
    // A session opt-out removes the threshold check, so a missing measurement cannot block.
    // A measured zero quota still blocks while the separate zero-quota guard stays enabled.
    if observation.decision == Some("usage-unknown") && session_disabled(&config, &loaded) {
        trace.normalized = None;
        return Ok(session_disabled_result(&binding, &config, &observation));
    }
    if warning_only {
        let mut result = observation_warning::result(
            runtime,
            &config,
            &binding,
            &loaded,
            &halt,
            &observation,
            trace,
        )?;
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
        let warning = observation_warning::describe(
            &mut result,
            &config,
            &observation,
            failure.as_ref(),
            shown,
        );
        if notices::claim_discord_failure(
            arguments.user_root.as_deref(),
            runtime,
            &config,
            arguments.account_digest.as_deref(),
        ) {
            let windows = warning.missing_windows;
            let (enabled, channel) = config.discord_route(DiscordCategory::UsageGuard);
            let outcome = crate::discord::notify_content(
                enabled,
                channel,
                &crate::discord::observation_warning_content(
                    &crate::discord::UsageObservationWarning {
                        project_name: &config.project_name,
                        host_scope: &config.primary_host,
                        missing_windows: &windows,
                        cause: warning.cause,
                        capture_reason: failure.as_ref().map(|failure| failure.reason.as_str()),
                        interface_language: &config.interface_language,
                    },
                ),
            );
            if let Some(data) = result.data.as_mut() {
                data["discord_notification"] = json!({ "outcome": outcome.as_str(), "outbound_only": true, "kind": "observation-warning" });
            }
        }
        return Ok(result);
    }
    if observation.decision != Some("usage-unknown") {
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
    }
    let quota_notices = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .filter(|_| observation.decision != Some("usage-unknown"))
        .map_or_else(Vec::new, |now| {
            notices::observe_quota(
                arguments.user_root.as_deref(),
                runtime,
                &config,
                &observation.snapshots,
                now,
            )
        });
    let resumed_threshold = observation.decision == Some("halted")
        && crate::usage_monitor::threshold_already_handled(
            runtime,
            &monitor::current_policy(&config, &binding, &loaded, &target)?,
            &observation.snapshots,
            arguments.run_id.is_some() || arguments.automatic,
        );
    if resumed_threshold {
        observation.decision = None;
        observation.remaining_percent = None;
    }
    let Some(decision) = observation.decision else {
        let mut result = allowed_result(&binding, &config, &observation);
        if let Some(data) = result
            .data
            .as_mut()
            .and_then(serde_json::Value::as_object_mut)
        {
            data.insert("notices".to_owned(), json!(quota_notices));
            data.insert(
                "guard_enabled".to_owned(),
                json!(effective_enabled(&loaded, config.guard_enabled)),
            );
            data.insert(
                "zero_quota_guard_enabled".to_owned(),
                json!(config.preflight_zero_enabled(&loaded)),
            );
            data.insert(
                "quota_reset_guard_enabled".to_owned(),
                json!(config.preflight_reset_enabled(&loaded)),
            );
            data.insert("active_turn_interruption_verified".to_owned(), json!(false));
            data.insert(
                "threshold_resume_current_conversation".to_owned(),
                json!(resumed_threshold),
            );
            insert_model_windows(data, observation.normalized.as_ref());
        }
        if let Some(data) = result
            .data
            .as_mut()
            .and_then(serde_json::Value::as_object_mut)
        {
            data.insert("policy_digest".to_owned(), json!(policy_digest));
            data.insert(
                "halt_schema_before".to_owned(),
                json!(halt.marker.as_ref().map(|marker| marker.schema_version)),
            );
        }
        if (if config.policy.is_some() {
            config.preflight_reset_enabled(&loaded)
        } else {
            config.quota_reset_guard_enabled
        }) && halt.marker.as_ref().is_none_or(|marker| {
            matches!(
                marker.decision.as_str(),
                "observed" | "usage-reset" | "usage-warning"
            )
        }) {
            let marker = HaltMarker {
                schema_version: 2,
                host_scope: binding.host_scope.clone(),
                session_id_digest: binding.session_digest.clone(),
                process_id: binding.process_id,
                decision: "observed".to_owned(),
                selected_window: observation.selected_window.to_owned(),
                threshold_remaining_percent: config.threshold,
                policy_digest: Some(policy_digest.clone()),
                remaining_percent: None,
                measured_at: observation.measured_at,
                evidence_digest: observation.evidence_digest.clone(),
                run_id: None,
                request_summary: None,
                progress: None,
                snapshots: observation.snapshots.clone(),
                revision: halt
                    .marker
                    .as_ref()
                    .map_or(1, |marker| marker.revision.saturating_add(1)),
            };
            let desired = serde_json::to_vec(&marker)
                .map_err(|error| {
                    AdapterError::Internal(format!("cannot encode usage observation: {error}"))
                })?
                .into_iter()
                .chain(std::iter::once(b'\n'))
                .collect::<Vec<_>>();
            let changed = runtime.publish_runtime(&halt.relative, &halt.snapshot, &desired)?;
            trace.halt_digest = sha256_digest(&desired);
            result.changed_paths = changed
                .then(|| portable_relative_path(&halt.relative))
                .into_iter()
                .collect();
            if let Some(data) = result
                .data
                .as_mut()
                .and_then(serde_json::Value::as_object_mut)
            {
                data.insert(
                    "quota_reset_guard_enabled".to_owned(),
                    json!(config.preflight_reset_enabled(&loaded)),
                );
                data.insert(
                    "quota_reset_guard_baseline_updated".to_owned(),
                    json!(changed),
                );
            }
        } else if halt.state != OverrideState::Absent {
            let changed = runtime.remove_runtime(&halt.relative, &halt.snapshot)?;
            "absent".clone_into(&mut trace.halt_digest);
            result.changed_paths = changed
                .then(|| portable_relative_path(&halt.relative))
                .into_iter()
                .collect();
            if let Some(data) = result
                .data
                .as_mut()
                .and_then(serde_json::Value::as_object_mut)
            {
                data.insert("halt_transition".to_owned(), json!("cleared-after-recheck"));
                data.insert(
                    "recheck_reason".to_owned(),
                    json!(halt_recheck_reason(&halt, &policy_digest)),
                );
            }
        }
        return Ok(result);
    };

    let next_action = observation.next_action.clone();
    let missing_windows = observation.missing_windows.clone();
    let context = read_run_notification_context(&target, arguments.run_id.as_deref())?;
    let marker = HaltMarker {
        schema_version: 2,
        host_scope: binding.host_scope.clone(),
        session_id_digest: binding.session_digest.clone(),
        process_id: binding.process_id,
        decision: decision.to_owned(),
        selected_window: observation.selected_window.to_owned(),
        threshold_remaining_percent: config.threshold,
        policy_digest: Some(policy_digest.clone()),
        remaining_percent: observation.remaining_percent,
        measured_at: observation.measured_at,
        evidence_digest: observation.evidence_digest,
        run_id: context.run_id,
        request_summary: context.request_summary,
        progress: context.progress,
        snapshots: observation.snapshots,
        revision: halt
            .marker
            .as_ref()
            .filter(|_| halt.state == OverrideState::Current)
            .map_or(1, |marker| marker.revision.saturating_add(1)),
    };
    let desired = serde_json::to_vec(&marker)
        .map_err(|error| AdapterError::Internal(format!("cannot encode halt marker: {error}")))?
        .into_iter()
        .chain(std::iter::once(b'\n'))
        .collect::<Vec<_>>();
    let changed = runtime.publish_runtime(&halt.relative, &halt.snapshot, &desired)?;
    let published = load_halt(runtime, &binding)?;
    if published.state != OverrideState::Current
        || published
            .marker
            .as_ref()
            .and_then(|marker| marker.policy_digest.as_deref())
            != Some(policy_digest.as_str())
    {
        return Err(AdapterError::Verification(
            "published halt marker did not bind to the current session".to_owned(),
        ));
    }
    let mut result = halted_result(&binding, &published, changed);
    if let Some(data) = result.data.as_mut() {
        data["notices"] = json!(quota_notices);
    }
    if let Some(data) = result
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        data.insert(
            "guard_enabled".to_owned(),
            json!(effective_enabled(&loaded, config.guard_enabled)),
        );
        data.insert(
            "zero_quota_guard_enabled".to_owned(),
            json!(config.preflight_zero_enabled(&loaded)),
        );
        data.insert("active_turn_interruption_verified".to_owned(), json!(false));
    }
    if let Some(data) = result
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        data.insert(
            "recheck_reason".to_owned(),
            json!(halt_recheck_reason(&halt, &policy_digest)),
        );
        data.insert(
            "halt_schema_before".to_owned(),
            json!(halt.marker.as_ref().map(|marker| marker.schema_version)),
        );
        data.insert(
            "halt_transition".to_owned(),
            json!(if halt.state == OverrideState::Absent {
                "none"
            } else {
                "replaced-after-recheck"
            }),
        );
    }
    result.next_action = next_action;
    if decision == "usage-unknown" && !missing_windows.is_empty() {
        result.message = format!(
            "subscription usage could not be verified safely: no measurement for guarded window(s) {}",
            missing_windows.join(", ")
        );
    }
    if let Some(data) = result
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        data.insert("missing_windows".to_owned(), json!(missing_windows));
        data.insert(
            "guarded_windows".to_owned(),
            config
                .guarded_windows
                .as_deref()
                .map_or(serde_json::Value::Null, guarded_windows_json),
        );
    }
    if changed {
        let marker = published
            .marker
            .as_ref()
            .expect("a published current halt always has a marker");
        record_discord_notification(&mut result, &config, marker);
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
        message: "usage safeguard is inactive because the target is not a Hive project".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "guard_enabled": false,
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
    run_id: Option<&str>,
) -> Result<RunNotificationContext, AdapterError> {
    let Some(run_id) = run_id else {
        return Ok(RunNotificationContext::default());
    };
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
        run_id: Some(run_id.to_owned()),
        request_summary,
        progress,
    })
}

fn halt_notification<'a>(
    config: &'a InstalledUsageConfig,
    marker: &'a HaltMarker,
) -> crate::discord::UsageHaltNotification<'a> {
    crate::discord::UsageHaltNotification {
        project_name: &config.project_name,
        host_scope: &marker.host_scope,
        selected_window: &marker.selected_window,
        decision: &marker.decision,
        remaining_percent: marker.remaining_percent,
        measured_at: marker.measured_at,
        evidence_digest: &marker.evidence_digest,
        run_id: marker.run_id.as_deref(),
        request_summary: marker.request_summary.as_deref(),
        progress: marker.progress.as_deref(),
        request_privacy: &config.discord_request_privacy,
        interface_language: &config.interface_language,
        message_fields: &config.discord_message_fields,
    }
}

fn record_discord_notification(
    result: &mut ActionResult,
    config: &InstalledUsageConfig,
    marker: &HaltMarker,
) {
    let (enabled, channel) = config.discord_route(DiscordCategory::UsageGuard);
    let outcome =
        crate::discord::notify_usage_halt(enabled, channel, &halt_notification(config, marker));
    if let Some(data) = result
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        data.insert(
            "discord_notification".to_owned(),
            json!({ "outcome": outcome.as_str(), "outbound_only": true }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
fn observe_usage(
    target: &PinnedTarget,
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    account_digest: Option<&str>,
    threshold_enabled: bool,
    zero_enabled: bool,
    reset_enabled: bool,
    previous_snapshots: &[hive_core::usage_guard::UsageSnapshot],
) -> TurnObservation {
    let sampled_at = SystemTime::now();
    let sampled_at_unix = sampled_at
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok());
    let snapshot = read_usage_snapshot(target, config, binding, account_digest, sampled_at);
    // A measured value past the user's line stays valid until its reset (OV170-240).
    let (snapshot, held) = match snapshot {
        Ok(snapshot) => (Ok(snapshot), false),
        Err(error) => match held::crossing(
            target,
            config,
            binding,
            &error,
            (threshold_enabled, zero_enabled),
            sampled_at,
        ) {
            Some(snapshot) => (Ok(snapshot), true),
            None => (Err(error), false),
        },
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
            decision: Some("usage-unknown"),
            selected_window: "unknown",
            measured_at: sampled_at_unix
                .and_then(|value| u64::try_from(value).ok())
                .unwrap_or(0),
            evidence_digest: sha256_digest(
                format!("usage-sensor-error:{}:{error}", config.primary_host).as_bytes(),
            ),
            remaining_percent: None,
            next_action,
            missing_windows,
            cause,
            missing_measurement: cause != "measurement-invalid",
            snapshots: Vec::new(),
            normalized: None,
        };
    };
    let core_snapshots = snapshot.core_snapshots();
    let (mut decision, block, missing) = match sampled_at_unix.and_then(|now| {
        UsagePolicy::new(
            &snapshot.sensor_id,
            &snapshot.sensor_version,
            &snapshot.provider,
            &snapshot.account_digest,
        )
        .with_stop_remaining_percent(config.threshold)
        .ok()
        .map(|policy| {
            let decision = evaluate_host_decision(
                &policy,
                config.guarded_windows.as_deref(),
                &core_snapshots,
                now,
                threshold_enabled,
                zero_enabled,
            );
            // A missing window cannot hide a measured window at or below its floor. A held
            // reading has only such windows; in `auto` it answers without blocking the request.
            if let UsageDecision::Unknown(UsageUnknownReason::MissingWindow { .. }) = &decision {
                let present = config
                    .guarded_windows
                    .as_deref()
                    .map_or_else(Vec::new, |guarded| {
                        guarded
                            .iter()
                            .copied()
                            .filter(|entry| {
                                core_snapshots
                                    .iter()
                                    .any(|snapshot| snapshot.quota_window == entry.window())
                            })
                            .collect::<Vec<_>>()
                    });
                if held || !present.is_empty() {
                    let answer = evaluate_host_decision(
                        &policy,
                        (!present.is_empty()).then_some(present.as_slice()),
                        &core_snapshots,
                        now,
                        threshold_enabled,
                        zero_enabled,
                    );
                    if held || matches!(answer, UsageDecision::Block(_)) {
                        return answer;
                    }
                }
            }
            decision
        })
    }) {
        Some(UsageDecision::Allow(_)) => (None, None, None),
        Some(UsageDecision::Block(block)) => (
            Some(if zero_enabled && block.remaining_percent == 0.0 {
                "quota-exhausted"
            } else {
                "halted"
            }),
            Some(block),
            None,
        ),
        Some(UsageDecision::Unknown(UsageUnknownReason::MissingWindow { window })) => {
            (Some("usage-unknown"), None, Some(window))
        }
        Some(UsageDecision::Unknown(_)) | None => (Some("usage-unknown"), None, None),
    };
    // Reset detection compares only guarded windows, so an unguarded refill cannot stop work.
    let reset_snapshots = config.guarded_windows.as_deref().map_or_else(
        || core_snapshots.clone(),
        |guarded| select_guarded_snapshots(guarded, &core_snapshots).unwrap_or_default(),
    );
    if reset_enabled
        && !held
        && decision.is_none()
        && detect_usage_reset(&reset_snapshots, previous_snapshots).is_some()
        && !crate::usage_monitor::reset_already_dispatched(
            target,
            &reset_snapshots,
            previous_snapshots,
        )
    {
        decision = Some("usage-reset");
    }
    let missing_windows = missing.map_or_else(Vec::new, |window| {
        missing_window_labels(config, Some(window))
    });
    let cause = match (decision, missing) {
        (Some("usage-unknown"), Some(_)) => "window-missing",
        (Some("usage-unknown"), None) => "measurement-invalid",
        _ => "",
    };
    TurnObservation {
        decision,
        selected_window: if let (Some(block), Some(_)) = (block, &config.guarded_windows) {
            window_label(block.window)
        } else if decision == Some("quota-exhausted")
            && core_snapshots
                .iter()
                .all(|snapshot| snapshot.quota_pool.is_none())
        {
            match core_snapshots
                .iter()
                .find(|snapshot| snapshot.remaining_percent == 0.0)
                .map(|snapshot| snapshot.quota_window)
            {
                Some(hive_core::usage_guard::UsageWindow::Weekly) => "weekly",
                Some(hive_core::usage_guard::UsageWindow::Session) => "session",
                _ => snapshot.selected_window_label(),
            }
        } else {
            snapshot.selected_window_label()
        },
        measured_at: snapshot.measured_at,
        evidence_digest: snapshot.evidence_digest(),
        remaining_percent: block.map(|block| block.remaining_percent),
        next_action: (!missing_windows.is_empty())
            .then(|| missing_measurement_next_action(config, &missing_windows)),
        missing_windows,
        cause,
        missing_measurement: cause == "window-missing",
        // A held reading is no fresh baseline: a later healthy value is not a "usage reset".
        snapshots: if held {
            held::as_expired(core_snapshots)
        } else {
            core_snapshots
        },
        normalized: Some(snapshot),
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

/// Windows to name when a measurement is missing: the stated one, every guarded window, or
/// the host's default quota window(s) for a legacy policy.
fn missing_window_labels(
    config: &InstalledUsageConfig,
    window: Option<UsageWindow>,
) -> Vec<&'static str> {
    match (window, config.guarded_windows.as_deref()) {
        (Some(window), _) => vec![window_label(window)],
        (None, Some(guarded)) => guarded
            .iter()
            .map(|entry| window_label(entry.window()))
            .collect(),
        (None, None) if config.primary_host == "antigravity" => vec!["provider"],
        (None, None) => vec!["session", "weekly"],
    }
}

/// Resolution paths for a guarded window without a measurement. No path is taken automatically.
fn missing_measurement_next_action(config: &InstalledUsageConfig, windows: &[&str]) -> String {
    let host = config.primary_host.as_str();
    let capture = match host {
        "claude" => "the Hive plugin records usage by itself in the terminal (Claude Code 2.1.287 or later) and the desktop app (2.1.286 or later); update an older terminal with `claude update` (the desktop app updates itself). The first measurement arrives after the next Claude response. Only for an older version, or where plugin code is blocked, connect the status line instead: `hive setup --scope user --section usage --claude-statusline preview`",
        "codex" => "make the Codex native usage reading available (`hive usage probe-native --host codex`)",
        "antigravity" => "connect the Antigravity CLI status line with `hive setup --scope user --section usage --antigravity-statusline preview`, then apply it with the shown approval digest; the first measurement arrives after the next Antigravity CLI response (Antigravity IDE desktop sessions do not run CLI statusLine callbacks)",
        _ => "enable the host usage capture for this session",
    };
    if host == "antigravity" {
        return format!(
            "no measurement for guarded usage window(s): {}. Work continues with a warning. To measure usage: {capture}",
            windows.join(", ")
        );
    }
    format!(
        "no measurement for guarded usage window(s): {}. Work continues with a warning. To measure usage: {capture}; or review consented fallback `hive usage fallback-install --host {host} --dry-run --output json`",
        windows.join(", ")
    )
}

/// Apply the selected checks to the guarded windows only; `None` keeps legacy precedence.
fn evaluate_host_decision(
    policy: &UsagePolicy,
    guarded: Option<&[GuardedWindow]>,
    snapshots: &[hive_core::usage_guard::UsageSnapshot],
    now: i64,
    threshold_enabled: bool,
    zero_enabled: bool,
) -> UsageDecision {
    if let Some(guarded) = guarded {
        let selected = match select_guarded_snapshots(guarded, snapshots) {
            Ok(selected) => selected,
            Err(reason) => return UsageDecision::Unknown(reason),
        };
        if zero_enabled {
            let decision = evaluate_zero_quota(policy, &selected, now);
            if !matches!(decision, UsageDecision::Allow(_)) || !threshold_enabled {
                return decision;
            }
        }
        return if threshold_enabled {
            evaluate_guarded_usage(policy, guarded, &selected, now)
        } else {
            evaluate_observation_only(policy, &selected, now)
        };
    }
    if zero_enabled {
        let decision = evaluate_zero_quota(policy, snapshots, now);
        if !matches!(decision, UsageDecision::Allow(_)) || !threshold_enabled {
            return decision;
        }
    }
    if threshold_enabled {
        evaluate_usage(policy, snapshots, &[], now)
    } else {
        evaluate_observation_only(policy, snapshots, now)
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
                read_claude_capture_snapshot(target, binding, sampled_at),
                relay::read_snapshot(target, binding, sampled_at),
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
    if capture.received_at_unix_seconds > now.saturating_add(5)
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
        measured_at: capture.received_at_unix_seconds,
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
            "guard_enabled": true,
            "policy_schema_version": if config.policy.is_some() {2} else {1},
            "policy_evaluated":true,"enforcement_enabled":true,"enforced":true,"observation_required":true,
            "host_scope": binding.host_scope,
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "selected_window": observation.selected_window,
            "threshold_remaining_percent": config.threshold,
            "native_direction": native_usage_direction(&config.primary_host),
            "native_threshold": native_usage_value(&config.primary_host, config.threshold),
            "guarded_windows": config.guarded_windows.as_deref().map(guarded_windows_json),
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

/// Whether the current binding's control explicitly turned an installed ordinary safeguard off.
fn session_disabled(config: &InstalledUsageConfig, loaded: &LoadedControl) -> bool {
    config.ordinary_enabled()
        && loaded.state == OverrideState::Current
        && loaded
            .control
            .as_ref()
            .is_some_and(|control| !control.guard_enabled)
}

fn session_disabled_result(
    binding: &SessionBinding,
    config: &InstalledUsageConfig,
    observation: &TurnObservation,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "success",
        exit_code: 0,
        code: "hive.usage-session-bypassed",
        message: "usage safeguard is disabled for this session binding; the missing measurement does not block and no halt was recorded".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "file",
            locator: config.config_locator.clone(),
            digest: sha256_digest(&config.bytes),
        }],
        next_action: None,
        data: Some(json!({
            "guard_enabled": false,
            "policy_evaluated": true,
            "policy_schema_version": if config.policy.is_some() {2} else {1},
            "enforcement_enabled": !config.enforcement_disabled(),
            "enforced": false,
            "observation_required": true,
            "observation_available": false,
            "missing_windows": observation.missing_windows,
            "zero_quota_guard_enabled": true,
            "session_override": "current",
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
    }
}

pub(crate) fn effective_policy_digest(
    config: &InstalledUsageConfig,
) -> Result<String, AdapterError> {
    let target_class = match config.target_class {
        UsageTargetClass::Project => "project",
        UsageTargetClass::Source => "source",
        UsageTargetClass::NonHive => "non-hive",
    };
    let mut value = json!({
        "schema_version": 1,
        "decision_contract": "remaining-percent-v1",
        "target_class": target_class,
        "project_identity": config.project_identity,
        "primary_host": config.primary_host,
        "guard_enabled": config.guard_enabled,
        "threshold_remaining_percent": config.threshold,
        "global_threshold_remaining_percent": config.global_threshold,
        "project_threshold_remaining_percent": config.project_threshold,
        "codexbar_fallback_enabled": config.codexbar_fallback_enabled,
    });
    if let Some(policy) = &config.policy {
        value["decision_contract"] = json!("usage-preferences-v2");
        value["usage_policy"] = json!(policy);
    }
    if let Some(guarded) = &config.guarded_windows {
        value["guarded_windows"] = guarded_windows_json(guarded);
    }
    // OV170-165: a chosen mode is part of the policy. A setup still waiting for the question
    // keeps the digest it had before the update.
    if let Some(mode) = config.mode_view.digest_value() {
        value["usage_mode"] = mode;
    }
    let bytes = serde_json_canonicalizer::to_vec(&value).map_err(|error| {
        AdapterError::Internal(format!("cannot encode effective usage policy: {error}"))
    })?;
    Ok(sha256_digest(&bytes))
}

fn policy_changed_result(binding: &SessionBinding, config: &InstalledUsageConfig) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "blocked",
        exit_code: 3,
        code: "hive.usage-policy-changed",
        message: "the usage policy changed during measurement; retry enforce for the same session"
            .to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "file",
            locator: config.config_locator.clone(),
            digest: sha256_digest(&config.bytes),
        }],
        next_action: Some("retry hive usage enforce with the same session binding".to_owned()),
        data: Some(json!({
            "guard_enabled": config.guard_enabled,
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

fn halted_result(binding: &SessionBinding, halt: &LoadedHalt, changed: bool) -> ActionResult {
    let marker = halt
        .marker
        .as_ref()
        .expect("a current halt state always has a validated marker");
    let locator = portable_relative_path(&halt.relative);
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "blocked",
        exit_code: 3,
        code: if marker.decision == "quota-exhausted" {
            "hive.usage-quota-exhausted"
        } else if marker.decision == "halted" {
            "hive.usage-limited"
        } else if marker.decision == "usage-reset" {
            "hive.usage-reset"
        } else {
            "hive.usage-unknown"
        },
        message: if marker.decision == "quota-exhausted" {
            "subscription quota is exhausted; automatic work remains blocked until quota recovers or zero-quota protection is explicitly opted out".to_owned()
        } else if marker.decision == "halted" {
            let floor = marker.threshold_remaining_percent;
            if native_usage_direction(&binding.host_scope) == "used" {
                format!(
                    "subscription usage reached the stop point of {}% used ({floor}% remaining)",
                    100_u8.saturating_sub(floor)
                )
            } else {
                format!("subscription usage is at or below the {floor}% remaining threshold")
            }
        } else if marker.decision == "usage-reset" {
            "subscription usage increased after the quota reset guard baseline; explicit user continuation is required".to_owned()
        } else {
            "subscription usage could not be verified safely".to_owned()
        },
        changed_paths: changed.then(|| locator.clone()).into_iter().collect(),
        evidence: halt
            .bytes
            .as_ref()
            .map(|bytes| Evidence {
                kind: "file",
                locator,
                digest: sha256_digest(bytes),
            })
            .into_iter()
            .collect(),
        next_action: None,
        data: Some(json!({
            "guard_enabled": true,
            "host_scope": binding.host_scope,
            "session_id_digest": binding.session_digest,
            "process_id": binding.process_id,
            "decision": marker.decision,
            "selected_window": marker.selected_window,
            "threshold_remaining_percent": marker.threshold_remaining_percent,
            "policy_digest": marker.policy_digest,
            "measured_at": marker.measured_at,
            "evidence_digest": marker.evidence_digest,
            "revision": marker.revision,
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
            format!("global usage threshold was updated atomically, including every guarded window of: [{}]", update.host_windows_updated.join(", "))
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
            "applies_to": "legacy-threshold-and-every-guarded-host-window",
            "session_recheck_required": changed,
        })),
    })
}

#[allow(clippy::too_many_lines)]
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
    let zero_action = matches!(
        arguments.action,
        SessionAction::EnableZeroQuotaGuard | SessionAction::DisableZeroQuotaGuard
    );
    if arguments.action == SessionAction::DisableZeroQuotaGuard
        && !arguments.confirm_zero_quota_guard_disable
    {
        return Err(AdapterError::Input(
            "zero-quota opt-out requires --confirm-zero-quota-guard-disable".to_owned(),
        ));
    }
    let reset_action = matches!(
        arguments.action,
        SessionAction::EnableResetGuard | SessionAction::DisableResetGuard
    );
    if reset_action {
        if !currently_enabled {
            return Err(AdapterError::Safety(
                "enable the usage safeguard before changing reset-only protection".to_owned(),
            ));
        }
        if arguments.action == SessionAction::DisableResetGuard {
            if !arguments.confirm_reset_guard_disable {
                return Err(AdapterError::Input(
                    "reset-only disable requires --confirm-reset-guard-disable".to_owned(),
                ));
            }
            let halt = load_halt(runtime, &binding)?;
            if halt.state == OverrideState::Damaged {
                return Err(AdapterError::Safety(
                    "repair the damaged halt before reset-only disable".to_owned(),
                ));
            }
        } else if !config.quota_reset_guard_enabled {
            return Err(AdapterError::Safety(
                "the installed reset guard is disabled; a session override cannot enable it"
                    .to_owned(),
            ));
        }
    }
    let desired_enabled = match arguments.action {
        SessionAction::Enable => true,
        SessionAction::Disable => false,
        SessionAction::Toggle => !currently_enabled,
        SessionAction::EnableResetGuard
        | SessionAction::DisableResetGuard
        | SessionAction::EnableZeroQuotaGuard
        | SessionAction::DisableZeroQuotaGuard => currently_enabled,
    };
    if desired_enabled && !config.ordinary_enabled() {
        return Err(AdapterError::Safety(
            "the installed usage guard is disabled and cannot be enabled by a session override"
                .to_owned(),
        ));
    }
    if !desired_enabled && !arguments.confirm_disable && !zero_action {
        return Err(AdapterError::Input(
            "disabling the current-session usage safeguard requires --confirm-session-disable"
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
        guard_enabled: desired_enabled,
        reset_guard_disabled: match arguments.action {
            SessionAction::EnableResetGuard => false,
            SessionAction::DisableResetGuard => true,
            _ => loaded.control.as_ref().is_some_and(|control| {
                loaded.state == OverrideState::Current && control.reset_guard_disabled
            }),
        },
        zero_quota_guard_disabled: match arguments.action {
            SessionAction::EnableZeroQuotaGuard => false,
            SessionAction::DisableZeroQuotaGuard => true,
            _ => !effective_zero_quota_enabled(&loaded),
        },
        revision,
    };
    let desired_bytes = serde_json::to_vec(&desired)
        .map_err(|error| AdapterError::Internal(format!("cannot encode session control: {error}")))?
        .into_iter()
        .chain(std::iter::once(b'\n'))
        .collect::<Vec<_>>();
    let changed = runtime.publish_runtime(&loaded.relative, &loaded.snapshot, &desired_bytes)?;
    let code = if zero_action {
        if desired.zero_quota_guard_disabled {
            "hive.usage-zero-quota-guard-disabled"
        } else {
            "hive.usage-zero-quota-guard-enabled"
        }
    } else if reset_action {
        if desired.reset_guard_disabled {
            "hive.usage-reset-guard-disabled"
        } else {
            "hive.usage-reset-guard-enabled"
        }
    } else if desired_enabled {
        "hive.usage-session-enabled"
    } else {
        "hive.usage-session-disabled"
    };
    let locator = portable_relative_path(&loaded.relative);
    let mut changed_paths = changed
        .then(|| locator.clone())
        .into_iter()
        .collect::<Vec<_>>();
    if let Ok(Some(path)) = monitor::register(runtime, &target, &binding, &desired_bytes, &config) {
        changed_paths.push(path);
    }
    Ok(ActionResult {
        schema_version: 1,
        action: "ControlUsageSession",
        status: "success",
        exit_code: 0,
        code,
        message: if zero_action {
            "zero-quota protection changed only for this session binding; fresh enforce is required"
                .to_owned()
        } else if reset_action {
            "reset-only protection changed for this binding; threshold protection remains enabled and fresh enforce is required".to_owned()
        } else if desired_enabled {
            "usage safeguard is enabled for the current session binding".to_owned()
        } else {
            "usage safeguard is disabled only for the current session binding".to_owned()
        },
        changed_paths,
        evidence: vec![Evidence {
            kind: "file",
            locator,
            digest: sha256_digest(&desired_bytes),
        }],
        next_action: None,
        data: Some(json!({
            "guard_enabled": desired_enabled,
            "quota_reset_guard_enabled": config.quota_reset_guard_enabled && !desired.reset_guard_disabled,
            "session_recheck_required": reset_action || zero_action,
            "zero_quota_guard_enabled": !desired.zero_quota_guard_disabled,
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
) -> Result<Option<LoopUsagePolicy>, AdapterError> {
    let config = read_effective_config(target, user_root, Some(host))?;
    if !config.target_class.is_configured()
        || config.preflight_disabled()
        || config.enforcement_disabled()
    {
        return Ok(None);
    }
    let view = config.mode_view.clone();
    let hard_cap_project = (!view.is_auto())
        .then(|| {
            config.project_threshold.filter(|project| {
                config
                    .global_threshold
                    .is_some_and(|global| *project > global)
            })
        })
        .flatten();
    Ok(Some(LoopUsagePolicy {
        auto: view.is_auto().then_some(view),
        hard_cap_project,
    }))
}

/// Resolve one policy for a configured Hive project or the Hive source workspace. Other folders
/// are deliberately inactive even when global preferences exist.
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
    if installed.is_none() && !source_workspace {
        return Ok(InstalledUsageConfig {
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
            guard_enabled: false,
            codexbar_fallback_enabled: false,
            quota_reset_guard_enabled: false,
            policy: None,
            guarded_windows: None,
            discord_guard_enabled: false,
            discord_channel_id: None,
            discord_routes: crate::discord::DiscordRoutes::default(),
            discord_request_privacy: "summary".to_owned(),
            discord_message_fields: Vec::new(),
            bytes: Vec::new(),
            config_locator: "usage-guard:not-configured".to_owned(),
            target_class: UsageTargetClass::NonHive,
            mode_view: auto_mode::ModeView::legacy(),
        });
    }
    if let (Some(config), Some(host)) = (installed.as_ref(), requested_host) {
        // OV170-053 fix 3: every selected host is guarded, not only the project's primary one.
        if config.primary_host != host && !host_selected(user_root, host) {
            return Err(AdapterError::Safety(format!(
                "requested host {host} does not match the installed project host {}",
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
    let guard = &global.usage_guard;
    let host = match installed.as_ref() {
        Some(config) => requested_host.map_or_else(|| config.primary_host.clone(), str::to_owned),
        None => requested_host
            .ok_or_else(|| {
                AdapterError::Input(
                    "--host is required for Hive source usage protection".to_owned(),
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
        threshold: guard.stop_remaining_percent,
        global_threshold: Some(guard.stop_remaining_percent),
        project_threshold: None,
        primary_host: host,
        guard_enabled: guard.threshold_enabled(),
        codexbar_fallback_enabled: guard.projection_enabled() && guard.codexbar_fallback_enabled,
        quota_reset_guard_enabled: guard.reset_enabled(),
        policy: guard.policy.clone(),
        guarded_windows: None,
        discord_guard_enabled: guard.projection_enabled() && guard.discord.enabled,
        discord_channel_id: guard
            .discord
            .channel_for(DiscordCategory::UsageGuard)
            .map(str::to_owned),
        discord_routes: crate::discord::DiscordRoutes::from_preferences(&guard.discord),
        discord_request_privacy: "summary".to_owned(),
        discord_message_fields: Vec::new(),
        bytes: global_bytes.clone(),
        config_locator: USER_CONFIG_PATH.to_owned(),
        target_class: UsageTargetClass::Source,
        mode_view: auto_mode::ModeView::legacy(),
    });
    // The requested selected host, which may differ from the project's primary host.
    effective.primary_host = guarded_host;
    let configured_project_threshold = (!effective.project_identity.is_empty())
        .then(|| {
            guard
                .project_overrides
                .get(&effective.project_identity)
                .copied()
        })
        .flatten();
    // In `auto` a project threshold raises the weekly floor only when the project raised it:
    // an explicit override, or a project threshold above the global one (OV170-165).
    let project_raise = configured_project_threshold.or_else(|| {
        (installed_project && effective.threshold > guard.stop_remaining_percent)
            .then_some(effective.threshold)
    });
    let project_threshold =
        installed_project.then_some(configured_project_threshold.unwrap_or(effective.threshold));
    let thresholds = effective_thresholds(
        guard,
        &effective.primary_host,
        project_threshold,
        configured_project_threshold,
    )?;
    effective.threshold = thresholds.strictest();
    effective.mode_view =
        auto_mode::ModeView::from_preferences(guard, &effective.primary_host, project_raise);
    effective.global_threshold = Some(guard.stop_remaining_percent);
    effective.project_threshold = project_threshold;
    effective.guarded_windows = thresholds.windows;
    effective.guard_enabled = guard.threshold_enabled();
    effective.policy.clone_from(&guard.policy);
    effective.codexbar_fallback_enabled =
        guard.projection_enabled() && guard.codexbar_fallback_enabled;
    effective.quota_reset_guard_enabled = guard.reset_enabled();
    effective.discord_guard_enabled = guard.projection_enabled() && guard.discord.enabled;
    effective.discord_channel_id = guard
        .discord
        .channel_for(DiscordCategory::UsageGuard)
        .map(str::to_owned);
    effective.discord_routes = crate::discord::DiscordRoutes::from_preferences(&guard.discord);
    effective.discord_request_privacy = match guard.discord.request_privacy {
        crate::user_setup::DiscordRequestPrivacy::Summary => "summary".to_owned(),
        crate::user_setup::DiscordRequestPrivacy::RawPrompt => "raw-prompt".to_owned(),
    };
    effective.discord_message_fields = guard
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
    effective.target_class = if source_workspace {
        UsageTargetClass::Source
    } else {
        UsageTargetClass::Project
    };
    Ok(effective)
}

/// One host's effective thresholds. Every reader (enforce, status, dispatch verification,
/// `setup --show`, the monitor) takes its floors from [`effective_thresholds`].
pub(crate) struct EffectiveThresholds {
    /// The single legacy floor, used only when `windows` is `None`.
    pub(crate) legacy: u8,
    /// The host's guarded windows with their floors; `None` keeps the legacy threshold.
    pub(crate) windows: Option<Vec<GuardedWindow>>,
}

impl EffectiveThresholds {
    /// The strictest floor in force, reported as `threshold_remaining_percent`.
    pub(crate) fn strictest(&self) -> u8 {
        self.windows
            .as_deref()
            .and_then(|windows| {
                windows
                    .iter()
                    .map(GuardedWindow::stop_remaining_percent)
                    .max()
            })
            .unwrap_or(self.legacy)
    }
}

/// Resolve one host's floors from the global legacy threshold, the host's window choice and a
/// project floor. `legacy_project` raises the legacy threshold; `window_project` (an explicit
/// project override) raises every guarded window floor.
pub(crate) fn effective_thresholds(
    guard: &crate::user_setup::UsageGuardPreferences,
    host: &str,
    legacy_project: Option<u8>,
    window_project: Option<u8>,
) -> Result<EffectiveThresholds, AdapterError> {
    // OV170-053 fix 3: a stored per-tool entry replaces the single floor of that host. Without
    // an older per-window choice, the single-floor check uses the stricter of its two limits.
    let base = guard
        .tools
        .iter()
        .find_map(|(tool, limits)| (tool.as_str() == host).then_some(limits))
        .map_or(guard.stop_remaining_percent, |limits| {
            limits
                .five_hour_remaining_percent
                .max(limits.weekly_remaining_percent)
        });
    Ok(EffectiveThresholds {
        legacy: legacy_project.unwrap_or(base).max(base),
        windows: guarded_windows(guard, host, window_project)?,
    })
}

/// Convert one host's stored window choice. A project override raises every guarded floor.
fn guarded_windows(
    guard: &crate::user_setup::UsageGuardPreferences,
    host: &str,
    project_threshold: Option<u8>,
) -> Result<Option<Vec<GuardedWindow>>, AdapterError> {
    let Some(windows) = guard
        .host_windows
        .iter()
        .find_map(|(selected, windows)| (selected.as_str() == host).then_some(windows))
    else {
        return Ok(None);
    };
    let floor =
        |threshold: Option<u8>| threshold.map(|value| value.max(project_threshold.unwrap_or(0)));
    // A stored per-tool entry (OV170-053 fix 3) supplies the floors of the windows this older
    // per-window choice guards; the choice of windows stays.
    let tool = guard
        .tools
        .iter()
        .find_map(|(tool, limits)| (tool.as_str() == host).then_some(limits));
    let (five_hour, weekly) = match tool {
        Some(limits) if host == "antigravity" && !windows.five_hour_limit => (
            None,
            windows.weekly_stop_remaining_percent.map(|_| {
                limits
                    .five_hour_remaining_percent
                    .max(limits.weekly_remaining_percent)
            }),
        ),
        Some(limits) => (
            windows
                .five_hour_stop_remaining_percent
                .map(|_| limits.five_hour_remaining_percent),
            windows
                .weekly_stop_remaining_percent
                .map(|_| limits.weekly_remaining_percent),
        ),
        None => (
            windows.five_hour_stop_remaining_percent,
            windows.weekly_stop_remaining_percent,
        ),
    };
    [
        (UsageWindow::Session, floor(five_hour)),
        (UsageWindow::Weekly, floor(weekly)),
    ]
    .into_iter()
    .filter_map(|(window, threshold)| threshold.map(|threshold| (window, threshold)))
    .map(|(window, threshold)| {
        GuardedWindow::new(window, threshold).map_err(|_| {
            AdapterError::Safety("stored usage window threshold is invalid".to_owned())
        })
    })
    .collect::<Result<Vec<_>, _>>()
    .map(Some)
}

/// One host's saved window choice as shown by `setup --show` and monitor status. Project
/// overrides can still raise each floor for a registered project.
pub(crate) fn host_window_summary(
    guard: &crate::user_setup::UsageGuardPreferences,
    host: &str,
) -> serde_json::Value {
    let thresholds = effective_thresholds(guard, host, None, None).unwrap_or(EffectiveThresholds {
        legacy: guard.stop_remaining_percent,
        windows: None,
    });
    let Some(guarded) = thresholds.windows.as_deref() else {
        return json!({"host":host,"mode":"legacy","selection":"session-then-weekly",
            "threshold_remaining_percent":thresholds.legacy});
    };
    let windows = guard
        .host_windows
        .iter()
        .find_map(|(selected, windows)| (selected.as_str() == host).then_some(windows));
    if host == "antigravity" && !windows.is_some_and(|windows| windows.five_hour_limit) {
        // Legacy weekly-only Antigravity configuration applies one threshold to each provider pool.
        return json!({"host":host,"mode":"per-window","guard":"provider",
            "windows":[{"window":"provider","threshold_remaining_percent":thresholds.strictest()}]});
    }
    json!({"host":host,"mode":"per-window",
        "five_hour_limit":windows.map(|windows| windows.five_hour_limit),
        "guard":windows.map(|windows| windows.guard),
        "windows":guarded_windows_json(guarded)})
}

fn window_label(window: UsageWindow) -> &'static str {
    match window {
        UsageWindow::Session => "session",
        UsageWindow::Weekly => "weekly",
        UsageWindow::Provider => "provider",
    }
}

fn guarded_windows_json(guarded: &[GuardedWindow]) -> serde_json::Value {
    json!(guarded
        .iter()
        .map(|entry| json!({"window":window_label(entry.window()),
            "threshold_remaining_percent":entry.stop_remaining_percent()}))
        .collect::<Vec<_>>())
}

#[allow(clippy::too_many_lines)]
fn parse_installed_config(bytes: Vec<u8>) -> Result<InstalledUsageConfig, AdapterError> {
    validate_config(&bytes)?;
    let (threshold, _) = threshold_range(&bytes)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| AdapterError::Safety("installed harness.toml must be UTF-8".to_owned()))?;
    let table = toml::from_str::<toml::Table>(text).map_err(|error| {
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
    let guard_enabled = required_config_bool(&table, "usage_guard_enabled")?;
    let codexbar_fallback_enabled = required_config_bool(&table, "codexbar_fallback_enabled")?;
    let discord_guard_enabled =
        optional_config_bool(&table, "discord_guard_enabled")?.unwrap_or(false);
    let discord_channel_id = optional_config_string(&table, "discord_channel_id")?;
    let discord_request_privacy = optional_config_string(&table, "discord_request_privacy")?
        .unwrap_or_else(|| "summary".to_owned());
    let discord_message_fields = optional_config_string_array(&table, "discord_message_fields")?
        .unwrap_or_else(crate::discord::default_message_fields);
    if codexbar_fallback_enabled && !guard_enabled {
        return Err(AdapterError::Safety(
            "installed harness.toml cannot enable CodexBar fallback while the usage guard is disabled"
                .to_owned(),
        ));
    }
    if discord_guard_enabled && !guard_enabled {
        return Err(AdapterError::Safety(
            "installed harness.toml cannot enable Discord notification while the usage guard is disabled"
                .to_owned(),
        ));
    }
    // A legacy `discord_webhook_url_env` from a render before 0.17.0 is ignored: Hive has no
    // webhook path, and Discord stays `channel-not-configured` until a channel ID is saved.
    match (discord_guard_enabled, discord_channel_id.as_deref()) {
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
        guard_enabled,
        codexbar_fallback_enabled,
        quota_reset_guard_enabled: true,
        policy: None,
        guarded_windows: None,
        discord_guard_enabled,
        discord_channel_id,
        // The project harness stores only the usage-guard channel; other routes live in the
        // user setup.
        discord_routes: crate::discord::DiscordRoutes::default(),
        discord_request_privacy,
        discord_message_fields,
        bytes,
        config_locator: CONFIG_PATH.to_owned(),
        target_class: UsageTargetClass::Project,
        mode_view: auto_mode::ModeView::legacy(),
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
        || PathBuf::from(".hive/runtime/usage-guard"),
        |scope| {
            Path::new(".hive/runtime/usage-guard/targets")
                .join(scope.strip_prefix("sha256:").unwrap_or(scope))
        },
    );
    base.join("sessions").join(digest).join("control.json")
}

/// Whether `hive usage session --action disable` turned the guard off for this host session in
/// the Hive project or source workspace that holds `cwd` (OV170-234). The host hook knows the
/// session and its folder, not the process, so a control of this session from any process
/// counts. Any error reads as "not disabled".
pub(crate) fn hook_session_disabled(
    cwd: &Path,
    user_root: &Path,
    host: &str,
    session_id: &str,
) -> bool {
    let Some(project) = cwd
        .ancestors()
        .take(64)
        .find(|path| path.join(CONFIG_PATH).is_file() || path.join("hive-source.json").is_file())
    else {
        return false;
    };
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
                && !control.guard_enabled
        })
}

/// Turn the guard off for `session` in a new Hive project at `project` (test helper for the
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
        confirm_reset_guard_disable: false,
        confirm_zero_quota_guard_disable: false,
    })
    .expect("disable the session guard");
}

fn halt_path(binding: &SessionBinding) -> PathBuf {
    control_path(binding).with_file_name("halt.json")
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

fn load_halt(target: &PinnedTarget, binding: &SessionBinding) -> Result<LoadedHalt, AdapterError> {
    let relative = halt_path(binding);
    let snapshot = target.snapshot(&relative)?;
    let Some(bytes) = snapshot.bytes().map(<[u8]>::to_vec) else {
        return Ok(LoadedHalt {
            relative,
            snapshot,
            bytes: None,
            marker: None,
            state: OverrideState::Absent,
        });
    };
    if bytes.len() > MAX_CONTROL_BYTES {
        return Err(AdapterError::Safety(
            "session halt marker exceeds the bounded runtime size".to_owned(),
        ));
    }
    let marker: HaltMarker = match serde_json::from_slice(&bytes) {
        Ok(marker) => marker,
        Err(_) => {
            return Ok(LoadedHalt {
                relative,
                snapshot,
                bytes: Some(bytes),
                marker: None,
                state: OverrideState::Damaged,
            });
        }
    };
    if !matches!(marker.schema_version, 1 | 2)
        || marker.host_scope != binding.host_scope
        || marker.session_id_digest != binding.session_digest
        || !is_sha256_digest(&marker.evidence_digest)
        || !matches!(
            marker.decision.as_str(),
            "halted"
                | "quota-exhausted"
                | "usage-unknown"
                | "usage-reset"
                | "observed"
                | "usage-warning"
        )
        || !matches!(
            marker.selected_window.as_str(),
            // `provider`: a capture whose only window is a provider pool, such as a Claude
            // gateway spend limit; enforcement writes that label, so it must read back.
            "session" | "weekly" | "provider" | "multiple" | "unknown"
        )
        || !(0..=99).contains(&marker.threshold_remaining_percent)
        || marker
            .policy_digest
            .as_deref()
            .is_some_and(|digest| !is_sha256_digest(digest))
        || (marker.schema_version == 2 && marker.policy_digest.is_none())
        || marker
            .remaining_percent
            .is_some_and(|value| !value.is_finite() || !(0.0..=100.0).contains(&value))
        || marker.revision == 0
    {
        return Err(AdapterError::Safety(
            "session halt marker binding is invalid".to_owned(),
        ));
    }
    let state = if marker.process_id == binding.process_id {
        OverrideState::Current
    } else {
        OverrideState::Stale
    };
    Ok(LoadedHalt {
        relative,
        snapshot,
        bytes: Some(bytes),
        marker: Some(marker),
        state,
    })
}

fn halt_recheck_reason(halt: &LoadedHalt, policy_digest: &str) -> &'static str {
    let Some(marker) = halt.marker.as_ref() else {
        return if halt.state == OverrideState::Damaged {
            "damaged-record"
        } else {
            "fresh-check"
        };
    };
    if marker.schema_version == 1 {
        "legacy-format"
    } else if halt.state == OverrideState::Stale {
        "process-changed"
    } else if marker.policy_digest.as_deref() != Some(policy_digest) {
        "policy-changed"
    } else {
        "previous-halt"
    }
}

fn is_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn effective_reset_enabled(loaded: &LoadedControl, installed_enabled: bool) -> bool {
    installed_enabled
        && !loaded.control.as_ref().is_some_and(|control| {
            loaded.state == OverrideState::Current && control.reset_guard_disabled
        })
}

fn effective_zero_quota_enabled(loaded: &LoadedControl) -> bool {
    !loaded.control.as_ref().is_some_and(|control| {
        loaded.state == OverrideState::Current && control.zero_quota_guard_disabled
    })
}

fn effective_enabled(loaded: &LoadedControl, installed_enabled: bool) -> bool {
    if !installed_enabled {
        return false;
    }
    if loaded.state != OverrideState::Current {
        return true;
    }
    loaded
        .control
        .as_ref()
        .is_none_or(|control| control.guard_enabled)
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
        OverrideState::Damaged => "damaged",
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
        bind_session, capture_and_settle, claude_capture_path, control_path, control_session,
        effective_enabled, enforce, halt_path, native_then_consented_fallback,
        native_usage_direction, native_usage_value, parse_installed_config, parse_threshold,
        read_claude_capture_snapshot, read_effective_config, set_threshold, status, ActionResult,
        AdapterError, CaptureArguments, EnforceArguments, FileSnapshot, LoadedControl,
        OverrideState, ParsedBinding, SessionAction, SessionArguments, SessionBinding,
        SessionControl, StatusArguments, ThresholdArguments, MAX_CONTROL_BYTES,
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
    fn dispatch_proof_reuses_one_observation_and_rejects_policy_control_or_halt_drift() {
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
        let preflight = super::dispatch_preflight(
            root.path(),
            "claude",
            session,
            1,
            None,
            Some("absent-run"),
            None,
            |_| Ok(()),
        );
        // An allowing observation does not read run titles or require a notification artifact.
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

        let halt_path = root.path().join(halt_path(&binding));
        let halt = fs::read(&halt_path).expect("halt baseline");
        let mut changed = halt.clone();
        changed.push(b' ');
        fs::write(&halt_path, changed).expect("concurrent halt edit");
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
        fs::write(&halt_path, halt).expect("restore exact baseline");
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
            confirm_reset_guard_disable: false,
            confirm_zero_quota_guard_disable: false,
        })
        .expect("disable");
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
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
            "schema_version = 1\nharness_version = \"{version}\"\nsource_release_version = \"{version}\"\ninterface_language = \"en\"\nprimary_host = \"{host}\"\nusage_guard_enabled = {enabled}\ncodexbar_fallback_enabled = {fallback_enabled}\nusage_stop_remaining_percent = 20\n"
        )
        .into_bytes()
    }

    pub(super) fn write_global_config(root: &std::path::Path, threshold: u8) {
        let config = root.join(".hive/config");
        fs::create_dir_all(&config).expect("global config directory");
        fs::write(
            config.join("user-setup.yml"),
            format!(
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_guard:\n  enabled: true\n  stop_remaining_percent: {threshold}\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n    enabled: false\n    request_privacy: summary\n    message_fields:\n      - remaining-usage\n      - project\n"
            ),
        )
        .expect("global setup");
    }

    fn write_disabled_policy(root: &std::path::Path, host: &str) {
        let mut policy = hive_core::preferences::UsageProtection::from_legacy(true, true, true);
        policy.enforcement_enabled = false;
        write_version_two_policy(root, host, policy);
    }

    #[test]
    fn legacy_migration_preserves_same_session_opt_out_and_independent_zero_protection() {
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
            confirm_reset_guard_disable: false,
            confirm_zero_quota_guard_disable: false,
        })
        .unwrap();
        let control_file = project.path().join(control_path(&bound));
        let before = fs::read(&control_file).unwrap();
        write_version_two_policy(
            user.path(),
            "claude",
            hive_core::preferences::UsageProtection::from_legacy(true, true, false),
        );
        let shown = status(&StatusArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap();
        let data = shown.data.unwrap();
        assert_eq!(data["guard_enabled"], false);
        assert_eq!(data["zero_quota_guard_enabled"], true);
        assert_eq!(fs::read(&control_file).unwrap(), before);
        let args = EnforceArguments {
            target: project.path().into(),
            binding: parsed,
            account_digest: None,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
            run_id: None,
            automatic: false,
        };
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        write_current_capture(project.path(), &bound, 1, reset);
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-allowed");
        write_current_capture(project.path(), &bound, 0, reset);
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-quota-exhausted");
        assert_eq!(fs::read(&control_file).unwrap(), before);
    }

    fn write_version_two_policy(
        root: &std::path::Path,
        host: &str,
        policy: hive_core::preferences::UsageProtection,
    ) {
        write_global_config(root, 20);
        let path = root.join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["schema_version"] = json!(2);
        config["selected_hosts"] = json!([host]);
        config["usage_guard"]
            .as_object_mut()
            .unwrap()
            .remove("enabled");
        config["usage_guard"].as_object_mut().unwrap().extend(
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
        let guard = config["usage_guard"].as_object_mut().unwrap();
        match windows {
            Some(windows) => guard.insert("host_windows".into(), json!({ "claude": windows })),
            None => guard.remove("host_windows"),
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
                "--stop-used-percent".into(),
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
        wrong_direction[6] = "--stop-remaining-percent".into();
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
            hive_core::preferences::UsageProtection::from_legacy(true, false, false),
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
                json!({"five_hour_limit":true,"guard":"both","five_hour_stop_remaining_percent":20,"weekly_stop_remaining_percent":30}),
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
        assert_eq!(stored["usage_guard"]["stop_remaining_percent"], 20);
        assert_eq!(
            stored["usage_guard"]["host_windows"]["claude"]["weekly_stop_remaining_percent"],
            35
        );
        assert_eq!(
            stored["usage_guard"]["host_windows"]["claude"]["five_hour_stop_remaining_percent"],
            20
        );
    }

    #[test]
    fn antigravity_shows_legacy_provider_and_five_hour_windows() {
        let user = temporary_target();
        write_version_two_policy(
            user.path(),
            "antigravity",
            hive_core::preferences::UsageProtection::from_legacy(true, false, false),
        );
        let path = user.path().join(".hive/config/user-setup.yml");
        let mut config: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
        let parse = |config: &Value| {
            crate::user_setup::parse_and_validate_installed_config(
                serde_yaml::to_string(config).unwrap().as_bytes(),
            )
        };
        config["usage_guard"]["host_windows"] = json!({"antigravity":{"five_hour_limit":false,
            "guard":"weekly","weekly_stop_remaining_percent":25}});
        let stored = parse(&config).unwrap();
        assert_eq!(
            super::host_window_summary(&stored.usage_guard, "antigravity"),
            json!({"host":"antigravity","mode":"per-window","guard":"provider",
                "windows":[{"window":"provider","threshold_remaining_percent":25}]})
        );
        config["usage_guard"]["host_windows"] = json!({"antigravity":{"five_hour_limit":true,
            "guard":"both","five_hour_stop_remaining_percent":15,"weekly_stop_remaining_percent":25}});
        let stored_five = parse(&config).unwrap();
        assert_eq!(
            super::host_window_summary(&stored_five.usage_guard, "antigravity"),
            json!({"host":"antigravity","mode":"per-window","five_hour_limit":true,"guard":"both",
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
            hive_core::preferences::UsageProtection::from_legacy(true, false, false),
        );
        set_host_windows(
            user.path(),
            Some(json!({"five_hour_limit":true,"guard":"both",
                "five_hour_stop_remaining_percent":30,"weekly_stop_remaining_percent":10})),
        );
        let parsed = ParsedBinding {
            session_id: "threshold-command".into(),
            process_id: 9,
        };
        let bound = bind_session(&parsed, "claude");
        let args = EnforceArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            account_digest: None,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
            run_id: None,
            automatic: false,
        };
        write_windows(project.path(), &bound, Some(20.0), Some(50.0));
        let before = enforce(&args).unwrap();
        assert_eq!(before.code, "hive.usage-limited");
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
        // Enforce, status, `setup --show` and the stored file now read the same floors.
        let both = json!([{"window":"session","threshold_remaining_percent":15},
            {"window":"weekly","threshold_remaining_percent":15}]);
        let allowed = enforce(&args).unwrap();
        assert_eq!(allowed.code, "hive.usage-allowed", "{:?}", allowed.data);
        assert_eq!(
            allowed.data.as_ref().unwrap()["threshold_remaining_percent"],
            15
        );
        assert_eq!(allowed.data.as_ref().unwrap()["guarded_windows"], both);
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
        assert_eq!(shown.data.as_ref().unwrap()["guarded_windows"], both);
        let stored = crate::user_setup::parse_and_validate_installed_config(
            &fs::read(user.path().join(".hive/config/user-setup.yml")).unwrap(),
        )
        .unwrap();
        assert_eq!(stored.usage_guard.stop_remaining_percent, 15);
        assert_eq!(
            super::host_window_summary(&stored.usage_guard, "claude")["windows"],
            both
        );
        // The weekly floor moved up from 10 to 15 as well.
        write_windows(project.path(), &bound, Some(90.0), Some(12.0));
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-limited");
        assert_eq!(set(15).code, "hive.usage-global-threshold-unchanged");
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn per_host_windows_check_only_the_guarded_windows_against_their_thresholds() {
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
            hive_core::preferences::UsageProtection::from_legacy(true, false, false),
        );
        let parsed = ParsedBinding {
            session_id: "host-windows".into(),
            process_id: 9,
        };
        let bound = bind_session(&parsed, "claude");
        let args = EnforceArguments {
            target: project.path().into(),
            binding: parsed,
            account_digest: None,
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
            run_id: None,
            automatic: false,
        };
        let check = |windows: Option<Value>, session: Option<f64>, weekly: Option<f64>| {
            set_host_windows(user.path(), windows);
            write_windows(project.path(), &bound, session, weekly);
            enforce(&args).unwrap()
        };
        let weekly_only =
            json!({"five_hour_limit":true,"guard":"weekly","weekly_stop_remaining_percent":10});
        // B: an exhausted 5-hour window is not guarded, so it neither blocks nor needs data.
        let result = check(Some(weekly_only.clone()), Some(0.0), Some(50.0));
        assert_eq!(result.code, "hive.usage-allowed", "{:?}", result.data);
        assert_eq!(
            result.data.as_ref().unwrap()["guarded_windows"][0]["window"],
            "weekly"
        );
        assert_eq!(
            check(Some(weekly_only.clone()), None, Some(50.0)).code,
            "hive.usage-allowed"
        );
        let blocked = check(Some(weekly_only), Some(90.0), Some(10.0));
        assert_eq!(blocked.code, "hive.usage-limited");
        assert_eq!(blocked.data.as_ref().unwrap()["selected_window"], "weekly");
        // No 5-hour limit: weekly only.
        let no_limit =
            json!({"five_hour_limit":false,"guard":"weekly","weekly_stop_remaining_percent":30});
        assert_eq!(
            check(Some(no_limit.clone()), Some(0.0), Some(31.0)).code,
            "hive.usage-allowed"
        );
        assert_eq!(
            check(Some(no_limit), Some(99.0), Some(30.0)).code,
            "hive.usage-limited"
        );
        // A: only the 5-hour window, at its own threshold.
        let five_hour = json!({"five_hour_limit":true,"guard":"five-hour",
            "five_hour_stop_remaining_percent":40});
        assert_eq!(
            check(Some(five_hour.clone()), Some(41.0), Some(0.0)).code,
            "hive.usage-allowed"
        );
        assert_eq!(
            check(Some(five_hour.clone()), Some(40.0), Some(99.0)).code,
            "hive.usage-limited"
        );
        // OV160-013 U1: a missing guarded window warns and work continues.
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
        // C: either window at or under its own threshold blocks.
        let both = json!({"five_hour_limit":true,"guard":"both",
            "five_hour_stop_remaining_percent":30,"weekly_stop_remaining_percent":10});
        assert_eq!(
            check(Some(both.clone()), Some(31.0), Some(11.0)).code,
            "hive.usage-allowed"
        );
        let session_low = check(Some(both.clone()), Some(30.0), Some(90.0));
        assert_eq!(session_low.code, "hive.usage-limited");
        assert_eq!(
            session_low.data.as_ref().unwrap()["selected_window"],
            "session"
        );
        // A missing window cannot hide a measured window at its floor.
        let partial = check(Some(both.clone()), None, Some(10.0));
        assert_eq!(partial.code, "hive.usage-limited");
        assert_eq!(partial.data.as_ref().unwrap()["selected_window"], "weekly");
        assert_eq!(
            check(Some(both.clone()), None, Some(90.0)).code,
            "hive.usage-observation-warning"
        );
        let weekly_low = check(Some(both), Some(90.0), Some(10.0));
        assert_eq!(weekly_low.code, "hive.usage-limited");
        assert_eq!(
            weekly_low.data.as_ref().unwrap()["selected_window"],
            "weekly"
        );
        // Legacy: no per-host entry keeps session precedence with the single threshold.
        assert_eq!(
            check(None, Some(50.0), Some(5.0)).code,
            "hive.usage-allowed"
        );
        assert_eq!(check(None, None, Some(5.0)).code, "hive.usage-limited");
    }

    #[test]
    fn session_disable_makes_a_missing_measurement_non_blocking_without_a_halt() {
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
        let args = EnforceArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            account_digest: None,
            user_root: None,
            host: Some("claude".into()),
            run_id: None,
            automatic: false,
        };
        let unknown = enforce(&args).unwrap();
        assert_eq!(unknown.code, "hive.usage-observation-warning");
        assert_eq!(unknown.exit_code, 0);
        assert_eq!(
            unknown.data.as_ref().unwrap()["missing_windows"],
            json!(["session", "weekly"])
        );
        assert!(unknown.next_action.is_some());
        let halt_file = project.path().join(halt_path(&bound));
        assert!(halt_file.exists());
        control_session(&SessionArguments {
            target: project.path().into(),
            binding: parsed.clone(),
            user_root: None,
            host: Some("claude".into()),
            action: SessionAction::Disable,
            confirm_disable: true,
            confirm_reset_guard_disable: false,
            confirm_zero_quota_guard_disable: false,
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
        let before = fs::read(&halt_file).unwrap();
        for _ in 0..2 {
            let result = enforce(&args).unwrap();
            assert_eq!(result.exit_code, 0);
            assert_eq!(result.code, "hive.usage-session-bypassed");
            assert!(result
                .changed_paths
                .iter()
                .all(|path| !path.contains("halt")));
            assert_eq!(fs::read(&halt_file).unwrap(), before);
        }
        // A measured zero quota still blocks while the zero-quota guard remains on.
        write_windows(project.path(), &bound, Some(50.0), Some(0.0));
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-quota-exhausted");
    }

    /// Contract between enforce and dispatch: every exit-0 enforce code either authorizes
    /// automatic dispatch through `verify_dispatch_preflight` or is rejected by
    /// `dispatch_preflight` itself. A blocked result never passes.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn every_exit_zero_enforce_code_has_a_matching_dispatch_verification() {
        #[derive(Clone, Copy)]
        enum Setup {
            Measured(f64),
            Missing,
            SessionDisabledMissing,
            SessionDisabledZeroOff,
            SessionDisabledMeasuredZero,
            MasterOff,
            PreflightOff,
            WarnOnMissing,
            NonHive,
        }
        // (setup, enforce code, exit code, the automatic check permits, verify passes)
        let table = [
            (Setup::Measured(75.0), "hive.usage-allowed", 0, true, true),
            // OV160-013 U1: a missing measurement warns and dispatch may continue.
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
                Setup::SessionDisabledZeroOff,
                "hive.usage-session-bypassed",
                0,
                true,
                true,
            ),
            (
                Setup::SessionDisabledMeasuredZero,
                "hive.usage-quota-exhausted",
                3,
                false,
                false,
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
            (Setup::NonHive, "hive.usage-not-configured", 0, false, false),
        ];
        for (setup, code, exit, accepted, verified) in table {
            let user = temporary_target();
            let mut policy = hive_core::preferences::UsageProtection {
                enforcement_enabled: !matches!(setup, Setup::MasterOff),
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
            let session = |action, zero| SessionArguments {
                target: project.path().into(),
                binding: parsed.clone(),
                user_root: Some(user.path().to_owned()),
                host: Some("claude".into()),
                action,
                confirm_disable: true,
                confirm_reset_guard_disable: false,
                confirm_zero_quota_guard_disable: zero,
            };
            if matches!(
                setup,
                Setup::SessionDisabledMissing
                    | Setup::SessionDisabledZeroOff
                    | Setup::SessionDisabledMeasuredZero
            ) {
                control_session(&session(SessionAction::Disable, false)).unwrap();
            }
            if matches!(setup, Setup::SessionDisabledZeroOff) {
                control_session(&session(SessionAction::DisableZeroQuotaGuard, true)).unwrap();
            }
            // OV170-172: the automatic check for `hive run resume`, a path older than the modes.
            let answer = super::authorize_automatic_dispatch(
                &super::AutomaticRequest {
                    target: project.path(),
                    host: "claude",
                    session_id: "dispatch-contract",
                    process_id: 9,
                    user_root: Some(user.path()),
                    kind: super::AutomaticKind::RunResume,
                    task_id: "no-run:exec",
                    run_id: Some("no-run"),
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
                let direct = enforce(&EnforceArguments {
                    target: project.path().into(),
                    binding: parsed.clone(),
                    account_digest: None,
                    user_root: Some(user.path().to_owned()),
                    host: Some("claude".into()),
                    run_id: None,
                    automatic: false,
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
                control_session(&session(SessionAction::Enable, false)).unwrap();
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

    #[test]
    fn version_two_preflight_reasons_are_independent_across_all_flag_combinations() {
        for bits in 0..8 {
            let threshold = bits & 1 != 0;
            let reset = bits & 2 != 0;
            let zero = bits & 4 != 0;
            let user = temporary_target();
            let mut policy = hive_core::preferences::UsageProtection {
                enforcement_enabled: true,
                ..Default::default()
            };
            policy.preflight.threshold_enabled = threshold;
            policy.preflight.reset_enabled = reset;
            policy.preflight.zero_quota_enabled = zero;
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
            let args = EnforceArguments {
                target: project.path().to_owned(),
                binding: parsed,
                user_root: Some(user.path().to_owned()),
                host: Some("claude".to_owned()),
                account_digest: None,
                run_id: None,
                automatic: false,
            };
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let cases = [
                (
                    10,
                    now + 3600,
                    if threshold {
                        "hive.usage-limited"
                    } else {
                        "hive.usage-allowed"
                    },
                ),
                (
                    0,
                    now + 3600,
                    if zero {
                        "hive.usage-quota-exhausted"
                    } else if threshold {
                        "hive.usage-limited"
                    } else {
                        "hive.usage-allowed"
                    },
                ),
                (
                    100,
                    now + 7200,
                    if reset {
                        "hive.usage-reset"
                    } else {
                        "hive.usage-allowed"
                    },
                ),
                (100, now + 7200, "hive.usage-allowed"),
            ];
            for (remaining, reset_at, expected) in cases {
                write_current_capture(project.path(), &bound, remaining, reset_at);
                let result = enforce(&args).unwrap();
                assert_eq!(
                    result.code,
                    if bits == 0 {
                        "hive.usage-preflight-disabled"
                    } else {
                        expected
                    },
                    "bits={bits}, remaining={remaining}"
                );
                if bits == 2 && remaining == 0 {
                    let preflight = super::dispatch_preflight(
                        project.path(),
                        "claude",
                        "independent-flags",
                        7,
                        Some(user.path()),
                        Some("no-run"),
                        None,
                        |_| Ok(()),
                    )
                    .unwrap();
                    assert_eq!(preflight.result.code, "hive.usage-allowed");
                    super::verify_dispatch_preflight(&preflight).unwrap();
                }
            }
        }
    }

    #[test]
    fn valid_preflight_reports_low_and_zero_notices_without_changing_selected_checks() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageProtection {
            enforcement_enabled: true,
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
        let arguments = EnforceArguments {
            target: project.path().to_owned(),
            binding,
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
            run_id: None,
            automatic: false,
        };
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        write_current_capture(project.path(), &bound, 5, reset);
        let first = enforce(&arguments).unwrap();
        assert_eq!(first.code, "hive.usage-allowed");
        assert_eq!(first.data.unwrap()["notices"][0]["kind"], "quota-low");
        assert_eq!(
            enforce(&arguments).unwrap().data.unwrap()["notices"],
            json!([])
        );
        write_current_capture(project.path(), &bound, 0, reset);
        let exhausted = enforce(&arguments).unwrap();
        assert_eq!(exhausted.code, "hive.usage-quota-exhausted");
        assert_eq!(exhausted.data.unwrap()["notices"][0]["kind"], "quota-empty");
    }

    #[test]
    fn warning_policy_continues_without_observation_and_deduplicates_across_sessions() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageProtection {
            enforcement_enabled: true,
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
            Some("no-run"),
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
            let result = enforce(&EnforceArguments {
                target: project.path().to_owned(),
                binding: ParsedBinding {
                    session_id: session.to_owned(),
                    process_id,
                },
                user_root: Some(user.path().to_owned()),
                host: Some("claude".to_owned()),
                account_digest: None,
                run_id: None,
                automatic: false,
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
        let blocked = enforce(&EnforceArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "strict-session".to_owned(),
                process_id: 7,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
            run_id: None,
            automatic: false,
        })
        .unwrap();
        // OV160-013 U1: the strict choice no longer blocks an absent measurement.
        assert_eq!(blocked.code, "hive.usage-observation-warning");
        assert_eq!(blocked.exit_code, 0);
    }

    #[test]
    fn warning_outage_preserves_reset_baseline_and_rearms_notices_after_recovery() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageProtection {
            enforcement_enabled: true,
            ..Default::default()
        };
        policy.preflight.reset_enabled = true;
        write_version_two_policy(user.path(), "claude", policy);
        let project = temporary_target();
        fs::create_dir_all(project.path().join(".hive/config")).unwrap();
        fs::write(
            project.path().join(".hive/config/harness.toml"),
            installed_config("claude", true, false),
        )
        .unwrap();
        let args = EnforceArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "warning-baseline".to_owned(),
                process_id: 7,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
            run_id: None,
            automatic: false,
        };
        let bound = bind_session(&args.binding, "claude");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        write_current_capture(project.path(), &bound, 50, now + 3600);
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-allowed");
        let capture = project
            .path()
            .join(claude_capture_path(&bound.session_digest).unwrap());
        fs::remove_file(&capture).unwrap();
        let warning = enforce(&args).unwrap();
        assert_eq!(warning.code, "hive.usage-observation-warning");
        assert!(warning.data.unwrap()["notice"].is_object());
        let root = PinnedTarget::open(project.path()).unwrap();
        let marker = super::load_halt(&root, &bound).unwrap().marker.unwrap();
        assert_eq!(marker.snapshots.len(), 1);
        assert_eq!(
            marker.snapshots[0].remaining_percent.to_bits(),
            50.0_f64.to_bits()
        );
        write_current_capture(project.path(), &bound, 100, now + 7200);
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-reset");
        fs::remove_file(&capture).unwrap();
        let next_outage = enforce(&args).unwrap();
        assert_eq!(next_outage.code, "hive.usage-observation-warning");
        assert!(next_outage.data.unwrap()["notice"].is_object());
    }

    #[test]
    fn warning_notice_opt_out_and_damaged_notice_state_do_not_block_work() {
        let user = temporary_target();
        let mut policy = hive_core::preferences::UsageProtection {
            enforcement_enabled: true,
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
        let args = EnforceArguments {
            target: project.path().to_owned(),
            binding: ParsedBinding {
                session_id: "notice-disabled".to_owned(),
                process_id: 7,
            },
            user_root: Some(user.path().to_owned()),
            host: Some("claude".to_owned()),
            account_digest: None,
            run_id: None,
            automatic: false,
        };
        let hidden = enforce(&args).unwrap();
        assert_eq!(hidden.exit_code, 0);
        assert!(hidden.data.unwrap()["notice"].is_null());
        let notices = user.path().join(".hive/runtime/usage-notices");
        assert!(!notices.exists());
        policy.warnings_enabled = true;
        write_version_two_policy(user.path(), "claude", policy);
        assert!(enforce(&args).unwrap().data.unwrap()["notice"].is_object());
        let notice = fs::read_dir(notices)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(&notice, b"damaged derived notice state").unwrap();
        let continued = enforce(&args).unwrap();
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
            for path in [control_path(&bound), halt_path(&bound)] {
                let path = project.path().join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, b"damaged legacy runtime").unwrap();
            }
            let args = EnforceArguments {
                target: project.path().to_owned(),
                binding: parsed.clone(),
                account_digest: None,
                user_root: Some(user.path().to_owned()),
                host: Some(host.to_owned()),
                run_id: None,
                automatic: false,
            };
            let enforced = enforce(&args).unwrap();
            assert_eq!(enforced.code, "hive.usage-disabled");
            assert_eq!(enforced.exit_code, 0);
            assert_eq!(enforced.changed_paths, Vec::<String>::new());
            let data = enforced.data.unwrap();
            assert_eq!(data["policy_evaluated"], true);
            assert_eq!(data["enforcement_enabled"], false);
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
            for path in [control_path(&bound), halt_path(&bound)] {
                assert_eq!(
                    fs::read(project.path().join(path)).unwrap(),
                    b"damaged legacy runtime"
                );
            }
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
            Some("not-created"),
            None,
            |_| panic!("disabled guard requested an observation"),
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
        config["usage_guard"]["enforcement_enabled"] = json!(true);
        fs::write(path, serde_yaml::to_string(&config).unwrap()).unwrap();
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
    }

    #[test]
    fn installed_usage_consent_is_required_and_validated_for_every_host() {
        for host in ["codex", "claude", "antigravity"] {
            let enabled = parse_installed_config(installed_config(host, true, false))
                .expect("enabled config");
            assert!(enabled.guard_enabled);
            assert!(!enabled.codexbar_fallback_enabled);

            let disabled = parse_installed_config(installed_config(host, false, false))
                .expect("disabled config");
            assert!(!disabled.guard_enabled);
            assert!(!disabled.codexbar_fallback_enabled);

            assert!(parse_installed_config(installed_config(host, false, true)).is_err());
        }

        let missing = String::from_utf8(installed_config("codex", true, false))
            .expect("UTF-8 config")
            .replace("usage_guard_enabled = true\n", "");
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
            "discord_guard_enabled = true\ndiscord_channel_id = \"123456789012345678\"\n",
        ))
        .expect("Discord config");
        assert!(config.discord_guard_enabled);
        assert_eq!(
            config.discord_channel_id.as_deref(),
            Some("123456789012345678")
        );

        // A render from before 0.17.0 keeps Discord on, drops the webhook name and waits for a
        // channel ID.
        let legacy = parse_installed_config(with(
            "discord_guard_enabled = true\ndiscord_webhook_url_env = \"HIVE_DISCORD_WEBHOOK_URL\"\n",
        ))
        .expect("legacy Discord config");
        assert!(legacy.discord_guard_enabled);
        assert!(legacy.discord_channel_id.is_none());
        // The project harness carries only the usage-guard channel; other categories have no
        // route without the user setup.
        assert_eq!(
            config.discord_route(crate::discord::DiscordCategory::Mediation),
            (false, None)
        );
        assert_eq!(
            config.discord_route(crate::discord::DiscordCategory::UsageGuard),
            (true, Some("123456789012345678"))
        );

        for invalid in [
            "discord_guard_enabled = true\ndiscord_channel_id = \"HIVE_DISCORD_WEBHOOK_URL\"\n",
            "discord_guard_enabled = true\ndiscord_channel_id = \"1234\"\n",
            "discord_channel_id = \"123456789012345678\"\n",
        ] {
            assert!(parse_installed_config(with(invalid)).is_err(), "{invalid}");
        }
    }

    /// OV170-060: one bot, one default channel, and an own channel only for split categories.
    /// A pre-OV170-060 single `channel_id` becomes the default, so nothing moves.
    #[test]
    fn effective_discord_routes_each_category_through_the_user_layout() {
        use crate::discord::DiscordCategory::{self, Decision, Loop, Mediation, UsageGuard};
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
        global["usage_guard"]["discord"]["enabled"] = json!(true);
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
        global["usage_guard"]["discord"]["channel_id"] = json!("100000000000000001");
        let legacy = effective(&global);
        for category in DiscordCategory::ALL {
            assert_eq!(
                legacy.discord_route(category),
                (true, Some("100000000000000001"))
            );
        }

        // The maintainer's layout: default `sessions`, usage-guard alerts split out.
        let discord = &mut global["usage_guard"]["discord"];
        discord.as_object_mut().unwrap().remove("channel_id");
        discord["default_channel_id"] = json!("100000000000000001");
        discord["layout"] = json!("split");
        discord["category_channels"] = json!({"usage-guard": "200000000000000002"});
        let partial = effective(&global);
        assert_eq!(
            partial.discord_route(UsageGuard),
            (true, Some("200000000000000002"))
        );
        for category in [Loop, Decision, Mediation] {
            assert_eq!(
                partial.discord_route(category),
                (true, Some("100000000000000001"))
            );
        }

        // Every category split out: five channels.
        let discord = &mut global["usage_guard"]["discord"];
        discord["category_channels"] = json!({"usage-guard": "200000000000000002",
            "loop": "300000000000000003", "decision": "400000000000000004",
            "mediation": "500000000000000005"});
        let full = effective(&global);
        for (category, id) in [
            (UsageGuard, "200000000000000002"),
            (Loop, "300000000000000003"),
            (Decision, "400000000000000004"),
            (Mediation, "500000000000000005"),
        ] {
            assert_eq!(full.discord_route(category), (true, Some(id)));
        }
    }

    #[test]
    fn installed_disable_keeps_zero_quota_protection_and_missing_usage_warns() {
        for host in ["claude", "antigravity"] {
            let directory = temporary_target();
            let config = directory.path().join(".hive/config");
            fs::create_dir_all(&config).expect("config directory");
            fs::write(
                config.join("harness.toml"),
                installed_config(host, false, false),
            )
            .expect("installed config");
            let result = enforce(&EnforceArguments {
                target: directory.path().to_owned(),
                binding: ParsedBinding {
                    session_id: format!("{host}-session"),
                    process_id: 7,
                },
                account_digest: None,
                user_root: None,
                host: None,
                run_id: None,
                automatic: false,
            })
            .expect("installed disable still checks exhaustion");

            // OV160-013 U1: without a measurement the zero-quota check warns, never blocks.
            assert_eq!(result.code, "hive.usage-observation-warning");
            assert_eq!(result.exit_code, 0);
            assert!(directory.path().join(".hive/runtime").exists());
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
                guard_enabled: true,
                reset_guard_disabled: false,
                zero_quota_guard_disabled: false,
                revision: 1,
            }),
            state: OverrideState::Current,
        };
        assert!(!effective_enabled(&loaded, false));
        assert!(effective_enabled(&loaded, true));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn zero_quota_halt_survives_ordinary_disable_and_only_explicit_opt_out_bypasses_it() {
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).expect("config");
        let parsed = ParsedBinding {
            session_id: "zero-quota-test".to_owned(),
            process_id: 7,
        };
        let bound = bind_session(&parsed, "claude");
        let args = EnforceArguments {
            target: project.path().to_owned(),
            binding: parsed.clone(),
            account_digest: None,
            user_root: None,
            host: Some("claude".to_owned()),
            run_id: None,
            automatic: false,
        };
        let capture_path = project
            .path()
            .join(claude_capture_path(&bound.session_digest).expect("path"));
        fs::create_dir_all(capture_path.parent().expect("parent")).expect("capture dir");
        let write_usage = |weekly: f64| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_secs();
            let mut capture = valid_capture(&bound);
            capture["received_at_unix_seconds"] = json!(now);
            capture["received_at_unix_millis"] = json!(u128::from(now) * 1000);
            capture["expires_at_unix_seconds"] = json!(now + 120);
            capture["windows"] = json!([
                {"name":"session","window_minutes":300,"remaining_percent":50.0,"resets_at_unix_seconds":now+3600},
                {"name":"weekly","window_minutes":10080,"remaining_percent":weekly,"resets_at_unix_seconds":now+3600}
            ]);
            fs::write(&capture_path, serde_json::to_vec(&capture).expect("encode"))
                .expect("capture");
        };
        write_usage(0.0);
        for installed_enabled in [true, false] {
            fs::write(
                config_dir.join("harness.toml"),
                installed_config("claude", installed_enabled, false),
            )
            .expect("config");
            assert_eq!(
                enforce(&args).expect("enforce").code,
                "hive.usage-quota-exhausted"
            );
        }
        let mut control_args = SessionArguments {
            target: project.path().to_owned(),
            binding: parsed.clone(),
            user_root: None,
            host: Some("claude".to_owned()),
            action: SessionAction::DisableZeroQuotaGuard,
            confirm_disable: false,
            confirm_reset_guard_disable: false,
            confirm_zero_quota_guard_disable: false,
        };
        assert!(control_session(&control_args).is_err());
        control_args.confirm_zero_quota_guard_disable = true;
        control_session(&control_args).expect("explicit opt out");
        assert_eq!(
            enforce(&args).expect("bypass").code,
            "hive.usage-session-bypassed"
        );
        // A restarted process cannot inherit the opt-out, even in the same conversation.
        let restarted = EnforceArguments {
            binding: ParsedBinding {
                process_id: 8,
                ..parsed
            },
            ..args
        };
        assert_eq!(
            enforce(&restarted).expect("restart").code,
            "hive.usage-quota-exhausted"
        );
        control_args.action = SessionAction::EnableZeroQuotaGuard;
        control_args.confirm_zero_quota_guard_disable = false;
        control_session(&control_args).expect("enable");
        write_usage(1.0);
        let args = EnforceArguments {
            binding: control_args.binding.clone(),
            ..restarted
        };
        let preflight = super::dispatch_preflight(
            project.path(),
            "claude",
            "zero-quota-test",
            7,
            None,
            Some("absent-run"),
            None,
            |_| Ok(()),
        )
        .expect("positive quota preflight");
        assert_eq!(preflight.result.code, "hive.usage-allowed");
        assert_eq!(
            preflight.result.data.as_ref().expect("data")["guard_enabled"],
            json!(false)
        );
        super::verify_dispatch_preflight(&preflight).expect("fresh zero-only permit");
        assert_eq!(
            super::current_dispatch_binding(
                &PinnedTarget::open(project.path()).expect("target"),
                "claude",
                "zero-quota-test",
                7,
                None
            )
            .expect("zero-only observed binding"),
            preflight.binding_digest()
        );
        control_args.action = SessionAction::DisableZeroQuotaGuard;
        control_args.confirm_zero_quota_guard_disable = true;
        control_session(&control_args).expect("change control");
        assert!(super::verify_dispatch_preflight(&preflight).is_err());
        control_args.action = SessionAction::EnableZeroQuotaGuard;
        control_args.confirm_zero_quota_guard_disable = false;
        control_session(&control_args).expect("restore");
        fs::remove_file(capture_path).expect("remove sensor");
        assert_eq!(
            enforce(&args).expect("missing").code,
            "hive.usage-observation-warning"
        );
    }

    #[test]
    fn zero_quota_opt_out_requires_its_own_confirmation() {
        let base = [
            "--target",
            ".",
            "--session-id",
            "test",
            "--process-id",
            "7",
            "--action",
            "disable-zero-quota-guard",
            "--output",
            "json",
        ];
        let mut args = base
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>();
        assert!(super::parse_session(&args).is_err());
        args.push("--confirm-session-disable".to_owned());
        assert!(super::parse_session(&args).is_err());
        args.pop();
        args.push("--confirm-zero-quota-guard-disable".to_owned());
        assert!(super::parse_session(&args).is_ok());
        args[7] = "disable".to_owned();
        assert!(super::parse_session(&args).is_err());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn threshold_change_rechecks_and_clears_only_the_superseded_halt() {
        let project = temporary_target();
        let config_dir = project.path().join(".hive/config");
        fs::create_dir_all(&config_dir).expect("config directory");
        let config = String::from_utf8(installed_config("claude", true, false))
            .expect("UTF-8 config")
            .replace(
                "usage_stop_remaining_percent = 20",
                "usage_stop_remaining_percent = 60",
            );
        fs::write(config_dir.join("harness.toml"), config).expect("project config");
        let parsed = ParsedBinding {
            session_id: "threshold-recheck".to_owned(),
            process_id: 1,
        };
        let bound = bind_session(&parsed, "claude");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("current time")
            .as_secs();
        let capture_path = project
            .path()
            .join(claude_capture_path(&bound.session_digest).expect("capture path"));
        fs::create_dir_all(capture_path.parent().expect("capture parent"))
            .expect("capture directory");
        fs::write(
            &capture_path,
            serde_json::to_vec(&json!({
                "schema_version": 1,
                "sensor_id": "claude-statusline",
                "sensor_version": "2.1.0",
                "host_scope": "claude",
                "session_id_digest": bound.session_digest,
                "received_at_unix_seconds": now,
                "received_at_unix_millis": u128::from(now) * 1000,
                "expires_at_unix_seconds": now + 120,
                "windows": [{
                    "name": "session",
                    "window_minutes": 300,
                    "remaining_percent": 50.0,
                    "resets_at_unix_seconds": now + 3_600,
                }],
            }))
            .expect("capture bytes"),
        )
        .expect("capture fixture");
        let arguments = EnforceArguments {
            target: project.path().to_owned(),
            binding: parsed.clone(),
            account_digest: None,
            user_root: None,
            host: Some("claude".to_owned()),
            run_id: None,
            automatic: false,
        };
        let blocked = enforce(&arguments).expect("initial enforcement");
        assert_eq!(blocked.code, "hive.usage-limited");

        let changed = set_threshold(&ThresholdArguments {
            target: Some(project.path().to_owned()),
            user_root: None,
            remaining_percent: 10,
            host: None,
            window: None,
            native_direction: None,
            native_value: None,
        })
        .expect("threshold update");
        assert_eq!(
            changed
                .data
                .as_ref()
                .map(|data| &data["session_recheck_required"]),
            Some(&json!(true))
        );
        let shown = status(&StatusArguments {
            target: project.path().to_owned(),
            binding: parsed,
            user_root: None,
            host: Some("claude".to_owned()),
        })
        .expect("status after threshold update");
        assert_eq!(shown.code, "hive.usage-recheck-required");

        let allowed = enforce(&arguments).expect("same-session recheck");
        assert_eq!(allowed.code, "hive.usage-allowed");
        assert_eq!(
            allowed.data.as_ref().map(|data| &data["guard_enabled"]),
            Some(&json!(true))
        );
        assert_eq!(
            allowed.data.as_ref().map(|data| &data["halt_transition"]),
            Some(&json!("cleared-after-recheck"))
        );
        assert!(!project.path().join(halt_path(&bound)).exists());
        assert!(!project.path().join(control_path(&bound)).exists());

        set_threshold(&ThresholdArguments {
            target: Some(project.path().to_owned()),
            user_root: None,
            remaining_percent: 60,
            host: None,
            window: None,
            native_direction: None,
            native_value: None,
        })
        .expect("restore blocking threshold");
        assert_eq!(
            enforce(&arguments).expect("second halt").code,
            "hive.usage-limited"
        );
        set_threshold(&ThresholdArguments {
            target: Some(project.path().to_owned()),
            user_root: None,
            remaining_percent: 10,
            host: None,
            window: None,
            native_direction: None,
            native_value: None,
        })
        .expect("lower threshold again");
        let mut capture: Value = serde_json::from_slice(
            &fs::read(&capture_path).expect("capture before limited recheck"),
        )
        .expect("capture JSON");
        capture["windows"][0]["remaining_percent"] = json!(5.0);
        fs::write(
            &capture_path,
            serde_json::to_vec(&capture).expect("updated capture"),
        )
        .expect("limited capture");
        let limited = enforce(&arguments).expect("limited same-session recheck");
        assert_eq!(limited.code, "hive.usage-limited");
        assert_eq!(
            limited
                .data
                .as_ref()
                .map(|data| &data["threshold_remaining_percent"]),
            Some(&json!(10))
        );
        assert_eq!(
            limited.data.as_ref().map(|data| &data["revision"]),
            Some(&json!(2))
        );
        assert!(!project.path().join(control_path(&bound)).exists());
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
usage_guard:
  enabled: true
  stop_remaining_percent: 23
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

        assert!(effective.guard_enabled);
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
            assert_eq!(shown.code, "hive.usage-not-configured");
            assert_eq!(
                shown.data.as_ref().map(|data| &data["guard_enabled"]),
                Some(&json!(false))
            );
            let checked = enforce(&EnforceArguments {
                target: target.path().to_owned(),
                binding: binding.clone(),
                account_digest: None,
                user_root: Some(user.path().to_owned()),
                host: Some("codex".to_owned()),
                run_id: None,
                automatic: false,
            })
            .expect("inactive enforce");
            assert_eq!(checked.code, "hive.usage-not-configured");
            assert!(control_session(&SessionArguments {
                target: target.path().to_owned(),
                binding,
                user_root: Some(user.path().to_owned()),
                host: Some("codex".to_owned()),
                action: SessionAction::Disable,
                confirm_disable: true,
                confirm_reset_guard_disable: false,
                confirm_zero_quota_guard_disable: false,
            })
            .is_err());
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
        assert!(!user.path().join(".hive/runtime").exists());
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
            confirm_reset_guard_disable: false,
            confirm_zero_quota_guard_disable: false,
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
            .map(|data| &data["guard_enabled"]),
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

    fn source_enforce(source: &Path, user: &Path, session: &str) -> EnforceArguments {
        EnforceArguments {
            target: source.into(),
            binding: ParsedBinding {
                session_id: session.into(),
                process_id: 41,
            },
            account_digest: None,
            user_root: Some(user.into()),
            host: Some("claude".into()),
            run_id: None,
            automatic: false,
        }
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
        let allowed = enforce(&source_enforce(source.path(), user.path(), "direction")).unwrap();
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

        // 97% used is 3% remaining: work stops and Discord says 97% used.
        capture_from(
            user.path(),
            &status_line_input("direction", source.path(), Some((97.0, 97.0))),
        )
        .unwrap();
        let limited = enforce(&source_enforce(source.path(), user.path(), "direction")).unwrap();
        assert_eq!(limited.code, "hive.usage-limited");
        assert!(limited.message.contains("80% used"), "{}", limited.message);
        let path = limited
            .changed_paths
            .iter()
            .find(|path| path.ends_with("halt.json"))
            .expect("halt record");
        let marker: super::HaltMarker =
            serde_json::from_slice(&fs::read(user.path().join(path)).unwrap()).unwrap();
        let mut config = parse_installed_config(installed_config("claude", true, false)).unwrap();
        config.interface_language = "ko".to_owned();
        let notice = crate::discord::halt_content(&super::halt_notification(&config, &marker));
        assert!(notice.contains("사용한 양: 97.00%"), "{notice}");
        assert!(!notice.contains("남은 사용량"), "{notice}");
    }

    /// OV170-180 (design test 78): the status line's `context_window` is kept for its session
    /// beside the slot record, a broken one is reported without failing the usage capture, and
    /// the usage record is the same either way.
    #[test]
    fn seventy_eight_statusline_context_is_recorded_beside_the_slot_record_only() {
        use hive_core::session_context::{context_file_name, SessionContextRecord};
        const FIXTURE: &[u8] = include_bytes!(
            "../../../tests/fixtures/usage-control/claude-statusline-context-window-schema-2026-12-18.json"
        );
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
        let reset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let mut input: Value = serde_json::from_slice(FIXTURE).unwrap();
        let session = input["session_id"].as_str().unwrap().to_owned();
        input["workspace"]["project_dir"] = json!(project.to_str().unwrap());
        input["workspace"]["current_dir"] = json!(project.to_str().unwrap());
        input["rate_limits"] = json!({
            "five_hour": {"used_percentage": 10.0, "resets_at": reset},
            "seven_day": {"used_percentage": 20.0, "resets_at": reset},
        });
        let recorded = capture_from(user.path(), &serde_json::to_vec(&input).unwrap()).unwrap();
        let data = recorded.data.as_ref().unwrap();
        assert_eq!(data["session_context"]["recorded"], true, "{data}");
        let stored = project
            .join(".hive/runtime/orchestrator/context")
            .join(context_file_name(&session));
        let record: SessionContextRecord =
            serde_json::from_slice(&fs::read(&stored).unwrap()).unwrap();
        assert_eq!(record.source.as_str(), "claude.statusline");
        assert_eq!(record.reading.tokens, Some(15_500));
        assert_eq!(record.reading.context_window, Some(200_000));
        assert_eq!(record.reading.used_percent, Some(8.0));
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
    /// worker slots are claimed; another session's reading still does not count there.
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
            let allowed =
                enforce(&source_enforce(folder, user.path(), "worktree-session")).unwrap();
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
            let allowed = enforce(&source_enforce(folder, user.path(), "desktop-session")).unwrap();
            assert_eq!(allowed.data.as_ref().unwrap()["selected_window"], "session");
        }
        let other = enforce(&source_enforce(&main, user.path(), "other-session")).unwrap();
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
        assert!(recorded.changed_paths[0].starts_with(".hive/runtime/usage-guard/targets/"));
        assert!(!source.path().join(".hive").exists());
        // The same folder spelled with a trailing separator resolves to the same runtime.
        let mut spelled = source.path().as_os_str().to_owned();
        spelled.push(std::path::MAIN_SEPARATOR_STR);
        let allowed = enforce(&source_enforce(
            Path::new(&spelled),
            user.path(),
            "source-claude",
        ))
        .unwrap();
        assert_eq!(allowed.code, "hive.usage-allowed", "{:?}", allowed.data);
        // Measured usage at the floor still blocks after the warning change.
        capture_from(
            user.path(),
            &status_line_input("source-claude", source.path(), Some((85.0, 30.0))),
        )
        .unwrap();
        let limited =
            enforce(&source_enforce(source.path(), user.path(), "source-claude")).unwrap();
        assert_eq!(limited.exit_code, 3);
        assert_eq!(limited.code, "hive.usage-limited");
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
            .join(".hive/runtime/usage-guard/claude/capture-failure.json")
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
        let mut args = source_enforce(source.path(), user.path(), "agy-session-1");
        args.host = Some("antigravity".to_owned());
        let missing = enforce(&args).unwrap();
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
        assert!(recorded.changed_paths[0].starts_with(".hive/runtime/usage-guard/targets/"));
        let allowed = enforce(&args).unwrap();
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
        let args = source_enforce(source.path(), user.path(), "no-statusline");
        let result = enforce(&args).unwrap();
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
        // No halt: status stays usable and a repeated check warns again instead of blocking.
        let shown = status(&StatusArguments {
            target: source.path().into(),
            binding: args.binding.clone(),
            user_root: Some(user.path().into()),
            host: Some("claude".into()),
        })
        .unwrap();
        assert_eq!(shown.exit_code, 0, "{}", shown.message);
        assert_eq!(
            enforce(&args).unwrap().code,
            "hive.usage-observation-warning"
        );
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
            .join(".hive/runtime/usage-guard/claude/capture-failure.json");
        let stored: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        assert_eq!(stored["reason"], "rate-limits-unavailable");
        assert!(!fs::read_to_string(&record).unwrap().contains("first-turn"));
        let args = source_enforce(source.path(), user.path(), "first-turn");
        let warned = enforce(&args).unwrap();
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
        assert_eq!(enforce(&args).unwrap().code, "hive.usage-allowed");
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

    /// Status-line input to the normalized snapshot the guard reads, through the stored capture.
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

    fn spend_decision(snapshot: &NormalizedSnapshot) -> hive_core::usage_guard::UsageDecision {
        let policy = hive_core::usage_guard::UsagePolicy::new(
            snapshot.sensor_id.clone(),
            snapshot.sensor_version.clone(),
            snapshot.provider.clone(),
            snapshot.account_digest.clone(),
        );
        hive_core::usage_guard::evaluate_usage(&policy, &snapshot.core_snapshots(), &[], 1_000)
    }

    // Plan test 77 (1/3): the official documentation example, a spend limit next to the cadence
    // windows. The dollar fields and `period` are accepted and not read.
    #[test]
    fn seventy_seven_spend_limit_is_its_own_provider_window() {
        use hive_core::usage_guard::UsageDecision;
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
            UsageDecision::Block(block) if block.window == hive_core::usage_guard::UsageWindow::Provider
        ));
    }

    // Plan test 77 (2/3): use past 100% is exhaustion, never a format error.
    #[test]
    fn seventy_seven_spend_limit_over_one_hundred_is_exhausted() {
        use hive_core::usage_guard::{UsageDecision, UsageWindow};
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
mod tool_guard_capture_tests {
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
            .prefix("hive-tool-guard-")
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
        // The per-tool guard's user-level reading names the source and both limits.
        let reading = crate::usage_guard_tools::reading::read(user.path(), "claude").unwrap();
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

    // Plan test 76: the enforce answer shows per-model limits only when the reading has some.
    #[test]
    fn seventy_six_enforce_answer_shows_model_limits_only_when_reported() {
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
