//! What to do now and what to put off, said to the person (OV170-257, ADR-0032).
//!
//! The `auto` judgment limits only Hive's own automatic work. For the person it is advice in one
//! or two sentences: what is left, the work size that fits now, the reset time, and that work
//! they asked for goes on. Without a current value there is no advice.

use super::auto_mode::{judge_measured, required_windows, AutoView};
use crate::usage_tools::reading::{Limit, ToolReading};
use crate::user_setup::{SelectedHost, UsageMonitorPreferences};
use hive_core::usage_policy::auto::{
    AutoBlock, AutoDecision, AutoState, AutoWindow, Cadence, Pace, WindowEvaluation,
    DEFAULT_AUTO_SETTINGS,
};
use hive_core::usage_policy::UNKNOWN_RESET_UNIX_SECONDS;

const WEEK_MINUTES: u32 = 10_080;
const MONTH_MINUTES: u32 = 43_200;
/// Hosts round a reset time; a weekly reset further away than this belongs to a 30-day limit.
const RESET_SLACK_SECONDS: u64 = 5 * 60;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Recommendation {
    /// The judgment the advice stands for.
    pub(crate) state: AutoState,
    /// The remaining amount and the work size that fits now.
    advice: String,
    /// The reset time, relative to now; `None` when the source does not say.
    reset: Option<String>,
    exhausted: bool,
    korean: bool,
}

impl Recommendation {
    /// The whole notice.
    pub(crate) fn line(&self) -> String {
        let goes_on = self.goes_on();
        match (&self.reset, self.korean) {
            (Some(reset), true) => format!("{} 초기화는 {reset}이고, {goes_on}", self.advice),
            (Some(reset), false) => format!("{} It resets {reset}, and {goes_on}", self.advice),
            (None, _) => self.without_reset(),
        }
    }

    /// The two short lines of a Discord notice, whose other lines hold the numbers (OV170-373).
    pub(crate) const fn short(&self) -> crate::usage_notice::Advice {
        let hint = match (self.state, self.korean) {
            (AutoState::LargeNow, true) => "지금 큰 작업 추천",
            (AutoState::LargeNow, false) => "Good time for large work",
            (AutoState::Normal, true) => "평소대로 작업 추천",
            (AutoState::Normal, false) => "Work as usual",
            (AutoState::SmallOnly, true) => "작은 작업부터 추천",
            (AutoState::SmallOnly, false) => "Start with small work",
            (AutoState::DeferLarge, true) => "큰 작업은 미루고 작은 작업만 추천",
            (AutoState::DeferLarge, false) => "Put off large work, do only small work",
            (AutoState::WaitReset, true) => "급하지 않은 작업은 초기화 뒤에 추천",
            (AutoState::WaitReset, false) => "Leave work that is not urgent until the reset",
        };
        let goes_on = match (self.exhausted, self.korean) {
            (false, true) => "시키신 일은 계속 진행",
            (false, false) => "Work you asked for goes on",
            (true, true) => "Hive는 시키신 일을 멈추지 않음, 앱이 멈출 수 있음",
            (true, false) => "Hive does not stop work you asked for, but the app may",
        };
        crate::usage_notice::Advice { hint, goes_on }
    }

    /// The advice without a reset time.
    fn without_reset(&self) -> String {
        let goes_on = self.goes_on();
        if self.korean {
            return format!("{} {goes_on}", self.advice);
        }
        let (first, rest) = goes_on.split_at(1);
        format!("{} {}{rest}", self.advice, first.to_uppercase())
    }

    const fn goes_on(&self) -> &'static str {
        match (self.exhausted, self.korean) {
            (false, true) => "시키신 일은 그대로 진행합니다.",
            (false, false) => "work you asked for goes on as it is.",
            (true, true) => "Hive는 시키신 일을 멈추지 않지만 앱이 멈출 수 있습니다.",
            (true, false) => "work you asked for is not stopped by Hive, but the app may stop it.",
        }
    }
}

/// The judgment to advise on and the limit that decided it. A limit at the user's line is never
/// answered with "large work now", whatever its pace. `five_hour_line` is the user's 5-hour line.
fn deciding(
    decision: &AutoDecision,
    five_hour_line: Option<u8>,
) -> Option<(AutoState, &WindowEvaluation)> {
    let lowest = |wanted: &dyn Fn(&WindowEvaluation) -> bool| {
        decision
            .windows
            .iter()
            .filter(|window| wanted(window))
            .min_by(|one, other| one.left.total_cmp(&other.left))
    };
    let named = |name: &str| lowest(&|window| window.name == name);
    let large = f64::from(DEFAULT_AUTO_SETTINGS.large_task_floor.get()) / 100.0;
    let state = match &decision.block {
        Some(AutoBlock::Exhausted { window, .. }) => {
            return Some((AutoState::WaitReset, named(window)?))
        }
        Some(AutoBlock::WeeklyFloor { window, .. }) => {
            let long = named(window)?;
            // Both limits are at the user's lines and the long one still has room for large work:
            // the tighter limit speaks (OV170-373).
            let tighter = lowest(&|window| window.cadence == Cadence::Short).filter(|short| {
                long.left >= large
                    && short.left < long.left
                    && five_hour_line.is_some_and(|line| short.left * 100.0 <= f64::from(line))
                    && matches!(
                        decision.state,
                        AutoState::LargeNow | AutoState::Normal | AutoState::SmallOnly
                    )
            });
            return Some(tighter.map_or((AutoState::DeferLarge, long), |short| {
                (AutoState::SmallOnly, short)
            }));
        }
        Some(AutoBlock::Threshold { window, .. })
            if matches!(decision.state, AutoState::LargeNow | AutoState::Normal) =>
        {
            return Some((AutoState::SmallOnly, named(window)?))
        }
        // "Large work now" rests on the short limit, so a longer one with too little left for
        // large work takes it back (OV170-318).
        _ if decision.state == AutoState::LargeNow
            && lowest(&|window| window.cadence != Cadence::Short)
                .is_some_and(|window| window.left < large) =>
        {
            AutoState::Normal
        }
        _ => decision.state,
    };
    let window = match state {
        AutoState::DeferLarge => {
            lowest(&|window| window.cadence == Cadence::Long && window.pace == Pace::Tight)
        }
        AutoState::WaitReset => decision.wait.as_ref().and_then(|wait| {
            lowest(&|window| {
                window.name == wait.window
                    && window.resets_at_unix_seconds == wait.until_unix_seconds
            })
        }),
        // The tighter limit speaks, short or long.
        AutoState::LargeNow | AutoState::Normal => lowest(&|_| true),
        AutoState::SmallOnly => lowest(&|window| window.cadence == Cadence::Short),
    }?;
    Some((state, window))
}

/// The name of a limit in a sentence.
pub(super) fn label(name: &str, minutes: Option<u32>, korean: bool) -> &'static str {
    match (name, minutes, korean) {
        ("session", _, true) => "5시간 한도",
        ("session", _, false) => "5-hour limit",
        ("weekly", Some(MONTH_MINUTES), true) => "30일 한도",
        ("weekly", Some(MONTH_MINUTES), false) => "30-day limit",
        ("weekly", _, true) => "주간 한도",
        ("weekly", _, false) => "weekly limit",
        (_, _, true) => "사용 한도",
        (_, _, false) => "usage limit",
    }
}

fn after(seconds: u64, korean: bool) -> String {
    let minutes = seconds.div_ceil(60);
    let (count, ko, en) = if minutes < 60 {
        (minutes, "분", "minute")
    } else if minutes < 48 * 60 {
        ((minutes + 30) / 60, "시간", "hour")
    } else {
        ((minutes + 12 * 60) / (24 * 60), "일", "day")
    };
    if korean {
        format!("약 {count}{ko} 뒤")
    } else {
        format!("in about {count} {en}{}", if count == 1 { "" } else { "s" })
    }
}

/// The advice for one judgment. `None` when the limit that decided it has no known reset time
/// and no measured line was reached: its pace is then a guess.
pub(crate) fn recommend(
    decision: &AutoDecision,
    five_hour_line: Option<u8>,
    now: u64,
    korean: bool,
) -> Option<Recommendation> {
    let (state, window) = deciding(decision, five_hour_line)?;
    let known_reset = window.resets_at_unix_seconds < UNKNOWN_RESET_UNIX_SECONDS.unsigned_abs();
    if !known_reset && decision.block.is_none() {
        return None;
    }
    let exhausted = matches!(decision.block, Some(AutoBlock::Exhausted { .. }));
    let label = label(&window.name, window.window_minutes, korean);
    let left = crate::usage_notice::percent(window.left * 100.0);
    let fast = window.pace == Pace::Tight && decision.block.is_none();
    let advice = match (state, korean) {
        (_, true) if exhausted => format!("{label}를 다 썼으니 급하지 않은 작업은 초기화 뒤에 하시는 것이 좋습니다."),
        (_, false) if exhausted => format!("The {label} is used up, so leave work that is not urgent until after the reset."),
        (AutoState::LargeNow, true) => format!("{label}가 {left}% 남았으니 지금 큰 작업을 하시기 좋습니다."),
        (AutoState::LargeNow, false) => format!("The {label} has {left}% left, so now is a good time for large work."),
        (AutoState::Normal, true) => format!("{label}가 {left}% 남았으니 평소대로 작업하시면 됩니다."),
        (AutoState::Normal, false) => format!("The {label} has {left}% left, so work as usual."),
        (AutoState::SmallOnly, true) => format!("{label}가 {left}%만 남았으니 작은 작업부터 하시는 것이 좋습니다."),
        (AutoState::SmallOnly, false) => format!("The {label} has only {left}% left, so start with small work."),
        (AutoState::DeferLarge, true) if fast => format!("{label}가 {left}% 남았고 빨리 줄고 있으니 큰 작업은 미루고 작은 작업만 하시는 것이 좋습니다."),
        (AutoState::DeferLarge, false) if fast => format!("The {label} has {left}% left and is going down fast, so put off large work and do only small work."),
        (AutoState::DeferLarge, true) => format!("{label}가 {left}%만 남았으니 큰 작업은 미루고 작은 작업만 하시는 것이 좋습니다."),
        (AutoState::DeferLarge, false) => format!("The {label} has only {left}% left, so put off large work and do only small work."),
        (AutoState::WaitReset, true) => format!("{label}가 {left}%만 남았고 곧 초기화되니 급하지 않은 작업은 그 뒤에 하시는 것이 좋습니다."),
        (AutoState::WaitReset, false) => format!("The {label} has only {left}% left and resets soon, so leave work that is not urgent until then."),
    };
    Some(Recommendation {
        state,
        advice,
        reset: known_reset
            .then(|| after(window.resets_at_unix_seconds.saturating_sub(now), korean)),
        exhausted,
        korean,
    })
}

/// The advice for one tool's stored reading. A missing or old reading, a limit without a current
/// reset time or a limit this host should report but did not gives none.
pub(crate) fn recommend_reading(
    prefs: &UsageMonitorPreferences,
    tool: SelectedHost,
    reading: Option<&ToolReading>,
    now: u64,
    korean: bool,
) -> Option<Recommendation> {
    let reading = reading
        .filter(|reading| prefs.projection_enabled() && prefs.advice_on() && !reading.stale(now))?;
    let view = AutoView::from_preferences(prefs, tool.as_str(), None, None);
    let mut windows = Vec::new();
    for limit in Limit::ALL {
        let Some(value) = reading.limit(limit) else {
            continue;
        };
        if limit == Limit::FiveHour && view.five_hour_limit == Some(false) {
            continue;
        }
        let resets_at = value.resets_at_unix_seconds;
        if resets_at <= now {
            return None;
        }
        let (name, minutes) = match limit {
            Limit::FiveHour => ("session", 300),
            // The reading keeps no length; only a far reset shows a 30-day limit.
            Limit::Weekly
                if resets_at - now > u64::from(WEEK_MINUTES) * 60 + RESET_SLACK_SECONDS =>
            {
                ("weekly", MONTH_MINUTES)
            }
            Limit::Weekly => ("weekly", WEEK_MINUTES),
        };
        windows.push(AutoWindow {
            name: name.to_owned(),
            quota_pool: None,
            window_minutes: Some(minutes),
            remaining_percent: value.remaining_percent,
            resets_at_unix_seconds: resets_at,
        });
    }
    let required = required_windows(tool.as_str(), view.five_hour_limit);
    recommend(
        &judge_measured(&view, &windows, &required, now).ok()?,
        view.five_hour_threshold,
        now,
        korean,
    )
}

#[cfg(test)]
#[path = "recommend_tests.rs"]
mod tests;
