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
    /// What to call it when the host does not say how long it is.
    name: String,
    /// Where the host says how many minutes it lasts. Its order says nothing about its length.
    minutes: Option<String>,
    used: String,
    resets_at: String,
}

impl Host {
    /// The limits in a message from this host. Hosts leave them out at times.
    pub fn usage(&self, message: &Value) -> Vec<Window> {
        let read = |paths: &WindowPaths| {
            let minutes = paths.minutes.as_ref().and_then(|at| message.pointer(at)?.as_u64());
            Some(Window {
                name: minutes.map_or_else(|| paths.name.clone(), length),
                used: message.pointer(&paths.used)?.as_f64()?,
                resets_at: message.pointer(&paths.resets_at)?.as_u64()?,
            })
        };
        self.usage_windows.iter().filter_map(read).collect()
    }
}

fn length(minutes: u64) -> String {
    match minutes {
        m if m > 1440 && m % 1440 == 0 => format!("{} days", m / 1440),
        m if m > 60 && m % 60 == 0 => format!("{} hours", m / 60),
        m => format!("{m} minutes"),
    }
}
