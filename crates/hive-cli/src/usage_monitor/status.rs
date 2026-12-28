//! A bounded, read-only setup view separates saved intent from verified runtime facts.
use super::state::MonitorState;
use super::{
    existing_lock, load, monitor_status, transition, AdapterError, Configuration, PinnedTarget,
    BASE, CONFIG, STATE,
};
use hive_core::sha256_digest;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The monitor that runs below `user_root`, when its records prove that it is of this Hive's
/// version: the saved program is the file the monitor registered, its digest still matches, the
/// monitor's lock is held and the process that took it recorded this version (OV170-452).
/// Anything missing, damaged or different proves nothing. Nothing is written.
pub(crate) fn own_monitor(user_root: &Path) -> Option<hive_wiki::OwnMonitor> {
    let root = PinnedTarget::open_usage(user_root).ok()?;
    let config: Configuration = load(&root, CONFIG).ok()??;
    let state: MonitorState = load(&root, STATE).ok()??;
    let version = env!("HIVE_PACKAGE_VERSION");
    if config.schema_version != 1
        || config.version != version
        || state.runtime_version.as_deref() != Some(version)
    {
        return None;
    }
    let pid = state.controller_pid?;
    // A free lock means that no monitor runs, and the recorded number may be another program's.
    if !matches!(
        existing_lock(&root, "controller.lock"),
        Err(AdapterError::Conflict(_))
    ) {
        return None;
    }
    let program = format!(
        "hive-{}-{}.exe",
        env!("CARGO_PKG_VERSION"),
        config.executable_digest.get(7..23)?
    );
    let saved: PathBuf = root
        .requested_path()
        .join(BASE)
        .join("bin")
        .join(&program)
        .components()
        .collect();
    if config.executable.file_name()?.to_str()? != program
        || sha256_digest(&std::fs::read(saved).ok()?) != config.executable_digest
    {
        return None;
    }
    Some(hive_wiki::OwnMonitor { pid, program })
}

pub(crate) fn setup_status(user_root: &Path) -> Value {
    inspect(user_root).unwrap_or_else(|error| {
        json!({
            "configuration":"unverified","saved_enabled":null,"controller_state":"unverified",
            "monitoring_verified":false,"error":error.message(),"sensor_queries":0
        })
    })
}

fn inspect(user_root: &Path) -> Result<Value, AdapterError> {
    let root = PinnedTarget::open_usage(user_root)?;
    let status = monitor_status(&root)?;
    let stopped =
        status["verified_saved_selection"] == false && transition::verify_stopped(&root).is_ok();
    root.verify_current()?;
    Ok(summarize(&status, stopped))
}

fn summarize(status: &Value, stopped: bool) -> Value {
    let verified = status["saved_selection_verified"] == true;
    let absent = status["configuration"].is_null() && verified;
    let running = verified && status["controller_alive"] == true;
    let state = if running {
        "running"
    } else if stopped {
        "stopped"
    } else if absent {
        "not-configured"
    } else {
        "unverified"
    };
    json!({
        "configuration":if absent {"absent"} else if verified {"verified"} else {"unverified"},
        "usage_windows":status["usage_windows"],
        "saved_enabled":status["verified_saved_selection"],"controller_state":state,
        "stop_verified":stopped,"monitoring_verified":status["monitoring_verified"],
        "configured_version":status["configured_monitor_version"],"running_version":status["running_monitor_version"],
        "heartbeat_fresh":status["controller_heartbeat_fresh"],
        "observation":{"count":status["state"]["observation_count"],"last_success":status["state"]["last_success"],
            "health":if state=="unverified" {json!("unverified")} else {status["sensor_health"].clone()}},
        "supported_on_this_os":status["supported_on_this_os"],
        "sensor_queries":0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn setup_status_keeps_absent_disabled_and_verified_stopped_distinct_without_writes() {
        let temp = crate::test_tempdir();
        let root = PinnedTarget::open_usage(temp.path()).unwrap();
        assert_eq!(
            setup_status(temp.path())["controller_state"],
            "not-configured"
        );
        assert!(!temp.path().join(".hive").exists());
        let mut configuration = super::super::configuration(temp.path()).unwrap();
        configuration.enabled = false;
        super::super::write(&root, super::super::CONFIG, &configuration).unwrap();
        let before = std::fs::read(temp.path().join(super::super::CONFIG)).unwrap();
        let unknown = setup_status(temp.path());
        assert_eq!(unknown["saved_enabled"], false);
        assert_eq!(unknown["controller_state"], "unverified");
        assert!(!temp
            .path()
            .join(super::super::BASE)
            .join("control.lock")
            .exists());
        super::super::transition::disable(
            &root,
            |_, _| Ok(json!({"removed":true})),
            Duration::ZERO,
        )
        .unwrap();
        let receipt = std::fs::read(temp.path().join(super::super::transition::JOURNAL)).unwrap();
        let stopped = setup_status(temp.path());
        assert_eq!(stopped["controller_state"], "stopped");
        assert_eq!(stopped["stop_verified"], true);
        assert_eq!(stopped["sensor_queries"], 0);
        assert_eq!(
            std::fs::read(temp.path().join(super::super::CONFIG)).unwrap(),
            before
        );
        assert_eq!(
            std::fs::read(temp.path().join(super::super::transition::JOURNAL)).unwrap(),
            receipt
        );
        let lease = super::super::existing_lock(&root, "controller.lock").unwrap();
        assert_eq!(setup_status(temp.path())["controller_state"], "unverified");
        drop(lease);
        std::fs::write(temp.path().join(super::super::CONFIG), b"broken").unwrap();
        let damaged = setup_status(temp.path());
        assert_eq!(damaged["configuration"], "unverified");
        assert!(damaged["saved_enabled"].is_null());
        assert_eq!(
            std::fs::read(temp.path().join(super::super::CONFIG)).unwrap(),
            b"broken"
        );
    }

    #[test]
    fn running_controller_does_not_imply_verified_observation() {
        let data = summarize(
            &json!({"configuration":{},"saved_selection_verified":true,
            "verified_saved_selection":true,"controller_alive":true,"monitoring_verified":false,
            "state":{"observation_count":0}}),
            false,
        );
        assert_eq!(data["controller_state"], "running");
        assert_eq!(data["monitoring_verified"], false);
        assert_eq!(data["observation"]["count"], 0);
    }
}
