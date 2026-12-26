//! The `auto` pace decision for automatic work (OV170-165, decisions 22–31).
//!
//! `auto` answers "how many automatic tasks of what size may start now" from each limit's
//! remaining share, its reset time and its real length. It never stops a request the user typed: its states and
//! the weekly floor govern automatic work only (decision 31). A limit Hive cannot read is
//! never treated as plentiful (decision 28); the caller reports it as unknown instead.
//!
//! Every comparison runs in basis points (1/10,000) so that the documented boundaries are
//! exact: `left = T_big` is plentiful, `left = time_left ± m` is on pace, a reset exactly
//! `T_soon` minutes away is soon, and `left = floor` is at the floor.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// A share from 0.00 to 1.00 kept in exact hundredths.
///
/// Stored as a plain number with at most two decimals (`0.10`). A value with more decimals,
/// outside 0–1, or not a number is refused, never rounded to a nearby value.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct Hundredths(u8);

impl Hundredths {
    /// A share of `value` hundredths; `None` above 100.
    #[must_use]
    pub const fn new(value: u8) -> Option<Self> {
        if value <= 100 {
            Some(Self(value))
        } else {
            None
        }
    }

    /// The share in hundredths.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// The share as a number from 0 to 1.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        f64::from(self.0) / 100.0
    }

    const fn basis_points(self) -> i64 {
        self.0 as i64 * 100
    }
}

impl fmt::Display for Hundredths {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{:02}", self.0 / 100, self.0 % 100)
    }
}

impl Serialize for Hundredths {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.as_f64())
    }
}

impl<'de> Deserialize<'de> for Hundredths {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        parse_hundredths(value).ok_or_else(|| {
            serde::de::Error::custom(
                "a usage share must be a number from 0 to 1 with at most two decimals",
            )
        })
    }
}

/// Exact hundredths of `value`, or `None` for a value outside 0–1 or with more decimals.
#[must_use]
pub fn parse_hundredths(value: f64) -> Option<Hundredths> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return None;
    }
    let scaled = value * 100.0;
    let rounded = scaled.round();
    if (scaled - rounded).abs() > 1e-9 {
        return None;
    }
    // `rounded` is within 0..=100 here.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Hundredths::new(rounded as u8)
}

/// The `auto` settings a decision uses, after defaults and overrides.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct AutoSettings {
    /// `m`: how far `left` may sit from `time_left` and still be on pace.
    pub pace_margin: Hundredths,
    /// `T_big`: the short limit's remaining share needed to start large work.
    pub large_task_floor: Hundredths,
    /// `T_soon`: minutes before a reset that count as "soon".
    pub reset_soon_minutes: u16,
    /// Remaining percent of a long limit at or below which automatic work stops.
    pub weekly_floor_percent: u8,
    /// Slot ceiling while a limit of unknown length is present.
    pub unknown_pace_slots: u8,
    /// The most automatic slots the user allows.
    pub max_slots: u8,
}

/// The single place where the `auto` defaults live (design "설정 자료"). The guide lists the
/// same values; they come from usage-coach's starting values and are re-checked on a real PC.
pub const DEFAULT_AUTO_SETTINGS: AutoSettings = AutoSettings {
    pace_margin: Hundredths(10),
    large_task_floor: Hundredths(40),
    reset_soon_minutes: 30,
    weekly_floor_percent: 5,
    unknown_pace_slots: 2,
    max_slots: 3,
};

/// The most slots any `auto` decision grants.
pub const MAX_AUTO_SLOTS: u8 = 3;

/// One stored layer of `auto` settings: the global `usage_monitor.auto` or one tool's
/// `usage_monitor.tools.<tool>.auto`. Missing keys inherit; unknown keys are refused.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutoOverrides {
    /// See [`AutoSettings::pace_margin`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace_margin: Option<Hundredths>,
    /// See [`AutoSettings::large_task_floor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_task_floor: Option<Hundredths>,
    /// See [`AutoSettings::reset_soon_minutes`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_soon_minutes: Option<u16>,
    /// See [`AutoSettings::weekly_floor_percent`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_floor_percent: Option<u8>,
    /// See [`AutoSettings::unknown_pace_slots`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_pace_slots: Option<u8>,
    /// See [`AutoSettings::max_slots`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_slots: Option<u8>,
}

impl AutoOverrides {
    /// Whether no key is stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a stored layer says nothing: missing or empty. An empty layer is never
    /// written, so keeping every answer leaves the settings file as it was.
    #[must_use]
    pub fn is_absent(layer: &Option<Self>) -> bool {
        layer.as_ref().is_none_or(Self::is_empty)
    }

    /// Read a stored layer; an empty one reads as missing, so a saved file and the settings
    /// it was written from compare equal.
    ///
    /// # Errors
    /// Whatever the stored layer's own reading refuses, such as an unknown key.
    pub fn read_layer<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Self>, D::Error> {
        Ok(Option::<Self>::deserialize(deserializer)?.filter(|layer| !layer.is_empty()))
    }

    /// Refuse any value outside its documented range. Never clamps: a typo meant to be
    /// stricter must not quietly become a looser default.
    ///
    /// # Errors
    /// Names the first key whose value is out of range, without echoing the value.
    pub fn validate(&self) -> Result<(), String> {
        let check = |ok: bool, key: &str, range: &str| {
            if ok {
                Ok(())
            } else {
                Err(format!("usage_monitor auto.{key} must be {range}"))
            }
        };
        if let Some(value) = self.pace_margin {
            check(value.get() <= 50, "pace_margin", "from 0.00 to 0.50")?;
        }
        if let Some(value) = self.large_task_floor {
            check(
                (5..=95).contains(&value.get()),
                "large_task_floor",
                "from 0.05 to 0.95",
            )?;
        }
        if let Some(value) = self.reset_soon_minutes {
            check(
                (1..=120).contains(&value),
                "reset_soon_minutes",
                "an integer from 1 to 120",
            )?;
        }
        if let Some(value) = self.weekly_floor_percent {
            check(
                value <= 99,
                "weekly_floor_percent",
                "an integer from 0 to 99",
            )?;
        }
        if let Some(value) = self.unknown_pace_slots {
            check(value <= 3, "unknown_pace_slots", "an integer from 0 to 3")?;
        }
        if let Some(value) = self.max_slots {
            check(
                (1..=3).contains(&value),
                "max_slots",
                "an integer from 1 to 3",
            )?;
        }
        Ok(())
    }
}

impl AutoSettings {
    /// Apply one stored layer over these settings.
    #[must_use]
    pub fn with(self, layer: &AutoOverrides) -> Self {
        Self {
            pace_margin: layer.pace_margin.unwrap_or(self.pace_margin),
            large_task_floor: layer.large_task_floor.unwrap_or(self.large_task_floor),
            reset_soon_minutes: layer.reset_soon_minutes.unwrap_or(self.reset_soon_minutes),
            weekly_floor_percent: layer
                .weekly_floor_percent
                .unwrap_or(self.weekly_floor_percent),
            unknown_pace_slots: layer.unknown_pace_slots.unwrap_or(self.unknown_pace_slots),
            max_slots: layer.max_slots.unwrap_or(self.max_slots),
        }
    }
}

/// Where the weekly floor in force came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FloorSource {
    /// The product default (5%).
    Default,
    /// `usage_monitor.auto.weekly_floor_percent`, or the threshold saved for every tool.
    User,
    /// `usage_monitor.tools.<tool>`: its `auto.weekly_floor_percent` or its weekly threshold.
    Tool,
    /// A project threshold that raises the weekly floor (`hive usage threshold --target`).
    Project,
}

/// The weekly floor in force and its origin.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct WeeklyFloor {
    /// Remaining percent at or below which automatic work stops.
    pub percent: u8,
    /// Which setting supplied it.
    pub source: FloorSource,
}

/// One measured limit as the `auto` decision reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoWindow {
    /// Sensor window name (`session`, `weekly`, `provider`).
    pub name: String,
    /// Provider quota pool; windows of one pool are judged together.
    pub quota_pool: Option<String>,
    /// The limit's real length; `None` when the sensor does not report it.
    pub window_minutes: Option<u32>,
    /// Remaining percent, 0–100.
    pub remaining_percent: f64,
    /// When the limit resets.
    pub resets_at_unix_seconds: u64,
}

/// How long a limit lasts, which decides how it is used.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cadence {
    /// The 5-hour limit: unused quota is lost, so it is spent when plentiful.
    Short,
    /// A weekly or 30-day limit: its pace is managed.
    Long,
    /// The sensor did not report a known length: no pace can be computed.
    Unknown,
}

/// Remaining share compared with remaining time.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pace {
    /// More left than this pace uses up before the reset.
    Spare,
    /// Use matches time.
    OnPace,
    /// This pace runs out before the reset.
    Tight,
    /// The limit's length is unknown; never read as plentiful.
    UnknownCadence,
}

/// The five `auto` states, in the order the first match wins.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AutoState {
    /// A long limit is tight: one small task at a time.
    DeferLarge,
    /// The long limits are fine and the short limit is plentiful.
    LargeNow,
    /// The short limit is low and resets soon: wait for the reset.
    WaitReset,
    /// The short limit is low and resets later: small tasks only.
    SmallOnly,
    /// Anything else, such as a plan without a short limit.
    Normal,
}

impl AutoState {
    /// Stable wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeferLarge => "defer-large",
            Self::LargeNow => "large-now",
            Self::WaitReset => "wait-reset",
            Self::SmallOnly => "small-only",
            Self::Normal => "normal",
        }
    }

    /// How much this state holds back, lowest first: a tie on slots between quota pools is
    /// broken by the stricter state, never by declaration order.
    const fn strictness(self) -> u8 {
        match self {
            Self::WaitReset => 0,
            Self::DeferLarge => 1,
            Self::SmallOnly => 2,
            Self::Normal => 3,
            Self::LargeNow => 4,
        }
    }

    const fn reason_code(self) -> &'static str {
        match self {
            Self::DeferLarge => "hive.usage-auto-defer-large",
            Self::LargeNow => "hive.usage-auto-large-now",
            Self::WaitReset => "hive.usage-auto-wait-reset",
            Self::SmallOnly => "hive.usage-auto-small-only",
            Self::Normal => "hive.usage-auto-normal",
        }
    }

    const fn task_size(self) -> &'static str {
        match self {
            Self::DeferLarge | Self::SmallOnly => "small",
            Self::LargeNow => "large",
            Self::WaitReset => "none",
            Self::Normal => "normal",
        }
    }

    const fn tier_bias(self) -> &'static str {
        match self {
            Self::DeferLarge | Self::SmallOnly => "lower",
            Self::LargeNow | Self::WaitReset | Self::Normal => "as-table",
        }
    }
}

/// One limit's computed values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WindowEvaluation {
    /// Sensor window name.
    pub name: String,
    /// Provider quota pool, when the provider has several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_pool: Option<String>,
    /// The real length used for `time_left`.
    pub window_minutes: Option<u32>,
    /// `5-hour`, `weekly`, `30-day` or `unknown`.
    pub length: &'static str,
    /// Short, long or unknown.
    pub cadence: Cadence,
    /// Remaining share, 0–1.
    pub left: f64,
    /// Share of the limit's length still to run before the reset; `None` without a length.
    pub time_left: Option<f64>,
    /// Remaining share compared with remaining time.
    pub pace: Pace,
    /// When the limit resets.
    pub resets_at_unix_seconds: u64,
    /// The weekly floor applied to this long limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor: Option<f64>,
}

/// Why automatic work may not start at all.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AutoBlock {
    /// The provider's limit is used up. The provider stops work; Hive reports it.
    Exhausted {
        /// The used-up limit.
        window: String,
        /// When it resets.
        resets_at_unix_seconds: u64,
    },
    /// A long limit is at or below the weekly floor.
    WeeklyFloor {
        /// The long limit.
        window: String,
        /// Its remaining percent.
        remaining_percent: f64,
        /// The floor in force.
        floor_percent: u8,
        /// Where the floor came from.
        source: FloorSource,
        /// When it resets.
        resets_at_unix_seconds: u64,
    },
    /// A 5-hour limit, or a limit of unknown length, is at or below the threshold the user set.
    Threshold {
        /// The limit.
        window: String,
        /// Its remaining percent.
        remaining_percent: f64,
        /// The threshold in force.
        floor_percent: u8,
        /// When it resets.
        resets_at_unix_seconds: u64,
    },
}

/// When automatic work should resume after `wait-reset`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AutoWait {
    /// The short limit being waited for.
    pub window: String,
    /// Its reset time.
    pub until_unix_seconds: u64,
}

/// The `auto` answer for automatic work. It never governs a request the user typed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AutoDecision {
    /// The strictest group's state.
    pub state: AutoState,
    /// Automatic slots that may be occupied now (0–3). Running work is never stopped.
    pub allowed_slots: u8,
    /// `large`, `small`, `normal` or `none`.
    pub task_size: &'static str,
    /// `lower` or `as-table`.
    pub tier_bias: &'static str,
    /// Set for `wait-reset`.
    pub wait: Option<AutoWait>,
    /// Set when no automatic work may start.
    pub block: Option<AutoBlock>,
    /// Every limit judged.
    pub windows: Vec<WindowEvaluation>,
    /// Stable result code.
    pub reason_code: &'static str,
}

impl AutoDecision {
    /// Start no automatic work while a limit that is not long is at or below the user's own
    /// threshold; long limits have the weekly floor. A decision that already starts nothing
    /// (a block or `wait-reset`) keeps its own reason.
    #[must_use]
    pub fn hold_at_threshold(
        mut self,
        windows: &[AutoWindow],
        five_hour: Option<u8>,
        unknown_length: Option<u8>,
    ) -> Self {
        if self.block.is_some() || self.wait.is_some() {
            return self;
        }
        self.block = windows.iter().find_map(|window| {
            let floor_percent = match cadence(window.window_minutes) {
                Cadence::Short => five_hour,
                Cadence::Unknown => unknown_length,
                Cadence::Long => None,
            }?;
            (window.remaining_percent <= f64::from(floor_percent)).then(|| AutoBlock::Threshold {
                window: window.name.clone(),
                remaining_percent: window.remaining_percent,
                floor_percent,
                resets_at_unix_seconds: window.resets_at_unix_seconds,
            })
        });
        if self.block.is_some() {
            self.allowed_slots = 0;
            self.task_size = "none";
            self.reason_code = "hive.usage-auto-threshold";
        }
        self
    }
}

/// Why no `auto` state could be computed. Automatic work then starts nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AutoUnknown {
    /// A required limit has no measurement.
    MissingWindow(String),
    /// A measurement is outside 0–100 or not a number.
    InvalidValue(String),
    /// A limit's reset time has passed, so its value is not current.
    ResetPassed(String),
    /// No limit was measured at all.
    NoWindows,
}

impl AutoUnknown {
    /// Stable cause name.
    #[must_use]
    pub const fn cause(&self) -> &'static str {
        match self {
            Self::MissingWindow(_) => "window-missing",
            Self::InvalidValue(_) => "measurement-invalid",
            Self::ResetPassed(_) => "measurement-stale",
            Self::NoWindows => "no-measurement",
        }
    }

    /// The limit concerned, if one.
    #[must_use]
    pub fn window(&self) -> Option<&str> {
        match self {
            Self::MissingWindow(name) | Self::InvalidValue(name) | Self::ResetPassed(name) => {
                Some(name)
            }
            Self::NoWindows => None,
        }
    }
}

/// Short limits are exactly 5 hours; long limits are a week or longer (Codex reports 30 days).
#[must_use]
pub const fn cadence(window_minutes: Option<u32>) -> Cadence {
    match window_minutes {
        Some(300) => Cadence::Short,
        Some(minutes) if minutes >= 10_080 => Cadence::Long,
        _ => Cadence::Unknown,
    }
}

/// Name of a limit's real length, used in wording ("long limit (30 days)").
#[must_use]
pub const fn length_name(window_minutes: Option<u32>) -> &'static str {
    match window_minutes {
        Some(300) => "5-hour",
        Some(10_080) => "weekly",
        Some(43_200) => "30-day",
        _ => "unknown",
    }
}

const BASIS: i64 = 10_000;

#[allow(clippy::cast_possible_truncation)]
fn left_basis_points(remaining_percent: f64) -> i64 {
    // `remaining_percent` is checked to be within 0..=100 before this call.
    (remaining_percent * 100.0).round() as i64
}

fn time_left_basis_points(resets_at: u64, now: u64, minutes: u32) -> i64 {
    let length = u128::from(minutes) * 60;
    let remaining = u128::from(resets_at.saturating_sub(now));
    let share = (remaining * 10_000 / length).min(10_000);
    i64::try_from(share).unwrap_or(BASIS)
}

fn pace(left: i64, time_left: i64, margin: i64) -> Pace {
    if left > time_left + margin {
        Pace::Spare
    } else if left < time_left - margin {
        Pace::Tight
    } else {
        Pace::OnPace
    }
}

#[allow(clippy::cast_precision_loss)]
fn share(basis_points: i64) -> f64 {
    basis_points as f64 / BASIS as f64
}

struct GroupResult {
    state: AutoState,
    slots: u8,
    wait: Option<AutoWait>,
}

fn judge_group(
    windows: &[(usize, &AutoWindow, i64, Option<i64>)],
    evaluations: &[WindowEvaluation],
    now: u64,
    settings: AutoSettings,
) -> GroupResult {
    let large = settings.large_task_floor.basis_points();
    let soon = u64::from(settings.reset_soon_minutes) * 60;
    let long_tight = windows.iter().any(|(index, _, _, _)| {
        evaluations[*index].cadence == Cadence::Long && evaluations[*index].pace == Pace::Tight
    });
    let shorts = windows
        .iter()
        .filter(|(index, _, _, _)| evaluations[*index].cadence == Cadence::Short)
        .collect::<Vec<_>>();
    let low = shorts
        .iter()
        .filter(|(_, _, left, _)| *left < large)
        .collect::<Vec<_>>();
    let (state, mut slots, wait) = if long_tight {
        (AutoState::DeferLarge, 1, None)
    } else if shorts.is_empty() {
        (AutoState::Normal, MAX_AUTO_SLOTS, None)
    } else if low.is_empty() {
        (AutoState::LargeNow, MAX_AUTO_SLOTS, None)
    } else if low
        .iter()
        .all(|(_, window, _, _)| window.resets_at_unix_seconds.saturating_sub(now) <= soon)
    {
        let latest = low
            .iter()
            .max_by_key(|(_, window, _, _)| window.resets_at_unix_seconds)
            .expect("a low short limit exists");
        (
            AutoState::WaitReset,
            0,
            Some(AutoWait {
                window: latest.1.name.clone(),
                until_unix_seconds: latest.1.resets_at_unix_seconds,
            }),
        )
    } else {
        let tight = low
            .iter()
            .any(|(index, _, _, _)| evaluations[*index].pace == Pace::Tight);
        (AutoState::SmallOnly, if tight { 1 } else { 2 }, None)
    };
    if windows
        .iter()
        .any(|(index, _, _, _)| evaluations[*index].cadence == Cadence::Unknown)
    {
        slots = slots.min(settings.unknown_pace_slots);
    }
    GroupResult {
        state,
        slots: slots.min(settings.max_slots).min(MAX_AUTO_SLOTS),
        wait,
    }
}

/// Decide what automatic work may start, from current measurements of one host.
///
/// `required` names windows of the main (unpooled) group that must be measured, such as
/// `session` and `weekly` for a Claude subscription. Windows are judged per quota pool and
/// the strictest pool answers for the host (fewest slots; on a tie, the stricter state:
/// wait-reset, defer-large, small-only, normal, then large-now).
///
/// # Errors
/// Returns why no state can be computed; automatic work then starts nothing.
pub fn evaluate_auto(
    windows: &[AutoWindow],
    required: &[&str],
    now: u64,
    settings: &AutoSettings,
    floor: WeeklyFloor,
) -> Result<AutoDecision, AutoUnknown> {
    if windows.is_empty() {
        return Err(AutoUnknown::NoWindows);
    }
    for name in required {
        if !windows
            .iter()
            .any(|window| window.quota_pool.is_none() && window.name == *name)
        {
            return Err(AutoUnknown::MissingWindow((*name).to_owned()));
        }
    }
    let mut measured = Vec::with_capacity(windows.len());
    let mut evaluations = Vec::with_capacity(windows.len());
    for (index, window) in windows.iter().enumerate() {
        if !window.remaining_percent.is_finite()
            || !(0.0..=100.0).contains(&window.remaining_percent)
        {
            return Err(AutoUnknown::InvalidValue(window.name.clone()));
        }
        if window.resets_at_unix_seconds <= now {
            return Err(AutoUnknown::ResetPassed(window.name.clone()));
        }
        let left = left_basis_points(window.remaining_percent);
        let kind = cadence(window.window_minutes);
        let time_left = match (kind, window.window_minutes) {
            (Cadence::Short | Cadence::Long, Some(minutes)) => Some(time_left_basis_points(
                window.resets_at_unix_seconds,
                now,
                minutes,
            )),
            _ => None,
        };
        evaluations.push(WindowEvaluation {
            name: window.name.clone(),
            quota_pool: window.quota_pool.clone(),
            window_minutes: window.window_minutes,
            length: length_name(window.window_minutes),
            cadence: kind,
            left: share(left),
            time_left: time_left.map(share),
            pace: time_left.map_or(Pace::UnknownCadence, |time_left| {
                pace(left, time_left, settings.pace_margin.basis_points())
            }),
            resets_at_unix_seconds: window.resets_at_unix_seconds,
            floor: (kind == Cadence::Long).then(|| f64::from(floor.percent) / 100.0),
        });
        measured.push((index, window, left, time_left));
    }
    let mut groups: BTreeMap<Option<&str>, Vec<_>> = BTreeMap::new();
    for entry in &measured {
        groups
            .entry(entry.1.quota_pool.as_deref())
            .or_default()
            .push(*entry);
    }
    let strictest = groups
        .values()
        .map(|group| judge_group(group, &evaluations, now, *settings))
        .min_by_key(|result| (result.slots, result.state.strictness()))
        .ok_or(AutoUnknown::NoWindows)?;
    let exhausted = measured
        .iter()
        .find(|(_, window, _, _)| window.remaining_percent <= 0.0)
        .map(|(_, window, _, _)| AutoBlock::Exhausted {
            window: window.name.clone(),
            resets_at_unix_seconds: window.resets_at_unix_seconds,
        });
    let floor_block = measured
        .iter()
        .find(|(index, _, left, _)| {
            evaluations[*index].cadence == Cadence::Long && *left <= i64::from(floor.percent) * 100
        })
        .map(|(_, window, _, _)| AutoBlock::WeeklyFloor {
            window: window.name.clone(),
            remaining_percent: window.remaining_percent,
            floor_percent: floor.percent,
            source: floor.source,
            resets_at_unix_seconds: window.resets_at_unix_seconds,
        });
    let block = exhausted.or(floor_block);
    let blocked = block.is_some();
    Ok(AutoDecision {
        state: strictest.state,
        allowed_slots: if blocked { 0 } else { strictest.slots },
        task_size: if blocked {
            "none"
        } else {
            strictest.state.task_size()
        },
        tier_bias: strictest.state.tier_bias(),
        wait: if blocked { None } else { strictest.wait },
        reason_code: match &block {
            Some(AutoBlock::Exhausted { .. }) => "hive.usage-auto-exhausted",
            Some(AutoBlock::WeeklyFloor { .. }) => "hive.usage-auto-weekly-floor",
            Some(AutoBlock::Threshold { .. }) => "hive.usage-auto-threshold",
            None => strictest.state.reason_code(),
        },
        block,
        windows: evaluations,
    })
}

/// One per-model limit's pace, as the tier choice and slot reservation read it (OV170-168).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModelPace {
    /// More left than this pace uses up before the reset: no cap of its own.
    Spare,
    /// Use matches time: no cap of its own.
    OnPace,
    /// This pace runs out before the reset: work that needs the model is deferred or moved to
    /// the next allowed tier.
    Tight,
    /// The limit cannot be read or judged: never plenty; the model holds at most
    /// `unknown_pace_slots` slots.
    Unknown,
}

impl ModelPace {
    /// Stable wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spare => "spare",
            Self::OnPace => "on-pace",
            Self::Tight => "tight",
            Self::Unknown => "unknown",
        }
    }
}

/// The pace of one model's own limit from its windows. Any tight or used-up window makes it
/// tight; otherwise any window that cannot be judged (no windows, unknown length, a value out of
/// range or a passed reset) makes it unknown; otherwise the slower of on-pace and spare.
#[must_use]
pub fn model_pace(windows: &[AutoWindow], now: u64, settings: &AutoSettings) -> ModelPace {
    if windows.is_empty() {
        return ModelPace::Unknown;
    }
    let margin = settings.pace_margin.basis_points();
    let mut unknown = false;
    let mut on_pace = false;
    for window in windows {
        if !window.remaining_percent.is_finite()
            || !(0.0..=100.0).contains(&window.remaining_percent)
            || window.resets_at_unix_seconds <= now
        {
            unknown = true;
            continue;
        }
        if window.remaining_percent <= 0.0 {
            return ModelPace::Tight;
        }
        let (Cadence::Short | Cadence::Long, Some(minutes)) =
            (cadence(window.window_minutes), window.window_minutes)
        else {
            unknown = true;
            continue;
        };
        let left = left_basis_points(window.remaining_percent);
        let time_left = time_left_basis_points(window.resets_at_unix_seconds, now, minutes);
        match pace(left, time_left, margin) {
            Pace::Tight => return ModelPace::Tight,
            Pace::OnPace => on_pace = true,
            Pace::Spare | Pace::UnknownCadence => {}
        }
    }
    if unknown {
        ModelPace::Unknown
    } else if on_pace {
        ModelPace::OnPace
    } else {
        ModelPace::Spare
    }
}

/// The model family that links a `hive roster models` answer, a slot's model and a per-model
/// limit (OV170-168). Claude names a family by its first word: `claude-opus-5-5`, `opus[1m]`
/// and the desktop label `Weekly · Opus` all give `opus`. Codex limits name the exact model
/// slug, so a Codex family is the lowercased model itself. `None` when nothing is left.
#[must_use]
pub fn model_family(host: &str, model: &str) -> Option<String> {
    let lower = model.trim().to_ascii_lowercase();
    let family = if host == "claude" {
        let rest = lower.strip_prefix("claude-").unwrap_or(&lower);
        rest.chars()
            .take_while(char::is_ascii_lowercase)
            .collect::<String>()
    } else {
        lower
    };
    (!family.is_empty()).then_some(family)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model_window(remaining: f64, minutes: Option<u32>, resets_in: u64) -> AutoWindow {
        AutoWindow {
            name: "weekly".to_owned(),
            quota_pool: None,
            window_minutes: minutes,
            remaining_percent: remaining,
            resets_at_unix_seconds: 1_000_000 + resets_in,
        }
    }

    /// OV170-168 (design tests 24a, 25): a per-model limit's pace.
    #[test]
    fn model_pace_reads_tight_spare_on_pace_and_unknown() {
        let now = 1_000_000;
        let settings = DEFAULT_AUTO_SETTINGS;
        let day = 86_400;
        let pace = |windows: &[AutoWindow]| model_pace(windows, now, &settings);
        // A day of seven left: time_left about 0.14.
        assert_eq!(
            pace(&[model_window(83.0, Some(10_080), day)]),
            ModelPace::Spare
        );
        assert_eq!(
            pace(&[model_window(14.0, Some(10_080), day)]),
            ModelPace::OnPace
        );
        assert_eq!(
            pace(&[model_window(3.0, Some(10_080), day)]),
            ModelPace::Tight
        );
        assert_eq!(pace(&[model_window(0.0, None, day)]), ModelPace::Tight);
        assert_eq!(pace(&[]), ModelPace::Unknown);
        assert_eq!(pace(&[model_window(90.0, None, day)]), ModelPace::Unknown);
        assert_eq!(
            pace(&[model_window(90.0, Some(10_080), 0)]),
            ModelPace::Unknown
        );
        // Tight wins over unknown; unknown wins over plenty.
        assert_eq!(
            pace(&[
                model_window(90.0, None, day),
                model_window(3.0, Some(10_080), day)
            ]),
            ModelPace::Tight
        );
        assert_eq!(
            pace(&[
                model_window(90.0, Some(10_080), day),
                model_window(90.0, None, day)
            ]),
            ModelPace::Unknown
        );
        assert_eq!(ModelPace::OnPace.as_str(), "on-pace");
    }

    /// OV170-168: roster answers, slot models and per-model limits share one family.
    #[test]
    fn model_family_links_ids_aliases_and_limit_labels() {
        for name in ["claude-opus-5-5", "opus", "opus[1m]", "Opus", " OPUS 5 "] {
            assert_eq!(
                model_family("claude", name).as_deref(),
                Some("opus"),
                "{name}"
            );
        }
        assert_eq!(model_family("claude", "Fable").as_deref(), Some("fable"));
        assert_eq!(model_family("claude", "claude-"), None);
        assert_eq!(model_family("claude", ""), None);
        assert_eq!(
            model_family("codex", "GPT-5.3-Codex-Spark").as_deref(),
            Some("gpt-5.3-codex-spark")
        );
        assert_eq!(model_family("codex", "  "), None);
    }

    const NOW: u64 = 1_000_000;

    fn window(name: &str, minutes: Option<u32>, left: f64, reset_minutes: u64) -> AutoWindow {
        AutoWindow {
            name: name.to_owned(),
            quota_pool: None,
            window_minutes: minutes,
            remaining_percent: left,
            resets_at_unix_seconds: NOW + reset_minutes * 60,
        }
    }

    fn weekly(left: f64, reset_minutes: u64) -> AutoWindow {
        window("weekly", Some(10_080), left, reset_minutes)
    }

    fn session(left: f64, reset_minutes: u64) -> AutoWindow {
        window("session", Some(300), left, reset_minutes)
    }

    const FLOOR: WeeklyFloor = WeeklyFloor {
        percent: 5,
        source: FloorSource::Default,
    };

    fn decide(windows: &[AutoWindow]) -> AutoDecision {
        evaluate_auto(windows, &[], NOW, &DEFAULT_AUTO_SETTINGS, FLOOR).unwrap()
    }

    // A healthy weekly limit: 80% left with 50% of the week to go.
    fn healthy_weekly() -> AutoWindow {
        weekly(80.0, 5_040)
    }

    #[test]
    fn test_3_tight_weekly_defers_large_work_with_one_slot() {
        // left 0.30, time_left 0.60 (6,048 of 10,080 minutes).
        let decision = decide(&[weekly(30.0, 6_048), session(90.0, 100)]);
        assert_eq!(decision.state, AutoState::DeferLarge);
        assert_eq!(decision.allowed_slots, 1);
        assert_eq!(decision.task_size, "small");
        assert_eq!(decision.tier_bias, "lower");
        assert_eq!(decision.reason_code, "hive.usage-auto-defer-large");
        assert_eq!(decision.windows[0].pace, Pace::Tight);
    }

    #[test]
    fn test_4_plentiful_short_limit_allows_large_work() {
        let decision = decide(&[healthy_weekly(), session(70.0, 120)]);
        assert_eq!(decision.state, AutoState::LargeNow);
        assert_eq!(decision.allowed_slots, 3);
        assert_eq!(decision.task_size, "large");
    }

    #[test]
    fn test_5_low_short_limit_resetting_soon_waits_for_the_reset() {
        let decision = decide(&[healthy_weekly(), session(30.0, 20)]);
        assert_eq!(decision.state, AutoState::WaitReset);
        assert_eq!(decision.allowed_slots, 0);
        assert_eq!(
            decision.wait,
            Some(AutoWait {
                window: "session".to_owned(),
                until_unix_seconds: NOW + 20 * 60,
            })
        );
    }

    #[test]
    fn test_6a_low_tight_short_limit_allows_one_small_slot() {
        // 200 of 300 minutes left: time_left 0.67, left 0.30 is tight.
        let decision = decide(&[healthy_weekly(), session(30.0, 200)]);
        assert_eq!(decision.state, AutoState::SmallOnly);
        assert_eq!(decision.allowed_slots, 1);
        assert_eq!(decision.windows[1].pace, Pace::Tight);
    }

    #[test]
    fn test_6b_on_pace_boundary_short_limit_allows_two_small_slots() {
        // 60 of 300 minutes left: time_left 0.20, left 0.30 = time_left + m is on pace.
        let decision = decide(&[healthy_weekly(), session(30.0, 60)]);
        assert_eq!(decision.state, AutoState::SmallOnly);
        assert_eq!(decision.allowed_slots, 2);
        assert_eq!(decision.windows[1].pace, Pace::OnPace);
        assert_eq!(decision.windows[1].time_left, Some(0.2));
    }

    #[test]
    fn test_6c_documented_boundaries_are_exact() {
        // left = T_big is plentiful.
        assert_eq!(
            decide(&[healthy_weekly(), session(40.0, 200)]).state,
            AutoState::LargeNow
        );
        // A reset exactly T_soon minutes away is soon.
        assert_eq!(
            decide(&[healthy_weekly(), session(39.0, 30)]).state,
            AutoState::WaitReset
        );
        assert_eq!(
            decide(&[healthy_weekly(), session(39.0, 31)]).state,
            AutoState::SmallOnly
        );
        // Weekly left equal to the floor stops automatic work.
        let at_floor = decide(&[weekly(5.0, 100), session(90.0, 100)]);
        assert_eq!(at_floor.allowed_slots, 0);
        assert_eq!(at_floor.reason_code, "hive.usage-auto-weekly-floor");
        let above = decide(&[weekly(6.0, 100), session(90.0, 100)]);
        assert!(above.block.is_none());
        // The spare boundary: left exactly time_left + m is on pace, one point more is spare.
        assert_eq!(
            decide(&[weekly(60.0, 5_040), session(90.0, 100)]).windows[0].pace,
            Pace::OnPace
        );
        assert_eq!(
            decide(&[weekly(60.01, 5_040), session(90.0, 100)]).windows[0].pace,
            Pace::Spare
        );
        assert_eq!(
            decide(&[weekly(40.0, 5_040), session(90.0, 100)]).windows[0].pace,
            Pace::OnPace
        );
        assert_eq!(
            decide(&[weekly(39.99, 5_040), session(90.0, 100)]).windows[0].pace,
            Pace::Tight
        );
    }

    #[test]
    fn test_7_plan_without_a_short_limit_is_normal() {
        let decision = decide(&[healthy_weekly()]);
        assert_eq!(decision.state, AutoState::Normal);
        assert_eq!(decision.allowed_slots, 3);
        assert_eq!(decision.task_size, "normal");
    }

    #[test]
    fn test_8_tight_weekly_wins_over_a_plentiful_short_limit() {
        let decision = decide(&[weekly(20.0, 6_048), session(100.0, 299)]);
        assert_eq!(decision.state, AutoState::DeferLarge);
        assert_eq!(decision.allowed_slots, 1);
    }

    #[test]
    fn test_9_weekly_floor_stops_automatic_work_but_a_low_short_limit_has_no_floor() {
        let floor = decide(&[weekly(4.0, 100), session(90.0, 100)]);
        assert_eq!(floor.allowed_slots, 0);
        assert_eq!(floor.reason_code, "hive.usage-auto-weekly-floor");
        assert!(matches!(
            floor.block,
            Some(AutoBlock::WeeklyFloor {
                floor_percent: 5,
                ..
            })
        ));
        let short = decide(&[healthy_weekly(), session(4.0, 200)]);
        assert!(short.block.is_none());
        assert_eq!(short.state, AutoState::SmallOnly);
        assert_eq!(short.allowed_slots, 1);
    }

    #[test]
    fn test_12_per_provider_floor_values() {
        let windows = [weekly(30.0, 100), session(90.0, 100)];
        let with_floor = |percent| {
            evaluate_auto(
                &windows,
                &[],
                NOW,
                &DEFAULT_AUTO_SETTINGS,
                WeeklyFloor {
                    percent,
                    source: FloorSource::Tool,
                },
            )
            .unwrap()
        };
        assert!(with_floor(0).block.is_none());
        assert!(with_floor(5).block.is_none());
        assert_eq!(with_floor(30).allowed_slots, 0);
        // A zero floor still reports a used-up provider limit.
        let exhausted = evaluate_auto(
            &[weekly(0.0, 100)],
            &[],
            NOW,
            &DEFAULT_AUTO_SETTINGS,
            WeeklyFloor {
                percent: 0,
                source: FloorSource::Tool,
            },
        )
        .unwrap();
        assert_eq!(exhausted.reason_code, "hive.usage-auto-exhausted");
    }

    #[test]
    fn test_37_provider_exhaustion_is_reported_with_its_reset() {
        let decision = decide(&[healthy_weekly(), session(0.0, 90)]);
        assert_eq!(decision.allowed_slots, 0);
        assert_eq!(
            decision.block,
            Some(AutoBlock::Exhausted {
                window: "session".to_owned(),
                resets_at_unix_seconds: NOW + 90 * 60,
            })
        );
    }

    /// The user's own threshold holds automatic work on short limits and on limits of unknown
    /// length; a long limit has the weekly floor, and an earlier reason is kept.
    #[test]
    fn the_users_threshold_starts_no_automatic_work() {
        let short = [healthy_weekly(), session(20.0, 120)];
        assert_eq!(decide(&short).state, AutoState::SmallOnly);
        assert!(decide(&short).allowed_slots > 0);
        let held = decide(&short).hold_at_threshold(&short, Some(20), None);
        assert_eq!(held.allowed_slots, 0);
        assert_eq!(held.task_size, "none");
        assert_eq!(held.state, AutoState::SmallOnly);
        assert_eq!(held.reason_code, "hive.usage-auto-threshold");
        assert_eq!(
            held.block,
            Some(AutoBlock::Threshold {
                window: "session".to_owned(),
                remaining_percent: 20.0,
                floor_percent: 20,
                resets_at_unix_seconds: NOW + 120 * 60,
            })
        );
        for (five_hour, unknown_length) in [(Some(19), None), (None, None), (None, Some(99))] {
            let decision = decide(&short).hold_at_threshold(&short, five_hour, unknown_length);
            assert_eq!(decision, decide(&short));
        }
        let mut spend = window("provider", None, 15.0, 1_000);
        spend.quota_pool = Some("spend-limit".to_owned());
        let pools = [spend];
        let held = decide(&pools).hold_at_threshold(&pools, None, Some(20));
        assert_eq!(held.reason_code, "hive.usage-auto-threshold");
        // A used-up limit and a wait for the reset keep their own reason.
        let empty = [healthy_weekly(), session(0.0, 120)];
        assert_eq!(
            decide(&empty)
                .hold_at_threshold(&empty, Some(20), None)
                .reason_code,
            "hive.usage-auto-exhausted"
        );
        let soon = [healthy_weekly(), session(10.0, 20)];
        let waiting = decide(&soon).hold_at_threshold(&soon, Some(20), None);
        assert_eq!(waiting.reason_code, "hive.usage-auto-wait-reset");
        assert!(waiting.wait.is_some());
    }

    #[test]
    fn test_61_codex_thirty_day_limit_uses_its_real_length() {
        // 21,600 of 43,200 minutes left: time_left 0.50 (not 2.14 of a week).
        let decision = decide(&[window("weekly", Some(43_200), 50.0, 21_600)]);
        let long = &decision.windows[0];
        assert_eq!(long.length, "30-day");
        assert_eq!(long.cadence, Cadence::Long);
        assert_eq!(long.time_left, Some(0.5));
        assert_eq!(long.pace, Pace::OnPace);
    }

    #[test]
    fn unknown_length_limit_caps_slots_and_is_never_plentiful() {
        let mut spend = window("provider", None, 90.0, 1_000);
        spend.quota_pool = Some("spend-limit".to_owned());
        let decision = decide(&[healthy_weekly(), session(90.0, 100), spend]);
        assert_eq!(decision.state, AutoState::Normal);
        assert_eq!(decision.allowed_slots, 2);
        assert_eq!(decision.windows[2].pace, Pace::UnknownCadence);
        // Inside one pool the unknown length also caps a large-now answer.
        let decision = decide(&[
            healthy_weekly(),
            session(90.0, 100),
            window("other", Some(1_440), 90.0, 100),
        ]);
        assert_eq!(decision.state, AutoState::LargeNow);
        assert_eq!(decision.allowed_slots, 2);
    }

    #[test]
    fn several_provider_pools_answer_with_the_strictest() {
        let mut gemini = window("provider", Some(10_080), 20.0, 6_048);
        gemini.quota_pool = Some("gemini".to_owned());
        let mut third = window("provider", Some(10_080), 90.0, 6_048);
        third.quota_pool = Some("3p".to_owned());
        let decision = decide(&[third, gemini]);
        assert_eq!(decision.state, AutoState::DeferLarge);
        assert_eq!(decision.allowed_slots, 1);
    }

    fn pooled(mut window: AutoWindow, pool: &str) -> AutoWindow {
        window.quota_pool = Some(pool.to_owned());
        window
    }

    #[test]
    fn a_slot_tie_between_pools_takes_the_stricter_state() {
        // Pool a: large-now capped to 2 slots by a limit of unknown length.
        // Pool b: 30% of the short limit left, resetting in 60 minutes: small-only.
        let decision = decide(&[
            pooled(healthy_weekly(), "a"),
            pooled(session(90.0, 100), "a"),
            pooled(window("other", Some(1_440), 90.0, 100), "a"),
            pooled(healthy_weekly(), "b"),
            pooled(session(30.0, 60), "b"),
        ]);
        assert_eq!(decision.allowed_slots, 2);
        assert_eq!(decision.state, AutoState::SmallOnly);
        assert_eq!(decision.task_size, "small");
        // With the defaults, large-now (3) against normal (3) answers normal.
        let decision = decide(&[
            pooled(healthy_weekly(), "a"),
            pooled(session(90.0, 100), "a"),
            pooled(healthy_weekly(), "b"),
        ]);
        assert_eq!(decision.allowed_slots, 3);
        assert_eq!(decision.state, AutoState::Normal);
        assert_eq!(decision.task_size, "normal");
    }

    #[test]
    fn user_ceiling_and_unknown_slots_lower_every_state() {
        let settings = DEFAULT_AUTO_SETTINGS.with(&AutoOverrides {
            max_slots: Some(1),
            ..AutoOverrides::default()
        });
        let decision = evaluate_auto(
            &[healthy_weekly(), session(90.0, 100)],
            &[],
            NOW,
            &settings,
            FLOOR,
        )
        .unwrap();
        assert_eq!(decision.state, AutoState::LargeNow);
        assert_eq!(decision.allowed_slots, 1);
    }

    #[test]
    fn missing_or_invalid_measurements_are_unknown_never_plentiful() {
        assert_eq!(
            evaluate_auto(&[], &[], NOW, &DEFAULT_AUTO_SETTINGS, FLOOR),
            Err(AutoUnknown::NoWindows)
        );
        assert_eq!(
            evaluate_auto(
                &[healthy_weekly()],
                &["session", "weekly"],
                NOW,
                &DEFAULT_AUTO_SETTINGS,
                FLOOR
            ),
            Err(AutoUnknown::MissingWindow("session".to_owned()))
        );
        assert_eq!(
            evaluate_auto(
                &[weekly(f64::NAN, 100)],
                &[],
                NOW,
                &DEFAULT_AUTO_SETTINGS,
                FLOOR
            ),
            Err(AutoUnknown::InvalidValue("weekly".to_owned()))
        );
        assert_eq!(
            evaluate_auto(&[weekly(50.0, 0)], &[], NOW, &DEFAULT_AUTO_SETTINGS, FLOOR),
            Err(AutoUnknown::ResetPassed("weekly".to_owned()))
        );
    }

    #[test]
    fn test_11_settings_refuse_out_of_range_non_numbers_and_unknown_keys() {
        for (text, ok) in [
            (r#"{"pace_margin":0.1}"#, true),
            (r#"{"pace_margin":0.51}"#, false),
            (r#"{"pace_margin":0.105}"#, false),
            (r#"{"pace_margin":"0.1"}"#, false),
            (r#"{"large_task_floor":0.04}"#, false),
            (r#"{"large_task_floor":0.95}"#, true),
            (r#"{"reset_soon_minutes":0}"#, false),
            (r#"{"reset_soon_minutes":121}"#, false),
            (r#"{"weekly_floor_percent":100}"#, false),
            (r#"{"unknown_pace_slots":4}"#, false),
            (r#"{"max_slots":0}"#, false),
            (r#"{"max_slots":3}"#, true),
            (r#"{"slots":3}"#, false),
        ] {
            let parsed = serde_json::from_str::<AutoOverrides>(text)
                .map_err(|error| error.to_string())
                .and_then(|layer| layer.validate().map(|()| layer));
            assert_eq!(parsed.is_ok(), ok, "{text}");
        }
    }

    #[test]
    fn hundredths_round_trip_as_two_decimal_numbers() {
        let value: Hundredths = serde_json::from_str("0.4").unwrap();
        assert_eq!(value.get(), 40);
        assert_eq!(serde_json::to_string(&value).unwrap(), "0.4");
        assert_eq!(value.to_string(), "0.40");
        assert!(parse_hundredths(1.01).is_none());
        assert!(parse_hundredths(-0.0).is_some());
    }
}
