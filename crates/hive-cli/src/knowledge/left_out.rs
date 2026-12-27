//! Tells about files in the knowledge folders that are not Hive knowledge (OV170-361).
//!
//! Such a file is the user's and never an error. The command that met it goes on and adds one
//! sentence and `data.left_out_notes` to its result.

use hive_wiki::left_out::{take_left_out_notes, LeftOutNote};
use serde_json::{json, Value};

/// A result has a size budget, so it names this many files and counts the rest.
const LISTED: usize = 5;

/// What an agent may do. Changing or deleting the file is not on the list. Every note, also one
/// in an attached project folder, belongs to the index of the user root, so both commands name
/// that folder and run as printed (OV170-390).
fn next(user_root: Option<&std::path::Path>) -> String {
    let root = user_root.map_or_else(
        || "<home>".to_owned(),
        |root| {
            crate::disk_space::strip_verbatim(root)
                .display()
                .to_string()
        },
    );
    format!(
        "Leave these files as they are. If the user wants one to be searchable, read it and record its facts with `hive knowledge remember --user-root \"{root}\" --scope <global|project|both> --user-statement \"<fact>\" --claim-key <key> --subject <area/topic>`; a page whose Hive header broke can be repaired with the user's consent, then run `hive index rebuild --user-root \"{root}\"`."
    )
}

/// Name what this command left out, or nothing when there was nothing.
pub(crate) fn attach(korean: bool, message: &mut String, data: &mut Option<Value>) {
    let notes = take_left_out_notes();
    if notes.is_empty() {
        return;
    }
    if !message.ends_with(['.', '!', '?']) {
        message.push('.');
    }
    message.push(' ');
    message.push_str(&sentence(&notes, korean));
    if let Some(object) = data.get_or_insert_with(|| json!({})).as_object_mut() {
        object.insert("left_out_notes".to_owned(), report(&notes, None));
    }
}

/// Machine-readable form. `user_root` is the folder the next step names, when it is known.
pub(crate) fn report(notes: &[LeftOutNote], user_root: Option<&std::path::Path>) -> Value {
    json!({
        "count": notes.len(),
        "files": notes.iter().take(LISTED).map(|note| {
            let mut entry = json!(note);
            entry["why"] = json!(note.reason.text(false));
            entry
        }).collect::<Vec<_>>(),
        "next": next(user_root),
    })
}

/// The same in plain words.
pub(crate) fn sentence(notes: &[LeftOutNote], korean: bool) -> String {
    let (moved, left): (Vec<_>, Vec<_>) = notes.iter().partition(|note| note.moved_to.is_some());
    let mut lines = Vec::new();
    if !left.is_empty() {
        let names = names(&left, korean);
        lines.push(if korean {
            format!("Hive 지식이 아닌 파일은 그대로 두고 검색에서만 뺐습니다: {names}.")
        } else {
            format!("Files that are not Hive knowledge stay as they are and are only left out of the search: {names}.")
        });
    }
    if !moved.is_empty() {
        let names = names(&moved, korean);
        lines.push(if korean {
            format!("Hive 파일이 있어야 할 자리의 항목은 내용 그대로 .hive/backups/knowledge-notes/로 옮겼습니다: {names}.")
        } else {
            format!("Items in the place of Hive's own files were moved unchanged to .hive/backups/knowledge-notes/: {names}.")
        });
    }
    lines.join(" ")
}

fn names(notes: &[&LeftOutNote], korean: bool) -> String {
    const SHOWN: usize = 3;
    let shown = notes
        .iter()
        .take(SHOWN)
        .map(|note| {
            let place = note
                .folder
                .as_ref()
                .map_or_else(String::new, |folder| format!("{folder}/"));
            format!("{place}{} ({})", note.path, note.reason.text(korean))
        })
        .collect::<Vec<_>>()
        .join(", ");
    match (notes.len().saturating_sub(SHOWN), korean) {
        (0, _) => shown,
        (more, true) => format!("{shown} 외 {more}개"),
        (more, false) => format!("{shown} and {more} more"),
    }
}

/// The line a person reads after a knowledge command, from the `data` of [`attach`].
pub(crate) fn human_line(data: &Value, korean: bool) -> Option<String> {
    let notes: Vec<LeftOutNote> = data["left_out_notes"]["files"]
        .as_array()?
        .iter()
        .filter_map(|entry| serde_json::from_value(entry.clone()).ok())
        .collect();
    let count = data["left_out_notes"]["count"].as_u64().unwrap_or(0);
    let total = match (count > notes.len() as u64, korean) {
        (false, _) => String::new(),
        (true, true) => format!(" 모두 {count}개."),
        (true, false) => format!(" {count} in total."),
    };
    (!notes.is_empty()).then(|| sentence(&notes, korean) + &total)
}

/// What `hive doctor` finds without changing anything.
pub(crate) fn found(user_root: &std::path::Path) -> Vec<LeftOutNote> {
    hive_wiki::store::RagStore::open(user_root)
        .and_then(|store| store.left_out_notes())
        .unwrap_or_default()
}
