//! Pure, provider-neutral compilation for portable Skill projections.
//!
//! This crate deliberately has no filesystem, process, network, model, or host
//! runtime adapter. Callers supply normalized routing facts and any optional
//! Skill source bytes they have already read from an approved local source.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};

use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};

pub mod hook_config;
pub mod upstream_resources;

const CATALOG_YAML: &str = include_str!("../../../harness/skills/catalog.yml");
const PROJECT_SUITES_YAML: &str = include_str!("../../../harness/project-setup/skill-suites.yml");
const RETIRED_SKILL_NAMES_YAML: &str = include_str!("../../../harness/skills/retired-names.yml");
const HISTORICAL_BUILTINS_YAML: &str =
    include_str!("../../../harness/skills/historical-builtins.yml");
const SETUP_HIVE: &[u8] = include_bytes!("../../../harness/skills/user-setup/SKILL.md");
const SETUP_HARNESS: &[u8] = include_bytes!("../../../harness/skills/project-setup/SKILL.md");
const SIMPLE_QUESTION: &[u8] = include_bytes!("../../../harness/skills/quick-answer/SKILL.md");
const PROMPT_REFINE: &[u8] = include_bytes!("../../../harness/skills/prompt-refine/SKILL.md");
const KNOWLEDGE_CAPTURE: &[u8] =
    include_bytes!("../../../harness/skills/knowledge-capture/SKILL.md");
const KNOWLEDGE_QUERY: &[u8] = include_bytes!("../../../harness/skills/knowledge-recall/SKILL.md");
const KNOWLEDGE_MANAGE: &[u8] = include_bytes!("../../../harness/skills/knowledge-manage/SKILL.md");
const USAGE_MONITOR: &[u8] = include_bytes!("../../../harness/skills/usage-monitor/SKILL.md");
const ADVISOR: &[u8] = include_bytes!("../../../harness/skills/advisor/SKILL.md");
const UPDATE_HARNESS: &[u8] = include_bytes!("../../../harness/skills/product-update/SKILL.md");
const MIGRATE_HARNESS: &[u8] =
    include_bytes!("../../../harness/skills/project-transition/SKILL.md");
const PROJECT_UPGRADE: &[u8] = include_bytes!("../../../harness/skills/project-refresh/SKILL.md");
const AUTONOMOUS_WORKFLOW: &[u8] =
    include_bytes!("../../../harness/skills/autonomous-workflow/SKILL.md");
const ORCHESTRATOR: &[u8] = include_bytes!("../../../harness/skills/orchestrator/SKILL.md");
const ORCHESTRATOR_CLOUD: &[u8] =
    include_bytes!("../../../harness/skills/orchestrator-cloud/SKILL.md");
const OVERCLOCK: &[u8] = include_bytes!("../../../harness/skills/overclock/SKILL.md");
const WRAP_UP: &[u8] = include_bytes!("../../../harness/skills/wrap-up/SKILL.md");
const CUSTOM_SUBAGENT_CREATE: &[u8] =
    include_bytes!("../../../harness/skills/custom-subagent-create/SKILL.md");
const AI_SLOP_CLEANER: &[u8] = include_bytes!("../../../harness/skills/ai-slop-cleaner/SKILL.md");
const DESIGN_CURATE: &[u8] = include_bytes!("../../../harness/skills/design-curate/SKILL.md");
const BEST_PRACTICE_RESEARCH: &[u8] =
    include_bytes!("../../../harness/skills/research-best-practices/SKILL.md");
const SHIP: &[u8] = include_bytes!("../../../harness/skills/ship/SKILL.md");
const AMEND_DIRECTIVE: &[u8] = include_bytes!("../../../harness/skills/amend-directive/SKILL.md");
const HUMANIZE_KOR: &[u8] = include_bytes!("../../../harness/skills/humanize-kor/SKILL.md");

/// A stable validation or compilation failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectionError {
    code: &'static str,
    message: String,
}

impl ProjectionError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// Stable, machine-readable Hive error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.code
    }

    /// Human-readable detail suitable for a CLI diagnostic.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for ProjectionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl Error for ProjectionError {}

/// Supported subscription-authenticated agent hosts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Host {
    Codex,
    Claude,
    Antigravity,
}

/// Language for Hive-owned Skill labels and concise descriptions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DescriptorLanguage {
    En,
    Ko,
}

/// Maps a public or retired built-in Skill name to its current public name.
///
/// Retired names are accepted only as migration input. Every new projection
/// and active-Skill record uses the returned public name.
///
/// # Errors
///
/// Returns an error when the embedded Skill catalog or retired-name ledger is invalid.
pub fn canonical_builtin_skill_name(name: &str) -> Result<Option<String>, ProjectionError> {
    let catalog = embedded_catalog()?;
    if catalog.skills.iter().any(|skill| skill.name == name) {
        return Ok(Some(name.to_owned()));
    }
    Ok(retired_builtin_skill_names()?.get(name).cloned())
}

impl Host {
    /// Project-local discovery root for this host.
    #[must_use]
    pub const fn skill_root(self) -> &'static str {
        match self {
            Self::Codex | Self::Antigravity => ".agents/skills",
            Self::Claude => ".claude/skills",
        }
    }
}

/// Skill side-effect declaration from the canonical catalog.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SideEffectClass {
    None,
    ReadOnly,
    ProjectWrite,
    ExternalWrite,
    Orchestration,
}

/// Provider-neutral capability declared by a Skill.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    ExternalApp,
    FilesystemRead,
    FilesystemWrite,
    MemoryRead,
    MemoryWrite,
    Network,
    RunState,
    Shell,
    Subagents,
}

/// Whether a catalog entry has shipped executable instructions.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Availability {
    Implemented,
    CatalogOnly,
}

/// One canonical portable Skill catalog entry.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillCatalogEntry {
    pub name: String,
    pub description: String,
    pub provided_by: String,
    pub superseded_by_external: Vec<String>,
    pub invocation_intents: Vec<String>,
    pub side_effect_class: SideEffectClass,
    pub capabilities: Vec<Capability>,
    pub availability: Availability,
}

/// The embedded canonical Skill catalog.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillCatalog {
    pub schema_version: u32,
    pub skills: Vec<SkillCatalogEntry>,
}

/// One declared many-to-one Skill selection migration.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SkillSelectionMerge {
    /// Distinct historical Skill ids that converge.
    pub sources: Vec<String>,
    /// Current public Skill id selected once after migration.
    pub target: String,
}

/// Canonical project Skill selection derived from an authenticated historical release.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct HistoricalSkillSelectionMigration {
    /// Sorted unique current public Skill ids.
    pub selected: Vec<String>,
    /// Declared many-to-one transitions applied during normalization.
    pub merges: Vec<SkillSelectionMerge>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetiredSkillNameLedger {
    schema_version: u32,
    retired_names: BTreeMap<String, String>,
    lifecycle: Vec<SkillLifecycleEvent>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillLifecycleEvent {
    retired_name: String,
    introduced_in: String,
    renamed_in: String,
    deprecated_in: String,
    removed_in: String,
    replacement: String,
    transition_kind: String,
}

/// Canonicalize a raw project Skill selection from one authenticated historical release.
///
/// Raw duplicate ids, ids absent from the source release, and undeclared canonical collisions
/// remain invalid. Distinct source ids may converge only when every retired member has a
/// lifecycle event and the ledger declares at least one `merge` into the same current id.
///
/// # Errors
///
/// Returns an error when the source release is unsupported or the selection cannot be migrated
/// without weakening current-input validation.
pub fn migrate_historical_project_skill_selection(
    source_version: &str,
    selected_names: &[String],
) -> Result<HistoricalSkillSelectionMigration, ProjectionError> {
    let source_names = historical_builtin_skills(source_version)?
        .into_iter()
        .map(|skill| skill.name)
        .collect::<BTreeSet<_>>();
    let raw = selected_names.iter().cloned().collect::<BTreeSet<_>>();
    if raw.len() != selected_names.len() {
        return Err(ProjectionError::new(
            "hive.skill-selection-invalid",
            "selected historical project Skills must be unique",
        ));
    }
    if let Some(unknown) = raw.iter().find(|name| !source_names.contains(*name)) {
        return Err(ProjectionError::new(
            "hive.skill-selection-invalid",
            format!(
                "selected project Skill is absent from source release {source_version}: {unknown}"
            ),
        ));
    }

    let ledger: RetiredSkillNameLedger =
        serde_yaml::from_str(RETIRED_SKILL_NAMES_YAML).map_err(|error| {
            ProjectionError::new(
                "hive.skill-name-ledger-invalid",
                format!("retired Skill name ledger is not valid YAML: {error}"),
            )
        })?;
    retired_builtin_skill_names()?;
    let mut grouped = BTreeMap::<String, Vec<String>>::new();
    for name in raw {
        let canonical = ledger
            .retired_names
            .get(&name)
            .cloned()
            .unwrap_or_else(|| name.clone());
        grouped.entry(canonical).or_default().push(name);
    }

    let mut merges = Vec::new();
    for (target, sources) in &mut grouped {
        sources.sort();
        if sources.len() < 2 {
            continue;
        }
        let declared = sources.iter().all(|source| {
            source == target
                || ledger
                    .lifecycle
                    .iter()
                    .any(|event| event.retired_name == *source && event.replacement == *target)
        });
        // A renamed predecessor may reach a merge target through a later merged name, for
        // example `knowledge-import` -> `knowledge-scan` -> `knowledge-capture`. The flattened
        // ledger keeps only the final target, so the target's own declared merge proves it.
        let has_merge = ledger
            .lifecycle
            .iter()
            .any(|event| event.replacement == *target && event.transition_kind == "merge");
        if !declared || !has_merge {
            return Err(ProjectionError::new(
                "hive.skill-selection-invalid",
                format!(
                    "historical project Skills converge without a declared merge into {target}"
                ),
            ));
        }
        merges.push(SkillSelectionMerge {
            sources: sources.clone(),
            target: target.clone(),
        });
    }
    Ok(HistoricalSkillSelectionMigration {
        selected: grouped.into_keys().collect(),
        merges,
    })
}

/// Returns the canonical retired-ID ledger used by selection migration and
/// ownership-aware projection cleanup.
///
/// Every entry is flattened to the current public ID. When a public Skill is
/// renamed again, its former public ID and every earlier retired ID remain in
/// this ledger with the new current ID, so resolution stays transitive.
///
/// # Errors
///
/// Returns an error when the ledger or catalog is invalid, names collide, or a mapping target
/// is not a current built-in Skill.
pub fn retired_builtin_skill_names() -> Result<BTreeMap<String, String>, ProjectionError> {
    let ledger: RetiredSkillNameLedger =
        serde_yaml::from_str(RETIRED_SKILL_NAMES_YAML).map_err(|error| {
            ProjectionError::new(
                "hive.skill-name-ledger-invalid",
                format!("retired Skill name ledger is not valid YAML: {error}"),
            )
        })?;
    if ledger.schema_version != 1 {
        return Err(ProjectionError::new(
            "hive.skill-name-ledger-invalid",
            "retired Skill name ledger schema_version must be 1",
        ));
    }
    let catalog: SkillCatalog = serde_yaml::from_str(CATALOG_YAML).map_err(|error| {
        ProjectionError::new(
            "hive.skill-catalog-invalid",
            format!("embedded catalog is not valid YAML: {error}"),
        )
    })?;
    let current = catalog
        .skills
        .iter()
        .map(|skill| skill.name.as_str())
        .collect::<BTreeSet<_>>();
    for (retired, current_name) in &ledger.retired_names {
        validate_skill_name(retired)?;
        validate_skill_name(current_name)?;
        if current.contains(retired.as_str()) || !current.contains(current_name.as_str()) {
            return Err(ProjectionError::new(
                "hive.skill-name-ledger-invalid",
                format!("retired Skill mapping is not a retired-to-current mapping: {retired}"),
            ));
        }
    }
    let mut lifecycle_names = BTreeSet::new();
    for event in &ledger.lifecycle {
        validate_skill_name(&event.retired_name)?;
        validate_skill_name(&event.replacement)?;
        if !lifecycle_names.insert(event.retired_name.as_str())
            || ledger.retired_names.get(&event.retired_name) != Some(&event.replacement)
            || !current.contains(event.replacement.as_str())
            || !matches!(event.transition_kind.as_str(), "rename" | "merge")
            || [
                &event.introduced_in,
                &event.renamed_in,
                &event.deprecated_in,
                &event.removed_in,
            ]
            .iter()
            .any(|version| !valid_skill_version(version))
        {
            return Err(ProjectionError::new(
                "hive.skill-name-ledger-invalid",
                format!("retired Skill lifecycle is invalid: {}", event.retired_name),
            ));
        }
    }
    let required_lifecycle = BTreeSet::from([
        "ralph-loop",
        "iterative-execution",
        "package-review",
        "knowledge-import",
        "knowledge-maintain",
        "knowledge-promote",
        "knowledge-transfer",
        "knowledge-scan",
        "run-checkpoint",
        "run-handoff",
        "run-resume",
        "adversarial-judge",
        "judge-evidence",
        "verified-workflow",
        "code-polish",
        "judge",
        "team-execution",
        "multi-goal",
        "run",
        "usage-guard",
    ]);
    if lifecycle_names != required_lifecycle {
        return Err(ProjectionError::new(
            "hive.skill-name-ledger-invalid",
            "retired Skill lifecycle does not cover every 0.10.0, 0.16.0 and 0.17.0 transition",
        ));
    }
    Ok(ledger.retired_names)
}

fn valid_skill_version(value: &str) -> bool {
    let parts = value.split('.').collect::<Vec<_>>();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (*part == "0" || !part.starts_with('0'))
        })
}

/// Parses and semantically validates the catalog embedded at build time.
///
/// # Errors
///
/// Returns an error when the embedded catalog or Skill/body availability
/// relationship violates the shipped contract.
pub fn embedded_catalog() -> Result<SkillCatalog, ProjectionError> {
    let catalog: SkillCatalog = serde_yaml::from_str(CATALOG_YAML).map_err(|error| {
        ProjectionError::new(
            "hive.skill-catalog-invalid",
            format!("embedded catalog is not valid YAML: {error}"),
        )
    })?;
    if catalog.schema_version != 1 {
        return Err(ProjectionError::new(
            "hive.skill-catalog-invalid",
            "embedded catalog schema_version must be 1",
        ));
    }

    let mut names = BTreeSet::new();
    for skill in &catalog.skills {
        validate_skill_name(&skill.name)?;
        if skill.provided_by != "hive" {
            return Err(ProjectionError::new(
                "hive.skill-catalog-invalid",
                format!("built-in Skill {} is not provided by Hive", skill.name),
            ));
        }
        if !names.insert(skill.name.as_str()) {
            return Err(ProjectionError::new(
                "hive.skill-catalog-invalid",
                format!("duplicate Skill catalog entry {}", skill.name),
            ));
        }
        validate_sorted_unique(&skill.capabilities, "catalog capabilities")?;
        validate_sorted_unique(
            &skill.superseded_by_external,
            "catalog external supersession",
        )?;
        validate_sorted_unique(&skill.invocation_intents, "catalog invocation intents")?;
    }
    // Validate the ledger whenever the catalog is loaded so every call site
    // fails closed when a future rename is incomplete or ambiguous.
    let retired_names = retired_builtin_skill_names()?;
    if retired_names
        .values()
        .any(|name| !names.contains(name.as_str()))
    {
        return Err(ProjectionError::new(
            "hive.skill-name-ledger-invalid",
            "retired Skill name ledger targets a missing catalog Skill",
        ));
    }

    for (name, _) in embedded_skill_sources() {
        let entry = catalog
            .skills
            .iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| {
                ProjectionError::new(
                    "hive.skill-catalog-invalid",
                    format!("embedded Skill {name} is absent from the catalog"),
                )
            })?;
        if entry.availability != Availability::Implemented {
            return Err(ProjectionError::new(
                "hive.skill-catalog-invalid",
                format!("embedded Skill {name} is not marked implemented"),
            ));
        }
    }
    for entry in &catalog.skills {
        let source_exists = embedded_skill_source(&entry.name).is_some();
        if (entry.availability == Availability::Implemented) != source_exists {
            return Err(ProjectionError::new(
                "hive.skill-catalog-invalid",
                format!(
                    "Skill {} availability does not match its embedded body",
                    entry.name
                ),
            ));
        }
    }

    Ok(catalog)
}

/// Consent payload bound to one optional Skill.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OptionalSkillConsent {
    pub consent_version: u32,
    pub name: String,
    pub source: String,
    pub revision: String,
    pub content_digest: String,
    pub requested_capabilities: Vec<Capability>,
    pub approved_capabilities: Vec<Capability>,
    pub approved_at: String,
    pub consent_digest: String,
}

#[derive(Serialize)]
struct ConsentPayload<'a> {
    consent_version: u32,
    name: &'a str,
    source: &'a str,
    revision: &'a str,
    content_digest: &'a str,
    requested_capabilities: &'a [Capability],
    approved_capabilities: &'a [Capability],
    approved_at: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillFrontmatter {
    name: String,
    description: String,
}

/// Exact optional source proof supplied by the filesystem-owning caller.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OptionalSkillSource {
    pub consent: OptionalSkillConsent,
    /// Exact logical source locator that the caller used to obtain `skill_md`.
    pub source_locator: String,
    pub skill_md: Vec<u8>,
}

/// Compiled portable Skill tree and its logical active config.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projection {
    pub files: BTreeMap<String, Vec<u8>>,
    pub active_skills: ActiveSkills,
}

/// Logical `.hive/config/active-skills.yml` document.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveSkills {
    pub schema_version: u32,
    pub skills: Vec<ActiveSkill>,
}

/// One active projected Skill.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveSkill {
    pub name: String,
    pub source_type: SkillSourceType,
    pub content_digest: String,
    pub side_effect_class: SideEffectClass,
    pub capabilities: Vec<Capability>,
    pub consent_digest: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoricalBuiltInCatalog {
    schema_version: u32,
    releases: Vec<HistoricalBuiltInRelease>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoricalBuiltInRelease {
    version: String,
    skills: Vec<HistoricalBuiltInSkill>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoricalBuiltInSkill {
    name: String,
    content_digest: String,
    side_effect_class: SideEffectClass,
    capabilities: Vec<Capability>,
}

/// Origin of active Skill bytes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkillSourceType {
    BuiltIn,
    ApprovedOptional,
}

/// Returns the exact built-in Skill metadata shipped by a supported historical
/// Hive release.
///
/// This registry lets an updater authenticate an older projection from known
/// release bytes without trusting the consumer-writable active-Skill ledger.
/// The registry intentionally contains digests and public metadata only.
///
/// # Errors
///
/// Returns an error when the embedded registry is malformed or `version` is
/// not one of the supported historical releases.
pub fn historical_builtin_skills(version: &str) -> Result<Vec<ActiveSkill>, ProjectionError> {
    const SUPPORTED: [&str; 33] = [
        "0.1.0", "0.2.0", "0.3.0", "0.4.0", "0.5.0", "0.6.0", "0.7.0", "0.8.0", "0.9.0", "0.9.1",
        "0.9.2", "0.9.3", "0.9.4", "0.9.5", "0.10.0", "0.10.1", "0.10.2", "0.10.3", "0.11.0",
        "0.11.1", "0.12.0", "0.13.0", "0.13.1", "0.13.2", "0.14.0", "0.14.1", "0.14.2", "0.15.0",
        "0.15.1", "0.15.2", "0.15.3", "0.16.0", "0.16.1",
    ];
    let catalog: HistoricalBuiltInCatalog = serde_yaml::from_str(HISTORICAL_BUILTINS_YAML)
        .map_err(|error| {
            ProjectionError::new(
                "hive.skill-history-invalid",
                format!("embedded historical built-in registry is not valid YAML: {error}"),
            )
        })?;
    if catalog.schema_version != 1
        || catalog.releases.len() != SUPPORTED.len()
        || catalog
            .releases
            .iter()
            .zip(SUPPORTED)
            .any(|(release, expected)| release.version != expected)
    {
        return Err(ProjectionError::new(
            "hive.skill-history-invalid",
            "historical built-in registry release coverage is not exact",
        ));
    }

    let release = catalog
        .releases
        .into_iter()
        .find(|release| release.version == version)
        .ok_or_else(|| {
            ProjectionError::new(
                "hive.skill-history-unsupported",
                format!("unsupported historical Skill projection release: {version}"),
            )
        })?;
    let mut names = BTreeSet::new();
    let mut skills = Vec::with_capacity(release.skills.len());
    for skill in release.skills {
        validate_skill_name(&skill.name)?;
        validate_history_digest(&skill.content_digest)?;
        validate_sorted_unique(&skill.capabilities, "historical built-in capabilities")?;
        if !names.insert(skill.name.clone()) {
            return Err(ProjectionError::new(
                "hive.skill-history-invalid",
                format!(
                    "duplicate historical built-in Skill {} in release {version}",
                    skill.name
                ),
            ));
        }
        skills.push(ActiveSkill {
            name: skill.name,
            source_type: SkillSourceType::BuiltIn,
            content_digest: skill.content_digest,
            side_effect_class: skill.side_effect_class,
            capabilities: skill.capabilities,
            consent_digest: None,
        });
    }
    skills.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(skills)
}

/// Compiles all implemented built-ins plus verified optional source proofs.
///
/// Catalog-only future Skills remain absent. The returned map is logical only:
/// this crate never reads or writes a consumer project.
///
/// # Errors
///
/// Returns an error if the embedded catalog is invalid, an optional Skill lacks
/// exact source/consent/capability proof, or projected names collide.
#[derive(Deserialize)]
struct ProjectDefaultCatalog {
    project_skill_groups: Vec<ProjectSkillGroup>,
}

#[derive(Deserialize)]
struct ProjectSkillGroup {
    skills: Vec<String>,
}

/// Return every Skill a project uses unless its answers exclude some: all purpose groups.
///
/// # Errors
/// Returns an error when the embedded groups miss, repeat or invent a project Skill.
pub fn project_default_skills() -> Result<Vec<String>, ProjectionError> {
    let groups: ProjectDefaultCatalog = serde_yaml::from_str(PROJECT_SUITES_YAML)
        .map_err(|error| ProjectionError::new("hive.skill-catalog-invalid", error.to_string()))?;
    let mut selected = groups
        .project_skill_groups
        .into_iter()
        .flat_map(|group| group.skills)
        .collect::<Vec<_>>();
    selected.sort();
    let mut available = embedded_catalog()?
        .skills
        .into_iter()
        .filter(|entry| entry.availability == Availability::Implemented)
        .map(|entry| entry.name)
        .filter(|name| name != "user-setup")
        .collect::<Vec<_>>();
    available.sort();
    if selected != available {
        return Err(ProjectionError::new(
            "hive.skill-catalog-invalid",
            "every project Skill must belong to exactly one purpose group",
        ));
    }
    Ok(selected)
}

/// One individually chosen Skill list carried to this release's names.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct IndividualSkillMapping {
    /// The chosen list in its own order, each name current and listed once.
    pub selected: Vec<String>,
    /// `(old, new)` for every name the rename table moved.
    pub renamed: Vec<(String, String)>,
    /// `(name, reason)` for every name this release no longer offers.
    pub dropped: Vec<(String, String)>,
}

/// Carry an individually chosen Skill list through the rename table, never adding a Skill.
///
/// A current name stays; a retired name becomes its replacement (listed once when several
/// retired names share one); a name with neither is dropped with the reason. The choice itself
/// stays the user's: nothing is switched to a recommended suite.
///
/// # Errors
/// Returns an error when the embedded catalog or rename table is invalid.
pub fn map_individual_skill_selection(
    names: &[String],
) -> Result<IndividualSkillMapping, ProjectionError> {
    let catalog = embedded_catalog()?;
    let retired = retired_builtin_skill_names()?;
    let offered = |name: &str| {
        catalog
            .skills
            .iter()
            .any(|entry| entry.name == name && entry.availability == Availability::Implemented)
    };
    let mut mapping = IndividualSkillMapping::default();
    for name in names {
        let current = if offered(name) {
            name.clone()
        } else if let Some(replacement) = retired.get(name) {
            mapping.renamed.push((name.clone(), replacement.clone()));
            replacement.clone()
        } else {
            let reason = if catalog.skills.iter().any(|entry| entry.name == *name) {
                "not available in this release"
            } else {
                "removed, with no replacement in the rename table"
            };
            mapping.dropped.push((name.clone(), reason.to_owned()));
            continue;
        };
        if !mapping.selected.contains(&current) {
            mapping.selected.push(current);
        }
    }
    Ok(mapping)
}

/// Replaces every retired Skill name with its current owner and keeps the first occurrence.
///
/// A list without a retired name is returned unchanged, so an invalid duplicate stays visible to
/// the selection check.
///
/// # Errors
/// Returns an error when the embedded retired-name ledger is invalid.
pub fn carry_retired_skill_names(names: &[String]) -> Result<Vec<String>, ProjectionError> {
    let retired = retired_builtin_skill_names()?;
    if !names.iter().any(|name| retired.contains_key(name)) {
        return Ok(names.to_vec());
    }
    let mut carried = Vec::<String>::new();
    for name in names {
        let current = retired.get(name).unwrap_or(name);
        if !carried.contains(current) {
            carried.push(current.clone());
        }
    }
    Ok(carried)
}

/// Compile every default project Skill to the selected host.
///
/// # Errors
/// Returns an error for invalid embedded resources or optional source proofs.
pub fn compile_projection(
    host: Host,
    optional_sources: &[OptionalSkillSource],
) -> Result<Projection, ProjectionError> {
    let catalog = embedded_catalog()?;
    let selected = project_default_skills()?.into_iter().collect();
    compile_selected(
        host,
        optional_sources,
        &catalog,
        &selected,
        false,
        DescriptorLanguage::En,
    )
}

/// Compiles an exact selected user-scope built-in set plus verified optional
/// source proofs.
///
/// `user-setup` is intentionally user-scope only and remains absent from
/// project projections compiled by [`compile_projection`].
///
/// # Errors
///
/// Returns an error when a selected name is unknown, unavailable, duplicated,
/// or the optional source proof is invalid.
pub fn compile_user_projection(
    host: Host,
    selected_names: &[String],
    optional_sources: &[OptionalSkillSource],
) -> Result<Projection, ProjectionError> {
    compile_user_projection_localized(
        host,
        selected_names,
        optional_sources,
        DescriptorLanguage::En,
    )
}

/// Compiles a user projection whose Hive-owned labels and descriptions match
/// the selected interface language.
///
/// # Errors
///
/// Returns an error when selection, dependency closure, optional-source proof, or localized
/// metadata validation fails.
pub fn compile_user_projection_localized(
    host: Host,
    selected_names: &[String],
    optional_sources: &[OptionalSkillSource],
    language: DescriptorLanguage,
) -> Result<Projection, ProjectionError> {
    compile_named_projection(host, selected_names, optional_sources, true, language)
}

/// Compiles an exact selected project-scope built-in set plus verified
/// optional source proofs.
///
/// The user-only `user-setup` Skill is rejected. Callers must resolve and
/// preview dependency closure before invoking this deterministic projection.
///
/// # Errors
///
/// Returns an error when a selected name is unknown, unavailable, duplicated,
/// user-only, or the optional source proof is invalid.
pub fn compile_project_projection(
    host: Host,
    selected_names: &[String],
    optional_sources: &[OptionalSkillSource],
) -> Result<Projection, ProjectionError> {
    compile_named_projection(
        host,
        selected_names,
        optional_sources,
        false,
        DescriptorLanguage::En,
    )
}

/// Canonicalize a caller selection while keeping its names unique.
///
/// Distinct former names may converge only on a current Skill that the lifecycle ledger
/// declares as a merge target, such as `run-checkpoint` and `run-resume` into `run`. A current
/// name listed together with its own former name, or two names that only share a rename,
/// remain duplicates.
fn canonical_unique_selection(
    selected_names: &[String],
) -> Result<BTreeSet<String>, ProjectionError> {
    let duplicate = || {
        ProjectionError::new(
            "hive.skill-selection-invalid",
            "selected user Skills must be unique",
        )
    };
    let mut groups = BTreeMap::<String, Vec<&String>>::new();
    for name in selected_names {
        let canonical = canonical_builtin_skill_name(name)?.unwrap_or_else(|| name.clone());
        groups.entry(canonical).or_default().push(name);
    }
    if groups.values().all(|names| names.len() == 1) {
        return Ok(groups.into_keys().collect());
    }
    let ledger: RetiredSkillNameLedger =
        serde_yaml::from_str(RETIRED_SKILL_NAMES_YAML).map_err(|error| {
            ProjectionError::new(
                "hive.skill-name-ledger-invalid",
                format!("retired Skill name ledger is not valid YAML: {error}"),
            )
        })?;
    for (target, names) in &groups {
        if names.len() < 2 {
            continue;
        }
        let distinct = names.iter().collect::<BTreeSet<_>>().len() == names.len();
        let all_former = names.iter().all(|name| *name != target);
        let merge_target = ledger
            .lifecycle
            .iter()
            .any(|event| event.replacement == *target && event.transition_kind == "merge");
        if !distinct || !all_former || !merge_target {
            return Err(duplicate());
        }
    }
    Ok(groups.into_keys().collect())
}

fn compile_named_projection(
    host: Host,
    selected_names: &[String],
    optional_sources: &[OptionalSkillSource],
    allow_user_only: bool,
    language: DescriptorLanguage,
) -> Result<Projection, ProjectionError> {
    let catalog = embedded_catalog()?;
    let selected = canonical_unique_selection(selected_names)?;
    for name in &selected {
        let entry = catalog
            .skills
            .iter()
            .find(|entry| entry.name == *name)
            .ok_or_else(|| {
                ProjectionError::new(
                    "hive.skill-selection-invalid",
                    format!("selected user Skill is unknown: {name}"),
                )
            })?;
        if entry.availability != Availability::Implemented {
            return Err(ProjectionError::new(
                "hive.skill-selection-invalid",
                format!("selected user Skill is unavailable: {name}"),
            ));
        }
        if !allow_user_only && name == "user-setup" {
            return Err(ProjectionError::new(
                "hive.skill-selection-invalid",
                "user-setup is user-scope only",
            ));
        }
    }
    compile_selected(
        host,
        optional_sources,
        &catalog,
        &selected,
        allow_user_only,
        language,
    )
}

fn compile_selected(
    host: Host,
    optional_sources: &[OptionalSkillSource],
    catalog: &SkillCatalog,
    selected: &BTreeSet<String>,
    preserve_implicit_metadata: bool,
    language: DescriptorLanguage,
) -> Result<Projection, ProjectionError> {
    let mut files = BTreeMap::new();
    let mut active = Vec::new();
    let mut names = BTreeSet::new();
    let retired_names = retired_builtin_skill_names()?;

    for entry in catalog
        .skills
        .iter()
        .filter(|entry| selected.contains(&entry.name))
    {
        let source = embedded_skill_source(&entry.name).ok_or_else(|| {
            ProjectionError::new(
                "hive.skill-catalog-invalid",
                format!("implemented Skill {} has no embedded bytes", entry.name),
            )
        })?;
        names.insert(entry.name.clone());
        let source = localized_skill_source(&entry.name, source, language)?;
        files.insert(skill_path(host, &entry.name), source.clone());
        add_skill_resources(&mut files, host, &entry.name);
        if matches!(host, Host::Codex | Host::Antigravity) {
            let metadata = embedded_skill_metadata(&entry.name).ok_or_else(|| {
                ProjectionError::new(
                    "hive.skill-catalog-invalid",
                    format!("implemented Skill {} has no Codex metadata", entry.name),
                )
            })?;
            files.insert(
                skill_metadata_path(host, &entry.name),
                if preserve_implicit_metadata {
                    localized_skill_metadata(&entry.name, metadata, language)?
                } else {
                    project_invocation_metadata(
                        &entry.name,
                        &localized_skill_metadata(&entry.name, metadata, language)?,
                    )?
                },
            );
        }
        active.push(ActiveSkill {
            name: entry.name.clone(),
            source_type: SkillSourceType::BuiltIn,
            content_digest: sha256_digest(&source),
            side_effect_class: entry.side_effect_class,
            capabilities: entry.capabilities.clone(),
            consent_digest: None,
        });
    }

    for optional in optional_sources {
        validate_optional_source(optional)?;
        let name = &optional.consent.name;
        if !names.insert(name.clone()) {
            return Err(ProjectionError::new(
                "hive.skill-projection-conflict",
                format!("Skill name {name} is already active or reserved"),
            ));
        }
        if catalog.skills.iter().any(|entry| entry.name == *name)
            || retired_names.contains_key(name)
        {
            return Err(ProjectionError::new(
                "hive.skill-projection-conflict",
                format!("optional Skill {name} collides with a current or retired built-in Skill"),
            ));
        }

        files.insert(skill_path(host, name), optional.skill_md.clone());
        active.push(ActiveSkill {
            name: name.clone(),
            source_type: SkillSourceType::ApprovedOptional,
            content_digest: optional.consent.content_digest.clone(),
            side_effect_class: side_effect_class_for_capabilities(
                &optional.consent.approved_capabilities,
            ),
            capabilities: optional.consent.approved_capabilities.clone(),
            consent_digest: Some(optional.consent.consent_digest.clone()),
        });
    }

    active.sort_by(|left, right| left.name.cmp(&right.name));
    let active_skills = ActiveSkills {
        schema_version: 1,
        skills: active,
    };
    let active_yaml = serde_yaml::to_string(&active_skills).map_err(|error| {
        ProjectionError::new(
            "hive.skill-projection-invalid",
            format!("active Skill config serialization failed: {error}"),
        )
    })?;
    files.insert(
        ".hive/config/active-skills.yml".to_owned(),
        active_yaml.into_bytes(),
    );

    Ok(Projection {
        files,
        active_skills,
    })
}

fn validate_optional_source(optional: &OptionalSkillSource) -> Result<(), ProjectionError> {
    let consent = &optional.consent;
    if consent.consent_version != 1 {
        return Err(optional_inert("consent_version must be 1"));
    }
    if optional.source_locator != consent.source {
        return Err(optional_inert(
            "caller source locator does not exactly match the approved source",
        ));
    }
    validate_skill_name(&consent.name).map_err(|error| optional_inert(error.to_string()))?;
    validate_local_source_locator(&consent.source)?;
    validate_sha256(&consent.revision, "revision")?;
    validate_sha256(&consent.content_digest, "content_digest")?;
    validate_sha256(&consent.consent_digest, "consent_digest")?;
    validate_utc_seconds(&consent.approved_at)?;
    validate_sorted_unique(&consent.requested_capabilities, "requested capabilities")?;
    validate_sorted_unique(&consent.approved_capabilities, "approved capabilities")?;

    if consent.approved_capabilities != consent.requested_capabilities {
        return Err(optional_inert(
            "the host projection cannot enforce partial grants; every requested capability must be approved",
        ));
    }
    let source_digest = sha256_digest(&optional.skill_md);
    if consent.content_digest != source_digest || consent.revision != source_digest {
        return Err(optional_inert(
            "optional Skill source bytes do not match content_digest and immutable revision",
        ));
    }
    validate_skill_frontmatter_name(&optional.skill_md, &consent.name)?;

    let payload = consent_payload(consent);
    let canonical = serde_json_canonicalizer::to_vec(&payload).map_err(|error| {
        optional_inert(format!("consent payload canonicalization failed: {error}"))
    })?;
    if consent.consent_digest != sha256_digest(&canonical) {
        return Err(optional_inert("consent digest does not match its payload"));
    }

    Ok(())
}

fn consent_payload(consent: &OptionalSkillConsent) -> ConsentPayload<'_> {
    ConsentPayload {
        consent_version: consent.consent_version,
        name: &consent.name,
        source: &consent.source,
        revision: &consent.revision,
        content_digest: &consent.content_digest,
        requested_capabilities: &consent.requested_capabilities,
        approved_capabilities: &consent.approved_capabilities,
        approved_at: &consent.approved_at,
    }
}

fn optional_inert(message: impl Into<String>) -> ProjectionError {
    ProjectionError::new("hive.optional-skill-inert", message)
}

fn side_effect_class_for_capabilities(capabilities: &[Capability]) -> SideEffectClass {
    if capabilities
        .iter()
        .any(|capability| matches!(capability, Capability::Subagents | Capability::RunState))
    {
        SideEffectClass::Orchestration
    } else if capabilities
        .iter()
        .any(|capability| matches!(capability, Capability::Network | Capability::ExternalApp))
    {
        SideEffectClass::ExternalWrite
    } else if capabilities.iter().any(|capability| {
        matches!(
            capability,
            Capability::FilesystemWrite | Capability::MemoryWrite | Capability::Shell
        )
    }) {
        SideEffectClass::ProjectWrite
    } else if capabilities.is_empty() {
        SideEffectClass::None
    } else {
        SideEffectClass::ReadOnly
    }
}

fn validate_local_source_locator(source: &str) -> Result<(), ProjectionError> {
    let Some(path) = source.strip_prefix("path:") else {
        return Err(optional_inert(
            "optional Skill activation requires an exact project-local path: source",
        ));
    };
    if path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains('\\')
        || has_windows_drive_prefix(path)
        || path
            .split('/')
            .any(|component| component.is_empty() || matches!(component, "." | ".."))
        || !(path == "SKILL.md" || path.ends_with("/SKILL.md"))
    {
        return Err(optional_inert(
            "optional Skill source must be a safe project-relative path",
        ));
    }
    Ok(())
}

fn validate_skill_frontmatter_name(bytes: &[u8], expected: &str) -> Result<(), ProjectionError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| optional_inert("optional Skill source is not valid UTF-8"))?;
    let (rest, delimiter) = if let Some(rest) = text.strip_prefix("---\n") {
        (rest, "\n---\n")
    } else if let Some(rest) = text.strip_prefix("---\r\n") {
        (rest, "\r\n---\r\n")
    } else {
        return Err(optional_inert(
            "optional Skill source has no YAML frontmatter",
        ));
    };
    let Some((frontmatter, _)) = rest.split_once(delimiter) else {
        return Err(optional_inert(
            "optional Skill source has unterminated YAML frontmatter",
        ));
    };
    let value: SkillFrontmatter = serde_yaml::from_str(frontmatter)
        .map_err(|error| optional_inert(format!("invalid Skill frontmatter: {error}")))?;
    if value.name != expected || value.description.trim().is_empty() {
        return Err(optional_inert(
            "optional Skill frontmatter name or description does not match approval",
        ));
    }
    Ok(())
}

fn skill_path(host: Host, name: &str) -> String {
    format!("{}/{name}/SKILL.md", host.skill_root())
}

fn skill_metadata_path(host: Host, name: &str) -> String {
    format!("{}/{name}/agents/openai.yaml", host.skill_root())
}

/// Skills a project keeps explicit-only. Overclock turns on a risky mode, so only the user's
/// explicit request may start it (OV170-197); the project copy keeps the user plugin's policy.
/// Orchestrator-cloud starts cloud workers, which only the user's call allows (OV170-236).
/// Custom-subagent-create and project-transition are on in every project by default (OV170-259);
/// being on is no request to create an agent or migrate a project.
pub const EXPLICIT_ONLY_SKILLS: &[&str] = &[
    "custom-subagent-create",
    "orchestrator-cloud",
    "overclock",
    "project-transition",
];

fn project_invocation_metadata(name: &str, metadata: &[u8]) -> Result<Vec<u8>, ProjectionError> {
    const IMPLICIT: &str = "  allow_implicit_invocation: true";
    const EXPLICIT: &str = "  allow_implicit_invocation: false";

    let text = std::str::from_utf8(metadata).map_err(|_| {
        ProjectionError::new(
            "hive.skill-catalog-invalid",
            "embedded Codex Skill metadata must be UTF-8",
        )
    })?;
    if !text.contains(IMPLICIT) && !text.contains(EXPLICIT) {
        return Err(ProjectionError::new(
            "hive.skill-catalog-invalid",
            "embedded Codex Skill metadata lacks an invocation policy",
        ));
    }
    if EXPLICIT_ONLY_SKILLS.contains(&name) {
        return Ok(metadata.to_vec());
    }
    Ok(text.replace(EXPLICIT, IMPLICIT).into_bytes())
}

/// Reproduce descriptor translation around unchanged authenticated Skill bytes.
///
/// # Errors
/// Returns an error if the Skill has no supported descriptor or valid metadata.
pub fn localized_builtin_artifact(
    name: &str,
    suffix: &str,
    source: &[u8],
    language: DescriptorLanguage,
) -> Result<Vec<u8>, ProjectionError> {
    match suffix {
        "SKILL.md" => localized_skill_source(name, source, language),
        "agents/openai.yaml" => localized_skill_metadata(name, source, language),
        _ => Ok(source.to_vec()),
    }
}

fn localized_skill_source(
    name: &str,
    source: &[u8],
    language: DescriptorLanguage,
) -> Result<Vec<u8>, ProjectionError> {
    if language == DescriptorLanguage::En {
        return Ok(source.to_vec());
    }
    let (_, description) = localized_skill_text(name, language).ok_or_else(|| {
        ProjectionError::new(
            "hive.skill-catalog-invalid",
            format!("implemented Skill {name} has no localized description"),
        )
    })?;
    let description = canonical_skill_description(name, description);
    replace_metadata_line(
        source,
        "description:",
        &format!("description: {description}"),
    )
}

fn localized_skill_metadata(
    name: &str,
    metadata: &[u8],
    language: DescriptorLanguage,
) -> Result<Vec<u8>, ProjectionError> {
    let (display_name, description) = localized_skill_text(name, language).ok_or_else(|| {
        ProjectionError::new(
            "hive.skill-catalog-invalid",
            format!("implemented Skill {name} has no localized metadata"),
        )
    })?;
    let description = canonical_skill_description(name, description);
    let metadata = replace_metadata_line(
        metadata,
        "  display_name:",
        &format!("  display_name: {display_name:?}"),
    )?;
    replace_metadata_line(
        &metadata,
        "  short_description:",
        &format!("  short_description: {description:?}"),
    )
}

/// Return every localized variant of one historical built-in artifact that a published
/// release could have installed: the current descriptor and, for Korean, the descriptor that
/// shipped before the `0.16.0` Skill merges. Authentication of immutable historical bytes must
/// not depend on later wording or on a retired Skill still being current.
#[must_use]
pub fn historical_localized_builtin_artifacts(
    name: &str,
    suffix: &str,
    source: &[u8],
    language: DescriptorLanguage,
) -> Vec<Vec<u8>> {
    let mut variants = Vec::new();
    if let Ok(bytes) = localized_builtin_artifact(name, suffix, source, language) {
        variants.push(bytes);
    }
    if language == DescriptorLanguage::Ko {
        for (display_name, description) in [
            pre_0_16_korean_skill_text(name),
            pre_0_17_korean_skill_text(name),
        ]
        .into_iter()
        .flatten()
        {
            let description = canonical_skill_description(name, description);
            let legacy = match suffix {
                "SKILL.md" => replace_metadata_line(
                    source,
                    "description:",
                    &format!("description: {description}"),
                ),
                "agents/openai.yaml" => replace_metadata_line(
                    source,
                    "  display_name:",
                    &format!("  display_name: {display_name:?}"),
                )
                .and_then(|metadata| {
                    replace_metadata_line(
                        &metadata,
                        "  short_description:",
                        &format!("  short_description: {description:?}"),
                    )
                }),
                _ => Ok(source.to_vec()),
            };
            if let Ok(bytes) = legacy {
                if !variants.contains(&bytes) {
                    variants.push(bytes);
                }
            }
        }
    }
    variants
}

/// Korean display names and descriptions published through `0.15.3` for Skills that were
/// merged or reworded by the `0.16.0` consolidation.
/// Korean text that 0.16.x shipped before 0.17.0 swapped the Apollon and Demeter roles
/// (OV170-015) and renamed the usage monitor (OV170-255). Installed 0.16.x Korean projections
/// must still authenticate for update.
fn pre_0_17_korean_skill_text(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "usage-guard" => (
            "사용량 보호 관리",
            "사용량 보호 기준과 현재 세션의 안전 상태를 확인하거나 바꿉니다.",
        ),
        "aither" => (
            "아이테르",
            "(aither) 사용량을 확인하고 사용량 보호 기준을 관리. 사용자가 aither, 아이테르, Aether, 에테르 중 하나를 부를 때만 사용.",
        ),
        "apollon" => (
            "아폴론",
            "(apollon) 글을 쓰고 다듬으며 요청문과 프롬프트를 정리. 사용자가 apollon, 아폴론, Apollo, 아폴로 중 하나를 부를 때만 사용.",
        ),
        "demeter" => (
            "데메테르",
            "(demeter) Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전. 사용자가 demeter, 데메테르 중 하나를 부를 때만 사용.",
        ),
        _ => return None,
    })
}

fn pre_0_16_korean_skill_text(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "knowledge-capture" => (
            "유용한 지식 남기기",
            "(knowledge-capture) 대화를 마칠 때 나중 작업에 도움이 될 만한 사실·선호·방식을 골라 한 번에 안전하게 남김. 비밀·대화 원문·확실하지 않은 추측 기록 금지.",
        ),
        "knowledge-promote" => (
            "지식 공유하기",
            "(knowledge-promote) 한 프로젝트에서 확인한 사실·선호·방식이 다른 작업에도 도움이 될 때 전역 Hive 지식으로 공유.",
        ),
        "knowledge-maintain" => (
            "지식 정비하기",
            "(knowledge-maintain) Hive 지식을 믿을 수 있게 검사하고, 필요하면 검색 색인을 다시 만들거나 명시 요청된 정리를 수행.",
        ),
        "run-checkpoint" => (
            "진행 상황 저장",
            "재개 가능한 작업 진행 상황을 정본 Markdown에 저장합니다.",
        ),
        "run-resume" => (
            "작업 재개",
            "저장한 작업 인계를 검증하고 새 세션의 재개 정보를 읽습니다.",
        ),
        "run-handoff" => (
            "역할 인계",
            "역할 배정과 인계 기록을 정본 Markdown에 안전하게 갱신합니다.",
        ),
        "judge-evidence" => (
            "Judge 증거 검증",
            "검증용 작업 패키지와 서명된 확인 정보를 검사합니다.",
        ),
        "adversarial-judge" => (
            "반대 검토 Judge",
            "독립 Host Judge의 제한된 clean-context 검토 요청을 준비합니다.",
        ),
        "judge" => (
            "독립 Judge 검토",
            "(judge) 독립 Host Judge의 clean-context 검토 요청을 준비하거나 서명된 Judge 증거를 검증. 옛 이름 adversarial-judge·judge-evidence.",
        ),
        "knowledge-scan" => (
            "저장소 지식 스캔",
            "(knowledge-scan) 사용자가 고른 저장소나 폴더를 훑어보고, 그 밖의 작업에도 쓸 만한 검토 완료 지식만 기록합니다.",
        ),
        "knowledge-transfer" => (
            "Hive 지식 이전",
            "(knowledge-transfer) 기존 이식 가능 Hive 지식을 컴퓨터 사이에서 안전하게 옮깁니다.",
        ),
        _ => return None,
    })
}

fn canonical_skill_description(name: &str, description: &str) -> String {
    let prefix = format!("({name})");
    if description.starts_with(&prefix) {
        description.to_owned()
    } else {
        format!("{prefix} {description}")
    }
}

fn replace_metadata_line(
    bytes: &[u8],
    prefix: &str,
    replacement: &str,
) -> Result<Vec<u8>, ProjectionError> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        ProjectionError::new(
            "hive.skill-catalog-invalid",
            "embedded Hive Skill text must be UTF-8",
        )
    })?;
    let mut replaced = false;
    let mut rendered = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.trim_end_matches('\n').starts_with(prefix) {
            rendered.push_str(replacement);
            rendered.push('\n');
            replaced = true;
        } else {
            rendered.push_str(line);
        }
    }
    if !replaced {
        return Err(ProjectionError::new(
            "hive.skill-catalog-invalid",
            format!("embedded Hive Skill text lacks required {prefix} field"),
        ));
    }
    Ok(rendered.into_bytes())
}

#[allow(clippy::too_many_lines)]
fn localized_skill_text(
    name: &str,
    language: DescriptorLanguage,
) -> Option<(&'static str, &'static str)> {
    if let Some(sub_function) = hive_core::sub_functions::SUB_FUNCTIONS
        .iter()
        .find(|sub_function| sub_function.name == name)
    {
        return Some(match language {
            DescriptorLanguage::En => (sub_function.display_name, sub_function.description_en),
            DescriptorLanguage::Ko => (sub_function.korean, sub_function.description_ko),
        });
    }
    let (en_name, en_description, ko_name, ko_description) = match name {
        "user-setup" => (
            "Set up Hive",
            "Configure or reconfigure global Aigent Hive preferences.",
            "Hive 설정",
            "전역 Aigent Hive 환경 설정과 재설정을 진행합니다.",
        ),
        "project-setup" => (
            "Set up project",
            "Configure or reconfigure Aigent Hive for one project.",
            "프로젝트 설정",
            "프로젝트별 Aigent Hive 환경을 설정하거나 다시 설정합니다.",
        ),
        "quick-answer" => (
            "Answer",
            "Answer a simple question without inspecting or changing a project.",
            "간단히 답하기",
            "프로젝트를 검사하거나 변경하지 않고 간단한 질문에 답합니다.",
        ),
        "prompt-refine" => (
            "Refine prompt",
            "Draft or refine a prompt only when the user requests prompt authoring.",
            "프롬프트 다듬기",
            "프롬프트 작성이나 개선을 요청했을 때 뜻을 보존하며 다듬습니다.",
        ),
        "knowledge-capture" => (
            "Remember useful knowledge (knowledge-capture)",
            "(knowledge-capture) At the end of a Wiki-enabled turn, keep the useful facts, preferences, or workflows that will help later work, or scan one explicitly selected repository or folder for reviewed knowledge; never save secrets, raw conversations, or uncertain guesses. Formerly knowledge-scan.",
            "유용한 지식 남기기",
            "(knowledge-capture) 대화를 마칠 때 나중 작업에 도움이 될 만한 사실·선호·방식을 골라 한 번에 안전하게 남기거나, 사용자가 고른 저장소·폴더를 훑어 검토한 지식만 기록. 비밀·대화 원문·확실하지 않은 추측 기록 금지. 옛 이름 knowledge-scan.",
        ),
        "knowledge-recall" => (
            "Search knowledge (knowledge-recall)",
            "(knowledge-recall) Before a knowledge-dependent question or task, find only the Hive knowledge that can help with the work at hand. Unregistered folders safely use user-root and shared knowledge.",
            "지식 찾아보기",
            "(knowledge-recall) 지금 하는 질문이나 작업에 도움이 될 Hive 지식만 찾아봄. 미등록 폴더도 사용자 전역·공유 지식을 안전하게 사용.",
        ),
        "knowledge-manage" => (
            "Manage knowledge (knowledge-manage)",
            "(knowledge-manage) Check, clean up, share, or move existing Hive knowledge on explicit request. Formerly knowledge-maintain, knowledge-promote, knowledge-transfer.",
            "지식 관리하기",
            "(knowledge-manage) 기존 Hive 지식을 명시 요청에 따라 검사·정리하거나 다른 작업과 공유하거나 다른 컴퓨터로 옮김. 옛 이름 knowledge-maintain·knowledge-promote·knowledge-transfer.",
        ),
        // Retired names keep their published descriptors so historical installs authenticate.
        "run" => (
            "Save, hand off, or resume a run (run)",
            "(run) Save progress, record a role handoff, or resume an existing Hive run. Formerly run-checkpoint, run-handoff, run-resume.",
            "작업 저장·인계·재개",
            "(run) 기존 Hive 작업의 진행 상황 저장, 역할 인계 기록, 중단 뒤 재개. 옛 이름 run-checkpoint·run-handoff·run-resume.",
        ),
        "usage-monitor" => (
            "Manage usage",
            "Inspect or adjust usage monitor settings for the current session.",
            "사용량 모니터 관리",
            "사용량 모니터 기준과 현재 세션의 안전 상태를 확인하거나 바꿉니다.",
        ),
        "advisor" => (
            "Read-Only Advisor (advisor)",
            "(advisor) Read-only architectural and codebase advice across Claude, Codex, and Antigravity, or independent Judge evidence checks. Formerly judge, adversarial-judge, judge-evidence.",
            "읽기 전용 조언자 (advisor)",
            "(advisor) Claude·Codex·Antigravity에서 파일 수정 없이 아키텍처·코드베이스 조언을 제공하거나 독립 Judge 증거를 검증. 옛 이름 judge·adversarial-judge·judge-evidence.",
        ),
        "product-update" => (
            "Update Hive",
            "Preview, verify, and safely apply a signed Hive update.",
            "Hive 업데이트",
            "서명된 Hive 업데이트를 미리 보기·검증·안전 적용합니다.",
        ),
        "project-refresh" => (
            "Upgrade project",
            "Preview or update this project's Hive guidance on request, preserving local edits. Not global installation or application updates.",
            "프로젝트 업그레이드",
            "프로젝트의 Hive 지침을 갱신하거나 변경 내용을 미리 확인합니다. 사용자 수정 보존. 전역 설치·앱 갱신 제외.",
        ),
        "project-transition" => (
            "Migrate project",
            "Migrate a supported Hive project format with backup and validation.",
            "프로젝트 이전",
            "지원되는 Hive 프로젝트 형식을 백업과 검증을 거쳐 이전합니다.",
        ),
        // Retired names keep their published descriptors so historical installs authenticate.
        "verified-workflow" => (
            "Verified workflow",
            "Run a bounded evidence-gated workflow with independent verification.",
            "검증형 작업 흐름",
            "증거·재시도·독립 검증을 적용한 제한된 작업 흐름을 실행합니다.",
        ),
        "code-polish" => (
            "Clean AI slop",
            "Review and clean unnecessary AI-generated wording and structure.",
            "AI 군더더기 정리",
            "AI가 만든 불필요한 표현과 구조를 검토해 정리합니다.",
        ),
        "autonomous-workflow" => (
            "Autonomous workflow",
            "Finish the work without mid-task questions and ask real questions once at the end.",
            "자율 진행",
            "사소한 질문 없이 끝까지 진행하고 진짜 질문은 마지막에 한 번에 묻습니다.",
        ),
        "design-curate" => (
            "Design direction",
            "Set web design direction and review designs with Hive's bundled design sources.",
            "디자인 방향",
            "동봉한 디자인 원본으로 웹 디자인 방향을 정하고 결과를 점검합니다.",
        ),
        "ai-slop-cleaner" => (
            "Clean AI slop",
            "Clean AI slop from selected code, documents or design after a confirmed plan.",
            "AI 티 정리",
            "고른 코드·문서·디자인에서 AI 티를 정리합니다. 수정 전 계획을 보여 주고 확인을 받습니다.",
        ),
        "research-best-practices" => (
            "Research practices",
            "Research implementation practices from reliable current sources.",
            "관행 조사",
            "신뢰할 수 있는 최신 자료를 바탕으로 구현 관행을 조사합니다.",
        ),
        "ship" => (
            "Ship changes",
            "Create focused verified commits using this repository's rules.",
            "변경 사항 반영",
            "현재 저장소 규칙으로 검증된 작은 단위의 커밋을 만듭니다.",
        ),
        "amend-directive" => (
            "Amend directives",
            "Adapt another project's directives or amend selected rules within the requested scope.",
            "지침 수정",
            "다른 프로젝트의 지침을 대상에 맞게 이식하거나 요청한 규칙을 수정합니다.",
        ),
        // Retired in 0.17.0; kept so historical installs authenticate.
        "team-execution" => (
            "Coordinate a Hive team",
            "Coordinate bounded signed lanes with barriers and terminal verification.",
            "Hive 팀 조율",
            "장벽과 종료 검증을 적용한 제한된 서명 lane을 조율합니다.",
        ),
        "multi-goal" => (
            "Run multiple goals",
            "Execute a bounded goal graph with budgets and terminal verification.",
            "복수 목표 실행",
            "예산과 종료 검증을 적용한 제한된 목표 graph를 실행합니다.",
        ),
        "orchestrator" => (
            "Orchestrate workers",
            "Give independent tasks to worker sessions, keep the slots filled and merge their PRs.",
            "작업자 지휘",
            "독립 작업을 작업자 세션에 나눠 주고 자리를 채우며 PR을 검토·병합합니다.",
        ),
        "orchestrator-cloud" => (
            "Orchestrate cloud workers",
            "Follow orchestrator with cloud workers first when the user asks; tasks that need this computer stay local.",
            "클라우드 작업자 지휘",
            "사용자가 부를 때만 orchestrator 규칙대로 지휘하며 클라우드에서 돌릴 수 있는 작업은 클라우드 작업자에게, 이 컴퓨터가 필요한 작업은 로컬 작업자에게 맡깁니다.",
        ),
        "overclock" => (
            "Overclock workers",
            "Temporarily lift the orchestrator worker limit when the user asks.",
            "작업자 상한 잠시 해제",
            "사용자가 요청하면 지휘 세션의 작업자 상한을 잠시 해제합니다.",
        ),
        "wrap-up" => (
            "Wrap up session",
            "Let running work finish, keep every result, and give a handoff and a prompt for the next session.",
            "세션 마무리",
            "돌고 있는 작업을 끝까지 마치고 결과를 보존한 뒤 다음 세션이 이어받을 인계 글과 프롬프트를 남깁니다.",
        ),
        "custom-subagent-create" => (
            "Create custom agent",
            "Recommend and create one consented Hive custom agent.",
            "사용자 정의 에이전트 생성",
            "동의한 사용자 정의 에이전트 profile을 추천·생성합니다.",
        ),
        "humanize-kor" => (
            "Humanize Korean",
            "Rewrite selected Korean text with deterministic preservation gates.",
            "한국어 윤문",
            "선택한 한국어 text를 결정적 보존 gate와 함께 윤문합니다.",
        ),
        _ => return None,
    };
    Some(match language {
        DescriptorLanguage::En => (en_name, en_description),
        DescriptorLanguage::Ko => (ko_name, ko_description),
    })
}

#[allow(clippy::too_many_lines)]
fn add_skill_resources(files: &mut BTreeMap<String, Vec<u8>>, host: Host, name: &str) {
    if name == "user-setup" {
        for (relative, bytes) in user_setup_resources() {
            files.insert(
                format!("{}/user-setup/{relative}", host.skill_root()),
                bytes.to_vec(),
            );
        }
    }
    let resources: &[(&str, &[u8])] = match name {
        "project-setup" => &[
            (
                "references/advanced-setup.md",
                include_bytes!(
                    "../../../harness/skills/project-setup/references/advanced-setup.md"
                ),
            ),
            (
                "references/directive-recovery.md",
                include_bytes!(
                    "../../../harness/skills/project-setup/references/directive-recovery.md"
                ),
            ),
            (
                "references/structured-choices.md",
                include_bytes!(
                    "../../../harness/skills/project-setup/references/structured-choices.md"
                ),
            ),
        ],
        "amend-directive" => &[
            (
                "references/rule-writing.md",
                include_bytes!(
                    "../../../harness/skills/amend-directive/references/rule-writing.md"
                ),
            ),
            (
                "references/transplant.md",
                include_bytes!("../../../harness/skills/amend-directive/references/transplant.md"),
            ),
        ],
        "usage-monitor" => &[
            (
                "references/control.md",
                include_bytes!("../../../harness/skills/usage-monitor/references/control.md"),
            ),
            (
                "references/sensors.md",
                include_bytes!("../../../harness/skills/usage-monitor/references/sensors.md"),
            ),
        ],
        "knowledge-recall" => &[(
            "references/confidential.md",
            include_bytes!("../../../harness/skills/knowledge-recall/references/confidential.md"),
        )],
        "knowledge-capture" => &[
            (
                "references/ingest.md",
                include_bytes!("../../../harness/skills/knowledge-capture/references/ingest.md"),
            ),
            (
                "references/scan.md",
                include_bytes!("../../../harness/skills/knowledge-capture/references/scan.md"),
            ),
        ],
        "knowledge-manage" => &[
            (
                "references/cloud.md",
                include_bytes!("../../../harness/skills/knowledge-manage/references/cloud.md"),
            ),
            (
                "references/maintenance.md",
                include_bytes!(
                    "../../../harness/skills/knowledge-manage/references/maintenance.md"
                ),
            ),
            (
                "references/promote.md",
                include_bytes!("../../../harness/skills/knowledge-manage/references/promote.md"),
            ),
            (
                "references/transfer.md",
                include_bytes!("../../../harness/skills/knowledge-manage/references/transfer.md"),
            ),
        ],
        "athena" => &[
            (
                "references/checkpoint.md",
                include_bytes!("../../../harness/skills/athena/references/checkpoint.md"),
            ),
            (
                "references/handoff.md",
                include_bytes!("../../../harness/skills/athena/references/handoff.md"),
            ),
            (
                "references/resume.md",
                include_bytes!("../../../harness/skills/athena/references/resume.md"),
            ),
            (
                "references/policy-review.md",
                include_bytes!("../../../harness/skills/athena/references/policy-review.md"),
            ),
        ],
        "advisor" => &[
            (
                "references/adversarial.md",
                include_bytes!("../../../harness/skills/advisor/references/adversarial.md"),
            ),
            (
                "references/evidence.md",
                include_bytes!("../../../harness/skills/advisor/references/evidence.md"),
            ),
        ],
        "autonomous-workflow" => &[(
            "references/goal-mode.md",
            include_bytes!("../../../harness/skills/autonomous-workflow/references/goal-mode.md"),
        )],
        "orchestrator" => &[(
            "references/worker-sessions.md",
            include_bytes!("../../../harness/skills/orchestrator/references/worker-sessions.md"),
        )],
        "poseidon" => &[(
            "references/mediation.md",
            include_bytes!("../../../harness/skills/poseidon/references/mediation.md"),
        )],
        "design-curate" => &[(
            "references/conflicts.md",
            include_bytes!("../../../harness/skills/design-curate/references/conflicts.md"),
        )],
        "ai-slop-cleaner" => &[
            (
                "references/code.md",
                include_bytes!("../../../harness/skills/ai-slop-cleaner/references/code.md"),
            ),
            (
                "references/design.md",
                include_bytes!("../../../harness/skills/ai-slop-cleaner/references/design.md"),
            ),
            (
                "references/hive-overrides.md",
                include_bytes!(
                    "../../../harness/skills/ai-slop-cleaner/references/hive-overrides.md"
                ),
            ),
            (
                "references/writing.md",
                include_bytes!("../../../harness/skills/ai-slop-cleaner/references/writing.md"),
            ),
        ],
        _ => &[],
    };
    let upstream = upstream_resources::UPSTREAM_RESOURCES
        .iter()
        .filter(|(skill, _, _)| *skill == name)
        .map(|(_, relative, bytes)| (*relative, *bytes));
    for (relative, bytes) in resources.iter().copied().chain(upstream) {
        files.insert(
            format!("{}/{name}/{relative}", host.skill_root()),
            bytes.to_vec(),
        );
    }
}

fn user_setup_resources() -> [(&'static str, &'static [u8]); 6] {
    [
        (
            "references/workflow.md",
            include_bytes!("../../../harness/skills/user-setup/references/workflow.md"),
        ),
        (
            "references/questions.md",
            include_bytes!("../../../harness/skills/user-setup/references/questions.md"),
        ),
        (
            "references/reconfiguration.md",
            include_bytes!("../../../harness/skills/user-setup/references/reconfiguration.md"),
        ),
        (
            "references/recovery.md",
            include_bytes!("../../../harness/skills/user-setup/references/recovery.md"),
        ),
        (
            "references/language.md",
            include_bytes!("../../../harness/skills/user-setup/references/language.md"),
        ),
        (
            "scripts/resolve-hive.ps1",
            include_bytes!("../../../harness/skills/user-setup/scripts/resolve-hive.ps1"),
        ),
    ]
}

fn embedded_skill_source(name: &str) -> Option<&'static [u8]> {
    embedded_skill_sources()
        .into_iter()
        .find_map(|(candidate, bytes)| (candidate == name).then_some(bytes))
}

#[allow(clippy::too_many_lines)]
fn embedded_skill_metadata(name: &str) -> Option<&'static [u8]> {
    match name {
        "user-setup" => Some(include_bytes!(
            "../../../harness/skills/user-setup/agents/openai.yaml"
        )),
        "project-setup" => Some(include_bytes!(
            "../../../harness/skills/project-setup/agents/openai.yaml"
        )),
        "quick-answer" => Some(include_bytes!(
            "../../../harness/skills/quick-answer/agents/openai.yaml"
        )),
        "prompt-refine" => Some(include_bytes!(
            "../../../harness/skills/prompt-refine/agents/openai.yaml"
        )),
        "knowledge-capture" => Some(include_bytes!(
            "../../../harness/skills/knowledge-capture/agents/openai.yaml"
        )),
        "knowledge-recall" => Some(include_bytes!(
            "../../../harness/skills/knowledge-recall/agents/openai.yaml"
        )),
        "knowledge-manage" => Some(include_bytes!(
            "../../../harness/skills/knowledge-manage/agents/openai.yaml"
        )),
        "usage-monitor" => Some(include_bytes!(
            "../../../harness/skills/usage-monitor/agents/openai.yaml"
        )),
        "advisor" => Some(include_bytes!(
            "../../../harness/skills/advisor/agents/openai.yaml"
        )),
        "product-update" => Some(include_bytes!(
            "../../../harness/skills/product-update/agents/openai.yaml"
        )),
        "project-transition" => Some(include_bytes!(
            "../../../harness/skills/project-transition/agents/openai.yaml"
        )),
        "project-refresh" => Some(include_bytes!(
            "../../../harness/skills/project-refresh/agents/openai.yaml"
        )),
        "autonomous-workflow" => Some(include_bytes!(
            "../../../harness/skills/autonomous-workflow/agents/openai.yaml"
        )),
        "orchestrator" => Some(include_bytes!(
            "../../../harness/skills/orchestrator/agents/openai.yaml"
        )),
        "orchestrator-cloud" => Some(include_bytes!(
            "../../../harness/skills/orchestrator-cloud/agents/openai.yaml"
        )),
        "overclock" => Some(include_bytes!(
            "../../../harness/skills/overclock/agents/openai.yaml"
        )),
        "wrap-up" => Some(include_bytes!(
            "../../../harness/skills/wrap-up/agents/openai.yaml"
        )),
        "custom-subagent-create" => Some(include_bytes!(
            "../../../harness/skills/custom-subagent-create/agents/openai.yaml"
        )),
        "ai-slop-cleaner" => Some(include_bytes!(
            "../../../harness/skills/ai-slop-cleaner/agents/openai.yaml"
        )),
        "research-best-practices" => Some(include_bytes!(
            "../../../harness/skills/research-best-practices/agents/openai.yaml"
        )),
        "athena" => Some(include_bytes!(
            "../../../harness/skills/athena/agents/openai.yaml"
        )),
        "artemis" => Some(include_bytes!(
            "../../../harness/skills/artemis/agents/openai.yaml"
        )),
        "hephaistos" => Some(include_bytes!(
            "../../../harness/skills/hephaistos/agents/openai.yaml"
        )),
        "apollon" => Some(include_bytes!(
            "../../../harness/skills/apollon/agents/openai.yaml"
        )),
        "eileithyia" => Some(include_bytes!(
            "../../../harness/skills/eileithyia/agents/openai.yaml"
        )),
        "poseidon" => Some(include_bytes!(
            "../../../harness/skills/poseidon/agents/openai.yaml"
        )),
        "demeter" => Some(include_bytes!(
            "../../../harness/skills/demeter/agents/openai.yaml"
        )),
        "aither" => Some(include_bytes!(
            "../../../harness/skills/aither/agents/openai.yaml"
        )),
        "hades" => Some(include_bytes!(
            "../../../harness/skills/hades/agents/openai.yaml"
        )),
        "aphrodite" => Some(include_bytes!(
            "../../../harness/skills/aphrodite/agents/openai.yaml"
        )),
        "design-curate" => Some(include_bytes!(
            "../../../harness/skills/design-curate/agents/openai.yaml"
        )),
        "ship" => Some(include_bytes!(
            "../../../harness/skills/ship/agents/openai.yaml"
        )),
        "amend-directive" => Some(include_bytes!(
            "../../../harness/skills/amend-directive/agents/openai.yaml"
        )),
        "humanize-kor" => Some(include_bytes!(
            "../../../harness/skills/humanize-kor/agents/openai.yaml"
        )),
        _ => None,
    }
}

fn embedded_skill_sources() -> [(&'static str, &'static [u8]); 34] {
    [
        ("user-setup", SETUP_HIVE),
        ("project-setup", SETUP_HARNESS),
        ("quick-answer", SIMPLE_QUESTION),
        ("prompt-refine", PROMPT_REFINE),
        ("knowledge-capture", KNOWLEDGE_CAPTURE),
        ("knowledge-recall", KNOWLEDGE_QUERY),
        ("knowledge-manage", KNOWLEDGE_MANAGE),
        ("usage-monitor", USAGE_MONITOR),
        ("advisor", ADVISOR),
        ("product-update", UPDATE_HARNESS),
        ("project-transition", MIGRATE_HARNESS),
        ("project-refresh", PROJECT_UPGRADE),
        ("autonomous-workflow", AUTONOMOUS_WORKFLOW),
        ("orchestrator", ORCHESTRATOR),
        ("orchestrator-cloud", ORCHESTRATOR_CLOUD),
        ("overclock", OVERCLOCK),
        ("wrap-up", WRAP_UP),
        ("custom-subagent-create", CUSTOM_SUBAGENT_CREATE),
        ("ai-slop-cleaner", AI_SLOP_CLEANER),
        ("design-curate", DESIGN_CURATE),
        ("research-best-practices", BEST_PRACTICE_RESEARCH),
        (
            "athena",
            include_bytes!("../../../harness/skills/athena/SKILL.md"),
        ),
        (
            "artemis",
            include_bytes!("../../../harness/skills/artemis/SKILL.md"),
        ),
        (
            "hephaistos",
            include_bytes!("../../../harness/skills/hephaistos/SKILL.md"),
        ),
        (
            "apollon",
            include_bytes!("../../../harness/skills/apollon/SKILL.md"),
        ),
        (
            "eileithyia",
            include_bytes!("../../../harness/skills/eileithyia/SKILL.md"),
        ),
        (
            "poseidon",
            include_bytes!("../../../harness/skills/poseidon/SKILL.md"),
        ),
        (
            "demeter",
            include_bytes!("../../../harness/skills/demeter/SKILL.md"),
        ),
        (
            "aither",
            include_bytes!("../../../harness/skills/aither/SKILL.md"),
        ),
        (
            "hades",
            include_bytes!("../../../harness/skills/hades/SKILL.md"),
        ),
        (
            "aphrodite",
            include_bytes!("../../../harness/skills/aphrodite/SKILL.md"),
        ),
        ("ship", SHIP),
        ("amend-directive", AMEND_DIRECTIVE),
        ("humanize-kor", HUMANIZE_KOR),
    ]
}

/// Logical actions accepted from a normalized host routing surface.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LogicalAction {
    AnswerSimpleQuestion,
    RefinePrompt,
    RunWork,
    ResumeWork,
    VerifyWork,
    IngestKnowledge,
    QueryKnowledge,
    UpdateHarness,
}

/// External compatible Skill candidate normalized by the active host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalCandidate {
    pub name: String,
    pub provided_by: ExternalProvider,
    pub compatible: bool,
    /// Whether the user explicitly selected this external compatibility layer.
    #[serde(default)]
    pub explicit_selection: bool,
}

/// Supported external orchestration providers. They remain runtime-owned.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalProvider {
    Omx,
    Omc,
}

/// Prompt refinement mode.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RefineMode {
    RefineOnly,
    RefineAndRun,
}

/// Host-normalized prompt quality used for a bounded automatic refinement gate.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PromptQuality {
    /// Goal and execution details are sufficient for the selected action.
    #[default]
    Sufficient,
    /// More than one materially different interpretation remains.
    Ambiguous,
    /// Goal, scope, constraints, acceptance, or output details are materially absent.
    MissingCoreDetails,
}

/// Normalized structural reason that requires a verified workflow rather than ordinary continuation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowSignal {
    DependencyGraph,
    IntermediateEvidence,
    BoundedRetry,
    IndependentVerifier,
    TopologySteering,
    ExactRecovery,
}

/// Explicit user preference for ordinary or verified continuation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowOverride {
    SimpleContinuation,
    /// Accepts the pre-0.17.0 spelling `verified-workflow` from older hosts.
    #[serde(alias = "verified-workflow")]
    AutonomousWorkflow,
    NoRetry,
}

/// Outcome of the optional autonomous-workflow routing gate.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowRoute {
    Simple,
    AutonomousWorkflow,
    RequiredButUnsupported,
}

/// Already-normalized facts supplied by a host. This is not raw prompt text.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct RoutingRequest {
    pub schema_version: u32,
    pub host: Host,
    pub explicit_action: Option<LogicalAction>,
    pub explicit_skill: Option<String>,
    #[serde(rename = "plain_answer")]
    pub plain_quick_answer: bool,
    pub simple_question: bool,
    pub project_context_required: bool,
    pub external_candidate: Option<ExternalCandidate>,
    pub hive_candidate: Option<String>,
    pub active_hive_skills: Vec<ActiveHiveSkillProof>,
    pub refine_mode: Option<RefineMode>,
    pub explicit_run_intent: bool,
    #[serde(default)]
    pub prompt_quality: PromptQuality,
    #[serde(default)]
    pub workflow_signals: Vec<WorkflowSignal>,
    #[serde(default)]
    pub workflow_override: Option<WorkflowOverride>,
}

/// Digest-bound proof that a Hive Skill is present in the active projection.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveHiveSkillProof {
    pub name: String,
    pub source_type: SkillSourceType,
    pub content_digest: String,
    pub side_effect_class: SideEffectClass,
    pub capabilities: Vec<Capability>,
    pub consent_digest: Option<String>,
    pub consent: Option<OptionalSkillConsent>,
}

/// Selected routing lane.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Route {
    Direct,
    SimpleQuestion,
    ExternalSkill,
    HiveSkill,
    HostNative,
    Blocked,
}

/// Provider owning the selected operation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RouteProvider {
    Hive,
    Omx,
    Omc,
    HostNative,
}

/// Deterministic routing decision. `load_skill_bodies` contains at most one item.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingDecision {
    pub schema_version: u32,
    pub route: Route,
    pub logical_action: LogicalAction,
    pub selected_skill: Option<String>,
    pub provided_by: Option<RouteProvider>,
    pub mode: Option<RefineMode>,
    pub load_skill_bodies: Vec<String>,
    pub next_action: Option<LogicalAction>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub refine_suggestion: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_route: Option<WorkflowRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflow_reason_codes: Vec<WorkflowSignal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_override: Option<WorkflowOverride>,
    /// Retired Skill name the user asked for; hosts say the new `selected_skill` name once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
}

/// Resolves normalized routing facts without inspecting or classifying a prompt.
///
/// # Errors
///
/// Returns an error when normalized facts have an invalid schema version, Skill
/// name, provider namespace, or host/provider combination.
pub fn resolve_route(request: &RoutingRequest) -> Result<RoutingDecision, ProjectionError> {
    if request.schema_version != 1 {
        return Err(ProjectionError::new(
            "hive.routing-invalid",
            "routing request schema_version must be 1",
        ));
    }
    let fallback_action = request.explicit_action.unwrap_or(LogicalAction::RunWork);

    // Explicit direct/plain intent is the highest-precedence no-workflow lane.
    let mut resolved = if request.plain_quick_answer {
        decision(
            Route::Direct,
            LogicalAction::AnswerSimpleQuestion,
            None,
            None,
            None,
            None,
        )
    } else {
        resolve_non_plain_route(request, fallback_action)?
    };
    // Ambiguity does not replace an authorized work request with prompt authoring.
    resolved.refine_suggestion = should_suggest_refinement(request, &resolved);
    if request.workflow_override == Some(WorkflowOverride::SimpleContinuation) {
        resolved.workflow_route = Some(WorkflowRoute::Simple);
    }
    resolved.workflow_override = request.workflow_override;
    Ok(resolved)
}

fn should_suggest_refinement(request: &RoutingRequest, resolved: &RoutingDecision) -> bool {
    matches!(
        request.prompt_quality,
        PromptQuality::Ambiguous | PromptQuality::MissingCoreDetails
    ) && !request.plain_quick_answer
        && !request.simple_question
        && resolved.route == Route::HostNative
        && resolved.logical_action == LogicalAction::RunWork
        && resolved.selected_skill.is_none()
        && resolved.load_skill_bodies.is_empty()
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

fn resolve_non_plain_route(
    request: &RoutingRequest,
    fallback_action: LogicalAction,
) -> Result<RoutingDecision, ProjectionError> {
    if let Some(skill) = request.explicit_skill.as_deref() {
        validate_routing_skill_name(skill)?;
    }
    let explicit_refinement_requested = request.explicit_action
        == Some(LogicalAction::RefinePrompt)
        || request.explicit_skill.as_deref() == Some("prompt-refine");
    if explicit_refinement_requested
        && request.refine_mode == Some(RefineMode::RefineAndRun)
        && !request.explicit_run_intent
    {
        return Ok(decision(
            Route::Blocked,
            LogicalAction::RefinePrompt,
            None,
            None,
            None,
            None,
        ));
    }
    if request.explicit_action == Some(LogicalAction::RefinePrompt)
        && request.explicit_skill.is_none()
    {
        return resolve_hive_skill(
            request,
            "prompt-refine",
            LogicalAction::RefinePrompt,
            Route::HiveSkill,
        );
    }

    if let Some(explicit) = resolve_explicit_skill(request, fallback_action)? {
        return Ok(explicit);
    }

    if let Some(simple_question) = resolve_simple_question_route(request)? {
        return Ok(simple_question);
    }

    if let Some(external) = request
        .external_candidate
        .as_ref()
        .filter(|candidate| candidate.compatible && candidate.explicit_selection)
    {
        validate_skill_name(&external.name)?;
        if external_provider_matches_host(external.provided_by, request.host) {
            return Ok(decision(
                Route::ExternalSkill,
                fallback_action,
                Some(external.name.clone()),
                Some(route_provider(external.provided_by)),
                refinement_mode(fallback_action, request),
                None,
            ));
        }
    }

    if let Some(workflow) = resolve_autonomous_workflow_route(request)? {
        return Ok(workflow);
    }

    if let Some(skill) = request.hive_candidate.as_deref() {
        validate_skill_name(skill)?;
        let action = action_for_skill(skill).unwrap_or(fallback_action);
        if action == LogicalAction::RefinePrompt
            && request.refine_mode == Some(RefineMode::RefineAndRun)
            && !request.explicit_run_intent
        {
            return Ok(decision(
                Route::Blocked,
                LogicalAction::RefinePrompt,
                None,
                None,
                None,
                None,
            ));
        }
        return resolve_hive_skill(request, skill, action, Route::HiveSkill);
    }

    Ok(decision(
        Route::HostNative,
        fallback_action,
        None,
        Some(RouteProvider::HostNative),
        refinement_mode(fallback_action, request),
        None,
    ))
}

fn resolve_autonomous_workflow_route(
    request: &RoutingRequest,
) -> Result<Option<RoutingDecision>, ProjectionError> {
    if request.explicit_action != Some(LogicalAction::RunWork) && request.explicit_action.is_some()
    {
        return Ok(None);
    }
    if request.simple_question
        || request.workflow_override == Some(WorkflowOverride::SimpleContinuation)
    {
        return Ok(None);
    }
    let explicit = request.workflow_override == Some(WorkflowOverride::AutonomousWorkflow);
    let signals = normalized_workflow_signals(&request.workflow_signals)?;
    if !explicit && signals.len() < 2 {
        return Ok(None);
    }
    let mut result = resolve_hive_skill(
        request,
        "autonomous-workflow",
        LogicalAction::RunWork,
        Route::HiveSkill,
    )?;
    result.workflow_reason_codes = signals;
    result.workflow_route = Some(if result.route == Route::HiveSkill {
        WorkflowRoute::AutonomousWorkflow
    } else {
        WorkflowRoute::RequiredButUnsupported
    });
    Ok(Some(result))
}

fn normalized_workflow_signals(
    signals: &[WorkflowSignal],
) -> Result<Vec<WorkflowSignal>, ProjectionError> {
    let mut values = signals.to_vec();
    values.sort_by_key(|value| match value {
        WorkflowSignal::DependencyGraph => 0,
        WorkflowSignal::IntermediateEvidence => 1,
        WorkflowSignal::BoundedRetry => 2,
        WorkflowSignal::IndependentVerifier => 3,
        WorkflowSignal::TopologySteering => 4,
        WorkflowSignal::ExactRecovery => 5,
    });
    values.dedup();
    if values.len() != signals.len() {
        return Err(ProjectionError::new(
            "hive.routing-invalid",
            "workflow signals must be unique",
        ));
    }
    Ok(values)
}

fn resolve_simple_question_route(
    request: &RoutingRequest,
) -> Result<Option<RoutingDecision>, ProjectionError> {
    // An explicit simple action also enters the isolation gate.
    if request.explicit_action != Some(LogicalAction::AnswerSimpleQuestion)
        && (request.explicit_action.is_some() || !request.simple_question)
    {
        return Ok(None);
    }
    if request.project_context_required {
        return Ok(Some(decision(
            Route::Blocked,
            LogicalAction::AnswerSimpleQuestion,
            None,
            None,
            None,
            Some(LogicalAction::RunWork),
        )));
    }
    Ok(Some(resolve_hive_skill(
        request,
        "quick-answer",
        LogicalAction::AnswerSimpleQuestion,
        Route::SimpleQuestion,
    )?))
}

fn resolve_explicit_skill(
    request: &RoutingRequest,
    fallback_action: LogicalAction,
) -> Result<Option<RoutingDecision>, ProjectionError> {
    let Some(requested) = request.explicit_skill.as_deref() else {
        return Ok(None);
    };
    let provider = explicit_skill_provider(requested, request.host)?;
    if provider == RouteProvider::Hive {
        // A retired built-in name routes to its replacement and reports the old name once.
        let replacement = retired_builtin_skill_names()?.get(requested).cloned();
        let skill = replacement.as_deref().unwrap_or(requested);
        let action = action_for_skill(skill).unwrap_or(fallback_action);
        let mut result = resolve_hive_skill(request, skill, action, Route::HiveSkill)?;
        if replacement.is_some() {
            result.renamed_from = Some(requested.to_owned());
        }
        return Ok(Some(result));
    }
    let skill = requested;
    let action = action_for_skill(skill).unwrap_or(fallback_action);
    let route = match provider {
        RouteProvider::Omx | RouteProvider::Omc => Route::ExternalSkill,
        RouteProvider::Hive => unreachable!("Hive Skills return above"),
        RouteProvider::HostNative => Route::HostNative,
    };
    Ok(Some(decision(
        route,
        action,
        Some(skill.to_owned()),
        Some(provider),
        refinement_mode(action, request),
        None,
    )))
}

fn resolve_hive_skill(
    request: &RoutingRequest,
    skill: &str,
    action: LogicalAction,
    route: Route,
) -> Result<RoutingDecision, ProjectionError> {
    if !validate_active_hive_skill(request, skill)? {
        return Ok(decision(Route::Blocked, action, None, None, None, None));
    }
    Ok(decision(
        route,
        action,
        Some(skill.to_owned()),
        Some(RouteProvider::Hive),
        refinement_mode(action, request),
        None,
    ))
}

fn validate_active_hive_skill(
    request: &RoutingRequest,
    skill: &str,
) -> Result<bool, ProjectionError> {
    let mut matching = request
        .active_hive_skills
        .iter()
        .filter(|proof| proof.name == skill);
    let Some(proof) = matching.next() else {
        return Ok(false);
    };
    if matching.next().is_some() {
        return Err(routing_proof_invalid(format!(
            "active Hive Skill proof is duplicated: {skill}"
        )));
    }

    validate_skill_name(&proof.name).map_err(|error| routing_proof_invalid(error.to_string()))?;
    match proof.source_type {
        SkillSourceType::BuiltIn => validate_builtin_routing_proof(proof)?,
        SkillSourceType::ApprovedOptional => validate_optional_routing_proof(proof)?,
    }
    Ok(true)
}

fn validate_builtin_routing_proof(proof: &ActiveHiveSkillProof) -> Result<(), ProjectionError> {
    let catalog = embedded_catalog()?;
    let entry = catalog
        .skills
        .iter()
        .find(|entry| entry.name == proof.name && entry.availability == Availability::Implemented)
        .ok_or_else(|| {
            routing_proof_invalid(format!(
                "built-in Skill is not implemented in the embedded catalog: {}",
                proof.name
            ))
        })?;
    let source = embedded_skill_source(&proof.name).ok_or_else(|| {
        routing_proof_invalid(format!(
            "built-in Skill has no embedded source: {}",
            proof.name
        ))
    })?;
    if proof.content_digest != sha256_digest(source)
        || proof.side_effect_class != entry.side_effect_class
        || proof.capabilities != entry.capabilities
        || proof.consent_digest.is_some()
        || proof.consent.is_some()
    {
        return Err(routing_proof_invalid(format!(
            "built-in active Skill proof does not match embedded metadata: {}",
            proof.name
        )));
    }
    Ok(())
}

fn validate_optional_routing_proof(proof: &ActiveHiveSkillProof) -> Result<(), ProjectionError> {
    if embedded_catalog()?
        .skills
        .iter()
        .any(|entry| entry.name == proof.name)
    {
        return Err(routing_proof_invalid(format!(
            "approved optional Skill collides with the embedded catalog: {}",
            proof.name
        )));
    }
    let consent = proof.consent.as_ref().ok_or_else(|| {
        routing_proof_invalid("approved optional Skill proof has no exact consent evidence")
    })?;
    validate_routing_consent(consent)?;
    if consent.name != proof.name
        || consent.content_digest != proof.content_digest
        || proof.capabilities != consent.approved_capabilities
        || proof.side_effect_class != side_effect_class_for_capabilities(&proof.capabilities)
        || proof.consent_digest.as_deref() != Some(consent.consent_digest.as_str())
    {
        return Err(routing_proof_invalid(
            "approved optional Skill proof does not match its exact consent evidence",
        ));
    }
    Ok(())
}

fn validate_routing_consent(consent: &OptionalSkillConsent) -> Result<(), ProjectionError> {
    if consent.consent_version != 1 {
        return Err(routing_proof_invalid("consent_version must be 1"));
    }
    validate_skill_name(&consent.name).map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_local_source_locator(&consent.source)
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_sha256(&consent.revision, "revision")
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_sha256(&consent.content_digest, "content_digest")
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_sha256(&consent.consent_digest, "consent_digest")
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_utc_seconds(&consent.approved_at)
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_sorted_unique(&consent.requested_capabilities, "requested capabilities")
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    validate_sorted_unique(&consent.approved_capabilities, "approved capabilities")
        .map_err(|error| routing_proof_invalid(error.to_string()))?;
    if consent.requested_capabilities != consent.approved_capabilities
        || consent.revision != consent.content_digest
    {
        return Err(routing_proof_invalid(
            "approved optional routing proof requires an exact immutable capability grant",
        ));
    }
    let canonical =
        serde_json_canonicalizer::to_vec(&consent_payload(consent)).map_err(|error| {
            routing_proof_invalid(format!("consent payload canonicalization failed: {error}"))
        })?;
    if consent.consent_digest != sha256_digest(&canonical) {
        return Err(routing_proof_invalid(
            "approved optional routing proof has a forged consent digest",
        ));
    }
    Ok(())
}

fn routing_proof_invalid(message: impl Into<String>) -> ProjectionError {
    ProjectionError::new("hive.routing-proof-invalid", message)
}

fn decision(
    route: Route,
    logical_action: LogicalAction,
    selected_skill: Option<String>,
    provided_by: Option<RouteProvider>,
    mode: Option<RefineMode>,
    next_action: Option<LogicalAction>,
) -> RoutingDecision {
    let load_skill_bodies = selected_skill.iter().cloned().collect();
    RoutingDecision {
        schema_version: 1,
        route,
        logical_action,
        selected_skill,
        provided_by,
        mode,
        load_skill_bodies,
        next_action,
        refine_suggestion: false,
        workflow_route: None,
        workflow_reason_codes: Vec::new(),
        workflow_override: None,
        renamed_from: None,
    }
}

fn refinement_mode(action: LogicalAction, request: &RoutingRequest) -> Option<RefineMode> {
    if action != LogicalAction::RefinePrompt {
        return None;
    }
    let mode = request.refine_mode.unwrap_or(RefineMode::RefineOnly);
    Some(mode)
}

fn action_for_skill(skill: &str) -> Option<LogicalAction> {
    match skill {
        "quick-answer" => Some(LogicalAction::AnswerSimpleQuestion),
        "prompt-refine" => Some(LogicalAction::RefinePrompt),
        "knowledge-capture" | "knowledge-manage" => Some(LogicalAction::IngestKnowledge),
        "knowledge-recall" => Some(LogicalAction::QueryKnowledge),
        "ai-slop-cleaner"
        | "design-curate"
        | "humanize-kor"
        | "research-best-practices"
        | "autonomous-workflow"
        | "orchestrator"
        | "orchestrator-cloud"
        | "overclock"
        | "wrap-up"
        | "usage-monitor"
        | "ship"
        | "amend-directive" => Some(LogicalAction::RunWork),
        "product-update" | "project-transition" | "project-refresh" => {
            Some(LogicalAction::UpdateHarness)
        }
        _ => None,
    }
}

fn explicit_skill_provider(skill: &str, host: Host) -> Result<RouteProvider, ProjectionError> {
    if let Some((namespace, _)) = skill.split_once(':') {
        return match (namespace, host) {
            ("omx", Host::Codex) => Ok(RouteProvider::Omx),
            ("omc", Host::Claude) => Ok(RouteProvider::Omc),
            ("omx" | "omc", _) => Err(ProjectionError::new(
                "hive.routing-unsupported",
                "explicit external Skill namespace is incompatible with the active host",
            )),
            _ => Err(ProjectionError::new(
                "hive.routing-invalid",
                "unknown explicit Skill provider namespace",
            )),
        };
    }
    Ok(RouteProvider::Hive)
}

fn external_provider_matches_host(provider: ExternalProvider, host: Host) -> bool {
    matches!(
        (provider, host),
        (ExternalProvider::Omx, Host::Codex) | (ExternalProvider::Omc, Host::Claude)
    )
}

const fn route_provider(provider: ExternalProvider) -> RouteProvider {
    match provider {
        ExternalProvider::Omx => RouteProvider::Omx,
        ExternalProvider::Omc => RouteProvider::Omc,
    }
}

/// Fields whose exact text locators must survive prompt refinement.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preservation {
    pub must: Vec<String>,
    pub must_not: Vec<String>,
    pub scope: Vec<String>,
    pub target_output: Vec<String>,
    pub user_authority: Vec<String>,
    pub tone: Vec<String>,
    pub tool_provider_selection: Vec<String>,
}

/// Provider-neutral prompt refinement input.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptRefinementInput {
    pub schema_version: u32,
    pub original_prompt: String,
    pub target_agent: Option<String>,
    pub target_host: Option<Host>,
    pub mode: RefineMode,
    pub explicit_run_intent: bool,
    pub sufficiently_specific: bool,
    pub project_grounding: bool,
    pub preserve: Preservation,
}

/// Side effects that a pure refinement envelope must never perform.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct RefinementSideEffects {
    pub project_write: bool,
    pub network: bool,
    pub subagent: bool,
    pub memory_capture: bool,
    pub run_creation: bool,
    pub model_execution: bool,
}

/// Lifecycle state returned after a refinement envelope passes validation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PromptRefinementState {
    /// The result is presentation-only until an exact follow-up approval.
    AwaitingApproval,
    /// Same-request explicit `--run` or a validated exact approval permits host handoff.
    Authorized,
}

/// Digest-bound result state that a host can use without retaining the raw prompt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptRefinementLifecycle {
    pub schema_version: u32,
    pub state: PromptRefinementState,
    pub refined_prompt_digest: String,
    pub target_host: Option<Host>,
    pub execution_authorized: bool,
    pub side_effects: RefinementSideEffects,
}

/// Candidate prompt refinement output to validate before returning.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptRefinementResult {
    pub schema_version: u32,
    pub mode: RefineMode,
    pub original_prompt: String,
    pub intent_summary: String,
    pub assumptions: Vec<String>,
    pub unresolved_items: Vec<String>,
    pub required_question: Option<String>,
    pub preserved: Preservation,
    pub refined_prompt: String,
    pub project_reads: Vec<String>,
    pub execution_authorized: bool,
    pub side_effects: RefinementSideEffects,
}

/// Validates a `prompt-refine` envelope without refining or executing it.
///
/// # Errors
///
/// Returns an error when the envelope changes meaning or authority, exceeds the
/// growth budget, uses unapproved provider syntax, or implies hidden execution
/// or another side effect.
pub fn validate_prompt_refinement(
    input: &PromptRefinementInput,
    result: &PromptRefinementResult,
) -> Result<(), ProjectionError> {
    if input.schema_version != 1 || result.schema_version != 1 {
        return Err(refinement_invalid("schema_version must be 1"));
    }
    if input.original_prompt.is_empty()
        || result.original_prompt != input.original_prompt
        || result.intent_summary.trim().is_empty()
        || result.refined_prompt.trim().is_empty()
    {
        return Err(refinement_invalid(
            "original prompt must remain immutable and output text must be non-empty",
        ));
    }
    if input.mode != result.mode {
        return Err(refinement_invalid(
            "result mode differs from requested mode",
        ));
    }
    if input.mode == RefineMode::RefineAndRun && !input.explicit_run_intent {
        return Err(ProjectionError::new(
            "hive.refine-run-not-authorized",
            "refine-and-run requires explicit run intent",
        ));
    }
    let should_authorize = input.mode == RefineMode::RefineAndRun && input.explicit_run_intent;
    if result.execution_authorized != should_authorize {
        return Err(ProjectionError::new(
            "hive.refine-run-not-authorized",
            "execution authorization does not match explicit run intent",
        ));
    }
    if any_side_effect(&result.side_effects) {
        return Err(refinement_invalid(
            "prompt refinement validation cannot perform execution or side effects",
        ));
    }
    if input.preserve != result.preserved {
        return Err(ProjectionError::new(
            "hive.prompt-meaning-drift",
            "preservation fields differ from the normalized original",
        ));
    }
    validate_preservation(&input.preserve, &result.refined_prompt)?;
    validate_unique(&result.assumptions, "assumptions")?;
    validate_unique(&result.unresolved_items, "unresolved items")?;
    validate_unique(&result.project_reads, "project reads")?;
    if !input.project_grounding && !result.project_reads.is_empty() {
        return Err(refinement_invalid(
            "project reads require explicit project grounding",
        ));
    }
    for path in &result.project_reads {
        validate_project_relative_path(path)?;
    }
    if result.required_question.is_some() && result.unresolved_items.is_empty() {
        return Err(refinement_invalid(
            "a required question must correspond to an unresolved item",
        ));
    }
    let question_count = result
        .required_question
        .as_deref()
        .map_or(0, |question| question.matches('?').count())
        .max(
            result
                .unresolved_items
                .iter()
                .filter(|item| item.starts_with("Question:"))
                .count(),
        );
    if question_count > 1 {
        return Err(refinement_invalid(
            "prompt refinement may ask at most one required question at a time",
        ));
    }
    if input.target_host.is_none() && contains_provider_specific_syntax(&result.refined_prompt) {
        return Err(ProjectionError::new(
            "hive.prompt-provider-syntax-forbidden",
            "provider-specific syntax requires an explicit target host",
        ));
    }
    if input.sufficiently_specific {
        let original_chars = input.original_prompt.chars().count();
        let additive_budget = original_chars.saturating_add(700);
        let proportional_budget = original_chars.saturating_mul(3).saturating_add(1) / 2;
        let maximum = additive_budget.max(proportional_budget);
        if result.refined_prompt.chars().count() > maximum {
            return Err(refinement_invalid(
                "an already-specific prompt was expanded beyond the refinement budget",
            ));
        }
    }
    Ok(())
}

/// Build the exact state emitted after a successful refinement validation.
#[must_use]
pub fn prompt_refinement_lifecycle(
    input: &PromptRefinementInput,
    result: &PromptRefinementResult,
) -> PromptRefinementLifecycle {
    PromptRefinementLifecycle {
        schema_version: 1,
        state: if result.execution_authorized {
            PromptRefinementState::Authorized
        } else {
            PromptRefinementState::AwaitingApproval
        },
        refined_prompt_digest: sha256_digest(result.refined_prompt.as_bytes()),
        target_host: input.target_host,
        execution_authorized: result.execution_authorized,
        side_effects: result.side_effects.clone(),
    }
}

fn validate_preservation(
    preservation: &Preservation,
    refined_prompt: &str,
) -> Result<(), ProjectionError> {
    let normalized_refined = refined_prompt.to_lowercase();
    let fields = [
        ("must", &preservation.must),
        ("must-not", &preservation.must_not),
        ("scope", &preservation.scope),
        ("target output", &preservation.target_output),
        ("user authority", &preservation.user_authority),
        ("tone", &preservation.tone),
        (
            "tool/provider selection",
            &preservation.tool_provider_selection,
        ),
    ];
    for (kind, locators) in fields {
        validate_unique(locators, kind)?;
        for locator in locators {
            if !normalized_refined.contains(&locator.to_lowercase()) {
                return Err(ProjectionError::new(
                    "hive.prompt-meaning-drift",
                    format!("{kind} locator is absent from refined prompt: {locator}"),
                ));
            }
        }
    }
    Ok(())
}

fn any_side_effect(side_effects: &RefinementSideEffects) -> bool {
    side_effects.project_write
        || side_effects.network
        || side_effects.subagent
        || side_effects.memory_capture
        || side_effects.run_creation
        || side_effects.model_execution
}

fn contains_provider_specific_syntax(text: &str) -> bool {
    let normalized = text.to_ascii_lowercase();
    [
        ".codex/",
        ".claude/",
        ".agents/",
        ".gemini/",
        ".agent/",
        "$skill",
        "/skill",
        "omx ",
        "omc ",
        "codex ",
        "claude ",
        "antigravity ",
        "agy ",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn refinement_invalid(message: impl Into<String>) -> ProjectionError {
    ProjectionError::new("hive.prompt-refinement-invalid", message)
}

fn validate_project_relative_path(path: &str) -> Result<(), ProjectionError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || has_windows_drive_prefix(path)
        || path.split(['/', '\\']).any(|component| component == "..")
    {
        return Err(refinement_invalid(
            "project read locator must be a safe project-relative path",
        ));
    }
    Ok(())
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn validate_routing_skill_name(name: &str) -> Result<(), ProjectionError> {
    let mut parts = name.split(':');
    let first = parts.next().unwrap_or_default();
    let second = parts.next();
    if parts.next().is_some() {
        return Err(ProjectionError::new(
            "hive.routing-invalid",
            "Skill name contains more than one provider namespace",
        ));
    }
    match second {
        Some(skill) if matches!(first, "omx" | "omc") => validate_skill_name(skill),
        Some(_) => Err(ProjectionError::new(
            "hive.routing-invalid",
            "unknown Skill provider namespace",
        )),
        None => validate_skill_name(first),
    }
}

fn validate_skill_name(name: &str) -> Result<(), ProjectionError> {
    let valid = (2..=63).contains(&name.len())
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if !valid {
        return Err(ProjectionError::new(
            "hive.skill-name-invalid",
            format!("invalid Skill name: {name}"),
        ));
    }
    Ok(())
}

fn validate_sha256(value: &str, field: &str) -> Result<(), ProjectionError> {
    let valid = value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !valid {
        return Err(optional_inert(format!("{field} is not a SHA-256 digest")));
    }
    Ok(())
}

fn validate_history_digest(value: &str) -> Result<(), ProjectionError> {
    let valid = value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !valid {
        return Err(ProjectionError::new(
            "hive.skill-history-invalid",
            "historical built-in content_digest is not a SHA-256 digest",
        ));
    }
    Ok(())
}

fn validate_utc_seconds(value: &str) -> Result<(), ProjectionError> {
    let bytes = value.as_bytes();
    let separators = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'Z'),
    ];
    let separators_valid = bytes.len() == 20
        && separators
            .iter()
            .all(|(index, expected)| bytes.get(*index) == Some(expected));
    let digits_valid = bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| matches!(index, 4 | 7 | 10 | 13 | 16 | 19) || byte.is_ascii_digit());
    let component = |start: usize, end: usize| {
        value
            .get(start..end)
            .and_then(|part| part.parse::<u32>().ok())
    };
    let ranges_valid = matches!(component(5, 7), Some(1..=12))
        && matches!(component(8, 10), Some(1..=31))
        && matches!(component(11, 13), Some(0..=23))
        && matches!(component(14, 16), Some(0..=59))
        && matches!(component(17, 19), Some(0..=59));
    if !separators_valid || !digits_valid || !ranges_valid {
        return Err(optional_inert("approved_at must use UTC seconds precision"));
    }
    Ok(())
}

fn validate_sorted_unique<T: Ord>(values: &[T], field: &str) -> Result<(), ProjectionError> {
    if values.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ProjectionError::new(
            "hive.normalized-input-invalid",
            format!("{field} must be lexicographically sorted and unique"),
        ));
    }
    Ok(())
}

fn validate_unique<T: Ord>(values: &[T], field: &str) -> Result<(), ProjectionError> {
    let unique = values.iter().collect::<BTreeSet<_>>();
    if unique.len() != values.len() {
        return Err(ProjectionError::new(
            "hive.normalized-input-invalid",
            format!("{field} must not contain duplicates"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_individual_choice_follows_the_renames_and_never_gains_a_skill() {
        let names = [
            "project-setup",
            "knowledge-recall",
            "verified-workflow",
            "run-checkpoint",
            "run-handoff",
            "run-resume",
            "judge-evidence",
            "made-up-skill",
        ]
        .map(str::to_owned);
        let mapping = map_individual_skill_selection(&names).unwrap();
        assert_eq!(
            mapping.selected,
            [
                "project-setup",
                "knowledge-recall",
                "autonomous-workflow",
                "athena",
                "advisor"
            ]
        );
        assert_eq!(
            mapping.renamed,
            [
                ("verified-workflow", "autonomous-workflow"),
                ("run-checkpoint", "athena"),
                ("run-handoff", "athena"),
                ("run-resume", "athena"),
                ("judge-evidence", "advisor"),
            ]
            .map(|(old, new)| (old.to_owned(), new.to_owned()))
        );
        assert_eq!(mapping.dropped.len(), 1);
        assert_eq!(mapping.dropped[0].0, "made-up-skill");
    }

    fn routing_request() -> RoutingRequest {
        RoutingRequest {
            schema_version: 1,
            host: Host::Codex,
            explicit_action: Some(LogicalAction::RunWork),
            explicit_skill: None,
            plain_quick_answer: false,
            simple_question: false,
            project_context_required: false,
            external_candidate: None,
            hive_candidate: None,
            active_hive_skills: Vec::new(),
            refine_mode: None,
            explicit_run_intent: false,
            prompt_quality: PromptQuality::Sufficient,
            workflow_signals: Vec::new(),
            workflow_override: None,
        }
    }

    #[test]
    fn ambiguous_host_native_work_preserves_execution_without_loading_refinement() {
        let mut request = routing_request();
        request.explicit_action = None;
        request.prompt_quality = PromptQuality::Ambiguous;
        request.active_hive_skills = vec![builtin_proof("prompt-refine")];

        let resolved = resolve_route(&request).expect("routing succeeds");

        assert_eq!(resolved.route, Route::HostNative);
        assert_eq!(resolved.logical_action, LogicalAction::RunWork);
        assert!(resolved.refine_suggestion);
        assert!(resolved.selected_skill.is_none());
        assert_eq!(resolved.load_skill_bodies.len(), 0);
        assert!(resolved.mode.is_none());
    }

    #[test]
    fn retired_verified_workflow_name_routes_to_autonomous_workflow_with_notice() {
        let mut request = routing_request();
        request.explicit_skill = Some("verified-workflow".to_owned());
        request.active_hive_skills = vec![builtin_proof("autonomous-workflow")];
        let result = resolve_route(&request).expect("route");
        assert_eq!(result.route, Route::HiveSkill);
        assert_eq!(
            result.selected_skill.as_deref(),
            Some("autonomous-workflow")
        );
        assert_eq!(result.renamed_from.as_deref(), Some("verified-workflow"));

        request.explicit_skill = Some("autonomous-workflow".to_owned());
        assert_eq!(resolve_route(&request).expect("route").renamed_from, None);
    }

    #[test]
    fn complex_work_automatically_selects_autonomous_workflow() {
        let mut request = routing_request();
        request.active_hive_skills = vec![builtin_proof("autonomous-workflow")];
        request.workflow_signals = vec![
            WorkflowSignal::DependencyGraph,
            WorkflowSignal::IndependentVerifier,
        ];

        let resolved = resolve_route(&request).expect("routing succeeds");

        assert_eq!(resolved.route, Route::HiveSkill);
        assert_eq!(
            resolved.selected_skill.as_deref(),
            Some("autonomous-workflow")
        );
        assert_eq!(
            resolved.workflow_route,
            Some(WorkflowRoute::AutonomousWorkflow)
        );
        assert_eq!(
            resolved.workflow_reason_codes,
            [
                WorkflowSignal::DependencyGraph,
                WorkflowSignal::IndependentVerifier
            ]
        );
    }

    #[test]
    fn simple_continuation_override_prevents_autonomous_workflow_routing() {
        let mut request = routing_request();
        request.active_hive_skills = vec![builtin_proof("autonomous-workflow")];
        request.workflow_signals = vec![
            WorkflowSignal::DependencyGraph,
            WorkflowSignal::IndependentVerifier,
        ];
        request.workflow_override = Some(WorkflowOverride::SimpleContinuation);

        let resolved = resolve_route(&request).expect("routing succeeds");

        assert_eq!(resolved.route, Route::HostNative);
        assert_eq!(resolved.workflow_route, Some(WorkflowRoute::Simple));
        assert_eq!(resolved.load_skill_bodies.len(), 0);
    }

    #[test]
    fn no_retry_override_is_preserved_for_autonomous_workflow() {
        let mut request = routing_request();
        request.active_hive_skills = vec![builtin_proof("autonomous-workflow")];
        request.workflow_signals = vec![
            WorkflowSignal::DependencyGraph,
            WorkflowSignal::IndependentVerifier,
        ];
        request.workflow_override = Some(WorkflowOverride::NoRetry);

        let resolved = resolve_route(&request).expect("routing succeeds");

        assert_eq!(
            resolved.selected_skill.as_deref(),
            Some("autonomous-workflow")
        );
        assert_eq!(resolved.workflow_override, Some(WorkflowOverride::NoRetry));
    }

    #[test]
    fn complex_work_without_active_autonomous_workflow_is_blocked() {
        let mut request = routing_request();
        request.workflow_signals = vec![
            WorkflowSignal::DependencyGraph,
            WorkflowSignal::IndependentVerifier,
        ];

        let resolved = resolve_route(&request).expect("routing succeeds");

        assert_eq!(resolved.route, Route::Blocked);
        assert_eq!(
            resolved.workflow_route,
            Some(WorkflowRoute::RequiredButUnsupported)
        );
    }

    #[test]
    fn clear_work_and_simple_questions_never_automatically_refine() {
        let clear = resolve_route(&routing_request()).expect("clear work routes");
        assert!(!clear.refine_suggestion);
        assert_eq!(clear.route, Route::HostNative);

        let mut simple = routing_request();
        simple.explicit_action = Some(LogicalAction::AnswerSimpleQuestion);
        simple.simple_question = true;
        simple.prompt_quality = PromptQuality::MissingCoreDetails;
        simple.hive_candidate = Some("quick-answer".to_owned());
        simple.active_hive_skills = vec![builtin_proof("quick-answer")];
        let simple = resolve_route(&simple).expect("simple question routes");
        assert!(!simple.refine_suggestion);
        assert_eq!(simple.route, Route::SimpleQuestion);
    }

    #[test]
    fn explicit_refinement_action_loads_the_hive_skill_without_a_host_candidate() {
        let mut request = routing_request();
        request.explicit_action = Some(LogicalAction::RefinePrompt);
        request.active_hive_skills = vec![builtin_proof("prompt-refine")];

        let resolved = resolve_route(&request).expect("explicit refine route");

        assert_eq!(resolved.route, Route::HiveSkill);
        assert_eq!(resolved.selected_skill.as_deref(), Some("prompt-refine"));
        assert_eq!(resolved.mode, Some(RefineMode::RefineOnly));
    }

    fn builtin_proof(name: &str) -> ActiveHiveSkillProof {
        let catalog = embedded_catalog().expect("embedded catalog");
        let entry = catalog
            .skills
            .iter()
            .find(|entry| entry.name == name)
            .expect("built-in catalog entry");
        ActiveHiveSkillProof {
            name: name.to_owned(),
            source_type: SkillSourceType::BuiltIn,
            content_digest: sha256_digest(
                embedded_skill_source(name).expect("embedded Skill source"),
            ),
            side_effect_class: entry.side_effect_class,
            capabilities: entry.capabilities.clone(),
            consent_digest: None,
            consent: None,
        }
    }

    fn preservation() -> Preservation {
        Preservation {
            must: vec!["Run cargo test".to_owned()],
            must_not: vec!["Do not add dependencies".to_owned()],
            scope: vec!["src/config.rs".to_owned()],
            target_output: vec!["Return changed files".to_owned()],
            user_authority: vec!["Stop before changing the public API".to_owned()],
            tone: Vec::new(),
            tool_provider_selection: Vec::new(),
        }
    }

    fn refinement_input() -> PromptRefinementInput {
        PromptRefinementInput {
            schema_version: 1,
            original_prompt: "Improve these instructions.".to_owned(),
            target_agent: None,
            target_host: None,
            mode: RefineMode::RefineOnly,
            explicit_run_intent: false,
            sufficiently_specific: false,
            project_grounding: false,
            preserve: preservation(),
        }
    }

    fn refinement_result() -> PromptRefinementResult {
        PromptRefinementResult {
            schema_version: 1,
            mode: RefineMode::RefineOnly,
            original_prompt: "Improve these instructions.".to_owned(),
            intent_summary: "Produce safe implementation instructions.".to_owned(),
            assumptions: Vec::new(),
            unresolved_items: Vec::new(),
            required_question: None,
            preserved: preservation(),
            refined_prompt: [
                "Goal",
                "Update src/config.rs.",
                "Constraints and prohibited actions",
                "Do not add dependencies.",
                "Acceptance and verification",
                "Run cargo test.",
                "Output contract",
                "Return changed files.",
                "Stop, blocker, and escalation conditions",
                "Stop before changing the public API.",
            ]
            .join("\n"),
            project_reads: Vec::new(),
            execution_authorized: false,
            side_effects: RefinementSideEffects {
                project_write: false,
                network: false,
                subagent: false,
                memory_capture: false,
                run_creation: false,
                model_execution: false,
            },
        }
    }

    fn optional_source() -> OptionalSkillSource {
        let skill_md = br"---
name: local-inspect
description: Inspect one local file without changing it.
---

# Local Inspect
"
        .to_vec();
        let digest = sha256_digest(&skill_md);
        let mut consent = OptionalSkillConsent {
            consent_version: 1,
            name: "local-inspect".to_owned(),
            source: "path:vendor-skills/local-inspect/SKILL.md".to_owned(),
            revision: digest.clone(),
            content_digest: digest,
            requested_capabilities: vec![Capability::FilesystemRead],
            approved_capabilities: vec![Capability::FilesystemRead],
            approved_at: "2026-07-24T00:00:00Z".to_owned(),
            consent_digest: String::new(),
        };
        consent.consent_digest = sha256_digest(
            &serde_json_canonicalizer::to_vec(&consent_payload(&consent))
                .expect("canonical consent"),
        );
        OptionalSkillSource {
            source_locator: consent.source.clone(),
            consent,
            skill_md,
        }
    }

    fn approved_optional_proof(source: &OptionalSkillSource) -> ActiveHiveSkillProof {
        ActiveHiveSkillProof {
            name: source.consent.name.clone(),
            source_type: SkillSourceType::ApprovedOptional,
            content_digest: source.consent.content_digest.clone(),
            side_effect_class: SideEffectClass::ReadOnly,
            capabilities: source.consent.approved_capabilities.clone(),
            consent_digest: Some(source.consent.consent_digest.clone()),
            consent: Some(source.consent.clone()),
        }
    }

    #[test]
    fn compiles_exact_builtins_to_each_host_root_deterministically() {
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            let first = compile_projection(host, &[]).expect("projection");
            let second = compile_projection(host, &[]).expect("projection");
            assert_eq!(first, second);
            assert_eq!(first.active_skills.skills.len(), 33);
            // Vendored upstream files ride along with the Skills that use them.
            let upstream = upstream_resources::UPSTREAM_RESOURCES
                .iter()
                .filter(|(skill, _, _)| first.active_skills.skills.iter().any(|s| s.name == *skill))
                .count();
            let expected_file_count = upstream + if host == Host::Claude { 62 } else { 95 };
            assert_eq!(first.files.len(), expected_file_count);
            for skill in [
                "ai-slop-cleaner",
                "research-best-practices",
                "advisor",
                "knowledge-capture",
                "autonomous-workflow",
                "humanize-kor",
                "prompt-refine",
                "product-update",
                "usage-monitor",
                "knowledge-manage",
            ] {
                assert!(first
                    .files
                    .contains_key(&format!("{}/{skill}/SKILL.md", host.skill_root())));
            }
            // Hosts load every file named exactly SKILL.md under a Skill folder as a Skill, so
            // each Skill folder carries exactly one, at its top (OV170-079).
            let prefix = format!("{}/", host.skill_root());
            let nested: Vec<&String> = first
                .files
                .keys()
                .filter(|path| {
                    path.strip_prefix(&prefix).is_some_and(|rest| {
                        rest.ends_with("/SKILL.md") && rest.matches('/').count() != 1
                    })
                })
                .collect();
            assert!(nested.is_empty(), "{host:?}: {nested:?}");
        }
    }

    #[test]
    fn vendored_upstream_files_never_use_the_skill_file_name() {
        for (skill, relative, _) in upstream_resources::UPSTREAM_RESOURCES {
            assert_ne!(
                relative.rsplit('/').next(),
                Some("SKILL.md"),
                "{skill}/{relative}"
            );
        }
    }

    #[test]
    fn user_projection_contains_exact_caller_resolved_skill_selection() {
        let selected = vec![
            "user-setup".to_owned(),
            "product-update".to_owned(),
            "usage-monitor".to_owned(),
        ];

        let projection =
            compile_user_projection(Host::Codex, &selected, &[]).expect("user projection");

        let expected_files = BTreeSet::from([
            ".agents/skills/user-setup/SKILL.md",
            ".agents/skills/user-setup/agents/openai.yaml",
            ".agents/skills/user-setup/references/workflow.md",
            ".agents/skills/user-setup/references/questions.md",
            ".agents/skills/user-setup/references/reconfiguration.md",
            ".agents/skills/user-setup/references/recovery.md",
            ".agents/skills/user-setup/references/language.md",
            ".agents/skills/user-setup/scripts/resolve-hive.ps1",
            ".agents/skills/product-update/SKILL.md",
            ".agents/skills/product-update/agents/openai.yaml",
            ".agents/skills/usage-monitor/SKILL.md",
            ".agents/skills/usage-monitor/agents/openai.yaml",
            ".agents/skills/usage-monitor/references/control.md",
            ".agents/skills/usage-monitor/references/sensors.md",
            ".hive/config/active-skills.yml",
        ]);
        assert_eq!(
            projection
                .files
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            expected_files
        );
        assert_eq!(
            projection
                .active_skills
                .skills
                .iter()
                .map(|skill| skill.name.as_str())
                .collect::<Vec<_>>(),
            ["product-update", "usage-monitor", "user-setup"]
        );
        for (name, expected_implicit) in [
            ("user-setup", true),
            ("product-update", true),
            ("usage-monitor", true),
        ] {
            let metadata = std::str::from_utf8(
                projection
                    .files
                    .get(&format!(".agents/skills/{name}/agents/openai.yaml"))
                    .expect("selected Skill metadata"),
            )
            .expect("selected Skill metadata should be UTF-8");
            assert_eq!(
                metadata.contains("allow_implicit_invocation: true"),
                expected_implicit,
                "{name} user metadata policy"
            );
        }
    }

    #[test]
    fn project_refresh_discovery_supports_request_routing_on_each_surface() {
        let selected = vec!["product-update".to_owned(), "project-refresh".to_owned()];
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            for language in [DescriptorLanguage::En, DescriptorLanguage::Ko] {
                let user = compile_user_projection_localized(host, &selected, &[], language)
                    .expect("selected user refresh");
                let path = skill_path(host, "project-refresh");
                let body = &user.files[&path];
                assert_eq!(
                    user.active_skills
                        .skills
                        .iter()
                        .find(|skill| skill.name == "project-refresh")
                        .unwrap()
                        .content_digest,
                    sha256_digest(body)
                );
                let text = std::str::from_utf8(body).unwrap();
                assert!(text.contains("preview-only"));
                assert!(text.contains("not apply"));
                if host != Host::Claude {
                    if language == DescriptorLanguage::En {
                        assert_eq!(
                            user.files[&skill_metadata_path(host, "project-refresh")],
                            embedded_skill_metadata("project-refresh").unwrap()
                        );
                    }
                    let metadata: serde_yaml::Value = serde_yaml::from_slice(
                        &user.files[&skill_metadata_path(host, "project-refresh")],
                    )
                    .unwrap();
                    assert_eq!(
                        metadata["policy"]["allow_implicit_invocation"].as_bool(),
                        Some(true)
                    );
                    let project = compile_project_projection(host, &selected, &[]).unwrap();
                    let metadata: serde_yaml::Value = serde_yaml::from_slice(
                        &project.files[&skill_metadata_path(host, "project-refresh")],
                    )
                    .unwrap();
                    assert_eq!(
                        metadata["policy"]["allow_implicit_invocation"].as_bool(),
                        Some(true)
                    );
                }
            }
            let unselected =
                compile_user_projection(host, &["quick-answer".to_owned()], &[]).unwrap();
            assert!(!unselected
                .files
                .contains_key(&skill_path(host, "project-refresh")));
        }
    }

    #[test]
    fn setup_router_resources_are_complete_for_each_host() {
        let selected = vec!["user-setup".to_owned(), "project-setup".to_owned()];
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            let projection = compile_user_projection(host, &selected, &[]).expect("projection");
            for (relative, source) in user_setup_resources() {
                let path = format!("{}/user-setup/{relative}", host.skill_root());
                assert_eq!(projection.files.get(&path).map(Vec::as_slice), Some(source));
            }
            for resource in [
                "advanced-setup.md",
                "directive-recovery.md",
                "structured-choices.md",
            ] {
                let relative = format!("{}/project-setup/references/{resource}", host.skill_root());
                let source = std::fs::read(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../harness/skills/project-setup/references")
                        .join(resource),
                )
                .unwrap();
                assert_eq!(projection.files.get(&relative), Some(&source));
            }
            let other = compile_user_projection(host, &["quick-answer".to_owned()], &[])
                .expect("unrelated skill");
            assert!(!other.files.keys().any(|path| path.contains("/user-setup/")));
            assert!(!other
                .files
                .keys()
                .any(|path| path.contains("/project-setup/")));
        }
    }

    #[test]
    fn legacy_user_selection_emits_only_short_public_names() {
        let projection = compile_user_projection(
            Host::Codex,
            &[
                "setup-hive".to_owned(),
                "hive-knowledge-capture".to_owned(),
                "ai-slop-cleaner".to_owned(),
            ],
            &[],
        )
        .expect("legacy selection migration");

        let names = projection
            .active_skills
            .skills
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            ["ai-slop-cleaner", "knowledge-capture", "user-setup"]
        );
        assert!(projection
            .files
            .contains_key(".agents/skills/ai-slop-cleaner/SKILL.md"));
        assert!(!projection
            .files
            .contains_key(".agents/skills/code-polish/SKILL.md"));
    }

    #[test]
    fn retired_skill_name_ledger_resolves_every_old_name_to_a_current_id() {
        let catalog = embedded_catalog().expect("embedded catalog");
        let current = catalog
            .skills
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<BTreeSet<_>>();
        let retired = retired_builtin_skill_names().expect("retired name ledger");

        assert!(retired.len() >= 44);
        for (old_name, current_name) in retired {
            assert!(
                !current.contains(old_name.as_str()),
                "retired ID remains public"
            );
            assert!(
                current.contains(current_name.as_str()),
                "missing current target"
            );
            assert_eq!(
                canonical_builtin_skill_name(&old_name).expect("ledger resolves old ID"),
                Some(current_name),
            );
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn former_skill_names_resolve_and_are_announced_by_their_merged_skill() {
        let merges = [
            ("knowledge-maintain", "knowledge-manage", "maintenance"),
            ("knowledge-promote", "knowledge-manage", "promotion"),
            ("knowledge-transfer", "knowledge-manage", "transfer"),
            ("knowledge-scan", "knowledge-capture", "scan"),
            ("judge", "advisor", "consult"),
            ("adversarial-judge", "advisor", "adversarial"),
            ("judge-evidence", "advisor", "evidence"),
        ];
        for (old_name, current_name, mode) in merges {
            assert_eq!(
                canonical_builtin_skill_name(old_name).expect("ledger"),
                Some(current_name.to_owned()),
            );
            let body = std::str::from_utf8(
                embedded_skill_source(current_name).expect("merged Skill source"),
            )
            .expect("UTF-8 Skill");
            let header = body.split("---").nth(1).expect("frontmatter");
            assert!(
                header.contains("Formerly"),
                "{current_name} keeps former names"
            );
            assert!(
                header.contains(old_name),
                "{old_name} named in {current_name}"
            );
            assert!(
                body.contains(&format!("`{old_name}`")),
                "{old_name} guidance"
            );
            assert!(body.contains(mode), "{old_name} selects {mode}");
            assert!(
                body.contains(&format!("say the new name `{current_name}`")),
                "{current_name} announces its new name"
            );
            let metadata = std::str::from_utf8(
                embedded_skill_metadata(current_name).expect("merged Skill metadata"),
            )
            .expect("UTF-8 metadata");
            assert!(
                metadata.contains(old_name),
                "{old_name} in {current_name} metadata"
            );
            for language in [DescriptorLanguage::En, DescriptorLanguage::Ko] {
                let (_, description) =
                    localized_skill_text(current_name, language).expect("descriptor");
                assert!(description.contains(old_name), "{old_name} in descriptor");
            }
            assert!(embedded_skill_source(old_name).is_none());
            // Published Korean installs of the former Skill still authenticate before removal.
            let variants = historical_localized_builtin_artifacts(
                old_name,
                "SKILL.md",
                b"---\nname: former\ndescription: former\n---\n",
                DescriptorLanguage::Ko,
            );
            assert_eq!(
                variants.len(),
                1,
                "{old_name} keeps its published Korean text"
            );
        }
        let migrated = migrate_historical_project_skill_selection(
            "0.15.3",
            &[
                "knowledge-capture".to_owned(),
                "knowledge-scan".to_owned(),
                "knowledge-maintain".to_owned(),
                "knowledge-promote".to_owned(),
                "knowledge-transfer".to_owned(),
                "run-checkpoint".to_owned(),
                "run-handoff".to_owned(),
                "run-resume".to_owned(),
                "adversarial-judge".to_owned(),
                "judge-evidence".to_owned(),
            ],
        )
        .expect("declared 0.16.0 merges");
        assert_eq!(
            migrated.selected,
            ["advisor", "athena", "knowledge-capture", "knowledge-manage"]
        );
        assert_eq!(migrated.merges.len(), 4);

        let legacy = compile_user_projection(
            Host::Codex,
            &[
                "hive-run-checkpoint".to_owned(),
                "hive-run-resume".to_owned(),
                "hive-role-handoff".to_owned(),
            ],
            &[],
        )
        .expect("former names converge on one merged Skill");
        assert_eq!(legacy.active_skills.skills.len(), 1);
        assert_eq!(legacy.active_skills.skills[0].name, "athena");
        for duplicate in [
            ["athena", "run-checkpoint"],
            ["code-polish", "ai-slop-cleaner"],
        ] {
            let error = compile_user_projection(Host::Codex, &duplicate.map(str::to_owned), &[])
                .expect_err("current and former names remain duplicates");
            assert_eq!(error.code(), "hive.skill-selection-invalid");
        }
    }

    #[test]
    fn team_execution_multi_goal_and_run_are_retired_into_their_current_owners() {
        // OV170-238: a Skill exists only for something the user calls.
        let retired = [
            ("team-execution", "orchestrator"),
            ("multi-goal", "orchestrator"),
            ("run", "athena"),
            ("run-checkpoint", "athena"),
            ("run-handoff", "athena"),
            ("run-resume", "athena"),
            // OV170-255.
            ("usage-guard", "usage-monitor"),
        ];
        let all = embedded_catalog().expect("catalog").skills;
        for (old, owner) in retired {
            assert!(all.iter().all(|skill| skill.name != old), "{old}");
            assert!(embedded_skill_source(old).is_none(), "{old}");
            assert_eq!(
                canonical_builtin_skill_name(old).expect("ledger"),
                Some(owner.to_owned())
            );
            // Published Korean copies still authenticate before removal.
            let localized = historical_localized_builtin_artifacts(
                old,
                "SKILL.md",
                b"---\nname: former\ndescription: former\n---\n",
                DescriptorLanguage::Ko,
            );
            assert_ne!(localized.len(), 0, "{old}");
        }
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            let files = compile_projection(host, &[]).expect("projection").files;
            let root = host.skill_root();
            for (old, _) in retired {
                assert!(files
                    .keys()
                    .all(|path| !path.starts_with(&format!("{root}/{old}/"))));
            }
            for reference in [
                "athena/references/checkpoint.md",
                "athena/references/handoff.md",
                "athena/references/policy-review.md",
                "athena/references/resume.md",
                "autonomous-workflow/references/goal-mode.md",
                "orchestrator/references/worker-sessions.md",
                "poseidon/references/mediation.md",
            ] {
                assert!(
                    files.contains_key(&format!("{root}/{reference}")),
                    "{reference}"
                );
            }
        }
    }

    #[test]
    fn historical_project_selection_accepts_only_declared_many_to_one_merges() {
        let migrated = migrate_historical_project_skill_selection(
            "0.9.5",
            &[
                "iterative-execution".to_owned(),
                "ralph-loop".to_owned(),
                "package-review".to_owned(),
            ],
        )
        .expect("declared historical merge");
        assert_eq!(
            migrated.selected,
            vec!["advisor".to_owned(), "autonomous-workflow".to_owned()]
        );
        assert_eq!(migrated.merges.len(), 1);
        assert_eq!(
            migrated.merges[0].sources,
            vec!["iterative-execution".to_owned(), "ralph-loop".to_owned()]
        );
        assert_eq!(migrated.merges[0].target, "autonomous-workflow");

        let duplicate = migrate_historical_project_skill_selection(
            "0.9.5",
            &["ralph-loop".to_owned(), "ralph-loop".to_owned()],
        )
        .expect_err("raw duplicate must remain invalid");
        assert_eq!(duplicate.code(), "hive.skill-selection-invalid");

        let absent = migrate_historical_project_skill_selection(
            "0.9.2",
            &["iterative-execution".to_owned()],
        )
        .expect_err("source release membership must be authenticated");
        assert_eq!(absent.code(), "hive.skill-selection-invalid");
    }

    #[test]
    fn localized_user_projection_renders_skill_descriptors_in_selected_language() {
        let selected = ["user-setup".to_owned()];
        let english =
            compile_user_projection_localized(Host::Codex, &selected, &[], DescriptorLanguage::En)
                .expect("English projection");
        let korean =
            compile_user_projection_localized(Host::Codex, &selected, &[], DescriptorLanguage::Ko)
                .expect("Korean projection");

        let english_skill = std::str::from_utf8(
            english
                .files
                .get(".agents/skills/user-setup/SKILL.md")
                .expect("English Skill source"),
        )
        .expect("UTF-8 English Skill source");
        let korean_skill = std::str::from_utf8(
            korean
                .files
                .get(".agents/skills/user-setup/SKILL.md")
                .expect("Korean Skill source"),
        )
        .expect("UTF-8 Korean Skill source");
        let korean_metadata = std::str::from_utf8(
            korean
                .files
                .get(".agents/skills/user-setup/agents/openai.yaml")
                .expect("Korean Skill metadata"),
        )
        .expect("UTF-8 Korean Skill metadata");

        assert!(english_skill.contains("Aigent Hive"));
        assert!(korean_skill.contains(
            "description: (user-setup) 전역 Aigent Hive 환경 설정과 재설정을 진행합니다."
        ));
        assert!(korean_metadata.contains("display_name: \"Hive 설정\""));
        assert!(korean_metadata.contains(
            "short_description: \"(user-setup) 전역 Aigent Hive 환경 설정과 재설정을 진행합니다.\""
        ));
        assert_ne!(
            english.active_skills.skills[0].content_digest,
            korean.active_skills.skills[0].content_digest
        );
    }

    #[test]
    fn knowledge_capture_descriptor_preserves_the_automatic_turn_route() {
        let selected = ["knowledge-capture".to_owned()];
        let english =
            compile_user_projection_localized(Host::Codex, &selected, &[], DescriptorLanguage::En)
                .expect("English projection");
        let korean =
            compile_user_projection_localized(Host::Codex, &selected, &[], DescriptorLanguage::Ko)
                .expect("Korean projection");
        let english_metadata = std::str::from_utf8(
            english
                .files
                .get(".agents/skills/knowledge-capture/agents/openai.yaml")
                .expect("English metadata"),
        )
        .expect("UTF-8 English metadata");
        let korean_metadata = std::str::from_utf8(
            korean
                .files
                .get(".agents/skills/knowledge-capture/agents/openai.yaml")
                .expect("Korean metadata"),
        )
        .expect("UTF-8 Korean metadata");

        assert!(english_metadata.contains("Remember useful knowledge (knowledge-capture)"));
        assert!(english_metadata.contains("(knowledge-capture) At the end of a Wiki-enabled turn"));
        assert!(korean_metadata.contains("display_name: \"유용한 지식 남기기\""));
        assert!(korean_metadata.contains("(knowledge-capture) 대화를 마칠 때"));
        assert!(korean_metadata.contains("사실·선호·방식을 골라 한 번에"));
    }

    #[test]
    fn korean_knowledge_skill_labels_keep_ids_only_in_descriptions_on_every_host() {
        let selected = [
            "knowledge-capture".to_owned(),
            "knowledge-recall".to_owned(),
            "knowledge-manage".to_owned(),
        ];
        let labels = [
            ("knowledge-capture", "유용한 지식 남기기"),
            ("knowledge-recall", "지식 찾아보기"),
            ("knowledge-manage", "지식 관리하기"),
        ];

        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            let projection =
                compile_user_projection_localized(host, &selected, &[], DescriptorLanguage::Ko)
                    .expect("Korean projection");
            for (name, label) in labels {
                let skill = std::str::from_utf8(
                    projection
                        .files
                        .get(&skill_path(host, name))
                        .expect("localized Skill source"),
                )
                .expect("UTF-8 Skill source");
                assert!(skill.contains(&format!("name: {name}")));
                assert!(skill.contains(&format!("description: ({name})")));
                if matches!(host, Host::Codex | Host::Antigravity) {
                    let metadata = std::str::from_utf8(
                        projection
                            .files
                            .get(&skill_metadata_path(host, name))
                            .expect("localized Skill metadata"),
                    )
                    .expect("UTF-8 Skill metadata");
                    assert!(metadata.contains(&format!("display_name: \"{label}\"")));
                    assert!(metadata.contains(&format!("short_description: \"({name})")));
                    assert!(!metadata.contains(&format!("{label} ({name})")));
                }
            }
        }
    }

    #[test]
    fn setup_hive_is_available_in_user_projection() {
        let projection = compile_user_projection(Host::Claude, &["user-setup".to_owned()], &[])
            .expect("user-setup user projection");

        assert!(projection
            .files
            .contains_key(".claude/skills/user-setup/SKILL.md"));
        assert!(!projection
            .files
            .contains_key(".claude/skills/user-setup/agents/openai.yaml"));
    }

    #[test]
    fn project_projection_excludes_setup_hive() {
        let projection = compile_projection(Host::Codex, &[]).expect("project projection");

        assert!(!projection
            .files
            .contains_key(".agents/skills/user-setup/SKILL.md"));
        assert!(projection
            .active_skills
            .skills
            .iter()
            .all(|skill| skill.name != "user-setup"));
        let metadata = std::str::from_utf8(
            projection
                .files
                .get(".agents/skills/knowledge-recall/agents/openai.yaml")
                .expect("project Skill metadata"),
        )
        .expect("project Skill metadata should be UTF-8");
        assert!(metadata.contains("allow_implicit_invocation: true"));
    }

    #[test]
    fn overclock_stays_explicit_only_in_project_and_user_projections() {
        // OV170-197: overclock must never start from context, and the project copy must match the
        // user plugin so plugin delivery still covers every default Skill.
        // OV170-236: orchestrator-cloud starts cloud workers, so it follows the same rule.
        for name in super::EXPLICIT_ONLY_SKILLS.iter().copied() {
            let selected = vec![name.to_owned()];
            let path = skill_metadata_path(Host::Codex, name);
            let project = compile_project_projection(Host::Codex, &selected, &[]).unwrap();
            let user = compile_user_projection(Host::Codex, &selected, &[]).unwrap();
            let metadata: serde_yaml::Value =
                serde_yaml::from_slice(&project.files[&path]).unwrap();
            assert_eq!(
                metadata["policy"]["allow_implicit_invocation"].as_bool(),
                Some(false),
                "{name}"
            );
            assert_eq!(project.files[&path], user.files[&path], "{name}");
        }
    }

    #[test]
    fn a_project_uses_every_skill_but_user_setup_and_allows_explicit_selection() {
        let default = super::project_default_skills().unwrap();
        assert_eq!(default.len(), 33);
        assert!(!default.iter().any(|selected| selected == "user-setup"));
        let chosen = [
            "project-setup",
            "custom-subagent-create",
            "project-transition",
        ];
        for host in [Host::Codex, Host::Claude, Host::Antigravity] {
            let selected = chosen
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>();
            let projection = compile_project_projection(host, &selected, &[]).unwrap();
            assert_eq!(projection.active_skills.skills.len(), 3);
            let empty = compile_project_projection(host, &[], &[]).unwrap();
            assert_eq!(empty.active_skills.skills.len(), 0);
            assert_eq!(empty.files.len(), 1);
        }
    }

    #[test]
    fn user_projection_rejects_unknown_skill_selection() {
        let error = compile_user_projection(Host::Antigravity, &["unknown-skill".to_owned()], &[])
            .expect_err("unknown selection must fail");

        assert_eq!(error.code(), "hive.skill-selection-invalid");
        assert_eq!(
            error.message(),
            "selected user Skill is unknown: unknown-skill"
        );
    }

    #[test]
    fn historical_builtin_registry_covers_every_supported_release_exactly() {
        let expected_counts = [
            ("0.1.0", 0),
            ("0.2.0", 0),
            ("0.3.0", 0),
            ("0.4.0", 6),
            ("0.5.0", 9),
            ("0.6.0", 10),
            ("0.7.0", 15),
            ("0.8.0", 16),
            ("0.9.0", 21),
            ("0.9.1", 21),
            ("0.9.2", 21),
            ("0.9.3", 25),
            ("0.9.4", 25),
            ("0.9.5", 25),
            ("0.10.0", 28),
            ("0.10.1", 28),
            ("0.10.2", 28),
            ("0.10.3", 28),
            ("0.11.0", 28),
            ("0.11.1", 28),
            ("0.12.0", 28),
            ("0.13.0", 28),
            ("0.13.1", 28),
            ("0.13.2", 28),
            ("0.14.0", 28),
            ("0.14.1", 28),
            ("0.14.2", 28),
            ("0.15.0", 37),
            ("0.15.1", 37),
            ("0.15.2", 37),
            ("0.15.3", 37),
            ("0.16.0", 31),
            ("0.16.1", 31),
        ];
        for (version, count) in expected_counts {
            let skills = historical_builtin_skills(version).expect("historical release");
            assert_eq!(skills.len(), count);
            assert!(skills.windows(2).all(|pair| pair[0].name < pair[1].name));
            assert!(skills.iter().all(|skill| {
                skill.source_type == SkillSourceType::BuiltIn
                    && skill.consent_digest.is_none()
                    && skill.content_digest.starts_with("sha256:")
            }));
        }
    }

    #[test]
    fn historical_builtin_registry_rejects_unshipped_versions() {
        let error = historical_builtin_skills("0.6.1").expect_err("patch release is not shipped");
        assert_eq!(error.code(), "hive.skill-history-unsupported");
    }

    fn assert_projected_builtin_sources<const N: usize>(expected: [(&str, &[u8], &[u8]); N]) {
        let selected = expected
            .iter()
            .map(|(name, _, _)| (*name).to_owned())
            .collect::<Vec<_>>();
        let projection =
            compile_project_projection(Host::Codex, &selected, &[]).expect("projection");
        for (name, embedded, template) in expected {
            assert_eq!(embedded, template);
            assert_eq!(
                projection
                    .files
                    .get(&format!(".agents/skills/{name}/SKILL.md"))
                    .map(Vec::as_slice),
                Some(embedded)
            );
            let active = projection
                .active_skills
                .skills
                .iter()
                .find(|skill| skill.name == name)
                .expect("active built-in");
            assert_eq!(active.content_digest, sha256_digest(embedded));
        }
    }

    #[test]
    fn v09_skill_sources_templates_embeddings_and_digests_match() {
        let expected = [
            (
                "ai-slop-cleaner",
                AI_SLOP_CLEANER,
                include_bytes!("../../../harness/skills/ai-slop-cleaner/SKILL.md").as_slice(),
            ),
            (
                "research-best-practices",
                BEST_PRACTICE_RESEARCH,
                include_bytes!("../../../harness/skills/research-best-practices/SKILL.md")
                    .as_slice(),
            ),
            (
                "knowledge-manage",
                KNOWLEDGE_MANAGE,
                include_bytes!("../../../harness/skills/knowledge-manage/SKILL.md").as_slice(),
            ),
            (
                "autonomous-workflow",
                AUTONOMOUS_WORKFLOW,
                include_bytes!("../../../harness/skills/autonomous-workflow/SKILL.md").as_slice(),
            ),
            (
                "humanize-kor",
                HUMANIZE_KOR,
                include_bytes!("../../../harness/skills/humanize-kor/SKILL.md").as_slice(),
            ),
        ];
        assert_projected_builtin_sources(expected);
    }

    #[test]
    fn data_skill_sources_templates_embeddings_and_digests_match() {
        let expected = [
            (
                "advisor",
                ADVISOR,
                include_bytes!("../../../harness/skills/advisor/SKILL.md").as_slice(),
            ),
            (
                "product-update",
                UPDATE_HARNESS,
                include_bytes!("../../../harness/skills/product-update/SKILL.md").as_slice(),
            ),
            (
                "project-transition",
                MIGRATE_HARNESS,
                include_bytes!("../../../harness/skills/project-transition/SKILL.md").as_slice(),
            ),
            (
                "usage-monitor",
                USAGE_MONITOR,
                include_bytes!("../../../harness/skills/usage-monitor/SKILL.md").as_slice(),
            ),
        ];
        assert_projected_builtin_sources(expected);
    }

    #[test]
    fn approved_optional_skill_requires_every_exact_proof() {
        let source = optional_source();
        let projection =
            compile_projection(Host::Codex, std::slice::from_ref(&source)).expect("projection");
        assert_eq!(
            projection
                .files
                .get(".agents/skills/local-inspect/SKILL.md"),
            Some(&source.skill_md)
        );

        let mut tampered_bytes = source.clone();
        tampered_bytes.skill_md.extend_from_slice(b"\ntampered\n");
        assert_eq!(
            compile_projection(Host::Codex, &[tampered_bytes])
                .expect_err("tampered bytes")
                .code(),
            "hive.optional-skill-inert"
        );

        let mut partial_grant = source.clone();
        partial_grant.consent.approved_capabilities.clear();
        assert_eq!(
            compile_projection(Host::Codex, &[partial_grant])
                .expect_err("partial grant")
                .code(),
            "hive.optional-skill-inert"
        );

        let mut traversal = source.clone();
        traversal.consent.source = "path:../outside/SKILL.md".to_owned();
        assert_eq!(
            compile_projection(Host::Codex, &[traversal])
                .expect_err("source traversal")
                .code(),
            "hive.optional-skill-inert"
        );

        let mut wrong_name = source;
        wrong_name.consent.name = "other-name".to_owned();
        assert_eq!(
            compile_projection(Host::Codex, &[wrong_name])
                .expect_err("frontmatter mismatch")
                .code(),
            "hive.optional-skill-inert"
        );
    }

    #[test]
    fn plain_quick_answer_precedes_explicit_and_candidate_skills() {
        let mut request = routing_request();
        request.plain_quick_answer = true;
        request.explicit_skill = Some("prompt-refine".to_owned());
        request.hive_candidate = Some("knowledge-recall".to_owned());

        let result = resolve_route(&request).expect("route");

        assert_eq!(result.route, Route::Direct);
        assert_eq!(result.load_skill_bodies.len(), 0);
    }

    #[test]
    fn explicit_skill_precedes_simple_and_external_candidates() {
        let mut request = routing_request();
        request.explicit_skill = Some("knowledge-recall".to_owned());
        request.active_hive_skills = vec![builtin_proof("knowledge-recall")];
        request.simple_question = true;
        request.external_candidate = Some(ExternalCandidate {
            name: "analyze".to_owned(),
            provided_by: ExternalProvider::Omx,
            compatible: true,
            explicit_selection: true,
        });

        let result = resolve_route(&request).expect("route");

        assert_eq!(result.route, Route::HiveSkill);
        assert_eq!(result.selected_skill.as_deref(), Some("knowledge-recall"));
        assert_eq!(result.load_skill_bodies.len(), 1);
    }

    #[test]
    fn sub_function_entries_resolve_explicit_and_automatic_normalized_candidates() {
        for name in [
            "athena",
            "artemis",
            "hephaistos",
            "apollon",
            "eileithyia",
            "poseidon",
            "demeter",
            "aither",
            "hades",
            "aphrodite",
        ] {
            for explicit in [false, true] {
                let mut request = routing_request();
                request.active_hive_skills = vec![builtin_proof(name)];
                if explicit {
                    request.explicit_skill = Some(name.into());
                } else {
                    request.hive_candidate = Some(name.into());
                }
                let result = resolve_route(&request).unwrap();
                assert_eq!(result.selected_skill.as_deref(), Some(name));
                assert_eq!(result.load_skill_bodies.len(), 1);
            }
        }
    }

    #[test]
    fn inactive_explicit_or_automatic_hive_skills_are_blocked() {
        let mut automatic = routing_request();
        automatic.hive_candidate = Some("arbitrary-skill".to_owned());
        let automatic_decision = resolve_route(&automatic).expect("blocked automatic route");
        assert_eq!(automatic_decision.route, Route::Blocked);
        assert_eq!(automatic_decision.load_skill_bodies.len(), 0);

        let mut explicit = routing_request();
        explicit.explicit_skill = Some("arbitrary-skill".to_owned());
        let explicit_decision = resolve_route(&explicit).expect("blocked explicit route");
        assert_eq!(explicit_decision.route, Route::Blocked);
        assert_eq!(explicit_decision.load_skill_bodies.len(), 0);
    }

    #[test]
    fn forged_or_unapproved_hive_skill_proofs_are_rejected() {
        let mut forged = routing_request();
        forged.hive_candidate = Some("knowledge-recall".to_owned());
        let mut proof = builtin_proof("knowledge-recall");
        proof.content_digest = format!("sha256:{}", "0".repeat(64));
        forged.active_hive_skills = vec![proof];
        assert_eq!(
            resolve_route(&forged).expect_err("forged digest").code(),
            "hive.routing-proof-invalid"
        );

        let source = optional_source();
        let mut unapproved = routing_request();
        unapproved.hive_candidate = Some(source.consent.name.clone());
        let mut proof = approved_optional_proof(&source);
        proof.consent = None;
        unapproved.active_hive_skills = vec![proof];
        assert_eq!(
            resolve_route(&unapproved)
                .expect_err("missing consent")
                .code(),
            "hive.routing-proof-invalid"
        );
    }

    #[test]
    fn approved_optional_hive_skill_selects_exactly_one_body() {
        let source = optional_source();
        let mut request = routing_request();
        request.hive_candidate = Some(source.consent.name.clone());
        request.active_hive_skills = vec![approved_optional_proof(&source)];

        let decision = resolve_route(&request).expect("approved optional route");

        assert_eq!(decision.route, Route::HiveSkill);
        assert_eq!(
            decision.selected_skill.as_deref(),
            Some(source.consent.name.as_str())
        );
        assert_eq!(decision.load_skill_bodies, vec![source.consent.name]);
    }

    #[test]
    fn simple_question_blocks_project_dependent_work_without_loading_a_skill() {
        let mut request = routing_request();
        request.explicit_action = None;
        request.simple_question = true;
        request.project_context_required = true;

        let result = resolve_route(&request).expect("route");

        assert_eq!(result.route, Route::Blocked);
        assert_eq!(result.next_action, Some(LogicalAction::RunWork));
        assert_eq!(result.load_skill_bodies.len(), 0);
    }

    #[test]
    fn simple_question_gate_precedes_automatic_data_candidates() {
        for skill in ["athena", "advisor"] {
            let mut request = routing_request();
            request.explicit_action = None;
            request.simple_question = true;
            request.hive_candidate = Some(skill.to_owned());
            request.active_hive_skills = vec![builtin_proof("quick-answer"), builtin_proof(skill)];

            let result = resolve_route(&request).expect("simple route");

            assert_eq!(result.route, Route::SimpleQuestion);
            assert_eq!(result.selected_skill.as_deref(), Some("quick-answer"));
            assert_eq!(result.load_skill_bodies, vec!["quick-answer".to_owned()]);
        }
    }

    #[test]
    fn run_state_owner_precedes_unselected_external_workflows() {
        for (skill, action) in [
            ("athena", LogicalAction::RunWork),
            ("athena", LogicalAction::ResumeWork),
        ] {
            let mut request = routing_request();
            request.explicit_action = Some(action);
            request.external_candidate = Some(ExternalCandidate {
                name: "analyze".to_owned(),
                provided_by: ExternalProvider::Omx,
                compatible: true,
                explicit_selection: false,
            });
            request.hive_candidate = Some(skill.to_owned());
            request.active_hive_skills = vec![builtin_proof(skill)];

            let result = resolve_route(&request).expect("route");

            assert_eq!(result.route, Route::HiveSkill);
            assert_eq!(result.logical_action, action);
            assert_eq!(result.selected_skill.as_deref(), Some(skill));
            assert_eq!(result.load_skill_bodies, vec![skill.to_owned()]);
        }
    }

    #[test]
    fn explicitly_selected_compatible_external_candidate_precedes_hive_candidates() {
        for (host, provider) in [
            (Host::Codex, ExternalProvider::Omx),
            (Host::Claude, ExternalProvider::Omc),
        ] {
            for skill in ["knowledge-recall", "advisor"] {
                let mut request = routing_request();
                request.host = host;
                request.external_candidate = Some(ExternalCandidate {
                    name: "analyze".to_owned(),
                    provided_by: provider,
                    compatible: true,
                    explicit_selection: true,
                });
                request.hive_candidate = Some(skill.to_owned());
                request.active_hive_skills = vec![builtin_proof(skill)];

                let result = resolve_route(&request).expect("route");

                assert_eq!(result.route, Route::ExternalSkill);
                assert_eq!(result.selected_skill.as_deref(), Some("analyze"));
                assert_eq!(result.load_skill_bodies.len(), 1);
            }
        }
    }

    #[test]
    fn compatible_but_unselected_external_candidate_does_not_precede_hive() {
        let mut request = routing_request();
        request.external_candidate = Some(ExternalCandidate {
            name: "analyze".to_owned(),
            provided_by: ExternalProvider::Omx,
            compatible: true,
            explicit_selection: false,
        });
        request.hive_candidate = Some("knowledge-recall".to_owned());
        request.active_hive_skills = vec![builtin_proof("knowledge-recall")];

        let result = resolve_route(&request).expect("host-native default route");

        assert_eq!(result.route, Route::HiveSkill);
        assert_eq!(result.selected_skill.as_deref(), Some("knowledge-recall"));
        assert_eq!(result.provided_by, Some(RouteProvider::Hive));
    }

    #[test]
    fn refine_and_run_requires_explicit_execution_intent() {
        let mut request = routing_request();
        request.explicit_action = Some(LogicalAction::RefinePrompt);
        request.hive_candidate = Some("prompt-refine".to_owned());
        request.refine_mode = Some(RefineMode::RefineAndRun);

        let decision = resolve_route(&request).expect("blocked route");

        assert_eq!(decision.route, Route::Blocked);
        assert_eq!(decision.load_skill_bodies.len(), 0);
    }

    #[test]
    fn refinement_preserves_exact_normalized_constraints() {
        validate_prompt_refinement(&refinement_input(), &refinement_result())
            .expect("valid refinement");
    }

    #[test]
    fn refinement_rejects_missing_constraint() {
        let mut result = refinement_result();
        result.refined_prompt = result
            .refined_prompt
            .replace("Do not add dependencies.", "");

        let error =
            validate_prompt_refinement(&refinement_input(), &result).expect_err("meaning drift");

        assert_eq!(error.code(), "hive.prompt-meaning-drift");
    }

    #[test]
    fn refine_and_run_preserves_user_authority() {
        let mut input = refinement_input();
        input.mode = RefineMode::RefineAndRun;
        input.explicit_run_intent = true;
        let mut result = refinement_result();
        result.mode = RefineMode::RefineAndRun;
        result.execution_authorized = true;
        result.refined_prompt = result
            .refined_prompt
            .replace("Stop before changing the public API.", "");

        let error =
            validate_prompt_refinement(&input, &result).expect_err("missing user authority");

        assert_eq!(error.code(), "hive.prompt-meaning-drift");
    }

    #[test]
    fn refinement_rejects_hidden_execution_and_provider_syntax() {
        let input = refinement_input();
        let mut execution = refinement_result();
        execution.side_effects.model_execution = true;
        assert!(validate_prompt_refinement(&input, &execution).is_err());

        let mut syntax = refinement_result();
        syntax.refined_prompt.push_str("\nRun omx team.");
        let error = validate_prompt_refinement(&input, &syntax).expect_err("provider syntax");
        assert_eq!(error.code(), "hive.prompt-provider-syntax-forbidden");
    }

    #[test]
    fn sufficiently_specific_prompt_uses_exact_growth_budget() {
        let mut input = refinement_input();
        input.sufficiently_specific = true;
        let original_chars = input.original_prompt.chars().count();
        let maximum = original_chars
            .saturating_add(700)
            .max(original_chars.saturating_mul(3).saturating_add(1) / 2);
        let mut result = refinement_result();
        let current = result.refined_prompt.chars().count();
        result
            .refined_prompt
            .push_str(&"x".repeat(maximum.saturating_sub(current)));
        validate_prompt_refinement(&input, &result).expect("exact budget is valid");
        result.refined_prompt.push('x');

        let error = validate_prompt_refinement(&input, &result).expect_err("growth budget");

        assert_eq!(error.code(), "hive.prompt-refinement-invalid");
        assert!(error.message().contains("refinement budget"));
    }
}
