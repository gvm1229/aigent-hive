//! Codex: one official app-server usage reading (`account/rateLimits/read`). It interrupts nothing.
use super::load_config;
use super::reading;
use crate::user_setup::SelectedHost;
use serde_json::{json, Value};
use std::path::Path;

/// `hive usage monitor status --refresh`: read Codex usage once through the official app-server
/// sensor and store it.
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
