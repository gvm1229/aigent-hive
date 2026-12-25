//! Overclock (OV170-197, design `docs/plans/overclock-mode-design.md`): a switch that lifts the
//! orchestrator's worker count limits for a limited time.
//!
//! The switch is `.hive/runtime/orchestrator/overclock.json` in the main checkout; no file means
//! off. Each overclock writes one history file under `overclock-history/` when it starts and
//! fills its end fields when it ends. This module holds the record shapes and the pure
//! decisions; the CLI reads and writes them under the slot record's lock.
//!
//! Overclock lifts only count limits (the setting limit, `auto`'s pacing slot count, the
//! `relayed_max_slots` of relayed usage, `max_slots` and the constant 3). The usage monitor's limit, measurement-trust limits, the disk floor and model
//! limits stay. Nothing watches the switch: every command that reads it checks the end
//! conditions first and records the end it finds.

use serde::{Deserialize, Serialize};

/// The switch, relative to the main checkout.
pub const OVERCLOCK_FILE: &str = ".hive/runtime/orchestrator/overclock.json";
/// One history file per overclock, relative to the main checkout.
pub const OVERCLOCK_HISTORY_DIRECTORY: &str = ".hive/runtime/orchestrator/overclock-history";
/// The switch's name inside the slot record folder.
pub const SWITCH_NAME: &str = "overclock.json";
/// The history folder's name inside the slot record folder.
pub const HISTORY_NAME: &str = "overclock-history";
/// Default time limit: 4 hours.
pub const DEFAULT_LIMIT_SECONDS: u64 = 4 * 3_600;
/// Shortest time limit `--for` accepts: 10 minutes.
pub const MIN_LIMIT_SECONDS: u64 = 10 * 60;
/// Longest time limit `--for` accepts: 24 hours.
pub const MAX_LIMIT_SECONDS: u64 = 24 * 3_600;
/// The orchestrator's lease: overclock ends when nobody renews it for 30 minutes.
pub const LEASE_SECONDS: u64 = 30 * 60;
/// Recommended renewal interval: 10 minutes, so one missed wake-up does not end it.
pub const RENEW_EVERY_SECONDS: u64 = 10 * 60;
/// How far back the clock may read without ending overclock (OV170-311): a time sync sets a
/// clock back by seconds, while a larger step could stretch the time limit.
pub const CLOCK_SLACK_SECONDS: u64 = 30;
/// Only the user starts overclock (design "Skill 문구"); no agent path writes another value.
pub const STARTED_BY_USER: &str = "user";

/// Why an overclock ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndReason {
    TaskDone,
    UserOff,
    DiskFloor,
    UsageStop,
    TimeLimit,
    LeaseExpired,
    GenerationChanged,
    ClockChanged,
    StateDamaged,
}

impl EndReason {
    /// The seven conditions every `on` names, in the order the design lists them.
    pub const CONDITIONS: [Self; 7] = [
        Self::TaskDone,
        Self::UserOff,
        Self::DiskFloor,
        Self::UsageStop,
        Self::TimeLimit,
        Self::LeaseExpired,
        Self::GenerationChanged,
    ];

    /// Stable wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TaskDone => "task-done",
            Self::UserOff => "user-off",
            Self::DiskFloor => "disk-floor",
            Self::UsageStop => "usage-stop",
            Self::TimeLimit => "time-limit",
            Self::LeaseExpired => "lease-expired",
            Self::GenerationChanged => "generation-changed",
            Self::ClockChanged => "clock-changed",
            Self::StateDamaged => "state-damaged",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::TaskDone,
            Self::UserOff,
            Self::DiskFloor,
            Self::UsageStop,
            Self::TimeLimit,
            Self::LeaseExpired,
            Self::GenerationChanged,
            Self::ClockChanged,
            Self::StateDamaged,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == value)
    }

    /// The reason in plain words: (Korean, English).
    #[must_use]
    pub const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::TaskDone => ("작업 완료", "task done"),
            Self::UserOff => ("사용자의 끄기", "turned off by you"),
            Self::DiskFloor => ("디스크 여유 공간 부족", "low free disk space"),
            Self::UsageStop => ("자동 작업 제한", "automatic work limit"),
            Self::TimeLimit => ("시간 제한 경과", "time limit passed"),
            Self::LeaseExpired => ("지휘 세션 신호 끊김", "orchestrator stopped renewing"),
            Self::GenerationChanged => ("지휘 세션 교체", "orchestrator changed"),
            Self::ClockChanged => ("컴퓨터 시계 역행", "clock moved back"),
            Self::StateDamaged => ("기록 파일 손상", "record damaged"),
        }
    }
}

/// The lease the orchestrator renews.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub renewed_at: String,
    pub expires_at: String,
}

/// `overclock.json`: an overclock that is on.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Switch {
    pub schema_version: u8,
    pub id: String,
    pub state: String,
    pub started_at: String,
    pub expires_at: String,
    pub limit_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub generation: u32,
    pub lease: Lease,
    pub started_by: String,
    /// The setting limit when it started; `None` when the setting itself was "no limit".
    pub setting_cap: Option<u8>,
}

/// `overclock-history/<start>-<id>.json`: one overclock from start to end.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    pub schema_version: u8,
    pub id: String,
    pub started_at: String,
    pub limit_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub generation: u32,
    pub end_conditions: Vec<String>,
    pub ended_at: Option<String>,
    pub end_reason: Option<EndReason>,
    pub end_detail: Option<String>,
    pub peak_workers: u32,
}

/// Times of a switch as Unix seconds; `None` when a stored time is not Hive's UTC form.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SwitchTimes {
    pub started_at: u64,
    pub expires_at: u64,
    pub lease_renewed_at: u64,
    pub lease_expires_at: u64,
}

impl Switch {
    /// A new switch started at `now`.
    #[must_use]
    pub fn start(
        id: String,
        now: u64,
        limit_seconds: u64,
        task_id: Option<String>,
        generation: u32,
        setting_cap: Option<u8>,
    ) -> Self {
        let expires = now.saturating_add(limit_seconds);
        Self {
            schema_version: 1,
            id,
            state: "on".to_owned(),
            started_at: format_utc(now),
            expires_at: format_utc(expires),
            limit_seconds,
            task_id,
            generation,
            lease: Lease {
                renewed_at: format_utc(now),
                expires_at: format_utc(now.saturating_add(LEASE_SECONDS).min(expires)),
            },
            started_by: STARTED_BY_USER.to_owned(),
            setting_cap,
        }
    }

    /// Check the shape a damaged or hand-edited file could break.
    ///
    /// # Errors
    /// Names the first field that is wrong.
    pub fn times(&self) -> Result<SwitchTimes, String> {
        if self.schema_version != 1 {
            return Err(format!("schema_version {} is unknown", self.schema_version));
        }
        if self.state != "on" {
            return Err(format!("state {} is not on", self.state));
        }
        if self.started_by != STARTED_BY_USER {
            return Err(format!("started_by {} is not user", self.started_by));
        }
        if !(MIN_LIMIT_SECONDS..=MAX_LIMIT_SECONDS).contains(&self.limit_seconds) {
            return Err("limit_seconds is outside 10 minutes to 24 hours".to_owned());
        }
        let time = |name: &str, value: &str| {
            parse_utc(value).ok_or_else(|| format!("{name} is not a UTC time"))
        };
        let times = SwitchTimes {
            started_at: time("started_at", &self.started_at)?,
            expires_at: time("expires_at", &self.expires_at)?,
            lease_renewed_at: time("lease.renewed_at", &self.lease.renewed_at)?,
            lease_expires_at: time("lease.expires_at", &self.lease.expires_at)?,
        };
        if times.expires_at != times.started_at.saturating_add(self.limit_seconds) {
            return Err("expires_at does not match the time limit".to_owned());
        }
        if times.lease_expires_at > times.expires_at {
            return Err("the lease outlasts the time limit".to_owned());
        }
        Ok(times)
    }

    /// Renew the lease at `now`: 30 minutes, never past the time limit. A renewal before the
    /// recorded one changes nothing, so small steps back never add up past the slack.
    pub fn renew(&mut self, now: u64, expires_at: u64) {
        if parse_utc(&self.lease.renewed_at).is_some_and(|renewed| now < renewed) {
            return;
        }
        self.lease = Lease {
            renewed_at: format_utc(now),
            expires_at: format_utc(now.saturating_add(LEASE_SECONDS).min(expires_at)),
        };
    }
}

impl History {
    /// The history of a switch that just started.
    #[must_use]
    pub fn of(switch: &Switch, running: u32) -> Self {
        Self {
            schema_version: 1,
            id: switch.id.clone(),
            started_at: switch.started_at.clone(),
            limit_seconds: switch.limit_seconds,
            task_id: switch.task_id.clone(),
            generation: switch.generation,
            end_conditions: EndReason::CONDITIONS
                .iter()
                .map(|reason| reason.as_str().to_owned())
                .collect(),
            ended_at: None,
            end_reason: None,
            end_detail: None,
            peak_workers: running,
        }
    }
}

/// What the end check sees outside the switch.
#[derive(Clone, Debug, Default)]
pub struct Surroundings {
    /// The current generation; `None` when the slot record has none.
    pub generation: Option<u32>,
    /// `Some(detail)` when the `--task` work is finished.
    pub task_done: Option<String>,
    /// `Some(detail)` when the disk floor refuses new automatic work or cannot be measured.
    pub disk_stop: Option<String>,
    /// `Some(detail)` when the usage monitor lets no automatic work start.
    pub usage_stop: Option<String>,
}

/// The first end condition that holds at `now`, with its detail, or `None` while it stays on.
///
/// Order: a clock that moved back past [`CLOCK_SLACK_SECONDS`] first (every other time is
/// unreliable then), then the
/// orchestrator changing, the task finishing, the disk floor, the usage monitor, the time limit and
/// the lease.
#[must_use]
pub fn end_condition(
    switch: &Switch,
    times: SwitchTimes,
    now: u64,
    around: &Surroundings,
) -> Option<(EndReason, String)> {
    let latest = now.saturating_add(CLOCK_SLACK_SECONDS);
    if latest < times.started_at || latest < times.lease_renewed_at {
        return Some((
            EndReason::ClockChanged,
            format!(
                "the clock reads {} before the recorded {}",
                format_utc(now),
                if latest < times.started_at {
                    &switch.started_at
                } else {
                    &switch.lease.renewed_at
                }
            ),
        ));
    }
    if around.generation != Some(switch.generation) {
        return Some((
            EndReason::GenerationChanged,
            around.generation.map_or_else(
                || format!("generation {} has no successor record", switch.generation),
                |current| {
                    format!(
                        "generation {current} replaced generation {}",
                        switch.generation
                    )
                },
            ),
        ));
    }
    if let Some(detail) = &around.task_done {
        return Some((EndReason::TaskDone, detail.clone()));
    }
    if let Some(detail) = &around.disk_stop {
        return Some((EndReason::DiskFloor, detail.clone()));
    }
    if let Some(detail) = &around.usage_stop {
        return Some((EndReason::UsageStop, detail.clone()));
    }
    if now >= times.expires_at {
        return Some((
            EndReason::TimeLimit,
            format!("the time limit ended at {}", switch.expires_at),
        ));
    }
    if now >= times.lease_expires_at {
        return Some((
            EndReason::LeaseExpired,
            format!("the lease ended at {}", switch.lease.expires_at),
        ));
    }
    None
}

/// Parse `--for`: `<number>m` or `<number>h`, from 10 minutes to 24 hours.
///
/// # Errors
/// Says what is accepted; nothing is clamped silently.
pub fn parse_duration(value: &str) -> Result<u64, String> {
    let invalid =
        || format!("--for {value} is not a duration from 10m to 24h; use <number>m or <number>h");
    let (digits, unit) = value.split_at(value.len().saturating_sub(1));
    let factor = match unit {
        "m" => 60,
        "h" => 3_600,
        _ => return Err(invalid()),
    };
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let seconds = digits.parse::<u64>().map_err(|_| invalid())? * factor;
    if (MIN_LIMIT_SECONDS..=MAX_LIMIT_SECONDS).contains(&seconds) {
        Ok(seconds)
    } else {
        Err(invalid())
    }
}

/// `oc-20261217T0930Z-3f9a`: the start minute and four hex digits of `entropy`.
#[must_use]
pub fn new_id(now: u64, entropy: u16) -> String {
    format!("oc-{}-{entropy:04x}", compact_minute(now))
}

/// `20261217T0930Z-3f9a.json`: the history file of switch `id`.
#[must_use]
pub fn history_file_name(id: &str) -> String {
    format!("{}.json", id.strip_prefix("oc-").unwrap_or(id))
}

fn compact_minute(at: u64) -> String {
    let days = i64::try_from(at / 86_400).unwrap_or(0);
    let rest = at % 86_400;
    format!(
        "{}T{:02}{:02}Z",
        crate::workspace::civil_date(days).replace('-', ""),
        rest / 3_600,
        rest % 3_600 / 60
    )
}

/// `2026-12-17T09:30:00Z`.
#[must_use]
pub fn format_utc(at: u64) -> String {
    let days = i64::try_from(at / 86_400).unwrap_or(0);
    let rest = at % 86_400;
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        crate::workspace::civil_date(days),
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// Read Hive's own UTC form back; anything else is `None`.
#[must_use]
pub fn parse_utc(value: &str) -> Option<u64> {
    let bytes = value.as_bytes();
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = value.get(range)?;
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    if second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let at = u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second).ok()?;
    (format_utc(at) == value).then_some(at)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_797_500_000;

    fn switch() -> Switch {
        Switch::start(
            new_id(START, 0x3f9a),
            START,
            DEFAULT_LIMIT_SECONDS,
            None,
            4,
            Some(3),
        )
    }

    fn around() -> Surroundings {
        Surroundings {
            generation: Some(4),
            ..Surroundings::default()
        }
    }

    fn end(switch: &Switch, now: u64, around: &Surroundings) -> Option<EndReason> {
        end_condition(switch, switch.times().unwrap(), now, around).map(|(reason, _)| reason)
    }

    #[test]
    fn utc_times_round_trip_and_reject_other_forms() {
        for at in [0, START, START + 86_399, 4_102_444_800] {
            assert_eq!(parse_utc(&format_utc(at)), Some(at));
        }
        assert_eq!(format_utc(1_797_500_000), "2026-12-17T09:33:20Z");
        for value in [
            "2026-12-17 08:53:20Z",
            "2026-12-17T08:53:20+00:00",
            "2026-02-30T00:00:00Z",
            "2026-12-17T24:00:00Z",
            "abc",
        ] {
            assert_eq!(parse_utc(value), None, "{value}");
        }
    }

    #[test]
    fn durations_accept_ten_minutes_to_a_day_and_nothing_else() {
        assert_eq!(parse_duration("10m"), Ok(600));
        assert_eq!(parse_duration("4h"), Ok(DEFAULT_LIMIT_SECONDS));
        assert_eq!(parse_duration("24h"), Ok(MAX_LIMIT_SECONDS));
        assert_eq!(parse_duration("1440m"), Ok(MAX_LIMIT_SECONDS));
        for value in [
            "25h",
            "5m",
            "9m",
            "abc",
            "",
            "h",
            "4",
            "-4h",
            "4H",
            "99999999h",
        ] {
            assert!(parse_duration(value).is_err(), "{value}");
        }
    }

    #[test]
    fn a_new_switch_has_a_lease_inside_its_time_limit() {
        let switch = switch();
        let times = switch.times().unwrap();
        assert_eq!(times.expires_at, START + DEFAULT_LIMIT_SECONDS);
        assert_eq!(times.lease_expires_at, START + LEASE_SECONDS);
        assert_eq!(switch.started_by, "user");
        assert_eq!(switch.id, "oc-20261217T0933Z-3f9a");
        assert_eq!(history_file_name(&switch.id), "20261217T0933Z-3f9a.json");
        let short = Switch::start("oc-x".to_owned(), START, MIN_LIMIT_SECONDS, None, 1, None);
        assert_eq!(
            short.times().unwrap().lease_expires_at,
            START + MIN_LIMIT_SECONDS
        );
    }

    #[test]
    fn renewal_never_passes_the_time_limit() {
        let mut switch = switch();
        let times = switch.times().unwrap();
        switch.renew(times.expires_at - 60, times.expires_at);
        assert_eq!(
            switch.times().unwrap().lease_expires_at,
            times.expires_at,
            "OC-6"
        );
    }

    /// OV170-311: many small steps back must not add up to a longer lease.
    #[test]
    fn a_renewal_never_moves_the_recorded_time_back() {
        let mut switch = switch();
        let expires = switch.times().unwrap().expires_at;
        switch.renew(START + 600, expires);
        let latest = switch.lease.clone();
        switch.renew(START + 600 - CLOCK_SLACK_SECONDS, expires);
        assert_eq!(switch.lease, latest);
    }

    #[test]
    fn each_end_condition_is_found() {
        let switch = switch();
        assert_eq!(end(&switch, START + 60, &around()), None);
        assert_eq!(end(&switch, START - CLOCK_SLACK_SECONDS, &around()), None);
        assert_eq!(
            end(&switch, START - CLOCK_SLACK_SECONDS - 1, &around()),
            Some(EndReason::ClockChanged)
        );
        let mut renewed = switch.clone();
        renewed.renew(START + 600, START + DEFAULT_LIMIT_SECONDS);
        assert_eq!(
            end(&renewed, START + 300, &around()),
            Some(EndReason::ClockChanged)
        );
        assert_eq!(
            end(
                &switch,
                START + 60,
                &Surroundings {
                    generation: Some(5),
                    ..around()
                }
            ),
            Some(EndReason::GenerationChanged)
        );
        for (surroundings, reason) in [
            (
                Surroundings {
                    task_done: Some("done".to_owned()),
                    ..around()
                },
                EndReason::TaskDone,
            ),
            (
                Surroundings {
                    disk_stop: Some("9%".to_owned()),
                    ..around()
                },
                EndReason::DiskFloor,
            ),
            (
                Surroundings {
                    usage_stop: Some("wait-reset".to_owned()),
                    ..around()
                },
                EndReason::UsageStop,
            ),
        ] {
            assert_eq!(end(&switch, START + 60, &surroundings), Some(reason));
        }
        assert_eq!(
            end(&switch, START + LEASE_SECONDS, &around()),
            Some(EndReason::LeaseExpired)
        );
        let mut late = switch.clone();
        late.renew(
            START + DEFAULT_LIMIT_SECONDS - 60,
            START + DEFAULT_LIMIT_SECONDS,
        );
        assert_eq!(
            end(&late, START + DEFAULT_LIMIT_SECONDS, &around()),
            Some(EndReason::TimeLimit)
        );
    }

    #[test]
    fn damaged_or_edited_switches_are_refused() {
        let mut edited = switch();
        edited.started_by = "agent".to_owned();
        assert!(edited.times().is_err());
        let mut longer = switch();
        longer.limit_seconds = MAX_LIMIT_SECONDS + 1;
        assert!(longer.times().is_err());
        let mut lease = switch();
        lease.lease.expires_at = format_utc(START + DEFAULT_LIMIT_SECONDS + 1);
        assert!(lease.times().is_err());
        let text = r#"{"schema_version":1,"id":"x","state":"on","extra":1}"#;
        assert!(serde_json::from_str::<Switch>(text).is_err());
    }

    #[test]
    fn every_condition_has_words_and_a_wire_name() {
        assert_eq!(EndReason::CONDITIONS.len(), 7);
        for reason in [EndReason::ClockChanged, EndReason::StateDamaged]
            .into_iter()
            .chain(EndReason::CONDITIONS)
        {
            assert_eq!(EndReason::parse(reason.as_str()), Some(reason));
            let (ko, en) = reason.words();
            assert!(!ko.is_empty() && !en.is_empty());
        }
    }
}
