//! What a command says when it may read the user root but not write it (OV170-396).
//!
//! A command that only answers a question still answers, and its result names what it could not
//! refresh. A command that must write fails, and its next step names the sandbox possibility.

use hive_core::write_access::{self, NEXT_STEP};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Failure code of a knowledge command that needed to write.
pub(crate) const CODE: &str = "hive.user-root-not-writable";
/// The skipped item of an update check.
pub(crate) const CHECK_RECORD: &str = "update-check-record";
/// Short: every lookup of a sandboxed agent carries it.
const REASON: &str = "the user root is read-only here, as in a sandbox";
const NEXT_STEP_KO: &str = "여기서는 Hive가 데이터 폴더를 읽을 수만 있고 바꿀 수 없습니다. 이 세션이 샌드박스 안에서 돌고 있으면 이 명령을 샌드박스 밖에서 실행하거나 그 폴더에 쓰기를 허용하고, 아니면 폴더 권한을 확인하세요";

/// Why an update check answered without saving its record, when the folder is writable or a
/// cut-off update left something behind (OV170-414).
#[derive(Clone, Debug)]
pub(crate) enum UnsavedCheck {
    /// Where the old file of the cut-off replacement still is.
    Interrupted(String),
    Failed(String),
}

thread_local! {
    static UNSAVED: RefCell<Option<UnsavedCheck>> = const { RefCell::new(None) };
}

/// Remember that the update check record was not saved, and why.
pub(crate) fn note_unsaved_check(why: UnsavedCheck) {
    write_access::note_skipped(CHECK_RECORD);
    UNSAVED.set(Some(why));
}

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
    let unsaved = UNSAVED.take();
    if items.is_empty() {
        return None;
    }
    let mut value = json!({"items": items, "reason": REASON});
    // Another item can only be missing because the folder is read-only.
    let alone = items == [CHECK_RECORD];
    match unsaved {
        Some(UnsavedCheck::Interrupted(place)) => {
            if alone {
                value["reason"] = json!("only checked; an interrupted update left files behind, so the record was not changed");
            }
            value["interrupted_update"] = json!(place);
        }
        Some(UnsavedCheck::Failed(error)) if alone => {
            value["reason"] = json!("the record could not be saved");
            value["error"] = json!(error);
        }
        _ => {}
    }
    Some(value)
}

/// The same for a person.
pub(crate) fn human_line(not_refreshed: &Value, korean: bool) -> String {
    if let Some(place) = not_refreshed["interrupted_update"].as_str() {
        let line = if korean {
            format!("확인만 했습니다. 끊긴 갱신의 흔적이 남아 있어 새 버전 확인 기록은 바꾸지 않았습니다: {place}")
        } else {
            format!("Only checked. An interrupted update left files behind, so the update check record was not changed: {place}")
        };
        if not_refreshed["items"] == json!([CHECK_RECORD]) {
            return line;
        }
        return format!("{line}\n{}", read_only_line(not_refreshed, korean));
    }
    if let Some(error) = not_refreshed["error"].as_str() {
        return if korean {
            format!("확인만 했습니다. 새 버전 확인 기록을 저장하지 못했습니다: {error}")
        } else {
            format!("Only checked. The update check record could not be saved: {error}")
        };
    }
    read_only_line(not_refreshed, korean)
}

fn read_only_line(not_refreshed: &Value, korean: bool) -> String {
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

    /// OV170-414: the reason names the cut-off update, and a read-only folder only when it is one.
    #[test]
    fn an_unsaved_check_says_why_in_both_languages() {
        note_unsaved_check(UnsavedCheck::Interrupted("x/claimed.bin".to_owned()));
        let left = take().expect("note");
        assert_eq!(left["items"], json!([CHECK_RECORD]));
        assert_eq!(left["interrupted_update"], "x/claimed.bin");
        assert!(!left["reason"].as_str().unwrap().contains("read-only"));
        let korean = human_line(&left, true);
        assert!(korean.contains("확인만 했습니다") && korean.contains("끊긴 갱신의 흔적"));
        let english = human_line(&left, false);
        assert!(english.contains("Only checked") && english.contains("interrupted update"));

        note_unsaved_check(UnsavedCheck::Failed("disk full".to_owned()));
        let failed = take().expect("note");
        assert_eq!(failed["error"], "disk full");
        for korean in [true, false] {
            let line = human_line(&failed, korean);
            assert!(
                line.contains("disk full") && !line.contains("sandbox"),
                "{line}"
            );
        }

        note_unsaved_check(UnsavedCheck::Interrupted("x/claimed.bin".to_owned()));
        write_access::note_skipped("knowledge-index");
        let both = take().expect("note");
        assert_eq!(both["reason"], REASON);
        let line = human_line(&both, false);
        assert!(
            line.contains("interrupted update") && line.contains("sandbox"),
            "{line}"
        );
        assert!(take().is_none());
    }

    #[test]
    fn only_a_system_refusal_is_a_refused_write() {
        assert!(!names_refusal("cannot open x: (os error 2)"));
        assert_eq!(names_refusal("cannot open x: (os error 13)"), cfg!(unix));
        assert_eq!(names_refusal("cannot open x: (os error 5)"), cfg!(windows));
    }
}
