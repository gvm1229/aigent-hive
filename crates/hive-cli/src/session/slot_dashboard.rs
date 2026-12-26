//! The slot commands' call into the Discord slot dashboard (OV170-169).
//!
//! `claim`, `update`, `release` and `takeover` call [`after_slot_command`] while they still hold
//! the slot record lock, so the edit sequence rises one command at a time. The dashboard state
//! lives beside the slot record (`.hive/runtime/orchestrator/discord-dashboard.json`). Nothing
//! here changes a slot command's outcome: problems are added to `data.warnings`.

use super::{
    context, read_json, replace_json, worker_limit, Action, Arguments, Record, SessionResult,
};
use crate::discord::bot::{BotError, DiscordBot, RestBot};
use crate::discord::dashboard::{
    self, AutoSnapshot, DashboardState, Settings, SlotRow, Trigger, View, WindowBar,
};
use crate::discord::{DiscordCategory, BOT_TOKEN_ENV};
use crate::user_setup::{DiscordDashboardSwitch, InterfaceLanguage};
use serde_json::{json, Value};
use std::path::Path;

#[cfg(test)]
pub(super) const STATE_FILE_NAME: &str = dashboard::STATE_FILE;

/// Usage codes of a reached threshold and of used-up limits: OV170-111 sends their notice.
const HELD_CODES: [&str; 3] = [
    "hive.usage-auto-weekly-floor",
    "hive.usage-auto-threshold",
    "hive.usage-auto-exhausted",
];

/// The dashboard settings and language saved in the user setup (`--user-root`, else the
/// user's home). No user root, no setup or an
/// unreadable one reads as "off", so a slot command never fails for the dashboard.
pub(super) fn settings(user_root: Option<&Path>) -> (Settings, bool) {
    let config = user_root
        .map(Path::to_path_buf)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
        .and_then(|root| crate::user_install::open_user_root_for_setup(&root).ok())
        .and_then(|root| {
            crate::user_setup::load_operational_config(&root)
                .ok()
                .flatten()
        });
    let Some(config) = config else {
        return (Settings::default(), false);
    };
    let discord = &config.usage_monitor.discord;
    (
        Settings {
            discord_enabled: discord.enabled,
            dashboard_on: discord.dashboard == Some(DiscordDashboardSwitch::On),
            // Its own channel, else loop, decision, mediation, else the default (OV170-373).
            channel_id: discord
                .channel_for(DiscordCategory::Orchestrator)
                .map(str::to_owned),
            min_interval_seconds: discord
                .dashboard_min_interval_seconds
                .unwrap_or(dashboard::DEFAULT_MIN_INTERVAL_SECONDS),
        },
        config.interface_language == InterfaceLanguage::Ko,
    )
}

/// The `auto` reading a claim made: the bundle's state, or the usage refusal's code.
pub(super) fn auto_snapshot(bundle: Option<&Value>, code: &str) -> AutoSnapshot {
    let halted =
        HELD_CODES.contains(&code) || bundle.is_some_and(|bundle| bundle["block"].is_object());
    let Some(bundle) = bundle.filter(|bundle| bundle["state"].is_string()) else {
        return AutoSnapshot {
            state: if halted { "stopped" } else { "unknown" }.to_owned(),
            reason_code: code.to_owned(),
            halted,
            ..AutoSnapshot::default()
        };
    };
    let windows: Vec<WindowBar> = bundle["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|window| {
            Some(WindowBar {
                label: window["length"]
                    .as_str()
                    .filter(|length| *length != "unknown")
                    .or_else(|| window["name"].as_str())?
                    .chars()
                    .take(24)
                    .collect(),
                remaining_percent: window["left"].as_f64()? * 100.0,
                resets_at: window["resets_at_unix_seconds"].as_u64()?,
            })
        })
        .take(4)
        .collect();
    let resets_at = bundle["wait"]["until_unix_seconds"]
        .as_u64()
        .or_else(|| windows.iter().map(|window| window.resets_at).min());
    AutoSnapshot {
        state: if halted {
            "stopped".to_owned()
        } else {
            bundle["state"].as_str().unwrap_or("unknown").to_owned()
        },
        reason_code: bundle["reason_code"].as_str().unwrap_or(code).to_owned(),
        halted,
        resets_at,
        windows,
        last_known_state: None,
    }
}

fn rows(record: &Record<'_>, korean: bool) -> Vec<SlotRow> {
    let language = if korean { "ko" } else { "en" };
    record
        .slot_entries()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            let task = entry.task.ok().flatten()?;
            let context = context::slot_context(record.context.as_ref(), task.worker.as_deref());
            Some(SlotRow {
                slot: entry.slot,
                task_id: task.task_id.clone(),
                state: task.state.as_str().to_owned(),
                model: task.model.clone(),
                elapsed_seconds: record.now.saturating_sub(task.claimed_at_unix_seconds),
                // The first line is the session's; the subagent line is never a measurement.
                context: context["display"][language][0]
                    .as_str()
                    .filter(|_| context["session"]["status"] == "measured")
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            })
        })
        .collect()
}

/// The generation a successful command acts for: the takeover's new generation, else the
/// command's own.
fn generation(action: Action, arguments: &Arguments, answer: &SessionResult) -> Option<u32> {
    match action {
        Action::Takeover => answer
            .data
            .as_ref()
            .and_then(|data| data["generation"].as_u64())
            .and_then(|value| u32::try_from(value).ok()),
        _ => super::command_generation(action, arguments),
    }
}

/// Update the dashboard after one slot command, with the production bot.
pub(super) fn after_slot_command(
    record: &Record<'_>,
    action: Action,
    arguments: &Arguments,
    answer: &mut SessionResult,
) {
    after_slot_command_with(record, action, arguments, answer, || {
        RestBot::from_env(BOT_TOKEN_ENV)
    });
}

/// [`after_slot_command`] with an injected bot, so tests use a fake Discord.
pub(super) fn after_slot_command_with<B, M>(
    record: &Record<'_>,
    action: Action,
    arguments: &Arguments,
    answer: &mut SessionResult,
    bot: M,
) where
    B: DiscordBot,
    M: FnOnce() -> Result<B, BotError>,
{
    if !matches!(
        action,
        Action::Claim | Action::Update | Action::Release | Action::Takeover
    ) {
        return;
    }
    let auto = record.auto.borrow().clone();
    // A refused claim still changes the dashboard when its usage check made a reading.
    if answer.exit_code != 0 && auto.is_none() {
        return;
    }
    let (settings, korean) = settings(arguments.user_root.as_deref());
    if !settings.discord_enabled || !settings.dashboard_on {
        return;
    }
    let Some(command_generation) = generation(action, arguments, answer).or_else(|| {
        record
            .current()
            .ok()
            .flatten()
            .map(|current| current.generation)
    }) else {
        return;
    };
    let mut state = match read_json::<DashboardState>(record.root, dashboard::STATE_FILE) {
        Ok(state) => state.unwrap_or_default(),
        Err(error) => {
            push_warning(
                answer,
                format!("dashboard state unreadable, starting over: {error}"),
            );
            DashboardState::default()
        }
    };
    let entries = rows(record, korean);
    let capacity = worker_limit(record.checkout, arguments.user_root.as_deref())
        .map_or(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS, |limit| {
            record.checkout.capacity(&limit)
        });
    let view = View {
        repository: record
            .checkout
            .main
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        capacity,
        overclock: answer
            .data
            .as_ref()
            .is_some_and(|data| data["overclock"]["state"] == "on"),
        slots: entries,
        korean,
    };
    let trigger = Trigger {
        generation: command_generation,
        // The last slot released or a stop: sent at once (design "제한에 걸린 마지막 수정").
        immediate: action == Action::Release && view.slots.is_empty() || action == Action::Takeover,
        auto,
    };
    let report = dashboard::update(&mut state, &settings, &trigger, &view, record.now, bot);
    if report.changed {
        match replace_json(record.root, dashboard::STATE_FILE, &state) {
            Ok(()) => answer.changed_paths.push(format!(
                "{}/{}",
                record.checkout.ledger(),
                dashboard::STATE_FILE
            )),
            Err(error) => push_warning(answer, format!("dashboard state not saved: {error}")),
        }
    }
    for warning in &report.warnings {
        push_warning(answer, warning.clone());
    }
    let summary = json!({
        "outcome": report.outcome,
        "notified": report.notified,
        "pending": state.pending,
        "sequence": state.sequence,
        "consecutive_failures": state.consecutive_failures,
        "report_to_user": report.tell_user,
    });
    insert(answer, "discord_dashboard", summary);
}

fn insert(answer: &mut SessionResult, key: &str, value: Value) {
    match answer.data.as_mut() {
        Some(Value::Object(data)) => {
            data.insert(key.to_owned(), value);
        }
        None => answer.data = Some(json!({ key: value })),
        Some(_) => {}
    }
}

fn push_warning(answer: &mut SessionResult, warning: String) {
    if answer.data.is_none() {
        answer.data = Some(json!({}));
    }
    if let Some(Value::Object(data)) = answer.data.as_mut() {
        let warnings = data
            .entry("warnings".to_owned())
            .or_insert_with(|| json!([]));
        if let Some(list) = warnings.as_array_mut() {
            list.push(Value::String(warning));
        }
    }
}
