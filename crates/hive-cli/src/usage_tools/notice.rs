//! Discord notices about each tool's measured usage (OV170-053 fix 3, OV170-251).
//!
//! Every limit of every tool has its own record in
//! `.hive/runtime/usage-readings/tools/notices.json`. A value at or below the floor sends one notice
//! per limit period, however the value moves afterwards and whoever reports it (OV170-332). A
//! measured weekly reset sends one notice; a 5-hour limit resets several times a day, so its reset
//! is said only after its floor had been reached. A sharp rise inside one period is a refill and
//! counts as a reset: a later drop is news again. When an announced reset time passes and no new
//! value arrives, one notice says so. A value measured before the last one seen changes nothing.
//! Only measured values are announced: a missing or old value, or a monitor error, never is.
//! The claim is written before the send, so two writers never both send. The record outlives the
//! monitor, and fields of a later build are ignored instead of discarding the record.
//! A notice that did not reach Discord waits in the record (OV170-445): an app's hook may have no
//! bot token while the monitor has one. Whoever takes it next removes it before sending, and it is
//! dropped once its value is too old to be news.
use super::reading::{
    self, follows, refilled, same_period, Limit, LimitReading, ToolReading, NEW_PERIOD_SECONDS,
};
use super::{effective_limits, korean, load_config, Crossing, EffectiveLimits, TOOLS};
use crate::discord::NotificationOutcome;
use crate::usage_notice::{self as text, Advice, Shown};
use crate::user_setup::{SelectedHost, UserSetupConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_STATE_BYTES: usize = 16 * 1024;
/// Running periods kept per limit: two accounts or model pools can report side by side.
const MAX_PERIODS: usize = 8;
/// A value older than this names its measuring time in the notice.
const NAME_TIME_AFTER_SECONDS: u64 = 5 * 60;
/// Unsent notices kept per tool, so the record stays within [`MAX_STATE_BYTES`].
const MAX_PENDING: usize = 3;
/// A refused or lost delivery is not tried again sooner than this.
const RETRY_AFTER_SECONDS: u64 = 60;

/// A notice that did not reach Discord yet.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(super) struct Pending {
    pub(super) text: String,
    /// From this time on it is old news and is dropped.
    pub(super) expires_at: u64,
    #[serde(default)]
    pub(super) not_before: u64,
}

/// The last value seen for one limit.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(super) struct Seen {
    pub(super) remaining_percent: f64,
    pub(super) resets_at: u64,
    /// When it was measured; `0` in a record from before OV170-332.
    #[serde(default)]
    pub(super) observed_at: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(super) struct ToolNoticeState {
    /// Limits at or below their floor that were announced, with their reset time (0: unknown).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) crossed: BTreeMap<String, u64>,
    /// Reset times of the periods whose reached floor was announced and that still run.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) told: BTreeMap<String, Vec<u64>>,
    /// Reset times of the running periods whose start was seen, so two accounts or model pools
    /// that report in turn do not start them again and again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) begun: BTreeMap<String, Vec<u64>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) seen: BTreeMap<String, Seen>,
    /// Limits whose passed reset time was announced; the new value is not news any more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) reset_told: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) pending: Vec<Pending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) outcome: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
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

/// The periods in `known` that still run at `now`.
fn running(known: Option<Vec<u64>>, now: u64) -> Vec<u64> {
    let mut known = known.unwrap_or_default();
    known.retain(|at| *at == 0 || *at > now);
    known
}

/// Keep `periods` for `key`, the latest [`MAX_PERIODS`] of them.
fn keep(record: &mut BTreeMap<String, Vec<u64>>, key: &str, mut periods: Vec<u64>) {
    let extra = periods.len().saturating_sub(MAX_PERIODS);
    periods.drain(..extra);
    if !periods.is_empty() {
        record.insert(key.to_owned(), periods);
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
        let old = entry.seen.get(&key).cloned();
        if let Some(old) = &old {
            let last = LimitReading {
                remaining_percent: old.remaining_percent,
                resets_at_unix_seconds: old.resets_at,
            };
            let measured_at = value.observed_at_unix_seconds;
            if !follows((&last, old.observed_at), (current, measured_at), now) {
                continue;
            }
        }
        let mut begun = running(entry.begun.remove(&key), now);
        let mut told = running(entry.told.remove(&key), now);
        // A record from before OV170-332 names only the last announced period.
        if let Some(at) = entry.crossed.get(&key).filter(|at| **at == 0 || **at > now) {
            if !told.contains(at) {
                told.push(*at);
            }
        }
        let was_low = !told.is_empty() || entry.crossed.contains_key(&key);
        let later = old.as_ref().is_some_and(|old| {
            old.resets_at != 0 && resets_at > old.resets_at.saturating_add(NEW_PERIOD_SECONDS)
        });
        let new_period = later
            && !begun.iter().any(|at| same_period(*at, resets_at))
            && old
                .as_ref()
                .is_some_and(|old| left >= old.remaining_percent + 1.0);
        let refill = old.as_ref().is_some_and(|old| {
            same_period(old.resets_at, resets_at)
                && refilled(old.remaining_percent, left, floors.floor(limit))
        });
        if new_period {
            begun.push(resets_at);
        }
        if new_period || refill {
            entry.crossed.remove(&key);
            told.retain(|at| !same_period(*at, resets_at));
            let said = entry.reset_told.contains(&key);
            entry.reset_told.retain(|other| *other != key);
            if !said && (was_low || limit == Limit::Weekly) {
                news.reset.push((limit, left));
            }
        }
        let low = floors
            .floor(limit)
            .is_some_and(|floor| left <= f64::from(floor));
        if low && !told.iter().any(|at| same_period(*at, resets_at)) {
            // A running period whose reset time only moved is still the announced one.
            let moved = later
                && !new_period
                && old.as_ref().is_some_and(|old| {
                    old.resets_at > now && told.iter().any(|at| same_period(*at, old.resets_at))
                });
            told.push(resets_at);
            entry.crossed.insert(key.clone(), resets_at);
            if !moved {
                news.low.push(Crossing {
                    limit,
                    remaining_percent: left,
                    floor: floors.floor(limit).unwrap_or_default(),
                });
            }
        }
        if resets_at != 0 {
            // The period announced without a reset time is this one.
            for at in told.iter_mut().filter(|at| **at == 0) {
                *at = resets_at;
            }
            if let Some(at) = entry.crossed.get_mut(&key).filter(|at| **at == 0) {
                *at = resets_at;
            }
        }
        keep(&mut entry.told, &key, told);
        keep(&mut entry.begun, &key, begun);
        entry.seen.insert(
            key,
            Seen {
                remaining_percent: left,
                resets_at,
                observed_at: value.observed_at_unix_seconds,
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

/// The messages for `news`: a reset first, then a reached floor that ends with `advice`. A floor
/// notice shows every measured limit of the tool, not only the one that just crossed (OV170-373).
pub(super) fn messages(
    tool: SelectedHost,
    news: &News,
    floors: &EffectiveLimits,
    value: &ToolReading,
    now: u64,
    korean: bool,
    advice: Option<Advice>,
) -> Vec<String> {
    let host = tool.as_str();
    let mut texts = Vec::new();
    if !news.reset.is_empty() {
        let limits = news
            .reset
            .iter()
            .map(|(limit, left)| (limit.as_str(), Some(*left)))
            .collect::<Vec<_>>();
        texts.push(text::reset(host, &limits, korean));
    }
    if !news.low.is_empty() {
        let limits = Limit::ALL
            .into_iter()
            .filter_map(|limit| {
                let current = value.limit(limit)?;
                let resets_at =
                    Some(current.resets_at_unix_seconds).filter(|resets_at| *resets_at != 0);
                // A value from a period that already ended says nothing about now.
                if resets_at.is_some_and(|at| at <= now) {
                    return None;
                }
                Some(Shown {
                    window: limit.as_str(),
                    remaining_percent: current.remaining_percent,
                    floor: floors.floor(limit),
                    resets_at,
                    pool: value
                        .pools
                        .get(limit.as_str())
                        .and_then(|pool| text::pool_name(pool, korean)),
                })
            })
            .collect::<Vec<_>>();
        texts.push(text::floor(
            host,
            &limits,
            (value.age(now) > NAME_TIME_AFTER_SECONDS).then_some(value.observed_at_unix_seconds),
            korean,
            advice,
        ));
    }
    texts
}

fn state_path() -> PathBuf {
    PathBuf::from(".hive/runtime/usage-readings/tools/notices.json")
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
        // A damaged record is a derived file: start a new one.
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
            Ok(true) => return due,
            // `false`: another process wrote these very bytes first, so the claim is its own.
            Ok(false) | Err(crate::run::AdapterError::Conflict(_)) => {}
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
/// usage-monitor channel and the text.
pub(crate) fn record_with<S>(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
    mut send: S,
) -> Option<NotificationOutcome>
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let (config, tool) = selected(user_root, &stored.tool)?;
    send_pending_with(user_root, now, &mut send);
    let kept = super::with_omitted_crossings(&config, user_root, stored, now);
    let _ = reading::write(user_root, &kept, now);
    // A newer value of another session is stored: this one is no news (OV170-332).
    if reading::read(user_root, &stored.tool)
        .is_some_and(|current| !stored.supersedes(&current, now))
    {
        return None;
    }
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

/// A notice about a value measured at `measured_at`: news as long as that value is.
fn news_until(text: String, measured_at: u64, now: u64) -> Pending {
    Pending {
        text,
        expires_at: measured_at
            .min(now)
            .saturating_add(reading::STALE_AFTER_SECONDS),
        not_before: 0,
    }
}

/// Send each notice and keep the ones that did not arrive for a later try.
fn post<S>(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    notices: Vec<Pending>,
    now: u64,
    mut send: S,
) -> Option<NotificationOutcome>
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let discord = &config.usage_monitor.discord;
    let channel = discord.channel_for(crate::user_setup::DiscordCategory::UsageMonitor);
    let mut unsent = Vec::new();
    let mut last = None;
    for mut notice in notices {
        let outcome = send(discord.enabled, channel, &notice.text);
        last = Some(outcome);
        notice.not_before = match outcome {
            // Another process of this user may have the token.
            NotificationOutcome::MissingBotToken | NotificationOutcome::InvalidBotToken => 0,
            NotificationOutcome::DeliveryFailed => now.saturating_add(RETRY_AFTER_SECONDS),
            // Sent, or Discord notices are not set up: nothing waits.
            NotificationOutcome::Sent
            | NotificationOutcome::Disabled
            | NotificationOutcome::ChannelNotConfigured
            | NotificationOutcome::InvalidChannelId => continue,
        };
        unsent.push(notice);
    }
    if !unsent.is_empty() {
        let _ = claim(user_root, tool, |entry| {
            entry.pending.extend(unsent.iter().cloned());
            let extra = entry.pending.len().saturating_sub(MAX_PENDING);
            entry.pending.drain(..extra);
            Some(())
        });
    }
    let outcome = last?;
    record_outcome(user_root, tool, outcome);
    Some(outcome)
}

/// Send the notices that wait from an earlier try, taking each one before it is sent.
pub(crate) fn send_pending_with<S>(user_root: &Path, now: u64, mut send: S)
where
    S: FnMut(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let Some(config) = load_config(user_root) else {
        return;
    };
    if !config.usage_monitor.projection_enabled() {
        return;
    }
    for tool in TOOLS {
        if !config.selected_hosts.contains(&tool) {
            continue;
        }
        let due = claim(user_root, tool, |entry| {
            entry.pending.retain(|notice| notice.expires_at > now);
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut entry.pending)
                .into_iter()
                .partition(|notice| notice.not_before <= now);
            entry.pending = later;
            Some(due).filter(|due| !due.is_empty())
        });
        if let Some(due) = due {
            post(&config, user_root, tool, due, now, &mut send);
        }
    }
}

pub(crate) fn send_pending(user_root: &Path, now: u64) {
    if !crate::display_options::quiet() {
        send_pending_with(user_root, now, production_send);
    }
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
    if !config.usage_monitor.projection_enabled() {
        return None;
    }
    let floors = effective_limits(&config.usage_monitor, tool);
    let news = claim(user_root, tool, |entry| {
        Some(observe(entry, &floors, stored, now)).filter(|news| !news.is_empty())
    })?;
    let korean = korean(config);
    let advice = crate::usage_control::recommend_reading(
        &config.usage_monitor,
        tool,
        Some(stored),
        now,
        korean,
    )
    .map(|advice| advice.short());
    // A floor notice is also old news once a limit it names was reset.
    let period_end = news
        .low
        .iter()
        .filter_map(|crossing| stored.limit(crossing.limit))
        .map(|current| current.resets_at_unix_seconds)
        .filter(|at| *at != 0)
        .min();
    let has_reset = !news.reset.is_empty();
    let notices = messages(tool, &news, &floors, stored, now, korean, advice)
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            let mut notice = news_until(text, stored.observed_at_unix_seconds, now);
            // The reset text comes first; every other text names a reached floor.
            if !(has_reset && index == 0) {
                notice.expires_at =
                    period_end.map_or(notice.expires_at, |end| notice.expires_at.min(end));
            }
            notice
        })
        .collect();
    post(config, user_root, tool, notices, now, send)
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
    if !config.usage_monitor.projection_enabled() {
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
            let notice = news_until(text, now, now);
            post(&config, user_root, tool, vec![notice], now, &mut send);
        }
    }
}

pub(crate) fn notify_passed_resets(user_root: &Path, now: u64) {
    if !crate::display_options::quiet() {
        notify_passed_resets_with(user_root, now, production_send);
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
            .map(|_| reading::write(user_root, stored, super::now()));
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
