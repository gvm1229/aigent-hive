//! A measured value past the user's line stays valid until its window resets (OV170-240 A1).
//!
//! Use inside one Claude limit window only grows, so an old reading at or below the line still
//! says the line is crossed. An old reading above the line says nothing about now. This is read
//! only when there is no usable current measurement; a newer reading always wins. That includes the
//! user-level reading of any age: a reset ticket refills a limit before its reset (OV170-329).
use super::{
    auto_mode, read_claude_capture, relay, user_reading, ClaudeCapture, ClaudeCaptureWindow,
    InstalledUsageConfig, SessionBinding,
};
use crate::run::PinnedTarget;
use crate::usage::{self, NormalizedSnapshot, SensorError};
use crate::usage_tools::reading::ToolReading;
use hive_core::usage_policy::UsageSnapshot;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    let store = super::session_store(config.session_store.as_deref(), binding);
    let mut readings = std::iter::once((target, binding))
        .chain(store.as_ref().map(|(store, binding)| (store, binding)))
        .flat_map(|(target, binding)| {
            [
                read_claude_capture(target, binding, sampled_at, true).ok(),
                relay::read_recorded(target, binding, sampled_at, true)
                    .ok()
                    .flatten(),
            ]
        })
        .flatten()
        .collect::<Vec<_>>();
    // The newest reading speaks for each window it has; an older one cannot contradict it.
    readings.sort_by_key(|reading| std::cmp::Reverse(reading.measured_at));
    let newest = readings.first()?.clone();
    let shared = user_reading::stored(config);
    let mut windows: Vec<usage::NormalizedWindow> = Vec::new();
    let mut seen = Vec::new();
    for reading in readings {
        for window in &reading.windows {
            if seen.contains(&window.name) {
                continue;
            }
            seen.push(window.name);
            // The later user-level value answers for this limit itself (`unmeasured::open_slots`).
            let replaced = shared.as_ref().is_some_and(|shared| {
                shared
                    .later_value(window.name, reading.measured_at, now)
                    .is_some()
            });
            if !replaced && past_line(&config.auto_view, "claude", &reading, window, now) {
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

/// Whether this one window of `reading` is past the user's line.
pub(super) fn past_line(
    view: &auto_mode::AutoView,
    host: &str,
    reading: &NormalizedSnapshot,
    window: &usage::NormalizedWindow,
    now: u64,
) -> bool {
    let single = NormalizedSnapshot {
        expires_at: window.resets_at,
        windows: vec![window.clone()],
        ..reading.clone()
    };
    auto_mode::decide(view, host, &single, now).is_ok_and(|decision| decision.block.is_some())
}

/// Claude Code may leave out one limit of a new capture on its own. A window of this session's
/// previous capture that is past the user's line and has not reset stays in the new one. When the
/// user-level reading `shared` measured that limit later, its value is judged and kept instead.
pub(super) fn keep_omitted(
    target: &PinnedTarget,
    binding: &SessionBinding,
    capture: &mut ClaudeCapture,
    shared: Option<&ToolReading>,
    view: impl FnOnce() -> Option<auto_mode::AutoView>,
) {
    let now = capture.received_at_unix_seconds;
    let Ok(previous) =
        read_claude_capture(target, binding, UNIX_EPOCH + Duration::from_secs(now), true)
    else {
        return;
    };
    let omitted = previous
        .windows
        .iter()
        .filter(|window| capture.windows.iter().all(|new| new.name != window.name))
        .collect::<Vec<_>>();
    if omitted.is_empty() {
        return;
    }
    let Some(view) = view() else {
        return;
    };
    for window in omitted {
        let mut window = window.clone();
        if let Some(later) =
            shared.and_then(|shared| shared.later_value(window.name, previous.measured_at, now))
        {
            window.remaining_percent = later.remaining_percent;
            window.resets_at = later.resets_at_unix_seconds;
        }
        if window.resets_at > now && past_line(&view, "claude", &previous, &window, now) {
            capture.windows.push(ClaudeCaptureWindow {
                name: window.name.to_owned(),
                window_minutes: window.window_minutes,
                remaining_percent: window.remaining_percent,
                resets_at_unix_seconds: window.resets_at,
            });
        }
    }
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
