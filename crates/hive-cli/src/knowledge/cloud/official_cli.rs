//! The official command-line programs of the three services (OV170-274).
//!
//! Hive runs only the commands `cost` builds and reads their output itself. The output can hold
//! a password or key, so it never reaches the user, a log or an error.

use super::cost::{CloudCommand, CloudProvider};
use super::credential::Secret;
use crate::knowledge_scan::run_bounded_process_with_input;
use crate::user_setup::InterfaceLanguage;
use serde_json::Value;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// `npx` may download the program first, and creating a project takes a while.
const TIMEOUT: Duration = Duration::from_secs(180);
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// How this computer can run the program of one service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CliSource {
    Installed,
    /// A fixed version through `npx`.
    Npx,
    Missing,
}

/// The program did not start, failed or took too long. Its words are dropped on purpose.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CliFailure;

/// The versions of the real tests (OV170-271, OV170-280). Atlas is not on npm.
const fn package(provider: CloudProvider) -> Option<&'static str> {
    match provider {
        CloudProvider::Neon => Some("neon@9.23.0"),
        CloudProvider::Supabase => Some("supabase@3.8.0"),
        CloudProvider::Mongodb => None,
    }
}

pub(super) fn source(provider: CloudProvider) -> CliSource {
    if crate::host_update::launcher(provider.program()).is_some() {
        CliSource::Installed
    } else if package(provider).is_some() && crate::host_update::launcher("npx").is_some() {
        CliSource::Npx
    } else {
        CliSource::Missing
    }
}

/// The sign-in command as the user or agent types it.
pub(super) fn sign_in_command(provider: CloudProvider, source: CliSource) -> String {
    let arguments = match provider {
        CloudProvider::Neon => "login --keyring",
        CloudProvider::Mongodb => "auth login",
        CloudProvider::Supabase => "login",
    };
    match (source, package(provider)) {
        (CliSource::Npx, Some(package)) => format!("npx {package} {arguments}"),
        _ => format!("{} {arguments}", provider.program()),
    }
}

/// Run one command and return what it printed. `input` goes to standard input.
pub(super) fn run(
    provider: CloudProvider,
    command: &CloudCommand,
    input: Option<&Secret>,
) -> Result<Secret, CliFailure> {
    let (program, mut arguments): (PathBuf, Vec<OsString>) = match source(provider) {
        CliSource::Installed => (
            crate::host_update::launcher(command.program()).ok_or(CliFailure)?,
            Vec::new(),
        ),
        CliSource::Npx => (
            crate::host_update::launcher("npx").ok_or(CliFailure)?,
            package(provider).into_iter().map(OsString::from).collect(),
        ),
        CliSource::Missing => return Err(CliFailure),
    };
    arguments.extend(command.arguments().iter().map(OsString::from));
    let mut environment: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| name != "CI" && name != "NO_COLOR")
        .collect();
    environment.push(("NO_COLOR".into(), "1".into()));
    if provider == CloudProvider::Neon {
        // Signed out, the Neon program would open the browser by itself and wait ten minutes.
        environment.push(("CI".into(), "true".into()));
    }
    let output = run_bounded_process_with_input(
        &program,
        &arguments,
        &environment,
        TIMEOUT,
        MAX_OUTPUT_BYTES,
        input.map(|secret| secret.expose().as_bytes().to_vec()),
        "cloud service",
    )
    .map_err(|_| CliFailure)?;
    if !output.success {
        return Err(CliFailure);
    }
    String::from_utf8(output.stdout)
        .map(Secret::new)
        .map_err(|_| CliFailure)
}

/// One organization or project in a list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Listed {
    pub(super) id: String,
    pub(super) name: String,
    /// The organization a project belongs to, when the list says so.
    pub(super) organization: Option<String>,
    pub(super) region: Option<String>,
    pub(super) status: Option<String>,
}

/// Read a JSON list, bare or inside one object. `None` when it is not such a list.
pub(super) fn listed(output: &Secret) -> Option<Vec<Listed>> {
    let value: Value = serde_json::from_str(output.expose()).ok()?;
    let entries = match &value {
        Value::Array(entries) => entries,
        Value::Object(fields) => {
            let named = ["results", "organizations", "orgs", "projects", "data"]
                .iter()
                .find_map(|name| fields.get(*name)?.as_array());
            match named {
                Some(entries) => entries,
                // Atlas leaves the list out when nothing is in it.
                None if value["totalCount"] == 0 => return Some(Vec::new()),
                None => return None,
            }
        }
        _ => return None,
    };
    let text = |entry: &Value, names: &[&str]| {
        names
            .iter()
            .find_map(|name| entry[*name].as_str())
            .map(str::to_owned)
    };
    entries
        .iter()
        .map(|entry| {
            Some(Listed {
                id: text(entry, &["ref", "id", "slug"])?,
                name: text(entry, &["name"]).unwrap_or_default(),
                organization: text(
                    entry,
                    &["organization_id", "org_id", "orgId", "organization_slug"],
                ),
                region: text(entry, &["region_id", "region"]),
                status: text(entry, &["status", "stateName"]),
            })
        })
        .collect()
}

/// The first word of the output that starts with `start`, such as a connection string or key.
pub(super) fn word(output: &Secret, start: &str) -> Option<Secret> {
    words(output, start).into_iter().next()
}

pub(super) fn words(output: &Secret, start: &str) -> Vec<Secret> {
    let mut found = Vec::new();
    let mut text = output.expose();
    while let Some(at) = text.find(start) {
        let rest = &text[at..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ','))
            .unwrap_or(rest.len());
        found.push(Secret::new(rest[..end].to_owned()));
        text = &rest[end..];
    }
    found
}

/// The names of the database users in the output of `dbusers list`.
pub(super) fn database_users(output: &Secret) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(output.expose()).ok()?;
    if value["totalCount"] == 0 {
        return Some(Vec::new());
    }
    let users = value.as_array().or_else(|| value["results"].as_array())?;
    users
        .iter()
        .map(|user| user["username"].as_str().map(str::to_owned))
        .collect()
}

/// Host name of the ready Atlas cluster in the output of `clusters describe`.
pub(super) fn cluster_host(output: &Secret) -> Option<String> {
    let value: Value = serde_json::from_str(output.expose()).ok()?;
    if value["stateName"]
        .as_str()
        .is_some_and(|state| state != "IDLE")
    {
        return None;
    }
    value["connectionStrings"]["standardSrv"]
        .as_str()
        .map(str::to_owned)
}

/// A nearby free region from the computer's time zone, `offset` minutes east of UTC.
pub(super) fn region(
    provider: CloudProvider,
    offset: Option<i64>,
    language: InterfaceLanguage,
) -> &'static str {
    let [neon, mongodb, supabase] = match offset.unwrap_or(-300) {
        // Korea and Japan share one time zone; the language is the only other hint.
        540..=599 if language == InterfaceLanguage::Ko => {
            ["aws-ap-southeast-1", "AP_NORTHEAST_2", "ap-northeast-2"]
        }
        540..=599 => ["aws-ap-southeast-1", "AP_NORTHEAST_2", "ap-northeast-1"],
        600.. => ["aws-ap-southeast-2", "AP_SOUTHEAST_2", "ap-southeast-2"],
        391..=539 => ["aws-ap-southeast-1", "AP_SOUTHEAST_1", "ap-southeast-1"],
        271..=390 => ["aws-ap-southeast-1", "AP_SOUTH_1", "ap-south-1"],
        -60..=270 => ["aws-eu-central-1", "EU_CENTRAL_1", "eu-central-1"],
        -239..=-61 => ["aws-us-east-1", "SA_EAST_1", "sa-east-1"],
        -419..=-240 => ["aws-us-east-1", "US_EAST_1", "us-east-1"],
        _ => ["aws-us-west-2", "US_WEST_2", "us-west-1"],
    };
    match provider {
        CloudProvider::Neon => neon,
        CloudProvider::Mongodb => mongodb,
        CloudProvider::Supabase => supabase,
    }
}
