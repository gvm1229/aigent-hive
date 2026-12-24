//! Whether the saved policy keeps the monitor on, read again only when the file changes.
use super::{error, AdapterError, PinnedTarget};
use hive_core::sha256_digest;
use std::path::Path;

pub(super) fn enabled(root: &PinnedTarget) -> Result<bool, AdapterError> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(String, bool)>>> =
        std::sync::OnceLock::new();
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
    if let Some((_, enabled)) = cache.as_ref().filter(|(prior, _)| *prior == digest) {
        return Ok(*enabled);
    }
    let config = crate::user_setup::parse_and_validate_installed_config(&bytes)
        .map_err(|failure| error(failure.message()))?;
    let enabled = config
        .usage_monitor
        .policy
        .as_ref()
        .is_none_or(|policy| policy.effective_midway().enabled);
    *cache = Some((digest, enabled));
    Ok(enabled)
}
