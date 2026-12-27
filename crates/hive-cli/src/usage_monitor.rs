//! The usage monitor: measures Codex while it is in use and watches the values other tools
//! hand over, on Windows, macOS and Linux.
//! It informs and records; it never stops a session, starts model work or keeps transcripts.
mod activation;
mod interrupted;
mod os;
mod platform;
mod preferences;
pub(crate) mod refusal;
pub(crate) mod reminder;
pub(crate) mod review;
mod sensor;
pub(crate) mod session_choice;
mod session_lines;
mod state;
mod status;
mod stored;
mod transition;
pub(crate) use transition::StoppedReader;
mod upgrade;

#[cfg(debug_assertions)]
pub(crate) use sensor::run_supervisor;
pub(crate) use sensor::run_worker;
pub(crate) use status::setup_status;
pub(crate) use upgrade::prune_unused;
pub(crate) use upgrade::upgrade_existing;
pub(crate) use upgrade::{
    last_restore as last_setup_restore, restore_after_failed_setup, resume_after_setup,
    wait_until_free,
};
pub(crate) use upgrade::{refresh_stale, version_report};

use crate::run::{AdapterError, PinnedTarget};
use crate::{emit_action_result, ActionResult};
use base64::Engine;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::OpenOptions;
use hive_core::{held_lock::HeldLock, sha256_digest};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use state::{MonitorState, BLIND_SECONDS, POLL_SECONDS};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BASE: &str = ".hive/runtime/usage-monitor";
const CONFIG: &str = ".hive/runtime/usage-monitor/config.json";
const STATE: &str = ".hive/runtime/usage-monitor/state.json";
const STARTUP: &str = ".hive/runtime/usage-monitor/startup.json";

const HELP: &str = "hive usage monitor preview|enable|disable --user-root <dir> [--confirm <preview-digest>] [--output json]\n";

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
    keep_record_mode(root, path)
}

/// A new file takes its mode from the process umask, and a systemd user session often runs
/// with 002. A later activation accepts an existing record only with the installed-file mode,
/// so every record written here gets that mode (OV170-232).
#[cfg(unix)]
fn keep_record_mode(root: &PinnedTarget, relative: &Path) -> Result<(), AdapterError> {
    use cap_std::fs::PermissionsExt;
    let Some(mode) = crate::user_install::setup_file_mode(relative) else {
        return Ok(());
    };
    root.target_dir()
        .set_permissions(relative, cap_std::fs::Permissions::from_mode(mode))
        .map_err(|_| error("cannot set monitor record permissions"))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn keep_record_mode(_: &PinnedTarget, _: &Path) -> Result<(), AdapterError> {
    Ok(())
}
/// Another command holds a monitor lock.
const BUSY: &str = "monitor operation already running";

/// Order: a command may wait for the monitor's locks while it holds the setup lock
/// (`user_install::setup_lock`), never the other way round.
fn lock(root: &PinnedTarget, name: &str) -> Result<HeldLock, AdapterError> {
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
    HeldLock::try_exclusive(file).map_err(|_| AdapterError::Conflict(BUSY.into()))
}

fn existing_lock(root: &PinnedTarget, name: &str) -> Result<HeldLock, AdapterError> {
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
    HeldLock::try_exclusive(file).map_err(|_| AdapterError::Conflict(BUSY.into()))
}

fn with_state<T>(
    root: &PinnedTarget,
    apply: impl FnOnce(&mut MonitorState) -> Result<T, AdapterError>,
) -> Result<T, AdapterError> {
    let _lock = lock(root, "state.lock")?;
    let mut state: MonitorState = load(root, STATE)?.unwrap_or_else(MonitorState::new);
    state.migrate()?;
    let result = apply(&mut state)?;
    write(root, STATE, &state)?;
    Ok(result)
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
    let root = PinnedTarget::open_usage(user_root)?;
    // OV170-345: a refresh halfway through its swap saves the monitor as off for a moment. Wait
    // for it, so that moment is never read as the user's choice.
    let settled = upgrade::past_races(|| existing_lock(&root, "control.lock")).ok();
    if settled.is_some() && interrupted::find(&root).unwrap_or(false) {
        // OV170-349: neither is a monitor that an interrupted update left off.
        let setup = crate::user_install::open_user_root_for_setup(user_root)
            .and_then(|cap| crate::user_install::setup_lock::try_lock(&cap));
        let _ = interrupted::restore_choice(&root, setup.is_ok());
    }
    let failure = match inspect_setup_choice(user_root) {
        Ok(choice) => return Ok((choice, Vec::new())),
        Err(failure) => failure,
    };
    let Some(_control) = settled.or_else(|| lock(&root, "control.lock").ok()) else {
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

/// `bring_back`: this setup starts the monitor again after it changed the files.
pub(crate) fn quiesce_for_setup(
    user_root: &Path,
    choice: &SavedMonitorChoice,
    operation_id: &str,
    bring_back: bool,
) -> Result<transition::StoppedReader, AdapterError> {
    quiesce_for_setup_with(user_root, choice, operation_id, bring_back, platform::call)
}

fn quiesce_for_setup_with(
    user_root: &Path,
    choice: &SavedMonitorChoice,
    operation_id: &str,
    bring_back: bool,
    call: impl Fn(&Value, Duration) -> Result<Value, AdapterError>,
) -> Result<transition::StoppedReader, AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    let limit = Duration::from_secs(15);
    upgrade::past_races(|| {
        if bring_back {
            let digest = &choice.config_digest;
            return transition::quiesce_to_bring_back(&root, &call, limit, digest, operation_id);
        }
        transition::quiesce_operation(
            &root,
            &call,
            limit,
            Some(&choice.config_digest),
            Some(operation_id),
        )
    })
}

pub(crate) fn verify_stopped_for_setup(user_root: &Path) -> Result<(), AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    upgrade::past_races(|| transition::verify_stopped(&root))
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

pub(crate) fn run(args: &[String]) -> ExitCode {
    if args.is_empty() || args == ["--help"] {
        print!("{}{HELP}{}", crate::usage_tools::USAGE, reminder::USAGE);
        return ExitCode::SUCCESS;
    }
    match args[0].as_str() {
        "remind" => return reminder::remind(&args[1..]),
        "continue" => return reminder::go_on(&args[1..]),
        "hook" => return crate::usage_tools::run_hook(&args[1..]),
        "set" => return emit_action_result(&crate::usage_tools::run_set(&args[1..])),
        "status" => return emit_action_result(&run_status(&args[1..])),
        _ => {}
    }
    let result = parse_and_run(args);
    let mut result = match result {
        Ok(data) if data["settings_off"].is_array() => {
            preview_with_settings_off(data, crate::human_output::language())
        }
        Ok(data) => response(
            "success",
            0,
            "hive.usage-monitor-complete",
            "usage monitor command completed",
            Some(data),
        ),
        Err(e) => failed(&e, None),
    };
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

/// A preview that `enable` would refuse: it names the settings to turn on first (OV170-382).
fn preview_with_settings_off(
    data: Value,
    language: crate::user_setup::InterfaceLanguage,
) -> ActionResult {
    let ko = language == crate::user_setup::InterfaceLanguage::Ko;
    let names = data["settings_off"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|key| {
            let name = match (key == preferences::MONITOR, ko) {
                (true, true) => "사용량 모니터",
                (true, false) => "Usage monitor",
                (false, true) => "백그라운드 측정",
                (false, false) => "Background measurement",
            };
            format!("{name}({key})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let message = if ko {
        format!(
            "지금은 백그라운드 측정을 켤 수 없습니다. 먼저 설정에서 꺼진 항목을 켜 주세요: {names}"
        )
    } else {
        format!("Background measurement cannot be turned on yet. First turn on in setup: {names}")
    };
    let mut result = response(
        "success",
        0,
        "hive.usage-monitor-settings-off",
        &message,
        Some(data),
    );
    result.next_action = Some("hive setup --scope user --section usage".to_owned());
    result
}

fn parse_and_run(args: &[String]) -> Result<Value, AdapterError> {
    let action = args.first().map_or("", String::as_str);
    if !matches!(action, "preview" | "enable" | "disable" | "run") {
        return Err(AdapterError::Input(HELP.into()));
    }
    let mut confirm = None;
    let root = monitor_root(&args[1..], &mut confirm)?;
    if (action == "enable") != confirm.is_some() {
        return Err(error("monitor confirmation does not match action"));
    }
    root.read_required(Path::new(".hive/config/user-setup.yml"), 65536)?;
    match action {
        "preview" => upgrade::when_free(|| {
            // Halfway through a replacement the saved choice is not the user's.
            let _control = root
                .requested_path()
                .join(BASE)
                .join("control.lock")
                .is_file()
                .then(|| existing_lock(&root, "control.lock"))
                .transpose()?;
            let mut view = preview(root.requested_path())?;
            let off = preferences::switched_off(&root)?;
            if !off.is_empty() {
                // `enable` refuses these settings, so there is nothing to approve yet.
                if let Some(fields) = view.as_object_mut() {
                    fields.remove("preview_digest");
                }
                view["settings_off"] = json!(off);
            }
            Ok(view)
        }),
        "enable" => upgrade::when_free(|| enable(&root, confirm.as_deref().unwrap_or_default())),
        "disable" => upgrade::when_free(|| disable(&root)),
        "run" => controller(&root),
        _ => unreachable!(),
    }
}

/// The user root the options name, and the `--confirm` value if there is one.
fn monitor_root(
    args: &[String],
    confirm: &mut Option<String>,
) -> Result<PinnedTarget, AdapterError> {
    let mut root = None;
    let mut output = false;
    let mut index = 0;
    while index < args.len() {
        let option = args[index].as_str();
        let value = args
            .get(index + 1)
            .ok_or_else(|| AdapterError::Input("missing monitor option value".into()))?;
        match option {
            "--user-root" if root.is_none() => root = Some(PathBuf::from(value)),
            "--confirm" if confirm.is_none() => *confirm = Some(value.clone()),
            "--output" if !output && value == "json" => output = true,
            _ => {
                return Err(AdapterError::Input(
                    "unknown or duplicate monitor option".into(),
                ))
            }
        }
        index += 2;
    }
    let root_path = match root {
        Some(path) => path,
        None => crate::user_install::resolve_user_root_path().map_err(AdapterError::Input)?,
    };
    crate::user_install::reject_dot_hive_user_root(&root_path).map_err(AdapterError::Input)?;
    PinnedTarget::open_usage(&root_path)
}

/// `hive usage monitor status`: each tool's reading and floors, and the background measurement.
/// Damaged background records fail the command but never hide the tools' part.
fn run_status(args: &[String]) -> ActionResult {
    let refresh = args.iter().any(|argument| argument == "--refresh");
    let rest = args
        .iter()
        .filter(|argument| *argument != "--refresh")
        .cloned()
        .collect::<Vec<_>>();
    let mut confirm = None;
    let root = match monitor_root(&rest, &mut confirm) {
        Ok(root) if confirm.is_none() => root,
        Ok(_) => return failed(&error("monitor confirmation does not match action"), None),
        Err(failure) => return failed(&failure, None),
    };
    let tools = crate::usage_tools::report(root.requested_path(), refresh);
    if tools["configured"] != true {
        let mut result = response(
            "success",
            0,
            "hive.usage-monitor-not-configured",
            if crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko {
                "전역 Hive 설정이 없어 사용량을 확인할 도구가 없음"
            } else {
                "no global Hive setup, so there is no tool whose usage Hive checks"
            },
            Some(json!({ "usage_tools": tools })),
        );
        result.next_action = Some("hive setup --scope user --section usage".to_owned());
        return result;
    }
    match monitor_status(&root) {
        Ok(mut data) => {
            data["usage_tools"] = tools;
            response(
                "success",
                0,
                "hive.usage-monitor-complete",
                "usage monitor command completed",
                Some(data),
            )
        }
        Err(failure) => failed(&failure, Some(json!({ "usage_tools": tools }))),
    }
}

/// The reason in the user's language; a translated one keeps its English text in the data.
fn failed(failure: &AdapterError, data: Option<Value>) -> ActionResult {
    failed_in(failure, data, crate::human_output::language())
}

fn failed_in(
    failure: &AdapterError,
    mut data: Option<Value>,
    language: crate::user_setup::InterfaceLanguage,
) -> ActionResult {
    let shown = refusal::in_language(failure.message(), language);
    if shown != failure.message() {
        data.get_or_insert_with(|| json!({}))["diagnostic"] =
            json!({"message_en":failure.message()});
    }
    response(
        failure.status(),
        failure.exit_code(),
        "hive.usage-monitor-failed",
        &shown,
        data,
    )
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
        "last_query_source":state.last_query_source,"last_primary_error":state.primary_query_error,"last_query_error":state.last_query_error,"consecutive_query_failures":state.consecutive_query_failures,
        "supported_on_this_os":require_supported_os().is_ok(),"monitoring_verified": require_supported_os().is_ok() && selection.as_ref().is_ok_and(|value| *value == Some(true)) && alive && heartbeat_fresh
            && observed && state.last_query_error.is_none(),
        "upgrade":load::<Value>(root, upgrade::JOURNAL)?,
        "saved_selection_verified":selection.is_ok(),
        "verified_saved_selection":selection.as_ref().ok().copied().flatten(),
        "selection_error":selection.as_ref().err().map(AdapterError::message),
        "disable":load::<Value>(root, transition::JOURNAL)?,
        "usage_windows":codex_usage_windows(root),
        "wrap_up_reminder":reminder::status_report(root.requested_path()),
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
            crate::usage_control::host_window_summary(&config.usage_monitor, "codex")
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

/// A monitor stopped by a setup and another command's refresh in the way (OV170-345).
#[cfg(test)]
pub(crate) use upgrade::tests::{monitor_is_on, paused_root, resume_through_a_cut_in};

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
    let root = PinnedTarget::open_usage(root)?;
    upgrade::past_races(|| enable(&root, approval))
}
fn preview_bound(
    pinned: &PinnedTarget,
    binding: &activation::Binding,
) -> Result<Value, AdapterError> {
    let mut config = configuration(pinned.requested_path())?;
    let autostart = os::autostart();
    let available = require_supported_os().is_ok() && autostart.available;
    config.enabled = available;
    let changed = if available {
        vec![json!(CONFIG), json!(STATE), json!(config.executable)]
    } else {
        vec![]
    };
    let mut data = json!({"configuration":config,"adapter_digest":platform::adapter_digest(),
        "poll_seconds":POLL_SECONDS,"sample_timeout_seconds":5,"retry_seconds":2,"unresponsive_seconds":BLIND_SECONDS,
        "changed_paths":changed,"scheduled_task_operation":if available {"register-current-user-login"} else {"none-autostart-unavailable"},
        "autostart":{"kind":autostart.kind.name(),"available":available,"reason":autostart.reason,"reason_ko":autostart.reason_ko()},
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
/// The operating systems that have a monitor adapter. Whether this computer can also keep
/// the monitor running (a login session with a service manager) is `os::autostart`.
fn require_supported_os() -> Result<(), AdapterError> {
    if cfg!(any(windows, target_os = "macos", target_os = "linux")) {
        Ok(())
    } else {
        Err(AdapterError::Unsupported(
            "the usage monitor supports Windows, macOS and Linux only".into(),
        ))
    }
}

/// Refuse a new registration, with the reason, where nothing can keep the monitor running.
fn require_autostart() -> Result<(), AdapterError> {
    require_supported_os()?;
    match os::autostart().reason {
        None => Ok(()),
        Some(reason) => Err(AdapterError::Unsupported(format!(
            "{}{reason}",
            refusal::ENABLE_UNAVAILABLE
        ))),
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
    // Only an explicit enable starts a new observation period. A controller crash
    // or upgrade must retain its prior gap and must not gain sixty extra seconds.
    state.observation_count = 0;
    state.observation_watch_started_at = None;
    state.watch_started_uptime_ms = None;
    state.last_success_uptime_ms = None;
    state.observation_outage_noticed_at = None;
    state.heartbeat = 0;
    state.heartbeat_uptime_ms = None;
}

fn usage_policy_disabled(root: &PinnedTarget) -> Result<bool, AdapterError> {
    Ok(!preferences::enabled(root)?)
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
    let result = controller_run(root);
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
    failures: u32,
    failure: &AdapterError,
) -> Result<bool, AdapterError> {
    if usage_policy_disabled(root)?
        || !load::<Configuration>(root, CONFIG)?.is_some_and(|config| config.enabled)
    {
        return Ok(false);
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

/// The monitor's line at a session start. A monitor that an update left off is started again in
/// the background instead of being reported (OV170-349).
pub(crate) fn session_start_line(user_root: &Path, korean: bool) -> Option<String> {
    if interrupted::restart_at_session_start(user_root) {
        return None;
    }
    stopped_monitor_line(user_root, korean)
}

/// One session-start line when the monitor is enabled but not running (#484, OV170-230).
///
/// Read-only and fast: no PowerShell call. The heartbeat is written every second while the
/// controller loop runs, so a heartbeat older than two minutes means no monitor is measuring.
/// A monitor started in the last two minutes without an error is still starting and is not
/// reported.
fn stopped_monitor_line(user_root: &Path, korean: bool) -> Option<String> {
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
    Some(session_lines::unmeasured_session_line(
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
    Some(session_lines::monitor_down_session_line(
        since,
        error,
        &os::Kind::current().restart_command(task),
        korean,
    ))
}

/// The two startup checks (desktop inspection, then this process's identity), each retried
/// by `retry_startup`. `None` when the monitor was disabled while they were retried.
fn startup_checks(
    root: &PinnedTarget,
    config: &Configuration,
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
        |failures, failure| startup_failure(root, failures, failure),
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
        |failures, failure| startup_failure(root, failures, failure),
        thread::sleep,
    )?
    else {
        return Ok(None);
    };
    startup_recovered(root, inspect_failures.saturating_add(identity_failures));
    Ok(Some((initial, identity)))
}

/// Look for the bot token once at the start, so `status` names a missing one before a notice is
/// lost. On its own thread: a slow login shell never delays the heartbeat.
fn check_discord_token(user_root: &Path) {
    let wanted = crate::usage_tools::load_config(user_root)
        .is_some_and(|config| config.usage_monitor.discord.enabled);
    if wanted {
        thread::spawn(|| {
            let _ = crate::discord::token::look_and_note();
        });
    }
}

fn controller_run(root: &PinnedTarget) -> Result<Value, AdapterError> {
    if usage_policy_disabled(root)? {
        return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
    }
    require_supported_os()?;
    let _lease = lock(root, "controller.lock")?;
    let config: Configuration =
        load(root, CONFIG)?.ok_or_else(|| error("monitor has not been enabled"))?;
    if !config.enabled
        || config.schema_version != 1
        || !os::process::same_executable(
            &config.executable,
            &std::env::current_exe().map_err(|_| error("unknown executable"))?,
        )
        || config.executable_digest != configuration(root.requested_path())?.executable_digest
    {
        return Err(error("monitor executable or configuration changed"));
    }
    let Some((initial, identity)) = startup_checks(root, &config)? else {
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
    // launchd and systemd read no shell profile, where the bot token usually stands (OV170-418).
    crate::discord::token::act_as_background_monitor();
    check_discord_token(root.requested_path());
    // Claude Code and Antigravity: the last values they handed over (OV170-251).
    let _stored = stored::watch(root.requested_path());
    // The first reading of this process only re-baselines (OV170-053 follow-up).
    let mut rebaseline = true;
    loop {
        if usage_policy_disabled(root)? {
            return Ok(json!({"stopped":true,"reason":"usage-policy-disabled"}));
        }
        if load::<Configuration>(root, CONFIG)?.is_some_and(|current| !current.enabled) {
            return Ok(json!({"stopped":true}));
        }
        if let Ok(value) = controller_loop(root, active, &mut rebaseline) {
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

fn record_sample(
    root: &PinnedTarget,
    measured: SampleResult,
    elapsed: u64,
    rebaseline: bool,
) -> (bool, bool) {
    // Its store and any Discord notice run on their own thread, never delaying the heartbeat.
    let reading = measured.snapshots.as_ref().ok().and_then(|snapshots| {
        crate::usage_tools::reading::from_core_snapshots("codex", "codex-app-server", snapshots)
    });
    let result = with_state(root, |state| {
        state.query_elapsed_ms = Some(elapsed);
        Ok(state.record_query_after_start(measured, now(), rebaseline))
    })
    .unwrap_or((false, false));
    if let Some(reading) = reading {
        let user_root = root.requested_path().to_path_buf();
        thread::spawn(move || {
            crate::usage_tools::record_reading_and_notify(&user_root, &reading);
        });
    }
    result
}

type SampleWorker = (Instant, Receiver<SampleResult>);

#[allow(clippy::too_many_lines)]
fn controller_loop(
    root: &PinnedTarget,
    mut active: bool,
    rebaseline: &mut bool,
) -> Result<Value, AdapterError> {
    let sensor = sensor_worker();
    let started = Instant::now();
    let gap = with_state(root, |state| {
        Ok(state.observation_gap_monotonic(active, now(), sensor::uptime_ms()))
    })?;
    let mut cadence = state::Cadence::with_gap(gap);
    let mut sample: Option<SampleWorker> = None;
    let mut independent = false;
    let mut inspect: Option<Receiver<Result<Value, ()>>> = None;
    let mut next_inspect = started;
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
                    record_sample(root, measured, elapsed, *rebaseline);
                if success {
                    *rebaseline = false;
                }
                independent = needs_independent;
                cadence.complete(tick.duration_since(started), success);
                sample = None;
            }
        }
        if active && cadence.blind(tick.duration_since(started)) {
            with_state(root, |state| {
                state.observation_warning(now());
                Ok(())
            })?;
        }
        if last_publish.elapsed() >= Duration::from_secs(1) {
            let _ = with_state(root, |s| {
                s.heartbeat = now();
                s.heartbeat_uptime_ms = sensor::uptime_ms();
                s.app_alive = active;
                s.note_token_lookup(crate::discord::token::latest(), now());
                let _ = s.observation_gap_monotonic(active, now(), sensor::uptime_ms());
                Ok(())
            });
            last_publish = tick;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod lock_tests;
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
            korean.contains(&os::Kind::current().restart_command(task)),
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
        let mut prefs = serde_json::to_value(
            hive_core::preferences::UsageMonitorPolicy::from_legacy(true, true, true),
        )
        .unwrap();
        prefs["threshold_remaining_percent"] = json!(20);
        json!({"schema_version":2,"interface_language":"en","wiki":{"language":"en"},
            "profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},
            "selected_hosts":["codex"],"skills":{"mode":"all"},"usage_monitor":prefs})
    }

    #[test]
    fn explicit_master_disable_prevents_monitor_start_or_registration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(".hive/config/user-setup.yml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut config = opted_in_user_policy();
        let root = PinnedTarget::open_usage(directory.path()).unwrap();
        for (master, midway) in [(false, true), (true, false)] {
            config["usage_monitor"]["monitor_enabled"] = json!(master);
            config["usage_monitor"]["midway"]["enabled"] = json!(midway);
            std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
            assert!(usage_policy_disabled(&root).unwrap());
            assert_eq!(
                controller(&root).unwrap()["reason"],
                "usage-policy-disabled"
            );
            assert!(enable(&root, "unconfirmed").is_err());
            assert!(!directory.path().join(".hive/runtime").exists());
        }
        config["usage_monitor"]["midway"]["enabled"] = json!(true);
        std::fs::write(&path, serde_yaml::to_string(&config).unwrap()).unwrap();
        assert!(!usage_policy_disabled(&root).unwrap());
        std::fs::write(&path, "broken: policy").unwrap();
        assert!(usage_policy_disabled(&root).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(usage_policy_disabled(&root).is_err());
    }
    #[test]
    fn explicit_reenable_does_not_reuse_a_disabled_observation_gap() {
        let mut state = MonitorState::new();
        state.last_success = Some(100);
        state.observation_count = 3;
        state.watch_started_uptime_ms = Some(90_000);
        state.last_success_uptime_ms = Some(100_000);
        state.observation_warning(101);
        let event = state.event.clone();
        prepare_activation(&mut state);
        assert_eq!(state.observation_count, 0);
        assert_eq!(state.last_success, Some(100));
        assert_eq!(state.event, event);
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

    /// OV170-232: found on a GitHub Linux runner, where the systemd user session has umask 002.
    #[cfg(unix)]
    #[test]
    fn records_keep_the_mode_a_later_activation_accepts_whatever_the_umask() {
        use std::os::unix::fs::PermissionsExt;
        let temporary = tempfile::tempdir().unwrap();
        let root = PinnedTarget::open_usage(temporary.path()).unwrap();
        let expected = crate::user_install::setup_file_mode(Path::new(STATE)).unwrap();
        for path in [CONFIG, STATE, STARTUP, transition::JOURNAL] {
            write(&root, path, &json!({"first":true})).unwrap();
            let file = temporary.path().join(path);
            // What a process with umask 002, or a stricter one, would have left.
            for left in [0o664, 0o600] {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(left)).unwrap();
                write(&root, path, &json!({"left":left})).unwrap();
                let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
                assert_eq!(mode, expected, "{path} after {left:o}");
            }
        }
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
        for removed in ["automatic_control_available", "session_interrupt"] {
            assert!(view.get(removed).is_none(), "{removed}");
        }
        // Whether this computer can keep a monitor running; the backends' own tests cover
        // each answer with a stand-in service manager.
        let autostart = os::autostart();
        assert_eq!(view["configuration"]["enabled"], autostart.available);
        assert_eq!(view["supports_current_os"], autostart.available);
        assert_eq!(view["autostart"]["kind"], os::Kind::current().name());
        assert_eq!(view["autostart"]["reason"], json!(autostart.reason));
        assert_eq!(
            view["scheduled_task_operation"],
            if autostart.available {
                "register-current-user-login"
            } else {
                "none-autostart-unavailable"
            }
        );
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
    /// OV170-359: `hive usage monitor enable` names its refusal in the stored language.
    #[test]
    fn a_refused_command_speaks_the_stored_language() {
        use crate::user_setup::InterfaceLanguage;
        let english = format!("{}{}", refusal::ENABLE_UNAVAILABLE, os::systemd::NO_SESSION);
        let failure = AdapterError::Unsupported(english.clone());
        let korean = failed_in(&failure, None, InterfaceLanguage::Ko);
        assert!(korean.message.contains("systemd 사용자 세션 없음"));
        assert_eq!(korean.exit_code, failure.exit_code());
        assert_eq!(korean.data.unwrap()["diagnostic"]["message_en"], english);
        let plain = failed_in(&failure, None, InterfaceLanguage::En);
        assert_eq!(plain.message, english);
        assert!(plain.data.is_none());
    }

    #[test]
    fn unsupported_and_malformed_commands_are_refused() {
        for args in [
            vec!["enable"],
            vec!["enable", "--confirm", "x", "--confirm-session-interruption"],
            vec!["run", "--confirm", "x"],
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
}
