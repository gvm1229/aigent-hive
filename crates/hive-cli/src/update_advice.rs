//! The next step after an update that could not finish (upgrade contract U8, OV170-090).
//!
//! `hive update` alone is never the answer to a failed `hive update`: the same command meets the
//! same cause. Every step here first names what ends the cause (another command, or the one
//! thing to correct) and only then the command that finishes the update. It stays on one line,
//! because the updating program shows no text with control characters
//! (`update_help::displayable`).

use crate::update_bridge::user_root_option;
use crate::user_install::{backup::skipped, setup_lock};
use crate::user_setup::{self, SkipKind};
use crate::ActionResult;
use std::path::Path;

/// Longest cause quoted in a step; the whole text is in `data.diagnostic`.
const REASON_LIMIT: usize = 300;
const HOST_FAILURE: &str = "no selected host could be updated; ";
const HOST_REASON: &str = " host activation failed after user setup validation: ";

/// How far the new program came before it failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stage {
    /// The backup before any change could not be made.
    Backup,
    /// Reading the saved state, before anything was applied.
    Start,
    /// Continuing an operation that an earlier run left unfinished.
    Resume,
    /// Applying the saved settings.
    Apply,
}

/// Finishes an update without a question. The person already approved this update.
fn finish_command(root: &Path) -> String {
    format!(
        "hive update {} --non-interactive --confirm",
        user_root_option(root)
    )
}

/// How an AI agent continues a setup that waits for answers.
pub(crate) fn agent_setup_commands(root: &Path) -> [String; 2] {
    let root = user_root_option(root);
    [
        format!("hive setup --scope user {root} --show --summary --output json"),
        format!("hive setup --scope user {root} --answers <patch-file> --input-channel agent --dry-run --output json"),
    ]
}

/// The setup questions, for an AI agent and for a person.
pub(crate) fn answer_questions(root: &Path, korean: bool) -> String {
    let [show, answer] = agent_setup_commands(root);
    let terminal = format!("hive setup --scope user {}", user_root_option(root));
    if korean {
        format!("설정 질문에 답하기. AI 에이전트는 `{show}`, 이어서 `{answer}`, 사람은 터미널에서 `{terminal}`")
    } else {
        format!("answer the setup questions: an AI agent runs `{show}`, then `{answer}`; a person runs `{terminal}` in a terminal")
    }
}

/// The cause as one short printable line.
fn printable(reason: &str) -> String {
    let line = reason
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let line = line.trim_end_matches('.');
    if line.chars().count() <= REASON_LIMIT {
        return line.to_owned();
    }
    let short: String = line.chars().take(REASON_LIMIT).collect();
    format!("{short}…")
}

fn cause(result: &ActionResult) -> Option<&str> {
    result.data.as_ref()?["diagnostic"]["original_message"]
        .as_str()
        .filter(|reason| !reason.trim().is_empty())
}

/// The step that follows from the cause alone; reads no state.
fn from_cause(root: &Path, reason: &str, korean: bool) -> String {
    let finish = finish_command(root);
    if let Some(holder) = setup_lock::busy_holder(reason) {
        return if korean {
            let holder = holder.replace("process", "프로세스");
            format!("다른 Hive 명령{holder}이 끝날 때까지 기다린 뒤 `{finish}` 실행")
        } else {
            format!("wait until the other Hive command{holder} ends, then run `{finish}`")
        };
    }
    if let Some((host, reason)) = reason
        .strip_prefix(HOST_FAILURE)
        .and_then(|rest| rest.split_once(HOST_REASON))
    {
        let step = match (user_setup::skip_kind(reason), korean) {
            (SkipKind::Locked, true) => Some(format!("{host} 앱을 닫은 뒤")),
            (SkipKind::Locked, false) => Some(format!("close {host}")),
            (SkipKind::Missing, true) => Some(format!("{host} 앱을 설치한 뒤")),
            (SkipKind::Missing, false) => Some(format!("install {host}")),
            (SkipKind::Unresponsive, true) => {
                Some(format!("{host} 앱을 한 번 열어 정상 동작을 확인한 뒤"))
            }
            (SkipKind::Unresponsive, false) => {
                Some(format!("open {host} once and check that it works"))
            }
            (SkipKind::Other, _) => None,
        };
        if let Some(step) = step {
            return if korean {
                format!("{step} `{finish}` 실행")
            } else {
                format!("{step}, then run `{finish}`")
            };
        }
    }
    if let Some(path) = skipped::denied_path(reason) {
        // Hive never changes the permissions of a file (OV170-394).
        return if korean {
            format!("사용자 폴더의 {path}에 이 계정의 읽기·쓰기 권한을 주기(그 파일이 든 폴더 포함). Hive는 권한을 바꾸지 않음. 그다음 `{finish}` 실행")
        } else {
            format!("give this account permission to read and write {path} in the user folder, and the folder it is in; Hive does not change permissions. Then run `{finish}`")
        };
    }
    let reason = printable(reason);
    if korean {
        format!("먼저 이 원인을 해결: {reason}. 그다음 `{finish}` 실행")
    } else {
        format!("first fix this cause: {reason}. Then run `{finish}`")
    }
}

/// Whether the saved settings are there, and why they do not read.
fn saved_settings(root: &Path) -> Result<Option<user_setup::UserSetupConfig>, String> {
    // A user root that does not open is the failure's own cause, not a damaged settings file.
    let Ok(root) = crate::user_install::open_user_root_for_setup(root) else {
        return Ok(None);
    };
    let bytes = crate::user_install::read_user_setup_file(
        &root,
        Path::new(user_setup::USER_SETUP_RELATIVE),
        user_setup::MAX_USER_SETUP_BYTES,
    )?;
    bytes
        .as_deref()
        .map(user_setup::parse_and_validate_installed_config)
        .transpose()
        .map_err(|error| error.message().to_owned())
}

/// The next step of a failure in the new program, which may read the saved state.
pub(crate) fn after_failure(
    root: &Path,
    stage: Stage,
    result: &ActionResult,
    korean: bool,
) -> String {
    let finish = finish_command(root);
    let reason = cause(result);
    if let Some(reason) = reason.filter(|reason| setup_lock::is_busy(reason)) {
        return from_cause(root, reason, korean);
    }
    // Restoring a backup would meet the same missing permission.
    if let Some(reason) = reason.filter(|reason| skipped::denied_path(reason).is_some()) {
        return from_cause(root, reason, korean);
    }
    let option = user_root_option(root);
    let saved = match saved_settings(root) {
        Ok(saved) => saved,
        Err(unreadable) if skipped::denied_path(&unreadable).is_some() => {
            return from_cause(root, &unreadable, korean);
        }
        Err(unreadable) => {
            let file = user_setup::USER_SETUP_RELATIVE;
            let unreadable = printable(&unreadable);
            let list = format!("hive storage backup list {option} --output json");
            let restore = format!(
                "hive storage backup restore --id <backup> --path {file} {option} --output json"
            );
            return if korean {
                format!("설정 파일 {file} 고치기({unreadable}). 문제가 된 곳을 바로잡거나 `{list}`에서 이번 갱신보다 먼저 만든 백업을 골라 `{restore}`로 되돌리기. 그다음 `{finish}` 실행")
            } else {
                format!("repair the settings file {file} ({unreadable}): correct the named place, or pick a backup made before this update from `{list}` and put it back with `{restore}`. Then run `{finish}`")
            };
        }
    };
    if matches!(result.status, "needs-input" | "pending") {
        // With saved settings nothing has to be answered: an update without a terminal applies
        // them and leaves the questions for the next setup.
        return if saved.is_some() {
            finish
        } else {
            answer_questions(root, korean)
        };
    }
    let Some(reason) = reason else {
        return without_result(root, korean);
    };
    if stage == Stage::Backup
        && saved.is_some_and(|saved| saved.backup.mode == Some(user_setup::BackupMode::Custom))
    {
        let reason = printable(reason);
        let default =
            format!("hive setup --scope user --backup-dir default {option} --output json");
        return if korean {
            format!("고른 백업 폴더를 다시 쓸 수 있게 하기({reason}). 그 폴더를 더는 쓸 수 없으면 `{default}`로 기본 폴더 선택. 그다음 `{finish}` 실행")
        } else {
            format!("make the chosen backup folder usable again ({reason}); if it is gone for good, choose the default folder with `{default}`. Then run `{finish}`")
        };
    }
    // Continuing the recorded operation would meet the same changed state every time. Clearing it
    // keeps a copy, and the update then applies the settings as they are now.
    if stage == Stage::Resume && result.status == "conflict" {
        let clear = format!("hive setup --progress clear --scope user {option} --output json");
        return if korean {
            format!("`{clear}`로 이어 갈 수 없는 이전 작업 기록을 사본으로 남기고 정리(설정 파일은 그대로). 그다음 `{finish}` 실행")
        } else {
            format!("run `{clear}`; it keeps a copy of the earlier operation that cannot continue and clears it (the settings file stays as it is). Then run `{finish}`")
        };
    }
    from_cause(root, reason, korean)
}

/// The next step where the new program gave none: this (older) program reads no saved state after
/// the handoff (U1), so it goes by the result alone.
pub(crate) fn after_handoff(root: &Path, result: &ActionResult, korean: bool) -> String {
    if result.code == "hive.update-cleanup-pending" {
        let finish = finish_command(root);
        return if korean {
            format!("새 버전은 지금 바로 사용 가능. 옛 실행 파일은 실행 중인 다른 Hive 프로그램을 모두 닫은 뒤 `{finish}`로 정리")
        } else {
            format!("the new version is ready to use; to remove the old program file, close every other running Hive program, then run `{finish}`")
        };
    }
    cause(result).map_or_else(
        || without_result(root, korean),
        |reason| from_cause(root, reason, korean),
    )
}

/// The new program was installed but did not say how its part ended. Its first ordinary command
/// finishes what is left (`upgrade::first_run`) and then shows the settings.
fn without_result(root: &Path, korean: bool) -> String {
    let option = user_root_option(root);
    let show = format!("hive setup --scope user {option} --show --output json");
    let resume =
        format!("hive setup --scope user {option} --resume --non-interactive --output json");
    if korean {
        format!("`{show}` 실행. 새 버전이 남은 마무리를 끝내고 설정을 보여 줌. 결과의 `data.pending_state`가 `confirmed`이면 이어서 `{resume}` 실행")
    } else {
        format!("run `{show}`; the new version finishes what is left and shows the settings. If `data.pending_state` is `confirmed`, also run `{resume}`")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn failed(status: &'static str, code: &'static str, reason: Option<&str>) -> ActionResult {
        ActionResult {
            schema_version: 1,
            action: crate::user_install::HANDOFF_ACTION,
            status,
            exit_code: 2,
            code,
            message: "failed".into(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: reason.map(|reason| json!({"diagnostic":{"original_message":reason}})),
        }
    }

    fn save(root: &Path, text: &str) {
        let file = root.join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn saved(root: &Path, backup: &serde_json::Value) {
        let mut answers = user_setup::default_answers();
        answers["backup"] = backup.clone();
        save(root, &answers.to_string());
    }

    /// U8: one printable line that is not the bare update and starts with what ends the cause.
    fn assert_no_loop(root: &Path, next: &str) {
        assert_ne!(next, crate::update_bridge::resume_command(root));
        assert_eq!(crate::update_help::displayable(next), Some(next));
        assert!(
            !next
                .trim_start_matches('`')
                .starts_with(&finish_command(root)),
            "{next}"
        );
    }

    #[test]
    fn a_cause_names_what_ends_it_before_the_update() {
        let root = crate::test_tempdir();
        saved(root.path(), &json!({"mode":"default"}));
        let host = |reason: &str| format!("{HOST_FAILURE}codex{HOST_REASON}{reason}");
        for (reason, ko, en) in [
            (
                host(user_setup::HOST_FOLDER_LOCKED),
                "codex 앱을 닫은 뒤",
                "close codex",
            ),
            (
                host("codex executable is unavailable; user installation was not changed"),
                "codex 앱을 설치한 뒤",
                "install codex",
            ),
            (
                host("plugin list exited 9\nsecond line."),
                "먼저 이 원인을 해결",
                "plugin list exited 9 second line. Then run",
            ),
        ] {
            let result = failed(
                "verification-failed",
                "hive.user-setup-verification-failed",
                Some(&reason),
            );
            for (korean, expected) in [(true, ko), (false, en)] {
                for next in [
                    after_failure(root.path(), Stage::Apply, &result, korean),
                    after_handoff(root.path(), &result, korean),
                ] {
                    assert!(next.contains(expected), "{next}");
                    assert!(next.contains(&finish_command(root.path())), "{next}");
                    assert_no_loop(root.path(), &next);
                }
            }
        }
    }

    #[test]
    fn a_running_hive_command_is_waited_for() {
        let root = crate::test_tempdir();
        let reason = format!("{} (hive update, process 41)", setup_lock::BUSY);
        let result = failed("conflict", "hive.user-setup-conflict", Some(&reason));
        for (korean, expected) in [
            (true, "(hive update, 프로세스 41)이 끝날 때까지 기다린 뒤"),
            (
                false,
                "wait until the other Hive command (hive update, process 41) ends",
            ),
        ] {
            let next = after_failure(root.path(), Stage::Start, &result, korean);
            assert!(next.contains(expected), "{next}");
            assert_no_loop(root.path(), &next);
        }
    }

    /// OV170-394: a missing permission is named as such. Restoring a backup would meet it again,
    /// and a file that is only in use is another cause.
    #[test]
    fn a_missing_permission_is_named_with_its_file() {
        let root = crate::test_tempdir();
        let code = if cfg!(windows) { 5 } else { 13 };
        let reason = |path: &str, code: u32| {
            format!("cannot open user installation path {path}: denied (os error {code}); the backup failed, so nothing was changed")
        };
        let path = ".hive/config/user-setup.yml";
        for (korean, expected) in [
            (true, "읽기·쓰기 권한"),
            (false, "permission to read and write"),
        ] {
            let result = failed(
                "conflict",
                "hive.user-setup-conflict",
                Some(&reason(path, code)),
            );
            for next in [
                after_failure(root.path(), Stage::Backup, &result, korean),
                after_handoff(root.path(), &result, korean),
            ] {
                assert!(next.contains(expected) && next.contains(path), "{next}");
                assert!(!next.contains("backup restore"), "{next}");
                assert_no_loop(root.path(), &next);
            }
            let busy = failed(
                "conflict",
                "hive.user-setup-conflict",
                Some(&reason(path, 32)),
            );
            let next = after_failure(root.path(), Stage::Backup, &busy, korean);
            assert!(!next.contains(expected), "{next}");
        }
    }

    #[test]
    fn each_saved_state_gets_the_command_that_repairs_it() {
        let root = crate::test_tempdir();
        let input = failed("needs-input", "hive.update-input-pending", None);
        let conflict = failed(
            "conflict",
            "hive.user-setup-conflict",
            Some("settings changed outside the interrupted operation"),
        );
        for korean in [true, false] {
            // No settings yet: only answers end that.
            let next = after_failure(root.path(), Stage::Apply, &input, korean);
            assert!(next.contains("--input-channel agent"), "{next}");
            assert!(!next.contains("hive update"), "{next}");
        }
        saved(
            root.path(),
            &json!({"mode":"custom","location":root.path().join("gone")}),
        );
        for korean in [true, false] {
            // Saved settings: the update that needs no terminal, unlike the one that asked.
            assert_eq!(
                after_failure(root.path(), Stage::Apply, &input, korean),
                finish_command(root.path())
            );
            let next = after_failure(root.path(), Stage::Resume, &conflict, korean);
            assert!(next.contains("hive setup --progress clear"), "{next}");
            assert_no_loop(root.path(), &next);
            let next = after_failure(root.path(), Stage::Backup, &conflict, korean);
            assert!(next.contains("--backup-dir default"), "{next}");
            assert_no_loop(root.path(), &next);
            // The other stages keep the recorded operation and the chosen folder.
            let next = after_failure(root.path(), Stage::Apply, &conflict, korean);
            assert!(
                !next.contains("clear") && !next.contains("--backup-dir"),
                "{next}"
            );
        }
        save(root.path(), "{{{ not yaml");
        for korean in [true, false] {
            let next = after_failure(root.path(), Stage::Start, &conflict, korean);
            assert!(next.contains("hive storage backup restore"), "{next}");
            assert_no_loop(root.path(), &next);
        }
    }

    #[test]
    fn without_a_result_the_new_program_is_asked_first() {
        let root = crate::test_tempdir();
        let silent = failed("error", "hive.update-failed", None);
        let cleanup = failed("pending", "hive.update-cleanup-pending", None);
        for (korean, close) in [
            (true, "모두 닫은 뒤"),
            (false, "close every other running Hive"),
        ] {
            let next = after_handoff(root.path(), &silent, korean);
            assert!(next.contains("--show --output json"), "{next}");
            assert_no_loop(root.path(), &next);
            let next = after_handoff(root.path(), &cleanup, korean);
            assert!(next.contains(close), "{next}");
            assert_no_loop(root.path(), &next);
        }
    }
}
