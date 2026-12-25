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
        Some(grown) => before(grown).max(known.measured_at),
        None if changed => now,
        // Without an API time an unchanged value may be new; it counts while nobody disagrees.
        None if clock.api_ms.is_none() && !contradicted => now,
        None => known.measured_at,
    };
    let mut merged = known.limits.clone();
    merged.extend(limits.iter().map(|(name, value)| (name.clone(), *value)));
    Session {
        measured_at: measured_at.min(now),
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
