//! What a check of the installed hosts proved, host by host (OV170-330).
//!
//! A selected host is `valid`, `invalid` or `unverified`. Only a check that found every selected
//! host valid is a success. A host Hive could not check gives its own result code and exit 5
//! (verification failed), with the reason and the one next step that ends that state. An invalid
//! host keeps the failure it always had. Hosts the user did not select are not part of a check.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;

use cap_std::fs::Dir;
use serde_json::{json, Map, Value};

use super::{
    action_name, aggregate_hosts, claim_recovery, ensure_plugin_is_on, execute, failure,
    has_open_transaction_at, host_arguments, host_program, is_missing_host_executable,
    is_unresponsive_host_probe, open_user_root, pending_host, selected_host, stopped_at_host,
    user_edits, InstallError, UserCommandArguments, UserHost, UserMode, UserOperation,
};
use crate::human_output;
use crate::usage::CommandRunner;
use crate::user_setup::{
    host_failure_reason, skip_kind, InterfaceLanguage, SelectedHost, SkipKind,
};
use crate::ActionResult;

/// Why a host could not be checked. The order is the order of the next steps: a step the user
/// takes in an app comes first, because the `hive update` after it also ends the later states.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Cause {
    FilesLocked,
    ProgramMissing,
    Interrupted,
    RefreshPending,
    NoAnswer,
}

impl Cause {
    const fn label(self) -> &'static str {
        match self {
            Self::FilesLocked => "host-files-locked",
            Self::ProgramMissing => "host-program-missing",
            Self::Interrupted => "interrupted-install",
            Self::RefreshPending => "pending-host-refresh",
            Self::NoAnswer => "host-not-answering",
        }
    }

    const fn sentence(self, korean: bool) -> &'static str {
        match (self, korean) {
            (Self::FilesLocked, true) => "앱이 자기 파일을 사용 중이라 읽지 못함",
            (Self::FilesLocked, false) => "the app holds its own files open",
            (Self::ProgramMissing, true) => "앱의 실행 프로그램을 찾지 못함",
            (Self::ProgramMissing, false) => "its program was not found",
            (Self::Interrupted, true) => "이전 설치나 갱신이 도중에 끊김",
            (Self::Interrupted, false) => "an earlier install or update was cut off halfway",
            (Self::RefreshPending, true) => "지난 갱신에서 건너뛰어 새 Hive 파일이 아직 없음",
            (Self::RefreshPending, false) => {
                "the last update skipped it, so its Hive files are not refreshed yet"
            }
            (Self::NoAnswer, true) => "앱의 프로그램이 상태 확인에 답하지 않음",
            (Self::NoAnswer, false) => "its program did not answer the state check",
        }
    }

    fn next(self, hosts: &str, korean: bool) -> String {
        match (self, korean) {
            (Self::FilesLocked, true) => format!("{hosts} 앱을 닫은 뒤 `hive update` 실행"),
            (Self::FilesLocked, false) => format!("close {hosts}, then run `hive update`"),
            (Self::ProgramMissing, true) => {
                format!("{hosts}를 다시 설치한 뒤 `hive update` 실행")
            }
            (Self::ProgramMissing, false) => format!("reinstall {hosts}, then run `hive update`"),
            (Self::Interrupted, true) => {
                format!("`hive update` 실행. 도중에 끊긴 {hosts} 설치를 이어서 끝냄")
            }
            (Self::Interrupted, false) => {
                format!("run `hive update`; it finishes the {hosts} install that was cut off")
            }
            (Self::RefreshPending, true) => {
                format!("`hive update` 실행. 건너뛴 {hosts}의 Hive 파일을 갱신함")
            }
            (Self::RefreshPending, false) => {
                format!("run `hive update`; it refreshes the skipped {hosts}")
            }
            (Self::NoAnswer, true) => {
                format!("{hosts} 앱을 한 번 열어 정상 동작을 확인한 뒤 `hive update` 실행")
            }
            (Self::NoAnswer, false) => {
                format!("open {hosts} once and check that it works, then run `hive update`")
            }
        }
    }
}

/// A host that could not be checked: why, and the recorded or observed detail.
struct Unverified {
    host: SelectedHost,
    cause: Cause,
    reason: String,
}

/// Whether a killed install or update left this host half done.
fn interrupted(root: &Dir, host: SelectedHost, pending: bool) -> bool {
    let user_host = match host {
        SelectedHost::Codex => UserHost::Codex,
        SelectedHost::Claude => UserHost::Claude,
        SelectedHost::Antigravity => UserHost::Antigravity,
    };
    has_open_transaction_at(root, user_host).unwrap_or(false)
        || claim_recovery::waiting(root, user_host)
        // A skipped host's copy is away on purpose; without its marker the run was killed.
        || (!pending && pending_host::copy_is_away(root, host))
}

/// The cause of a host that was not checked. `None`: it was checked, and it is invalid.
fn cause(
    root: Option<&Dir>,
    host: SelectedHost,
    reason: &str,
    pending: bool,
    program_found: bool,
) -> Option<Cause> {
    let kind = skip_kind(reason);
    if kind == SkipKind::Locked {
        return Some(Cause::FilesLocked);
    }
    if kind == SkipKind::Missing && !program_found {
        return Some(Cause::ProgramMissing);
    }
    // Before a silent host: a marker can still name the silence of an earlier run, while the
    // interrupted install is what the next update has to end.
    if root.is_some_and(|root| interrupted(root, host, pending)) {
        return Some(Cause::Interrupted);
    }
    match kind {
        SkipKind::Unresponsive => Some(Cause::NoAnswer),
        _ => pending.then_some(Cause::RefreshPending),
    }
}

/// `hive install|update --scope user --validate`: checks every requested host, also after one of
/// them failed, and answers with one verdict.
pub(super) fn validate_hosts(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
) -> ActionResult {
    let gone = RefCell::new(Vec::new());
    let mut result = judge(
        operation,
        command,
        |host| {
            let arguments = host_arguments(command, host, UserMode::Validate)?;
            let checked = execute(operation, &arguments, runner)
                .and_then(|checked| ensure_plugin_is_on(&checked).map(|()| checked));
            // A check that could not reach the host keeps its own reason.
            if let Err(error) = &checked {
                let message = error.message();
                if is_missing_host_executable(message) || is_unresponsive_host_probe(message) {
                    return checked;
                }
            }
            let files = user_edits::deleted_files(&arguments.root_cap, &[host]);
            if files.is_empty() {
                return checked;
            }
            gone.borrow_mut().push((host, files));
            Err(InstallError::Verification(
                "Hive files are missing".to_owned(),
            ))
        },
        |host| runner.qualify(host_program(host)).is_ok(),
    );
    name_deleted(&command.user_root, gone.into_inner(), &mut result);
    result
}

/// OV170-450: a check that found deleted Hive files names them and the command that puts them
/// back. It changes nothing.
fn name_deleted(
    user_root: &Path,
    gone: Vec<(UserHost, BTreeSet<String>)>,
    result: &mut ActionResult,
) {
    // A host that could not be checked keeps its own next step.
    if gone.is_empty() || is_unverified(result) {
        return;
    }
    let hosts = gone
        .iter()
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let files = gone
        .into_iter()
        .flat_map(|(_, files)| files)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let korean = !human_output::machine() && human_output::language() == InterfaceLanguage::Ko;
    let named = user_edits::file_list(&files, korean);
    let count = files.len();
    result.message = if korean {
        format!("없는 Hive 파일 {count}개: {named}.")
    } else {
        format!("{count} Hive file(s) are missing: {named}.")
    };
    let command = format!(
        "hive install --scope user --hosts {hosts} --apply{}",
        user_edits::repair::user_root_option(user_root)
    );
    result.next_action = Some(if korean {
        format!("다음 명령을 실행해 없는 Hive 파일을 다시 만드세요: {command}")
    } else {
        format!("run this command to put the missing Hive files back: {command}")
    });
    result.data.get_or_insert_with(|| json!({}))["missing_files"] = json!(files);
}

fn judge(
    operation: UserOperation,
    command: &UserCommandArguments,
    check: impl Fn(UserHost) -> Result<ActionResult, InstallError>,
    program_found: impl Fn(UserHost) -> bool,
) -> ActionResult {
    let action = action_name(operation, UserMode::Validate);
    let skipped = pending_host::pending(&command.user_root);
    let root = open_user_root(&command.user_root).ok();
    let mut states = Map::new();
    let mut valid = Vec::new();
    let mut unverified = Vec::new();
    // The first invalid host, with the hosts found valid before it.
    let mut invalid: Option<(UserHost, InstallError, usize)> = None;
    for host in &command.hosts {
        let selected = selected_host(*host);
        let pending = skipped.iter().find(|(known, _)| *known == selected);
        let (reason, error) = if let Some((_, reason)) = pending {
            (reason.clone(), None)
        } else {
            match check(*host) {
                Ok(result) => {
                    states.insert(host.as_str().into(), json!("valid"));
                    valid.push((*host, result));
                    continue;
                }
                Err(error) => (
                    host_failure_reason(&command.user_root, error.message()),
                    Some(error),
                ),
            }
        };
        let found = pending.is_some() && program_found(*host);
        let cause = cause(root.as_ref(), selected, &reason, pending.is_some(), found);
        if let Some(cause) = cause {
            states.insert(host.as_str().into(), json!("unverified"));
            unverified.push(Unverified {
                host: selected,
                cause,
                reason,
            });
        } else if let Some(error) = error {
            states.insert(host.as_str().into(), json!("invalid"));
            if invalid.is_none() {
                invalid = Some((*host, error, valid.len()));
            }
        }
    }
    let requested = command
        .hosts
        .iter()
        .map(|host| host.as_str())
        .collect::<Vec<_>>();
    let single = requested.len() == 1;
    let mut result = if let Some((host, error, before)) = invalid {
        valid.truncate(before);
        let mut result = if single {
            failure(action, &error)
        } else {
            stopped_at_host(
                operation,
                UserMode::Validate,
                &error,
                &requested,
                valid,
                host,
            )
        };
        record(&mut result, &unverified);
        result
    } else if single && unverified.is_empty() {
        valid.remove(0).1
    } else {
        let mut result = aggregate_hosts(operation, UserMode::Validate, &requested, valid);
        let code = match (operation, single) {
            (UserOperation::Install, true) => "hive.user-install-unverified",
            (UserOperation::Install, false) => "hive.user-install-multi-host-unverified",
            (UserOperation::Update, true) => "hive.user-update-unverified",
            (UserOperation::Update, false) => "hive.user-update-multi-host-unverified",
        };
        settle(&mut result, code, &states, &unverified);
        result
    };
    result.data.get_or_insert_with(|| json!({}))["host_states"] = Value::Object(states);
    result
}

/// `hive setup --scope user --validate`: the setup itself matches, but a selected host that was
/// not checked keeps the whole check from being a success.
pub(crate) fn settle_setup(user_root: &Path, selected: &[SelectedHost], result: &mut ActionResult) {
    let skipped = pending_host::pending(user_root);
    let root = open_user_root(user_root).ok();
    let unverified = crate::user_setup::unverified_hosts(result)
        .into_iter()
        .map(|(host, reason)| {
            let pending = skipped.iter().any(|(known, _)| *known == host);
            let found = pending_host::executable_available(host);
            Unverified {
                host,
                // The setup check already decided that this host was not checked.
                cause: cause(root.as_ref(), host, &reason, pending, found)
                    .unwrap_or(Cause::NoAnswer),
                reason,
            }
        })
        .collect::<Vec<_>>();
    let states = selected
        .iter()
        .map(|host| {
            let unchecked = unverified.iter().any(|entry| entry.host == *host);
            let state = if unchecked { "unverified" } else { "valid" };
            (host.as_str().to_owned(), json!(state))
        })
        .collect::<Map<_, _>>();
    settle(result, "hive.user-setup-unverified", &states, &unverified);
    result.data.get_or_insert_with(|| json!({}))["host_states"] = Value::Object(states);
}

/// Whether a host was left unchecked and none was found invalid.
pub(super) fn is_unverified(result: &ActionResult) -> bool {
    result.code.ends_with("-unverified")
}

/// Names the unchecked hosts in the result's data.
fn record(result: &mut ActionResult, unverified: &[Unverified]) {
    if unverified.is_empty() {
        return;
    }
    let by_host = |value: fn(&Unverified) -> Value| {
        unverified
            .iter()
            .map(|entry| (entry.host.as_str().to_owned(), value(entry)))
            .collect::<Map<_, _>>()
    };
    let data = result.data.get_or_insert_with(|| json!({}));
    data["unverified_hosts"] = json!(unverified
        .iter()
        .map(|entry| entry.host)
        .collect::<Vec<_>>());
    data["unverified_reasons"] = Value::Object(by_host(|entry| json!(entry.reason)));
    data["unverified_causes"] = Value::Object(by_host(|entry| json!(entry.cause.label())));
}

/// Turns a success into the unverified result when a host was not checked.
fn settle(
    result: &mut ActionResult,
    code: &'static str,
    states: &Map<String, Value>,
    unverified: &[Unverified],
) {
    let Some(first) = unverified.iter().map(|entry| entry.cause).min() else {
        return;
    };
    // JSON keeps one language for programs; a person reads the configured one.
    let korean = !human_output::machine() && human_output::language() == InterfaceLanguage::Ko;
    let unchecked = InstallError::Verification(String::new());
    result.status = unchecked.status();
    result.exit_code = unchecked.exit_code();
    result.code = code;
    record(result, unverified);
    result.message = message(states, unverified, korean);
    let hosts = unverified
        .iter()
        .filter(|entry| entry.cause == first)
        .map(|entry| entry.host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    result.next_action = Some(first.next(&hosts, korean));
}

fn message(states: &Map<String, Value>, unverified: &[Unverified], korean: bool) -> String {
    let unchecked = unverified
        .iter()
        .map(|entry| format!("{} ({})", entry.host.as_str(), entry.cause.sentence(korean)))
        .collect::<Vec<_>>()
        .join(", ");
    let valid = states
        .iter()
        .filter(|(_, state)| *state == "valid")
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    match (korean, valid.is_empty()) {
        (true, true) => format!("확인하지 못한 앱: {unchecked}"),
        (true, false) => format!("확인하지 못한 앱: {unchecked}. 정상인 앱: {valid}"),
        (false, true) => format!("could not check {unchecked}"),
        (false, false) => format!("could not check {unchecked}; valid: {valid}"),
    }
}

#[cfg(test)]
mod tests;
