//! Plan checks and the cost block for cloud sync (OV170-279, ADR-0034).
//!
//! Hive never spends the user's money. Only [`creation_command`] can build a command that
//! creates something billable, and only from a [`PlanJudgement`] that says the plan is free.
//! [`atlas_project_command`] creates an empty Atlas project, which costs nothing itself. A
//! judgement comes from the service's own answer (or, for Supabase, from what the user read
//! on the official page); no argument, flag or environment variable can replace it. The
//! user's consent is needed on top and never changes a refusal.
//!
//! This module runs nothing and opens no connection. Callers run a [`CloudCommand`] and pass
//! the output or the measured size back in.

use super::credential::Secret;
use crate::knowledge::lifetime::days_from_civil;
use crate::user_setup::InterfaceLanguage;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

/// Name of the project, and of the Atlas cluster, that Hive uses.
pub(crate) const PROJECT_NAME: &str = "hive-knowledge";
/// Prices older than this need another look at the official page.
const PRICE_MAX_AGE_DAYS: i64 = 90;
/// How long sync goes on after the last successful plan check while the plan cannot be read.
const PLAN_CHECK_MAX_AGE_DAYS: i64 = 90;
const NOTICE_PERCENT: u128 = 80;
const STOP_PERCENT: u128 = 95;

/// Placeholders in the command lists below.
const ID: &str = "<id>";
const REGION: &str = "<region>";

/// Commands that only read. Everything else is refused, whatever its arguments.
const READ_COMMANDS: &[(CloudProvider, &[&str])] = &[
    (CloudProvider::Neon, &["orgs", "list", "--output", "json"]),
    (
        CloudProvider::Neon,
        &["projects", "list", "--org-id", ID, "--output", "json"],
    ),
    // Prints the owner's connection string, which only Hive reads.
    (
        CloudProvider::Neon,
        &["connection-string", "--project-id", ID],
    ),
    (
        CloudProvider::Mongodb,
        &["organizations", "list", "--output", "json"],
    ),
    (
        CloudProvider::Mongodb,
        &["projects", "list", "--orgId", ID, "--output", "json"],
    ),
    (
        CloudProvider::Mongodb,
        &["clusters", "list", "--projectId", ID, "--output", "json"],
    ),
    (
        CloudProvider::Mongodb,
        &[
            "clusters",
            "describe",
            PROJECT_NAME,
            "--projectId",
            ID,
            "--output",
            "json",
        ],
    ),
    (
        CloudProvider::Mongodb,
        &["accessLists", "list", "--projectId", ID, "--output", "json"],
    ),
    (
        CloudProvider::Mongodb,
        &[
            "dbusers",
            "list",
            "--projectId",
            ID,
            "--limit",
            "500",
            "--output",
            "json",
        ],
    ),
    (
        CloudProvider::Supabase,
        &["orgs", "list", "--output-format", "json"],
    ),
    (
        CloudProvider::Supabase,
        &["projects", "list", "--output-format", "json"],
    ),
    // Prints the project's keys, which only Hive reads.
    (
        CloudProvider::Supabase,
        &[
            "projects",
            "api-keys",
            "--remote=<id>",
            "--reveal",
            "--output-format",
            "json",
        ],
    ),
];

/// The one command per service that creates a database. Tier, size and add-ons are fixed here on purpose:
/// Atlas creates a paid Flex cluster when `--tier` is missing.
const fn creation_arguments(provider: CloudProvider) -> &'static [&'static str] {
    match provider {
        CloudProvider::Neon => &[
            "projects",
            "create",
            "--name",
            PROJECT_NAME,
            "--org-id",
            ID,
            "--region-id",
            REGION,
            "--output",
            "json",
        ],
        CloudProvider::Mongodb => &[
            "clusters",
            "create",
            PROJECT_NAME,
            "--projectId",
            ID,
            "--provider",
            "AWS",
            "--region",
            REGION,
            "--tier",
            "M0",
            "--output",
            "json",
        ],
        CloudProvider::Supabase => &[
            "projects",
            "create",
            PROJECT_NAME,
            "--org-id",
            ID,
            "--region",
            REGION,
            "--output-format",
            "json",
            "--yes",
        ],
    }
}

/// Creates an empty Atlas project. It holds nothing billable: Atlas bills clusters and
/// services, and the only cluster command above fixes `M0`.
const ATLAS_PROJECT_ARGUMENTS: &[&str] = &[
    "projects",
    "create",
    PROJECT_NAME,
    "--orgId",
    ID,
    "--output",
    "json",
];

/// A supported cloud service.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CloudProvider {
    Neon,
    Mongodb,
    Supabase,
}

impl CloudProvider {
    /// The order in which the user sees the services; the first is recommended.
    pub(crate) const ALL: [Self; 3] = [Self::Neon, Self::Mongodb, Self::Supabase];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Neon => "neon",
            Self::Mongodb => "mongodb",
            Self::Supabase => "supabase",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.as_str() == value)
    }

    /// The name people know.
    pub(crate) fn name(self) -> &'static str {
        &info(self).name
    }

    /// Program name of the official CLI.
    pub(crate) const fn program(self) -> &'static str {
        match self {
            Self::Neon => "neon",
            Self::Mongodb => "atlas",
            Self::Supabase => "supabase",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum SyncRule {
    Free,
    SpendCap,
    Never,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanTable {
    checked_on: String,
    provider: Vec<ProviderInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderInfo {
    id: CloudProvider,
    name: String,
    pricing_url: String,
    billing_url: String,
    plan: Vec<PlanInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanInfo {
    id: String,
    name: String,
    sync: SyncRule,
    /// Database size the plan includes; absent where Hive does not sync.
    db_bytes: Option<u64>,
    price_ko: String,
    price_en: String,
}

impl PlanInfo {
    fn price(&self, language: InterfaceLanguage) -> &str {
        pick(language, &self.price_ko, &self.price_en)
    }
}

fn table() -> &'static PlanTable {
    static TABLE: OnceLock<PlanTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        toml::from_str(include_str!("plans.toml")).expect("the built-in plan table is valid")
    })
}

fn info(provider: CloudProvider) -> &'static ProviderInfo {
    table()
        .provider
        .iter()
        .find(|entry| entry.id == provider)
        .expect("the built-in plan table lists every service")
}

const fn pick<'a>(language: InterfaceLanguage, ko: &'a str, en: &'a str) -> &'a str {
    match language {
        InterfaceLanguage::Ko => ko,
        InterfaceLanguage::En => en,
    }
}

/// Whether a plan costs money. `Unknown` is treated like `Paid` everywhere.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlanVerdict {
    Free,
    Paid,
    Unknown,
}

/// The checked plan of one organization (Neon, Supabase) or one project (Atlas).
///
/// The fields are private and nothing deserializes this type, so a free verdict can only
/// come from the checks in this module and always belongs to `scope`.
#[derive(Debug)]
pub(crate) struct PlanJudgement {
    provider: CloudProvider,
    scope: String,
    verdict: PlanVerdict,
    plan: Option<&'static PlanInfo>,
    /// The name the service reported, also for a plan missing from the table.
    reported: Option<String>,
    spend_cap_confirmed: bool,
}

impl PlanJudgement {
    fn new(provider: CloudProvider, scope: &str, reported: Option<&str>) -> Self {
        let plan = reported.and_then(|id| info(provider).plan.iter().find(|plan| plan.id == id));
        let verdict = match (reported, plan) {
            (None, _) => PlanVerdict::Unknown,
            (Some(_), Some(plan)) if plan.sync == SyncRule::Free => PlanVerdict::Free,
            (Some(_), _) => PlanVerdict::Paid,
        };
        Self {
            provider,
            scope: scope.to_owned(),
            verdict,
            plan,
            reported: reported.map(printable),
            spend_cap_confirmed: false,
        }
    }

    pub(crate) const fn verdict(&self) -> PlanVerdict {
        self.verdict
    }

    fn plan_name(&self) -> &str {
        self.plan
            .map(|plan| plan.name.as_str())
            .or(self.reported.as_deref())
            .unwrap_or("?")
    }
}

/// Service output reaches the screen, so keep only a short plain name.
fn printable(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || " -_.".contains(*c))
        .take(40)
        .collect()
}

/// Judge a Neon organization from the output of `neon orgs list --output json`.
pub(crate) fn judge_neon_organization(orgs_json: &str, org_id: &str) -> PlanJudgement {
    let parsed: Option<Value> = serde_json::from_str(orgs_json).ok();
    let organizations = parsed.as_ref().and_then(|value| {
        value
            .as_array()
            .or_else(|| value["organizations"].as_array())
    });
    let mut matching = organizations
        .into_iter()
        .flatten()
        .filter(|organization| organization["id"].as_str() == Some(org_id));
    let plan = match (matching.next(), matching.next()) {
        (Some(only), None) => only["plan"].as_str(),
        _ => None,
    };
    PlanJudgement::new(CloudProvider::Neon, org_id, plan)
}

/// Judge the dedicated Atlas project before the cluster exists, from the output of
/// `atlas clusters list`. An empty project is free because the creating command fixes `M0`.
pub(crate) fn judge_atlas_project(clusters_json: &str, project_id: &str) -> PlanJudgement {
    let parsed: Value = serde_json::from_str(clusters_json).unwrap_or(Value::Null);
    let clusters = parsed["results"].as_array().map(Vec::as_slice);
    let total = parsed["totalCount"].as_u64();
    let tier = match (clusters, total) {
        (None | Some([]), Some(0)) | (Some([]), None) => Some("M0".to_owned()),
        // A page that does not hold every cluster proves nothing about the rest.
        (Some(list), total) if total.is_none_or(|total| total == list.len() as u64) => {
            shared_tier(list)
        }
        _ => None,
    };
    PlanJudgement::new(CloudProvider::Mongodb, project_id, tier.as_deref())
}

/// Judge an existing Atlas cluster from the output of `atlas clusters describe`. Run it
/// again right after creation and before every connection.
pub(crate) fn judge_atlas_cluster(cluster_json: &str, project_id: &str) -> PlanJudgement {
    let parsed: Value = serde_json::from_str(cluster_json).unwrap_or(Value::Null);
    let tier = shared_tier(std::slice::from_ref(&parsed));
    PlanJudgement::new(CloudProvider::Mongodb, project_id, tier.as_deref())
}

/// `M0` when every cluster reports only `M0`, else a paid tier; `None` when any cluster
/// reports no tier.
fn shared_tier(clusters: &[Value]) -> Option<String> {
    let mut all = Vec::new();
    for cluster in clusters {
        let before = all.len();
        collect_tiers(cluster, &mut all);
        if all.len() == before {
            return None;
        }
    }
    let paid = all.iter().find(|tier| tier.as_str() != "M0");
    paid.or_else(|| all.first()).cloned()
}

fn collect_tiers(value: &Value, tiers: &mut Vec<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_tiers(item, tiers)),
        Value::Object(fields) => {
            for (key, field) in fields {
                match field.as_str() {
                    Some(tier) if key == "instanceSize" => tiers.push(tier.to_owned()),
                    _ => collect_tiers(field, tiers),
                }
            }
        }
        _ => {}
    }
}

/// What the user read on the Supabase organization page. The Supabase CLI does not report
/// the plan. This is an observation; it is not permission to spend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SupabasePage {
    /// The page shows "Free Plan".
    FreePlan,
    /// The page shows "Pro Plan"; `spend_cap_on` only when the user saw the cap enabled.
    ProPlan {
        spend_cap_on: bool,
    },
    TeamOrEnterprise,
    /// No answer, or the user could not tell.
    NotSeen,
}

/// Judge a Supabase organization from the user's reading of the official page.
pub(crate) fn judge_supabase_organization(page: SupabasePage, org_id: &str) -> PlanJudgement {
    let (plan, cap) = match page {
        SupabasePage::FreePlan => (Some("free"), false),
        SupabasePage::ProPlan { spend_cap_on } => (Some("pro"), spend_cap_on),
        SupabasePage::TeamOrEnterprise => (Some("team"), false),
        SupabasePage::NotSeen => (None, false),
    };
    PlanJudgement {
        spend_cap_confirmed: cap,
        ..PlanJudgement::new(CloudProvider::Supabase, org_id, plan)
    }
}

/// An official CLI call from the lists in this module. Run exactly this program and these
/// arguments, without a shell.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct CloudCommand {
    program: &'static str,
    arguments: Vec<String>,
    /// The one value a program takes only as an argument. `Debug` hides it.
    database_password: Option<Secret>,
    limit: Option<Duration>,
}

impl CloudCommand {
    pub(crate) const fn program(&self) -> &'static str {
        self.program
    }

    pub(crate) fn arguments(&self) -> &[String] {
        &self.arguments
    }

    /// Give the new Supabase project its database password (OV170-358). `projects create` of
    /// the official program takes it only as `--db-password` unless a person sits at a terminal:
    /// it reads neither standard input nor an environment variable for it. Other programs of
    /// this user can see it while the command runs, so the caller replaces it right after.
    pub(crate) fn with_database_password(mut self, password: Secret) -> Self {
        self.database_password = Some(password);
        self
    }

    /// The option and its value, to be added when the program starts and nowhere else.
    pub(crate) fn database_password(&self) -> Option<(&'static str, &Secret)> {
        let password = self.database_password.as_ref()?;
        Some(("--db-password", password))
    }

    /// Wait at most this long, for a look that must not hold up the user.
    pub(crate) const fn within(mut self, limit: Duration) -> Self {
        self.limit = Some(limit);
        self
    }

    pub(crate) const fn limit(&self) -> Option<Duration> {
        self.limit
    }
}

/// A command without a secret.
const fn command(provider: CloudProvider, arguments: Vec<String>) -> CloudCommand {
    CloudCommand {
        program: provider.program(),
        arguments,
        database_password: None,
        limit: None,
    }
}

/// Why no command was built.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandRefusal {
    /// The plan is paid or could not be checked. Show [`creation_notice`].
    NotFree(PlanVerdict),
    /// The plan is free, but the user has not confirmed the creation yet.
    NotConfirmed,
    /// The command is not on the list.
    NotListed,
    /// An identifier or region has an unexpected form.
    InvalidValue,
}

/// Letters, digits, `-` and `_` only, and never something the CLI could read as an option.
fn plain_value(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Accept a reading command from the list. A creating command is never on it.
pub(crate) fn read_command(
    provider: CloudProvider,
    arguments: &[&str],
) -> Result<CloudCommand, CommandRefusal> {
    let listed = READ_COMMANDS.iter().any(|(owner, pattern)| {
        *owner == provider
            && pattern.len() == arguments.len()
            && pattern.iter().zip(arguments).all(|(expected, actual)| {
                expected
                    .strip_suffix(ID)
                    .map_or(expected == actual, |start| {
                        actual.strip_prefix(start).is_some_and(plain_value)
                    })
            })
    });
    if !listed {
        return Err(CommandRefusal::NotListed);
    }
    let arguments = arguments.iter().map(ToString::to_string).collect();
    Ok(command(provider, arguments))
}

/// Build the creating command for the checked organization or project.
///
/// `user_confirmed` is the user's answer on the confirmation screen. It is required for a
/// free plan and has no effect on any other plan.
pub(crate) fn creation_command(
    judgement: &PlanJudgement,
    region: &str,
    user_confirmed: bool,
) -> Result<CloudCommand, CommandRefusal> {
    if judgement.verdict != PlanVerdict::Free {
        return Err(CommandRefusal::NotFree(judgement.verdict));
    }
    if !user_confirmed {
        return Err(CommandRefusal::NotConfirmed);
    }
    if !plain_value(&judgement.scope) || !plain_value(region) {
        return Err(CommandRefusal::InvalidValue);
    }
    let arguments = creation_arguments(judgement.provider)
        .iter()
        .map(|argument| match *argument {
            ID => judgement.scope.clone(),
            REGION => region.to_owned(),
            fixed => fixed.to_owned(),
        })
        .collect();
    Ok(command(judgement.provider, arguments))
}

/// Build the command that creates the empty Atlas project for Hive.
///
/// An Atlas organization has no plan to check, so this takes no judgement (ADR-0034). The
/// new project goes through [`judge_atlas_project`] before [`creation_command`] adds the
/// cluster.
pub(crate) fn atlas_project_command(
    org_id: &str,
    user_confirmed: bool,
) -> Result<CloudCommand, CommandRefusal> {
    if !user_confirmed {
        return Err(CommandRefusal::NotConfirmed);
    }
    if !plain_value(org_id) {
        return Err(CommandRefusal::InvalidValue);
    }
    let arguments = ATLAS_PROJECT_ARGUMENTS
        .iter()
        .map(|argument| if *argument == ID { org_id } else { argument }.to_owned())
        .collect();
    Ok(command(CloudProvider::Mongodb, arguments))
}

/// Build the command that lets one internet address reach the Atlas project. It costs nothing.
///
/// The address type leaves no room for a whole range such as `0.0.0.0/0`. `delete_after` is a
/// UTC time after which Atlas removes the entry by itself.
pub(crate) fn atlas_access_command(
    project_id: &str,
    address: std::net::Ipv4Addr,
    delete_after: Option<&str>,
    user_agreed: bool,
) -> Result<CloudCommand, CommandRefusal> {
    if !user_agreed {
        return Err(CommandRefusal::NotConfirmed);
    }
    let plain_time = |time: &str| {
        time.bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b':' | b'T' | b'Z'))
    };
    if !plain_value(project_id) || !delete_after.is_none_or(plain_time) {
        return Err(CommandRefusal::InvalidValue);
    }
    let address = address.to_string();
    let mut arguments = vec!["accessLists", "create", &address, "--type", "ipAddress"];
    arguments.extend(["--projectId", project_id, "--comment", "Aigent Hive"]);
    if let Some(time) = delete_after {
        arguments.extend(["--deleteAfter", time]);
    }
    arguments.extend(["--output", "json"]);
    let arguments = arguments.into_iter().map(str::to_owned).collect();
    Ok(command(CloudProvider::Mongodb, arguments))
}

/// Build the command that installs the tables and functions of `file` in one Supabase project.
/// It changes a project that exists already and costs nothing. The CLI wants `--yes` for every
/// change, which stands for the confirmation the user gave to Hive.
pub(crate) fn supabase_install_command(
    project_ref: &str,
    file: &str,
    user_confirmed: bool,
) -> Result<CloudCommand, CommandRefusal> {
    if !user_confirmed {
        return Err(CommandRefusal::NotConfirmed);
    }
    if !plain_value(project_ref) || file.starts_with('-') {
        return Err(CommandRefusal::InvalidValue);
    }
    let remote = format!("--remote={project_ref}");
    let arguments = ["db", "query", &remote, "--file", file, "--yes"];
    let arguments = arguments.into_iter().map(str::to_owned).collect();
    Ok(command(CloudProvider::Supabase, arguments))
}

/// Build the command that gives one computer its own Atlas database user, or a new password
/// when `exists`. The request with the password goes to standard input: `dbusers create` would
/// take it as an argument, which other programs on the computer can read. It costs nothing.
pub(crate) fn atlas_user_command(
    project_id: &str,
    username: &str,
    exists: bool,
    user_confirmed: bool,
) -> Result<CloudCommand, CommandRefusal> {
    if !user_confirmed {
        return Err(CommandRefusal::NotConfirmed);
    }
    if !plain_value(project_id) || !plain_value(username) {
        return Err(CommandRefusal::InvalidValue);
    }
    let mut arguments = vec!["api", "databaseUsers"];
    if exists {
        arguments.extend(["updateDatabaseUser", "--databaseName", "admin"]);
        arguments.extend(["--username", username]);
    } else {
        arguments.push("createDatabaseUser");
    }
    arguments.extend(["--groupId", project_id]);
    let arguments = arguments.into_iter().map(str::to_owned).collect();
    Ok(command(CloudProvider::Mongodb, arguments))
}

/// Build the command that ends the access of one computer to the Atlas project. It costs
/// nothing. The CLI wants `--force` instead of its own question, which stands for the
/// confirmation the user gave to Hive.
pub(crate) fn atlas_user_removal_command(
    project_id: &str,
    username: &str,
    user_confirmed: bool,
) -> Result<CloudCommand, CommandRefusal> {
    if !user_confirmed {
        return Err(CommandRefusal::NotConfirmed);
    }
    if !plain_value(project_id) || !plain_value(username) {
        return Err(CommandRefusal::InvalidValue);
    }
    let arguments = ["dbusers", "delete", username, "--projectId", project_id];
    let arguments = arguments.into_iter().chain(["--force"]);
    let arguments = arguments.map(str::to_owned).collect();
    Ok(command(CloudProvider::Mongodb, arguments))
}

/// Why sync stops.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SyncStop {
    /// The plan bills by use, or its limit cannot be confirmed.
    PlanNotSupported,
    /// Supabase Pro without a confirmed spending limit.
    SpendCapNotConfirmed,
    /// The plan was never confirmed.
    PlanNotChecked,
    /// The last successful check is too old.
    CheckTooOld,
}

/// Whether sync may use the connected project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SyncDecision {
    Allowed,
    /// The plan cannot be read now; an earlier check still counts. Show its date.
    AllowedByEarlierCheck {
        checked_on: String,
    },
    Stopped(SyncStop),
}

/// Decide at connection time and once a day. `last_allowed_on` is the day (`YYYY-MM-DD`) of
/// the last [`SyncDecision::Allowed`] for the same project, if any; it only counts while the
/// plan cannot be read and never outweighs a paid answer.
pub(crate) fn sync_decision(
    judgement: &PlanJudgement,
    last_allowed_on: Option<&str>,
    today: &str,
) -> SyncDecision {
    let rule = judgement.plan.map(|plan| plan.sync);
    match (judgement.verdict, rule) {
        (PlanVerdict::Free, _) => SyncDecision::Allowed,
        (PlanVerdict::Paid, Some(SyncRule::SpendCap)) => {
            if judgement.spend_cap_confirmed {
                SyncDecision::Allowed
            } else {
                SyncDecision::Stopped(SyncStop::SpendCapNotConfirmed)
            }
        }
        (PlanVerdict::Paid, _) => SyncDecision::Stopped(SyncStop::PlanNotSupported),
        (PlanVerdict::Unknown, _) => match last_allowed_on {
            None => SyncDecision::Stopped(SyncStop::PlanNotChecked),
            Some(day) if is_recent(day, today, PLAN_CHECK_MAX_AGE_DAYS) => {
                SyncDecision::AllowedByEarlierCheck {
                    checked_on: day.to_owned(),
                }
            }
            Some(_) => SyncDecision::Stopped(SyncStop::CheckTooOld),
        },
    }
}

/// At most `max_age` days old. An unreadable or future day is not recent.
fn is_recent(day: &str, today: &str, max_age: i64) -> bool {
    match (days_from_civil(day), days_from_civil(today)) {
        (Some(day), Some(today)) => (0..=max_age).contains(&(today - day)),
        _ => false,
    }
}

/// How full the included database size is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CapacityLevel {
    Normal,
    /// 80% or more: tell the user how to tidy up.
    Notice,
    /// 95% or more: stop uploads only.
    UploadsStopped,
    /// No measured size or no known limit.
    NotMeasured,
}

/// The measured size against the plan's limit. Downloads and local knowledge never depend
/// on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Capacity {
    level: CapacityLevel,
    used_bytes: u64,
    limit_bytes: u64,
}

impl Capacity {
    #[cfg(test)]
    pub(crate) const fn level(&self) -> CapacityLevel {
        self.level
    }

    /// Without a measurement uploads wait: the size comes over the same connection.
    pub(crate) const fn uploads_allowed(&self) -> bool {
        matches!(self.level, CapacityLevel::Normal | CapacityLevel::Notice)
    }
}

/// Compare the measured database size with the limit of the judged plan. While the plan
/// cannot be read the free limit applies, the smallest one Hive syncs with.
pub(crate) fn capacity(judgement: &PlanJudgement, used_bytes: Option<u64>) -> Capacity {
    let plan = match judgement.verdict {
        PlanVerdict::Unknown => info(judgement.provider)
            .plan
            .iter()
            .find(|plan| plan.sync == SyncRule::Free),
        _ => judgement.plan,
    };
    let limit = plan.and_then(|plan| plan.db_bytes);
    let (Some(used), Some(limit)) = (used_bytes, limit) else {
        return Capacity {
            level: CapacityLevel::NotMeasured,
            used_bytes: used_bytes.unwrap_or(0),
            limit_bytes: limit.unwrap_or(0),
        };
    };
    let reached = |percent: u128| u128::from(used) * 100 >= u128::from(limit) * percent;
    Capacity {
        level: if reached(STOP_PERCENT) {
            CapacityLevel::UploadsStopped
        } else if reached(NOTICE_PERCENT) {
            CapacityLevel::Notice
        } else {
            CapacityLevel::Normal
        },
        used_bytes: used,
        limit_bytes: limit,
    }
}

/// The screen for a plan that is not free: why Hive creates nothing, the price, the free
/// way, the payment page and what the user would create. `None` for a free plan.
pub(crate) fn creation_notice(
    judgement: &PlanJudgement,
    region: &str,
    language: InterfaceLanguage,
    today: &str,
) -> Option<String> {
    let service = info(judgement.provider);
    let name = &service.name;
    let plan = judgement.plan_name();
    let ko = language == InterfaceLanguage::Ko;
    let reason = match (judgement.verdict, ko) {
        (PlanVerdict::Free, _) => return None,
        (PlanVerdict::Paid, true) => format!("{name}의 {plan} 요금제는 돈이 듭니다."),
        (PlanVerdict::Paid, false) => format!("The {name} {plan} plan costs money."),
        (PlanVerdict::Unknown, true) => {
            format!("{name} 요금제가 무료인지 확인하지 못했습니다. 확인하지 못하면 유료로 봅니다.")
        }
        (PlanVerdict::Unknown, false) => format!(
            "Hive could not confirm that your {name} plan is free, so it treats it as paid."
        ),
    };
    let mut text = if ko {
        format!(
            "Hive가 클라우드에 아무것도 만들지 않았습니다.\n이유: {reason} Hive는 사용자가 허락해도 돈이 드는 일을 하지 않습니다.\n"
        )
    } else {
        format!(
            "Hive created nothing in the cloud.\nWhy: {reason} Hive never does anything that costs money, even with your permission.\n"
        )
    };
    text.push_str(pick(language, "금액:\n", "Price:\n"));
    // An unlisted or unchecked plan has no price of its own: show every paid plan.
    for paid in service.plan.iter().filter(|paid| {
        paid.sync != SyncRule::Free && judgement.plan.is_none_or(|plan| plan.id == paid.id)
    }) {
        let _ = writeln!(text, "- {}: {}", paid.name, paid.price(language));
    }
    let _ = writeln!(
        text,
        "{}: {}",
        pick(language, "무료로 쓰는 방법", "Free way"),
        free_way(judgement.provider, language)
    );
    let _ = writeln!(
        text,
        "{}: {}",
        pick(language, "결제 화면", "Payment page"),
        service.billing_url
    );
    let (tier, after) = own_resource(judgement.provider, language);
    if ko {
        let _ = writeln!(
            text,
            "직접 만들 때의 설정: 이름 {PROJECT_NAME}, 지역 {}, {tier}\n{after}",
            printable(region)
        );
    } else {
        let _ = writeln!(
            text,
            "Settings if you create it yourself: name {PROJECT_NAME}, region {}, {tier}\n{after}",
            printable(region)
        );
    }
    text.push_str(&price_date(service, language, today));
    Some(text)
}

fn free_way(provider: CloudProvider, language: InterfaceLanguage) -> &'static str {
    match provider {
        CloudProvider::Neon => pick(
            language,
            "Neon에서 Free 요금제 조직을 따로 만든 뒤 그 조직으로 다시 연결합니다.",
            "Create a separate Neon organization on the Free plan, then connect with it.",
        ),
        CloudProvider::Mongodb => pick(
            language,
            "빈 Atlas 프로젝트를 새로 만들어 연결합니다. 확인을 받으면 Hive가 직접 만들고, cluster는 무료 M0만 사용합니다.",
            "Connect with a new, empty Atlas project. Hive can create it after you confirm, and creates only a free M0 cluster in it.",
        ),
        CloudProvider::Supabase => pick(
            language,
            "조직 화면(https://supabase.com/dashboard/organizations)에서 \"Free Plan\"이 보이는 조직을 고르거나 새로 만듭니다.",
            "On https://supabase.com/dashboard/organizations pick or create an organization that shows \"Free Plan\".",
        ),
    }
}

/// Tier to choose by hand, and what Hive does with it afterwards.
fn own_resource(
    provider: CloudProvider,
    language: InterfaceLanguage,
) -> (&'static str, &'static str) {
    match provider {
        CloudProvider::Neon => (
            pick(language, "요금제 Free", "plan Free"),
            pick(
                language,
                "유료 Neon은 쓴 만큼 요금이 늘어 결제한 뒤에도 Hive가 동기화하지 않습니다.",
                "Paid Neon plans bill by use, so Hive does not sync with them even after you pay.",
            ),
        ),
        CloudProvider::Mongodb => (
            pick(language, "등급 M0(무료)", "tier M0 (free)"),
            pick(
                language,
                "유료 Atlas(Flex, M10 이상)는 결제한 뒤에도 Hive가 연결하지 않습니다.",
                "Hive does not connect to paid Atlas tiers (Flex, M10 and up) even after you pay.",
            ),
        ),
        CloudProvider::Supabase => (
            pick(
                language,
                "추가 기능 없음, 지출 상한(Spend Cap) 켜기",
                "no add-ons, Spend Cap on",
            ),
            pick(
                language,
                "Pro 요금제는 직접 만들고 지출 상한이 켜진 것을 확인하면 Hive가 연결만 합니다. Team과 Enterprise는 지원하지 않습니다.",
                "On Pro, create it yourself and confirm that the Spend Cap is on; Hive then only connects. Team and Enterprise are not supported.",
            ),
        ),
    }
}

/// When the prices were read, with a warning once they are old.
fn price_date(service: &ProviderInfo, language: InterfaceLanguage, today: &str) -> String {
    let day = &table().checked_on;
    let url = &service.pricing_url;
    let ko = language == InterfaceLanguage::Ko;
    match (is_recent(day, today, PRICE_MAX_AGE_DAYS), ko) {
        (true, true) => format!("금액을 확인한 날짜: {day} ({url})"),
        (true, false) => format!("Prices checked on {day} ({url})"),
        (false, true) => format!(
            "금액을 확인한 날짜: {day}. 오래된 정보이니 공식 화면에서 다시 확인하세요: {url}"
        ),
        (false, false) => {
            format!("Prices checked on {day}. This is old, so check the official page again: {url}")
        }
    }
}

/// What to tell the user about sync, or `None` when there is nothing to say.
pub(crate) fn sync_notice(
    judgement: &PlanJudgement,
    decision: &SyncDecision,
    language: InterfaceLanguage,
) -> Option<String> {
    let service = info(judgement.provider);
    let name = &service.name;
    let plan = judgement.plan_name();
    let ko = language == InterfaceLanguage::Ko;
    let stop = match decision {
        SyncDecision::Allowed => return None,
        SyncDecision::AllowedByEarlierCheck { checked_on } => {
            return Some(if ko {
                format!(
                    "지금은 {name} 요금제를 읽을 수 없습니다. 마지막으로 확인한 날짜: {checked_on}"
                )
            } else {
                format!("Hive cannot read your {name} plan now. Last checked on {checked_on}")
            });
        }
        SyncDecision::Stopped(stop) => *stop,
    };
    let why = match (stop, ko) {
        (SyncStop::PlanNotSupported, true) => format!(
            "{name}의 {plan} 요금제는 요금이 늘어날 수 있습니다. {}",
            free_way(judgement.provider, language)
        ),
        (SyncStop::PlanNotSupported, false) => format!(
            "The {name} {plan} plan can cost more over time. {}",
            free_way(judgement.provider, language)
        ),
        (SyncStop::SpendCapNotConfirmed, true) => format!(
            "{name} 지출 상한(Spend Cap)이 켜져 있는지 확인하지 못했습니다. 확인하는 곳: {}",
            service.billing_url
        ),
        (SyncStop::SpendCapNotConfirmed, false) => format!(
            "Hive could not confirm that your {name} Spend Cap is on. Check it here: {}",
            service.billing_url
        ),
        (SyncStop::PlanNotChecked, true) => {
            format!("{name} 요금제가 무료인지 아직 확인하지 못했습니다. 로그인한 뒤 다시 확인하세요.")
        }
        (SyncStop::PlanNotChecked, false) => format!(
            "Hive has not confirmed that your {name} plan is free. Sign in and check again."
        ),
        (SyncStop::CheckTooOld, true) => format!(
            "{name} 요금제를 확인한 지 {PLAN_CHECK_MAX_AGE_DAYS}일이 넘었습니다. 로그인한 뒤 다시 확인하세요."
        ),
        (SyncStop::CheckTooOld, false) => format!(
            "The last {name} plan check is more than {PLAN_CHECK_MAX_AGE_DAYS} days old. Sign in and check again."
        ),
    };
    Some(if ko {
        format!("클라우드 동기화를 멈췄습니다. {why}\n이 컴퓨터의 지식은 그대로 쓸 수 있습니다.")
    } else {
        format!("Cloud sync has stopped. {why}\nThe knowledge on this computer still works.")
    })
}

/// What to tell the user about the database size, or `None` below 80%.
pub(crate) fn capacity_notice(
    judgement: &PlanJudgement,
    capacity: &Capacity,
    language: InterfaceLanguage,
) -> Option<String> {
    let name = &info(judgement.provider).name;
    let ko = language == InterfaceLanguage::Ko;
    let used = megabytes(capacity.used_bytes);
    let limit = megabytes(capacity.limit_bytes);
    let head = match (capacity.level, ko) {
        (CapacityLevel::Normal, _) => return None,
        (CapacityLevel::NotMeasured, true) => {
            return Some(format!(
                "{name} 저장 공간을 재지 못해 올리기를 미뤘습니다. 내려받기와 이 컴퓨터의 지식은 그대로 쓸 수 있습니다."
            ))
        }
        (CapacityLevel::NotMeasured, false) => {
            return Some(format!(
                "Hive could not measure your {name} storage, so uploads wait. Downloads and the knowledge on this computer still work."
            ))
        }
        (CapacityLevel::Notice, true) => {
            format!("{name} 저장 공간의 {NOTICE_PERCENT}% 이상을 썼습니다({used}MB / {limit}MB). {STOP_PERCENT}%가 되면 올리기를 멈춥니다.")
        }
        (CapacityLevel::Notice, false) => {
            format!("Your {name} storage is at least {NOTICE_PERCENT}% full ({used} MB of {limit} MB). Uploads stop at {STOP_PERCENT}%.")
        }
        (CapacityLevel::UploadsStopped, true) => {
            format!("{name} 저장 공간의 {STOP_PERCENT}% 이상을 써서 올리기를 멈췄습니다({used}MB / {limit}MB). 내려받기와 이 컴퓨터의 지식은 그대로 쓸 수 있습니다.")
        }
        (CapacityLevel::UploadsStopped, false) => {
            format!("Uploads have stopped because your {name} storage is at least {STOP_PERCENT}% full ({used} MB of {limit} MB). Downloads and the knowledge on this computer still work.")
        }
    };
    let tail = pick(
        language,
        "정리하려면 에이전트에게 \"Hive 지식 정리해 줘\"라고 요청하세요. 같은 조직의 다른 프로젝트가 쓴 양은 잴 수 없습니다.",
        "To tidy up, ask your agent to \"clean up my Hive knowledge\". Hive cannot measure what other projects in the same organization use.",
    );
    Some(format!("{head}\n{tail}"))
}

/// Whole megabytes, rounded down.
const fn megabytes(bytes: u64) -> u64 {
    bytes / 1_000_000
}

#[cfg(test)]
mod tests;
