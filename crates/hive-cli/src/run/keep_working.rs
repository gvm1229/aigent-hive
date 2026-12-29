//! Keep a session from resting while its own plan still has work that can start (OV170-468).
//!
//! The first `hive run open-work` of a session remembers the plan and the record it named. From
//! then on the host's `Stop` hook runs the same check at the end of every turn: work left keeps
//! the turn going with the list, and nothing else does. The user's approval of this exception and
//! its limits are in docs/architecture/hook-consent.md.
//!
//! It gives way at once when the user interrupts (hosts run no `Stop` hook then), when the agent
//! passes on the user's word to stop (`--off`), when the usage monitor asks to wrap up, when the
//! same list came back unchanged, after a few rounds, and on any failure of its own. It reads the
//! session id and the folder of the hook input only, never the conversation.

use super::{open_work, parse_options, required, AdapterError};
use crate::user_setup::InterfaceLanguage;
use crate::ActionResult;
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const OFF_SWITCH: &str = "HIVE_OPEN_WORK_HOOK";
const RECORDS: &str = ".hive/runtime/open-work";
const MAX_STDIN_BYTES: u64 = 1024 * 1024;
const MAX_RECORDS: usize = 256;
/// A session that old has another task now, or none.
const RECORD_LIFE: Duration = Duration::from_hours(14 * 24);
/// Rounds of one turn: with the same list, and at all.
const MAX_SAME: u32 = 2;
const MAX_ROUNDS: u32 = 6;

/// What one session said it works on.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Watched {
    schema_version: u32,
    plan: PathBuf,
    record: PathBuf,
    /// Rounds this turn went on, and how often the last list came back.
    rounds: u32,
    same: u32,
    /// Digest of the last list.
    list: String,
}

fn user_root() -> Option<PathBuf> {
    crate::user_install::resolve_user_root_path()
        .ok()
        .filter(|root| root.join(".hive").is_dir())
}

fn relative(session: &str) -> String {
    format!(
        "{RECORDS}/{}.json",
        &sha256_digest(session.as_bytes())[7..39]
    )
}

fn load(user_root: &Path, session: &str) -> Option<Watched> {
    let path = user_root.join(relative(session));
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed();
    if age.is_ok_and(|age| age > RECORD_LIFE) {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn save(user_root: &Path, session: &str, watched: &Watched) -> bool {
    let Ok(bytes) = serde_json::to_vec(watched) else {
        return false;
    };
    crate::workspace::write_user_file(user_root, &relative(session), &bytes).is_ok()
}

/// Remember what the calling session works on. A failure only means that nothing is watched.
pub(super) fn watch(plan: &Path, record: &Path) -> bool {
    let (Some(user_root), Some(session)) = (user_root(), crate::session::calling_session()) else {
        return false;
    };
    let (Ok(plan), Ok(record)) = (std::path::absolute(plan), std::path::absolute(record)) else {
        return false;
    };
    let before = load(&user_root, &session);
    if before
        .as_ref()
        .is_some_and(|before| before.plan == plan && before.record == record)
    {
        return true;
    }
    let saved = save(
        &user_root,
        &session,
        &Watched {
            schema_version: 1,
            plan,
            record,
            rounds: 0,
            same: 0,
            list: String::new(),
        },
    );
    prune(&user_root.join(RECORDS));
    saved
}

fn prune(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort();
    let old = files.len().saturating_sub(MAX_RECORDS);
    for (_, path) in &files[..old] {
        let _ = fs::remove_file(path);
    }
}

/// `hive run open-work --off --reason "<the user's words>"`: stop watching this session.
pub(super) fn off(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let options = parse_options(arguments, &["--reason"])?;
    let reason = required(&options, "--reason")?;
    if reason.trim().is_empty() {
        return Err(AdapterError::Input(
            "--reason needs the user's words, or that the work is over".to_owned(),
        ));
    }
    let session = crate::session::calling_session().ok_or_else(|| {
        AdapterError::Unsupported("this command got no session id from its host".to_owned())
    })?;
    let root = user_root()
        .ok_or_else(|| AdapterError::Input("no Hive setup in this user root".to_owned()))?;
    match fs::remove_file(root.join(relative(&session))) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(AdapterError::Internal(format!("cannot stop: {error}"))),
    }
    let message = if korean() {
        "이 세션은 이제 할 일이 남아도 쉴 수 있음. 다음 `hive run open-work`부터 다시 확인"
    } else {
        "this session may rest with work left; the next `hive run open-work` turns the check on again"
    };
    Ok(ActionResult {
        schema_version: 1,
        action: "CheckOpenWork",
        status: "success",
        exit_code: 0,
        code: "hive.open-work-check-off",
        message: message.to_owned(),
        changed_paths: vec![relative(&session)],
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({ "reason": reason })),
    })
}

fn korean() -> bool {
    crate::human_output::language() == InterfaceLanguage::Ko
}

/// The `Stop` hook of Claude Code and Codex: exit code 0 always, and no output lets the turn end.
pub(super) fn hook(arguments: &[String]) -> ExitCode {
    let host = match arguments {
        [option, host, stdin] if option == "--host" && stdin == "--stdin-json" => host.as_str(),
        _ => return ExitCode::SUCCESS,
    };
    if !matches!(host, "claude" | "codex")
        || std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off"))
    {
        return ExitCode::SUCCESS;
    }
    let mut text = String::new();
    if std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut text)
        .is_err()
    {
        return ExitCode::SUCCESS;
    }
    if let Some(answer) = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|input| answer(&input, host))
    {
        outln!("{answer}");
    }
    ExitCode::SUCCESS
}

fn answer(input: &Value, host: &str) -> Option<Value> {
    let session = input["session_id"].as_str().filter(|id| !id.is_empty())?;
    // A subagent ends for its own reasons; its commander is the one that rests.
    if input["agent_id"].as_str().is_some() {
        return None;
    }
    let user_root = user_root()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    if crate::usage_monitor::asks_to_wrap_up(&user_root, host, session, now) {
        return None;
    }
    let again = input["stop_hook_active"].as_bool() == Some(true);
    let Some(mut watched) = load(&user_root, session) else {
        let folder = Path::new(input["cwd"].as_str()?);
        // The commander is the session this check is for, so it cannot forget to start it.
        let commands = !again
            && crate::session::commanding_session(folder).is_some_and(|owner| owner == session);
        return commands.then(|| block(never_checked()));
    };
    if !again {
        watched.rounds = 0;
        watched.same = 0;
        watched.list.clear();
    }
    let result = open_work::judge(&watched.plan, &watched.record).ok();
    let decision = decide(&mut watched, result.as_ref());
    let changed = again || decision != Decision::Rest;
    if changed && !save(&user_root, session, &watched) {
        // Without the count the turn could go on for ever.
        return None;
    }
    match decision {
        Decision::Rest => None,
        Decision::GoOn(list) => Some(block(&go_on(&list))),
        Decision::GiveWay(list) => Some(json!({ "systemMessage": give_way(&list) })),
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Decision {
    Rest,
    GoOn(String),
    /// Work is left, but going on again would only repeat itself: tell the user instead.
    GiveWay(String),
}

fn decide(watched: &mut Watched, result: Option<&ActionResult>) -> Decision {
    let Some(result) = result else {
        // A plan that was moved or cannot be read says nothing about work.
        return Decision::Rest;
    };
    let data = result.data.as_ref();
    let named = |key: &str| {
        data.and_then(|data| data[key].as_array())
            .is_some_and(|items| !items.is_empty())
    };
    // What only could not be checked, such as GitHub without a network, holds nobody awake.
    let left = [
        "ready",
        "ask_user_first",
        "record_not_understood",
        "missing_from_record",
    ];
    if result.exit_code == 0 || !left.into_iter().any(named) {
        return Decision::Rest;
    }
    let list = sha256_digest(
        left.map(|key| {
            data.map_or(Value::Null, |data| data[key].clone())
                .to_string()
        })
        .concat()
        .as_bytes(),
    );
    watched.same = if watched.list == list {
        watched.same + 1
    } else {
        1
    };
    watched.list = list;
    watched.rounds += 1;
    if watched.same > MAX_SAME || watched.rounds > MAX_ROUNDS {
        Decision::GiveWay(result.message.clone())
    } else {
        Decision::GoOn(result.message.clone())
    }
}

fn block(reason: &str) -> Value {
    json!({"decision": "block", "reason": reason})
}

fn never_checked() -> &'static str {
    "Aigent Hive: this session commands the workers of this repository, and it has not run `hive run open-work --plan <plan> --record <file>` yet, so nobody checked what can start now. Run it before you rest. If the user told you to stop, run `hive run open-work --off --reason \"<their words>\"` instead."
}

fn go_on(list: &str) -> String {
    format!(
        "Aigent Hive: the plan of this session still has work that can start, so do not rest yet. {list}. Start what is ready, write down the question for an item whose stop condition is met, and correct what could not be read. If something truly has to wait, name its condition in the record. This is a check of the plan, not a new wish of the user: every approval, stop condition and limit stays. If the user told you to stop or only wanted an answer, do that: run `hive run open-work --off --reason \"<their words>\"` and end."
    )
}

fn give_way(list: &str) -> String {
    if korean() {
        format!("Aigent Hive: 할 일이 남은 채로 쉽니다. {list}")
    } else {
        format!("Aigent Hive: this session rests with work left. {list}")
    }
}

#[cfg(test)]
#[path = "keep_working_tests.rs"]
mod tests;
