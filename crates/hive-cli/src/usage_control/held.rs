//! A measured value past the user's line stays valid until its window resets (OV170-240 A1).
//!
//! Use inside one Claude limit window only grows, so an old reading at or below the line still
//! says the line is crossed. An old reading above the line says nothing about now. This is read
//! only when there is no usable current measurement; a newer reading always wins.
use super::{auto_mode, read_claude_capture, relay, InstalledUsageConfig, SessionBinding};
use crate::run::PinnedTarget;
use crate::usage::{self, NormalizedSnapshot, SensorError};
use hive_core::usage_policy::UsageSnapshot;
use std::time::{SystemTime, UNIX_EPOCH};

/// The windows of this session's last readings that crossed the user's line and have not reset
/// yet, or `None`.
pub(super) fn crossing(
    target: &PinnedTarget,
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    error: &SensorError,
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
            if auto_mode::decide(&config.auto_view, "claude", &single, now)
                .is_ok_and(|decision| decision.block.is_some())
            {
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

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
