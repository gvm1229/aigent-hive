//! Discord notices about each tool's measured usage (OV170-053 fix 3, OV170-251).
//!
//! Every limit of every tool has its own record in
//! `.hive/runtime/usage-guard/tools/notices.json`. A value at or below the floor sends one notice
//! for that limit until the limit is above its floor again. A measured weekly reset sends one
//! notice; a 5-hour limit resets several times a day, so its reset is said only after its floor
//! had been reached. When that reset time passes and no new value arrives, one notice says so.
//! Only measured values are announced: a missing or old value, or a monitor error, never is.
//! The claim is written before the send, so two writers never both send.
use super::reading::{self, Limit, ToolReading};
use super::{
    effective_limits, floor_stop_enabled, korean, load_config, Crossing, EffectiveLimits, TOOLS,
};
use crate::discord::NotificationOutcome;
use crate::usage_notice::{self as text, Low, Work};
use crate::user_setup::{SelectedHost, UserSetupConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_STATE_BYTES: usize = 16 * 1024;
/// Hosts round a reset time and can move it by seconds; a later period moves it much further.
const NEW_PERIOD_SECONDS: u64 = 120;
/// A value older than this names its measuring time in the notice.
const NAME_TIME_AFTER_SECONDS: u64 = 5 * 60;

/// The last value seen for one limit.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Seen {
    pub(super) remaining_percent: f64,
    pub(super) resets_at: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolNoticeState {
    /// Limits at or below their floor that were announced, with their reset time (0: unknown).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) crossed: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) seen: BTreeMap<String, Seen>,
    /// Limits whose passed reset time was announced; the new value is not news any more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) reset_told: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) outcome: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NoticeState {
    pub(super) schema_version: u32,
    #[serde(default)]
    pub(super) tools: BTreeMap<String, ToolNoticeState>,
}

/// What one value made worth saying.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct News {
    pub(super) low: Vec<Crossing>,
    pub(super) reset: Vec<(Limit, f64)>,
}

impl News {
    fn is_empty(&self) -> bool {
        self.low.is_empty() && self.reset.is_empty()
    }
}

/// Compare one value with the record and update the record. An old value changes nothing.
pub(super) fn observe(
    entry: &mut ToolNoticeState,
    floors: &EffectiveLimits,
    value: &ToolReading,
    now: u64,
) -> News {
    let mut news = News::default();
    if value.stale(now) {
        return news;
    }
    for limit in Limit::ALL {
        let Some(current) = value.limit(limit) else {
            continue;
        };
        let (left, resets_at) = (current.remaining_percent, current.resets_at_unix_seconds);
        if resets_at != 0 && resets_at <= now {
            continue; // A value from a period that already ended says nothing about now.
        }
        let key = limit.as_str().to_owned();
        let new_period = entry.seen.get(&key).is_some_and(|old| {
            old.resets_at != 0
                && resets_at > old.resets_at.saturating_add(NEW_PERIOD_SECONDS)
                && left >= old.remaining_percent + 1.0
        });
        let low = floors
            .floor(limit)
            .is_some_and(|floor| left <= f64::from(floor));
        let was_low = entry.crossed.contains_key(&key);
        if new_period {
            entry.crossed.remove(&key);
            let told = entry.reset_told.contains(&key);
            entry.reset_told.retain(|other| *other != key);
            if !told && (was_low || limit == Limit::Weekly) {
                news.reset.push((limit, left));
            }
        }
        if !low {
            entry.crossed.remove(&key);
        } else if !entry.crossed.contains_key(&key) {
            entry.crossed.insert(key.clone(), resets_at);
            news.low.push(Crossing {
                limit,
                remaining_percent: left,
                floor: floors.floor(limit).unwrap_or_default(),
            });
        }
        entry.seen.insert(
            key,
            Seen {
                remaining_percent: left,
                resets_at,
            },
        );
    }
    news
}

/// Announced limits whose reset time has passed without a new value.
fn passed(entry: &mut ToolNoticeState, now: u64) -> Vec<&'static str> {
    let done: Vec<&'static str> = Limit::ALL
        .iter()
        .map(|limit| limit.as_str())
        .filter(|key| {
            entry
                .crossed
                .get(*key)
                .is_some_and(|at| *at != 0 && *at <= now)
        })
        .collect();
    for key in &done {
        entry.crossed.remove(*key);
        entry.reset_told.push((*key).to_owned());
    }
    done
}

/// The messages for `news`: a reset first, then a reached floor.
pub(super) fn messages(
    tool: SelectedHost,
    news: &News,
    value: &ToolReading,
    blocks: bool,
    now: u64,
    korean: bool,
) -> Vec<String> {
    let host = tool.as_str();
    let mut texts = Vec::new();
    if !news.reset.is_empty() {
        let limits = news
            .reset
            .iter()
            .map(|(limit, left)| (limit.as_str(), Some(*left)))
            .collect::<Vec<_>>();
        texts.push(text::reset(host, &limits, None, korean));
    }
    if !news.low.is_empty() {
        let limits = news
            .low
            .iter()
            .map(|low| Low {
                window: low.limit.as_str(),
                remaining_percent: low.remaining_percent,
                floor: low.floor,
                resets_at: value
                    .limit(low.limit)
                    .map(|limit| limit.resets_at_unix_seconds)
                    .filter(|at| *at != 0),
            })
            .collect::<Vec<_>>();
        texts.push(text::floor(
            host,
            &limits,
            (value.age(now) > NAME_TIME_AFTER_SECONDS).then_some(value.observed_at_unix_seconds),
            if blocks {
                Work::BlockedNext
            } else {
                Work::NoticeOnly
            },
            korean,
        ));
    }
    texts
}

/// Whether Hive's own hook refuses this tool's next step below the floor. Codex has no such
/// hook: its running work is stopped only by the monitor, which says so itself.
fn blocks_next(config: &UserSetupConfig, user_root: &Path, tool: SelectedHost) -> bool {
    floor_stop_enabled(&config.usage_guard, tool)
        && match tool {
            SelectedHost::Codex => false,
            SelectedHost::Claude => true,
            SelectedHost::Antigravity => super::antigravity_hook_registered(user_root),
        }
}

fn state_path() -> PathBuf {
    PathBuf::from(".hive/runtime/usage-guard/tools/notices.json")
}

/// Change one tool's record and return what the change found. `None` when nothing is due or the
/// record cannot be read or written: a notice that cannot be claimed is never sent.
fn claim<T>(
    user_root: &Path,
    tool: SelectedHost,
    change: impl Fn(&mut ToolNoticeState) -> Option<T>,
) -> Option<T> {
    let root = reading::open_root(user_root)?;
    let path = state_path();
    for _ in 0..3 {
        let snapshot = root.snapshot_bounded(&path, MAX_STATE_BYTES).ok()?;
        // A record in another shape is a derived file from another build: start a new one.
        let mut state = snapshot
            .bytes()
            .and_then(|bytes| serde_json::from_slice::<NoticeState>(bytes).ok())
            .unwrap_or_default();
        let before = state.clone();
        state.schema_version = 2;
        let due = change(state.tools.entry(tool.as_str().to_owned()).or_default());
        if state == before {
            return due;
        }
        let mut bytes = serde_json::to_vec(&state).ok()?;
        bytes.push(b'\n');
        match root.publish_runtime(&path, &snapshot, &bytes) {
            Ok(_) => return due,
            Err(crate::run::AdapterError::Conflict(_)) => {}
            Err(_) => return None,
        }
    }
    None
}

fn record_outcome(user_root: &Path, tool: SelectedHost, outcome: NotificationOutcome) {
    let Some(root) = reading::open_root(user_root) else {
        return;
    };
    let path = state_path();
    let Ok(snapshot) = root.snapshot_bounded(&path, MAX_STATE_BYTES) else {
        return;
    };
    let Some(mut state) = snapshot
        .bytes()
        .and_then(|bytes| serde_json::from_slice::<NoticeState>(bytes).ok())
    else {
        return;
    };
    if let Some(entry) = state.tools.get_mut(tool.as_str()) {
        entry.outcome = Some(outcome.as_str().to_owned());
    }
    if let Ok(mut bytes) = serde_json::to_vec(&state) {
        bytes.push(b'\n');
        let _ = root.publish_runtime(&path, &snapshot, &bytes);
    }
}

/// Store a reading, then send what it made worth saying. `send` gets the Discord switch, the
/// usage-guard channel and the text.
pub(crate) fn record_with<S>(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
    send: S,
) -> Option<NotificationOutcome>
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let (config, tool) = selected(user_root, &stored.tool)?;
    let _ = reading::write(user_root, stored);
    notify_from_config(&config, user_root, tool, stored, now, send)
}

fn selected(user_root: &Path, tool: &str) -> Option<(UserSetupConfig, SelectedHost)> {
    let config = load_config(user_root)?;
    let tool = super::parse_tool(tool)?;
    config
        .selected_hosts
        .contains(&tool)
        .then_some((config, tool))
}

fn post<S>(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    texts: &[String],
    mut send: S,
) -> Option<NotificationOutcome>
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let discord = &config.usage_guard.discord;
    let channel = discord.channel_for(crate::user_setup::DiscordCategory::UsageGuard);
    let outcome = texts
        .iter()
        .map(|text| send(discord.enabled, channel, text))
        .last()?;
    record_outcome(user_root, tool, outcome);
    Some(outcome)
}

fn notify_from_config<S>(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    stored: &ToolReading,
    now: u64,
    send: S,
) -> Option<NotificationOutcome>
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    if !config.usage_guard.projection_enabled() {
        return None;
    }
    let news = observe_stored(config, user_root, tool, stored, now)?;
    let blocks = blocks_next(config, user_root, tool);
    let texts = messages(tool, &news, stored, blocks, now, korean(config));
    post(config, user_root, tool, &texts, send)
}

fn observe_stored(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    stored: &ToolReading,
    now: u64,
) -> Option<News> {
    let floors = effective_limits(&config.usage_guard, tool);
    claim(user_root, tool, |entry| {
        Some(observe(entry, &floors, stored, now)).filter(|news| !news.is_empty())
    })
}

/// Judge a value that is already stored, without writing it again (OV170-251). It shares the
/// notice record with [`record_with`], so one crossing sends one notice.
pub(crate) fn notify_stored_with<S>(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
    send: S,
) -> Option<NotificationOutcome>
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let (config, tool) = selected(user_root, &stored.tool)?;
    notify_from_config(&config, user_root, tool, stored, now, send)
}

/// The monitor's production path for a stored value.
pub(crate) fn notify_stored(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
) -> Option<NotificationOutcome> {
    if crate::display_options::quiet() {
        return None;
    }
    notify_stored_with(user_root, stored, now, production_send)
}

/// Say once that an announced limit's reset time has passed when no new value arrived.
pub(crate) fn notify_passed_resets_with<S>(user_root: &Path, now: u64, mut send: S)
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let Some(config) = load_config(user_root) else {
        return;
    };
    if !config.usage_guard.projection_enabled() {
        return;
    }
    for tool in TOOLS {
        if !config.selected_hosts.contains(&tool) {
            continue;
        }
        let due = claim(user_root, tool, |entry| {
            Some(passed(entry, now)).filter(|windows| !windows.is_empty())
        });
        if let Some(windows) = due {
            let text = text::reset_time_passed(tool.as_str(), &windows, korean(&config));
            post(&config, user_root, tool, &[text], &mut send);
        }
    }
}

pub(crate) fn notify_passed_resets(user_root: &Path, now: u64) {
    if !crate::display_options::quiet() {
        notify_passed_resets_with(user_root, now, production_send);
    }
}

/// Store a reading and mark its news as said, because another notice already says it with the
/// stop Hive asked for.
pub(crate) fn record_reading_announced(user_root: &Path, stored: &ToolReading) {
    if let Some((config, tool)) = selected(user_root, &stored.tool) {
        let _ = reading::write(user_root, stored);
        let _ = observe_stored(&config, user_root, tool, stored, super::now());
    }
}

/// Production path: store the reading and send through the one Hive Discord bot.
pub(crate) fn record_reading_and_notify(user_root: &Path, stored: &ToolReading) {
    if crate::display_options::quiet() {
        let _ = load_config(user_root)
            .filter(|config| {
                super::parse_tool(&stored.tool)
                    .is_some_and(|tool| config.selected_hosts.contains(&tool))
            })
            .map(|_| reading::write(user_root, stored));
        return;
    }
    let _ = record_with(user_root, stored, super::now(), production_send);
}

/// The one Hive bot. Unit tests never reach the network, whatever the environment holds.
#[cfg(not(test))]
fn production_send(enabled: bool, channel: Option<&str>, text: &str) -> NotificationOutcome {
    crate::discord::notify_content(enabled, channel, text)
}

#[cfg(test)]
fn production_send(enabled: bool, channel: Option<&str>, text: &str) -> NotificationOutcome {
    crate::discord::notify_content_with(enabled, channel, text, |_| None, |_| Err(()))
}
