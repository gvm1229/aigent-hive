//! The `auto` judgment in `hive usage enforce` and `hive usage status` (OV170-165).
//!
//! It decides only what automatic work may start. A request the user typed is never refused:
//! it gets a one-line notice and continues (ADR-0032). Automatic work (loops,
//! `hive run resume`, lanes) goes through [`automatic_refusal`], which refuses when no slot is
//! allowed or when the measurement is missing (decision 32).

use super::{ActionResult, InstalledUsageConfig};
use crate::usage;
use hive_core::usage_guard::auto::{
    evaluate_auto, model_family, model_pace, AutoBlock, AutoDecision, AutoSettings, AutoState,
    AutoUnknown, AutoWindow, FloorSource, ModelPace, WeeklyFloor, DEFAULT_AUTO_SETTINGS,
};
use hive_core::usage_guard::relay::{cap_slots, MeasurementTrust, DEFAULT_RELAYED_MAX_SLOTS};
use serde_json::{json, Value};

/// One host's `auto` settings and thresholds, resolved once with the rest of the policy.
#[derive(Clone, Debug)]
pub(crate) struct AutoView {
    pub(crate) settings: AutoSettings,
    /// Long limits: the stricter of the `auto` weekly floor and the user's weekly threshold.
    pub(crate) floor: WeeklyFloor,
    /// The `auto` weekly floor alone, before a threshold raised it.
    pub(crate) auto_floor: WeeklyFloor,
    /// The user's 5-hour threshold; `None` when it is unguarded or the check is off.
    pub(crate) five_hour_threshold: Option<u8>,
    /// The user's answer to "does this host's plan have a 5-hour limit", when given.
    pub(crate) five_hour_limit: Option<bool>,
    pub(crate) relayed_max_slots: u8,
}

impl AutoView {
    /// A project harness read without the user setup: its one threshold covers every limit.
    pub(crate) fn from_threshold(threshold: Option<u8>) -> Self {
        let percent = DEFAULT_AUTO_SETTINGS.weekly_floor_percent;
        let auto_floor = WeeklyFloor {
            percent,
            source: FloorSource::Default,
        };
        Self {
            settings: DEFAULT_AUTO_SETTINGS,
            floor: match threshold {
                Some(threshold) if threshold > percent => WeeklyFloor {
                    percent: threshold,
                    source: FloorSource::Project,
                },
                _ => auto_floor,
            },
            auto_floor,
            five_hour_threshold: threshold,
            five_hour_limit: None,
            relayed_max_slots: DEFAULT_RELAYED_MAX_SLOTS,
        }
    }

    pub(crate) fn from_preferences(
        guard: &crate::user_setup::UsageGuardPreferences,
        host: &str,
        project_raise: Option<u8>,
        five_hour_raise: Option<u8>,
    ) -> Self {
        Self {
            settings: guard.auto_settings(host),
            floor: guard.weekly_floor(host, project_raise),
            auto_floor: guard.auto_weekly_floor(host),
            five_hour_threshold: guard.five_hour_threshold(host, five_hour_raise),
            five_hour_limit: guard.host_windows.iter().find_map(|(selected, windows)| {
                (selected.as_str() == host).then_some(windows.five_hour_limit)
            }),
            relayed_max_slots: guard.relayed_max_slots.unwrap_or(DEFAULT_RELAYED_MAX_SLOTS),
        }
    }

    /// What the policy digest records.
    pub(crate) fn digest_value(&self) -> Value {
        json!({
            "auto": self.settings,
            "weekly_floor": self.floor,
            "five_hour_threshold": self.five_hour_threshold,
        })
    }

    /// Judge measured windows: the `auto` pace first, then the user's own thresholds.
    pub(crate) fn judge(
        &self,
        windows: &[AutoWindow],
        required: &[&str],
        now: u64,
    ) -> Result<AutoDecision, AutoUnknown> {
        // The stricter threshold covers a limit of unknown length, such as a spend limit.
        let unknown_length = self
            .five_hour_threshold
            .map(|percent| percent.max(self.floor.percent));
        evaluate_auto(windows, required, now, &self.settings, self.floor).map(|decision| {
            decision.hold_at_threshold(windows, self.five_hour_threshold, unknown_length)
        })
    }
}

/// The measured windows of the main group that `auto` needs for this host.
fn required_windows(
    host: &str,
    five_hour_limit: Option<bool>,
    snapshot: &usage::NormalizedSnapshot,
) -> Vec<&'static str> {
    let unpooled = snapshot
        .windows
        .iter()
        .any(|window| window.quota_pool.is_none());
    if !unpooled {
        // A Claude gateway spend limit or Antigravity provider pools: each pool is judged.
        return Vec::new();
    }
    match (host, five_hour_limit) {
        ("claude", Some(false)) | ("codex", None | Some(false)) => vec!["weekly"],
        ("claude" | "codex", _) => vec!["session", "weekly"],
        _ => Vec::new(),
    }
}

/// The `auto` decision for one measurement; `Err` names why it is unknown.
pub(crate) fn decide(
    view: &AutoView,
    host: &str,
    snapshot: &usage::NormalizedSnapshot,
    now: u64,
) -> Result<AutoDecision, AutoUnknown> {
    let windows = snapshot
        .windows
        .iter()
        .map(|window| AutoWindow {
            name: window.name.to_owned(),
            quota_pool: window.quota_pool.map(str::to_owned),
            window_minutes: window.window_minutes,
            remaining_percent: window.remaining_percent,
            resets_at_unix_seconds: window.resets_at,
        })
        .collect::<Vec<_>>();
    let required = required_windows(host, view.five_hour_limit, snapshot);
    let judge = |required: &[&str]| view.judge(&windows, required, now);
    let mut decision = match judge(&required) {
        // A missing window cannot hide a measured one past the line (OV170-240).
        Err(AutoUnknown::MissingWindow(name)) => judge(&[])
            .ok()
            .filter(|decision| decision.block.is_some())
            .ok_or(AutoUnknown::MissingWindow(name))?,
        answer => answer?,
    };
    if relayed(snapshot) {
        // A relayed value cannot be verified, so it never opens as many slots (OV170-175).
        decision.allowed_slots = cap_slots(
            decision.allowed_slots,
            MeasurementTrust::AgentRelayed,
            view.relayed_max_slots,
        );
    }
    Ok(decision)
}

fn relayed(snapshot: &usage::NormalizedSnapshot) -> bool {
    snapshot.source_confidence == MeasurementTrust::AgentRelayed.as_str()
}

fn effective_json(view: &AutoView) -> Value {
    json!({
        "pace_margin": view.settings.pace_margin,
        "large_task_floor": view.settings.large_task_floor,
        "reset_soon_minutes": view.settings.reset_soon_minutes,
        "weekly_floor_percent": view.floor.percent,
        "weekly_floor_source": view.floor.source,
        "five_hour_threshold_percent": view.five_hour_threshold,
        "unknown_pace_slots": view.settings.unknown_pace_slots,
        "max_slots": view.settings.max_slots,
    })
}

/// Hosts whose plans can have per-model limits. Elsewhere no model has a limit of its own.
const MODEL_LIMIT_HOSTS: [&str; 2] = ["claude", "codex"];

/// What `unreadable` says when this environment cannot read per-model limits at all.
pub(crate) const MODEL_LIMITS_NOT_READABLE: &str = "not-readable-here";

/// Per-model limits for the tier choice (OV170-168, design tests 24, 24a and 25). Each read
/// limit gets its model family (the link to `hive roster models`) and its pace. Where Claude
/// cannot read them (the terminal status line), one `unknown` entry covers every model, so no
/// model reads as plenty there. The second value says whether this reading could report them.
fn model_windows(
    view: &AutoView,
    host: &str,
    snapshot: Option<&usage::NormalizedSnapshot>,
    now: u64,
) -> (Vec<Value>, bool) {
    if !MODEL_LIMIT_HOSTS.contains(&host) {
        return (Vec::new(), true);
    }
    let Some(snapshot) = snapshot.filter(|snapshot| snapshot.model_windows_read) else {
        if host != "claude" {
            return (Vec::new(), false);
        }
        return (
            vec![json!({
                "family": Value::Null,
                "model": Value::Null,
                "scope": "all-models",
                "pace": ModelPace::Unknown.as_str(),
                "unreadable": MODEL_LIMITS_NOT_READABLE,
                "slot_cap": view.settings.unknown_pace_slots,
            })],
            false,
        );
    };
    let entries = snapshot
        .model_windows
        .iter()
        .map(|limit| {
            let named = limit.model.as_deref().unwrap_or(&limit.limit_id);
            let windows = limit
                .windows
                .iter()
                .map(|window| AutoWindow {
                    name: window.name.to_owned(),
                    quota_pool: None,
                    window_minutes: window.window_minutes,
                    remaining_percent: window.remaining_percent,
                    resets_at_unix_seconds: window.resets_at,
                })
                .collect::<Vec<_>>();
            let pace = model_pace(&windows, now, &view.settings);
            let mut entry = json!({
                "family": model_family(host, named),
                "model": limit.model,
                "limit_id": limit.limit_id,
                "pace": pace.as_str(),
                "windows": limit.windows.iter().map(|window| json!({
                    "window_minutes": window.window_minutes,
                    "remaining_percent": window.remaining_percent,
                    "resets_at_unix_seconds": window.resets_at,
                })).collect::<Vec<_>>(),
            });
            if let Some(reason) = limit.unreadable {
                entry["unreadable"] = json!(reason);
            }
            if pace == ModelPace::Unknown {
                entry["slot_cap"] = json!(view.settings.unknown_pace_slots);
            }
            entry
        })
        .collect();
    (entries, true)
}

/// The `auto` bundle of a result. `unknown` carries the cause and the missing windows.
pub(crate) fn bundle(
    view: &AutoView,
    host: &str,
    decision: Result<&AutoDecision, (&str, Vec<String>)>,
    snapshot: Option<&usage::NormalizedSnapshot>,
    now: u64,
) -> Value {
    let measurement = snapshot.map(|snapshot| {
        json!({
            "trust": if relayed(snapshot) {"agent-relayed"} else {"local"},
            "measured_at": snapshot.measured_at,
        })
    });
    let (models, models_readable) = model_windows(view, host, snapshot, now);
    match decision {
        Ok(decision) => json!({
            "state": decision.state.as_str(),
            "allowed_slots": decision.allowed_slots,
            "task_size": decision.task_size,
            "tier_bias": decision.tier_bias,
            "wait": decision.wait,
            "block": decision.block,
            "applies_to": "automatic",
            "windows": decision.windows,
            "model_windows": models,
            "model_windows_readable": models_readable,
            "effective": effective_json(view),
            "measurement": measurement,
            "reason_code": decision.reason_code,
        }),
        Err((cause, missing)) => json!({
            "state": Value::Null,
            "allowed_slots": 0,
            "task_size": "none",
            "tier_bias": Value::Null,
            "wait": Value::Null,
            "block": Value::Null,
            "applies_to": "automatic",
            "windows": [],
            "model_windows": [],
            "model_windows_readable": models_readable,
            "effective": effective_json(view),
            "measurement": measurement,
            "unknown": {"cause": cause, "missing_windows": missing},
            "reason_code": "hive.usage-unknown-automatic",
        }),
    }
}

fn window_label(window: &str, minutes: Option<u32>, korean: bool) -> &'static str {
    match (window, minutes, korean) {
        ("session", _, true) => "5시간 한도",
        ("session", _, false) => "5-hour limit",
        ("weekly", Some(43_200), true) => "긴 한도(30일)",
        ("weekly", Some(43_200), false) => "long limit (30 days)",
        ("weekly", _, true) => "주간 한도",
        ("weekly", _, false) => "weekly limit",
        (_, _, true) => "제공자 한도",
        (_, _, false) => "provider limit",
    }
}

fn minutes_until(until: u64, now: u64) -> u64 {
    until.saturating_sub(now).div_ceil(60)
}

/// The one-line notice for a request the user typed. `None` when nothing limits automatic
/// work (`normal`, `large-now`).
pub(crate) fn notice(decision: &AutoDecision, now: u64, korean: bool) -> Option<String> {
    let minutes_of = |name: &str| {
        decision
            .windows
            .iter()
            .find(|window| window.name == name)
            .and_then(|window| window.window_minutes)
    };
    if let Some(block) = &decision.block {
        return Some(match (block, korean) {
            (AutoBlock::WeeklyFloor { window, remaining_percent, floor_percent, .. }, true) => format!(
                "자동 조절: {} 남은 {remaining_percent:.0}%가 하한 {floor_percent}% 이하라 자동 작업은 새로 시작하지 않음. 직접 시킨 이 작업은 진행",
                window_label(window, minutes_of(window), true)
            ),
            (AutoBlock::WeeklyFloor { window, remaining_percent, floor_percent, .. }, false) => format!(
                "Auto pacing: {} has {remaining_percent:.0}% left, at or below the {floor_percent}% floor, so no new automatic work starts. This request continues",
                window_label(window, minutes_of(window), false)
            ),
            (AutoBlock::Threshold { window, remaining_percent, floor_percent }, true) => format!(
                "자동 조절: {} 남은 {remaining_percent:.0}%가 정한 기준 {floor_percent}% 이하라 자동 작업은 새로 시작하지 않음. 직접 시킨 이 작업은 진행",
                window_label(window, minutes_of(window), true)
            ),
            (AutoBlock::Threshold { window, remaining_percent, floor_percent }, false) => format!(
                "Auto pacing: {} has {remaining_percent:.0}% left, at or below your {floor_percent}% threshold, so no new automatic work starts. This request continues",
                window_label(window, minutes_of(window), false)
            ),
            (AutoBlock::Exhausted { window, resets_at_unix_seconds }, true) => format!(
                "자동 조절: {}를 다 씀({}분 뒤 초기화). 자동 작업은 새로 시작하지 않으며, 이 작업은 제공자가 멈출 수 있음",
                window_label(window, minutes_of(window), true),
                minutes_until(*resets_at_unix_seconds, now)
            ),
            (AutoBlock::Exhausted { window, resets_at_unix_seconds }, false) => format!(
                "Auto pacing: the {} is used up (resets in {} min). No new automatic work starts; the provider may stop this request",
                window_label(window, minutes_of(window), false),
                minutes_until(*resets_at_unix_seconds, now)
            ),
        });
    }
    let slots = decision.allowed_slots;
    match (decision.state, korean) {
        (AutoState::Normal | AutoState::LargeNow, _) => None,
        (AutoState::DeferLarge, true) => Some(format!(
            "자동 조절: 긴 한도가 이 속도면 초기화 전에 바닥나서 자동 작업은 작은 것 {slots}개까지만. 직접 시킨 이 작업은 진행"
        )),
        (AutoState::DeferLarge, false) => Some(format!(
            "Auto pacing: a long limit would run out before its reset at this pace, so automatic work is limited to {slots} small task(s). This request continues"
        )),
        (AutoState::WaitReset, true) => Some(format!(
            "자동 조절: 5시간 한도가 부족하고 {}분 뒤 초기화되므로 자동 작업은 초기화 뒤 시작. 직접 시킨 이 작업은 진행",
            decision.wait.as_ref().map_or(0, |wait| minutes_until(wait.until_unix_seconds, now))
        )),
        (AutoState::WaitReset, false) => Some(format!(
            "Auto pacing: the 5-hour limit is low and resets in {} min, so automatic work waits for the reset. This request continues",
            decision.wait.as_ref().map_or(0, |wait| minutes_until(wait.until_unix_seconds, now))
        )),
        (AutoState::SmallOnly, true) => Some(format!(
            "자동 조절: 5시간 한도가 부족해 자동 작업은 작은 것 {slots}개까지만. 직접 시킨 이 작업은 진행"
        )),
        (AutoState::SmallOnly, false) => Some(format!(
            "Auto pacing: the 5-hour limit is low, so automatic work is limited to {slots} small task(s). This request continues"
        )),
    }
}

/// How a session outside an autonomous loop resumes after `wait-reset` (OV170-167, plan
/// test 22). Only the official paths: Claude continues at the next wake-up of an open `/loop`
/// or scheduled task, else reports the reset time and ends its turn; Codex and other hosts are
/// only told. Never a polling wake-up, a non-interactive Claude call or screen control.
pub(crate) fn wait_reset_guidance(host: &str, until: u64, korean: bool) -> String {
    let at = crate::discord::utc_time(until);
    match (host, korean) {
        ("claude", true) => format!(
            "5시간 한도 초기화 예정: {at}. 열린 `/loop`·예약 작업이 있으면 다음 깨어남에 이어가고, 없으면 이 시각과 \"직접 재개 필요\"를 알리고 이번 차례를 마침"
        ),
        ("claude", false) => format!(
            "The 5-hour limit resets at {at}. If an official `/loop` or scheduled task is open, continue at its next wake-up; otherwise report this time and that a manual resume is needed, then end this turn"
        ),
        (_, true) => format!(
            "5시간 한도 초기화 예정: {at}. 이 도구에는 확인된 예약 기능이 없어 Hive는 알리기만 함. 초기화 뒤 직접 재개"
        ),
        (_, false) => format!(
            "The 5-hour limit resets at {at}. This tool has no verified schedule, so Hive only notifies; resume by hand after the reset"
        ),
    }
}

/// What [`attach`] needs from the policy that produced a result.
#[derive(Clone, Debug)]
pub(crate) struct AutoContext {
    pub(crate) view: AutoView,
    pub(crate) host: String,
    pub(crate) korean: bool,
}

impl AutoContext {
    pub(super) fn of(config: &InstalledUsageConfig) -> Self {
        Self {
            view: config.auto_view.clone(),
            host: config.primary_host.clone(),
            korean: config.interface_language == "ko",
        }
    }
}

/// Add the `auto` bundle to a result.
pub(super) fn attach(
    result: &mut ActionResult,
    context: &AutoContext,
    snapshot: Option<&usage::NormalizedSnapshot>,
    now: u64,
) {
    let view = &context.view;
    let korean = context.korean;
    let code = result.code;
    let Some(data) = result.data.as_mut() else {
        return;
    };
    if matches!(
        code,
        "hive.usage-disabled" | "hive.usage-preflight-disabled" | "hive.usage-session-bypassed"
    ) {
        return;
    }
    // A result that reports the measurement as unknown never lets a snapshot answer for `auto`.
    let snapshot = snapshot.filter(|_| code != "hive.usage-observation-warning");
    let decision: Result<AutoDecision, (String, Vec<String>)> = match snapshot {
        Some(snapshot) => decide(view, &context.host, snapshot, now).map_err(|unknown| {
            (
                unknown.cause().to_owned(),
                unknown.window().map(str::to_owned).into_iter().collect(),
            )
        }),
        None => Err((
            data["observation_cause"]
                .as_str()
                .unwrap_or("no-measurement")
                .to_owned(),
            data["missing_windows"]
                .as_array()
                .map_or_else(Vec::new, |windows| {
                    windows
                        .iter()
                        .filter_map(|window| window.as_str().map(str::to_owned))
                        .collect()
                }),
        )),
    };
    data["auto"] = bundle(
        view,
        &context.host,
        decision
            .as_ref()
            .map_err(|(cause, missing)| (cause.as_str(), missing.clone())),
        snapshot,
        now,
    );
    if let Ok(decision) = &decision {
        if let Some(wait) = &decision.wait {
            data["auto_resume"] = json!(wait_reset_guidance(
                &context.host,
                wait.until_unix_seconds,
                korean
            ));
        }
        if let Some(line) = notice(decision, now, korean) {
            data["auto_notice"] = json!(line);
            if code == "hive.usage-allowed" {
                result.message = line;
            }
        }
    }
}

/// Why automatic work may not start, or `None`. Named by the command that runs, never by a
/// label a model passes (design "자동 소비와 직접 요청의 구분").
pub(crate) fn automatic_refusal(result: &ActionResult) -> Option<String> {
    let data = result.data.as_ref()?;
    // A session without its own measurement can still know a crossed line from another screen.
    let past_line = data["auto"]["block"].is_object();
    if result.code == "hive.usage-observation-warning" && !past_line {
        let missing = data["missing_windows"]
            .as_array()
            .map_or_else(String::new, |windows| {
                windows
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            });
        return Some(format!(
            "hive.usage-unknown-automatic: usage is not measured ({missing}; cause {}), so automatic work starts nothing. Fix: `{}`",
            data["observation_cause"].as_str().unwrap_or("no-measurement"),
            data["fix_command"].as_str().unwrap_or("hive setup --scope user --section usage"),
        ));
    }
    if result.code != "hive.usage-allowed" && !past_line {
        return None;
    }
    let auto = &data["auto"];
    if auto["allowed_slots"].as_u64().unwrap_or(0) > 0 {
        return None;
    }
    let code = auto["reason_code"]
        .as_str()
        .unwrap_or("hive.usage-unknown-automatic");
    Some(match code {
        "hive.usage-auto-wait-reset" => format!(
            "{code}: the 5-hour limit is low and resets at {}; automatic work waits for the reset. {}",
            auto["wait"]["until_unix_seconds"]
                .as_u64()
                .map_or_else(|| "an unknown time".to_owned(), crate::discord::utc_time),
            data["auto_resume"].as_str().unwrap_or("Resume after the reset")
        ),
        "hive.usage-auto-weekly-floor" => format!(
            "{code}: {} has {}% left, at or below the {}% floor; automatic work starts nothing",
            auto["block"]["window"].as_str().unwrap_or("weekly"),
            auto["block"]["remaining_percent"],
            auto["block"]["floor_percent"]
        ),
        "hive.usage-auto-threshold" => format!(
            "{code}: {} has {}% left, at or below your {}% threshold; automatic work starts nothing",
            auto["block"]["window"].as_str().unwrap_or("session"),
            auto["block"]["remaining_percent"],
            auto["block"]["floor_percent"]
        ),
        "hive.usage-auto-exhausted" => format!(
            "{code}: the {} limit is used up until unix {}; automatic work starts nothing",
            auto["block"]["window"].as_str().unwrap_or("provider"),
            auto["block"]["resets_at_unix_seconds"]
        ),
        _ => format!(
            "{code}: usage cannot be judged ({}); automatic work starts nothing",
            auto["unknown"]["cause"].as_str().unwrap_or("unknown")
        ),
    })
}

/// How a measurement result is classified, with the evidence that decided it (plan test 80).
/// Every class names its basis; a class without one is never reported.
pub(crate) fn measurement_basis(cause: &str, host: &str) -> (&'static str, String) {
    match cause {
        "no-measurement-target" => (
            "no-measurement-target",
            match host {
                "claude" => "claude: the relayed get_usage answer reported plan.status=not_applicable (API key, Bedrock, Vertex or gateway account)".to_owned(),
                "codex" => "codex: account/rateLimits/read reported an apiKey, amazonBedrock or gcp account, or an uncapped spend limit only".to_owned(),
                _ => format!("{host}: the host reported no subscription limit"),
            },
        ),
        "measurement-invalid" => (
            "invalid",
            format!("{host}: the measurement failed validation"),
        ),
        other => ("temporary-failure", format!("{host}: {other}")),
    }
}

#[cfg(test)]
#[path = "auto_mode_tests.rs"]
pub(super) mod tests;
