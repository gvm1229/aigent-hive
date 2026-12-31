use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Host;

/// One limit of a subscription.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub name: String,
    /// Percent, from 0 to 100.
    pub used: f64,
    /// Seconds since 1970.
    pub resets_at: u64,
}

/// JSON pointers to one limit.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WindowPaths {
    name: String,
    used: String,
    resets_at: String,
}

impl Host {
    /// The limits in a message from this host. Hosts leave them out at times.
    pub fn usage(&self, message: &Value) -> Vec<Window> {
        let read = |paths: &WindowPaths| {
            Some(Window {
                name: paths.name.clone(),
                used: message.pointer(&paths.used)?.as_f64()?,
                resets_at: message.pointer(&paths.resets_at)?.as_u64()?,
            })
        };
        self.usage_windows.iter().filter_map(read).collect()
    }
}
