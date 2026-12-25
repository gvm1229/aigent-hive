//! Periodic knowledge optimization (OV170-076 S12, decisions 8, 29 and 30).
//!
//! Optimization comes back without anyone remembering it and without a resident process: a
//! small state file keeps the cleanup period the user chose (one week by default), the day the
//! last optimization ran and the day the last reminder was shown. Session start and the daily
//! update check show one "knowledge optimization is due" line at most once a day. The questions
//! of a run are asked together, in that run, never in ordinary sessions (decision 29). A broken
//! state file shows nothing and is written again by the next optimization.

use super::{optional, parse_options, success, KnowledgeResult, Path, WikiError};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Schedule state, relative to the user root.
pub(super) const SCHEDULE_RELATIVE: &str = ".hive/state/knowledge-optimize/schedule.json";

/// How often optimization is due (decision 29: the only choice the user makes).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Period {
    /// Every week (default, recommended).
    #[default]
    Weekly,
    /// Every two weeks.
    Biweekly,
    /// Every month (30 days).
    Monthly,
    /// No reminder; optimization runs only when the user asks for it.
    Off,
}

impl Period {
    fn days(self) -> Option<i64> {
        match self {
            Self::Weekly => Some(7),
            Self::Biweekly => Some(14),
            Self::Monthly => Some(30),
            Self::Off => None,
        }
    }

    fn parse(value: &str) -> Result<Self, WikiError> {
        match value {
            "weekly" => Ok(Self::Weekly),
            "biweekly" => Ok(Self::Biweekly),
            "monthly" => Ok(Self::Monthly),
            "off" => Ok(Self::Off),
            _ => Err(WikiError::InvalidInput(
                "--period takes weekly, biweekly, monthly or off".to_owned(),
            )),
        }
    }
}

/// The schedule state file.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Schedule {
    pub(super) schema_version: u32,
    #[serde(default)]
    pub(super) period: Period,
    /// Whether the user answered the period question; an existing install keeps the default
    /// without being asked after an update.
    #[serde(default)]
    pub(super) chosen: bool,
    /// Day counting starts when no optimization has run yet, `YYYY-MM-DD`.
    pub(super) since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_claims: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_plan_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) notified_on: Option<String>,
}

/// Read the schedule. `Err` means the file exists but is broken.
fn load(user_root: &Path) -> Result<Option<Schedule>, ()> {
    let path = user_root.join(SCHEDULE_RELATIVE);
    match std::fs::metadata(&path) {
        Err(_) => return Ok(None),
        Ok(metadata) if metadata.len() > 64 * 1024 => return Err(()),
        Ok(_) => {}
    }
    let bytes = std::fs::read(&path).map_err(|_| ())?;
    serde_json::from_slice::<Schedule>(&bytes)
        .ok()
        .filter(|schedule| schedule.schema_version == 1 && schedule.since.len() == 10)
        .map(Some)
        .ok_or(())
}

/// U3 corpus test entry: reads the schedule with [`load`]; returns its `schema_version`.
#[cfg(test)]
pub(super) fn reads_schedule(user_root: &Path) -> Result<u32, String> {
    match load(user_root) {
        Ok(Some(schedule)) => Ok(schedule.schema_version),
        Ok(None) => Err(format!("{SCHEDULE_RELATIVE} is missing")),
        Err(()) => Err(format!("{SCHEDULE_RELATIVE} is broken")),
    }
}

fn save(user_root: &Path, schedule: &Schedule) -> Result<(), WikiError> {
    super::optimize_apply::write_json(
        &user_root.join(SCHEDULE_RELATIVE),
        schedule,
        "knowledge optimization schedule",
    )
}

fn fresh(today: &str) -> Schedule {
    Schedule {
        schema_version: 1,
        since: today.to_owned(),
        ..Schedule::default()
    }
}

/// Whether optimization is due on `today`, and since which day it is counted.
fn is_due(schedule: &Schedule, today: &str) -> bool {
    let Some(days) = schedule.period.days() else {
        return false;
    };
    let from = schedule.last_run.as_deref().unwrap_or(&schedule.since);
    match (
        super::lifetime::days_from_civil(from),
        super::lifetime::days_from_civil(today),
    ) {
        (Some(from), Some(today)) => today - from >= days,
        _ => false,
    }
}

/// The reminder line for session start or the update check, at most once a day. Starts the
/// count on first use; a broken state file shows nothing.
pub(super) fn reminder(user_root: &Path, today: &str) -> Option<String> {
    let mut schedule = match load(user_root) {
        Ok(Some(schedule)) => schedule,
        Ok(None) => {
            if user_root.join(".hive/knowledge").is_dir() {
                let _ = save(user_root, &fresh(today));
            }
            return None;
        }
        Err(()) => return None,
    };
    if !is_due(&schedule, today) || schedule.notified_on.as_deref() == Some(today) {
        return None;
    }
    schedule.notified_on = Some(today.to_owned());
    save(user_root, &schedule).ok()?;
    Some(REMINDER.to_owned())
}

/// What the agent does when optimization is due (S12 run order).
pub(super) const REMINDER: &str = "Hive knowledge optimization is due (the cleanup period the user chose has passed). First finish what the user asked in this session; then, at the end of that response and unless the usage monitor has stopped work, run it as one batch: `hive knowledge optimize plan --user-root <home> --output json`, then `optimize apply --plan-digest <digest>` (safe items apply at once), then ask every review decision of `plan.groups` together as choice questions in one round, most likely conflicts first, then `optimize adopt` for the approved draft, and report the result as an Apollon call. In a session with no user request (started by another session or an automated run) nobody can answer, so skip it. If usage monitor has stopped work, leave it for the next session.";

/// Korean form of [`REMINDER`].
pub(super) const REMINDER_KO: &str = "Hive 지식 정리 기한 도래(사용자가 고른 정리 주기 경과). 먼저 이 세션에서 사용자가 시킨 일을 끝내고, 그 응답의 끝에서 사용량 모니터가 작업을 멈추지 않았다면 한 번에 실행: `hive knowledge optimize plan --user-root <home> --output json` 다음 `optimize apply --plan-digest <digest>`(안전 항목 즉시 적용), 그다음 `plan.groups`의 검토 결정을 진짜 충돌 가능성 높은 묶음부터 한 번에 선택형 질문으로 묻고, 승인한 제안본은 `optimize adopt`, 결과는 하위 기능 Apollon 호출 형식으로 보고. 사용자 요청이 없는 세션(다른 세션이 시작한 세션, 자동 실행)은 답할 사람이 없으니 넘김. 사용량 모니터가 작업을 멈췄으면 다음 세션으로 미룸.";

/// Record a finished optimization run.
pub(super) fn record_run(user_root: &Path, today: &str, claims: usize, plan_digest: &str) {
    let mut schedule = match load(user_root) {
        Ok(Some(schedule)) => schedule,
        // A missing or broken file is written again by the run (S12 recovery).
        _ => fresh(today),
    };
    schedule.last_run = Some(today.to_owned());
    schedule.last_claims = Some(claims);
    schedule.last_plan_digest = Some(plan_digest.to_owned());
    let _ = save(user_root, &schedule);
}

/// The setup offer: the period question, asked once (decision 29).
pub(super) fn setup_offer(user_root: &Path) -> serde_json::Value {
    let schedule = load(user_root).ok().flatten();
    let command = "hive knowledge optimize schedule --user-root <home> --period";
    json!({
        "question_pending": !schedule.as_ref().is_some_and(|schedule| schedule.chosen),
        "period": schedule.map_or_else(Period::default, |schedule| schedule.period),
        "choices": [
            {"id": "weekly", "recommended": true, "command": format!("{command} weekly"),
             "effect": "reminds at session start once a week; small batches of cleanup questions"},
            {"id": "biweekly", "recommended": false, "command": format!("{command} biweekly"),
             "effect": "every two weeks; fewer reminders, more questions in one round"},
            {"id": "monthly", "recommended": false, "command": format!("{command} monthly"),
             "effect": "every 30 days; old or conflicting memories stay longer before cleanup"},
            {"id": "off", "recommended": false, "command": format!("{command} off"),
             "effect": "no reminder; cleanup runs only when you ask, and the plan still shows how many candidates wait"},
        ],
    })
}

/// `hive knowledge optimize schedule`: show or set the cleanup period.
pub(super) fn run(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(arguments, &["--user-root", "--period"])?;
    let user_root = super::resolve_user_root_option(&options)?;
    let today = super::lifetime::today();
    let mut schedule = match load(&user_root) {
        Ok(Some(schedule)) => schedule,
        _ => fresh(&today),
    };
    let mut changed = Vec::new();
    if let Some(period) = optional(&options, "--period") {
        schedule.period = Period::parse(period)?;
        schedule.chosen = true;
        save(&user_root, &schedule)?;
        changed.push(SCHEDULE_RELATIVE.to_owned());
    }
    let digest = hive_core::sha256_digest(
        &serde_json::to_vec(&schedule).map_err(|error| WikiError::Io(error.to_string()))?,
    );
    Ok(success(
        "KnowledgeOptimizeSchedule",
        "hive.knowledge-optimize-schedule",
        if changed.is_empty() {
            "knowledge optimization schedule"
        } else {
            "knowledge optimization period saved"
        },
        changed,
        SCHEDULE_RELATIVE,
        &digest,
        json!({
            "period": schedule.period,
            "chosen": schedule.chosen,
            "last_run": schedule.last_run,
            "due": is_due(&schedule, &today),
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::{load, record_run, reminder, run, Period, SCHEDULE_RELATIVE};

    #[test]
    fn reminder_is_due_after_the_period_once_a_day_and_survives_a_broken_file() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join(".hive/knowledge")).expect("store");
        // First use starts the count; nothing is due yet.
        assert_eq!(reminder(root.path(), "2026-12-01"), None);
        assert_eq!(reminder(root.path(), "2026-12-07"), None, "six days");
        assert!(reminder(root.path(), "2026-12-08").is_some(), "one week");
        assert_eq!(reminder(root.path(), "2026-12-08"), None, "once a day");
        assert!(
            reminder(root.path(), "2026-12-09").is_some(),
            "still due the next day"
        );
        record_run(root.path(), "2026-12-09", 3, "sha256:x");
        assert_eq!(
            reminder(root.path(), "2026-12-10"),
            None,
            "a run resets the count"
        );
        // A broken file shows nothing; the next run writes it again.
        let path = root.path().join(SCHEDULE_RELATIVE);
        std::fs::write(&path, b"{broken").expect("break");
        assert_eq!(reminder(root.path(), "2027-01-01"), None);
        record_run(root.path(), "2027-01-01", 3, "sha256:y");
        assert_eq!(
            load(root.path())
                .expect("readable")
                .expect("schedule")
                .last_run
                .as_deref(),
            Some("2027-01-01")
        );
    }

    #[test]
    fn the_period_is_saved_and_off_never_reminds() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join(".hive/knowledge")).expect("store");
        let user_root = root.path().to_string_lossy().into_owned();
        assert!(run(&[
            "--user-root".to_owned(),
            user_root.clone(),
            "--period".to_owned(),
            "yearly".to_owned()
        ])
        .is_err());
        let saved = run(&[
            "--user-root".to_owned(),
            user_root,
            "--period".to_owned(),
            "off".to_owned(),
        ])
        .expect("save")
        .data
        .expect("data");
        assert_eq!(saved["period"], "off");
        assert_eq!(saved["chosen"], true);
        let schedule = load(root.path()).expect("ok").expect("some");
        assert_eq!(schedule.period, Period::Off);
        assert_eq!(reminder(root.path(), "2030-01-01"), None);
        assert_eq!(super::setup_offer(root.path())["question_pending"], false);
    }
}
