//! Settings another computer of the same user chose (OV170-283). `knowledge/cloud/settings.rs`
//! decides which ones travel; this module reads, checks and applies them like any other setup.

use super::{file_input::FileOptions, terminal};
use crate::user_setup::{
    self, progress_store::LegacyMigration, Arguments, SelectedHost, SetupError, SetupMode,
    UserSetupConfig, MAX_USER_SETUP_BYTES, USER_SETUP_RELATIVE,
};
use hive_core::preferences::PreferenceScope;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// What applying changed.
#[derive(Debug)]
pub(crate) struct AppliedSettings {
    pub(crate) changed_paths: Vec<String>,
    /// The verified copy of the settings before the change.
    pub(crate) backup: String,
    /// Apps that did not take the change yet, each with the reason.
    pub(crate) unverified: Vec<(SelectedHost, String)>,
}

fn text(error: &SetupError) -> String {
    error.message().to_owned()
}

/// The installed settings: as stored, and in the current format.
struct Installed {
    bytes: Vec<u8>,
    config: UserSetupConfig,
    /// Set when the stored ones still have the format of an older Hive.
    migration: Option<LegacyMigration>,
}

fn installed(arguments: &Arguments) -> Result<Installed, String> {
    let bytes = crate::user_install::read_user_setup_file(
        &arguments.root_cap,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| "global Hive setup is required first; run hive setup --scope user".to_owned())?;
    let current =
        user_setup::parse_and_validate_installed_config(&bytes).map_err(|error| text(&error))?;
    let prepared = super::file_policy::prepare_baseline(&arguments.user_root, Some(&current))
        .map_err(|error| text(&error))?;
    Ok(Installed {
        bytes,
        config: prepared.baseline.unwrap_or(current),
        migration: prepared.migration,
    })
}

fn arguments(user_root: &Path) -> Result<Arguments, String> {
    let (user_root, root_cap) = crate::user_install::open_canonical_user_root_for_setup(user_root)?;
    Ok(Arguments {
        // Nothing reads an answer file on this way.
        answers: PathBuf::new(),
        mode: SetupMode::Apply,
        user_root,
        root_cap,
    })
}

/// The settings of this computer in the current format, as one JSON document.
pub(crate) fn installed_settings(user_root: &Path) -> Result<Value, String> {
    let config = installed(&arguments(user_root)?)?.config;
    serde_json::to_value(config).map_err(|error| error.to_string())
}

/// Whether this Hive accepts `settings` as a complete user setup.
pub(crate) fn accepts_settings(settings: &Value) -> bool {
    parse(settings).is_ok()
}

fn parse(settings: &Value) -> Result<UserSetupConfig, String> {
    let bytes = serde_json::to_vec(settings).map_err(|error| error.to_string())?;
    user_setup::parse_and_validate_config(&bytes).map_err(|error| text(&error))
}

/// A checked change whose backup is written.
struct Ready {
    arguments: Arguments,
    /// The stored settings it replaces.
    prior: Vec<u8>,
    migration: Option<LegacyMigration>,
    config: UserSetupConfig,
    backup: String,
}

fn ready(user_root: &Path, before: &Value, after: &Value) -> Result<Ready, String> {
    let arguments = arguments(user_root)?;
    let current = installed(&arguments)?;
    if serde_json::to_value(current.config).map_err(|error| error.to_string())? != *before {
        return Err("the settings changed meanwhile; nothing was applied".to_owned());
    }
    let config = parse(after)?;
    let backup = crate::user_install::backup::before_shared_settings(&arguments.user_root)?
        .ok_or_else(|| "the settings backup is missing; nothing was changed".to_owned())?;
    Ok(Ready {
        arguments,
        prior: current.bytes,
        migration: current.migration,
        config,
        backup: user_setup::portable(&backup),
    })
}

/// Replace the settings `before` with `after`: a verified backup first, then the ordinary setup
/// with its journal, its check and its return to the earlier state after a failure.
pub(crate) fn apply_settings(
    user_root: &Path,
    before: &Value,
    after: &Value,
) -> Result<AppliedSettings, String> {
    let ready = ready(user_root, before, after)?;
    let result = super::file_apply::apply(
        &ready.arguments,
        &ready.config,
        Some(&ready.prior),
        None,
        ready.migration,
        &FileOptions::default(),
    )
    .map_err(|error| text(&error))?;
    Ok(AppliedSettings {
        unverified: user_setup::unverified_hosts(&result),
        changed_paths: result.changed_paths,
        backup: ready.backup,
    })
}

/// The same without the programs of the apps, which a unit test must never start.
#[cfg(test)]
pub(crate) fn apply_settings_without_apps(
    user_root: &Path,
    before: &Value,
    after: &Value,
) -> Result<AppliedSettings, String> {
    let ready = ready(user_root, before, after)?;
    let changed_paths = user_setup::publish_changed_user_config(
        &ready.arguments.user_root,
        &ready.arguments.root_cap,
        &ready.prior,
        ready.config,
        "shared settings",
    )?;
    Ok(AppliedSettings {
        changed_paths,
        backup: ready.backup,
        unverified: Vec::new(),
    })
}

/// One value in the words of the setup question that sets it.
pub(crate) fn setting_text(pointer: &str, value: &Value, korean: bool) -> String {
    let question = super::catalog().ok().and_then(|catalog| {
        catalog
            .questions
            .into_iter()
            .find(|question| question.scope == PreferenceScope::User && question.key == pointer)
    });
    match question {
        Some(question) => terminal::display_value(&question, value, korean),
        None => match value {
            Value::String(text) => text.clone(),
            Value::Bool(on) => match (on, korean) {
                (true, true) => "예",
                (false, true) => "아니요",
                (true, false) => "yes",
                (false, false) => "no",
            }
            .to_owned(),
            other => other.to_string(),
        },
    }
}
