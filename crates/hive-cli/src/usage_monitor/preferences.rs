//! Whether the saved policy keeps the monitor on, read again only when the file changes.
use super::{error, AdapterError, PinnedTarget};
use hive_core::sha256_digest;
use std::path::Path;

/// The settings the background measurement needs, by their key in the setup answers.
pub(super) const MONITOR: &str = "usage_monitor.monitor_enabled";
pub(super) const BACKGROUND: &str = "usage_monitor.midway.enabled";

pub(super) fn enabled(root: &PinnedTarget) -> Result<bool, AdapterError> {
    Ok(switched_off(root)?.is_empty())
}

/// The needed settings that are off. `enable` refuses while there is one, and the preview
/// names them (OV170-382).
pub(super) fn switched_off(root: &PinnedTarget) -> Result<Vec<&'static str>, AdapterError> {
    type Cached = Option<(String, Vec<&'static str>)>;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Cached>> = std::sync::OnceLock::new();
    let bytes = root.read_required(
        Path::new(".hive/config/user-setup.yml"),
        usize::try_from(crate::user_setup::MAX_USER_SETUP_BYTES)
            .expect("setup limit fits supported platforms"),
    )?;
    let digest = sha256_digest(&bytes);
    let mut cache = CACHE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .map_err(|_| error("monitor policy cache unavailable"))?;
    if let Some((_, off)) = cache.as_ref().filter(|(prior, _)| *prior == digest) {
        return Ok(off.clone());
    }
    let config = crate::user_setup::parse_and_validate_installed_config(&bytes)
        .map_err(|failure| error(failure.message()))?;
    let mut off = Vec::new();
    if let Some(policy) = config.usage_monitor.policy.as_ref() {
        if !policy.monitor_enabled {
            off.push(MONITOR);
        }
        if !policy.midway.enabled {
            off.push(BACKGROUND);
        }
    }
    *cache = Some((digest, off.clone()));
    Ok(off)
}
