//! When a session's status-line value was really measured (OV170-332).
//!
//! A host draws its status line again for reasons that have nothing to do with usage: a mode
//! change, a timer, an expired prompt cache. An idle session then hands over the value of its
//! last answer, possibly hours old, and the payload names no measuring time. This module keeps,
//! per session, the last value and the time it can have been measured at the latest known proof:
//! a changed value, or a grown API time. A value without new proof keeps its old time, so it
//! never passes for a newer measurement than another session's.
//!
//! `.hive/runtime/usage-readings/tools/<tool>-sessions.json` holds a digest of each session ID,
//! numbers and times only.
use super::reading::{self, LimitReading, ToolReading};
use crate::run::AdapterError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 64 * 1024;
/// A dropped session is seen again as a new one, whose value counts from its start at most.
const MAX_SESSIONS: usize = 64;
/// Seconds an unchanged value may be shown again before the time is written anew.
const SEEN_STEP: u64 = 30;

/// The running totals a payload carries, in milliseconds. A host without them gives `None`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SessionClock {
    /// Time spent waiting for API answers. It grows only when an answer arrives.
    pub(crate) api_ms: Option<u64>,
    /// Time the session has been running.
    pub(crate) running_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct Session {
    measured_at: u64,
    /// When the session last handed over these limits, to within [`SEEN_STEP`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seen_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_ms: Option<u64>,
    #[serde(default)]
    limits: BTreeMap<String, LimitReading>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct Sessions {
    schema_version: u32,
    #[serde(default)]
    sessions: BTreeMap<String, Session>,
}

/// `known` after `limits` arrived with `clock`. `contradicted`: another session's stored value
/// differs. The time is never later than the real measurement when the host sends its totals.
fn judge(
    known: Option<&Session>,
    clock: SessionClock,
    limits: &BTreeMap<String, LimitReading>,
    contradicted: bool,
    now_ms: u64,
) -> Session {
    let now = now_ms / 1000;
    let before = |ms: u64| now_ms.saturating_sub(ms) / 1000;
    let Some(known) = known else {
        // Nothing proves when this value was measured, only that the session was running.
        return Session {
            measured_at: clock.running_ms.map_or(now, before),
            seen_at: Some(now),
            api_ms: clock.api_ms,
            limits: limits.clone(),
        };
    };
    // A limit that is missing now was dropped by the host, not measured.
    let changed = limits
        .iter()
        .any(|(name, value)| known.limits.get(name) != Some(value));
    let answered = clock
        .api_ms
        .zip(known.api_ms)
        .and_then(|(new, old)| new.checked_sub(old))
        .filter(|grown| *grown > 0);
    let measured_at = match answered {
        // Limits arrive with the start of an answer and the API time grows at its end.
        // Parallel agents add up more API time than has passed, so for a changed value that
        // bound can lie before the old one. It arrived after the old value was last handed over.
        Some(grown) if changed => before(grown)
            .max(known.measured_at.saturating_add(1))
            .max(known.seen_at.unwrap_or(0)),
        Some(grown) => before(grown).max(known.measured_at),
        None if changed => now,
        // Without an API time an unchanged value may be new; it counts while nobody disagrees.
        None if clock.api_ms.is_none() && !contradicted => now,
        None => known.measured_at,
    };
    // An idle redraw is noted once per step only, so it does not write the file every time.
    let carries_limits = !limits.is_empty() || known.limits.is_empty();
    let seen_at = match known.seen_at {
        Some(seen) if !carries_limits || (!changed && now < seen.saturating_add(SEEN_STEP)) => {
            Some(seen.min(now))
        }
        None if !carries_limits => None,
        _ => Some(now),
    };
    let mut merged = known.limits.clone();
    merged.extend(limits.iter().map(|(name, value)| (name.clone(), *value)));
    Session {
        measured_at: measured_at.min(now),
        seen_at,
        api_ms: clock.api_ms.or(known.api_ms),
        limits: merged,
    }
}

/// Note what `session_id` handed over and return when it was measured. Call it for a payload
/// without limits too: that is how the first value of a new session is known to be new.
pub(crate) fn observed_at(
    user_root: &Path,
    tool: &str,
    session_id: &str,
    clock: SessionClock,
    limits: &BTreeMap<String, LimitReading>,
    now_ms: u64,
) -> u64 {
    let contradicted = reading::read(user_root, tool).is_some_and(|stored: ToolReading| {
        limits
            .iter()
            .any(|(name, value)| stored.limits.get(name).is_some_and(|other| other != value))
    });
    let fallback = || judge(None, clock, limits, contradicted, now_ms).measured_at;
    let Some(root) = reading::open_root(user_root) else {
        return fallback();
    };
    let path = PathBuf::from(format!(
        ".hive/runtime/usage-readings/tools/{tool}-sessions.json"
    ));
    let key = hive_core::sha256_digest(session_id.as_bytes());
    let mut measured_at = None;
    for _ in 0..3 {
        let Ok(snapshot) = root.snapshot_bounded(&path, MAX_BYTES) else {
            break;
        };
        let mut state = snapshot
            .bytes()
            .and_then(|bytes| serde_json::from_slice::<Sessions>(bytes).ok())
            .unwrap_or_default();
        let known = state.sessions.get(&key);
        let next = judge(known, clock, limits, contradicted, now_ms);
        measured_at = Some(next.measured_at);
        if known == Some(&next) {
            break;
        }
        state.schema_version = 1;
        state.sessions.insert(key.clone(), next);
        while state.sessions.len() > MAX_SESSIONS {
            let oldest = state
                .sessions
                .iter()
                .filter(|(name, _)| **name != key)
                .min_by_key(|(_, session)| session.measured_at)
                .map(|(name, _)| name.clone());
            let Some(oldest) = oldest else { break };
            state.sessions.remove(&oldest);
        }
        let Ok(mut bytes) = serde_json::to_vec(&state) else {
            break;
        };
        bytes.push(b'\n');
        // Another session wrote first: judge again from what it left.
        if !matches!(
            root.publish_runtime(&path, &snapshot, &bytes),
            Err(AdapterError::Conflict(_))
        ) {
            break;
        }
    }
    measured_at.unwrap_or_else(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_800_000_000;

    fn limits(remaining_percent: f64) -> BTreeMap<String, LimitReading> {
        let limit = LimitReading {
            remaining_percent,
            resets_at_unix_seconds: START + 400_000,
        };
        BTreeMap::from([("weekly".to_owned(), limit)])
    }

    /// OV170-335: eight parallel agents add eight seconds of API time per second, so the time an
    /// answer took says nothing. Every new value still counts as measured since the last one.
    #[test]
    fn a_changed_value_moves_its_time_on_under_parallel_agents() {
        let root = tempfile::tempdir().unwrap();
        let setup = root.path().join(reading::SETUP_PATH);
        std::fs::create_dir_all(setup.parent().unwrap()).unwrap();
        std::fs::write(setup, "").unwrap();
        let mut before = 0;
        for minute in 0..40_u32 {
            let now = START + u64::from(minute) * 60;
            let clock = SessionClock {
                api_ms: Some(u64::from(minute) * 60 * 8 * 1000),
                running_ms: Some(u64::from(minute) * 60 * 1000),
            };
            let value = limits(90.0 - f64::from(minute));
            let at = observed_at(root.path(), "claude", "s", clock, &value, now * 1000);
            assert!(at <= now, "never in the future");
            assert!(
                minute == 0 || at > before,
                "minute {minute}: {at} after {before}"
            );
            assert!(now - at <= 60, "minute {minute}: {} seconds old", now - at);
            before = at;
        }
    }

    #[test]
    fn an_idle_redraw_keeps_the_time_and_a_wrong_clock_never_passes_now() {
        let clock = |api_ms| SessionClock {
            api_ms: Some(api_ms),
            running_ms: Some(0),
        };
        let first = judge(None, clock(1_000), &limits(50.0), false, START * 1000);
        let idle = (START + 600) * 1000;
        let same = judge(Some(&first), clock(1_000), &limits(50.0), false, idle);
        assert_eq!(same.measured_at, first.measured_at);
        // The clock went back: the changed value counts as measured now, not later.
        let earlier = (START - 100) * 1000;
        let changed = judge(Some(&same), clock(2_000), &limits(40.0), false, earlier);
        assert_eq!(changed.measured_at, START - 100);
    }
}
