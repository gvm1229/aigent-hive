//! Model choice for (host, role, difficulty) from the verified table, the roster and the
//! user's `[model_policy.<provider>]` limits (OV170-156).
//!
//! Order, strongest first: a model the user or project roster names for the role, the policy
//! limits, then the table's `[roles]` and `[difficulty]`. Limits only ever lower: a role above
//! `max_tier` is lowered to it, an effort the model lacks goes to the nearest lower effort, and
//! an empty set of allowed models runs nothing. Every value carries its source.

use super::{HostModel, HostTable, ModelTable, EFFORTS};
use crate::roster::Roster;
use crate::usage_policy::auto::model_family;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ROLES: [&str; 3] = ["orchestrator", "worker", "advisor"];
pub const DIFFICULTIES: [&str; 3] = ["standard", "light", "trivial"];
pub const HOSTS: [&str; 3] = ["claude", "codex", "antigravity"];

/// The GPT-6.2 family (`gpt-6.2` and every `gpt-6.2-*`, also written `GPT-6.2 Sol`) is
/// prohibited in Hive because it is faulty (maintainer decision 2026-12-17). Hive never picks
/// it on its own (table, defaults, tier fallback); the previous version of the same tier is
/// used. A model the user names directly is honored, with a one-line notice.
#[must_use]
pub fn is_prohibited_model(model: &str) -> bool {
    let id = model.trim().to_ascii_lowercase().replace(' ', "-");
    id == "gpt-6.2" || id.starts_with("gpt-6.2-")
}

/// The one-line notice when the user names a prohibited model themselves; it never blocks.
#[must_use]
pub fn prohibited_model_notice(model: &str) -> String {
    format!(
        "{model} is in the GPT-6.2 family, which Hive never picks on its own because it is faulty; used because you chose it"
    )
}

fn note_prohibited(model: &str, notices: &mut Vec<String>) {
    if is_prohibited_model(model) {
        notices.push(prohibited_model_notice(model));
    }
}

/// `[model_policy.<provider>]` in the user or project roster. Empty by default: Hive adds no
/// provider limit of its own.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelPolicy {
    /// When present, only these models (ID, alias or name) may run; an empty list allows none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forbidden: Vec<String>,
    /// Base tier for every role of this provider instead of the table's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_tier: Option<u8>,
    /// Strongest tier allowed (tier 1 is the strongest).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tier: Option<u8>,
}

impl ModelPolicy {
    /// Combine a later layer so it can only narrow: allowed lists intersect, forbidden lists
    /// join, the stricter `max_tier` wins; `default_tier` follows the later layer.
    pub fn narrow(&mut self, later: Self) {
        self.allowed = match (self.allowed.take(), later.allowed) {
            (Some(a), Some(b)) => Some(a.into_iter().filter(|m| b.contains(m)).collect()),
            (a, b) => a.or(b),
        };
        for model in later.forbidden {
            if !self.forbidden.contains(&model) {
                self.forbidden.push(model);
            }
        }
        self.max_tier = match (self.max_tier, later.max_tier) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if later.default_tier.is_some() {
            self.default_tier = later.default_tier;
        }
    }

    fn names(model: &HostModel) -> [Option<&str>; 3] {
        [
            Some(model.model.as_str()),
            model.alias.as_deref(),
            Some(model.name.as_str()),
        ]
    }

    fn permits_id(&self, id: &str) -> bool {
        !self.forbidden.iter().any(|m| m == id)
            && self
                .allowed
                .as_ref()
                .is_none_or(|allowed| allowed.iter().any(|m| m == id))
    }

    fn permits(&self, model: &HostModel) -> bool {
        let labels = Self::names(model);
        let named = |list: &[String]| labels.iter().flatten().any(|n| list.iter().any(|m| m == n));
        !named(&self.forbidden)
            && self.allowed.as_deref().is_none_or(named)
            && self.max_tier.is_none_or(|max| model.tier >= max)
    }
}

/// A value and where it came from: `default`, `table`, `user-roster`, `project-roster`,
/// `policy-capped` or `session`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Sourced<T> {
    pub value: T,
    pub source: &'static str,
}

fn sourced<T>(value: T, source: &'static str) -> Sourced<T> {
    Sourced { value, source }
}

/// One model choice.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Answer {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<String>,
    pub model: Sourced<String>,
    pub effort: Sourced<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<Sourced<u8>>,
    /// The value to pass to the host's spawn call.
    pub spawn_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub adjustments: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
}

/// A refusal: nothing runs for this role.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

fn refuse<T>(code: &'static str, message: String) -> Result<T, Refusal> {
    Err(Refusal { code, message })
}

/// What is asked.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub host: &'a str,
    pub role: &'a str,
    pub difficulty: Option<&'a str>,
    /// The session's own model, when the host cannot name a model for a new agent and the
    /// agent would inherit it.
    pub session_model: Option<&'a str>,
    /// The one review right before a stable release, the only agent besides the commanding
    /// session that may inherit a tier 1 model. Read for `advisor` only.
    pub pre_stable_review: bool,
}

fn effort_rank(effort: &str) -> Option<usize> {
    EFFORTS.iter().position(|e| *e == effort)
}

/// The requested effort, or the nearest lower one the model supports. Never higher.
fn fit_effort(
    model: &HostModel,
    wanted: &str,
    adjustments: &mut Vec<String>,
) -> Result<String, Refusal> {
    if model.efforts.iter().any(|e| e == wanted) {
        return Ok(wanted.to_owned());
    }
    let rank = effort_rank(wanted).unwrap_or(0);
    let lower = model
        .efforts
        .iter()
        .filter(|e| effort_rank(e).is_some_and(|r| r < rank))
        .max_by_key(|e| effort_rank(e));
    match lower {
        Some(effort) => {
            adjustments.push(format!(
                "{} does not support effort {wanted}; lowered to {effort}",
                model.model
            ));
            Ok(effort.clone())
        }
        None => refuse(
            "hive.model-effort-unsupported",
            format!(
                "{} supports no effort at or below {wanted}; a higher effort is never chosen",
                model.model
            ),
        ),
    }
}

/// The model of `tier`, else the nearest cheaper tier, else the nearest stronger one.
fn pick<'t>(
    candidates: &[&'t HostModel],
    tier: u8,
    adjustments: &mut Vec<String>,
) -> Option<&'t HostModel> {
    if let Some(model) = candidates.iter().find(|m| m.tier == tier) {
        return Some(model);
    }
    let cheaper = candidates
        .iter()
        .filter(|m| m.tier > tier)
        .min_by_key(|m| m.tier);
    let chosen = cheaper.or_else(|| {
        candidates
            .iter()
            .filter(|m| m.tier < tier)
            .max_by_key(|m| m.tier)
    })?;
    adjustments.push(format!(
        "no allowed model of tier {tier} on this host; using tier {} ({})",
        chosen.tier, chosen.model
    ));
    Some(chosen)
}

fn spawn_id(
    host: &HostTable,
    model: &HostModel,
    effort: &str,
    notices: &mut Vec<String>,
) -> String {
    if let Some(template) = &host.id_template {
        if host.id_verified == Some(false) {
            notices.push(format!(
                "the {template} model ID form is not confirmed for this host; check the host's model list"
            ));
        }
        return template
            .replace("{model}", &model.model)
            .replace("{effort}", effort);
    }
    if host.spawn_id.as_deref() == Some("alias") {
        if let Some(alias) = &model.alias {
            return alias.clone();
        }
    }
    model.model.clone()
}

/// Difficulty applies to `worker` only (default `standard`); other roles ignore it with a notice.
fn worker_difficulty<'a>(
    role: &str,
    difficulty: Option<&'a str>,
    notices: &mut Vec<String>,
) -> Result<Option<&'a str>, Refusal> {
    Ok(match (role, difficulty) {
        ("worker", d) => {
            let d = d.unwrap_or("standard");
            if !DIFFICULTIES.contains(&d) {
                return refuse(
                    "hive.model-difficulty-unknown",
                    format!("unknown difficulty {d}"),
                );
            }
            Some(d)
        }
        (_, Some(d)) => {
            notices.push(format!("difficulty {d} applies only to worker; ignored"));
            None
        }
        _ => None,
    })
}

/// Choose the model for one request.
/// # Errors
/// A refusal when policy and host leave no model, a named or inherited model is outside the
/// policy, or no supported effort is at or below the request.
pub fn select(
    table: Option<&ModelTable>,
    roster: &Roster,
    request: Request<'_>,
) -> Result<Answer, Refusal> {
    let Request {
        host,
        role,
        difficulty,
        session_model,
        pre_stable_review,
    } = request;
    if !ROLES.contains(&role) {
        return refuse("hive.model-role-unknown", format!("unknown role {role}"));
    }
    if !HOSTS.contains(&host) {
        return refuse("hive.model-host-unknown", format!("unknown host {host}"));
    }
    let mut notices = Vec::new();
    let mut adjustments = Vec::new();
    let difficulty = worker_difficulty(role, difficulty, &mut notices)?;
    let policy = roster.model_policy.get(host).cloned().unwrap_or_default();
    let host_table = table.and_then(|t| t.hosts.get(host));
    if table.is_some() && host_table.is_none() {
        notices.push(format!(
            "the model table has no {host} host; the seed answers"
        ));
    }

    if let Some(session) = session_model {
        note_prohibited(session, &mut notices);
        let tier_one_allowed = role == "orchestrator" || (role == "advisor" && pre_stable_review);
        if let (false, Some(table), Some(host_table)) = (tier_one_allowed, table, host_table) {
            refuse_top_tier(table, host_table, &policy, role, difficulty, session)?;
        }
        return inherit(host_table, &policy, role, difficulty, session, notices);
    }

    let direct = roster.direct_model(host, role);
    let (Some(table), Some(host_table)) = (table, host_table) else {
        return seed(roster, host, role, difficulty, &policy, direct, notices);
    };
    let candidates: Vec<&HostModel> = host_table
        .models
        .iter()
        .filter(|m| policy.permits(m) && !is_prohibited_model(&m.model))
        .collect();
    if candidates.is_empty() {
        return refuse(
            "hive.model-policy-empty",
            format!(
                "[model_policy.{host}] allows none of the {host} models in the table; nothing runs for {role}"
            ),
        );
    }
    let role_row = &table.roles[role];

    if let Some(direct) = direct {
        return select_direct(
            direct, host, host_table, &policy, role, role_row, difficulty, notices,
        );
    }

    let (mut tier, mut tier_source) = match policy.default_tier {
        Some(t) => (t, roster.policy_source(host, "default_tier")),
        None => (role_row.tier, "table"),
    };
    let mut effort = role_row.effort.clone();
    if let Some(row) = difficulty.and_then(|d| table.difficulty.get(d)) {
        tier = tier.saturating_add(row.tier_shift);
        if let Some(e) = &row.effort {
            effort.clone_from(e);
        }
    }
    if let Some(max) = policy.max_tier {
        if tier < max {
            adjustments.push(format!(
                "tier {tier} is above [model_policy.{host}] max_tier {max}; lowered to {max}"
            ));
            tier = max;
            tier_source = "policy-capped";
        }
    }
    let model = pick(&candidates, tier, &mut adjustments).ok_or_else(|| Refusal {
        code: "hive.model-policy-empty",
        message: format!("no allowed {host} model for {role}"),
    })?;
    let effort = fit_effort(model, &effort, &mut adjustments)?;
    let spawn = spawn_id(host_table, model, &effort, &mut notices);
    let model_source = if tier_source == "policy-capped" {
        "policy-capped"
    } else {
        "table"
    };
    Ok(Answer {
        role: role.to_owned(),
        difficulty: difficulty.map(str::to_owned),
        tier: Some(sourced(model.tier, tier_source)),
        model: sourced(model.model.clone(), model_source),
        effort: sourced(effort, "table"),
        spawn_id: spawn,
        adjustments,
        notices,
    })
}

/// The roster names the model for the role: it wins over the table, inside the policy.
#[allow(clippy::too_many_arguments)]
fn select_direct(
    direct: Direct,
    host: &str,
    host_table: &HostTable,
    policy: &ModelPolicy,
    role: &str,
    role_row: &super::RoleTier,
    difficulty: Option<&str>,
    mut notices: Vec<String>,
) -> Result<Answer, Refusal> {
    let mut adjustments = Vec::new();
    note_prohibited(&direct.model, &mut notices);
    if !policy.permits_id(&direct.model) {
        return refuse(
            "hive.model-policy-conflict",
            format!(
                "roster names {} for {role}, which [model_policy.{host}] does not allow; nothing runs",
                direct.model
            ),
        );
    }
    let listed = host_table
        .models
        .iter()
        .find(|m| PolicyNames::matches(m, &direct.model));
    if let Some(model) = listed {
        if !policy.permits(model) {
            return refuse(
                "hive.model-policy-conflict",
                format!(
                    "roster names {} (tier {}) for {role}, above the policy limit; nothing runs",
                    direct.model, model.tier
                ),
            );
        }
    } else {
        notices.push(format!(
            "{} is not in the model table for {host}; used as named by the roster",
            direct.model
        ));
    }
    let (wanted, effort_source) = match &direct.effort {
        Some(e) => (e.value.clone(), e.source),
        None => (role_row.effort.clone(), "table"),
    };
    let effort = match listed {
        Some(model) => fit_effort(model, &wanted, &mut adjustments)?,
        None => wanted,
    };
    if difficulty.is_some_and(|d| d != "standard") {
        notices.push("difficulty is not applied to a model the roster names directly".to_owned());
    }
    let spawn = listed.map_or_else(
        || direct.model.clone(),
        |m| spawn_id(host_table, m, &effort, &mut notices),
    );
    Ok(Answer {
        role: role.to_owned(),
        difficulty: difficulty.map(str::to_owned),
        tier: listed.map(|m| sourced(m.tier, "table")),
        model: sourced(direct.model, direct.source),
        effort: sourced(effort, effort_source),
        spawn_id: spawn,
        adjustments,
        notices,
    })
}

struct PolicyNames;

impl PolicyNames {
    fn matches(model: &HostModel, name: &str) -> bool {
        ModelPolicy::names(model)
            .iter()
            .flatten()
            .any(|n| *n == name)
    }
}

/// The tier only the commanding session runs on.
pub const TOP_TIER: u8 = 1;

/// The table entry a session model ID names. Hosts also report an ID with a bracketed suffix
/// (`model[1m]`) or in the host's `id_template` form (`model-effort`).
#[must_use]
pub fn session_entry<'t>(host: &'t HostTable, session: &str) -> Option<&'t HostModel> {
    let id = session.split('[').next().unwrap_or(session).trim();
    host.models.iter().find(|model| {
        let templated = host.id_template.as_ref().is_some_and(|template| {
            EFFORTS.iter().any(|effort| {
                template
                    .replace("{model}", &model.model)
                    .replace("{effort}", effort)
                    .eq_ignore_ascii_case(id)
            })
        });
        templated
            || ModelPolicy::names(model)
                .iter()
                .flatten()
                .any(|name| name.eq_ignore_ascii_case(id))
    })
}

/// The host and table entry of a model, whichever host's table lists it (OV170-335). `own` is
/// looked at first, so a model two hosts offer is judged by the host that would run it.
#[must_use]
pub fn find_model<'t>(
    hosts: &'t BTreeMap<String, HostTable>,
    own: &str,
    model: &str,
) -> Option<(&'t str, &'t HostModel)> {
    let listed = |name: &str| {
        hosts
            .get_key_value(name)
            .and_then(|(name, host)| Some((name.as_str(), session_entry(host, model)?)))
    };
    listed(own).or_else(|| hosts.keys().find_map(|name| listed(name)))
}

/// The host whose table puts `model` on tier 1. A Claude version no table lists counts as tier 1
/// when its whole family is: a table names only the newest version of each family.
#[must_use]
pub fn top_tier_host<'t>(
    hosts: &'t BTreeMap<String, HostTable>,
    own: &str,
    model: &str,
) -> Option<&'t str> {
    if let Some((host, entry)) = find_model(hosts, own, model) {
        return (entry.tier == TOP_TIER).then_some(host);
    }
    let id = model.trim().to_ascii_lowercase();
    let family = id
        .starts_with("claude-")
        .then(|| model_family("claude", &id))??;
    let (host, table) = hosts.get_key_value("claude")?;
    let mut tiers = table
        .models
        .iter()
        .filter(|entry| model_family("claude", &entry.model).as_ref() == Some(&family))
        .map(|entry| entry.tier)
        .peekable();
    tiers.peek()?;
    tiers.all(|tier| tier == TOP_TIER).then_some(host.as_str())
}

/// No agent but the commanding session inherits a tier 1 model (OV170-312). The refusal names
/// the table's model below tier 1 for the role, to set at launch instead.
fn refuse_top_tier(
    table: &ModelTable,
    host_table: &HostTable,
    policy: &ModelPolicy,
    role: &str,
    difficulty: Option<&str>,
    session: &str,
) -> Result<(), Refusal> {
    if session_entry(host_table, session).is_none_or(|model| model.tier != TOP_TIER) {
        return Ok(());
    }
    let mut tier = table.roles[role].tier;
    if let Some(row) = difficulty.and_then(|d| table.difficulty.get(d)) {
        tier = tier.saturating_add(row.tier_shift);
    }
    tier = tier.max(policy.max_tier.unwrap_or(0)).max(TOP_TIER + 1);
    let candidates: Vec<&HostModel> = host_table
        .models
        .iter()
        .filter(|m| m.tier > TOP_TIER && policy.permits(m) && !is_prohibited_model(&m.model))
        .collect();
    let instead = match pick(&candidates, tier, &mut Vec::new()) {
        Some(model) => format!(
            "use {} (tier {}) instead, on a start route that sets the model",
            model.model, model.tier
        ),
        None => "no model below tier 1 is allowed, so start nothing and tell the user".to_owned(),
    };
    refuse(
        "hive.model-inherit-top-tier",
        format!(
            "the session model {session} is tier 1 and only the commanding session runs on tier 1; for {role} {instead}"
        ),
    )
}

/// Inheriting the session model is allowed only inside the policy.
fn inherit(
    host_table: Option<&HostTable>,
    policy: &ModelPolicy,
    role: &str,
    difficulty: Option<&str>,
    session: &str,
    mut notices: Vec<String>,
) -> Result<Answer, Refusal> {
    let listed = host_table.and_then(|h| session_entry(h, session));
    let allowed = if let Some(model) = listed {
        policy.permits(model)
    } else {
        if policy.max_tier.is_some() {
            notices.push(format!(
                "{session} is not in the model table; its tier against max_tier is unknown"
            ));
        }
        policy.permits_id(session) && policy.max_tier.is_none()
    };
    if !allowed {
        return refuse(
            "hive.model-inherit-refused",
            format!(
                "the session model {session} is outside the model policy; an agent that would inherit it is not started"
            ),
        );
    }
    Ok(Answer {
        role: role.to_owned(),
        difficulty: difficulty.map(str::to_owned),
        tier: listed.map(|m| sourced(m.tier, "table")),
        model: sourced(session.to_owned(), "session"),
        effort: sourced("inherited".to_owned(), "session"),
        spawn_id: String::new(),
        adjustments: Vec::new(),
        notices,
    })
}

/// No usable table: the role defaults built into the executable (`defaults.toml`).
fn seed(
    roster: &Roster,
    host: &str,
    role: &str,
    difficulty: Option<&str>,
    policy: &ModelPolicy,
    direct: Option<Direct>,
    mut notices: Vec<String>,
) -> Result<Answer, Refusal> {
    let (model, effort) = match direct {
        Some(direct) => {
            let effort = direct.effort.clone().or_else(|| {
                roster
                    .seed_role(host, role)
                    .map(|(_, e)| sourced(e, "default"))
            });
            let Some(effort) = effort else {
                return refuse(
                    "hive.model-seed-missing",
                    format!("no effort for {role} on {host}"),
                );
            };
            (sourced(direct.model, direct.source), effort)
        }
        None => match roster.seed_role(host, role) {
            Some((model, effort)) => (sourced(model, "default"), sourced(effort, "default")),
            None => {
                return refuse(
                    "hive.model-seed-missing",
                    format!("the built-in defaults name no {role} model for {host}"),
                )
            }
        },
    };
    if is_prohibited_model(&model.value) {
        if model.source == "default" {
            return refuse(
                "hive.model-prohibited",
                format!(
                    "the built-in default {} for {role} is in the prohibited GPT-6.2 family; nothing runs",
                    model.value
                ),
            );
        }
        note_prohibited(&model.value, &mut notices);
    }
    if !policy.permits_id(&model.value) {
        return refuse(
            "hive.model-policy-conflict",
            format!(
                "{} is not allowed by [model_policy.{host}]; nothing runs for {role}",
                model.value
            ),
        );
    }
    if policy.max_tier.is_some() || policy.default_tier.is_some() {
        notices
            .push("without a model table the tier limits of the policy cannot be checked".into());
    }
    if difficulty.is_some_and(|d| d != "standard") {
        notices.push("without a model table the difficulty is not applied".into());
    }
    Ok(Answer {
        role: role.to_owned(),
        difficulty: difficulty.map(str::to_owned),
        tier: None,
        spawn_id: model.value.clone(),
        model,
        effort,
        adjustments: Vec::new(),
        notices,
    })
}

/// A model the user or project roster names for a role.
#[derive(Clone, Debug)]
pub struct Direct {
    pub model: String,
    pub source: &'static str,
    pub effort: Option<Sourced<String>>,
}

impl Direct {
    #[must_use]
    pub fn new(
        model: String,
        source: &'static str,
        effort: Option<(String, &'static str)>,
    ) -> Self {
        Self {
            model,
            source,
            effort: effort.map(|(value, source)| sourced(value, source)),
        }
    }
}
