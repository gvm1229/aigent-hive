//! `hive loop ask|answer`: autonomous-loop decision requests on Discord, answered only by a reaction on
//! the request's own message (OV170-005).
//!
//! `ask` posts one message per decision, adds one reaction per option and records the message
//! id with the loop id and the decision id in `.hive/loops/<loop>/decisions/<decision>.json`.
//! `answer` is one poll: it reads the users of each option's reaction on that message only,
//! counts allowed users only and makes the first valid answer final. Channel messages are never
//! read. With no valid reaction by the deadline, the no-reply path applies: independent work
//! continues or the loop pauses. `ask` and `answer` never wait; the host's own loop decides when
//! to poll.
//!
//! OV170-075: the user's saved `no_reply_mode` and `decision_wait_seconds` decide the no-reply
//! action and the longest waiting time (see [`resolve_no_reply`]). While a request whose action
//! is `pause` waits, all loop work holds: `hive loop record` refuses work events and the host runs
//! `wait`, a lightweight poll every 10 to 300 seconds with no model call, until the answer or the
//! deadline. A loop paused by a timeout continues only through `resume`, the person's answer in
//! the AI agent session; later Discord reactions stay ignored.

use super::{json_bytes, load, loop_path, now, option, report, write, MAX_FILE_BYTES};
use crate::discord::bot::{BotError, DiscordBot, RestBot};
use crate::run::{FileSnapshot, PinnedTarget};
use hive_core::autonomous_loop::{DecisionPoint, LoopInput, LoopRun, LoopStatus, StopReason};
use hive_core::loop_decision::{
    evaluate, final_content, reaction_options, request_content, resolve_no_reply, settle,
    DecisionChannel, DecisionRecord, PollOutcome, RequestState, SessionAnswer, TimeoutAction,
    DECISION_RECORD_SCHEMA_VERSION, DISCORD_BOT_TOKEN_ENV,
};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Default, shortest and longest seconds between two polls of `hive loop wait`.
const DEFAULT_WAIT_INTERVAL_SECONDS: u64 = 30;
const MIN_WAIT_INTERVAL_SECONDS: u64 = 10;
const MAX_WAIT_INTERVAL_SECONDS: u64 = 300;

fn record_path(loop_id: &str, decision_id: &str) -> PathBuf {
    loop_path(loop_id, "decisions").join(format!("{decision_id}.json"))
}

fn korean() -> bool {
    crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko
}

fn read_record(
    target: &PinnedTarget,
    loop_id: &str,
    decision_id: &str,
) -> Result<(Option<DecisionRecord>, FileSnapshot), String> {
    let path = record_path(loop_id, decision_id);
    let snapshot = target
        .snapshot(&path)
        .map_err(|error| error.message().to_owned())?;
    let record = match snapshot.bytes() {
        Some(bytes) => {
            let record: DecisionRecord =
                serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
            if record.loop_id != loop_id || record.decision_id != decision_id {
                return Err("decision record does not belong to this loop and decision".into());
            }
            Some(record)
        }
        None => None,
    };
    Ok((record, snapshot))
}

fn save(
    target: &PinnedTarget,
    record: &DecisionRecord,
    expected: &FileSnapshot,
) -> Result<FileSnapshot, String> {
    let bytes = json_bytes(record)?;
    write(
        target,
        &record_path(&record.loop_id, &record.decision_id),
        &bytes,
        expected,
    )?;
    Ok(FileSnapshot::File(bytes))
}

struct Context {
    input: LoopInput,
    run: LoopRun,
    run_snapshot: FileSnapshot,
    point: DecisionPoint,
    channel: DecisionChannel,
}

fn context(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Context, String> {
    let loop_id = option(options, "--loop").ok_or("--loop is required")?;
    let decision_id = option(options, "--decision").ok_or("--decision is required")?;
    let (input, run, run_snapshot) = load(target, loop_id)?;
    let point = input
        .decision_points
        .iter()
        .find(|point| point.id == decision_id)
        .cloned()
        .ok_or_else(|| format!("loop {loop_id} has no decision point named {decision_id}"))?;
    let channel = input.decision_channel.clone().ok_or_else(|| {
        "this loop has no decision_channel; add one to the scorecard file before start".to_owned()
    })?;
    Ok(Context {
        input,
        run,
        run_snapshot,
        point,
        channel,
    })
}

/// The user's saved Discord routes, read only when the scorecard leaves a field to them.
fn saved_routes(options: &[(&str, &str)]) -> Option<crate::discord::DiscordRoutes> {
    let user_root = option(options, "--user-root")
        .map(PathBuf::from)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())?;
    crate::discord::saved_routes(&user_root).ok()
}

/// The channel a new request goes to (OV170-060): the loop's own `decision_channel.channel_id`
/// when the scorecard sets one, otherwise the user's saved `decision` route (its own channel when
/// split out, else the default channel; only while the one Discord switch is on). `None` means
/// `channel-not-configured`: Discord is never called.
fn request_channel(
    channel: &DecisionChannel,
    saved: &mut impl FnMut() -> Option<crate::discord::DiscordRoutes>,
) -> Option<String> {
    if let Some(own) = &channel.channel_id {
        return Some(own.clone());
    }
    saved()?
        .active_channel(crate::discord::DiscordCategory::Decision)
        .map(str::to_owned)
}

/// Whose reactions answer a new request (OV170-074): the loop's own
/// `decision_channel.allowed_user_ids` when the scorecard lists any, otherwise the user's saved
/// `usage_monitor.discord.allowed_user_ids` (only while Discord is on). Empty means
/// `users-not-configured`: Discord is never called.
fn request_users(
    channel: &DecisionChannel,
    saved: &mut impl FnMut() -> Option<crate::discord::DiscordRoutes>,
) -> Vec<String> {
    if !channel.allowed_user_ids.is_empty() {
        return channel.allowed_user_ids.clone();
    }
    saved().map_or_else(Vec::new, |routes| routes.allowed_users().to_vec())
}

fn bot_message(error: BotError) -> String {
    match error {
        BotError::MissingToken => {
            format!("{DISCORD_BOT_TOKEN_ENV} is not set; put the Discord bot token there")
        }
        BotError::InvalidToken => {
            format!("the value in {DISCORD_BOT_TOKEN_ENV} does not look like a bot token")
        }
        BotError::Rejected(status) => format!("Discord refused the bot request (HTTP {status})"),
        BotError::Unavailable => "Discord could not be reached".into(),
        BotError::InvalidResponse => "Discord returned an unexpected response".into(),
    }
}

fn result(code: &str, message: &str, data: &Value) -> Value {
    json!({"schema_version":1,"action":"AutonomousLoop","status":"success","exit_code":0,
        "code":code,"message":message,"data":data})
}

/// A refusal that changed nothing (exit code 3).
fn refused(code: &str, message: &str, data: &Value) -> Value {
    json!({"schema_version":1,"action":"AutonomousLoop","status":"blocked","exit_code":3,
        "code":code,"message":message,"data":data})
}

/// The mode a record was asked under and whether loop work holds while it waits.
fn with_mode(mut data: Value, record: &DecisionRecord) -> Value {
    data["mode"] = json!(record.no_reply_mode.unwrap_or_default().as_str());
    data["hold_work"] = json!(record.holds_work());
    data
}

fn wait_command(record: &DecisionRecord) -> String {
    format!(
        "hive loop wait --loop {} --decision {} --target .",
        record.loop_id, record.decision_id
    )
}

fn resume_command(record: &DecisionRecord) -> String {
    format!(
        "hive loop resume --loop {} --decision {} --choice <label> --target .",
        record.loop_id, record.decision_id
    )
}

/// What the host must do while a `pause` request waits (OV170-075).
const HOLD_MESSAGE: &str = "decision request posted; hold all work: start no background agents and run hive loop wait until it ends";

/// `hive loop ask` with the real Discord bot.
pub(super) fn ask(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    ask_with(target, options, now(), RestBot::from_env)
}

/// Post the request, add its reactions and record message ↔ loop ↔ decision. Asking again
/// returns the existing record and makes no Discord call.
#[allow(clippy::too_many_lines)]
pub(super) fn ask_with<B: DiscordBot>(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    now: u64,
    connect: impl FnOnce(&str) -> Result<B, BotError>,
) -> Result<Value, String> {
    let context = context(target, options)?;
    let loop_id = context.run.loop_id.clone();
    let (existing, snapshot) = read_record(target, &loop_id, &context.point.id)?;
    if let Some(record) = existing {
        let mut data = with_mode(json!({"decision": record, "discord_calls": 0}), &record);
        if record.holds_work() {
            data["next"] = json!(wait_command(&record));
        }
        return Ok(result(
            "hive.loop-decision-already-asked",
            "this decision was already asked; no new Discord message",
            &data,
        ));
    }
    if !matches!(context.run.status, LoopStatus::Running) {
        return Err(format!(
            "autonomous loop {loop_id} already stopped; no decision request is sent"
        ));
    }
    let mut cached = None;
    let mut saved = || cached.get_or_insert_with(|| saved_routes(options)).clone();
    let Some(channel_id) = request_channel(&context.channel, &mut saved) else {
        return Ok(
            json!({"schema_version":1,"action":"AutonomousLoop","status":"not-configured",
            "exit_code":0,"code":"hive.loop-decision-channel-not-configured",
            "message":"no Discord channel for this decision: the scorecard sets no decision_channel.channel_id and no Discord channel is saved for decisions; Discord was not called",
            "data":{"outcome":"channel-not-configured","discord_calls":0,
                "next":"hive setup --scope user --section notifications"}}),
        );
    };
    let allowed_user_ids = request_users(&context.channel, &mut saved);
    if allowed_user_ids.is_empty() {
        return Ok(
            json!({"schema_version":1,"action":"AutonomousLoop","status":"not-configured",
            "exit_code":0,"code":"hive.loop-decision-users-not-configured",
            "message":"no one may answer this decision: the scorecard lists no decision_channel.allowed_user_ids and no Discord user is saved; register yourself with hive discord register; Discord was not called",
            "data":{"outcome":"users-not-configured","discord_calls":0,
                "next":"hive discord register"},
            "next_action":"hive discord register"}),
        );
    }
    let mut bot = connect(DISCORD_BOT_TOKEN_ENV).map_err(bot_message)?;
    if bot
        .bot_user_id()
        .is_some_and(|id| allowed_user_ids.contains(&id))
    {
        return Err(
            "the allowed Discord user list (decision_channel.allowed_user_ids or the saved list) includes the bot itself; list only people".into(),
        );
    }
    let routes = saved();
    let (wait, on_timeout, mode) = resolve_no_reply(
        &context.channel,
        routes
            .as_ref()
            .and_then(crate::discord::DiscordRoutes::no_reply_mode),
        routes
            .as_ref()
            .and_then(crate::discord::DiscordRoutes::decision_wait_seconds),
    );
    let mut record = DecisionRecord {
        schema_version: DECISION_RECORD_SCHEMA_VERSION,
        loop_id: loop_id.clone(),
        decision_id: context.point.id.clone(),
        channel_id,
        message_id: String::new(),
        options: reaction_options(&context.point.options),
        allowed_user_ids,
        asked_at: now,
        deadline: now.saturating_add(wait),
        on_timeout,
        state: RequestState::Waiting,
        reactions_added: 0,
        message_edited: false,
        no_reply_mode: Some(mode),
        session_answer: None,
    };
    let text = request_content(&record, &context.point.question, korean());
    let mut calls = 1_u32;
    record.message_id = bot
        .create_message(&record.channel_id, &text)
        .map_err(bot_message)?;
    // Record the binding before anything else, so a crash never leaves an unknown message.
    let snapshot = save(target, &record, &snapshot)?;
    for reaction in record.options.clone() {
        calls += 1;
        if bot
            .add_reaction(&record.channel_id, &record.message_id, &reaction.emoji)
            .is_ok()
        {
            record.reactions_added += 1;
        }
    }
    save(target, &record, &snapshot)?;
    if record.holds_work() {
        return Ok(result(
            "hive.loop-decision-asked-hold",
            HOLD_MESSAGE,
            &with_mode(
                json!({"decision": record, "discord_calls": calls,
                    "next": wait_command(&record)}),
                &record,
            ),
        ));
    }
    Ok(result(
        "hive.loop-decision-asked",
        "decision request posted; only a reaction on that message answers it",
        &with_mode(
            json!({"decision": record, "discord_calls": calls,
                "next": format!("hive loop answer --loop {loop_id} --decision {} --target .", record.decision_id)}),
            &record,
        ),
    ))
}

/// `hive loop answer` with the real Discord bot.
pub(super) fn answer(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    answer_with(target, options, now(), RestBot::from_env)
}

/// One poll of the request's own message.
#[allow(clippy::too_many_lines)]
pub(super) fn answer_with<B: DiscordBot>(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    now: u64,
    connect: impl FnOnce(&str) -> Result<B, BotError>,
) -> Result<Value, String> {
    let mut context = context(target, options)?;
    let loop_id = context.run.loop_id.clone();
    let (existing, snapshot) = read_record(target, &loop_id, &context.point.id)?;
    let mut record = existing.ok_or_else(|| {
        format!(
            "decision {} was not asked yet; run hive loop ask first",
            context.point.id
        )
    })?;
    if !record.waiting() {
        return Ok(result(
            "hive.loop-decision-final",
            "this decision is already final; later reactions are ignored",
            &with_mode(json!({"decision": record, "discord_calls": 0}), &record),
        ));
    }
    if !matches!(context.run.status, LoopStatus::Running) {
        return Ok(result(
            "hive.loop-decision-loop-stopped",
            "the loop already stopped; Discord was not called",
            &with_mode(json!({"decision": record, "discord_calls": 0}), &record),
        ));
    }
    let mut calls = 0_u32;
    let mut bot = connect(DISCORD_BOT_TOKEN_ENV);
    let reactions = match bot.as_mut() {
        Ok(bot) => {
            let mut all = Vec::new();
            let mut failure = None;
            for reaction in &record.options {
                calls += 1;
                match bot.reaction_users(&record.channel_id, &record.message_id, &reaction.emoji) {
                    Ok(mut users) => {
                        // The bot's own reactions never answer, whatever the settings say.
                        if let Some(own) = bot.bot_user_id() {
                            users.retain(|user| *user != own);
                        }
                        all.push((reaction.emoji.clone(), users));
                    }
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            failure.map_or(Ok(all), Err)
        }
        Err(error) => Err(*error),
    };
    let outcome = match &reactions {
        Ok(reactions) => evaluate(&record, reactions, now),
        // Without Discord the no-reply path still applies once the deadline passes.
        Err(_) if now >= record.deadline => PollOutcome::TimedOut,
        Err(error) => {
            return Ok(json!({"schema_version":1,"action":"AutonomousLoop",
                "status":"verification-failed","exit_code":5,
                "code":"hive.loop-decision-unreachable","message":bot_message(*error),
                "data":with_mode(json!({"decision":record,"discord_calls":calls,
                    "reason":error.as_str(),"http_status":error.status(),
                    "seconds_left":record.deadline.saturating_sub(now)}), &record)}));
        }
    };
    if !settle(&mut record, &outcome, now) {
        let (code, message) = (
            "hive.loop-decision-waiting",
            "no valid reaction yet; ask again on the next loop iteration",
        );
        return Ok(result(
            code,
            message,
            &with_mode(
                json!({"decision": record, "discord_calls": calls,
                    "seconds_left": record.deadline.saturating_sub(now)}),
                &record,
            ),
        ));
    }
    if let (Ok(bot), Some(content)) = (
        bot.as_mut(),
        final_content(&record, &context.point.question, korean()),
    ) {
        calls += 1;
        record.message_edited = bot
            .edit_message(&record.channel_id, &record.message_id, &content)
            .is_ok();
    }
    save(target, &record, &snapshot)?;
    let mut paused = false;
    if let RequestState::TimedOut {
        action: TimeoutAction::Pause,
        ..
    } = record.state
    {
        paused = context.run.pause_for_decision(&record.decision_id);
        if paused {
            write(
                target,
                &loop_path(&loop_id, "run.json"),
                &json_bytes(&context.run)?,
                &context.run_snapshot,
            )?;
        }
    }
    let report = report(target, &context.run, &context.input, None)?;
    let (code, message) = match &record.state {
        RequestState::Answered { .. } => (
            "hive.loop-decision-answered",
            "decision answered by an allowed reaction; later reactions are ignored",
        ),
        _ if paused => (
            "hive.loop-decision-timed-out",
            "no valid reaction in time; the loop is paused until a person answers in the AI agent session with hive loop resume",
        ),
        _ => (
            "hive.loop-decision-timed-out",
            "no valid reaction in time; continue only work that does not depend on this decision",
        ),
    };
    let mut data = with_mode(
        json!({"decision": record, "discord_calls": calls, "loop": context.run,
            "report": report}),
        &record,
    );
    if paused {
        data["next"] = json!(resume_command(&record));
    }
    Ok(result(code, message, &data))
}

/// `hive loop wait` with the real clock, sleep and Discord bot.
pub(super) fn wait(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    wait_with(
        target,
        options,
        now,
        |seconds| std::thread::sleep(std::time::Duration::from_secs(seconds)),
        RestBot::from_env,
    )
}

/// Poll the request's own message every `--interval` seconds (default 30, 10 to 300) until it
/// is final or the loop stopped, then return that last result. No model is called; each poll
/// is exactly one `answer`. The clock and the sleep are passed in so tests never sleep.
pub(super) fn wait_with<B: DiscordBot>(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    mut clock: impl FnMut() -> u64,
    mut sleep: impl FnMut(u64),
    mut connect: impl FnMut(&str) -> Result<B, BotError>,
) -> Result<Value, String> {
    let interval = match option(options, "--interval") {
        None => DEFAULT_WAIT_INTERVAL_SECONDS,
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|seconds| {
                (MIN_WAIT_INTERVAL_SECONDS..=MAX_WAIT_INTERVAL_SECONDS).contains(seconds)
            })
            .ok_or_else(|| {
                format!(
                    "--interval must be {MIN_WAIT_INTERVAL_SECONDS} to {MAX_WAIT_INTERVAL_SECONDS} seconds"
                )
            })?,
    };
    let mut polls = 0_u32;
    loop {
        let mut outcome = answer_with(target, options, clock(), &mut connect)?;
        polls += 1;
        let pending = matches!(
            outcome["code"].as_str(),
            Some("hive.loop-decision-waiting" | "hive.loop-decision-unreachable")
        );
        if !pending {
            outcome["data"]["wait"] = json!({"polls": polls, "interval_seconds": interval,
                "model_calls": 0});
            return Ok(outcome);
        }
        // Never sleep past the deadline: the next poll then applies the no-reply path.
        let left = outcome["data"]["seconds_left"].as_u64().unwrap_or(interval);
        sleep(interval.min(left.max(1)));
    }
}

/// `hive loop resume` with the real clock.
pub(super) fn resume(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    resume_at(target, options, now())
}

/// Record the answer a person gave in the AI agent session and run the loop again. Only a loop
/// that this same request paused by its timeout resumes; the choice must be one of the request's
/// own options, by label or emoji. Discord is never called and later reactions stay ignored.
pub(super) fn resume_at(
    target: &PinnedTarget,
    options: &[(&str, &str)],
    now: u64,
) -> Result<Value, String> {
    let mut context = context(target, options)?;
    let choice = option(options, "--choice").ok_or("--choice is required")?;
    let loop_id = context.run.loop_id.clone();
    let (existing, snapshot) = read_record(target, &loop_id, &context.point.id)?;
    let mut record = existing.ok_or_else(|| {
        format!(
            "decision {} was not asked yet; nothing to resume",
            context.point.id
        )
    })?;
    let paused_here = matches!(
        &context.run.status,
        LoopStatus::Stopped(StopReason::DecisionUnanswered { decision })
            if *decision == record.decision_id
    );
    if !paused_here || record.waiting() {
        return Ok(refused(
            "hive.loop-decision-not-paused",
            "this loop is not paused by this decision's timeout; nothing changed",
            &with_mode(
                json!({"decision": record, "loop": context.run, "discord_calls": 0}),
                &record,
            ),
        ));
    }
    let Some(selected) = record.option_for(choice).cloned() else {
        return Ok(refused(
            "hive.loop-decision-invalid-choice",
            "the choice is not one of this decision's options; nothing changed",
            &with_mode(
                json!({"options": record.options, "discord_calls": 0}),
                &record,
            ),
        ));
    };
    record.session_answer = Some(SessionAnswer {
        label: selected.label,
        emoji: selected.emoji,
        answered_at: now,
    });
    save(target, &record, &snapshot)?;
    context.run.resume_after_decision(&record.decision_id);
    write(
        target,
        &loop_path(&loop_id, "run.json"),
        &json_bytes(&context.run)?,
        &context.run_snapshot,
    )?;
    let report = report(target, &context.run, &context.input, None)?;
    Ok(result(
        "hive.loop-decision-resumed",
        "session answer recorded and the loop runs again; later Discord reactions are ignored",
        &with_mode(
            json!({"decision": record, "loop": context.run, "discord_calls": 0,
                "report": report}),
            &record,
        ),
    ))
}

/// The first request of this loop that holds all work while it waits (OV170-075), if any.
pub(super) fn holding(
    target: &PinnedTarget,
    run: &LoopRun,
    input: &LoopInput,
) -> Option<DecisionRecord> {
    input.decision_points.iter().find_map(|point| {
        target
            .read_optional(&record_path(&run.loop_id, &point.id), MAX_FILE_BYTES)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<DecisionRecord>(&bytes).ok())
            .filter(DecisionRecord::holds_work)
    })
}

/// The refusal `hive loop record` returns for a work event while `record` holds work.
pub(super) fn holding_refusal(record: &DecisionRecord) -> Value {
    refused(
        "hive.loop-decision-holding",
        "a decision request is waiting with all work on hold; start no work and no background agents, and run hive loop wait until it ends",
        &with_mode(
            json!({"decision": record, "next": wait_command(record)}),
            record,
        ),
    )
}

/// Records of this loop's decision requests, for `hive loop status`.
pub(super) fn records(target: &PinnedTarget, run: &LoopRun, input: &LoopInput) -> Vec<Value> {
    input
        .decision_points
        .iter()
        .filter_map(|point| {
            target
                .read_optional(&record_path(&run.loop_id, &point.id), MAX_FILE_BYTES)
                .ok()
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        })
        .collect()
}
