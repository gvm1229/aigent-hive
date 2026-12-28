//! U3 corpus test entry: read one installed project setting the way this Hive reads it.
//!
//! Each function reads a file a scratch project root holds at its old path (or in
//! `.hive/project.toml`/`.hive/project.lock`, where 0.17.0 keeps moved settings) with the same
//! reader a project upgrade or setup uses, and returns the file's `schema_version` (0 when the
//! format never carried one). `crates/hive-cli/src/upgrade/schema_corpus.rs` calls these.
use super::{
    parse_active_skills, parse_existing_hook_ledger, parse_installed_skill_ledger,
    project_skill_provider_bytes_in, read_installed_answers, read_installed_harness,
    read_installed_resolution, read_target_required, skill_delivery,
};
use cap_std::ambient_authority;
use std::path::Path;

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// `.hive/config/harness.toml`, as a project upgrade reads it.
///
/// # Errors
/// Returns the reader's message when the harness is missing or invalid.
pub fn reads_harness(target: &Path) -> Result<u32, String> {
    read_installed_harness(target)
        .map(|harness| harness.schema_version)
        .map_err(message)
}

/// `.hive/setup-answers.yml`, checked against the setup answer JSON Schema.
///
/// # Errors
/// Returns the reader's message when the answers are missing or invalid.
pub fn reads_setup_answers(target: &Path) -> Result<u32, String> {
    read_installed_answers(target)
        .map(|answers| answers.schema_version)
        .map_err(message)
}

/// `.hive/config/capability-resolution.yml`, checked against the capability matrix schema.
///
/// # Errors
/// Returns the reader's message when the resolution is missing or invalid.
pub fn reads_capability_resolution(target: &Path) -> Result<u32, String> {
    read_installed_resolution(target)
        .map(|resolution| resolution.schema_version)
        .map_err(message)
}

/// `.hive/config/active-skills.yml`, the projection ownership ledger.
///
/// # Errors
/// Returns the reader's message when the ledger is missing or invalid.
pub fn reads_active_skills(target: &Path) -> Result<u32, String> {
    let bytes = read_target_required(
        target,
        Path::new(".hive/config/active-skills.yml"),
        "active Skill projection ledger",
    )
    .map_err(message)?;
    parse_active_skills(&bytes)
        .map(|active| active.schema_version)
        .map_err(message)
}

/// `.hive/config/approved-skills.yml`. The format has no `schema_version`, so this returns 0.
///
/// # Errors
/// Returns the reader's message when the ledger is missing or invalid.
pub fn reads_approved_skills(target: &Path) -> Result<u32, String> {
    let bytes = read_target_required(
        target,
        Path::new(".hive/config/approved-skills.yml"),
        "Skill approval ledger",
    )
    .map_err(message)?;
    parse_installed_skill_ledger(&bytes)
        .map(|_| 0)
        .map_err(message)
}

/// `.hive/config/approved-hooks.yml`, checked against the hook consent schema.
///
/// # Errors
/// Returns the reader's message when the ledger is missing or invalid.
pub fn reads_approved_hooks(target: &Path) -> Result<u32, String> {
    let bytes = read_target_required(
        target,
        Path::new(".hive/config/approved-hooks.yml"),
        "fallback hook approval ledger",
    )
    .map_err(message)?;
    parse_existing_hook_ledger(&bytes)
        .map(|ledger| ledger.schema_version)
        .map_err(message)
}

/// `.hive/config/skill-providers.json` (or the `[skill_providers]` table an older
/// `harness.toml` embeds), as a project upgrade finds and checks it.
///
/// # Errors
/// Returns the reader's message when no ledger exists or it is invalid.
pub fn reads_skill_providers(target: &Path) -> Result<u32, String> {
    let dir =
        hive_core::dir_open::open_ambient_dir(target, ambient_authority()).map_err(message)?;
    let bytes = project_skill_provider_bytes_in(&dir)
        .map_err(message)?
        .ok_or("no Skill provider ledger")?;
    skill_delivery::parse(&bytes)
        .map(|ledger| ledger.schema_version)
        .map_err(message)
}
