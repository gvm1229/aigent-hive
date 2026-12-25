//! The user's newest reading of one tool stands in for a session without its own (OV170-329).
//!
//! Every screen of one account shares its limits, so the reading any of them stored in the user
//! root (`usage_tools::reading`) judges a session that has no current value: a terminal with
//! hooks off, or an app before its first answer. Only a reading of the last 15 minutes counts; an
//! older one says nothing about now, apart from a crossed line that lasts until its reset.
use super::{InstalledUsageConfig, SessionBinding};
use crate::usage::{NormalizedSnapshot, NormalizedWindow, SensorError};
use crate::usage_tools::reading::{self, Limit, LimitReading, STALE_AFTER_SECONDS};
use hive_core::usage_policy::relay::MeasurementTrust;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const SENSOR_ID: &str = "hive-user-reading";
const FIVE_HOURS: u64 = 5 * 60 * 60;

/// The current user-level reading of the session's tool as a measurement, or `None`.
pub(super) fn current(
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    error: &SensorError,
    sampled_at: SystemTime,
) -> Option<NormalizedSnapshot> {
    // This session's account has no limit, so another account's reading does not describe it.
    if *error == SensorError::NotApplicable {
        return None;
    }
    let now = sampled_at.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let user_root = config
        .session_store
        .clone()
        .or_else(super::default_user_root)?;
    let host = config.primary_host.as_str();
    let stored = reading::read(&user_root, host)
        .filter(|stored| !stored.stale(now) && stored.observed_at_unix_seconds <= now + 5)?;
    let windows = Limit::ALL
        .into_iter()
        .filter_map(|limit| window(host, limit, stored.limit(limit)?, now))
        .collect::<Vec<_>>();
    if windows.is_empty() {
        return None;
    }
    Some(NormalizedSnapshot {
        sensor_id: SENSOR_ID.to_owned(),
        sensor_version: stored.source.clone(),
        provider: host.to_owned(),
        account_digest: binding.session_digest.clone(),
        measured_at: stored.observed_at_unix_seconds,
        expires_at: windows.iter().map(|window| window.resets_at).fold(
            stored.observed_at_unix_seconds + STALE_AFTER_SECONDS + 1,
            u64::min,
        ),
        source_confidence: if stored
            .source
            .starts_with(MeasurementTrust::AgentRelayed.as_str())
        {
            MeasurementTrust::AgentRelayed
        } else {
            MeasurementTrust::Local
        }
        .as_str()
        .to_owned(),
        windows,
        recovery: None,
        model_windows: Vec::new(),
        model_windows_read: false,
    })
}

/// One limit that has a current value; a limit that reset since the reading has none.
fn window(host: &str, limit: Limit, value: &LimitReading, now: u64) -> Option<NormalizedWindow> {
    let (name, minutes) = match limit {
        Limit::FiveHour => ("session", 300),
        Limit::Weekly => ("weekly", 10_080),
    };
    let resets_at = match value.resets_at_unix_seconds {
        // A 5-hour limit that has not started is full until a full window from now.
        0 if limit == Limit::FiveHour && value.remaining_percent >= 100.0 => now + FIVE_HOURS,
        resets_at if resets_at > now => resets_at,
        _ => return None,
    };
    // Antigravity reports pools per provider; the stored reading keeps the lowest of each length.
    let pooled = host == "antigravity";
    Some(NormalizedWindow {
        name: if pooled { "provider" } else { name },
        quota_pool: pooled.then(|| limit.as_str()),
        window_minutes: Some(minutes),
        remaining_percent: value.remaining_percent,
        resets_at,
        recovery_signal: None,
    })
}

#[cfg(test)]
#[path = "user_reading_tests.rs"]
mod tests;
