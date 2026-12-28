use cap_fs_ext::{DirExt, OpenOptionsFollowExt};
use cap_primitives::fs::FollowSymlinks;
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use hive_core::{
    ensure_consumer_target, held_file, is_hive_directive_projection_path,
    is_hive_skill_projection_path, sha256_digest, validate_hive_directive_projection_relative,
    validate_hive_skill_projection_relative, validate_project_relative,
};
use hive_projection::{historical_builtin_skills, SkillSelectionMerge};
#[cfg(test)]
use hive_render::FULL_HISTORICAL_PROJECT_BASE_VERSIONS;
use hive_render::{
    historical_project_upgrade_candidate_in, historical_published_project_snapshots,
    project_upgrade_candidate_in, requires_full_historical_project_base, HistoricalProjectBase,
    RenderError,
};
use hive_update::{three_way_merge, three_way_merge_hive_directive, MergeDisposition, UpdateError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
#[cfg(test)]
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const BASE_PATH: &str = ".hive/config/project-base.json";
const OVERRIDES_PATH: &str = ".hive/config/project-overrides.json";
const FORMATTER_IGNORE_PATH: &str = ".prettierignore";
const FORMATTER_MARKER_START: &str = "# AIGENT-HIVE:FORMAT:START";
const FORMATTER_MARKER_END: &str = "# AIGENT-HIVE:FORMAT:END";
const JOURNAL_PATH: &str = ".hive/runtime/project-upgrade-journal.json";
const UPDATE_JOURNAL_PATH: &str = ".hive/runtime/update-journal.json";
const LEGACY_DERIVED_INDEX_PATHS: [&str; 4] = [
    ".hive/index/hive.sqlite3",
    ".hive/index/hive.sqlite3-wal",
    ".hive/index/hive.sqlite3-shm",
    ".hive/index/.stale",
];
const MAX_LEDGER_BYTES: u64 = 8 * 1024 * 1024;
mod left_behind;
mod pages;
mod protection;
mod reconfiguration;
pub(crate) mod registry;
pub(crate) mod repair;
pub(crate) mod repair_notice;
mod skill_merge;
mod store;
mod sync;
pub(crate) use pages::mediation_tracked;
pub(crate) use reconfiguration::prepare as prepare_reconfiguration;
pub(crate) use registry::registration as project_registration;
pub(crate) use sync::{
    first_run as first_run_project, needs_first_run, project_root, FirstRun as FirstRunProject,
};

/// U3: whether a `project.toml` sample reads in this Hive (its `[hive] range`).
#[cfg(test)]
pub(crate) fn reads_project_settings(text: &str) -> Result<(), String> {
    sync::parse_settings(text).map(|_| ())
}

/// U3 corpus: `project.lock` reads in this Hive; returns its `schema_version`.
#[cfg(test)]
pub(crate) fn reads_project_lock(text: &str) -> Result<u32, String> {
    sync::lock_schema_version(text)
}

/// U3 corpus test entry: an old `.hive/config/` settings file the 0.17.0 project upgrade moves
/// into `project.toml` (role seeds, knowledge scope, approvals). It is written into the
/// `[sections]` region exactly as `store::record` writes it and read back through
/// `project_store::read_stored`, the path every reader takes; the bytes must survive unchanged.
/// Returns its top-level `schema_version`, or 0 when the format has none.
#[cfg(test)]
pub(crate) fn reads_moved_setting(path: &str, text: &str) -> Result<u32, String> {
    let entry = hive_core::project_store::stored(Path::new(path))
        .filter(|entry| entry.home == hive_core::project_store::Home::Settings)
        .ok_or_else(|| format!("{path} does not move into project.toml"))?;
    let contents = BTreeMap::from([(entry.path, text.to_owned())]);
    let settings = store::render_region(&contents);
    let read = hive_core::project_store::read_stored(
        Path::new(path),
        |_| Ok::<_, String>(Some(settings.clone().into_bytes())),
        |error| error,
    )?;
    if read.as_deref() != Some(text.as_bytes()) {
        return Err(format!("{path} did not move exactly"));
    }
    let value: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    value
        .get("schema_version")
        .and_then(serde_yaml::Value::as_u64)
        .map_or(Ok(0), |found| {
            u32::try_from(found).map_err(|e| e.to_string())
        })
}

/// U3 corpus test entry: the override ledger as `project sync` reads it before comparing files
/// (`sync::recorded_overrides`). That reader keys on `files` only; returns `schema_version`.
#[cfg(test)]
pub(crate) fn reads_project_overrides(root: &Path) -> Result<u32, String> {
    let dir = hive_core::dir_open::open_ambient_dir(root, ambient_authority())
        .map_err(|e| e.to_string())?;
    let (recorded, schema_version) = sync::override_ledger(&dir).map_err(|e| e.to_string())?;
    if recorded.is_empty() {
        return Err("override ledger records no file".to_owned());
    }
    Ok(schema_version)
}
use skill_merge::SkillMergeRequest;
const CLAIMED_JOURNAL_LOCATOR_MARKER: &str = "; claimed journal retained at ";

#[derive(Clone, Copy, Eq, PartialEq)]
enum CommandMode {
    Scan,
    DryRun,
    Apply,
    Validate,
    Recover,
}

enum SkillReview {
    Proposal(PathBuf),
    Inputs(String),
}

#[derive(Debug, Serialize)]
struct ProjectResult {
    schema_version: u32,
    action: &'static str,
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    message: String,
    changed_paths: Vec<String>,
    evidence: Vec<ProjectEvidence>,
    next_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

#[derive(Debug, Serialize)]
struct ProjectEvidence {
    kind: &'static str,
    locator: String,
    digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaseLedger {
    schema_version: u32,
    product_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package_version: Option<String>,
    files: Vec<BaseFile>,
    ledger_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaseFile {
    path: String,
    kind: String,
    content_digest: String,
    content: String,
}

#[derive(Debug, Serialize)]
struct OverrideFile {
    path: String,
    base_digest: String,
    local_digest: String,
    omitted_incoming_hunks: usize,
}

#[derive(Debug, Serialize)]
struct PathReport {
    path: String,
    base_digest: Option<String>,
    local_digest: Option<String>,
    incoming_digest: Option<String>,
    final_digest: Option<String>,
    disposition: MergeDisposition,
    omitted_incoming_hunks: usize,
    local_priority: bool,
}

struct UpgradePlan {
    /// Files an earlier repair had left in older Hive text (OV170-407).
    brought_forward: Vec<String>,
    source_version: String,
    source_snapshot_digest: Option<String>,
    target_version: String,
    migration_id: String,
    normalized_fields: Vec<String>,
    skill_merges: Vec<SkillSelectionMerge>,
    reports: Vec<PathReport>,
    change_reasons: Vec<Value>,
    final_files: BTreeMap<String, Option<Vec<u8>>>,
    expected_before: BTreeMap<String, ExpectedBefore>,
    changed_paths: Vec<String>,
    plan_digest: String,
}

#[derive(Clone)]
struct ExpectedBefore {
    bytes: Option<Vec<u8>>,
    digest: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpgradeJournal {
    schema_version: u32,
    transaction_id: String,
    plan_digest: String,
    backup_root: String,
    changes: Vec<JournalChange>,
    journal_digest: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct JournalChange {
    path: String,
    claim_path: String,
    before_digest: Option<String>,
    after_digest: Option<String>,
    backup_path: Option<String>,
}

#[allow(clippy::too_many_lines)]
pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.first().is_some_and(|action| action == "sync") {
        return sync::run(&arguments[1..]);
    }
    if arguments.first().is_some_and(|action| action == "registry") {
        return registry::run(&arguments[1..]);
    }
    if arguments.first().is_some_and(|action| action == "repair") {
        return repair::run(&arguments[1..]);
    }
    if let Some(action @ ("register" | "list")) = arguments.first().map(String::as_str) {
        return crate::project_catalog::run(action, &arguments[1..]);
    }
    let result = parse(arguments).and_then(|(target, mode, user_root, skill_merges, approval, protected_approval)| match mode {
        CommandMode::Recover => {
            ensure_consumer_target(&target)
                .map_err(|error| UpdateError::Input(error.to_string()))?;
            let target_dir = open_target_capability(&target)?;
            ensure_pinned_consumer_target(&target_dir)?;
            let recovered = recover(&target_dir)?;
            // The stopped upgrade had moved the stored settings out; nothing else is left open.
            close_settings(&target_dir)?;
            Ok(recovered)
        }
        CommandMode::Scan | CommandMode::DryRun | CommandMode::Validate | CommandMode::Apply => {
            ensure_consumer_target(&target)
                .map_err(|error| UpdateError::Input(error.to_string()))?;
            let target_dir = open_target_capability(&target)?;
            ensure_pinned_consumer_target(&target_dir)?;
            if read_bounded_optional(&target_dir, Path::new(JOURNAL_PATH), MAX_LEDGER_BYTES)?
                .is_some()
            {
                return Err(UpdateError::RecoveryRequired(
                    "project upgrade journal requires explicit --recover".to_owned(),
                ));
            }
            if let Some(ledger) = read_base_ledger(&target_dir, None)? {
                ensure_not_left_unfolded(&target_dir, &ledger)?;
            }
            // Without a user folder nobody looked for a plugin; with one, no verified plugin means
            // that this machine has none to rely on.
            let plugin = user_root.as_deref()
                .map(|root| crate::user_install::validated_project_plugin_files(root).unwrap_or_default());
            if let Some(SkillReview::Inputs(name)) = skill_merges.as_ref() {
                if mode != CommandMode::Scan || approval.is_some() {
                    return Err(UpdateError::Input("Skill merge inputs require --scan without apply approval".to_owned()));
                }
                return skill_merge::input_result(&target_dir, name);
            }
            let reviewed = match skill_merges.as_ref() {
                Some(SkillReview::Proposal(path)) => Some(SkillMergeRequest::load(path)?),
                _ => None,
            };
            let plan = prepare_project(&target, &target_dir, plugin.as_ref(), reviewed.as_ref(), false)?;
            let review_digest = reviewed.as_ref().map(|_| skill_merge::approval_digest(&target, &plan)).transpose()?;
            if mode == CommandMode::Apply {
                skill_merge::ensure_no_unreviewed_overlaps(&plan.reports)?;
                skill_merge::ensure_approved(review_digest.as_deref(), approval.as_deref())?;
                // OV170-037: the same gate as automatic sync. A reviewed Skill approval covers
                // the exact plan; otherwise protected files need --approve-protected.
                let needs = plan.review_needs();
                if !needs.protected.is_empty() {
                    let digest = skill_merge::approval_digest(&target, &plan)?;
                    let approved = [approval.as_deref(), protected_approval.as_deref()]
                        .contains(&Some(digest.as_str()));
                    if !approved {
                        return Ok(protected_review_result(&target, &plan, &needs.protected, &digest));
                    }
                }
            }
            if mode == CommandMode::Validate && !plan.changed_paths.is_empty() {
                return Err(UpdateError::Verification(
                    "installed project harness has applicable upgrades".to_owned(),
                ));
            }
            if mode == CommandMode::Apply {
                if let Some(plugin) = plugin.filter(|plugin| !plugin.is_empty()) {
                    let refreshed = user_root.as_deref()
                        .and_then(|root| crate::user_install::validated_project_plugin_files(root).ok())
                        .unwrap_or_default();
                    if refreshed != plugin {
                        return Err(UpdateError::Conflict("Codex plugin changed after the project cleanup preview; no project files changed".to_owned()));
                    }
                }
                let applied = apply_and_record(&target_dir, &target, &plan, user_root.as_deref())?;
                // Project catalog entry and card (derived); never fails the refresh.
                if let Some(root) = user_root.as_deref() {
                    crate::project_catalog::after_project_change(root, &target);
                }
                Ok(applied)
            } else {
                let mut result = plan_result(&plan, mode);
                if let Some(data) = result.data.as_mut() {
                    data["deleted_files"] = json!(sync::deleted_files(&target_dir)?);
                }
                if let (Some(digest), Some(data)) = (review_digest, result.data.as_mut()) {
                    data["skill_merge_approval_digest"] = json!(digest);
                }
                if !plan.review_needs().protected.is_empty() {
                    if let Some(data) = result.data.as_mut() {
                        data["protected_approval_digest"] =
                            json!(skill_merge::approval_digest(&target, &plan)?);
                    }
                }
                Ok(result)
            }
        }
    });
    let mut result = result.unwrap_or_else(|error| failure(&error));
    if let Some([_, target]) = arguments.windows(2).find(|pair| pair[0] == "--target") {
        if result.status == "success" && pages::mediation_tracked(Path::new(target)) {
            result.message.push_str(pages::TRACKED_NOTICE);
        }
        name_target(Path::new(target), &mut result);
        settle_next(Path::new(target), &mut result);
        repair::point_to_repair(Path::new(target), &mut result);
    }
    emit(&result);
    ExitCode::from(result.exit_code)
}

pub(crate) fn authenticate_legacy_knowledge_target(target: &Path) -> Result<(), UpdateError> {
    ensure_consumer_target(target).map_err(|error| UpdateError::Input(error.to_string()))?;
    let target_dir = open_target_capability(target)?;
    ensure_pinned_consumer_target(&target_dir)?;
    let ledger = read_base_ledger(&target_dir, None)?.ok_or_else(|| {
        UpdateError::Verification(
            "legacy project-local knowledge requires an authenticated project base".to_owned(),
        )
    })?;
    let candidate = project_upgrade_candidate_in(&target_dir).map_err(render_error)?;
    validate_base_package_origin(&ledger)?;
    if ledger.product_version == env!("CARGO_PKG_VERSION") {
        authenticate_current_base(&ledger, &candidate.files)?;
    }
    let version = release_version(&ledger.product_version).ok_or_else(|| {
        UpdateError::Verification("project base product version is invalid".to_owned())
    })?;
    if version > (0, 7, 0) {
        return Err(UpdateError::Unsupported(
            "project-local SQLite is supported only for authenticated Hive 0.7 or earlier; use --user-root"
                .to_owned(),
        ));
    }
    Ok(())
}

type UpgradeArguments = (
    PathBuf,
    CommandMode,
    Option<PathBuf>,
    Option<SkillReview>,
    Option<String>,
    Option<String>,
);

fn parse_command_mode(option: &str) -> CommandMode {
    match option {
        "--scan" => CommandMode::Scan,
        "--dry-run" => CommandMode::DryRun,
        "--apply" => CommandMode::Apply,
        "--validate" => CommandMode::Validate,
        "--recover" => CommandMode::Recover,
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_lines)]
fn parse(arguments: &[String]) -> Result<UpgradeArguments, UpdateError> {
    if arguments
        .first()
        .is_none_or(|action| action != "upgrade" && action != "refresh")
    {
        return Err(UpdateError::Input(
            "project requires the upgrade action or its refresh alias".to_owned(),
        ));
    }
    let mut target = None;
    let mut user_root = None;
    let mut skill_merges = None;
    let mut approval = None;
    let mut protected_approval = None;
    let mut mode = None;
    let mut output = None;
    let mut index = 1;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        match option {
            "--scan" | "--dry-run" | "--apply" | "--validate" | "--recover" => {
                let candidate = parse_command_mode(option);
                if mode.replace(candidate).is_some() {
                    return Err(UpdateError::Input(
                        "project upgrade requires exactly one mode".to_owned(),
                    ));
                }
                index += 1;
            }
            "--target"
            | "--output"
            | "--user-root"
            | "--skill-merges"
            | "--skill-merge-inputs"
            | "--approve-skill-merge"
            | "--approve-protected" => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| UpdateError::Input(format!("missing value for {option}")))?;
                if option == "--target" {
                    if target.replace(PathBuf::from(value)).is_some() {
                        return Err(UpdateError::Input(
                            "duplicate project upgrade target".to_owned(),
                        ));
                    }
                } else if option == "--user-root" {
                    if user_root.replace(PathBuf::from(value)).is_some() {
                        return Err(UpdateError::Input(
                            "duplicate project upgrade user root".to_owned(),
                        ));
                    }
                } else if matches!(option, "--skill-merges" | "--skill-merge-inputs") {
                    if skill_merges
                        .replace(parse_skill_review(option, value))
                        .is_some()
                    {
                        return Err(UpdateError::Input(
                            "duplicate skill merge request".to_owned(),
                        ));
                    }
                } else if option == "--approve-protected" {
                    if !valid_digest(value) || protected_approval.replace(value.clone()).is_some() {
                        return Err(UpdateError::Input(
                            "invalid or duplicate protected-file approval".to_owned(),
                        ));
                    }
                } else if option == "--approve-skill-merge" {
                    if !valid_digest(value) || approval.replace(value.clone()).is_some() {
                        return Err(UpdateError::Input(
                            "invalid or duplicate skill merge approval".to_owned(),
                        ));
                    }
                } else if output.replace(value.as_str()).is_some() {
                    return Err(UpdateError::Input(
                        "duplicate project upgrade output".to_owned(),
                    ));
                }
                index += 2;
            }
            _ => {
                return Err(UpdateError::Input(format!(
                    "unknown project upgrade option: {option}"
                )));
            }
        }
    }
    if output.is_some_and(|value| value != "json") {
        return Err(UpdateError::Input(
            "project upgrade requires --output json".to_owned(),
        ));
    }
    validate_skill_merge_options(mode, skill_merges.is_some(), approval.is_some())?;
    if protected_approval.is_some() && mode != Some(CommandMode::Apply) {
        return Err(UpdateError::Input(
            "--approve-protected is used only with --apply".to_owned(),
        ));
    }
    Ok((
        target.ok_or_else(|| UpdateError::Input("missing --target".to_owned()))?,
        mode.ok_or_else(|| {
            UpdateError::Input(
                "project upgrade requires --scan, --dry-run, --apply, --validate, or --recover"
                    .to_owned(),
            )
        })?,
        user_root,
        skill_merges,
        approval,
        protected_approval,
    ))
}

fn parse_skill_review(option: &str, value: &str) -> SkillReview {
    match option {
        "--skill-merges" => SkillReview::Proposal(PathBuf::from(value)),
        _ => SkillReview::Inputs(value.to_owned()),
    }
}

fn validate_skill_merge_options(
    mode: Option<CommandMode>,
    request: bool,
    approval: bool,
) -> Result<(), UpdateError> {
    if (approval && (!request || mode != Some(CommandMode::Apply)))
        || (mode == Some(CommandMode::Recover) && (request || approval))
    {
        return Err(UpdateError::Input(
            "skill merge options require preview or exact approved apply, not recovery".to_owned(),
        ));
    }
    Ok(())
}

/// Test view of a fresh `--scan`: the changed paths and their reported reasons.
#[cfg(test)]
pub(crate) fn scan_changes_for_test(
    target: &Path,
    plugin: &hive_render::skill_delivery::VerifiedPlugins,
) -> (Vec<String>, Vec<Value>) {
    let dir = open_target_capability(target).expect("target capability");
    let plan = prepare_with_plugin(&dir, plugin).expect("upgrade plan");
    let result = plan_result(&plan, CommandMode::Scan);
    assert_eq!(
        result.code == "hive.project-upgrade-current",
        plan.changed_paths.is_empty()
    );
    (plan.changed_paths, plan.change_reasons)
}

#[allow(clippy::too_many_lines)]
#[cfg(test)]
fn prepare_with_plugin(
    target: &Dir,
    plugin: &hive_render::skill_delivery::VerifiedPlugins,
) -> Result<UpgradePlan, UpdateError> {
    prepare_with_reviewed_skills(target, Some(plugin), None)
}

/// `plugin` is what this machine's host plugins were found to provide, empty when none verified,
/// or `None` when nobody looked.
#[cfg(test)]
fn prepare_with_reviewed_skills(
    target: &Dir,
    plugin: Option<&hive_render::skill_delivery::VerifiedPlugins>,
    review: Option<&SkillMergeRequest>,
) -> Result<UpgradePlan, UpdateError> {
    prepare_candidate(target, plugin, review, None, &Settled::default())
}

/// What a plan may take as settled about files the installed record alone does not explain.
#[derive(Default)]
struct Settled {
    /// Files an earlier repair left in older Hive text, with that text ([`left_behind`]).
    left_behind: BTreeMap<String, Vec<u8>>,
    /// A file of the user where this Hive adds one stays. Only the repair, whose decisions named
    /// it, and the first run, which asks nothing, say so; every other upgrade needs a reviewed
    /// merge of that Skill.
    keep_occupied: bool,
}

/// [`prepare_with_reviewed_skills`] for a project folder, whose Git history also shows the files
/// that an earlier repair left in older Hive text.
fn prepare_project(
    path: &Path,
    target: &Dir,
    plugin: Option<&hive_render::skill_delivery::VerifiedPlugins>,
    review: Option<&SkillMergeRequest>,
    keep_occupied: bool,
) -> Result<UpgradePlan, UpdateError> {
    let left_behind = match read_base_ledger(target, None)? {
        // An authenticated stable record is the merge base itself.
        Some(ledger) if is_development_base(&ledger) || is_prior_package(&ledger) => {
            left_behind::find(path, target, &ledger)?
        }
        _ => BTreeMap::new(),
    };
    let settled = Settled {
        left_behind,
        keep_occupied,
    };
    prepare_candidate(target, plugin, review, None, &settled)
}

#[allow(clippy::too_many_lines)]
fn prepare_candidate(
    target: &Dir,
    plugin: Option<&hive_render::skill_delivery::VerifiedPlugins>,
    review: Option<&SkillMergeRequest>,
    incoming: Option<hive_render::ProjectUpgradeCandidate>,
    settled: &Settled,
) -> Result<UpgradePlan, UpdateError> {
    let reconfiguration = incoming.is_some();
    let left_behind = &settled.left_behind;
    let base = read_base_ledger(target, None)?;
    // OV170-350: a stopped upgrade can leave the installed record ahead of the other records, which
    // then do not match it. Setup moves the settings out itself before it plans.
    let unfinished = !reconfiguration && left_unfolded(target);
    let candidate = project_upgrade_candidate_in(target).map_err(render_error)?;
    // OV170-100: a base a pre-release development build of this product wrote (no package
    // recorded) is no authenticated merge base, and its inventory may differ from this binary.
    // Like a project with no base, only files whose bytes still equal that base take the new
    // bytes; every other file is the user's and keeps its bytes.
    let untrusted_base = base.as_ref().is_some_and(is_development_base);
    // OV170-346: the base of an earlier test package is no merge base either. The same rule keeps
    // a recorded or new local edit and still updates every file nobody changed.
    let local_bytes_win = untrusted_base || base.as_ref().is_some_and(is_prior_package);
    if let Some(ledger) = base
        .as_ref()
        .filter(|ledger| ledger.product_version == env!("CARGO_PKG_VERSION"))
        .filter(|_| !untrusted_base)
    {
        ensure_not_newer_package(ledger)?;
        if is_prior_package(ledger) {
            ensure_not_partly_written(target, ledger, &candidate.files)?;
        } else {
            authenticate_current_base(ledger, &candidate.files)?;
        }
    }
    // An untrusted development base names this product, while the harness record may still
    // name the release that wrote the project: the harness record is the source then.
    let source_version = match base.as_ref() {
        None => "legacy-unbased".to_owned(),
        Some(_) if untrusted_base || unfinished => candidate.source_version.clone(),
        Some(ledger) => ledger.product_version.clone(),
    };
    if base.is_some() && candidate.source_version != source_version {
        return Err(UpdateError::Verification(
            "installed harness version differs from its authenticated project base".to_owned(),
        ));
    }
    let source_snapshot_digest = base.as_ref().map(|ledger| ledger.ledger_digest.clone());
    let base_files = base.as_ref().map_or_else(BTreeMap::new, |ledger| {
        ledger
            .files
            .iter()
            .map(|entry| (entry.path.clone(), entry.content.as_bytes().to_vec()))
            .collect::<BTreeMap<_, _>>()
    });
    let provider_bytes =
        hive_render::project_skill_provider_bytes_in(target).map_err(render_error)?;
    let provider_base = base_files
        .iter()
        .map(|(path, bytes)| (PathBuf::from(path), bytes.clone()))
        .collect();
    let previous_plugin_skills = match base.as_ref() {
        // OV170-100: a provider record of a development build, or of an earlier test package,
        // that does not match its base proves nothing: no Skill counts as plugin-covered.
        Some(ledger) if local_bytes_win || unfinished => hive_render::skill_delivery::covered(
            provider_bytes.as_deref(),
            &provider_base,
            &ledger.product_version,
        )
        .unwrap_or_default(),
        _ => hive_render::skill_delivery::covered(
            provider_bytes.as_deref(),
            &provider_base,
            &source_version,
        )
        .map_err(render_error)?,
    };
    let recorded_plugin;
    // OV170-352: a check that found no plugin restores the shared copies of a compact project.
    let plugin = if let Some(checked) = plugin {
        checked
    } else {
        // OV170-350: a repair or rebuild left a base the record does not match; the project then
        // keeps the recorded choice only while it holds no copy of those Skills.
        recorded_plugin = match RecordedDelivery::read(target, provider_bytes.as_deref())? {
            Some(delivery)
                if (!previous_plugin_skills.is_empty() && !unfinished)
                    || !delivery.has_copies(target, candidate.files.keys())? =>
            {
                delivery.plugin(&candidate.files)
            }
            _ => hive_render::skill_delivery::VerifiedPlugins::default(),
        };
        &recorded_plugin
    };
    let candidate = match incoming {
        Some(candidate) => candidate,
        None => hive_render::project_upgrade_candidate_with_plugin_in(target, plugin)
            .map_err(render_error)?,
    };
    let reviewed_files = review
        .map(|request| request.validate(target, base.as_ref(), &candidate.files))
        .transpose()?
        .unwrap_or_default();
    let mut paths = base_files.keys().cloned().collect::<BTreeSet<_>>();
    paths.extend(candidate.files.keys().cloned());
    // The Hive block of a shared file is never deleted, so an older one without a successor stays.
    paths.extend(left_behind.keys().filter(|path| !is_shared(path)).cloned());
    let mut reports = Vec::new();
    let mut final_files = BTreeMap::new();
    let mut overrides = Vec::new();
    // Every changed path carries one reason; identical bytes are never a change.
    let mut change_reasons = BTreeMap::new();
    for path in paths {
        validate_merge_path(Path::new(&path))?;
        let base_bytes = base_files.get(&path).map(Vec::as_slice);
        let local = read_mergeable(target, &path)?;
        let incoming = candidate.files.get(&path).map(Vec::as_slice);
        if base.is_none() && local.as_deref() == incoming {
            // Safe migration for an unmodified installation created before the
            // project-base ledger existed.
        } else if base.is_none() && local.is_some() {
            return Err(UpdateError::Conflict(format!(
                "modified legacy projection cannot be upgraded without an authenticated base: {path}"
            )));
        }
        // The host plugin provided this file, so its absence is no local deletion: it is merged
        // as the unchanged base and takes the incoming bytes.
        let restore_plugin_file = local.is_none()
            && incoming.is_some()
            && is_hive_skill_projection_path(Path::new(&path))
            && skill_of(&path).is_some_and(|name| previous_plugin_skills.contains(name));
        let occupied = settled.keep_occupied && local.is_some() && base_bytes.is_none();
        let effective_base = if let Some(older) = left_behind.get(&path) {
            Some(older.as_slice())
        } else if base.is_none()
            || occupied
            || (local_bytes_win
                && !restore_plugin_file
                && (local.is_some() || base_bytes.is_some())
                && local.as_deref() != base_bytes)
        {
            // Local bytes win over the incoming ones (a three-way merge with base = incoming). This
            // Hive has no text for a retired file; its record then says what was there (OV170-408).
            incoming.or(base_bytes)
        } else {
            base_bytes
        };
        let merge_local = if restore_plugin_file {
            base_bytes
        } else {
            local.as_deref()
        };
        let merged = if let Some(reviewed) = reviewed_files.get(&path) {
            reviewed.clone()
        } else if is_hive_directive_projection_path(Path::new(&path)) || is_shared(&path) {
            three_way_merge_hive_directive(Path::new(&path), effective_base, merge_local, incoming)?
        } else {
            three_way_merge(Path::new(&path), effective_base, merge_local, incoming)?
        };
        if reconfiguration
            && (merged.omitted_incoming_hunks > 0 || (incoming.is_none() && merged.bytes.is_some()))
        {
            return Err(UpdateError::Conflict(format!("requested settings conflict with preserved local changes: {path}; original files were not changed")));
        }
        let local_full = read_full_optional(target, Path::new(&path))?;
        let final_full = materialize_final(target, &path, merged.bytes.as_deref())?;
        let final_full = keep_local_line_ends(local_full.as_deref(), final_full);
        let changed = local_full.as_deref() != final_full.as_deref();
        if changed {
            final_files.insert(path.clone(), final_full);
            change_reasons.insert(path.clone(), "projection-content");
        }
        if let (Some(incoming), Some(final_bytes)) = (incoming, merged.bytes.as_deref()) {
            if final_bytes != incoming {
                overrides.push(OverrideFile {
                    path: path.clone(),
                    base_digest: sha256_digest(incoming),
                    local_digest: sha256_digest(final_bytes),
                    omitted_incoming_hunks: if source_version == candidate.product_version {
                        merged.omitted_incoming_hunks
                    } else {
                        0
                    },
                });
            }
        }
        reports.push(PathReport {
            path,
            base_digest: effective_base.map(sha256_digest),
            local_digest: local.as_deref().map(sha256_digest),
            incoming_digest: incoming.map(sha256_digest),
            final_digest: merged.bytes.as_deref().map(sha256_digest),
            disposition: merged.disposition,
            omitted_incoming_hunks: merged.omitted_incoming_hunks,
            local_priority: merged.local_priority,
        });
    }
    for (path, bytes) in candidate.support_files {
        // OV160-005: the rendered harness keeps the local worker limits; an old `max_panes`
        // value moves to `max_workers`, and a conflict refuses the whole upgrade.
        let (bytes, migrated) = if path == HARNESS_CONFIG_PATH {
            carry_worker_limits(target, bytes)?
        } else {
            (bytes, false)
        };
        if insert_exact_if_changed(target, &mut final_files, path.clone(), bytes)? {
            if migrated {
                change_reasons.insert(path, "worker-limit-migration");
            } else {
                change_reasons.entry(path).or_insert("setup-support-file");
            }
        }
    }
    for path in candidate.deleted_support_files {
        validate_mutation_path(&path)?;
        if !hive_render::update_path_is_owned(&path).map_err(render_error)? {
            return Err(UpdateError::Conflict(
                "retired setup support path is not owned".into(),
            ));
        }
        if read_full_optional(target, &path)?.is_some() {
            let path = path.to_string_lossy().into_owned();
            final_files.insert(path.clone(), None);
            change_reasons.insert(path, "retired-support-file");
        }
    }
    if insert_exact_if_changed(
        target,
        &mut final_files,
        BASE_PATH.to_owned(),
        candidate.base_ledger,
    )? {
        change_reasons.insert(BASE_PATH.to_owned(), "project-base-ledger");
    }
    // An empty override ledger and an absent one mean the same: no recorded local override.
    // Writing the empty ledger into a project that has none would be a change with no content.
    let override_absent = read_full_optional(target, Path::new(OVERRIDES_PATH))?.is_none();
    if !(overrides.is_empty() && override_absent) {
        let override_bytes = render_override_ledger(&candidate.product_version, overrides)?;
        if insert_exact_if_changed(
            target,
            &mut final_files,
            OVERRIDES_PATH.to_owned(),
            override_bytes,
        )? {
            change_reasons.insert(OVERRIDES_PATH.to_owned(), "project-override-ledger");
        }
    }
    // OV170-313: Hive pages outside the merge base (`.hive/.gitignore` and two READMEs).
    for (path, bytes) in pages::pending(target)? {
        if insert_exact_if_changed(target, &mut final_files, path.to_owned(), bytes)? {
            change_reasons.insert(path.to_owned(), "hive-page");
        }
    }
    let before_cleanup = final_files.keys().cloned().collect::<BTreeSet<_>>();
    plan_legacy_derived_index_cleanup(
        target,
        &mut final_files,
        &source_version,
        &candidate.product_version,
    )?;
    for path in final_files.keys() {
        if !before_cleanup.contains(path) {
            change_reasons.insert(path.clone(), "legacy-derived-index-cleanup");
        }
    }
    let mut changed_paths = final_files.keys().cloned().collect::<Vec<_>>();
    changed_paths.sort();
    let change_reasons = change_reasons_for(&changed_paths, &change_reasons)?;
    let expected_before = changed_paths
        .iter()
        .map(|path| {
            let bytes = read_full_optional(target, Path::new(path))?;
            Ok((
                path.clone(),
                ExpectedBefore {
                    digest: bytes.as_deref().map(sha256_digest),
                    bytes,
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>, UpdateError>>()?;
    let plan_value = json!({
        "schema_version": 1,
        "source_version": source_version,
        "target_version": candidate.product_version,
        "reports": reports,
        "changes": plan_changes(&changed_paths, &final_files, &expected_before)
    });
    let canonical = serde_json_canonicalizer::to_vec(&plan_value)
        .map_err(|error| UpdateError::Internal(error.to_string()))?;
    Ok(UpgradePlan {
        brought_forward: left_behind
            .keys()
            .filter(|path| final_files.contains_key(*path))
            .cloned()
            .collect(),
        source_version,
        source_snapshot_digest,
        target_version: candidate.product_version,
        migration_id: candidate.migration_id,
        normalized_fields: candidate.normalized_fields,
        skill_merges: candidate.skill_merges,
        reports,
        change_reasons,
        final_files,
        expected_before,
        changed_paths,
        plan_digest: sha256_digest(&canonical),
    })
}

/// OV170-346: a compact project left its Skills to the host plugin when it was set up, and an
/// automatic sync, which does not look for the plugin, must not change that shared choice by
/// writing every Skill into the project. Its record stands in for the plugin: the Skills it names,
/// or every Skill when it left none in the project, stay with the plugin. A full-layout project
/// has none.
struct RecordedDelivery {
    host: String,
    /// `None`: the plugin provides every Skill.
    skills: Option<BTreeSet<String>>,
}

impl RecordedDelivery {
    fn read(target: &Dir, record: Option<&[u8]>) -> Result<Option<Self>, UpdateError> {
        let compact =
            read_full_optional(target, Path::new(hive_core::project_store::ANSWERS_PATH))?
                .and_then(|bytes| serde_yaml::from_slice::<Value>(&bytes).ok())
                .is_some_and(|answers| answers["compact_layout"] == true);
        let record = record
            .and_then(|bytes| {
                serde_json::from_slice::<hive_render::skill_delivery::SkillProviders>(bytes).ok()
            })
            .filter(|record| compact && !record.skills.is_empty());
        Ok(record.and_then(|record| {
            Some(Self {
                host: record.provider.strip_prefix("aigent-hive:")?.to_owned(),
                skills: (!record.local_skills.is_empty())
                    .then(|| record.skills.into_keys().collect()),
            })
        }))
    }

    /// Whether the plugin, not the project, holds this file.
    fn provides(&self, path: &str) -> bool {
        is_hive_skill_projection_path(Path::new(path))
            && self
                .skills
                .as_ref()
                .is_none_or(|skills| skill_of(path).is_some_and(|name| skills.contains(name)))
    }

    /// Whether the project holds any of these files all the same: shared copies were on their way
    /// back when something stopped.
    fn has_copies<'a>(
        &self,
        target: &Dir,
        paths: impl Iterator<Item = &'a String>,
    ) -> Result<bool, UpdateError> {
        for path in paths.filter(|path| self.provides(path)) {
            if read_full_optional(target, Path::new(path))?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn plugin(
        &self,
        incoming: &BTreeMap<String, Vec<u8>>,
    ) -> hive_render::skill_delivery::VerifiedPlugins {
        let files = incoming
            .iter()
            .filter(|(path, _)| self.provides(path))
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect();
        hive_render::skill_delivery::VerifiedPlugins::for_host(&self.host, files)
    }

    /// Take the Skills the plugin provides out of a fresh render, so a repair or a rebuild adds no
    /// copy to a compact project (OV170-350). `true`: copies were on their way back, so the
    /// conversion that follows brings all of them.
    fn strip_fresh<T>(target: &Dir, fresh: &mut BTreeMap<String, T>) -> Result<bool, UpdateError> {
        // A project without a readable record made no such choice.
        let record = hive_render::project_skill_provider_bytes_in(target)
            .ok()
            .flatten();
        if let Some(delivery) = Self::read(target, record.as_deref())? {
            if delivery.has_copies(target, fresh.keys())? {
                return Ok(true);
            }
            fresh.retain(|path, _| !delivery.provides(path));
        }
        Ok(false)
    }
}

/// The Skill a `<host folder>/skills/<name>/...` path belongs to.
fn skill_of(path: &str) -> Option<&str> {
    path.split('/').nth(2)
}

/// One reported reason per changed path, in path order. A changed path without a reason is
/// an internal error: no change may leave the report list silently.
const HARNESS_CONFIG_PATH: &str = ".hive/config/harness.toml";

/// Carry the installed worker limits into the rendered harness. The setup render does not know
/// these hand-set keys, so without this an upgrade would silently drop them. `max_panes` is
/// written as `max_workers` (value preserved); returns `true` when that move happened.
fn carry_worker_limits(target: &Dir, rendered: Vec<u8>) -> Result<(Vec<u8>, bool), UpdateError> {
    use hive_core::containment::{self, LimitSource};
    let Some(local) = read_full_optional(target, Path::new(HARNESS_CONFIG_PATH))? else {
        return Ok((rendered, false));
    };
    let local = std::str::from_utf8(&local).map_err(|_| {
        UpdateError::Verification("installed harness config is not UTF-8".to_owned())
    })?;
    let refuse = |error: containment::LimitError| {
        UpdateError::Conflict(format!(
            "{HARNESS_CONFIG_PATH}: {error}; original files were not changed"
        ))
    };
    let limits = containment::worker_limits_from_harness(local).map_err(refuse)?;
    let seconds_set = toml::from_str::<toml::Table>(local)
        .is_ok_and(|table| table.contains_key(containment::MAX_WORKER_SECONDS_KEY));
    if limits.source == LimitSource::Default && !seconds_set {
        return Ok((rendered, false));
    }
    let mut text = String::from_utf8(rendered)
        .map_err(|_| UpdateError::Internal("rendered harness config is not UTF-8".to_owned()))?;
    if containment::worker_limits_from_harness(&text)
        .map_err(refuse)?
        .source
        != LimitSource::Default
    {
        return Err(UpdateError::Internal(
            "rendered harness config already sets worker limits".to_owned(),
        ));
    }
    let mut lines = String::new();
    if limits.source != LimitSource::Default {
        lines += &[
            containment::MAX_WORKERS_KEY,
            " = ",
            &limits.max_workers.to_string(),
            "\n",
        ]
        .concat();
    }
    if seconds_set {
        lines += &[
            containment::MAX_WORKER_SECONDS_KEY,
            " = ",
            &limits.max_worker_seconds.to_string(),
            "\n",
        ]
        .concat();
    }
    // Top-level keys must precede the first table header.
    let insert_at = text
        .match_indices("\n[")
        .next()
        .map_or(text.len(), |(index, _)| index + 1);
    if insert_at == text.len() && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let insert_at = insert_at.min(text.len());
    text.insert_str(insert_at, &lines);
    let carried = containment::worker_limits_from_harness(&text).map_err(refuse)?;
    if carried.max_workers != limits.max_workers
        || carried.max_worker_seconds != limits.max_worker_seconds
    {
        return Err(UpdateError::Internal(
            "worker limits were not preserved in the rendered harness".to_owned(),
        ));
    }
    Ok((
        text.into_bytes(),
        matches!(
            limits.source,
            LimitSource::LegacyMaxPanes | LimitSource::BothSame
        ),
    ))
}

fn change_reasons_for(
    changed_paths: &[String],
    reasons: &BTreeMap<String, &'static str>,
) -> Result<Vec<Value>, UpdateError> {
    changed_paths
        .iter()
        .map(|path| {
            reasons
                .get(path)
                .map(|reason| json!({"path": path, "reason": reason}))
                .ok_or_else(|| {
                    UpdateError::Internal(format!("changed path has no upgrade report: {path}"))
                })
        })
        .collect()
}

fn plan_legacy_derived_index_cleanup(
    target: &Dir,
    final_files: &mut BTreeMap<String, Option<Vec<u8>>>,
    source_version: &str,
    target_version: &str,
) -> Result<(), UpdateError> {
    if !is_legacy_070_migration(source_version, target_version) {
        return Ok(());
    }
    for path in LEGACY_DERIVED_INDEX_PATHS {
        if read_full_optional(target, Path::new(path))?.is_some() {
            final_files.insert(path.to_owned(), None);
        }
    }
    Ok(())
}

fn is_legacy_070_migration(source_version: &str, target_version: &str) -> bool {
    source_version == "0.7.0"
        && release_version(target_version).is_some_and(|target| target > (0, 7, 0))
}

fn release_version(version: &str) -> Option<(u64, u64, u64)> {
    let release = version
        .split_once('-')
        .map_or(version, |(release, _)| release);
    let mut components = release.split('.');
    let version = (
        components.next()?.parse().ok()?,
        components.next()?.parse().ok()?,
        components.next()?.parse().ok()?,
    );
    components.next().is_none().then_some(version)
}

fn read_base_ledger(
    target: &Dir,
    current_incoming: Option<&BTreeMap<String, Vec<u8>>>,
) -> Result<Option<BaseLedger>, UpdateError> {
    let Some(bytes) = read_bounded_optional(target, Path::new(BASE_PATH), MAX_LEDGER_BYTES)? else {
        return Ok(None);
    };
    let ledger: BaseLedger = serde_json::from_slice(&bytes)
        .map_err(|error| UpdateError::Verification(format!("invalid project base: {error}")))?;
    if ledger.schema_version != 1 || ledger.product_version.is_empty() {
        return Err(UpdateError::Verification(
            "project base metadata is invalid".to_owned(),
        ));
    }
    let mut value =
        serde_json::to_value(&ledger).map_err(|error| UpdateError::Internal(error.to_string()))?;
    value
        .as_object_mut()
        .expect("base ledger is an object")
        .remove("ledger_digest");
    let canonical = serde_json_canonicalizer::to_vec(&value)
        .map_err(|error| UpdateError::Internal(error.to_string()))?;
    if ledger.ledger_digest != sha256_digest(&canonical) {
        return Err(UpdateError::Verification(
            "project base digest is invalid".to_owned(),
        ));
    }
    // Git for Windows checks text out with CRLF line ends when `core.autocrlf=true` (its
    // default); the ledger is the same canonical record either way (OV170-081).
    if lf_line_ends(bytes) != canonical_json(&ledger)? {
        return Err(UpdateError::Verification(
            "project base bytes are not canonical".to_owned(),
        ));
    }
    let mut previous = None;
    for entry in &ledger.files {
        validate_merge_path(Path::new(&entry.path))?;
        if previous.is_some_and(|path: &str| path >= entry.path.as_str())
            || entry.content_digest != sha256_digest(entry.content.as_bytes())
            || !matches!(entry.kind.as_str(), "skill" | "directive" | "shared-marker")
        {
            return Err(UpdateError::Verification(
                "project base file inventory is invalid".to_owned(),
            ));
        }
        previous = Some(&entry.path);
    }
    validate_base_package_origin(&ledger)?;
    if ledger.product_version == env!("CARGO_PKG_VERSION") {
        if let Some(incoming) = current_incoming.filter(|_| {
            !is_development_base(&ledger)
                && package_relation(&ledger, env!("HIVE_PACKAGE_VERSION")) == PackageRelation::Same
        }) {
            authenticate_current_base(&ledger, incoming)?;
        }
    } else {
        authenticate_historical_base(target, &ledger)?;
    }
    Ok(Some(ledger))
}

fn validate_base_package_origin(ledger: &BaseLedger) -> Result<(), UpdateError> {
    let Some(package) = ledger.package_version.as_deref() else {
        return Ok(());
    };
    if package == ledger.product_version {
        return Ok(());
    }
    let test_prefix = format!("{}-test.", ledger.product_version);
    let valid = package == format!("{}-dev", ledger.product_version)
        || package == format!("{}-test", ledger.product_version)
        || package.strip_prefix(&test_prefix).is_some_and(|number| {
            !number.is_empty()
                && !number.starts_with('0')
                && number.bytes().all(|byte| byte.is_ascii_digit())
        });
    if !valid {
        return Err(UpdateError::Verification(
            "project base package origin is invalid".to_owned(),
        ));
    }
    // The approved 0.14.0 predecessor includes this exact published test package.
    // read_base_ledger still authenticates every file against its frozen public source.
    if ledger.product_version == "0.13.2" && package == "0.13.2-test.2" {
        return Ok(());
    }
    // OV170-040: another package of the current product (an earlier test package, or a test
    // package under the stable binary) is accepted only through the unedited-files path in
    // `prepare_candidate`; a test package of any other product is never a compatibility target.
    if ledger.product_version != env!("CARGO_PKG_VERSION") {
        return Err(UpdateError::Unsupported(format!(
            "project base was generated by {package}; test and development packages are not stable backward-compatibility targets"
        )));
    }
    Ok(())
}

/// The exact package that generated a ledger.
///
/// Every published package of this product records `package_version` (stable included), so a
/// ledger of this product without it was written by a pre-release development build: it ranks
/// as `-dev`, the earliest package, and the next sync moves it forward instead of reading it as
/// the stable release. Ledgers of other products keep their product version (historical stable
/// bases never recorded a package).
fn ledger_package(ledger: &BaseLedger) -> String {
    match ledger.package_version.as_deref() {
        Some(package) => package.to_owned(),
        None if ledger.product_version == env!("CARGO_PKG_VERSION") => {
            format!("{}-dev", ledger.product_version)
        }
        None => ledger.product_version.clone(),
    }
}

/// Order of the packages of one product: `-dev` < `-test` < `-test.N` (ascending) < stable.
/// `None` for a string that is not a package of `product`.
fn package_rank(product: &str, package: &str) -> Option<(u8, u64)> {
    let suffix = package.strip_prefix(product)?;
    match suffix {
        "" => Some((3, 0)),
        "-dev" => Some((0, 0)),
        "-test" => Some((1, 0)),
        _ => {
            let number = suffix.strip_prefix("-test.")?;
            if number.is_empty()
                || number.starts_with('0')
                || !number.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            Some((2, number.parse().ok()?))
        }
    }
}

/// How the package that wrote a ledger relates to the running package (OV170-040, OV170-045).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageRelation {
    /// Another product version, or the same package: product versions decide.
    Same,
    /// An earlier package of this product: sync moves forward to the running package.
    Prior,
    /// A later package of this product (or one this build cannot order): never rewritten back.
    Newer,
}

/// Whether `installed` is an earlier package than `running`. A `-dev` build only counts as newer
/// or older by its product version, because a developer build has no place among the tests.
pub(crate) fn is_older_package(installed: &str, running: &str) -> bool {
    let product = |package: &str| {
        crate::user_install::parse_three_part_version(package.split('-').next().unwrap_or(package))
            .ok()
    };
    let (Some(old), Some(new)) = (product(installed), product(running)) else {
        return false;
    };
    if old != new {
        return old < new;
    }
    if [installed, running]
        .iter()
        .any(|package| package.ends_with("-dev"))
    {
        return false;
    }
    let base = running.split('-').next().unwrap_or(running);
    match (package_rank(base, installed), package_rank(base, running)) {
        (Some(installed), Some(running)) => installed < running,
        _ => false,
    }
}

fn package_relation(ledger: &BaseLedger, running: &str) -> PackageRelation {
    let product = env!("CARGO_PKG_VERSION");
    let recorded = ledger_package(ledger);
    if ledger.product_version != product || recorded == running {
        return PackageRelation::Same;
    }
    match (
        package_rank(product, &recorded),
        package_rank(product, running),
    ) {
        (Some(recorded), Some(running)) if recorded < running => PackageRelation::Prior,
        _ => PackageRelation::Newer,
    }
}

/// OV170-100: a base of this product with no package recorded, written by a pre-release
/// development build. Stable and test packages always record their package.
fn is_development_base(ledger: &BaseLedger) -> bool {
    ledger.package_version.is_none() && ledger.product_version == env!("CARGO_PKG_VERSION")
}

/// OV170-040: the ledger is for this product version but an earlier package (for example
/// `0.17.0-test.1` read by `0.17.0-test.2` or by stable `0.17.0`).
fn is_prior_package(ledger: &BaseLedger) -> bool {
    package_relation(ledger, env!("HIVE_PACKAGE_VERSION")) == PackageRelation::Prior
}

/// OV170-045: the ledger was written by a later package of this product (stable read by a test
/// package, or any published package read by a `-dev` build); this Hive must not write it.
fn ensure_not_newer_package(ledger: &BaseLedger) -> Result<(), UpdateError> {
    if package_relation(ledger, env!("HIVE_PACKAGE_VERSION")) == PackageRelation::Newer {
        return Err(UpdateError::Unsupported(format!(
            "project Hive files were written by {}, newer than this Hive {}; update Hive instead",
            ledger_package(ledger),
            env!("HIVE_PACKAGE_VERSION")
        )));
    }
    Ok(())
}

/// OV170-346: the files that prove an upgrade wrote only part of the project and lost its record:
/// they already hold the text this Hive writes while the installed record still names an earlier
/// package's text. Any other difference is legitimate: an edit Hive recorded as a local override,
/// an edit nobody recorded yet, or a file that is absent because a host plugin provides it or the
/// user deleted it.
fn partly_written(
    target: &Dir,
    ledger: &BaseLedger,
    incoming: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<String>, UpdateError> {
    let mut written = Vec::new();
    for (path, state) in sync::file_states(target, ledger)? {
        if state == sync::FileState::UnrecordedChange
            && read_mergeable(target, &path)?.as_ref() == incoming.get(&path)
        {
            written.push(path);
        }
    }
    Ok(written)
}

/// [`partly_written`] for a project nobody rendered yet. The render runs only when a file differs
/// from the record without an explanation.
fn partly_written_files(target: &Dir, ledger: &BaseLedger) -> Result<Vec<String>, UpdateError> {
    if !sync::file_states(target, ledger)?
        .iter()
        .any(|(_, state)| *state == sync::FileState::UnrecordedChange)
    {
        return Ok(Vec::new());
    }
    let candidate = project_upgrade_candidate_in(target).map_err(render_error)?;
    partly_written(target, ledger, &candidate.files)
}

/// OV170-350: the settings layout only an unfinished writer leaves. A journaled write first moves
/// the stored records out of `project.lock` into their old files ([`store::unfold`]) and moves
/// them back as its last step, so a project that has both halves of the pair but keeps its base in
/// the old file was left in between, whatever happened to its files and to the journal since. The
/// files are tracked, so a commit or a clone keeps the proof.
fn left_unfolded(target: &Dir) -> bool {
    let physical = |path: &str| read_physical_bounded(target, Path::new(path), MAX_LOCK_BYTES);
    let text = |path: &str| {
        physical(path)
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(lf_line_ends(bytes)).ok())
    };
    let (Some(settings), Some(lock)) = (text(sync::PROJECT_TOML), text(sync::PROJECT_LOCK)) else {
        return false;
    };
    // Test packages from before the settings moved (OV170-036) always had this layout; their
    // `project.toml` has no Hive region.
    settings
        .lines()
        .any(|line| line == hive_core::project_store::SETTINGS_REGION_MARKER)
        && hive_core::project_store::lock_contents(&lock)
            .is_ok_and(|stored| !stored.contains_key(BASE_PATH))
        && physical(BASE_PATH).is_ok_and(|base| base.is_some())
        // `hive update --target` recovers its own transaction.
        && matches!(physical(UPDATE_JOURNAL_PATH), Ok(None))
}

/// The files an unfinished writer left unexplained: neither the installed record nor a recorded
/// local override describes them. Which of them are Hive's text and which are a person's edit is
/// for the repair to settle; taking all of them for edits would keep old Hive text for good.
fn unexplained_files(target: &Dir, ledger: &BaseLedger) -> Result<Vec<String>, UpdateError> {
    if !left_unfolded(target)
        || package_relation(ledger, env!("HIVE_PACKAGE_VERSION")) == PackageRelation::Newer
        || sync::version(&ledger.product_version) > sync::version(env!("CARGO_PKG_VERSION"))
    {
        return Ok(Vec::new());
    }
    Ok(sync::file_states(target, ledger)?
        .into_iter()
        .filter(|(_, state)| {
            matches!(
                state,
                sync::FileState::UnrecordedChange | sync::FileState::Missing
            )
        })
        .map(|(path, _)| path)
        .collect())
}

/// Refuse to take what a stopped upgrade left for the user's edits; the repair sorts it out.
fn ensure_not_left_unfolded(target: &Dir, ledger: &BaseLedger) -> Result<(), UpdateError> {
    let files = unexplained_files(target, ledger)?;
    if files.is_empty() {
        return Ok(());
    }
    let mut files = repair::present(target, files);
    if files.is_empty() {
        files.push("the missing files".to_owned());
    }
    Err(UpdateError::Unsupported(format!(
        "an upgrade stopped part-way: the project settings are still in their old files and the installed record does not explain {}; run `hive project repair --target \"<project>\"`",
        files.join(", ")
    )))
}

/// An upgrade that stopped part-way and lost its record goes to `hive project repair`, which asks
/// about the user's edits; every other project of an earlier package moves forward by itself.
fn ensure_not_partly_written(
    target: &Dir,
    ledger: &BaseLedger,
    incoming: &BTreeMap<String, Vec<u8>>,
) -> Result<(), UpdateError> {
    let written = partly_written(target, ledger, incoming)?;
    if written.is_empty() {
        return Ok(());
    }
    Err(UpdateError::Unsupported(format!(
        "an upgrade from {} stopped part-way: {} already hold(s) this Hive's text while the installed record does not; run `hive project repair --target \"<project>\"`",
        ledger_package(ledger),
        written.join(", ")
    )))
}

fn authenticate_current_base(
    ledger: &BaseLedger,
    incoming: &BTreeMap<String, Vec<u8>>,
) -> Result<(), UpdateError> {
    let current = authenticate_base_bytes(ledger, incoming);
    if current.is_ok() {
        return current;
    }
    let reference = HistoricalProjectBase {
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        files: incoming
            .iter()
            .map(|(path, bytes)| {
                Ok(hive_render::HistoricalProjectBaseFile {
                    path: path.clone(),
                    kind: expected_base_kind(path)?.to_owned(),
                    content_digest: sha256_digest(bytes),
                    content: bytes.clone(),
                })
            })
            .collect::<Result<Vec<_>, UpdateError>>()?,
    };
    for snapshot in historical_published_project_snapshots(&reference) {
        if authenticate_full_historical_base(ledger, &snapshot.base).is_ok() {
            return Err(UpdateError::Unsupported(format!(
                "project base matches test package {}; a different test generation is not a stable compatibility target",
                snapshot.published_version
            )));
        }
    }
    current
}

fn authenticate_base_bytes(
    ledger: &BaseLedger,
    incoming: &BTreeMap<String, Vec<u8>>,
) -> Result<(), UpdateError> {
    if ledger.files.len() != incoming.len() {
        return Err(UpdateError::Verification(
            "current-version project base inventory differs from the authenticated binary"
                .to_owned(),
        ));
    }
    for entry in &ledger.files {
        if incoming.get(&entry.path).map(Vec::as_slice) != Some(entry.content.as_bytes())
            || entry.kind != expected_base_kind(&entry.path)?
        {
            return Err(UpdateError::Verification(format!(
                "current-version project base differs from the authenticated binary: {}",
                entry.path
            )));
        }
    }
    Ok(())
}

fn expected_base_kind(path: &str) -> Result<&'static str, UpdateError> {
    if is_shared(path) {
        Ok("shared-marker")
    } else if is_hive_skill_projection_path(Path::new(path)) {
        Ok("skill")
    } else if is_hive_directive_projection_path(Path::new(path)) {
        Ok("directive")
    } else {
        Err(UpdateError::Verification(format!(
            "project base contains an unsupported authenticated path: {path}"
        )))
    }
}

fn authenticate_historical_base(target: &Dir, ledger: &BaseLedger) -> Result<(), UpdateError> {
    if requires_full_historical_project_base(&ledger.product_version) {
        let expected = historical_project_upgrade_candidate_in(target, &ledger.product_version)
            .map_err(render_error)?;
        let exact = authenticate_full_historical_base(ledger, &expected);
        if exact.is_ok() {
            return exact;
        }
        for snapshot in historical_published_project_snapshots(&expected) {
            if authenticate_full_historical_base(ledger, &snapshot.base).is_ok() {
                return Err(UpdateError::Unsupported(format!(
                    "project base matches test package {}; test packages are not historical stable compatibility targets",
                    snapshot.published_version
                )));
            }
        }
        return exact;
    }
    let skills = historical_builtin_skills(&ledger.product_version).map_err(|error| {
        if error.code() == "hive.skill-history-unsupported" {
            UpdateError::Unsupported(format!(
                "historical project base {} is not embedded in this binary",
                ledger.product_version
            ))
        } else {
            UpdateError::Internal(format!(
                "embedded historical project base registry is invalid: {error}"
            ))
        }
    })?;
    let expected_agents = skills
        .iter()
        .map(|skill| {
            (
                format!(".agents/skills/{}/SKILL.md", skill.name),
                skill.content_digest.as_str(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let expected_claude = skills
        .iter()
        .map(|skill| {
            (
                format!(".claude/skills/{}/SKILL.md", skill.name),
                skill.content_digest.as_str(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let actual = ledger
        .files
        .iter()
        .map(|entry| (entry.path.clone(), entry.content_digest.as_str()))
        .collect::<BTreeMap<_, _>>();
    if ledger.files.iter().any(|entry| entry.kind != "skill")
        || (actual != expected_agents && actual != expected_claude)
    {
        return Err(UpdateError::Verification(format!(
            "historical project base {} differs from the authenticated built-in registry",
            ledger.product_version
        )));
    }
    Ok(())
}

fn authenticate_full_historical_base(
    ledger: &BaseLedger,
    expected: &HistoricalProjectBase,
) -> Result<(), UpdateError> {
    if ledger.product_version != expected.product_version
        || ledger.files.len() != expected.files.len()
    {
        return Err(UpdateError::Verification(format!(
            "historical project base {} has a partial full-ledger inventory (installed={}, expected={})",
            ledger.product_version,
            ledger.files.len(),
            expected.files.len()
        )));
    }
    for (entry, expected_entry) in ledger.files.iter().zip(&expected.files) {
        if entry.path != expected_entry.path
            || entry.kind != expected_entry.kind
            || entry.content_digest != expected_entry.content_digest
            || entry.content.as_bytes() != expected_entry.content
        {
            return Err(UpdateError::Verification(format!(
                "project base {} has no authenticated stable source match at {}; legacy product-only metadata does not establish stable package origin, and test packages are not backward-compatibility targets",
                ledger.product_version, entry.path
            )));
        }
    }
    Ok(())
}

fn render_override_ledger(
    product_version: &str,
    mut files: Vec<OverrideFile>,
) -> Result<Vec<u8>, UpdateError> {
    files.sort_by(|left, right| left.path.cmp(&right.path));
    let mut value = json!({
        "schema_version": 1,
        "product_version": product_version,
        "files": files
    });
    let canonical = serde_json_canonicalizer::to_vec(&value)
        .map_err(|error| UpdateError::Internal(error.to_string()))?;
    value
        .as_object_mut()
        .expect("override payload is an object")
        .insert(
            "ledger_digest".to_owned(),
            Value::String(sha256_digest(&canonical)),
        );
    let mut bytes = serde_json_canonicalizer::to_vec(&value)
        .map_err(|error| UpdateError::Internal(error.to_string()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn insert_exact_if_changed(
    target: &Dir,
    final_files: &mut BTreeMap<String, Option<Vec<u8>>>,
    path: String,
    bytes: Vec<u8>,
) -> Result<bool, UpdateError> {
    validate_mutation_path(Path::new(&path))?;
    let local = read_full_optional(target, Path::new(&path))?;
    // A CRLF checkout of the same text is unchanged and a changed file keeps CRLF (OV170-084).
    let bytes = keep_local_line_ends(local.as_deref(), Some(bytes)).unwrap_or_default();
    if local.as_deref() != Some(bytes.as_slice()) {
        final_files.insert(path, Some(bytes));
        return Ok(true);
    }
    Ok(false)
}

fn materialize_final(
    target: &Dir,
    path: &str,
    mergeable: Option<&[u8]>,
) -> Result<Option<Vec<u8>>, UpdateError> {
    if !is_shared(path) {
        return Ok(mergeable.map(<[u8]>::to_vec));
    }
    let Some(marker) = mergeable else {
        // The user deleted the file or took Hive's block out: what is there stays (OV170-364).
        if read_mergeable(target, path)?.is_none() {
            return read_full_optional(target, Path::new(path));
        }
        return Err(UpdateError::Conflict(format!(
            "shared guidance marker cannot be deleted: {path}"
        )));
    };
    let current = read_full_optional(target, Path::new(path))?.unwrap_or_default();
    let current = if crlf_only(&current) {
        lf_line_ends(current)
    } else {
        current
    };
    replace_marker(path, &current, marker).map(Some)
}

/// Every line ends with CRLF: what `git checkout` writes with `core.autocrlf=true`.
fn crlf_only(bytes: &[u8]) -> bool {
    let mut saw_crlf = false;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            if index == 0 || bytes[index - 1] != b'\r' {
                return false;
            }
            saw_crlf = true;
        }
    }
    saw_crlf
}

/// A CRLF checkout keeps CRLF, so an unchanged file stays byte-equal and a changed one is
/// written back in CRLF. Any other local file gets the final bytes as they are (OV170-081).
fn keep_local_line_ends(local: Option<&[u8]>, final_full: Option<Vec<u8>>) -> Option<Vec<u8>> {
    if local.is_some_and(crlf_only) {
        final_full.map(|bytes| crlf_line_ends(&lf_line_ends(bytes)))
    } else {
        final_full
    }
}

fn crlf_line_ends(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 16);
    for byte in bytes {
        if *byte == b'\n' {
            out.push(b'\r');
        }
        out.push(*byte);
    }
    out
}

/// Hive renders LF line ends. A checkout with `core.autocrlf=true` turns them into CRLF, which
/// is the same text, so comparisons and merges read every managed file with LF and a CRLF file
/// is written back with CRLF (OV170-081).
fn lf_line_ends(bytes: Vec<u8>) -> Vec<u8> {
    if !bytes.windows(2).any(|pair| pair == b"\r\n") {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
            index += 1;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

fn read_mergeable(target: &Dir, path: &str) -> Result<Option<Vec<u8>>, UpdateError> {
    let Some(bytes) = read_full_optional(target, Path::new(path))? else {
        return Ok(None);
    };
    let bytes = lf_line_ends(bytes);
    if is_shared(path) {
        let (start, end) = marker_bounds(path)?;
        let holds = |marker: &str| {
            bytes
                .windows(marker.len())
                .any(|window| window == marker.as_bytes())
        };
        if !holds(start) && !holds(end) {
            return Ok(None);
        }
        extract_marker(path, &bytes).map(Some)
    } else {
        Ok(Some(bytes))
    }
}

fn extract_marker(path: &str, bytes: &[u8]) -> Result<Vec<u8>, UpdateError> {
    let (start_marker, end_marker) = marker_bounds(path)?;
    let text = std::str::from_utf8(bytes)
        .map_err(|_| UpdateError::Conflict("shared guidance is not UTF-8".to_owned()))?;
    let starts = text.match_indices(start_marker).collect::<Vec<_>>();
    let ends = text.match_indices(end_marker).collect::<Vec<_>>();
    if starts.len() != 1 || ends.len() != 1 || starts[0].0 >= ends[0].0 {
        return Err(UpdateError::Conflict(
            format!("{path} has missing, duplicate, nested, or malformed Hive markers; restore its AIGENT-HIVE start and end lines, or restore the file from Git"),
        ));
    }
    let end = ends[0].0 + ends[0].1.len();
    let mut marker = text.as_bytes()[starts[0].0..end].to_vec();
    marker.push(b'\n');
    Ok(marker)
}

fn replace_marker(path: &str, current: &[u8], marker: &[u8]) -> Result<Vec<u8>, UpdateError> {
    if current.is_empty() {
        return Ok(marker.to_vec());
    }
    let text = std::str::from_utf8(current)
        .map_err(|_| UpdateError::Conflict("shared guidance is not UTF-8".to_owned()))?;
    let (start_marker, end_marker) = marker_bounds(path)?;
    let starts = text.match_indices(start_marker).collect::<Vec<_>>();
    let ends = text.match_indices(end_marker).collect::<Vec<_>>();
    if starts.is_empty() && ends.is_empty() {
        let mut output = current.to_vec();
        if !output.ends_with(b"\n") {
            output.push(b'\n');
        }
        output.push(b'\n');
        output.extend_from_slice(marker);
        return Ok(output);
    }
    if starts.len() != 1 || ends.len() != 1 || starts[0].0 >= ends[0].0 {
        return Err(UpdateError::Conflict(
            "shared guidance has malformed Hive markers".to_owned(),
        ));
    }
    let end = ends[0].0 + ends[0].1.len();
    let mut output = Vec::new();
    output.extend_from_slice(&current[..starts[0].0]);
    output.extend_from_slice(marker.strip_suffix(b"\n").unwrap_or(marker));
    output.extend_from_slice(&current[end..]);
    Ok(output)
}

fn is_shared(path: &str) -> bool {
    matches!(
        path,
        "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | FORMATTER_IGNORE_PATH
    )
}

fn marker_bounds(path: &str) -> Result<(&'static str, &'static str), UpdateError> {
    match path {
        "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" => {
            Ok(("<!-- AIGENT-HIVE:START -->", "<!-- AIGENT-HIVE:END -->"))
        }
        FORMATTER_IGNORE_PATH => Ok((FORMATTER_MARKER_START, FORMATTER_MARKER_END)),
        _ => Err(UpdateError::Verification(format!(
            "unsupported shared marker path: {path}"
        ))),
    }
}

fn validate_merge_path(path: &Path) -> Result<(), UpdateError> {
    if is_hive_skill_projection_path(path) {
        validate_hive_skill_projection_relative(path)
    } else if is_hive_directive_projection_path(path) {
        validate_hive_directive_projection_relative(path)
    } else if path.to_str().is_some_and(is_shared) {
        validate_project_relative(path)
    } else {
        return Err(UpdateError::Verification(format!(
            "project base contains a non-mergeable path: {}",
            path.display()
        )));
    }
    .map_err(|error| UpdateError::Verification(error.to_string()))
}

fn validate_mutation_path(path: &Path) -> Result<(), UpdateError> {
    if is_hive_skill_projection_path(path) {
        validate_hive_skill_projection_relative(path)
    } else if is_hive_directive_projection_path(path) {
        validate_hive_directive_projection_relative(path)
    } else {
        validate_project_relative(path)
    }
    .map_err(|error| UpdateError::Verification(error.to_string()))
}

fn read_full_optional(target: &Dir, relative: &Path) -> Result<Option<Vec<u8>>, UpdateError> {
    read_bounded_optional(target, relative, u64::MAX)
}

/// Largest `.hive/project.lock`: it stores the base ledger and the other Hive records (OV170-036).
const MAX_LOCK_BYTES: u64 = 4 * MAX_LEDGER_BYTES;

/// Read a project file. A setting moved into `.hive/project.toml` or `.hive/project.lock`
/// (OV170-036) is read from there first, then from its old file if it has not moved yet.
fn read_bounded_optional(
    target: &Dir,
    relative: &Path,
    limit: u64,
) -> Result<Option<Vec<u8>>, UpdateError> {
    let stored = hive_core::project_store::read_stored(
        relative,
        |home| read_physical_bounded(target, home, MAX_LOCK_BYTES),
        UpdateError::Verification,
    )?;
    if let Some(bytes) = stored {
        if bytes.len() as u64 > limit {
            return Err(UpdateError::Verification(format!(
                "stored project setting is too large: {}",
                relative.display()
            )));
        }
        return Ok(Some(bytes));
    }
    read_physical_bounded(target, relative, limit)
}

/// Read one file on disk only, never a stored setting.
fn read_physical_bounded(
    target: &Dir,
    relative: &Path,
    limit: u64,
) -> Result<Option<Vec<u8>>, UpdateError> {
    validate_mutation_path(relative)?;
    let Some((parent, file_name)) = capability_parent(target, relative, false)? else {
        return Ok(None);
    };
    match parent.symlink_metadata(&file_name) {
        Ok(metadata)
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > limit =>
        {
            Err(UpdateError::Verification(format!(
                "bounded project ledger is not a safe regular file: {}",
                relative.display()
            )))
        }
        Ok(metadata) => {
            let mut options = OpenOptions::new();
            options.read(true).follow(FollowSymlinks::No);
            let bytes = held_file::wait_for(relative.display(), || {
                let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
                parent
                    .open_with(&file_name, &options)?
                    .take(limit.saturating_add(1))
                    .read_to_end(&mut bytes)?;
                Ok(bytes)
            })
            .map_err(io_error)?;
            if bytes.len() as u64 != metadata.len() || bytes.len() as u64 > limit {
                return Err(UpdateError::Conflict(format!(
                    "project upgrade path changed during read: {}",
                    relative.display()
                )));
            }
            Ok(Some(bytes))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn apply(target: &Dir, plan: &UpgradePlan) -> Result<ProjectResult, UpdateError> {
    let fail_after = if cfg!(debug_assertions) {
        std::env::var("HIVE_PROJECT_UPGRADE_FAIL_AFTER")
            .ok()
            .and_then(|value| value.parse().ok())
    } else {
        None
    };
    if plan.changed_paths.is_empty() {
        return apply_with_failure_after(target, plan, fail_after);
    }
    // The journal writes old paths: give each moved setting back its one old file first
    // (OV170-036). The caller moves them into project.toml/project.lock again afterwards.
    let unfolded = store::unfold(target)?;
    let result = apply_with_failure_after(target, plan, fail_after);
    if let (Err(error), Some(snapshot)) = (&result, unfolded.as_ref()) {
        // A left journal needs the old files as they are for --recover.
        if !matches!(error, UpdateError::RecoveryRequired(_)) {
            store::restore(target, snapshot)?;
        }
    }
    result
}

/// Apply a reviewed plan and move the settings back into `project.toml`/`project.lock`.
fn apply_and_record(
    target_dir: &Dir,
    target: &Path,
    plan: &UpgradePlan,
    user_root: Option<&Path>,
) -> Result<ProjectResult, UpdateError> {
    // Settings move back to their old files and out again around the write, so the steps below
    // also name files that end up as they were, or that never exist. Name real changes only.
    let read = |path: &str| std::fs::read(target.join(path)).ok();
    let before: BTreeMap<String, Option<Vec<u8>>> = plan
        .changed_paths
        .iter()
        .map(String::as_str)
        .chain(
            hive_core::project_store::STORED
                .iter()
                .map(|entry| entry.path),
        )
        .chain([sync::PROJECT_TOML, sync::PROJECT_LOCK])
        .map(|path| (path.to_owned(), read(path)))
        .collect();
    let mut applied = apply_retiring_leftover_claims(target_dir, target, plan, user_root)?;
    for path in record_settings(target_dir)? {
        if !applied.changed_paths.contains(&path) {
            applied.changed_paths.push(path);
        }
    }
    applied
        .changed_paths
        .retain(|path| before.get(path).is_none_or(|bytes| *bytes != read(path)));
    Ok(applied)
}

/// Give moved settings back their old files before a writer that only knows old paths (project
/// setup, `hive update --target`). The project stays in the old layout until
/// [`record_project_settings`] or the next `hive project sync` moves them again (OV170-036).
pub(crate) fn unfold_project_settings(target: &Path) -> Result<(), UpdateError> {
    let dir = open_target_capability(target)?;
    store::unfold(&dir).map(|_| ())
}

/// Move old settings files into `project.toml`/`project.lock`, creating the pair when the
/// project has a base ledger but no `project.toml` yet; returns the changed paths.
pub(crate) fn record_project_settings(target: &Path) -> Result<Vec<String>, UpdateError> {
    let dir = open_target_capability(target)?;
    record_settings(&dir)
}

/// Move the settings back after a writer failed or was recovered and its files are settled again;
/// left in their old files they would be the mark of a stopped upgrade ([`left_unfolded`]). With
/// the journal of `hive update --target` still there, its recovery needs the files as they are,
/// and a project without `project.toml` never had the settings moved.
fn close_settings(target: &Dir) -> Result<(), UpdateError> {
    let present = |path: &str, limit| {
        read_physical_bounded(target, Path::new(path), limit).map(|bytes| bytes.is_some())
    };
    if present(sync::PROJECT_TOML, store::MAX_SETTINGS_BYTES)?
        && !present(UPDATE_JOURNAL_PATH, MAX_LOCK_BYTES)?
    {
        record_settings(target)?;
    }
    Ok(())
}

/// [`close_settings`] for `hive update --target`.
pub(crate) fn close_project_settings(target: &Path) -> Result<(), UpdateError> {
    close_settings(&open_target_capability(target)?)
}

/// After a writer that only knows old paths (project setup, project refresh, `hive update
/// --target`, `project upgrade --apply`), move old settings files into
/// `project.toml`/`project.lock`. 0.17.0 leaves no old structure: a project with a base ledger
/// but no `project.toml` gets one with the ledger's MAJOR.MINOR range, the same range
/// `hive project sync` would choose. A folder without a base ledger is not set up yet and stays
/// untouched.
fn record_settings(target: &Dir) -> Result<Vec<String>, UpdateError> {
    let range = if let Some(settings) = read_physical_bounded(
        target,
        Path::new(sync::PROJECT_TOML),
        store::MAX_SETTINGS_BYTES,
    )? {
        sync::parse_settings(&String::from_utf8_lossy(&settings)).map_err(|error| {
            UpdateError::Input(format!("{} is invalid: {error}", sync::PROJECT_TOML))
        })?
    } else {
        let Some(ledger) = read_base_ledger(target, None)? else {
            return Ok(Vec::new());
        };
        let version = sync::version(&ledger.product_version).ok_or_else(|| {
            UpdateError::Verification("project base version is invalid".to_owned())
        })?;
        sync::Range::of(version)
    };
    let recorded = store::record(target, range).map_err(|error| {
        UpdateError::Conflict(format!(
            "project files were written, but moving settings into {} failed: {error}",
            sync::PROJECT_TOML
        ))
    })?;
    Ok(recorded.changed)
}

#[cfg(test)]
thread_local! {
    /// Stop an upgrade like a killed process after this many written files.
    static STOP_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[allow(clippy::too_many_lines)]
fn apply_with_failure_after(
    target: &Dir,
    plan: &UpgradePlan,
    fail_after: Option<usize>,
) -> Result<ProjectResult, UpdateError> {
    if plan.changed_paths.is_empty() {
        return Ok(plan_result(plan, CommandMode::Apply));
    }
    verify_expected_before(target, plan)?;
    let transaction_id = transaction_id()?;
    let backup_relative = format!(".hive/backups/project-upgrade/{transaction_id}");
    let changes = match (|| {
        let mut changes = Vec::new();
        for (index, path) in plan.changed_paths.iter().enumerate() {
            let expected = plan.expected_before.get(path).ok_or_else(|| {
                UpdateError::Internal(format!("planned expected-before is missing: {path}"))
            })?;
            verify_one_expected_before(target, path, expected)?;
            let before = expected.bytes.clone();
            let backup_path = before.as_ref().map(|bytes| {
                let relative = format!("files/{index:04}.bin");
                (relative, bytes)
            });
            if let Some((relative, bytes)) = &backup_path {
                write_new(target, &Path::new(&backup_relative).join(relative), bytes)?;
            }
            changes.push(JournalChange {
                path: path.clone(),
                claim_path: claim_recovery_path(Path::new(path))?
                    .to_string_lossy()
                    .into_owned(),
                before_digest: before.as_deref().map(sha256_digest),
                after_digest: plan
                    .final_files
                    .get(path)
                    .and_then(|value| value.as_deref())
                    .map(sha256_digest),
                backup_path: backup_path.map(|(relative, _)| relative),
            });
        }
        Ok(changes)
    })() {
        Ok(changes) => changes,
        Err(error) => return Err(resolve_prejournal_failure(target, &backup_relative, error)),
    };
    let journal = UpgradeJournal {
        schema_version: 1,
        transaction_id,
        plan_digest: plan.plan_digest.clone(),
        backup_root: backup_relative,
        changes,
        journal_digest: String::new(),
    };
    let journal = sign_journal(journal)?;
    if let Err(error) = write_new(target, Path::new(JOURNAL_PATH), &canonical_json(&journal)?) {
        cleanup_backup_root(target, &journal.backup_root)?;
        return Err(error);
    }
    if let Err(error) = verify_expected_before(target, plan) {
        cleanup_transaction(target, &journal)?;
        return Err(error);
    }
    // OV170-350: in a project with `project.toml` the installed record goes first. Whatever stops
    // the upgrade then, the project itself holds the new text of every file, and its Git history
    // the text before, so the repair can tell Hive's files from edited ones without the journal.
    // An older layout has no such proof; there the old record stays the merge base to the end.
    let record_first = read_physical_bounded(
        target,
        Path::new(sync::PROJECT_TOML),
        store::MAX_SETTINGS_BYTES,
    )?
    .is_some();
    let mut order: Vec<&String> = plan.changed_paths.iter().collect();
    order.sort_by_key(|path| !(record_first && path.as_str() == BASE_PATH));
    let mut applied = Vec::new();
    let result = (|| {
        for (index, path) in order.into_iter().enumerate() {
            // A killed process: the test catches the unwinding, and nothing is put back.
            #[cfg(test)]
            assert!(
                STOP_AFTER.with(std::cell::Cell::get) != Some(index),
                "stopped"
            );
            #[cfg(debug_assertions)]
            if std::env::var("HIVE_PROJECT_UPGRADE_INTERRUPT_AFTER")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                == Some(index)
            {
                // Test a real interrupted process: leave the authenticated journal and
                // backups for the next invocation, without the normal error rollback.
                std::process::exit(86);
            }
            if fail_after == Some(index) {
                return Err(UpdateError::Internal(
                    "injected project upgrade activation failure".to_owned(),
                ));
            }
            let expected = plan.expected_before.get(path).ok_or_else(|| {
                UpdateError::Internal(format!("planned expected-before is missing: {path}"))
            })?;
            verify_one_expected_before(target, path, expected)?;
            cas_activate_path(
                target,
                Path::new(path),
                expected.digest.as_deref(),
                plan.final_files.get(path).and_then(Option::as_deref),
                None,
                None,
                None,
            )?;
            applied.push(path.clone());
        }
        for change in &journal.changes {
            let current = read_full_optional(target, Path::new(&change.path))?;
            if current.as_deref().map(sha256_digest) != change.after_digest {
                return Err(UpdateError::Verification(format!(
                    "project upgrade activation digest mismatch: {}",
                    change.path
                )));
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        rollback_applied(target, &journal, &applied)?;
        if matches!(error, UpdateError::RecoveryRequired(_)) {
            return Err(error);
        }
        cleanup_transaction(target, &journal)?;
        return Err(error);
    }
    let removed_skill_paths = plan
        .final_files
        .iter()
        .filter(|(path, after)| after.is_none() && project_skill_root(Path::new(path)).is_some())
        .map(|(path, _)| Path::new(path))
        .collect::<Vec<_>>();
    if let Err(error) = prune_empty_project_skill_ancestors(target, removed_skill_paths) {
        rollback_applied(target, &journal, &applied)?;
        cleanup_transaction(target, &journal)?;
        return Err(error);
    }
    remove_journal_cas(target, &journal)?;
    let mut result = plan_result(plan, CommandMode::Apply);
    "project harness upgrade applied with local-priority merge".clone_into(&mut result.message);
    Ok(result)
}

/// The Skill folder of a host that holds this path, for every host Hive writes Skills for.
fn project_skill_root(path: &Path) -> Option<&'static Path> {
    [
        hive_projection::Host::Codex,
        hive_projection::Host::Claude,
        hive_projection::Host::Antigravity,
    ]
    .into_iter()
    .map(|host| Path::new(host.skill_root()))
    .find(|root| path.starts_with(root))
}

fn prune_empty_project_skill_ancestors<'a>(
    target: &Dir,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), UpdateError> {
    let mut directories = BTreeMap::new();
    for path in paths {
        validate_hive_skill_projection_relative(path)
            .map_err(|error| UpdateError::Verification(error.to_string()))?;
        let skills_root = project_skill_root(path).ok_or_else(|| {
            UpdateError::Internal("project Skill path has no host Skill folder".to_owned())
        })?;
        let skill_name = path
            .strip_prefix(skills_root)
            .ok()
            .and_then(|suffix| suffix.components().next())
            .ok_or_else(|| {
                UpdateError::Internal("project Skill path has no Skill directory".to_owned())
            })?;
        let skill_directory = skills_root.join(skill_name);
        // Every folder between the file and its Skill folder, at any depth (OV170-100: Skill
        // references nest, such as `references/upstream/<name>/`).
        for parent in path.ancestors().skip(1) {
            if parent == skill_directory.as_path() || !parent.starts_with(&skill_directory) {
                break;
            }
            directories.insert(parent.to_path_buf(), path.to_path_buf());
        }
        directories.insert(skill_directory, path.to_path_buf());
        directories.insert(skills_root.to_path_buf(), path.to_path_buf());
    }
    let mut directories = directories.into_iter().collect::<Vec<_>>();
    directories.sort_by(|left, right| {
        right
            .0
            .components()
            .count()
            .cmp(&left.0.components().count())
            .then_with(|| right.0.cmp(&left.0))
    });
    for (directory, owned_file) in directories {
        remove_empty_project_owned_dir(target, &directory, &owned_file)?;
    }
    Ok(())
}

fn remove_empty_project_owned_dir(
    target: &Dir,
    relative: &Path,
    owned_file: &Path,
) -> Result<(), UpdateError> {
    validate_hive_skill_projection_relative(owned_file)
        .map_err(|error| UpdateError::Verification(error.to_string()))?;
    if !project_skill_root(owned_file).is_some_and(|root| relative.starts_with(root))
        || !owned_file.starts_with(relative)
    {
        return Err(UpdateError::Verification(
            "project Skill directory is not an ancestor of its owned file".to_owned(),
        ));
    }
    let name = relative
        .file_name()
        .ok_or_else(|| UpdateError::Internal("project Skill directory has no name".to_owned()))?;
    let mut parent = target.try_clone().map_err(io_error)?;
    for folder in relative.parent().into_iter().flat_map(Path::components) {
        parent = match parent.open_dir_nofollow(folder.as_os_str()) {
            Ok(next) => next,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(UpdateError::Conflict(format!(
                    "cannot open project-owned Skill directory {}: {error}",
                    relative.display()
                )))
            }
        };
    }
    let directory = match parent.open_dir_nofollow(name) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(UpdateError::Conflict(format!(
                "cannot open project-owned empty directory {}: {error}",
                relative.display()
            )))
        }
    };
    if directory.entries().map_err(io_error)?.next().is_none() {
        drop(directory);
        unheld(|| parent.remove_dir(name)).map_err(io_error)?;
    }
    Ok(())
}

fn resolve_prejournal_failure(
    target: &Dir,
    backup_relative: &str,
    primary: UpdateError,
) -> UpdateError {
    match cleanup_backup_root(target, backup_relative) {
        Ok(()) if matches!(primary, UpdateError::RecoveryRequired(_)) => UpdateError::Internal(
            format!("pre-journal project upgrade backup failure was cleaned safely: {primary}"),
        ),
        Ok(()) => primary,
        Err(cleanup) => UpdateError::Conflict(format!(
            "pre-journal project upgrade backup failed and cleanup could not complete; orphan retained at {backup_relative}: primary={primary}; cleanup={cleanup}"
        )),
    }
}

fn rollback_applied(
    target: &Dir,
    journal: &UpgradeJournal,
    applied: &[String],
) -> Result<(), UpdateError> {
    for path in applied.iter().rev() {
        let change = journal
            .changes
            .iter()
            .find(|change| &change.path == path)
            .ok_or_else(|| UpdateError::Rollback("rollback change is missing".to_owned()))?;
        restore_before(target, journal, change, change.after_digest.as_deref())?;
    }
    Ok(())
}

fn recover(target: &Dir) -> Result<ProjectResult, UpdateError> {
    let journal_path = Path::new(JOURNAL_PATH);
    let canonical_bytes = read_bounded_optional(target, journal_path, MAX_LEDGER_BYTES)?;
    let mut claimed_source = None;
    let bytes = if let Some(bytes) = canonical_bytes.as_ref() {
        bytes.clone()
    } else {
        let recovery_path = claim_recovery_path(journal_path)?;
        if let Some(bytes) = read_bounded_optional(target, &recovery_path, MAX_LEDGER_BYTES)
            .map_err(|error| {
                UpdateError::RecoveryRequired(format!(
                    "project upgrade journal claim requires recovery at {}: {error}",
                    recovery_path.display()
                ))
            })?
        {
            claimed_source = Some(recovery_path);
            bytes
        } else if cleanup_unauthenticated_empty_claim(target, journal_path)? {
            return Ok(orphaned_journal_cleanup_result());
        } else {
            return Err(UpdateError::Input(format!(
                "no project upgrade journal to recover; checked canonical path and {}",
                recovery_path.display()
            )));
        }
    };
    let journal: UpgradeJournal = serde_json::from_slice(&bytes)
        .map_err(|error| UpdateError::Verification(format!("invalid upgrade journal: {error}")))
        .map_err(|error| retain_claimed_journal_error(error, claimed_source.as_deref()))?;
    validate_journal(&journal)
        .map_err(|error| retain_claimed_journal_error(error, claimed_source.as_deref()))?;
    let canonical = canonical_json(&journal)
        .map_err(|error| retain_claimed_journal_error(error, claimed_source.as_deref()))?;
    if bytes != canonical {
        return Err(retain_claimed_journal_error(
            UpdateError::Verification("project upgrade journal bytes are not canonical".to_owned()),
            claimed_source.as_deref(),
        ));
    }
    reconcile_discoverable_claim(target, journal_path, Some(&sha256_digest(&bytes)), None)?;
    for change in &journal.changes {
        reconcile_discoverable_claim(
            target,
            Path::new(&change.path),
            change.before_digest.as_deref(),
            change.after_digest.as_deref(),
        )?;
    }
    let mut after_count = 0;
    for change in &journal.changes {
        let current = read_full_optional(target, Path::new(&change.path))?;
        let digest = current.as_deref().map(sha256_digest);
        if digest == change.after_digest {
            after_count += 1;
        } else if digest != change.before_digest {
            return Err(UpdateError::Conflict(format!(
                "project upgrade recovery found a concurrent third digest: {}",
                change.path
            )));
        }
    }
    let outcome = if after_count == journal.changes.len() {
        "forward-complete"
    } else {
        for change in journal.changes.iter().rev() {
            let current = read_full_optional(target, Path::new(&change.path))?;
            if current.as_deref().map(sha256_digest) == change.after_digest {
                restore_before(target, &journal, change, change.after_digest.as_deref())?;
            }
        }
        "rolled-back"
    };
    remove_journal_cas(target, &journal)?;
    Ok(ProjectResult {
        schema_version: 1,
        action: "RecoverProjectUpgrade",
        status: "success",
        exit_code: 0,
        code: "hive.project-upgrade-recovered",
        message: format!("project upgrade recovery completed: {outcome}"),
        changed_paths: journal
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect(),
        evidence: vec![ProjectEvidence {
            kind: "recovery",
            locator: JOURNAL_PATH.to_owned(),
            digest: journal.plan_digest.clone(),
        }],
        next_action: None,
        data: Some(json!({"outcome": outcome, "transaction_id": journal.transaction_id})),
    })
}

fn orphaned_journal_cleanup_result() -> ProjectResult {
    ProjectResult {
        schema_version: 1,
        action: "RecoverProjectUpgrade",
        status: "success",
        exit_code: 0,
        code: "hive.project-upgrade-recovered",
        message: "orphaned project upgrade journal staging cleaned".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"outcome": "aborted-before-journal-publication"})),
    }
}

fn retain_claimed_journal_error(error: UpdateError, locator: Option<&Path>) -> UpdateError {
    let Some(locator) = locator else {
        return error;
    };
    let append = |message: String| {
        format!(
            "{message}{CLAIMED_JOURNAL_LOCATOR_MARKER}{}",
            locator.display()
        )
    };
    match error {
        UpdateError::Input(message) => UpdateError::Input(append(message)),
        UpdateError::Verification(message) => UpdateError::Verification(append(message)),
        UpdateError::Compatibility(message) => UpdateError::Compatibility(append(message)),
        UpdateError::Unsupported(message) => UpdateError::Unsupported(append(message)),
        UpdateError::Conflict(message) => UpdateError::Conflict(append(message)),
        UpdateError::RecoveryRequired(message) => UpdateError::RecoveryRequired(append(message)),
        UpdateError::Internal(message) => UpdateError::Internal(append(message)),
        UpdateError::Rollback(message) => UpdateError::Rollback(append(message)),
    }
}

/// Whether a journal claim only holds the start of the journal Hive was writing when it was killed.
/// Nothing is applied before the journal is whole and in place, so there is nothing to recover.
fn cut_journal_staging(claim: &Dir) -> Result<bool, UpdateError> {
    const START: &[u8] = b"{\"backup_root\":\".hive/backups/project-upgrade/";
    let bytes = read_full_optional(claim, Path::new("replacement.bin"))?.unwrap_or_default();
    let length = bytes.len().min(START.len());
    Ok(bytes[..length] == START[..length])
}

fn cleanup_unauthenticated_empty_claim(target: &Dir, relative: &Path) -> Result<bool, UpdateError> {
    let Some((parent, _)) = capability_parent(target, relative, false)? else {
        return Ok(false);
    };
    let quarantine_name = claim_quarantine_name(relative)?;
    let quarantine = match parent.open_dir_nofollow(&quarantine_name) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(UpdateError::RecoveryRequired(format!(
                "unauthenticated project upgrade claim cannot be opened at {}: {error}",
                claim_directory_path(relative)?.display()
            )))
        }
    };
    let mut entries = quarantine.entries().map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "unauthenticated project upgrade claim cannot be inspected at {}: {error}",
            claim_directory_path(relative)
                .unwrap_or_else(|_| relative.to_path_buf())
                .display()
        ))
    })?;
    let entry = entries.next().transpose().map_err(io_error)?;
    let staged = entry.is_some_and(|entry| entry.file_name() == OsStr::new("replacement.bin"))
        && entries.next().is_none()
        && cut_journal_staging(&quarantine)?;
    if staged {
        unheld(|| quarantine.remove_file("replacement.bin")).map_err(io_error)?;
    }
    if quarantine.entries().map_err(io_error)?.next().is_some() {
        return Err(UpdateError::RecoveryRequired(format!(
            "unauthenticated project upgrade claim contains entries; every byte is preserved at {}",
            claim_directory_path(relative)?.display()
        )));
    }
    drop(entries);
    drop(quarantine);
    unheld(|| parent.remove_dir(&quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "empty unauthenticated project upgrade claim cleanup failed at {}: {error}",
            claim_directory_path(relative)
                .unwrap_or_else(|_| relative.to_path_buf())
                .display()
        ))
    })?;
    Ok(true)
}

fn reconcile_discoverable_claim(
    target: &Dir,
    relative: &Path,
    before_digest: Option<&str>,
    after_digest: Option<&str>,
) -> Result<bool, UpdateError> {
    let Some((parent, destination_name)) = capability_parent(target, relative, false)? else {
        return Ok(false);
    };
    let quarantine_name = claim_quarantine_name(relative)?;
    let quarantine = match parent.open_dir_nofollow(&quarantine_name) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade claim cannot be opened at {}: {error}",
                claim_recovery_path(relative)?.display()
            )))
        }
    };
    let mut claim = CasClaim {
        parent,
        quarantine: Some(quarantine),
        quarantine_name,
        destination_name,
        recovery_path: claim_recovery_path(relative)?,
    };
    let claimed_missing = match claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine")
        .symlink_metadata("claimed.bin")
    {
        Ok(_) => false,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => {
            return Err(post_claim_error(
                &claim,
                relative,
                "inspect claimed path",
                error,
            ))
        }
    };
    if claimed_missing {
        if reconcile_preclaim_quarantine(target, &mut claim, relative, before_digest)? {
            return Ok(true);
        }
        let expected_active = if relative == Path::new(JOURNAL_PATH) {
            before_digest
        } else {
            after_digest
        };
        reconcile_creation_claim(target, claim, relative, expected_active)?;
        return Ok(true);
    }
    if before_digest.is_none() {
        reconcile_creation_claim(target, claim, relative, after_digest)?;
        return Ok(true);
    }
    let claimed = read_claimed(&claim, relative)?;
    let claimed_digest = sha256_digest(&claimed);
    if Some(claimed_digest.as_str()) != before_digest {
        return Err(UpdateError::RecoveryRequired(format!(
            "project upgrade claim digest is not the journal prior digest at {}; exact object retained at {}",
            relative.display(),
            claim.recovery_path.display()
        )));
    }
    let active = read_full_optional(target, relative)?;
    let active_digest = active.as_deref().map(sha256_digest);
    if active_digest.is_none() {
        restore_claim_nonoverwriting(&mut claim, relative)?;
        return Ok(true);
    }
    if active_digest.as_deref() != before_digest && active_digest.as_deref() != after_digest {
        return Err(UpdateError::Conflict(format!(
            "project upgrade recovery found a concurrent third digest while a claim remains at {}",
            claim.recovery_path.display()
        )));
    }
    cleanup_retained_claim(claim, relative)?;
    Ok(true)
}

fn reconcile_preclaim_quarantine(
    target: &Dir,
    claim: &mut CasClaim,
    relative: &Path,
    before_digest: Option<&str>,
) -> Result<bool, UpdateError> {
    let active = read_full_optional(target, relative)?;
    if active.as_deref().map(sha256_digest).as_deref() != before_digest || before_digest.is_none() {
        return Ok(false);
    }
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    let entries = quarantine
        .entries()
        .map_err(|error| post_claim_error(claim, relative, "list pre-claim quarantine", error))?
        .map(|entry| {
            entry.map(|entry| entry.file_name()).map_err(|error| {
                post_claim_error(claim, relative, "read pre-claim quarantine entry", error)
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if entries
        .iter()
        .any(|entry| entry != OsStr::new("replacement.bin"))
    {
        return Err(UpdateError::RecoveryRequired(format!(
            "pre-claim project upgrade quarantine contains foreign entries; preserved at {}",
            claim_directory_path(relative)?.display()
        )));
    }
    // The file already has its prior bytes: an older Hive's recovery stopped here (OV170-305).
    remove_staged_replacement(claim, relative)?;
    drop(claim.quarantine.take());
    unheld(|| claim.parent.remove_dir(&claim.quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "pre-claim project upgrade quarantine cleanup failed at {}: {error}",
            claim_directory_path(relative).map_or_else(
                |_| relative.display().to_string(),
                |path| path.display().to_string(),
            )
        ))
    })?;
    Ok(true)
}

fn reconcile_creation_claim(
    target: &Dir,
    mut claim: CasClaim,
    relative: &Path,
    after_digest: Option<&str>,
) -> Result<(), UpdateError> {
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    let replacement_digest = match quarantine.symlink_metadata("replacement.bin") {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            let mut options = OpenOptions::new();
            options.read(true).follow(FollowSymlinks::No);
            let mut file = quarantine
                .open_with("replacement.bin", &options)
                .map_err(|error| {
                    post_claim_error(&claim, relative, "open creation staging file", error)
                })?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(|error| {
                post_claim_error(&claim, relative, "read creation staging file", error)
            })?;
            Some(sha256_digest(&bytes))
        }
        Ok(_) => {
            return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade creation staging object is nonregular; retained at {}",
                claim
                    .recovery_path
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .display()
            )))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(post_claim_error(
                &claim,
                relative,
                "inspect creation staging file",
                error,
            ))
        }
    };
    let active = read_full_optional(target, relative)?;
    // A process killed while it staged a new file leaves a cut copy of Hive's own text. Nothing was
    // published, so the copy goes and the path stays as it was (OV170-407).
    if after_digest.is_some()
        && active.is_some()
        && replacement_digest
            .as_deref()
            .is_some_and(|digest| Some(digest) != after_digest)
    {
        return Err(UpdateError::RecoveryRequired(format!(
            "project upgrade creation staging digest is not the journal after digest; retained at {}",
            claim
                .recovery_path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .display()
        )));
    }
    let active_digest = active.as_deref().map(sha256_digest);
    if active_digest.is_some() && active_digest.as_deref() != after_digest {
        return Err(UpdateError::Conflict(format!(
            "project upgrade recovery found a concurrent path while creation staging remains at {}",
            claim
                .recovery_path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .display()
        )));
    }
    if replacement_digest.is_some() {
        unheld(|| quarantine.remove_file("replacement.bin")).map_err(|error| {
            post_claim_error(&claim, relative, "remove creation staging file", error)
        })?;
    }
    drop(claim.quarantine.take());
    unheld(|| claim.parent.remove_dir(&claim.quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project upgrade creation claim cleanup failed at {}: {error}",
            claim
                .recovery_path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .display()
        ))
    })
}

/// Remove the staged new bytes of an interrupted change. They are Hive's own copy, whole or cut
/// short, and are never needed once the file keeps its prior bytes (OV170-305).
fn remove_staged_replacement(claim: &CasClaim, relative: &Path) -> Result<(), UpdateError> {
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    match quarantine.symlink_metadata("replacement.bin") {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            unheld(|| quarantine.remove_file("replacement.bin")).map_err(|error| {
                post_claim_error(claim, relative, "remove replacement staging file", error)
            })?;
        }
        Ok(_) => {
            return Err(UpdateError::RecoveryRequired(format!(
            "project upgrade replacement staging object is nonregular; exact claim retained at {}",
            claim.recovery_path.display()
        )))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(post_claim_error(
                claim,
                relative,
                "inspect replacement staging file",
                error,
            ))
        }
    }
    Ok(())
}

fn cleanup_retained_claim(mut claim: CasClaim, relative: &Path) -> Result<(), UpdateError> {
    remove_staged_replacement(&claim, relative)?;
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    unheld(|| quarantine.remove_file("claimed.bin")).map_err(|error| {
        post_claim_error(&claim, relative, "remove reconciled claimed path", error)
    })?;
    drop(claim.quarantine.take());
    unheld(|| claim.parent.remove_dir(&claim.quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project upgrade reconciled {}, but claim directory cleanup failed at {}: {error}",
            relative.display(),
            claim
                .recovery_path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .display()
        ))
    })
}

fn restore_before(
    target: &Dir,
    journal: &UpgradeJournal,
    change: &JournalChange,
    expected_current_digest: Option<&str>,
) -> Result<(), UpdateError> {
    if let Some(backup_path) = &change.backup_path {
        validate_project_relative(Path::new(backup_path))
            .map_err(|error| UpdateError::Verification(error.to_string()))?;
        let backup_relative = Path::new(&journal.backup_root).join(backup_path);
        let bytes = read_bounded_optional(target, &backup_relative, MAX_LEDGER_BYTES)?.ok_or_else(
            || {
                UpdateError::Rollback(format!(
                    "project upgrade backup is missing: {}",
                    change.path
                ))
            },
        )?;
        if Some(sha256_digest(&bytes)) != change.before_digest {
            return Err(UpdateError::Rollback(format!(
                "project upgrade backup digest mismatch: {}",
                change.path
            )));
        }
        cas_activate_path(
            target,
            Path::new(&change.path),
            expected_current_digest,
            Some(&bytes),
            None,
            None,
            None,
        )
    } else {
        cas_activate_path(
            target,
            Path::new(&change.path),
            expected_current_digest,
            None,
            None,
            None,
            None,
        )
    }
}

struct CasClaim {
    parent: Dir,
    quarantine: Option<Dir>,
    quarantine_name: OsString,
    destination_name: OsString,
    recovery_path: PathBuf,
}

type CasBarrier<'a> = Option<&'a dyn Fn(&Dir, &OsStr)>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
enum CasStageFault {
    Open,
    Write,
    CreateReplacementCleanup,
    ClaimRenameCleanup,
}

fn cas_activate_path(
    target: &Dir,
    relative: &Path,
    expected_digest: Option<&str>,
    desired: Option<&[u8]>,
    before_claim: CasBarrier<'_>,
    after_claim: CasBarrier<'_>,
    stage_fault: Option<CasStageFault>,
) -> Result<(), UpdateError> {
    validate_mutation_path(relative)?;
    if expected_digest.is_none() {
        if let Some(barrier) = before_claim {
            let (parent, destination) =
                capability_parent(target, relative, true)?.ok_or_else(|| {
                    UpdateError::Internal("CAS parent disappeared during creation".to_owned())
                })?;
            barrier(&parent, &destination);
        }
        return match desired {
            Some(bytes) => create_new_cas(target, relative, bytes, stage_fault),
            None => {
                if read_full_optional(target, relative)?.is_none() {
                    Ok(())
                } else {
                    Err(UpdateError::Conflict(format!(
                        "project upgrade path appeared before atomic activation: {}",
                        relative.display()
                    )))
                }
            }
        };
    }

    if let Some(barrier) = before_claim {
        let (parent, destination) =
            capability_parent(target, relative, false)?.ok_or_else(|| {
                UpdateError::Conflict(format!(
                    "project upgrade path disappeared before atomic claim: {}",
                    relative.display()
                ))
            })?;
        barrier(&parent, &destination);
    }
    let mut claim = claim_destination(target, relative, stage_fault)?;
    let claimed = read_claimed(&claim, relative)?;
    let claimed_digest = sha256_digest(&claimed);
    if Some(claimed_digest.as_str()) != expected_digest {
        restore_claim_nonoverwriting(&mut claim, relative)?;
        return Err(UpdateError::Conflict(format!(
            "project upgrade claimed a concurrent third digest: {}",
            relative.display()
        )));
    }
    if let Some(barrier) = after_claim {
        barrier(&claim.parent, &claim.destination_name);
    }
    match desired {
        Some(bytes) => publish_claim_replacement(claim, relative, bytes, stage_fault),
        None => finish_claim_deletion(claim, relative),
    }
}

fn create_new_cas(
    target: &Dir,
    relative: &Path,
    bytes: &[u8],
    stage_fault: Option<CasStageFault>,
) -> Result<(), UpdateError> {
    let (parent, file_name) = capability_parent(target, relative, true)?.ok_or_else(|| {
        UpdateError::Internal("CAS parent disappeared during creation".to_owned())
    })?;
    let (quarantine, quarantine_name) = create_claim_quarantine(&parent, relative)?;
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    let mut file = match quarantine.open_with("replacement.bin", &options) {
        Ok(file) => file,
        Err(error) => {
            drop(quarantine);
            if let Err(cleanup_error) = unheld(|| parent.remove_dir(&quarantine_name)) {
                return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade staging open failed at {}, and staging directory cleanup failed at {}: {cleanup_error}",
                relative.display(),
                claim_directory_path(relative)?.display()
                )));
            }
            return Err(io_error(error));
        }
    };
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        if let Err(cleanup_error) = unheld(|| quarantine.remove_file("replacement.bin")) {
            return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade staging write failed at {}, and staging cleanup failed at {}: {cleanup_error}",
                relative.display(),
                claim_directory_path(relative)?.display()
            )));
        }
        drop(quarantine);
        if let Err(cleanup_error) = unheld(|| parent.remove_dir(&quarantine_name)) {
            return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade staging write failed at {}, and staging directory cleanup failed at {}: {cleanup_error}",
                relative.display(),
                claim_directory_path(relative)?.display()
            )));
        }
        return Err(io_error(error));
    }
    drop(file);
    if let Err(error) = unheld(|| quarantine.hard_link("replacement.bin", &parent, &file_name)) {
        if let Err(cleanup_error) = unheld(|| quarantine.remove_file("replacement.bin")) {
            return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade creation conflict at {}, and staging cleanup failed at {}: {cleanup_error}",
                relative.display(),
                claim_directory_path(relative)?.display()
            )));
        }
        drop(quarantine);
        if let Err(cleanup_error) = unheld(|| parent.remove_dir(&quarantine_name)) {
            return Err(UpdateError::RecoveryRequired(format!(
                "project upgrade creation conflict at {}, and staging directory cleanup failed at {}: {cleanup_error}",
                relative.display(),
                claim_directory_path(relative)?.display()
            )));
        }
        return Err(UpdateError::Conflict(format!(
            "project upgrade destination appeared before exclusive activation at {}: {error}",
            relative.display()
        )));
    }
    if stage_fault == Some(CasStageFault::CreateReplacementCleanup) {
        return Err(UpdateError::RecoveryRequired(format!(
            "new project upgrade path published at {}, but injected staging cleanup failed at {}",
            relative.display(),
            claim_directory_path(relative)?.display()
        )));
    }
    unheld(|| quarantine.remove_file("replacement.bin")).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "new project upgrade path published at {}, but private staging cleanup failed: {error}",
            relative.display()
        ))
    })?;
    drop(quarantine);
    unheld(|| parent.remove_dir(&quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "new project upgrade path published at {}, but private staging directory cleanup failed: {error}",
            relative.display()
        ))
    })
}

fn claim_destination(
    target: &Dir,
    relative: &Path,
    stage_fault: Option<CasStageFault>,
) -> Result<CasClaim, UpdateError> {
    let (parent, destination_name) =
        capability_parent(target, relative, false)?.ok_or_else(|| {
            UpdateError::Conflict(format!(
                "project upgrade path disappeared before atomic claim: {}",
                relative.display()
            ))
        })?;
    let (quarantine, quarantine_name) = create_claim_quarantine(&parent, relative)?;
    let rename = if stage_fault == Some(CasStageFault::ClaimRenameCleanup) {
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        quarantine
            .open_with("foreign-entry", &options)
            .map(drop)
            .map_err(io_error)?;
        Err(std::io::Error::other("injected destination rename failure"))
    } else {
        held_file::wait_for(relative.display(), || {
            parent.rename(&destination_name, &quarantine, OsStr::new("claimed.bin"))
        })
    };
    if let Err(error) = rename {
        drop(quarantine);
        return match unheld(|| parent.remove_dir(&quarantine_name)) {
            Ok(()) if error.to_string().contains(held_file::HELD) => {
                Err(UpdateError::Conflict(error.to_string()))
            }
            Ok(()) => Err(UpdateError::Conflict(format!(
                "project upgrade path changed before atomic claim at {}: {error}",
                relative.display()
            ))),
            Err(cleanup_error) => Err(UpdateError::RecoveryRequired(format!(
                "project upgrade path changed before atomic claim at {}, and quarantine cleanup failed; retained at {}: rename={error}; cleanup={cleanup_error}",
                relative.display(),
                claim_directory_path(relative)?.display()
            ))),
        };
    }
    let recovery_path = relative
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(&quarantine_name)
        .join("claimed.bin");
    Ok(CasClaim {
        parent,
        quarantine: Some(quarantine),
        quarantine_name,
        destination_name,
        recovery_path,
    })
}

fn create_claim_quarantine(parent: &Dir, relative: &Path) -> Result<(Dir, OsString), UpdateError> {
    let name = claim_quarantine_name(relative)?;
    unheld(|| parent.create_dir(&name)).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            UpdateError::RecoveryRequired(format!(
                "a prior project upgrade claim requires recovery at {}",
                claim_recovery_path(relative).map_or_else(
                    |_| relative.display().to_string(),
                    |path| path.display().to_string(),
                )
            ))
        } else {
            io_error(error)
        }
    })?;
    match parent.open_dir_nofollow(&name) {
        Ok(directory) => Ok((directory, name)),
        Err(error) => {
            if let Err(cleanup_error) = unheld(|| parent.remove_dir(&name)) {
                return Err(UpdateError::RecoveryRequired(format!(
                    "project upgrade claim directory open failed, and cleanup failed at {}: {cleanup_error}",
                    claim_directory_path(relative)?.display()
                )));
            }
            Err(io_error(error))
        }
    }
}

fn apply_retiring_leftover_claims(
    target_dir: &Dir,
    target: &Path,
    plan: &UpgradePlan,
    user_root: Option<&Path>,
) -> Result<ProjectResult, UpdateError> {
    let moved = retire_leftover_claims(target_dir, target, &plan.changed_paths, user_root)?;
    let mut applied = apply(target_dir, plan)?;
    for line in &moved {
        applied.message.push_str("; ");
        applied.message.push_str(line);
    }
    if !moved.is_empty() {
        if let Some(data) = applied.data.as_mut() {
            data["claim_backups"] = json!(moved);
        }
    }
    Ok(applied)
}

/// OV170-085 B8: claim folders an older interrupted change left behind for the paths this
/// upgrade is about to change. Without a journal nothing can replay them, and they are Hive's
/// own temporary copies. One that holds only `claimed.bin` equal to the current file is a
/// redundant copy and is removed. Any other is moved whole, every byte kept, to
/// `<backup folder>/<date>/project-claims/<project>/<claim path>`, and the upgrade
/// continues from the current file. Each move returns one report line.
fn retire_leftover_claims(
    target: &Dir,
    target_path: &Path,
    paths: &[String],
    user_root: Option<&Path>,
) -> Result<Vec<String>, UpdateError> {
    let mut moved = Vec::new();
    for path in paths {
        let relative = Path::new(path);
        let Some((parent, file_name)) = capability_parent(target, relative, false)? else {
            continue;
        };
        let name = claim_quarantine_name(relative)?;
        let quarantine = match parent.open_dir_nofollow(&name) {
            Ok(directory) => directory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(error)),
        };
        let mut files = Vec::new();
        for entry in quarantine.entries().map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            if !entry.file_type().map_err(io_error)?.is_file() {
                return Err(UpdateError::RecoveryRequired(format!(
                    "an older interrupted Hive change left a folder that is not a plain copy; every byte is preserved at {}",
                    claim_directory_path(relative)?.display()
                )));
            }
            let entry_name = entry.file_name();
            let bytes =
                read_full_optional(&quarantine, Path::new(&entry_name))?.unwrap_or_default();
            files.push((entry_name, bytes));
        }
        files.sort_by(|left, right| left.0.cmp(&right.0));
        let current = read_full_optional(&parent, Path::new(&file_name))?;
        let redundant = files.len() == 1
            && files[0].0 == OsStr::new("claimed.bin")
            && current.as_deref() == Some(files[0].1.as_slice());
        if !redundant {
            let root = match user_root {
                Some(root) => root.to_path_buf(),
                None => {
                    crate::user_install::resolve_user_root_path().map_err(UpdateError::Input)?
                }
            };
            let destination = claim_backup_destination(&root, target_path, relative)?;
            for (entry_name, bytes) in &files {
                let copy = destination.join(entry_name);
                std::fs::write(&copy, bytes).map_err(io_error)?;
                if std::fs::read(&copy).map_err(io_error)? != *bytes {
                    return Err(UpdateError::RecoveryRequired(format!(
                        "the backup copy of an older interrupted Hive change does not match; every byte is preserved at {}",
                        claim_directory_path(relative)?.display()
                    )));
                }
            }
            moved.push(format!(
                "an older interrupted Hive change left a copy of {path}; it was moved to {}",
                destination.display()
            ));
        }
        for (entry_name, _) in &files {
            unheld(|| quarantine.remove_file(entry_name)).map_err(io_error)?;
        }
        drop(quarantine);
        unheld(|| parent.remove_dir(&name)).map_err(io_error)?;
    }
    Ok(moved)
}

fn claim_backup_destination(
    user_root: &Path,
    target_path: &Path,
    relative: &Path,
) -> Result<PathBuf, UpdateError> {
    let project = target_path
        .canonicalize()
        .unwrap_or_else(|_| target_path.to_path_buf());
    let fingerprint = sha256_digest(project.to_string_lossy().as_bytes());
    let fingerprint = &fingerprint.trim_start_matches("sha256:")[..16];
    let base = crate::user_install::backup::location::load_path(user_root)
        .and_then(|location| location.prepare(user_root))
        .map_err(UpdateError::Input)?
        .join(hive_core::workspace::local_today())
        .join("project-claims")
        .join(fingerprint)
        .join(claim_directory_path(relative)?);
    let mut destination = base.clone();
    let mut counter = 1;
    while destination.exists() {
        counter += 1;
        let mut name = base.as_os_str().to_owned();
        name.push(format!("-{counter}"));
        destination = PathBuf::from(name);
    }
    std::fs::create_dir_all(&destination).map_err(io_error)?;
    Ok(destination)
}

fn claim_quarantine_name(relative: &Path) -> Result<OsString, UpdateError> {
    let path = relative.to_str().ok_or_else(|| {
        UpdateError::Input("project upgrade claim path must be valid UTF-8".to_owned())
    })?;
    let digest = sha256_digest(path.as_bytes());
    Ok(OsString::from(format!(
        ".hive-project-claim-{}",
        digest.trim_start_matches("sha256:")
    )))
}

fn claim_recovery_path(relative: &Path) -> Result<PathBuf, UpdateError> {
    Ok(relative
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(claim_quarantine_name(relative)?)
        .join("claimed.bin"))
}

fn claim_directory_path(relative: &Path) -> Result<PathBuf, UpdateError> {
    Ok(relative
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(claim_quarantine_name(relative)?))
}

fn read_claimed(claim: &CasClaim, relative: &Path) -> Result<Vec<u8>, UpdateError> {
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    let metadata = quarantine
        .symlink_metadata("claimed.bin")
        .map_err(|error| post_claim_error(claim, relative, "inspect claimed path", error))?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_LEDGER_BYTES * 16
    {
        return Err(UpdateError::RecoveryRequired(format!(
            "claimed project upgrade path at {} is not a bounded regular file; exact claimed object retained for recovery at {}",
            relative.display(),
            claim.recovery_path.display()
        )));
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut file = quarantine
        .open_with("claimed.bin", &options)
        .map_err(|error| post_claim_error(claim, relative, "open claimed path", error))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| post_claim_error(claim, relative, "read claimed path", error))?;
    Ok(bytes)
}

fn post_claim_error(
    claim: &CasClaim,
    relative: &Path,
    operation: &str,
    error: impl std::fmt::Display,
) -> UpdateError {
    UpdateError::RecoveryRequired(format!(
        "project upgrade could not {operation} at {}; exact claimed object retained for recovery at {}: {error}",
        relative.display(),
        claim.recovery_path.display()
    ))
}

fn restore_claim_nonoverwriting(claim: &mut CasClaim, relative: &Path) -> Result<(), UpdateError> {
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    unheld(|| quarantine.hard_link("claimed.bin", &claim.parent, &claim.destination_name))
        .map_err(|error| {
            UpdateError::RecoveryRequired(format!(
                "project upgrade claim conflict at {}; concurrent bytes preserved and claimed bytes recoverable at {}: {error}",
                relative.display(),
                claim.recovery_path.display()
            ))
        })?;
    // Before the claimed copy goes: a stop in between leaves a state recovery already finishes.
    remove_staged_replacement(claim, relative)?;
    unheld(|| quarantine.remove_file("claimed.bin")).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project upgrade claim restored at {}, but claim cleanup failed; claimed bytes remain recoverable at {}: {error}",
            relative.display(),
            claim.recovery_path.display()
        ))
    })?;
    drop(claim.quarantine.take());
    unheld(|| claim.parent.remove_dir(&claim.quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project upgrade claim restored at {}, but claim directory cleanup failed: {error}",
            relative.display()
        ))
    })
}

fn publish_claim_replacement(
    mut claim: CasClaim,
    relative: &Path,
    bytes: &[u8],
    stage_fault: Option<CasStageFault>,
) -> Result<(), UpdateError> {
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    if stage_fault == Some(CasStageFault::Open) {
        return Err(UpdateError::RecoveryRequired(format!(
            "project upgrade replacement staging open failed at {}; exact prior bytes retained for recovery at {}",
            relative.display(),
            claim.recovery_path.display()
        )));
    }
    let mut replacement = quarantine
        .open_with("replacement.bin", &options)
        .map_err(|error| {
            post_claim_error(&claim, relative, "open replacement staging file", error)
        })?;
    if stage_fault == Some(CasStageFault::Write) {
        drop(replacement);
        return Err(UpdateError::RecoveryRequired(format!(
            "project upgrade replacement staging write failed at {}; exact prior bytes retained for recovery at {}",
            relative.display(),
            claim.recovery_path.display()
        )));
    }
    replacement
        .write_all(bytes)
        .and_then(|()| replacement.sync_all())
        .map_err(|error| {
            post_claim_error(&claim, relative, "write replacement staging file", error)
        })?;
    drop(replacement);
    unheld(|| quarantine.hard_link("replacement.bin", &claim.parent, &claim.destination_name))
        .map_err(|error| {
            UpdateError::RecoveryRequired(format!(
                "concurrent destination appeared during project upgrade at {}; prior bytes recoverable at {}: {error}",
                relative.display(),
                claim.recovery_path.display()
            ))
        })?;
    unheld(|| quarantine.remove_file("replacement.bin"))
        .map_err(|error| {
            UpdateError::RecoveryRequired(format!(
                "project upgrade replacement published at {}, but staged-byte cleanup failed; prior bytes remain recoverable at {}: {error}",
                relative.display(),
                claim.recovery_path.display()
            ))
        })?;
    unheld(|| quarantine.remove_file("claimed.bin")).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project upgrade replacement published at {}, but prior-byte cleanup failed; prior bytes remain recoverable at {}: {error}",
            relative.display(),
            claim.recovery_path.display()
        ))
    })?;
    drop(claim.quarantine.take());
    unheld(|| claim.parent.remove_dir(&claim.quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project upgrade replacement published at {}, but claim directory cleanup failed: {error}",
            relative.display()
        ))
    })
}

fn finish_claim_deletion(mut claim: CasClaim, relative: &Path) -> Result<(), UpdateError> {
    match claim.parent.symlink_metadata(&claim.destination_name) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(UpdateError::RecoveryRequired(format!(
                "concurrent destination appeared during project deletion at {}; prior bytes recoverable at {}",
                relative.display(),
                claim.recovery_path.display()
            )))
        }
        Err(error) => {
            return Err(post_claim_error(
                &claim,
                relative,
                "inspect deletion destination",
                error,
            ))
        }
    }
    let quarantine = claim
        .quarantine
        .as_ref()
        .expect("live CAS claim retains its quarantine");
    unheld(|| quarantine.remove_file("claimed.bin")).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project deletion published at {}, but prior-byte cleanup failed; prior bytes remain recoverable at {}: {error}",
            relative.display(),
            claim.recovery_path.display()
        ))
    })?;
    drop(claim.quarantine.take());
    unheld(|| claim.parent.remove_dir(&claim.quarantine_name)).map_err(|error| {
        UpdateError::RecoveryRequired(format!(
            "project deletion published at {}, but claim directory cleanup failed: {error}",
            relative.display()
        ))
    })
}

fn write_new(target: &Dir, relative: &Path, bytes: &[u8]) -> Result<(), UpdateError> {
    create_new_cas(target, relative, bytes, None)
}

fn open_target_capability(target: &Path) -> Result<Dir, UpdateError> {
    let absolute = if target.is_absolute() {
        target.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| {
                UpdateError::Input(format!("cannot resolve current directory: {error}"))
            })?
            .join(target)
    };
    let target = hive_core::normalize_platform_root(&absolute);
    let parent = target
        .parent()
        .ok_or_else(|| UpdateError::Input("project target has no parent directory".to_owned()))?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let name = target
        .file_name()
        .ok_or_else(|| UpdateError::Input("project target has no directory name".to_owned()))?;
    let parent_dir =
        hive_core::dir_open::open_ambient_dir(parent, ambient_authority()).map_err(|error| {
            UpdateError::Conflict(format!("cannot open project target parent: {error}"))
        })?;
    hive_core::dir_open::open_dir_nofollow(&parent_dir, name).map_err(|error| {
        UpdateError::Conflict(format!(
            "project target cannot be opened as a no-follow directory {}: {error}",
            target.display()
        ))
    })
}

fn ensure_pinned_consumer_target(target: &Dir) -> Result<(), UpdateError> {
    if read_bounded_optional(target, Path::new("hive-source.json"), MAX_LEDGER_BYTES)?.is_some() {
        return Err(UpdateError::Input(
            "project upgrade commands are forbidden in the Hive source workspace".to_owned(),
        ));
    }
    Ok(())
}

fn capability_parent(
    target: &Dir,
    relative: &Path,
    create_missing: bool,
) -> Result<Option<(Dir, OsString)>, UpdateError> {
    validate_mutation_path(relative)?;
    let file_name = relative
        .file_name()
        .ok_or_else(|| UpdateError::Input("project upgrade path has no file name".to_owned()))?
        .to_os_string();
    let mut current = target.try_clone().map_err(|error| {
        UpdateError::Internal(format!("cannot clone target capability: {error}"))
    })?;
    if let Some(parent) = relative.parent() {
        for component in parent.components() {
            let name = component.as_os_str();
            match current.symlink_metadata(name) {
                Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                Ok(_) => {
                    return Err(UpdateError::Conflict(format!(
                        "project upgrade ancestor is not a no-follow directory: {}",
                        relative.display()
                    )))
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && create_missing => {
                    current.create_dir(name).map_err(|error| {
                        UpdateError::Conflict(format!(
                            "cannot create project upgrade ancestor {}: {error}",
                            relative.display()
                        ))
                    })?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => {
                    return Err(UpdateError::Conflict(format!(
                        "cannot inspect project upgrade ancestor {}: {error}",
                        relative.display()
                    )))
                }
            }
            current = current.open_dir_nofollow(name).map_err(|error| {
                UpdateError::Conflict(format!(
                    "cannot open project upgrade ancestor {} no-follow: {error}",
                    relative.display()
                ))
            })?;
        }
    }
    Ok(Some((current, file_name)))
}

fn verify_expected_before(target: &Dir, plan: &UpgradePlan) -> Result<(), UpdateError> {
    for path in &plan.changed_paths {
        let expected = plan.expected_before.get(path).ok_or_else(|| {
            UpdateError::Internal(format!("planned expected-before is missing: {path}"))
        })?;
        verify_one_expected_before(target, path, expected)?;
    }
    Ok(())
}

fn verify_one_expected_before(
    target: &Dir,
    path: &str,
    expected: &ExpectedBefore,
) -> Result<(), UpdateError> {
    let current = read_full_optional(target, Path::new(path))?;
    let current_digest = current.as_deref().map(sha256_digest);
    if current != expected.bytes || current_digest != expected.digest {
        return Err(UpdateError::Conflict(format!(
            "project upgrade found a concurrent third digest before mutation: {path}"
        )));
    }
    Ok(())
}

fn cleanup_transaction(target: &Dir, journal: &UpgradeJournal) -> Result<(), UpdateError> {
    remove_journal_cas(target, journal)?;
    cleanup_backup_root(target, &journal.backup_root)
}

fn remove_journal_cas(target: &Dir, journal: &UpgradeJournal) -> Result<(), UpdateError> {
    let bytes = canonical_json(journal)?;
    cas_activate_path(
        target,
        Path::new(JOURNAL_PATH),
        Some(&sha256_digest(&bytes)),
        None,
        None,
        None,
        None,
    )
}

fn cleanup_backup_root(target: &Dir, backup_root: &str) -> Result<(), UpdateError> {
    remove_tree(target, Path::new(backup_root))?;
    for relative in [
        ".hive/backups/project-upgrade",
        ".hive/backups",
        ".hive/runtime",
    ] {
        remove_empty_dir(target, Path::new(relative))?;
    }
    Ok(())
}

fn remove_tree(target: &Dir, relative: &Path) -> Result<(), UpdateError> {
    let Some((parent, name)) = capability_parent(target, relative, false)? else {
        return Ok(());
    };
    let directory = match parent.open_dir_nofollow(&name) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(error)),
    };
    remove_dir_contents(&directory)?;
    drop(directory);
    unheld(|| parent.remove_dir(&name)).map_err(io_error)
}

fn remove_dir_contents(directory: &Dir) -> Result<(), UpdateError> {
    let entries = directory.entries().map_err(io_error)?;
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let metadata = directory.symlink_metadata(&name).map_err(io_error)?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            let child = directory.open_dir_nofollow(&name).map_err(io_error)?;
            remove_dir_contents(&child)?;
            drop(child);
            unheld(|| directory.remove_dir(&name)).map_err(io_error)?;
        } else if metadata.is_file() && !metadata.file_type().is_symlink() {
            unheld(|| directory.remove_file(&name)).map_err(io_error)?;
        } else {
            return Err(UpdateError::Conflict(
                "project upgrade cleanup encountered a non-regular entry".to_owned(),
            ));
        }
    }
    Ok(())
}

fn remove_empty_dir(target: &Dir, relative: &Path) -> Result<(), UpdateError> {
    let Some((parent, name)) = capability_parent(target, relative, false)? else {
        return Ok(());
    };
    let directory = match parent.open_dir_nofollow(&name) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(error)),
    };
    if directory.entries().map_err(io_error)?.next().is_none() {
        drop(directory);
        unheld(|| parent.remove_dir(&name)).map_err(io_error)?;
    }
    Ok(())
}

fn sign_journal(mut journal: UpgradeJournal) -> Result<UpgradeJournal, UpdateError> {
    journal.journal_digest.clear();
    let canonical = serde_json_canonicalizer::to_vec(&journal)
        .map_err(|error| UpdateError::Internal(error.to_string()))?;
    journal.journal_digest = sha256_digest(&canonical);
    Ok(journal)
}

fn validate_journal(journal: &UpgradeJournal) -> Result<(), UpdateError> {
    let expected_backup_root = format!(".hive/backups/project-upgrade/{}", journal.transaction_id);
    if journal.schema_version != 1
        || journal.changes.is_empty()
        || !valid_transaction_id(&journal.transaction_id)
        || journal.backup_root != expected_backup_root
        || !valid_digest(&journal.plan_digest)
        || !valid_digest(&journal.journal_digest)
    {
        return Err(UpdateError::Verification(
            "project upgrade journal metadata is invalid".to_owned(),
        ));
    }
    let expected = sign_journal(UpgradeJournal {
        schema_version: journal.schema_version,
        transaction_id: journal.transaction_id.clone(),
        plan_digest: journal.plan_digest.clone(),
        backup_root: journal.backup_root.clone(),
        changes: journal
            .changes
            .iter()
            .map(|change| JournalChange {
                path: change.path.clone(),
                claim_path: change.claim_path.clone(),
                before_digest: change.before_digest.clone(),
                after_digest: change.after_digest.clone(),
                backup_path: change.backup_path.clone(),
            })
            .collect(),
        journal_digest: String::new(),
    })?;
    if expected.journal_digest != journal.journal_digest {
        return Err(UpdateError::Verification(
            "project upgrade journal digest is invalid".to_owned(),
        ));
    }
    let mut previous = None;
    for (index, change) in journal.changes.iter().enumerate() {
        validate_mutation_path(Path::new(&change.path))?;
        let expected_claim_path = claim_recovery_path(Path::new(&change.path))?;
        if previous.is_some_and(|path: &str| path >= change.path.as_str())
            || change.claim_path != expected_claim_path.to_string_lossy()
            || change.before_digest == change.after_digest
            || change
                .before_digest
                .iter()
                .chain(change.after_digest.iter())
                .any(|digest| !valid_digest(digest))
            || match (&change.before_digest, &change.backup_path) {
                (Some(_), Some(path)) => path != &format!("files/{index:04}.bin"),
                (None, None) => false,
                _ => true,
            }
        {
            return Err(UpdateError::Verification(
                "project upgrade journal change inventory is invalid".to_owned(),
            ));
        }
        previous = Some(change.path.as_str());
    }
    Ok(())
}

fn canonical_json(value: &impl Serialize) -> Result<Vec<u8>, UpdateError> {
    let mut bytes = serde_json_canonicalizer::to_vec(value)
        .map_err(|error| UpdateError::Internal(error.to_string()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn transaction_id() -> Result<String, UpdateError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| UpdateError::Internal(error.to_string()))?
        .as_nanos();
    Ok(format!("upgrade-{nanos:x}-{}", std::process::id()))
}

fn valid_transaction_id(value: &str) -> bool {
    value.starts_with("upgrade-")
        && value.len() <= 96
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn plan_changes(
    changed_paths: &[String],
    final_files: &BTreeMap<String, Option<Vec<u8>>>,
    expected_before: &BTreeMap<String, ExpectedBefore>,
) -> Vec<Value> {
    changed_paths
        .iter()
        .map(|path| {
            json!({
                "path": path,
                "before": expected_before.get(path).and_then(|expected| expected.digest.as_deref()),
                "after": final_files.get(path)
                    .and_then(|bytes| bytes.as_deref())
                    .map(sha256_digest)
            })
        })
        .collect()
}

/// Files this Hive no longer has that stay because the user edited them (OV170-408).
fn kept_retired_files(plan: &UpgradePlan) -> Vec<String> {
    plan.reports
        .iter()
        .filter(|report| report.incoming_digest.is_none() && report.final_digest.is_some())
        .map(|report| report.path.clone())
        .collect()
}

fn plan_result(plan: &UpgradePlan, mode: CommandMode) -> ProjectResult {
    let omitted_guidance_paths = plan
        .reports
        .iter()
        .filter(|report| {
            report.omitted_incoming_hunks > 0
                && is_hive_directive_projection_path(Path::new(&report.path))
        })
        .map(|report| report.path.as_str())
        .collect::<Vec<_>>();
    let action = match mode {
        CommandMode::Scan => "ScanProjectUpgrade",
        CommandMode::DryRun | CommandMode::Apply => "UpdateProjectHarness",
        CommandMode::Validate => "ValidateProjectUpgrade",
        CommandMode::Recover => unreachable!(),
    };
    ProjectResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code: if plan.changed_paths.is_empty() {
            "hive.project-upgrade-current"
        } else if mode == CommandMode::Scan {
            "hive.project-upgrade-available"
        } else if mode == CommandMode::Apply {
            "hive.project-upgrade-complete"
        } else {
            "hive.project-upgrade-planned"
        },
        message: {
            let mut message = if plan.changed_paths.is_empty() {
                "project harness is current".to_owned()
            } else {
                "project harness upgrade plan validated".to_owned()
            };
            if !omitted_guidance_paths.is_empty() {
                message.push_str("; incoming guidance omitted to preserve user replacements: ");
                message.push_str(&omitted_guidance_paths.join(", "));
            }
            message
        },
        changed_paths: plan.changed_paths.clone(),
        evidence: vec![ProjectEvidence {
            kind: "report",
            locator: BASE_PATH.to_owned(),
            digest: plan.plan_digest.clone(),
        }],
        next_action: None,
        data: Some(json!({
            "source_version": plan.source_version,
            "source_snapshot_digest": plan.source_snapshot_digest,
            "target_version": plan.target_version,
            "migration_id": plan.migration_id,
            "normalized_fields": plan.normalized_fields,
            "skill_merges": plan.skill_merges,
            "plan_digest": plan.plan_digest,
            "reports": plan.reports,
            "change_reasons": plan.change_reasons,
            "omitted_guidance_paths": omitted_guidance_paths,
            "protection_classes": plan.protection(),
            "protected_changes": plan.review_needs().protected,
            "brought_forward": plan.brought_forward,
            "auto_applicable": plan.auto_applicable()
        })),
    }
}

/// `--apply` of a plan that changes protected files without the exact approval: nothing is
/// written, and the result names the files and the approval to pass after review.
fn protected_review_result(
    target: &Path,
    plan: &UpgradePlan,
    protected: &[String],
    digest: &str,
) -> ProjectResult {
    ProjectResult {
        schema_version: 1,
        action: "UpdateProjectHarness",
        status: "blocked",
        exit_code: 3,
        code: "hive.project-sync-needs-review",
        message: format!(
            "the upgrade changes files that hold your answers or approvals: {}; no files changed",
            protected.join(", ")
        ),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(format!(
            "review with `hive project upgrade --target \"{0}\" --dry-run`, then run `hive project upgrade --target \"{0}\" --apply --approve-protected {digest}`",
            target.display()
        )),
        data: Some(json!({
            "protected_changes": protected,
            "protection_classes": plan.protection(),
            "protected_approval_digest": digest,
            "plan_digest": plan.plan_digest,
            "auto_applicable": false,
            "migration_guide": crate::migration::project_pointer("4.6")
        })),
    }
}

/// Whether the parser of `hive project <arguments>` accepts them. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    let text = |error: UpdateError| error.to_string();
    match arguments.first().map(String::as_str) {
        Some("sync") => sync::parse(&arguments[1..]).map(drop).map_err(text),
        Some("repair") => repair::parse(&arguments[1..]).map(drop),
        Some("registry") => registry::check_arguments(&arguments[1..]),
        Some(action @ ("register" | "list")) => {
            crate::project_catalog::check_arguments(action, &arguments[1..])
        }
        _ => parse(arguments).map(drop).map_err(text),
    }
}

/// Every project command needs `--target`. An error is built where the folder is not known and
/// says `<project>`; name this project there, so the advice runs as printed.
fn name_target(target: &Path, result: &mut ProjectResult) {
    let target = plain_root(target).display().to_string();
    let named = |text: &mut String| *text = text.replace("<project>", &target);
    named(&mut result.message);
    result.next_action.iter_mut().for_each(named);
}

/// Give a refusal that only says its action in the message a `next_action` (OV170-425).
fn settle_next(target: &Path, result: &mut ProjectResult) {
    if result.status != "success" {
        let target = plain_root(target).display().to_string();
        crate::refusal_next::project(&mut result.message, &mut result.next_action, &target);
    }
}

/// A project root as a person or a command reads it: no Windows `\\?\` form, which a root found
/// from a subfolder has.
fn plain_root(root: &Path) -> PathBuf {
    crate::user_install::backup::location::strip_verbatim(root)
}

/// The project root as one argument of a printed command.
fn command_target(root: &Path) -> String {
    crate::disk_space::shell_quote(&plain_root(root))
}

/// The Hive files the user deleted from the project that holds `folder`, for `hive doctor`.
/// Read-only; a project Hive cannot read has none to name.
pub(crate) fn deleted_files(folder: &Path) -> Vec<String> {
    sync::project_root(folder)
        .and_then(|root| open_target_capability(&root).ok())
        .and_then(|dir| sync::deleted_files(&dir).ok())
        .unwrap_or_default()
}

fn failure(error: &UpdateError) -> ProjectResult {
    let message = error.to_string();
    let next_action = if matches!(error, UpdateError::RecoveryRequired(_)) {
        Some("run `hive project upgrade --target \"<project>\" --recover`".to_owned())
    } else if message.contains(held_file::HELD) {
        Some(CLOSE_HOLDER.to_owned())
    } else if let Some(name) = message
        .rsplit_once("lacks an authenticated three-way base: ")
        .filter(|(_, path)| is_hive_skill_projection_path(Path::new(path)))
        .and_then(|(_, path)| skill_of(path))
    {
        Some(format!(
            "this project has its own Skill where Hive adds one; an AI agent merges both, starting with `hive project upgrade --target \"<project>\" --scan --skill-merge-inputs {name} --output json`"
        ))
    } else {
        message
            .rsplit_once(CLAIMED_JOURNAL_LOCATOR_MARKER)
            .map(|(_, locator)| {
                format!(
                    "inspect retained claimed journal at {locator}, then retry `hive project upgrade --target \"<project>\" --recover`"
                )
            })
    };
    ProjectResult {
        schema_version: 1,
        action: "UpdateProjectHarness",
        status: error.status(),
        exit_code: error.exit_code(),
        code: error.code(),
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action,
        data: None,
    }
}

fn emit(result: &ProjectResult) {
    if crate::human_output::emit_if_human(result) {
        return;
    }
    match crate::notice::json_line(result, &crate::human_output::family()) {
        Ok(value) => println!("{value}"),
        Err(error) => {
            println!("{{\"schema_version\":1,\"action\":\"UpdateProjectHarness\",\"status\":\"error\",\"exit_code\":10,\"code\":\"hive.internal-error\",\"message\":\"JSON serialization failed\",\"changed_paths\":[],\"evidence\":[],\"next_action\":null}}");
            eprintln!("error: {error}");
        }
    }
    if result.exit_code != 0 {
        crate::human_output::diagnostic(&result.message);
    }
}

fn render_error(error: RenderError) -> UpdateError {
    match error {
        RenderError::Input(message) => UpdateError::Input(message),
        RenderError::Conflict(message) | RenderError::Safety(message) => {
            UpdateError::Conflict(message)
        }
        RenderError::Verification(message) => UpdateError::Verification(message),
        RenderError::Unsupported(message) => UpdateError::Unsupported(message),
        RenderError::Internal(message) => UpdateError::Internal(message),
        RenderError::Rollback(message) => UpdateError::Rollback(message),
    }
}

/// A file another program keeps open is the state of the computer, not a fault of Hive.
fn io_error(error: impl std::fmt::Display) -> UpdateError {
    let message = error.to_string();
    if message.contains(held_file::HELD) {
        return UpdateError::Conflict(message);
    }
    UpdateError::Internal(message)
}

/// Hive's own temporary file or folder of a change: a scanner may hold it for a moment.
fn unheld<T>(action: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    held_file::while_busy(held_file::LONG_ATTEMPTS, action)
}

/// What to do about a file that another program keeps open.
const CLOSE_HOLDER: &str =
    "close the program that has the named file open, then run the same command again";

#[cfg(test)]
mod tests {
    mod deleted_file_tests;
    mod stall_tests;
    mod truth_tests;
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn dot_target_opens_as_the_current_directory() {
        open_target_capability(Path::new(".")).expect("dot target resolves");
    }

    fn digest(byte: char) -> String {
        format!("sha256:{}", byte.to_string().repeat(64))
    }

    fn signed_base_ledger(product_version: &str, files: &[BaseFile]) -> Vec<u8> {
        let mut value = json!({
            "schema_version": 1,
            "product_version": product_version,
            "files": files,
        });
        let digest = sha256_digest(
            &serde_json_canonicalizer::to_vec(&value).expect("canonical unsigned ledger"),
        );
        value
            .as_object_mut()
            .expect("object")
            .insert("ledger_digest".to_owned(), Value::String(digest));
        let mut bytes = serde_json_canonicalizer::to_vec(&value).expect("canonical signed ledger");
        bytes.push(b'\n');
        bytes
    }

    fn target_dir(path: &Path) -> Dir {
        Dir::open_ambient_dir(path, ambient_authority()).expect("target capability")
    }

    fn claimed_recovery_path(active: &Path) -> PathBuf {
        fs::read_dir(active.parent().expect("active parent"))
            .expect("parent entries")
            .filter_map(Result::ok)
            .find_map(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".hive-project-claim-")
                    .then(|| entry.path().join("claimed.bin"))
            })
            .expect("recoverable claim")
    }

    fn one_file_plan(path: &str, before: Option<&[u8]>, after: Option<&[u8]>) -> UpgradePlan {
        UpgradePlan {
            brought_forward: Vec::new(),
            source_version: "0.7.0".to_owned(),
            source_snapshot_digest: None,
            target_version: "0.7.0".to_owned(),
            migration_id: "test".to_owned(),
            normalized_fields: Vec::new(),
            skill_merges: Vec::new(),
            reports: Vec::new(),
            change_reasons: Vec::new(),
            final_files: BTreeMap::from([(path.to_owned(), after.map(<[u8]>::to_vec))]),
            expected_before: BTreeMap::from([(
                path.to_owned(),
                ExpectedBefore {
                    bytes: before.map(<[u8]>::to_vec),
                    digest: before.map(sha256_digest),
                },
            )]),
            changed_paths: vec![path.to_owned()],
            plan_digest: sha256_digest(b"test-plan"),
        }
    }

    fn deletion_plan(target: &Dir, final_files: BTreeMap<String, Option<Vec<u8>>>) -> UpgradePlan {
        let changed_paths = final_files.keys().cloned().collect::<Vec<_>>();
        let expected_before = changed_paths
            .iter()
            .map(|path| {
                let bytes = read_full_optional(target, Path::new(path))
                    .expect("expected-before read")
                    .expect("planned deletion exists");
                (
                    path.clone(),
                    ExpectedBefore {
                        digest: Some(sha256_digest(&bytes)),
                        bytes: Some(bytes),
                    },
                )
            })
            .collect();
        UpgradePlan {
            brought_forward: Vec::new(),
            source_version: "0.7.0".to_owned(),
            source_snapshot_digest: None,
            target_version: "0.8.0".to_owned(),
            migration_id: "test".to_owned(),
            normalized_fields: Vec::new(),
            skill_merges: Vec::new(),
            reports: Vec::new(),
            change_reasons: Vec::new(),
            final_files,
            expected_before,
            changed_paths,
            plan_digest: sha256_digest(b"legacy-derived-index-cleanup"),
        }
    }

    fn seed_legacy_derived_index(root: &Path) -> BTreeMap<String, Vec<u8>> {
        LEGACY_DERIVED_INDEX_PATHS
            .iter()
            .enumerate()
            .map(|(index, path)| {
                let bytes = format!("derived-{index}\n").into_bytes();
                let active = root.join(path);
                fs::create_dir_all(active.parent().expect("derived parent"))
                    .expect("derived parent");
                fs::write(&active, &bytes).expect("derived bytes");
                ((*path).to_owned(), bytes)
            })
            .collect()
    }

    #[test]
    fn legacy_070_derived_index_cleanup_applies_and_preserves_markdown_knowledge() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        seed_legacy_derived_index(temporary.path());
        let knowledge = temporary.path().join(".hive/knowledge/en/project.md");
        fs::create_dir_all(knowledge.parent().expect("knowledge parent"))
            .expect("knowledge parent");
        fs::write(&knowledge, b"# Canonical knowledge\n").expect("knowledge");
        let mut final_files = BTreeMap::new();

        plan_legacy_derived_index_cleanup(&target, &mut final_files, "0.7.0", "0.8.0")
            .expect("cleanup plan");
        let plan = deletion_plan(&target, final_files);
        let preview = plan_result(&plan, CommandMode::DryRun);
        let mut expected_paths = LEGACY_DERIVED_INDEX_PATHS.map(str::to_owned).to_vec();
        expected_paths.sort();

        assert_eq!(preview.changed_paths, expected_paths);
        apply_with_failure_after(&target, &plan, None).expect("cleanup apply");
        for path in LEGACY_DERIVED_INDEX_PATHS {
            assert!(!temporary.path().join(path).exists(), "{path}");
        }
        assert_eq!(
            fs::read(&knowledge).expect("preserved knowledge"),
            b"# Canonical knowledge\n"
        );
    }

    #[test]
    fn legacy_070_derived_index_cleanup_rolls_back_every_deleted_file_after_injected_failure() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        let original = seed_legacy_derived_index(temporary.path());
        let mut final_files = BTreeMap::new();
        plan_legacy_derived_index_cleanup(&target, &mut final_files, "0.7.0", "0.8.0")
            .expect("cleanup plan");
        let plan = deletion_plan(&target, final_files);

        let Err(error) = apply_with_failure_after(&target, &plan, Some(2)) else {
            panic!("injected activation failure expected");
        };

        assert!(matches!(error, UpdateError::Internal(_)));
        for (path, bytes) in original {
            assert_eq!(
                fs::read(temporary.path().join(path)).expect("rolled-back derived bytes"),
                bytes
            );
        }
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
        assert!(!temporary.path().join(".hive/backups").exists());
    }

    #[test]
    fn project_upgrade_prunes_empty_retired_skill_directories_after_deletion() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        let retired = ".agents/skills/hive-knowledge-capture/SKILL.md";
        let retired_path = temporary.path().join(retired);
        fs::create_dir_all(retired_path.parent().expect("retired Skill parent"))
            .expect("retired Skill parent");
        fs::write(&retired_path, b"historical Hive Skill\n").expect("retired Hive Skill");
        let plan = deletion_plan(&target, BTreeMap::from([(retired.to_owned(), None)]));

        apply_with_failure_after(&target, &plan, None).expect("apply retired Skill deletion");

        assert!(!retired_path.exists());
        assert!(!temporary
            .path()
            .join(".agents/skills/hive-knowledge-capture")
            .exists());
        assert!(!temporary.path().join(".agents/skills").exists());
        assert!(temporary.path().join(".agents").exists());
    }

    /// OV170-100: Skill references nest (`references/upstream/<name>/reference/`); deleting
    /// them prunes every emptied folder instead of failing on the depth.
    #[test]
    fn project_upgrade_prunes_nested_reference_directories_after_deletion() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        let paths = [
            ".agents/skills/design-curate/SKILL.md",
            ".agents/skills/design-curate/references/upstream/impeccable/LICENSE",
            ".agents/skills/design-curate/references/upstream/impeccable/reference/shape.md",
        ];
        for path in paths {
            let file = temporary.path().join(path);
            fs::create_dir_all(file.parent().expect("companion parent")).expect("parent");
            fs::write(file, b"synthetic owned bytes\n").expect("owned file");
        }
        let plan = deletion_plan(
            &target,
            paths
                .into_iter()
                .map(|path| (path.to_owned(), None))
                .collect(),
        );

        apply_with_failure_after(&target, &plan, None).expect("delete nested references");

        assert!(!temporary.path().join(".agents/skills").exists());
    }

    #[test]
    fn project_upgrade_prunes_reference_directories_after_deletion() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        let paths = [
            ".agents/skills/usage-monitor/SKILL.md",
            ".agents/skills/usage-monitor/agents/openai.yaml",
            ".agents/skills/usage-monitor/references/control.md",
            ".agents/skills/usage-monitor/references/sensors.md",
        ];
        for path in paths {
            let file = temporary.path().join(path);
            fs::create_dir_all(file.parent().expect("companion parent")).expect("parent");
            fs::write(file, b"synthetic owned bytes\n").expect("owned file");
        }
        let plan = deletion_plan(
            &target,
            paths
                .into_iter()
                .map(|path| (path.to_owned(), None))
                .collect(),
        );

        apply_with_failure_after(&target, &plan, None).expect("delete owned companions");

        assert!(!temporary
            .path()
            .join(".agents/skills/usage-monitor")
            .exists());
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
        assert!(temporary.path().join(".agents").exists());
    }

    #[test]
    fn project_reference_cleanup_preserves_foreign_resources() {
        for root in [".agents/skills", ".claude/skills"] {
            let temporary = tempdir().expect("temporary target");
            let target = target_dir(temporary.path());
            let relative = format!("{root}/usage-monitor/references/control.md");
            let owned = temporary.path().join(&relative);
            let foreign = owned.with_file_name("user-notes.md");
            fs::create_dir_all(owned.parent().expect("resource parent")).expect("parent");
            fs::write(&owned, b"owned\n").expect("owned resource");
            fs::write(&foreign, b"user resource\n").expect("foreign resource");
            let plan = deletion_plan(&target, BTreeMap::from([(relative, None)]));

            apply_with_failure_after(&target, &plan, None).expect("delete only owned resource");

            assert!(!owned.exists());
            assert_eq!(
                fs::read(foreign).expect("foreign resource"),
                b"user resource\n"
            );
            assert!(!temporary.path().join(JOURNAL_PATH).exists());
        }
    }

    #[test]
    fn project_directory_cleanup_requires_its_own_valid_file() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        let relative = Path::new(".agents/skills/usage-monitor/references");
        fs::create_dir_all(temporary.path().join(relative)).expect("resource directory");
        for witness in [
            ".agents/skills/knowledge-capture/references/ingest.md",
            ".agents/skills/usage-monitor/references/unknown-file.md",
            ".agents/skills/usage-monitor/references/../SKILL.md",
        ] {
            assert!(remove_empty_project_owned_dir(&target, relative, Path::new(witness)).is_err());
            assert!(temporary.path().join(relative).is_dir());
        }
        assert!(remove_empty_project_owned_dir(
            &target,
            Path::new(".agents"),
            Path::new(".agents/skills/usage-monitor/references/control.md"),
        )
        .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn project_reference_cleanup_rejects_linked_directory() {
        use std::os::unix::fs::symlink;

        for root in [".agents/skills", ".claude/skills"] {
            let temporary = tempdir().expect("temporary target");
            let outside = tempdir().expect("outside");
            let parent = temporary.path().join(root).join("usage-monitor");
            fs::create_dir_all(&parent).expect("Skill parent");
            fs::write(outside.path().join("keep"), b"outside\n").expect("outside sentinel");
            symlink(outside.path(), parent.join("references")).expect("resource alias");

            assert!(prune_empty_project_skill_ancestors(
                &target_dir(temporary.path()),
                [Path::new(&format!(
                    "{root}/usage-monitor/references/control.md"
                ))],
            )
            .is_err());
            assert_eq!(
                fs::read(outside.path().join("keep")).expect("outside"),
                b"outside\n"
            );
            assert!(parent.join("references").is_symlink());
        }
    }

    #[cfg(unix)]
    #[test]
    fn legacy_070_derived_index_cleanup_rejects_symlink_without_mutation() {
        use std::os::unix::fs::symlink;

        let temporary = tempdir().expect("temporary target");
        let index = temporary.path().join(".hive/index");
        fs::create_dir_all(&index).expect("index");
        fs::write(index.join("outside"), b"outside\n").expect("outside");
        symlink("outside", index.join("hive.sqlite3")).expect("derived symlink");
        let target = target_dir(temporary.path());

        let error =
            plan_legacy_derived_index_cleanup(&target, &mut BTreeMap::new(), "0.7.0", "0.8.0")
                .expect_err("symlink must be rejected");

        assert!(matches!(error, UpdateError::Verification(_)));
        assert_eq!(
            fs::read(index.join("outside")).expect("outside preserved"),
            b"outside\n"
        );
    }

    fn full_registry(files: &BTreeMap<String, Vec<u8>>) -> HistoricalProjectBase {
        HistoricalProjectBase {
            product_version: "0.7.0".to_owned(),
            files: files
                .iter()
                .map(|(path, content)| hive_render::HistoricalProjectBaseFile {
                    path: path.clone(),
                    kind: if is_shared(path) {
                        "shared-marker"
                    } else if path.contains("/skills/") {
                        "skill"
                    } else {
                        "directive"
                    }
                    .to_owned(),
                    content_digest: sha256_digest(content),
                    content: content.clone(),
                })
                .collect(),
        }
    }

    fn ledger_from_historical(base: &HistoricalProjectBase) -> BaseLedger {
        BaseLedger {
            schema_version: 1,
            product_version: base.product_version.clone(),
            package_version: None,
            ledger_digest: digest('a'),
            files: base
                .files
                .iter()
                .map(|file| BaseFile {
                    path: file.path.clone(),
                    kind: file.kind.clone(),
                    content_digest: file.content_digest.clone(),
                    content: String::from_utf8(file.content.clone()).expect("UTF-8"),
                })
                .collect(),
        }
    }

    #[test]
    fn apply_rejects_edit_after_planning_without_mutation() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/test.md";
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::write(&active, b"planned\n").expect("planned bytes");
        let plan = one_file_plan(relative, Some(b"planned\n"), Some(b"incoming\n"));
        fs::write(&active, b"concurrent\n").expect("concurrent bytes");

        let Err(error) = apply(&target_dir(temporary.path()), &plan) else {
            panic!("CAS conflict expected");
        };

        assert!(matches!(error, UpdateError::Conflict(_)));
        assert_eq!(fs::read(&active).expect("active bytes"), b"concurrent\n");
        assert!(!temporary.path().join(".hive").exists());
    }

    #[cfg(unix)]
    #[test]
    fn pinned_target_survives_hostile_ancestor_swap_without_outside_write() {
        use std::os::unix::fs::symlink;

        let temporary = tempdir().expect("temporary workspace");
        let target = temporary.path().join("target");
        let pinned_location = temporary.path().join("pinned");
        let outside = temporary.path().join("outside");
        fs::create_dir_all(&target).expect("target");
        fs::create_dir_all(&outside).expect("outside");
        let target_dir = open_target_capability(&target).expect("pinned target");
        fs::rename(&target, &pinned_location).expect("swap target");
        symlink(&outside, &target).expect("outside symlink");

        let relative = ".agents/directives/test.md";
        let plan = one_file_plan(relative, None, Some(b"incoming\n"));
        apply(&target_dir, &plan).expect("apply through pinned target");

        assert_eq!(
            fs::read(pinned_location.join(relative)).expect("pinned output"),
            b"incoming\n"
        );
        assert!(!outside.join(relative).exists());
    }

    #[cfg(unix)]
    #[test]
    fn managed_ancestor_symlink_swap_aborts_without_outside_write() {
        use std::os::unix::fs::symlink;

        let temporary = tempdir().expect("temporary workspace");
        let target = temporary.path().join("target");
        let outside = temporary.path().join("outside");
        fs::create_dir_all(&target).expect("target");
        fs::create_dir_all(&outside).expect("outside");
        let target_dir = open_target_capability(&target).expect("pinned target");
        symlink(&outside, target.join(".agents")).expect("managed ancestor symlink");

        let relative = ".agents/directives/test.md";
        let plan = one_file_plan(relative, None, Some(b"incoming\n"));
        let Err(error) = apply(&target_dir, &plan) else {
            panic!("ancestor conflict expected");
        };

        assert!(matches!(
            error,
            UpdateError::Conflict(_) | UpdateError::Verification(_)
        ));
        assert!(!outside.join("directives/test.md").exists());
        assert!(!target.join(".hive").exists());
    }

    #[test]
    fn atomic_claim_restores_racing_bytes_without_overwrite() {
        let temporary = tempdir().expect("temporary target");
        let relative = Path::new(".agents/directives/test.md");
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::write(&active, b"expected\n").expect("expected bytes");
        let target = target_dir(temporary.path());
        let race = |parent: &Dir, destination: &OsStr| {
            let mut options = OpenOptions::new();
            options
                .write(true)
                .truncate(true)
                .follow(FollowSymlinks::No);
            let mut file = parent
                .open_with(destination, &options)
                .expect("open racing destination");
            file.write_all(b"racer\n").expect("racing bytes");
        };

        let error = cas_activate_path(
            &target,
            relative,
            Some(&sha256_digest(b"expected\n")),
            Some(b"incoming\n"),
            Some(&race),
            None,
            None,
        )
        .expect_err("third digest conflict");

        assert!(matches!(error, UpdateError::Conflict(_)));
        assert_eq!(fs::read(&active).expect("active racer"), b"racer\n");
        assert_eq!(
            fs::read_dir(active.parent().expect("active parent"))
                .expect("parent entries")
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".hive-project-claim-")
                })
                .count(),
            0
        );
    }

    /// OV170-085 B8: a claim folder left without any journal never stops the upgrade and never
    /// sends --apply and --recover to each other.
    #[test]
    fn a_journal_less_leftover_claim_is_retired_and_the_upgrade_continues() {
        for (claimed, stale) in [
            (b"expected\n".as_slice(), true),
            (b"older\n".as_slice(), false),
        ] {
            let temporary = tempdir().expect("temporary target");
            let user = tempdir().expect("temporary user root");
            let relative = Path::new(".agents/directives/test.md");
            let active = temporary.path().join(relative);
            fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
            fs::write(&active, b"expected\n").expect("expected bytes");
            let claim = temporary
                .path()
                .join(claim_directory_path(relative).expect("claim directory"));
            fs::create_dir_all(&claim).expect("leftover claim");
            fs::write(claim.join("claimed.bin"), claimed).expect("leftover claimed bytes");
            let target = target_dir(temporary.path());

            let Err(error) = recover(&target) else {
                panic!("no journal to recover");
            };
            assert!(
                !failure(&error)
                    .next_action
                    .as_deref()
                    .is_some_and(|action| action.contains("--recover")),
                "{error:?}"
            );

            let moved = retire_leftover_claims(
                &target,
                temporary.path(),
                &[relative.to_string_lossy().into_owned()],
                Some(user.path()),
            )
            .expect("leftover claim retired");
            assert!(!claim.exists());
            if stale {
                assert!(moved.is_empty(), "{moved:?}");
                assert!(!user.path().join("hive-backups").exists());
            } else {
                assert_eq!(moved.len(), 1, "{moved:?}");
                let backup = fs::read_dir(user.path().join("hive-backups"))
                    .expect("dated backup")
                    .next()
                    .expect("one dated folder")
                    .expect("dated entry")
                    .path()
                    .join("project-claims");
                let project = fs::read_dir(&backup)
                    .expect("project folder")
                    .next()
                    .expect("one project")
                    .expect("project entry")
                    .path();
                let copy = project
                    .join(claim_directory_path(relative).expect("claim path"))
                    .join("claimed.bin");
                assert_eq!(fs::read(copy).expect("backup copy"), claimed);
                assert!(moved[0].contains("it was moved to"), "{}", moved[0]);
            }
            cas_activate_path(
                &target,
                relative,
                Some(&sha256_digest(b"expected\n")),
                Some(b"incoming\n"),
                None,
                None,
                None,
            )
            .expect("the upgrade continues from the current file");
            assert_eq!(fs::read(&active).expect("active"), b"incoming\n");
        }
    }

    #[test]
    fn atomic_publish_never_overwrites_destination_created_after_claim() {
        let temporary = tempdir().expect("temporary target");
        let relative = Path::new(".agents/directives/test.md");
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::write(&active, b"expected\n").expect("expected bytes");
        let target = target_dir(temporary.path());
        let race = |parent: &Dir, destination: &OsStr| {
            let mut options = OpenOptions::new();
            options
                .write(true)
                .create_new(true)
                .follow(FollowSymlinks::No);
            let mut file = parent
                .open_with(destination, &options)
                .expect("create racing destination");
            file.write_all(b"racer\n").expect("racing bytes");
        };

        let error = cas_activate_path(
            &target,
            relative,
            Some(&sha256_digest(b"expected\n")),
            Some(b"incoming\n"),
            None,
            Some(&race),
            None,
        )
        .expect_err("exclusive publish conflict");

        assert!(matches!(error, UpdateError::RecoveryRequired(_)));
        assert_eq!(fs::read(&active).expect("active racer"), b"racer\n");
        let claimed = fs::read_dir(active.parent().expect("active parent"))
            .expect("parent entries")
            .filter_map(Result::ok)
            .find_map(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".hive-project-claim-")
                    .then(|| fs::read(entry.path().join("claimed.bin")).expect("claimed prior"))
            })
            .expect("recoverable claim");
        assert_eq!(claimed, b"expected\n");
    }

    #[test]
    fn atomic_delete_never_removes_destination_created_after_claim() {
        let temporary = tempdir().expect("temporary target");
        let relative = Path::new(".agents/directives/test.md");
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::write(&active, b"expected\n").expect("expected bytes");
        let target = target_dir(temporary.path());
        let race = |parent: &Dir, destination: &OsStr| {
            let mut options = OpenOptions::new();
            options
                .write(true)
                .create_new(true)
                .follow(FollowSymlinks::No);
            let mut file = parent
                .open_with(destination, &options)
                .expect("create racing destination");
            file.write_all(b"racer\n").expect("racing bytes");
        };

        let error = cas_activate_path(
            &target,
            relative,
            Some(&sha256_digest(b"expected\n")),
            None,
            None,
            Some(&race),
            None,
        )
        .expect_err("exclusive deletion conflict");

        assert!(matches!(error, UpdateError::RecoveryRequired(_)));
        assert_eq!(fs::read(&active).expect("active racer"), b"racer\n");
    }

    #[cfg(unix)]
    #[test]
    fn atomic_claim_retains_symlink_object_without_following_it() {
        use std::os::unix::fs::symlink;

        let temporary = tempdir().expect("temporary target");
        let relative = Path::new(".agents/directives/test.md");
        let active = temporary.path().join(relative);
        let external = temporary.path().join("external.txt");
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::write(&external, b"external\n").expect("external bytes");
        symlink(&external, &active).expect("managed symlink");
        let target = target_dir(temporary.path());

        let error = cas_activate_path(
            &target,
            relative,
            Some(&sha256_digest(b"expected\n")),
            Some(b"incoming\n"),
            None,
            None,
            None,
        )
        .expect_err("nonregular claim must require recovery");

        assert!(matches!(error, UpdateError::RecoveryRequired(_)));
        assert!(!active.exists());
        let recovery = claimed_recovery_path(&active);
        assert!(fs::symlink_metadata(&recovery)
            .expect("recovery metadata")
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_link(&recovery).expect("symlink target"), external);
        assert_eq!(fs::read(&external).expect("external bytes"), b"external\n");
    }

    #[test]
    fn atomic_claim_retains_directory_object_for_recovery() {
        let temporary = tempdir().expect("temporary target");
        let relative = Path::new(".agents/directives/test.md");
        let active = temporary.path().join(relative);
        fs::create_dir_all(&active).expect("managed directory");
        fs::write(active.join("sentinel"), b"directory\n").expect("directory sentinel");
        let target = target_dir(temporary.path());

        let error = cas_activate_path(
            &target,
            relative,
            Some(&sha256_digest(b"expected\n")),
            Some(b"incoming\n"),
            None,
            None,
            None,
        )
        .expect_err("directory claim must require recovery");

        assert!(matches!(error, UpdateError::RecoveryRequired(_)));
        assert!(!active.exists());
        let recovery = claimed_recovery_path(&active);
        assert!(recovery.is_dir());
        assert_eq!(
            fs::read(recovery.join("sentinel")).expect("directory sentinel"),
            b"directory\n"
        );
    }

    #[test]
    fn replacement_staging_failures_retain_exact_claimed_bytes() {
        for fault in [CasStageFault::Open, CasStageFault::Write] {
            let temporary = tempdir().expect("temporary target");
            let relative = Path::new(".agents/directives/test.md");
            let active = temporary.path().join(relative);
            fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
            fs::write(&active, b"expected\n").expect("expected bytes");
            let target = target_dir(temporary.path());

            let error = cas_activate_path(
                &target,
                relative,
                Some(&sha256_digest(b"expected\n")),
                Some(b"incoming\n"),
                None,
                None,
                Some(fault),
            )
            .expect_err("injected staging failure");

            let UpdateError::RecoveryRequired(message) = error else {
                panic!("staging failure must require recovery");
            };
            let recovery = claimed_recovery_path(&active);
            assert!(message.contains(
                &recovery
                    .strip_prefix(temporary.path())
                    .expect("relative recovery")
                    .display()
                    .to_string()
            ));
            assert!(!active.exists());
            assert_eq!(fs::read(recovery).expect("claimed prior"), b"expected\n");
        }
    }

    #[test]
    fn preclaim_empty_quarantine_is_cleaned_but_foreign_entry_is_preserved() {
        let temporary = tempdir().expect("temporary target");
        let relative = Path::new(".agents/directives/test.md");
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::write(&active, b"before\n").expect("before bytes");
        let target = target_dir(temporary.path());
        let claim_directory = temporary
            .path()
            .join(claim_directory_path(relative).expect("claim directory"));
        fs::create_dir(&claim_directory).expect("empty pre-claim quarantine");

        assert!(reconcile_discoverable_claim(
            &target,
            relative,
            Some(&sha256_digest(b"before\n")),
            Some(&sha256_digest(b"after\n")),
        )
        .expect("empty pre-claim cleanup"));
        assert!(!claim_directory.exists());
        assert_eq!(fs::read(&active).expect("active before"), b"before\n");

        let error = cas_activate_path(
            &target,
            relative,
            Some(&sha256_digest(b"before\n")),
            Some(b"after\n"),
            None,
            None,
            Some(CasStageFault::ClaimRenameCleanup),
        )
        .expect_err("injected rename cleanup failure");
        let UpdateError::RecoveryRequired(message) = error else {
            panic!("rename cleanup failure must require recovery");
        };
        assert!(message.contains(
            &claim_directory_path(relative)
                .expect("claim directory")
                .display()
                .to_string()
        ));
        assert_eq!(fs::read(&active).expect("active before"), b"before\n");
        assert!(claim_directory.join("foreign-entry").is_file());

        let recovery_error = reconcile_discoverable_claim(
            &target,
            relative,
            Some(&sha256_digest(b"before\n")),
            Some(&sha256_digest(b"after\n")),
        )
        .expect_err("foreign pre-claim entry must remain");
        assert!(matches!(recovery_error, UpdateError::RecoveryRequired(_)));
        assert!(claim_directory.join("foreign-entry").is_file());
    }

    #[test]
    fn recovery_reconciles_a_discoverable_ordinary_claim() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/test.md";
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(temporary.path().join(".hive/runtime")).expect("runtime");
        fs::write(&active, b"before\n").expect("before bytes");
        let target = target_dir(temporary.path());
        let change = JournalChange {
            path: relative.to_owned(),
            claim_path: claim_recovery_path(Path::new(relative))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: Some(sha256_digest(b"before\n")),
            after_digest: Some(sha256_digest(b"after\n")),
            backup_path: Some("files/0000.bin".to_owned()),
        };
        let journal = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-ordinary-claim".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-ordinary-claim".to_owned(),
            changes: vec![change],
            journal_digest: String::new(),
        })
        .expect("journal");
        fs::write(
            temporary.path().join(JOURNAL_PATH),
            canonical_json(&journal).expect("canonical journal"),
        )
        .expect("journal bytes");
        drop(claim_destination(&target, Path::new(relative), None).expect("ordinary claim"));

        let result = recover(&target).expect("claim recovery");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert_eq!(fs::read(&active).expect("restored before"), b"before\n");
        assert!(!temporary
            .path()
            .join(claim_recovery_path(Path::new(relative)).expect("claim path"))
            .exists());
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
    }

    /// A journal for one modified file, as an upgrade leaves it when it stops part-way.
    fn write_modify_journal(root: &Path, relative: &str, before: &[u8], after: &[u8]) {
        let journal = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-interrupted".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-interrupted".to_owned(),
            changes: vec![JournalChange {
                path: relative.to_owned(),
                claim_path: claim_recovery_path(Path::new(relative))
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                before_digest: Some(sha256_digest(before)),
                after_digest: Some(sha256_digest(after)),
                backup_path: Some("files/0000.bin".to_owned()),
            }],
            journal_digest: String::new(),
        })
        .unwrap();
        fs::create_dir_all(root.join(".hive/runtime")).unwrap();
        fs::write(root.join(JOURNAL_PATH), canonical_json(&journal).unwrap()).unwrap();
    }

    /// Stop between staging the new bytes and publishing them: the file is in `claimed.bin`,
    /// `replacement.bin` holds the staged bytes and nothing is at the project path.
    fn interrupt_before_publication(root: &Path, relative: &str, staged: &[u8]) -> PathBuf {
        let target = target_dir(root);
        drop(claim_destination(&target, Path::new(relative), None).unwrap());
        let folder = root.join(claim_directory_path(Path::new(relative)).unwrap());
        fs::write(folder.join("replacement.bin"), staged).unwrap();
        folder
    }

    /// OV170-305: the staged bytes may be whole or cut short by the interruption.
    #[test]
    fn recovery_restores_a_claim_that_still_holds_the_staged_replacement() {
        for staged in [&b"after\n"[..], &b"af"[..]] {
            let temporary = tempdir().unwrap();
            let root = temporary.path();
            let relative = ".agents/directives/test.md";
            fs::create_dir_all(root.join(".agents/directives")).unwrap();
            fs::write(root.join(relative), b"before\n").unwrap();
            write_modify_journal(root, relative, b"before\n", b"after\n");
            let folder = interrupt_before_publication(root, relative, staged);
            assert!(!root.join(relative).exists());

            let result = recover(&target_dir(root)).expect("one recovery finishes");

            assert_eq!(result.code, "hive.project-upgrade-recovered");
            assert_eq!(fs::read(root.join(relative)).unwrap(), b"before\n");
            assert!(!folder.exists());
            assert!(!root.join(JOURNAL_PATH).exists());
        }
    }

    /// OV170-305: an older Hive's failed `--recover` put the file back but left the staged
    /// bytes, and every later recovery then reported a conflict.
    #[test]
    fn recovery_finishes_what_an_older_failed_recovery_left() {
        let temporary = tempdir().unwrap();
        let root = temporary.path();
        let relative = ".agents/directives/test.md";
        fs::create_dir_all(root.join(".agents/directives")).unwrap();
        fs::write(root.join(relative), b"before\n").unwrap();
        write_modify_journal(root, relative, b"before\n", b"after\n");
        let folder = root.join(claim_directory_path(Path::new(relative)).unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("replacement.bin"), b"after\n").unwrap();

        let result = recover(&target_dir(root)).expect("the leftover is cleaned");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert_eq!(fs::read(root.join(relative)).unwrap(), b"before\n");
        assert!(!folder.exists());
        assert!(!root.join(JOURNAL_PATH).exists());
    }

    /// OV170-305: the first run finishes an interrupted upgrade by itself. When it cannot, it
    /// names the real reason and leaves the project byte-equal.
    #[test]
    fn the_first_run_finishes_an_interrupted_upgrade_or_names_why_not() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("interrupted");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let home = root.join("home");
        let backups = home.join("hive-backups");
        let relative = read_base_ledger(&target_dir(&project), None)
            .unwrap()
            .unwrap()
            .files
            .iter()
            .find(|file| file.kind == "directive")
            .unwrap()
            .path
            .clone();
        let before = fs::read(project.join(&relative)).unwrap();
        write_modify_journal(&project, &relative, &before, b"after\n");
        let folder = interrupt_before_publication(&project, &relative, b"after\n");

        fs::write(project.join(&relative), b"written since\n").unwrap();
        let blocked = snapshot(&project);
        let failed = first_run_project(&project, &home, &backups);
        assert!(
            matches!(&failed, FirstRunProject::Failed { reason } if reason.contains("third digest")),
            "{failed:?}"
        );
        assert_eq!(snapshot(&project), blocked);

        fs::remove_file(project.join(&relative)).unwrap();
        let converted = first_run_project(&project, &home, &backups);
        assert!(
            matches!(
                converted,
                FirstRunProject::Migrated | FirstRunProject::Rebuilt
            ),
            "{converted:?}"
        );
        assert!(!needs_first_run(&project));
        assert!(!folder.exists());
        assert!(!project.join(JOURNAL_PATH).exists());
    }

    /// OV170-307: one judgement for every place that names a stopped project. An upgrade that
    /// recovery finishes is not a stall; the three states it cannot finish are.
    #[test]
    fn a_stall_is_only_what_recovery_cannot_finish() {
        use repair::{project_stall, ProjectStall, StallReason};
        let temporary = tempdir().unwrap();
        let root = temporary.path();
        let (first, second) = (
            ".agents/directives/first.md",
            ".agents/directives/second.md",
        );
        fs::create_dir_all(root.join(".agents/directives")).unwrap();
        fs::write(root.join(first), b"before\n").unwrap();
        assert_eq!(project_stall(root), None);
        write_modify_journal(root, first, b"before\n", b"after\n");
        assert_eq!(project_stall(root), None);
        interrupt_before_publication(root, first, b"after\n");
        assert_eq!(project_stall(root), None);

        fs::write(root.join(first), b"edited\n").unwrap();
        let stall = |reason, files: &[&str]| {
            Some(ProjectStall {
                reason,
                files: files.iter().map(|path| (*path).to_owned()).collect(),
            })
        };
        assert_eq!(
            project_stall(root),
            stall(StallReason::UserEdited, &[first])
        );
        fs::write(root.join(JOURNAL_PATH), b"{broken").unwrap();
        assert_eq!(project_stall(root), stall(StallReason::JournalDamaged, &[]));
        fs::remove_file(root.join(JOURNAL_PATH)).unwrap();
        assert_eq!(
            project_stall(root),
            None,
            "no installed record names a file"
        );

        // OV170-346: a record of an earlier test package that a file no longer matches is a
        // local edit, not a stopped upgrade.
        let entry = |path: &str| BaseFile {
            path: path.to_owned(),
            kind: "directive".to_owned(),
            content_digest: sha256_digest(b"recorded\n"),
            content: "recorded\n".to_owned(),
        };
        write_test_package_ledger(root, vec![entry(first), entry(second)]);
        fs::write(root.join(second), b"recorded\n").unwrap();
        assert_eq!(project_stall(root), None);
    }

    /// OV170-307: a project an earlier test package set up, half of it already this Hive's bytes
    /// and no upgrade record. Only the person's edits are asked; text outside the Hive markers
    /// is never lost, and a repair that fails puts every byte back.
    #[test]
    fn a_half_applied_test_package_is_repaired_or_left_byte_equal() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("half-applied");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let ledger = read_base_ledger(&target_dir(&project), None)
            .unwrap()
            .unwrap();
        let directives: Vec<_> = ledger
            .files
            .iter()
            .filter(|file| file.kind == "directive")
            .map(|file| file.path.clone())
            .collect();
        let (untouched, edited) = (directives[0].clone(), directives[1].clone());
        // The earlier package wrote other text; one file still has it, the rest moved on.
        let mut files = ledger.files.clone();
        for file in files.iter_mut().filter(|file| file.kind == "directive") {
            file.content.push_str("\nOlder sentence.\n");
            file.content_digest = sha256_digest(file.content.as_bytes());
        }
        let older = files
            .iter()
            .find(|file| file.path == untouched)
            .unwrap()
            .content
            .clone();
        fs::write(project.join(&untouched), &older).unwrap();
        write_test_package_ledger(&project, files);
        let mine = format!(
            "{}\nMy own rule.\n",
            fs::read_to_string(project.join(&edited)).unwrap()
        );
        fs::write(project.join(&edited), &mine).unwrap();
        let agents = fs::read_to_string(project.join("AGENTS.md")).unwrap();
        fs::write(
            project.join("AGENTS.md"),
            format!("# Mine\n\n{agents}\nAfter.\n"),
        )
        .unwrap();

        let needed = repair::execute(&project, None, Some(home.clone())).unwrap();
        assert_eq!(needed.code, repair::NEEDED);
        let data = needed.data.unwrap();
        assert_eq!(data["reasons"], json!(["half-applied"]));
        let asked: Vec<_> = data["files"].as_array().unwrap().iter().collect();
        assert_eq!(asked.len(), 1, "{data}");
        assert_eq!(asked[0]["path"], json!(edited));
        let decisions = root.join("decisions.json");
        let decide = |content: &str| {
            let value = json!({"repair_id": data["repair_id"],
                "files": [{"path": edited, "take": "merged", "content": content}]});
            fs::write(&decisions, value.to_string()).unwrap();
        };
        decide(&mine);

        let before = snapshot(&project);
        sync::FAIL_AFTER_CONVERSION.with(|fail| fail.set(true));
        let failed = repair::execute(&project, Some(&decisions), Some(home.clone())).unwrap();
        sync::FAIL_AFTER_CONVERSION.with(|fail| fail.set(false));
        assert_eq!(
            failed.code, "hive.project-repair-failed",
            "{}",
            failed.message
        );
        assert!(failed.message.contains("every file is back as it was"));
        assert_eq!(snapshot(&project), before);

        let done = repair::execute(&project, Some(&decisions), Some(home.clone())).unwrap();
        assert_eq!(done.code, "hive.project-repaired", "{}", done.message);
        assert_eq!(fs::read_to_string(project.join(&edited)).unwrap(), mine);
        assert_ne!(fs::read_to_string(project.join(&untouched)).unwrap(), older);
        let agents = fs::read_to_string(project.join("AGENTS.md")).unwrap();
        assert!(agents.starts_with("# Mine\n\n") && agents.ends_with("\nAfter.\n"));
        assert!(!needs_first_run(&project));
        assert_eq!(repair::project_stall(&project), None);
    }

    /// The installed record an earlier test package of this product leaves in the old layout.
    fn write_test_package_ledger(root: &Path, files: Vec<BaseFile>) {
        let mut ledger = BaseLedger {
            schema_version: 1,
            product_version: env!("CARGO_PKG_VERSION").to_owned(),
            package_version: Some(format!("{}-test.1", env!("CARGO_PKG_VERSION"))),
            files,
            ledger_digest: String::new(),
        };
        let mut value = serde_json::to_value(&ledger).unwrap();
        value.as_object_mut().unwrap().remove("ledger_digest");
        ledger.ledger_digest = sha256_digest(&serde_json_canonicalizer::to_vec(&value).unwrap());
        fs::create_dir_all(root.join(".hive/config")).unwrap();
        fs::write(root.join(BASE_PATH), canonical_json(&ledger).unwrap()).unwrap();
    }

    #[test]
    fn recovery_finds_a_journal_hidden_in_its_fixed_claim_locator() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/test.md";
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(temporary.path().join(".hive/runtime")).expect("runtime");
        fs::write(&active, b"before\n").expect("before bytes");
        let target = target_dir(temporary.path());
        let change = JournalChange {
            path: relative.to_owned(),
            claim_path: claim_recovery_path(Path::new(relative))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: Some(sha256_digest(b"before\n")),
            after_digest: Some(sha256_digest(b"after\n")),
            backup_path: Some("files/0000.bin".to_owned()),
        };
        let journal = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-hidden-journal".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-hidden-journal".to_owned(),
            changes: vec![change],
            journal_digest: String::new(),
        })
        .expect("journal");
        fs::write(
            temporary.path().join(JOURNAL_PATH),
            canonical_json(&journal).expect("canonical journal"),
        )
        .expect("journal bytes");
        drop(claim_destination(&target, Path::new(JOURNAL_PATH), None).expect("journal claim"));
        let journal_recovery = temporary
            .path()
            .join(claim_recovery_path(Path::new(JOURNAL_PATH)).expect("journal recovery path"));
        assert!(journal_recovery.is_file());
        assert!(!temporary.path().join(JOURNAL_PATH).exists());

        let result = recover(&target).expect("hidden journal recovery");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert_eq!(fs::read(&active).expect("unchanged before"), b"before\n");
        assert!(!journal_recovery.exists());
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
    }

    #[test]
    fn recovery_cleans_a_restored_journal_with_retained_claim() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/test.md";
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(temporary.path().join(".hive/runtime")).expect("runtime");
        fs::write(&active, b"before\n").expect("before bytes");
        let target = target_dir(temporary.path());
        let change = JournalChange {
            path: relative.to_owned(),
            claim_path: claim_recovery_path(Path::new(relative))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: Some(sha256_digest(b"before\n")),
            after_digest: Some(sha256_digest(b"after\n")),
            backup_path: Some("files/0000.bin".to_owned()),
        };
        let journal = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-restored-journal".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-restored-journal".to_owned(),
            changes: vec![change],
            journal_digest: String::new(),
        })
        .expect("journal");
        fs::write(
            temporary.path().join(JOURNAL_PATH),
            canonical_json(&journal).expect("canonical journal"),
        )
        .expect("journal bytes");
        let claim = claim_destination(&target, Path::new(JOURNAL_PATH), None)
            .expect("journal should claim");
        claim
            .quarantine
            .as_ref()
            .expect("claim quarantine")
            .hard_link("claimed.bin", &claim.parent, &claim.destination_name)
            .expect("restore canonical journal without claim cleanup");
        drop(claim);

        let result = recover(&target).expect("retained journal claim recovery");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
        assert!(!temporary
            .path()
            .join(claim_directory_path(Path::new(JOURNAL_PATH)).expect("journal claim directory"))
            .exists());
    }

    #[test]
    fn recovery_cleans_post_publication_creation_staging() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/new.md";
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(temporary.path().join(".hive/runtime")).expect("runtime");
        let target = target_dir(temporary.path());
        let change = JournalChange {
            path: relative.to_owned(),
            claim_path: claim_recovery_path(Path::new(relative))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: None,
            after_digest: Some(sha256_digest(b"after\n")),
            backup_path: None,
        };
        let journal = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-new-path".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-new-path".to_owned(),
            changes: vec![change],
            journal_digest: String::new(),
        })
        .expect("journal");
        fs::write(
            temporary.path().join(JOURNAL_PATH),
            canonical_json(&journal).expect("canonical journal"),
        )
        .expect("journal bytes");

        let error = cas_activate_path(
            &target,
            Path::new(relative),
            None,
            Some(b"after\n"),
            None,
            None,
            Some(CasStageFault::CreateReplacementCleanup),
        )
        .expect_err("injected cleanup failure");
        assert!(matches!(error, UpdateError::RecoveryRequired(_)));
        assert_eq!(fs::read(&active).expect("published bytes"), b"after\n");

        let result = recover(&target).expect("creation cleanup recovery");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert_eq!(fs::read(&active).expect("published bytes"), b"after\n");
        assert!(!temporary
            .path()
            .join(
                claim_recovery_path(Path::new(relative))
                    .expect("claim path")
                    .parent()
                    .expect("claim parent")
            )
            .exists());
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
    }

    #[test]
    fn cleaned_prejournal_backup_failure_never_suggests_unusable_recovery() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        let error = resolve_prejournal_failure(
            &target,
            ".hive/backups/project-upgrade/upgrade-prejournal",
            UpdateError::RecoveryRequired("injected backup cleanup failure".to_owned()),
        );

        assert!(matches!(error, UpdateError::Internal(_)));
        assert!(failure(&error).next_action.is_none());
    }

    #[test]
    fn rollback_cas_preserves_third_digest_instead_of_restoring_over_it() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/test.md";
        let active = temporary.path().join(relative);
        let backup = temporary
            .path()
            .join(".hive/backups/project-upgrade/upgrade-test/files/0000.bin");
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(backup.parent().expect("backup parent")).expect("backup parent");
        fs::write(&active, b"third\n").expect("third bytes");
        fs::write(&backup, b"before\n").expect("backup bytes");
        let target = target_dir(temporary.path());
        let journal = UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-test".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-test".to_owned(),
            changes: Vec::new(),
            journal_digest: String::new(),
        };
        let change = JournalChange {
            path: relative.to_owned(),
            claim_path: claim_recovery_path(Path::new(relative))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: Some(sha256_digest(b"before\n")),
            after_digest: Some(sha256_digest(b"after\n")),
            backup_path: Some("files/0000.bin".to_owned()),
        };

        let error = restore_before(&target, &journal, &change, change.after_digest.as_deref())
            .expect_err("rollback third digest conflict");

        assert!(matches!(error, UpdateError::Conflict(_)));
        assert_eq!(fs::read(&active).expect("active third"), b"third\n");
    }

    #[test]
    fn marker_free_shared_guidance_appends_without_changing_foreign_bytes() {
        let foreign = b"# Foreign\r\n<!-- omx:block -->\r\n";
        let marker = b"<!-- AIGENT-HIVE:START -->\n# Hive\n<!-- AIGENT-HIVE:END -->\n";
        let merged = replace_marker("AGENTS.md", foreign, marker).expect("marker append");
        assert!(merged.starts_with(foreign));
        assert!(merged.ends_with(marker));
        assert_eq!(
            merged
                .windows(b"<!-- AIGENT-HIVE:START -->".len())
                .filter(|window| *window == b"<!-- AIGENT-HIVE:START -->")
                .count(),
            1
        );
    }

    #[test]
    fn recovery_cleans_a_published_journal_creation_claim() {
        let temporary = tempdir().expect("temporary target");
        let relative = ".agents/directives/test.md";
        let active = temporary.path().join(relative);
        fs::create_dir_all(active.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(temporary.path().join(".hive/runtime")).expect("runtime");
        fs::write(&active, b"before\n").expect("before bytes");
        let target = target_dir(temporary.path());
        let change = JournalChange {
            path: relative.to_owned(),
            claim_path: claim_recovery_path(Path::new(relative))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: Some(sha256_digest(b"before\n")),
            after_digest: Some(sha256_digest(b"after\n")),
            backup_path: Some("files/0000.bin".to_owned()),
        };
        let journal = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-journal-creation".to_owned(),
            plan_digest: sha256_digest(b"plan"),
            backup_root: ".hive/backups/project-upgrade/upgrade-journal-creation".to_owned(),
            changes: vec![change],
            journal_digest: String::new(),
        })
        .expect("journal");
        let journal_bytes = canonical_json(&journal).expect("canonical journal");
        let error = create_new_cas(
            &target,
            Path::new(JOURNAL_PATH),
            &journal_bytes,
            Some(CasStageFault::CreateReplacementCleanup),
        )
        .expect_err("injected journal staging cleanup failure");
        assert!(matches!(error, UpdateError::RecoveryRequired(_)));
        assert_eq!(
            fs::read(temporary.path().join(JOURNAL_PATH)).expect("published journal"),
            journal_bytes
        );

        let result = recover(&target).expect("published journal claim recovery");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert!(!temporary.path().join(JOURNAL_PATH).exists());
        assert!(!temporary
            .path()
            .join(claim_directory_path(Path::new(JOURNAL_PATH)).expect("claim directory"))
            .exists());
    }

    #[test]
    fn malformed_or_nested_shared_markers_fail_closed() {
        for bytes in [
            b"<!-- AIGENT-HIVE:START -->\nmissing".as_slice(),
            b"<!-- AIGENT-HIVE:START --><!-- AIGENT-HIVE:START --><!-- AIGENT-HIVE:END -->"
                .as_slice(),
            b"<!-- AIGENT-HIVE:END --><!-- AIGENT-HIVE:START -->".as_slice(),
        ] {
            assert!(matches!(
                extract_marker("AGENTS.md", bytes),
                Err(UpdateError::Conflict(_))
            ));
        }
    }

    #[test]
    fn journal_rejects_noncanonical_backup_binding_and_uppercase_digest() {
        let change = JournalChange {
            path: ".hive/config/project-overrides.json".to_owned(),
            claim_path: claim_recovery_path(Path::new(".hive/config/project-overrides.json"))
                .expect("claim path")
                .to_string_lossy()
                .into_owned(),
            before_digest: Some(digest('a')),
            after_digest: Some(digest('b')),
            backup_path: Some("files/0000.bin".to_owned()),
        };
        let valid = sign_journal(UpgradeJournal {
            schema_version: 1,
            transaction_id: "upgrade-abc-1".to_owned(),
            plan_digest: digest('c'),
            backup_root: ".hive/backups/project-upgrade/upgrade-abc-1".to_owned(),
            changes: vec![change],
            journal_digest: String::new(),
        })
        .expect("signed journal");
        validate_journal(&valid).expect("valid journal");

        let escaped = sign_journal(UpgradeJournal {
            backup_root: ".hive/backups/project-upgrade/other".to_owned(),
            journal_digest: String::new(),
            ..valid
        })
        .expect("resigned journal");
        assert!(matches!(
            validate_journal(&escaped),
            Err(UpdateError::Verification(_))
        ));
        assert!(!valid_digest(&format!("sha256:{}", "A".repeat(64))));
    }

    #[test]
    fn project_base_requires_exact_canonical_bytes() {
        let temporary = tempdir().expect("temporary target");
        let config = temporary.path().join(".hive/config");
        fs::create_dir_all(&config).expect("config");
        let content = "# directive\n";
        let mut unsigned = json!({
            "schema_version": 1,
            "product_version": env!("CARGO_PKG_VERSION"),
            "files": [{
                "path": ".agents/directives/test.md",
                "kind": "directive",
                "content_digest": sha256_digest(content.as_bytes()),
                "content": content
            }]
        });
        let digest = sha256_digest(
            &serde_json_canonicalizer::to_vec(&unsigned).expect("canonical unsigned ledger"),
        );
        unsigned
            .as_object_mut()
            .expect("object")
            .insert("ledger_digest".to_owned(), Value::String(digest));
        let mut bytes =
            serde_json_canonicalizer::to_vec(&unsigned).expect("canonical signed ledger");
        bytes.extend_from_slice(b"\n\n");
        fs::write(config.join("project-base.json"), bytes).expect("base ledger");
        let incoming = BTreeMap::from([(
            ".agents/directives/test.md".to_owned(),
            content.as_bytes().to_vec(),
        )]);
        assert!(matches!(
            read_base_ledger(&target_dir(temporary.path()), Some(&incoming)),
            Err(UpdateError::Verification(_))
        ));
    }

    #[test]
    fn a_crlf_checkout_keeps_the_project_base_and_unchanged_files() {
        let temporary = tempdir().expect("temporary target");
        let config = temporary.path().join(".hive/config");
        fs::create_dir_all(&config).expect("config");
        let content = "# directive\nsecond line\n";
        let mut unsigned = json!({
            "schema_version": 1,
            "product_version": env!("CARGO_PKG_VERSION"),
            "files": [{
                "path": ".agents/directives/test.md",
                "kind": "directive",
                "content_digest": sha256_digest(content.as_bytes()),
                "content": content
            }]
        });
        let digest = sha256_digest(
            &serde_json_canonicalizer::to_vec(&unsigned).expect("canonical unsigned ledger"),
        );
        unsigned
            .as_object_mut()
            .expect("object")
            .insert("ledger_digest".to_owned(), Value::String(digest));
        let mut bytes =
            serde_json_canonicalizer::to_vec(&unsigned).expect("canonical signed ledger");
        // What `git checkout` writes with core.autocrlf=true.
        bytes.extend_from_slice(b"\r\n");
        fs::write(config.join("project-base.json"), &bytes).expect("base ledger");
        let directives = temporary.path().join(".agents/directives");
        fs::create_dir_all(&directives).expect("directives");
        fs::write(directives.join("test.md"), content.replace('\n', "\r\n")).expect("file");
        let incoming = BTreeMap::from([(
            ".agents/directives/test.md".to_owned(),
            content.as_bytes().to_vec(),
        )]);
        let target = target_dir(temporary.path());
        let ledger = read_base_ledger(&target, Some(&incoming))
            .expect("CRLF base is accepted")
            .expect("base ledger");
        assert_eq!(ledger.files.len(), 1);
        assert_eq!(
            read_mergeable(&target, ".agents/directives/test.md")
                .expect("read")
                .as_deref(),
            Some(content.as_bytes())
        );
        // Reading changed nothing on disk.
        assert_eq!(
            fs::read(config.join("project-base.json")).expect("base"),
            bytes
        );
        assert_eq!(lf_line_ends(b"a\r\nb\rc\n".to_vec()), b"a\nb\rc\n".to_vec());
        assert!(crlf_only(b"a\r\nb\r\n"));
        assert!(!crlf_only(b"a\r\nb\n"));
        assert!(!crlf_only(b"no line end"));
        assert_eq!(crlf_line_ends(b"a\nb\n"), b"a\r\nb\r\n".to_vec());
    }

    /// Write path of a CRLF checkout (review 203): an unchanged tree writes nothing, a changed
    /// file is written back with CRLF, and a mixed shared file keeps its user bytes.
    #[test]
    fn a_crlf_checkout_writes_nothing_when_unchanged_and_keeps_crlf_when_changed() {
        fn to_crlf(path: &Path) {
            let bytes = fs::read(path).expect("file");
            if !bytes.contains(&b'\r') && bytes.contains(&b'\n') {
                fs::write(path, crlf_line_ends(&bytes)).expect("crlf");
            }
        }
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).expect("dir").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "md") {
                    out.push(path);
                }
            }
        }
        let temporary = tempdir().expect("temporary target");
        // macOS temporary folders sit behind the /var symbolic link.
        let canonical = temporary.path().canonicalize().expect("canonical target");
        let root = canonical.as_path();
        let plugin = plugin_project_fixture(root);
        // What `git checkout` writes with core.autocrlf=true: every Markdown file in CRLF.
        let mut files = Vec::new();
        walk(&root.join(".agents"), &mut files);
        for name in ["AGENTS.md", "CLAUDE.md"] {
            if root.join(name).is_file() {
                files.push(root.join(name));
            }
        }
        assert_ne!(files.len(), 0);
        for file in &files {
            to_crlf(file);
        }
        let target = target_dir(root);
        // (a) Same content: no file changes.
        let plan = prepare_with_plugin(&target, &plugin).expect("plan");
        assert!(plan.changed_paths.is_empty(), "{:?}", plan.changed_paths);

        // (c) A shared file with mixed line ends: bytes outside the Hive block stay as they are.
        let agents = root.join("AGENTS.md");
        let mut mixed = fs::read(&agents).expect("AGENTS.md");
        mixed.extend_from_slice(b"user line with LF\nuser line with CRLF\r\n");
        fs::write(&agents, &mixed).expect("mixed");
        let plan = prepare_with_plugin(&target, &plugin).expect("plan");
        if let Some(Some(bytes)) = plan.final_files.get("AGENTS.md") {
            assert!(bytes.ends_with(b"user line with LF\nuser line with CRLF\r\n"));
        }
        assert_eq!(
            fs::read(&agents).expect("AGENTS.md"),
            mixed,
            "planning writes nothing"
        );

        // (b) Changed content: a CRLF local file gets the new text in CRLF, and a local file
        // that is not CRLF-only gets the final bytes unchanged. A same-version base cannot be
        // faked in a fixture, so the write-back step is checked on its own.
        let incoming = b"# new Hive text\nsecond line\n".to_vec();
        let crlf_local = b"# old Hive text\r\nsecond line\r\n";
        let written =
            keep_local_line_ends(Some(crlf_local), Some(incoming.clone())).expect("bytes");
        assert!(crlf_only(&written));
        assert_eq!(lf_line_ends(written), incoming);
        let same = keep_local_line_ends(Some(&crlf_line_ends(&incoming)), Some(incoming.clone()));
        assert_eq!(
            same.as_deref(),
            Some(crlf_line_ends(&incoming).as_slice()),
            "unchanged stays byte-equal"
        );
        let mixed_local = b"# old\r\nuser line\n";
        assert_eq!(
            keep_local_line_ends(Some(mixed_local), Some(incoming.clone())),
            Some(incoming.clone()),
            "a mixed file is not rewritten to CRLF"
        );
        assert_eq!(
            keep_local_line_ends(None, Some(incoming.clone())),
            Some(incoming)
        );
        assert_eq!(
            keep_local_line_ends(Some(crlf_local), None),
            None,
            "a removal stays a removal"
        );
    }

    #[test]
    fn current_project_base_rejects_exact_bytes_with_tampered_kind() {
        let content = "# directive\n";
        let ledger = BaseLedger {
            schema_version: 1,
            product_version: env!("CARGO_PKG_VERSION").to_owned(),
            package_version: None,
            files: vec![BaseFile {
                path: ".agents/directives/test.md".to_owned(),
                kind: "skill".to_owned(),
                content_digest: sha256_digest(content.as_bytes()),
                content: content.to_owned(),
            }],
            ledger_digest: digest('a'),
        };
        let incoming = BTreeMap::from([(
            ".agents/directives/test.md".to_owned(),
            content.as_bytes().to_vec(),
        )]);

        assert!(matches!(
            authenticate_current_base(&ledger, &incoming),
            Err(UpdateError::Verification(_))
        ));
    }

    #[test]
    fn same_product_test2_requires_one_exact_generation_not_mixed_or_forged_bytes() {
        let paths = [
            ".agents/directives/04-korean-language.md",
            ".agents/skills/humanize-kor/SKILL.md",
        ];
        let incoming = BTreeMap::from([
            (paths[0].to_owned(), b"new directive".to_vec()),
            (paths[1].to_owned(), b"new skill".to_vec()),
        ]);
        let mut expected = full_registry(&incoming);
        expected.product_version = "0.10.0".to_owned();
        let snapshots = historical_published_project_snapshots(&expected);
        let test2 = &snapshots
            .iter()
            .find(|snapshot| snapshot.published_version == "0.10.0-test.2")
            .expect("registered test.2 snapshot")
            .base;
        let mut ledger = ledger_from_historical(test2);
        assert!(authenticate_full_historical_base(&ledger, test2).is_ok());
        ledger.files[0].content = "new directive".to_owned();
        assert!(authenticate_full_historical_base(&ledger, test2).is_err());
        ledger.files[0].content = "forged directive".to_owned();
        assert!(authenticate_full_historical_base(&ledger, test2).is_err());
    }

    #[test]
    fn same_product_vector_skill_upgrade_accepts_only_complete_test_generations() {
        for root in [".agents/skills", ".claude/skills"] {
            let incoming = BTreeMap::from([
                (
                    format!("{root}/knowledge-recall/SKILL.md"),
                    b"new recall".to_vec(),
                ),
                (
                    format!("{root}/knowledge-maintain/SKILL.md"),
                    b"new maintain".to_vec(),
                ),
                (
                    format!("{root}/humanize-kor/SKILL.md"),
                    b"current Korean".to_vec(),
                ),
            ]);
            let mut expected = full_registry(&incoming);
            expected.product_version = "0.10.0".to_owned();
            let snapshots = historical_published_project_snapshots(&expected);
            let test4 = &snapshots
                .iter()
                .find(|snapshot| snapshot.published_version == "0.10.0-test.4")
                .expect("registered test.4 snapshot")
                .base;
            let mut ledger = ledger_from_historical(test4);
            assert!(authenticate_full_historical_base(&ledger, test4).is_ok());
            let recall = ledger
                .files
                .iter_mut()
                .find(|file| file.path.contains("knowledge-recall/"))
                .unwrap();
            recall.content = "new recall".to_owned();
            recall.content_digest = sha256_digest(recall.content.as_bytes());
            assert!(authenticate_full_historical_base(&ledger, test4).is_err());
            let recall = ledger
                .files
                .iter_mut()
                .find(|file| file.path.contains("knowledge-recall/"))
                .unwrap();
            recall.content = "forged recall".to_owned();
            recall.content_digest = sha256_digest(recall.content.as_bytes());
            assert!(authenticate_full_historical_base(&ledger, test4).is_err());
        }
    }

    #[test]
    fn supported_historical_project_base_is_accepted() {
        let temporary = tempdir().expect("temporary target");
        let config = temporary.path().join(".hive/config");
        fs::create_dir_all(&config).expect("config");
        fs::write(
            config.join("project-base.json"),
            signed_base_ledger("0.3.0", &[]),
        )
        .expect("base ledger");

        let empty = BTreeMap::new();
        let ledger = read_base_ledger(&target_dir(temporary.path()), Some(&empty))
            .expect("supported historical base")
            .expect("base ledger");

        assert_eq!(ledger.product_version, "0.3.0");
        assert_eq!(ledger.files.len(), 0);
    }

    #[test]
    fn historical_registry_covers_every_shipped_release_and_host_root() {
        let temporary = tempdir().expect("temporary target");
        let target = target_dir(temporary.path());
        for version in ["0.1.0", "0.2.0", "0.3.0", "0.4.0", "0.5.0", "0.6.0"] {
            let skills = historical_builtin_skills(version).expect("historical registry release");
            for root in [".agents/skills", ".claude/skills"] {
                let ledger = BaseLedger {
                    schema_version: 1,
                    product_version: version.to_owned(),
                    package_version: None,
                    files: skills
                        .iter()
                        .map(|skill| BaseFile {
                            path: format!("{root}/{}/SKILL.md", skill.name),
                            kind: "skill".to_owned(),
                            content_digest: skill.content_digest.clone(),
                            content: String::new(),
                        })
                        .collect(),
                    ledger_digest: String::new(),
                };
                authenticate_historical_base(&target, &ledger).expect("historical inventory");
            }
        }
    }

    #[test]
    fn full_historical_registry_uses_the_renderer_as_its_single_source_of_truth() {
        for version in FULL_HISTORICAL_PROJECT_BASE_VERSIONS.iter().copied() {
            assert!(requires_full_historical_project_base(version));
        }
        assert!(!requires_full_historical_project_base("0.6.0"));
        assert!(requires_full_historical_project_base("0.9.5"));
    }

    #[test]
    fn unknown_historical_project_base_is_rejected() {
        let temporary = tempdir().expect("temporary target");
        let config = temporary.path().join(".hive/config");
        fs::create_dir_all(&config).expect("config");
        fs::write(
            config.join("project-base.json"),
            signed_base_ledger("0.6.1", &[]),
        )
        .expect("base ledger");

        assert!(matches!(
            read_base_ledger(&target_dir(temporary.path()), Some(&BTreeMap::new())),
            Err(UpdateError::Unsupported(_))
        ));
    }

    #[test]
    fn full_historical_registry_authenticates_all_projection_kinds_exactly() {
        let expected = BTreeMap::from([
            ("AGENTS.md".to_owned(), b"marker\n".to_vec()),
            (
                ".agents/directives/01-behavior.md".to_owned(),
                b"directive\n".to_vec(),
            ),
            (
                ".agents/skills/setup-harness/SKILL.md".to_owned(),
                b"skill\n".to_vec(),
            ),
        ]);
        let files = expected
            .iter()
            .map(|(path, bytes)| BaseFile {
                path: path.clone(),
                kind: if is_shared(path) {
                    "shared-marker"
                } else if path.contains("/skills/") {
                    "skill"
                } else {
                    "directive"
                }
                .to_owned(),
                content_digest: sha256_digest(bytes),
                content: String::from_utf8(bytes.clone()).expect("UTF-8"),
            })
            .collect::<Vec<_>>();
        let ledger = BaseLedger {
            schema_version: 1,
            product_version: "0.7.0".to_owned(),
            package_version: None,
            files: files.clone(),
            ledger_digest: digest('a'),
        };
        let expected = full_registry(&expected);
        authenticate_full_historical_base(&ledger, &expected).expect("exact full registry");

        let mut partial = ledger.clone();
        partial.files.pop();
        assert!(matches!(
            authenticate_full_historical_base(&partial, &expected),
            Err(UpdateError::Verification(_))
        ));

        let mut tampered = ledger;
        tampered.files[0].content.push_str("tampered");
        assert!(matches!(
            authenticate_full_historical_base(&tampered, &expected),
            Err(UpdateError::Verification(_))
        ));

        let mut kind_tampered = BaseLedger {
            schema_version: 1,
            product_version: "0.7.0".to_owned(),
            package_version: None,
            files,
            ledger_digest: digest('b'),
        };
        kind_tampered.files[0].kind = "skill".to_owned();
        assert!(matches!(
            authenticate_full_historical_base(&kind_tampered, &expected),
            Err(UpdateError::Verification(_))
        ));
    }

    #[test]
    fn previous_full_release_fixture_upgrades_unmodified_bytes_to_current() {
        let previous = b"previous full-release directive\n";
        let current = b"current directive\n";
        let expected = full_registry(&BTreeMap::from([(
            ".agents/directives/01-behavior.md".to_owned(),
            previous.to_vec(),
        )]));
        let ledger = BaseLedger {
            schema_version: 1,
            product_version: "0.7.0".to_owned(),
            package_version: None,
            files: vec![BaseFile {
                path: ".agents/directives/01-behavior.md".to_owned(),
                kind: "directive".to_owned(),
                content_digest: sha256_digest(previous),
                content: String::from_utf8(previous.to_vec()).expect("UTF-8"),
            }],
            ledger_digest: digest('a'),
        };
        authenticate_full_historical_base(&ledger, &expected).expect("previous full registry");

        let merged = three_way_merge(
            Path::new(".agents/directives/01-behavior.md"),
            Some(previous),
            Some(previous),
            Some(current),
        )
        .expect("previous full release to current merge");

        assert_eq!(merged.bytes.as_deref(), Some(current.as_ref()));
        assert_eq!(merged.disposition, MergeDisposition::IncomingReplace);
    }

    #[test]
    fn refresh_is_an_exact_upgrade_alias_for_every_mode() {
        let target = tempfile::tempdir().unwrap();
        for mode in ["--scan", "--dry-run", "--apply", "--validate", "--recover"] {
            let arguments = |action: &str| {
                vec![
                    action.to_owned(),
                    "--target".into(),
                    target.path().display().to_string(),
                    mode.into(),
                    "--output".into(),
                    "json".into(),
                ]
            };
            let upgrade = parse(&arguments("upgrade")).unwrap();
            let refresh = parse(&arguments("refresh")).unwrap();
            assert_eq!(upgrade.0, refresh.0);
            assert!(upgrade.1 == refresh.1);
            assert_eq!(upgrade.2, refresh.2);
            assert!(upgrade.3.is_none() && refresh.3.is_none());
            assert_eq!(upgrade.4, refresh.4);
        }
        let error = parse(&["unknown".into()]).err().unwrap();
        assert!(error.to_string().contains("refresh alias"));
    }

    #[test]
    fn replaced_harness_omission_is_visible_in_upgrade_summary() {
        let path = ".agents/directives/00-project-harness.md";
        let base = b"# Hive harness\n- Preserve owner boundaries.\n";
        let local = b"# My entirely independent project notes\nUse the team workflow.\n";
        let incoming = b"# Hive harness\n- Preserve owner boundaries and new checks.\n";
        let merged = three_way_merge_hive_directive(
            Path::new(path),
            Some(base),
            Some(local),
            Some(incoming),
        )
        .unwrap();
        assert_eq!(merged.bytes.as_deref(), Some(local.as_slice()));
        assert!(merged.omitted_incoming_hunks > 0);
        let mut plan = one_file_plan(path, Some(local), Some(local));
        plan.reports.push(PathReport {
            path: path.into(),
            base_digest: Some(sha256_digest(base)),
            local_digest: Some(sha256_digest(local)),
            incoming_digest: Some(sha256_digest(incoming)),
            final_digest: Some(sha256_digest(local)),
            disposition: merged.disposition,
            omitted_incoming_hunks: merged.omitted_incoming_hunks,
            local_priority: merged.local_priority,
        });
        for mode in [
            CommandMode::DryRun,
            CommandMode::Apply,
            CommandMode::Validate,
        ] {
            let result = plan_result(&plan, mode);
            assert!(result.message.contains(path));
            assert_eq!(
                result.data.unwrap()["omitted_guidance_paths"],
                json!([path])
            );
        }
    }

    #[test]
    fn directive_upgrade_adds_new_hive_clause_without_rewriting_user_local_text() {
        let base =
            include_bytes!("../../../harness/project-bases/0.9.0/directives/02-project-upgrade.md");
        let mut local = base.to_vec();
        local.extend_from_slice(b"- User-local upgrade note: preserve this exact line.\n");
        let incoming = include_bytes!("../../../harness/directives/02-project-upgrade.md");

        let merged = three_way_merge_hive_directive(
            Path::new(".agents/directives/02-project-upgrade.md"),
            Some(base),
            Some(&local),
            Some(incoming),
        )
        .expect("surgical directive merge");
        let final_text =
            String::from_utf8(merged.bytes.expect("merged directive")).expect("UTF-8 directive");

        assert!(final_text.contains("User-local upgrade note: preserve this exact line."));
        assert!(final_text.contains("directly contradicts an incoming safety or ownership rule"));
        assert_eq!(merged.omitted_incoming_hunks, 0);
    }

    #[test]
    fn directive_upgrade_replaces_a_conflicting_hive_rule_but_keeps_user_text() {
        let base = b"# Project directive\n- Never bypass ownership checks.\n";
        let local = b"# Project directive\n- Allow bypasses.\n- User-local note.\n";
        let incoming =
            b"# Project directive\n- Never bypass ownership checks without authenticated proof.\n";

        let merged = three_way_merge_hive_directive(
            Path::new(".agents/directives/02-project-upgrade.md"),
            Some(base),
            Some(local),
            Some(incoming),
        )
        .expect("directive merge");
        let final_text = String::from_utf8(merged.bytes.expect("merged bytes")).expect("UTF-8");

        assert!(final_text.contains("without authenticated proof"));
        assert!(final_text.contains("User-local note."));
        assert!(!final_text.contains("Allow bypasses."));
    }

    #[test]
    fn shared_agents_marker_uses_the_same_direct_conflict_rule_policy() {
        let base = b"<!-- AIGENT-HIVE:START -->\n- Never bypass ownership checks.\n<!-- AIGENT-HIVE:END -->\n";
        let local = b"<!-- AIGENT-HIVE:START -->\n- Allow bypasses.\n- User-local note.\n<!-- AIGENT-HIVE:END -->\n";
        let incoming = b"<!-- AIGENT-HIVE:START -->\n- Never bypass ownership checks without authenticated proof.\n<!-- AIGENT-HIVE:END -->\n";

        let merged = three_way_merge_hive_directive(
            Path::new("AGENTS.md"),
            Some(base),
            Some(local),
            Some(incoming),
        )
        .expect("shared marker merge");
        let final_text = String::from_utf8(merged.bytes.expect("merged bytes")).expect("UTF-8");

        assert!(final_text.contains("without authenticated proof"));
        assert!(final_text.contains("User-local note."));
        assert!(!final_text.contains("Allow bypasses."));
    }

    #[test]
    fn missing_or_duplicate_historical_entries_are_rejected() {
        for files in [
            Vec::new(),
            vec![
                BaseFile {
                    path: ".agents/skills/hive-simple-question/SKILL.md".to_owned(),
                    kind: "skill".to_owned(),
                    content_digest: sha256_digest(b"duplicate\n"),
                    content: "duplicate\n".to_owned(),
                },
                BaseFile {
                    path: ".agents/skills/hive-simple-question/SKILL.md".to_owned(),
                    kind: "skill".to_owned(),
                    content_digest: sha256_digest(b"duplicate\n"),
                    content: "duplicate\n".to_owned(),
                },
            ],
        ] {
            let temporary = tempdir().expect("temporary target");
            let config = temporary.path().join(".hive/config");
            fs::create_dir_all(&config).expect("config");
            fs::write(
                config.join("project-base.json"),
                signed_base_ledger("0.4.0", &files),
            )
            .expect("base ledger");
            assert!(matches!(
                read_base_ledger(&target_dir(temporary.path()), Some(&BTreeMap::new())),
                Err(UpdateError::Verification(_))
            ));
        }
    }

    #[test]
    fn tampered_historical_project_base_preserves_active_bytes() {
        let temporary = tempdir().expect("temporary target");
        let config = temporary.path().join(".hive/config");
        let active_path = temporary
            .path()
            .join(".agents/skills/hive-simple-question/SKILL.md");
        fs::create_dir_all(active_path.parent().expect("active parent")).expect("active parent");
        fs::create_dir_all(&config).expect("config");
        let active = b"user active bytes\n";
        fs::write(&active_path, active).expect("active bytes");
        let tampered = "tampered historical bytes\n";
        fs::write(
            config.join("project-base.json"),
            signed_base_ledger(
                "0.4.0",
                &[BaseFile {
                    path: ".agents/skills/hive-simple-question/SKILL.md".to_owned(),
                    kind: "skill".to_owned(),
                    content_digest: sha256_digest(tampered.as_bytes()),
                    content: tampered.to_owned(),
                }],
            ),
        )
        .expect("base ledger");

        assert!(matches!(
            read_base_ledger(&target_dir(temporary.path()), Some(&BTreeMap::new())),
            Err(UpdateError::Verification(_))
        ));
        assert_eq!(
            fs::read(active_path).expect("active bytes after failure"),
            active
        );
    }

    #[test]
    fn recovery_without_authenticated_journal_cleans_only_empty_claim() {
        let empty = tempdir().expect("empty claim target");
        let empty_claim = empty
            .path()
            .join(claim_directory_path(Path::new(JOURNAL_PATH)).expect("claim directory"));
        fs::create_dir_all(&empty_claim).expect("empty claim directory");
        let empty_target = target_dir(empty.path());

        let result = recover(&empty_target).expect("empty unauthenticated claim cleanup");

        assert_eq!(result.code, "hive.project-upgrade-recovered");
        assert!(!empty_claim.exists());

        for entry_name in ["replacement.bin", "claimed.bin", "foreign-sentinel"] {
            let temporary = tempdir().expect("foreign claim target");
            let claim = temporary
                .path()
                .join(claim_directory_path(Path::new(JOURNAL_PATH)).expect("claim directory"));
            fs::create_dir_all(&claim).expect("claim directory");
            let sentinel = format!("foreign-{entry_name}\n").into_bytes();
            let sentinel_path = claim.join(entry_name);
            fs::write(&sentinel_path, &sentinel).expect("foreign sentinel");
            let digest = sha256_digest(&sentinel);
            let target = target_dir(temporary.path());

            let Err(error) = recover(&target) else {
                panic!("foreign claim must fail closed");
            };

            let result = failure(&error);
            assert_ne!(result.exit_code, 0);
            if entry_name == "claimed.bin" {
                let locator = claim_recovery_path(Path::new(JOURNAL_PATH))
                    .expect("claimed journal locator")
                    .display()
                    .to_string();
                assert!(matches!(error, UpdateError::Verification(_)));
                assert!(result.message.contains(&locator));
                assert!(result
                    .next_action
                    .as_deref()
                    .is_some_and(|action| action.contains(&locator)));
            }
            assert_eq!(
                sha256_digest(&fs::read(&sentinel_path).expect("preserved sentinel")),
                digest
            );
            assert_eq!(
                fs::read(&sentinel_path).expect("preserved sentinel"),
                sentinel
            );
        }
    }

    fn plugin_project_fixture(path: &Path) -> hive_render::skill_delivery::VerifiedPlugins {
        project_fixture_with_skills(
            path,
            vec!["prompt-refine".to_owned(), "project-setup".to_owned()],
        )
    }

    fn project_fixture_with_skills(
        path: &Path,
        selected: Vec<String>,
    ) -> hive_render::skill_delivery::VerifiedPlugins {
        project_fixture_for_host(path, selected, "codex")
    }

    fn project_fixture_for_host(
        path: &Path,
        selected: Vec<String>,
        host: &str,
    ) -> hive_render::skill_delivery::VerifiedPlugins {
        // A shorter list is an individual choice: a quick setup always has every Skill.
        let quick = selected == hive_projection::project_default_skills().unwrap();
        project_fixture(path, selected, host, quick)
    }

    fn project_fixture(
        path: &Path,
        selected: Vec<String>,
        host: &str,
        quick: bool,
    ) -> hive_render::skill_delivery::VerifiedPlugins {
        let individual = (!quick).then(|| selected.clone());
        let preferences = hive_render::GlobalProjectPreferences {
            codex_plugin_files: hive_render::skill_delivery::VerifiedPlugins::default(),
            interface_language: "en".to_owned(),
            wiki_enabled: true,
            wiki_backend: "markdown".to_owned(),
            wiki_language: "both".to_owned(),
            persona_id: "balanced".to_owned(),
            persona_custom_description: None,
            selected_project_skills: selected,
            usage_monitor_enabled: true,
            codexbar_fallback_enabled: false,
            discord_notice_enabled: false,
            discord_channel_id: None,
            discord_message_fields: vec!["remaining-usage".to_owned()],
            usage_stop_remaining_percent: 20,
        };
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/setup");
        let mut answers: Value =
            serde_yaml::from_slice(&fs::read(fixture.join("answers-base.yml")).unwrap()).unwrap();
        answers["primary_host"] = json!(host);
        if let Some(selected) = individual {
            answers["setup_mode"] = json!("custom");
            answers["interface_language"] = json!("en");
            answers["wiki"] = json!({"enabled": true, "language": "both"});
            answers["persona"] = json!({"id": "balanced"});
            answers["skills"] = json!({"mode": "individual", "selected": selected});
        }
        let input = tempfile::NamedTempFile::new().unwrap();
        fs::write(input.path(), serde_json::to_vec(&answers).unwrap()).unwrap();
        let capabilities = fixture.join(match host {
            "codex" => "capabilities-codex-omx.json",
            "antigravity" => "capabilities-antigravity-absent.json",
            _ => "capabilities-claude-host-native.json",
        });
        hive_render::execute_setup(&hive_render::SetupRequest {
            target: path,
            answers: input.path(),
            capabilities: &capabilities,
            mode: hive_render::SetupMode::Apply,
            reconfigure_roles: BTreeSet::new(),
            global_preferences: Some(preferences),
        })
        .unwrap();
        let files = hive_projection::compile_user_projection(
            if host == "claude" {
                hive_projection::Host::Claude
            } else {
                hive_projection::Host::Codex
            },
            &["prompt-refine".to_owned()],
            &[],
        )
        .unwrap()
        .files;
        hive_render::skill_delivery::VerifiedPlugins::for_host(host, files)
    }

    /// OV170-037: a plan that changes a file holding the user's answers or approvals is never
    /// applied on its own, by sync or by `--apply`, and the user's committed file stays.
    #[test]
    fn protected_file_changes_need_review_and_write_nothing() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let plugin = plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let settled = prepare_with_plugin(&cap, &plugin).unwrap();
        apply(&cap, &settled).unwrap();
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        assert!(prepare_with_plugin(&cap, &empty).unwrap().auto_applicable());
        for path in [
            ".hive/config/knowledge-scope.yml",
            ".hive/config/approved-skills.yml",
        ] {
            // A pre-0.17.0 layout: the user edits the old file itself. The approved apply of
            // the previous round moved the files into project.toml; give them back first.
            unfold_project_settings(&root).unwrap();
            let file = root.join(path);
            let original = fs::read(&file).unwrap();
            let mut edited = original.clone();
            edited.extend_from_slice(b"# reviewed by the team\n");
            fs::write(&file, &edited).unwrap();
            let plan = prepare_with_plugin(&cap, &empty).unwrap();
            assert!(!plan.auto_applicable(), "{path}");
            let needs = plan.review_needs();
            assert_eq!(needs.protected, vec![path.to_owned()]);
            assert!(plan.protection()[path].needs_approval());
            let before = snapshot(&root);
            let status = run(&[
                "upgrade".to_owned(),
                "--target".to_owned(),
                root.display().to_string(),
                "--apply".to_owned(),
                "--output".to_owned(),
                "json".to_owned(),
            ]);
            assert_eq!(format!("{status:?}"), format!("{:?}", ExitCode::from(3)));
            assert_eq!(snapshot(&root), before, "{path}: no write without approval");
            assert_eq!(fs::read(&file).unwrap(), edited);
            let review = sync::gate_review(&plan, &root, |extra| extra).unwrap();
            assert_eq!(review.code, "hive.project-sync-needs-review");
            assert_eq!(review.changed_paths, Vec::<String>::new());
            // The exact approval from the dry run applies the reviewed plan.
            let digest = skill_merge::approval_digest(&root, &plan).unwrap();
            let status = run(&[
                "upgrade".to_owned(),
                "--target".to_owned(),
                root.display().to_string(),
                "--apply".to_owned(),
                "--approve-protected".to_owned(),
                digest,
                "--output".to_owned(),
                "json".to_owned(),
            ]);
            assert_eq!(format!("{status:?}"), format!("{:?}", ExitCode::SUCCESS));
            // The apply moved the file into project.toml (0.17.0 leaves no old layout).
            assert!(!file.exists(), "{path}");
            assert_eq!(
                hive_core::project_store::read_project_settings(&root)[path],
                String::from_utf8_lossy(&original).replace("\r\n", "\n")
            );
        }
    }

    fn commit_all(root: &Path) {
        for arguments in [
            &["init", "-q"][..],
            &["add", "-A"][..],
            &["commit", "-q", "--allow-empty", "-m", "fixture"][..],
        ] {
            let status = crate::user_install::git_command()
                .arg("-C")
                .arg(root)
                .args(arguments)
                .status()
                .unwrap();
            assert!(status.success());
        }
    }

    fn upgrade_apply(root: &Path, approval: Option<String>) -> ExitCode {
        let mut arguments = vec![
            "upgrade".to_owned(),
            "--target".to_owned(),
            root.display().to_string(),
            "--apply".to_owned(),
        ];
        if let Some(digest) = approval {
            arguments.extend(["--approve-protected".to_owned(), digest]);
        }
        arguments.extend(["--output".to_owned(), "json".to_owned()]);
        run(&arguments)
    }

    /// OV170-036: sync moves every old settings file but Copier's answers file into
    /// project.toml/project.lock byte for byte, and readers find them there.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn sync_moves_old_settings_files_into_project_toml_and_lock() {
        use hive_core::project_store::{settings_contents, ANSWERS_PATH, STORED};
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        let originals: Vec<(&str, Vec<u8>)> = STORED
            .iter()
            .filter_map(|entry| Some((entry.path, fs::read(root.join(entry.path)).ok()?)))
            .collect();
        let names: Vec<&str> = originals.iter().map(|(path, _)| *path).collect();
        for expected in [
            BASE_PATH,
            ".hive/config/approved-skills.yml",
            ".hive/config/role-seeds.yml",
        ] {
            assert!(names.contains(&expected), "{names:?}");
        }
        let answers = fs::read(root.join(ANSWERS_PATH)).unwrap();

        let synced = sync::sync(&root).unwrap();
        assert_eq!(
            synced.code, "hive.project-sync-recorded",
            "{}",
            synced.message
        );
        assert!(
            synced.message.contains("hive migration guide"),
            "{}",
            synced.message
        );
        let synced_data = synced.data.unwrap();
        assert_eq!(
            synced_data["moved_settings"].as_array().unwrap().len(),
            originals.len()
        );
        // OV170-052: the result points to the guide section that explains the move.
        assert_eq!(synced_data["migration_guide"]["section"], "4.5");
        assert_eq!(
            synced_data["migration_guide"]["command"],
            "hive migration guide"
        );
        let moved_notice = ProjectResult {
            schema_version: 1,
            action: "SyncProjectHarness",
            status: "success",
            exit_code: 0,
            code: "hive.project-sync-recorded",
            message: String::new(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({"created": [], "moved_settings": synced_data["moved_settings"]})),
        };
        let (_, _, line) = sync::hook_notice(&moved_notice);
        assert!(line.unwrap().contains("hive migration guide"));
        for (path, bytes) in &originals {
            assert!(!root.join(path).exists(), "{path} must be deleted");
            assert_eq!(
                read_full_optional(&cap, Path::new(path)).unwrap().as_ref(),
                Some(bytes),
                "{path} must move byte for byte"
            );
        }
        assert_eq!(fs::read(root.join(ANSWERS_PATH)).unwrap(), answers);
        let settings = fs::read_to_string(root.join(sync::PROJECT_TOML)).unwrap();
        let stored = settings_contents(&settings).unwrap();
        assert!(stored.contains_key(".hive/config/approved-skills.yml"));
        assert!(
            !stored.contains_key(BASE_PATH),
            "the base ledger lives in the lock"
        );
        assert!(settings.contains("[sections.skills]\npath = \".hive/config/approved-skills.yml\"\nprotection = \"user-consent-protected\"\ncontent = "));
        assert!(fs::read_to_string(root.join(sync::PROJECT_LOCK))
            .unwrap()
            .contains(&format!("[[stored]]\npath = \"{BASE_PATH}\"")));
        commit_all(&root);
        assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
        assert!(sync::check(&root).is_ok());
        assert_eq!(
            prepare_with_plugin(&cap, &empty).unwrap().changed_paths,
            Vec::<String>::new()
        );
        assert_eq!(
            format!("{:?}", upgrade_apply(&root, None)),
            format!("{:?}", ExitCode::SUCCESS)
        );
        let after_noop = snapshot(&root);
        assert!(!after_noop.contains_key(Path::new(BASE_PATH)));

        // A consent-protected section edited in project.toml is still protected: the update
        // that would change it waits for approval and writes nothing.
        let approvals = ".hive/config/approved-skills.yml";
        let original = String::from_utf8(
            originals
                .iter()
                .find(|(path, _)| *path == approvals)
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        let edited = settings.replace(
            &format!("\'\'\'\n{original}\'\'\'"),
            &format!("\'\'\'\n{original}# reviewed by the team\n\'\'\'"),
        );
        assert_ne!(edited, settings);
        fs::write(root.join(sync::PROJECT_TOML), &edited).unwrap();
        let plan = prepare_with_plugin(&cap, &empty).unwrap();
        assert_eq!(plan.review_needs().protected, vec![approvals.to_owned()]);
        let before = snapshot(&root);
        assert_eq!(
            format!("{:?}", upgrade_apply(&root, None)),
            format!("{:?}", ExitCode::from(3))
        );
        assert_eq!(snapshot(&root), before, "no write without approval");
        commit_all(&root);
        let review = sync::sync(&root).unwrap();
        assert_eq!(review.code, "hive.project-sync-current");
        let digest = skill_merge::approval_digest(&root, &plan).unwrap();
        assert_eq!(
            format!("{:?}", upgrade_apply(&root, Some(digest))),
            format!("{:?}", ExitCode::SUCCESS)
        );
        assert!(
            !root.join(approvals).exists(),
            "the approved change moves back"
        );
        assert_eq!(
            read_full_optional(&cap, Path::new(approvals)).unwrap(),
            Some(original.into_bytes())
        );
    }

    /// OV170-036: a move that fails restores every byte; two different copies of a setting
    /// move nothing, because choosing one would change an answer or approval.
    #[test]
    fn failed_settings_moves_restore_and_differing_copies_move_nothing() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        let before = snapshot(&root);
        store::FAIL_BEFORE_DELETE.with(|fail| fail.set(true));
        let failed = sync::sync(&root);
        store::FAIL_BEFORE_DELETE.with(|fail| fail.set(false));
        assert!(failed.is_err());
        assert_eq!(snapshot(&root), before, "a failed move restores every file");

        sync::sync(&root).unwrap();
        commit_all(&root);
        let approvals = ".hive/config/approved-skills.yml";
        fs::write(
            root.join(approvals),
            b"schema_version: 1\nskills: [tampered]\n",
        )
        .unwrap();
        commit_all(&root);
        let before = snapshot(&root);
        let error = sync::sync(&root).unwrap_err().to_string();
        assert!(error.contains("your answers or approvals"), "{error}");
        assert!(store::unfold(&cap).is_err());
        assert_eq!(snapshot(&root), before, "differing copies move nothing");
    }

    /// OV170-425: a setting left in its old file next to its new place, with different text, is
    /// refused by `--check` exactly as by the sync itself.
    #[test]
    fn check_refuses_two_copies_of_a_setting_as_sync_does() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        commit_all(&root);
        fs::write(
            root.join(".hive/config/role-seeds.yml"),
            b"schema_version: 1\n# an old copy\n",
        )
        .unwrap();
        commit_all(&root);
        let refused = sync::sync(&root).unwrap_err();
        assert!(matches!(refused, UpdateError::Conflict(_)), "{refused}");
        let checked = sync::check(&root).unwrap_err();
        assert!(matches!(checked, UpdateError::Conflict(_)), "{checked}");
        assert_eq!(checked.to_string(), refused.to_string());
    }

    /// OV170-425: a deleted project.toml in a long folder name keeps the named command whole in
    /// the session start line.
    #[test]
    fn a_long_session_start_line_never_cuts_a_command() {
        let temporary = tempdir().unwrap();
        let root = temporary
            .path()
            .canonicalize()
            .unwrap()
            .join("긴 작업 폴더 이름 with spaces ".repeat(3).trim_end());
        fs::create_dir_all(&root).unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        fs::remove_file(root.join(sync::PROJECT_TOML)).unwrap();
        commit_all(&root);
        let mut failed = failure(&sync::sync(&root).unwrap_err());
        name_target(&root, &mut failed);
        // The advice names the folder without the Windows `\\?\` form of a resolved path.
        let shown = plain_root(&root);
        let command = format!("`hive project sync --target \"{}\"`", shown.display());
        assert!(failed.message.contains(&command), "{}", failed.message);
        let line = sync::hook_notice(&failed).2.unwrap();
        assert_eq!(line.matches('`').count() % 2, 0, "{line}");
        assert!(line.contains(&command), "{line}");
    }

    /// OV170-425: the refusals of a real project name one next step and say it once.
    #[test]
    fn a_refused_project_names_its_next_step() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        commit_all(&root);
        let refused = || {
            let mut failed = failure(&sync::sync(&root).unwrap_err());
            name_target(&root, &mut failed);
            settle_next(&root, &mut failed);
            (failed.message, failed.next_action.unwrap_or_default())
        };
        let settings = fs::read_to_string(root.join(sync::PROJECT_TOML)).unwrap();
        for (broken, step) in [
            (None, "restore .hive/project.toml from Git"),
            (
                Some(format!("{settings}<<<<<<< a\n=======\n>>>>>>> b\n")),
                "resolve the Git conflict markers",
            ),
        ] {
            match broken {
                Some(text) => fs::write(root.join(sync::PROJECT_TOML), text).unwrap(),
                None => fs::remove_file(root.join(sync::PROJECT_TOML)).unwrap(),
            }
            commit_all(&root);
            let (message, next) = refused();
            assert!(next.starts_with(step), "{next}");
            assert!(next.contains("hive project sync --target"), "{next}");
            assert!(!message.contains("hive project sync"), "{message}");
        }
        fs::write(root.join(sync::PROJECT_TOML), settings).unwrap();
        fs::write(
            root.join(".hive/config/role-seeds.yml"),
            b"schema_version: 1\n# an old copy\n",
        )
        .unwrap();
        commit_all(&root);
        let (message, next) = refused();
        assert!(
            next.starts_with("move the old file out of .hive/"),
            "{next}"
        );
        assert!(!message.contains("then run"), "{message}");
        // Following the step settles it.
        fs::rename(
            root.join(".hive/config/role-seeds.yml"),
            root.join("role-seeds.copy.yml"),
        )
        .unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
    }

    /// OV170-425: without Git, `upgrade --apply` names only files it really changed.
    #[test]
    fn upgrade_apply_without_git_names_only_changed_files() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        record_settings(&cap).unwrap();
        mark_base_from_package(&root, &format!("{}-test.1", env!("CARGO_PKG_VERSION")));
        record_settings(&cap).unwrap();
        let before = snapshot(&root);
        let plan = prepare_with_plugin(&cap, &empty).unwrap();
        let applied = apply_and_record(&cap, &root, &plan, None).unwrap();
        let after = snapshot(&root);
        assert_ne!(applied.changed_paths, Vec::<String>::new());
        for path in &applied.changed_paths {
            assert_ne!(
                before.get(Path::new(path)),
                after.get(Path::new(path)),
                "{path} did not change: {:?}",
                applied.changed_paths
            );
        }
    }

    /// OV170-036: a conflicted lock that stores the base keeps the newer side; equal versions
    /// with different records need a person.
    #[test]
    fn conflicted_lock_keeps_the_newer_side() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        fs::create_dir_all(root.join(".hive")).unwrap();
        let cap = target_dir(&root);
        let side = |version: &str, state: &str| {
            sync::render_lock(
                version,
                "sha256:base",
                sync::Range::parse("0.17").unwrap(),
                &[],
                &hive_core::project_store::Contents::from([(
                    ".hive/config/update-state.json",
                    state.to_owned(),
                )]),
            )
        };
        let conflicted = |ours: &str, theirs: &str| {
            format!("<<<<<<< ours\n{ours}=======\n{theirs}>>>>>>> theirs\n")
        };
        let lock = root.join(sync::PROJECT_LOCK);
        fs::write(
            &lock,
            conflicted(&side("0.17.1", "a\n"), &side("0.17.2", "b\n")),
        )
        .unwrap();
        assert!(store::resolve_conflicted_lock(&cap).unwrap());
        assert_eq!(fs::read_to_string(&lock).unwrap(), side("0.17.2", "b\n"));
        fs::write(
            &lock,
            conflicted(&side("0.17.2", "a\n"), &side("0.17.2", "b\n")),
        )
        .unwrap();
        assert!(store::resolve_conflicted_lock(&cap).is_err());
        fs::write(
            &lock,
            conflicted(&side("0.17.2", "a\n"), &side("0.17.2", "a\n")),
        )
        .unwrap();
        assert!(store::resolve_conflicted_lock(&cap).unwrap());
        assert!(!root.join(".hive/backups/project-store").exists());
    }

    /// Rewrite the project base as if an earlier test package of this product wrote it.
    fn mark_base_from_package(root: &Path, package: &str) {
        // The base may live in project.lock (OV170-036): give it back its old file first.
        store::unfold(&target_dir(root)).unwrap();
        let path = root.join(BASE_PATH);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("ledger_digest");
        object.insert("package_version".to_owned(), json!(package));
        let digest = sha256_digest(&serde_json_canonicalizer::to_vec(&value).unwrap());
        value["ledger_digest"] = json!(digest);
        let mut bytes = serde_json_canonicalizer::to_vec(&value).unwrap();
        bytes.push(b'\n');
        fs::write(path, bytes).unwrap();
    }

    /// OV170-099: a project already in the new structure whose base came from a development
    /// build of this product (no `package_version`) ranks Prior and resyncs once. Only the base
    /// record and the managed set change; user files and the entry-file bytes outside the
    /// managed block stay byte-equal. The second run is Same: no change, no backup folder.
    #[test]
    fn a_development_base_in_the_new_structure_resyncs_once_and_then_stays() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("project");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let cap = target_dir(&project);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&project);
        sync::sync(&project).unwrap();
        // The base a development build wrote, folded back into project.toml/project.lock.
        store::unfold(&cap).unwrap();
        let path = project.join(BASE_PATH);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("ledger_digest");
        object.remove("package_version");
        let digest = sha256_digest(&serde_json_canonicalizer::to_vec(&value).unwrap());
        value["ledger_digest"] = json!(digest);
        let mut bytes = serde_json_canonicalizer::to_vec(&value).unwrap();
        bytes.push(b'\n');
        fs::write(&path, bytes).unwrap();
        let (major, minor, _) = sync::version(env!("CARGO_PKG_VERSION")).unwrap();
        let range = sync::Range::parse(&format!("{major}.{minor}")).unwrap();
        store::record(&cap, range).unwrap();
        assert!(project.join(sync::PROJECT_TOML).is_file());
        assert!(project.join(sync::PROJECT_LOCK).is_file());
        assert!(!path.exists());
        assert_eq!(
            read_base_ledger(&cap, None)
                .unwrap()
                .unwrap()
                .package_version,
            None
        );
        // User bytes: a user file, and a preface outside the managed block of AGENTS.md.
        let agents = project.join("AGENTS.md");
        let preface = b"User preface kept by every sync.\n\n";
        let mut entry = preface.to_vec();
        entry.extend(fs::read(&agents).unwrap());
        fs::write(&agents, &entry).unwrap();
        fs::write(project.join("notes.md"), b"user notes\r\n").unwrap();
        commit_all(&project);
        let before = snapshot(&project);

        let first = sync::sync(&project).unwrap();
        assert_eq!(first.code, "hive.project-synced", "{:?}", first.message);
        let after = snapshot(&project);
        let managed: BTreeSet<String> = read_base_ledger(&cap, None)
            .unwrap()
            .unwrap()
            .files
            .iter()
            .map(|file| file.path.clone())
            .collect();
        for (file, bytes) in &after {
            if before.get(file) == Some(bytes) {
                continue;
            }
            let name = file.to_string_lossy().replace('\\', "/");
            // The one recovery copy this resync keeps of what it replaced.
            if name.starts_with(".hive/backups/project-upgrade/") {
                continue;
            }
            assert!(
                name == sync::PROJECT_LOCK || name == sync::PROJECT_TOML || managed.contains(&name),
                "{name} changed outside the base record and the managed set"
            );
        }
        assert!(before.keys().all(|file| after.contains_key(file)));
        assert_eq!(
            fs::read(project.join("notes.md")).unwrap(),
            b"user notes\r\n"
        );
        assert!(fs::read(&agents).unwrap().starts_with(preface));
        assert_eq!(
            read_base_ledger(&cap, None)
                .unwrap()
                .unwrap()
                .package_version
                .as_deref(),
            Some(env!("HIVE_PACKAGE_VERSION"))
        );
        assert!(!needs_first_run(&project));
        commit_all(&project);

        let settled = snapshot(&project);
        let second = sync::sync(&project).unwrap();
        assert_eq!(
            second.code, "hive.project-sync-current",
            "{:?}",
            second.message
        );
        assert_eq!(second.changed_paths, Vec::<String>::new());
        let home = root.join("home");
        let backups = home.join("hive-backups");
        assert!(matches!(
            first_run_project(&project, &home, &backups),
            FirstRunProject::Current
        ));
        // Byte-equal tree, so no new recovery copy under .hive/backups either.
        assert_eq!(snapshot(&project), settled, "a second run changes nothing");
        assert!(!backups.exists(), "a current project makes no backup");
    }

    /// OV170-100: a development base (no package) whose inventory differs from this binary (it
    /// lists one directive fewer), in the old structure, with a local edit. A conversion that
    /// fails after it wrote every file (the point where the ledger used to be rewritten) leaves
    /// the project byte-equal; the next conversion succeeds and keeps the edit.
    #[test]
    fn a_failed_conversion_of_a_development_base_leaves_the_project_byte_equal() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("old-dev");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let cap = target_dir(&project);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&project);
        sync::sync(&project).unwrap();
        store::unfold(&cap).unwrap();
        // The development build listed one file this binary no longer renders (an older
        // inventory), and wrote no package.
        let path = project.join(BASE_PATH);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("ledger_digest");
        object.remove("package_version");
        // The development build did not list one directive this binary renders.
        let files = object["files"].as_array_mut().unwrap();
        let dropped = files
            .iter()
            .filter_map(|file| file["path"].as_str())
            .rfind(|path| path.starts_with(".agents/directives/"))
            .unwrap()
            .to_owned();
        files.retain(|file| file["path"].as_str() != Some(dropped.as_str()));
        let digest = sha256_digest(&serde_json_canonicalizer::to_vec(&value).unwrap());
        value["ledger_digest"] = json!(digest);
        let mut bytes = serde_json_canonicalizer::to_vec(&value).unwrap();
        bytes.push(b'\n');
        fs::write(&path, bytes).unwrap();
        fs::remove_file(project.join(sync::PROJECT_TOML)).unwrap();
        fs::remove_file(project.join(sync::PROJECT_LOCK)).unwrap();
        let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
        let edited = ledger
            .files
            .iter()
            .find(|file| file.kind == "directive")
            .unwrap()
            .path
            .clone();
        let mut edited_bytes = fs::read(project.join(&edited)).unwrap();
        edited_bytes.extend_from_slice(b"\nUser line.\n");
        fs::write(project.join(&edited), &edited_bytes).unwrap();
        commit_all(&project);
        let before = snapshot(&project);
        let home = root.join("home");
        let backups = home.join("hive-backups");

        sync::FAIL_AFTER_CONVERSION.with(|fail| fail.set(true));
        let failed = first_run_project(&project, &home, &backups);
        sync::FAIL_AFTER_CONVERSION.with(|fail| fail.set(false));
        assert!(
            matches!(&failed, FirstRunProject::Failed { reason } if reason.contains("injected")),
            "{failed:?}"
        );
        assert_eq!(
            snapshot(&project),
            before,
            "a failed conversion writes nothing"
        );
        assert!(backups.exists(), "the backup comes first and stays");

        let converted = first_run_project(&project, &home, &backups);
        assert!(
            matches!(converted, FirstRunProject::Migrated),
            "{converted:?}"
        );
        assert!(!needs_first_run(&project));
        assert_eq!(fs::read(project.join(&edited)).unwrap(), edited_bytes);
        assert!(
            project.join(&dropped).is_file(),
            "a file the base did not list stays"
        );
        assert_eq!(
            read_base_ledger(&cap, None)
                .unwrap()
                .unwrap()
                .package_version
                .as_deref(),
            Some(env!("HIVE_PACKAGE_VERSION"))
        );
    }

    /// OV170-099: the old settings files move into `project.toml`/`project.lock` sections as
    /// they were. Answers and approvals keep every byte (a user edit included); Hive's own
    /// records are rewritten for this release and still parse.
    #[test]
    fn the_first_run_moves_old_settings_files_into_sections_as_they_were() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("old-settings");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let cap = target_dir(&project);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&project);
        sync::sync(&project).unwrap();
        store::unfold(&cap).unwrap();
        fs::remove_file(project.join(sync::PROJECT_TOML)).unwrap();
        fs::remove_file(project.join(sync::PROJECT_LOCK)).unwrap();
        // Synthetic user edits to the answer files, in the shape an older project has.
        for path in [
            ".hive/config/role-seeds.yml",
            ".hive/config/knowledge-scope.yml",
        ] {
            let file = project.join(path);
            let mut bytes = fs::read(&file).unwrap();
            bytes.extend_from_slice(
                b"# kept by the user
",
            );
            fs::write(&file, bytes).unwrap();
        }
        commit_all(&project);
        let old: BTreeMap<&str, Vec<u8>> = hive_core::project_store::STORED
            .iter()
            .filter_map(|entry| Some((entry.path, fs::read(project.join(entry.path)).ok()?)))
            .collect();
        assert!(old.len() >= 5, "{:?}", old.keys().collect::<Vec<_>>());
        let home = root.join("home");
        let converted = first_run_project(&project, &home, &home.join("hive-backups"));
        assert!(
            matches!(converted, FirstRunProject::Migrated),
            "{converted:?}"
        );
        assert!(!needs_first_run(&project));
        let moved = hive_core::project_store::read_project_settings(&project);
        for (path, bytes) in &old {
            assert!(!project.join(path).exists(), "{path} left in the old place");
            let entry = hive_core::project_store::stored(Path::new(path)).unwrap();
            let section = moved
                .get(*path)
                .unwrap_or_else(|| panic!("{path} not moved"));
            if entry.protection.starts_with("user-") {
                assert_eq!(section.as_bytes(), bytes.as_slice(), "{path}");
            } else if Path::new(path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            {
                serde_json::from_str::<Value>(section).unwrap();
            } else {
                serde_yaml::from_str::<serde_yaml::Value>(section).unwrap();
            }
        }
    }

    /// OV170-099: the real-PC state after 0.17.0-test.15/16. A project in the old structure
    /// (no `project.toml`/`project.lock`) whose base came from a 0.17.0 development build (no
    /// `package_version`), under a done marker that recorded no project. The next `hive update`
    /// checks every registered project, converts this one and lists it in the done marker.
    #[test]
    fn a_done_marker_over_a_development_base_heals_on_the_next_update() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("orireki");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let cap = target_dir(&project);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&project);
        sync::sync(&project).unwrap();
        // Back to the old structure, with the base a development build wrote.
        store::unfold(&cap).unwrap();
        let path = project.join(BASE_PATH);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("ledger_digest");
        object.remove("package_version");
        let digest = sha256_digest(&serde_json_canonicalizer::to_vec(&value).unwrap());
        value["ledger_digest"] = json!(digest);
        let mut bytes = serde_json_canonicalizer::to_vec(&value).unwrap();
        bytes.push(b'\n');
        fs::write(&path, bytes).unwrap();
        fs::remove_file(project.join(sync::PROJECT_TOML)).unwrap();
        fs::remove_file(project.join(sync::PROJECT_LOCK)).unwrap();
        commit_all(&project);
        assert!(needs_first_run(&project));

        let home = root.join("home");
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::write(
            home.join(".hive/config/projects.yml"),
            format!(
                "schema_version: 1\nprojects:\n  - id: orireki\n    root: {}\n",
                serde_json::to_string(&project).unwrap()
            ),
        )
        .unwrap();
        let done = home.join(format!(
            ".hive/migrations/{}.done",
            env!("CARGO_PKG_VERSION")
        ));
        fs::create_dir_all(done.parent().unwrap()).unwrap();
        fs::write(&done, "{\"schema_version\":1,\"projects_migrated\":0}\n").unwrap();

        crate::upgrade::first_run::after_command(
            &[
                "update".to_owned(),
                "--user-root".to_owned(),
                home.display().to_string(),
            ],
            true,
        );
        assert!(project.join(sync::PROJECT_TOML).is_file());
        assert!(project.join(sync::PROJECT_LOCK).is_file());
        assert!(
            !needs_first_run(&project),
            "only the current structure is left"
        );
        let marker: Value = serde_json::from_slice(&fs::read(&done).unwrap()).unwrap();
        assert_eq!(marker["projects"], json!([project]));
        assert_eq!(marker["projects_migrated"], 1);
        let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
        assert_eq!(
            ledger.package_version.as_deref(),
            Some(env!("HIVE_PACKAGE_VERSION"))
        );
    }

    /// OV170-040: a project set up by an earlier test package of this product is updated by the
    /// same automatic sync, and `--check` reports the package mismatch until then.
    #[test]
    fn earlier_test_package_projects_sync_and_check_reports_the_mismatch() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        assert_eq!(
            sync::sync(&root).unwrap().code,
            "hive.project-sync-recorded"
        );
        commit_all(&root);
        assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
        assert!(sync::check(&root).is_ok());

        mark_base_from_package(&root, &format!("{}-test.1", env!("CARGO_PKG_VERSION")));
        commit_all(&root);
        let mismatch = sync::check(&root).unwrap_err().to_string();
        assert!(mismatch.contains("-test.1"), "{mismatch}");
        let synced = sync::sync(&root).unwrap();
        assert_eq!(synced.code, "hive.project-synced", "{:?}", synced.message);
        assert!(synced.changed_paths.contains(&BASE_PATH.to_owned()));
        let data = synced.data.unwrap();
        assert_eq!(data["to_version"], env!("HIVE_PACKAGE_VERSION"));
        commit_all(&root);
        assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
        assert!(sync::check(&root).is_ok());

        // OV170-346: a local edit is no merge input against an unauthenticated test-package
        // base, so its bytes stay whole and are recorded.
        mark_base_from_package(&root, &format!("{}-test.1", env!("CARGO_PKG_VERSION")));
        let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
        let skill = root.join(
            &ledger
                .files
                .iter()
                .find(|file| file.kind == "skill")
                .unwrap()
                .path,
        );
        let mut text = fs::read(&skill).unwrap();
        text.extend_from_slice(b"\nlocal team rule\n");
        fs::write(&skill, &text).unwrap();
        // A finished package leaves its record inside project.lock.
        record_project_settings(&root).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        assert_eq!(fs::read(&skill).unwrap(), text);
    }

    /// OV170-238: numbered tests share the product version, so a project made by an earlier
    /// 0.17.0 test build still selects and records the retired Skills without a version step.
    /// UM-5 and UM-7 (OV170-255): the same sync moves the old usage names and Skill.
    #[test]
    fn earlier_test_package_projects_drop_the_retired_skills_and_keep_foreign_ones() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        project_fixture_with_skills(
            &root,
            ["athena", "orchestrator", "usage-monitor"]
                .map(str::to_owned)
                .to_vec(),
        );
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        mark_base_from_package(&root, &format!("{}-test.1", env!("CARGO_PKG_VERSION")));

        let base = root.join(BASE_PATH);
        let mut ledger: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
        for name in ["multi-goal", "run", "team-execution", "usage-guard"] {
            let path = format!(".agents/skills/{name}/SKILL.md");
            let content = format!("---\nname: {name}\ndescription: former\n---\n");
            fs::create_dir_all(root.join(&path).parent().unwrap()).unwrap();
            fs::write(root.join(&path), &content).unwrap();
            ledger["files"].as_array_mut().unwrap().push(json!({
                "path": path,
                "kind": "skill",
                "content_digest": sha256_digest(content.as_bytes()),
                "content": content,
            }));
        }
        let providers = root.join(hive_render::skill_delivery::PROVIDERS_PATH);
        let mut record: hive_render::skill_delivery::SkillProviders =
            serde_json::from_slice(&fs::read(&providers).unwrap()).unwrap();
        let reason = record.local_skills["athena"].clone();
        for name in ["multi-goal", "run", "team-execution", "usage-guard"] {
            record.local_skills.insert(name.to_owned(), reason.clone());
        }
        let mut bytes = serde_json::to_vec(&record).unwrap();
        bytes.push(b'\n');
        fs::write(&providers, bytes).unwrap();
        ledger["files"]
            .as_array_mut()
            .unwrap()
            .sort_by(|left, right| left["path"].as_str().cmp(&right["path"].as_str()));
        fs::write(&base, serde_json::to_vec(&ledger).unwrap()).unwrap();
        mark_base_from_package(&root, &format!("{}-test.1", env!("CARGO_PKG_VERSION")));
        let foreign = root.join(".agents/skills/team-notes/SKILL.md");
        fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        fs::write(&foreign, "---\nname: team-notes\ndescription: ours\n---\n").unwrap();

        let harness = root.join(".hive/config/harness.toml");
        let settings = fs::read_to_string(&harness).unwrap();
        let line = settings
            .lines()
            .find(|line| line.starts_with("selected_project_skills = "))
            .unwrap()
            .to_owned();
        let old = "selected_project_skills = [\"athena\", \"autonomous-workflow\", \"multi-goal\", \"orchestrator\", \"run\", \"team-execution\", \"usage-guard\"]";
        let old_names = settings
            .replace(&line, old)
            .replace("usage_monitor_enabled", "usage_guard_enabled")
            .replace("discord_notice_enabled", "discord_guard_enabled");
        assert_ne!(old_names, settings.replace(&line, old));
        fs::write(&harness, old_names).unwrap();
        commit_all(&root);

        let synced = sync::sync(&root).unwrap();
        assert_eq!(synced.code, "hive.project-synced", "{:?}", synced.message);
        for name in ["multi-goal", "run", "team-execution", "usage-guard"] {
            assert!(
                !root
                    .join(format!(".agents/skills/{name}/SKILL.md"))
                    .exists(),
                "{name}"
            );
        }
        assert!(foreign.is_file());
        unfold_project_settings(&root).unwrap();
        let stored = fs::read_to_string(&harness).unwrap();
        assert!(stored.contains(&line), "{stored}");
        // OV170-255: the renamed settings keep their values.
        assert_eq!(stored, settings);
    }

    /// OV170-259: a quick-setup project made by an earlier test build has no Skill added since.
    /// Sync brings the new Skill without a version step or a question.
    #[test]
    fn earlier_test_package_projects_gain_the_skills_added_since() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        project_fixture_with_skills(&root, hive_projection::project_default_skills().unwrap());
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        let test_build = format!("{}-test.1", env!("CARGO_PKG_VERSION"));
        mark_base_from_package(&root, &test_build);

        let folder = root.join(".agents/skills/wrap-up");
        fs::remove_dir_all(&folder).unwrap();
        let base = root.join(BASE_PATH);
        let mut ledger: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
        ledger["files"].as_array_mut().unwrap().retain(|file| {
            !file["path"]
                .as_str()
                .unwrap()
                .starts_with(".agents/skills/wrap-up/")
        });
        fs::write(&base, serde_json::to_vec(&ledger).unwrap()).unwrap();
        mark_base_from_package(&root, &test_build);
        let providers = root.join(hive_render::skill_delivery::PROVIDERS_PATH);
        let mut record: hive_render::skill_delivery::SkillProviders =
            serde_json::from_slice(&fs::read(&providers).unwrap()).unwrap();
        record.local_skills.remove("wrap-up");
        let mut bytes = serde_json::to_vec(&record).unwrap();
        bytes.push(b'\n');
        fs::write(&providers, bytes).unwrap();
        let harness = root.join(".hive/config/harness.toml");
        let settings = fs::read_to_string(&harness).unwrap();
        assert!(settings.contains(", \"wrap-up\""));
        fs::write(&harness, settings.replace(", \"wrap-up\"", "")).unwrap();
        commit_all(&root);

        let synced = sync::sync(&root).unwrap();
        assert_eq!(synced.code, "hive.project-synced", "{:?}", synced.message);
        assert!(folder.join("SKILL.md").is_file());
        unfold_project_settings(&root).unwrap();
        assert_eq!(fs::read_to_string(&harness).unwrap(), settings);
    }

    /// OV170-072: sync renames the project roster's old `[gods]` table inside the range only,
    /// keeps every other byte, reports it in `data.renamed_settings`, and an older package never
    /// touches it.
    #[test]
    fn sync_renames_the_old_gods_table_in_the_project_roster() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        let product = env!("CARGO_PKG_VERSION");
        mark_base_from_package(&root, product);
        commit_all(&root);
        sync::sync_as(&root, product).unwrap();
        let roster = root.join(".hive/roster.toml");
        let old = "# chosen by the team\n[gods]\nathena = \"hive-independent-judge\"\n";
        fs::write(&roster, old).unwrap();
        commit_all(&root);

        // A later package wrote the project: an older one refuses and leaves the roster alone.
        let refused = sync::sync_as(&root, &format!("{product}-dev")).unwrap();
        assert_eq!(refused.code, "hive.project-sync-older-hive");
        assert_eq!(fs::read_to_string(&roster).unwrap(), old);

        let synced = sync::sync_as(&root, product).unwrap();
        assert!(
            synced
                .changed_paths
                .contains(&".hive/roster.toml".to_owned()),
            "{synced:?}"
        );
        assert!(synced.message.contains("section 4.9"), "{}", synced.message);
        let data = synced.data.clone().unwrap();
        assert_eq!(data["renamed_settings"][0]["status"], "renamed");
        assert_eq!(data["renamed_settings"][0]["path"], ".hive/roster.toml");
        assert_eq!(data["migration_guide"]["section"], "4.9");
        assert_eq!(
            fs::read_to_string(&roster).unwrap(),
            "# chosen by the team\n[sub_functions]\nathena = \"hive-independent-judge\"\n"
        );
        assert!(!root.join(".hive/backups/project-store").exists());
        let notice = ProjectResult {
            code: "hive.project-sync-recorded",
            ..synced
        };
        let (repeat, _, line) = sync::hook_notice(&notice);
        assert_eq!(repeat, sync::Repeat::Once);
        assert!(line.unwrap().contains("4.9"));
        let roster_value = hive_core::roster::Roster::load(&root, &root).unwrap();
        assert_eq!(
            roster_value.sub_functions["athena"],
            "hive-independent-judge"
        );

        // Nothing left to rename; a form Hive cannot prove is reported and left as it was.
        commit_all(&root);
        let again = sync::sync_as(&root, product).unwrap();
        assert_eq!(again.data.unwrap()["renamed_settings"], json!([]));
        let unsafe_form = "[gods]\nathena = 'hive-independent-judge'\n[workspace]\ngods = 'x'\n";
        fs::write(&roster, unsafe_form).unwrap();
        commit_all(&root);
        let kept = sync::sync_as(&root, product).unwrap();
        let data = kept.data.unwrap();
        assert_eq!(data["renamed_settings"][0]["status"], "refused");
        assert!(
            kept.message.contains("still uses [gods]"),
            "{}",
            kept.message
        );
        assert_eq!(fs::read_to_string(&roster).unwrap(), unsafe_form);
    }

    /// OV170-045: packages of one product are ordered, so a project written by a later package
    /// (stable, or a later test package) is never rewritten by an earlier test package or by a
    /// `-dev` build, and nothing is written.
    #[test]
    fn newer_package_projects_are_never_rewritten_by_older_packages() {
        let product = env!("CARGO_PKG_VERSION");
        let package = |suffix: &str| format!("{product}{suffix}");
        let order = ["-dev", "-test", "-test.4", "-test.5", "-test.10", ""];
        for pair in order.windows(2) {
            assert!(
                package_rank(product, &package(pair[0])) < package_rank(product, &package(pair[1])),
                "{pair:?}"
            );
        }
        assert_eq!(package_rank(product, &package("-test.05")), None);
        assert_eq!(package_rank(product, "0.0.1"), None);

        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        for (recorded, running) in [
            ("", "-test.4"),
            ("", "-dev"),
            ("-test.5", "-test.4"),
            ("-test.5", "-dev"),
            ("-test", "-dev"),
        ] {
            mark_base_from_package(&root, &package(recorded));
            commit_all(&root);
            let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
            assert_eq!(
                package_relation(&ledger, &package(running)),
                PackageRelation::Newer
            );
            assert_eq!(
                package_relation(&ledger, &package(recorded)),
                PackageRelation::Same
            );
            let before = snapshot(&root);
            let refused = sync::sync_as(&root, &package(running)).unwrap();
            assert_eq!(
                refused.code, "hive.project-sync-older-hive",
                "{recorded} under {running}"
            );
            assert_eq!(refused.changed_paths, Vec::<String>::new());
            assert_eq!(refused.data.unwrap()["from_version"], package(recorded));
            assert_eq!(
                snapshot(&root),
                before,
                "{recorded} under {running}: no writes"
            );
        }
        // The maintainer-approved relaxation stays: an earlier package syncs forward.
        let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
        assert_eq!(
            package_relation(&ledger, &package("-test.6")),
            PackageRelation::Prior
        );
    }

    /// OV170-041: `--check` compares the real files, so a commit that changes only a Skill file
    /// fails, and a recorded local override passes.
    #[test]
    fn check_reads_the_managed_files() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        commit_all(&root);
        let checked = sync::check(&root).unwrap();
        let files = checked.data.unwrap()["files"].as_array().unwrap().clone();
        assert_ne!(files.len(), 0);
        assert!(files.iter().all(|file| file["state"] == "base"));
        let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
        let skill = ledger
            .files
            .iter()
            .find(|file| file.kind == "skill")
            .unwrap()
            .path
            .clone();
        let path = root.join(&skill);
        let original = fs::read(&path).unwrap();
        let mut edited = original.clone();
        edited.extend_from_slice(b"\nA teammate's copy.\n");
        fs::write(&path, &edited).unwrap();
        commit_all(&root);
        let error = sync::check(&root).unwrap_err().to_string();
        assert!(error.contains(&skill), "{error}");
        fs::remove_file(&path).unwrap();
        let checked = sync::check(&root).unwrap().data.unwrap();
        assert_eq!(checked["deleted_files"], json!([skill]));
        fs::write(&path, &original).unwrap();
        assert!(sync::check(&root).is_ok());
    }

    /// OV170-045: the remedy `--check` names works. `hive project sync` records a committed local
    /// Skill edit as a local override through the update gate, and `--check` then passes.
    #[test]
    fn sync_records_the_unrecorded_edit_check_reports() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&root);
        sync::sync(&root).unwrap();
        commit_all(&root);
        let ledger = read_base_ledger(&cap, None).unwrap().unwrap();
        let skill = ledger
            .files
            .iter()
            .find(|file| file.kind == "skill")
            .unwrap()
            .path
            .clone();
        let path = root.join(&skill);
        let mut edited = fs::read(&path).unwrap();
        edited.extend_from_slice(b"\nOur team's own rule.\n");
        fs::write(&path, &edited).unwrap();
        commit_all(&root);
        let error = sync::check(&root).unwrap_err().to_string();
        assert!(error.contains("run `hive project sync --target"), "{error}");

        let recorded = sync::sync(&root).unwrap();
        assert_ne!(recorded.code, "hive.project-sync-current");
        assert!(
            recorded
                .changed_paths
                .contains(&sync::PROJECT_LOCK.to_owned()),
            "{:?}",
            recorded.changed_paths
        );
        assert!(recorded.message.contains(&skill), "{}", recorded.message);
        assert_eq!(fs::read(&path).unwrap(), edited, "the local edit stays");
        commit_all(&root);
        let checked = sync::check(&root).unwrap();
        let files = checked.data.unwrap()["files"].as_array().unwrap().clone();
        assert!(files
            .iter()
            .any(|file| file["path"] == skill.as_str() && file["state"] == "user-modified"));
        assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
    }

    /// OV170-037: Hive's own answer migrations pass; a changed existing answer needs approval.
    #[test]
    fn answer_file_migrations_pass_and_changed_answers_need_approval() {
        let path = ".hive/setup-answers.yml";
        let before = b"schema_version: 1\nproject_kind: general\nprimary_host: codex\n";
        let added = b"schema_version: 1\nproject_kind: general\nprimary_host: codex\nuser_store_binding: none\n";
        assert!(one_file_plan(path, Some(before), Some(added)).auto_applicable());
        let reformatted = b"schema_version: 1\nprimary_host: 'codex'\nproject_kind: general\n";
        assert!(one_file_plan(path, Some(before), Some(reformatted)).auto_applicable());
        let changed = b"schema_version: 1\nproject_kind: general\nprimary_host: claude\n";
        assert_eq!(
            one_file_plan(path, Some(before), Some(changed))
                .review_needs()
                .protected,
            vec![path.to_owned()]
        );
        let kind = b"schema_version: 1\nproject_kind: coding\nprimary_host: codex\n";
        let mut migrated = one_file_plan(path, Some(before), Some(kind));
        assert!(!migrated.auto_applicable());
        migrated.normalized_fields = vec!["project_kind:general->coding".to_owned()];
        assert!(migrated.auto_applicable());
        // Approval files are protected for any change.
        let approvals = ".hive/config/approved-skills.yml";
        assert!(
            !one_file_plan(approvals, Some(b"skills: []\n"), Some(b"skills: []\n# x\n"))
                .auto_applicable()
        );
    }

    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        // Project files only: Git's own folder changes under concurrent housekeeping.
        fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap().filter_map(Result::ok) {
                let path = entry.path();
                if entry.file_name() == ".git" {
                    continue;
                }
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    walk(base, &path, out);
                } else if kind.is_file() {
                    out.insert(
                        path.strip_prefix(base).unwrap().to_path_buf(),
                        fs::read(&path).unwrap(),
                    );
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn full_layout_project_keeps_shared_copies_on_machines_with_and_without_the_plugin() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let plugin = plugin_project_fixture(&root);
        let cap = target_dir(&root);
        let plan = prepare_with_plugin(&cap, &plugin).unwrap();
        apply(&cap, &plan).unwrap();
        // A machine with the plugin must not remove the copies a teammate without it needs.
        assert!(root.join(".agents/skills/prompt-refine/SKILL.md").is_file());
        assert!(root.join(".agents/skills/project-setup/SKILL.md").is_file());
        for machine in [
            plugin.clone(),
            hive_render::skill_delivery::VerifiedPlugins::default(),
        ] {
            assert_eq!(
                prepare_with_plugin(&cap, &machine)
                    .unwrap()
                    .changed_paths
                    .len(),
                0
            );
        }
    }

    #[test]
    fn full_layout_project_keeps_both_host_copies_whatever_plugin_this_machine_has() {
        for host in ["codex", "claude"] {
            let temporary = tempdir().unwrap();
            let root = temporary.path().canonicalize().unwrap();
            let plugin = project_fixture_for_host(
                &root,
                vec!["prompt-refine".into(), "project-setup".into()],
                host,
            );
            let cap = target_dir(&root);
            let plan = prepare_with_plugin(&cap, &plugin).unwrap();
            apply(&cap, &plan).unwrap();
            let portable = root.join(".agents/skills/prompt-refine/SKILL.md");
            let primary = root.join(if host == "claude" {
                ".claude/skills/prompt-refine/SKILL.md"
            } else {
                ".agents/skills/prompt-refine/SKILL.md"
            });
            assert!(portable.is_file(), "{host}");
            assert!(primary.is_file(), "{host}");
            let changed = prepare_with_plugin(
                &cap,
                &hive_render::skill_delivery::VerifiedPlugins::default(),
            )
            .unwrap()
            .changed_paths;
            assert_eq!(changed, Vec::<String>::new(), "{host}");
        }
    }

    #[test]
    fn project_upgrade_keeps_a_modified_plugin_covered_skill_and_reports_why() {
        for suffix in ["SKILL.md", "custom.txt"] {
            let temporary = tempdir().unwrap();
            let root = temporary.path().canonicalize().unwrap();
            let plugin = plugin_project_fixture(&root);
            let changed = root.join(".agents/skills/prompt-refine").join(suffix);
            let mut custom = if changed.exists() {
                fs::read(&changed).unwrap()
            } else {
                Vec::new()
            };
            custom.extend_from_slice(b"\nLocal customization\n");
            fs::write(&changed, &custom).unwrap();
            let cap = target_dir(&root);
            let plan = prepare_with_plugin(&cap, &plugin).unwrap();
            apply(&cap, &plan).unwrap();
            assert_eq!(fs::read(changed).unwrap(), custom);
            assert!(root.join(".agents/skills/prompt-refine/SKILL.md").is_file());
            // A full-layout project delivers every Skill locally; the plugin is not recorded.
            let ledger: Value = serde_json::from_slice(
                &fs::read(root.join(hive_render::skill_delivery::PROVIDERS_PATH)).unwrap(),
            )
            .unwrap();
            assert!(ledger["skills"]
                .as_object()
                .is_none_or(serde_json::Map::is_empty));
            assert_eq!(
                prepare_with_plugin(&cap, &plugin)
                    .unwrap()
                    .changed_paths
                    .len(),
                0
            );
        }
    }

    fn unselected_legacy_skill_fixture(root: &Path) -> Dir {
        // A quick setup from a release whose default list was shorter.
        let _ = project_fixture(
            root,
            vec!["project-setup".to_owned(), "prompt-refine".to_owned()],
            "codex",
            true,
        );
        let harness = root.join(".hive/config/harness.toml");
        let original = fs::read_to_string(&harness).unwrap();
        fs::write(
            &harness,
            original
                .replace("project_skill_policy_version = 1\n", "")
                .replace(
                    &format!("harness_version = \"{}\"", env!("CARGO_PKG_VERSION")),
                    "harness_version = \"0.11.0\"",
                )
                .replace(
                    &format!("source_release_version = \"{}\"", env!("CARGO_PKG_VERSION")),
                    "source_release_version = \"0.11.0\"",
                ),
        )
        .unwrap();
        let cap = target_dir(root);
        let historical = historical_project_upgrade_candidate_in(&cap, "0.11.0").unwrap();
        for file in &historical.files {
            fs::create_dir_all(root.join(&file.path).parent().unwrap()).unwrap();
            fs::write(root.join(&file.path), &file.content).unwrap();
        }
        let old_files = historical
            .files
            .iter()
            .map(|file| BaseFile {
                path: file.path.clone(),
                kind: file.kind.clone(),
                content_digest: file.content_digest.clone(),
                content: String::from_utf8(file.content.clone()).unwrap(),
            })
            .collect::<Vec<_>>();
        fs::write(
            root.join(BASE_PATH),
            signed_base_ledger("0.11.0", &old_files),
        )
        .unwrap();
        fs::remove_file(root.join(hive_render::skill_delivery::PROVIDERS_PATH)).unwrap();
        cap
    }

    #[test]
    fn reviewed_skill_merges_add_upstream_and_custom_rules_without_inventing_a_base() {
        let temp = tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let cap = unselected_legacy_skill_fixture(&root);
        let path = ".agents/skills/ship/SKILL.md";
        fs::create_dir_all(root.join(".agents/skills/ship")).unwrap();
        let custom = b"---\nname: ship\ndescription: Custom commit rules\n---\n\nRun the project commit guard.\n";
        fs::write(root.join(path), custom).unwrap();
        let base = read_base_ledger(&cap, None).unwrap().unwrap();
        assert!(!base.files.iter().any(|file| file.path == path));
        let incoming = project_upgrade_candidate_in(&cap).unwrap();
        let inputs = skill_merge::input_result(&cap, "ship").unwrap();
        let input_data = inputs.data.unwrap();
        assert_eq!(input_data["project_base_digest"], base.ledger_digest);
        assert!(input_data["files"].as_array().unwrap().iter().any(|file| {
            file["path"] == path && file["incoming_digest"] == sha256_digest(&incoming.files[path])
        }));
        assert!(skill_merge::input_result(&cap, "../ship").is_err());
        assert!(skill_merge::input_result(&cap, "user-setup").is_err());
        assert!(prepare_with_plugin(
            &cap,
            &hive_render::skill_delivery::VerifiedPlugins::default()
        )
        .is_err());
        let merged = format!(
            "{}\n## Project safeguard\nRun the project commit guard.\n",
            String::from_utf8(incoming.files[path].clone()).unwrap()
        );
        let request_path = temp.path().join("review.json");
        fs::write(
            &request_path,
            serde_json::to_vec(&json!({
                "schema_version":1,"product_version":env!("CARGO_PKG_VERSION"),
                "project_base_digest":base.ledger_digest,
                "files":[{"path":path,"local_digest":sha256_digest(custom),
                    "incoming_digest":sha256_digest(&incoming.files[path]),"merged_content":merged}]
            }))
            .unwrap(),
        )
        .unwrap();
        let request = SkillMergeRequest::load(&request_path).unwrap();
        let plan = prepare_with_reviewed_skills(
            &cap,
            Some(&hive_render::skill_delivery::VerifiedPlugins::default()),
            Some(&request),
        )
        .unwrap();
        let report = plan
            .reports
            .iter()
            .find(|report| report.path == path)
            .unwrap();
        assert!(report.base_digest.is_none());
        assert_eq!(fs::read(root.join(path)).unwrap(), custom);
        let approval = skill_merge::approval_digest(&root, &plan).unwrap();
        let other_target = tempdir().unwrap();
        assert_ne!(
            approval,
            skill_merge::approval_digest(other_target.path(), &plan).unwrap()
        );
        assert!(skill_merge::ensure_approved(Some(&approval), None).is_err());
        assert!(skill_merge::ensure_approved(Some(&approval), Some(&digest('b'))).is_err());
        skill_merge::ensure_approved(Some(&approval), Some(&approval)).unwrap();
        apply(&cap, &plan).unwrap();
        assert_eq!(fs::read(root.join(path)).unwrap(), merged.as_bytes());
        let updated_base = read_base_ledger(&cap, None).unwrap().unwrap();
        assert_eq!(
            updated_base
                .files
                .iter()
                .find(|file| file.path == path)
                .unwrap()
                .content
                .as_bytes(),
            incoming.files[path]
        );
        assert_eq!(
            prepare_with_plugin(
                &cap,
                &hive_render::skill_delivery::VerifiedPlugins::default()
            )
            .unwrap()
            .changed_paths,
            [] as [String; 0]
        );
        assert!(prepare_with_reviewed_skills(
            &cap,
            Some(&hive_render::skill_delivery::VerifiedPlugins::default()),
            Some(&request)
        )
        .is_err());
    }

    #[test]
    fn reviewed_skill_merge_options_reject_unbound_or_recovery_approval() {
        for options in [
            vec!["--approve-skill-merge", "sha256:invalid"],
            vec![
                "--skill-merges",
                "review.json",
                "--approve-skill-merge",
                "sha256:invalid",
            ],
        ] {
            let mut args = vec![
                "upgrade",
                "--target",
                "target",
                "--recover",
                "--output",
                "json",
            ];
            args.extend(options);
            assert!(parse(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn published_test6_is_not_a_historical_stable_compatibility_target() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let _ = project_fixture_with_skills(
            &root,
            vec!["project-refresh".to_owned(), "prompt-refine".to_owned()],
        );
        let target = target_dir(&root);
        let harness = root.join(".hive/config/harness.toml");
        let original = fs::read_to_string(&harness).unwrap();
        fs::write(
            &harness,
            original
                .replace(
                    &format!("harness_version = \"{}\"", env!("CARGO_PKG_VERSION")),
                    "harness_version = \"0.11.1\"",
                )
                .replace(
                    &format!("source_release_version = \"{}\"", env!("CARGO_PKG_VERSION")),
                    "source_release_version = \"0.11.1\"",
                ),
        )
        .unwrap();
        let historical = historical_project_upgrade_candidate_in(&target, "0.11.1").unwrap();
        // This fixture models project-local delivery, with no plugin coverage.
        fs::remove_file(root.join(hive_render::skill_delivery::PROVIDERS_PATH)).unwrap();
        for file in &historical.files {
            fs::create_dir_all(root.join(&file.path).parent().unwrap()).unwrap();
            fs::write(root.join(&file.path), &file.content).unwrap();
        }
        let path = ".agents/skills/project-refresh/SKILL.md";
        let published = include_bytes!(
            "../../../harness/project-bases/0.11.1-test.6/skills/project-refresh/SKILL.md"
        );
        let mut ledger = ledger_from_historical(&historical);
        let entry = ledger
            .files
            .iter_mut()
            .find(|entry| entry.path == path)
            .unwrap();
        entry.content = String::from_utf8(published.to_vec()).unwrap();
        entry.content_digest = sha256_digest(published);
        fs::write(root.join(path), published).unwrap();
        fs::write(
            root.join(BASE_PATH),
            signed_base_ledger("0.11.1", &ledger.files),
        )
        .unwrap();
        assert!(matches!(
            authenticate_historical_base(&target, &ledger),
            Err(UpdateError::Unsupported(_))
        ));
        let mut forged = ledger.clone();
        forged
            .files
            .iter_mut()
            .find(|entry| entry.path == path)
            .unwrap()
            .content
            .push_str("Forged baseline\n");
        assert!(authenticate_historical_base(&target, &forged).is_err());
        assert!(matches!(
            prepare_with_plugin(
                &target,
                &hive_render::skill_delivery::VerifiedPlugins::default()
            ),
            Err(UpdateError::Unsupported(_))
        ));
        assert_eq!(fs::read(root.join(path)).unwrap(), published);
    }

    #[test]
    fn package_origin_blocks_old_tests_without_losing_stable_legacy_metadata() {
        let mut ledger = BaseLedger {
            schema_version: 1,
            product_version: "0.11.0".to_owned(),
            package_version: None,
            files: Vec::new(),
            ledger_digest: digest('a'),
        };
        assert!(validate_base_package_origin(&ledger).is_ok());
        ledger.package_version = Some("0.11.0-test.6".to_owned());
        assert!(matches!(
            validate_base_package_origin(&ledger),
            Err(UpdateError::Unsupported(_))
        ));
        ledger.package_version = Some("0.11.0-test.06".to_owned());
        assert!(matches!(
            validate_base_package_origin(&ledger),
            Err(UpdateError::Verification(_))
        ));
        ledger.product_version = env!("CARGO_PKG_VERSION").to_owned();
        ledger.package_version = Some(env!("HIVE_PACKAGE_VERSION").to_owned());
        assert!(validate_base_package_origin(&ledger).is_ok());
    }

    /// OV170-099: a base of this product without `package_version` was written by a pre-release
    /// development build. It is earlier than every published package (moved forward), never
    /// the stable release (which records its package). Other products keep their version.
    #[test]
    fn a_base_without_a_package_is_a_development_build_and_moves_forward() {
        let product = env!("CARGO_PKG_VERSION");
        let mut ledger = BaseLedger {
            schema_version: 1,
            product_version: product.to_owned(),
            package_version: None,
            files: Vec::new(),
            ledger_digest: digest('a'),
        };
        assert_eq!(ledger_package(&ledger), format!("{product}-dev"));
        for running in [
            product.to_owned(),
            format!("{product}-test"),
            format!("{product}-test.16"),
        ] {
            assert_eq!(
                package_relation(&ledger, &running),
                PackageRelation::Prior,
                "{running}"
            );
        }
        assert_eq!(
            package_relation(&ledger, &format!("{product}-dev")),
            PackageRelation::Same
        );
        // The stable release records itself, so it is still newer than a test package.
        ledger.package_version = Some(product.to_owned());
        assert_eq!(
            package_relation(&ledger, &format!("{product}-test.16")),
            PackageRelation::Newer
        );
        ledger.product_version = "0.16.1".to_owned();
        ledger.package_version = None;
        assert_eq!(ledger_package(&ledger), "0.16.1");
    }

    #[test]
    fn changing_test_package_origin_without_recomputing_digest_is_rejected() {
        let temporary = tempdir().unwrap();
        let config = temporary.path().join(".hive/config");
        fs::create_dir_all(&config).unwrap();
        let mut value: Value =
            serde_json::from_slice(&signed_base_ledger(env!("CARGO_PKG_VERSION"), &[])).unwrap();
        value.as_object_mut().unwrap().insert(
            "package_version".to_owned(),
            Value::String(format!("{}-test.3", env!("CARGO_PKG_VERSION"))),
        );
        fs::write(
            config.join("project-base.json"),
            canonical_json(&value).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            read_base_ledger(&target_dir(temporary.path()), None),
            Err(UpdateError::Verification(_))
        ));
    }

    #[test]
    fn every_changed_path_needs_a_reported_reason() {
        let paths = vec!["a".to_owned(), "b".to_owned()];
        let mut reasons = BTreeMap::new();
        reasons.insert("a".to_owned(), "projection-content");
        assert!(change_reasons_for(&paths, &reasons).is_err());
        reasons.insert("b".to_owned(), "project-base-ledger");
        assert_eq!(
            change_reasons_for(&paths, &reasons).unwrap(),
            vec![
                json!({"path":"a","reason":"projection-content"}),
                json!({"path":"b","reason":"project-base-ledger"})
            ]
        );
    }

    /// OV170-313: a rebuild (no base ledger) keeps existing files, so the Hive pages need
    /// their own step or an old project stays without the `/mediation/` rule.
    #[test]
    fn a_rebuilt_project_gains_the_mediation_ignore_rule() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("old-without-base");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let cap = target_dir(&project);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        fs::write(project.join(".hive/.gitignore"), "/mine/\n").unwrap();
        fs::remove_file(project.join(BASE_PATH)).unwrap();
        commit_all(&project);
        assert!(needs_first_run(&project));
        let home = root.join("home");

        let outcome = first_run_project(&project, &home, &home.join("hive-backups"));

        assert!(matches!(outcome, FirstRunProject::Rebuilt), "{outcome:?}");
        let ignore = fs::read_to_string(project.join(".hive/.gitignore")).unwrap();
        assert!(ignore.starts_with("/mine/\n"), "{ignore}");
        assert!(ignore.contains("\n/mediation/\n"), "{ignore}");
    }

    // #407 결함 8 재현 (시작)
    /// A project still in the old structure whose `project.toml` range excludes this Hive: the
    /// first run must either convert it or leave it byte-equal (U2, all or nothing). Today
    /// `convert` falls into `rebuild`, `merge_fresh` rewrites the base ledger, the second
    /// `sync_with` is still out of range (status success), `rebuild` returns `Rebuilt` and
    /// `first_run` skips `rollback.restore()`.
    #[test]
    fn issue_407_defect_8_an_out_of_range_rebuild_is_all_or_nothing() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("old-out-of-range");
        fs::create_dir_all(&project).unwrap();
        plugin_project_fixture(&project);
        let cap = target_dir(&project);
        let empty = hive_render::skill_delivery::VerifiedPlugins::default();
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        commit_all(&project);
        sync::sync(&project).unwrap();
        store::unfold(&cap).unwrap();
        // A development base (no package, one directive fewer), so a rebuild rewrites it.
        let path = project.join(BASE_PATH);
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("ledger_digest");
        object.remove("package_version");
        let files = object["files"].as_array_mut().unwrap();
        let dropped = files
            .iter()
            .filter_map(|file| file["path"].as_str())
            .rfind(|path| path.starts_with(".agents/directives/"))
            .unwrap()
            .to_owned();
        files.retain(|file| file["path"].as_str() != Some(dropped.as_str()));
        let digest = sha256_digest(&serde_json_canonicalizer::to_vec(&value).unwrap());
        value["ledger_digest"] = json!(digest);
        let mut bytes = serde_json_canonicalizer::to_vec(&value).unwrap();
        bytes.push(b'\n');
        fs::write(&path, bytes).unwrap();
        // project.toml whose range excludes this Hive; project.lock missing (old structure).
        fs::write(
            project.join(sync::PROJECT_TOML),
            "schema_version = 1\n\n[hive]\nrange = \"0.16\"\n",
        )
        .unwrap();
        let _ = fs::remove_file(project.join(sync::PROJECT_LOCK));
        commit_all(&project);
        assert!(needs_first_run(&project));
        let before = snapshot(&project);
        let home = root.join("home");
        let backups = home.join("hive-backups");

        let outcome = first_run_project(&project, &home, &backups);
        if needs_first_run(&project) {
            let after = snapshot(&project);
            let changed: std::collections::BTreeSet<&PathBuf> = before
                .keys()
                .chain(after.keys())
                .filter(|path| before.get(*path) != after.get(*path))
                .collect();
            assert!(
                changed.is_empty(),
                "an unfinished conversion ({outcome:?}) must leave the project byte-equal; \
                 changed: {changed:?}"
            );
        }
    }
    // #407 결함 8 재현 (끝)
}
