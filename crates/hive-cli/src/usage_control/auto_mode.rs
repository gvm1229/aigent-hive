//! The `auto` judgment in `hive usage check` and `hive usage status` (OV170-165).
//!
//! It decides only what automatic work may start. A request the user typed is never refused:
//! it gets advice from [`super::recommend`] and continues (ADR-0032). Automatic work (loops,
//! `hive run resume`, lanes) goes through [`automatic_refusal`], which refuses when a measurement
//! allows no slot. A missing measurement holds nothing back (OV170-329).

use super::recommend::{label, recommend};
use super::{ActionResult, InstalledUsageConfig};
use crate::usage;
use crate::usage_tools::reading::STALE_AFTER_SECONDS;
use hive_core::usage_policy::auto::{
    evaluate_auto, model_family, model_pace, AutoDecision, AutoSettings, AutoUnknown, AutoWindow,
    FloorSource, ModelPace, WeeklyFloor, DEFAULT_AUTO_SETTINGS,
};
use hive_core::usage_policy::relay::{cap_slots, MeasurementTrust, DEFAULT_RELAYED_MAX_SLOTS};
use hive_core::usage_policy::UNKNOWN_RESET_UNIX_SECONDS;
use serde_json::{json, Value};

/// One host's `auto` settings and thresholds, resolved once with the rest of the policy.
#[derive(Clone, Debug)]
pub(crate) struct AutoView {
    pub(crate) settings: AutoSettings,
    /// Long limits: the stricter of the `auto` weekly floor and the user's weekly threshold.
    pub(crate) floor: WeeklyFloor,
    /// The `auto` weekly floor alone, before a threshold raised it.
    pub(crate) auto_floor: WeeklyFloor,
    /// The user's 5-hour threshold; `None` when it is unchecked or the check is off.
    pub(crate) five_hour_threshold: Option<u8>,
    /// The user's answer to "does this host's plan have a 5-hour limit", when given.
    pub(crate) five_hour_limit: Option<bool>,
    pub(crate) relayed_max_slots: u8,
    /// Off when the user switched usage advice off (OV170-298).
    pub(crate) advice: bool,
    /// Off when the user switched the automatic work limit off.
    pub(crate) automatic_limit: bool,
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
            advice: true,
            automatic_limit: true,
        }
    }

    pub(crate) fn from_preferences(
        prefs: &crate::user_setup::UsageMonitorPreferences,
        host: &str,
        project_raise: Option<u8>,
        five_hour_raise: Option<u8>,
    ) -> Self {
        Self {
            settings: prefs.auto_settings(host),
            floor: prefs.weekly_floor(host, project_raise),
            auto_floor: prefs.auto_weekly_floor(host),
            five_hour_threshold: prefs.five_hour_threshold(host, five_hour_raise),
            five_hour_limit: prefs.host_windows.iter().find_map(|(selected, windows)| {
                (selected.as_str() == host).then_some(windows.five_hour_limit)
            }),
            relayed_max_slots: prefs.relayed_max_slots.unwrap_or(DEFAULT_RELAYED_MAX_SLOTS),
            advice: prefs.advice_on(),
            automatic_limit: prefs.automatic_limit_on(),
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

/// The measured windows of the main (unpooled) group that `auto` needs for this host.
pub(super) fn required_windows(host: &str, five_hour_limit: Option<bool>) -> Vec<&'static str> {
    match (host, five_hour_limit) {
        ("claude", Some(false)) | ("codex", None | Some(false)) => vec!["weekly"],
        ("claude" | "codex", _) => vec!["session", "weekly"],
        _ => Vec::new(),
    }
}

/// Judge measured windows. A missing window cannot hide a measured one past the line
/// (OV170-240).
pub(super) fn judge_measured(
    view: &AutoView,
    windows: &[AutoWindow],
    required: &[&str],
    now: u64,
) -> Result<AutoDecision, AutoUnknown> {
    match view.judge(windows, required, now) {
        Err(AutoUnknown::MissingWindow(name)) => view
            .judge(windows, &[], now)
            .ok()
            .filter(|decision| decision.block.is_some())
            .ok_or(AutoUnknown::MissingWindow(name)),
        answer => answer,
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
    // Without an unpooled window (a Claude gateway spend limit, Antigravity provider pools) each
    // pool is judged and none is required.
    let required = if windows.iter().any(|window| window.quota_pool.is_none()) {
        required_windows(host, view.five_hour_limit)
    } else {
        Vec::new()
    };
    let mut decision = judge_measured(view, &windows, &required, now)?;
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
            if pace == ModelPace::Tight {
                // The windows that hold this model back, until the last of them resets.
                let tight = windows
                    .iter()
                    .filter(|window| {
                        model_pace(std::slice::from_ref(window), now, &view.settings)
                            == ModelPace::Tight
                    })
                    .collect::<Vec<_>>();
                entry["tight_until_unix_seconds"] = json!(tight
                    .iter()
                    .map(|window| window.resets_at_unix_seconds)
                    .max());
                entry["used_up"] =
                    json!(tight.iter().any(|window| window.remaining_percent <= 0.0));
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

/// How a session outside an autonomous loop resumes after `wait-reset` (OV170-167, plan
/// test 22). Only the official paths: Claude continues at the next wake-up of an open `/loop`
/// or scheduled task, else reports the reset time and ends its turn; Codex and other hosts are
/// only told. Never a polling wake-up, a non-interactive Claude call or screen control.
pub(crate) fn wait_reset_guidance(host: &str, until: u64, korean: bool) -> String {
    let at = crate::local_time::local_time(until);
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
        // A crossing kept until its reset (OV170-240) may be old: it holds automatic work back,
        // but advice needs a current value.
        let current = snapshot.is_some_and(|snapshot| {
            now.saturating_sub(snapshot.measured_at) <= STALE_AFTER_SECONDS
        });
        if let Some(advice) = recommend(decision, view.five_hour_threshold, now, korean)
            .filter(|_| current && view.advice)
        {
            let line = advice.line();
            data["auto_notice"] = json!(line);
            if code == "hive.usage-allowed" {
                result.message = line;
            }
        }
    }
}

/// A reset time for a message; "unknown" when the provider reported none.
pub(crate) fn reset_time(at: Option<u64>, korean: bool) -> String {
    at.filter(|at| *at < UNKNOWN_RESET_UNIX_SECONDS.unsigned_abs())
        .map_or_else(
            || if korean { "알 수 없음" } else { "unknown" }.to_owned(),
            crate::local_time::local_time,
        )
}

/// Why automatic work may not start, or `None`, in the user's language. Named by the command that
/// runs, never by a label a model passes (design "자동 소비와 직접 요청의 구분").
pub(crate) fn automatic_refusal(result: &ActionResult, korean: bool) -> Option<String> {
    let data = result.data.as_ref()?;
    // A session without its own measurement can still know a crossed line from another screen.
    let past_line = data["auto"]["block"].is_object();
    // Unknown usage never holds work back (OV170-329).
    if data["auto"]["unmeasurable"].is_string() {
        return None;
    }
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
        let cause = data["observation_cause"]
            .as_str()
            .unwrap_or("no-measurement");
        let fix = data["fix_command"]
            .as_str()
            .unwrap_or("hive setup --scope user --section usage");
        return Some(if korean {
            format!("hive.usage-unknown-automatic: 사용량을 재지 못해({missing}; 원인 {cause}) 새 자동 작업을 시작하지 않음. 해결: `{fix}`")
        } else {
            format!("hive.usage-unknown-automatic: usage is not measured ({missing}; cause {cause}), so automatic work starts nothing. Fix: `{fix}`")
        });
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
    Some(format!(
        "{code}: {}",
        held_reason(code, auto, data["auto_resume"].as_str(), korean)
    ))
}

/// Which limit holds automatic work back, what is left, the line and the reset (OV170-372).
fn held_reason(code: &str, auto: &Value, resume: Option<&str>, korean: bool) -> String {
    let block = &auto["block"];
    let name = block["window"].as_str().unwrap_or_default();
    let resets_at = block["resets_at_unix_seconds"].as_u64();
    // Only the judged windows tell a 30-day limit from a weekly one.
    let minutes = auto["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|window| {
            window["name"] == name && window["resets_at_unix_seconds"].as_u64() == resets_at
        })
        .and_then(|window| window["window_minutes"].as_u64())
        .and_then(|minutes| u32::try_from(minutes).ok());
    let limit = label(name, minutes, korean);
    let left = crate::usage_notice::percent(block["remaining_percent"].as_f64().unwrap_or(0.0));
    let line = &block["floor_percent"];
    let reset = reset_time(resets_at, korean);
    match (code, korean) {
        ("hive.usage-auto-wait-reset", _) => {
            let until = reset_time(auto["wait"]["until_unix_seconds"].as_u64(), korean);
            if korean {
                format!(
                    "5시간 한도가 적게 남아 새 자동 작업은 초기화를 기다림. 초기화 시각: {until}. {}",
                    resume.unwrap_or("초기화 뒤 재개")
                )
            } else {
                format!(
                    "the 5-hour limit is low, so new automatic work waits for the reset. Reset time: {until}. {}",
                    resume.unwrap_or("Resume after the reset")
                )
            }
        }
        ("hive.usage-auto-weekly-floor" | "hive.usage-auto-threshold", true) => format!(
            "{limit}가 {left}% 남아 정한 기준 {line}% 이하이므로 새 자동 작업을 시작하지 않음. 초기화 시각: {reset}"
        ),
        ("hive.usage-auto-weekly-floor", false) => format!(
            "the {limit} has {left}% left, at or below the {line}% floor, so new automatic work starts nothing. Reset time: {reset}"
        ),
        ("hive.usage-auto-threshold", false) => format!(
            "the {limit} has {left}% left, at or below your {line}% threshold, so new automatic work starts nothing. Reset time: {reset}"
        ),
        ("hive.usage-auto-exhausted", true) => format!(
            "{limit}를 다 써서(0% 남음) 새 자동 작업을 시작하지 않음. 초기화 시각: {reset}"
        ),
        ("hive.usage-auto-exhausted", false) => format!(
            "the {limit} is used up (0% left), so new automatic work starts nothing. Reset time: {reset}"
        ),
        _ => {
            let cause = auto["unknown"]["cause"].as_str().unwrap_or("unknown");
            if korean {
                format!("사용량을 판단할 수 없어({cause}) 새 자동 작업을 시작하지 않음")
            } else {
                format!("usage cannot be judged ({cause}); automatic work starts nothing")
            }
        }
    }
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
