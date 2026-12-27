use crate::run::AdapterError;
use hive_core::usage_policy::{detect_usage_reset, official_recovery_signal, UsageSnapshot};
use serde::{Deserialize, Serialize};

pub(super) const POLL_SECONDS: u64 = 15;
pub(super) const BLIND_SECONDS: u64 = 60;
/// A controller loop pause this long means the computer slept or the process was frozen.
pub(super) const STALL_SECONDS: u64 = 30;
/// After such a pause the host app needs time to come back before readings count again.
pub(super) const RESUME_GRACE_SECONDS: u64 = 120;
/// Monotonic controller deadlines, independent of the sensor worker and wall clock.
pub(super) struct Cadence {
    pub next_sample: std::time::Duration,
    last_good: std::time::Duration,
    prior_gap: std::time::Duration,
}
impl Cadence {
    pub fn new() -> Self {
        Self {
            next_sample: std::time::Duration::ZERO,
            last_good: std::time::Duration::ZERO,
            prior_gap: std::time::Duration::ZERO,
        }
    }
    pub fn with_gap(gap: std::time::Duration) -> Self {
        Self {
            prior_gap: gap,
            ..Self::new()
        }
    }
    pub fn begin(&mut self, at: std::time::Duration) {
        self.next_sample = at + std::time::Duration::from_secs(POLL_SECONDS);
    }
    pub fn complete(&mut self, at: std::time::Duration, success: bool) {
        if success {
            self.last_good = at;
            self.prior_gap = std::time::Duration::ZERO;
        } else {
            self.next_sample = at + std::time::Duration::from_secs(2);
        }
    }
    /// Re-arm after a sleep or freeze: the pause is not an observation gap, and the host
    /// app gets a grace window to answer again (OV170-078).
    pub fn resume(&mut self, at: std::time::Duration) {
        self.last_good = at + std::time::Duration::from_secs(RESUME_GRACE_SECONDS);
        self.prior_gap = std::time::Duration::ZERO;
        self.next_sample = at;
    }
    pub fn idle(&mut self, at: std::time::Duration) {
        self.last_good = at;
        self.prior_gap = std::time::Duration::ZERO;
        self.next_sample = at;
    }
    pub fn blind(&self, at: std::time::Duration) -> bool {
        self.gap(at).as_secs() >= BLIND_SECONDS
    }
    pub fn gap(&self, at: std::time::Duration) -> std::time::Duration {
        at.saturating_sub(self.last_good)
            .saturating_add(self.prior_gap)
    }
}

/// What the monitor measured last and what it noticed. Records of an earlier Hive may carry
/// more fields, such as stop requests; they are ignored and not written again (ADR-0032).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct MonitorState {
    pub schema_version: u8,
    pub generation: u64,
    pub account_digest: Option<String>,
    pub baseline: Vec<UsageSnapshot>,
    pub last_success: Option<u64>,
    #[serde(default)]
    pub last_success_uptime_ms: Option<u64>,
    #[serde(default)]
    pub watch_started_uptime_ms: Option<u64>,
    pub heartbeat: u64,
    #[serde(default)]
    pub heartbeat_uptime_ms: Option<u64>,
    #[serde(default)]
    pub controller_pid: Option<u32>,
    #[serde(default)]
    pub controller_identity: Option<String>,
    #[serde(default)]
    pub runtime_version: Option<String>,
    /// The latest reset, measurement gap or monitor error, for `status` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_outage_noticed_at: Option<u64>,
    #[serde(default)]
    pub observation_count: u64,
    #[serde(default)]
    pub observation_watch_started_at: Option<u64>,
    #[serde(default)]
    pub last_query_error: Option<String>,
    #[serde(default)]
    pub last_query_source: Option<String>,
    #[serde(default)]
    pub primary_query_error: Option<String>,
    #[serde(default)]
    pub consecutive_query_failures: u64,
    #[serde(default)]
    pub query_elapsed_ms: Option<u64>,
    /// Wall time of the last detected sleep/freeze resume.
    #[serde(default)]
    pub resumed_at: Option<u64>,
    #[serde(default)]
    pub app_alive: bool,
    /// Whether this monitor found the Discord bot token at its latest lookup; never the token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord_token: Option<TokenLookup>,
}

/// The result name of [`crate::discord::token::state`] and when this process first saw it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct TokenLookup {
    pub result: String,
    pub since: u64,
}

/// One thing the monitor noticed. It is a record: nothing is stopped and no notice is sent for it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Event {
    pub reason: String,
    pub detected_at: u64,
    #[serde(default)]
    pub query_error: Option<String>,
    /// Which limits reset (`five-hour`, `weekly`, `provider`); empty for other events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reset_windows: Vec<String>,
}

impl MonitorState {
    pub fn record_query(&mut self, sample: super::sensor::Sample, at: u64) -> (bool, bool) {
        self.last_query_source = Some(sample.source.to_owned());
        if sample.primary_error.as_deref() != Some("independent-observation-requested") {
            self.primary_query_error = sample.primary_error;
        }
        let outcome = sample.snapshots.and_then(|snapshots| {
            self.observe_confirmed(&snapshots, at, sample.source == "fresh-process")
                .map_err(|error| error.message().to_owned())
        });
        self.last_query_error = outcome.as_ref().err().cloned();
        let success = outcome.is_ok();
        if success {
            self.last_success_uptime_ms = super::sensor::uptime_ms();
        }
        self.consecutive_query_failures = if success {
            0
        } else {
            self.consecutive_query_failures.saturating_add(1)
        };
        let needs_independent = outcome
            .as_ref()
            .err()
            .is_some_and(|error| error.ends_with("requires-independent-observation"));
        (success, needs_independent)
    }
    /// Like `record_query`, but the first reading after a monitor start or upgrade only
    /// re-baselines: a baseline saved by an earlier process (or an older monitor copy) is never
    /// compared, so it cannot record a reset. A failed reading keeps the
    /// saved baseline for the next try (OV170-053 follow-up).
    pub fn record_query_after_start(
        &mut self,
        sample: super::sensor::Sample,
        at: u64,
        rebaseline: bool,
    ) -> (bool, bool) {
        let saved = rebaseline.then(|| std::mem::take(&mut self.baseline));
        let result = self.record_query(sample, at);
        if let Some(saved) = saved.filter(|_| !result.0) {
            self.baseline = saved;
        }
        result
    }

    /// The limits (`five-hour`, `weekly`, `provider`) whose quota reset against the baseline:
    /// a new provider period (rollover) or a fresh rise in remaining quota, per window.
    fn reset_windows(&self, current: &[UsageSnapshot]) -> Vec<String> {
        let mut windows: Vec<String> = current
            .iter()
            .filter(|item| {
                // A provider period rollover is inferred from reset times, so it is skipped
                // when the provider sends an official recovery signal (OV170-170); then only
                // `detect_usage_reset`'s blocked -> allowed transition counts.
                self.baseline.iter().any(|old| {
                    same_window(item, old)
                        && !official_recovery_signal(item, old)
                        // No rollover is inferred without both reset times (OV170-177).
                        && item.reset_time_known()
                        && old.reset_time_known()
                        && item.measured_at_unix_seconds >= old.resets_at_unix_seconds
                        && item.resets_at_unix_seconds
                            > old.resets_at_unix_seconds.saturating_add(2)
                }) || detect_usage_reset(std::slice::from_ref(*item), &self.baseline).is_some()
            })
            .map(|item| window_name(item.quota_window).to_owned())
            .collect();
        windows.sort();
        windows.dedup();
        windows
    }

    /// Keep the latest lookup result; an unchanged one keeps its time.
    pub fn note_token_lookup(&mut self, result: Option<&str>, at: u64) {
        if self.discord_token.as_ref().map(|kept| kept.result.as_str()) != result {
            self.discord_token = result.map(|result| TokenLookup {
                result: result.to_owned(),
                since: at,
            });
        }
    }

    pub fn new() -> Self {
        Self {
            schema_version: 3,
            ..Self::default()
        }
    }

    pub fn observation_gap(&mut self, active: bool, at: u64) -> std::time::Duration {
        if !active {
            self.observation_watch_started_at = None;
            return std::time::Duration::ZERO;
        }
        let started = *self.observation_watch_started_at.get_or_insert(at);
        let anchor = self
            .last_success
            .filter(|last| *last >= started)
            .unwrap_or(started);
        if anchor > at {
            return std::time::Duration::from_secs(BLIND_SECONDS);
        }
        std::time::Duration::from_secs(at - anchor)
    }

    pub fn observation_gap_monotonic(
        &mut self,
        active: bool,
        at: u64,
        uptime: Option<u64>,
    ) -> std::time::Duration {
        if !active {
            self.watch_started_uptime_ms = None;
            return self.observation_gap(false, at);
        }
        if let Some(tick) = uptime {
            let started = *self.watch_started_uptime_ms.get_or_insert(tick);
            let anchor = self
                .last_success_uptime_ms
                .filter(|good| *good >= started)
                .unwrap_or(started);
            if tick >= anchor {
                // Persisted monotonic readings survive helper/controller replacement.
                return std::time::Duration::from_millis(tick - anchor);
            }
            // Reboot or damaged persisted ticks: require fresh data, never manufacture health.
        }
        self.observation_gap(true, at)
    }

    pub fn record_event(&mut self, reason: &str, now: u64, reset_windows: Vec<String>) {
        self.generation = self.generation.saturating_add(1);
        self.event = Some(Event {
            reason: reason.to_owned(),
            detected_at: now,
            query_error: self.last_query_error.clone(),
            reset_windows,
        });
    }

    /// A baseline is historical evidence, not a reusable permission to run.
    #[cfg(test)]
    pub fn observe(&mut self, current: &[UsageSnapshot], now: u64) -> Result<(), AdapterError> {
        self.observe_confirmed(current, now, false)
    }

    #[allow(clippy::too_many_lines)]
    pub fn observe_confirmed(
        &mut self,
        current: &[UsageSnapshot],
        now: u64,
        independent: bool,
    ) -> Result<(), AdapterError> {
        let first = current
            .first()
            .ok_or_else(|| invalid("empty observation"))?;
        if current.len() > 8
            || first.account_scope_digest.len() != 71
            || !first.account_scope_digest.starts_with("sha256:")
            || !first.account_scope_digest[7..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid("invalid observation identity"));
        }
        for (index, item) in current.iter().enumerate() {
            if item.host_scope != "codex"
                || item.account_scope_digest != first.account_scope_digest
                || !item.remaining_percent.is_finite()
                || !(0.0..=100.0).contains(&item.remaining_percent)
                || item.measured_at_unix_seconds < 0
                || item.measured_at_unix_seconds > i64::try_from(now).unwrap_or(i64::MAX)
                || i64::try_from(now).unwrap_or(i64::MAX) - item.measured_at_unix_seconds > 5
                || item.expires_at_unix_seconds <= i64::try_from(now).unwrap_or(i64::MAX)
                || item.resets_at_unix_seconds <= item.measured_at_unix_seconds
                || current[..index]
                    .iter()
                    .any(|other| same_window(item, other))
            {
                return Err(invalid("stale or invalid usage observation"));
            }
        }
        if self
            .account_digest
            .as_ref()
            .is_some_and(|account| account != &first.account_scope_digest)
        {
            if !independent {
                return Err(invalid("account-change-requires-independent-observation"));
            }
            self.baseline.clear();
        }
        if !self.baseline.is_empty() {
            if (current.len() != self.baseline.len()
                || current
                    .iter()
                    .any(|item| !self.baseline.iter().any(|old| same_window(item, old))))
                && !independent
            {
                return Err(invalid(
                    "quota-window-change-requires-independent-observation",
                ));
            }
            if current.iter().any(|item| {
                self.baseline.iter().any(|old| {
                    same_window(item, old)
                        && item.measured_at_unix_seconds < old.measured_at_unix_seconds
                })
            }) {
                if !independent {
                    return Err(invalid(
                        "measurement-time-regression-requires-independent-observation",
                    ));
                }
                // The native API carries quota data, not a provider measurement timestamp.
                // A separate fresh request confirms a corrected local clock. Do not compare
                // reset evidence across the discarded clock epoch.
                self.baseline.clear();
            }
            if current.iter().any(|item| {
                self.baseline.iter().any(|old| {
                    same_window(item, old)
                        && item.reset_time_known()
                        && old.reset_time_known()
                        && item.resets_at_unix_seconds.saturating_add(2)
                            < old.resets_at_unix_seconds
                })
            }) && !independent
            {
                return Err(invalid(
                    "reset-schedule-correction-requires-independent-observation",
                ));
            }
            // Each limit resets on its own: a 5-hour reset refreshes only the 5-hour window and
            // never weekly, so the event names exactly the limits that reset (OV170-053).
            // A provider-confirmed new period also detects a refill hidden by fast consumption.
            let reset_windows = self.reset_windows(current);
            if !reset_windows.is_empty() {
                self.record_event(reset_reason(&reset_windows), now, reset_windows);
            }
        }
        self.account_digest = Some(first.account_scope_digest.clone());
        let mut next = current.to_vec();
        for item in &mut next {
            if let Some(old) = self.baseline.iter().find(|old| same_window(item, old)) {
                // Native reset timestamps are rounded from a countdown and can move by a second.
                // Keep the period anchor stable; this never suppresses a remaining-quota increase.
                if item
                    .resets_at_unix_seconds
                    .abs_diff(old.resets_at_unix_seconds)
                    <= 2
                {
                    item.resets_at_unix_seconds = old.resets_at_unix_seconds;
                }
            }
        }
        self.baseline = next;
        self.observation_outage_noticed_at = None;
        self.last_success = Some(now);
        if self
            .observation_watch_started_at
            .is_some_and(|started| started > now)
        {
            self.observation_watch_started_at = Some(now);
        }
        self.observation_count = self.observation_count.saturating_add(1);
        Ok(())
    }

    /// Forget the pause after a sleep or freeze so the next gap starts now.
    pub fn rearm_after_stall(&mut self, at: u64, uptime: Option<u64>) {
        self.resumed_at = Some(at);
        self.observation_watch_started_at = Some(at);
        if uptime.is_some() {
            self.watch_started_uptime_ms = uptime;
        }
    }

    /// Record a measurement gap once until the next good reading. Timeouts right after a
    /// sleep/wake are the host waking up, not an outage (OV170-078).
    pub fn observation_warning(&mut self, at: u64) {
        let waking = self
            .resumed_at
            .is_some_and(|resumed| at < resumed.saturating_add(RESUME_GRACE_SECONDS));
        if self.observation_outage_noticed_at.is_none() && !waking {
            self.observation_outage_noticed_at = Some(at);
            self.record_event("sensor-unresponsive", at, Vec::new());
        }
    }

    /// Record a controller error once until the next good reading.
    pub fn controller_warning(&mut self, at: u64) {
        if self.event.as_ref().is_some_and(|event| {
            event.reason == "monitor-fault"
                && self
                    .last_success
                    .is_none_or(|good| good <= event.detected_at)
        }) {
            return;
        }
        self.record_event("monitor-fault", at, Vec::new());
    }

    pub fn migrate(&mut self) -> Result<(), AdapterError> {
        match self.schema_version {
            1 | 2 => {
                self.schema_version = 3;
                self.baseline.clear();
                Ok(())
            }
            3 => Ok(()),
            _ => Err(invalid("unsupported monitor state")),
        }
    }
}

/// Reset event reasons.
const FIVE_HOUR_RESET: &str = "five-hour-reset";
const WEEKLY_RESET: &str = "weekly-reset";
const PROVIDER_RESET: &str = "provider-reset";

const fn window_name(window: hive_core::usage_policy::UsageWindow) -> &'static str {
    match window {
        hive_core::usage_policy::UsageWindow::Session => "five-hour",
        hive_core::usage_policy::UsageWindow::Weekly => "weekly",
        hive_core::usage_policy::UsageWindow::Provider => "provider",
    }
}

/// One event reason for the limits that reset; the weekly limit names it when both did.
fn reset_reason(windows: &[String]) -> &'static str {
    if windows.iter().any(|window| window == "weekly") {
        WEEKLY_RESET
    } else if windows.iter().any(|window| window == "five-hour") {
        FIVE_HOUR_RESET
    } else {
        PROVIDER_RESET
    }
}

fn same_window(a: &UsageSnapshot, b: &UsageSnapshot) -> bool {
    a.host_scope == b.host_scope
        && a.account_scope_digest == b.account_scope_digest
        && a.quota_pool == b.quota_pool
        && a.quota_window == b.quota_window
}

fn invalid(message: &str) -> AdapterError {
    AdapterError::Safety(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_core::usage_policy::{SourceConfidence, UsageWindow};

    /// OV170-418: the state names the lookup result only and keeps the time it was first seen.
    #[test]
    fn the_token_lookup_keeps_its_first_time_and_leaves_no_trace_before_it() {
        let mut state = MonitorState::new();
        state.note_token_lookup(None, 1);
        assert!(!serde_json::to_string(&state)
            .unwrap()
            .contains("discord_token"));
        state.note_token_lookup(Some("not-set"), 2);
        state.note_token_lookup(Some("not-set"), 9);
        assert_eq!(
            serde_json::to_value(&state).unwrap()["discord_token"],
            serde_json::json!({"result":"not-set","since":2})
        );
        state.note_token_lookup(Some("login-shell"), 10);
        assert_eq!(state.discord_token.unwrap().since, 10);
    }

    #[test]
    fn expired_balance_increase_is_not_a_refill_but_next_fresh_increase_is() {
        let mut state = MonitorState::new();
        state.observe(&sample(30.0, 100, 500), 100).unwrap();
        state.observe(&sample(60.0, 161, 500), 161).unwrap();
        assert!(state.event.is_none());
        state.observe(&sample(70.0, 176, 500), 176).unwrap();
        assert_eq!(state.event.as_ref().unwrap().reason, WEEKLY_RESET);
    }

    #[test]
    fn independent_read_confirms_schedule_corrections_without_false_blindness_or_reset() {
        let mut state = MonitorState::new();
        state.observe(&sample(80.0, 100, 400), 100).unwrap();
        let corrected = sample(79.0, 115, 390);
        let error = state.observe(&corrected, 115).unwrap_err();
        assert_eq!(
            error.message(),
            "reset-schedule-correction-requires-independent-observation"
        );
        assert_eq!(state.last_success, Some(100));
        state.observe_confirmed(&corrected, 115, true).unwrap();
        assert_eq!(state.last_success, Some(115));
        assert_eq!(state.baseline[0].resets_at_unix_seconds, 390);
        assert!(state.event.is_none());
    }

    #[test]
    fn independent_read_confirms_clock_correction_but_cannot_accept_old_data() {
        let mut state = MonitorState::new();
        state.observe(&sample(80.0, 100, 400), 100).unwrap();
        assert_eq!(
            state
                .observe(&sample(79.0, 90, 400), 90)
                .unwrap_err()
                .message(),
            "measurement-time-regression-requires-independent-observation"
        );
        state
            .observe_confirmed(&sample(79.0, 90, 400), 90, true)
            .unwrap();
        assert_eq!(state.last_success, Some(90));
        assert!(state.event.is_none());
        assert!(state
            .observe_confirmed(&sample(78.0, 90, 400), 110, true)
            .is_err());
        assert_eq!(state.last_success, Some(90));
    }

    #[test]
    fn persisted_uptime_preserves_sixty_seconds_across_wall_clock_changes_and_restart() {
        use std::time::Duration as D;
        let mut state = MonitorState::new();
        assert_eq!(
            state.observation_gap_monotonic(true, 1000, Some(100_000)),
            D::ZERO
        );
        state.last_success_uptime_ms = Some(101_000);
        state.last_success = Some(1001);
        let mut restarted: MonitorState =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        let gap = restarted.observation_gap_monotonic(true, 500, Some(160_999));
        assert_eq!(gap, D::from_millis(59_999));
        assert!(!Cadence::with_gap(gap).blind(D::ZERO));
        assert!(Cadence::with_gap(gap).blind(D::from_millis(1)));
        assert_eq!(
            restarted.observation_gap_monotonic(false, 500, Some(161_000)),
            D::ZERO
        );
    }

    #[test]
    fn window_changes_need_a_fresh_process_and_are_not_a_permanent_sensor_failure() {
        let mut state = MonitorState::new();
        state.observe(&sample(80.0, 100, 400), 100).unwrap();
        let mut changed = sample(79.0, 115, 400);
        let mut weekly = changed[0].clone();
        weekly.quota_window = UsageWindow::Session;
        changed.push(weekly);
        assert!(state.observe(&changed, 115).is_err());
        state.observe_confirmed(&changed, 115, true).unwrap();
        assert_eq!(state.observation_count, 2);
        assert!(state.event.is_none());
    }
    /// Plan test 64: with an official recovery signal both reset paths
    /// (`reset_windows` here and `detect_usage_reset` in `hive-core`) give the same answer,
    /// and neither infers recovery from a rollover or a percentage rise.
    #[test]
    fn official_recovery_signal_drives_both_reset_paths_alike() {
        use hive_core::usage_policy::RecoverySignal;
        let signalled = |remaining: f64, now: u64, reset: i64, signal: Option<RecoverySignal>| {
            let mut snapshots = sample(remaining, now, reset);
            snapshots[0].recovery_signal = signal;
            snapshots
        };
        let cases = [
            // (baseline signal, current signal, current remaining, expect reset)
            (
                Some(RecoverySignal::Blocked),
                Some(RecoverySignal::Allowed),
                100.0,
                true,
            ),
            (
                Some(RecoverySignal::Blocked),
                Some(RecoverySignal::Blocked),
                100.0,
                false,
            ),
            (
                Some(RecoverySignal::Blocked),
                Some(RecoverySignal::Unknown),
                100.0,
                false,
            ),
            (
                Some(RecoverySignal::Unknown),
                Some(RecoverySignal::Allowed),
                100.0,
                false,
            ),
            (
                Some(RecoverySignal::Allowed),
                Some(RecoverySignal::Allowed),
                100.0,
                false,
            ),
            // Legacy protocol keeps inference: a rise is a reset.
            (None, None, 100.0, true),
        ];
        for (before, after, remaining, expected) in cases {
            let mut state = MonitorState::new();
            state.baseline = signalled(0.0, 100, 400, before);
            // Measured after the old reset time with a new period: a rollover by inference.
            let current = signalled(remaining, 130, 100_000, after);
            state.baseline[0].expires_at_unix_seconds = 200;
            let monitor = !state.reset_windows(&current).is_empty();
            let core = detect_usage_reset(&current, &state.baseline).is_some();
            assert_eq!(
                monitor, expected,
                "monitor path for {before:?} -> {after:?}"
            );
            assert_eq!(core, expected, "core path for {before:?} -> {after:?}");
        }
        // A rollover without a percentage rise is a reset only when inferred.
        for (signal, expected) in [(None, true), (Some(RecoverySignal::Allowed), false)] {
            let mut state = MonitorState::new();
            state.baseline = signalled(50.0, 100, 120, signal);
            let current = signalled(50.0, 130, 100_000, signal);
            assert_eq!(!state.reset_windows(&current).is_empty(), expected);
        }
    }
    fn sample(remaining: f64, now: u64, reset: i64) -> Vec<UsageSnapshot> {
        vec![UsageSnapshot {
            schema_version: 1,
            sensor_id: "codex-app-server".into(),
            sensor_version: "0.160.1".into(),
            host_scope: "codex".into(),
            account_scope_digest: format!("sha256:{}", "a".repeat(64)),
            quota_pool: None,
            quota_window: UsageWindow::Weekly,
            remaining_percent: remaining,
            measured_at_unix_seconds: i64::try_from(now).unwrap(),
            expires_at_unix_seconds: i64::try_from(now).unwrap() + 60,
            resets_at_unix_seconds: reset,
            source_confidence: SourceConfidence::High,
            recovery_signal: None,
        }]
    }
    #[test]
    fn countdown_rounding_is_fresh_but_cannot_drift_the_period_anchor() {
        let mut state = MonitorState::new();
        state.observe(&sample(80.0, 100, 200), 100).unwrap();
        for (measured, reset) in [(115, 199), (130, 201), (145, 198)] {
            state
                .observe(&sample(70.0, measured, reset), measured)
                .unwrap();
            assert_eq!(state.baseline[0].resets_at_unix_seconds, 200);
            assert!(state.event.is_none());
        }
        assert_eq!(state.last_success, Some(145));
        assert!(state.observe(&sample(60.0, 160, 197), 160).is_err());
        state.observe(&sample(99.0, 160, 199), 160).unwrap();
        assert_eq!(state.event.unwrap().reason, WEEKLY_RESET);
    }
    #[test]
    fn rollover_detects_reset_even_when_new_quota_already_spent() {
        let mut s = MonitorState::new();
        s.observe(&sample(80.0, 100, 110), 100).unwrap();
        s.observe(&sample(70.0, 115, 300), 115).unwrap();
        assert!(s.event.is_some());
    }
    #[test]
    fn clock_alone_records_nothing_and_does_not_advance_the_baseline() {
        let mut s = MonitorState::new();
        s.observe(&sample(80.0, 100, 110), 100).unwrap();
        assert!(s.observe(&sample(80.0, 100, 110), 120).is_err());
        assert!(s.event.is_none());
        assert_eq!(s.last_success, Some(100));
    }
    #[test]
    fn account_change_and_missing_duplicate_and_stale_windows_are_not_success() {
        let mut s = MonitorState::new();
        s.observe(&sample(80.0, 100, 200), 100).unwrap();
        let mut next = sample(70.0, 115, 200);
        next[0].account_scope_digest = "sha256:other".into();
        assert!(s.observe(&next, 115).is_err());
        assert!(s.observe(&[], 115).is_err());
        let mut duplicate = sample(70.0, 115, 200);
        duplicate.push(duplicate[0].clone());
        assert!(s.observe(&duplicate, 115).is_err());
        assert!(s.observe(&sample(70.0, 100, 200), 115).is_err());
        assert_eq!(s.last_success, Some(100));
    }
    /// One reading of both limits: the 5-hour window (`Session`) and the weekly window.
    fn limits(now: u64, five: (f64, i64), weekly: (f64, i64)) -> Vec<UsageSnapshot> {
        let mut short = sample(five.0, now, five.1);
        short[0].quota_window = UsageWindow::Session;
        let mut both = short;
        both.extend(sample(weekly.0, now, weekly.1));
        both
    }

    #[test]
    fn each_limit_resets_on_its_own_and_is_recorded_with_its_name() {
        for (five, weekly, reason, windows) in [
            (
                (3.0, 200),
                (40.0, 9_000),
                FIVE_HOUR_RESET,
                vec!["five-hour"],
            ),
            ((50.0, 18_000), (2.0, 200), WEEKLY_RESET, vec!["weekly"]),
            (
                (3.0, 200),
                (2.0, 200),
                WEEKLY_RESET,
                vec!["five-hour", "weekly"],
            ),
        ] {
            let mut state = MonitorState::new();
            state.observe(&limits(100, five, weekly), 100).unwrap();
            let after = |(left, reset): (f64, i64), length: i64| {
                if reset == 200 {
                    (100.0, 205 + length)
                } else {
                    (left, reset)
                }
            };
            state
                .observe(
                    &limits(205, after(five, 18_000), after(weekly, 604_000)),
                    205,
                )
                .unwrap();
            let event = state.event.as_ref().unwrap();
            assert_eq!(event.reason, reason);
            assert_eq!(event.reset_windows, windows);
            assert_eq!(event.detected_at, 205);
            // The baseline moves on, so a later reset is judged from the new period.
            assert_eq!(state.last_success, Some(205));
            assert_eq!(state.generation, 1);
        }
    }

    /// UM-3: a gap or a monitor error is one record per episode, never a stop or a notice.
    #[test]
    fn a_measurement_gap_or_a_monitor_error_is_recorded_once_until_recovery() {
        let mut state = MonitorState::new();
        state.observation_warning(160);
        let saved = serde_json::to_vec(&state).unwrap();
        let mut state: MonitorState = serde_json::from_slice(&saved).unwrap();
        state.observation_warning(300);
        assert_eq!(state.generation, 1);
        assert_eq!(state.event.as_ref().unwrap().reason, "sensor-unresponsive");
        state.observe(&sample(90.0, 301, 9_000), 301).unwrap();
        assert_eq!(state.observation_outage_noticed_at, None);
        // Timeouts inside the wake grace are the computer waking up.
        state.rearm_after_stall(400, None);
        state.observation_warning(400 + RESUME_GRACE_SECONDS - 1);
        assert_eq!(state.generation, 1);
        state.observation_warning(400 + RESUME_GRACE_SECONDS);
        assert_eq!(state.generation, 2);
        state.controller_warning(600);
        state.controller_warning(610);
        assert_eq!(state.generation, 3);
        state.last_success = Some(620);
        state.controller_warning(630);
        assert_eq!(state.generation, 4);
    }

    /// The state file of an earlier Hive, with its stop requests, is read; the stop records are
    /// dropped and the measurements stay.
    #[test]
    fn an_older_state_with_stop_records_is_read_and_the_records_are_dropped() {
        let mut state = MonitorState::new();
        state.observe(&sample(80.0, 100, 900), 100).unwrap();
        let mut old = serde_json::to_value(&state).unwrap();
        old["incident"] = serde_json::json!({"digest":"sha256:x","reason":"usage-threshold",
            "detected_at":100,"stop_method":"pending","termination_verified":false,
            "notification":"pending"});
        old["threshold_receipts"] = serde_json::json!([{"session_digest":"a"}]);
        old["control_connected"] = serde_json::json!(true);
        old["last_reset_dispatched_at"] = serde_json::json!(90);
        old["undelivered_notice"] = serde_json::json!({"incident":"x"});
        let mut read: MonitorState = serde_json::from_value(old.clone()).unwrap();
        read.migrate().unwrap();
        assert_eq!(read.baseline, state.baseline);
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            serde_json::to_value(&state).unwrap()
        );
        old["schema_version"] = serde_json::json!(1);
        let mut first: MonitorState = serde_json::from_value(old).unwrap();
        first.migrate().unwrap();
        assert_eq!(first.schema_version, 3);
        assert_eq!(first.baseline, Vec::<UsageSnapshot>::new());
    }

    #[test]
    fn a_restart_or_upgrade_raises_no_event_for_either_limit() {
        let mut old = MonitorState::new();
        old.observe(&limits(100, (3.0, 200), (2.0, 300)), 100)
            .unwrap();
        let saved = serde_json::to_vec(&old).unwrap();
        let mut restarted: MonitorState = serde_json::from_slice(&saved).unwrap();
        let (success, _) = restarted.record_query_after_start(
            reading(limits(5_000, (100.0, 18_000), (100.0, 604_000))),
            5_000,
            true,
        );
        assert!(success);
        assert!(restarted.event.is_none());
        assert_eq!(restarted.generation, 0);
        assert_eq!(restarted.baseline.len(), 2);
    }

    fn reading(snapshots: Vec<UsageSnapshot>) -> super::super::sensor::Sample {
        super::super::sensor::Sample {
            snapshots: Ok(snapshots),
            source: "primary",
            primary_error: None,
        }
    }

    #[test]
    fn the_first_reading_after_a_start_only_rebaselines_over_an_old_copys_baseline() {
        // A test.16 monitor copy saved this baseline hours ago; the period has since rolled
        // over and the quota refilled. The new process must not call that a reset.
        let mut old = MonitorState::new();
        old.observe(&sample(5.0, 100, 200), 100).unwrap();
        let saved = serde_json::to_vec(&old).unwrap();
        let mut state: MonitorState = serde_json::from_slice(&saved).unwrap();
        let (success, _) =
            state.record_query_after_start(reading(sample(97.0, 900, 5_000)), 900, true);
        assert!(success);
        assert!(state.event.is_none(), "first reading is never an event");
        assert_eq!(state.generation, 0);
        assert_eq!(state.baseline[0].remaining_percent, 97.0);
        assert_eq!(state.baseline[0].resets_at_unix_seconds, 5_000);
        // Later readings compare again: a real refill after the start is still caught.
        state.record_query_after_start(reading(sample(10.0, 915, 5_000)), 915, false);
        assert!(state.event.is_none());
        state.record_query_after_start(reading(sample(99.0, 930, 5_000)), 930, false);
        assert_eq!(state.event.as_ref().unwrap().reason, WEEKLY_RESET);
        // Without the start flag the same old baseline would have raised a reset.
        let mut unflagged: MonitorState = serde_json::from_slice(&saved).unwrap();
        unflagged.record_query_after_start(reading(sample(97.0, 900, 5_000)), 900, false);
        assert!(unflagged.event.is_some());
    }

    #[test]
    fn a_failed_first_reading_keeps_the_saved_baseline_for_the_next_try() {
        let mut state = MonitorState::new();
        state.observe(&sample(50.0, 100, 900), 100).unwrap();
        let old_reading = sample(60.0, 100, 900);
        let (success, _) = state.record_query_after_start(reading(old_reading), 400, true);
        assert!(!success);
        assert_eq!(state.baseline[0].remaining_percent, 50.0);
        let (success, _) =
            state.record_query_after_start(reading(sample(99.0, 415, 900)), 415, true);
        assert!(success);
        assert!(state.event.is_none());
    }

    #[test]
    fn a_sleep_pause_is_not_an_observation_gap() {
        use std::time::Duration;
        let mut cadence = Cadence::new();
        cadence.complete(Duration::from_secs(10), true);
        // The computer slept for hours: the loop sees one huge jump.
        let woke = Duration::from_secs(10 + 70_000);
        assert!(cadence.blind(woke));
        cadence.resume(woke);
        assert!(!cadence.blind(woke));
        // Failed readings during the grace window do not count.
        let in_grace = woke + Duration::from_secs(RESUME_GRACE_SECONDS + BLIND_SECONDS - 1);
        cadence.complete(in_grace, false);
        assert!(!cadence.blind(in_grace));
        // A sensor that stays silent past the grace window still counts as blind.
        let after = woke + Duration::from_secs(RESUME_GRACE_SECONDS + BLIND_SECONDS);
        assert!(cadence.blind(after));
        let mut s = MonitorState::new();
        s.watch_started_uptime_ms = Some(1_000);
        s.last_success_uptime_ms = Some(2_000);
        s.rearm_after_stall(80_000, Some(70_000_000));
        assert_eq!(
            s.observation_gap_monotonic(true, 80_000, Some(70_000_000)),
            Duration::ZERO
        );
    }

    #[test]
    fn slow_query_does_not_add_another_fifteen_seconds() {
        use std::time::Duration as D;
        let mut c = Cadence::new();
        c.begin(D::ZERO);
        c.complete(D::from_secs(4), true);
        assert_eq!(c.next_sample, D::from_secs(15));
        c.begin(D::from_secs(15));
        c.complete(D::from_secs(20), false);
        assert_eq!(c.next_sample, D::from_secs(22));
        assert!(!c.blind(D::from_millis(63_999)));
        assert!(c.blind(D::from_secs(64)));
        // A permanently unresponsive worker never advances the independent blind deadline.
        let mut c = Cadence::new();
        c.begin(D::ZERO);
        assert!(!c.blind(D::from_millis(59_999)));
        assert!(c.blind(D::from_mins(1)));
    }
    #[test]
    fn failed_retries_do_not_extend_blind_deadline_but_fresh_success_does() {
        use std::time::Duration as D;
        let mut c = Cadence::new();
        for at in [0, 7, 14, 21, 28, 35, 42, 49, 56] {
            c.begin(D::from_secs(at));
            c.complete(D::from_secs(at + 5), false);
        }
        assert!(c.blind(D::from_secs(61)));
        c.complete(D::from_secs(62), true);
        assert!(!c.blind(D::from_millis(121_999)));
        assert!(c.blind(D::from_secs(122)));
    }
    #[test]
    fn an_invalid_observation_does_not_hide_a_measurement_gap() {
        use std::time::Duration as D;
        let mut c = Cadence::new();
        let mut state = MonitorState::new();
        state.observe(&sample(80.0, 100, 300), 100).unwrap();
        c.complete(D::from_secs(1), true);
        for at in [116, 131, 146, 160] {
            let accepted = state.observe(&sample(70.0, 100, 300), at).is_ok();
            assert!(!accepted);
            c.complete(D::from_secs(at - 100), accepted);
        }
        assert!(c.blind(D::from_secs(61)));
        state.observation_warning(161);
        assert_eq!(state.event.unwrap().reason, "sensor-unresponsive");
    }
    #[test]
    fn controller_restart_preserves_the_last_normal_observation_deadline() {
        use std::time::Duration as D;
        let mut state = MonitorState::new();
        assert_eq!(state.observation_gap(true, 100), D::ZERO);
        state.last_success = Some(100);
        let bytes = serde_json::to_vec(&state).unwrap();
        let mut restarted: MonitorState = serde_json::from_slice(&bytes).unwrap();
        let cadence = Cadence::with_gap(restarted.observation_gap(true, 155));
        assert!(!cadence.blind(D::from_millis(4_999)));
        assert!(cadence.blind(D::from_secs(5)));
        restarted.last_success = Some(156);
        assert_eq!(restarted.observation_gap(true, 156), D::ZERO);
    }
    #[test]
    fn restart_before_first_success_also_preserves_the_watch_deadline() {
        use std::time::Duration as D;
        let mut state = MonitorState::new();
        state.last_success = Some(10);
        assert_eq!(state.observation_gap(true, 100), D::ZERO);
        let bytes = serde_json::to_vec(&state).unwrap();
        let mut restarted: MonitorState = serde_json::from_slice(&bytes).unwrap();
        let cadence = Cadence::with_gap(restarted.observation_gap(true, 159));
        assert!(cadence.blind(D::from_secs(1)));
        assert_eq!(restarted.observation_gap(false, 200), D::ZERO);
        assert_eq!(restarted.observation_gap(true, 300), D::ZERO);
        restarted.last_success = Some(301);
        assert!(Cadence::with_gap(restarted.observation_gap(true, 300)).blind(D::ZERO));
    }
}
