//! `hive roster models`: the model for a role, from the signed model table (OV170-156).
//!
//! When the model is chosen and the last successful refresh is older than 24 hours, the table
//! is fetched once from fixed addresses (8 seconds in all, no retry, 15 minutes of rest after a
//! failure), verified, and cached. A failed refresh answers from the last verified cache and
//! records why. The built-in defaults answer only when no verified table was ever received or
//! the table is more than 14 days past its expiry.

use crate::roster::Failed;
use crate::run::{optional, parse_options, required};
use hive_core::model_table::select::{self, Request, DIFFICULTIES, ROLES};
use hive_core::model_table::store::{
    decide_refresh, table_use, Loaded, RefreshDecision, RefreshMode, RefreshResult, Store,
    TableUse, Transport, FETCH_TIMEOUT_SECONDS,
};
use hive_core::model_table::{HostTable, ModelTable, TrustRoot};
use hive_core::roster::Roster;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

include!(concat!(env!("OUT_DIR"), "/model_table_trust_root.rs"));

/// Only for the one review right before a stable release (OV170-312). A tier 1 model also needs
/// the permit the commanding session recorded for it (OV170-343).
const PRE_STABLE_REVIEW: &str = "--pre-stable-review";

pub(crate) const USAGE: &str = include_str!("roster_models/help.snap");

const NO_ROOT: &str = "this Hive build carries no model table trust root yet (the maintainer has not created the keys); the built-in defaults answer and nothing is fetched";

/// HTTPS GET from one fixed address: no redirects, status 200 only, a size limit, and a
/// deadline shared by every request of one refresh. Only the URL and a product user agent are
/// sent.
pub(crate) struct HttpsTransport {
    deadline: Instant,
    https_only: bool,
}

impl HttpsTransport {
    pub(crate) fn new(budget: Duration) -> Self {
        Self {
            deadline: Instant::now() + budget,
            https_only: true,
        }
    }
}

impl Transport for HttpsTransport {
    fn get(&self, url: &str, max: usize) -> Result<Vec<u8>, String> {
        if self.https_only && !url.starts_with("https://") {
            return Err(format!("{url}: only HTTPS is used"));
        }
        let remaining = self
            .deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| format!("{url}: the {FETCH_TIMEOUT_SECONDS}-second limit ran out"))?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(self.https_only)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(remaining))
            .user_agent(concat!("aigent-hive/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut response = agent
            .get(url)
            .call()
            .map_err(|error| format!("{url}: request failed: {error}"))?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            return Err(format!(
                "{url}: answered with a redirect ({status}); redirects are refused"
            ));
        }
        if status != 200 {
            return Err(format!("{url}: answered with status {status}"));
        }
        response
            .body_mut()
            .with_config()
            .limit(max as u64)
            .read_to_vec()
            .map_err(|error| format!("{url}: body refused or over {max} bytes: {error}"))
    }
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.iter().any(|s| s == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let root = match MODEL_TABLE_TRUST_ROOT {
        Some((recovery, trust, sig)) => match TrustRoot::from_files(recovery, trust, sig) {
            Ok(root) => Some(root),
            Err(error) => {
                return emit(
                    &json!({"status":"error","code":"hive.model-table-root-invalid","message":error.0}),
                    2,
                )
            }
        },
        None => None,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let transport = HttpsTransport::new(Duration::from_secs(FETCH_TIMEOUT_SECONDS));
    match execute(arguments, root.as_ref(), &transport, now) {
        Ok((value, code)) => emit(&value, code),
        Err(error) => emit(&error.result(("error", "hive.invalid-input")), 2),
    }
}

fn emit(value: &Value, code: u8) -> ExitCode {
    if !crate::human_output::emit_if_human(value) {
        println!("{value}");
    }
    ExitCode::from(code)
}

fn day(now: i64) -> i64 {
    now.div_euclid(86_400)
}

/// Answer one request. Returns the JSON result and the exit code: 0 answered, 1 refused.
#[allow(clippy::too_many_lines)]
pub(crate) fn execute(
    arguments: &[String],
    root: Option<&TrustRoot>,
    transport: &dyn Transport,
    now: i64,
) -> Result<(Value, u8), Failed> {
    let force = arguments.iter().any(|a| a == "--refresh");
    let rest: Vec<String> = arguments
        .iter()
        .filter(|a| *a != "--refresh" && *a != PRE_STABLE_REVIEW)
        .cloned()
        .collect();
    let pre_stable_review = arguments.iter().any(|a| a == PRE_STABLE_REVIEW);
    let options = parse_options(
        &rest,
        &[
            "--target",
            "--user-root",
            "--host",
            "--role",
            "--difficulty",
            "--session-model",
            "--review-permit",
            "--product-version",
        ],
    )
    .map_err(|e| e.message().to_owned())?;
    let target = required(&options, "--target").map_err(|e| e.message().to_owned())?;
    let user = required(&options, "--user-root").map_err(|e| e.message().to_owned())?;
    let host = required(&options, "--host").map_err(|e| e.message().to_owned())?;
    let role = optional(&options, "--role");
    let difficulty = optional(&options, "--difficulty");
    let session_model = optional(&options, "--session-model");
    if session_model.is_some() && role.is_none() {
        return Err("--session-model needs --role".to_owned().into());
    }
    if pre_stable_review && (role != Some("advisor") || session_model.is_none()) {
        return Err(format!("{PRE_STABLE_REVIEW} needs --role advisor and --session-model").into());
    }
    let review_permit = optional(&options, "--review-permit");
    let product_version = optional(&options, "--product-version");
    if review_permit.is_some() != product_version.is_some()
        || (review_permit.is_some() && !pre_stable_review)
    {
        return Err(format!(
            "--review-permit and --product-version go together, with {PRE_STABLE_REVIEW}"
        )
        .into());
    }
    let roster = Roster::load_checked(Path::new(user), Path::new(target))?;
    let mut notices: Vec<String> = roster.notices.clone();
    let mode = roster.model_table.refresh.unwrap_or_default();

    let (loaded, refresh) = match root {
        None => {
            notices.push(NO_ROOT.to_owned());
            (
                None,
                json!({"decision": "not-configured", "result": null, "reason": NO_ROOT}),
            )
        }
        Some(root) => {
            let store = Store {
                user_root: Path::new(user),
                root,
            };
            let (loaded, usage, refresh) =
                refresh_and_load(&store, transport, mode, force, now, &mut notices)
                    .map_err(Failed::Io)?;
            (Some((loaded, usage)), refresh)
        }
    };
    let (table, table_info) = describe_table(loaded.as_ref());
    let known = KnownModels::of(
        table.cloned(),
        loaded
            .as_ref()
            .and_then(|(loaded, _)| loaded.table.as_ref())
            .map(|verified| verified.table.clone()),
    );
    let inherited_top_tier = session_model
        .filter(|_| role != Some("orchestrator") && !pre_stable_review)
        .and_then(|model| Some(top_tier_message(known.top_tier(host, model)?, model)));
    // The flag alone opens nothing: only a permit lets the reviewer run on tier 1.
    let unpermitted = session_model
        .filter(|model| pre_stable_review && known.top_tier(host, model).is_some())
        .and_then(|_| {
            let seconds = u64::try_from(now).unwrap_or(0);
            match review_permit.zip(product_version) {
                Some((permit, version)) => crate::session::review_permit_problem(
                    Path::new(target),
                    version,
                    permit,
                    seconds,
                )
                .map(|problem| (problem.code(), problem.say(false))),
                None => Some((PERMIT_REQUIRED_CODE, PERMIT_REQUIRED.to_owned())),
            }
        });

    let requests: Vec<(&str, Option<&str>)> = match role {
        Some(role) => vec![(role, difficulty)],
        None => ROLES
            .iter()
            .flat_map(|role| {
                if *role == "worker" {
                    DIFFICULTIES.iter().map(|d| (*role, Some(*d))).collect()
                } else {
                    vec![(*role, None)]
                }
            })
            .collect(),
    };
    let mut answers = Vec::new();
    let mut refusals = Vec::new();
    for (role, difficulty) in requests {
        let request = Request {
            host,
            role,
            difficulty,
            session_model,
            pre_stable_review,
        };
        let answer = select::select(table, &roster, request);
        // The table in use may not know the model; an older one or the built-in names may.
        let answer = match (answer, &inherited_top_tier) {
            (Ok(_), Some(message)) => Err(select::Refusal {
                code: TOP_TIER_CODE,
                message: message.clone(),
            }),
            (answer, _) => answer,
        };
        let answer = match &unpermitted {
            Some((code, message)) => Err(select::Refusal {
                code,
                message: message.clone(),
            }),
            None => answer,
        };
        match answer {
            Ok(answer) => answers.push(with_model_family(host, &answer)),
            Err(refusal) => refusals.push(json!({
                "role": role,
                "difficulty": difficulty,
                "code": refusal.code,
                "message": refusal.message,
            })),
        }
    }
    let code = u8::from(!refusals.is_empty());
    let value = json!({
        "status": if refusals.is_empty() { "ok" } else { "refused" },
        "host": host,
        "table": table_info,
        "refresh": refresh,
        "answers": answers,
        "refusals": refusals,
        "notices": notices,
    });
    Ok((value, code))
}

/// An answer with its `model_family`: the key that links it to a per-model limit in the usage
/// guard's `auto.model_windows` (OV170-168). Absent when no model is named.
fn with_model_family(host: &str, answer: &select::Answer) -> Value {
    let mut value = serde_json::to_value(answer).unwrap_or(Value::Null);
    let model = if answer.model.value.is_empty() {
        &answer.spawn_id
    } else {
        &answer.model.value
    };
    if let Some(family) = hive_core::usage_policy::auto::model_family(host, model) {
        value["model_family"] = json!(family);
    }
    value
}

/// Refresh when due, then load the verified cache. Failures are recorded, not raised.
fn refresh_and_load(
    store: &Store<'_>,
    transport: &dyn Transport,
    mode: RefreshMode,
    force: bool,
    now: i64,
    notices: &mut Vec<String>,
) -> Result<(Loaded, TableUse, Value), String> {
    let mut loaded = store.load()?;
    let decision = decide_refresh(&loaded.state, mode, force, now);
    let mut refresh = json!({"decision": decision.label(), "result": null});
    if decision == RefreshDecision::Run {
        refresh["result"] = match store.refresh(transport, now)? {
            RefreshResult::Updated { version } => json!({"status":"updated","version":version}),
            RefreshResult::Unchanged { version } => {
                json!({"status":"unchanged","version":version})
            }
            RefreshResult::Failed { reason } => {
                notices.push(format!(
                    "model table refresh failed; answering from the last verified table: {reason}"
                ));
                json!({"status":"failed","reason":reason})
            }
            RefreshResult::Locked => {
                json!({"status":"locked","reason":"another Hive process is refreshing the table"})
            }
            RefreshResult::NotWritable { reason } => {
                notices.push(format!(
                    "the model table was not refreshed ({reason}); answering from the last stored table or the built-in defaults. {}",
                    hive_core::write_access::NEXT_STEP
                ));
                json!({"status":"not-writable","reason":reason})
            }
        };
        loaded = store.load()?;
    }
    notices.append(&mut loaded.notices);
    refresh["last_attempt_unix"] = json!(loaded.state.last_attempt_unix);
    refresh["last_success_unix"] = json!(loaded.state.last_success_unix);
    refresh["last_failure"] = json!(loaded.state.last_failure);
    refresh["mode"] = json!(match mode {
        RefreshMode::Auto => "auto",
        RefreshMode::Off => "off",
    });
    let usage = table_use(loaded.table.as_ref(), day(now));
    if matches!(
        usage,
        TableUse::Table { expired: true } | TableUse::ExpiredFallback
    ) && store.expiry_notice_due(&mut loaded.state, day(now))?
    {
        notices.push(if usage == TableUse::ExpiredFallback {
            "the model table is more than 14 days past its expiry; the built-in defaults answer until a new table arrives (`hive roster models --refresh`)".to_owned()
        } else {
            "the model table has expired; it is used for 14 more days while a new one is fetched".to_owned()
        });
    }
    Ok((loaded, usage, refresh))
}

const TOP_TIER_CODE: &str = "hive.model-inherit-top-tier";
const PERMIT_REQUIRED_CODE: &str = "hive.review-permit-required";
const PERMIT_REQUIRED: &str = "a tier 1 reviewer needs the permit the commanding session records with `hive session slot permit` after the user approved this one review; pass it with --review-permit and --product-version";

/// Every model name Hive knows a tier for (OV170-335). The verified table in use decides. For a
/// model it does not list, or without one, the last verified table and the names built into this
/// executable still tell a tier 1 model. A model none of them lists has no known tier.
pub(crate) struct KnownModels {
    live: Option<ModelTable>,
    last: Option<ModelTable>,
    built_in: BTreeMap<String, HostTable>,
}

impl KnownModels {
    fn of(live: Option<ModelTable>, last: Option<ModelTable>) -> Self {
        Self {
            live,
            last,
            built_in: toml::from_str(include_str!(concat!(
                env!("OUT_DIR"),
                "/built_in_models.toml"
            )))
            .unwrap_or_default(),
        }
    }

    /// What this computer has, without fetching. A cache that cannot be read counts as none.
    pub(crate) fn read(user_root: Option<&Path>, now: i64) -> Self {
        let (live, last) = user_root
            .and_then(|root| cached_tables(root, now).ok())
            .unwrap_or_default();
        Self::of(live, last)
    }

    fn tables(&self) -> impl Iterator<Item = &BTreeMap<String, HostTable>> {
        [&self.live, &self.last]
            .into_iter()
            .flatten()
            .map(|table| &table.hosts)
            .chain([&self.built_in])
    }

    /// The host whose tier 1 model `model` is; `host` is the one that would run it.
    pub(crate) fn top_tier(&self, host: &str, model: &str) -> Option<&str> {
        if let Some(live) = &self.live {
            if let Some((found, entry)) = select::find_model(&live.hosts, host, model) {
                return (entry.tier == select::TOP_TIER).then_some(found);
            }
        }
        self.tables()
            .find_map(|hosts| select::top_tier_host(hosts, host, model))
    }

    /// Two names of one model: equal, or an ID and an alias of one table entry.
    pub(crate) fn same(&self, host: &str, left: &str, right: &str) -> bool {
        let plain = |id: &str| {
            let id = id.split('[').next().unwrap_or(id);
            id.trim().to_ascii_lowercase()
        };
        plain(left) == plain(right)
            || self.tables().any(|hosts| {
                let entry = |id| {
                    select::find_model(hosts, host, id).map(|(host, entry)| (host, &entry.model))
                };
                entry(left).is_some() && entry(left) == entry(right)
            })
    }
}

fn top_tier_message(host: &str, model: &str) -> String {
    format!(
        "the model {model} is tier 1 and only the commanding session runs on tier 1; use the model `hive roster models --host {host} --role worker` answers, on a start route that sets the model"
    )
}

/// The refusal when a worker would run on a tier 1 model, judged without fetching by the table of
/// the host the model belongs to. A model no table lists has no known tier and passes.
pub(crate) fn top_tier_worker(
    user_root: Option<&Path>,
    target: &Path,
    host: &str,
    model: &str,
    difficulty: Option<&str>,
    now: i64,
    korean: bool,
) -> Option<String> {
    let known = KnownModels::read(user_root, now);
    let host = known.top_tier(host, model)?;
    let request = Request {
        host,
        role: "worker",
        difficulty,
        session_model: Some(model),
        pre_stable_review: false,
    };
    // The table's own words name the model to use instead.
    let named = user_root
        .and_then(|root| Roster::load(root, target).ok())
        .and_then(|roster| select::select(known.live.as_ref(), &roster, request).err())
        .filter(|refusal| refusal.code == TOP_TIER_CODE)
        .map(|refusal| refusal.message);
    let message = named.unwrap_or_else(|| top_tier_message(host, model));
    Some(if korean {
        top_tier_ko(host, model, &message)
    } else {
        message
    })
}

/// [`top_tier_worker`] in Korean, with the model the English words name.
fn top_tier_ko(host: &str, model: &str, message: &str) -> String {
    let instead = if let Some((named, _)) = message
        .split_once(" for worker use ")
        .and_then(|(_, rest)| rest.split_once(" instead"))
    {
        format!("모델을 지정하는 시작 방법으로 {named} 모델 쓰기")
    } else if message.contains("no model below tier 1 is allowed") {
        "허용된 모델 중 1등급보다 낮은 모델이 없으므로, 아무것도 시작하지 말고 사용자에게 알리기"
            .to_owned()
    } else {
        format!("모델을 지정하는 시작 방법으로 `hive roster models --host {host} --role worker` 명령이 알려 주는 모델 쓰기")
    };
    format!("{model}은(는) 1등급 모델이고, 1등급은 지휘 세션만 사용함. {instead}")
}

/// The table in use, and the last verified one whatever its age.
type Tables = (Option<ModelTable>, Option<ModelTable>);

#[cfg(not(test))]
fn cached_tables(user_root: &Path, now: i64) -> Result<Tables, String> {
    let Some((recovery, trust, sig)) = MODEL_TABLE_TRUST_ROOT else {
        return Ok((None, None));
    };
    let root = TrustRoot::from_files(recovery, trust, sig).map_err(|error| error.0)?;
    let loaded = Store {
        user_root,
        root: &root,
    }
    .load()?;
    let usage = table_use(loaded.table.as_ref(), day(now));
    let last = loaded.table.as_ref().map(|verified| verified.table.clone());
    Ok((describe_table(Some(&(loaded, usage))).0.cloned(), last))
}

/// Tests give the table directly: the built-in keys sign no test table.
#[cfg(test)]
#[allow(clippy::unnecessary_wraps)]
fn cached_tables(_user_root: &Path, _now: i64) -> Result<Tables, String> {
    Ok((TEST_TABLE.with_borrow(Clone::clone), None))
}

/// One question answered from the built-in names, with nothing fetched.
#[cfg(test)]
pub(crate) fn ask_without_table(arguments: &[&str], now: i64) -> Result<(Value, u8), String> {
    let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
    let transport = HttpsTransport::new(Duration::ZERO);
    execute(&arguments, None, &transport, now).map_err(|error| error.message().to_owned())
}

/// The host and model ID of every built-in model of `tier`.
#[cfg(test)]
pub(crate) fn built_in_names(tier: u8) -> Vec<(String, String)> {
    let known = KnownModels::of(None, None);
    let names = known.built_in.iter().flat_map(|(host, table)| {
        let models = table.models.iter().filter(|entry| entry.tier == tier);
        models.map(|entry| (host.clone(), entry.model.clone()))
    });
    names.collect()
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_TABLE: std::cell::RefCell<Option<ModelTable>> =
        const { std::cell::RefCell::new(None) };
}

/// The table to answer from and its description for the JSON answer.
fn describe_table(loaded: Option<&(Loaded, TableUse)>) -> (Option<&ModelTable>, Value) {
    let Some((loaded, usage)) = loaded else {
        return (None, json!({"use": "seed", "expired": false}));
    };
    let verified = loaded.table.as_ref();
    let info = |label: &str| {
        json!({
            "use": label,
            "version": verified.map(|v| v.version.clone()),
            "trust_epoch": verified.map(|v| v.trust_epoch),
            "serial": verified.map(|v| v.serial),
            "published": verified.map(|v| v.manifest.published.clone()),
            "expires": verified.map(|v| v.manifest.expires.clone()),
            "expired": matches!(usage, TableUse::Table { expired: true } | TableUse::ExpiredFallback),
        })
    };
    match usage {
        TableUse::Table { expired: false } => (verified.map(|v| &v.table), info("verified")),
        TableUse::Table { expired: true } => (verified.map(|v| &v.table), info("verified-expired")),
        TableUse::ExpiredFallback => (None, info("expired-fallback")),
        TableUse::Seed => (None, info("seed")),
    }
}

#[cfg(test)]
#[path = "roster_models/tests.rs"]
mod tests;
