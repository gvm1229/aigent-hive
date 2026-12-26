//! The latest usage reading of each tool, kept in the user root (OV170-053 fix 3).
//!
//! One file per tool: `.hive/runtime/usage-readings/tools/<tool>.json`. A reading holds only the
//! source name, the observation time and the remaining percent and reset time of each limit. No
//! session text, prompt, account email or credential is kept. The newest observation wins, so
//! the Claude Code CLI and the desktop Code tab of one OS user share one reading (all surfaces of
//! one account report the same limits).
use crate::run::{AdapterError, PinnedTarget};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A reading older than this is stale: usage unknown, never a block (15 minutes).
pub(crate) const STALE_AFTER_SECONDS: u64 = 15 * 60;
const MAX_READING_BYTES: usize = 16 * 1024;
/// Hosts round a reset time and can move it by seconds; a later period moves it much further.
pub(super) const NEW_PERIOD_SECONDS: u64 = 120;
/// A rise this large inside one period is a refill, not rounding (OV170-332).
pub(crate) const REFILL_POINTS: f64 = hive_core::usage_policy::relay::REFILL_PERCENT_POINTS;
/// A stored time further ahead than this came from a wrong clock and holds back nothing.
const CLOCK_SKEW_SECONDS: u64 = hive_core::usage_policy::relay::MAX_FUTURE_SKEW_SECONDS;
pub(crate) const SETUP_PATH: &str = ".hive/config/user-setup.yml";

/// The two limits every tool's floors use.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Limit {
    FiveHour,
    Weekly,
}

impl Limit {
    pub(crate) const ALL: [Self; 2] = [Self::FiveHour, Self::Weekly];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::FiveHour => "five-hour",
            Self::Weekly => "weekly",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "five-hour" => Some(Self::FiveHour),
            "weekly" => Some(Self::Weekly),
            _ => None,
        }
    }

    pub(crate) const fn label(self, korean: bool) -> &'static str {
        match (self, korean) {
            (Self::FiveHour, true) => "5시간 한도",
            (Self::FiveHour, false) => "5-hour limit",
            (Self::Weekly, true) => "주간 한도",
            (Self::Weekly, false) => "weekly limit",
        }
    }
}

/// One limit of one reading.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LimitReading {
    pub(crate) remaining_percent: f64,
    /// Unix seconds of the limit's reset; `0` when the source does not say.
    pub(crate) resets_at_unix_seconds: u64,
}

/// Whether two reset times name one limit period. `0` (not said) fits every period.
pub(super) const fn same_period(one: u64, other: u64) -> bool {
    one == 0 || other == 0 || one.abs_diff(other) <= NEW_PERIOD_SECONDS
}

/// Whether `left` after `before` in one period can only be a refill: it rose by more than rounding
/// or two hosts' different views explain, and it ends above the floor.
pub(super) fn refilled(before: f64, left: f64, floor: Option<u8>) -> bool {
    left - before >= REFILL_POINTS && floor.is_none_or(|floor| left > f64::from(floor))
}

/// Whether `new` may replace `old`: it was measured later. Measured in the same second, only what
/// use can do counts: a later period, or a little less left. The next measurement settles a rest.
pub(super) fn follows(
    (old, old_at): (&LimitReading, u64),
    (new, new_at): (&LimitReading, u64),
    now: u64,
) -> bool {
    if old_at > now.saturating_add(CLOCK_SKEW_SECONDS)
        || new_at > old_at
        || (old == new && new_at == old_at)
    {
        return true;
    }
    if new_at < old_at {
        return false;
    }
    if same_period(old.resets_at_unix_seconds, new.resets_at_unix_seconds) {
        let used = old.remaining_percent - new.remaining_percent;
        return (0.0..REFILL_POINTS).contains(&used);
    }
    new.resets_at_unix_seconds > old.resets_at_unix_seconds
}

/// The latest reading of one tool.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolReading {
    pub(crate) schema_version: u32,
    pub(crate) tool: String,
    /// `claude-statusline`, `antigravity-statusline` or `codex-app-server`.
    pub(crate) source: String,
    pub(crate) observed_at_unix_seconds: u64,
    /// Keyed by [`Limit::as_str`]. A limit the source does not report is absent.
    pub(crate) limits: BTreeMap<String, LimitReading>,
    /// Whether paid usage beyond the plan is on, only when this source said so (OV170-258).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) paid_usage_on: Option<bool>,
    /// The model pool each limit's value belongs to, when the source reports several and the
    /// lowest is kept (Antigravity: `gemini` or `3p`), so a notice can name it (OV170-373).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) pools: BTreeMap<String, String>,
}

impl ToolReading {
    pub(crate) fn new(tool: &str, source: &str, observed_at: u64) -> Self {
        Self {
            schema_version: 1,
            tool: tool.to_owned(),
            source: source.to_owned(),
            observed_at_unix_seconds: observed_at,
            limits: BTreeMap::new(),
            paid_usage_on: None,
            pools: BTreeMap::new(),
        }
    }

    /// Keep the lowest remaining value when a source reports several pools for one limit.
    pub(crate) fn with_limit(mut self, limit: Limit, remaining: f64, resets_at: u64) -> Self {
        if !remaining.is_finite() || !(0.0..=100.0).contains(&remaining) {
            return self;
        }
        let entry = self
            .limits
            .entry(limit.as_str().to_owned())
            .or_insert(LimitReading {
                remaining_percent: remaining,
                resets_at_unix_seconds: resets_at,
            });
        if remaining < entry.remaining_percent {
            *entry = LimitReading {
                remaining_percent: remaining,
                resets_at_unix_seconds: resets_at,
            };
        }
        self
    }

    pub(crate) fn limit(&self, limit: Limit) -> Option<&LimitReading> {
        self.limits.get(limit.as_str())
    }

    /// Whether this reading may replace `stored`: no limit of it is older than the stored one.
    pub(crate) fn supersedes(&self, stored: &Self, now: u64) -> bool {
        let (old_at, new_at) = (
            stored.observed_at_unix_seconds,
            self.observed_at_unix_seconds,
        );
        if old_at <= now.saturating_add(CLOCK_SKEW_SECONDS) && new_at < old_at {
            return false;
        }
        self.limits.iter().all(|(name, new)| {
            stored
                .limits
                .get(name)
                .is_none_or(|old| follows((old, old_at), (new, new_at), now))
        })
    }

    /// The value of the limit window `name` (`session` or `weekly`) when this reading was measured
    /// after `measured_at`: it then says more about now than a value measured at that time.
    pub(crate) fn later_value(
        &self,
        name: &str,
        measured_at: u64,
        now: u64,
    ) -> Option<&LimitReading> {
        let limit = match name {
            "session" => Limit::FiveHour,
            "weekly" => Limit::Weekly,
            _ => return None,
        };
        self.limit(limit)
            .filter(|_| self.observed_at_unix_seconds > measured_at && !self.ahead(now))
    }

    /// Whether the measurement time came from a wrong clock.
    pub(crate) fn ahead(&self, now: u64) -> bool {
        self.observed_at_unix_seconds > now.saturating_add(CLOCK_SKEW_SECONDS)
    }

    pub(crate) fn age(&self, now: u64) -> u64 {
        now.saturating_sub(self.observed_at_unix_seconds)
    }

    pub(crate) fn stale(&self, now: u64) -> bool {
        self.age(now) > STALE_AFTER_SECONDS
    }
}

fn relative(tool: &str) -> PathBuf {
    PathBuf::from(format!(".hive/runtime/usage-readings/tools/{tool}.json"))
}

/// Open the user root only when a global Hive setup exists. Never creates the user root.
pub(crate) fn open_root(user_root: &Path) -> Option<PinnedTarget> {
    if !user_root.join(SETUP_PATH).is_file() {
        return None;
    }
    PinnedTarget::open_usage(user_root).ok()
}

/// The stored reading of `tool`, if any and well formed.
pub(crate) fn read(user_root: &Path, tool: &str) -> Option<ToolReading> {
    let root = open_root(user_root)?;
    let bytes = root
        .read_optional(&relative(tool), MAX_READING_BYTES)
        .ok()??;
    serde_json::from_slice::<ToolReading>(&bytes)
        .ok()
        .filter(|reading| reading.schema_version == 1 && reading.tool == tool)
}

/// Store `reading` unless a newer one is already there. Returns whether it was written.
pub(crate) fn write(
    user_root: &Path,
    reading: &ToolReading,
    now: u64,
) -> Result<bool, AdapterError> {
    let Some(root) = open_root(user_root) else {
        return Ok(false);
    };
    let path = relative(&reading.tool);
    let mut bytes = serde_json::to_vec(reading)
        .map_err(|error| AdapterError::Internal(format!("cannot encode reading: {error}")))?;
    bytes.push(b'\n');
    for attempt in 0..3 {
        let snapshot = root.snapshot_bounded(&path, MAX_READING_BYTES)?;
        if let Some(existing) = snapshot
            .bytes()
            .and_then(|old| serde_json::from_slice::<ToolReading>(old).ok())
        {
            if !reading.supersedes(&existing, now) {
                return Ok(false);
            }
            note_refills(user_root, &root, &existing, reading, now);
        }
        match root.publish_runtime(&path, &snapshot, &bytes) {
            Ok(changed) => return Ok(changed),
            Err(AdapterError::Conflict(_)) if attempt < 2 => {}
            Err(error) => return Err(error),
        }
    }
    Err(AdapterError::Conflict(
        "tool usage reading changed concurrently".to_owned(),
    ))
}

/// How often each limit of one tool was refilled before its reset, keyed by [`Limit::as_str`].
/// A go-ahead remembers these numbers and ends when its limit's number changes (OV170-329).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Refills {
    #[serde(default)]
    limits: BTreeMap<String, u64>,
}

fn refills_path(tool: &str) -> PathBuf {
    PathBuf::from(format!(
        ".hive/runtime/usage-readings/tools/{tool}-refills.json"
    ))
}

/// The refill numbers of `tool`; empty before the first refill.
pub(crate) fn refills(user_root: &Path, tool: &str) -> BTreeMap<String, u64> {
    open_root(user_root)
        .and_then(|root| {
            root.read_optional(&refills_path(tool), MAX_READING_BYTES)
                .ok()?
        })
        .and_then(|bytes| serde_json::from_slice::<Refills>(&bytes).ok())
        .unwrap_or_default()
        .limits
}

/// Count every limit that `new` shows refilled after `old`. Every stored value passes here, so a
/// refill counts whichever screen saw it. Best effort: the reading is stored either way.
fn note_refills(
    user_root: &Path,
    root: &PinnedTarget,
    old: &ToolReading,
    new: &ToolReading,
    now: u64,
) {
    let risen = Limit::ALL
        .into_iter()
        .filter_map(|limit| Some((limit, old.limit(limit)?, new.limit(limit)?)))
        .filter(|(_, before, after)| {
            let reset = before.resets_at_unix_seconds;
            (reset == 0 || reset > now)
                && same_period(reset, after.resets_at_unix_seconds)
                && refilled(before.remaining_percent, after.remaining_percent, None)
        })
        .collect::<Vec<_>>();
    if risen.is_empty() {
        return;
    }
    let floors = super::load_config(user_root)
        .zip(super::parse_tool(&new.tool))
        .map(|(config, tool)| super::effective_limits(&config.usage_monitor, tool));
    let done = risen
        .into_iter()
        .filter(|(limit, before, after)| {
            let floor = floors.and_then(|floors| floors.floor(*limit));
            refilled(before.remaining_percent, after.remaining_percent, floor)
        })
        .map(|(limit, ..)| limit.as_str().to_owned())
        .collect::<Vec<_>>();
    if done.is_empty() {
        return;
    }
    let path = refills_path(&new.tool);
    for _ in 0..3 {
        let Ok(snapshot) = root.snapshot_bounded(&path, MAX_READING_BYTES) else {
            return;
        };
        let mut state = snapshot
            .bytes()
            .and_then(|bytes| serde_json::from_slice::<Refills>(bytes).ok())
            .unwrap_or_default();
        for limit in &done {
            let count = state.limits.entry(limit.clone()).or_default();
            *count = count.wrapping_add(1);
        }
        let Ok(mut bytes) = serde_json::to_vec(&state) else {
            return;
        };
        bytes.push(b'\n');
        if !matches!(
            root.publish_runtime(&path, &snapshot, &bytes),
            Err(AdapterError::Conflict(_))
        ) {
            return;
        }
    }
}

/// A Codex reading from core snapshots (the monitor's app-server observations).
pub(crate) fn from_core_snapshots(
    tool: &str,
    source: &str,
    snapshots: &[hive_core::usage_policy::UsageSnapshot],
) -> Option<ToolReading> {
    let observed = snapshots
        .iter()
        .map(|snapshot| u64::try_from(snapshot.measured_at_unix_seconds).unwrap_or(0))
        .max()?;
    let mut reading = ToolReading::new(tool, source, observed);
    for snapshot in snapshots {
        let limit = match snapshot.quota_window {
            hive_core::usage_policy::UsageWindow::Session => Limit::FiveHour,
            hive_core::usage_policy::UsageWindow::Weekly
            | hive_core::usage_policy::UsageWindow::Provider => Limit::Weekly,
        };
        reading = reading.with_limit(
            limit,
            snapshot.remaining_percent,
            u64::try_from(snapshot.resets_at_unix_seconds).unwrap_or(0),
        );
    }
    (!reading.limits.is_empty()).then_some(reading)
}

/// A reading from a normalized native snapshot (`account/rateLimits/read` for Codex).
pub(crate) fn from_normalized(
    tool: &str,
    source: &str,
    snapshot: &crate::usage::NormalizedSnapshot,
) -> Option<ToolReading> {
    from_core_snapshots(tool, source, &snapshot.core_snapshots())
}

/// An Antigravity reading from its statusLine `quota` buckets. Weekly pools map to the weekly
/// limit and 5-hour pools to the 5-hour limit; disabled or unknown buckets are skipped.
pub(crate) fn from_antigravity_quota(
    quota: &BTreeMap<String, serde_json::Value>,
    observed_at: u64,
) -> Option<ToolReading> {
    let mut reading = ToolReading::new("antigravity", "antigravity-statusline", observed_at);
    for (id, bucket) in quota {
        let (pool, limit) = if let Some(pool) = id.strip_suffix("-weekly") {
            (pool, Limit::Weekly)
        } else if let Some(pool) = id.strip_suffix("-5h") {
            (pool, Limit::FiveHour)
        } else {
            continue;
        };
        if bucket["disabled"] == true {
            continue;
        }
        let Some(fraction) = bucket["remaining_fraction"].as_f64() else {
            continue;
        };
        let resets_at = bucket["reset_time"]
            .as_str()
            .and_then(|text| crate::usage::parse_iso8601_z(text).ok())
            .unwrap_or(0);
        // A full pool with a past reset is one the plan does not use (OV170-065).
        #[allow(clippy::float_cmp)]
        if resets_at != 0 && resets_at <= observed_at && fraction == 1.0 {
            continue;
        }
        let before = reading.limit(limit).copied();
        reading = reading.with_limit(limit, fraction * 100.0, resets_at);
        if reading.limit(limit).copied() != before {
            reading
                .pools
                .insert(limit.as_str().to_owned(), pool.to_owned());
        }
    }
    (!reading.limits.is_empty()).then_some(reading)
}
