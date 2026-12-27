//! A confirmed removal retains its exact inventory outside all deletion targets.
use super::super::{
    backup, deactivation, emit_action_result, failure, file_permissions, inspect_setup_write_claim,
    lock_user_setup, parse_uninstall, portable, prune_empty_owned_ancestors, read_optional_regular,
    recover_user_setup_file, remove_hive_guidance_marker, remove_owned_empty_dir,
    remove_regular_if_exists, replace_user_setup_file, user_edits, valid_sha256, validate_relative,
    write_atomic, InstallError, UserUninstallArguments, UNINSTALL_FILES, UNINSTALL_TREES,
};
use super::{digest, in_use, preview, remaining, repair, tree, verify, Preview, MONITOR_VOLATILE};
use crate::usage::{CommandRunner, SystemCommandRunner};
use crate::ActionResult;
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Deserialize, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Phase {
    Approved,
    MonitorStopped,
    HostsRemoved,
    SettingsReverted,
    FilesRemoved,
    Complete,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema_version: u8,
    operation_id: String,
    product_version: String,
    preview_digest: String,
    plan: Preview,
    phase: Phase,
    changed_paths: Vec<String>,
    language: crate::user_setup::InterfaceLanguage,
    last_error: Option<String>,
    /// Outcome of the host-settings revert: owners reverted and owners left with a reason.
    #[serde(default)]
    host_settings: Option<serde_json::Value>,
}

fn path(id: &str) -> Result<PathBuf, InstallError> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(InstallError::Input("invalid removal operation ID".into()));
    }
    Ok(Path::new(".hive/history/lifecycle").join(format!("uninstall-{id}.json")))
}

fn validate(target: &UserUninstallArguments, receipt: &Receipt) -> Result<(), InstallError> {
    path(&receipt.operation_id)?;
    if receipt.schema_version != 1
        || receipt.product_version != env!("CARGO_PKG_VERSION")
        || receipt.plan.root != target.user_root
        || receipt.preview_digest != digest(&receipt.plan)?
        || receipt.plan.entries.len() > 16_384
    {
        return Err(InstallError::Conflict(
            "removal receipt no longer matches its approved root and inventory".into(),
        ));
    }
    for (name, entry) in &receipt.plan.entries {
        let relative = Path::new(name);
        validate_relative(relative)?;
        let allowed = UNINSTALL_TREES
            .iter()
            .any(|base| relative.starts_with(base))
            || UNINSTALL_FILES
                .iter()
                .any(|file| name == file && name != ".hive/config/projects.yml")
            || crate::user_setup::valid_user_projection_path(relative)
            || relative.strip_prefix(".gemini/config").is_ok_and(|skill| {
                crate::user_setup::valid_user_projection_path(Path::new(&format!(
                    ".agents/{}",
                    portable(skill)
                )))
            })
            || (entry.kind == "marker"
                && matches!(
                    name.as_str(),
                    ".codex/AGENTS.md"
                        | ".codex/AGENTS.override.md"
                        | ".claude/CLAUDE.md"
                        | ".gemini/GEMINI.md"
                ));
        if !allowed
            || !matches!(
                entry.kind.as_str(),
                "file" | "directory" | "marker" | "preserved"
            )
            || (entry.digest.is_none()
                && entry.kind != "directory"
                && !matches!(
                    name.as_str(),
                    ".hive/runtime/usage-monitor/state.json"
                        | ".hive/runtime/usage-monitor/startup.json"
                ))
            || entry
                .digest
                .as_ref()
                .is_some_and(|digest| !valid_sha256(digest))
            || entry
                .after_digest
                .as_ref()
                .is_some_and(|digest| !valid_sha256(digest))
        {
            return Err(InstallError::Conflict(format!(
                "removal receipt contains an unowned path or invalid fingerprint: {name}"
            )));
        }
    }
    Ok(())
}

fn save(target: &UserUninstallArguments, receipt: &Receipt) -> Result<(), InstallError> {
    validate(target, receipt)?;
    let path = path(&receipt.operation_id)?;
    let bytes = serde_json::to_vec(receipt).map_err(|e| InstallError::Internal(e.to_string()))?;
    if bytes.len() as u64 > LIMIT {
        return Err(InstallError::Conflict(
            "removal receipt exceeds its size limit".into(),
        ));
    }
    let previous = read_optional_regular(&target.root_cap, &path, LIMIT)?;
    replace_user_setup_file(&target.root_cap, &path, previous.as_deref(), Some(&bytes))
        .map_err(InstallError::Conflict)
}

fn read(target: &UserUninstallArguments, id: &str) -> Result<Receipt, InstallError> {
    let relative = path(id)?;
    // The existing CAS claim contains the complete pending replacement. Validate its
    // scope before allowing the same file writer to finish an interrupted publication.
    if let Some(claim) = inspect_setup_write_claim(&target.root_cap, &relative, LIMIT)
        .map_err(InstallError::Conflict)?
    {
        let candidate = claim
            .staged
            .as_ref()
            .or(claim.before.as_ref())
            .ok_or_else(|| InstallError::Conflict("removal receipt claim is empty".into()))?;
        let receipt: Receipt = serde_json::from_slice(candidate)
            .map_err(|_| InstallError::Conflict("invalid retained removal receipt".into()))?;
        validate(target, &receipt)?;
        if receipt.operation_id != id {
            return Err(InstallError::Conflict("removal receipt ID differs".into()));
        }
        recover_user_setup_file(
            &target.root_cap,
            &relative,
            &claim
                .before
                .as_deref()
                .map_or_else(|| "absent".into(), sha256_digest),
            &claim
                .staged
                .as_deref()
                .map_or_else(|| "absent".into(), sha256_digest),
            claim.before_mode,
        )
        .map_err(InstallError::Conflict)?;
    }
    let bytes = read_optional_regular(&target.root_cap, &relative, LIMIT)?
        .ok_or_else(|| InstallError::Conflict("approved removal receipt is missing".into()))?;
    let receipt: Receipt = serde_json::from_slice(&bytes)
        .map_err(|_| InstallError::Conflict("invalid removal receipt".into()))?;
    validate(target, &receipt)?;
    if receipt.operation_id != id {
        return Err(InstallError::Conflict("removal receipt ID differs".into()));
    }
    Ok(receipt)
}

pub(super) fn start(
    target: &UserUninstallArguments,
    mut plan: Preview,
    ko: bool,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let _lease = lock_user_setup(&target.root_cap).map_err(InstallError::Conflict)?;
    let executable = env::current_exe().map_err(|e| InstallError::Internal(e.to_string()))?;
    verify(target, &executable, &plan, runner)?;
    // Before any app is asked to drop its plugin copy, and before anything else changes.
    for host in user_edits::HOSTS {
        user_edits::saved::save_added(&target.root_cap, host)?;
    }
    let app_files = std::mem::take(&mut plan.app_files);
    if !plan.repairs.is_empty() {
        // The approved list named these repairs. A run that stops here removed nothing, and the
        // next one starts from the repaired files.
        let done = repair::apply(target, &plan.repairs, runner)?;
        let hosts = done.iter().map(|repair| repair.host).collect::<Vec<_>>();
        plan = preview(target, &executable, &hosts, runner)?;
        if !plan.repairs.is_empty() {
            return Err(InstallError::Conflict(
                "a damaged install record could not be repaired; nothing was removed".into(),
            ));
        }
        plan.repairs = done;
    }
    plan.app_files = app_files;
    let mut random = [0; 32];
    getrandom::fill(&mut random)
        .map_err(|_| InstallError::Internal("cannot identify removal".into()))?;
    let id = sha256_digest(&random)[7..].to_owned();
    let mut receipt = Receipt {
        schema_version: 1,
        operation_id: id,
        product_version: env!("CARGO_PKG_VERSION").into(),
        preview_digest: digest(&plan)?,
        plan,
        phase: Phase::Approved,
        changed_paths: Vec::new(),
        language: if ko {
            crate::user_setup::InterfaceLanguage::Ko
        } else {
            crate::user_setup::InterfaceLanguage::En
        },
        last_error: None,
        host_settings: None,
    };
    let affected = receipt
        .plan
        .entries
        .iter()
        .filter(|(_, entry)| matches!(entry.kind.as_str(), "file" | "marker"))
        .map(|(name, _)| PathBuf::from(name))
        .collect::<Vec<_>>();
    if let Some(saved) = backup::create(&target.root_cap, "uninstall", affected)? {
        receipt.changed_paths.push(portable(&saved));
    }
    save(target, &receipt)?;
    interrupt("approved");
    finish(target, &mut receipt, runner)
}

pub(super) fn resume(
    target: &UserUninstallArguments,
    id: &str,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let _lease = lock_user_setup(&target.root_cap).map_err(InstallError::Conflict)?;
    let mut receipt = read(target, id)?;
    finish(target, &mut receipt, runner)
}

/// How a removal ended, as status, result code, exit code and message. `deferred`: everything is
/// gone except the program that runs this command. Windows cannot delete a running program, so a
/// copy of it does that right after this command ends. Like the old program image of an update,
/// that is a success with a step `after-process-exit` (OV170-360).
fn outcome(
    ko: bool,
    complete: bool,
    deferred: bool,
) -> (&'static str, &'static str, u8, &'static str) {
    if complete {
        let message = if ko {
            "Hive 제거 확인 완료. 저장된 설정과 지식·프로젝트 자료 보존."
        } else {
            "Hive removal verified. Saved settings, knowledge, and project files preserved."
        };
        ("success", "hive.user-uninstall-complete", 0, message)
    } else if deferred {
        let message = if ko {
            "앱 등록과 Hive 파일을 모두 제거했습니다. 마지막으로 남은 Hive 프로그램 파일은 실행 중에는 지울 수 없어, 이 명령이 끝난 뒤 자동으로 지워집니다(보통 몇 초). 따로 할 일은 없습니다. 지우지 못하면 다음 Hive 명령이 알려 줍니다. 저장된 설정과 지식·프로젝트 자료 보존."
        } else {
            "Hive's app registrations and files are removed. The Hive program file cannot be deleted while it runs, so it is deleted automatically after this command ends, usually within seconds. There is nothing to do. If that fails, the next Hive command says so. Saved settings, knowledge, and project files preserved."
        };
        (
            "success",
            "hive.user-uninstall-complete-pending-program",
            0,
            message,
        )
    } else {
        let message = if ko {
            "아직 제거하지 못한 항목이 있습니다. 저장된 작업으로 이어서 진행할 수 있습니다."
        } else {
            "Removal is incomplete. Resume the saved operation to finish remaining steps."
        };
        ("pending", "hive.user-uninstall-pending", 2, message)
    }
}

/// What is left, once the files of Hive are gone.
fn leftovers(target: &UserUninstallArguments, receipt: &Receipt, ko: bool) -> serde_json::Value {
    if receipt.phase < Phase::FilesRemoved {
        return json!([]);
    }
    let program = (receipt.plan.core["owner"] == "unverified")
        .then(|| env::current_exe().ok())
        .flatten()
        .map(|path| path.to_string_lossy().into_owned());
    json!(remaining::list(&target.user_root, program.as_deref(), ko))
}

fn finish(
    target: &UserUninstallArguments,
    receipt: &mut Receipt,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let mut result = apply(target, receipt, runner);
    receipt.last_error = result.as_ref().err().map(|e| e.message().to_owned());
    save(target, receipt)?;
    let mut deferred = false;
    if result.is_ok()
        && receipt.phase == Phase::FilesRemoved
        && cfg!(windows)
        && receipt.plan.core["owner"] != "unverified"
    {
        match spawn_helper(target, receipt) {
            Ok(started) => deferred = started,
            Err(error) => {
                receipt.last_error = Some(error.message().into());
                save(target, receipt)?;
                result = Err(error);
            }
        }
    }
    let complete = receipt.phase == Phase::Complete && result.is_ok();
    let ko = receipt.language == crate::user_setup::InterfaceLanguage::Ko;
    let (status, code, exit_code, message) = outcome(ko, complete, deferred);
    let held = result
        .as_ref()
        .err()
        .map_or_else(Vec::new, |error| in_use::held_by(target, error));
    let mut output = match result {
        Ok(()) => ActionResult {
            schema_version: 1,
            action: "UninstallHiveUser",
            status,
            exit_code,
            code,
            message: message.into(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: None,
        },
        Err(_) if !held.is_empty() => in_use::stopped(&held, ko),
        Err(error) => failure("UninstallHiveUser", &error),
    };
    output.changed_paths.clone_from(&receipt.changed_paths);
    let helper = helper_path(&receipt.operation_id)?;
    let helper_exists =
        read_optional_regular(&target.root_cap, &helper, 128 * 1024 * 1024)?.is_some();
    let command = (!complete)
        .then(|| resume_command(&target.user_root, &receipt.operation_id, helper_exists))
        .transpose()?;
    // A deferred step ends by itself; the command stays in `resume_command` for a later check.
    if !deferred {
        output.next_action = match &command {
            Some(command) if !held.is_empty() => Some(in_use::close_first(command, ko)),
            _ => command.clone(),
        };
    }
    let settings_step = if receipt.phase < Phase::SettingsReverted {
        "unverified"
    } else if receipt.host_settings.as_ref().is_some_and(|outcome| {
        outcome["left"]
            .as_array()
            .is_some_and(|left| !left.is_empty())
    }) {
        "left"
    } else {
        "reverted"
    };
    output.data = Some(
        json!({"operation_id":receipt.operation_id,"phase":receipt.phase,
        "completion_verified":complete,"preserved":receipt.plan.preserved,"receipt":portable(&path(&receipt.operation_id)?),
        "core":receipt.plan.core,"resume_command":command,"user_root":target.user_root,
        "helper":helper_exists.then_some(helper),"interface_language":receipt.language,
        "steps":{"monitor":if receipt.phase>=Phase::MonitorStopped {"stopped"}else{"unverified"},
            "host_activation":if receipt.phase>=Phase::HostsRemoved {"removed"}else{"unverified"},
            "host_settings":settings_step,
            "files":if receipt.phase>=Phase::FilesRemoved {"removed"}else{"incomplete"},"core":if complete {"removed"}else if deferred {"after-process-exit"}else{"unverified"}},
        "remaining":leftovers(target,receipt,ko),
        "preserved_stop_receipts":[".hive/runtime/usage-monitor/config.json",".hive/runtime/usage-monitor/disable.json"],
        "retained_helper_purpose":helper_exists.then_some("verified result inspection and recovery; outside removal scope"),
        "host_settings":receipt.host_settings,
        "diagnostic":receipt.last_error}),
    );
    if let Some(data) = output.data.as_mut().filter(|_| !held.is_empty()) {
        data["files_in_use"] = json!(held);
    }
    repair::attach(&receipt.plan.repairs, ko, &mut output);
    user_edits::saved::name_kept(&target.user_root, ko, true, &mut output);
    Ok(output)
}

/// The command that goes on with a removal, through its retained program when there is one.
fn resume_command(user_root: &Path, id: &str, helper: bool) -> Result<String, InstallError> {
    let program = if helper {
        format!(
            "{}{}",
            if cfg!(windows) { "& " } else { "" },
            quote(&user_root.join(helper_path(id)?))
        )
    } else {
        "hive".into()
    };
    Ok(format!(
        "{program} uninstall --user-root {} --resume {id}",
        quote(user_root)
    ))
}

/// The deferred step needs at most 30 seconds for the program to end, and then its deletion.
const DEFERRED_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// The receipt of the last removal, and whether its deferred step may still run.
fn newest_receipt(user_root: &Path) -> Option<(bool, PathBuf)> {
    let (modified, file) = std::fs::read_dir(user_root.join(".hive/history/lifecycle"))
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("uninstall-")?.strip_suffix(".json"))
                .is_some_and(|id| path(id).is_ok())
        })
        .filter_map(|entry| Some((entry.metadata().ok()?, entry.path())))
        .filter(|(metadata, _)| metadata.is_file() && metadata.len() <= LIMIT)
        .filter_map(|(metadata, path)| Some((metadata.modified().ok()?, path)))
        .max()?;
    let running = modified
        .elapsed()
        .map_or(true, |elapsed| elapsed < DEFERRED_LIMIT);
    Some((running, file))
}

/// Names a program file that the step after a removal could not delete. The removal's receipt is
/// the marker. A program that was installed again since is no leftover.
pub(crate) fn unfinished_notice(user_root: &Path, ko: bool) -> Option<String> {
    if user_root.join(".hive/install").exists() {
        return None;
    }
    let (running, file) = newest_receipt(user_root)?;
    let receipt: Receipt = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    if receipt.phase != Phase::FilesRemoved || receipt.plan.core["owner"] == "unverified" {
        return None;
    }
    let reason = receipt
        .last_error
        .as_deref()
        .and_then(crate::update_help::displayable);
    if reason.is_none() && running {
        return None;
    }
    let program = receipt.plan.core["executable"].as_str()?;
    let bytes = std::fs::read(program).ok()?;
    if receipt.plan.core["executable_digest"] != sha256_digest(&bytes) {
        return None;
    }
    let id = &receipt.operation_id;
    let helper = user_root.join(helper_path(id).ok()?).is_file();
    let command = resume_command(user_root, id, helper).ok()?;
    let program = program.strip_prefix(r"\\?\").unwrap_or(program);
    Some(if ko {
        let reason =
            reason.map_or_else(String::new, |reason| format!(" 원인(영문 원문): {reason}."));
        format!("Aigent Hive: 지난 제거에서 Hive 프로그램 파일을 지우지 못했습니다: {program}.{reason} Hive를 쓰는 앱을 닫고 다음 명령으로 끝낼 수 있습니다: {command}")
    } else {
        let reason = reason.map_or_else(String::new, |reason| format!(" Cause: {reason}."));
        format!("Aigent Hive: the last removal could not delete the Hive program file: {program}.{reason} Close apps that use Hive and finish with this command: {command}")
    })
}

fn quote(path: &Path) -> String {
    let value = path.to_string_lossy();
    format!(
        "'{}'",
        if cfg!(windows) {
            value.replace('\'', "''")
        } else {
            value.replace('\'', "'\"'\"'")
        }
    )
}

fn apply(
    target: &UserUninstallArguments,
    receipt: &mut Receipt,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    if receipt.phase == Phase::Complete {
        return Ok(());
    }
    validate(target, receipt)?;
    if receipt.plan.core["owner"] != "unverified" {
        let executable =
            Path::new(receipt.plan.core["executable"].as_str().ok_or_else(|| {
                InstallError::Conflict("approved program path is missing".into())
            })?);
        if !executable.is_absolute() {
            return Err(InstallError::Conflict(
                "approved program path is not absolute".into(),
            ));
        }
        match std::fs::symlink_metadata(executable) {
            Ok(_) => {
                if crate::update_activation::uninstall_owner_preview(executable)
                    .map_err(InstallError::Conflict)?
                    != receipt.plan.core
                {
                    return Err(InstallError::Conflict(
                        "program changed after removal approval; no further removal was started"
                            .into(),
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(InstallError::Conflict(format!(
                    "cannot verify approved program: {error}"
                )))
            }
        }
    }
    let choice: crate::usage_monitor::SavedMonitorChoice =
        serde_json::from_value(receipt.plan.monitor.clone())
            .map_err(|_| InstallError::Conflict("invalid approved monitor selection".into()))?;
    let stopped = crate::usage_monitor::quiesce_for_uninstall(
        &target.user_root,
        &choice,
        &receipt.operation_id,
    )
    .map_err(|e| InstallError::Verification(e.message().into()))?;
    if receipt.phase == Phase::Approved {
        receipt.phase = Phase::MonitorStopped;
        save(target, receipt)?;
        interrupt("monitor-stopped");
    }
    if receipt.phase == Phase::MonitorStopped {
        receipt.changed_paths.extend(deactivation::apply_using(
            &target.user_root,
            &receipt.plan.native,
            runner,
        )?);
        receipt.phase = Phase::HostsRemoved;
        save(target, receipt)?;
        interrupt("hosts-removed");
    }
    if receipt.phase == Phase::HostsRemoved {
        // OV170-043: settings entries Hive added to host files go with Hive. A setting the
        // user edited afterwards is left and reported; it never stops the removal.
        let owners =
            crate::user_setup::host_settings_ledger::previewed_owners(&receipt.plan.host_settings);
        receipt.host_settings = Some(
            crate::user_setup::host_settings_ledger::revert_for_uninstall(
                &target.user_root,
                &owners,
            ),
        );
        receipt.phase = Phase::SettingsReverted;
        save(target, receipt)?;
        interrupt("settings-reverted");
    }
    if receipt.phase == Phase::SettingsReverted {
        remove_files(target, &receipt.plan, &mut receipt.changed_paths)?;
        interrupt("files-removed-before-checkpoint");
        receipt.phase = Phase::FilesRemoved;
        save(target, receipt)?;
    }
    stopped
        .verify_root(&target.user_root)
        .map_err(|e| InstallError::Conflict(e.message().into()))?;
    deactivation::verify_removed(&receipt.plan.native, runner)?;
    // Program removal follows only verified monitor shutdown and host deactivation.
    let removed = crate::update_activation::remove_owned_core(&receipt.plan.core)
        .map_err(InstallError::Verification)?;
    if removed {
        remove_monitor_payload(target, &receipt.plan, &mut receipt.changed_paths)?;
        receipt.phase = Phase::Complete;
        save(target, receipt)?;
    }
    Ok(())
}

fn interrupt(point: &str) {
    #[cfg(debug_assertions)]
    if std::env::var("HIVE_TEST_UNINSTALL_EXIT_AFTER").as_deref() == Ok(point) {
        std::process::exit(90);
    }
    #[cfg(not(debug_assertions))]
    let _ = point;
}

fn remove_monitor_payload(
    target: &UserUninstallArguments,
    plan: &Preview,
    changed: &mut Vec<String>,
) -> Result<(), InstallError> {
    // Keep the disabled selection, its stop proof and the control locks. They prevent an old
    // setup consent from becoming a new activation; the monitor executable, observations and
    // state lock go.
    for (name, entry) in plan
        .entries
        .iter()
        .filter(|(name, _)| name.starts_with(".hive/runtime/usage-monitor/"))
    {
        let path = Path::new(name);
        if entry.kind == "directory" || entry.kind == "preserved" {
            continue;
        }
        let Some(bytes) = read_optional_regular(&target.root_cap, path, 128 * 1024 * 1024)? else {
            continue;
        };
        if entry
            .digest
            .as_ref()
            .is_some_and(|expected| *expected != sha256_digest(&bytes))
        {
            return Err(InstallError::Conflict(format!(
                "monitor payload changed after removal approval: {name}"
            )));
        }
        let permissions = file_permissions(&target.root_cap, path)?;
        remove_regular_if_exists(&target.root_cap, path, Some(&bytes), Some(permissions))?;
        changed.push(name.clone());
    }
    // Observations are outside the confirmed inventory because the monitor may rewrite them;
    // remove whatever is left by name. A file the monitor is still rewriting is only residue.
    for name in MONITOR_VOLATILE {
        let path = Path::new(name);
        for _ in 0..3 {
            let Ok(Some(bytes)) = read_optional_regular(&target.root_cap, path, 128 * 1024 * 1024)
            else {
                break;
            };
            let Ok(permissions) = file_permissions(&target.root_cap, path) else {
                break;
            };
            if remove_regular_if_exists(&target.root_cap, path, Some(&bytes), Some(permissions))
                .is_ok()
            {
                changed.push(name.to_owned());
                break;
            }
        }
    }
    // The state lock is removed only after the monitor stopped. It must still be an empty
    // regular file; a lock that is held again or carries bytes stays as residue.
    let path = Path::new(MONITOR_STATE_LOCK);
    if let Ok(Some(bytes)) = read_optional_regular(&target.root_cap, path, 0) {
        if let Ok(permissions) = file_permissions(&target.root_cap, path) {
            if remove_regular_if_exists(&target.root_cap, path, Some(&bytes), Some(permissions))
                .is_ok()
            {
                changed.push(MONITOR_STATE_LOCK.to_owned());
            }
        }
    }
    changed.sort();
    changed.dedup();
    Ok(())
}

const MONITOR_STATE_LOCK: &str = ".hive/runtime/usage-monitor/state.lock";

fn helper_path(id: &str) -> Result<PathBuf, InstallError> {
    path(id)?;
    Ok(Path::new(".hive/maintenance/uninstall")
        .join(id)
        .join("hive.exe"))
}

/// Starts the program copy that deletes this running program. `false`: this is that copy.
fn spawn_helper(target: &UserUninstallArguments, receipt: &Receipt) -> Result<bool, InstallError> {
    let source = env::current_exe().map_err(|e| InstallError::Internal(e.to_string()))?;
    let source = source
        .canonicalize()
        .map_err(|e| InstallError::Internal(e.to_string()))?;
    let original = PathBuf::from(
        receipt.plan.core["executable"]
            .as_str()
            .ok_or_else(|| InstallError::Conflict("approved executable is missing".into()))?,
    );
    // A helper never recursively launches another helper after a partial npm removal.
    if source != original {
        return Ok(false);
    }
    let source_bytes = std::fs::read(&source).map_err(|e| InstallError::Internal(e.to_string()))?;
    if receipt.plan.core["executable_digest"] != sha256_digest(&source_bytes) {
        return Err(InstallError::Conflict(
            "program changed before removal handoff".into(),
        ));
    }
    let relative = helper_path(&receipt.operation_id)?;
    let previous = read_optional_regular(&target.root_cap, &relative, 128 * 1024 * 1024)?;
    if previous
        .as_deref()
        .is_some_and(|bytes| bytes != source_bytes)
    {
        return Err(InstallError::Conflict(
            "removal helper changed; preserved".into(),
        ));
    }
    if previous.is_none() {
        write_atomic(&target.root_cap, &relative, &source_bytes, true, None, None)?;
    }
    let mut command = std::process::Command::new(target.user_root.join(relative));
    command
        .args(["__complete-user-uninstall", "--user-root"])
        .arg(&target.user_root)
        .args(["--operation", &receipt.operation_id])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.spawn().map_err(|_| {
        InstallError::Verification(
            "removal helper could not start; saved removal remains pending".into(),
        )
    })?;
    Ok(true)
}

pub(in crate::user_install) fn complete_helper(arguments: &[String]) -> ExitCode {
    let result = (|| {
        if arguments.len() != 4
            || arguments[0] != "--user-root"
            || arguments[2] != "--operation"
            || !cfg!(windows)
        {
            return Err(InstallError::Input("invalid removal helper request".into()));
        }
        let target = parse_uninstall(&arguments[..2])?;
        let relative = path(&arguments[3])?;
        let bytes =
            read_optional_regular(&target.root_cap, &relative, LIMIT)?.ok_or_else(|| {
                InstallError::Conflict("removal helper has no approved receipt".into())
            })?;
        let mut receipt: Receipt = serde_json::from_slice(&bytes)
            .map_err(|_| InstallError::Conflict("invalid removal helper receipt".into()))?;
        validate(&target, &receipt)?;
        if receipt.operation_id != arguments[3] {
            return Err(InstallError::Conflict(
                "removal helper operation differs".into(),
            ));
        }
        let own = env::current_exe()
            .and_then(|p| p.canonicalize())
            .map_err(|e| InstallError::Internal(e.to_string()))?;
        let expected = target.user_root.join(helper_path(&receipt.operation_id)?);
        if own != expected
            || sha256_digest(
                &std::fs::read(&own).map_err(|e| InstallError::Internal(e.to_string()))?,
            ) != receipt.plan.core["executable_digest"]
        {
            return Err(InstallError::Conflict(
                "removal helper does not match the approved program".into(),
            ));
        }
        let original = Path::new(
            receipt.plan.core["executable"]
                .as_str()
                .ok_or_else(|| InstallError::Conflict("missing program path".into()))?,
        );
        if original.exists() {
            if let Err(message) = crate::update_activation::wait_for_windows_direct_unlock(original)
            {
                if let Ok(_lease) = lock_user_setup(&target.root_cap) {
                    receipt.last_error = Some(message.clone());
                    save(&target, &receipt)?;
                }
                return Err(InstallError::Verification(message));
            }
        }
        resume(&target, &receipt.operation_id, &SystemCommandRunner).inspect_err(|error| {
            // Nobody sees this process, so the receipt has to say why it stopped.
            if let Ok(_lease) = lock_user_setup(&target.root_cap) {
                if let Ok(mut receipt) = read(&target, &receipt.operation_id) {
                    receipt.last_error = Some(error.message().to_owned());
                    let _ = save(&target, &receipt);
                }
            }
        })
    })()
    .unwrap_or_else(|error| failure("UninstallHiveUser", &error));
    emit_action_result(&result)
}

fn remove_files(
    target: &UserUninstallArguments,
    plan: &Preview,
    changed: &mut Vec<String>,
) -> Result<(), InstallError> {
    let mut current = BTreeMap::new();
    for base in UNINSTALL_TREES {
        tree(
            &target.root_cap,
            Path::new(base),
            &mut current,
            &BTreeSet::new(),
        )?;
    }
    for name in current.keys() {
        if !plan.entries.contains_key(name)
            && !name.starts_with(".hive/runtime/usage-monitor")
            && name != ".hive/runtime"
        {
            return Err(InstallError::Conflict(format!(
                "new file or directory appeared after removal approval; preserved: {name}"
            )));
        }
    }
    for (name, entry) in &plan.entries {
        let path = Path::new(name);
        // Existing stop locks and their receipt stay valid while the controller is held.
        // They contain no user knowledge and cannot reactivate a retired monitor.
        if path.starts_with(".hive/runtime/usage-monitor") || entry.kind == "directory" {
            continue;
        }
        let Some(bytes) = read_optional_regular(&target.root_cap, path, 128 * 1024 * 1024)? else {
            continue;
        };
        let current = sha256_digest(&bytes);
        if entry.kind == "marker" && entry.after_digest.as_ref() == Some(&current) {
            continue;
        }
        if entry.digest.as_ref() != Some(&current)
            || entry.permissions != Some(file_permissions(&target.root_cap, path)?)
        {
            return Err(InstallError::Conflict(format!(
                "file changed after removal approval; preserved: {name}"
            )));
        }
        if entry.kind == "marker" {
            remove_hive_guidance_marker(&target.root_cap, path, changed)?;
        } else {
            remove_regular_if_exists(&target.root_cap, path, Some(&bytes), entry.permissions)?;
            changed.push(name.clone());
        }
    }
    // Not part of the approved inventory; it holds nothing. One in use stays with its folder.
    let _ = target.root_cap.remove_file(crate::run::RUNTIME_LOCK);
    let mut directories = plan
        .entries
        .iter()
        .filter(|(_, entry)| entry.kind == "directory")
        .map(|(path, _)| PathBuf::from(path))
        .collect::<Vec<_>>();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for path in directories {
        if !path.starts_with(".hive/runtime/usage-monitor") {
            remove_owned_empty_dir(&target.root_cap, &path)?;
        }
    }
    prune_empty_owned_ancestors(
        &target.root_cap,
        plan.entries
            .iter()
            .filter(|(name, entry)| {
                entry.kind == "file" && !name.starts_with(".hive/runtime/usage-monitor")
            })
            .map(|(name, _)| Path::new(name)),
    )?;
    changed.sort();
    changed.dedup();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Entry;
    use super::*;
    use crate::user_install::open_user_root;
    use std::fs;

    #[test]
    fn monitor_observations_changing_or_vanishing_do_not_change_the_confirmed_inventory() {
        let root = tempfile::tempdir().unwrap();
        let user_root = root.path().canonicalize().unwrap();
        let monitor = user_root.join(".hive/runtime/usage-monitor");
        fs::create_dir_all(&monitor).unwrap();
        fs::write(monitor.join("program.bin"), b"monitor program").unwrap();
        fs::write(monitor.join("state.json"), b"{\"observed\":1}").unwrap();
        let cap = open_user_root(&user_root).unwrap();
        let inventory = || {
            let mut entries = BTreeMap::new();
            tree(
                &cap,
                Path::new(".hive/runtime"),
                &mut entries,
                &BTreeSet::new(),
            )
            .unwrap();
            serde_json::to_string(&entries).unwrap()
        };
        let before = inventory();
        assert!(before.contains(".hive/runtime/usage-monitor/program.bin"));
        assert!(!before.contains("state.json"));
        fs::write(
            monitor.join("state.json"),
            b"{\"observed\":2,\"longer\":true}",
        )
        .unwrap();
        fs::write(monitor.join("startup.json"), b"{}").unwrap();
        assert_eq!(inventory(), before);
        fs::remove_file(monitor.join("state.json")).unwrap();
        fs::remove_file(monitor.join("startup.json")).unwrap();
        assert_eq!(inventory(), before);
        assert!(super::super::vanished(
            &cap,
            Path::new(".hive/runtime/usage-monitor/state.json")
        ));
        assert!(!super::super::vanished(
            &cap,
            Path::new(".hive/runtime/usage-monitor/program.bin")
        ));
    }

    /// OV170-360: a removal whose last step runs by itself after the command is a success; one
    /// that needs somebody is not.
    #[test]
    fn only_a_removal_that_ends_by_itself_reads_as_success() {
        for ko in [true, false] {
            let (status, code, exit, message) = outcome(ko, false, true);
            assert_eq!(
                (status, code, exit),
                ("success", "hive.user-uninstall-complete-pending-program", 0)
            );
            let result = json!({"action":"UninstallHiveUser","status":status,"code":code,
                "exit_code":exit,"message":message,"changed_paths":[".hive/index/a.db"],"next_action":null,
                "data":{"receipt":"receipt.json","remaining":[{"what":"X","paths":["p"],
                "files":2,"bytes":1,"why":"Y.","goes_away":"Z."}]}});
            let language = if ko {
                crate::user_setup::InterfaceLanguage::Ko
            } else {
                crate::user_setup::InterfaceLanguage::En
            };
            let text = crate::human_output::render(&result, language, "uninstall");
            assert!(!text.contains("처리 실패"), "{text}");
            assert!(text.contains(message.trim_end_matches('.')), "{text}");
            assert!(text.contains("X: p (") && text.contains("Y. Z."), "{text}");
            assert_eq!(outcome(ko, true, false).2, 0);
            assert_eq!(outcome(ko, false, false).0, "pending");
            assert_eq!(outcome(ko, false, false).2, 2);
        }
    }

    /// The deferred step failed or never ended: the next command names the program and the way on.
    #[test]
    fn a_failed_deferred_step_is_named_until_it_ends_or_hive_is_installed_again() {
        let root = tempfile::tempdir().unwrap();
        let user_root = root.path().canonicalize().unwrap();
        let target = UserUninstallArguments {
            root_cap: open_user_root(&user_root).unwrap(),
            user_root,
        };
        let program = target.user_root.join("hive-program");
        fs::write(&program, b"program").unwrap();
        let absent = target.user_root.join("none");
        let mut plan = preview(&target, &absent, &[], &SystemCommandRunner).unwrap();
        plan.core = json!({"owner":"direct","executable":program,
            "executable_digest":sha256_digest(b"program")});
        let mut receipt = Receipt {
            schema_version: 1,
            operation_id: "b".repeat(64),
            product_version: env!("CARGO_PKG_VERSION").into(),
            preview_digest: digest(&plan).unwrap(),
            plan,
            phase: Phase::FilesRemoved,
            changed_paths: Vec::new(),
            language: crate::user_setup::InterfaceLanguage::Ko,
            last_error: None,
            host_settings: None,
        };
        let notice = |ko| crate::update_help::next_run_notice(&target.user_root, ko);
        assert_eq!(notice(true), None);
        save(&target, &receipt).unwrap();
        assert_eq!(notice(true), None, "the step may still run");
        let file = target.user_root.join(path(&receipt.operation_id).unwrap());
        let old = std::time::SystemTime::now() - DEFERRED_LIMIT * 2;
        let opened = fs::OpenOptions::new().write(true).open(&file).unwrap();
        opened.set_modified(old).unwrap();
        drop(opened);
        assert!(notice(true).unwrap().contains("hive-program"));
        receipt.last_error = Some("program remained locked".into());
        save(&target, &receipt).unwrap();
        for ko in [true, false] {
            let line = notice(ko).unwrap();
            for part in ["hive-program", "program remained locked", "--resume bbbb"] {
                assert!(line.contains(part), "{line}");
            }
        }
        fs::create_dir_all(target.user_root.join(".hive/install")).unwrap();
        assert_eq!(notice(true), None, "installed again");
        fs::remove_dir(target.user_root.join(".hive/install")).unwrap();
        fs::write(&program, b"another program").unwrap();
        assert_eq!(notice(true), None, "another program");
        fs::write(&program, b"program").unwrap();
        receipt.phase = Phase::Complete;
        save(&target, &receipt).unwrap();
        assert_eq!(notice(true), None);
    }

    #[test]
    fn stopped_monitor_state_lock_is_removed_by_name_only_while_empty() {
        let root = tempfile::tempdir().unwrap();
        let user_root = root.path().canonicalize().unwrap();
        let monitor = user_root.join(".hive/runtime/usage-monitor");
        fs::create_dir_all(&monitor).unwrap();
        fs::write(monitor.join("program.bin"), b"monitor program").unwrap();
        fs::write(monitor.join("control.lock"), b"").unwrap();
        fs::write(monitor.join("state.lock"), b"").unwrap();
        let target = UserUninstallArguments {
            root_cap: open_user_root(&user_root).unwrap(),
            user_root,
        };
        let plan = preview(
            &target,
            &target.user_root.join("no-program"),
            &[],
            &SystemCommandRunner,
        )
        .unwrap();
        let mut changed = Vec::new();
        remove_monitor_payload(&target, &plan, &mut changed).unwrap();
        assert!(!monitor.join("program.bin").exists());
        assert!(!monitor.join("state.lock").exists());
        assert!(monitor.join("control.lock").exists());
        assert!(changed.contains(&MONITOR_STATE_LOCK.to_owned()));
        // A lock carrying bytes is not a Hive lock file; it stays.
        fs::write(monitor.join("state.lock"), b"foreign").unwrap();
        let mut changed = Vec::new();
        remove_monitor_payload(&target, &plan, &mut changed).unwrap();
        assert_eq!(fs::read(monitor.join("state.lock")).unwrap(), b"foreign");
        assert_eq!(changed, Vec::<String>::new());
    }

    #[test]
    fn resumed_removal_refuses_a_changed_program_before_stopping_or_deleting_files() {
        let root = tempfile::tempdir().unwrap();
        let user_root = root.path().canonicalize().unwrap();
        let target = UserUninstallArguments {
            root_cap: open_user_root(&user_root).unwrap(),
            user_root,
        };
        let derived = target.user_root.join(".hive/index/derived.db");
        fs::create_dir_all(derived.parent().unwrap()).unwrap();
        fs::write(&derived, b"keep until approval is current").unwrap();
        let executable = target.user_root.join("prefix/bin").join(if cfg!(windows) {
            "hive.exe"
        } else {
            "hive"
        });
        let receipt_path = target
            .user_root
            .join("prefix/share/aigent-hive/install-receipt.json");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::create_dir_all(receipt_path.parent().unwrap()).unwrap();
        fs::write(&executable, b"fixture old program bytes").unwrap();
        fs::write(
            &receipt_path,
            serde_json::to_vec(
                &json!({"schema_version":1,"owner":"direct","product":"aigent-hive",
            "version":env!("CARGO_PKG_VERSION"),"package_version":env!("CARGO_PKG_VERSION"),
            "artifact_sha256":sha256_digest(b"fixture old program bytes")}),
            )
            .unwrap(),
        )
        .unwrap();
        let plan = preview(&target, &executable, &[], &SystemCommandRunner).unwrap();
        assert_eq!(plan.core["owner"], "direct");
        let mut receipt = Receipt {
            schema_version: 1,
            operation_id: "a".repeat(64),
            product_version: env!("CARGO_PKG_VERSION").into(),
            preview_digest: digest(&plan).unwrap(),
            plan,
            phase: Phase::Approved,
            changed_paths: Vec::new(),
            language: crate::user_setup::InterfaceLanguage::En,
            last_error: None,
            host_settings: None,
        };
        fs::write(executable, b"new program after approval").unwrap();
        assert!(apply(&target, &mut receipt, &SystemCommandRunner).is_err());
        assert_eq!(
            fs::read(derived).unwrap(),
            b"keep until approval is current"
        );
        assert!(!target.user_root.join(".hive/runtime").exists());
        receipt.plan.core["executable"] = json!("relative-program.exe");
        receipt.preview_digest = digest(&receipt.plan).unwrap();
        assert!(apply(&target, &mut receipt, &SystemCommandRunner).is_err());
        assert!(!target.user_root.join(".hive/runtime").exists());
    }

    #[test]
    fn approved_removal_preserves_knowledge_and_stays_pending_for_unknown_program_owner() {
        let root = tempfile::tempdir().unwrap();
        let user_root = root.path().canonicalize().unwrap();
        for dir in [
            ".hive/index",
            ".hive/knowledge",
            ".hive/config",
            ".hive/backups",
        ] {
            fs::create_dir_all(user_root.join(dir)).unwrap();
        }
        fs::write(user_root.join(".hive/index/derived.db"), b"derived").unwrap();
        fs::write(user_root.join(".hive/knowledge/fact.md"), b"user knowledge").unwrap();
        fs::write(
            user_root.join(".hive/config/projects.yml"),
            b"registered projects",
        )
        .unwrap();
        let target = UserUninstallArguments {
            root_cap: open_user_root(&user_root).unwrap(),
            user_root,
        };
        fs::write(
            target.user_root.join(".hive/backups/keep.txt"),
            b"older backup",
        )
        .unwrap();
        // OV170-335: the lock of the runtime records may appear after the approval.
        let lock = target.user_root.join(crate::run::RUNTIME_LOCK);
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        let plan = preview(
            &target,
            &env::current_exe().unwrap(),
            &[],
            &SystemCommandRunner,
        )
        .unwrap();
        fs::write(&lock, b"").unwrap();
        let result = start(&target, plan, true, &SystemCommandRunner).unwrap();
        assert!(!lock.exists());
        assert_eq!(
            result.exit_code,
            2,
            "{}",
            serde_json::to_string(&result).unwrap()
        );
        assert_eq!(result.code, "hive.user-uninstall-pending");
        assert!(!target.user_root.join(".hive/index/derived.db").exists());
        assert_eq!(
            fs::read(target.user_root.join(".hive/backups/keep.txt")).unwrap(),
            b"older backup"
        );
        let saved = fs::read_dir(target.user_root.join("hive-backups"))
            .unwrap()
            .next()
            .expect("backup outside .hive")
            .unwrap();
        assert_eq!(
            fs::read(saved.path().join("files/.hive/config/projects.yml")).unwrap(),
            b"registered projects"
        );
        assert_eq!(
            fs::read(target.user_root.join(".hive/knowledge/fact.md")).unwrap(),
            b"user knowledge"
        );
        assert_eq!(
            fs::read(target.user_root.join(".hive/config/projects.yml")).unwrap(),
            b"registered projects"
        );
        let data = result.data.unwrap();
        assert_eq!(data["steps"]["files"], "removed");
        assert_eq!(data["steps"]["core"], "unverified");
        assert_eq!(data["completion_verified"], false);
        let id = data["operation_id"].as_str().unwrap();
        let resumed = resume(&target, id, &SystemCommandRunner).unwrap();
        assert_eq!(resumed.exit_code, 2);
        assert_eq!(resumed.data.unwrap()["operation_id"], id);
        let mut receipt = read(&target, id).unwrap();
        receipt.plan.entries.insert(
            "outside.txt".into(),
            Entry {
                kind: "file".into(),
                digest: Some(sha256_digest(b"outside")),
                after_digest: None,
                permissions: None,
            },
        );
        receipt.preview_digest = digest(&receipt.plan).unwrap();
        assert!(validate(&target, &receipt).is_err());
    }
}
