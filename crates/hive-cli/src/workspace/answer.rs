//! The rule 2 question and its answer, saved by a Claude Code hook (0.17.0, OV170-319).
//!
//! A sandboxed agent shell cannot write `~/.hive/config`, so `hive workspace set` fails there and
//! every session asks again. Claude Code runs plugin hooks outside that sandbox as the user, so
//! the `PostToolUse` hook of the question tool saves the answer instead. No permission widens:
//! the hook saves only a choice the user picked in the question Hive itself wrote for this
//! session's folder. The exact question sentence and the three labels with their descriptions are the mark; the answer is
//! read only from the tool result, because the agent writes the tool input.

use super::hooks::{hook_context, pending_record, store_record};
use super::{read_choices, refusal, set};
use hive_core::workspace::{folder_key, FolderChoice, WORKSPACE_DIR};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const QUESTION_TOOL: &str = "AskUserQuestion";
const CHOICES: [FolderChoice; 3] = [
    FolderChoice::Workspace,
    FolderChoice::Direct,
    FolderChoice::Project,
];
/// Agents mark the recommended option; the mark is not part of the label.
const RECOMMENDED: [&str; 2] = ["(권장)", "(Recommended)"];

fn label(choice: FolderChoice, korean: bool) -> &'static str {
    match (choice, korean) {
        (FolderChoice::Workspace, true) => "전용 작업 폴더 사용",
        (FolderChoice::Workspace, false) => "Use a workspace folder",
        (FolderChoice::Direct, true) => "이 폴더에서 바로 작업",
        (FolderChoice::Direct, false) => "Work in this folder",
        (FolderChoice::Project, true) => "이 폴더는 프로젝트",
        (FolderChoice::Project, false) => "This is a project",
    }
}

fn question_text(folder: &Path, korean: bool) -> String {
    let folder = folder.display();
    if korean {
        format!("Hive 작업 폴더: {folder} 폴더에서 AI가 새로 만드는 파일을 어디에 둘까요? 새 파일이 원래 있던 파일과 섞이지 않게 정하는 질문입니다.")
    } else {
        format!("Hive workspace: where should the AI put new files it makes in {folder}? This keeps new files from mixing with the files already there.")
    }
}

/// What Hive says about one choice.
fn description(folder: &Path, choice: FolderChoice, korean: bool) -> String {
    let workspace = folder.join(WORKSPACE_DIR);
    let workspace = workspace.display();
    match (choice, korean) {
        (FolderChoice::Workspace, true) => {
            format!("새 파일은 {workspace} 안에 만들고, 원래 있던 파일은 제자리에서 고칩니다.")
        }
        (FolderChoice::Workspace, false) => {
            format!("New files go into {workspace}; files already there are edited in place.")
        }
        (FolderChoice::Direct, true) => "새 파일도 이 폴더에 바로 만듭니다.".to_owned(),
        (FolderChoice::Direct, false) => "New files are made directly in this folder.".to_owned(),
        (FolderChoice::Project, true) => {
            "프로젝트로 보고 항상 이 폴더에서 바로 작업합니다.".to_owned()
        }
        (FolderChoice::Project, false) => {
            "Treated as a project: work always happens in place.".to_owned()
        }
    }
}

/// The question object the agent copies into the question tool.
pub(super) fn question(folder: &Path, korean: bool) -> Value {
    let options: Vec<Value> = CHOICES
        .into_iter()
        .map(|choice| {
            let mark = match (choice, korean) {
                (FolderChoice::Workspace, true) => " (권장)",
                (FolderChoice::Workspace, false) => " (Recommended)",
                _ => "",
            };
            json!({"label": format!("{}{mark}", label(choice, korean)), "description": description(folder, choice, korean)})
        })
        .collect();
    json!({
        "question": question_text(folder, korean),
        "header": if korean { "작업 폴더" } else { "Workspace" },
        "multiSelect": false,
        "options": options,
    })
}

/// The one-line command a person runs in their own terminal.
pub(super) fn save_command(folder: &Path, choice: FolderChoice) -> String {
    let folder = folder.to_string_lossy();
    let folder = if cfg!(windows) {
        folder.replace('\'', "''")
    } else {
        folder.replace('\'', "'\"'\"'")
    };
    format!("hive workspace set --target '{folder}' {}", choice.as_str())
}

fn choice_of(text: &str, korean: bool) -> Option<FolderChoice> {
    let mut text = text.trim();
    for mark in RECOMMENDED {
        text = text.strip_suffix(mark).unwrap_or(text).trim_end();
    }
    CHOICES
        .into_iter()
        .find(|choice| label(*choice, korean) == text)
}

/// What the user answered to Hive's own question.
enum Answer {
    Picked(FolderChoice),
    Typed,
}

/// The answer to Hive's own question about `folder`; `None` when that question was not asked or
/// not answered.
fn marked_answer(input: &Value, folder: &Path) -> Option<Answer> {
    let questions = input["tool_input"]["questions"].as_array()?;
    let mut found = None;
    for asked in questions {
        let Some(text) = asked["question"].as_str() else {
            continue;
        };
        for korean in [true, false] {
            if text.trim() == question_text(folder, korean) {
                if found.is_some() {
                    return None;
                }
                found = Some((asked, text, korean));
            }
        }
    }
    let (asked, text, korean) = found?;
    if asked["multiSelect"].as_bool() == Some(true) {
        return None;
    }
    // The user must have seen exactly Hive's three choices, each with Hive's own description and
    // nothing else that could explain it another way (OV170-335).
    let options = asked["options"].as_array()?;
    let shown = |choice| {
        options
            .iter()
            .filter(|option| option["preview"].as_str().is_none_or(str::is_empty))
            .filter(|option| {
                option["description"].as_str().map(str::trim)
                    == Some(description(folder, choice, korean).as_str())
            })
            .filter_map(|option| choice_of(option["label"].as_str()?, korean))
            .any(|label| label == choice)
    };
    if options.len() != CHOICES.len() || !CHOICES.into_iter().all(shown) {
        return None;
    }
    let answer = input["tool_response"]["answers"][text].as_str()?;
    (!answer.trim().is_empty())
        .then(|| choice_of(answer, korean).map_or(Answer::Typed, Answer::Picked))
}

/// `PostToolUse` of the question tool: save the answer and tell the agent what happened.
pub(super) fn answer(input: &Value, user_root: &Path) -> Option<Value> {
    if input["tool_name"].as_str() != Some(QUESTION_TOOL) {
        return None;
    }
    let mut record = pending_record(input, user_root)?;
    let folder = PathBuf::from(folder_key(&record.folder));
    let shown = folder.display();
    let Answer::Picked(choice) = marked_answer(input, &folder)? else {
        return Some(hook_context(
            "PostToolUse",
            &format!("Hive session workspace: nothing was saved for {shown}, because the user typed an answer instead of picking one. Follow what they typed. If it clearly means one of `workspace|direct|project`, save it with `hive workspace set` as the session start text says."),
        ));
    };
    let word = choice.as_str();
    if let Some(reason) = refusal(&record.folder, user_root, choice) {
        return Some(hook_context(
            "PostToolUse",
            &format!("Hive session workspace: nothing was saved for {shown}: {reason}."),
        ));
    }
    let outcome = set(&record.folder, user_root, choice);
    // Only what a fresh read shows counts as saved.
    let saved = read_choices(user_root)
        .ok()
        .and_then(|choices| choices.exact(&record.folder))
        .is_some_and(|(_, stored)| stored == choice);
    if saved {
        if record.unsaved_answer.take().is_some() {
            store_record(input, user_root, &record);
        }
        return Some(hook_context(
            "PostToolUse",
            &format!("Hive session workspace: Hive saved the user's answer `{word}` for {shown} and read it back. Do not run `hive workspace set`. You may now say that the answer is saved and Hive will not ask again for this folder."),
        ));
    }
    let repeated = record.unsaved_answer.replace(choice).is_some();
    store_record(input, user_root, &record);
    let error = outcome
        .err()
        .unwrap_or_else(|| "the saved file does not hold the answer".to_owned());
    let next = if repeated {
        "The user already has the command to save it; do not show it again.".to_owned()
    } else {
        format!(
            "Tell the user once, in their language, that the answer was not saved, that a new session here asks again until it is, and that this one line in their own terminal saves it: `{}`",
            save_command(&folder, choice)
        )
    };
    Some(hook_context(
        "PostToolUse",
        &format!("Hive session workspace: the user's answer `{word}` for {shown} was not saved ({error}). Follow it in this session and do not ask again. Do not retry, and do not change sandbox or permission settings. {next}"),
    ))
}

/// Session start text for a folder without a saved answer.
pub(super) fn ask_text(
    folder: &Path,
    unsaved: Option<FolderChoice>,
    question_hook: bool,
    korean: bool,
) -> String {
    let shown = folder.display();
    if let Some(choice) = unsaved {
        return format!("Hive session workspace, rule 2: in this session the user already answered `{}` for {shown}, but Hive could not save it. Follow that answer and do not ask again in this session.", choice.as_str());
    }
    let command = format!("hive workspace set --target \"{shown}\" workspace|direct|project");
    let (ask, save) = if question_hook {
        (
            format!("ask the user once with `{QUESTION_TOOL}`, copying this question, its option labels and their descriptions word for word: {}", question(folder, korean)),
            format!("A Hive hook saves the picked option and reports it next to the tool result. Without that report, save the answer with `{command}`, once."),
        )
    } else {
        (
            format!("ask the user once whether to use a dedicated workspace folder `{}` or to work in the folder directly", folder.join(WORKSPACE_DIR).display()),
            format!("Save the answer with `{command}`, once."),
        )
    };
    format!("Hive session workspace, rule 2: {shown} has no saved answer. Before you create the first file in this folder, {ask}. {save} If the user already called the folder a project, do not ask: save `project`. Say that the answer is saved, or that Hive will not ask again, only after a report or a successful command confirms it. If the command fails or is refused, do not run it outside the sandbox and do not change permissions: follow the answer, do not ask again in this session, and give the user that one line, once, to run in their own terminal. During autonomous-workflow with no answer, continue as `direct` and add the question to the final list.")
}

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
