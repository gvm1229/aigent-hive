use crate::run::AdapterError;
use hive_core::sha256_digest;
use hive_core::usage_guard::{detect_usage_reset, official_recovery_signal, UsageSnapshot};
use serde::{Deserialize, Serialize};

/// `control_error` and `stop_error` when Codex Desktop stop over `codex-ipc` is off.
pub(crate) const DESKTOP_STOP_OFF: &str = "desktop-stop-off";

pub(super) const POLL_SECONDS: u64 = 15;
pub(super) const BLIND_SECONDS: u64 = 60;
/// A controller loop pause this long means the computer slept or the process was frozen.
pub(super) const STALL_SECONDS: u64 = 30;
/// After such a pause the host app needs time to come back before readings count again.
pub(super) const RESUME_GRACE_SECONDS: u64 = 120;
/// A sensor incident that stopped no turn is not repeated within this window (OV170-078).
pub(super) const SENSOR_REPEAT_SECONDS: u64 = 1800;
/// Without desktop control an outage is reported once, then again at most daily.
pub(super) const UNAVAILABLE_REPEAT_SECONDS: u64 = 86_400;
/// An idle reset record never replaces another incident whose stop is this recent and unfinished.
pub(super) const IDLE_RESET_OVERWRITE_SECONDS: u64 = 60;
/// `Incident::stop_method` of a reset that needed no stop.
pub(super) const IDLE_RESET_STOP_METHOD: &str = "not-needed";
/// `Incident::notification` of a reset that needed no stop: no Discord notice is sent.
pub(super) const IDLE_RESET_NOTIFICATION: &str = "not-sent";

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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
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
    pub incident: Option<Incident>,
    #[serde(default)]
    pub sensor_outage_stopped_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_outage_noticed_at: Option<u64>,
    #[serde(default)]
    pub last_reset_dispatched_at: Option<u64>,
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
    #[serde(default)]
    pub control_connected: bool,
    /// When an alert was last raised while the control link was down (one per episode).
    #[serde(default)]
    pub unavailable_alerted_at: Option<u64>,
    /// Wall time of the last detected sleep/freeze resume.
    #[serde(default)]
    pub resumed_at: Option<u64>,
    #[serde(default)]
    pub desktop_version: Option<String>,
    #[serde(default)]
    pub control_compatibility: Option<String>,
    #[serde(default)]
    pub control_stage: Option<String>,
    #[serde(default)]
    pub control_error: Option<String>,
    #[serde(default)]
    pub control_stopping: bool,
    #[serde(default)]
    pub active_turns: u64,
    #[serde(default)]
    pub activity_observed_at: Option<u64>,
    #[serde(default)]
    pub known_sessions: u64,
    #[serde(default)]
    pub unknown_sessions: u64,
    #[serde(default)]
    pub app_alive: bool,
    #[serde(default)]
    pub threshold_receipts: Vec<super::threshold::Receipt>,
    #[serde(default)]
    pub threshold_policy_errors: u64,
    /// The latest usage-guard notice Discord did not receive (OV170-053).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undelivered_notice: Option<super::alert::UndeliveredNotice>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Incident {
    pub digest: String,
    #[serde(default)]
    pub stop_dispatched_at: Option<u64>,
    #[serde(default)]
    pub stop_finished_at: Option<u64>,
    pub reason: String,
    pub detected_at: u64,
    #[serde(default)]
    pub detected_at_ms: Option<u64>,
    pub stop_method: String,
    // Read-only compatibility for earlier incidents. No app-termination action exists.
    pub termination_verified: bool,
    #[serde(default)]
    pub termination_elapsed_ms: Option<u64>,
    #[serde(default)]
    pub targeted_processes: Option<u64>,
    #[serde(default)]
    pub last_verified_scope: Option<String>,
    #[serde(default)]
    pub confirmed_termination: Option<TerminationReceipt>,
    pub notification: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub policy_suppressed: bool,
    #[serde(default)]
    pub stop_confirmed: bool,
    #[serde(default)]
    pub stop_error: Option<String>,
    #[serde(default)]
    pub targeted_turns: u64,
    #[serde(default)]
    pub confirmed_turns: u64,
    #[serde(default)]
    pub confirmed_stop: Option<SessionStopReceipt>,
    #[serde(default)]
    pub last_verified_session_scope: Option<String>,
    #[serde(default)]
    pub target_sessions: Option<Vec<String>>,
    #[serde(default)]
    pub threshold_details: Vec<super::threshold::Receipt>,
    #[serde(default)]
    pub query_error: Option<String>,
    /// Which limits reset (`five-hour`, `weekly`, `provider`); empty for other incidents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reset_windows: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionStopReceipt {
    pub completed_at: u64,
    pub scope_digest: String,
    pub targeted_turns: u64,
    pub elapsed_ms: u64,
    pub request_ms: u64,
    pub app_alive: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TerminationReceipt {
    pub completed_at: u64,
    pub scope_digest: String,
    pub targeted_processes: u64,
    pub elapsed_ms: u64,
}

impl Incident {
    pub fn record_session_stop(&mut self, packet: &serde_json::Value, at: u64) {
        if self.stop_finished_at.is_some() {
            return;
        }
        if packet["finished"] == true {
            self.stop_finished_at = Some(at);
        }
        self.stop_method = "desktop-session-interrupt".into();
        self.targeted_turns = packet["targeted"].as_u64().unwrap_or_default();
        self.confirmed_turns = packet["confirmed"].as_u64().unwrap_or_default();
        let elapsed = packet["elapsed_ms"].as_u64().unwrap_or(u64::MAX);
        let request = packet["request_ms"].as_u64().unwrap_or(u64::MAX);
        let scope = packet["scope_digest"].as_str().unwrap_or_default();
        let scope_valid = scope.len() == 71
            && scope.starts_with("sha256:")
            && scope[7..].bytes().all(|b| b.is_ascii_hexdigit());
        let verified = scope_valid
            && packet["verified"] == true
            && self.targeted_turns > 0
            && self.targeted_turns == self.confirmed_turns
            && packet["app_alive"] == true
            && packet["unknown_sessions"] == 0
            && packet["active_turns"] == 0;
        self.stop_confirmed = verified
            && (elapsed <= 5000 && request <= 2000
                || self
                    .last_verified_session_scope
                    .as_ref()
                    .is_some_and(|saved| saved == scope));
        self.stop_error = if self.stop_confirmed {
            None
        } else if elapsed > 5000 && packet["unknown_sessions"].as_u64().unwrap_or(1) > 0 {
            Some("session-scope-unverified".into())
        } else if request > 2000 && elapsed > 2000 {
            Some("session-stop-request-late".into())
        } else if elapsed > 5000 {
            Some("session-stop-unconfirmed".into())
        } else {
            None
        };
        if verified && elapsed <= 5000 && request <= 2000 {
            self.last_verified_session_scope = Some(scope.into());
            self.confirmed_stop.get_or_insert(SessionStopReceipt {
                completed_at: at,
                scope_digest: scope.into(),
                targeted_turns: self.targeted_turns,
                elapsed_ms: elapsed,
                request_ms: request,
                app_alive: true,
            });
        }
    }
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
    /// compared, so it cannot raise a reset or rollover incident. A failed reading keeps the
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

    /// Record a reset that needed no stop: no known running work, or no desktop control link
    /// to know it. The record is an incident that is already finished and never notified, so
    /// no stop request and no Discord notice follow. An unfinished stop of another incident is
    /// never overwritten.
    fn record_idle_reset(&mut self, reason: &str, windows: &[String], now: u64) {
        if self.incident.as_ref().is_some_and(|incident| {
            !incident.policy_suppressed
                && incident.stop_finished_at.is_none()
                && incident
                    .stop_dispatched_at
                    .is_none_or(|sent| now.saturating_sub(sent) < IDLE_RESET_OVERWRITE_SECONDS)
        }) {
            return;
        }
        let control_connected = self.control_connected;
        let unavailable = self.control_unavailable_reason();
        self.halt(reason, now);
        if let Some(incident) = self.incident.as_mut() {
            incident.reset_windows = windows.to_vec();
            incident.stop_dispatched_at = Some(now);
            incident.stop_finished_at = Some(now);
            IDLE_RESET_STOP_METHOD.clone_into(&mut incident.stop_method);
            IDLE_RESET_NOTIFICATION.clone_into(&mut incident.notification);
            incident.stop_error = Some(
                if control_connected {
                    "no-known-running-work"
                } else {
                    unavailable
                }
                .to_owned(),
            );
        }
    }

    /// Why no desktop control is connected: the user left Codex Desktop stop off
    /// (`desktop-stop-off`, OV170-053 fix 3) or the connection is down.
    pub fn control_unavailable_reason(&self) -> &'static str {
        if self.control_error.as_deref() == Some(DESKTOP_STOP_OFF) {
            DESKTOP_STOP_OFF
        } else {
            "desktop-control-unavailable"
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

    pub fn halt(&mut self, reason: &str, now: u64) {
        self.generation = self.generation.saturating_add(1);
        let digest = sha256_digest(
            format!(
                "{}:{reason}:{now}:{:?}",
                self.generation, self.account_digest
            )
            .as_bytes(),
        );
        self.incident = Some(Incident {
            digest,
            stop_dispatched_at: None,
            stop_finished_at: None,
            reason: reason.to_owned(),
            detected_at: now,
            detected_at_ms: None,
            stop_method: "pending".to_owned(),
            termination_verified: false,
            termination_elapsed_ms: None,
            targeted_processes: None,
            last_verified_scope: None,
            confirmed_termination: None,
            notification: "pending".to_owned(),
            policy_suppressed: false,
            stop_confirmed: false,
            stop_error: (!self.control_connected)
                .then(|| self.control_unavailable_reason().to_owned()),
            targeted_turns: 0,
            confirmed_turns: 0,
            confirmed_stop: None,
            last_verified_session_scope: None,
            target_sessions: None,
            threshold_details: Vec::new(),
            query_error: self.last_query_error.clone(),
            reset_windows: Vec::new(),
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
            self.threshold_receipts.clear();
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
                self.threshold_receipts.clear();
                // A reset only needs a stop while known work runs: the turn count comes from a
                // connected desktop control link. Without known running work nothing was asked
                // to stop, so no notice is sent; the reset is only recorded (OV170-053 follow-up).
                let reason = reset_reason(&reset_windows);
                if self.control_connected && self.active_turns > 0 {
                    self.halt(reason, now);
                    if let Some(incident) = self.incident.as_mut() {
                        incident.reset_windows.clone_from(&reset_windows);
                    }
                } else {
                    self.record_idle_reset(reason, &reset_windows, now);
                }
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
        self.sensor_outage_stopped_at = None;
        self.observation_outage_noticed_at = None;
        if self.control_connected {
            self.unavailable_alerted_at = None;
        }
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

    /// Whether a blind-sensor alert is due (OV170-078). A reset uses known running work only.
    ///
    /// `active_turns` is refreshed only while the app control link is up, so with the link down
    /// the turn count is unknown and may be running. Hive can then neither verify nor stop, so
    /// it sends one "check manually" alert per continuous unavailable episode: again only after
    /// a healthy observation with control reconnected, or 24 hours after the last one (a fixed
    /// interval, so no time zone decides when a reminder lands). With control up, an alert
    /// needs a running turn.
    fn alert_due(&self, at: u64) -> bool {
        if !self.control_connected {
            return self
                .unavailable_alerted_at
                .is_none_or(|sent| at.saturating_sub(sent) >= UNAVAILABLE_REPEAT_SECONDS);
        }
        self.active_turns > 0
    }

    fn mark_unavailable_alert(&mut self, at: u64) {
        if !self.control_connected {
            self.unavailable_alerted_at = Some(at);
        }
    }

    /// A blind sensor matters only while a turn may run. Sensor timeouts right after a
    /// sleep/wake are the host waking up, not an outage, and a sensor incident that stopped
    /// nothing is not repeated for a while (OV170-078).
    fn sensor_alert_due(&self, at: u64) -> bool {
        let waking = self
            .resumed_at
            .is_some_and(|resumed| at < resumed.saturating_add(RESUME_GRACE_SECONDS));
        !waking
            && self.alert_due(at)
            && !self.incident.as_ref().is_some_and(|incident| {
                incident.reason == "sensor-unresponsive"
                    && incident.targeted_turns == 0
                    && at.saturating_sub(incident.detected_at) < SENSOR_REPEAT_SECONDS
            })
    }

    /// Forget the pause after a sleep or freeze so the next gap starts now.
    pub fn rearm_after_stall(&mut self, at: u64, uptime: Option<u64>) {
        self.resumed_at = Some(at);
        self.observation_watch_started_at = Some(at);
        if uptime.is_some() {
            self.watch_started_uptime_ms = uptime;
        }
    }

    pub fn observation_warning(&mut self, at: u64) {
        if self.sensor_outage_stopped_at.is_none()
            && self.observation_outage_noticed_at.is_none()
            && self.sensor_alert_due(at)
        {
            self.observation_outage_noticed_at = Some(at);
            if self.stop_in_progress(at) {
                return;
            }
            self.halt("sensor-unresponsive", at);
            self.mark_unavailable_alert(at);
            self.suppress_pending();
        }
    }

    /// Whether a stop Hive asked for is still waiting for its result; its record must stay.
    fn stop_in_progress(&self, at: u64) -> bool {
        self.incident.as_ref().is_some_and(|incident| {
            !incident.policy_suppressed
                && incident.stop_finished_at.is_none()
                && incident
                    .stop_dispatched_at
                    .is_some_and(|sent| at.saturating_sub(sent) < IDLE_RESET_OVERWRITE_SECONDS)
        })
    }

    pub fn controller_warning(&mut self, at: u64) {
        if self.incident.as_ref().is_some_and(|incident| {
            incident.reason == "monitor-fault"
                && self
                    .last_success
                    .is_none_or(|good| good <= incident.detected_at)
        }) {
            return;
        }
        if self.stop_in_progress(at) {
            return;
        }
        self.halt("monitor-fault", at);
        self.suppress_pending();
    }

    pub fn suppress_pending(&mut self) {
        if let Some(incident) = self
            .incident
            .as_mut()
            .filter(|incident| incident.stop_dispatched_at.is_none())
        {
            incident.policy_suppressed = true;
            "not-requested".clone_into(&mut incident.stop_method);
            "suppressed".clone_into(&mut incident.notification);
            self.threshold_receipts.retain(|receipt| receipt.confirmed);
        }
    }

    pub fn reset_already_dispatched(
        &self,
        current: &[UsageSnapshot],
        previous: &[UsageSnapshot],
    ) -> bool {
        let Some(at) = self
            .last_reset_dispatched_at
            .and_then(|at| i64::try_from(at).ok())
        else {
            return false;
        };
        !current.is_empty()
            && current.iter().all(|fresh| {
                let Some(old) = previous.iter().find(|old| same_window(fresh, old)) else {
                    return false;
                };
                self.baseline.iter().any(|observed| {
                    same_window(fresh, observed)
                        && old.measured_at_unix_seconds <= at
                        && observed.measured_at_unix_seconds >= at
                        && fresh.measured_at_unix_seconds >= observed.measured_at_unix_seconds
                        && fresh
                            .resets_at_unix_seconds
                            .abs_diff(observed.resets_at_unix_seconds)
                            <= 2
                        && (0.0..=100.0).contains(&observed.remaining_percent)
                        && fresh.remaining_percent <= observed.remaining_percent
                })
            })
    }

    pub fn migrate(&mut self) -> Result<(), AdapterError> {
        match self.schema_version {
            1 | 2 => {
                // Earlier notices are history, never permission to stop a resumed run.
                if let Some(incident) = &mut self.incident {
                    incident.stop_dispatched_at = Some(incident.detected_at);
                    incident.stop_finished_at = Some(incident.detected_at);
                    if is_reset_reason(&incident.reason) {
                        self.last_reset_dispatched_at = Some(incident.detected_at);
                    }
                    self.sensor_outage_stopped_at =
                        (incident.reason == "sensor-unresponsive").then_some(incident.detected_at);
                }
                self.schema_version = 3;
                self.baseline.clear();
                Ok(())
            }
            3 => Ok(()),
            _ => Err(invalid("unsupported monitor state")),
        }
    }
}

/// Reset incident reasons. `usage-reset` is kept for incidents an earlier Hive recorded.
pub(super) const FIVE_HOUR_RESET: &str = "five-hour-reset";
pub(super) const WEEKLY_RESET: &str = "weekly-reset";
pub(super) const PROVIDER_RESET: &str = "provider-reset";

pub(super) fn is_reset_reason(reason: &str) -> bool {
    matches!(
        reason,
        "usage-reset" | FIVE_HOUR_RESET | WEEKLY_RESET | PROVIDER_RESET
    )
}

pub(super) const fn window_name(window: hive_core::usage_guard::UsageWindow) -> &'static str {
    match window {
        hive_core::usage_guard::UsageWindow::Session => "five-hour",
        hive_core::usage_guard::UsageWindow::Weekly => "weekly",
        hive_core::usage_guard::UsageWindow::Provider => "provider",
    }
}

/// One incident reason for the limits that reset; the weekly limit names it when both did.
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
    use hive_core::usage_guard::{SourceConfidence, UsageWindow};

    #[test]
    fn expired_balance_increase_is_not_a_refill_but_next_fresh_increase_is() {
        let mut state = MonitorState::new();
        state.active_turns = 1;
        state.control_connected = true;
        state.observe(&sample(30.0, 100, 500), 100).unwrap();
        state.observe(&sample(60.0, 161, 500), 161).unwrap();
        assert!(state.incident.is_none());
        state.observe(&sample(70.0, 176, 500), 176).unwrap();
        assert_eq!(state.incident.as_ref().unwrap().reason, WEEKLY_RESET);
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
        assert!(state.incident.is_none());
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
        assert!(state.incident.is_none());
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
        assert!(state.incident.is_none());
    }
    /// Plan test 64: with an official recovery signal both reset paths
    /// (`reset_windows` here and `detect_usage_reset` in `hive-core`) give the same answer,
    /// and neither infers recovery from a rollover or a percentage rise.
    #[test]
    fn official_recovery_signal_drives_both_reset_paths_alike() {
        use hive_core::usage_guard::RecoverySignal;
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
    fn session_stop_requires_actual_interruption_app_survival_and_bounded_confirmation() {
        let mut state = MonitorState::new();
        state.halt("usage-reset", 100);
        let incident = state.incident.as_mut().unwrap();
        let mut packet = serde_json::json!({"scope_digest":format!("sha256:{}","a".repeat(64)),"targeted":2,"confirmed":1,"verified":true,"elapsed_ms":100,"request_ms":10,"app_alive":true,"unknown_sessions":0,"active_turns":0});
        incident.record_session_stop(&packet, 101);
        assert!(!incident.stop_confirmed);
        packet["confirmed"] = serde_json::json!(2);
        packet["app_alive"] = serde_json::json!(false);
        incident.record_session_stop(&packet, 101);
        assert!(!incident.stop_confirmed);
        packet["app_alive"] = serde_json::json!(true);
        packet["elapsed_ms"] = serde_json::json!(5001);
        incident.record_session_stop(&packet, 106);
        assert!(!incident.stop_confirmed);
        assert!(incident.confirmed_stop.is_none());
        packet["unknown_sessions"] = serde_json::json!(1);
        incident.record_session_stop(&packet, 106);
        assert_eq!(
            incident.stop_error.as_deref(),
            Some("session-scope-unverified")
        );
        assert!(!incident.stop_confirmed);
        packet["unknown_sessions"] = serde_json::json!(0);
        packet["elapsed_ms"] = serde_json::json!(200);
        incident.record_session_stop(&packet, 101);
        assert!(incident.stop_confirmed);
        packet["elapsed_ms"] = serde_json::json!(6000);
        incident.record_session_stop(&packet, 107);
        assert!(incident.stop_confirmed);
        packet["scope_digest"] = serde_json::json!(format!("sha256:{}", "b".repeat(64)));
        incident.record_session_stop(&packet, 108);
        assert!(!incident.stop_confirmed);
        assert_eq!(incident.confirmed_stop.as_ref().unwrap().elapsed_ms, 200);
        packet["targeted"] = serde_json::json!(0);
        packet["confirmed"] = serde_json::json!(0);
        incident.record_session_stop(&packet, 109);
        assert!(!incident.stop_confirmed);
    }
    #[test]
    fn countdown_rounding_is_fresh_but_cannot_drift_the_period_anchor() {
        let mut state = MonitorState::new();
        state.active_turns = 1;
        state.control_connected = true;
        state.observe(&sample(80.0, 100, 200), 100).unwrap();
        for (measured, reset) in [(115, 199), (130, 201), (145, 198)] {
            state
                .observe(&sample(70.0, measured, reset), measured)
                .unwrap();
            assert_eq!(state.baseline[0].resets_at_unix_seconds, 200);
            assert!(state.incident.is_none());
        }
        assert_eq!(state.last_success, Some(145));
        assert!(state.observe(&sample(60.0, 160, 197), 160).is_err());
        state.observe(&sample(99.0, 160, 199), 160).unwrap();
        assert_eq!(state.incident.unwrap().reason, WEEKLY_RESET);
    }
    #[test]
    fn refill_history_does_not_latch_and_a_new_refill_creates_a_new_event() {
        let mut s = MonitorState::new();
        s.active_turns = 1;
        s.control_connected = true;
        s.observe(&sample(1.0, 100, 200), 100).unwrap();
        assert!(s.incident.is_none());
        s.observe(&sample(99.0, 115, 300), 115).unwrap();
        s.incident.as_mut().unwrap().stop_dispatched_at = Some(115);
        let digest = s.incident.as_ref().unwrap().digest.clone();
        let saved = serde_json::to_vec(&s).unwrap();
        let mut s: MonitorState = serde_json::from_slice(&saved).unwrap();
        s.observe(&sample(98.0, 130, 300), 130).unwrap();
        assert_eq!(s.incident.as_ref().unwrap().digest, digest);
        assert!(s.incident.as_ref().unwrap().stop_dispatched_at.is_some());
        s.observe(&sample(99.0, 145, 300), 145).unwrap();
        assert_ne!(s.incident.as_ref().unwrap().digest, digest);
        assert!(s.incident.as_ref().unwrap().stop_dispatched_at.is_none());
    }
    #[test]
    fn a_handled_reset_does_not_stop_the_first_resumed_preflight_again() {
        let mut state = MonitorState::new();
        state.observe(&sample(1.0, 100, 200), 100).unwrap();
        state.observe(&sample(99.0, 115, 300), 115).unwrap();
        state.last_reset_dispatched_at = Some(115);
        assert!(state.reset_already_dispatched(&sample(98.0, 130, 300), &sample(1.0, 100, 200)));
        assert!(!state.reset_already_dispatched(&sample(99.5, 130, 300), &sample(1.0, 100, 200)));
        assert!(!state.reset_already_dispatched(&sample(98.0, 130, 400), &sample(1.0, 100, 200)));
        assert!(!state.reset_already_dispatched(&sample(98.0, 145, 300), &sample(97.0, 130, 300)));
        state.last_reset_dispatched_at = None;
        assert!(!state.reset_already_dispatched(&sample(98.0, 130, 300), &sample(1.0, 100, 200)));
    }
    #[test]
    fn rollover_detects_reset_even_when_new_quota_already_spent() {
        let mut s = MonitorState::new();
        s.active_turns = 1;
        s.control_connected = true;
        s.observe(&sample(80.0, 100, 110), 100).unwrap();
        s.observe(&sample(70.0, 115, 300), 115).unwrap();
        assert!(s.incident.is_some());
    }
    #[test]
    fn clock_alone_does_not_stop_or_advance_baseline() {
        let mut s = MonitorState::new();
        s.observe(&sample(80.0, 100, 110), 100).unwrap();
        assert!(s.observe(&sample(80.0, 100, 110), 120).is_err());
        assert!(s.incident.is_none());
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
    #[test]
    fn blind_sensor_without_a_running_turn_neither_halts_nor_alerts() {
        let mut s = MonitorState::new();
        s.control_connected = true;
        s.active_turns = 0;
        s.observation_warning(160);
        s.observation_warning(170);
        assert!(s.incident.is_none());
        assert_eq!(s.generation, 0);
        assert_eq!(s.sensor_outage_stopped_at, None);
        assert_eq!(s.observation_outage_noticed_at, None);
    }

    /// An idle reset is recorded as finished history: no stop request and no notice follow.
    fn assert_idle_reset(state: &MonitorState, at: u64, why: &str) {
        let incident = state.incident.as_ref().expect("idle reset is recorded");
        assert_eq!(incident.reason, WEEKLY_RESET);
        assert_eq!(incident.reset_windows, ["weekly"]);
        assert_eq!(incident.detected_at, at);
        assert_eq!(incident.stop_method, IDLE_RESET_STOP_METHOD);
        assert_eq!(incident.notification, IDLE_RESET_NOTIFICATION);
        assert_eq!(incident.stop_dispatched_at, Some(at));
        assert_eq!(incident.stop_finished_at, Some(at));
        assert_eq!(incident.targeted_turns, 0);
        assert!(!incident.stop_confirmed);
        assert_eq!(incident.stop_error.as_deref(), Some(why));
        // Never a result notice, and never a stop of resumed work.
        let mut copy = state.clone();
        assert!(super::super::alert::claim_result(&mut copy).is_none());
        assert_eq!(state.last_reset_dispatched_at, None);
        assert_eq!(state.unavailable_alerted_at, None);
    }

    #[test]
    fn a_reset_without_a_running_turn_is_recorded_without_a_stop_or_notice() {
        let mut state = MonitorState::new();
        state.control_connected = true;
        state.observe(&sample(30.0, 100, 500), 100).unwrap();
        state.observe(&sample(60.0, 161, 500), 161).unwrap();
        state.observe(&sample(70.0, 176, 500), 176).unwrap();
        assert_idle_reset(&state, 176, "no-known-running-work");
        // The baseline still moves on, so a later reset is judged from the new period.
        assert_eq!(state.last_success, Some(176));
    }

    #[test]
    fn a_reset_without_desktop_control_never_claims_a_stop_attempt() {
        // The real 2026-12-11 alert: control down, stale turn count, a reset at monitor start.
        for stale_turns in [0, 3] {
            let mut state = MonitorState::new();
            assert!(!state.control_connected);
            state.active_turns = stale_turns;
            state.observe(&sample(30.0, 100, 500), 100).unwrap();
            state.observe(&sample(60.0, 161, 500), 161).unwrap();
            state.observe(&sample(70.0, 176, 500), 176).unwrap();
            assert_idle_reset(&state, 176, "desktop-control-unavailable");
        }
    }

    #[test]
    fn a_reset_with_known_running_work_still_requests_a_stop() {
        let mut state = MonitorState::new();
        state.control_connected = true;
        state.active_turns = 1;
        state.observe(&sample(30.0, 100, 500), 100).unwrap();
        state.observe(&sample(60.0, 161, 500), 161).unwrap();
        state.observe(&sample(70.0, 176, 500), 176).unwrap();
        let incident = state.incident.as_ref().unwrap();
        assert_eq!(incident.reason, WEEKLY_RESET);
        assert_eq!(incident.stop_method, "pending");
        assert_eq!(incident.notification, "pending");
        assert_eq!(incident.stop_dispatched_at, None);
        assert_eq!(incident.stop_error, None);
    }

    #[test]
    fn an_idle_reset_never_replaces_an_unfinished_recent_stop() {
        let mut state = MonitorState::new();
        state.control_connected = true;
        state.active_turns = 1;
        state.observe(&sample(80.0, 100, 900), 100).unwrap();
        state.halt("usage-threshold", 110);
        state.incident.as_mut().unwrap().stop_dispatched_at = Some(110);
        let digest = state.incident.as_ref().unwrap().digest.clone();
        state.active_turns = 0;
        state.observe(&sample(95.0, 115, 900), 115).unwrap();
        assert_eq!(state.incident.as_ref().unwrap().digest, digest);
        // Once that stop is old (or finished), the idle reset is recorded.
        state.observe(&sample(90.0, 200, 900), 200).unwrap();
        state.observe(&sample(99.0, 215, 900), 215).unwrap();
        assert_idle_reset(&state, 215, "no-known-running-work");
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
    fn a_five_hour_rollover_with_weekly_unchanged_is_a_five_hour_reset_only() {
        let mut state = MonitorState::new();
        state.control_connected = true;
        state.active_turns = 1;
        state
            .observe(&limits(100, (3.0, 200), (40.0, 9_000)), 100)
            .unwrap();
        // The 5-hour period rolled over and refilled; weekly stays at 40%.
        state
            .observe(&limits(205, (100.0, 18_200), (40.0, 9_000)), 205)
            .unwrap();
        let incident = state.incident.as_ref().unwrap();
        assert_eq!(incident.reason, FIVE_HOUR_RESET);
        assert_eq!(incident.reset_windows, ["five-hour"]);
        assert_ne!(incident.reason, "usage-reset");
        assert_ne!(incident.reason, WEEKLY_RESET);
        assert_eq!(
            incident.stop_method, "pending",
            "known running work is still stopped"
        );
    }

    #[test]
    fn a_weekly_reset_is_a_weekly_event() {
        let mut state = MonitorState::new();
        state.control_connected = true;
        state
            .observe(&limits(100, (50.0, 18_000), (2.0, 200)), 100)
            .unwrap();
        state
            .observe(&limits(205, (50.0, 18_000), (100.0, 604_000)), 205)
            .unwrap();
        let incident = state.incident.as_ref().unwrap();
        assert_eq!(incident.reason, WEEKLY_RESET);
        assert_eq!(incident.reset_windows, ["weekly"]);
        // No running work: recorded only, never notified.
        assert_eq!(incident.notification, IDLE_RESET_NOTIFICATION);
        // Both limits at once: weekly names the event and both limits are recorded.
        let mut both = MonitorState::new();
        both.control_connected = true;
        both.active_turns = 1;
        both.observe(&limits(100, (3.0, 200), (2.0, 200)), 100)
            .unwrap();
        both.observe(&limits(205, (100.0, 18_200), (100.0, 604_000)), 205)
            .unwrap();
        let incident = both.incident.as_ref().unwrap();
        assert_eq!(incident.reason, WEEKLY_RESET);
        assert_eq!(incident.reset_windows, ["five-hour", "weekly"]);
    }

    #[test]
    fn a_restart_or_upgrade_raises_no_event_for_either_limit() {
        let mut old = MonitorState::new();
        old.control_connected = true;
        old.active_turns = 1;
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
        assert!(restarted.incident.is_none());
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
        old.control_connected = true;
        old.active_turns = 2;
        old.observe(&sample(5.0, 100, 200), 100).unwrap();
        let saved = serde_json::to_vec(&old).unwrap();
        let mut state: MonitorState = serde_json::from_slice(&saved).unwrap();
        let (success, _) =
            state.record_query_after_start(reading(sample(97.0, 900, 5_000)), 900, true);
        assert!(success);
        assert!(
            state.incident.is_none(),
            "first reading is never an incident"
        );
        assert_eq!(state.generation, 0);
        assert_eq!(state.baseline[0].remaining_percent, 97.0);
        assert_eq!(state.baseline[0].resets_at_unix_seconds, 5_000);
        // Later readings compare again: a real refill after the start is still caught.
        state.record_query_after_start(reading(sample(10.0, 915, 5_000)), 915, false);
        assert!(state.incident.is_none());
        state.record_query_after_start(reading(sample(99.0, 930, 5_000)), 930, false);
        assert_eq!(state.incident.as_ref().unwrap().reason, WEEKLY_RESET);
        // Without the start flag the same old baseline would have raised a reset.
        let mut unflagged: MonitorState = serde_json::from_slice(&saved).unwrap();
        unflagged.record_query_after_start(reading(sample(97.0, 900, 5_000)), 900, false);
        assert!(unflagged.incident.is_some());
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
        assert!(state.incident.is_none());
    }

    #[test]
    fn hours_without_control_plus_a_wake_and_three_sensor_timeouts_alert_once() {
        // This PC (OV170-078 review): desktop control unavailable for hours, stale turns 0.
        let mut s = MonitorState::new();
        assert!(!s.control_connected);
        s.active_turns = 0;
        let day = 1_796_601_600; // 2026-12-07 00:00 UTC
        s.observation_warning(day + 100);
        let first = s
            .incident
            .clone()
            .expect("one alert while turns are unknown");
        assert_eq!(
            first.stop_error.as_deref(),
            Some("desktop-control-unavailable")
        );
        // The sensor recovers without control, then the computer sleeps and wakes.
        s.observe(&sample(70.0, day + 200, 1_796_691_600), day + 200)
            .unwrap();
        s.rearm_after_stall(day + 7_200, None);
        // Timeouts inside the wake grace are ignored, later ones belong to the same episode.
        s.observation_warning(day + 7_230);
        s.observation_warning(day + 7_300);
        s.sensor_outage_stopped_at = None;
        s.observation_warning(day + 7_200 + RESUME_GRACE_SECONDS + 3_600);
        assert_eq!(
            s.incident.as_ref().map(|i| i.digest.clone()),
            Some(first.digest.clone())
        );
        assert_eq!(s.generation, 1, "exactly one alert");
        // A usage reset in the same episode does not add a second alert.
        s.observe(&sample(95.0, day + 9_000, 1_796_691_600), day + 9_000)
            .unwrap();
        assert_eq!(s.generation, 1);
        // Just under 24 hours later it is still the same episode; at 24 hours one reminder.
        s.sensor_outage_stopped_at = None;
        s.observation_warning(day + 100 + 86_399);
        assert_eq!(s.generation, 1);
        s.observation_warning(day + 100 + 86_400);
        assert_eq!(s.generation, 2);
    }

    #[test]
    fn reconnecting_with_a_healthy_observation_rearms_the_unavailable_alert() {
        let mut s = MonitorState::new();
        s.observation_warning(160);
        assert_eq!(s.unavailable_alerted_at, Some(160));
        s.observe(&sample(70.0, 200, 900), 200).unwrap();
        assert_eq!(
            s.unavailable_alerted_at,
            Some(160),
            "recovery without control keeps it"
        );
        s.control_connected = true;
        s.observe(&sample(70.0, 215, 900), 215).unwrap();
        assert_eq!(s.unavailable_alerted_at, None);
    }

    #[test]
    fn a_sensor_incident_that_stopped_nothing_is_sent_once() {
        let mut s = MonitorState::new();
        s.active_turns = 1;
        s.control_connected = true;
        s.observation_warning(160);
        let digest = s.incident.as_ref().unwrap().digest.clone();
        // The stop could not run: zero targeted turns. The sensor then flaps.
        s.observe(&sample(90.0, 200, 900), 200).unwrap();
        s.observation_warning(320);
        s.observe(&sample(90.0, 330, 900), 330).unwrap();
        s.observation_warning(400);
        assert_eq!(s.generation, 1);
        assert_eq!(s.incident.as_ref().unwrap().digest, digest);
        // After the repeat window a new outage is a new incident again.
        s.observe(&sample(90.0, 410, 900), 410).unwrap();
        s.observation_warning(160 + SENSOR_REPEAT_SECONDS);
        assert_eq!(s.generation, 2);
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
    fn continuous_sensor_outage_stops_once_until_fresh_recovery() {
        let mut s = MonitorState::new();
        s.active_turns = 1;
        s.control_connected = true;
        s.observation_warning(160);
        let digest = s.incident.as_ref().unwrap().digest.clone();
        let saved = serde_json::to_vec(&s).unwrap();
        let mut s: MonitorState = serde_json::from_slice(&saved).unwrap();
        s.observation_warning(300);
        assert_eq!(s.generation, 1);
        assert_eq!(s.incident.as_ref().unwrap().digest, digest);
        s.incident.as_mut().unwrap().targeted_turns = 1;
        s.observe(&sample(90.0, 301, 900), 301).unwrap();
        s.observation_warning(361);
        assert_eq!(s.generation, 2);
        assert_ne!(s.incident.as_ref().unwrap().digest, digest);
    }

    #[test]
    fn legacy_incidents_migrate_to_history_without_replay_or_acknowledgement() {
        let mut s = MonitorState::new();
        s.halt("usage-reset", 100);
        s.schema_version = 1;
        s.migrate().unwrap();
        let incident = s.incident.as_ref().unwrap();
        assert!(incident.stop_dispatched_at.is_some() && incident.stop_finished_at.is_some());
        assert_eq!(s.schema_version, 3);
        s.migrate().unwrap();
        assert_eq!(s.generation, 1);
    }
    #[test]
    fn a_controller_error_is_recorded_once_and_never_asks_for_a_stop() {
        let mut state = MonitorState::new();
        state.controller_warning(100);
        let first = state.incident.clone().unwrap();
        assert!(first.policy_suppressed);
        assert_eq!(first.stop_dispatched_at, None);
        let mut state: MonitorState =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        state.controller_warning(110);
        assert_eq!(state.incident.as_ref().unwrap().digest, first.digest);
        state.last_success = Some(120);
        state.controller_warning(130);
        assert_ne!(state.incident.as_ref().unwrap().digest, first.digest);
    }

    /// An error record never replaces a stop that still waits for its result.
    #[test]
    fn an_error_never_replaces_a_stop_in_progress() {
        let mut state = MonitorState::new();
        state.active_turns = 1;
        state.control_connected = true;
        state.halt("usage-threshold", 100);
        let digest = state.incident.as_ref().unwrap().digest.clone();
        state.incident.as_mut().unwrap().stop_dispatched_at = Some(100);
        state.controller_warning(110);
        state.observation_warning(110);
        assert_eq!(state.incident.as_ref().unwrap().digest, digest);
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
    fn invalid_observation_cannot_postpone_protective_stop() {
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
        state.halt("sensor-unresponsive", 161);
        assert_eq!(state.incident.unwrap().reason, "sensor-unresponsive");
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
