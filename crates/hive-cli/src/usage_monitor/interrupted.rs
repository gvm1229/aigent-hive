//! OV170-349: a monitor that an interrupted update left off comes back by itself.
//!
//! Replacing a monitor switches it off for a moment. A command that is killed in that moment
//! leaves files that look like a monitor somebody turned off, so what the user had chosen is
//! written down before the switch-off:
//!
//! - A replacement keeps `swap: open` in `upgrade.json` until the new monitor was started, with
//!   `stop`, the last recorded switch-off by anybody else.
//! - A setup or update writes `bring_back` into `disable.json` when it stops a monitor that it
//!   has to start again.
//!
//! Turning the monitor off always writes a new `disable.json`. It then differs from `stop` and
//! carries no `bring_back`, so a monitor the user turned off is never started here.
use super::{
    error, load, now, transition, upgrade, write, AdapterError, Configuration, PinnedTarget, CONFIG,
};
use serde_json::{json, Value};
use std::path::Path;

/// The replacement has not touched the running monitor.
pub(super) const WAITING: &str = "waiting";
/// The monitor may be off, unregistered or not started.
pub(super) const OPEN: &str = "open";
/// The new monitor was started.
pub(super) const DONE: &str = "done";

/// Names the last switch-off in `disable.json`; null without one.
pub(super) fn last_stop(root: &PinnedTarget) -> Result<Value, AdapterError> {
    Ok(
        load::<Value>(root, transition::JOURNAL)?.map_or(Value::Null, |stop| {
            json!([stop["selection_id"], stop["started_at"]])
        }),
    )
}

/// Every ordinary command looks here, so a record that was never written costs no retries.
fn record(root: &PinnedTarget, path: &str) -> Result<Option<Value>, AdapterError> {
    if !root.requested_path().join(path).is_file() {
        return Ok(None);
    }
    load(root, path)
}

fn stopped_since(root: &PinnedTarget, record: &Value) -> Result<bool, AdapterError> {
    if let Some(stop) = record.get("stop") {
        return Ok(*stop != last_stop(root)?);
    }
    // An older Hive wrote no `stop`. In doubt, the switch-off is the user's.
    let Some(stop) = load::<Value>(root, transition::JOURNAL)? else {
        return Ok(false);
    };
    Ok(
        match (stop["started_at"].as_u64(), record["started_at"].as_u64()) {
            (Some(stop), Some(replacement)) => stop >= replacement,
            _ => true,
        },
    )
}

fn switched_on(config: &Configuration) -> Configuration {
    Configuration {
        enabled: true,
        ..config.clone()
    }
}

/// The saved configuration of a replacement that ended before the new monitor was started, and
/// that nobody changed or turned off afterwards. A running replacement looks the same, so only
/// the holder of `control.lock` may act on it.
pub(super) fn open_swap(root: &PinnedTarget) -> Result<Option<Configuration>, AdapterError> {
    let Some(record) = record(root, upgrade::JOURNAL)? else {
        return Ok(None);
    };
    // An older Hive wrote no `swap`; its first phase stays on disk only when it was killed.
    let open = record["swap"]
        .as_str()
        .map_or(record["phase"] == "preparing", |swap| swap == OPEN);
    if !open || record["to"]["enabled"] != true || stopped_since(root, &record)? {
        return Ok(None);
    }
    let Some(saved) = load::<Configuration>(root, CONFIG)? else {
        return Ok(None);
    };
    // Off, but switched off by the setup that replaces it: its own stop record decides.
    if !saved.enabled && !record["setup_operation"].is_null() {
        return Ok(None);
    }
    let known = ["from", "to"].iter().any(|side| {
        serde_json::from_value::<Configuration>(record[side].clone())
            .is_ok_and(|config| switched_on(&config) == switched_on(&saved))
    });
    Ok(known.then_some(saved))
}

/// A setup stopped a wanted monitor and did not start it again. A running setup looks the same,
/// so only the holder of the setup lock may act on it.
fn left_by_setup(root: &PinnedTarget) -> Result<bool, AdapterError> {
    let Some(stop) = record(root, transition::JOURNAL)? else {
        return Ok(false);
    };
    Ok(
        (stop["bring_back"] == true || transition::left_off_by_failed_setup(root)?)
            && transition::setup_pause(root)?.is_some(),
    )
}

/// Whether an update seems to have left the monitor off. Reads only.
pub(super) fn find(root: &PinnedTarget) -> Result<bool, AdapterError> {
    Ok((open_swap(root)?.is_some() || left_by_setup(root)?)
        && !upgrade::policy_disables_monitor(root)?)
}

/// Whether the last try to start it again failed so recently that commands wait.
pub(super) fn waits(root: &PinnedTarget, at: u64) -> Result<bool, AdapterError> {
    let failed = if open_swap(root)?.is_some() {
        load::<Value>(root, upgrade::JOURNAL)?.map(|record| record["failed_at"].clone())
    } else {
        load::<Value>(root, transition::JOURNAL)?.map(|stop| stop["restore"]["at"].clone())
    };
    Ok(failed
        .and_then(|failed| failed.as_u64())
        .is_some_and(|failed| at.saturating_sub(failed) < upgrade::REFRESH_RETRY_SECONDS))
}

/// Saves the monitor as on again, with an open replacement that the caller, or after another
/// interruption the next command, finishes. It starts nothing. The caller holds `control.lock`;
/// `setup_is_over` means that it also holds the setup lock.
pub(super) fn restore_choice(
    root: &PinnedTarget,
    setup_is_over: bool,
) -> Result<bool, AdapterError> {
    if upgrade::policy_disables_monitor(root)? {
        return Ok(false);
    }
    if let Some(saved) = open_swap(root)? {
        if !saved.enabled {
            write(root, CONFIG, &switched_on(&saved))?;
        }
        return Ok(true);
    }
    if !setup_is_over || !left_by_setup(root)? {
        return Ok(false);
    }
    let saved: Configuration =
        load(root, CONFIG)?.ok_or_else(|| error("monitor configuration missing"))?;
    let wanted = switched_on(&saved);
    // The record first: from here on an interruption leaves an open replacement.
    open_record(root, &wanted)?;
    write(root, CONFIG, &wanted)?;
    Ok(true)
}

/// Writes down that `wanted` has to run, before the monitor's files or task change.
pub(super) fn open_record(root: &PinnedTarget, wanted: &Configuration) -> Result<(), AdapterError> {
    write(
        root,
        upgrade::JOURNAL,
        &json!({"schema_version":1,"from":wanted,"to":wanted,"setup_operation":null,
            "phase":"preparing","swap":OPEN,"stop":last_stop(root)?,"started_at":now(),
            "error":null,"completed_at":null}),
    )
}

/// Closes the record of [`open_record`] after the monitor was started.
pub(super) fn close_record(root: &PinnedTarget) -> Result<(), AdapterError> {
    if let Some(mut record) = load::<Value>(root, upgrade::JOURNAL)? {
        record["swap"] = json!(DONE);
        record["phase"] = json!("complete");
        record["completed_at"] = json!(now());
        write(root, upgrade::JOURNAL, &record)?;
    }
    Ok(())
}

/// Keeps commands from trying again at once. Best effort: without it they only try sooner.
pub(super) fn note_failure(root: &PinnedTarget, at: u64) {
    let Ok(_control) = super::lock(root, "control.lock") else {
        return;
    };
    if let (Ok(Some(_)), Ok(Some(mut record))) =
        (open_swap(root), load::<Value>(root, upgrade::JOURNAL))
    {
        record["failed_at"] = json!(at);
        let _ = write(root, upgrade::JOURNAL, &record);
    }
}

/// At a session start: whether an update left the monitor off. Its restart then goes on in the
/// background, so the user hears nothing and the session does not wait.
pub(super) fn restart_at_session_start(user_root: &Path) -> bool {
    if !user_root.join(CONFIG).is_file() {
        return false;
    }
    let Ok(root) = PinnedTarget::open_usage(user_root) else {
        return false;
    };
    if !find(&root).unwrap_or(false) {
        return false;
    }
    if !waits(&root, now()).unwrap_or(true) {
        crate::upgrade::first_run::refresh_monitor_in_background(user_root);
    }
    true
}

#[cfg(test)]
#[path = "interrupted_tests.rs"]
mod tests;
