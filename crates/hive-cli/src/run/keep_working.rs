//! Keep a session from resting while its own plan still has work that can start (OV170-468).
//!
//! The first `hive run open-work` of a session remembers the plan and the record it named. From
//! then on the host's `Stop` hook runs the same check at the end of every turn: work left keeps
//! the turn going with the list, and nothing else does. The user's approval of this exception and
//! its limits are in docs/architecture/hook-consent.md.
//!
//! It gives way at once when the user interrupts (hosts run no `Stop` hook then), when the agent
//! passes on the user's word to stop (`--off`), when the usage monitor asks to wrap up, when the
//! same list came back unchanged, after a few rounds of a turn or of a day, in another repository,
//! and on any failure of its own. It reads the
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
/// A plan the session has not checked for a day says nothing about what it does now.
const CHECK_LIFE_SECONDS: u64 = 24 * 3600;
/// Rounds of one turn: with the same list, and at all.
const MAX_SAME: u32 = 2;
const MAX_ROUNDS: u32 = 6;
/// Rounds of all turns in one day. Notices of other sessions wake a session again and again.
const MAX_A_DAY: u32 = 30;
/// The turn waits for this check, so it asks GitHub and Git only this long.
const TIME_LIMIT: Duration = Duration::from_secs(20);

/// What one session said it works on. Later versions may add fields.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
struct Watched {
    schema_version: u32,
    /// Empty when the session was only told to run the check.
    plan: PathBuf,
    record: PathBuf,
    /// The record existed at the last check. Without it every item would look ready.
    had_record: bool,
    /// Last run of the command by the session itself.
    checked_at: u64,
    /// The user said to stop, or the session was already told to run the check.
    off: bool,
    /// Rounds this turn went on, and how often the last list came back in it.
    rounds: u32,
    same: u32,
    /// Digest of the last list, and of the one the hook gave way to.
    list: String,
    let_go: String,
    /// Rounds since `day`, over all turns.
    today: u32,
    day: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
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
    serde_json::from_slice(&fs::read(user_root.join(relative(session))).ok()?).ok()
}

fn save(user_root: &Path, session: &str, watched: &Watched) -> bool {
    let Ok(bytes) = serde_json::to_vec(watched) else {
        return false;
    };
    crate::workspace::write_user_file(user_root, &relative(session), &bytes).is_ok()
}

/// Remember what the calling session works on. A failure only means that nothing is watched. The
/// counts stay: running the command, as the hook asks, must not start them anew.
pub(super) fn watch(plan: &Path, record: &Path) -> bool {
    let (Some(user_root), Some(session)) = (user_root(), crate::session::calling_session()) else {
        return false;
    };
    let (Ok(plan), Ok(record)) = (std::path::absolute(plan), std::path::absolute(record)) else {
        return false;
    };
    let saved = save(
        &user_root,
        &session,
        &Watched {
            schema_version: 1,
            had_record: record.is_file(),
            plan: plan.clone(),
            record,
            checked_at: now(),
            off: false,
            ..load(&user_root, &session).unwrap_or_default()
        },
    );
    prune(&user_root.join(RECORDS));
    // The hook rests in another repository, so do not promise a check there.
    saved && std::env::current_dir().is_ok_and(|here| crate::session::same_repository(&here, &plan))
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
    // Kept as a file: without one a commanding session would be told to run the check again.
    let watched = Watched {
        schema_version: 1,
        // The user's word does not run out with the day.
        checked_at: u64::MAX,
        off: true,
        ..load(&root, &session).unwrap_or_default()
    };
    if !save(&root, &session, &watched) {
        return Err(AdapterError::Internal(
            "cannot store that this session may rest; HIVE_OPEN_WORK_HOOK=off also stops the check"
                .to_owned(),
        ));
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
    let folder = Path::new(input["cwd"].as_str()?);
    let user_root = user_root()?;
    let now = now();
    let again = input["stop_hook_active"].as_bool() == Some(true);
    let known = load(&user_root, session)
        .filter(|watched| now.saturating_sub(watched.checked_at) <= CHECK_LIFE_SECONDS);
    if known.as_ref().is_some_and(|watched| watched.off)
        || crate::usage_monitor::asks_to_wrap_up(&user_root, host, session, now)
    {
        return None;
    }
    let Some(mut watched) = known else {
        // The commander is the session this check is for, so it cannot forget to start it. It is
        // told once a day, not at every wake.
        let told = Watched {
            schema_version: 1,
            checked_at: now,
            off: true,
            ..Watched::default()
        };
        let commands = !again
            && crate::session::commanding_session(folder).is_some_and(|owner| owner == session)
            && save(&user_root, session, &told);
        return commands.then(|| block(never_checked()));
    };
    // Another repository, or a record that is gone with its questions and stop conditions.
    if !crate::session::same_repository(folder, &watched.plan)
        || (watched.had_record && !watched.record.is_file())
    {
        return None;
    }
    if !again {
        watched.rounds = 0;
        watched.same = 0;
    }
    if now.saturating_sub(watched.day) >= CHECK_LIFE_SECONDS {
        watched.day = now;
        watched.today = 0;
        watched.let_go.clear();
    }
    let result = open_work::judge(&watched.plan, &watched.record, TIME_LIMIT).ok();
    let decision = decide(&mut watched, result.as_ref());
    if decision == Decision::Rest {
        return None;
    }
    if !save(&user_root, session, &watched) {
        // Without the count the turn could go on for ever.
        return None;
    }
    Some(match decision {
        Decision::GoOn(list) => block(&go_on(&list)),
        Decision::GiveWay(list) => json!({ "systemMessage": give_way(&list) }),
        Decision::Rest => return None,
    })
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
    // What only could not be checked, such as GitHub without a network, holds nobody awake, nor
    // does a pull request or a worktree, which may be another session's.
    let left = ["ready", "ask_user_first", "record_not_understood"];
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
    // The user was told about this very list, or that the limit of the day is reached.
    if watched.let_go == list || watched.today > MAX_A_DAY {
        return Decision::Rest;
    }
    watched.same = if watched.list == list {
        watched.same + 1
    } else {
        1
    };
    watched.list.clone_from(&list);
    watched.rounds += 1;
    watched.today += 1;
    if watched.same > MAX_SAME || watched.rounds > MAX_ROUNDS || watched.today > MAX_A_DAY {
        watched.let_go = list;
        Decision::GiveWay(result.message.clone())
    } else {
        Decision::GoOn(result.message.clone())
    }
}

fn block(reason: &str) -> Value {
    json!({"decision": "block", "reason": reason})
}

fn never_checked() -> &'static str {
    "Aigent Hive: this session commands the workers of this repository, and it has not run `hive run open-work --plan <plan> --record <file>` in the last day, so nobody checked what can start now. Run it before you rest. If the user told you to stop, run `hive run open-work --off --reason \"<their words>\"` instead."
}

fn go_on(list: &str) -> String {
    format!(
        "Aigent Hive: if the user told you to stop or only wanted an answer, do that: run `hive run open-work --off --reason \"<their words>\"` and end; after an answer only, run `hive run open-work` again when you next wake. Otherwise do not rest yet: the plan of this session still has work that can start. {list}. This is a check of the plan, not a wish or an approval of the user: every approval, stop condition and limit stays, and an item that needs an approval becomes a question. Start what is ready, write down the question for an item whose stop condition is met, and correct what could not be read. If something truly has to wait, name its condition in the record."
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
