//! The three loop floors and the `auto-wait-reset` pause (OV170-167).
//!
//! A loop applies up to three floors that never replace each other (design "한도 길이와 세
//! 가지 하한"): the loop budget's `usage_floor_percent` on every measured limit, the `auto`
//! weekly floor on long limits, and a project threshold (in `auto` it raises the weekly floor;
//! in `hard-cap` it raises the stop threshold on every limit). The strictest one applies and
//! the pause names it. A pause resumes once every limit is at or above min(floor + 5, 100).

use super::{UsageReading, USAGE_RESUME_MARGIN};
use serde::{Deserialize, Serialize};

/// Which floor a loop applies.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FloorKind {
    /// The loop budget's `usage_floor_percent`, on every measured limit.
    LoopBudget,
    /// A project threshold (`hive usage threshold --target`).
    ProjectThreshold,
    /// The `auto` weekly floor (`usage_guard.auto.weekly_floor_percent`), long limits only.
    WeeklyFloor,
}

impl FloorKind {
    /// Stable wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LoopBudget => "loop-budget",
            Self::ProjectThreshold => "project-threshold",
            Self::WeeklyFloor => "weekly-floor",
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// One floor in force for a loop.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopFloor {
    pub kind: FloorKind,
    /// Remaining percent at or below which the loop stops.
    pub percent: u8,
    /// Applies to long limits (`weekly`, which also holds Codex's 30-day limit) only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub long_only: bool,
}

impl LoopFloor {
    /// The loop budget's own floor, which every loop has.
    #[must_use]
    pub const fn loop_budget(percent: u8) -> Self {
        Self {
            kind: FloorKind::LoopBudget,
            percent,
            long_only: false,
        }
    }

    /// Whether this floor applies to the named window.
    #[must_use]
    pub fn applies_to(&self, window: &str) -> bool {
        !self.long_only || window == "weekly"
    }
}

/// The floor a pause met, shown with the pause.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BindingFloor {
    pub kind: FloorKind,
    pub percent: u8,
}

/// Why a loop is paused until usage recovers.
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PauseReason {
    /// A floor was met (OV170-008). Records written before 0.17.0 carry no reason and mean this.
    #[default]
    UsageFloor,
    /// `auto` answered `wait-reset`: the 5-hour limit is low and resets soon (OV170-167).
    AutoWaitReset,
}

impl PauseReason {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub(super) const fn is_usage_floor(&self) -> bool {
        matches!(self, Self::UsageFloor)
    }
}

/// The fresh `auto` answer a reset-wait resume needs. The caller computes it from the usage
/// monitor; this module performs no I/O.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum AutoGate {
    /// No `auto` answer was computed for this check.
    NotEvaluated,
    /// The `auto` state could not be computed; the reason says why.
    Unknown(String),
    /// `auto` still holds automatic work back (`wait-reset` or a block); the reason says why.
    Holding(String),
    /// `auto` allows automatic work again.
    Clear,
}

/// The strictest floor for one window: the highest percent; a tie keeps the list order.
#[must_use]
pub fn strictest_floor<'a>(floors: &'a [LoopFloor], window: &str) -> Option<&'a LoopFloor> {
    floors.iter().filter(|floor| floor.applies_to(window)).fold(
        None,
        |best: Option<&LoopFloor>, floor| match best {
            Some(best) if best.percent >= floor.percent => Some(best),
            _ => Some(floor),
        },
    )
}

/// Remaining percent a limit needs before a floor pause resumes: min(floor + 5, 100). The
/// comparison is "at or above", so floors 95–99 resume only right after a reset (100%).
#[must_use]
pub fn resume_needed_percent(floor: u8) -> f64 {
    (f64::from(floor) + USAGE_RESUME_MARGIN).min(100.0)
}

/// Readings at or under their strictest floor, with that floor.
#[must_use]
pub fn floor_hits<'a>(
    readings: &'a [UsageReading],
    floors: &[LoopFloor],
) -> Vec<(&'a UsageReading, LoopFloor)> {
    readings
        .iter()
        .filter_map(|reading| {
            strictest_floor(floors, &reading.window)
                .filter(|floor| reading.remaining_percent <= f64::from(floor.percent))
                .map(|floor| (reading, *floor))
        })
        .collect()
}

/// The floor to name for a pause: the strictest among the floors met.
#[must_use]
pub fn binding_floor(hits: &[LoopFloor]) -> Option<BindingFloor> {
    strictest_floor(hits, "weekly").map(|floor| BindingFloor {
        kind: floor.kind,
        percent: floor.percent,
    })
}
