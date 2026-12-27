//! What a command says when it may read the user root but not write it (OV170-396).
//!
//! A command that only answers a question still answers, and its result names what it could not
//! refresh. A command that must write fails, and its next step names the sandbox possibility.

use hive_core::write_access::{self, NEXT_STEP};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Failure code of a knowledge command that needed to write.
pub(crate) const CODE: &str = "hive.user-root-not-writable";
/// Short: every lookup of a sandboxed agent carries it.
const REASON: &str = "the user root is read-only here, as in a sandbox";
const NEXT_STEP_KO: &str = "여기서는 Hive가 데이터 폴더를 읽을 수만 있고 바꿀 수 없습니다. 이 세션이 샌드박스 안에서 돌고 있으면 이 명령을 샌드박스 밖에서 실행하거나 그 폴더에 쓰기를 허용하고, 아니면 폴더 권한을 확인하세요";

/// Why this process may not write `<user_root>/.hive`, or `None` when it may.
pub(crate) fn refusal(user_root: &Path) -> Option<std::io::Error> {
    write_access::refusal(&user_root.join(".hive"))
}

/// [`refusal`] for the user root that `arguments` name, or the default one.
pub(crate) fn refusal_for(arguments: &[String]) -> Option<std::io::Error> {
    let named = arguments
        .windows(2)
        .find(|pair| pair[0] == "--user-root")
        .map(|pair| PathBuf::from(&pair[1]));
    refusal(&named.or_else(|| crate::user_install::resolve_user_root_path().ok())?)
}

/// What this command answered without refreshing it, for the first result it prints.
pub(crate) fn take() -> Option<Value> {
    let items = write_access::take_skipped();
    (!items.is_empty()).then(|| json!({"items": items, "reason": REASON}))
}

/// The same for a person.
pub(crate) fn human_line(not_refreshed: &Value, korean: bool) -> String {
    let items = not_refreshed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|item| match (item, korean) {
            ("knowledge-index", true) => "지식 색인",
            ("knowledge-index", false) => "the knowledge index",
            ("knowledge-usage-counts", true) => "지식을 찾아본 횟수",
            ("knowledge-usage-counts", false) => "the knowledge lookup counts",
            ("project-catalog", true) => "프로젝트 목록",
            ("project-catalog", false) => "the project catalog",
            ("update-check-record", true) => "새 버전 확인 기록",
            ("update-check-record", false) => "the update check record",
            (other, _) => other,
        })
        .collect::<Vec<_>>()
        .join(", ");
    if korean {
        format!("새로 고치지 못한 것: {items}. {NEXT_STEP_KO}.")
    } else {
        format!("Not refreshed: {items}. {NEXT_STEP}.")
    }
}

/// Whether a message carries the system's refusal to write: macOS 1, Linux 13 and 30, Windows 5.
pub(crate) fn names_refusal(message: &str) -> bool {
    let codes: &[&str] = if cfg!(windows) {
        &["(os error 5)"]
    } else {
        &["(os error 1)", "(os error 13)", "(os error 30)"]
    };
    codes.iter().any(|code| message.contains(code))
}

/// The next step for a failure whose message names a refused write to the user root.
pub(crate) fn next_step(message: &str) -> Option<String> {
    if !names_refusal(message) {
        return None;
    }
    let arguments: Vec<String> = std::env::args().collect();
    refusal_for(&arguments).map(|_| text())
}

/// The next step in the language of this command.
pub(crate) fn text() -> String {
    let korean = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
    if korean && !crate::human_output::machine() {
        NEXT_STEP_KO.to_owned()
    } else {
        NEXT_STEP.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_skipped_item_has_words_in_both_languages() {
        for item in [
            "knowledge-index",
            "knowledge-usage-counts",
            "project-catalog",
            "update-check-record",
        ] {
            for korean in [true, false] {
                let line = human_line(&json!({"items": [item]}), korean);
                assert!(!line.contains(item), "{line}");
            }
        }
    }

    #[test]
    fn only_a_system_refusal_is_a_refused_write() {
        assert!(!names_refusal("cannot open x: (os error 2)"));
        assert_eq!(names_refusal("cannot open x: (os error 13)"), cfg!(unix));
        assert_eq!(names_refusal("cannot open x: (os error 5)"), cfg!(windows));
    }
}
