//! Independent Windows Codex interruption. Never starts model work or persists transcripts.
mod activation;
mod alert;
mod desktop;
mod platform;
mod preferences;
#[cfg(debug_assertions)]
mod qualification;
pub(crate) mod review;
mod sensor;
mod state;
mod status;
mod stored;
mod threshold;
mod transition;
pub(crate) use transition::StoppedReader;
mod upgrade;

#[cfg(debug_assertions)]
pub(crate) use qualification::run_qualification;
#[cfg(debug_assertions)]
pub(crate) use sensor::run_supervisor;
pub(crate) use sensor::run_worker;
pub(crate) use status::setup_status;
pub(crate) use upgrade::prune_unused;
pub(crate) use upgrade::upgrade_existing;
pub(crate) use upgrade::{
    last_restore as last_setup_restore, restore_after_failed_setup, resume_after_setup,
};
pub(crate) use upgrade::{refresh_stale, version_report};

use crate::run::{AdapterError, PinnedTarget};
use crate::{emit_action_result, ActionResult};
use base64::Engine;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::OpenOptions;
use hive_core::sha256_digest;
use hive_core::usage_guard::UsageSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use state::{MonitorState, BLIND_SECONDS, POLL_SECONDS};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BASE: &str = ".hive/runtime/usage-monitor";
const CONFIG: &str = ".hive/runtime/usage-monitor/config.json";
const STATE: &str = ".hive/runtime/usage-monitor/state.json";
const STARTUP: &str = ".hive/runtime/usage-monitor/startup.json";

const HELP: &str = "hive usage monitor preview|enable|disable|status --user-root <dir> [--confirm <preview-digest> --confirm-session-interruption] [--output json]\n";

// Tolerant reader (upgrade contract U3): a newer Hive may add fields that this
// long-running monitor must ignore instead of failing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Configuration {
    schema_version: u8,
    enabled: bool,
    version: String,
    executable: PathBuf,
    executable_digest: String,
    task_name: String,
    arguments: String,
    #[serde(default)]
    launcher: Option<TaskLauncher>,
}

// Tolerant reader (upgrade contract U3): a newer Hive may add fields that this
// long-running monitor must ignore instead of failing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct TaskLauncher {
    executable: PathBuf,
    arguments: String,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn error(message: &str) -> AdapterError {
    AdapterError::Safety(message.into())
}
fn serialize<T: Serialize>(value: &T) -> Result<Vec<u8>, AdapterError> {
    serde_json::to_vec_pretty(value).map_err(|_| error("monitor state serialization failed"))
}
fn load<T: serde::de::DeserializeOwned>(
    root: &PinnedTarget,
    path: &str,
) -> Result<Option<T>, AdapterError> {
    let mut observed = root.read_optional(Path::new(path), 65536);
    for _ in 0..2 {
        if matches!(&observed, Ok(Some(_))) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
        observed = root.read_optional(Path::new(path), 65536);
    }
    observed?
        .map(|bytes| {
            serde_json::from_value(
                crate::usage::parse_strict_native_json(&bytes)
                    .map_err(|_| error("monitor state is malformed"))?,
            )
            .map_err(|_| error("monitor state is invalid"))
        })
        .transpose()
}
fn write<T: Serialize>(root: &PinnedTarget, path: &str, value: &T) -> Result<(), AdapterError> {
    let path = Path::new(path);
    let old = root.snapshot(path)?;
    root.publish_runtime(path, &old, &serialize(value)?)?;
    Ok(())
}
fn lock(root: &PinnedTarget, name: &str) -> Result<File, AdapterError> {
    let path = Path::new(BASE).join(name);
    root.ensure_owned_parent(&path, Path::new(".hive"))?;
    let mut parent = root
        .target_dir()
        .try_clone()
        .map_err(|_| error("cannot pin lock parent"))?;
    for component in Path::new(BASE).components() {
        parent = parent
            .open_dir_nofollow(component.as_os_str())
            .map_err(|_| error("unsafe monitor lock ancestor"))?;
    }
    match parent.symlink_metadata(name) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(error("monitor lock is not a no-follow file")),
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
            let mut create = OpenOptions::new();
            create
                .write(true)
                .create_new(true)
                .follow(FollowSymlinks::No);
            if let Err(failure) = parent.open_with(name, &create) {
                if failure.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(error("cannot create monitor lock"));
                }
            }
        }
        Err(_) => return Err(error("cannot inspect monitor lock")),
    }
    // Do not read a lock file: Windows byte-range locks correctly reject such reads.
    let mut options = OpenOptions::new();
    options.read(true).write(true).follow(FollowSymlinks::No);
    let file = parent
        .open_with(name, &options)
        .map_err(|_| error("cannot pin monitor lock"))?
        .into_std();
    file.try_lock()
        .map_err(|_| AdapterError::Conflict("monitor operation already running".into()))?;
    Ok(file)
}

fn existing_lock(root: &PinnedTarget, name: &str) -> Result<File, AdapterError> {
    let mut parent = root
        .target_dir()
        .try_clone()
        .map_err(|_| error("cannot pin lock parent"))?;
    for component in Path::new(BASE).components() {
        parent = parent
            .open_dir_nofollow(component.as_os_str())
            .map_err(|_| error("monitor lock parent is absent or unsafe"))?;
    }
    if !parent
        .symlink_metadata(name)
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err(error("monitor lock is absent or unsafe"));
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).follow(FollowSymlinks::No);
    let file = parent
        .open_with(name, &options)
        .map_err(|_| error("cannot pin monitor lock"))?
        .into_std();
    file.try_lock()
        .map_err(|_| AdapterError::Conflict("monitor operation already running".into()))?;
    Ok(file)
}

fn with_state<T>(
    root: &PinnedTarget,
    apply: impl FnOnce(&mut MonitorState) -> Result<T, AdapterError>,
) -> Result<T, AdapterError> {
    let _lock = lock(root, "state.lock")?;
    let mut state: MonitorState = load(root, STATE)?.unwrap_or_else(MonitorState::new);
    state.migrate()?;
    let generation = state.generation;
    let result = apply(&mut state)?;
    if state.generation != generation {
        if let Some(incident) = state.incident.as_mut() {
            incident.detected_at_ms = Some(
                u64::try_from(
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis(),
                )
                .unwrap_or(u64::MAX),
            );
        }
    }
    write(root, STATE, &state)?;
    Ok(result)
}

/// Deduplicate an observed refill; this never grants permission or blocks a new request.
pub(crate) fn reset_already_dispatched(
    root: &PinnedTarget,
    current: &[UsageSnapshot],
    previous: &[UsageSnapshot],
) -> bool {
    load::<MonitorState>(root, STATE)
        .ok()
        .flatten()
        .is_some_and(|state| {
            matches!(state.schema_version, 2 | 3)
                && state.reset_already_dispatched(current, previous)
        })
}

pub(crate) fn monitor_enabled(root: &PinnedTarget) -> bool {
    load::<Configuration>(root, CONFIG)
        .ok()
        .flatten()
        .is_some_and(|configuration| configuration.enabled)
}

// Tolerant reader (upgrade contract U3): a newer Hive may add fields that this
// long-running monitor must ignore instead of failing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct SavedMonitorChoice {
    pub enabled: bool,
    pub configured: bool,
    pub config_digest: String,
}

pub(crate) fn inspect_saved_choice(user_root: &Path) -> Result<SavedMonitorChoice, AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    let before = root.snapshot_bounded(Path::new(CONFIG), 65536)?;
    let choice = transition::selection(&root)?;
    let after = root.snapshot_bounded(Path::new(CONFIG), 65536)?;
    root.verify_current()?;
    if before.bytes() != after.bytes() {
        return Err(error("monitor choice changed during inspection"));
    }
    Ok(SavedMonitorChoice {
        enabled: choice.unwrap_or(false),
        configured: choice.is_some(),
        config_digest: before
            .bytes()
            .map_or_else(|| "absent".to_owned(), sha256_digest),
    })
}

/// The choice a setup or update must keep. A monitor that an earlier setup turned off and could
/// not bring back is still one the user has on (OV170-249), so the next update starts it again.
pub(crate) fn inspect_setup_choice(user_root: &Path) -> Result<SavedMonitorChoice, AdapterError> {
    let mut choice = inspect_saved_choice(user_root)?;
    if choice.configured && !choice.enabled {
        choice.enabled =
            transition::left_off_by_failed_setup(&PinnedTarget::open_usage(user_root)?)?;
    }
    Ok(choice)
}

/// Upgrade contract U4 for the routes that write setup progress: damaged derived monitor
/// records never block them. A choice that cannot be read is read again under the monitor
/// control lock (a live writer keeps the original error). If it is still unreadable, the
/// monitor's choice and history files get a verified backup and move to `.hive/quarantine/`,
/// and the choice reads as not configured. Returns the files set aside.
pub(crate) fn inspect_saved_choice_or_reset(
    user_root: &Path,
) -> Result<
    (
        SavedMonitorChoice,
        Vec<crate::user_install::backup::Quarantined>,
    ),
    AdapterError,
> {
    let failure = match inspect_setup_choice(user_root) {
        Ok(choice) => return Ok((choice, Vec::new())),
        Err(failure) => failure,
    };
    let root = PinnedTarget::open_usage(user_root)?;
    let Ok(_control) = lock(&root, "control.lock") else {
        return Err(failure);
    };
    if let Ok(choice) = inspect_setup_choice(user_root) {
        return Ok((choice, Vec::new()));
    }
    let Ok(dir) = crate::user_install::open_user_root_for_setup(user_root) else {
        return Err(failure);
    };
    let mut moved = Vec::new();
    for path in [CONFIG, STATE, STARTUP] {
        moved.extend(
            crate::user_install::backup::quarantine(
                &dir,
                Path::new(path),
                "usage_monitor",
                failure.message(),
            )
            .map_err(|message| error(&message))?,
        );
    }
    Ok((inspect_saved_choice(user_root)?, moved))
}

/// Whether `disable.json` records this setup operation's stop from `expected_digest` to the
/// current configuration, the same match `quiesce_for_setup` accepts. Only the latest stop is
/// journaled, so a later operation's stop overwrites the record and both checks then miss it.
pub(crate) fn setup_stop_recorded(
    user_root: &Path,
    operation_id: &str,
    expected_digest: &str,
) -> Result<bool, AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    let journal: Option<Value> = load(&root, transition::JOURNAL)?;
    let current = root
        .read_optional(Path::new(CONFIG), 65536)?
        .as_deref()
        .map_or_else(|| "absent".to_owned(), sha256_digest);
    Ok(journal.is_some_and(|journal| {
        journal["operation_id"] == operation_id
            && journal["before_digest"] == expected_digest
            && (journal["after_digest"] == current.as_str()
                || matches!(
                    transition::setup_pause(&root),
                    Ok(Some(transition::Pause::Moved))
                ))
    }))
}

pub(crate) fn quiesce_for_setup(
    user_root: &Path,
    choice: &SavedMonitorChoice,
    operation_id: &str,
) -> Result<transition::StoppedReader, AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    transition::quiesce_operation(
        &root,
        platform::call,
        Duration::from_secs(15),
        Some(&choice.config_digest),
        Some(operation_id),
    )
}

pub(crate) fn verify_stopped_for_setup(user_root: &Path) -> Result<(), AdapterError> {
    transition::verify_stopped(&PinnedTarget::open_usage(user_root)?)
}

pub(crate) fn quiesce_for_uninstall(
    user_root: &Path,
    choice: &SavedMonitorChoice,
    operation_id: &str,
) -> Result<transition::StoppedReader, AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    let stopped = transition::quiesce_operation(
        &root,
        platform::call,
        Duration::from_secs(15),
        Some(&choice.config_digest),
        Some(operation_id),
    )?;
    activation::retire_disabled(&root)?;
    Ok(stopped)
}

pub(crate) fn threshold_already_handled(
    root: &PinnedTarget,
    policy: &crate::usage_control::MonitorPolicy,
    snapshots: &[UsageSnapshot],
    automatic: bool,
) -> bool {
    !automatic
        && cfg!(windows)
        && monitor_enabled(root)
        && load::<MonitorState>(root, STATE)
            .ok()
            .flatten()
            .is_some_and(|state| {
                state.schema_version == 3 && threshold::handled(&state, policy, snapshots)
            })
}

/// One session-start line for a usage-guard notice Discord did not receive (OV170-053).
///
/// Read-only: returns the dedup key and the text. `None` when nothing is pending or the
/// monitor state cannot be read.
pub(crate) fn undelivered_notice_line(user_root: &Path, korean: bool) -> Option<(String, String)> {
    let root = PinnedTarget::open_usage(user_root).ok()?;
    let state = load::<MonitorState>(&root, STATE).ok().flatten()?;
    state
        .undelivered_notice
        .as_ref()
        .map(|notice| alert::session_line(notice, korean))
}

pub(crate) fn session_process_identity(pid: u32) -> Option<String> {
    use crate::usage::CommandRunner;
    let executable = crate::usage::SystemCommandRunner.qualify("codex").ok()?;
    platform::call(
        &json!({"operation":"session-identity","pid":pid,"executable":executable.path()}),
        Duration::from_secs(5),
    )
    .ok()?
    .get("digest")?
    .as_str()
    .map(str::to_owned)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    if args.is_empty() || args == ["--help"] {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let result = parse_and_run(args);
    let mut result = match result {
        Ok(data) => response(
            "success",
            0,
            "hive.usage-monitor-complete",
            "usage monitor command completed",
            Some(data),
        ),
        Err(e) => response(
            e.status(),
            e.exit_code(),
            "hive.usage-monitor-blocked",
            e.message(),
            None,
        ),
    };
    if let Some(undelivered) = result
        .data
        .as_ref()
        .map(|data| &data["usage_guard_notice"]["undelivered"])
        .filter(|value| value.is_object())
    {
        result.message = format!(
            "usage monitor command completed; a usage-guard notice was not delivered to Discord ({})",
            undelivered["outcome"].as_str().unwrap_or("unknown")
        );
        result.next_action = Some(
            "Usage-guard alerts go to Discord only; connect them with `hive setup --scope user --section notifications`".to_owned(),
        );
    }
    if result.exit_code == 0
        && matches!(args.first().map(String::as_str), Some("enable" | "disable"))
    {
        result.changed_paths = result
            .data
            .as_ref()
            .and_then(|v| v["changed_paths"].as_array())
            .map_or_else(Vec::new, |paths| {
                paths
                    .iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect()
            });
    }
    emit_action_result(&result)
}

fn response(
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    message: &str,
    data: Option<Value>,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "ManageUsageMonitor",
        status,
        exit_code,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data,
    }
}

fn parse_and_run(args: &[String]) -> Result<Value, AdapterError> {
    let action = args.first().map_or("", String::as_str);
    if !matches!(action, "preview" | "enable" | "disable" | "status" | "run") {
        return Err(AdapterError::Input(HELP.into()));
    }
    let mut root = None;
    let mut confirm = None;
    let mut terminate = false;
    let mut output = false;
    let mut index = 1;
    while index < args.len() {
        let option = args[index].as_str();
        if option == "--confirm-session-interruption" {
            if terminate {
                return Err(error("duplicate confirmation"));
            }
            terminate = true;
            index += 1;
            continue;
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| AdapterError::Input("missing monitor option value".into()))?;
        match option {
            "--user-root" if root.is_none() => root = Some(PathBuf::from(value)),
            "--confirm" if confirm.is_none() => confirm = Some(value.as_str()),
            "--output" if !output && value == "json" => output = true,
            _ => {
                return Err(AdapterError::Input(
                    "unknown or duplicate monitor option".into(),
                ))
            }
        }
        index += 2;
    }
    if (action == "enable") != (confirm.is_some() && terminate)
        || (action != "enable" && (confirm.is_some() || terminate))
    {
        return Err(error("monitor confirmation does not match action"));
    }
    let root_path = match root {
        Some(path) => path,
        None => crate::user_install::resolve_user_root_path().map_err(AdapterError::Input)?,
    };
    crate::user_install::reject_dot_hive_user_root(&root_path).map_err(AdapterError::Input)?;
    let root = PinnedTarget::open_usage(&root_path)?;
    root.read_required(Path::new(".hive/config/user-setup.yml"), 65536)?;
    match action {
        "preview" => preview(root.requested_path()),
        "status" => monitor_status(&root),
        "enable" => enable(&root, confirm.unwrap_or_default()),
        "disable" => disable(&root),
        "run" => controller(&root),
        _ => unreachable!(),
    }
}

fn monitor_status(root: &PinnedTarget) -> Result<Value, AdapterError> {
    let configuration: Option<Configuration> = load(root, CONFIG)?;
    let selection = transition::selection(root);
    let mut state: MonitorState = load(root, STATE)?.unwrap_or_else(MonitorState::new);
    let probe = configuration
        .as_ref()
        .filter(|_| selection.is_ok())
        .zip(state.controller_pid)
        .and_then(|(config, pid)| {
            platform::call(
                &json!({"operation":"session-identity","pid":pid,"executable":config.executable}),
                Duration::from_secs(5),
            )
            .ok()
        });
    let alive = probe
        .as_ref()
        .and_then(|value| value["digest"].as_str())
        .is_some_and(|digest| state.controller_identity.as_deref() == Some(digest));
    let uptime = probe.as_ref().and_then(|value| value["uptime_ms"].as_u64());
    let gap = state.observation_gap_monotonic(state.app_alive, now(), uptime);
    let heartbeat_fresh = uptime.zip(state.heartbeat_uptime_ms).map_or_else(
        || now().saturating_sub(state.heartbeat) < 5,
        |(tick, last)| tick >= last && tick - last < 5000,
    );
    let observed = state.observation_count > 0
        && state.last_success.is_some()
        && gap.as_secs() < BLIND_SECONDS;
    let sensor_health = if !alive {
        "stopped"
    } else if !state.app_alive {
        "idle"
    } else if !observed {
        "blind"
    } else if state.last_query_error.is_some() {
        "recovering"
    } else {
        "healthy"
    };
    Ok(
        json!({"configuration":configuration,"state":state,"startup":load::<Value>(root, STARTUP).ok().flatten(),"observation_gap_seconds":gap.as_secs(),"controller_alive":alive,"controller_heartbeat_fresh":heartbeat_fresh,"sensor_health":sensor_health,
        "configured_monitor_version":configuration.as_ref().map(|config| &config.version),"running_monitor_version":alive.then_some(&state.runtime_version),
        "program_version":env!("HIVE_PACKAGE_VERSION"),"monitor_version_matches":upgrade::version_matches(configuration.as_ref()),
        "last_query_source":state.last_query_source,"last_primary_error":state.primary_query_error,"last_query_error":state.last_query_error,"consecutive_query_failures":state.consecutive_query_failures,"last_stop_confirmed":state.incident.as_ref().map(|incident| incident.stop_confirmed),
        "automatic_control_available":cfg!(windows),"compatibility_policy":"protocol","monitoring_verified": require_app_safe_control().is_ok() && selection.as_ref().is_ok_and(|value| *value == Some(true)) && alive && heartbeat_fresh
            && observed && state.last_query_error.is_none() && state.control_compatibility.as_deref() == Some("compatible") && state.control_connected && !state.control_stopping && state.unknown_sessions == 0 && state.threshold_policy_errors == 0,
        "desktop_compatibility":{"actual_version":state.desktop_version,"state":if !alive || !heartbeat_fresh {"unavailable"} else {state.control_compatibility.as_deref().unwrap_or("pending")},"stage":state.control_stage,"error":state.control_error},
        "upgrade":load::<Value>(root, upgrade::JOURNAL)?,
        "saved_selection_verified":selection.is_ok(),
        "verified_saved_selection":selection.as_ref().ok().copied().flatten(),
        "selection_error":selection.as_ref().err().map(AdapterError::message),
        "disable":load::<Value>(root, transition::JOURNAL)?,
        "usage_guard_notice":alert::status(&state),
        "scope":alert::MONITOR_SCOPE,"resume_lock":false,"server_billing_interruption_verified":false,
        "usage_windows":codex_usage_windows(root),
        "providers":stored::report(root.requested_path())}),
    )
}

/// The same per-host window choice that preflight applies to Codex, or null when unreadable.
fn codex_usage_windows(root: &PinnedTarget) -> Value {
    root.read_optional(Path::new(".hive/config/user-setup.yml"), 65536)
        .ok()
        .flatten()
        .and_then(|bytes| crate::user_setup::parse_and_validate_installed_config(&bytes).ok())
        .map_or(Value::Null, |config| {
            crate::usage_control::host_window_summary(&config.usage_guard, "codex")
        })
}

fn configuration(root: &Path) -> Result<Configuration, AdapterError> {
    let normal = monitor_root_path(root)?;
    let root = normal.as_path();
    let executable =
        std::env::current_exe().map_err(|_| error("cannot identify monitor executable"))?;
    let digest = sha256_digest(
        &std::fs::read(&executable).map_err(|_| error("cannot fingerprint executable"))?,
    );
    let root_text = root
        .to_str()
        .ok_or_else(|| error("monitor root must be Unicode"))?;
    if root_text.contains(['"', '\r', '\n']) {
        return Err(error("invalid monitor root"));
    }
    let installed_executable: PathBuf = root
        .join(BASE)
        .join("bin")
        .join(format!(
            "hive-{}-{}.exe",
            env!("CARGO_PKG_VERSION"),
            &digest[7..23]
        ))
        .components()
        .collect();
    let launcher = task_launcher(&installed_executable, root_text);
    Ok(Configuration {
        schema_version: 1,
        enabled: true,
        version: env!("HIVE_PACKAGE_VERSION").into(),
        executable: installed_executable,
        executable_digest: digest,
        task_name: monitor_task_name(root),
        arguments: format!("usage monitor run --user-root \"{root_text}\" --output json"),
        launcher,
    })
}

/// The scheduled task starts the monitor through a headless console host (OV170-053).
///
/// `conhost.exe --headless` gives the console program a console that has no window, so
/// nothing appears at logon or at a restart. Before 0.17.0 the action ran
/// `powershell.exe -WindowStyle Hidden`, which still flashed a console window.
fn task_launcher(executable: &Path, root_text: &str) -> Option<TaskLauncher> {
    std::env::var_os("SystemRoot").map(|path| TaskLauncher {
        executable: Path::new(&path).join("System32").join("conhost.exe"),
        arguments: format!(
            "--headless \"{}\" usage monitor run --user-root \"{root_text}\" --output json",
            executable.to_string_lossy()
        ),
    })
}

/// The pre-0.17.0 `PowerShell` action, recognized only so an update can remove it exactly.
fn legacy_task_launcher(executable: &Path, root_text: &str) -> Option<TaskLauncher> {
    let launch = format!(
        "& '{}' usage monitor run --user-root '{}' --output json\nexit $LASTEXITCODE",
        executable.to_string_lossy().replace('\'', "''"),
        root_text.replace('\'', "''")
    );
    let encoded = base64::engine::general_purpose::STANDARD.encode(
        launch
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    std::env::var_os("SystemRoot").map(|path| TaskLauncher {
        executable: Path::new(&path).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        arguments: format!(
            "-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {encoded}"
        ),
    })
}

/// Whether a saved action is one Hive wrote: the current windowless one or the legacy one.
fn owned_launcher(launcher: &TaskLauncher, executable: &Path, root_text: &str) -> bool {
    task_launcher(executable, root_text).as_ref() == Some(launcher)
        || legacy_task_launcher(executable, root_text).as_ref() == Some(launcher)
}

fn monitor_task_name(root: &Path) -> String {
    let key = sha256_digest(root.to_string_lossy().to_lowercase().as_bytes());
    format!("AigentHive-UsageMonitor-{}", &key[7..23])
}

/// Normalize process-facing Windows names only after comparing pinned directory identities.
#[cfg_attr(not(windows), allow(clippy::unnecessary_wraps))]
fn monitor_root_path(root: &Path) -> Result<PathBuf, AdapterError> {
    #[cfg(windows)]
    {
        use cap_fs_ext::MetadataExt;
        use std::path::{Component, Prefix};
        let canonical =
            std::fs::canonicalize(root).map_err(|_| error("monitor root identity unavailable"))?;
        let mut components = canonical.components();
        let normal = match components.next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::VerbatimDisk(drive) => {
                    Some(PathBuf::from(format!("{}:\\", char::from(drive))))
                }
                Prefix::VerbatimUNC(server, share) => {
                    Some(PathBuf::from("\\\\").join(server).join(share))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(mut normal) = normal {
            for component in components {
                if component != Component::RootDir {
                    normal.push(component.as_os_str());
                }
            }
            let expected = PinnedTarget::open_usage(root)?;
            let actual = PinnedTarget::open_usage(&normal)?;
            let before = expected
                .target_dir()
                .dir_metadata()
                .map_err(|_| error("monitor root identity unavailable"))?;
            let after = actual
                .target_dir()
                .dir_metadata()
                .map_err(|_| error("normalized monitor root identity unavailable"))?;
            if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
                return Err(error(
                    "normalized monitor root identifies another directory",
                ));
            }
            return Ok(normal);
        }
    }
    Ok(root.to_owned())
}
fn preview(root: &Path) -> Result<Value, AdapterError> {
    let pinned = PinnedTarget::open_usage(root)?;
    let binding = activation::Binding::capture(&pinned)?;
    preview_bound(&pinned, &binding)
}

pub(crate) fn setup_activation_preview(root: &Path) -> Result<Value, AdapterError> {
    preview(root)
}

/// Setup reads the adapter's own timeout source, never a copy of its text.
pub(crate) fn is_inspect_task_timeout(failure: &AdapterError) -> bool {
    platform::is_timeout(failure, "inspect-task")
}

/// The real error `platform::call` returns when this adapter operation runs out of time.
#[cfg(test)]
pub(crate) fn adapter_timeout(operation: &str) -> AdapterError {
    platform::timed_out(&json!({"operation":operation}))
}

pub(crate) fn activate_after_setup(root: &Path, approval: &str) -> Result<Value, AdapterError> {
    enable(&PinnedTarget::open_usage(root)?, approval)
}
fn preview_bound(
    pinned: &PinnedTarget,
    binding: &activation::Binding,
) -> Result<Value, AdapterError> {
    let mut config = configuration(pinned.requested_path())?;
    let available = cfg!(windows);
    config.enabled = available;
    let changed = if available {
        vec![json!(CONFIG), json!(STATE), json!(config.executable)]
    } else {
        vec![]
    };
    let mut data = json!({"configuration":config,"adapter_digest":sha256_digest(platform::SCRIPT.as_bytes()),
        "poll_seconds":POLL_SECONDS,"sample_timeout_seconds":5,"retry_seconds":2,"unresponsive_seconds":BLIND_SECONDS,
        "scope":"all-local-chats-in-current-user-OpenAI.Codex-package","emergency_termination":false,"session_interrupt":available,"app_preserved":available,"compatibility_policy":"protocol","automatic_control_available":available,
        "changed_paths":changed,"scheduled_task_operation":if available {"register-current-user-login"} else {"none-unsupported-os"},
        "remove":"hive usage monitor disable --user-root <home> --output json",
        "supports_current_os":available,"remote_execution_supported":false,"activation_binding":binding});
    pinned.verify_current()?;
    let digest = sha256_digest(&serialize(&data)?);
    data["preview_digest"] = json!(digest);
    Ok(data)
}
fn task_request(config: &Configuration, operation: &str) -> Value {
    let (executable, arguments) = config
        .launcher
        .as_ref()
        .map_or((&config.executable, &config.arguments), |l| {
            (&l.executable, &l.arguments)
        });
    json!({"operation":operation,"task_name":config.task_name,"executable":executable,"arguments":arguments})
}
fn require_app_safe_control() -> Result<(), AdapterError> {
    if cfg!(windows) {
        Ok(())
    } else {
        Err(AdapterError::Unsupported(
            "session interruption supports Windows Codex only".into(),
        ))
    }
}
fn require_desktop_inspection(inspection: &Value) -> Result<(), AdapterError> {
    if inspection["available"] == true && inspection["app_count"].as_u64().is_some() {
        Ok(())
    } else {
        Err(error("cannot inspect the current-user Codex desktop"))
    }
}
fn prepare_activation(state: &mut MonitorState) {
    state.suppress_pending();
    // Only an explicit enable starts a new observation period. A controller crash
    // or upgrade must retain its prior gap and must not gain sixty extra seconds.
    state.observation_count = 0;
    state.observation_watch_started_at = None;
    state.watch_started_uptime_ms = None;
    state.last_success_uptime_ms = None;
    state.sensor_outage_stopped_at = None;
    state.observation_outage_noticed_at = None;
    state.control_connected = false;
    state.heartbeat = 0;
    state.heartbeat_uptime_ms = None;
}

fn usage_policy_disabled(root: &PinnedTarget) -> Result<bool, AdapterError> {
    Ok(!preferences::load(root)?.checks.enabled)
}

fn enable(root: &PinnedTarget, confirm: &str) -> Result<Value, AdapterError> {
    activation::enable(root, confirm)
}

fn disable(root: &PinnedTarget) -> Result<Value, AdapterError> {
    transition::disable(root, platform::call, Duration::from_secs(15))
}
type SampleResult = sensor::Sample;
fn sensor_worker() -> mpsc::SyncSender<(bool, mpsc::SyncSender<SampleResult>)> {
    let (tx, rx) = mpsc::sync_channel::<(bool, mpsc::SyncSender<SampleResult>)>(1);
    thread::spawn(move || {
        let mut sensor = sensor::Reader::new();
        while let Ok((fresh, reply)) = rx.recv() {
            let _ = reply.send(sensor.read(fresh));
        }
    });
    tx
}
fn inspect_async() -> Receiver<Result<Value, ()>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(
            platform::call(
                &json!({"operation":"inspect","caller_pid":std::process::id()}),
                Duration::from_secs(5),
            )
            .map_err(|_| ()),
        );
    });
    rx
}

fn controller(root: &PinnedTarget) -> Result<Value, AdapterError> {
    if usage_policy_disabled(root)? {
        return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
    }
    let mut report = json!({"started_at":now(),"pid":std::process::id(),
        "version":env!("HIVE_PACKAGE_VERSION"),"error":null});
    write(root, STARTUP, &report)?;
    let result = controller_scoped(root, None);
    if let Err(failure) = &result {
        report["error"] = json!(failure.message());
        report["exited_at"] = json!(now());
        // `hive usage monitor status` and the next session start show it (`stopped_monitor_line`).
        // Monitor errors are never sent to Discord (maintainer, 2026-12-23, OV170-251).
        let _ = write(root, STARTUP, &report);
    }
    result
}

/// Startup checks run right after logon, when PowerShell can take far longer than usual.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
/// Pause before each retry of a failed startup check, in seconds; the last one repeats.
const STARTUP_RETRY_PAUSES: [u64; 5] = [2, 5, 15, 30, 60];

fn startup_pause(failures: u32) -> Duration {
    let index = usize::try_from(failures.saturating_sub(1))
        .unwrap_or(usize::MAX)
        .min(STARTUP_RETRY_PAUSES.len() - 1);
    Duration::from_secs(STARTUP_RETRY_PAUSES[index])
}

/// Run one startup check until it succeeds. A failed Windows adapter call (a `Safety` error,
/// such as "Windows monitor adapter timed out during inspect") is retried after a growing
/// pause instead of ending the monitor: before #484 one slow check right after logon left the
/// PC without a monitor until the next logon. `failed` sees each failure with its count and
/// returns false to stop retrying (for example when the monitor was disabled meanwhile).
/// Returns the value and the number of failures before it, or `None` when told to stop.
fn retry_startup(
    mut attempt: impl FnMut() -> Result<Value, AdapterError>,
    mut failed: impl FnMut(u32, &AdapterError) -> Result<bool, AdapterError>,
    mut pause: impl FnMut(Duration),
) -> Result<Option<(Value, u32)>, AdapterError> {
    let mut failures = 0_u32;
    loop {
        match attempt() {
            Ok(value) => return Ok(Some((value, failures))),
            Err(failure @ AdapterError::Safety(_)) => {
                failures = failures.saturating_add(1);
                if !failed(failures, &failure)? {
                    return Ok(None);
                }
                pause(startup_pause(failures));
            }
            Err(failure) => return Err(failure),
        }
    }
}

/// The startup check callback for the real monitor: keep the last error visible in
/// `startup.json` and stop when the monitor was disabled.
fn startup_failure(
    root: &PinnedTarget,
    qualification: bool,
    failures: u32,
    failure: &AdapterError,
) -> Result<bool, AdapterError> {
    if usage_policy_disabled(root)?
        || !load::<Configuration>(root, CONFIG)?.is_some_and(|config| config.enabled)
    {
        return Ok(false);
    }
    if qualification {
        return Ok(true);
    }
    if let Some(mut report) = load::<Value>(root, STARTUP)? {
        report["error"] = json!(failure.message());
        report["startup_failures"] = json!(failures);
        let _ = write(root, STARTUP, &report);
    }
    Ok(true)
}

/// Clear the startup error once the checks pass, keeping how many failures came first.
fn startup_recovered(root: &PinnedTarget, failures: u32) {
    if failures == 0 {
        return;
    }
    if let Ok(Some(mut report)) = load::<Value>(root, STARTUP) {
        report["error"] = Value::Null;
        report["startup_failures"] = json!(failures);
        let _ = write(root, STARTUP, &report);
    }
}

/// One session-start line when the monitor is enabled but not running (#484, OV170-230).
///
/// Read-only and fast: no PowerShell call. The heartbeat is written every second while the
/// controller loop runs, so a heartbeat older than two minutes means no monitor is measuring.
/// A monitor started in the last two minutes without an error is still starting and is not
/// reported.
pub(crate) fn stopped_monitor_line(user_root: &Path, korean: bool) -> Option<String> {
    let root = PinnedTarget::open_usage(user_root).ok()?;
    let config = load::<Configuration>(&root, CONFIG).ok().flatten()?;
    if !config.enabled || usage_policy_disabled(&root).unwrap_or(true) {
        return None;
    }
    let state = load::<MonitorState>(&root, STATE).ok().flatten();
    let startup = load::<Value>(&root, STARTUP).ok().flatten();
    monitor_down_line(
        &config.task_name,
        state.as_ref(),
        startup.as_ref(),
        now(),
        korean,
    )
    .or_else(|| unmeasured_line(state.as_ref()?, korean))
}

/// A running monitor that gets no Codex value while the app is open.
fn unmeasured_line(state: &MonitorState, korean: bool) -> Option<String> {
    let since = state
        .observation_outage_noticed_at
        .filter(|_| state.app_alive)?;
    Some(alert::unmeasured_session_line(
        since,
        state.last_query_error.as_deref(),
        korean,
    ))
}

const DOWN_AFTER_SECONDS: u64 = 120;

fn monitor_down_line(
    task: &str,
    state: Option<&MonitorState>,
    startup: Option<&Value>,
    at: u64,
    korean: bool,
) -> Option<String> {
    let heartbeat = state.map_or(0, |state| state.heartbeat);
    if heartbeat > 0 && at.saturating_sub(heartbeat) < DOWN_AFTER_SECONDS {
        return None;
    }
    let error = startup.and_then(|startup| startup["error"].as_str());
    let started = startup.and_then(|startup| startup["started_at"].as_u64());
    if error.is_none()
        && started.is_some_and(|started| {
            started > heartbeat && at.saturating_sub(started) < DOWN_AFTER_SECONDS
        })
    {
        return None;
    }
    let since = (heartbeat > 0).then_some(heartbeat);
    Some(alert::monitor_down_session_line(since, error, task, korean))
}

/// The two startup checks (desktop inspection, then this process's identity), each retried
/// by `retry_startup`. `None` when the monitor was disabled while they were retried.
fn startup_checks(
    root: &PinnedTarget,
    config: &Configuration,
    qualifying: bool,
) -> Result<Option<(Value, Value)>, AdapterError> {
    let Some((initial, inspect_failures)) = retry_startup(
        || {
            let inspection = platform::call(
                &json!({"operation":"inspect","caller_pid":std::process::id()}),
                STARTUP_TIMEOUT,
            )?;
            require_desktop_inspection(&inspection)?;
            Ok(inspection)
        },
        |failures, failure| startup_failure(root, qualifying, failures, failure),
        thread::sleep,
    )?
    else {
        return Ok(None);
    };
    if let Some(tick) = initial["uptime_ms"].as_u64() {
        sensor::seed_uptime(tick);
    }
    if initial["caller_within_app"] == true {
        return Err(error(
            "monitor must run independently through its scheduled task",
        ));
    }
    let pid = std::process::id();
    let Some((identity, identity_failures)) = retry_startup(
        || {
            platform::call(
                &json!({"operation":"session-identity","pid":pid,"executable":config.executable}),
                STARTUP_TIMEOUT,
            )
        },
        |failures, failure| startup_failure(root, qualifying, failures, failure),
        thread::sleep,
    )?
    else {
        return Ok(None);
    };
    if !qualifying {
        startup_recovered(root, inspect_failures.saturating_add(identity_failures));
    }
    Ok(Some((initial, identity)))
}

fn controller_scoped(
    root: &PinnedTarget,
    qualification: Option<String>,
) -> Result<Value, AdapterError> {
    if usage_policy_disabled(root)? {
        return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
    }
    require_app_safe_control()?;
    let _lease = lock(root, "controller.lock")?;
    let config: Configuration =
        load(root, CONFIG)?.ok_or_else(|| error("monitor has not been enabled"))?;
    if !config.enabled
        || config.schema_version != 1
        || config.executable != std::env::current_exe().map_err(|_| error("unknown executable"))?
        || config.executable_digest != configuration(root.requested_path())?.executable_digest
    {
        return Err(error("monitor executable or configuration changed"));
    }
    let qualifying = qualification.is_some();
    let Some((initial, identity)) = startup_checks(root, &config, qualifying)? else {
        return Ok(json!({"stopped":true,"reason":"disabled-during-startup"}));
    };
    let pid = std::process::id();
    with_state(root, |state| {
        state.controller_pid = Some(pid);
        state.controller_identity = identity["digest"].as_str().map(str::to_owned);
        state.runtime_version = Some(env!("HIVE_PACKAGE_VERSION").to_owned());
        Ok(())
    })?;
    let active = initial["app_count"].as_u64().is_none_or(|count| count > 0);
    let desktop = desktop::Desktop::start_scoped(qualification);
    desktop.set_enabled(preferences::load(root)?.desktop_stop);
    // Claude Code and Antigravity: the last values they handed over (OV170-251).
    let _stored = (!qualifying).then(|| stored::watch(root.requested_path()));
    // The first reading of this process only re-baselines (OV170-053 follow-up).
    let mut rebaseline = true;
    loop {
        if usage_policy_disabled(root)? {
            return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
        }
        if load::<Configuration>(root, CONFIG)?.is_some_and(|current| !current.enabled) {
            return Ok(json!({"stopped":true}));
        }
        if let Ok(value) = controller_loop(root, active, &desktop, &mut rebaseline) {
            return Ok(value);
        }
        if usage_policy_disabled(root)? {
            return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
        }
        // The error is recorded for `status`; it never stops work or sends a notice (OV170-251).
        let _ = with_state(root, |s| {
            s.controller_warning(now());
            Ok(())
        });
        thread::sleep(Duration::from_secs(2));
    }
}

type NoticeDelivery = (alert::Notice, Receiver<crate::discord::NotificationOutcome>);

/// Record a finished Discord delivery, then start the incident's result notice when due.
/// Never blocks: delivery runs on its own bounded thread (OV170-053).
fn collect_notice(
    root: &PinnedTarget,
    notification: &mut Option<NoticeDelivery>,
    settings: Option<&alert::Settings>,
) {
    if let Some((notice, rx)) = &*notification {
        match rx.try_recv() {
            Ok(outcome) => {
                let _ = with_state(root, |s| {
                    alert::record(s, notice, outcome, now());
                    Ok(())
                });
                *notification = None;
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => *notification = None,
        }
    }
    let Some(settings) = settings else {
        return;
    };
    if let Ok(Some(result)) = with_state(root, |s| Ok(alert::claim_result(s))) {
        let receiver = alert::send(settings.clone(), &result);
        *notification = Some((result, receiver));
    }
}

fn record_control(
    root: &PinnedTarget,
    packet: &Value,
    active: bool,
    control_connected: bool,
) -> Result<(), AdapterError> {
    with_state(root, |s| {
        s.control_connected = control_connected;
        if let Some(version) = packet["desktop_version"].as_str().filter(|v| v.len() <= 64) {
            s.desktop_version = Some(version.into());
        }
        s.control_compatibility = Some(
            if control_connected && packet["compatibility"] == "compatible" {
                "compatible"
            } else if control_connected && packet["compatibility"] == "incompatible" {
                "incompatible"
            } else if control_connected {
                "pending"
            } else {
                "unavailable"
            }
            .into(),
        );
        s.control_stage = packet["compatibility_stage"]
            .as_str()
            .filter(|v| matches!(*v, "identity" | "initialize" | "observe" | "interrupt"))
            .map(str::to_owned);
        if let Some(reason) = packet["control_error"].as_str().filter(|v| {
            v.starts_with("desktop-")
                && v.len() <= 64
                && v.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        }) {
            s.control_error = Some(reason.into());
        } else if control_connected {
            s.control_error = None;
        } else if s.control_error.is_none()
            || s.control_error.as_deref() == Some(state::DESKTOP_STOP_OFF)
        {
            s.control_error = Some("desktop-control-disconnected".into());
        }
        s.control_stopping = packet["control_stopping"] == true;
        s.activity_observed_at =
            (control_connected && packet["activity_observed"] == true).then(now);
        s.app_alive = active;
        if !control_connected {
            let reason = s.control_unavailable_reason();
            if let Some(i) = s.incident.as_mut().filter(|i| i.stop_finished_at.is_none()) {
                i.stop_confirmed = false;
                i.stop_error = Some(reason.into());
            }
        }
        if control_connected {
            s.active_turns = packet["active_turns"].as_u64().unwrap_or_default();
            s.known_sessions = packet["known_sessions"].as_u64().unwrap_or_default();
            s.unknown_sessions = packet["unknown_sessions"].as_u64().unwrap_or_default();
            if let Some(i) = s.incident.as_mut() {
                if packet["stop"]["incident"].as_str() == Some(i.digest.as_str()) {
                    i.record_session_stop(&packet["stop"], now());
                    if let Some(confirmed) = packet["stop"]["confirmed_sessions"].as_array() {
                        for receipt in &mut s.threshold_receipts {
                            if i.threshold_details.iter().any(|detail| {
                                detail.session_digest == receipt.session_digest
                                    && detail.policy_digest == receipt.policy_digest
                                    && detail.turn_digest == receipt.turn_digest
                            }) && confirmed.iter().any(|value| {
                                value.as_str() == Some(receipt.session_digest.as_str())
                            }) {
                                receipt.confirmed = true;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    })
    .or_else(|failure| {
        if matches!(failure, AdapterError::Conflict(_)) {
            Ok(())
        } else {
            Err(failure)
        }
    })
}

fn record_sample(
    root: &PinnedTarget,
    measured: SampleResult,
    elapsed: u64,
    policies: &[crate::usage_control::MonitorPolicy],
    rebaseline: bool,
) -> (bool, bool) {
    let Ok(selected) = preferences::load(root) else {
        return (false, false);
    };
    #[cfg(debug_assertions)]
    let measured = qualification::observation(root.requested_path(), measured);
    // OV170-053 fix 3: the per-tool guard's Codex reading (app-server `account/rateLimits`).
    // Its store and any Discord notice run on their own thread, never delaying the heartbeat.
    let reading = measured.snapshots.as_ref().ok().and_then(|snapshots| {
        crate::usage_guard_tools::reading::from_core_snapshots(
            "codex",
            "codex-app-server",
            snapshots,
        )
    });
    let (result, stopping) = with_state(root, |state| {
        state.query_elapsed_ms = Some(elapsed);
        let result = state.record_query_after_start(measured, now(), rebaseline);
        selected.filter_pending(state);
        if result.0 {
            threshold::observe(state, policies, &state.baseline.clone(), now());
        }
        selected.filter_pending(state);
        Ok((result, will_stop(&selected, state)))
    })
    .unwrap_or(((false, false), false));
    if let Some(reading) = reading {
        let user_root = root.requested_path().to_path_buf();
        thread::spawn(move || {
            if stopping {
                // The stop notice says the same value and what Hive did about it.
                crate::usage_guard_tools::record_reading_announced(&user_root, &reading);
            } else {
                crate::usage_guard_tools::record_reading_and_notify(&user_root, &reading);
            }
        });
    }
    result
}

/// Whether Hive is about to ask Codex Desktop to stop work for the pending incident.
fn will_stop(selected: &preferences::Preferences, state: &MonitorState) -> bool {
    state.incident.as_ref().is_some_and(|incident| {
        incident.stop_dispatched_at.is_none()
            && !incident.policy_suppressed
            && asks_for_stop(selected, incident)
    })
}

/// Only a measured value past the user's line, or a measured reset, may stop work, and only
/// while the user keeps Codex Desktop stop on.
fn asks_for_stop(selected: &preferences::Preferences, incident: &state::Incident) -> bool {
    selected.desktop_stop
        && incident.stop_method != threshold::NOTICE_STOP_METHOD
        && (incident.reason == "usage-threshold" || state::is_reset_reason(&incident.reason))
}

/// A floor the per-tool notice does not know: a project line above the user's own Codex floor.
fn only_this_monitor_knows(
    selected: &preferences::Preferences,
    incident: &state::Incident,
) -> bool {
    use crate::usage_guard_tools::reading::Limit;
    incident.threshold_details.iter().any(|receipt| {
        let limit = match receipt.window {
            hive_core::usage_guard::UsageWindow::Session => Limit::FiveHour,
            _ => Limit::Weekly,
        };
        selected
            .floors
            .floor(limit)
            .is_none_or(|floor| receipt.remaining_percent > f64::from(floor))
    })
}

fn claim_halt(
    root: &PinnedTarget,
    digest: &str,
    selected: &preferences::Preferences,
) -> Result<Option<(state::Incident, Option<alert::Notice>)>, AdapterError> {
    with_state(root, |s| {
        selected.filter_pending(s);
        let Some(current) = s.incident.as_mut().filter(|i| i.digest == digest) else {
            return Ok(None);
        };
        if current.stop_dispatched_at.is_some() || current.policy_suppressed {
            return Ok(None);
        }
        current.stop_dispatched_at = Some(now());
        if state::is_reset_reason(&current.reason) {
            s.last_reset_dispatched_at = Some(current.detected_at);
        }
        let stops = asks_for_stop(selected, current);
        let notify = current.notification == "pending"
            && selected.notify()
            && (stops || only_this_monitor_knows(selected, current));
        if notify {
            alert::REQUESTED.clone_into(&mut current.notification);
        } else if current.notification == "pending" {
            // The per-tool notice (`usage_guard_tools`) announces it.
            state::IDLE_RESET_NOTIFICATION.clone_into(&mut current.notification);
        }
        let incident = current.clone();
        let notice = notify.then(|| alert::Notice::requested(&incident, s, stops));
        Ok(Some((incident, notice)))
    })
    .or_else(|failure| {
        if matches!(failure, AdapterError::Conflict(_)) {
            Ok(None)
        } else {
            Err(failure)
        }
    })
}

fn dispatch_halt(
    root: &PinnedTarget,
    desktop: &desktop::Desktop,
    incident: Option<state::Incident>,
    sent_incident: &mut Option<String>,
    notification: &mut Option<NoticeDelivery>,
) -> Result<(), AdapterError> {
    let selected = preferences::load(root)?;
    // OV170-053 fix 3: codex-ipc is used only while the user keeps Codex Desktop stop on.
    desktop.set_enabled(selected.desktop_stop);
    if let Some(incident) = incident {
        let Some((incident, notice)) = claim_halt(root, &incident.digest, &selected)? else {
            return Ok(());
        };
        if asks_for_stop(&selected, &incident)
            && sent_incident.as_deref() != Some(incident.digest.as_str())
        {
            desktop.stop_scoped(
                &incident.digest,
                Some(
                    incident
                        .detected_at_ms
                        .unwrap_or_else(|| incident.detected_at.saturating_mul(1000)),
                ),
                incident.target_sessions.as_deref(),
            );
            *sent_incident = Some(incident.digest.clone());
        }
        if let Some(notice) = notice {
            // Discord only; delivery never delays the interruption above (OV170-053).
            let receiver = alert::send(selected.alert.clone(), &notice);
            *notification = Some((notice, receiver));
        }
    } else if sent_incident.take().is_some() {
        desktop.clear();
    }
    Ok(())
}

type SampleWorker = (Instant, Receiver<SampleResult>);

type PolicyJob = (
    Vec<crate::usage::MonitorThread>,
    Vec<threshold::ActiveSession>,
    mpsc::SyncSender<(Vec<crate::usage_control::MonitorPolicy>, u64)>,
);

fn policy_worker(root: PathBuf) -> mpsc::SyncSender<PolicyJob> {
    let (send, receive) = mpsc::sync_channel::<PolicyJob>(1);
    thread::spawn(move || {
        while let Ok((contexts, active, reply)) = receive.recv() {
            let _ = reply.send(threshold::policies(&root, &contexts, &active));
        }
    });
    send
}

#[allow(clippy::too_many_lines)]
fn controller_loop(
    root: &PinnedTarget,
    mut active: bool,
    desktop: &desktop::Desktop,
    rebaseline: &mut bool,
) -> Result<Value, AdapterError> {
    let sensor = sensor_worker();
    let policy_worker = policy_worker(root.requested_path().to_owned());
    let mut contexts: Vec<crate::usage::MonitorThread> = Vec::new();
    let mut sessions: Vec<threshold::ActiveSession> = Vec::new();
    let mut policies = Vec::new();
    let mut policy_job = None;
    let mut next_policy = Instant::now();
    let mut policies_at = Instant::now();
    let started = Instant::now();
    let gap = with_state(root, |state| {
        Ok(state.observation_gap_monotonic(active, now(), sensor::uptime_ms()))
    })?;
    let mut cadence = state::Cadence::with_gap(gap);
    let mut sample: Option<SampleWorker> = None;
    let mut independent = false;
    let mut inspect: Option<Receiver<Result<Value, ()>>> = None;
    let mut next_inspect = started;
    let mut last_control = started
        .checked_sub(Duration::from_secs(30))
        .unwrap_or(started);
    let mut control_connected = false;
    let mut sent_incident = None;
    let mut notification: Option<NoticeDelivery> = None;
    let mut last_publish = started
        .checked_sub(Duration::from_secs(2))
        .unwrap_or(started);
    let mut last_tick = started;
    let mut last_wall = now();
    loop {
        let tick = Instant::now();
        // A long pause in this 50 ms loop means the computer slept or the process froze.
        // The pause is not an observation gap; re-arm and give the host app a grace window
        // to come back (OV170-078).
        let wall = now();
        if tick.duration_since(last_tick).as_secs() >= state::STALL_SECONDS
            || wall.saturating_sub(last_wall) >= state::STALL_SECONDS
        {
            cadence.resume(tick.duration_since(started));
            with_state(root, |s| {
                s.rearm_after_stall(wall, sensor::uptime_ms());
                Ok(())
            })?;
        }
        last_tick = tick;
        last_wall = wall;
        if usage_policy_disabled(root)? {
            return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
        }
        let alert_settings = preferences::load(root).ok().map(|selected| selected.alert);
        collect_notice(root, &mut notification, alert_settings.as_ref());
        let Some(current): Option<Configuration> = load(root, CONFIG)? else {
            return Err(error("monitor configuration disappeared"));
        };
        if !current.enabled {
            return Ok(json!({"stopped":true}));
        }
        if inspect.is_none() && tick >= next_inspect {
            inspect = Some(inspect_async());
            next_inspect = tick + Duration::from_secs(5);
        }
        if let Some(rx) = &inspect {
            if let Ok(result) = rx.try_recv() {
                if let Ok(value) = result {
                    if value["caller_within_app"] == true {
                        return Err(error(
                            "monitor must run independently through its scheduled task",
                        ));
                    }
                    active = value["app_count"].as_u64().is_none_or(|count| count > 0);
                } else {
                    active = true;
                }
                inspect = None;
            }
        }
        while let Ok(packet) = desktop.events.try_recv() {
            if packet["type"] == "catalog" {
                contexts = serde_json::from_value(packet["contexts"].clone()).unwrap_or_default();
                #[cfg(debug_assertions)]
                qualification::scope_contexts(root.requested_path(), &mut contexts);
                next_policy = tick;
                continue;
            }
            control_connected = packet["connected"] == true;
            if control_connected {
                last_control = tick;
                active = true;
                sessions =
                    serde_json::from_value(packet["active_sessions"].clone()).unwrap_or_default();
            }
            record_control(root, &packet, active, control_connected)?;
        }
        if policy_job.is_none() && tick >= next_policy {
            let (send, receive) = mpsc::sync_channel(1);
            let _ = policy_worker.try_send((contexts.clone(), sessions.clone(), send));
            policy_job = Some((tick, receive));
            next_policy = tick + Duration::from_secs(2);
        }
        if let Some((began, receive)) = &policy_job {
            if let Ok((updated, errors)) = receive.try_recv() {
                policies = updated;
                policies_at = tick;
                let selected = preferences::load(root)?;
                with_state(root, |state| {
                    state.threshold_policy_errors = errors;
                    selected.filter_pending(state);
                    if state
                        .last_success
                        .is_some_and(|at| now().saturating_sub(at) <= 5)
                    {
                        threshold::observe(state, &policies, &state.baseline.clone(), now());
                    }
                    selected.filter_pending(state);
                    Ok(())
                })?;
                policy_job = None;
            } else if began.elapsed() >= Duration::from_secs(5) {
                policies.clear();
                with_state(root, |state| {
                    state.threshold_policy_errors =
                        u64::try_from(sessions.len()).unwrap_or(u64::MAX);
                    Ok(())
                })?;
                policy_job = None;
            }
        }
        if policies_at.elapsed() > Duration::from_secs(20) {
            policies.clear();
        }
        if last_control.elapsed() >= Duration::from_secs(3) {
            control_connected = false;
        }
        if !active {
            cadence.idle(tick.duration_since(started));
        }
        if active && sample.is_none() && tick.duration_since(started) >= cadence.next_sample {
            let (tx, rx) = mpsc::sync_channel(1);
            let _ = sensor.try_send((independent, tx));
            sample = Some((tick, rx));
            cadence.begin(tick.duration_since(started));
        }
        if let Some((began, rx)) = &sample {
            let result = rx.try_recv();
            if result.is_ok() || began.elapsed() >= Duration::from_secs(11) {
                let elapsed = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
                let measured = result.unwrap_or(sensor::Sample {
                    snapshots: Err("observation-supervisor-timeout".into()),
                    source: "unavailable",
                    primary_error: None,
                });
                let (success, needs_independent) =
                    record_sample(root, measured, elapsed, &policies, *rebaseline);
                if success {
                    *rebaseline = false;
                }
                independent = needs_independent;
                cadence.complete(tick.duration_since(started), success);
                sample = None;
            }
        }
        if active && cadence.blind(tick.duration_since(started)) {
            let selected = preferences::load(root)?;
            with_state(root, |state| {
                state.observation_warning(now());
                selected.filter_pending(state);
                Ok(())
            })?;
        }
        let state: MonitorState = load(root, STATE)?.unwrap_or_else(MonitorState::new);
        dispatch_halt(
            root,
            desktop,
            state.incident,
            &mut sent_incident,
            &mut notification,
        )?;
        if last_publish.elapsed() >= Duration::from_secs(1) {
            let _ = with_state(root, |s| {
                s.heartbeat = now();
                s.heartbeat_uptime_ms = sensor::uptime_ms();
                s.control_connected = control_connected;
                if !control_connected {
                    s.control_compatibility = Some("unavailable".into());
                }
                s.app_alive = active;
                let _ = s.observation_gap_monotonic(active, now(), sensor::uptime_ms());
                Ok(())
            });
            last_publish = tick;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #484: a slow first check right after logon is retried with growing pauses instead of
    /// ending the monitor; the number of failures before success is reported.
    #[test]
    fn startup_check_timeout_is_retried_instead_of_ending_the_monitor() {
        let mut calls = 0;
        let mut seen = Vec::new();
        let mut pauses = Vec::new();
        let result = retry_startup(
            || {
                calls += 1;
                if calls <= 6 {
                    Err(error("Windows monitor adapter timed out during inspect"))
                } else {
                    Ok(json!({"available":true}))
                }
            },
            |failures, failure| {
                seen.push((failures, failure.message().to_owned()));
                Ok(true)
            },
            |pause| pauses.push(pause.as_secs()),
        )
        .unwrap();
        assert_eq!(result, Some((json!({"available":true}), 6)));
        assert_eq!(pauses, [2, 5, 15, 30, 60, 60]);
        assert_eq!(seen.len(), 6);
        assert!(seen
            .iter()
            .all(|(_, message)| message.contains("timed out during inspect")));
    }

    #[test]
    fn startup_retry_stops_when_disabled_and_never_retries_unsupported_platforms() {
        let stopped = retry_startup(
            || Err(error("Windows monitor adapter failed during inspect")),
            |failures, _| Ok(failures < 3),
            |_| {},
        )
        .unwrap();
        assert_eq!(stopped, None);
        let mut calls = 0;
        let unsupported = retry_startup(
            || {
                calls += 1;
                Err(AdapterError::Unsupported("not Windows".into()))
            },
            |_, _| Ok(true),
            |_| {},
        );
        assert!(matches!(unsupported, Err(AdapterError::Unsupported(_))));
        assert_eq!(calls, 1);
    }

    /// #484: a stopped monitor is named at session start; a running or just-started one is not.
    #[test]
    fn session_start_names_a_monitor_that_is_not_running() {
        let task = "AigentHive-UsageMonitor-463f6decec1ce880";
        let at = 1_797_761_000;
        let mut state = MonitorState::new();
        state.heartbeat = at - 5;
        assert_eq!(monitor_down_line(task, Some(&state), None, at, true), None);
        // The 2026-12-19 case: the last heartbeat is a day old and startup failed.
        state.heartbeat = at - 99_710;
        let startup = json!({"started_at":at - 3_600,"error":"Windows monitor adapter timed out during inspect"});
        let korean = monitor_down_line(task, Some(&state), Some(&startup), at, true).unwrap();
        assert!(korean.contains("실행 중이 아니라"), "{korean}");
        assert!(korean.contains("timed out during inspect"), "{korean}");
        assert!(
            korean.contains(&format!("schtasks /Run /TN \"{task}\"")),
            "{korean}"
        );
        let english = monitor_down_line(task, Some(&state), Some(&startup), at, false).unwrap();
        assert!(english.contains("is not running since"), "{english}");
        // Started a minute ago without an error: still starting, not reported.
        let starting = json!({"started_at":at - 60,"error":null});
        assert_eq!(
            monitor_down_line(task, Some(&state), Some(&starting), at, true),
            None
        );
        // Still retrying its startup checks: reported with the last error.
        let retrying = json!({"started_at":at - 60,"error":"Windows monitor adapter timed out during inspect","startup_failures":3});
        assert!(monitor_down_line(task, Some(&state), Some(&retrying), at, true).is_some());
        // No state at all (never ran): reported without a since time.
        let never = monitor_down_line(task, None, None, at, false).unwrap();
        assert!(!never.contains(" since "), "{never}");
    }

    /// Upgrade contract U3: a monitor started by this version ignores fields that a newer
    /// Hive writes, instead of failing before it can be re-bound.
    #[test]
    fn monitor_records_ignore_fields_from_a_newer_hive() {
        let configuration: Configuration = serde_json::from_value(json!({
            "schema_version": 1, "enabled": true, "version": "0.17.0",
            "executable": "hive", "executable_digest": "sha256:x", "task_name": "t",
            "arguments": "", "launcher": {"executable": "w", "arguments": "", "later": 1},
            "added_in_a_later_version": true
        }))
        .unwrap();
        assert!(configuration.enabled);
        let choice: SavedMonitorChoice = serde_json::from_value(json!({
            "enabled": false, "configured": true, "config_digest": "absent", "later": 1
        }))
        .unwrap();
        assert!(choice.configured);
    }

    fn opted_in_user_policy() -> Value {
        let mut guard = serde_json::to_value(hive_core::preferences::UsageProtection::from_legacy(
            true, true, true,
        ))
        .unwrap();
        guard["stop_remaining_percent"] = json!(20);
        json!({"schema_version":2,"interface_language":"en","wiki":{"language":"en"},
            "profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},
            "selected_hosts":["codex"],"skills":{"mode":"all"},"usage_guard":guard})
    }

    #[test]
    fn explicit_master_disable_prevents_monitor_start_or_registration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(".hive/config/user-setup.yml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut config = opted_in_user_policy();
        let root = PinnedTarget::open_usage(directory.path()).unwrap();
        for (master, midway) in [(false, true), (true, false)] {
            config["usage_guard"]["enforcement_enabled"] = json!(master);
            config["usage_guard"]["midway"]["enabled"] = json!(midway);
            std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
            assert!(usage_policy_disabled(&root).unwrap());
            assert_eq!(
                controller(&root).unwrap()["reason"],
                "usage-policy-disabled"
            );
            assert!(enable(&root, "unconfirmed").is_err());
            assert!(!directory.path().join(".hive/runtime").exists());
        }
        config["usage_guard"]["midway"]["enabled"] = json!(true);
        std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
        assert!(!usage_policy_disabled(&root).unwrap());
        std::fs::write(&path, "broken: policy").unwrap();
        assert!(usage_policy_disabled(&root).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(usage_policy_disabled(&root).is_err());
    }
    #[test]
    fn live_contract_failure_and_disconnect_never_reuse_compatible_state() {
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        record_control(&root, &json!({"desktop_version":"99.0.0.0","compatibility":"compatible","compatibility_stage":"observe","activity_observed":true}), true, true).unwrap();
        let state: MonitorState = load(&root, STATE).unwrap().unwrap();
        assert_eq!(state.control_compatibility.as_deref(), Some("compatible"));
        assert!(state.incident.is_none());
        record_control(&root, &json!({"compatibility":"incompatible","compatibility_stage":"interrupt","control_error":"desktop-interrupt-protocol-mismatch"}), true, true).unwrap();
        let state: MonitorState = load(&root, STATE).unwrap().unwrap();
        assert_eq!(state.control_compatibility.as_deref(), Some("incompatible"));
        record_control(&root, &json!({"connected":false}), true, false).unwrap();
        let state: MonitorState = load(&root, STATE).unwrap().unwrap();
        assert_eq!(state.control_compatibility.as_deref(), Some("unavailable"));
        assert_eq!(
            state.control_error.as_deref(),
            Some("desktop-interrupt-protocol-mismatch")
        );
        assert!(state.activity_observed_at.is_none());
    }
    #[test]
    fn explicit_reenable_does_not_reuse_a_disabled_observation_gap() {
        let mut state = MonitorState::new();
        state.last_success = Some(100);
        state.observation_count = 3;
        state.watch_started_uptime_ms = Some(90_000);
        state.last_success_uptime_ms = Some(100_000);
        state.active_turns = 1;
        state.control_connected = true;
        state.observation_warning(101);
        // This earlier incident stopped a turn, so a later outage is not a repeat of it.
        state.incident.as_mut().unwrap().targeted_turns = 1;
        let incident = serde_json::to_value(&state.incident).unwrap();
        prepare_activation(&mut state);
        assert_eq!(state.observation_count, 0);
        assert_eq!(state.last_success, Some(100));
        assert_eq!(
            serde_json::to_value(&state.incident).unwrap()["digest"],
            incident["digest"]
        );
        assert!(state.incident.as_ref().unwrap().policy_suppressed);
        assert_eq!(
            state.observation_gap_monotonic(true, 900, Some(900_000)),
            Duration::ZERO
        );
        assert_eq!(
            state.observation_gap_monotonic(true, 959, Some(959_999)),
            Duration::from_millis(59_999)
        );
        assert_eq!(
            state.observation_gap_monotonic(true, 960, Some(960_000)),
            Duration::from_secs(BLIND_SECONDS)
        );
        state.observation_warning(960);
        assert_eq!(state.generation, 2);
        state.observation_warning(961);
        assert_eq!(state.generation, 2);
    }

    #[test]
    fn configured_monitor_identifies_the_actual_package_build() {
        let temporary = tempfile::tempdir().unwrap();
        let config = configuration(temporary.path()).unwrap();
        assert_eq!(config.version, env!("HIVE_PACKAGE_VERSION"));
    }

    #[test]
    fn enabled_configuration_is_not_reported_as_a_running_observer() {
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        let mut config = configuration(temporary.path()).unwrap();
        config.enabled = true;
        write(&root, CONFIG, &config).unwrap();
        let status = monitor_status(&root).unwrap();
        assert_eq!(status["configuration"]["enabled"], true);
        assert_eq!(status["controller_alive"], false);
        assert_eq!(status["sensor_health"], "stopped");
        assert_eq!(status["monitoring_verified"], false);
        assert!(status["running_monitor_version"].is_null());
    }
    #[test]
    fn rejected_startup_is_visible_without_publishing_a_stop_or_changing_choice() {
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        let user_policy = temporary.path().join(".hive/config/user-setup.yml");
        std::fs::create_dir_all(user_policy.parent().unwrap()).unwrap();
        std::fs::write(
            user_policy,
            serde_yaml::to_string(&opted_in_user_policy()).unwrap(),
        )
        .unwrap();
        let mut config = configuration(temporary.path()).unwrap();
        config.enabled = false;
        write(&root, CONFIG, &config).unwrap();
        assert!(controller(&root).is_err());
        let status = monitor_status(&root).unwrap();
        assert!(status["startup"]["error"].is_string());
        assert_eq!(status["startup"]["version"], env!("HIVE_PACKAGE_VERSION"));
        assert_eq!(status["configuration"]["enabled"], false);
        assert!(!temporary.path().join(STATE).exists());
        assert_eq!(status["monitoring_verified"], false);
    }
    #[test]
    fn preview_is_nonmutating_and_activation_requires_matching_installation() {
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        let view = preview(temporary.path()).unwrap();
        assert_eq!(view["automatic_control_available"], cfg!(windows));
        assert_eq!(view["session_interrupt"], cfg!(windows));
        assert_eq!(view["configuration"]["enabled"], cfg!(windows));
        assert_eq!(view["supports_current_os"], cfg!(windows));
        assert_eq!(view["emergency_termination"], false);
        assert!(!temporary.path().join(".hive").exists());
        assert!(enable(&root, view["preview_digest"].as_str().unwrap()).is_err());
        assert!(controller(&root).is_err());
        assert!(!temporary.path().join(CONFIG).exists());
    }
    #[test]
    fn desktop_inspection_does_not_gate_on_package_version() {
        for version in ["26.1013.4894.0", "26.1016.8120.0", "99.0.0.0"] {
            assert!(require_desktop_inspection(
                &json!({"available":true,"app_count":1,"desktop_package_version":version})
            )
            .is_ok());
        }
        assert!(
            require_desktop_inspection(&json!({"desktop_package_version":"26.1013.4894.0"}))
                .is_err()
        );
        assert!(require_desktop_inspection(&json!({"available":false,"app_count":1})).is_err());
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "four real native observations, fifteen seconds between starts"]
    fn live_monitor_sensor_sustains_four_fresh_observations() {
        let mut sensor = crate::usage::MonitorSensor::new();
        let mut state = MonitorState::new();
        for index in 0..4 {
            let began = Instant::now();
            let snapshot = sensor.read().expect("live bounded native observation");
            let elapsed = began.elapsed();
            assert!(elapsed < Duration::from_secs(5));
            let current = snapshot.core_snapshots();
            println!(
                "observation timestamps: {:?}",
                current
                    .iter()
                    .map(|s| (s.measured_at_unix_seconds, s.resets_at_unix_seconds))
                    .collect::<Vec<_>>()
            );
            state
                .observe(&current, now())
                .expect("live observation accepted by monitor state");
            println!("native observation {index}: {} ms", elapsed.as_millis());
            if index < 3 {
                thread::sleep(Duration::from_secs(15).saturating_sub(began.elapsed()));
            }
        }
    }
    #[test]
    fn unsupported_and_malformed_commands_cannot_enable_termination() {
        for args in [
            vec!["enable"],
            vec!["run", "--confirm-session-interruption"],
            vec!["status", "--output", "json", "--incident", "x"],
        ] {
            assert!(
                parse_and_run(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err()
            );
        }
    }
    #[test]
    fn scheduled_task_action_is_windowless_and_the_legacy_action_stays_removable() {
        let executable = Path::new("C:\\Users\\u\\.hive\\runtime\\usage-monitor\\bin\\hive.exe");
        let root = "C:\\Users\\u";
        let Some(current) = task_launcher(executable, root) else {
            assert!(std::env::var_os("SystemRoot").is_none());
            return;
        };
        assert!(current.executable.ends_with("conhost.exe"));
        assert!(current.arguments.starts_with("--headless \""));
        assert!(current.arguments.contains("usage monitor run --user-root"));
        let lowered = current.arguments.to_lowercase();
        assert!(!lowered.contains("powershell") && !lowered.contains("windowstyle"));
        let legacy = legacy_task_launcher(executable, root).unwrap();
        assert!(legacy.executable.ends_with("powershell.exe"));
        assert!(owned_launcher(&current, executable, root));
        assert!(owned_launcher(&legacy, executable, root));
        let foreign = TaskLauncher {
            executable: "foreign.exe".into(),
            arguments: current.arguments.clone(),
        };
        assert!(!owned_launcher(&foreign, executable, root));
    }

    #[test]
    fn dispatch_claim_is_atomic_and_never_replays_the_same_event() {
        let selected = preferences::Preferences {
            checks: hive_core::preferences::UsageProtection::from_legacy(true, true, true).midway,
            popup_enabled: true,
            alert: alert::Settings::default(),
            desktop_stop: true,
            floors: crate::usage_guard_tools::EffectiveLimits {
                five_hour: Some(20),
                weekly: Some(20),
                desktop_stop: true,
                origin: "tools",
            },
        };
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        let incident = with_state(&root, |s| {
            s.halt("usage-reset", 100);
            Ok(s.incident.as_ref().unwrap().digest.clone())
        })
        .unwrap();
        let held = lock(&root, "state.lock").unwrap();
        assert!(claim_halt(&root, &incident, &selected)
            .unwrap()
            .map(|(_, notice)| notice.is_some())
            .is_none());
        assert!(record_control(&root, &json!({"control_stopping":false}), true, true).is_ok());
        drop(held);
        assert_eq!(
            claim_halt(&root, &incident, &selected)
                .unwrap()
                .map(|(_, notice)| notice.is_some()),
            Some(true)
        );
        assert_eq!(
            claim_halt(&root, &incident, &selected)
                .unwrap()
                .map(|(_, notice)| notice.is_some()),
            None
        );
        with_state(&root, |s| {
            s.incident = None;
            Ok(())
        })
        .unwrap();
        assert!(claim_halt(&root, &incident, &selected)
            .unwrap()
            .map(|(_, notice)| notice.is_some())
            .is_none());
        assert!(load::<MonitorState>(&root, STATE)
            .unwrap()
            .unwrap()
            .incident
            .is_none());
    }

    #[test]
    fn dispatch_claim_uses_filtered_targets_and_requires_popup_choice() {
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        let mut selected = preferences::Preferences {
            checks: hive_core::preferences::UsageProtection::from_legacy(true, true, true).midway,
            popup_enabled: false,
            alert: alert::Settings::default(),
            desktop_stop: true,
            floors: crate::usage_guard_tools::EffectiveLimits {
                five_hour: Some(20),
                weekly: Some(20),
                desktop_stop: true,
                origin: "tools",
            },
        };
        let digest = with_state(&root, |state| {
            state.halt("usage-reset", 100);
            Ok(state.incident.as_ref().unwrap().digest.clone())
        })
        .unwrap();
        let (claimed, notice) = claim_halt(&root, &digest, &selected).unwrap().unwrap();
        assert!(notice.is_none());
        assert_eq!(claimed.notification, "not-sent");
        assert!(claimed.stop_dispatched_at.is_some());
        selected.checks.reset_enabled = false;
        selected.popup_enabled = true;
        let digest = with_state(&root, |state| {
            state.halt("usage-reset", 101);
            Ok(state.incident.as_ref().unwrap().digest.clone())
        })
        .unwrap();
        assert!(claim_halt(&root, &digest, &selected).unwrap().is_none());
        let history = load::<MonitorState>(&root, STATE)
            .unwrap()
            .unwrap()
            .incident
            .unwrap();
        assert_eq!(history.digest, digest);
        assert!(history.policy_suppressed);
        assert_eq!(history.stop_dispatched_at, None);
    }
    fn guarded_root(desktop_stop: bool) -> (tempfile::TempDir, PinnedTarget) {
        let directory = crate::test_tempdir();
        let path = directory.path().join(".hive/config/user-setup.yml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut config = opted_in_user_policy();
        // The older strict choice: stop when usage cannot be measured.
        assert_eq!(
            config["usage_guard"]["midway"]["observation_failure"],
            "stop"
        );
        config["usage_guard"]["popup_enabled"] = json!(true);
        config["usage_guard"]["tools"] = json!({"codex":{"five_hour_remaining_percent":20,
            "weekly_remaining_percent":20,"desktop_stop":desktop_stop}});
        std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
        let root = PinnedTarget::open_usage(directory.path()).unwrap();
        (directory, root)
    }

    fn dispatch(root: &PinnedTarget) -> (Vec<Value>, Option<String>) {
        let (desktop, sent) = desktop::Desktop::recording();
        let state: MonitorState = load(root, STATE).unwrap().unwrap();
        let (mut last, mut notification) = (None, None);
        dispatch_halt(root, &desktop, state.incident, &mut last, &mut notification).unwrap();
        let stops = sent
            .try_iter()
            .filter(|command| command["operation"] == "stop")
            .collect();
        (
            stops,
            notification.map(|(notice, _)| alert::content(&notice, true)),
        )
    }

    /// OV170-251: no missing value and no monitor error stops work or reaches Discord, with
    /// Codex Desktop stop on or off and with the older `stop` choice still saved.
    #[test]
    fn a_failed_measurement_or_monitor_error_never_stops_work_or_sends_a_notice() {
        for desktop_stop in [true, false] {
            for error in ["sensor", "controller"] {
                let (directory, root) = guarded_root(desktop_stop);
                let saved =
                    std::fs::read(directory.path().join(".hive/config/user-setup.yml")).unwrap();
                with_state(&root, |state| {
                    state.control_connected = true;
                    state.active_turns = 3;
                    if error == "sensor" {
                        state.observation_warning(100);
                    } else {
                        state.controller_warning(100);
                    }
                    assert!(
                        state.incident.is_some(),
                        "the error stays visible in status"
                    );
                    Ok(())
                })
                .unwrap();
                assert_eq!(dispatch(&root), (Vec::new(), None));
                assert_eq!(
                    std::fs::read(directory.path().join(".hive/config/user-setup.yml")).unwrap(),
                    saved,
                    "the user's file is never rewritten"
                );
            }
        }
    }

    fn reached_floor(root: &PinnedTarget, remaining: f64) {
        with_state(root, |state| {
            state.control_connected = true;
            state.halt("usage-threshold", now());
            let incident = state.incident.as_mut().unwrap();
            incident.target_sessions = Some(vec!["sha256:one".into()]);
            incident.threshold_details = vec![serde_json::from_value(json!({
                "session_digest":"sha256:one","target_digest":"t","policy_digest":"p",
                "control_digest":"absent","account_digest":"a","window":"weekly",
                "remaining_percent":remaining,"threshold_percent":30,"confirmed":false,
                "zero_quota":false}))
            .unwrap()];
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_reached_floor_stops_work_only_with_desktop_stop_on_and_says_exactly_that() {
        let (_directory, root) = guarded_root(true);
        reached_floor(&root, 18.0);
        let (stops, notice) = dispatch(&root);
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0]["scope"], json!(["sha256:one"]));
        let notice = notice.unwrap();
        assert!(
            notice.contains("Codex 작업 1개에 중단을 요청했습니다."),
            "{notice}"
        );
        // Off: nothing is stopped; the per-tool notice announces the floor, not this one.
        let (_directory, root) = guarded_root(false);
        reached_floor(&root, 18.0);
        assert_eq!(dispatch(&root), (Vec::new(), None));
        // A project line above the user's own floor is known only here.
        let (_directory, root) = guarded_root(false);
        reached_floor(&root, 25.0);
        let (stops, notice) = dispatch(&root);
        assert_eq!(stops, Vec::<Value>::new());
        let notice = notice.unwrap();
        assert!(notice.contains("알림만 보냈습니다"), "{notice}");
        assert!(!notice.contains("중단"), "{notice}");
    }

    #[test]
    fn session_start_names_a_running_monitor_without_a_codex_value() {
        let mut state = MonitorState::new();
        state.app_alive = true;
        assert_eq!(unmeasured_line(&state, true), None);
        state.observation_outage_noticed_at = Some(1_797_761_000);
        state.last_query_error = Some("usage sensor timed out".into());
        let line = unmeasured_line(&state, true).unwrap();
        assert!(line.contains("재지 못하고 있음"), "{line}");
        assert!(line.contains("작업은 멈추지 않음"), "{line}");
        state.app_alive = false;
        assert_eq!(unmeasured_line(&state, true), None);
    }

    #[test]
    fn no_monitor_event_is_a_dispatch_permission_or_resume_lock() {
        let source = include_str!("usage_control.rs");
        assert!(!source.contains("usage_monitor::check_dispatch"));
        assert!(!HELP.contains("acknowledge"));
        for args in [vec!["acknowledge"], vec!["status", "--incident", "old"]] {
            assert!(
                parse_and_run(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err()
            );
        }
    }
}
