use chrono::DateTime;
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

/// The fields that make an object a limit, wherever it stands. Its key is the name.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Buckets {
    /// From 0 to 1.
    remaining: Vec<String>,
    resets_at: Vec<String>,
}

impl Buckets {
    fn find(&self, name: &str, value: &Value, found: &mut Vec<Window>) {
        let field = |names: &[String]| names.iter().find_map(|name| value.get(name));
        let left = field(&self.remaining).and_then(Value::as_f64);
        let resets_at = field(&self.resets_at).and_then(|time| {
            let text = || {
                u64::try_from(DateTime::parse_from_rfc3339(time.as_str()?).ok()?.timestamp()).ok()
            };
            time.as_u64().or_else(text)
        });
        if let (Some(left), Some(resets_at)) = (left, resets_at) {
            // A list has no keys, so its entries say their name themselves.
            let own = ["id", "name", "limit"].iter().find_map(|key| value.get(key)?.as_str());
            // It goes into what agents read, so only a plain name counts.
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_. ".contains(c);
            let name: String = own.unwrap_or(name).chars().filter(|c| plain(*c)).take(64).collect();
            found.push(Window { name, used: (1.0 - left) * 100.0, resets_at });
            return;
        }
        match value {
            Value::Object(fields) => {
                fields.iter().for_each(|(key, value)| self.find(key, value, found));
            }
            Value::Array(items) => items.iter().for_each(|item| self.find(name, item, found)),
            _ => {}
        }
    }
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
        let mut found: Vec<Window> = self.usage_windows.iter().filter_map(read).collect();
        if let Some(buckets) = &self.usage_buckets {
            buckets.find("limit", message, &mut found);
        }
        found
    }
}

fn length(minutes: u64) -> String {
    match minutes {
        m if m > 1440 && m % 1440 == 0 => format!("{} days", m / 1440),
        m if m > 60 && m % 60 == 0 => format!("{} hours", m / 60),
        m => format!("{m} minutes"),
    }
}
