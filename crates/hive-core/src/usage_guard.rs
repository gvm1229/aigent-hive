//! Provider-neutral subscription usage policy evaluation.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub mod auto;
pub mod relay;

/// Remaining percentage at or below which automatic work must stop.
pub const DEFAULT_STOP_THRESHOLD_PERCENT: f64 = 10.0;
/// Backward-compatible quota pool for providers with one shared limit.
pub const DEFAULT_QUOTA_POOL: &str = "default";
/// Maximum accepted measurement clock skew into the future.
pub const DEFAULT_MAX_FUTURE_SKEW_SECONDS: i64 = 5;
/// Maximum lifetime of a permit after evaluation.
pub const DEFAULT_PERMIT_DEADLINE_SECONDS: i64 = 5;
/// `resets_at_unix_seconds` of a window whose provider reported no reset time
/// (Codex `RateLimitWindow.resetsAt` null, OV170-177): 9999-12-31T23:59:59Z.
///
/// The value never passes, so the window is not stale and its permit expiry comes from the
/// measurement alone. It stays the same across readings, so no period rollover is inferred
/// from it. Reset times are then never compared, and a rise in remaining quota is a recovery
/// only through an official [`RecoverySignal`]. Show it as "reset time unknown", never as a date.
pub const UNKNOWN_RESET_UNIX_SECONDS: i64 = 253_402_300_799;

/// A quota window required by the usage policy.
#[derive(Debug, Clone, Copy, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageWindow {
    /// The host's short session or rolling window.
    Session,
    /// The host's weekly quota window.
    Weekly,
    /// A provider-defined quota whose cadence is not asserted by the sensor.
    Provider,
}

/// Whether a local sensor asserts that a measurement is suitable for enforcement.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceConfidence {
    /// The sensor considers the measurement trustworthy for enforcement.
    High,
    /// The sensor has partial confidence, which is insufficient for enforcement.
    Medium,
    /// The sensor cannot establish a trustworthy measurement.
    Low,
}

/// Provider-reported permission for ordinary included usage on one quota window.
///
/// Codex app-server `account/rateLimits/read` reports `ordinaryUsageAllowed`
/// (account-wide) and `rateLimitReachedType` (per limit). When a sensor reads
/// that signal, recovery is decided only from it, never from percentages or
/// reset times. A snapshot without this field comes from a sensor or protocol
/// version that has no such signal; recovery is then inferred as before.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoverySignal {
    /// The provider allows ordinary usage and this window is not exhausted.
    Allowed,
    /// The provider blocks ordinary usage on this window, or the reported values contradict.
    Blocked,
    /// The provider returned the field as null: recovery is unknown.
    Unknown,
}

/// A provider-neutral quota measurement from a side-effect-free local sensor.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
pub struct UsageSnapshot {
    /// Snapshot contract version. Version 1 is unpooled; version 2 is pooled.
    pub schema_version: u32,
    /// Stable identifier of the local sensor implementation.
    pub sensor_id: String,
    /// Version reported by the local sensor implementation.
    pub sensor_version: String,
    /// Subscription host to which this measurement applies.
    pub host_scope: String,
    /// Non-reversible digest identifying the measured subscription account.
    pub account_scope_digest: String,
    /// Stable provider-local quota pool. Present only in pooled schema version 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_pool: Option<String>,
    /// Quota window represented by this measurement.
    pub quota_window: UsageWindow,
    /// Remaining quota percentage in the inclusive range `0..=100`.
    pub remaining_percent: f64,
    /// Unix timestamp at which the measurement was taken.
    pub measured_at_unix_seconds: i64,
    /// Unix timestamp after which the measurement must not be used.
    pub expires_at_unix_seconds: i64,
    /// Unix timestamp of the quota window reset.
    pub resets_at_unix_seconds: i64,
    /// Sensor confidence asserted for this measurement.
    pub source_confidence: SourceConfidence,
    /// Official provider recovery signal; absent when the provider reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_signal: Option<RecoverySignal>,
}

impl UsageSnapshot {
    /// False when the provider reported no reset time ([`UNKNOWN_RESET_UNIX_SECONDS`]).
    #[must_use]
    pub const fn reset_time_known(&self) -> bool {
        self.resets_at_unix_seconds != UNKNOWN_RESET_UNIX_SECONDS
    }
}

/// Fixed provider-neutral requirements for automatic usage enforcement.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct UsagePolicy {
    required_sensor_id: String,
    required_sensor_version: String,
    required_host_scope: String,
    required_account_scope_digest: String,
    stop_threshold_percent: u8,
}

impl UsagePolicy {
    /// Create the default fail-closed policy for a sensor, host, and account.
    #[must_use]
    pub fn new(
        sensor_id: impl Into<String>,
        sensor_version: impl Into<String>,
        host_scope: impl Into<String>,
        account_scope_digest: impl Into<String>,
    ) -> Self {
        Self {
            required_sensor_id: sensor_id.into(),
            required_sensor_version: sensor_version.into(),
            required_host_scope: host_scope.into(),
            required_account_scope_digest: account_scope_digest.into(),
            stop_threshold_percent: 10,
        }
    }

    /// Override the stop threshold with a setup-approved percentage.
    ///
    /// # Errors
    ///
    /// Returns [`UsagePolicyError::StopThresholdOutOfRange`] unless the
    /// percentage is in the inclusive range `0..=99`.
    pub fn with_stop_remaining_percent(
        mut self,
        stop_threshold_percent: u8,
    ) -> Result<Self, UsagePolicyError> {
        if !(0..=99).contains(&stop_threshold_percent) {
            return Err(UsagePolicyError::StopThresholdOutOfRange {
                value: stop_threshold_percent,
            });
        }
        self.stop_threshold_percent = stop_threshold_percent;
        Ok(self)
    }

    /// Sensor identifier required by this policy.
    #[must_use]
    pub fn required_sensor_id(&self) -> &str {
        &self.required_sensor_id
    }

    /// Sensor version required by this policy.
    #[must_use]
    pub fn required_sensor_version(&self) -> &str {
        &self.required_sensor_version
    }

    /// Host scope required by this policy.
    #[must_use]
    pub fn required_host_scope(&self) -> &str {
        &self.required_host_scope
    }

    /// Account digest required by this policy.
    #[must_use]
    pub fn required_account_scope_digest(&self) -> &str {
        &self.required_account_scope_digest
    }

    /// Remaining percentage that blocks new automatic work.
    #[must_use]
    pub fn stop_threshold_percent(&self) -> f64 {
        f64::from(self.stop_threshold_percent)
    }

    /// Maximum accepted measurement skew into the future.
    #[must_use]
    pub const fn max_future_skew_seconds(&self) -> i64 {
        DEFAULT_MAX_FUTURE_SKEW_SECONDS
    }

    /// Maximum permit lifetime after evaluation.
    #[must_use]
    pub const fn permit_deadline_seconds(&self) -> i64 {
        DEFAULT_PERMIT_DEADLINE_SECONDS
    }
}

/// Invalid policy configuration rejected before usage evaluation.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum UsagePolicyError {
    /// The setup-approved stop threshold must be in `0..=99`.
    StopThresholdOutOfRange { value: u8 },
    /// Only session and weekly windows can be selected for guarding.
    UnguardableWindow,
}

/// A typed reason that automatic continuation cannot safely be decided.
#[derive(Debug, Clone, PartialEq)]
pub enum UsageUnknownReason {
    /// The snapshot schema is not the supported version.
    UnsupportedSchemaVersion { actual: u32 },
    /// Neither the preferred session nor fallback weekly window is available.
    MissingWindow { window: UsageWindow },
    /// A quota window has more than one current measurement.
    DuplicateWindow { window: UsageWindow },
    /// A provider-local quota pool is missing, malformed, or attached to v1.
    InvalidQuotaPool { actual: Option<String> },
    /// The quota window is not valid for the snapshot schema version.
    InvalidQuotaWindow {
        schema_version: u32,
        window: UsageWindow,
    },
    /// Provider-defined and cadence-defined windows coexist in one quota pool.
    ConflictingWindowKinds { quota_pool: String },
    /// The measurement came from a different sensor.
    SensorIdMismatch { expected: String, actual: String },
    /// The measurement came from an unapproved sensor version.
    SensorVersionMismatch { expected: String, actual: String },
    /// The measurement applies to a different host.
    HostScopeMismatch { expected: String, actual: String },
    /// The measurement applies to a different account.
    AccountScopeDigestMismatch { expected: String, actual: String },
    /// The sensor did not assert enforcement-grade confidence.
    UntrustedSource { window: UsageWindow },
    /// The remaining percentage was NaN or infinite.
    NonFiniteRemaining { window: UsageWindow },
    /// The remaining percentage was outside `0..=100`.
    RemainingOutOfRange {
        window: UsageWindow,
        remaining_percent: f64,
    },
    /// The measurement had already expired at evaluation time.
    StaleMeasurement {
        window: UsageWindow,
        expires_at_unix_seconds: i64,
        evaluated_at_unix_seconds: i64,
    },
    /// The measurement was farther in the future than the allowed clock skew.
    FutureMeasurement {
        window: UsageWindow,
        measured_at_unix_seconds: i64,
        evaluated_at_unix_seconds: i64,
    },
    /// The sensor's measurement timestamp moved backward.
    MeasurementRegression {
        window: UsageWindow,
        previous_unix_seconds: i64,
        current_unix_seconds: i64,
    },
    /// The sensor's reset timestamp moved backward.
    ResetRegression {
        window: UsageWindow,
        previous_unix_seconds: i64,
        current_unix_seconds: i64,
    },
    /// Remaining quota increased without a new reset.
    SameResetRemainingIncrease {
        window: UsageWindow,
        previous_percent: f64,
        current_percent: f64,
        reset_at_unix_seconds: i64,
    },
}

/// Details of a valid measurement that blocks automatic work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsageBlock {
    /// Window whose remaining quota reached the threshold.
    pub window: UsageWindow,
    /// Valid measured remaining percentage.
    pub remaining_percent: f64,
    /// Inclusive stop threshold applied by the policy.
    pub threshold_percent: f64,
}

/// A valid quota refill observed for one previously measured quota window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsageReset {
    /// Window whose remaining quota increased.
    pub window: UsageWindow,
    /// Remaining percentage in the earlier accepted measurement.
    pub previous_percent: f64,
    /// Remaining percentage in the current accepted measurement.
    pub current_percent: f64,
}

/// Detect a quota refill between two already validated observations.
///
/// Only matching account, host, pool, and window measurements are compared. A
/// first measurement is therefore only a baseline. Measurements that move
/// backwards in time are ignored here and remain the responsibility of normal
/// monotonicity validation. An expired previous observation is not a reset baseline.
///
/// When either observation carries an official [`RecoverySignal`], recovery is
/// decided only by that signal: a window recovers when the earlier observation
/// was `blocked` and the current one is `allowed`. A rise in the remaining
/// percentage alone is then not a recovery, and `unknown` never recovers.
#[must_use]
pub fn detect_usage_reset(
    current_snapshots: &[UsageSnapshot],
    previous_snapshots: &[UsageSnapshot],
) -> Option<UsageReset> {
    current_snapshots.iter().find_map(|current| {
        previous_snapshots.iter().find_map(|previous| {
            (current.host_scope == previous.host_scope
                && current.account_scope_digest == previous.account_scope_digest
                && raw_quota_pool(current) == raw_quota_pool(previous)
                && current.quota_window == previous.quota_window
                && current.measured_at_unix_seconds >= previous.measured_at_unix_seconds
                && current.measured_at_unix_seconds < previous.expires_at_unix_seconds
                && recovered(current, previous))
            .then_some(UsageReset {
                window: current.quota_window,
                previous_percent: previous.remaining_percent,
                current_percent: current.remaining_percent,
            })
        })
    })
}

/// Whether an official recovery signal is present on either observation.
///
/// Callers that also infer a reset from reset times (for example, a provider
/// period rollover) must skip that inference when this returns `true`.
#[must_use]
pub fn official_recovery_signal(current: &UsageSnapshot, previous: &UsageSnapshot) -> bool {
    current.recovery_signal.is_some() || previous.recovery_signal.is_some()
}

fn recovered(current: &UsageSnapshot, previous: &UsageSnapshot) -> bool {
    if official_recovery_signal(current, previous) {
        current.recovery_signal == Some(RecoverySignal::Allowed)
            && previous.recovery_signal == Some(RecoverySignal::Blocked)
    } else {
        // Without a reset time a rise cannot be told from a correction: only an official
        // signal recovers such a window (OV170-177).
        current.reset_time_known()
            && previous.reset_time_known()
            && current.remaining_percent > previous.remaining_percent
    }
}

/// A non-cloneable, one-shot authorization for one automatic dispatch.
#[derive(Debug)]
pub struct UsagePermit {
    expires_at_unix_seconds: i64,
    consumed: bool,
}

impl UsagePermit {
    /// Unix timestamp at which this permit expires.
    #[must_use]
    pub const fn expires_at_unix_seconds(&self) -> i64 {
        self.expires_at_unix_seconds
    }

    /// Consume the permit for exactly one automatic dispatch.
    ///
    /// # Errors
    ///
    /// Returns [`UsagePermitError::AlreadyConsumed`] after a successful use,
    /// or [`UsagePermitError::Expired`] at or after the permit deadline.
    pub fn consume(&mut self, now_unix_seconds: i64) -> Result<(), UsagePermitError> {
        if self.consumed {
            return Err(UsagePermitError::AlreadyConsumed);
        }
        if now_unix_seconds >= self.expires_at_unix_seconds {
            return Err(UsagePermitError::Expired {
                expires_at_unix_seconds: self.expires_at_unix_seconds,
                attempted_at_unix_seconds: now_unix_seconds,
            });
        }
        self.consumed = true;
        Ok(())
    }
}

/// Failure to consume a one-shot usage permit.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum UsagePermitError {
    /// The permit already authorized a dispatch.
    AlreadyConsumed,
    /// The permit deadline passed before dispatch.
    Expired {
        expires_at_unix_seconds: i64,
        attempted_at_unix_seconds: i64,
    },
}

/// Result of evaluating the selected usage window.
#[derive(Debug)]
pub enum UsageDecision {
    /// Every currently applicable window is valid and above the stop threshold.
    Allow(UsagePermit),
    /// Every applicable window is valid, but at least one reached the threshold.
    Block(UsageBlock),
    /// Enforcement cannot safely determine whether a dispatch is allowed.
    Unknown(UsageUnknownReason),
}

/// Evaluate current snapshots against the fixed provider-neutral policy.
///
/// `previous_snapshots` should contain the last accepted measurement for each
/// available window. They are used only for monotonicity checks; an empty slice
/// is valid for the first observation. A session window takes precedence when
/// present; otherwise the weekly window is the required fallback. A
/// provider-defined window is accepted only when no cadence-defined window
/// coexists in the same pool.
#[must_use]
pub fn evaluate_usage(
    policy: &UsagePolicy,
    current_snapshots: &[UsageSnapshot],
    previous_snapshots: &[UsageSnapshot],
    now_unix_seconds: i64,
) -> UsageDecision {
    let mut scopes = BTreeSet::new();
    for snapshot in current_snapshots.iter().chain(previous_snapshots) {
        scopes.insert(raw_quota_pool(snapshot));
    }
    if scopes.is_empty() {
        return UsageDecision::Unknown(UsageUnknownReason::MissingWindow {
            window: UsageWindow::Weekly,
        });
    }

    let mut selected = Vec::with_capacity(scopes.len());
    for scope in scopes {
        let provider = match unique_snapshot(current_snapshots, scope, UsageWindow::Provider) {
            Ok(snapshot) => snapshot,
            Err(reason) => return UsageDecision::Unknown(reason),
        };
        let has_cadence_window = current_snapshots.iter().any(|snapshot| {
            raw_quota_pool(snapshot) == scope
                && matches!(
                    snapshot.quota_window,
                    UsageWindow::Session | UsageWindow::Weekly
                )
        });
        if provider.is_some() && has_cadence_window {
            return UsageDecision::Unknown(UsageUnknownReason::ConflictingWindowKinds {
                quota_pool: scope.to_owned(),
            });
        }
        let snapshot = if let Some(provider) = provider {
            provider
        } else {
            match unique_snapshot(current_snapshots, scope, UsageWindow::Session) {
                Ok(Some(snapshot)) => snapshot,
                Ok(None) => match unique_snapshot(current_snapshots, scope, UsageWindow::Weekly) {
                    Ok(Some(snapshot)) => snapshot,
                    Ok(None) => {
                        return UsageDecision::Unknown(UsageUnknownReason::MissingWindow {
                            window: UsageWindow::Weekly,
                        });
                    }
                    Err(reason) => return UsageDecision::Unknown(reason),
                },
                Err(reason) => return UsageDecision::Unknown(reason),
            }
        };
        if let Some(reason) = validate_snapshot(policy, snapshot, now_unix_seconds) {
            return UsageDecision::Unknown(reason);
        }
        let mut previous_matching = previous_snapshots.iter().filter(|previous| {
            raw_quota_pool(previous) == raw_quota_pool(snapshot)
                && previous.quota_window == snapshot.quota_window
        });
        if let Some(previous) = previous_matching.next() {
            if previous_matching.next().is_some() {
                return UsageDecision::Unknown(UsageUnknownReason::DuplicateWindow {
                    window: snapshot.quota_window,
                });
            }
            if let Some(reason) = validate_snapshot_contract(policy, previous) {
                return UsageDecision::Unknown(reason);
            }
            if let Some(reason) = validate_monotonicity(snapshot, previous) {
                return UsageDecision::Unknown(reason);
            }
        }
        selected.push(snapshot);
    }

    if let Some(snapshot) = selected
        .iter()
        .copied()
        .filter(|snapshot| snapshot.remaining_percent <= policy.stop_threshold_percent())
        .min_by(|left, right| left.remaining_percent.total_cmp(&right.remaining_percent))
    {
        return UsageDecision::Block(UsageBlock {
            window: snapshot.quota_window,
            remaining_percent: snapshot.remaining_percent,
            threshold_percent: policy.stop_threshold_percent(),
        });
    }

    let policy_expiry = now_unix_seconds.saturating_add(policy.permit_deadline_seconds());
    UsageDecision::Allow(UsagePermit {
        expires_at_unix_seconds: selected
            .iter()
            .map(|snapshot| snapshot.expires_at_unix_seconds)
            .min()
            .unwrap_or(policy_expiry)
            .min(policy_expiry),
        consumed: false,
    })
}

/// One cadence window that the user chose to guard, with its own stop threshold.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct GuardedWindow {
    window: UsageWindow,
    stop_threshold_percent: u8,
}

impl GuardedWindow {
    /// Guard a session or weekly window at a setup-approved percentage.
    ///
    /// # Errors
    ///
    /// Returns [`UsagePolicyError::StopThresholdOutOfRange`] unless the percentage is in
    /// `0..=99`, or [`UsagePolicyError::UnguardableWindow`] for a provider-defined window.
    pub fn new(window: UsageWindow, stop_threshold_percent: u8) -> Result<Self, UsagePolicyError> {
        if window == UsageWindow::Provider {
            return Err(UsagePolicyError::UnguardableWindow);
        }
        if stop_threshold_percent > 99 {
            return Err(UsagePolicyError::StopThresholdOutOfRange {
                value: stop_threshold_percent,
            });
        }
        Ok(Self {
            window,
            stop_threshold_percent,
        })
    }

    /// The guarded window.
    #[must_use]
    pub const fn window(&self) -> UsageWindow {
        self.window
    }

    /// Setup-approved percentage, as stored.
    #[must_use]
    pub const fn stop_remaining_percent(&self) -> u8 {
        self.stop_threshold_percent
    }

    /// Remaining percentage at or below which this window blocks.
    #[must_use]
    pub fn stop_threshold_percent(&self) -> f64 {
        f64::from(self.stop_threshold_percent)
    }
}

/// Keep only the measurements of guarded windows, so that unguarded windows never block.
///
/// Every quota pool must report every guarded window. A pool that reports only a
/// provider-defined window keeps it, because its cadence is not asserted.
///
/// # Errors
///
/// Returns [`UsageUnknownReason::MissingWindow`] naming the first guarded window without a
/// measurement. An empty `guarded` slice is treated as missing weekly data.
pub fn select_guarded_snapshots(
    guarded: &[GuardedWindow],
    snapshots: &[UsageSnapshot],
) -> Result<Vec<UsageSnapshot>, UsageUnknownReason> {
    let first = guarded
        .first()
        .map_or(UsageWindow::Weekly, GuardedWindow::window);
    let pools = snapshots
        .iter()
        .map(raw_quota_pool)
        .collect::<BTreeSet<_>>();
    if pools.is_empty() || guarded.is_empty() {
        return Err(UsageUnknownReason::MissingWindow { window: first });
    }
    for pool in pools {
        let in_pool = |window| {
            snapshots
                .iter()
                .any(|snapshot| raw_quota_pool(snapshot) == pool && snapshot.quota_window == window)
        };
        if in_pool(UsageWindow::Provider) {
            continue;
        }
        if let Some(missing) = guarded.iter().find(|entry| !in_pool(entry.window)) {
            return Err(UsageUnknownReason::MissingWindow {
                window: missing.window,
            });
        }
    }
    Ok(snapshots
        .iter()
        .filter(|snapshot| {
            snapshot.quota_window == UsageWindow::Provider
                || guarded
                    .iter()
                    .any(|entry| entry.window == snapshot.quota_window)
        })
        .cloned()
        .collect())
}

/// Evaluate each guarded window against its own threshold.
///
/// `snapshots` should come from [`select_guarded_snapshots`]. Unlike [`evaluate_usage`], no
/// window takes precedence: every guarded window must be valid and above its threshold. A
/// provider-defined window uses the strictest guarded threshold.
#[must_use]
pub fn evaluate_guarded_usage(
    policy: &UsagePolicy,
    guarded: &[GuardedWindow],
    snapshots: &[UsageSnapshot],
    now_unix_seconds: i64,
) -> UsageDecision {
    let selected = match select_guarded_snapshots(guarded, snapshots) {
        Ok(selected) => selected,
        Err(reason) => return UsageDecision::Unknown(reason),
    };
    let strictest = guarded
        .iter()
        .map(GuardedWindow::stop_threshold_percent)
        .fold(0.0, f64::max);
    let mut blocked: Option<UsageBlock> = None;
    for snapshot in &selected {
        let pool = raw_quota_pool(snapshot);
        if let Err(reason) = unique_snapshot(&selected, pool, snapshot.quota_window) {
            return UsageDecision::Unknown(reason);
        }
        if snapshot.quota_window != UsageWindow::Provider
            && selected.iter().any(|other| {
                raw_quota_pool(other) == pool && other.quota_window == UsageWindow::Provider
            })
        {
            return UsageDecision::Unknown(UsageUnknownReason::ConflictingWindowKinds {
                quota_pool: pool.to_owned(),
            });
        }
        if let Some(reason) = validate_snapshot(policy, snapshot, now_unix_seconds) {
            return UsageDecision::Unknown(reason);
        }
        let threshold = guarded
            .iter()
            .find(|entry| entry.window == snapshot.quota_window)
            .map_or(strictest, GuardedWindow::stop_threshold_percent);
        if snapshot.remaining_percent <= threshold
            && blocked
                .as_ref()
                .is_none_or(|block| snapshot.remaining_percent < block.remaining_percent)
        {
            blocked = Some(UsageBlock {
                window: snapshot.quota_window,
                remaining_percent: snapshot.remaining_percent,
                threshold_percent: threshold,
            });
        }
    }
    if let Some(block) = blocked {
        return UsageDecision::Block(block);
    }
    let policy_expiry = now_unix_seconds.saturating_add(policy.permit_deadline_seconds());
    UsageDecision::Allow(UsagePermit {
        expires_at_unix_seconds: selected
            .iter()
            .map(|snapshot| snapshot.expires_at_unix_seconds)
            .min()
            .unwrap_or(policy_expiry)
            .min(policy_expiry),
        consumed: false,
    })
}

/// Evaluate exhaustion independently of the ordinary threshold; the caller selects this check.
/// Every supplied quota window is checked, including a weekly window hidden by session precedence.
#[must_use]
pub fn evaluate_zero_quota(
    policy: &UsagePolicy,
    snapshots: &[UsageSnapshot],
    now_unix_seconds: i64,
) -> UsageDecision {
    evaluate_all_windows(policy, snapshots, now_unix_seconds, true)
}

/// Validate every observed window without enforcing a quota floor or zero-quota stop.
/// Used by a separately selected reset check. Actual dispatch still needs its own authority.
#[must_use]
pub fn evaluate_observation_only(
    policy: &UsagePolicy,
    snapshots: &[UsageSnapshot],
    now_unix_seconds: i64,
) -> UsageDecision {
    evaluate_all_windows(policy, snapshots, now_unix_seconds, false)
}

fn evaluate_all_windows(
    policy: &UsagePolicy,
    snapshots: &[UsageSnapshot],
    now_unix_seconds: i64,
    stop_at_zero: bool,
) -> UsageDecision {
    let mut zero_policy = policy.clone();
    zero_policy.stop_threshold_percent = 0;
    let selected = evaluate_usage(&zero_policy, snapshots, &[], now_unix_seconds);
    if matches!(selected, UsageDecision::Unknown(_)) {
        return selected;
    }
    for snapshot in snapshots {
        if let Some(reason) = validate_snapshot(&zero_policy, snapshot, now_unix_seconds) {
            return UsageDecision::Unknown(reason);
        }
        if snapshot.resets_at_unix_seconds <= now_unix_seconds {
            return UsageDecision::Unknown(UsageUnknownReason::StaleMeasurement {
                window: snapshot.quota_window,
                expires_at_unix_seconds: snapshot.resets_at_unix_seconds,
                evaluated_at_unix_seconds: now_unix_seconds,
            });
        }
        if let Err(reason) =
            unique_snapshot(snapshots, raw_quota_pool(snapshot), snapshot.quota_window)
        {
            return UsageDecision::Unknown(reason);
        }
    }
    if let Some(snapshot) = snapshots
        .iter()
        .find(|snapshot| stop_at_zero && snapshot.remaining_percent == 0.0)
    {
        return UsageDecision::Block(UsageBlock {
            window: snapshot.quota_window,
            remaining_percent: 0.0,
            threshold_percent: 0.0,
        });
    }
    UsageDecision::Allow(UsagePermit {
        expires_at_unix_seconds: snapshots
            .iter()
            .map(|snapshot| {
                snapshot
                    .expires_at_unix_seconds
                    .min(snapshot.resets_at_unix_seconds)
            })
            .min()
            .unwrap_or(now_unix_seconds)
            .min(now_unix_seconds.saturating_add(policy.permit_deadline_seconds())),
        consumed: false,
    })
}

fn unique_snapshot<'a>(
    snapshots: &'a [UsageSnapshot],
    scope: &str,
    window: UsageWindow,
) -> Result<Option<&'a UsageSnapshot>, UsageUnknownReason> {
    let mut matching = snapshots
        .iter()
        .filter(|snapshot| raw_quota_pool(snapshot) == scope && snapshot.quota_window == window);
    let snapshot = matching.next();
    if matching.next().is_some() {
        return Err(UsageUnknownReason::DuplicateWindow { window });
    }
    Ok(snapshot)
}

fn raw_quota_pool(snapshot: &UsageSnapshot) -> &str {
    snapshot.quota_pool.as_deref().unwrap_or(DEFAULT_QUOTA_POOL)
}

fn valid_quota_pool(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().enumerate().all(|(index, byte)| match byte {
            b'a'..=b'z' | b'0'..=b'9' => true,
            b'-' => index > 0 && index + 1 < value.len(),
            _ => false,
        })
}

fn validate_snapshot(
    policy: &UsagePolicy,
    snapshot: &UsageSnapshot,
    now_unix_seconds: i64,
) -> Option<UsageUnknownReason> {
    if let Some(reason) = validate_snapshot_contract(policy, snapshot) {
        return Some(reason);
    }
    if snapshot.expires_at_unix_seconds <= now_unix_seconds {
        return Some(UsageUnknownReason::StaleMeasurement {
            window: snapshot.quota_window,
            expires_at_unix_seconds: snapshot.expires_at_unix_seconds,
            evaluated_at_unix_seconds: now_unix_seconds,
        });
    }
    if snapshot.measured_at_unix_seconds
        > now_unix_seconds.saturating_add(policy.max_future_skew_seconds())
    {
        return Some(UsageUnknownReason::FutureMeasurement {
            window: snapshot.quota_window,
            measured_at_unix_seconds: snapshot.measured_at_unix_seconds,
            evaluated_at_unix_seconds: now_unix_seconds,
        });
    }
    None
}

fn validate_snapshot_contract(
    policy: &UsagePolicy,
    snapshot: &UsageSnapshot,
) -> Option<UsageUnknownReason> {
    if !matches!(snapshot.schema_version, 1 | 2) {
        return Some(UsageUnknownReason::UnsupportedSchemaVersion {
            actual: snapshot.schema_version,
        });
    }
    match (snapshot.schema_version, snapshot.quota_pool.as_deref()) {
        (1, None) => {}
        (2, Some(pool)) if valid_quota_pool(pool) => {}
        _ => {
            return Some(UsageUnknownReason::InvalidQuotaPool {
                actual: snapshot.quota_pool.clone(),
            });
        }
    }
    if snapshot.schema_version == 1 && snapshot.quota_window == UsageWindow::Provider {
        return Some(UsageUnknownReason::InvalidQuotaWindow {
            schema_version: snapshot.schema_version,
            window: snapshot.quota_window,
        });
    }
    if snapshot.sensor_id != policy.required_sensor_id {
        return Some(UsageUnknownReason::SensorIdMismatch {
            expected: policy.required_sensor_id.clone(),
            actual: snapshot.sensor_id.clone(),
        });
    }
    if snapshot.sensor_version != policy.required_sensor_version {
        return Some(UsageUnknownReason::SensorVersionMismatch {
            expected: policy.required_sensor_version.clone(),
            actual: snapshot.sensor_version.clone(),
        });
    }
    if snapshot.host_scope != policy.required_host_scope {
        return Some(UsageUnknownReason::HostScopeMismatch {
            expected: policy.required_host_scope.clone(),
            actual: snapshot.host_scope.clone(),
        });
    }
    if snapshot.account_scope_digest != policy.required_account_scope_digest {
        return Some(UsageUnknownReason::AccountScopeDigestMismatch {
            expected: policy.required_account_scope_digest.clone(),
            actual: snapshot.account_scope_digest.clone(),
        });
    }
    if snapshot.source_confidence != SourceConfidence::High {
        return Some(UsageUnknownReason::UntrustedSource {
            window: snapshot.quota_window,
        });
    }
    if !snapshot.remaining_percent.is_finite() {
        return Some(UsageUnknownReason::NonFiniteRemaining {
            window: snapshot.quota_window,
        });
    }
    if !(0.0..=100.0).contains(&snapshot.remaining_percent) {
        return Some(UsageUnknownReason::RemainingOutOfRange {
            window: snapshot.quota_window,
            remaining_percent: snapshot.remaining_percent,
        });
    }
    None
}

fn validate_monotonicity(
    current: &UsageSnapshot,
    previous: &UsageSnapshot,
) -> Option<UsageUnknownReason> {
    if current.measured_at_unix_seconds < previous.measured_at_unix_seconds {
        return Some(UsageUnknownReason::MeasurementRegression {
            window: current.quota_window,
            previous_unix_seconds: previous.measured_at_unix_seconds,
            current_unix_seconds: current.measured_at_unix_seconds,
        });
    }
    if !current.reset_time_known() || !previous.reset_time_known() {
        // Reset times cannot be compared. A rise is accepted only as an official recovery
        // (previous `blocked`, current `allowed`); any other signal pair does not vouch for it
        // (OV170-177).
        if !recovered(current, previous) && current.remaining_percent > previous.remaining_percent {
            return Some(UsageUnknownReason::SameResetRemainingIncrease {
                window: current.quota_window,
                previous_percent: previous.remaining_percent,
                current_percent: current.remaining_percent,
                reset_at_unix_seconds: current.resets_at_unix_seconds,
            });
        }
        return None;
    }
    if current.resets_at_unix_seconds < previous.resets_at_unix_seconds {
        return Some(UsageUnknownReason::ResetRegression {
            window: current.quota_window,
            previous_unix_seconds: previous.resets_at_unix_seconds,
            current_unix_seconds: current.resets_at_unix_seconds,
        });
    }
    if current.resets_at_unix_seconds == previous.resets_at_unix_seconds
        && current.remaining_percent > previous.remaining_percent
    {
        return Some(UsageUnknownReason::SameResetRemainingIncrease {
            window: current.quota_window,
            previous_percent: previous.remaining_percent,
            current_percent: current.remaining_percent,
            reset_at_unix_seconds: current.resets_at_unix_seconds,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        detect_usage_reset, evaluate_guarded_usage, evaluate_observation_only, evaluate_usage,
        evaluate_zero_quota, select_guarded_snapshots, GuardedWindow, RecoverySignal,
        SourceConfidence, UsageDecision, UsagePermitError, UsagePolicy, UsagePolicyError,
        UsageSnapshot, UsageUnknownReason, UsageWindow, UNKNOWN_RESET_UNIX_SECONDS,
    };

    const NOW: i64 = 1_000;

    fn guard(window: UsageWindow, threshold: u8) -> GuardedWindow {
        GuardedWindow::new(window, threshold).unwrap()
    }

    #[test]
    fn guarded_windows_ignore_unguarded_exhaustion_and_missing_data() {
        let weekly = [guard(UsageWindow::Weekly, 10)];
        // A: the 5-hour window is exhausted but only weekly is guarded.
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &weekly, &pair(0.0, 50.0), NOW),
            UsageDecision::Allow(_)
        ));
        let selected = select_guarded_snapshots(&weekly, &pair(0.0, 50.0)).unwrap();
        assert_eq!(selected.len(), 1);
        assert!(matches!(
            evaluate_zero_quota(&policy(), &selected, NOW),
            UsageDecision::Allow(_)
        ));
        // A missing unguarded session measurement does not matter.
        let weekly_only = [snapshot(UsageWindow::Weekly, 50.0)];
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &weekly, &weekly_only, NOW),
            UsageDecision::Allow(_)
        ));
        // A guarded weekly window at its threshold blocks.
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &weekly, &pair(90.0, 10.0), NOW),
            UsageDecision::Block(block) if block.window == UsageWindow::Weekly
        ));
    }

    #[test]
    fn both_windows_use_their_own_thresholds_without_session_precedence() {
        let both = [
            guard(UsageWindow::Session, 30),
            guard(UsageWindow::Weekly, 10),
        ];
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &both, &pair(31.0, 11.0), NOW),
            UsageDecision::Allow(_)
        ));
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &both, &pair(30.0, 90.0), NOW),
            UsageDecision::Block(block) if block.window == UsageWindow::Session
                && (block.threshold_percent - 30.0).abs() < f64::EPSILON
        ));
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &both, &pair(90.0, 10.0), NOW),
            UsageDecision::Block(block) if block.window == UsageWindow::Weekly
                && (block.threshold_percent - 10.0).abs() < f64::EPSILON
        ));
    }

    #[test]
    fn a_missing_guarded_window_is_named() {
        let five_hour = [guard(UsageWindow::Session, 20)];
        for snapshots in [vec![], vec![snapshot(UsageWindow::Weekly, 80.0)]] {
            assert!(matches!(
                evaluate_guarded_usage(&policy(), &five_hour, &snapshots, NOW),
                UsageDecision::Unknown(UsageUnknownReason::MissingWindow {
                    window: UsageWindow::Session
                })
            ));
        }
        let mut stale = pair(90.0, 90.0);
        stale[0].expires_at_unix_seconds = NOW;
        assert!(matches!(
            evaluate_guarded_usage(&policy(), &five_hour, &stale, NOW),
            UsageDecision::Unknown(UsageUnknownReason::StaleMeasurement { .. })
        ));
        assert_eq!(
            GuardedWindow::new(UsageWindow::Provider, 10),
            Err(UsagePolicyError::UnguardableWindow)
        );
        assert!(GuardedWindow::new(UsageWindow::Weekly, 100).is_err());
    }

    #[test]
    fn reset_observation_validation_does_not_apply_a_threshold_or_zero_stop() {
        for remaining in [0.0, 1.0, 20.0, 50.0] {
            assert!(matches!(
                evaluate_observation_only(&policy(), &pair(remaining, 0.0), NOW),
                UsageDecision::Allow(_)
            ));
        }
        let mut invalid = pair(50.0, 0.0);
        invalid[1].expires_at_unix_seconds = NOW;
        assert!(matches!(
            evaluate_observation_only(&policy(), &invalid, NOW),
            UsageDecision::Unknown(_)
        ));
        assert!(matches!(
            evaluate_observation_only(&policy(), &[], NOW),
            UsageDecision::Unknown(_)
        ));
    }

    #[test]
    fn zero_quota_checks_every_window_without_applying_the_ordinary_threshold() {
        assert!(matches!(
            evaluate_zero_quota(&policy(), &pair(1.0, 1.0), NOW),
            UsageDecision::Allow(_)
        ));
        assert!(matches!(
            evaluate_zero_quota(&policy(), &pair(90.0, 0.0), NOW),
            UsageDecision::Block(_)
        ));
        assert!(matches!(
            evaluate_zero_quota(&policy(), &pair(0.0, 90.0), NOW),
            UsageDecision::Block(_)
        ));
        let pools = [
            scoped_snapshot("gemini-weekly", UsageWindow::Provider, 50.0),
            scoped_snapshot("3p-weekly", UsageWindow::Provider, 0.0),
        ];
        assert!(matches!(
            evaluate_zero_quota(&policy(), &pools, NOW),
            UsageDecision::Block(_)
        ));
    }

    #[test]
    fn zero_quota_rejects_unknown_or_hidden_invalid_windows() {
        assert!(matches!(
            evaluate_zero_quota(&policy(), &[], NOW),
            UsageDecision::Unknown(_)
        ));
        for invalid in [f64::NAN, f64::INFINITY, -1.0, 101.0] {
            assert!(matches!(
                evaluate_zero_quota(&policy(), &pair(90.0, invalid), NOW),
                UsageDecision::Unknown(_)
            ));
        }
        let mut windows = pair(90.0, 1.0);
        windows[1].expires_at_unix_seconds = NOW;
        assert!(matches!(
            evaluate_zero_quota(&policy(), &windows, NOW),
            UsageDecision::Unknown(_)
        ));
        windows = pair(90.0, 1.0);
        windows[1].resets_at_unix_seconds = NOW;
        assert!(matches!(
            evaluate_zero_quota(&policy(), &windows, NOW),
            UsageDecision::Unknown(_)
        ));
        windows = pair(90.0, 1.0);
        windows[1].account_scope_digest = "sha256:other".to_owned();
        assert!(matches!(
            evaluate_zero_quota(&policy(), &windows, NOW),
            UsageDecision::Unknown(_)
        ));
        windows = pair(90.0, 1.0);
        windows.push(windows[1].clone());
        assert!(matches!(
            evaluate_zero_quota(&policy(), &windows, NOW),
            UsageDecision::Unknown(_)
        ));
    }

    fn policy() -> UsagePolicy {
        UsagePolicy::new("local-sensor", "1.2.3", "codex", "sha256:account")
    }

    fn snapshot(window: UsageWindow, remaining_percent: f64) -> UsageSnapshot {
        UsageSnapshot {
            schema_version: 1,
            sensor_id: "local-sensor".to_owned(),
            sensor_version: "1.2.3".to_owned(),
            host_scope: "codex".to_owned(),
            account_scope_digest: "sha256:account".to_owned(),
            quota_pool: None,
            quota_window: window,
            remaining_percent,
            measured_at_unix_seconds: NOW,
            expires_at_unix_seconds: NOW + 30,
            resets_at_unix_seconds: NOW + 3_600,
            source_confidence: SourceConfidence::High,
            recovery_signal: None,
        }
    }

    fn pair(session: f64, weekly: f64) -> Vec<UsageSnapshot> {
        vec![
            snapshot(UsageWindow::Session, session),
            snapshot(UsageWindow::Weekly, weekly),
        ]
    }

    fn scoped_snapshot(scope: &str, window: UsageWindow, remaining_percent: f64) -> UsageSnapshot {
        let mut snapshot = snapshot(window, remaining_percent);
        snapshot.schema_version = 2;
        snapshot.quota_pool = Some(scope.to_owned());
        snapshot
    }

    #[test]
    fn version_one_snapshot_serializes_to_legacy_bytes() {
        let encoded = serde_json::to_string(&snapshot(UsageWindow::Session, 57.0))
            .expect("version-one snapshot should serialize");

        assert_eq!(
            encoded,
            concat!(
                r#"{"schema_version":1,"sensor_id":"local-sensor","#,
                r#""sensor_version":"1.2.3","host_scope":"codex","#,
                r#""account_scope_digest":"sha256:account","#,
                r#""quota_window":"session","remaining_percent":57.0,"#,
                r#""measured_at_unix_seconds":1000,"expires_at_unix_seconds":1030,"#,
                r#""resets_at_unix_seconds":4600,"source_confidence":"high"}"#
            )
        );
        assert!(!encoded.contains("quota_pool"));
    }

    fn assert_unknown(
        current: &[UsageSnapshot],
        previous: &[UsageSnapshot],
        expected: impl FnOnce(&UsageUnknownReason) -> bool,
    ) {
        let UsageDecision::Unknown(reason) = evaluate_usage(&policy(), current, previous, NOW)
        else {
            panic!("expected an unknown decision");
        };
        assert!(expected(&reason), "unexpected reason: {reason:?}");
    }

    #[test]
    fn threshold_is_inclusive_and_values_above_it_are_allowed() {
        for remaining in [9.99, 10.0] {
            let UsageDecision::Block(block) =
                evaluate_usage(&policy(), &pair(remaining, 57.0), &[], NOW)
            else {
                panic!("remaining {remaining} should block");
            };
            assert_eq!(block.remaining_percent.to_bits(), remaining.to_bits());
            assert_eq!(block.threshold_percent.to_bits(), 10.0_f64.to_bits());
        }

        for remaining in [10.01, 57.0] {
            assert!(
                matches!(
                    evaluate_usage(&policy(), &pair(remaining, 57.0), &[], NOW),
                    UsageDecision::Allow(_)
                ),
                "remaining {remaining} should allow"
            );
        }
    }

    #[test]
    fn policy_accepts_only_setup_supported_threshold_overrides() {
        for threshold in [0, 1, 57, 99] {
            let configured = policy()
                .with_stop_remaining_percent(threshold)
                .expect("supported threshold should be accepted");
            assert_eq!(
                configured.stop_threshold_percent().to_bits(),
                f64::from(threshold).to_bits()
            );
        }
        for threshold in [100, 255] {
            assert_eq!(
                policy().with_stop_remaining_percent(threshold),
                Err(UsagePolicyError::StopThresholdOutOfRange { value: threshold })
            );
        }
    }

    #[test]
    fn reset_detection_requires_a_matching_newer_window_and_any_increase() {
        let previous = scoped_snapshot("primary", UsageWindow::Session, 30.0);
        let mut current = previous.clone();
        current.remaining_percent = 30.1;
        current.measured_at_unix_seconds += 1;
        let reset = detect_usage_reset(
            std::slice::from_ref(&current),
            std::slice::from_ref(&previous),
        )
        .expect("any matching increase is a refill");
        assert_eq!(reset.previous_percent.to_bits(), 30.0_f64.to_bits());
        assert_eq!(reset.current_percent.to_bits(), 30.1_f64.to_bits());

        current.account_scope_digest = "sha256:other".to_owned();
        assert!(detect_usage_reset(&[current], &[previous]).is_none());
    }

    #[test]
    fn reset_detection_uses_only_an_unexpired_previous_observation() {
        let previous = scoped_snapshot("primary", UsageWindow::Session, 30.0);
        let mut current = previous.clone();
        current.remaining_percent = 60.0;
        current.measured_at_unix_seconds = previous.expires_at_unix_seconds - 1;
        current.expires_at_unix_seconds = previous.expires_at_unix_seconds + 60;
        assert!(detect_usage_reset(
            std::slice::from_ref(&current),
            std::slice::from_ref(&previous)
        )
        .is_some());
        current.measured_at_unix_seconds = previous.expires_at_unix_seconds;
        assert!(detect_usage_reset(&[current], &[previous]).is_none());
    }

    #[test]
    fn official_recovery_signal_replaces_percentage_inference() {
        let mut previous = scoped_snapshot("primary", UsageWindow::Session, 0.0);
        previous.recovery_signal = Some(RecoverySignal::Blocked);
        let mut current = previous.clone();
        current.measured_at_unix_seconds += 1;
        current.remaining_percent = 100.0;
        // Blocked -> allowed is the only recovery.
        current.recovery_signal = Some(RecoverySignal::Allowed);
        assert!(detect_usage_reset(
            std::slice::from_ref(&current),
            std::slice::from_ref(&previous)
        )
        .is_some());
        // Still blocked or unknown: no recovery, whatever the percentage says.
        for signal in [RecoverySignal::Blocked, RecoverySignal::Unknown] {
            current.recovery_signal = Some(signal);
            assert!(detect_usage_reset(
                std::slice::from_ref(&current),
                std::slice::from_ref(&previous)
            )
            .is_none());
        }
        // Allowed before and after: a percentage rise alone is not a recovery.
        previous.recovery_signal = Some(RecoverySignal::Allowed);
        previous.remaining_percent = 30.0;
        current.recovery_signal = Some(RecoverySignal::Allowed);
        assert!(detect_usage_reset(
            std::slice::from_ref(&current),
            std::slice::from_ref(&previous)
        )
        .is_none());
        // Unknown before: recovery cannot be inferred.
        previous.recovery_signal = Some(RecoverySignal::Unknown);
        assert!(detect_usage_reset(
            std::slice::from_ref(&current),
            std::slice::from_ref(&previous)
        )
        .is_none());
        // A stale baseline carries a stale signal and is ignored.
        previous.recovery_signal = Some(RecoverySignal::Blocked);
        current.measured_at_unix_seconds = previous.expires_at_unix_seconds;
        assert!(detect_usage_reset(&[current], &[previous]).is_none());
    }

    #[test]
    fn signal_round_trips_and_is_omitted_when_absent() {
        let mut snapshot = scoped_snapshot("primary", UsageWindow::Session, 30.0);
        let legacy = serde_json::to_value(&snapshot).expect("serialize");
        assert!(legacy.get("recovery_signal").is_none());
        snapshot.recovery_signal = Some(RecoverySignal::Blocked);
        let value = serde_json::to_value(&snapshot).expect("serialize");
        assert_eq!(value["recovery_signal"], "blocked");
        let parsed: UsageSnapshot = serde_json::from_value(legacy).expect("legacy parses");
        assert_eq!(parsed.recovery_signal, None);
    }

    #[test]
    fn session_takes_precedence_when_both_windows_exist() {
        assert!(matches!(
            evaluate_usage(&policy(), &pair(57.0, 9.99), &[], NOW),
            UsageDecision::Allow(_)
        ));
        let UsageDecision::Block(block) = evaluate_usage(&policy(), &pair(9.99, 57.0), &[], NOW)
        else {
            panic!("a low session window should block");
        };
        assert_eq!(block.window, UsageWindow::Session);
    }

    #[test]
    fn session_decision_ignores_duplicate_or_invalid_weekly_snapshots() {
        let duplicate_weekly = vec![
            snapshot(UsageWindow::Session, 57.0),
            snapshot(UsageWindow::Weekly, 9.99),
            snapshot(UsageWindow::Weekly, 57.0),
        ];
        assert!(matches!(
            evaluate_usage(&policy(), &duplicate_weekly, &[], NOW),
            UsageDecision::Allow(_)
        ));

        let mut invalid_weekly = snapshot(UsageWindow::Weekly, 57.0);
        invalid_weekly.schema_version = 2;
        let current = vec![snapshot(UsageWindow::Session, 10.0), invalid_weekly];
        let UsageDecision::Block(block) = evaluate_usage(&policy(), &current, &[], NOW) else {
            panic!("the valid session snapshot should determine the decision");
        };
        assert_eq!(block.window, UsageWindow::Session);
        assert_eq!(block.remaining_percent.to_bits(), 10.0_f64.to_bits());
    }

    #[test]
    fn missing_and_duplicate_windows_are_unknown() {
        let session = snapshot(UsageWindow::Session, 57.0);
        assert!(matches!(
            evaluate_usage(&policy(), std::slice::from_ref(&session), &[], NOW),
            UsageDecision::Allow(_)
        ));
        assert_unknown(&[], &[], |reason| {
            matches!(
                reason,
                UsageUnknownReason::MissingWindow {
                    window: UsageWindow::Weekly
                }
            )
        });

        assert_unknown(
            &[
                session.clone(),
                session,
                snapshot(UsageWindow::Weekly, 57.0),
            ],
            &[],
            |reason| {
                matches!(
                    reason,
                    UsageUnknownReason::DuplicateWindow {
                        window: UsageWindow::Session
                    }
                )
            },
        );
    }

    #[test]
    fn stale_and_future_measurements_are_unknown() {
        let mut stale = pair(57.0, 57.0);
        stale[0].expires_at_unix_seconds = NOW;
        assert_unknown(&stale, &[], |reason| {
            matches!(reason, UsageUnknownReason::StaleMeasurement { .. })
        });

        let mut at_skew = pair(57.0, 57.0);
        at_skew[0].measured_at_unix_seconds = NOW + 5;
        assert!(matches!(
            evaluate_usage(&policy(), &at_skew, &[], NOW),
            UsageDecision::Allow(_)
        ));

        let mut future = pair(57.0, 57.0);
        future[0].measured_at_unix_seconds = NOW + 6;
        assert_unknown(&future, &[], |reason| {
            matches!(reason, UsageUnknownReason::FutureMeasurement { .. })
        });
    }

    #[test]
    fn weekly_only_is_allowed_while_the_host_disables_the_session_limit() {
        assert!(matches!(
            evaluate_usage(&policy(), &[snapshot(UsageWindow::Weekly, 51.0)], &[], NOW),
            UsageDecision::Allow(_)
        ));
        assert!(matches!(
            evaluate_usage(&policy(), &[snapshot(UsageWindow::Weekly, 10.0)], &[], NOW),
            UsageDecision::Block(_)
        ));
    }

    #[test]
    fn every_quota_pool_must_pass_its_selected_window() {
        let current = [
            scoped_snapshot("antigravity-gemini", UsageWindow::Provider, 57.0),
            scoped_snapshot("antigravity-claude-gpt", UsageWindow::Provider, 9.99),
        ];
        let UsageDecision::Block(block) = evaluate_usage(&policy(), &current, &[], NOW) else {
            panic!("a limited provider pool must block automatic dispatch");
        };
        assert_eq!(block.window, UsageWindow::Provider);
        assert_eq!(block.remaining_percent.to_bits(), 9.99_f64.to_bits());

        let allowed = [
            scoped_snapshot("antigravity-gemini", UsageWindow::Provider, 57.0),
            scoped_snapshot("antigravity-claude-gpt", UsageWindow::Provider, 51.0),
        ];
        assert!(matches!(
            evaluate_usage(&policy(), &allowed, &[], NOW),
            UsageDecision::Allow(_)
        ));
    }

    #[test]
    fn provider_and_cadence_windows_cannot_coexist_in_one_pool() {
        let current = [
            scoped_snapshot("gemini", UsageWindow::Provider, 57.0),
            scoped_snapshot("gemini", UsageWindow::Weekly, 57.0),
        ];
        assert_unknown(&current, &[], |reason| {
            matches!(
                reason,
                UsageUnknownReason::ConflictingWindowKinds { quota_pool }
                    if quota_pool == "gemini"
            )
        });
    }

    #[test]
    fn session_precedence_and_duplicates_are_scoped_per_pool() {
        let current = [
            scoped_snapshot("gemini", UsageWindow::Session, 57.0),
            scoped_snapshot("gemini", UsageWindow::Weekly, 9.99),
            scoped_snapshot("claude-gpt", UsageWindow::Weekly, 57.0),
        ];
        assert!(matches!(
            evaluate_usage(&policy(), &current, &[], NOW),
            UsageDecision::Allow(_)
        ));

        let duplicates = [
            scoped_snapshot("gemini", UsageWindow::Weekly, 57.0),
            scoped_snapshot("gemini", UsageWindow::Weekly, 51.0),
            scoped_snapshot("claude-gpt", UsageWindow::Weekly, 57.0),
        ];
        assert_unknown(&duplicates, &[], |reason| {
            matches!(
                reason,
                UsageUnknownReason::DuplicateWindow {
                    window: UsageWindow::Weekly
                }
            )
        });
    }

    #[test]
    fn pool_history_is_matched_by_scope_and_missing_prior_pools_fail_closed() {
        let previous = [
            scoped_snapshot("gemini", UsageWindow::Weekly, 57.0),
            scoped_snapshot("claude-gpt", UsageWindow::Weekly, 57.0),
        ];
        let current = [
            scoped_snapshot("gemini", UsageWindow::Weekly, 56.0),
            scoped_snapshot("claude-gpt", UsageWindow::Weekly, 55.0),
        ];
        assert!(matches!(
            evaluate_usage(&policy(), &current, &previous, NOW),
            UsageDecision::Allow(_)
        ));

        assert_unknown(&current[..1], &previous, |reason| {
            matches!(reason, UsageUnknownReason::MissingWindow { .. })
        });

        let legacy = [snapshot(UsageWindow::Weekly, 57.0)];
        let pooled_default = [scoped_snapshot("default", UsageWindow::Weekly, 56.0)];
        assert!(matches!(
            evaluate_usage(&policy(), &pooled_default, &legacy, NOW),
            UsageDecision::Allow(_)
        ));
    }

    #[test]
    fn malformed_or_misversioned_quota_pool_is_unknown() {
        let mut invalid = snapshot(UsageWindow::Weekly, 57.0);
        invalid.schema_version = 2;
        invalid.quota_pool = Some("Gemini Pool".to_owned());
        assert_unknown(&[invalid], &[], |reason| {
            matches!(reason, UsageUnknownReason::InvalidQuotaPool { .. })
        });

        let mut v1_with_pool = snapshot(UsageWindow::Weekly, 57.0);
        v1_with_pool.quota_pool = Some("gemini".to_owned());
        assert_unknown(&[v1_with_pool], &[], |reason| {
            matches!(reason, UsageUnknownReason::InvalidQuotaPool { .. })
        });

        let mut v2_without_pool = snapshot(UsageWindow::Weekly, 57.0);
        v2_without_pool.schema_version = 2;
        assert_unknown(&[v2_without_pool], &[], |reason| {
            matches!(reason, UsageUnknownReason::InvalidQuotaPool { .. })
        });

        let v1_provider = snapshot(UsageWindow::Provider, 57.0);
        assert_unknown(&[v1_provider], &[], |reason| {
            matches!(
                reason,
                UsageUnknownReason::InvalidQuotaWindow {
                    schema_version: 1,
                    window: UsageWindow::Provider
                }
            )
        });
    }

    #[test]
    fn unsupported_schema_version_is_unknown() {
        let mut unsupported = pair(57.0, 57.0);
        unsupported[0].schema_version = 3;
        assert_unknown(&unsupported, &[], |reason| {
            matches!(
                reason,
                UsageUnknownReason::UnsupportedSchemaVersion { actual: 3 }
            )
        });
    }

    #[test]
    fn sensor_host_and_account_mismatches_are_typed_unknowns() {
        let mut sensor_id = pair(57.0, 57.0);
        sensor_id[0].sensor_id = "other".to_owned();
        assert_unknown(&sensor_id, &[], |reason| {
            matches!(reason, UsageUnknownReason::SensorIdMismatch { .. })
        });

        let mut sensor_version = pair(57.0, 57.0);
        sensor_version[0].sensor_version = "9.9.9".to_owned();
        assert_unknown(&sensor_version, &[], |reason| {
            matches!(reason, UsageUnknownReason::SensorVersionMismatch { .. })
        });

        let mut host = pair(57.0, 57.0);
        host[0].host_scope = "claude".to_owned();
        assert_unknown(&host, &[], |reason| {
            matches!(reason, UsageUnknownReason::HostScopeMismatch { .. })
        });

        let mut account = pair(57.0, 57.0);
        account[0].account_scope_digest = "sha256:other".to_owned();
        assert_unknown(&account, &[], |reason| {
            matches!(
                reason,
                UsageUnknownReason::AccountScopeDigestMismatch { .. }
            )
        });
    }

    #[test]
    fn untrusted_nonfinite_and_out_of_range_values_are_unknown() {
        let mut untrusted = pair(57.0, 57.0);
        untrusted[0].source_confidence = SourceConfidence::Medium;
        assert_unknown(&untrusted, &[], |reason| {
            matches!(reason, UsageUnknownReason::UntrustedSource { .. })
        });
        let mut low_confidence = pair(57.0, 57.0);
        low_confidence[0].source_confidence = SourceConfidence::Low;
        assert_unknown(&low_confidence, &[], |reason| {
            matches!(reason, UsageUnknownReason::UntrustedSource { .. })
        });

        for remaining in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let nonfinite = pair(remaining, 57.0);
            assert_unknown(&nonfinite, &[], |reason| {
                matches!(reason, UsageUnknownReason::NonFiniteRemaining { .. })
            });
        }

        for remaining in [-0.01, 100.01] {
            let out_of_range = pair(remaining, 57.0);
            assert_unknown(&out_of_range, &[], |reason| {
                matches!(reason, UsageUnknownReason::RemainingOutOfRange { .. })
            });
        }
    }

    #[test]
    fn measurement_reset_and_same_reset_increase_regressions_are_unknown() {
        let previous = pair(57.0, 57.0);

        let mut measurement = pair(56.0, 56.0);
        measurement[0].measured_at_unix_seconds = NOW - 1;
        assert_unknown(&measurement, &previous, |reason| {
            matches!(reason, UsageUnknownReason::MeasurementRegression { .. })
        });

        let mut reset = pair(56.0, 56.0);
        reset[0].resets_at_unix_seconds = NOW + 3_599;
        assert_unknown(&reset, &previous, |reason| {
            matches!(reason, UsageUnknownReason::ResetRegression { .. })
        });

        let increase = pair(58.0, 57.0);
        assert_unknown(&increase, &previous, |reason| {
            matches!(
                reason,
                UsageUnknownReason::SameResetRemainingIncrease { .. }
            )
        });
    }

    #[test]
    fn a_new_reset_allows_remaining_quota_to_increase() {
        let previous = pair(11.0, 11.0);
        let mut current = pair(57.0, 57.0);
        for snapshot in &mut current {
            snapshot.measured_at_unix_seconds = NOW + 1;
            snapshot.resets_at_unix_seconds = NOW + 7_200;
        }

        assert!(matches!(
            evaluate_usage(&policy(), &current, &previous, NOW),
            UsageDecision::Allow(_)
        ));
    }

    #[test]
    fn seventy_five_unknown_reset_time_keeps_the_window_and_needs_an_official_recovery() {
        // A provider window with no reset time: not stale, the floor still applies.
        let mut low = scoped_snapshot("unknown-cadence-primary", UsageWindow::Provider, 5.0);
        low.resets_at_unix_seconds = UNKNOWN_RESET_UNIX_SECONDS;
        assert!(!low.reset_time_known());
        assert!(matches!(
            evaluate_usage(&policy(), std::slice::from_ref(&low), &[], NOW),
            UsageDecision::Block(_)
        ));
        let mut high = low.clone();
        high.remaining_percent = 57.0;
        let UsageDecision::Allow(permit) =
            evaluate_usage(&policy(), std::slice::from_ref(&high), &[], NOW)
        else {
            panic!("an unknown reset time must not make the window stale");
        };
        assert_eq!(permit.expires_at_unix_seconds, NOW + 5);
        assert!(matches!(
            evaluate_zero_quota(&policy(), std::slice::from_ref(&high), NOW),
            UsageDecision::Allow(_)
        ));

        // Without an official signal a rise is neither a recovery nor accepted.
        let mut rise = high.clone();
        rise.measured_at_unix_seconds = NOW + 1;
        assert!(
            detect_usage_reset(std::slice::from_ref(&rise), std::slice::from_ref(&low)).is_none()
        );
        assert_unknown(
            std::slice::from_ref(&rise),
            std::slice::from_ref(&low),
            |reason| {
                matches!(
                    reason,
                    UsageUnknownReason::SameResetRemainingIncrease { .. }
                )
            },
        );
        // A known reset time is not compared with an unknown one; a fall stays accepted.
        let mut known = low.clone();
        known.resets_at_unix_seconds = NOW + 3_600;
        known.remaining_percent = 4.0;
        known.measured_at_unix_seconds = NOW + 1;
        assert!(matches!(
            evaluate_usage(
                &policy(),
                std::slice::from_ref(&known),
                std::slice::from_ref(&low),
                NOW
            ),
            UsageDecision::Block(_)
        ));

        // A signal that is not blocked -> allowed does not vouch for a rise.
        for (before, after) in [
            (Some(RecoverySignal::Allowed), None),
            (Some(RecoverySignal::Blocked), None),
            (Some(RecoverySignal::Allowed), Some(RecoverySignal::Allowed)),
            (Some(RecoverySignal::Blocked), Some(RecoverySignal::Blocked)),
            (None, Some(RecoverySignal::Allowed)),
            (Some(RecoverySignal::Unknown), Some(RecoverySignal::Allowed)),
        ] {
            let mut earlier = low.clone();
            earlier.remaining_percent = 20.0;
            earlier.recovery_signal = before;
            let mut later = rise.clone();
            later.remaining_percent = 80.0;
            later.recovery_signal = after;
            assert!(detect_usage_reset(
                std::slice::from_ref(&later),
                std::slice::from_ref(&earlier)
            )
            .is_none());
            assert_unknown(
                std::slice::from_ref(&later),
                std::slice::from_ref(&earlier),
                |reason| {
                    matches!(
                        reason,
                        UsageUnknownReason::SameResetRemainingIncrease { .. }
                    )
                },
            );
        }

        // The official signal decides: blocked -> allowed recovers and is accepted.
        low.recovery_signal = Some(RecoverySignal::Blocked);
        rise.recovery_signal = Some(RecoverySignal::Allowed);
        assert!(
            detect_usage_reset(std::slice::from_ref(&rise), std::slice::from_ref(&low)).is_some()
        );
        assert!(matches!(
            evaluate_usage(
                &policy(),
                std::slice::from_ref(&rise),
                std::slice::from_ref(&low),
                NOW
            ),
            UsageDecision::Allow(_)
        ));
    }

    #[test]
    fn permit_uses_the_earliest_expiry_and_can_only_be_consumed_once() {
        let mut current = vec![
            scoped_snapshot("gemini", UsageWindow::Weekly, 57.0),
            scoped_snapshot("claude-gpt", UsageWindow::Weekly, 57.0),
        ];
        current[1].expires_at_unix_seconds = NOW + 3;
        let UsageDecision::Allow(mut permit) = evaluate_usage(&policy(), &current, &[], NOW) else {
            panic!("valid measurements should permit dispatch");
        };

        assert_eq!(permit.expires_at_unix_seconds(), NOW + 3);
        assert_eq!(permit.consume(NOW + 2), Ok(()));
        assert_eq!(
            permit.consume(NOW + 2),
            Err(UsagePermitError::AlreadyConsumed)
        );
    }

    #[test]
    fn permit_is_capped_at_five_seconds_and_expires_at_the_deadline() {
        let current = pair(57.0, 57.0);
        let UsageDecision::Allow(mut permit) = evaluate_usage(&policy(), &current, &[], NOW) else {
            panic!("valid measurements should permit dispatch");
        };

        assert_eq!(permit.expires_at_unix_seconds(), NOW + 5);
        assert_eq!(
            permit.consume(NOW + 5),
            Err(UsagePermitError::Expired {
                expires_at_unix_seconds: NOW + 5,
                attempted_at_unix_seconds: NOW + 5,
            })
        );
    }
}

/// Remaining-percent change that counts as a sharp drop while delegated workers run.
pub const DELEGATION_DROP_PERCENT_POINTS: u8 = 20;
/// Window in which a sharp drop is measured.
pub const DELEGATION_DROP_WINDOW_SECONDS: u64 = 10 * 60;

/// Decision before preparing one more delegated worker (OV170-025).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "decision")]
pub enum DelegationDecision {
    /// Another worker may start; each running worker may use this many percent points.
    Allow { per_worker_percent: u8 },
    /// Remaining usage fell sharply inside the window; prepare no new worker.
    StopNewWorkers { dropped_percent_points: u8 },
    /// Remaining usage is at or below the stop threshold.
    AtThreshold,
}

/// Re-check usage while delegated workers run. `samples` are `(unix_seconds, remaining_percent)`
/// readings of one guarded window, oldest first; `stop_remaining_percent` is the user's guard.
/// The headroom above the threshold is split evenly across running workers plus the new one.
#[must_use]
pub fn evaluate_delegation(
    samples: &[(u64, u8)],
    stop_remaining_percent: u8,
    running_workers: u8,
) -> DelegationDecision {
    let Some(&(latest_time, latest)) = samples.last() else {
        return DelegationDecision::AtThreshold;
    };
    if latest <= stop_remaining_percent {
        return DelegationDecision::AtThreshold;
    }
    let peak = samples
        .iter()
        .filter(|(time, _)| latest_time.saturating_sub(*time) <= DELEGATION_DROP_WINDOW_SECONDS)
        .map(|(_, remaining)| *remaining)
        .max()
        .unwrap_or(latest);
    let dropped = peak.saturating_sub(latest);
    if dropped >= DELEGATION_DROP_PERCENT_POINTS {
        return DelegationDecision::StopNewWorkers {
            dropped_percent_points: dropped,
        };
    }
    let headroom = latest - stop_remaining_percent;
    DelegationDecision::Allow {
        per_worker_percent: headroom / running_workers.saturating_add(1),
    }
}

#[cfg(test)]
mod delegation_tests {
    use super::*;

    #[test]
    fn delegation_stops_new_workers_on_a_sharp_drop_and_splits_headroom() {
        // The 2026-11-21 incident: four parallel Codex workers took the 30-day limit from 94% to 0%.
        let incident = [(0, 94), (300, 80), (600, 66)];
        assert_eq!(
            evaluate_delegation(&incident, 20, 4),
            DelegationDecision::StopNewWorkers {
                dropped_percent_points: 28
            }
        );
        assert_eq!(
            evaluate_delegation(&[(0, 94), (3000, 70)], 20, 4),
            DelegationDecision::Allow {
                per_worker_percent: 10
            }
        );
        assert_eq!(
            evaluate_delegation(&[(0, 50)], 20, 0),
            DelegationDecision::Allow {
                per_worker_percent: 30
            }
        );
        assert_eq!(
            evaluate_delegation(&[(0, 21), (60, 20)], 20, 1),
            DelegationDecision::AtThreshold
        );
        assert_eq!(
            evaluate_delegation(&[], 20, 1),
            DelegationDecision::AtThreshold
        );
        // A slow decline across a longer time is not a sharp drop.
        assert!(matches!(
            evaluate_delegation(&[(0, 90), (1200, 75), (2400, 60)], 20, 2),
            DelegationDecision::Allow { .. }
        ));
    }
}
