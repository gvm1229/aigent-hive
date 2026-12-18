//! Codex: official app-server usage and `turn/interrupt` for turns Hive started (OV170-053 fix 3).
//!
//! Usage comes from the app-server `account/rateLimits/read` answer. Auto-stop sends
//! `turn/interrupt` only for turns Hive itself started on an app-server connection it owns and
//! recorded as [`HiveTurn`]s; it never touches turns another client started. Codex Desktop work
//! is a separate, opt-in path over `codex-ipc` owned by the usage monitor.
use super::reading::{self, ToolReading};
use super::{effective_limits, evaluate, floor_stop_enabled, load_config, Verdict};
use crate::user_setup::SelectedHost;
use serde_json::{json, Value};
use std::path::Path;

// Hive 0.17.0 starts no app-server turns of its own yet, so only tests call the turn guard;
// the contract is ready for the first Hive turn runner and is reported as such in status.

/// One turn that Hive started through its own app-server connection.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct HiveTurn {
    pub(crate) thread_id: String,
    pub(crate) turn_id: String,
}

/// The two official app-server calls the guard uses. A Hive turn runner implements this on the
/// connection that started its turns; tests use a fake.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) trait CodexAppServer {
    /// `account/rateLimits/read` as a tool reading.
    fn read_rate_limits(&mut self, now: u64) -> Result<ToolReading, String>;
    /// Send one `turn/interrupt` request built by [`interrupt_request`].
    fn send(&mut self, request: &Value) -> Result<(), String>;
}

/// The exact app-server request for one Hive-started turn.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn interrupt_request(id: u64, turn: &HiveTurn) -> Value {
    json!({
        "method": "turn/interrupt",
        "id": id,
        "params": {"threadId": turn.thread_id, "turnId": turn.turn_id},
    })
}

/// What one guard check of Hive-started turns did.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct InterruptOutcome {
    pub(crate) verdict: Verdict,
    /// Turns that got a `turn/interrupt` request.
    pub(crate) interrupted: Vec<HiveTurn>,
    /// Turns whose request failed, with the bounded error.
    pub(crate) failed: Vec<(HiveTurn, String)>,
}

/// Read Codex usage on the Hive-owned connection and interrupt only `hive_turns` when a floor is
/// reached. Usage unknown interrupts nothing. The reading is stored and may send the notice.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn guard_hive_turns(
    server: &mut impl CodexAppServer,
    user_root: &Path,
    hive_turns: &[HiveTurn],
    now: u64,
) -> InterruptOutcome {
    let Some(config) = load_config(user_root) else {
        return InterruptOutcome {
            verdict: Verdict::Unknown("no-setup"),
            interrupted: Vec::new(),
            failed: Vec::new(),
        };
    };
    let limits = effective_limits(&config.usage_guard, SelectedHost::Codex);
    let stored = server.read_rate_limits(now).ok();
    if let Some(stored) = stored.as_ref() {
        super::record_reading_and_notify(user_root, stored);
    }
    let verdict = evaluate(&limits, stored.as_ref(), now);
    let mut outcome = InterruptOutcome {
        verdict: verdict.clone(),
        interrupted: Vec::new(),
        failed: Vec::new(),
    };
    if !matches!(verdict, Verdict::Below(_))
        || !config.selected_hosts.contains(&SelectedHost::Codex)
        || !floor_stop_enabled(&config.usage_guard, SelectedHost::Codex)
    {
        return outcome;
    }
    for (index, turn) in hive_turns.iter().enumerate() {
        let request = interrupt_request(u64::try_from(index).unwrap_or(0) + 100, turn);
        match server.send(&request) {
            Ok(()) => outcome.interrupted.push(turn.clone()),
            Err(error) => outcome
                .failed
                .push((turn.clone(), error.chars().take(200).collect())),
        }
    }
    outcome
}

/// `hive usage-guard status --refresh`: read Codex usage once through the official app-server
/// sensor and store it. Never interrupts anything.
pub(crate) fn refresh_official(user_root: &Path, now: u64) -> Value {
    let Some(config) = load_config(user_root) else {
        return json!({"refreshed": false, "reason": "no-setup"});
    };
    if !config.selected_hosts.contains(&SelectedHost::Codex) {
        return json!({"refreshed": false, "reason": "codex-not-selected"});
    }
    let snapshot = crate::usage::read_codex_native_with_account_recovery(
        &crate::usage::SystemCommandRunner,
        None,
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(now),
    );
    match snapshot {
        Ok(snapshot) => match reading::from_normalized("codex", "codex-app-server", &snapshot) {
            Some(stored) => {
                super::record_reading_and_notify(user_root, &stored);
                json!({"refreshed": true, "source": "codex-app-server"})
            }
            None => json!({"refreshed": false, "reason": "no-limits"}),
        },
        Err(error) => json!({"refreshed": false, "reason": error.to_string()}),
    }
}
