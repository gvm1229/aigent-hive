//! Localize user guidance without translating or discarding technical diagnostics.
use crate::user_install::backup::skipped;
use crate::{
    usage_monitor::refusal,
    user_install::setup_lock,
    user_setup::{self, InterfaceLanguage, SetupError},
    ActionResult,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn selected(value: &Value) -> Option<InterfaceLanguage> {
    match value.as_str()? {
        "ko" => Some(InterfaceLanguage::Ko),
        "en" => Some(InterfaceLanguage::En),
        _ => None,
    }
}

fn stored(path: &Path, relative: &str) -> Option<InterfaceLanguage> {
    let root = crate::user_install::open_user_root_for_setup(path).ok()?;
    let bytes = crate::user_install::read_user_setup_file(
        &root,
        Path::new(relative),
        user_setup::MAX_USER_SETUP_BYTES,
    )
    .ok()??;
    let value: Value = serde_yaml::from_slice(&bytes).ok()?;
    selected(&value["interface_language"])
}

/// The interface language named by an answers file or patch; `None` when it names none.
fn chosen(path: &Path) -> Option<InterfaceLanguage> {
    let bytes = user_setup::read_bounded_regular(path, user_setup::MAX_ANSWERS_BYTES).ok()?;
    let value: Value = serde_yaml::from_slice(&bytes).ok()?;
    selected(&value["interface_language"])
        .or_else(|| selected(&value["answers"]["interface_language"]))
}

pub(in crate::user_setup) fn language_at(root: &Path, target: Option<&Path>) -> InterfaceLanguage {
    if target.is_none_or(|target| hive_core::ensure_consumer_target(target).is_ok()) {
        if let Ok(store) = user_setup::progress_store::ProgressStore::open(root, target) {
            if let Some(language) = store
                .peek_answers()
                .and_then(|answers| selected(&answers["interface_language"]))
            {
                return language;
            }
        }
        if let Some(language) = target.and_then(|target| stored(target, ".hive/setup-answers.yml"))
        {
            return language;
        }
    }
    stored(root, user_setup::USER_SETUP_RELATIVE).unwrap_or(InterfaceLanguage::En)
}

pub(in crate::user_setup) fn language(arguments: &[String]) -> InterfaceLanguage {
    let option = |name| {
        arguments
            .windows(2)
            .find(|pair| pair[0] == name)
            .map(|pair| PathBuf::from(&pair[1]))
    };
    // The language an answers file chooses is the language of its own result, also before the
    // first setup has saved one (OV170-359).
    if option("--target").is_none() {
        let answers = option("--answers").or_else(|| option("--quick-answers"));
        if let Some(language) = answers.and_then(|path| chosen(&path)) {
            return language;
        }
    }
    let Some(root) = option("--user-root").or_else(|| user_setup::resolve_user_root().ok()) else {
        return InterfaceLanguage::En;
    };
    language_at(&root, option("--target").as_deref())
}

pub(in crate::user_setup) fn failure(
    error: &SetupError,
    language: InterfaceLanguage,
) -> ActionResult {
    let mut result = user_setup::failure(error);
    if let Some(hint) = error.message().strip_prefix(super::UNKNOWN_QUESTION_HINT) {
        result.message = if language == InterfaceLanguage::Ko {
            format!("알 수 없는 설정 질문입니다. 혹시 이것인가요? {hint}")
        } else {
            format!("Unknown setup question. Did you mean: {hint}")
        };
        result.data = Some(
            json!({"interface_language":language,"diagnostic":{"original_message":error.message()}}),
        );
        return result;
    }
    if let Some(holder) = setup_lock::busy_holder(error.message()) {
        result.message = if language == InterfaceLanguage::Ko {
            let holder = holder.replace("process", "프로세스");
            format!("다른 Hive 명령{holder}이 설치 중이라 기다렸지만 끝나지 않았습니다. 바꾼 것은 없습니다. 그 명령이 끝난 뒤 다시 실행해 주세요.")
        } else {
            format!("Waited for another Hive command{holder} that is installing, but it did not finish. Nothing was changed. Run this command again when it has finished.")
        };
        result.data = Some(
            json!({"interface_language":language,"diagnostic":{"original_message":error.message()}}),
        );
        return result;
    }
    if let Some(path) = skipped::denied_path(error.message()) {
        result.message =
            skipped::stopped_line(&path, error.message(), language == InterfaceLanguage::Ko);
        result.data = Some(
            json!({"interface_language":language,"diagnostic":{"original_message":error.message()}}),
        );
        return result;
    }
    if let Some(reason) = error.message().strip_prefix(refusal::SETUP_UNAVAILABLE) {
        let (ko, en) = refusal::setup_refusal(reason);
        result.message = if language == InterfaceLanguage::Ko {
            ko
        } else {
            en
        };
        result.data = Some(
            json!({"interface_language":language,"diagnostic":diagnostic(error.message(), language)}),
        );
        return result;
    }
    let messages = match error.message() {
        "unknown setup question section" | "unknown setup question section id" =>
            ["알 수 없는 설정 항목입니다. --section 값을 확인하거나 대화형 설정에서 항목을 다시 골라 주세요.", "Unknown settings group. Check --section or choose a group in interactive setup."],
        "interactive mode conflicts with non-interactive or JSON output" =>
            ["대화형 입력과 무입력 또는 JSON 출력을 함께 선택할 수 없습니다.", "Interactive input cannot be combined with non-interactive mode or JSON output."],
        "unknown interactive setup option" | "unknown project setup option" =>
            ["알 수 없는 설정 옵션입니다. hive setup --help로 사용할 옵션을 확인해 주세요.", "Unknown setup option. Run hive setup --help to inspect the available options."],
        message if message.starts_with("--summary requires") =>
            ["--summary는 미리보기(--dry-run)·질문 설명(--describe)·진행 확인(--progress)과 함께 쓸 수 없습니다. --summary 없이 같은 명령을 다시 실행해 주세요.", "--summary cannot be combined with --dry-run, --describe or --progress. Run the same command without --summary."],
        "duplicate setup option" | "duplicate project setup option" =>
            ["같은 설정 옵션을 두 번 지정했습니다. 중복된 입력을 지워 주세요.", "A setup option was supplied twice. Remove the duplicate input."],
        "turn off Codex background monitoring before deselecting Codex" =>
            ["Codex의 백그라운드 측정를 먼저 꺼 주세요. 측정 선택을 바꾼 뒤 앱 선택을 해제할 수 있습니다.", "Turn off Codex background monitoring before removing Codex from the selected apps."],
        _ => match error {
            SetupError::Input(_) => ["설정 입력을 확인해 주세요. 자세한 원인은 JSON 출력의 diagnostic 항목에서 확인할 수 있습니다.", "Check the setup input. The diagnostic field in JSON output contains the original cause."],
            SetupError::Conflict(_) => ["설정이나 진행 기록이 예상과 다릅니다. 현재 상태를 확인한 뒤 저장된 진행을 재개해 주세요. 자세한 원인은 JSON 출력의 diagnostic 항목에 있습니다.", "Settings or progress differ from the expected state. Inspect the current state before resuming saved progress. JSON diagnostic contains the original cause."],
            SetupError::Verification(_) => ["설정의 완료를 확인하지 못했습니다. 이미 끝난 단계가 있을 수 있습니다. 저장된 진행과 JSON 출력의 diagnostic 항목을 확인해 주세요.", "Setup completion could not be verified. Some steps may already be complete. Inspect saved progress and the diagnostic field in JSON output."],
            SetupError::Internal(_) => ["설정 처리 중 오류가 발생했습니다. 저장된 진행과 JSON 출력의 diagnostic 항목을 확인해 주세요.", "An error occurred during setup. Inspect saved progress and the diagnostic field in JSON output."],
        },
    };
    result.message = messages[usize::from(language == InterfaceLanguage::En)].into();
    result.data = Some(
        json!({"interface_language":language,"diagnostic":diagnostic(error.message(), language)}),
    );
    result
}

/// Project setup from an answers file keeps its exact English cause as the message. A Korean
/// reader gets the guidance of [`failure`] instead, with that cause beside it (OV170-405).
pub(in crate::user_setup) fn project_file_failure(
    mut result: ActionResult,
    error: &SetupError,
    language: InterfaceLanguage,
) -> ActionResult {
    if language == InterfaceLanguage::Ko && !crate::human_output::has_hangul(&result.message) {
        let explained = failure(error, language);
        result.message = explained.message;
        result.data = explained.data;
    }
    result
}

/// The cause for a person, and for a localized monitor refusal also its stable English text.
fn diagnostic(message: &str, language: InterfaceLanguage) -> Value {
    let shown = refusal::in_language(message, language);
    if shown == message {
        json!({"original_message":message})
    } else {
        json!({"original_message":shown,"message_en":message})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_questions_and_summary_misuse_say_how_to_fix_them() {
        let hint = failure(
            &super::super::unknown_question("projct-knd", &["project-kind", "project-name"]),
            InterfaceLanguage::Ko,
        );
        assert_eq!(
            hint.message,
            "알 수 없는 설정 질문입니다. 혹시 이것인가요? project-kind"
        );
        let summary = failure(
            &SetupError::Input("--summary requires JSON setup status, apply, validation or resume; approval previews and describe remain separate. Run the same command without --summary".into()),
            InterfaceLanguage::En,
        );
        assert!(
            summary.message.contains("without --summary"),
            "{}",
            summary.message
        );
    }

    #[test]
    fn a_monitor_refusal_follows_the_language_of_the_answers_file() {
        let root = crate::test_tempdir();
        let answers = root.path().join("answers.json");
        let named = |option: &str| {
            [
                option.to_owned(),
                answers.to_string_lossy().into_owned(),
                "--user-root".to_owned(),
                root.path().to_string_lossy().into_owned(),
            ]
        };
        let (arguments, quick) = (named("--answers"), named("--quick-answers"));
        assert_eq!(language(&arguments), InterfaceLanguage::En);
        assert_eq!(language(&quick), InterfaceLanguage::En);
        for document in [
            json!({"interface_language":"ko"}),
            json!({"schema_version":1,"kind":"hive.setup-answer-patch",
                "answers":{"interface_language":"ko"}}),
        ] {
            std::fs::write(&answers, document.to_string()).unwrap();
            assert_eq!(language(&arguments), InterfaceLanguage::Ko);
            assert_eq!(language(&quick), InterfaceLanguage::Ko);
        }
        let english =
            "monitor activation is unavailable here: launchctl could not be run".to_owned();
        let shown = failure(&SetupError::Input(english.clone()), InterfaceLanguage::Ko);
        let data = shown.data.unwrap();
        assert!(shown.message.contains("launchctl 실행 불가"));
        assert_eq!(
            data["diagnostic"]["original_message"],
            shown.message.as_str()
        );
        assert_eq!(data["diagnostic"]["message_en"], english.as_str());
        // A later step keeps the general guidance and names its cause in Korean.
        let late = failure(
            &SetupError::Verification("systemd did not start the monitor unit during start".into()),
            InterfaceLanguage::Ko,
        );
        assert!(late.message.contains("완료를 확인하지 못했습니다"));
        assert_eq!(
            late.data.unwrap()["diagnostic"]["original_message"],
            "systemd가 모니터를 시작하지 못했습니다. (단계: 시작)"
        );
    }

    #[test]
    fn language_lookup_is_read_only_and_uses_pending_project_then_global_choices() {
        let root = crate::test_tempdir();
        let project = crate::test_tempdir();
        assert_eq!(language_at(root.path(), None), InterfaceLanguage::En);
        assert!(!root.path().join(".hive").exists());
        let file = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"interface_language: ko\n").unwrap();
        assert_eq!(language_at(root.path(), None), InterfaceLanguage::Ko);
        let store =
            user_setup::progress_store::ProgressStore::open(root.path(), Some(project.path()))
                .unwrap();
        let progress = store
            .new_progress("project-mode".into(), json!({"interface_language":"en"}))
            .unwrap();
        store.save(&store.load().unwrap(), &progress).unwrap();
        assert_eq!(
            language_at(root.path(), Some(project.path())),
            InterfaceLanguage::En
        );
        assert_eq!(std::fs::read(file).unwrap(), b"interface_language: ko\n");
    }

    #[test]
    fn localized_explanation_preserves_error_codes_and_original_diagnostic() {
        for error in [
            SetupError::Input("unknown setup question section".into()),
            SetupError::Conflict("fixture conflict".into()),
            SetupError::Verification("fixture incomplete".into()),
            SetupError::Internal("fixture internal".into()),
        ] {
            let old = user_setup::failure(&error);
            for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
                let result = failure(&error, language);
                assert_eq!(
                    (result.code, result.status, result.exit_code),
                    (old.code, old.status, old.exit_code)
                );
                assert_eq!(
                    result.data.unwrap()["diagnostic"]["original_message"],
                    error.message()
                );
                assert_ne!(result.message, error.message());
            }
        }
    }
}
