//! Claude Code plugin hooks for the session workspace rules (0.17.0, OV170-048, OV170-049).
//!
//! - `session-start`: rule 1 context, rule 2 question or reminder, and a listing of the folder.
//! - `pre-tool` (`Write|Edit|NotebookEdit|Bash|PowerShell`): rule 1 refuses a new item directly
//!   under home, including one a shell command would create (OV170-087).
//! - `answer` (`PostToolUse` of `AskUserQuestion`): the user's answer to Hive's own rule 2 question
//!   is saved here, because a sandboxed agent shell cannot write it (OV170-319).
//! - `stop`: new items since session start are reported once so the agent asks the user.
//! - `session-end`: the listing is removed.
//!
//! Hooks never fail a session: every error prints nothing and exits 0. Nothing is moved or
//! deleted except this session's own listing. `HIVE_WORKSPACE_GUARD=off` turns them off.

use super::{
    answer, exclude_workspace_in_git, parse, read_choices, write_user_file, WorkspaceHookHost,
};
use crate::user_setup::SelectedHost;
use hive_core::workspace::{
    decide, home_write_verdict, is_user_home_session, local_today, reportable_new_items,
    same_folder, top_level_names, workspace_dir, Decision, FolderChoice, WriteVerdict,
    WORKSPACE_DIR,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[path = "shell_targets.rs"]
mod shell_targets;

const OFF_SWITCH: &str = "HIVE_WORKSPACE_GUARD";
const MAX_STDIN_BYTES: u64 = 1024 * 1024;
/// Per-session folder listings, relative to the user root (OV170-049).
const SESSION_RECORDS: &str = ".hive/runtime/workspace-sessions";
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn run_hook(arguments: &[String]) -> ExitCode {
    let Some((event, rest)) = arguments.split_first() else {
        return ExitCode::SUCCESS;
    };
    let Ok(options) = parse(rest, false) else {
        return ExitCode::SUCCESS;
    };
    if std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        if options.host == WorkspaceHookHost::Antigravity {
            let pass = match event.as_str() {
                "pre-tool" => {
                    json!({"decision":"ask","reason":"Hive session workspace guard disabled"})
                }
                _ => json!({}),
            };
            println!("{pass}");
        }
        return ExitCode::SUCCESS;
    }
    let mut text = String::new();
    if std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut text)
        .is_err()
    {
        if options.host == WorkspaceHookHost::Antigravity {
            println!("{{}}");
        }
        return ExitCode::SUCCESS;
    }
    let Ok(input) = serde_json::from_str::<Value>(&text) else {
        if options.host == WorkspaceHookHost::Antigravity {
            println!("{{}}");
        }
        return ExitCode::SUCCESS;
    };
    // The folder date is the user's own calendar date (OV170-082). Reading the local offset
    // starts a short system command, so a tool call that writes nothing skips it.
    let writes = matches!(
        input["tool_name"].as_str(),
        Some("Write" | "Edit" | "NotebookEdit")
    ) || matches!(
        input["toolCall"]["name"].as_str(),
        Some(
            "write_file"
                | "edit_file"
                | "write_to_file"
                | "replace_file_content"
                | "multi_replace_file_content"
        )
    );
    let today = if writes || !matches!(event.as_str(), "pre-tool" | "answer") {
        local_today()
    } else {
        String::new()
    };
    let output = match (options.host, event.as_str()) {
        (WorkspaceHookHost::Claude, "session-start") => {
            session_start(&input, &options.user_root, &today)
        }
        (WorkspaceHookHost::Claude, "pre-tool") => pre_tool(&input, &options.user_root, &today),
        (WorkspaceHookHost::Claude, "answer") => answer::answer(&input, &options.user_root),
        (WorkspaceHookHost::Claude, "stop") => stop(&input, &options.user_root, &today),
        (WorkspaceHookHost::Claude, "session-end") => {
            session_end(&input, &options.user_root);
            None
        }
        (WorkspaceHookHost::Antigravity, "session-start") => Some(
            antigravity_session_start(&input, &options.user_root, &today)
                .unwrap_or_else(|| json!({})),
        ),
        (WorkspaceHookHost::Antigravity, "pre-tool") => Some(
            antigravity_pre_tool(&input, &options.user_root, &today).unwrap_or_else(|| {
                json!({"decision":"ask","reason":"Hive session workspace check passed; host permission review still applies"})
            }),
        ),
        (WorkspaceHookHost::Antigravity, "session-end") => {
            session_end(&input, &options.user_root);
            Some(json!({}))
        }
        _ => None,
    };
    if let Some(output) = output {
        println!("{output}");
    }
    ExitCode::SUCCESS
}

/// Folder listing kept from session start to session end (OV170-049).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionRecord {
    schema_version: u32,
    /// Folder whose direct items are compared.
    pub(super) folder: PathBuf,
    /// `home`, `workspace` or `pending` (rule 2 without an answer yet).
    rule: String,
    baseline: BTreeSet<String>,
    #[serde(default)]
    notified: BTreeSet<String>,
    /// The user's answer in this session that Hive could not save (OV170-319): follow it and do
    /// not ask again. Written only then, so other records stay readable by an older Hive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) unsaved_answer: Option<FolderChoice>,
}

fn session_id(input: &Value) -> Option<&str> {
    let id = input["session_id"]
        .as_str()
        .or_else(|| input["conversationId"].as_str())?;
    let valid = !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    valid.then_some(id)
}

fn record_relative(id: &str) -> String {
    format!("{SESSION_RECORDS}/{id}.json")
}

fn read_record(user_root: &Path, id: &str) -> Option<SessionRecord> {
    let path = user_root.join(record_relative(id));
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_RECORD_BYTES {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn save_record(user_root: &Path, id: &str, record: &SessionRecord) -> Option<PathBuf> {
    let bytes = serde_json::to_vec(record).ok()?;
    write_user_file(user_root, &record_relative(id), &bytes).ok()
}

/// This session's record while its folder still waits for a rule 2 answer.
pub(super) fn pending_record(input: &Value, user_root: &Path) -> Option<SessionRecord> {
    read_record(user_root, session_id(input)?).filter(|record| record.rule == "pending")
}

/// Best effort: a record that cannot be written changes nothing for the user.
pub(super) fn store_record(input: &Value, user_root: &Path, record: &SessionRecord) {
    if let Some(id) = session_id(input) {
        let _ = save_record(user_root, id, record);
    }
}

pub(super) fn hook_context(event: &str, text: &str) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}})
}

fn cwd(input: &Value) -> Option<PathBuf> {
    input["cwd"]
        .as_str()
        .or_else(|| input["workspacePaths"][0].as_str())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The backup folder as rule 1 names it: the earlier words unless the user chose another
/// folder (OV170-109).
fn backup_text(user_root: &Path) -> String {
    use crate::user_install::backup::{location, BackupLocation};
    location::guidance_text(
        &location::load_path(user_root).unwrap_or(BackupLocation::Default),
        false,
    )
}

fn session_start_text(
    input: &Value,
    user_root: &Path,
    today: &str,
    host: WorkspaceHookHost,
) -> Option<String> {
    let cwd = cwd(input)?;
    // A compaction starts the same session again; an answer Hive could not save still counts.
    let unsaved_answer = pending_record(input, user_root)
        .filter(|record| same_folder(&record.folder, &cwd))
        .and_then(|record| record.unsaved_answer);
    let choices = read_choices(user_root).unwrap_or_default();
    let decision = decide(&cwd, user_root, &choices);
    let (rule, text) = match &decision {
        Decision::Home => (
            "home",
            format!(
                "Hive session workspace, rule 1: this session started in the user home folder {home}. Do not ask. Create `{example}` for this task (pick a short name) and keep every new file and folder there. Editing existing files, dot-prefixed tool settings such as `~/.claude/`, `~/.gemini/`, and {backups} stay allowed. Hive refuses new files and folders directly under the home folder.",
                home = user_root.display(),
                backups = backup_text(user_root),
                example = user_root.join(WORKSPACE_DIR).join(format!("{today}-<short-name>")).display(),
            ),
        ),
        Decision::Recorded { folder, choice: FolderChoice::Workspace } => {
            let _ = exclude_workspace_in_git(folder);
            (
                "workspace",
                format!(
                    "Hive session workspace: the user chose a workspace folder for {folder}. Put results, scratch files and reports in `{example}`; edit the folder's existing files and sources where they are.",
                    folder = folder.display(),
                    example = folder.join(WORKSPACE_DIR).join(format!("{today}-<short-name>")).display(),
                ),
            )
        }
        Decision::Ask { folder } => (
            "pending",
            answer::ask_text(
                folder,
                unsaved_answer,
                host == WorkspaceHookHost::Claude,
                crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko,
            ),
        ),
        _ => return None,
    };
    if let (Some(id), Ok(baseline)) = (session_id(input), top_level_names(&cwd)) {
        let record = SessionRecord {
            schema_version: 1,
            folder: cwd.clone(),
            rule: rule.to_owned(),
            baseline,
            notified: BTreeSet::new(),
            unsaved_answer: unsaved_answer.filter(|_| rule == "pending"),
        };
        let _ = save_record(user_root, id, &record);
    }
    Some(text)
}

/// Session start: rule 1 context, rule 2 question or reminder, and the folder listing.
pub(crate) fn session_start(input: &Value, user_root: &Path, today: &str) -> Option<Value> {
    let text = with_monitor_line(
        session_start_text(input, user_root, today, WorkspaceHookHost::Claude),
        input,
        user_root,
    );
    let advice = usage_advice_line(input, user_root, SelectedHost::Claude);
    let mut output = hook_context("SessionStart", &joined(text, advice.clone())?);
    if let Some(advice) = advice {
        // `additionalContext` reaches only the model; the advice is for the person.
        output["systemMessage"] = json!(advice);
    }
    Some(output)
}

/// Add the stopped-usage-monitor line (#484, OV170-230) and the hosts the last update skipped
/// (OV170-260) or whose program is too old (OV170-248). Inside a `.hive/` project the
/// project-sync hook names them, so this hook stays
/// quiet there to avoid saying it twice.
fn with_monitor_line(text: Option<String>, input: &Value, user_root: &Path) -> Option<String> {
    let line = cwd(input)
        .filter(|cwd| crate::project_upgrade::project_root(cwd).is_none())
        .and_then(|_| {
            let korean =
                crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
            crate::user_install::user_edits::host_copies::keep_at_session_start(user_root);
            let lines = [
                crate::usage_monitor::stopped_monitor_line(user_root, korean),
                crate::user_install::pending_host::notice(user_root, korean),
                crate::host_update::session_start(user_root),
            ];
            let lines = lines.into_iter().flatten().collect::<Vec<_>>();
            (!lines.is_empty()).then(|| lines.join("\n"))
        });
    joined(text, line)
}

fn joined(text: Option<String>, line: Option<String>) -> Option<String> {
    match (text, line) {
        (Some(text), Some(line)) => Some(format!("{text}\n{line}")),
        (text, line) => text.or(line),
    }
}

/// What to do now with the usage that is left, when that advice changed (OV170-257). A
/// `.hive/` project gets it from the project-sync hook.
fn usage_advice_line(input: &Value, user_root: &Path, host: SelectedHost) -> Option<String> {
    cwd(input).filter(|cwd| crate::project_upgrade::project_root(cwd).is_none())?;
    crate::usage_tools::session_start_line(
        user_root,
        host,
        session_id(input),
        crate::usage_tools::now(),
    )
}

pub(crate) fn antigravity_session_start(
    input: &Value,
    user_root: &Path,
    today: &str,
) -> Option<Value> {
    let text = with_monitor_line(
        session_start_text(input, user_root, today, WorkspaceHookHost::Antigravity),
        input,
        user_root,
    );
    let text = joined(
        text,
        usage_advice_line(input, user_root, SelectedHost::Antigravity),
    )?;
    Some(json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]}))
}

pub(crate) fn antigravity_pre_tool(input: &Value, user_root: &Path, today: &str) -> Option<Value> {
    let cwd = cwd(input)?;
    if !is_user_home_session(&cwd, user_root) {
        return None;
    }
    let tool = &input["toolCall"];
    let args = &tool["args"];
    let targets: Vec<PathBuf> = match tool["name"].as_str()? {
        "write_file" | "edit_file" => vec![PathBuf::from(args["Path"].as_str()?)],
        "write_to_file" | "replace_file_content" | "multi_replace_file_content" => {
            vec![PathBuf::from(args["TargetFile"].as_str()?)]
        }
        "run_command" => {
            shell_targets::created_paths(args["CommandLine"].as_str()?, &cwd, user_root)
        }
        _ => return None,
    };
    let name =
        targets
            .iter()
            .find_map(|target| match home_write_verdict(&cwd, target, user_root) {
                WriteVerdict::Deny { name } => Some(name),
                WriteVerdict::Allow => None,
            })?;
    let stem = Path::new(&name)
        .file_stem()
        .map_or_else(|| name.clone(), |stem| stem.to_string_lossy().into_owned());
    let folder = workspace_dir(user_root, today, &stem)
        .unwrap_or_else(|_| user_root.join(WORKSPACE_DIR).join(format!("{today}-task")));
    let reason = format!(
        "Hive session workspace, rule 1: this session started in the user home folder, so `{name}` may not be created directly under it. Create it inside the task workspace folder instead, for example `{}`. Editing existing files, dot-prefixed tool settings and {} stay allowed.",
        folder.join(&name).display(),
        backup_text(user_root)
    );
    Some(json!({"decision": "deny", "reason": reason}))
}

/// `PreToolUse` for `Write|Edit|NotebookEdit|Bash|PowerShell`: rule 1 only.
pub(crate) fn pre_tool(input: &Value, user_root: &Path, today: &str) -> Option<Value> {
    let cwd = cwd(input)?;
    // Decide the session kind before reading the command: every shell call runs this hook, and
    // outside a home session there is nothing to check.
    if !is_user_home_session(&cwd, user_root) {
        return None;
    }
    let tool_input = &input["tool_input"];
    let targets: Vec<PathBuf> = match input["tool_name"].as_str()? {
        "Write" | "Edit" | "NotebookEdit" => vec![PathBuf::from(
            tool_input["file_path"]
                .as_str()
                .or_else(|| tool_input["notebook_path"].as_str())?,
        )],
        "Bash" | "PowerShell" => {
            shell_targets::created_paths(tool_input["command"].as_str()?, &cwd, user_root)
        }
        _ => return None,
    };
    let name =
        targets
            .iter()
            .find_map(|target| match home_write_verdict(&cwd, target, user_root) {
                WriteVerdict::Deny { name } => Some(name),
                WriteVerdict::Allow => None,
            })?;
    let stem = Path::new(&name)
        .file_stem()
        .map_or_else(|| name.clone(), |stem| stem.to_string_lossy().into_owned());
    let folder = workspace_dir(user_root, today, &stem)
        .unwrap_or_else(|_| user_root.join(WORKSPACE_DIR).join(format!("{today}-task")));
    let reason = format!(
        "Hive session workspace, rule 1: this session started in the user home folder, so `{name}` may not be created directly under it. Create it inside the task workspace folder instead, for example `{}`. Editing existing files, dot-prefixed tool settings and {} stay allowed.",
        folder.join(&name).display(),
        backup_text(user_root)
    );
    Some(json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
}

/// Turn end: tell the agent about new items once, so it can ask the user. Nothing is moved.
pub(crate) fn stop(input: &Value, user_root: &Path, today: &str) -> Option<Value> {
    if input["stop_hook_active"].as_bool() == Some(true) {
        return None;
    }
    let id = session_id(input)?;
    let mut record = read_record(user_root, id)?;
    let base = if record.rule == "home" {
        user_root.to_path_buf()
    } else {
        let choices = read_choices(user_root).unwrap_or_default();
        match decide(&record.folder, user_root, &choices) {
            Decision::Recorded {
                folder,
                choice: FolderChoice::Workspace,
            } => {
                if record.rule == "pending" {
                    "workspace".clone_into(&mut record.rule);
                }
                folder
            }
            Decision::Ask { .. } => return None,
            _ => {
                session_end(input, user_root);
                return None;
            }
        }
    };
    let current = top_level_names(&record.folder).ok()?;
    let known: BTreeSet<String> = record.baseline.union(&record.notified).cloned().collect();
    let new_items = reportable_new_items(&known, &current);
    if new_items.is_empty() {
        return None;
    }
    record.notified.extend(new_items.iter().cloned());
    save_record(user_root, id, &record)?;
    let workspace = base
        .join(WORKSPACE_DIR)
        .join(format!("{today}-<short-name>"));
    let reason = format!(
        "Hive session workspace check: these new items appeared directly in {folder} during this session: {items}. Tell the user and ask whether to move them into `{workspace}`. Do not move or delete anything without the user's answer.",
        folder = record.folder.display(),
        items = new_items.join(", "),
        workspace = workspace.display(),
    );
    Some(json!({"decision": "block", "reason": reason}))
}

/// Session end: remove this session's folder listing.
pub(crate) fn session_end(input: &Value, user_root: &Path) {
    if let Some(id) = session_id(input) {
        let path = user_root.join(record_relative(id));
        if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
#[path = "hook_tests.rs"]
mod tests;
