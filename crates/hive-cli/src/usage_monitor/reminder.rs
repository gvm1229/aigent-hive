//! The wrap-up reminder (OV170-258, ADR-0032): near the end of a quota Hive asks the AI agent,
//! through the host's official hook text channel, to slow down, to wrap up, or to stop and ask
//! the user when paid usage may be running.
//!
//! It is a request. The answer only ever adds text: it never carries a decision, and any error
//! ends with an empty answer, so the work goes on. The user's own words win: the text says so,
//! and `hive usage monitor continue` keeps the session quiet until its limit resets.
//!
//! One small record per session lives in `.hive/runtime/usage-reminders/`, named by the digest
//! of the session id. It holds stage numbers and times only.

use super::session_choice::{self, GoAhead, HeldLimit, ModelLimit, Switches};
use super::AdapterError;
use crate::usage_tools::reading::{self, Limit, ToolReading};
use crate::usage_tools::{hook_limits, korean, load_config, now, tool_name};
use crate::user_setup::{SelectedHost, UserSetupConfig, WrapUpReminder};
use crate::{emit_action_result, ActionResult};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

pub(crate) const USAGE: &str = "\
hive usage monitor remind --host claude|codex|antigravity --event PostToolBatch|PostToolUse|PreInvocation --stdin-json [--user-root <dir>]
hive usage monitor continue --session <id> [--host claude|codex|antigravity] [--paid-ok] [--user-root <dir>] [--output json]
";

/// `HIVE_WRAP_UP_REMINDER=off` makes every hook answer empty.
const OFF_SWITCH: &str = "HIVE_WRAP_UP_REMINDER";
const RECORDS: &str = ".hive/runtime/usage-reminders";
const MAX_RECORD_BYTES: usize = 64 * 1024;
/// A hook input carries whole tool results; anything longer is drained and not judged.
const MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;
/// Stages 2 and 3 are said again this often while the work goes on.
const REPEAT_SECONDS: u64 = 10 * 60;
const MAX_AGENTS: usize = 64;
/// Longer than any 5-hour or weekly limit, so a live record is never removed.
const RECORD_LIFE: Duration = Duration::from_hours(14 * 24);
const MAIN_AGENT: &str = "main";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Stage {
    SlowDown,
    WrapUp,
    PaidUsage,
}

/// The one official event of each host that takes text while a turn runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    ClaudePostToolBatch,
    CodexPostToolUse,
    AntigravityPreInvocation,
}

impl Event {
    fn parse(host: &str, event: &str) -> Option<Self> {
        match (host, event) {
            ("claude", "PostToolBatch") => Some(Self::ClaudePostToolBatch),
            ("codex", "PostToolUse") => Some(Self::CodexPostToolUse),
            ("antigravity", "PreInvocation") => Some(Self::AntigravityPreInvocation),
            _ => None,
        }
    }

    const fn tool(self) -> SelectedHost {
        match self {
            Self::ClaudePostToolBatch => SelectedHost::Claude,
            Self::CodexPostToolUse => SelectedHost::Codex,
            Self::AntigravityPreInvocation => SelectedHost::Antigravity,
        }
    }

    fn answer(self, text: &str) -> Value {
        let named = |event: &str| json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}});
        match self {
            Self::ClaudePostToolBatch => named("PostToolBatch"),
            Self::CodexPostToolUse => named("PostToolUse"),
            Self::AntigravityPreInvocation => {
                json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]})
            }
        }
    }
}

/// The only hook input fields that are kept; prompts, tool inputs and results are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct HookInput {
    session_id: Option<String>,
    /// Claude Code and Codex name the subagent here; the session id stays the parent's.
    agent_id: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "conversationId")]
    conversation_id: Option<String>,
    #[serde(rename = "rootConversationId")]
    root_conversation_id: Option<String>,
    /// Antigravity counts the model calls of a turn from 0.
    #[serde(rename = "invocationNum")]
    invocation: Option<u64>,
    #[serde(rename = "modelName")]
    model_name: Option<String>,
    /// Read when Claude Code sends it (OV170-240); see [`hook_limits`].
    rate_limits: Value,
}

impl HookInput {
    fn session(&self) -> Option<&str> {
        self.session_id
            .as_deref()
            .or(self.root_conversation_id.as_deref())
            .or(self.conversation_id.as_deref())
            .filter(|id| valid_session(id))
    }

    /// The subagent this hook ran in. The Codex documentation leaves `agent_id` of `PostToolUse`
    /// out; the input schema of Codex 0.180.0 has it (OV170-441).
    fn subagent(&self) -> Option<&str> {
        self.agent_id.as_deref().or_else(|| {
            self.conversation_id.as_deref().filter(|id| {
                self.root_conversation_id
                    .as_deref()
                    .is_some_and(|root| root != *id)
            })
        })
    }

    /// Antigravity runs its hook also before the first model call of a turn. The user has just
    /// spoken there and no work is under way; the other two hosts first ask after a tool.
    fn turn_starts(&self) -> bool {
        self.invocation == Some(0)
    }

    /// Whether `limit` of an Antigravity reading belongs to models this session does not use.
    /// Gemini and the other models have quotas of their own and only the lowest is stored. A
    /// model name that tells nothing counts as this session's.
    fn other_pool(&self, reading: &ToolReading, limit: &str) -> bool {
        let (Some(model), Some(pool)) = (&self.model_name, reading.pools.get(limit)) else {
            return false;
        };
        let model = model.to_ascii_lowercase();
        let named = |names: &[&str]| names.iter().any(|name| model.contains(name));
        match pool.as_str() {
            "gemini" => named(&["claude", "gpt"]),
            "3p" => named(&["gemini"]),
            _ => false,
        }
    }
}

fn valid_session(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

/// What the current values call for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Due {
    stage: Stage,
    limit: Limit,
    remaining_percent: f64,
    /// `None` when the source does not say.
    resets_at: Option<u64>,
    /// Whether paid usage is on in the account, when a source said so.
    paid: Option<bool>,
}

impl Due {
    /// Until when a said stage or a `continue` counts: the reset, or the whole session.
    fn until(&self) -> u64 {
        self.resets_at.unwrap_or(u64::MAX)
    }

    /// The later stage first, then the limit with less left.
    fn urgency(&self, other: &Self) -> std::cmp::Ordering {
        self.stage
            .cmp(&other.stage)
            .then(other.remaining_percent.total_cmp(&self.remaining_percent))
    }
}

/// The stage of one tool now. Only a value measured within 15 minutes counts, or a used-up one
/// before its reset: use inside a limit never goes down.
fn due(
    config: &UserSetupConfig,
    tool: SelectedHost,
    reading: &ToolReading,
    now: u64,
) -> Option<Due> {
    let settings = config.usage_monitor.wrap_up_reminder();
    if !config.usage_monitor.projection_enabled()
        || !config.selected_hosts.contains(&tool)
        || !settings.apps.contains(&tool)
    {
        return None;
    }
    Limit::ALL
        .into_iter()
        .filter_map(|limit| {
            let value = reading.limit(limit)?;
            let resets_at = Some(value.resets_at_unix_seconds).filter(|at| *at != 0);
            let used_up = value.remaining_percent <= 0.0;
            if resets_at.is_some_and(|at| at <= now)
                || (reading.stale(now) && !(used_up && resets_at.is_some()))
            {
                return None;
            }
            Some(Due {
                stage: stage(&settings, value.remaining_percent, reading.paid_usage_on)?,
                limit,
                remaining_percent: value.remaining_percent,
                resets_at,
                paid: reading.paid_usage_on,
            })
        })
        .max_by(Due::urgency)
}

/// The values to judge: the limits the hook input carries, and the stored reading for the rest.
fn readings(
    tool: SelectedHost,
    input: &HookInput,
    stored: Option<ToolReading>,
    now: u64,
) -> Vec<ToolReading> {
    let mut given = hook_limits(tool, &input.rate_limits, now);
    let mut stored = stored;
    if let Some(stored) = &mut stored {
        let whole = stored.clone();
        stored
            .limits
            .retain(|limit, _| !input.other_pool(&whole, limit));
    }
    if let (Some(given), Some(stored)) = (&mut given, &mut stored) {
        given.paid_usage_on = stored.paid_usage_on;
        stored
            .limits
            .retain(|limit, _| !given.limits.contains_key(limit));
    }
    given.into_iter().chain(stored).collect()
}

fn stage(settings: &WrapUpReminder, remaining: f64, paid: Option<bool>) -> Option<Stage> {
    if remaining <= 0.0 && settings.paid_enabled && paid != Some(false) {
        return Some(Stage::PaidUsage);
    }
    if !settings.early_enabled {
        return None;
    }
    if remaining <= f64::from(settings.wrap_up_remaining_percent) {
        Some(Stage::WrapUp)
    } else if remaining <= f64::from(settings.slow_down_remaining_percent) {
        Some(Stage::SlowDown)
    } else {
        None
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Record {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    continued: Option<Continued>,
    /// The same words let automatic work start past the line (OV170-298).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    go_ahead: Option<GoAhead>,
    /// What the user switched off in this session.
    #[serde(default, skip_serializing_if = "Switches::is_empty")]
    switches: Switches,
    /// Own limits of models that held a claim back, with their resets; a go-ahead covers them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    held_models: BTreeMap<String, u64>,
    /// Account limits that held automatic work back, for the same reason (OV170-329).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    held_limits: BTreeMap<String, HeldLimit>,
    /// What was said to the main agent and to each subagent.
    #[serde(default)]
    agents: BTreeMap<String, Vec<Said>>,
}

/// The user said to go on: this stage and the ones before it stay quiet.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Continued {
    stage: Stage,
    /// `None` until the first due reminder tells which reset ends it.
    until: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Said {
    stage: Stage,
    at: u64,
    until: u64,
}

impl Record {
    fn parse(bytes: Option<&[u8]>, user_root: &Path, now: u64) -> Self {
        let mut record = bytes
            .and_then(|bytes| serde_json::from_slice::<Self>(bytes).ok())
            .unwrap_or_default();
        record.schema_version = 1;
        for said in record.agents.values_mut() {
            said.retain(|said| said.until > now);
        }
        record.agents.retain(|_, said| !said.is_empty());
        record.continued = record
            .continued
            .filter(|continued| continued.until.is_none_or(|until| until > now));
        record.go_ahead = record
            .go_ahead
            .map(|mut go_ahead| {
                go_ahead.settle(&reading::refills(user_root, go_ahead.host()));
                go_ahead
            })
            .filter(|go_ahead| go_ahead.live(now));
        record.held_models.retain(|_, until| *until > now);
        record.held_limits.retain(|_, held| held.until > now);
        record
    }

    /// Whether to say `due` to `agent` now, noting it. `Quiet(true)` changed the record.
    fn judge(&mut self, agent: &str, due: &Due, now: u64) -> Verdict {
        if let Some(continued) = &mut self.continued {
            if due.stage <= continued.stage {
                let first = continued.until.is_none();
                continued.until.get_or_insert(due.until());
                return Verdict::Quiet(first);
            }
        }
        let said = self.agents.entry(agent.to_owned()).or_default();
        // A later stage was already said for this limit period.
        if said.iter().any(|said| said.stage > due.stage) {
            return Verdict::Quiet(false);
        }
        let next = Said {
            stage: due.stage,
            at: now,
            until: due.until(),
        };
        if let Some(last) = said.iter_mut().find(|said| said.stage == due.stage) {
            if due.stage == Stage::SlowDown || now.saturating_sub(last.at) < REPEAT_SECONDS {
                return Verdict::Quiet(false);
            }
            *last = next;
        } else {
            said.push(next);
        }
        while self.agents.len() > MAX_AGENTS {
            let oldest = self
                .agents
                .iter()
                .filter(|(name, _)| *name != agent)
                .min_by_key(|(_, said)| said.iter().map(|said| said.at).max())
                .map(|(name, _)| name.clone());
            let Some(oldest) = oldest else { break };
            self.agents.remove(&oldest);
        }
        Verdict::Say
    }

    fn asked_about_paid_usage(&self) -> bool {
        self.agents
            .values()
            .flatten()
            .any(|said| said.stage == Stage::PaidUsage)
    }

    /// Go quiet. The paid-usage stage is a question of its own, so only a user who already
    /// answered it silences it.
    fn go_on(&mut self, paid_ok: bool) -> Continued {
        let last = self
            .agents
            .values()
            .flatten()
            .max_by_key(|said| (said.stage, said.at));
        let continued = Continued {
            stage: if paid_ok {
                Stage::PaidUsage
            } else {
                last.map_or(Stage::WrapUp, |said| said.stage.max(Stage::WrapUp))
            },
            until: last.map(|said| said.until),
        };
        self.continued = Some(continued);
        continued
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Verdict {
    Say,
    Quiet(bool),
}

fn record_path(session: &str) -> PathBuf {
    let digest = sha256_digest(session.as_bytes());
    Path::new(RECORDS).join(format!("{}.json", &digest["sha256:".len()..]))
}

/// Read, change and store one session's record. `change` says whether there is anything to store.
fn update<T>(
    user_root: &Path,
    session: &str,
    now: u64,
    mut change: impl FnMut(&mut Record) -> (T, bool),
) -> Result<T, AdapterError> {
    let root = reading::open_root(user_root)
        .ok_or_else(|| AdapterError::Input("no global Hive setup in this user root".to_owned()))?;
    let path = record_path(session);
    for attempt in 0.. {
        let snapshot = root.snapshot_bounded(&path, MAX_RECORD_BYTES)?;
        let mut record = Record::parse(snapshot.bytes(), user_root, now);
        let (outcome, changed) = change(&mut record);
        if !changed {
            return Ok(outcome);
        }
        let mut bytes = serde_json::to_vec(&record)
            .map_err(|error| AdapterError::Internal(format!("cannot encode reminder: {error}")))?;
        bytes.push(b'\n');
        match root.publish_runtime(&path, &snapshot, &bytes) {
            Ok(_) => {
                if snapshot.bytes().is_none() {
                    prune(user_root);
                }
                return Ok(outcome);
            }
            // Parallel subagents share the session record.
            Err(AdapterError::Conflict(_)) if attempt < 3 => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("the loop returns within four attempts")
}

/// Whether the user's own setting asks this session to end its work now (stage 2 or 3) and the
/// user did not say to go on. Nothing may then push the session to do more.
pub(crate) fn asks_to_wrap_up(user_root: &Path, host: &str, session: &str, now: u64) -> bool {
    let tool = match host {
        "claude" => SelectedHost::Claude,
        "codex" => SelectedHost::Codex,
        _ => return false,
    };
    let (Some(config), Some(reading)) = (load_config(user_root), reading::read(user_root, host))
    else {
        return false;
    };
    let Some(due) = due(&config, tool, &reading, now) else {
        return false;
    };
    let continued = reading::open_root(user_root)
        .and_then(|root| {
            root.snapshot_bounded(&record_path(session), MAX_RECORD_BYTES)
                .ok()
        })
        .and_then(|snapshot| Record::parse(snapshot.bytes(), user_root, now).continued);
    due.stage >= Stage::WrapUp && continued.is_none_or(|continued| due.stage > continued.stage)
}

/// One session's switches and go-ahead, read only.
pub(super) fn session_choices(
    user_root: &Path,
    session: &str,
    now: u64,
) -> Option<(Switches, Option<GoAhead>)> {
    let root = reading::open_root(user_root)?;
    let snapshot = root
        .snapshot_bounded(&record_path(session), MAX_RECORD_BYTES)
        .ok()?;
    let record = Record::parse(Some(snapshot.bytes()?), user_root, now);
    Some((record.switches, record.go_ahead))
}

/// Note that the own limit of one model held a claim of this session back.
pub(super) fn note_model_limit(
    user_root: &Path,
    session: &str,
    limit: &ModelLimit,
    now: u64,
) -> Result<(), AdapterError> {
    update(user_root, session, now, |record| {
        let before = record
            .held_models
            .insert(limit.key.clone(), limit.resets_at);
        ((), before != Some(limit.resets_at))
    })
}

/// Note the account limits that held automatic work of this session back.
pub(super) fn note_limits(
    user_root: &Path,
    session: &str,
    held: &BTreeMap<String, HeldLimit>,
    now: u64,
) -> Result<(), AdapterError> {
    update(user_root, session, now, |record| {
        let mut changed = false;
        for (key, note) in held {
            changed |= record.held_limits.insert(key.clone(), *note) != Some(*note);
        }
        ((), changed)
    })
}

/// Switch advice or the automatic limit for one session. Returns the changed file.
pub(crate) fn switch_session(
    user_root: &Path,
    session: &str,
    change: Switches,
    now: u64,
) -> Result<String, String> {
    if !valid_session(session) {
        return Err("--session needs a host session id".to_owned());
    }
    update(user_root, session, now, |record| {
        record.switches.apply(change);
        ((), true)
    })
    .map_err(|error| error.message().to_owned())?;
    Ok(record_path(session).to_string_lossy().replace('\\', "/"))
}

/// Remove the records of sessions that ended long ago. Best effort.
fn prune(user_root: &Path) {
    let Ok(entries) = std::fs::read_dir(user_root.join(RECORDS)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let old = std::fs::symlink_metadata(&path).is_ok_and(|metadata| {
            metadata.is_file()
                && metadata.modified().is_ok_and(|at| {
                    SystemTime::now()
                        .duration_since(at)
                        .is_ok_and(|age| age > RECORD_LIFE)
                })
        });
        if old && path.extension().is_some_and(|kind| kind == "json") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The hook answer, or `None` for an empty one. A reminder that cannot be recorded is not said,
/// so it never repeats at every step.
fn decide(event: Event, input: &HookInput, user_root: &Path, now: u64) -> Option<Value> {
    if input.turn_starts() {
        return None;
    }
    let tool = event.tool();
    let config = load_config(user_root)?;
    let due = readings(tool, input, reading::read(user_root, tool.as_str()), now)
        .iter()
        .filter_map(|reading| due(&config, tool, reading, now))
        .max_by(Due::urgency)?;
    let session = input.session()?;
    if !super::session_choice::Choices::read(&config, user_root, Some(session), now).advice {
        return None;
    }
    if input.cwd.as_deref().is_some_and(|cwd| {
        crate::usage_control::hook_session_disabled(
            Path::new(cwd),
            user_root,
            tool.as_str(),
            session,
        )
    }) {
        return None;
    }
    let subagent = input.subagent();
    let agent = subagent.map_or_else(
        || MAIN_AGENT.to_owned(),
        |id| sha256_digest(id.as_bytes())["sha256:".len()..][..16].to_owned(),
    );
    let verdict = update(user_root, session, now, |record| {
        let verdict = record.judge(&agent, &due, now);
        let changed = verdict != Verdict::Quiet(false);
        (verdict, changed)
    })
    .ok()?;
    (verdict == Verdict::Say).then(|| {
        event.answer(&text(
            tool,
            &due,
            session,
            subagent.is_some(),
            korean(&config),
        ))
    })
}

/// How the user makes sure no paid usage runs, for one app.
const fn sure_way(tool: SelectedHost, korean: bool) -> &'static str {
    match (tool, korean) {
        (SelectedHost::Claude, true) => "돈이 나가지 않게 하는 확실한 방법은 Claude 계정의 Settings > Usage에서 유료 사용(usage credits)을 끄는 것(월 한도도 여기서 설정): https://support.claude.com/en/articles/12429409",
        (SelectedHost::Claude, false) => "The sure way to spend nothing is to turn off usage credits in the Claude account under Settings > Usage (a monthly limit is set there too): https://support.claude.com/en/articles/12429409",
        (SelectedHost::Codex, true) => "ChatGPT의 Settings > Usage에서 자동 충전(automatic reload)을 끄면 크레딧을 새로 사지 않음. 이미 가진 크레딧은 계속 쓰일 수 있음: https://help.openai.com/en/articles/12642688",
        (SelectedHost::Codex, false) => "Turning off automatic reload in ChatGPT under Settings > Usage buys no new credits; credits already in the account can still be used: https://help.openai.com/en/articles/12642688",
        (SelectedHost::Antigravity, true) => "돈이 나가지 않게 하는 확실한 방법은 Antigravity의 Settings > Usage에서 Enable AI credit overages를 끄는 것: https://antigravity.google/docs/plans",
        (SelectedHost::Antigravity, false) => "The sure way to spend nothing is to turn off Enable AI credit overages in Antigravity under Settings > Usage: https://antigravity.google/docs/plans",
    }
}

/// The text for the agent. Claude Code's hook documentation asks for facts instead of
/// out-of-band commands, so it reports the state and what the user's own setting asks for.
fn text(tool: SelectedHost, due: &Due, session: &str, subagent: bool, korean: bool) -> String {
    let (name, limit) = (tool_name(tool), due.limit.label(korean));
    let left = crate::usage_notice::percent(due.remaining_percent);
    let reset = due.resets_at.map(crate::local_time::local_time);
    let mut parts = Vec::new();
    if korean {
        let reset = reset.map_or_else(
            || "초기화 시각은 확인되지 않음".to_owned(),
            |at| format!("초기화 시각은 {at}"),
        );
        parts.push("Aigent Hive 사용량 모니터의 마무리 알림. 사용자가 Hive 설정에서 켜 둔 부탁이며, 도구와 요청은 그대로 동작함.".to_owned());
        parts.push(match (due.stage, due.paid) {
            (Stage::PaidUsage, Some(true)) => format!("{name}의 {limit}를 다 쓴 뒤에도 작업이 이어지고 있고, 계정의 유료 사용이 켜져 있어 지금 유료 크레딧이 쓰이는 중. {reset}."),
            (Stage::PaidUsage, _) => format!("{name}의 {limit}를 다 쓴 뒤에도 작업이 이어지고 있어 지금 유료 크레딧이 쓰일 수 있음. {reset}."),
            _ => format!("{name}의 {limit}가 {left}% 남음. {reset}."),
        });
        parts.push(match (due.stage, subagent) {
            (Stage::SlowDown, true) => "이 하위 에이전트에 대한 사용자의 부탁: 맡은 일만 끝내고 결과만 돌려준 뒤 종료하기.",
            (_, true) => "이 하위 에이전트에 대한 사용자의 부탁: 새 단계 없이 지금까지의 결과만 돌려주고 끝내기.",
            (Stage::SlowDown, false) => "사용자의 부탁: 새 큰 작업과 하위 에이전트 시작은 자제하고 지금 하는 작업을 끝내기.",
            (Stage::WrapUp, false) => "사용자의 부탁: 새 단계를 시작하지 말고, 작업을 저장하고 인계 기록을 남긴 뒤, 초기화 시각을 알리고 이번 턴을 끝내기.",
            (Stage::PaidUsage, false) => "사용자의 부탁: 새 작업 없이 바로 멈추고, 유료 사용 가능성을 알린 뒤 계속할지 사용자에게 묻기.",
        }.to_owned());
        if due.stage == Stage::PaidUsage {
            parts.push(format!("{}.", sure_way(tool, true)));
        }
        parts.push(
            "사용자가 이 세션에서 계속하라고 했으면 그 말이 우선이며 계속하면 됨.".to_owned(),
        );
        if let Some(command) =
            session_choice::command(tool.as_str(), session, due.stage == Stage::PaidUsage)
        {
            parts.push(format!(
                "그때 `{command}`를 실행하면 초기화 전까지 같은 알림이 오지 않음."
            ));
        }
    } else {
        let reset = reset.map_or_else(
            || "The reset time is not known".to_owned(),
            |at| format!("It resets at {at}"),
        );
        parts.push("Wrap-up reminder from the Aigent Hive usage monitor. It is a request the user turned on in their Hive settings; tools and prompts keep working.".to_owned());
        parts.push(match (due.stage, due.paid) {
            (Stage::PaidUsage, Some(true)) => format!("The {name} {limit} is used up and work is still going on. Paid usage is on in the account, so paid credits are being used now. {reset}."),
            (Stage::PaidUsage, _) => format!("The {name} {limit} is used up and work is still going on, so paid credits may be in use now. {reset}."),
            _ => format!("The {name} {limit} has {left}% left. {reset}."),
        });
        parts.push(match (due.stage, subagent) {
            (Stage::SlowDown, true) => "What the user asks of this subagent: finish only the task it was given, return just the result, and end.",
            (_, true) => "What the user asks of this subagent: start no new step, return just the result so far, and end.",
            (Stage::SlowDown, false) => "What the user asks: hold off on new large work and new subagents, and finish the work in progress.",
            (Stage::WrapUp, false) => "What the user asks: start no new step, save the work and leave a handoff note, tell them the reset time, and end this turn.",
            (Stage::PaidUsage, false) => "What the user asks: stop now without new work, tell them that paid usage may be running, and ask whether to go on.",
        }.to_owned());
        if due.stage == Stage::PaidUsage {
            parts.push(format!("{}.", sure_way(tool, false)));
        }
        parts.push(
            "If the user said in this session to go on, their words win and the work goes on."
                .to_owned(),
        );
        if let Some(command) =
            session_choice::command(tool.as_str(), session, due.stage == Stage::PaidUsage)
        {
            parts.push(format!(
                "In that case `{command}` keeps this reminder quiet until the reset."
            ));
        }
    }
    parts.join(" ")
}

/// The command as the agent can run it; `None` when the id needs quoting.
pub(super) fn continue_command(session: &str) -> Option<String> {
    session
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | '.'))
        .then(|| format!("hive usage monitor continue --session {session}"))
}

/// One tool's reminder for the status commands.
pub(crate) fn status(config: &UserSetupConfig, tool: SelectedHost) -> Value {
    let settings = config.usage_monitor.wrap_up_reminder();
    let state = if config.usage_monitor.projection_enabled()
        && config.usage_monitor.advice_on()
        && settings.apps.contains(&tool)
        && (settings.early_enabled || settings.paid_enabled)
    {
        "on"
    } else {
        "off"
    };
    json!({
        "state": state,
        "early_enabled": settings.early_enabled,
        "paid_enabled": settings.paid_enabled,
        "slow_down_remaining_percent": settings.slow_down_remaining_percent,
        "wrap_up_remaining_percent": settings.wrap_up_remaining_percent,
        "guaranteed": false,
        // Ten of ten real Claude Code sessions followed it (OV170-258).
        "effect_confirmed": tool == SelectedHost::Claude,
        "needs": match tool {
            SelectedHost::Claude => Value::Null,
            SelectedHost::Codex => json!("codex-hook-approval"),
            SelectedHost::Antigravity => json!("antigravity-cli-reading"),
        },
    })
}

/// Every selected app's [`status`], or null without a readable setup.
pub(super) fn status_report(user_root: &Path) -> Value {
    load_config(user_root).map_or(Value::Null, |config| {
        config
            .selected_hosts
            .iter()
            .map(|tool| (tool.as_str().to_owned(), status(&config, *tool)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    })
}

/// The human line for [`status`].
pub(crate) fn status_line(status: &Value, korean: bool) -> Option<String> {
    let percent = |key: &str| status[key].as_u64().unwrap_or(0);
    let detail = match (status["state"].as_str()?, korean) {
        ("on", _) => {
            let mut stages = Vec::new();
            if status["early_enabled"] == true {
                let (slow, wrap) = (
                    percent("slow_down_remaining_percent"),
                    percent("wrap_up_remaining_percent"),
                );
                stages.push(if korean {
                    format!("남은 {slow}%에 줄이기, {wrap}%에 마무리")
                } else {
                    format!("slow down at {slow}% left, wrap up at {wrap}%")
                });
            }
            if status["paid_enabled"] == true {
                stages.push(if korean {
                    "소진 뒤 유료 사용 확인".to_owned()
                } else {
                    "ask about paid usage once used up".to_owned()
                });
            }
            let stages = stages.join(", ");
            let mut line = if korean {
                format!("켜짐({stages}). AI 에이전트에게 하는 부탁이며 보장이 아님")
            } else {
                format!("on ({stages}). A request to the AI agent, not a guarantee")
            };
            if status["effect_confirmed"] != true {
                line.push_str(if korean {
                    ". 실제 효과는 아직 미확인"
                } else {
                    "; the effect is not confirmed yet"
                });
            }
            line.push_str(match (status["needs"].as_str(), korean) {
                (Some("codex-hook-approval"), true) => {
                    ". Codex의 `/hooks`에서 Hive 훅을 허락한 뒤에만 전달"
                }
                (Some("codex-hook-approval"), false) => {
                    ". Delivered only after you approve the Hive hooks in Codex (`/hooks`)"
                }
                (Some("antigravity-cli-reading"), true) => {
                    ". Antigravity CLI가 15분 안에 잰 값이 있을 때만 전달"
                }
                (Some("antigravity-cli-reading"), false) => {
                    ". Delivered only while a value the Antigravity CLI measured in the last 15 minutes exists"
                }
                _ => "",
            });
            line
        }
        (_, true) => "꺼짐".to_owned(),
        (_, false) => "off".to_owned(),
    };
    Some(if korean {
        format!("마무리 알림: {detail}")
    } else {
        format!("wrap-up reminder: {detail}")
    })
}

#[derive(Default)]
pub(super) struct Options<'a> {
    host: Option<&'a str>,
    event: Option<&'a str>,
    session: Option<&'a str>,
    user_root: Option<&'a str>,
    pub(super) target: Option<&'a str>,
    pub(super) task: Option<&'a str>,
    pub(super) approval: Option<&'a str>,
    pub(super) stop_at: Option<&'a str>,
    stdin_json: bool,
    paid_ok: bool,
}

pub(super) fn parse<'a>(arguments: &'a [String], allowed: &[&str]) -> Result<Options<'a>, String> {
    let mut options = Options::default();
    let mut rest = arguments.iter().map(String::as_str);
    while let Some(option) = rest.next() {
        if !allowed.contains(&option) {
            return Err(format!("unknown option: {option}"));
        }
        if option == "--stdin-json" {
            options.stdin_json = true;
            continue;
        }
        if option == "--paid-ok" {
            options.paid_ok = true;
            continue;
        }
        let value = rest
            .next()
            .ok_or_else(|| format!("{option} requires a value"))?;
        let slot = match option {
            "--host" => &mut options.host,
            "--event" => &mut options.event,
            "--session" => &mut options.session,
            "--user-root" => &mut options.user_root,
            "--target" => &mut options.target,
            "--task" => &mut options.task,
            "--approval" => &mut options.approval,
            "--stop-at" => &mut options.stop_at,
            _ if value == "json" => continue,
            _ => return Err("--output accepts only json".to_owned()),
        };
        if slot.replace(value).is_some() {
            return Err(format!("{option} was given twice"));
        }
    }
    Ok(options)
}

pub(super) fn user_root(options: &Options) -> Result<PathBuf, String> {
    options
        .user_root
        .map_or_else(crate::user_install::resolve_user_root_path, |root| {
            Ok(PathBuf::from(root))
        })
}

/// `hive usage monitor remind`: always exits 0 with one JSON object.
pub(super) fn remind(arguments: &[String]) -> ExitCode {
    outln!("{}", hook_answer(arguments).unwrap_or_else(|| json!({})));
    ExitCode::SUCCESS
}

fn hook_answer(arguments: &[String]) -> Option<Value> {
    // Read to the end first, so the host never meets a closed pipe.
    let mut stdin = BufReader::new(std::io::stdin().lock().take(MAX_INPUT_BYTES));
    let input = serde_json::from_reader::<_, HookInput>(&mut stdin);
    let _ = std::io::copy(&mut stdin, &mut std::io::sink());
    if std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return None;
    }
    let options = parse(
        arguments,
        &["--host", "--event", "--user-root", "--stdin-json"],
    )
    .ok()
    .filter(|options| options.stdin_json)?;
    let event = Event::parse(options.host?, options.event?)?;
    decide(event, &input.ok()?, &user_root(&options).ok()?, now())
}

/// `hive usage monitor continue`: the user said to go on in this session.
pub(super) fn go_on(arguments: &[String]) -> ExitCode {
    let result = parse(
        arguments,
        &[
            "--session",
            "--host",
            "--paid-ok",
            "--user-root",
            "--output",
        ],
    )
    .and_then(|options| {
        let session = options
            .session
            .filter(|id| valid_session(id))
            .ok_or("--session needs the session id from the reminder")?;
        let root = user_root(&options)?;
        crate::user_install::reject_dot_hive_user_root(&root)?;
        let host = options.host.unwrap_or("claude");
        if crate::usage_tools::parse_tool(host).is_none() {
            return Err("--host must be claude, codex or antigravity".to_owned());
        }
        continue_session(&root, session, host, options.paid_ok, now())
            .map_err(|error| error.message().to_owned())
    });
    emit_action_result(&result.unwrap_or_else(|message| {
        action(
            2,
            "hive.invalid-input",
            crate::bilingual::error(message, crate::bilingual::asks_korean(arguments)),
            json!({"usage": USAGE}),
            Vec::new(),
        )
    }))
}

fn continue_session(
    root: &Path,
    session: &str,
    host: &str,
    paid_ok: bool,
    now: u64,
) -> Result<ActionResult, AdapterError> {
    let config = load_config(root);
    let stored = reading::read(root, host);
    let (continued, go_ahead) = update(root, session, now, |record| {
        // Going on after the paid-usage question answers it here too.
        let paid_ok = paid_ok || record.asked_about_paid_usage();
        let go_ahead = GoAhead::new(config.as_ref(), host, stored.as_ref(), paid_ok, now)
            .with_models(host, &record.held_models, paid_ok)
            .with_limits(&record.held_limits, reading::refills(root, host))
            .merge(record.go_ahead.take(), now);
        record.go_ahead = Some(go_ahead.clone());
        ((record.go_on(paid_ok), go_ahead), true)
    })?;
    let korean = config.as_ref().is_some_and(korean);
    let paid = continued.stage == Stage::PaidUsage;
    let until = continued.until.filter(|until| *until != u64::MAX);
    let message = match (until.map(crate::local_time::local_time), korean) {
        (Some(at), true) => format!("이 세션의 마무리 알림을 {at} 초기화까지 보내지 않음."),
        (Some(at), false) => {
            format!("No wrap-up reminder in this session until the reset at {at}.")
        }
        (None, true) => "이 세션의 마무리 알림을 다음 초기화까지 보내지 않음.".to_owned(),
        (None, false) => "No wrap-up reminder in this session until the next reset.".to_owned(),
    };
    let message = if korean {
        format!("사용자 허락 기록: 이 세션은 기준 아래에서도 하위 에이전트와 새 세션을 시작할 수 있음. {message}")
    } else {
        format!("Go-ahead recorded: this session may start subagents and sessions below the line. {message}")
    };
    let message = match (paid, korean) {
        (true, _) => message,
        (false, true) => format!("{message} 한도를 다 쓴 뒤 유료 사용을 묻는 알림은 따로 전달"),
        (false, false) => {
            format!(
                "{message} The question about paid usage still comes once the limit is used up."
            )
        }
    };
    Ok(action(
        0,
        "hive.usage-reminder-continued",
        message,
        json!({
            "silenced_through": continued.stage,
            "until_unix_seconds": until,
            "go_ahead": go_ahead.json(),
        }),
        vec![record_path(session).to_string_lossy().replace('\\', "/")],
    ))
}

#[cfg(test)]
pub(crate) fn continue_for_test(root: &Path, session: &str, paid_ok: bool, now: u64) {
    continue_session(root, session, "claude", paid_ok, now).unwrap();
}

pub(super) fn action(
    exit_code: u8,
    code: &'static str,
    message: String,
    data: Value,
    changed_paths: Vec<String>,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "ManageUsageMonitor",
        status: if exit_code == 0 { "success" } else { "error" },
        exit_code,
        code,
        message,
        changed_paths,
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

#[cfg(test)]
#[path = "reminder_tests.rs"]
mod tests;
