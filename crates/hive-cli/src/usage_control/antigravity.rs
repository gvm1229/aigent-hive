//! Sanitized subscription quota callbacks. No model or provider calls.
use super::{
    bind_runtime_session, bind_session, portable_relative_path, read_effective_config,
    read_installed_config, ActionResult, AdapterError, CaptureArguments, Evidence, ParsedBinding,
    PinnedTarget, SessionBinding, CONFIG_PATH, MAX_CAPTURE_BYTES, MAX_CONFIG_BYTES,
    MAX_CONTROL_BYTES,
};
use crate::usage::{self, NormalizedSnapshot, NormalizedWindow, SensorError};
use hive_core::host_requirements::{ceiling, minimum, Host, HostFeature, HostVersion, Surface};
use hive_core::sha256_digest;
use hive_core::usage_policy::relay::MAX_FUTURE_SKEW_SECONDS;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MIN_VERSION: HostVersion = minimum(
    Host::Antigravity,
    Surface::Terminal,
    HostFeature::UsageMeasurement,
);
const MAX_VERSION: HostVersion = ceiling(Host::Antigravity);
const POOLS: [&str; 4] = ["gemini-5h", "3p-5h", "gemini-weekly", "3p-weekly"];
const MAX_AGE: u64 = 120;

#[derive(Deserialize)]
struct Input {
    conversation_id: String,
    #[serde(default)]
    session_id: Option<String>,
    version: String,
    email: String,
    #[serde(default)]
    workspace: Option<super::ClaudeWorkspace>,
    /// Unknown pools (for example `3p-5h` in 1.2.17) are kept as raw values and never read.
    quota: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct Bucket {
    remaining_fraction: f64,
    reset_time: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    schema_version: u32,
    sensor_version: String,
    session_digest: String,
    account_digest: String,
    received_at: u64,
    received_at_millis: u128,
    /// When the values were measured; absent in a record from before OV170-329.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    measured_at: Option<u64>,
    expires_at: u64,
    pools: BTreeMap<String, StoredBucket>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredBucket {
    remaining_percent: f64,
    resets_at: u64,
}

fn normalize(input: &Input, now: u64, millis: u128) -> Result<Capture, SensorError> {
    if !supported_version(&input.version) {
        return Err(SensorError::UnsupportedVersion);
    }
    if input.conversation_id.is_empty()
        || input.conversation_id.len() > 256
        || input.conversation_id.chars().any(char::is_control)
        || input
            .session_id
            .as_ref()
            .is_some_and(|id| id != &input.conversation_id)
    {
        return Err(SensorError::WrongSession);
    }
    let email = input.email.trim();
    if email.is_empty()
        || email.len() > 320
        || !email.contains('@')
        || email.chars().any(char::is_whitespace)
        || email.chars().any(char::is_control)
    {
        return Err(SensorError::MissingIdentity);
    }
    // Unknown pools are ignored (OV170-027, 2026-11-30). A known pool the callback omits is a
    // pool the plan does not include: 1.5.21 on a Starter plan reports only `gemini-weekly`, the
    // same single row its own `/usage` shows (OV170-065, 2026-12-01).
    let mut pools = BTreeMap::new();
    let mut expires_at = now.saturating_add(MAX_AGE);
    for id in POOLS {
        let Some(raw) = input.quota.get(id) else {
            continue;
        };
        let bucket: Bucket =
            serde_json::from_value(raw.clone()).map_err(|_| SensorError::Malformed)?;
        if !bucket.remaining_fraction.is_finite()
            || !(0.0..=1.0).contains(&bucket.remaining_fraction)
        {
            return Err(SensorError::Malformed);
        }
        let resets_at = usage::parse_iso8601_z(&bucket.reset_time)?;
        if resets_at <= now {
            // A full pool with a non-future reset (1.2.17 reports the Unix epoch) is a pool the
            // plan does not use: exclude it. A used pool with a past reset stays `Stale`.
            #[allow(clippy::float_cmp)]
            if bucket.remaining_fraction == 1.0 {
                continue;
            }
            return Err(SensorError::Stale);
        }
        expires_at = expires_at.min(resets_at);
        pools.insert(
            (*id).to_owned(),
            StoredBucket {
                remaining_percent: bucket.remaining_fraction * 100.0,
                resets_at,
            },
        );
    }
    // Fail closed when every known pool is absent or unused: an empty capture would carry no quota
    // window, and the usage monitor must not read "no windows" as "nothing is limited".
    if pools.is_empty() {
        return Err(SensorError::WrongWindows);
    }
    Ok(Capture {
        schema_version: 1,
        sensor_version: input.version.clone(),
        session_digest: bind_session(
            &ParsedBinding {
                session_id: input.conversation_id.clone(),
                process_id: 1,
            },
            "antigravity",
        )
        .session_digest,
        account_digest: sha256_digest(email.as_bytes()),
        received_at: now,
        received_at_millis: millis,
        measured_at: None,
        expires_at,
        pools,
    })
}

fn supported_version(value: &str) -> bool {
    crate::user_install::parse_three_part_version(value).is_ok_and(|version| {
        value == format!("{}.{}.{}", version.0, version.1, version.2)
            && (MIN_VERSION..MAX_VERSION).contains(&version)
    })
}

fn path(session_digest: &str) -> Result<PathBuf, AdapterError> {
    if !super::is_sha256_digest(session_digest) {
        return Err(AdapterError::Input(
            "invalid Antigravity session digest".to_owned(),
        ));
    }
    Ok(PathBuf::from(format!(
        ".hive/runtime/usage-readings/antigravity/{}.json",
        &session_digest[7..]
    )))
}

fn capture_path_for(binding: &SessionBinding) -> Result<PathBuf, AdapterError> {
    let relative = path(&binding.session_digest)?;
    Ok(match binding.runtime_scope.as_deref() {
        Some(scope) => Path::new(".hive/runtime/usage-readings/targets")
            .join(scope.strip_prefix("sha256:").unwrap_or(scope))
            .join("antigravity")
            .join(relative.file_name().expect("capture file name")),
        None => relative,
    })
}

pub(super) fn capture(arguments: &CaptureArguments) -> Result<ActionResult, AdapterError> {
    let mut bytes = Vec::new();
    io::stdin()
        .take((MAX_CAPTURE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| AdapterError::Input("cannot read Antigravity status input".to_owned()))?;
    capture_bytes(arguments, arguments.user_root.as_deref(), &bytes)
}

pub(super) fn capture_bytes(
    arguments: &CaptureArguments,
    user_root: Option<&Path>,
    bytes: &[u8],
) -> Result<ActionResult, AdapterError> {
    if bytes.len() > MAX_CAPTURE_BYTES {
        return Err(AdapterError::Input(
            "Antigravity input exceeds 1 MiB".to_owned(),
        ));
    }
    let value = usage::parse_strict_native_json(bytes)
        .map_err(|_| AdapterError::Input("malformed Antigravity status input".to_owned()))?;
    if is_startup_callback(&value) {
        return Ok(startup_skipped());
    }
    let input: Input = serde_json::from_value(value)
        .map_err(|_| AdapterError::Input("missing Antigravity status fields".to_owned()))?;
    let (tool_root, measured_at) = record_tool_reading(arguments, &input);
    let target_path = capture_target_path(arguments, &input)?;
    let inspected = PinnedTarget::open_usage(&target_path)?;
    let Some((runtime, global_runtime)) =
        capture_runtime(&inspected, &target_path, user_root, tool_root.as_deref())?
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
            data: Some(json!({"host_scope": "antigravity", "raw_input_persisted": false})),
        });
    };
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AdapterError::Input("invalid capture clock".to_owned()))?;
    let mut captured = normalize(&input, time.as_secs(), time.as_millis())
        .map_err(|error| AdapterError::Input(format!("Antigravity capture rejected: {error}")))?;
    captured.measured_at = measured_at;
    let binding = bind_runtime_session(
        &ParsedBinding {
            session_id: input.conversation_id.clone(),
            process_id: 1,
        },
        "antigravity",
        &inspected,
        global_runtime,
        Some(&runtime),
    )?;
    let relative = capture_path_for(&binding)?;
    keep_seen_pools(&runtime, &relative, &input)?;
    let desired = serde_json::to_vec(&captured)
        .map_err(|_| AdapterError::Internal("cannot encode capture".to_owned()))?;
    let changed = super::publish_capture::<Capture>(
        &runtime,
        &relative,
        &desired,
        captured.received_at_millis,
        |old| old.received_at_millis,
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
        message: "sanitized Antigravity subscription quota captured".to_owned(),
        changed_paths: changed
            .then(|| portable_relative_path(&relative))
            .into_iter()
            .collect(),
        evidence: vec![Evidence {
            kind: "report",
            locator: "antigravity-statusline-capture:sanitized".to_owned(),
            digest: sha256_digest(&desired),
        }],
        next_action: None,
        data: Some(json!({
            "host_scope": "antigravity",
            "quota_pools": captured.pools.keys().collect::<Vec<_>>(),
            "runtime": if global_runtime { "user-root" } else { "project" },
            "raw_input_persisted": false,
            "periodic_observation_verified": false,
        })),
    })
}

/// Where a capture is recorded: the global runtime for a Hive source workspace, the project
/// for an installed harness, or nowhere (`None`) for an ordinary folder.
fn capture_runtime(
    inspected: &PinnedTarget,
    target_path: &Path,
    user_root: Option<&Path>,
    tool_root: Option<&Path>,
) -> Result<Option<(PinnedTarget, bool)>, AdapterError> {
    let source_workspace = inspected
        .read_optional(Path::new("hive-source.json"), 4096)?
        .is_some();
    let configured = inspected
        .read_optional(Path::new(CONFIG_PATH), MAX_CONFIG_BYTES)?
        .is_some();
    let selected = if source_workspace {
        let user_root = user_root.ok_or_else(|| {
            AdapterError::Safety(
                "Hive source usage capture requires the authenticated --user-root".to_owned(),
            )
        })?;
        let config = read_effective_config(inspected, Some(user_root), Some("antigravity"))?;
        if !config.target_class.uses_global_runtime() {
            return Err(AdapterError::Safety(
                "Hive source usage capture requires the global runtime".to_owned(),
            ));
        }
        (PinnedTarget::open(user_root)?, true)
    } else if configured {
        let target = PinnedTarget::open(target_path)?;
        // OV170-053 fix 5: any selected Antigravity host may record, not only an
        // Antigravity-primary harness.
        if read_installed_config(&target)?.primary_host != "antigravity"
            && !super::host_selected(tool_root, "antigravity")
        {
            return Err(AdapterError::Safety(
                "Antigravity capture requires Antigravity as a selected host of the global Hive setup"
                    .to_owned(),
            ));
        }
        (target, false)
    } else {
        // A globally wired status line also runs in ordinary folders; they have no usage controls.
        return Ok(None);
    };
    Ok(Some(selected))
}

/// The capture target: the Antigravity workspace from the status-line input, or `--target`.
fn capture_target_path(
    arguments: &CaptureArguments,
    input: &Input,
) -> Result<PathBuf, AdapterError> {
    if arguments.target_from_stdin {
        let workspace = input
            .workspace
            .as_ref()
            .ok_or_else(|| AdapterError::Input("Antigravity workspace is absent".to_owned()))?;
        let value = workspace
            .project_dir
            .as_ref()
            .or(workspace.current_dir.as_ref())
            .ok_or_else(|| {
                AdapterError::Input("Antigravity workspace target is absent".to_owned())
            })?;
        if value.len() > 4096
            || value.chars().any(char::is_control)
            || !PathBuf::from(value).is_absolute()
        {
            return Err(AdapterError::Input(
                "Antigravity target must be an absolute path".to_owned(),
            ));
        }
        Ok(PathBuf::from(value))
    } else {
        arguments
            .target
            .clone()
            .ok_or_else(|| AdapterError::Input("capture target is absent".to_owned()))
    }
}

/// OV170-053 fix 3: store the per-tool user-level Antigravity reading and notify on a
/// crossing. Returns the user root it used and when the value was measured.
fn record_tool_reading(
    arguments: &CaptureArguments,
    input: &Input,
) -> (Option<PathBuf>, Option<u64>) {
    let Some(root) = arguments
        .user_root
        .clone()
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
    else {
        return (None, None);
    };
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return (None, None);
    };
    let mut measured_at = None;
    if supported_version(&input.version) {
        if let Some(mut reading) =
            crate::usage_tools::reading::from_antigravity_quota(&input.quota, now.as_secs())
                .filter(|_| super::host_selected(Some(&root), "antigravity"))
        {
            // The payload names no measuring time and no API time (OV170-332).
            reading.observed_at_unix_seconds = crate::usage_tools::measured::observed_at(
                &root,
                "antigravity",
                &input.conversation_id,
                crate::usage_tools::measured::SessionClock::default(),
                &reading.limits,
                u64::try_from(now.as_millis()).unwrap_or(u64::MAX),
            );
            measured_at = Some(reading.observed_at_unix_seconds);
            crate::usage_tools::record_reading_and_notify(&root, &reading);
        }
    }
    (Some(root), measured_at)
}

fn keep_seen_pools(
    target: &PinnedTarget,
    relative: &std::path::Path,
    input: &Input,
) -> Result<(), AdapterError> {
    let snapshot = target.snapshot_bounded(relative, MAX_CONTROL_BYTES)?;
    if let Some(existing) = snapshot.bytes() {
        let existing: Capture = serde_json::from_slice(existing)
            .map_err(|_| AdapterError::Safety("existing usage capture is malformed".to_owned()))?;
        if drops_a_seen_pool(&existing, input) {
            return Err(AdapterError::Input(format!(
                "Antigravity capture rejected: {}",
                SensorError::WrongWindows
            )));
        }
    }
    Ok(())
}

/// A pool this session already reported as used must keep appearing. A plan that lacks a pool
/// never reports it, so one that vanishes mid-session (for example an exhausted third-party pool
/// Antigravity starts hiding) must not lift the limit (OV170-065).
fn drops_a_seen_pool(existing: &Capture, input: &Input) -> bool {
    existing
        .pools
        .keys()
        .any(|id| !input.quota.contains_key(id))
}

/// Antigravity calls the status line while a session is still starting, before it has loaded
/// quota. Such a callback carries no measurement to record, so it is skipped quietly instead of
/// failing every refresh (OV170-065).
fn is_startup_callback(value: &serde_json::Value) -> bool {
    value.get("product").and_then(serde_json::Value::as_str) == Some("antigravity")
        && value.get("quota").is_none()
}

fn startup_skipped() -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CaptureUsage",
        status: "success",
        exit_code: 0,
        code: "hive.usage-capture-not-ready",
        message: "Antigravity has not loaded quota yet; nothing was recorded".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"host_scope":"antigravity","raw_input_persisted":false})),
    }
}

fn snapshot(
    c: Capture,
    binding: &SessionBinding,
    account: Option<&str>,
    now: u64,
) -> Result<NormalizedSnapshot, SensorError> {
    if c.schema_version != 1 || !supported_version(&c.sensor_version) {
        return Err(SensorError::UnsupportedVersion);
    }
    if c.session_digest != binding.session_digest || binding.host_scope != "antigravity" {
        return Err(SensorError::WrongSession);
    }
    if !super::is_sha256_digest(&c.account_digest) || account.is_some_and(|a| a != c.account_digest)
    {
        return Err(SensorError::AccountNotFound);
    }
    // Stored pools are the used known pools; unused pools were excluded at capture time.
    if c.pools.is_empty() || c.pools.keys().any(|id| !POOLS.contains(&id.as_str())) {
        return Err(SensorError::WrongWindows);
    }
    let expected_expiry = c
        .pools
        .values()
        .fold(c.received_at.saturating_add(MAX_AGE), |a, b| {
            a.min(b.resets_at)
        });
    if c.received_at > now.saturating_add(MAX_FUTURE_SKEW_SECONDS)
        || c.received_at_millis / 1000 != u128::from(c.received_at)
        || now >= c.expires_at
        || c.expires_at != expected_expiry
    {
        return Err(SensorError::Stale);
    }
    let mut windows = Vec::new();
    for id in POOLS {
        let Some(pool) = c.pools.get(id) else {
            continue;
        };
        if !pool.remaining_percent.is_finite() || !(0.0..=100.0).contains(&pool.remaining_percent) {
            return Err(SensorError::Malformed);
        }
        if pool.resets_at <= now {
            return Err(SensorError::Stale);
        }
        windows.push(NormalizedWindow {
            name: "provider",
            quota_pool: Some(id),
            window_minutes: None,
            remaining_percent: pool.remaining_percent,
            resets_at: pool.resets_at,
            recovery_signal: None,
        });
    }
    Ok(NormalizedSnapshot {
        sensor_id: "antigravity-statusline".to_owned(),
        sensor_version: c.sensor_version,
        provider: "antigravity".to_owned(),
        account_digest: c.account_digest,
        measured_at: c.measured_at.unwrap_or(c.received_at).min(c.received_at),
        expires_at: c.expires_at,
        source_confidence: "local".to_owned(),
        windows,
        recovery: None,
        model_windows: Vec::new(),
        model_windows_read: false,
    })
}

pub(super) fn read(
    target: &PinnedTarget,
    binding: &SessionBinding,
    account: Option<&str>,
    sampled_at: SystemTime,
) -> Result<NormalizedSnapshot, SensorError> {
    let relative = capture_path_for(binding).map_err(|_| SensorError::FilesystemSafety)?;
    let bytes = target
        .read_optional(&relative, MAX_CONTROL_BYTES)
        .map_err(|_| SensorError::FilesystemSafety)?
        .ok_or(SensorError::Unavailable)?;
    let c = serde_json::from_value(usage::parse_strict_native_json(&bytes)?)
        .map_err(|_| SensorError::Malformed)?;
    let now = sampled_at
        .duration_since(UNIX_EPOCH)
        .map_err(|_| SensorError::ClockInvalid)?
        .as_secs();
    snapshot(c, binding, account, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> Input {
        serde_json::from_value(json!({"conversation_id":"test-session","version":"1.1.18","email":"test@example.invalid",
            "quota":{"gemini-weekly":{"remaining_fraction":0.8,"reset_time":"2030-01-01T00:00:00Z"},
            "3p-weekly":{"remaining_fraction":0.01,"reset_time":"2030-01-01T00:00:00Z"}}})).unwrap()
    }
    #[test]
    fn accepts_supported_version_range() {
        assert!(supported_version("1.1.18"));
        assert!(supported_version("1.2.17"));
        assert!(supported_version("2.0.0"));
        assert!(!supported_version("1.1.17"));
        assert!(!supported_version("3.0.0"));
        assert!(!supported_version("1.2"));
        assert!(!supported_version("01.2.17"));
    }
    #[test]
    fn antigravity_accepts_real_1_2_17_callback() {
        // Sanitized statusLine stdin captured from Antigravity CLI 1.2.17 on Windows 11 (OV170-027).
        let callback: Input = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/usage-control/antigravity-1.2.17-callback.json"
        ))
        .unwrap();
        assert_eq!(callback.version, "1.2.17");
        let c = normalize(&callback, 1_796_031_400, 1_796_031_400_000).expect("supported callback");
        assert_eq!(c.pools.keys().collect::<Vec<_>>(), ["gemini-weekly"]);
        let s = snapshot(c, &binding(), None, 1_796_031_410).unwrap();
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].quota_pool, Some("gemini-weekly"));
    }
    #[test]
    fn a_pool_the_plan_lacks_is_left_out() {
        let mut i = input();
        i.quota.remove("3p-weekly");
        let c = normalize(&i, 100, 100_000).expect("one known pool is enough");
        assert_eq!(c.pools.keys().collect::<Vec<_>>(), ["gemini-weekly"]);
    }
    #[test]
    fn a_pool_seen_in_this_session_cannot_vanish() {
        let seen = normalize(&input(), 100, 100_000).unwrap();
        let mut later = input();
        later.quota.remove("3p-weekly");
        assert!(drops_a_seen_pool(&seen, &later));
        assert!(!drops_a_seen_pool(&seen, &input()));
        let mut gemini_only = input();
        gemini_only.quota.remove("3p-weekly");
        let first = normalize(&gemini_only, 100, 100_000).unwrap();
        assert!(!drops_a_seen_pool(&first, &input()));
    }
    #[test]
    fn antigravity_accepts_real_1_5_21_callback() {
        // Sanitized statusLine stdin captured from Antigravity CLI 1.5.21 on Windows 11 with a
        // Starter plan: only `gemini-weekly`, as its own `/usage` shows (OV170-065).
        let callback: Input = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/usage-control/antigravity-1.5.21-callback.json"
        ))
        .unwrap();
        assert_eq!(callback.version, "1.5.21");
        let c = normalize(&callback, 1_796_130_420, 1_796_130_420_000).expect("supported callback");
        assert_eq!(c.pools.keys().collect::<Vec<_>>(), ["gemini-weekly"]);
        let s = snapshot(c, &binding(), None, 1_796_130_430).unwrap();
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].quota_pool, Some("gemini-weekly"));
    }
    #[test]
    fn a_startup_callback_without_quota_is_skipped_quietly() {
        assert!(is_startup_callback(
            &json!({"product":"antigravity","version":"1.5.21"})
        ));
        assert!(!is_startup_callback(
            &json!({"product":"antigravity","quota":{}})
        ));
        assert!(!is_startup_callback(&json!({"version":"1.5.21"})));
        let skipped = startup_skipped();
        assert_eq!(skipped.code, "hive.usage-capture-not-ready");
        assert_eq!(skipped.exit_code, 0);
        assert_eq!(skipped.changed_paths, Vec::<String>::new());
    }
    #[test]
    fn ignores_unknown_extra_pool_and_captures_five_hour_pools() {
        let mut i = input();
        i.quota
            .insert("unknown-pool".to_owned(), json!({"shape":"unknown"}));
        i.quota.insert(
            "gemini-5h".to_owned(),
            json!({"remaining_fraction":0.5,"reset_time":"2030-01-01T00:00:00Z"}),
        );
        let c = normalize(&i, 100, 100_000).unwrap();
        assert_eq!(c.pools.len(), 3);
        assert!(c.pools.contains_key("gemini-5h"));
        assert!(!c.pools.contains_key("unknown-pool"));
    }
    #[test]
    fn excludes_unused_epoch_pool() {
        let mut i = input();
        i.quota.insert(
            "3p-weekly".to_owned(),
            json!({"remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"}),
        );
        let c = normalize(&i, 100, 100_000).unwrap();
        assert_eq!(c.pools.keys().collect::<Vec<_>>(), ["gemini-weekly"]);
        let s = snapshot(c, &binding(), None, 110).unwrap();
        assert_eq!(s.windows.len(), 1);
        // Every known pool unused: no quota window remains, so fail closed.
        i.quota.insert(
            "gemini-weekly".to_owned(),
            json!({"remaining_fraction":1.0,"reset_time":"1970-01-01T00:00:00Z"}),
        );
        assert!(matches!(
            normalize(&i, 100, 100_000),
            Err(SensorError::WrongWindows)
        ));
    }
    #[test]
    fn used_pool_with_past_reset_stays_stale() {
        let mut i = input();
        i.quota.insert(
            "3p-weekly".to_owned(),
            json!({"remaining_fraction":0.99,"reset_time":"1970-01-01T00:00:00Z"}),
        );
        assert!(matches!(
            normalize(&i, 100, 100_000),
            Err(SensorError::Stale)
        ));
        i.quota.insert(
            "3p-weekly".to_owned(),
            json!({"remaining_fraction":"1","reset_time":"1970-01-01T00:00:00Z"}),
        );
        assert!(matches!(
            normalize(&i, 100, 100_000),
            Err(SensorError::Malformed)
        ));
    }
    fn binding() -> SessionBinding {
        bind_session(
            &ParsedBinding {
                session_id: "test-session".to_owned(),
                process_id: 3,
            },
            "antigravity",
        )
    }
    #[test]
    fn captures_both_pools_without_identity_or_duration_inference() {
        let c = normalize(&input(), 100, 100_000).unwrap();
        let bytes = String::from_utf8(serde_json::to_vec(&c).unwrap()).unwrap();
        assert!(!bytes.contains("test@example.invalid"));
        assert!(!bytes.contains("test-session"));
        let s = snapshot(c, &binding(), None, 110).unwrap();
        assert_eq!(s.windows.len(), 2);
        assert!((s.windows[1].remaining_percent - 1.0).abs() < f64::EPSILON);
        assert!(s.windows.iter().all(|w| w.window_minutes.is_none()));
        assert!(s.core_snapshots().iter().all(|s| s.schema_version == 2));
    }
    #[test]
    fn rejects_missing_unknown_invalid_and_unqualified_input() {
        let mut i = input();
        i.quota.remove("3p-weekly");
        i.quota.remove("gemini-weekly");
        assert!(matches!(
            normalize(&i, 100, 100_000),
            Err(SensorError::WrongWindows)
        ));
        let mut i = input();
        i.quota.insert(
            "other".to_owned(),
            json!({"remaining_fraction":0.5,"reset_time":"2030-01-01T00:00:00Z"}),
        );
        assert!(normalize(&i, 100, 100_000).is_ok());
        let mut i = input();
        i.version = "1.1.17".to_owned();
        assert!(matches!(
            normalize(&i, 100, 100_000),
            Err(SensorError::UnsupportedVersion)
        ));
        for version in ["1.1.18", "1.2.17", "1.99.0", "2.0.0"] {
            i.version = version.to_owned();
            assert!(normalize(&i, 100, 100_000).is_ok(), "{version}");
        }
        for version in ["3.0.0", "1.1", "1.2.0-preview"] {
            i.version = version.to_owned();
            assert!(matches!(
                normalize(&i, 100, 100_000),
                Err(SensorError::UnsupportedVersion)
            ));
        }
        let mut i = input();
        i.quota.get_mut("gemini-weekly").unwrap()["remaining_fraction"] = json!(1.01);
        assert!(normalize(&i, 100, 100_000).is_err());
        let mut i = input();
        i.session_id = Some("other".to_owned());
        assert!(normalize(&i, 100, 100_000).is_err());
    }
    #[test]
    fn rejects_stale_cross_account_and_tampered_capture() {
        assert!(matches!(
            snapshot(
                normalize(&input(), 100, 100_000).unwrap(),
                &binding(),
                None,
                220
            ),
            Err(SensorError::Stale)
        ));
        assert!(matches!(
            snapshot(
                normalize(&input(), 100, 100_000).unwrap(),
                &binding(),
                Some(&sha256_digest(b"other")),
                110
            ),
            Err(SensorError::AccountNotFound)
        ));
        let mut c = normalize(&input(), 100, 100_000).unwrap();
        c.expires_at += 1;
        assert!(snapshot(c, &binding(), None, 110).is_err());
    }
    #[test]
    fn expiry_cannot_outlive_quota_reset() {
        let i = input();
        let reset = usage::parse_iso8601_z("2030-01-01T00:00:00Z").unwrap();
        let c = normalize(&i, reset - 10, u128::from(reset - 10) * 1000).unwrap();
        assert_eq!(c.expires_at, reset);
        assert!(matches!(
            snapshot(c, &binding(), None, reset),
            Err(SensorError::Stale)
        ));
    }
}
