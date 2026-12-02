//! `hive loop ask|answer`: overnight decision requests on Discord, answered only by a reaction on
//! the request's own message (OV170-005).
//!
//! `ask` posts one message per decision, adds one reaction per option and records the message
//! id with the loop id and the decision id in `.hive/loops/<loop>/decisions/<decision>.json`.
//! `answer` is one poll: it reads the users of each option's reaction on that message only,
//! counts allowed users only and makes the first valid answer final. Channel messages are never
//! read. With no valid reaction by the deadline, the no-reply path applies: independent work
//! continues or the loop pauses. Hive never waits; the host's own loop decides when to poll.

use super::{json_bytes, load, loop_path, now, option, report, write, MAX_FILE_BYTES};
use crate::discord::bot::{BotError, DiscordBot, RestBot};
use crate::run::{FileSnapshot, PinnedTarget};
use hive_core::overnight::{DecisionPoint, LoopInput, LoopRun, LoopStatus};
use hive_core::overnight_decision::{
    evaluate, final_content, reaction_options, request_content, settle, DecisionChannel,
    DecisionRecord, PollOutcome, RequestState, TimeoutAction, DECISION_RECORD_SCHEMA_VERSION,
    DISCORD_BOT_TOKEN_ENV,
};
use serde_json::{json, Value};
use std::path::PathBuf;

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
/// `usage_guard.discord.allowed_user_ids` (only while Discord is on). Empty means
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
    json!({"schema_version":1,"action":"OvernightLoop","status":"success","exit_code":0,
        "code":code,"message":message,"data":data})
}

/// `hive loop ask` with the real Discord bot.
pub(super) fn ask(target: &PinnedTarget, options: &[(&str, &str)]) -> Result<Value, String> {
    ask_with(target, options, now(), RestBot::from_env)
}

/// Post the request, add its reactions and record message ↔ loop ↔ decision. Asking again
/// returns the existing record and makes no Discord call.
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
        return Ok(result(
            "hive.loop-decision-already-asked",
            "this decision was already asked; no new Discord message",
            &json!({"decision": record, "discord_calls": 0}),
        ));
    }
    if !matches!(context.run.status, LoopStatus::Running) {
        return Err(format!(
            "overnight loop {loop_id} already stopped; no decision request is sent"
        ));
    }
    let mut cached = None;
    let mut saved = || cached.get_or_insert_with(|| saved_routes(options)).clone();
    let Some(channel_id) = request_channel(&context.channel, &mut saved) else {
        return Ok(
            json!({"schema_version":1,"action":"OvernightLoop","status":"not-configured",
            "exit_code":0,"code":"hive.loop-decision-channel-not-configured",
            "message":"no Discord channel for this decision: the scorecard sets no decision_channel.channel_id and no Discord channel is saved for decisions; Discord was not called",
            "data":{"outcome":"channel-not-configured","discord_calls":0,
                "next":"hive setup --scope user --section notifications"}}),
        );
    };
    let allowed_user_ids = request_users(&context.channel, &mut saved);
    if allowed_user_ids.is_empty() {
        return Ok(
            json!({"schema_version":1,"action":"OvernightLoop","status":"not-configured",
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
    let mut record = DecisionRecord {
        schema_version: DECISION_RECORD_SCHEMA_VERSION,
        loop_id: loop_id.clone(),
        decision_id: context.point.id.clone(),
        channel_id,
        message_id: String::new(),
        options: reaction_options(&context.point.options),
        allowed_user_ids,
        asked_at: now,
        deadline: now.saturating_add(context.channel.timeout_seconds),
        on_timeout: context.channel.on_timeout,
        state: RequestState::Waiting,
        reactions_added: 0,
        message_edited: false,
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
    Ok(result(
        "hive.loop-decision-asked",
        "decision request posted; only a reaction on that message answers it",
        &json!({"decision": record, "discord_calls": calls,
            "next": format!("hive loop answer --loop {loop_id} --decision {} --target .", record.decision_id)}),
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
            &json!({"decision": record, "discord_calls": 0}),
        ));
    }
    if !matches!(context.run.status, LoopStatus::Running) {
        return Ok(result(
            "hive.loop-decision-loop-stopped",
            "the loop already stopped; Discord was not called",
            &json!({"decision": record, "discord_calls": 0}),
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
            return Ok(json!({"schema_version":1,"action":"OvernightLoop",
                "status":"verification-failed","exit_code":5,
                "code":"hive.loop-decision-unreachable","message":bot_message(*error),
                "data":{"decision":record,"discord_calls":calls,"reason":error.as_str(),
                    "http_status":error.status()}}));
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
            &json!({"decision": record, "discord_calls": calls,
                "seconds_left": record.deadline.saturating_sub(now)}),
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
            "no valid reaction in time; the loop is paused until a person decides",
        ),
        _ => (
            "hive.loop-decision-timed-out",
            "no valid reaction in time; continue only work that does not depend on this decision",
        ),
    };
    Ok(result(
        code,
        message,
        &json!({"decision": record, "discord_calls": calls, "loop": context.run,
            "report": report}),
    ))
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
