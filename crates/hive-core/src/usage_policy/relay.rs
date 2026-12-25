//! Agent-relayed usage measurements (OV170-175, decision 35).
//!
//! Hive cannot read some host usage values itself; an agent calls the host tool and passes the
//! raw answer on. Hive cannot prove that value genuine, so a relayed measurement may only make
//! decisions more cautious: it never outranks a local measurement, it cannot hide a sharp
//! increase in remaining quota before a reset, and `relayed_max_slots` may cap its automatic slots
//! lower than a local measurement does.

use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// A relayed measurement is valid for this long after Hive received it.
pub const RELAY_MAX_AGE_SECONDS: u64 = 120;
/// How far a stored measurement time may be ahead of the clock that reads it (OV170-329). Both come
/// from one computer, so only a small clock correction explains a difference; a later time came
/// from a wrong clock, is not used and holds back no newer value.
pub const MAX_FUTURE_SKEW_SECONDS: u64 = 5;
/// Remaining percent that rises by at least this inside one limit period was refilled by the
/// provider (a reset ticket); rounding explains less (OV170-332).
pub const REFILL_PERCENT_POINTS: f64 = 10.0;
/// A relay whose used percent falls by more than this before the window resets is rejected.
pub const RELAY_MAX_DROP_PERCENT_POINTS: f64 = 2.0;
/// Default ceiling of automatic slots when the only measurement is relayed.
pub const DEFAULT_RELAYED_MAX_SLOTS: u8 = 3;
/// Allowed values of the `relayed_max_slots` setting.
pub const RELAYED_MAX_SLOTS_RANGE: RangeInclusive<u8> = 1..=3;
/// Ceiling of automatic slots when a local measurement is present.
pub const LOCAL_MAX_SLOTS: u8 = 3;

/// How far Hive trusts a measurement. A local sensor outranks a relayed value.
#[derive(Debug, Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MeasurementTrust {
    /// An agent passed on a host tool answer that Hive cannot verify.
    AgentRelayed,
    /// Hive read the value from a local host channel (status line, native client).
    Local,
}

impl MeasurementTrust {
    /// Stable wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentRelayed => "agent-relayed",
            Self::Local => "local",
        }
    }
}

/// Used percent of one relayed window, as compared between two relays of one session.
#[derive(Debug, Clone, PartialEq)]
pub struct RelayedWindowUse {
    /// Stable window key, such as `session`, `weekly` or `model-weekly:<model>`.
    pub key: String,
    /// Used percent in `0..=100`.
    pub used_percent: f64,
    /// Reset time; `None` while the window has not started.
    pub resets_at_unix_seconds: Option<u64>,
}

/// A relay that lowered used percent before the window reset.
#[derive(Debug, Clone, PartialEq)]
pub struct RelayRegression {
    /// Window key whose usage fell.
    pub window: String,
    /// Used percent of the previous accepted relay.
    pub previous_used_percent: f64,
    /// Used percent of the rejected relay.
    pub current_used_percent: f64,
}

/// Reject a relay whose used percent fell by more than
/// [`RELAY_MAX_DROP_PERCENT_POINTS`] on a window that has not reset since the previous relay.
/// An increase, including exhaustion, always passes. So does a fall of
/// [`REFILL_PERCENT_POINTS`] or more: that is a refill, which keeps the reset time (OV170-329).
///
/// # Errors
///
/// Returns the first window whose usage fell too far.
pub fn check_relay_regression(
    previous: &[RelayedWindowUse],
    current: &[RelayedWindowUse],
    now_unix_seconds: u64,
) -> Result<(), RelayRegression> {
    for window in current {
        let Some(before) = previous.iter().find(|before| before.key == window.key) else {
            continue;
        };
        let Some(reset) = before.resets_at_unix_seconds else {
            continue;
        };
        if reset <= now_unix_seconds {
            continue;
        }
        let fall = before.used_percent - window.used_percent;
        if fall > RELAY_MAX_DROP_PERCENT_POINTS && fall < REFILL_PERCENT_POINTS {
            return Err(RelayRegression {
                window: window.key.clone(),
                previous_used_percent: before.used_percent,
                current_used_percent: window.used_percent,
            });
        }
    }
    Ok(())
}

/// Whether a relay received at `received_at` may still be used at `now`.
#[must_use]
pub const fn relay_is_fresh(received_at_unix_seconds: u64, now_unix_seconds: u64) -> bool {
    received_at_unix_seconds <= now_unix_seconds + MAX_FUTURE_SKEW_SECONDS
        && now_unix_seconds <= received_at_unix_seconds + RELAY_MAX_AGE_SECONDS
}

/// Validate a stored `relayed_max_slots` setting.
///
/// # Errors
///
/// Returns the rejected value when it is outside [`RELAYED_MAX_SLOTS_RANGE`].
pub fn validate_relayed_max_slots(value: u8) -> Result<u8, u8> {
    if RELAYED_MAX_SLOTS_RANGE.contains(&value) {
        Ok(value)
    } else {
        Err(value)
    }
}

/// Automatic slots one decision may grant for a measurement of `trust`.
/// A relayed measurement never grants more than `relayed_max_slots` (clamped to 1–3).
#[must_use]
pub fn cap_slots(allowed: u8, trust: MeasurementTrust, relayed_max_slots: u8) -> u8 {
    let ceiling = match trust {
        MeasurementTrust::Local => LOCAL_MAX_SLOTS,
        MeasurementTrust::AgentRelayed => relayed_max_slots.clamp(
            *RELAYED_MAX_SLOTS_RANGE.start(),
            *RELAYED_MAX_SLOTS_RANGE.end(),
        ),
    };
    allowed.min(ceiling)
}

/// Remaining percent of one window after combining a local and a relayed reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombinedRemaining {
    /// The more cautious (lower) remaining percent.
    pub remaining_percent: f64,
    /// Trust of the combined value: local whenever a local reading exists.
    pub trust: MeasurementTrust,
    /// True when the relayed value was lower than the local value and was applied.
    pub relayed_lowered: bool,
}

/// Combine readings of one window. The local reading leads; a lower relayed value still
/// applies, so the result can only become more cautious.
#[must_use]
pub fn combine_remaining(local: Option<f64>, relayed: Option<f64>) -> Option<CombinedRemaining> {
    match (local, relayed) {
        (Some(local), Some(relayed)) => Some(CombinedRemaining {
            remaining_percent: local.min(relayed),
            trust: MeasurementTrust::Local,
            relayed_lowered: relayed < local,
        }),
        (Some(local), None) => Some(CombinedRemaining {
            remaining_percent: local,
            trust: MeasurementTrust::Local,
            relayed_lowered: false,
        }),
        (None, Some(relayed)) => Some(CombinedRemaining {
            remaining_percent: relayed,
            trust: MeasurementTrust::AgentRelayed,
            relayed_lowered: false,
        }),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(key: &str, used_percent: f64, reset: Option<u64>) -> RelayedWindowUse {
        RelayedWindowUse {
            key: key.to_owned(),
            used_percent,
            resets_at_unix_seconds: reset,
        }
    }

    #[test]
    fn sixty_nine_a_drop_before_reset_is_rejected_and_exhaustion_passes() {
        let previous = [used("session", 40.0, Some(2_000))];
        assert_eq!(
            check_relay_regression(&previous, &[used("session", 31.0, Some(2_000))], 1_000),
            Err(RelayRegression {
                window: "session".to_owned(),
                previous_used_percent: 40.0,
                current_used_percent: 31.0,
            })
        );
        // Ten points or more is a refill with the same reset time.
        for refilled in [30.0, 0.0] {
            let current = [used("session", refilled, Some(2_000))];
            assert!(check_relay_regression(&previous, &current, 1_000).is_ok());
        }
        // Exactly 2 points is tolerated; exhaustion is always accepted.
        assert!(
            check_relay_regression(&previous, &[used("session", 38.0, Some(2_000))], 1_000).is_ok()
        );
        assert!(
            check_relay_regression(&previous, &[used("session", 100.0, Some(2_000))], 1_000)
                .is_ok()
        );
        // After the reset time the drop is a refill, not a regression.
        assert!(check_relay_regression(&previous, &[used("session", 0.0, None)], 2_000).is_ok());
        // A window that had not started cannot regress.
        assert!(check_relay_regression(
            &[used("session", 0.0, None)],
            &[used("session", 0.0, None)],
            1_000
        )
        .is_ok());
    }

    #[test]
    fn seventy_relayed_measurements_cap_slots_and_local_does_not() {
        assert_eq!(cap_slots(3, MeasurementTrust::AgentRelayed, 2), 2);
        assert_eq!(cap_slots(3, MeasurementTrust::AgentRelayed, 1), 1);
        assert_eq!(cap_slots(3, MeasurementTrust::AgentRelayed, 3), 3);
        assert_eq!(cap_slots(5, MeasurementTrust::AgentRelayed, 9), 3);
        assert_eq!(cap_slots(3, MeasurementTrust::AgentRelayed, 0), 1);
        assert_eq!(cap_slots(3, MeasurementTrust::Local, 2), 3);
        assert_eq!(cap_slots(1, MeasurementTrust::AgentRelayed, 2), 1);
        assert_eq!(validate_relayed_max_slots(2), Ok(2));
        assert_eq!(validate_relayed_max_slots(3), Ok(3));
        assert_eq!(validate_relayed_max_slots(4), Err(4));
        assert_eq!(validate_relayed_max_slots(0), Err(0));
    }

    #[test]
    fn seventy_one_freshness_is_one_hundred_twenty_seconds() {
        assert!(relay_is_fresh(1_000, 1_120));
        assert!(!relay_is_fresh(1_000, 1_121));
        assert!(relay_is_fresh(1_005, 1_000));
        assert!(!relay_is_fresh(1_006, 1_000));
    }

    #[test]
    fn seventy_two_local_leads_and_the_cautious_value_applies() {
        let combined = combine_remaining(Some(60.0), Some(40.0)).expect("both readings");
        assert_eq!(combined.trust, MeasurementTrust::Local);
        assert!((combined.remaining_percent - 40.0).abs() < f64::EPSILON);
        assert!(combined.relayed_lowered);
        let combined = combine_remaining(Some(40.0), Some(90.0)).expect("both readings");
        assert!((combined.remaining_percent - 40.0).abs() < f64::EPSILON);
        assert!(!combined.relayed_lowered);
        assert_eq!(
            combine_remaining(None, Some(70.0)).map(|value| value.trust),
            Some(MeasurementTrust::AgentRelayed)
        );
        assert_eq!(combine_remaining(None, None), None);
        assert!(MeasurementTrust::AgentRelayed < MeasurementTrust::Local);
    }
}
