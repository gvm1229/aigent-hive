//! What a knowledge command does when the search index cannot be used (OV170-300).
//!
//! The index is disposable: a damaged one is built again from Markdown without asking, and one
//! that another program holds never stops the command. Each case adds one line to the result.

use super::{json, KnowledgeResult, RagStore, Value, WikiError};
use hive_wiki::store::IndexReadiness;
use std::cell::RefCell;

const REBUILD: &str = "hive index rebuild --user-root <home>";

#[derive(Clone, Debug, Eq, PartialEq)]
enum Notice {
    Rebuilt {
        set_aside: Vec<(String, String)>,
    },
    /// Only a leftover lock file moved aside; the index itself was fine.
    Unlocked {
        set_aside: Vec<(String, String)>,
    },
    /// The search could not run.
    Unavailable(String),
    /// The facts are in Markdown and the index follows later.
    Pending(String),
}

thread_local! {
    /// One command runs on one thread; its result takes the notice when it is printed.
    static NOTICE: RefCell<Option<Notice>> = const { RefCell::new(None) };
}

fn note(notice: Notice) {
    NOTICE.with(|slot| *slot.borrow_mut() = Some(notice));
}

/// The notice of this command, with the leftover lock files the store moved aside.
fn take() -> Option<Notice> {
    let mut locks = hive_wiki::take_set_aside_locks()
        .into_iter()
        .map(|file| (file.path, file.moved_to))
        .collect::<Vec<_>>();
    match NOTICE.with(RefCell::take) {
        Some(Notice::Rebuilt { mut set_aside }) => {
            set_aside.append(&mut locks);
            Some(Notice::Rebuilt { set_aside })
        }
        None if !locks.is_empty() => Some(Notice::Unlocked { set_aside: locks }),
        notice => notice,
    }
}

fn set_aside_json(set_aside: &[(String, String)]) -> Value {
    set_aside
        .iter()
        .map(|(path, moved_to)| json!({"path": path, "moved_to": moved_to}))
        .collect()
}

/// Record whether the index still waits after new facts were saved. An index that was held
/// before the write and released since is current again, so that notice is dropped.
pub(super) fn note_recorded(pending: Option<String>) {
    if let Some(reason) = pending {
        note(Notice::Pending(reason));
    } else {
        NOTICE.with(|slot| {
            slot.borrow_mut()
                .take_if(|notice| matches!(notice, Notice::Unavailable(_)));
        });
    }
}

/// Repair the index when it needs it. `Some(reason)` means it cannot be used right now.
pub(super) fn prepare(store: &RagStore) -> Result<Option<String>, WikiError> {
    Ok(match store.ensure_index_ready()? {
        IndexReadiness::Ready => None,
        IndexReadiness::Rebuilt { set_aside, .. } => {
            note(Notice::Rebuilt {
                set_aside: set_aside
                    .into_iter()
                    .map(|file| (file.path, file.moved_to))
                    .collect(),
            });
            None
        }
        IndexReadiness::Unavailable(reason) => {
            note(Notice::Unavailable(reason.clone()));
            Some(reason)
        }
    })
}

/// Run a search, and once more after a repair when it fails. `None` means the index cannot be
/// used now, with the reason kept for the result.
pub(super) fn search<T>(
    store: &RagStore,
    operation: impl Fn() -> Result<T, WikiError>,
) -> Result<Option<T>, WikiError> {
    let reason = match operation() {
        Ok(found) => return Ok(Some(found)),
        Err(error @ WikiError::InvalidInput(_)) => return Err(error),
        // A link in the index path is a refusal, not a missing index.
        Err(error) if error.is_unsafe_index_path() => return Err(error),
        // Waiting a second time for the same lock would only double the delay.
        Err(error) if error.is_lock_timeout() => error,
        Err(_) => match prepare(store) {
            Ok(None) => return operation().map(Some),
            Ok(Some(_)) => return Ok(None),
            Err(error) if error.is_unsafe_index_path() => return Err(error),
            Err(error) => error,
        },
    };
    note(Notice::Unavailable(reason.to_string()));
    Ok(None)
}

/// The line for automatic prompt context, or `None` when the index was fine.
pub(super) fn take_context_line() -> Option<String> {
    Some(match take()? {
        Notice::Unlocked { .. } => {
            "Hive moved aside a leftover knowledge lock file; no knowledge was lost.".to_owned()
        }
        Notice::Rebuilt { .. } => {
            "Hive rebuilt its damaged knowledge index from Markdown; no knowledge was lost."
                .to_owned()
        }
        Notice::Unavailable(reason) | Notice::Pending(reason) => format!(
            "Hive knowledge search did not run for this prompt ({reason}). The knowledge itself is safe in Markdown. Go on with the request; before knowledge-dependent work run `{REBUILD}` yourself."
        ),
    })
}

/// The sentence a person reads after the result, from the `data.index` that [`annotate`] added.
pub(crate) fn human_line(data: &Value, korean: bool) -> Option<&'static str> {
    let (ko, en) = match data["index"]["state"].as_str()? {
        "rebuilt" => (
            "지식 색인을 Markdown에서 다시 만들었습니다. 지식은 그대로입니다.",
            "The knowledge index was rebuilt from Markdown. No knowledge was lost.",
        ),
        "unlocked" => (
            "예전에 멈춘 Hive가 남긴 잠금 파일을 치웠습니다. 지식은 그대로입니다.",
            "A leftover knowledge lock file was moved aside. No knowledge was lost.",
        ),
        "unavailable" => (
            "지금은 지식 색인을 쓸 수 없습니다. Markdown에 있는 지식은 안전합니다.",
            "The knowledge index cannot be used right now. The Markdown knowledge is safe.",
        ),
        "pending" => (
            "Markdown에 저장했습니다. 지식 색인은 다음 지식 명령이 만듭니다.",
            "The Markdown is saved. The next knowledge command builds the index.",
        ),
        _ => return None,
    };
    Some(if korean { ko } else { en })
}

/// Add the notice to a finished result: one sentence, `data.index` and the next command.
pub(super) fn annotate(result: &mut KnowledgeResult) {
    annotate_index(result);
    super::left_out::attach(false, &mut result.message, &mut result.data);
}

fn annotate_index(result: &mut KnowledgeResult) {
    let Some(notice) = take() else {
        return;
    };
    let (sentence, data, next) = match notice {
        Notice::Rebuilt { set_aside } => (
            "The knowledge index was rebuilt from Markdown.",
            json!({"state": "rebuilt", "set_aside": set_aside_json(&set_aside)}),
            None,
        ),
        Notice::Unlocked { set_aside } => (
            "A leftover knowledge lock file was moved aside.",
            json!({"state": "unlocked", "set_aside": set_aside_json(&set_aside)}),
            None,
        ),
        Notice::Unavailable(reason) => (
            "The knowledge index cannot be used right now; the Markdown knowledge is safe.",
            json!({"state": "unavailable", "reason": reason}),
            Some(format!(
                "Go on without the search result, then run `{REBUILD}` and repeat this command."
            )),
        ),
        Notice::Pending(reason) => (
            "The Markdown is saved; the knowledge index follows later.",
            json!({"state": "pending", "reason": reason}),
            Some(format!(
                "The next knowledge command builds the index by itself; to do it now run `{REBUILD}`."
            )),
        ),
    };
    result.message = format!("{}. {sentence}", result.message.trim_end_matches('.'));
    if let Some(object) = result.data.get_or_insert_with(|| json!({})).as_object_mut() {
        object.insert("index".to_owned(), data);
    }
    if let Some(next) = next {
        result.next_action = Some(match result.next_action.take() {
            Some(existing) => format!("{existing} {next}"),
            None => next,
        });
    }
}
