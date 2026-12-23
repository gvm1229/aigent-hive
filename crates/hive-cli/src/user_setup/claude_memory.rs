//! Recommended opt-out of Claude Code's own auto memory (OV170-076 S19, decision 27).
//!
//! Two memories drift apart: the same rule gets saved in Claude's memory files and in Hive
//! knowledge, and only one copy gets fixed. Setup therefore recommends keeping memory in Hive
//! only. Turning Claude's memory off changes only the documented `autoMemoryEnabled` member of
//! `<home>/.claude/settings.json`, only after the user approves the exact digest a preview
//! showed, and only after a verified backup in `<home>/hive-backups`. `revert` undoes Hive's
//! one edit from the host-settings ledger. Existing memory files are never read or deleted.
//! Codex and Antigravity are not changed automatically: their keys are shown as manual steps.
use crate::user_install::{
    open_user_root_for_setup, read_user_setup_file, replace_user_setup_file,
};
use crate::{emit_action_result, ActionResult, Evidence};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const SETTINGS_PATH: &str = ".claude/settings.json";
/// Earlier per-owner record path; never written, kept for the shared ledger reader.
const LEGACY_STATE_PATH: &str = ".hive/state/claude-memory-off.json";
/// The user's answer to the host-memory question, so it is asked only once.
pub(crate) const DECISION_PATH: &str = ".hive/state/host-memory.json";
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const KEY: &str = "autoMemoryEnabled";
const OPTION: &str = "--claude-memory-off";
const COMMAND: &str = "hive setup --scope user --section tools --claude-memory-off";
pub(crate) const OWNER: &str = "claude-memory-off";
const ACTION_NAME: &str = "SetClaudeMemory";

/// Why setup recommends turning host memory off. The decision record repeats each Korean
/// sentence word for word (checked by a test), so the screen and the document never disagree.
pub(crate) const REASONS_EN: [&str; 5] = [
    "Two memories save the same rule twice; when only one copy is fixed, they say different things. Claude memory covers one host and project, while Hive knowledge covers every selected host.",
    "Real case (2026-12-04): one approval rule was spread over three Claude memory files and Hive knowledge, and the agent asked for an approval it did not need.",
    "With memory off, everything is in one place: Hive's checks and save-time rule gate see all of it, and it stays the same when you switch hosts.",
    "With memory off, Claude no longer writes or loads its own memory notes. Existing files stay on disk, but Claude no longer reads them.",
    "If you keep it on, both memories keep growing and Hive cannot check Claude's memory by default.",
];
pub(crate) const REASONS_KO: [&str; 5] = [
    "기억하는 곳이 둘이면 같은 규칙이 양쪽에 따로 적히고, 한쪽만 고치면 서로 다른 말을 하게 되는 구조. Claude 메모리는 그 호스트·그 프로젝트에만, Hive 지식은 선택한 모든 호스트에 적용",
    "실제 사례(2026-12-04): 승인 규칙 하나가 Claude 메모리 파일 3개와 Hive 지식에 흩어져 에이전트가 필요 없는 승인을 질문",
    "끄면 기억이 한곳에 모여 Hive의 점검과 기록 관문이 전부를 확인하고, 호스트를 바꿔도 같은 기억 사용",
    "끄면 Claude의 자기 메모 새 기록·불러오기 중단. 기존 파일은 그대로 남지만 더는 읽히지 않는 상태",
    "그대로 두면 양쪽에 계속 쌓이고, Hive는 기본으로 Claude 메모리를 점검하지 못함",
];
/// Documented manual steps for hosts Hive does not change automatically.
pub(crate) const CODEX_MANUAL: &str =
    "Codex (per its documentation, not run by Hive): in ~/.codex/config.toml set [memories] use_memories = false and generate_memories = false, or turn off Settings > Personalization > Enable Codex memories. Hive does not change Codex settings automatically.";
/// What to do before turning memory off: memories that only Claude holds stop being read.
const BEFORE_APPLY: &str = "Before applying: Claude stops reading its existing memory files. Record any memo you want to keep in Hive knowledge first (`hive knowledge host-memory list` names the files; move only the memos the user picks); Claude's memory lives in .claude/projects/<project>/memory/.";
const MEMORY_DIR: &str = ".claude/projects";
pub(crate) const ANTIGRAVITY_MANUAL: &str =
    "Antigravity: no documented memory setting was found; Hive reports it as unsupported.";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MemoryRecord {
    schema_version: u32,
    /// Digest of the settings bytes before Hive's edit, or `absent`.
    original_digest: String,
    /// The edit Hive made, to undo it exactly while nothing else changed.
    #[serde(default)]
    splice: Option<super::host_settings_ledger::Splice>,
    /// Digest of the settings bytes that Hive wrote.
    applied_digest: String,
    /// The `autoMemoryEnabled` value before Hive's edit, if any.
    previous_value: Option<Value>,
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Decision {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claude: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Status,
    Preview,
    Apply,
    Decline,
    Revert,
}

struct Arguments {
    action: Action,
    confirm: Option<String>,
    root: PathBuf,
}

type Failure = (&'static str, String);

pub(crate) fn handles(arguments: &[String]) -> bool {
    arguments.iter().any(|argument| argument == OPTION)
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    let result = parse(arguments)
        .and_then(|arguments| execute(&arguments))
        .unwrap_or_else(|(code, message)| failure(code, &message));
    emit_action_result(&result)
}

fn parse(arguments: &[String]) -> Result<Arguments, Failure> {
    let (mut scope, mut section, mut action, mut confirm, mut root) =
        (None, None, None, None, None);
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
            OPTION => &mut action,
            "--confirm" => &mut confirm,
            "--user-root" => &mut root,
            "--output" if value == "json" => {
                index += 2;
                continue;
            }
            _ => return Err(input(format!("unknown Claude memory option: {option}"))),
        };
        if slot.replace(value).is_some() {
            return Err(input(format!("duplicate option: {option}")));
        }
        index += 2;
    }
    if scope.as_deref() != Some("user") || section.as_deref() != Some("tools") {
        return Err(input(
            "Claude memory is set with --scope user --section tools".to_owned(),
        ));
    }
    let action = match action.as_deref() {
        Some("status") => Action::Status,
        Some("preview") => Action::Preview,
        Some("apply") => Action::Apply,
        Some("decline") => Action::Decline,
        Some("revert") => Action::Revert,
        _ => {
            return Err(input(format!(
                "{OPTION} requires status, preview, apply, decline or revert"
            )))
        }
    };
    if action == Action::Apply && confirm.is_none() {
        return Err(input(
            "apply requires --confirm <approval_digest> from the preview".to_owned(),
        ));
    }
    if matches!(action, Action::Status | Action::Preview | Action::Decline) && confirm.is_some() {
        return Err(input(format!(
            "--confirm belongs to apply or revert, not {}",
            action_label(action)
        )));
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

const fn action_label(action: Action) -> &'static str {
    match action {
        Action::Status => "status",
        Action::Preview | Action::Apply => "apply",
        Action::Decline => "decline",
        Action::Revert => "revert",
    }
}

fn input(message: String) -> Failure {
    ("hive.input", message)
}

fn conflict(message: &str) -> Failure {
    ("hive.claude-memory-conflict", message.to_owned())
}

fn failure(code: &'static str, message: &str) -> ActionResult {
    let (status, exit_code) = if code == "hive.input" {
        ("error", 2)
    } else {
        ("blocked", 3)
    };
    ActionResult {
        schema_version: 1,
        action: ACTION_NAME,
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

fn success(code: &'static str, message: &str, data: Value) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: ACTION_NAME,
        status: "success",
        exit_code: 0,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

struct Settings {
    bytes: Option<Vec<u8>>,
    value: Option<Value>,
}

fn read_settings(root: &cap_std::fs::Dir) -> Result<Settings, Failure> {
    let bytes = read_user_setup_file(root, Path::new(SETTINGS_PATH), MAX_SETTINGS_BYTES)
        .map_err(|error| conflict(&error))?;
    let value = match &bytes {
        Some(bytes) => serde_json::from_slice::<Value>(bytes)
            .map_err(|_| conflict("Claude settings.json is not valid JSON; nothing changed"))?
            .as_object()
            .ok_or_else(|| conflict("Claude settings.json is not a JSON object"))?
            .get(KEY)
            .cloned(),
        None => None,
    };
    Ok(Settings { bytes, value })
}

fn read_record(root: &cap_std::fs::Dir) -> Result<Option<MemoryRecord>, Failure> {
    super::host_settings_ledger::read(root, OWNER, LEGACY_STATE_PATH)
        .map_err(|error| conflict(&error))?
        .map(|value| {
            serde_json::from_value::<MemoryRecord>(value)
                .map_err(|_| conflict("the Hive Claude memory record is damaged"))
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

fn write_record(root: &cap_std::fs::Dir, record: Option<&MemoryRecord>) -> Result<(), Failure> {
    let value = record
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| ("hive.internal", error.to_string()))?;
    super::host_settings_ledger::write(root, OWNER, LEGACY_STATE_PATH, value.as_ref())
        .map_err(|error| conflict(&error))
}

fn read_decision(root: &cap_std::fs::Dir) -> Result<(Option<Vec<u8>>, Decision), Failure> {
    let bytes = read_user_setup_file(root, Path::new(DECISION_PATH), 64 * 1024)
        .map_err(|error| conflict(&error))?;
    let decision = match &bytes {
        Some(bytes) => serde_json::from_slice(bytes)
            .map_err(|_| conflict("the Hive host-memory answer file is damaged"))?,
        None => Decision::default(),
    };
    Ok((bytes, decision))
}

/// U3 corpus test entry: the `schema_version` of the host-memory answer file under
/// `user_root`, read as setup reads it.
#[cfg(test)]
pub(crate) fn reads_decision(user_root: &Path) -> Result<u32, String> {
    let root = crate::user_install::open_user_root_for_setup(user_root)?;
    match read_decision(&root).map_err(|(_, message)| message)? {
        (Some(_), decision) => Ok(decision.schema_version),
        (None, _) => Err(format!("{DECISION_PATH} is missing")),
    }
}

fn write_decision(root: &cap_std::fs::Dir, answer: &str) -> Result<(), Failure> {
    let (before, mut decision) = read_decision(root)?;
    decision.schema_version = 1;
    decision.claude = Some(answer.to_owned());
    let mut after = serde_json::to_vec_pretty(&decision)
        .map_err(|error| ("hive.internal", error.to_string()))?;
    after.push(b'\n');
    if before.as_deref() == Some(after.as_slice()) {
        return Ok(());
    }
    replace_user_setup_file(
        root,
        Path::new(DECISION_PATH),
        before.as_deref(),
        Some(&after),
    )
    .map_err(|error| conflict(&error))
}

fn optional_digest(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| "absent".to_owned(), sha256_digest)
}

fn approval_digest(action: Action, before: Option<&[u8]>, after: Option<&[u8]>) -> String {
    sha256_digest(
        json!({
            "schema": "hive-claude-memory-off-v1",
            "action": action_label(action),
            "settings_path": SETTINGS_PATH,
            "before": optional_digest(before),
            "after": optional_digest(after),
        })
        .to_string()
        .as_bytes(),
    )
}

/// Whether Claude's auto memory is already off in the user settings.
fn is_off(value: Option<&Value>) -> bool {
    value == Some(&Value::Bool(false))
}

fn reasons() -> Value {
    json!({"en": REASONS_EN, "ko": REASONS_KO})
}

#[allow(clippy::too_many_lines)]
fn execute(arguments: &Arguments) -> Result<ActionResult, Failure> {
    let root = open_user_root_for_setup(&arguments.root).map_err(|error| conflict(&error))?;
    if arguments.action == Action::Decline {
        write_decision(&root, "keep")?;
        let mut result = success(
            "hive.claude-memory-kept",
            "Claude auto memory stays on as you chose; Hive will not ask again",
            json!({"answer": "keep", "decision_path": DECISION_PATH,
                   "manual_off": format!("{COMMAND} preview")}),
        );
        result.changed_paths = vec![DECISION_PATH.to_owned()];
        return Ok(result);
    }
    if !root.is_dir(".claude") {
        return Err(conflict(
            "Claude Code settings folder .claude was not found in the user root; start Claude Code once first",
        ));
    }
    let settings = read_settings(&root)?;
    let record = read_record(&root)?;
    if arguments.action == Action::Status {
        let (_, decision) = read_decision(&root)?;
        return Ok(success(
            "hive.claude-memory-status",
            "Claude auto memory state inspected",
            json!({
                "auto_memory_off": is_off(settings.value.as_ref()),
                "hive_owned": record.is_some(),
                "answer": decision.claude,
                "recommendation": "off",
                "reasons": reasons(),
                "codex": CODEX_MANUAL,
                "antigravity": ANTIGRAVITY_MANUAL,
            }),
        ));
    }
    let text = match settings.bytes.as_deref() {
        Some(bytes) => std::str::from_utf8(bytes)
            .map_err(|_| conflict("Claude settings.json is not UTF-8"))?
            .to_owned(),
        None => "{}\n".to_owned(),
    };
    let (after, record_change) = if arguments.action == Action::Revert {
        let record =
            record.ok_or_else(|| conflict("Hive has not turned off Claude auto memory"))?;
        let unchanged = optional_digest(settings.bytes.as_deref()) == record.applied_digest;
        let after = if unchanged && record.original_digest == "absent" {
            // Hive created the file and nothing else changed since: remove it again.
            None
        } else if let Some(original) = record
            .splice
            .as_ref()
            .filter(|_| unchanged)
            .and_then(|splice| splice.undo(&text))
            .filter(|original| optional_digest(Some(original.as_bytes())) == record.original_digest)
        {
            Some(original.into_bytes())
        } else if is_off(settings.value.as_ref()) {
            // Other settings changed since: restore only the member Hive set.
            Some(
                super::claude_statusline::splice_member(&text, KEY, record.previous_value.as_ref())
                    .map_err(|message| conflict(&message))?
                    .into_bytes(),
            )
        } else {
            return Err(conflict(
                "autoMemoryEnabled changed after Hive set it; edit it manually",
            ));
        };
        (after, None)
    } else {
        if is_off(settings.value.as_ref()) {
            write_decision(&root, "off")?;
            return Ok(success(
                "hive.claude-memory-off",
                "Claude auto memory is already off; memory stays in Hive knowledge",
                json!({"settings_path": SETTINGS_PATH, "hive_owned": record.is_some(),
                       "revert_command": record.as_ref().map(|_| format!("{COMMAND} revert"))}),
            ));
        }
        let after = super::claude_statusline::splice_member(&text, KEY, Some(&Value::Bool(false)))
            .map_err(|message| conflict(&message))?
            .into_bytes();
        let record = MemoryRecord {
            schema_version: 1,
            original_digest: optional_digest(settings.bytes.as_deref()),
            splice: settings.bytes.as_ref().map(|_| {
                super::host_settings_ledger::Splice::between(
                    &text,
                    std::str::from_utf8(&after).unwrap_or_default(),
                )
            }),
            applied_digest: sha256_digest(&after),
            previous_value: settings.value.clone(),
        };
        (Some(after), Some(record))
    };
    let digest = approval_digest(
        arguments.action,
        settings.bytes.as_deref(),
        after.as_deref(),
    );
    let label = action_label(arguments.action);
    let mut data = json!({
        "settings_path": SETTINGS_PATH,
        "action": label,
        "member": KEY,
        "current_value": settings.value,
        "proposed_value": if arguments.action == Action::Revert { record_change.as_ref().map(|_| Value::Null) } else { Some(Value::Bool(false)) },
        "before_digest": optional_digest(settings.bytes.as_deref()),
        "after_digest": optional_digest(after.as_deref()),
        "approval_digest": digest,
        "other_settings_preserved": true,
        "existing_memory_files": "never read or deleted",
        "revert_command": format!("{COMMAND} revert"),
        "backup_root": crate::user_install::backup::location::label(&root),
        "reasons": reasons(),
        "before_apply": BEFORE_APPLY,
        "memory_files_to_review": memory_file_count(&root),
    });
    let confirmed = arguments.action == Action::Apply
        || (arguments.action == Action::Revert && arguments.confirm.is_some());
    if !confirmed {
        let mut result = success(
            "hive.claude-memory-preview",
            &format!("preview only: show the change to the user and {label} only after approval; a verified backup is taken first"),
            data,
        );
        result.next_action = Some(format!("{COMMAND} {label} --confirm {digest}"));
        return Ok(result);
    }
    if arguments.confirm.as_deref() != Some(digest.as_str()) {
        return Err(conflict(
            "the approval digest does not match the current settings; run the preview again",
        ));
    }
    let backup = crate::user_install::backup::before_host_settings_change(
        &arguments.root,
        OWNER,
        SETTINGS_PATH,
    )
    .map_err(|error| conflict(&format!("{error}; nothing was changed")))?;
    if let Some(object) = data.as_object_mut() {
        object.insert(
            "backup".to_owned(),
            json!(backup
                .as_deref()
                .map(|path| path.to_string_lossy().replace('\\', "/"))),
        );
    }
    // Keep the revert record before the host file changes, so a failed write stays recoverable.
    if let Some(record) = &record_change {
        write_record(&root, Some(record))?;
    }
    replace_user_setup_file(
        &root,
        Path::new(SETTINGS_PATH),
        settings.bytes.as_deref(),
        after.as_deref(),
    )
    .map_err(|error| conflict(&error))?;
    let reverted = arguments.action == Action::Revert;
    if reverted {
        write_record(&root, None)?;
    }
    write_decision(&root, if reverted { "keep" } else { "off" })?;
    let mut result = success(
        if reverted {
            "hive.claude-memory-reverted"
        } else {
            "hive.claude-memory-off"
        },
        if reverted {
            "Claude auto memory setting is restored; start a new Claude Code session to apply"
        } else {
            "Claude auto memory is off; memory stays in Hive knowledge. Start a new Claude Code session to apply"
        },
        data,
    );
    result.changed_paths = vec![
        SETTINGS_PATH.to_owned(),
        super::host_settings_ledger::LEDGER_PATH.to_owned(),
        DECISION_PATH.to_owned(),
    ];
    result.evidence = vec![Evidence {
        kind: "file",
        locator: SETTINGS_PATH.to_owned(),
        digest: optional_digest(after.as_deref()),
    }];
    Ok(result)
}

/// Restore the earlier memory setting during `hive uninstall`. `Ok(false)`: nothing Hive owns.
pub(crate) fn revert_for_uninstall(user_root: &Path) -> Result<bool, String> {
    let root = open_user_root_for_setup(user_root)?;
    if read_record(&root)
        .map_err(|(_, message)| message)?
        .is_none()
        || !root.is_dir(".claude")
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

/// Whether the user still has to answer the host-memory question: Claude is installed, its auto
/// memory is not off, and no answer is saved. Any read failure counts as "not pending".
pub(crate) fn question_pending(user_root: &Path) -> bool {
    matches!(answer_state(user_root), Answer::Open(answer) if !matches!(answer.as_deref(), Some("off" | "keep")))
}

/// Whether the one session-start notice for existing installs is still due: nothing answered and
/// not yet announced. After [`mark_announced`] only setup or `status` brings the question back.
pub(crate) fn startup_notice_pending(user_root: &Path) -> bool {
    matches!(answer_state(user_root), Answer::Open(None))
}

/// Record that the session-start notice was shown, so it is shown only once (decision 27).
pub(crate) fn mark_announced(user_root: &Path) {
    if let Ok(root) = open_user_root_for_setup(user_root) {
        let _ = write_decision(&root, "asked");
    }
}

/// Whether the question applies, and the saved answer when it does.
enum Answer {
    /// No Claude install, memory already off, or an unreadable state.
    NotApplicable,
    /// Claude memory is on; the saved answer, if any.
    Open(Option<String>),
}

fn answer_state(user_root: &Path) -> Answer {
    let Ok(root) = open_user_root_for_setup(user_root) else {
        return Answer::NotApplicable;
    };
    if !root.is_dir(".claude") {
        return Answer::NotApplicable;
    }
    let (Ok(settings), Ok((_, decision))) = (read_settings(&root), read_decision(&root)) else {
        return Answer::NotApplicable;
    };
    if is_off(settings.value.as_ref()) {
        Answer::NotApplicable
    } else {
        Answer::Open(decision.claude)
    }
}

/// How many Claude memory files exist, by file name only (bodies are never read).
fn memory_file_count(root: &cap_std::fs::Dir) -> usize {
    let Ok(projects) = root.read_dir(MEMORY_DIR) else {
        return 0;
    };
    projects
        .filter_map(Result::ok)
        .filter_map(|project| {
            let name = project.file_name().to_string_lossy().into_owned();
            root.read_dir(format!("{MEMORY_DIR}/{name}/memory")).ok()
        })
        .map(|files| {
            files
                .filter_map(Result::ok)
                .filter(|file| file.file_name().to_string_lossy().ends_with(".md"))
                .count()
        })
        .sum()
}

/// Add the recommended host-memory question to a completed setup result (decision 27).
pub(crate) fn offer(root: &Path, result: &mut ActionResult) {
    let pending = question_pending(root);
    let Ok(dir) = open_user_root_for_setup(root) else {
        return;
    };
    if !dir.is_dir(".claude") {
        return;
    }
    let Ok(settings) = read_settings(&dir) else {
        return;
    };
    if let Some(data) = result.data.get_or_insert_with(|| json!({})).as_object_mut() {
        data.insert(
            "host_memory".to_owned(),
            json!({
                "question_pending": pending,
                "claude_auto_memory_off": is_off(settings.value.as_ref()),
                "before_apply": BEFORE_APPLY,
                "memory_files_to_review": memory_file_count(&dir),
                "choices": [
                    {"id": "off", "recommended": true, "command": format!("{COMMAND} preview")},
                    {"id": "keep", "recommended": false, "command": format!("{COMMAND} decline")},
                ],
                "reasons": reasons(),
                "codex": CODEX_MANUAL,
                "antigravity": ANTIGRAVITY_MANUAL,
            }),
        );
    }
    if pending && result.next_action.is_none() {
        result.next_action = Some(format!(
            "ask once with the reasons in data.host_memory: turn Claude auto memory off (recommended, {COMMAND} preview) or keep it ({COMMAND} decline)"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::{execute, question_pending, Action, Arguments, REASONS_KO};
    use std::fs;

    fn args(root: &std::path::Path, action: Action, confirm: Option<String>) -> Arguments {
        Arguments {
            action,
            confirm,
            root: root.to_path_buf(),
        }
    }

    fn user_root() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temp");
        fs::create_dir_all(root.path().join(".claude")).expect("claude");
        fs::create_dir_all(root.path().join(".hive/state")).expect("state");
        root
    }

    #[test]
    fn preview_apply_and_revert_touch_only_the_memory_member() {
        let root = user_root();
        let original =
            "{\n  \"model\": \"opus\",\n  \"permissions\": {\"deny\": [\"Bash(rm:*)\"]}\n}\n";
        fs::write(root.path().join(".claude/settings.json"), original).expect("settings");
        assert!(question_pending(root.path()));

        let preview = execute(&args(root.path(), Action::Preview, None)).expect("preview");
        assert_eq!(preview.code, "hive.claude-memory-preview");
        assert_eq!(
            fs::read_to_string(root.path().join(".claude/settings.json")).expect("read"),
            original,
            "preview changes nothing"
        );
        let digest = preview.data.as_ref().expect("data")["approval_digest"]
            .as_str()
            .expect("digest")
            .to_owned();
        assert!(execute(&args(
            root.path(),
            Action::Apply,
            Some("sha256:wrong".to_owned())
        ))
        .is_err());

        let applied = execute(&args(root.path(), Action::Apply, Some(digest))).expect("apply");
        assert_eq!(applied.code, "hive.claude-memory-off");
        let written = fs::read_to_string(root.path().join(".claude/settings.json")).expect("read");
        let value: serde_json::Value = serde_json::from_str(&written).expect("json");
        assert_eq!(value["autoMemoryEnabled"], false);
        assert_eq!(value["model"], "opus");
        assert_eq!(value["permissions"]["deny"][0], "Bash(rm:*)");
        assert!(
            written.starts_with("{\n  \"model\": \"opus\""),
            "other bytes kept"
        );
        let backup = applied.data.as_ref().expect("data")["backup"]
            .as_str()
            .expect("backup");
        assert!(backup.starts_with("hive-backups/claude-memory-off-"));
        assert!(!question_pending(root.path()), "answered");

        let revert = execute(&args(root.path(), Action::Revert, None)).expect("revert preview");
        let digest = revert.data.as_ref().expect("data")["approval_digest"]
            .as_str()
            .expect("digest")
            .to_owned();
        execute(&args(root.path(), Action::Revert, Some(digest))).expect("revert");
        assert_eq!(
            fs::read_to_string(root.path().join(".claude/settings.json")).expect("read"),
            original,
            "exact original bytes restored"
        );
        assert!(
            !question_pending(root.path()),
            "revert counts as keeping it"
        );
    }

    #[test]
    fn startup_notice_is_due_once_and_setup_still_asks() {
        let root = user_root();
        fs::write(root.path().join(".claude/settings.json"), "{}\n").expect("settings");
        fs::create_dir_all(root.path().join(".claude/projects/demo/memory")).expect("memory");
        fs::write(
            root.path().join(".claude/projects/demo/memory/MEMORY.md"),
            "x",
        )
        .expect("memo");
        assert!(super::startup_notice_pending(root.path()));
        super::mark_announced(root.path());
        assert!(
            !super::startup_notice_pending(root.path()),
            "announced once"
        );
        assert!(
            question_pending(root.path()),
            "setup still asks until off or keep"
        );
        let preview = execute(&args(root.path(), Action::Preview, None)).expect("preview");
        let data = preview.data.expect("data");
        assert_eq!(data["memory_files_to_review"], 1);
        assert!(data["before_apply"]
            .as_str()
            .expect("text")
            .contains("Hive knowledge first"));
    }

    #[test]
    fn revert_restores_an_explicit_true_and_a_missing_file() {
        for original in [
            None,
            Some("{\"autoMemoryEnabled\": true, \"model\": \"opus\"}\n"),
        ] {
            let root = user_root();
            if let Some(text) = original {
                fs::write(root.path().join(".claude/settings.json"), text).expect("settings");
            }
            let preview = execute(&args(root.path(), Action::Preview, None)).expect("preview");
            let digest = preview.data.as_ref().expect("data")["approval_digest"]
                .as_str()
                .expect("digest")
                .to_owned();
            execute(&args(root.path(), Action::Apply, Some(digest))).expect("apply");
            let revert = execute(&args(root.path(), Action::Revert, None)).expect("revert preview");
            let digest = revert.data.as_ref().expect("data")["approval_digest"]
                .as_str()
                .expect("digest")
                .to_owned();
            execute(&args(root.path(), Action::Revert, Some(digest))).expect("revert");
            let path = root.path().join(".claude/settings.json");
            match original {
                None => assert!(!path.exists(), "a file Hive created is removed again"),
                Some(text) => assert_eq!(fs::read_to_string(path).expect("read"), text),
            }
        }
    }

    #[test]
    fn revert_after_another_edit_restores_only_the_memory_member() {
        let root = user_root();
        fs::write(
            root.path().join(".claude/settings.json"),
            "{\"model\": \"opus\"}\n",
        )
        .expect("settings");
        let preview = execute(&args(root.path(), Action::Preview, None)).expect("preview");
        let digest = preview.data.as_ref().expect("data")["approval_digest"]
            .as_str()
            .expect("digest")
            .to_owned();
        execute(&args(root.path(), Action::Apply, Some(digest))).expect("apply");
        let path = root.path().join(".claude/settings.json");
        let edited = fs::read_to_string(&path)
            .expect("read")
            .replace("\"opus\"", "\"sonnet\"");
        fs::write(&path, edited).expect("user edit");
        let revert = execute(&args(root.path(), Action::Revert, None)).expect("revert preview");
        let digest = revert.data.as_ref().expect("data")["approval_digest"]
            .as_str()
            .expect("digest")
            .to_owned();
        execute(&args(root.path(), Action::Revert, Some(digest))).expect("revert");
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(value["model"], "sonnet", "the user's later edit stays");
        assert!(value.get("autoMemoryEnabled").is_none());
    }

    #[test]
    fn decline_saves_the_answer_without_touching_settings() {
        let root = user_root();
        let original = "{\"model\": \"opus\"}\n";
        fs::write(root.path().join(".claude/settings.json"), original).expect("settings");
        let kept = execute(&args(root.path(), Action::Decline, None)).expect("decline");
        assert_eq!(kept.code, "hive.claude-memory-kept");
        assert_eq!(
            fs::read_to_string(root.path().join(".claude/settings.json")).expect("read"),
            original
        );
        assert!(!question_pending(root.path()));
    }

    #[test]
    fn already_off_or_missing_claude_is_not_a_pending_question() {
        let root = user_root();
        fs::write(
            root.path().join(".claude/settings.json"),
            "{\"autoMemoryEnabled\": false}\n",
        )
        .expect("settings");
        assert!(!question_pending(root.path()));
        let empty = tempfile::tempdir().expect("temp");
        assert!(!question_pending(empty.path()));
    }

    #[test]
    fn decision_record_repeats_every_reason_word_for_word() {
        let record = include_str!("../../../../docs/decisions/host-memory-off.md");
        for reason in REASONS_KO {
            assert!(
                record.contains(reason),
                "missing in the decision record: {reason}"
            );
        }
    }
}
