//! Explicit-consent custom-agent profile projection.
//!
//! This adapter persists only Hive-owned profile and ledger files plus the two
//! exact host-native agent definition paths. It never launches either host.

use crate::judge::read_protected_file;
use crate::run::{
    open_directory_nofollow_path, publish_parent_file, read_parent_file, remove_parent_file,
    AdapterError, FileSnapshot,
};
use crate::{emit_action_result, ActionResult, Evidence};
use cap_std::fs::Dir;
use hive_core::custom_agent::{
    resolve_profiles, route_profile, AgentPermission, AgentScope, CustomAgentProfile,
    HostAgentMapping, HostModelCatalog, HostOrchestrationCapability, RuntimeAttestation,
};
use hive_core::host_requirements::{minimum, version_text, Host, HostFeature, Surface};
use hive_core::judge_auth::{JudgeAttestation, JudgeTrustRoot};
use hive_core::validate_json_schema;
use hive_core::{ensure_consumer_target, sha256_digest};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

pub(crate) const USAGE: &str = "\
Preview, recommend, create, apply, validate, attest, route, or remove one consented Hive custom-agent profile.\n\
\n\
USAGE:\n\
    hive agent preview --profile <profile.json> --root <dir> [--output json]\n\
    hive agent recommend --purpose <text> --scope <user|project> --catalog <catalog.json> --catalog-attestation <attestation.json> --trust-root <trust-root.toml> [--previous-request <creation.json>] [--output json]\n\
    hive agent create --request <creation.json> --root <dir> --accept-decision-digest <sha256> [--prior-decision <creation.json>] [--output json]\n\
    hive agent apply --profile <profile.json> --root <dir> --accept-definition-digest <sha256> [--output json]\n\
    hive agent validate --profile <profile.json> --root <dir> [--output json]\n\
    hive agent preflight --profile <profile.json> --host <codex|claude> --capabilities <capability.json> [--output json]\n\
    hive agent attest --profile <profile.json> --host <codex|claude> --receipt <attestation.json> [--output json]\n\
    hive agent route --user-root <dir> --project-root <dir> --request <text> [--output json]\n\
    hive agent disable --role <role-id> --scope <user|project> --root <dir> --accept-definition-digest <sha256> [--output json]\n\
    hive agent remove --role <role-id> --scope <user|project> --root <dir> --accept-definition-digest <sha256> [--output json]\n";

const PROFILE_DIRECTORY: &str = ".hive/config/custom-subagents";
const LEDGER_PATH: &str = ".hive/config/custom-subagents/OWNERSHIP.json";
const CREATION_REQUEST_SCHEMA: &str =
    include_str!("../../../schemas/custom-subagent-creation-request.schema.json");
const MAXIMUM_HOST_MODEL_CATALOG_BYTES: usize = 256 * 1024;
const MAXIMUM_CATALOG_ATTESTATION_BYTES: usize = 32 * 1024;
const MAXIMUM_CATALOG_TRUST_ROOT_BYTES: usize = 128 * 1024;

#[derive(Debug)]
enum AgentCliError {
    Adapter(AdapterError),
    Input(String),
    Conflict(String),
    Verification(String),
    Capability {
        message: String,
        data: Box<serde_json::Value>,
    },
}

impl From<AdapterError> for AgentCliError {
    fn from(error: AdapterError) -> Self {
        Self::Adapter(error)
    }
}

impl AgentCliError {
    fn status(&self) -> &'static str {
        match self {
            Self::Adapter(error) => error.status(),
            Self::Input(_) => "error",
            Self::Conflict(_) => "conflict",
            Self::Verification(_) | Self::Capability { .. } => "verification-failed",
        }
    }

    fn exit_code(&self) -> u8 {
        match self {
            Self::Adapter(error) => error.exit_code(),
            Self::Input(_) => 2,
            Self::Conflict(_) => 3,
            Self::Verification(_) | Self::Capability { .. } => 5,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Adapter(error) => error.code(),
            Self::Input(_) => "hive.invalid-input",
            Self::Conflict(_) => "hive.agent-ownership-conflict",
            Self::Verification(_) | Self::Capability { .. } => "hive.agent-verification-failed",
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Adapter(error) => error.message(),
            Self::Input(message)
            | Self::Conflict(message)
            | Self::Verification(message)
            | Self::Capability { message, .. } => message,
        }
    }
}

#[derive(Debug)]
struct ProfileArguments {
    profile: PathBuf,
    root: PathBuf,
    accepted_digest: Option<String>,
}

#[derive(Debug)]
struct RemoveArguments {
    role_id: String,
    scope: AgentScope,
    root: PathBuf,
    accepted_digest: String,
}

#[derive(Debug)]
struct DisableArguments {
    role_id: String,
    scope: AgentScope,
    root: PathBuf,
    accepted_digest: String,
}

#[derive(Debug)]
struct RouteArguments {
    user_root: PathBuf,
    project_root: PathBuf,
    request: String,
}

#[derive(Debug)]
struct AttestationArguments {
    profile: PathBuf,
    host: String,
    receipt: PathBuf,
}

#[derive(Debug)]
struct PreflightArguments {
    profile: PathBuf,
    host: String,
    capabilities: PathBuf,
}

#[derive(Debug)]
struct RecommendArguments {
    purpose: String,
    scope: AgentScope,
    catalog: PathBuf,
    catalog_attestation: PathBuf,
    trust_root: PathBuf,
    previous_request: Option<PathBuf>,
}

#[derive(Debug)]
struct VerifiedModelCatalog {
    catalog_id: String,
    digest: String,
}

#[derive(Debug)]
struct CreateArguments {
    request: PathBuf,
    root: PathBuf,
    accepted_digest: String,
    prior_decision: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum CreationDecision {
    Accept,
    Manual,
    Revise,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CreationRequest {
    schema_version: u32,
    purpose: String,
    decision: CreationDecision,
    #[serde(skip_serializing_if = "Option::is_none")]
    prior_decision_digest: Option<String>,
    role_id: String,
    display_name: String,
    description: String,
    scope: AgentScope,
    permission: AgentPermission,
    positive_triggers: Vec<String>,
    negative_triggers: Vec<String>,
    host_mappings: BTreeMap<String, HostAgentMapping>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct OwnershipLedger {
    schema_version: u32,
    entries: BTreeMap<String, OwnershipEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct OwnershipEntry {
    scope: AgentScope,
    definition_digest: String,
    files: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    enabled: bool,
}

impl Default for OwnershipLedger {
    fn default() -> Self {
        Self {
            schema_version: 1,
            entries: BTreeMap::new(),
        }
    }
}

const fn default_true() -> bool {
    true
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty()
        || arguments
            .iter()
            .any(|argument| argument == "--help" || argument == "-h")
    {
        out!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let action = arguments.first().map_or("Agent", String::as_str);
    let result = execute(arguments).unwrap_or_else(|error| ActionResult {
        schema_version: 1,
        action: match action {
            "preview" => "PreviewAgent",
            "recommend" => "RecommendAgent",
            "create" => "CreateAgent",
            "apply" => "ApplyAgent",
            "validate" => "ValidateAgent",
            "preflight" => "PreflightAgent",
            "attest" => "AttestAgent",
            "route" => "RouteAgent",
            "disable" => "DisableAgent",
            "remove" => "RemoveAgent",
            _ => "Agent",
        },
        status: error.status(),
        exit_code: error.exit_code(),
        code: error.code(),
        message: error.message().to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: match &error {
            AgentCliError::Capability { data, .. } => Some(data.as_ref().clone()),
            _ => None,
        },
    });
    emit_action_result(&result)
}

fn execute(arguments: &[String]) -> Result<ActionResult, AgentCliError> {
    match arguments.first().map(String::as_str) {
        Some("preview") => preview(parse_profile_arguments(&arguments[1..], false)?),
        Some("recommend") => recommend(parse_recommend_arguments(&arguments[1..])?),
        Some("create") => create(parse_create_arguments(&arguments[1..])?),
        Some("apply") => apply(parse_profile_arguments(&arguments[1..], true)?),
        Some("validate") => validate(parse_profile_arguments(&arguments[1..], false)?),
        Some("preflight") => preflight(parse_preflight_arguments(&arguments[1..])?),
        Some("attest") => attest(parse_attestation_arguments(&arguments[1..])?),
        Some("route") => route(parse_route_arguments(&arguments[1..])?),
        Some("disable") => disable(parse_disable_arguments(&arguments[1..])?),
        Some("remove") => remove(parse_remove_arguments(&arguments[1..])?),
        Some(other) => Err(AgentCliError::Input(format!(
            "unknown agent action: {other}"
        ))),
        None => Err(AgentCliError::Input("missing agent action".to_owned())),
    }
}

fn parse_recommend_arguments(arguments: &[String]) -> Result<RecommendArguments, AgentCliError> {
    let options = options(
        arguments,
        &[
            "--purpose",
            "--scope",
            "--catalog",
            "--catalog-attestation",
            "--trust-root",
            "--previous-request",
            "--output",
        ],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    Ok(RecommendArguments {
        purpose: required(&options, "--purpose")?.to_owned(),
        scope: parse_scope(required(&options, "--scope")?)?,
        catalog: PathBuf::from(required(&options, "--catalog")?),
        catalog_attestation: PathBuf::from(required(&options, "--catalog-attestation")?),
        trust_root: PathBuf::from(required(&options, "--trust-root")?),
        previous_request: options.get("--previous-request").map(PathBuf::from),
    })
}

fn parse_create_arguments(arguments: &[String]) -> Result<CreateArguments, AgentCliError> {
    let options = options(
        arguments,
        &[
            "--request",
            "--root",
            "--accept-decision-digest",
            "--prior-decision",
            "--output",
        ],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    Ok(CreateArguments {
        request: PathBuf::from(required(&options, "--request")?),
        root: PathBuf::from(required(&options, "--root")?),
        accepted_digest: required(&options, "--accept-decision-digest")?.to_owned(),
        prior_decision: options.get("--prior-decision").map(PathBuf::from),
    })
}

fn parse_attestation_arguments(
    arguments: &[String],
) -> Result<AttestationArguments, AgentCliError> {
    let options = options(arguments, &["--profile", "--host", "--receipt", "--output"])?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    let host = required(&options, "--host")?;
    if !matches!(host, "codex" | "claude") {
        return Err(AgentCliError::Input(
            "host must be codex or claude".to_owned(),
        ));
    }
    Ok(AttestationArguments {
        profile: PathBuf::from(required(&options, "--profile")?),
        host: host.to_owned(),
        receipt: PathBuf::from(required(&options, "--receipt")?),
    })
}

fn parse_preflight_arguments(arguments: &[String]) -> Result<PreflightArguments, AgentCliError> {
    let options = options(
        arguments,
        &["--profile", "--host", "--capabilities", "--output"],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    let host = required(&options, "--host")?;
    if !matches!(host, "codex" | "claude") {
        return Err(AgentCliError::Input(
            "host must be codex or claude".to_owned(),
        ));
    }
    Ok(PreflightArguments {
        profile: PathBuf::from(required(&options, "--profile")?),
        host: host.to_owned(),
        capabilities: PathBuf::from(required(&options, "--capabilities")?),
    })
}

fn parse_route_arguments(arguments: &[String]) -> Result<RouteArguments, AgentCliError> {
    let options = options(
        arguments,
        &["--user-root", "--project-root", "--request", "--output"],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    Ok(RouteArguments {
        user_root: PathBuf::from(required(&options, "--user-root")?),
        project_root: PathBuf::from(required(&options, "--project-root")?),
        request: required(&options, "--request")?.to_owned(),
    })
}

fn parse_profile_arguments(
    arguments: &[String],
    require_acceptance: bool,
) -> Result<ProfileArguments, AgentCliError> {
    let options = options(
        arguments,
        &[
            "--profile",
            "--root",
            "--accept-definition-digest",
            "--output",
        ],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    let accepted_digest = options.get("--accept-definition-digest").cloned();
    if require_acceptance && accepted_digest.is_none() {
        return Err(AgentCliError::Input(
            "apply requires --accept-definition-digest".to_owned(),
        ));
    }
    Ok(ProfileArguments {
        profile: PathBuf::from(required(&options, "--profile")?),
        root: PathBuf::from(required(&options, "--root")?),
        accepted_digest,
    })
}

fn parse_remove_arguments(arguments: &[String]) -> Result<RemoveArguments, AgentCliError> {
    let options = options(
        arguments,
        &[
            "--role",
            "--scope",
            "--root",
            "--accept-definition-digest",
            "--output",
        ],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    let scope = parse_scope(required(&options, "--scope")?)?;
    Ok(RemoveArguments {
        role_id: required(&options, "--role")?.to_owned(),
        scope,
        root: PathBuf::from(required(&options, "--root")?),
        accepted_digest: required(&options, "--accept-definition-digest")?.to_owned(),
    })
}

fn parse_disable_arguments(arguments: &[String]) -> Result<DisableArguments, AgentCliError> {
    let options = options(
        arguments,
        &[
            "--role",
            "--scope",
            "--root",
            "--accept-definition-digest",
            "--output",
        ],
    )?;
    if options.get("--output").is_some_and(|value| value != "json") {
        return Err(AgentCliError::Input("output must be json".to_owned()));
    }
    Ok(DisableArguments {
        role_id: required(&options, "--role")?.to_owned(),
        scope: parse_scope(required(&options, "--scope")?)?,
        root: PathBuf::from(required(&options, "--root")?),
        accepted_digest: required(&options, "--accept-definition-digest")?.to_owned(),
    })
}

fn parse_scope(value: &str) -> Result<AgentScope, AgentCliError> {
    match value {
        "user" => Ok(AgentScope::User),
        "project" => Ok(AgentScope::Project),
        _ => Err(AgentCliError::Input(
            "scope must be user or project".to_owned(),
        )),
    }
}

fn options(
    arguments: &[String],
    allowed: &[&str],
) -> Result<BTreeMap<String, String>, AgentCliError> {
    if !arguments.len().is_multiple_of(2) {
        return Err(AgentCliError::Input(
            "options require one value each".to_owned(),
        ));
    }
    let mut result = BTreeMap::new();
    for pair in arguments.as_chunks::<2>().0 {
        if !allowed.contains(&pair[0].as_str())
            || result.insert(pair[0].clone(), pair[1].clone()).is_some()
        {
            return Err(AgentCliError::Input(format!(
                "unsupported or repeated option: {}",
                pair[0]
            )));
        }
    }
    Ok(result)
}

fn required<'a>(
    options: &'a BTreeMap<String, String>,
    name: &str,
) -> Result<&'a str, AgentCliError> {
    options
        .get(name)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AgentCliError::Input(format!("missing {name}")))
}

fn parse_profile(path: &Path) -> Result<CustomAgentProfile, AgentCliError> {
    let bytes = fs::read(path).map_err(|error| {
        AgentCliError::Input(format!("cannot read profile {}: {error}", path.display()))
    })?;
    parse_profile_bytes(&bytes)
}

fn validate_reserved_authority(profile: &CustomAgentProfile) -> Result<(), AgentCliError> {
    if !profile.reserved {
        return Ok(());
    }
    let canonical = CustomAgentProfile::parse_json(include_bytes!(
        "../../../harness/roles/hive-independent-judge.json"
    ))
    .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    if profile != &canonical {
        return Err(AgentCliError::Conflict(
            "reserved Judge profile may only use the bundled authoritative definition".to_owned(),
        ));
    }
    Ok(())
}

fn projection_files(
    profile: &CustomAgentProfile,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, AgentCliError> {
    let mut files = BTreeMap::new();
    files.insert(
        PathBuf::from(PROFILE_DIRECTORY).join(format!("{}.json", profile.role_id)),
        canonical_profile(profile)?,
    );
    files.insert(
        PathBuf::from(".codex/agents").join(format!("{}.toml", profile.role_id)),
        profile
            .render("codex")
            .map_err(|error| AgentCliError::Verification(error.to_string()))?,
    );
    files.insert(
        PathBuf::from(".claude/agents").join(format!("{}.md", profile.role_id)),
        profile
            .render("claude")
            .map_err(|error| AgentCliError::Verification(error.to_string()))?,
    );
    Ok(files)
}

fn parse_creation_request(path: &Path) -> Result<CreationRequest, AgentCliError> {
    let bytes = fs::read(path).map_err(|error| {
        AgentCliError::Input(format!(
            "cannot read custom agent creation request {}: {error}",
            path.display()
        ))
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
        AgentCliError::Verification(format!("malformed custom agent creation request: {error}"))
    })?;
    validate_json_schema(
        CREATION_REQUEST_SCHEMA,
        &value,
        "custom subagent creation request",
    )
    .map_err(AgentCliError::Verification)?;
    let request: CreationRequest = serde_json::from_value(value).map_err(|error| {
        AgentCliError::Verification(format!("malformed custom agent creation request: {error}"))
    })?;
    if request.schema_version != 1 || request.purpose.trim().is_empty() {
        return Err(AgentCliError::Verification(
            "custom agent creation request has an unsupported schema or empty purpose".to_owned(),
        ));
    }
    validate_decision_shape(&request)?;
    Ok(request)
}

fn validate_decision_shape(request: &CreationRequest) -> Result<(), AgentCliError> {
    match (&request.decision, &request.prior_decision_digest) {
        (CreationDecision::Accept, None)
        | (CreationDecision::Manual | CreationDecision::Revise, Some(_)) => Ok(()),
        (CreationDecision::Accept, Some(_)) => Err(AgentCliError::Verification(
            "accepted recommendation must not name a prior decision".to_owned(),
        )),
        (CreationDecision::Manual | CreationDecision::Revise, None) => {
            Err(AgentCliError::Verification(
                "manual or revised creation requires a prior decision digest".to_owned(),
            ))
        }
    }
}

fn validate_decision_lineage(
    request: &CreationRequest,
    prior_request: Option<&CreationRequest>,
) -> Result<(), AgentCliError> {
    validate_decision_shape(request)?;
    match (&request.decision, prior_request) {
        (CreationDecision::Accept, None) => Ok(()),
        (CreationDecision::Accept, Some(_)) => Err(AgentCliError::Conflict(
            "accepted recommendation must not supply a prior decision file".to_owned(),
        )),
        (CreationDecision::Manual | CreationDecision::Revise, Some(prior))
            if request.prior_decision_digest.as_deref() == Some(&creation_digest(prior)?)
                && prior.scope == request.scope =>
        {
            Ok(())
        }
        (CreationDecision::Manual | CreationDecision::Revise, Some(_)) => {
            Err(AgentCliError::Conflict(
                "prior decision digest or scope does not match the creation request".to_owned(),
            ))
        }
        (CreationDecision::Manual | CreationDecision::Revise, None) => {
            Err(AgentCliError::Conflict(
                "manual or revised creation requires the exact prior decision file".to_owned(),
            ))
        }
    }
}

fn recommended_request(purpose: &str, scope: AgentScope) -> Result<CreationRequest, AgentCliError> {
    if purpose.trim().is_empty() {
        return Err(AgentCliError::Input(
            "custom agent purpose must not be empty".to_owned(),
        ));
    }
    Ok(CreationRequest {
        schema_version: 1,
        purpose: purpose.to_owned(),
        decision: CreationDecision::Accept,
        prior_decision_digest: None,
        role_id: "hive-custom-agent".to_owned(),
        display_name: "Custom agent".to_owned(),
        description: format!("Perform the user-approved purpose: {purpose}"),
        scope,
        permission: AgentPermission::BoundedWrite,
        positive_triggers: vec![purpose.to_owned()],
        negative_triggers: vec!["simple question".to_owned()],
        host_mappings: BTreeMap::from([
            (
                "codex".to_owned(),
                HostAgentMapping {
                    model: "gpt-5.6-terra".to_owned(),
                    effort: hive_core::custom_agent::AgentEffort::High,
                    minimum_version: agent_minimum(Host::Codex),
                },
            ),
            (
                "claude".to_owned(),
                HostAgentMapping {
                    model: "claude-sonnet-5".to_owned(),
                    effort: hive_core::custom_agent::AgentEffort::High,
                    minimum_version: agent_minimum(Host::Claude),
                },
            ),
        ]),
    })
}

/// The first version of `host` that runs custom agents.
fn agent_minimum(host: Host) -> String {
    version_text(minimum(host, Surface::Terminal, HostFeature::CustomAgents))
}

fn revised_recommendation_request(
    purpose: &str,
    scope: AgentScope,
    prior_path: Option<&Path>,
) -> Result<CreationRequest, AgentCliError> {
    let mut request = recommended_request(purpose, scope)?;
    let Some(prior_path) = prior_path else {
        return Ok(request);
    };
    let prior = parse_creation_request(prior_path)?;
    if prior.scope != scope {
        return Err(AgentCliError::Conflict(
            "revised recommendation must retain the prior decision scope".to_owned(),
        ));
    }
    request.decision = CreationDecision::Revise;
    request.prior_decision_digest = Some(creation_digest(&prior)?);
    Ok(request)
}

fn creation_digest(request: &CreationRequest) -> Result<String, AgentCliError> {
    serde_json_canonicalizer::to_vec(request)
        .map(|bytes| sha256_digest(&bytes))
        .map_err(|error| AgentCliError::Verification(error.to_string()))
}

fn creation_profile(request: CreationRequest) -> Result<CustomAgentProfile, AgentCliError> {
    if request.role_id == "hive-independent-judge" {
        return Err(AgentCliError::Conflict(
            "reserved Judge profile cannot be created or overridden".to_owned(),
        ));
    }
    let mut profile = CustomAgentProfile {
        schema_version: request.schema_version,
        role_id: request.role_id,
        display_name: request.display_name,
        description: request.description,
        scope: request.scope,
        reserved: false,
        permission: request.permission,
        positive_triggers: request.positive_triggers,
        negative_triggers: request.negative_triggers,
        host_mappings: request.host_mappings,
        definition_digest: String::new(),
    };
    profile.definition_digest = profile
        .computed_digest()
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    let canonical = serde_json::to_vec(&profile)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    parse_profile_bytes(&canonical)
}

fn parse_profile_bytes(bytes: &[u8]) -> Result<CustomAgentProfile, AgentCliError> {
    let profile = CustomAgentProfile::parse_json(bytes)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    validate_reserved_authority(&profile)?;
    Ok(profile)
}

fn canonical_profile(profile: &CustomAgentProfile) -> Result<Vec<u8>, AgentCliError> {
    serde_json_canonicalizer::to_vec(profile)
        .map(|mut bytes| {
            bytes.push(b'\n');
            bytes
        })
        .map_err(|error| AgentCliError::Verification(error.to_string()))
}

fn verify_recommendation_catalog(
    catalog_bytes: &[u8],
    attestation_bytes: &[u8],
    trust_root_bytes: &[u8],
    profile: &CustomAgentProfile,
) -> Result<VerifiedModelCatalog, AgentCliError> {
    let catalog = HostModelCatalog::parse_json(catalog_bytes)
        .map_err(|_| AgentCliError::Verification("host model catalog is invalid".to_owned()))?;
    let attestation = JudgeAttestation::parse_json(attestation_bytes).map_err(|_| {
        AgentCliError::Verification("host model catalog attestation is invalid".to_owned())
    })?;
    let trust_root_text = std::str::from_utf8(trust_root_bytes).map_err(|_| {
        AgentCliError::Verification("host model catalog trust root is not UTF-8 TOML".to_owned())
    })?;
    let trust_root: JudgeTrustRoot = toml::from_str(trust_root_text).map_err(|_| {
        AgentCliError::Verification("host model catalog trust root is invalid".to_owned())
    })?;
    catalog
        .verify_profile(&attestation, &trust_root, profile)
        .map_err(|_| {
            AgentCliError::Verification(
                "host model catalog does not authenticate every recommended mapping".to_owned(),
            )
        })?;
    Ok(VerifiedModelCatalog {
        catalog_id: catalog.catalog_id,
        digest: sha256_digest(catalog_bytes),
    })
}

fn read_verified_recommendation_catalog(
    arguments: &RecommendArguments,
    profile: &CustomAgentProfile,
) -> Result<VerifiedModelCatalog, AgentCliError> {
    let catalog = read_protected_file(
        &arguments.catalog,
        MAXIMUM_HOST_MODEL_CATALOG_BYTES,
        None,
        "host model catalog",
    )?;
    let attestation = read_protected_file(
        &arguments.catalog_attestation,
        MAXIMUM_CATALOG_ATTESTATION_BYTES,
        None,
        "host model catalog attestation",
    )?;
    let trust_root = read_protected_file(
        &arguments.trust_root,
        MAXIMUM_CATALOG_TRUST_ROOT_BYTES,
        None,
        "host model catalog trust root",
    )?;
    verify_recommendation_catalog(&catalog, &attestation, &trust_root, profile)
}

#[allow(clippy::needless_pass_by_value)]
fn preview(arguments: ProfileArguments) -> Result<ActionResult, AgentCliError> {
    let profile = parse_profile(&arguments.profile)?;
    prepare_root(&arguments.root, profile.scope)?;
    let files = projection_files(&profile)?;
    Ok(success(
        "PreviewAgent",
        "hive.agent-preview",
        "custom agent projection preview prepared",
        Vec::new(),
        &profile,
        &files,
        Some("apply requires the displayed definition digest".to_owned()),
    ))
}

#[allow(clippy::needless_pass_by_value)]
fn recommend(arguments: RecommendArguments) -> Result<ActionResult, AgentCliError> {
    let request = revised_recommendation_request(
        &arguments.purpose,
        arguments.scope,
        arguments.previous_request.as_deref(),
    )?;
    let profile = creation_profile(request.clone())?;
    let catalog = read_verified_recommendation_catalog(&arguments, &profile)?;
    let decision_digest = creation_digest(&request)?;
    Ok(ActionResult {
        schema_version: 1,
        action: "RecommendAgent",
        status: "success",
        exit_code: 0,
        code: "hive.agent-recommendation",
        message: "purpose-first custom agent recommendation prepared".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "host-model-catalog",
            locator: catalog.catalog_id.clone(),
            digest: catalog.digest.clone(),
        }],
        next_action: Some(
            "choose accept, manual, or revise and create with the displayed decision digest"
                .to_owned(),
        ),
        data: Some(json!({
            "purpose": arguments.purpose,
            "choices": ["accept", "manual", "revise"],
            "decision_digest": decision_digest,
            "host_model_catalog": {
                "catalog_id": catalog.catalog_id,
                "digest": catalog.digest,
            },
            "request": request,
            "spawned": false,
        })),
    })
}

#[allow(clippy::needless_pass_by_value)]
fn create(arguments: CreateArguments) -> Result<ActionResult, AgentCliError> {
    let request = parse_creation_request(&arguments.request)?;
    let prior_request = arguments
        .prior_decision
        .as_deref()
        .map(parse_creation_request)
        .transpose()?;
    validate_decision_lineage(&request, prior_request.as_ref())?;
    let decision_digest = creation_digest(&request)?;
    if arguments.accepted_digest != decision_digest {
        return Err(AgentCliError::Conflict(
            "accepted decision digest does not match creation request".to_owned(),
        ));
    }
    let profile = creation_profile(request)?;
    apply_profile(
        &profile,
        &arguments.root,
        "CreateAgent",
        "hive.agent-created",
        "consented custom agent creation applied",
        Some(decision_digest),
    )
}

#[allow(clippy::needless_pass_by_value)]
fn validate(arguments: ProfileArguments) -> Result<ActionResult, AgentCliError> {
    let profile = parse_profile(&arguments.profile)?;
    let root = prepare_root(&arguments.root, profile.scope)?;
    let files = projection_files(&profile)?;
    let ledger = read_ledger(&root)?;
    let entry = ledger.entries.get(&profile.role_id).ok_or_else(|| {
        AgentCliError::Verification("profile has no Hive ownership ledger entry".to_owned())
    })?;
    if entry.scope != profile.scope || entry.definition_digest != profile.definition_digest {
        return Err(AgentCliError::Verification(
            "profile ledger does not bind this definition".to_owned(),
        ));
    }
    validate_owned_files(&root, entry, &files)?;
    Ok(success(
        "ValidateAgent",
        "hive.agent-valid",
        "custom agent profile and owned projections are valid",
        Vec::new(),
        &profile,
        &files,
        None,
    ))
}

#[allow(clippy::needless_pass_by_value)]
fn attest(arguments: AttestationArguments) -> Result<ActionResult, AgentCliError> {
    let profile = parse_profile(&arguments.profile)?;
    let receipt = fs::read(&arguments.receipt).map_err(|error| {
        AgentCliError::Input(format!(
            "cannot read runtime attestation {}: {error}",
            arguments.receipt.display()
        ))
    })?;
    let attestation = RuntimeAttestation::parse_and_verify(&receipt, &profile, &arguments.host)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    Ok(ActionResult {
        schema_version: 1,
        action: "AttestAgent",
        status: "success",
        exit_code: 0,
        code: "hive.agent-attested",
        message: "custom agent runtime attestation exactly matches its profile".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "custom-agent-attestation",
            locator: attestation.attestation_id.clone(),
            digest: profile.definition_digest.clone(),
        }],
        next_action: None,
        data: Some(json!({
            "host": attestation.host,
            "role_id": attestation.role_id,
            "scope": attestation.scope,
            "model": attestation.model,
            "effort": attestation.effort,
            "definition_digest": attestation.definition_digest,
            "native_task_id": attestation.native_task_id,
            "spawned": false,
        })),
    })
}

fn preflight(arguments: PreflightArguments) -> Result<ActionResult, AgentCliError> {
    let profile = parse_profile(&arguments.profile)?;
    let capability_bytes = fs::read(&arguments.capabilities).map_err(|error| {
        AgentCliError::Input(format!(
            "cannot read host capability evidence {}: {error}",
            arguments.capabilities.display()
        ))
    })?;
    let capability = HostOrchestrationCapability::parse_json(&capability_bytes)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    capability
        .verify_profile_activation(&profile, &arguments.host)
        .map_err(|error| AgentCliError::Capability {
            message: error.to_string(),
            data: Box::new(json!({
                "activation":"default-off", "profile_activation_supported":false,
                "host":capability.host,"host_version":capability.host_version,
                "runtime_support":{
                    "periodic_observation":capability.runtime_support()[0],
                    "active_turn_control":capability.runtime_support()[1],
                    "semantic_after_capture":capability.runtime_support()[2],
                    "active_connection_verified":false
                },
                "spawned":false
            })),
        })?;
    let capability_digest = sha256_digest(&capability_bytes);
    Ok(ActionResult {
        schema_version: 1,
        action: "PreflightAgent",
        status: "success",
        exit_code: 0,
        code: "hive.agent-preflight",
        message: "declared host capabilities pass profile checks; activation remains default-off".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![
            Evidence {
                kind: "custom-agent-profile",
                locator: profile.role_id.clone(),
                digest: profile.definition_digest.clone(),
            },
            Evidence {
                kind: "host-orchestration-capability",
                locator: arguments.host,
                digest: capability_digest.clone(),
            },
        ],
        next_action: Some(
            "project the consented profile, then collect an exact runtime attestation after a fresh host session".to_owned(),
        ),
        data: Some(json!({
            "role_id": profile.role_id,
            "scope": profile.scope,
            "host": capability.host,
            "host_version": capability.host_version,
            "host_capability_digest": capability_digest,
            "activation": "default-off",
            "runtime_support": {
                "periodic_observation": capability.runtime_support()[0],
                "active_turn_control": capability.runtime_support()[1],
                "semantic_after_capture": capability.runtime_support()[2],
                "declared_periodic_control_supported": capability.supports_periodic_control(),
                "active_connection_verified": false,
            },
            "spawned": false,
        })),
    })
}

#[allow(clippy::needless_pass_by_value)]
fn route(arguments: RouteArguments) -> Result<ActionResult, AgentCliError> {
    let user_root = prepare_root(&arguments.user_root, AgentScope::User)?;
    let project_root = prepare_root(&arguments.project_root, AgentScope::Project)?;
    let profiles = resolve_profiles(
        &read_profiles(&user_root, AgentScope::User)?,
        &read_profiles(&project_root, AgentScope::Project)?,
    )
    .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    let selected = route_profile(&profiles, &arguments.request);
    let evidence = selected.map_or_else(Vec::new, |profile| {
        vec![Evidence {
            kind: "custom-agent-profile",
            locator: profile.role_id.clone(),
            digest: profile.definition_digest.clone(),
        }]
    });
    Ok(ActionResult {
        schema_version: 1,
        action: "RouteAgent",
        status: "success",
        exit_code: 0,
        code: "hive.agent-route",
        message: "custom agent route resolved without host launch".to_owned(),
        changed_paths: Vec::new(),
        evidence,
        next_action: None,
        data: Some(json!({
            "role_id": selected.map(|profile| &profile.role_id),
            "scope": selected.map(|profile| profile.scope),
            "definition_digest": selected.map(|profile| &profile.definition_digest),
            "host_mappings": selected.map(|profile| &profile.host_mappings),
            "spawned": false,
        })),
    })
}

fn apply(arguments: ProfileArguments) -> Result<ActionResult, AgentCliError> {
    let profile = parse_profile(&arguments.profile)?;
    let accepted = arguments
        .accepted_digest
        .expect("apply acceptance is required by parser");
    if accepted != profile.definition_digest {
        return Err(AgentCliError::Conflict(
            "accepted definition digest does not match profile".to_owned(),
        ));
    }
    apply_profile(
        &profile,
        &arguments.root,
        "ApplyAgent",
        "hive.agent-applied",
        "consented custom agent profile projection applied",
        None,
    )
}

fn apply_profile(
    profile: &CustomAgentProfile,
    root_argument: &Path,
    action: &'static str,
    code: &'static str,
    message: &'static str,
    decision_digest: Option<String>,
) -> Result<ActionResult, AgentCliError> {
    let root = prepare_root(root_argument, profile.scope)?;
    let files = projection_files(profile)?;
    let mut ledger = read_ledger(&root)?;
    let previous = ledger.entries.get(&profile.role_id).cloned();
    if let Some(previous) = previous.as_ref() {
        if previous.scope != profile.scope {
            return Err(AgentCliError::Conflict(
                "role id is already owned in another scope".to_owned(),
            ));
        }
    }
    for (path, bytes) in &files {
        validate_replacement(&root, path, bytes, previous.as_ref())?;
    }
    let mut changed = Vec::new();
    for (path, bytes) in &files {
        if write_if_changed(&root, path, bytes)? {
            changed.push(portable(path));
        }
    }
    let entry = OwnershipEntry {
        scope: profile.scope,
        definition_digest: profile.definition_digest.clone(),
        files: files
            .iter()
            .map(|(path, bytes)| (portable(path), sha256_digest(bytes)))
            .collect(),
        enabled: true,
    };
    ledger.entries.insert(profile.role_id.clone(), entry);
    let ledger_bytes = serde_json_canonicalizer::to_vec(&ledger)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    if write_if_changed(&root, Path::new(LEDGER_PATH), &ledger_bytes)? {
        changed.push(LEDGER_PATH.to_owned());
    }
    Ok(success(
        action,
        code,
        message,
        changed,
        profile,
        &files,
        decision_digest.map(|digest| format!("creation decision accepted: {digest}")),
    ))
}

#[allow(clippy::needless_pass_by_value)]
fn remove(arguments: RemoveArguments) -> Result<ActionResult, AgentCliError> {
    let root = prepare_root(&arguments.root, arguments.scope)?;
    let mut ledger = read_ledger(&root)?;
    let entry = ledger
        .entries
        .get(&arguments.role_id)
        .cloned()
        .ok_or_else(|| {
            AgentCliError::Verification("profile has no Hive ownership ledger entry".to_owned())
        })?;
    if entry.scope != arguments.scope || entry.definition_digest != arguments.accepted_digest {
        return Err(AgentCliError::Conflict(
            "accepted digest does not authorize this profile removal".to_owned(),
        ));
    }
    let mut changed = Vec::new();
    for (path, expected_digest) in &entry.files {
        let path = Path::new(path);
        if remove_if_owned(&root, path, expected_digest)? {
            changed.push(portable(path));
        }
    }
    ledger.entries.remove(&arguments.role_id);
    let ledger_bytes = serde_json_canonicalizer::to_vec(&ledger)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    if write_if_changed(&root, Path::new(LEDGER_PATH), &ledger_bytes)? {
        changed.push(LEDGER_PATH.to_owned());
    }
    Ok(ActionResult {
        schema_version: 1,
        action: "RemoveAgent",
        status: "success",
        exit_code: 0,
        code: "hive.agent-removed",
        message: "consented custom agent profile removed without foreign overwrite".to_owned(),
        changed_paths: changed,
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"role_id": arguments.role_id})),
    })
}

fn remove_if_owned(
    root: &Path,
    relative: &Path,
    expected_digest: &str,
) -> Result<bool, AgentCliError> {
    let root = open_directory_nofollow_path(root)?;
    let (parent, name) = custom_projection_parent(&root, relative)?;
    let bytes = match parent.symlink_metadata(&name) {
        Ok(metadata) if metadata.is_file() => read_parent_file(&parent, &name, 1024 * 1024)
            .map_err(|error| {
                AgentCliError::Conflict(format!(
                    "cannot read owned projection {}: {error}",
                    relative.display()
                ))
            })?,
        Ok(_) => {
            return Err(AgentCliError::Conflict(format!(
                "refusing to remove a non-regular projection {}",
                relative.display()
            )))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(AgentCliError::Conflict(format!(
                "cannot inspect projection {}: {error}",
                relative.display()
            )))
        }
    };
    if sha256_digest(&bytes) != expected_digest {
        return Err(AgentCliError::Conflict(format!(
            "refusing to remove changed or foreign projection {}",
            relative.display()
        )));
    }
    remove_parent_file(&parent, &name, &bytes).map_err(|error| {
        AgentCliError::Conflict(format!(
            "cannot atomically remove owned projection {}: {error}",
            relative.display()
        ))
    })
}

#[allow(clippy::needless_pass_by_value)]
fn disable(arguments: DisableArguments) -> Result<ActionResult, AgentCliError> {
    let root = prepare_root(&arguments.root, arguments.scope)?;
    let mut ledger = read_ledger(&root)?;
    let entry = ledger.entries.get_mut(&arguments.role_id).ok_or_else(|| {
        AgentCliError::Verification("profile has no Hive ownership ledger entry".to_owned())
    })?;
    if entry.scope != arguments.scope || entry.definition_digest != arguments.accepted_digest {
        return Err(AgentCliError::Conflict(
            "accepted digest does not authorize this profile disablement".to_owned(),
        ));
    }
    if !entry.enabled {
        return Ok(ActionResult {
            schema_version: 1,
            action: "DisableAgent",
            status: "success",
            exit_code: 0,
            code: "hive.agent-already-disabled",
            message: "custom agent is already disabled for automatic routing".to_owned(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({"role_id": arguments.role_id, "enabled": false, "spawned": false})),
        });
    }
    entry.enabled = false;
    let ledger_bytes = serde_json_canonicalizer::to_vec(&ledger)
        .map_err(|error| AgentCliError::Verification(error.to_string()))?;
    let changed = write_if_changed(&root, Path::new(LEDGER_PATH), &ledger_bytes)?;
    Ok(ActionResult {
        schema_version: 1,
        action: "DisableAgent",
        status: "success",
        exit_code: 0,
        code: "hive.agent-disabled",
        message: "custom agent remains installed but is disabled for automatic routing".to_owned(),
        changed_paths: changed
            .then(|| LEDGER_PATH.to_owned())
            .into_iter()
            .collect(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"role_id": arguments.role_id, "enabled": false, "spawned": false})),
    })
}

fn success(
    action: &'static str,
    code: &'static str,
    message: &'static str,
    changed_paths: Vec<String>,
    profile: &CustomAgentProfile,
    files: &BTreeMap<PathBuf, Vec<u8>>,
    next_action: Option<String>,
) -> ActionResult {
    let projections = files
        .iter()
        .map(|(path, bytes)| json!({"path": portable(path), "digest": sha256_digest(bytes)}))
        .collect::<Vec<_>>();
    ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code,
        message: message.to_owned(),
        changed_paths,
        evidence: vec![Evidence {
            kind: "custom-agent-profile",
            locator: profile.role_id.clone(),
            digest: profile.definition_digest.clone(),
        }],
        next_action,
        data: Some(
            json!({"scope": profile.scope, "definition_digest": profile.definition_digest, "projections": projections, "consent_required": true, "spawned": false}),
        ),
    }
}

fn prepare_root(root: &Path, scope: AgentScope) -> Result<PathBuf, AgentCliError> {
    if scope == AgentScope::Project {
        ensure_consumer_target(root).map_err(|error| AgentCliError::Conflict(error.to_string()))?;
    }
    let metadata = fs::symlink_metadata(root).map_err(|error| {
        AgentCliError::Input(format!(
            "cannot inspect profile root {}: {error}",
            root.display()
        ))
    })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(AgentCliError::Conflict(
            "profile root must be a non-symlink directory".to_owned(),
        ));
    }
    fs::canonicalize(root)
        .map_err(|error| AgentCliError::Input(format!("cannot canonicalize profile root: {error}")))
}

fn read_ledger(root: &Path) -> Result<OwnershipLedger, AgentCliError> {
    let path = safe_path(root, Path::new(LEDGER_PATH))?;
    match fs::read(path) {
        Ok(bytes) => {
            let ledger: OwnershipLedger = serde_json::from_slice(&bytes).map_err(|error| {
                AgentCliError::Verification(format!(
                    "malformed custom agent ownership ledger: {error}"
                ))
            })?;
            if ledger.schema_version != 1 {
                return Err(AgentCliError::Verification(
                    "unsupported custom agent ownership ledger".to_owned(),
                ));
            }
            Ok(ledger)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(OwnershipLedger::default())
        }
        Err(error) => Err(AgentCliError::Conflict(format!(
            "cannot read custom agent ownership ledger: {error}"
        ))),
    }
}

/// U3 corpus test entry: one stored custom agent profile, read as [`read_profiles`] reads each
/// file ([`parse_profile_bytes`]); returns its `schema_version`.
#[cfg(test)]
pub(crate) fn reads_custom_agent_profile(bytes: &[u8]) -> Result<u32, String> {
    parse_profile_bytes(bytes)
        .map(|profile| profile.schema_version)
        .map_err(|error| error.message().to_owned())
}

/// U3 corpus test entry: the ownership ledger under `root`, read by [`read_ledger`]; returns its
/// `schema_version`.
#[cfg(test)]
pub(crate) fn reads_custom_agent_ledger(root: &Path) -> Result<u32, String> {
    if !root.join(LEDGER_PATH).is_file() {
        return Err(format!("{LEDGER_PATH} is missing"));
    }
    read_ledger(root)
        .map(|ledger| ledger.schema_version)
        .map_err(|error| error.message().to_owned())
}

fn read_profiles(
    root: &Path,
    expected_scope: AgentScope,
) -> Result<Vec<CustomAgentProfile>, AgentCliError> {
    let ledger = read_ledger(root)?;
    let directory = safe_path(root, Path::new(PROFILE_DIRECTORY))?;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(AgentCliError::Conflict(format!(
                "cannot read custom agent profile directory: {error}"
            )))
        }
    };
    let mut profiles = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            AgentCliError::Conflict(format!("cannot inspect custom agent profile: {error}"))
        })?;
        let file_type = entry.file_type().map_err(|error| {
            AgentCliError::Conflict(format!("cannot inspect custom agent profile type: {error}"))
        })?;
        if entry.file_name() == "OWNERSHIP.json" {
            if file_type.is_symlink() || !file_type.is_file() {
                return Err(AgentCliError::Conflict(
                    "custom agent ownership ledger is not a regular file".to_owned(),
                ));
            }
            continue;
        }
        if file_type.is_symlink() || !file_type.is_file() {
            return Err(AgentCliError::Conflict(
                "custom agent profile directory contains a non-regular entry".to_owned(),
            ));
        }
        if entry
            .path()
            .extension()
            .is_none_or(|extension| extension != "json")
        {
            return Err(AgentCliError::Verification(
                "custom agent profile directory contains a non-JSON definition".to_owned(),
            ));
        }
        let profile = parse_profile(&entry.path())?;
        if profile.scope != expected_scope {
            return Err(AgentCliError::Verification(
                "custom agent profile is stored in the wrong scope".to_owned(),
            ));
        }
        let entry = ledger.entries.get(&profile.role_id).ok_or_else(|| {
            AgentCliError::Verification(
                "custom agent profile is missing its Hive ownership ledger entry".to_owned(),
            )
        })?;
        if entry.scope != profile.scope || entry.definition_digest != profile.definition_digest {
            return Err(AgentCliError::Verification(
                "custom agent profile is not bound by its ownership ledger".to_owned(),
            ));
        }
        if !entry.enabled {
            continue;
        }
        profiles.push(profile);
    }
    Ok(profiles)
}

fn validate_owned_files(
    root: &Path,
    entry: &OwnershipEntry,
    files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<(), AgentCliError> {
    if entry.files.len() != files.len() {
        return Err(AgentCliError::Verification(
            "profile ledger projection count differs".to_owned(),
        ));
    }
    for (path, expected) in files {
        let key = portable(path);
        if entry.files.get(&key) != Some(&sha256_digest(expected)) {
            return Err(AgentCliError::Verification(format!(
                "profile ledger does not bind {key}"
            )));
        }
        let actual = fs::read(safe_path(root, path)?).map_err(|error| {
            AgentCliError::Verification(format!("cannot read owned projection {key}: {error}"))
        })?;
        if actual != *expected {
            return Err(AgentCliError::Verification(format!(
                "owned projection drift: {key}"
            )));
        }
    }
    Ok(())
}

fn validate_replacement(
    root: &Path,
    path: &Path,
    expected: &[u8],
    previous: Option<&OwnershipEntry>,
) -> Result<(), AgentCliError> {
    let absolute = safe_path(root, path)?;
    match fs::read(&absolute) {
        Ok(actual) if actual == expected => Ok(()),
        Ok(actual) => {
            let key = portable(path);
            let owned = previous
                .and_then(|entry| entry.files.get(&key))
                .is_some_and(|digest| digest == &sha256_digest(&actual));
            if owned {
                Ok(())
            } else {
                Err(AgentCliError::Conflict(format!(
                    "refusing to replace foreign or changed host projection {key}"
                )))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AgentCliError::Conflict(format!(
            "cannot inspect projection {}: {error}",
            path.display()
        ))),
    }
}

fn write_if_changed(root: &Path, relative: &Path, bytes: &[u8]) -> Result<bool, AgentCliError> {
    let root = open_directory_nofollow_path(root)?;
    let (parent, name) = custom_projection_parent(&root, relative)?;
    let expected = match parent.symlink_metadata(&name) {
        Ok(metadata) if metadata.is_file() => FileSnapshot::File(
            read_parent_file(&parent, &name, 1024 * 1024).map_err(|error| {
                AgentCliError::Conflict(format!(
                    "cannot read existing custom agent projection {}: {error}",
                    relative.display()
                ))
            })?,
        ),
        Ok(_) => {
            return Err(AgentCliError::Conflict(format!(
                "custom agent projection is not a regular file: {}",
                relative.display()
            )))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => FileSnapshot::Missing,
        Err(error) => {
            return Err(AgentCliError::Conflict(format!(
                "cannot inspect custom agent projection {}: {error}",
                relative.display()
            )))
        }
    };
    if expected.bytes() == Some(bytes) {
        return Ok(false);
    }
    publish_parent_file(&parent, &name, &expected, bytes).map_err(|error| {
        AgentCliError::Conflict(format!(
            "cannot atomically publish custom agent projection {}: {error}",
            relative.display()
        ))
    })?;
    Ok(true)
}

fn custom_projection_parent(root: &Dir, relative: &Path) -> Result<(Dir, OsString), AgentCliError> {
    let components = relative
        .components()
        .map(|component| match component {
            Component::Normal(name) => Ok(name.to_os_string()),
            _ => Err(AgentCliError::Input(
                "custom agent projection path is unsafe".to_owned(),
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let file_name = components.last().cloned().ok_or_else(|| {
        AgentCliError::Input("custom agent projection has no file name".to_owned())
    })?;
    let allowed = match components.as_slice() {
        [first, second, third, file]
            if first == ".hive"
                && second == "config"
                && third == "custom-subagents"
                && (file == "OWNERSHIP.json"
                    || Path::new(file)
                        .extension()
                        .is_some_and(|value| value == "json")) =>
        {
            true
        }
        [first, second, file]
            if first == ".codex"
                && second == "agents"
                && Path::new(file)
                    .extension()
                    .is_some_and(|value| value == "toml") =>
        {
            true
        }
        [first, second, file]
            if first == ".claude"
                && second == "agents"
                && Path::new(file)
                    .extension()
                    .is_some_and(|value| value == "md") =>
        {
            true
        }
        _ => false,
    };
    if !allowed {
        return Err(AgentCliError::Input(
            "custom agent projection is outside its exact owned paths".to_owned(),
        ));
    }
    let mut parent = root
        .try_clone()
        .map_err(|error| AgentCliError::Conflict(format!("cannot pin profile root: {error}")))?;
    for component in &components[..components.len() - 1] {
        match parent.symlink_metadata(component) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(AgentCliError::Conflict(
                    "custom agent projection ancestor is not a no-follow directory".to_owned(),
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                parent.create_dir(component).map_err(|error| {
                    AgentCliError::Conflict(format!(
                        "cannot create custom agent owned directory: {error}"
                    ))
                })?;
            }
            Err(error) => {
                return Err(AgentCliError::Conflict(format!(
                    "cannot inspect custom agent projection ancestor: {error}"
                )))
            }
        }
        parent = hive_core::dir_open::open_dir_nofollow(&parent, component).map_err(|error| {
            AgentCliError::Conflict(format!(
                "cannot open custom agent projection ancestor without following links: {error}"
            ))
        })?;
    }
    Ok((parent, file_name))
}

fn safe_path(root: &Path, relative: &Path) -> Result<PathBuf, AgentCliError> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AgentCliError::Input(
            "custom agent projection path is unsafe".to_owned(),
        ));
    }
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            unreachable!()
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(AgentCliError::Conflict(format!(
                    "custom agent projection crosses symlink: {}",
                    current.display()
                )))
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AgentCliError::Conflict(format!(
                    "cannot inspect projection path: {error}"
                )))
            }
        }
    }
    Ok(current)
}

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEMPORARY_ROOT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn temporary_root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hive-agent-cli-{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos(),
            TEMPORARY_ROOT_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).expect("root");
        fs::canonicalize(path).expect("canonical root")
    }

    fn profile() -> CustomAgentProfile {
        CustomAgentProfile::parse_json(include_bytes!(
            "../../../harness/roles/hive-complex-implementer.json"
        ))
        .expect("profile")
    }

    fn lowercase_hex(bytes: &[u8]) -> String {
        let mut value = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            write!(&mut value, "{byte:02x}").expect("write to string");
        }
        value
    }

    fn signed_catalog_bytes(
        profile: &CustomAgentProfile,
        omit_one_mapping: bool,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut models = profile
            .host_mappings
            .iter()
            .map(
                |(host, mapping)| hive_core::custom_agent::HostModelCatalogEntry {
                    host: host.clone(),
                    model: mapping.model.clone(),
                    efforts: vec![mapping.effort],
                    minimum_version: mapping.minimum_version.clone(),
                },
            )
            .collect::<Vec<_>>();
        if omit_one_mapping {
            models.pop();
        }
        let catalog = HostModelCatalog {
            schema_version: 1,
            catalog_id: "catalog-2026-08-13".to_owned(),
            principal_id: "host-catalog-authority".to_owned(),
            issued_at: "2026-08-13T00:00:00Z".to_owned(),
            models,
        };
        let signing_key = SigningKey::from_bytes(&[7_u8; 32]);
        let mut trust_root = JudgeTrustRoot {
            schema_version: 1,
            trust_root_id: "host-catalog-root".to_owned(),
            revision: 1,
            issued_at: "2026-08-13T00:00:00Z".to_owned(),
            keys: vec![hive_core::judge_auth::TrustedJudgeKey {
                key_id: "catalog-key-1".to_owned(),
                principal_id: catalog.principal_id.clone(),
                purpose: hive_core::judge_auth::KeyPurpose::HostModelCatalog,
                algorithm: "ed25519".to_owned(),
                public_key: format!(
                    "ed25519:{}",
                    lowercase_hex(&signing_key.verifying_key().to_bytes())
                ),
                status: hive_core::judge_auth::KeyStatus::Active,
                valid_from: "2026-08-01T00:00:00Z".to_owned(),
                valid_until: "2026-09-01T00:00:00Z".to_owned(),
            }],
            root_digest: String::new(),
        };
        trust_root.root_digest = trust_root.computed_digest().expect("trust root digest");
        let catalog_digest = sha256_digest(
            &serde_json_canonicalizer::to_vec(&catalog).expect("catalog canonical bytes"),
        );
        let mut attestation = JudgeAttestation {
            schema_version: 1,
            trust_root_id: trust_root.trust_root_id.clone(),
            artifact_kind: hive_core::judge_auth::ArtifactKind::HostModelCatalog,
            artifact_digest: catalog_digest,
            principal_id: catalog.principal_id.clone(),
            key_id: "catalog-key-1".to_owned(),
            signature: String::new(),
        };
        attestation.signature = format!(
            "ed25519:{}",
            lowercase_hex(
                &signing_key
                    .sign(&attestation.signing_message().expect("signing message"))
                    .to_bytes(),
            )
        );
        (
            serde_json::to_vec(&catalog).expect("catalog bytes"),
            serde_json::to_vec(&attestation).expect("attestation bytes"),
            toml::to_string(&trust_root)
                .expect("trust root TOML")
                .into_bytes(),
        )
    }

    fn apply_profile(root: &Path, profile: &CustomAgentProfile, name: &str) {
        let input = root.join(name);
        fs::write(&input, canonical_profile(profile).expect("profile bytes")).expect("input");
        apply(ProfileArguments {
            profile: input,
            root: root.to_path_buf(),
            accepted_digest: Some(profile.definition_digest.clone()),
        })
        .expect("apply");
    }

    #[test]
    fn recommendation_catalog_requires_a_valid_signature_and_exact_mappings() {
        let request = recommended_request("review accessibility contrast", AgentScope::Project)
            .expect("recommendation");
        let profile = creation_profile(request).expect("profile");
        let (catalog, attestation, trust_root) = signed_catalog_bytes(&profile, false);

        let verified = verify_recommendation_catalog(&catalog, &attestation, &trust_root, &profile)
            .expect("signed catalog");
        assert_eq!(verified.catalog_id, "catalog-2026-08-13");

        let mut unsigned =
            serde_json::from_slice::<serde_json::Value>(&attestation).expect("attestation value");
        unsigned["signature"] = json!(format!("ed25519:{}", "0".repeat(128)));
        assert!(verify_recommendation_catalog(
            &catalog,
            &serde_json::to_vec(&unsigned).expect("unsigned bytes"),
            &trust_root,
            &profile,
        )
        .is_err());

        let (incomplete, incomplete_attestation, incomplete_trust_root) =
            signed_catalog_bytes(&profile, true);
        assert!(verify_recommendation_catalog(
            &incomplete,
            &incomplete_attestation,
            &incomplete_trust_root,
            &profile,
        )
        .is_err());
    }

    #[test]
    fn apply_validate_and_remove_preserve_foreign_bytes() {
        let root = temporary_root();
        let profile = profile();
        let input = root.join("input.json");
        fs::write(&input, canonical_profile(&profile).expect("profile bytes")).expect("input");
        let arguments = ProfileArguments {
            profile: input.clone(),
            root: root.clone(),
            accepted_digest: Some(profile.definition_digest.clone()),
        };
        apply(arguments).expect("apply");
        validate(ProfileArguments {
            profile: input,
            root: root.clone(),
            accepted_digest: None,
        })
        .expect("validate");
        let foreign = root.join(".codex/agents/hive-complex-implementer.toml");
        fs::write(&foreign, b"foreign\n").expect("foreign update");
        assert!(remove(RemoveArguments {
            role_id: profile.role_id,
            scope: profile.scope,
            root: root.clone(),
            accepted_digest: profile.definition_digest
        })
        .is_err());
        assert_eq!(fs::read(&foreign).expect("foreign bytes"), b"foreign\n");
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn remove_uses_exact_no_follow_claim_for_every_owned_projection() {
        let root = temporary_root();
        let profile = profile();
        apply_profile(&root, &profile, "input.json");

        let result = remove(RemoveArguments {
            role_id: profile.role_id.clone(),
            scope: profile.scope,
            root: root.clone(),
            accepted_digest: profile.definition_digest,
        })
        .expect("remove");

        assert_eq!(result.code, "hive.agent-removed");
        for path in result
            .changed_paths
            .iter()
            .filter(|path| path.as_str() != LEDGER_PATH)
        {
            assert!(
                !root.join(path).exists(),
                "owned projection must be removed through the parent claim"
            );
        }
        assert!(root.join(LEDGER_PATH).is_file());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn remove_recovers_from_an_interrupted_prior_owned_file_removal() {
        let root = temporary_root();
        let profile = profile();
        apply_profile(&root, &profile, "input.json");
        let profile_path = Path::new(PROFILE_DIRECTORY).join(format!("{}.json", profile.role_id));
        let owned_bytes = fs::read(root.join(&profile_path)).expect("owned profile bytes");
        assert!(
            remove_if_owned(&root, &profile_path, &sha256_digest(&owned_bytes))
                .expect("simulate completed first removal")
        );

        let result = remove(RemoveArguments {
            role_id: profile.role_id,
            scope: profile.scope,
            root: root.clone(),
            accepted_digest: profile.definition_digest,
        })
        .expect("retry removal must converge after interruption");
        assert_eq!(result.code, "hive.agent-removed");
        assert!(root.join(LEDGER_PATH).is_file());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn apply_requires_exact_consent_digest() {
        let root = temporary_root();
        let profile = profile();
        let input = root.join("input.json");
        fs::write(&input, canonical_profile(&profile).expect("profile bytes")).expect("input");
        assert!(apply(ProfileArguments {
            profile: input,
            root: root.clone(),
            accepted_digest: Some("sha256:bad".to_owned())
        })
        .is_err());
        assert!(!root
            .join(".codex/agents/hive-complex-implementer.toml")
            .exists());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn apply_rejects_modified_reserved_judge_definition() {
        let root = temporary_root();
        let mut profile = CustomAgentProfile::parse_json(include_bytes!(
            "../../../harness/roles/hive-independent-judge.json"
        ))
        .expect("judge");
        profile.description =
            "A changed Judge definition must never replace the authority.".to_owned();
        profile.definition_digest = profile.computed_digest().expect("digest");
        let input = root.join("input.json");
        fs::write(&input, canonical_profile(&profile).expect("profile bytes")).expect("input");
        assert!(apply(ProfileArguments {
            profile: input,
            root: root.clone(),
            accepted_digest: Some(profile.definition_digest),
        })
        .is_err());
        assert!(!root
            .join(".codex/agents/hive-independent-judge.toml")
            .exists());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn route_uses_project_profile_before_user_profile_without_launching() {
        let user_root = temporary_root();
        let project_root = temporary_root();
        let mut user_profile = profile();
        user_profile.scope = AgentScope::User;
        user_profile.description = "User scope complex implementation profile.".to_owned();
        user_profile.definition_digest = user_profile.computed_digest().expect("user digest");
        let project_profile = profile();
        apply_profile(&user_root, &user_profile, "user.json");
        apply_profile(&project_root, &project_profile, "project.json");

        let result = route(RouteArguments {
            user_root: user_root.clone(),
            project_root: project_root.clone(),
            request: "Please perform a complex implementation.".to_owned(),
        })
        .expect("route");
        let data = result.data.expect("data");
        assert_eq!(data["role_id"], project_profile.role_id);
        assert_eq!(data["scope"], "project");
        assert_eq!(data["definition_digest"], project_profile.definition_digest);
        assert_eq!(data["spawned"], false);
        let excluded = route(RouteArguments {
            user_root: user_root.clone(),
            project_root: project_root.clone(),
            request: "format only complex implementation".to_owned(),
        })
        .expect("negative route");
        assert_eq!(
            excluded.data.expect("negative data")["role_id"],
            serde_json::Value::Null
        );
        fs::remove_dir_all(user_root).expect("user cleanup");
        fs::remove_dir_all(project_root).expect("project cleanup");
    }

    #[test]
    fn disabled_profile_is_excluded_from_automatic_routing() {
        let user_root = temporary_root();
        let project_root = temporary_root();
        let profile = profile();
        apply_profile(&project_root, &profile, "project.json");
        disable(DisableArguments {
            role_id: profile.role_id.clone(),
            scope: AgentScope::Project,
            root: project_root.clone(),
            accepted_digest: profile.definition_digest,
        })
        .expect("disable");
        let result = route(RouteArguments {
            user_root: user_root.clone(),
            project_root: project_root.clone(),
            request: "Please perform a complex implementation.".to_owned(),
        })
        .expect("route");
        assert_eq!(
            result.data.expect("data")["role_id"],
            serde_json::Value::Null
        );
        fs::remove_dir_all(user_root).expect("user cleanup");
        fs::remove_dir_all(project_root).expect("project cleanup");
    }

    #[test]
    fn attest_requires_exact_profile_model_effort_and_digest() {
        let root = temporary_root();
        let profile = profile();
        let profile_path = root.join("profile.json");
        fs::write(
            &profile_path,
            canonical_profile(&profile).expect("profile bytes"),
        )
        .expect("profile");
        let receipt_path = root.join("receipt.json");
        let receipt = json!({
            "schema_version": 1,
            "attestation_id": "attestation-1",
            "run_id": "run-1",
            "action_id": "action-1",
            "host": "codex",
            "role_id": profile.role_id,
            "scope": "project",
            "model": profile.host_mappings["codex"].model,
            "effort": "max",
            "definition_digest": profile.definition_digest,
            "host_capability_digest": format!("sha256:{}", "a".repeat(64)),
            "native_task_id": "task-1",
            "issued_at": "2026-08-13T00:00:00Z"
        });
        fs::write(
            &receipt_path,
            serde_json::to_vec(&receipt).expect("receipt bytes"),
        )
        .expect("receipt");
        let result = attest(AttestationArguments {
            profile: profile_path.clone(),
            host: "codex".to_owned(),
            receipt: receipt_path.clone(),
        })
        .expect("attest");
        // The profile's `roster-default` model resolves from the embedded roster defaults.
        assert_eq!(
            result.data.expect("data")["model"],
            profile.host_mappings["codex"].model
        );

        let mut fallback = receipt;
        fallback["model"] = json!("gpt-5.6-luna");
        fs::write(
            &receipt_path,
            serde_json::to_vec(&fallback).expect("fallback bytes"),
        )
        .expect("fallback");
        assert!(attest(AttestationArguments {
            profile: profile_path,
            host: "codex".to_owned(),
            receipt: receipt_path,
        })
        .is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn attest_refuses_a_missing_receipt_without_mutating_the_profile_root() {
        let root = temporary_root();
        let profile = profile();
        let profile_path = root.join("profile.json");
        fs::write(
            &profile_path,
            canonical_profile(&profile).expect("profile bytes"),
        )
        .expect("profile");

        assert!(attest(AttestationArguments {
            profile: profile_path,
            host: "codex".to_owned(),
            receipt: root.join("missing-attestation.json"),
        })
        .is_err());
        assert!(!root.join(".codex/agents").exists());
        assert!(!root.join(".claude/agents").exists());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn preflight_refuses_unverified_fresh_session_evidence() {
        let root = temporary_root();
        let profile = profile();
        let profile_path = root.join("profile.json");
        fs::write(
            &profile_path,
            canonical_profile(&profile).expect("profile bytes"),
        )
        .expect("profile");
        let capability_path = root.join("capability.json");
        let capability = json!({
            "schema_version": 1,
            "captured_at": "2026-08-13T00:00:00Z",
            "host": "codex",
            "host_version": "0.147.0",
            "activation": "default-off",
            "sources": ["test:capability"],
            "capabilities": {
                "agent_discovery": "supported", "user_scope": "supported",
                "project_scope": "supported", "model_pin": "supported",
                "effort_pin": "supported", "native_dispatch": "supported",
                "launch_ack": "supported", "result_return": "supported",
                "cancel": "supported", "lookup": "supported", "idempotency": "supported",
                "runtime_attestation": "supported", "fresh_session": "supported"
            },
            "limitations": []
        });
        fs::write(
            &capability_path,
            serde_json::to_vec(&capability).expect("capability bytes"),
        )
        .expect("capability");
        assert!(preflight(PreflightArguments {
            profile: profile_path.clone(),
            host: "codex".to_owned(),
            capabilities: capability_path.clone(),
        })
        .is_ok());

        let mut unverified = capability;
        unverified["capabilities"]["fresh_session"] = json!("unverified");
        fs::write(
            &capability_path,
            serde_json::to_vec(&unverified).expect("capability bytes"),
        )
        .expect("capability");
        let refused = preflight(PreflightArguments {
            profile: profile_path,
            host: "codex".to_owned(),
            capabilities: capability_path,
        })
        .err()
        .expect("unverified capability must remain disabled");
        let super::AgentCliError::Capability { data, .. } = refused else {
            panic!("missing unsupported capability diagnostic");
        };
        assert_eq!(data["activation"], "default-off");
        assert_eq!(data["runtime_support"]["active_turn_control"], "unverified");
        assert_eq!(data["runtime_support"]["active_connection_verified"], false);
        assert_eq!(data["spawned"], false);
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn recommendation_acceptance_creates_a_profile_with_exact_decision_consent() {
        let root = temporary_root();
        let request = recommended_request("review accessibility contrast", AgentScope::Project)
            .expect("recommendation");
        let decision_digest = creation_digest(&request).expect("decision digest");
        let request_path = root.join("creation.json");
        fs::write(
            &request_path,
            serde_json::to_vec(&request).expect("request bytes"),
        )
        .expect("request");
        let result = create(CreateArguments {
            request: request_path.clone(),
            root: root.clone(),
            accepted_digest: decision_digest.clone(),
            prior_decision: None,
        })
        .expect("create");
        assert_eq!(result.action, "CreateAgent");
        assert!(result.data.expect("data")["definition_digest"]
            .as_str()
            .is_some());
        assert!(root
            .join(".hive/config/custom-subagents/hive-custom-agent.json")
            .is_file());
        assert!(create(CreateArguments {
            request: request_path,
            root: root.clone(),
            accepted_digest: "sha256:bad".to_owned(),
            prior_decision: None,
        })
        .is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn manual_and_revised_creation_require_the_exact_prior_decision() {
        let root = temporary_root();
        let prior = recommended_request("review accessibility contrast", AgentScope::Project)
            .expect("recommendation");
        let prior_digest = creation_digest(&prior).expect("prior digest");
        let prior_path = root.join("prior.json");
        fs::write(
            &prior_path,
            serde_json::to_vec(&prior).expect("prior bytes"),
        )
        .expect("prior request");

        let revised_recommendation = revised_recommendation_request(
            "review a revised accessibility contrast",
            AgentScope::Project,
            Some(&prior_path),
        )
        .expect("revised recommendation");
        assert!(matches!(
            revised_recommendation.decision,
            CreationDecision::Revise
        ));
        assert_eq!(
            revised_recommendation.prior_decision_digest.as_deref(),
            Some(prior_digest.as_str())
        );

        let mut manual = prior.clone();
        manual.decision = CreationDecision::Manual;
        manual.prior_decision_digest = Some(prior_digest);
        manual.display_name = "Manual custom agent".to_owned();
        let manual_path = root.join("manual.json");
        fs::write(
            &manual_path,
            serde_json::to_vec(&manual).expect("manual bytes"),
        )
        .expect("manual request");
        let manual_digest = creation_digest(&manual).expect("manual digest");
        assert!(create(CreateArguments {
            request: manual_path.clone(),
            root: root.clone(),
            accepted_digest: manual_digest,
            prior_decision: Some(prior_path.clone()),
        })
        .is_ok());

        assert!(create(CreateArguments {
            request: manual_path,
            root: root.clone(),
            accepted_digest: creation_digest(&manual).expect("manual digest"),
            prior_decision: None,
        })
        .is_err());

        let mut revised = manual;
        revised.decision = CreationDecision::Revise;
        revised.prior_decision_digest = Some("sha256:bad".to_owned());
        let revised_path = root.join("revised.json");
        fs::write(
            &revised_path,
            serde_json::to_vec(&revised).expect("revised bytes"),
        )
        .expect("revised request");
        assert!(create(CreateArguments {
            request: revised_path,
            root: root.clone(),
            accepted_digest: creation_digest(&revised).expect("revised digest"),
            prior_decision: Some(prior_path),
        })
        .is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn creation_request_schema_rejects_incomplete_manual_definition() {
        let root = temporary_root();
        let request = recommended_request("review accessibility contrast", AgentScope::Project)
            .expect("recommendation");
        let mut invalid = serde_json::to_value(request).expect("request value");
        invalid["host_mappings"]
            .as_object_mut()
            .expect("mappings")
            .remove("claude");
        let request_path = root.join("invalid-creation.json");
        fs::write(
            &request_path,
            serde_json::to_vec(&invalid).expect("request bytes"),
        )
        .expect("request");
        assert!(parse_creation_request(&request_path).is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn creation_request_cannot_override_reserved_judge() {
        let root = temporary_root();
        let mut request = recommended_request("independent terminal review", AgentScope::User)
            .expect("recommendation");
        request.role_id = "hive-independent-judge".to_owned();
        let digest = creation_digest(&request).expect("digest");
        let request_path = root.join("judge.json");
        fs::write(
            &request_path,
            serde_json::to_vec(&request).expect("request bytes"),
        )
        .expect("request");
        assert!(create(CreateArguments {
            request: request_path,
            root: root.clone(),
            accepted_digest: digest,
            prior_decision: None,
        })
        .is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn apply_rejects_symlinked_projection_ancestor() {
        use std::os::unix::fs::symlink;

        let root = temporary_root();
        let outside = temporary_root();
        fs::create_dir_all(root.join(".codex")).expect("codex parent");
        symlink(&outside, root.join(".codex/agents")).expect("symlink");
        let profile = profile();
        let input = root.join("input.json");
        fs::write(&input, canonical_profile(&profile).expect("profile bytes")).expect("input");
        assert!(apply(ProfileArguments {
            profile: input,
            root: root.clone(),
            accepted_digest: Some(profile.definition_digest),
        })
        .is_err());
        assert!(!outside.join("hive-complex-implementer.toml").exists());
        fs::remove_dir_all(root).expect("cleanup");
        fs::remove_dir_all(outside).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn remove_refuses_a_symlinked_owned_projection() {
        use std::os::unix::fs::symlink;

        let root = temporary_root();
        let outside = temporary_root();
        let profile = profile();
        apply_profile(&root, &profile, "input.json");
        let projection = root.join(".codex/agents/hive-complex-implementer.toml");
        fs::remove_file(&projection).expect("remove owned projection");
        let outside_projection = outside.join("foreign.toml");
        fs::write(&outside_projection, b"foreign\n").expect("foreign bytes");
        symlink(&outside_projection, &projection).expect("symlinked projection");

        assert!(remove(RemoveArguments {
            role_id: profile.role_id,
            scope: profile.scope,
            root: root.clone(),
            accepted_digest: profile.definition_digest,
        })
        .is_err());
        assert_eq!(
            fs::read(&outside_projection).expect("foreign bytes"),
            b"foreign\n"
        );
        fs::remove_dir_all(root).expect("cleanup");
        fs::remove_dir_all(outside).expect("cleanup");
    }
}
