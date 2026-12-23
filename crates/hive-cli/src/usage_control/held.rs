//! A measured value past the user's line stays valid until its window resets (OV170-240 A1).
//!
//! Use inside one Claude limit window only grows, so an old reading at or below the line still
//! says the line is crossed. An old reading above the line says nothing about now. This is read
//! only when there is no usable current measurement; a newer reading always wins.
use super::{
    auto_mode, evaluate_host_decision, read_claude_capture, relay, InstalledUsageConfig,
    SessionBinding,
};
use crate::run::PinnedTarget;
use crate::usage::{self, NormalizedSnapshot, SensorError};
use hive_core::usage_guard::{UsageDecision, UsagePolicy, UsageSnapshot};
use std::time::{SystemTime, UNIX_EPOCH};

/// The windows of this session's last readings that crossed the user's line and have not reset
/// yet, or `None`. `checks` are the stop-line and zero-quota checks of `hard-cap`.
pub(super) fn crossing(
    target: &PinnedTarget,
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    error: &SensorError,
    checks: (bool, bool),
    sampled_at: SystemTime,
) -> Option<NormalizedSnapshot> {
    if config.primary_host != "claude" || *error == SensorError::NotApplicable {
        return None;
    }
    let now = sampled_at.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let mut readings = [
        read_claude_capture(target, binding, sampled_at, true).ok(),
        relay::read_recorded(target, binding, sampled_at, true)
            .ok()
            .flatten(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    // The newest reading speaks for each window it has; an older one cannot contradict it.
    readings.sort_by_key(|reading| std::cmp::Reverse(reading.measured_at));
    let newest = readings.first()?.clone();
    // The older single threshold looks at the weekly window only when there is no 5-hour one.
    let has_session = readings.iter().any(|reading| {
        reading
            .windows
            .iter()
            .any(|window| window.name == "session")
    });
    let mut windows: Vec<usage::NormalizedWindow> = Vec::new();
    let mut seen = Vec::new();
    for reading in readings {
        for window in &reading.windows {
            if seen.contains(&window.name) {
                continue;
            }
            seen.push(window.name);
            let single = NormalizedSnapshot {
                expires_at: window.resets_at,
                windows: vec![window.clone()],
                ..reading.clone()
            };
            let legacy_hidden = !config.mode_view.is_auto()
                && config.guarded_windows.is_none()
                && window.name == "weekly"
                && has_session;
            if !legacy_hidden && past_the_line(config, &single, checks, now) {
                windows.push(window.clone());
            }
        }
    }
    let expires_at = windows.iter().map(|window| window.resets_at).min()?;
    Some(NormalizedSnapshot {
        expires_at,
        windows,
        recovery: None,
        model_windows: Vec::new(),
        model_windows_read: false,
        ..newest
    })
}

/// The same values with the expiry a reading of their age has.
pub(super) fn as_expired(mut snapshots: Vec<UsageSnapshot>) -> Vec<UsageSnapshot> {
    for snapshot in &mut snapshots {
        snapshot.expires_at_unix_seconds = snapshot
            .measured_at_unix_seconds
            .saturating_add_unsigned(super::CLAUDE_CAPTURE_MAX_AGE_SECONDS);
    }
    snapshots
}

/// Whether this one window alone crosses the line the user's mode sets.
fn past_the_line(
    config: &InstalledUsageConfig,
    single: &NormalizedSnapshot,
    (threshold_enabled, zero_enabled): (bool, bool),
    now: u64,
) -> bool {
    if config.mode_view.is_auto() {
        return auto_mode::decide(&config.mode_view, "claude", single, now)
            .is_ok_and(|decision| decision.block.is_some());
    }
    let window = &single.core_snapshots()[0];
    let guarded = config.guarded_windows.as_deref().map(|guarded| {
        guarded
            .iter()
            .copied()
            .filter(|entry| window.quota_pool.is_some() || entry.window() == window.quota_window)
            .collect::<Vec<_>>()
    });
    let (Ok(now), Ok(policy)) = (
        i64::try_from(now),
        UsagePolicy::new(
            &single.sensor_id,
            &single.sensor_version,
            &single.provider,
            &single.account_digest,
        )
        .with_stop_remaining_percent(config.threshold),
    ) else {
        return false;
    };
    matches!(
        evaluate_host_decision(
            &policy,
            guarded.as_deref(),
            std::slice::from_ref(window),
            now,
            threshold_enabled,
            zero_enabled,
        ),
        UsageDecision::Block(_)
    )
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
