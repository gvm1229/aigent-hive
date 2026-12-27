//! A removal while another program holds a file of Hive's plugin folders open (OV170-422).
//!
//! Windows does not delete such a file. Before the first change the removal is refused as a
//! whole; later it stays pending and goes on with the saved operation. Both say which file is
//! open and what to do.
use super::super::{host_state, pending_host, InstallError, UserUninstallArguments};
use crate::user_setup::InterfaceLanguage;
use crate::ActionResult;
use serde_json::json;

const REFUSED: &str = "hive.user-uninstall-files-in-use";
const SHOWN: usize = 5;

/// The path in an error of this module's file functions, or the whole error.
fn named_in(error: &str) -> String {
    error
        .split_once(" user installation path ")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map_or_else(|| error.to_owned(), |(path, _)| path.replace('\\', "/"))
}

/// The files that stopped a removal with `error`; nothing when that had another reason.
pub(super) fn held_by(target: &UserUninstallArguments, error: &InstallError) -> Vec<String> {
    let mut held = pending_host::undeletable(&target.user_root);
    if held.is_empty() && host_state::file_locked_or_busy(error.message()) {
        held.push(named_in(error.message()));
    }
    held
}

fn names(held: &[String], ko: bool) -> String {
    let shown = held[..held.len().min(SHOWN)].join(", ");
    match (held.len().saturating_sub(SHOWN), ko) {
        (0, _) => shown,
        (more, true) => format!("{shown} 외 {more}개"),
        (more, false) => format!("{shown} and {more} more"),
    }
}

fn result(
    (status, exit_code, code): (&'static str, u8, &'static str),
    message: String,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "UninstallHiveUser",
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

/// Nothing was changed yet.
pub(super) fn refused(target: &UserUninstallArguments, held: &[String]) -> ActionResult {
    let ko = crate::user_setup::load_operational_config(&target.root_cap)
        .ok()
        .flatten()
        .map_or_else(crate::human_output::language, |config| {
            config.interface_language
        })
        == InterfaceLanguage::Ko;
    let names = names(held, ko);
    let mut result = result(
        ("conflict", 3, REFUSED),
        if ko {
            format!("다른 프로그램이 Hive 파일을 열어 두어 제거를 시작하지 않았습니다. 지운 파일은 없습니다. 열려 있는 파일: {names}.")
        } else {
            format!("Another program has Hive files open, so the removal did not start and nothing was deleted. Open files: {names}.")
        },
    );
    result.next_action = Some(
        if ko {
            "그 파일을 연 프로그램(Antigravity 같은 앱이나 편집기)을 닫은 뒤 같은 명령을 다시 실행하세요."
        } else {
            "Close the program that has them open (an app such as Antigravity, or an editor), then run the same command again."
        }
        .to_owned(),
    );
    result.data = Some(json!({"files_in_use": held}));
    result
}

/// The removal had already begun.
pub(super) fn stopped(held: &[String], ko: bool) -> ActionResult {
    let names = names(held, ko);
    result(
        ("pending", 2, "hive.user-uninstall-pending"),
        if ko {
            format!("다른 프로그램이 Hive 파일을 열어 두어 제거를 끝내지 못했습니다. 남은 항목은 그대로 있고, 저장된 작업으로 이어서 진행할 수 있습니다. 열려 있는 파일: {names}.")
        } else {
            format!("Another program has Hive files open, so the removal is incomplete. What is left stays in place, and the saved operation goes on from here. Open files: {names}.")
        },
    )
}

/// The step before the command that goes on with the removal.
pub(super) fn close_first(command: &str, ko: bool) -> String {
    if ko {
        format!("그 파일을 연 프로그램을 닫은 뒤 실행: {command}")
    } else {
        format!("Close the program that has them open, then run: {command}")
    }
}
