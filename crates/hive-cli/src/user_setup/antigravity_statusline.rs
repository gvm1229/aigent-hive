//! Consented Antigravity CLI status-line connection for usage measurement (0.17.0).
//!
//! Antigravity subscription usage is readable only from Antigravity CLI's own `statusLine`
//! callback (no third-party reader such as `CodexBar` is permitted). This module changes only the
//! `statusLine` member of `<home>/.gemini/antigravity-cli/settings.json`, and only after
//! the user approves the exact digest that a preview showed. An existing status-line command
//! keeps running: Hive passes the same input through to it. Other settings bytes stay unchanged,
//! and `revert` restores the previous state from a Hive-owned ledger record.
use super::claude_statusline::splice_status_line;
use crate::{emit_action_result, ActionResult, Evidence};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const SETTINGS_PATH: &str = ".gemini/antigravity-cli/settings.json";
const STATE_PATH: &str = ".hive/state/antigravity-statusline.json";
const OWNER: &str = "antigravity-statusline";
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const CAPTURE_COMMAND: &str = "hive usage statusline --host antigravity";
const PREVIEW_COMMAND: &str =
    "hive setup --scope user --section usage --antigravity-statusline preview";
const IDE_LIMIT: &str = "Antigravity IDE desktop sessions do not run CLI statusLine callbacks; measurements arrive from Antigravity CLI (`agy`) sessions, and IDE sessions continue with the missing-measurement warning";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ConnectionRecord {
    schema_version: u32,
    #[serde(default)]
    original_digest: Option<String>,
    #[serde(default)]
    splice: Option<super::host_settings_ledger::Splice>,
    applied_digest: String,
    previous_status_line: Option<Value>,
    connected_status_line: Value,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Preview,
    Apply,
    Revert,
}

struct Arguments {
    action: Action,
    confirm: Option<String>,
    root: PathBuf,
}

pub(crate) fn handles(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|argument| argument == "--antigravity-statusline")
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    let result = parse(arguments)
        .and_then(|arguments| execute(&arguments))
        .unwrap_or_else(|(code, message)| failure(code, &message));
    emit_action_result(&result)
}

type Failure = (&'static str, String);

fn parse(arguments: &[String]) -> Result<Arguments, Failure> {
    let mut scope = None;
    let mut section = None;
    let mut action = None;
    let mut confirm = None;
    let mut root = None;
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let value = arguments
            .get(index + 1)
            .filter(|value| !value.starts_with("--"))
            .cloned()
            .ok_or_else(|| input(format!("missing value for {option}")))?;
        let slot = match option {
            "--scope" => &mut scope,
            "--section" => &mut section,
            "--antigravity-statusline" => &mut action,
            "--confirm" => &mut confirm,
            "--user-root" => &mut root,
            "--output" if value == "json" => {
                index += 2;
                continue;
            }
            _ => return Err(input(format!("unknown status-line option: {option}"))),
        };
        if slot.replace(value).is_some() {
            return Err(input(format!("duplicate option: {option}")));
        }
        index += 2;
    }
    if scope.as_deref() != Some("user") || section.as_deref() != Some("usage") {
        return Err(input(
            "the Antigravity status line is set up with --scope user --section usage".to_owned(),
        ));
    }
    let action = match action.as_deref() {
        Some("preview") => Action::Preview,
        Some("apply") => Action::Apply,
        Some("revert") => Action::Revert,
        _ => {
            return Err(input(
                "--antigravity-statusline requires preview, apply or revert".to_owned(),
            ))
        }
    };
    if action == Action::Apply && confirm.is_none() {
        return Err(input(
            "apply requires --confirm <approval_digest> from the preview".to_owned(),
        ));
    }
    if action == Action::Preview && confirm.is_some() {
        return Err(input(
            "preview never changes settings; use apply --confirm".to_owned(),
        ));
    }
    let root = match root {
        Some(root) => PathBuf::from(root),
        None => {
            crate::user_install::resolve_user_root_path().map_err(|error| ("hive.input", error))?
        }
    };
    Ok(Arguments {
        action,
        confirm,
        root,
    })
}

fn input(message: String) -> Failure {
    ("hive.input", message)
}

fn conflict(message: &str) -> Failure {
    ("hive.antigravity-statusline-conflict", message.to_owned())
}

fn failure(code: &'static str, message: &str) -> ActionResult {
    let (status, exit_code) = if code == "hive.input" {
        ("error", 2)
    } else {
        ("blocked", 3)
    };
    ActionResult {
        schema_version: 1,
        action: "ConnectAntigravityStatusLine",
        status,
        exit_code,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

fn is_connected(status_line: Option<&Value>) -> bool {
    status_line
        .and_then(|value| value.get("command"))
        .and_then(Value::as_str)
        .is_some_and(|command| command.starts_with(CAPTURE_COMMAND))
}

fn connected_value(previous: Option<&Value>) -> Result<Value, Failure> {
    let Some(previous) = previous else {
        return Ok(json!({
            "type": "command",
            "command": CAPTURE_COMMAND,
            "stack_with_default": true,
        }));
    };
    let command = previous
        .get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.trim().is_empty())
        .ok_or_else(|| {
            conflict("the existing statusLine has no command to keep; edit it manually first")
        })?;
    let mut value = previous.clone();
    value["type"] = json!("command");
    value["command"] = json!(format!("{CAPTURE_COMMAND} --pass-through | {command}"));
    Ok(value)
}

struct Settings {
    bytes: Option<Vec<u8>>,
    status_line: Option<Value>,
}

fn read_settings(root: &cap_std::fs::Dir) -> Result<Settings, Failure> {
    let bytes = crate::user_install::read_user_setup_file(
        root,
        Path::new(SETTINGS_PATH),
        MAX_SETTINGS_BYTES,
    )
    .map_err(|error| conflict(&error))?;
    let status_line = match &bytes {
        Some(bytes) => {
            let value = serde_json::from_slice::<Value>(bytes).map_err(|_| {
                conflict("Antigravity CLI settings.json is not valid JSON; nothing changed")
            })?;
            let object = value
                .as_object()
                .ok_or_else(|| conflict("Antigravity CLI settings.json is not a JSON object"))?;
            object.get("statusLine").cloned()
        }
        None => None,
    };
    Ok(Settings { bytes, status_line })
}

fn read_record(root: &cap_std::fs::Dir) -> Result<Option<ConnectionRecord>, Failure> {
    super::host_settings_ledger::read(root, OWNER, STATE_PATH)
        .map_err(|error| conflict(&error))?
        .map(|value| {
            serde_json::from_value::<ConnectionRecord>(value)
                .map_err(|_| conflict("the Hive status-line record is damaged"))
        })
        .transpose()
}

/// U3 corpus test entry: the `schema_version` of this owner's record, read as setup reads it.
#[cfg(test)]
pub(super) fn reads_record(root: &cap_std::fs::Dir) -> Result<Option<u32>, String> {
    read_record(root)
        .map(|record| record.map(|record| record.schema_version))
        .map_err(|(_, message)| message)
}

fn write_record(root: &cap_std::fs::Dir, record: Option<&ConnectionRecord>) -> Result<(), Failure> {
    let value = record
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| ("hive.internal", error.to_string()))?;
    super::host_settings_ledger::write(root, OWNER, STATE_PATH, value.as_ref())
        .map_err(|error| conflict(&error))
}

/// Restore the previous status line during `hive uninstall`. `Ok(false)`: nothing Hive owns.
pub(crate) fn revert_for_uninstall(user_root: &Path) -> Result<bool, String> {
    let root = crate::user_install::open_user_root_for_setup(user_root)?;
    if read_record(&root)
        .map_err(|(_, message)| message)?
        .is_none()
        || !root.is_dir(".gemini")
    {
        return Ok(false);
    }
    let mut arguments = Arguments {
        action: Action::Revert,
        confirm: None,
        root: user_root.to_path_buf(),
    };
    let preview = execute(&arguments).map_err(|(_, message)| message)?;
    arguments.confirm = preview
        .data
        .as_ref()
        .and_then(|data| data["approval_digest"].as_str())
        .map(str::to_owned);
    execute(&arguments).map_err(|(_, message)| message)?;
    Ok(true)
}

fn optional_digest(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| "absent".to_owned(), sha256_digest)
}

fn approval_digest(action: Action, before: Option<&[u8]>, after: Option<&[u8]>) -> String {
    sha256_digest(
        json!({
            "schema": "hive-antigravity-statusline-v1",
            "action": if action == Action::Revert {"revert"} else {"apply"},
            "settings_path": SETTINGS_PATH,
            "before": optional_digest(before),
            "after": optional_digest(after),
        })
        .to_string()
        .as_bytes(),
    )
}

#[allow(clippy::too_many_lines)]
fn execute(arguments: &Arguments) -> Result<ActionResult, Failure> {
    let root = crate::user_install::open_user_root_for_setup(&arguments.root)
        .map_err(|error| conflict(&error))?;
    if !root.is_dir(".gemini") {
        return Err(conflict(
            "Antigravity settings folder .gemini was not found in the user root; start Antigravity once first",
        ));
    }
    let settings = read_settings(&root)?;
    let record = read_record(&root)?;
    let (after, record_change, summary) = if arguments.action == Action::Revert {
        let record =
            record.ok_or_else(|| conflict("Hive has not connected the Antigravity status line"))?;
        let current = settings.bytes.as_deref();
        let unchanged = optional_digest(current) == record.applied_digest;
        let after = if unchanged && record.original_digest.as_deref() == Some("absent") {
            None
        } else if let Some(original) = record
            .splice
            .as_ref()
            .filter(|_| unchanged)
            .and_then(|splice| splice.undo(std::str::from_utf8(current.unwrap_or_default()).ok()?))
            .filter(|text| Some(optional_digest(Some(text.as_bytes()))) == record.original_digest)
        {
            Some(original.into_bytes())
        } else if settings.status_line.as_ref() == Some(&record.connected_status_line) {
            let text = std::str::from_utf8(current.unwrap_or_default())
                .map_err(|_| conflict("Antigravity CLI settings.json is not UTF-8"))?;
            Some(
                splice_status_line(text, record.previous_status_line.as_ref())
                    .map_err(|message| conflict(&message))?
                    .into_bytes(),
            )
        } else {
            return Err(conflict(
                "the statusLine changed after Hive connected it; revert it manually",
            ));
        };
        (after, None, record.previous_status_line)
    } else {
        if is_connected(settings.status_line.as_ref()) {
            return Ok(ActionResult {
                schema_version: 1,
                action: "ConnectAntigravityStatusLine",
                status: "success",
                exit_code: 0,
                code: "hive.antigravity-statusline-connected",
                message: "the Antigravity CLI status line already records usage for Hive"
                    .to_owned(),
                changed_paths: Vec::new(),
                evidence: Vec::new(),
                next_action: None,
                data: Some(json!({
                    "settings_path": SETTINGS_PATH,
                    "status_line": settings.status_line,
                    "revert_command": "hive setup --scope user --section usage --antigravity-statusline revert",
                    "ide_limit": IDE_LIMIT,
                })),
            });
        }
        let connected = connected_value(settings.status_line.as_ref())?;
        let text = match settings.bytes.as_deref() {
            Some(bytes) => std::str::from_utf8(bytes)
                .map_err(|_| conflict("Antigravity CLI settings.json is not UTF-8"))?
                .to_owned(),
            None => "{}\n".to_owned(),
        };
        let after = splice_status_line(&text, Some(&connected))
            .map_err(|message| conflict(&message))?
            .into_bytes();
        let record = ConnectionRecord {
            schema_version: 2,
            original_digest: Some(optional_digest(settings.bytes.as_deref())),
            splice: settings.bytes.as_ref().map(|_| {
                super::host_settings_ledger::Splice::between(
                    &text,
                    std::str::from_utf8(&after).unwrap_or_default(),
                )
            }),
            applied_digest: sha256_digest(&after),
            previous_status_line: settings.status_line.clone(),
            connected_status_line: connected.clone(),
        };
        (Some(after), Some(record), Some(connected))
    };
    let digest = approval_digest(
        arguments.action,
        settings.bytes.as_deref(),
        after.as_deref(),
    );
    let action_name = if arguments.action == Action::Revert {
        "revert"
    } else {
        "apply"
    };
    let data = json!({
        "settings_path": SETTINGS_PATH,
        "action": action_name,
        "current_status_line": settings.status_line,
        "proposed_status_line": summary,
        "chains_existing_command": arguments.action != Action::Revert && settings.status_line.is_some(),
        "before_digest": optional_digest(settings.bytes.as_deref()),
        "after_digest": optional_digest(after.as_deref()),
        "approval_digest": digest,
        "other_settings_preserved": true,
        "revert_command": "hive setup --scope user --section usage --antigravity-statusline revert",
        "ide_limit": IDE_LIMIT,
    });
    let confirmed = arguments.action == Action::Apply
        || (arguments.action == Action::Revert && arguments.confirm.is_some());
    if !confirmed {
        return Ok(ActionResult {
            schema_version: 1,
            action: "ConnectAntigravityStatusLine",
            status: "success",
            exit_code: 0,
            code: "hive.antigravity-statusline-preview",
            message: format!(
                "preview only: show the proposed statusLine to the user and {action_name} only after approval"
            ),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: Some(format!(
                "hive setup --scope user --section usage --antigravity-statusline {action_name} --confirm {digest}"
            )),
            data: Some(data),
        });
    }
    if arguments.confirm.as_deref() != Some(digest.as_str()) {
        return Err(conflict(
            "the approval digest does not match the current settings; run the preview again",
        ));
    }
    if let Some(record) = &record_change {
        write_record(&root, Some(record))?;
    }
    crate::user_install::replace_user_setup_file(
        &root,
        Path::new(SETTINGS_PATH),
        settings.bytes.as_deref(),
        after.as_deref(),
    )
    .map_err(|error| conflict(&error))?;
    if arguments.action == Action::Revert {
        write_record(&root, None)?;
    }
    Ok(ActionResult {
        schema_version: 1,
        action: "ConnectAntigravityStatusLine",
        status: "success",
        exit_code: 0,
        code: if arguments.action == Action::Revert {
            "hive.antigravity-statusline-reverted"
        } else {
            "hive.antigravity-statusline-connected"
        },
        message: if arguments.action == Action::Revert {
            "the previous Antigravity CLI status line is restored".to_owned()
        } else {
            "the Antigravity CLI status line now records usage for Hive; the first measurement arrives after the next Antigravity CLI response".to_owned()
        },
        changed_paths: vec![
            SETTINGS_PATH.to_owned(),
            super::host_settings_ledger::LEDGER_PATH.to_owned(),
        ],
        evidence: vec![Evidence {
            kind: "file",
            locator: SETTINGS_PATH.to_owned(),
            digest: optional_digest(after.as_deref()),
        }],
        next_action: None,
        data: Some(data),
    })
}

/// Add the connection offer to a completed usage-section result when Antigravity is not connected.
pub(crate) fn offer(root: &Path, result: &mut ActionResult) {
    let Ok(dir) = crate::user_install::open_user_root_for_setup(root) else {
        return;
    };
    if !dir.is_dir(".gemini") {
        return;
    }
    let Ok(settings) = read_settings(&dir) else {
        return;
    };
    let connected = is_connected(settings.status_line.as_ref());
    if let Some(data) = result.data.get_or_insert_with(|| json!({})).as_object_mut() {
        data.insert(
            "antigravity_statusline".to_owned(),
            json!({
                "connected": connected,
                "preview_command": PREVIEW_COMMAND,
                "reason": "Antigravity usage is measurable only from the Antigravity CLI status-line input",
                "ide_limit": IDE_LIMIT,
            }),
        );
    }
    if !connected && result.next_action.is_none() {
        result.next_action = Some(format!(
            "to measure Antigravity CLI usage, review the status-line connection: {PREVIEW_COMMAND}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn run_args(
        root: &Path,
        action: Action,
        confirm: Option<&str>,
    ) -> Result<ActionResult, Failure> {
        execute(&Arguments {
            action,
            confirm: confirm.map(str::to_owned),
            root: root.to_path_buf(),
        })
    }

    #[test]
    fn preview_apply_and_revert_create_and_remove_antigravity_settings_file() {
        let user = tempdir().expect("tempdir");
        fs::create_dir_all(user.path().join(".gemini")).expect("gemini dir");
        let preview = run_args(user.path(), Action::Preview, None).expect("preview");
        assert_eq!(preview.code, "hive.antigravity-statusline-preview");
        let digest = preview.data.as_ref().unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        let applied = run_args(user.path(), Action::Apply, Some(&digest)).expect("apply");
        assert_eq!(applied.code, "hive.antigravity-statusline-connected");
        let settings_path = user.path().join(SETTINGS_PATH);
        let written: Value =
            serde_json::from_slice(&fs::read(&settings_path).expect("settings")).expect("json");
        assert_eq!(written["statusLine"]["command"], CAPTURE_COMMAND);
        assert_eq!(written["statusLine"]["stack_with_default"], true);
        assert!(revert_for_uninstall(user.path()).expect("uninstall revert"));
        assert!(!settings_path.exists());
    }

    #[test]
    fn apply_chains_existing_command_and_preserves_other_settings_bytes() {
        let user = tempdir().expect("tempdir");
        let dir = user.path().join(".gemini/antigravity-cli");
        fs::create_dir_all(&dir).expect("cli dir");
        let original = "{\n    \"theme\": \"dark\",\n    \"statusLine\": {\"type\": \"command\", \"command\": \"my-line.sh\", \"stack_with_default\": true}\n}\n";
        fs::write(dir.join("settings.json"), original).expect("seed");
        let preview = run_args(user.path(), Action::Preview, None).expect("preview");
        let digest = preview.data.as_ref().unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        run_args(user.path(), Action::Apply, Some(&digest)).expect("apply");
        let after = fs::read_to_string(dir.join("settings.json")).expect("after");
        assert!(after.starts_with("{\n    \"theme\": \"dark\",\n    \"statusLine\": "));
        let parsed: Value = serde_json::from_str(&after).expect("json");
        assert_eq!(
            parsed["statusLine"]["command"],
            format!("{CAPTURE_COMMAND} --pass-through | my-line.sh")
        );
        assert_eq!(parsed["statusLine"]["stack_with_default"], true);
        let revert_preview = run_args(user.path(), Action::Revert, None).expect("revert preview");
        let revert_digest = revert_preview.data.as_ref().unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        run_args(user.path(), Action::Revert, Some(&revert_digest)).expect("revert");
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).expect("restored"),
            original
        );
    }
}
