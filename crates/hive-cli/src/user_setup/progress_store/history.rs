//! Durable, bounded lifecycle evidence. Answers and free-form text are represented by hashes.
use super::{ProgressPhase, ProgressStore, SetupError, SetupProgress, TargetBinding};
use crate::user_install::read_user_setup_file;
use crate::user_setup::USER_SETUP_VERSION;
use cap_fs_ext::DirExt;
use hive_core::preferences::declaration_digest;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DIRECTORY: &str = ".hive/history/lifecycle";
const LIMIT: u64 = 16384;

thread_local! {
    /// Finished records this account may not read, for the result of the command (OV170-446).
    static UNREAD: std::cell::RefCell<std::collections::BTreeSet<String>> =
        const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

/// The finished records this command left unread, once.
pub(crate) fn take_unread() -> Vec<String> {
    UNREAD.take().into_iter().collect()
}

/// The part of a saved progress file that says which record the next setup needs.
#[derive(Deserialize)]
struct Unfinished {
    phase: ProgressPhase,
    operation_id: String,
}

/// OV170-446: what would stop a setup or an update halfway, looked at before its first change:
/// a record folder it may not use, and the record of an unfinished operation it may not read.
/// A finished record is not needed, so [`retain_completed`] goes past it.
pub(crate) fn preflight(user_root: &Path) -> Result<(), String> {
    let stopped = |operation: &str, path: &str, error: &str| {
        format!("cannot {operation} user installation path {path}: {error}; nothing was changed")
    };
    let folder = user_root.join(DIRECTORY);
    if folder.exists() {
        let refused = std::fs::read_dir(&folder)
            .err()
            .or_else(|| hive_core::write_access::refusal(&folder));
        if let Some(error) =
            refused.filter(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
        {
            return Err(stopped("open", DIRECTORY, &error.to_string()));
        }
    }
    // A progress file that does not read is reported by the setup itself.
    let Some(progress) = std::fs::read(user_root.join(crate::user_setup::USER_PROGRESS))
        .ok()
        .and_then(|bytes| serde_yaml::from_slice::<Unfinished>(&bytes).ok())
    else {
        return Ok(());
    };
    if !matches!(
        progress.phase,
        ProgressPhase::Applying | ProgressPhase::RecoverableFailure
    ) {
        return Ok(());
    }
    let Ok(relative) = path(&progress.operation_id) else {
        return Ok(());
    };
    match std::fs::File::open(user_root.join(&relative)) {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            let relative = format!("{DIRECTORY}/{}.json", progress.operation_id);
            Err(stopped("read", &relative, &error.to_string()))
        }
        _ => Ok(()),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema_version: u8,
    operation_id: String,
    operation: String,
    product_version: String,
    /// The exact build (`0.17.0-test.15`) that wrote the record. Records written before this
    /// field existed carry none, so they always come from an earlier build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package_version: Option<String>,
    binding: TargetBinding,
    before_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before_mode: Option<u32>,
    candidate_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intent_digest: Option<String>,
    after_digest: Option<String>,
    question_revision: u32,
    catalog_digest: String,
    phase: ProgressPhase,
    started_at_unix_nanos: u64,
    completed_at_unix_nanos: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projection_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cancelled_by_operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cancelled_replacement_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    migration: Option<MigrationSummary>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct MigrationSummary {
    migration_id: String,
    from_schema: u32,
    to_schema: u32,
    policy_version: String,
}

impl MigrationSummary {
    fn from_progress(progress: &SetupProgress) -> Option<Self> {
        progress.legacy_migration.as_ref().map(|migration| Self {
            migration_id: migration.migration_id.clone(),
            from_schema: migration.from_schema,
            to_schema: USER_SETUP_VERSION,
            policy_version: env!("CARGO_PKG_VERSION").into(),
        })
    }
}

fn valid_migration(receipt: &Receipt) -> bool {
    receipt.migration.as_ref().is_none_or(|migration| {
        super::valid_hash(&migration.migration_id)
            && (1..=USER_SETUP_VERSION).contains(&migration.from_schema)
            // A record an earlier Hive completed names the version it wrote then.
            && matches!(migration.to_schema, 2 | USER_SETUP_VERSION)
            && migration.policy_version == receipt.product_version
    })
}

fn migration_matches(receipt: &Receipt, progress: &SetupProgress) -> bool {
    migration_matches_recorded(receipt, progress, false)
}

/// With `recorded_policy`, the expected policy is the one the receipt's own product wrote.
fn migration_matches_recorded(
    receipt: &Receipt,
    progress: &SetupProgress,
    recorded_policy: bool,
) -> bool {
    valid_migration(receipt)
        && receipt.migration.as_ref().is_none_or(|migration| {
            MigrationSummary::from_progress(progress)
                .map(|mut expected| {
                    if recorded_policy {
                        expected.policy_version.clone_from(&receipt.product_version);
                    }
                    expected
                })
                .as_ref()
                == Some(migration)
        })
}

fn path(id: &str) -> Result<PathBuf, SetupError> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(SetupError::Verification(
            "invalid lifecycle operation identity".into(),
        ));
    }
    Ok(Path::new(DIRECTORY).join(format!("{id}.json")))
}

fn valid_cancel_marker(receipt: &Receipt) -> bool {
    match (
        &receipt.cancelled_by_operation,
        &receipt.cancelled_replacement_digest,
    ) {
        (None, None) => true,
        (Some(operation), Some(digest)) => {
            path(operation).is_ok()
                && operation != &receipt.operation_id
                && super::valid_hash(digest)
                && receipt.phase == ProgressPhase::RecoverableFailure
                && receipt.completed_at_unix_nanos.is_some()
                && receipt
                    .after_digest
                    .as_ref()
                    .is_some_and(|v| super::valid_hash(v))
        }
        _ => false,
    }
}

pub(super) fn is_record_path(relative: &Path) -> bool {
    relative
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".json"))
        .and_then(|id| path(id).ok())
        .as_deref()
        == Some(relative)
}

pub(super) fn validate_scope(
    store: &ProgressStore,
    relative: &Path,
    bytes: &[u8],
) -> Result<(), SetupError> {
    let receipt: Receipt = serde_json::from_slice(bytes)
        .map_err(|_| SetupError::Verification("invalid retained lifecycle record".into()))?;
    if receipt.schema_version != 1
        || receipt.operation != "setup"
        || receipt.binding != store.binding
        || path(&receipt.operation_id)?.as_path() != relative
        || !valid_cancel_marker(&receipt)
        || !valid_migration(&receipt)
    {
        return Err(SetupError::Conflict(
            "retained lifecycle record scope changed".into(),
        ));
    }
    Ok(())
}

pub(super) fn intent_digest(progress: &SetupProgress) -> Result<String, SetupError> {
    // Bind every persisted execution input, including migration/monitor metadata.
    // Phase changes during recovery; the confirmed intent must remain unchanged.
    let mut intent =
        serde_json::to_value(progress).map_err(|error| SetupError::Internal(error.to_string()))?;
    intent
        .as_object_mut()
        .expect("setup progress is an object")
        .remove("phase");
    declaration_digest(&intent).map_err(SetupError::Internal)
}

pub(super) fn confirm_completion(
    store: &ProgressStore,
    progress: &SetupProgress,
) -> Result<(), SetupError> {
    store.verify_directory_binding()?;
    let bytes = store
        .read_state(&path(&progress.operation_id)?, LIMIT)?
        .ok_or_else(|| SetupError::Verification("setup completion record is missing".into()))?;
    let receipt: Receipt = serde_json::from_slice(&bytes)
        .map_err(|_| SetupError::Verification("invalid setup completion record".into()))?;
    if receipt.schema_version != 1
        || receipt.operation != "setup"
        || receipt.product_version != env!("CARGO_PKG_VERSION")
        || receipt.operation_id != progress.operation_id
        || receipt.binding != store.binding
        || receipt.before_digest != progress.base_config_digest
        || receipt.before_mode != progress.base_config_mode
        || receipt.candidate_digest
            != declaration_digest(&progress.answers).map_err(SetupError::Internal)?
        || receipt.intent_digest.as_ref() != Some(&intent_digest(progress)?)
        || receipt.catalog_digest != progress.catalog_digest
        || !migration_matches(&receipt, progress)
        || receipt.question_revision != progress.question_revision
        || !valid_cancel_marker(&receipt)
        || receipt.phase != ProgressPhase::Complete
        || receipt.after_digest.as_ref() != Some(&store.base_config_digest)
        || receipt.completed_at_unix_nanos.is_none()
    {
        return Err(SetupError::Conflict(
            "setup completion no longer matches".into(),
        ));
    }
    Ok(())
}

pub(super) fn record(
    store: &ProgressStore,
    progress: &SetupProgress,
    phase: ProgressPhase,
) -> Result<(), SetupError> {
    record_inner(store, progress, phase, false)
}

/// Closes a stale operation that an earlier product version started. Every other identity
/// check still applies; only the recorded product version may predate this binary.
pub(super) fn record_retired_failure(
    store: &ProgressStore,
    progress: &SetupProgress,
) -> Result<(), SetupError> {
    record_inner(store, progress, ProgressPhase::RecoverableFailure, true)
}

fn record_inner(
    store: &ProgressStore,
    progress: &SetupProgress,
    phase: ProgressPhase,
    allow_prior_product: bool,
) -> Result<(), SetupError> {
    store.verify_directory_binding()?;
    let relative = path(&progress.operation_id)?;
    let before = store.read_state(&relative, LIMIT)?;
    let mut receipt = if let Some(bytes) = &before {
        match serde_json::from_slice::<Receipt>(bytes) {
            Ok(receipt) => receipt,
            Err(_) if allow_prior_product => {
                return set_aside(store, &relative, "document", "invalid lifecycle record");
            }
            Err(_) => return Err(SetupError::Verification("invalid lifecycle record".into())),
        }
    } else {
        if phase != ProgressPhase::Applying {
            return Err(SetupError::Verification(
                "setup apply intent was not recorded".into(),
            ));
        }
        Receipt {
            schema_version: 1,
            operation_id: progress.operation_id.clone(),
            operation: "setup".into(),
            product_version: env!("CARGO_PKG_VERSION").into(),
            package_version: Some(env!("HIVE_PACKAGE_VERSION").into()),
            binding: progress.binding.clone(),
            before_digest: progress.base_config_digest.clone(),
            before_mode: progress.base_config_mode,
            candidate_digest: declaration_digest(&progress.answers)
                .map_err(SetupError::Internal)?,
            intent_digest: Some(intent_digest(progress)?),
            after_digest: None,
            question_revision: progress.question_revision,
            catalog_digest: progress.catalog_digest.clone(),
            phase,
            started_at_unix_nanos: recorded_now()?,
            completed_at_unix_nanos: None,
            projection_digest: None,
            cancelled_by_operation: None,
            cancelled_replacement_digest: None,
            migration: MigrationSummary::from_progress(progress),
        }
    };
    if let Some(field) = mismatch(
        &receipt,
        store,
        progress,
        allow_prior_product && before.is_some(),
    )?
    .or_else(|| {
        (receipt.phase == ProgressPhase::Complete && phase != ProgressPhase::Complete)
            .then_some("phase")
    }) {
        if allow_prior_product && before.is_some() {
            // Retiring must never block (U4): the record moves to quarantine as evidence.
            return set_aside(
                store,
                &relative,
                "operation",
                &format!("lifecycle record field `{field}` does not match the retired operation"),
            );
        }
        return Err(SetupError::Conflict(format!(
            "lifecycle record field `{field}` does not match this operation; evidence retained"
        )));
    }
    receipt.phase = phase;
    if phase == ProgressPhase::Complete {
        receipt.after_digest = Some(store.base_config_digest.clone());
        if receipt.completed_at_unix_nanos.is_none() {
            receipt.completed_at_unix_nanos = Some(recorded_now()?);
        }
    }
    let bytes = serde_json::to_vec_pretty(&receipt)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    if bytes.len() > usize::try_from(LIMIT).expect("history limit fits usize") {
        return Err(SetupError::Input(
            "lifecycle record exceeds its size limit".into(),
        ));
    }
    store.write_state(&relative, before.as_deref(), Some(&bytes))
}

/// The first receipt field that does not match `progress`, by name, so a refusal says exactly
/// what changed. With `prior_product`, an earlier product version and its migration policy count.
fn mismatch(
    receipt: &Receipt,
    store: &ProgressStore,
    progress: &SetupProgress,
    prior_product: bool,
) -> Result<Option<&'static str>, SetupError> {
    let product = receipt.product_version == env!("CARGO_PKG_VERSION")
        || (prior_product && receipt_predates_binary(&receipt.product_version));
    let checks = [
        (receipt.schema_version == 1, "schema_version"),
        (receipt.operation == "setup", "operation"),
        (product, "product_version"),
        (receipt.binding == store.binding, "binding"),
        (
            receipt.operation_id == progress.operation_id,
            "operation_id",
        ),
        (
            receipt.before_digest == progress.base_config_digest,
            "before_digest",
        ),
        (
            receipt.before_mode == progress.base_config_mode,
            "before_mode",
        ),
        (
            receipt.catalog_digest == progress.catalog_digest,
            "catalog_digest",
        ),
        (
            receipt.question_revision == progress.question_revision,
            "question_revision",
        ),
        (
            receipt.cancelled_by_operation.is_none() && valid_cancel_marker(receipt),
            "cancelled_by_operation",
        ),
        (
            receipt.candidate_digest
                == declaration_digest(&progress.answers).map_err(SetupError::Internal)?,
            "candidate_digest",
        ),
        (
            receipt.intent_digest.as_ref() == Some(&intent_digest(progress)?),
            "intent_digest",
        ),
        (
            migration_matches_recorded(receipt, progress, prior_product),
            "migration",
        ),
    ];
    Ok(checks
        .into_iter()
        .find(|(ok, _)| !ok)
        .map(|(_, field)| field))
}

/// Fields that an earlier build computes differently for the same operation: the answers
/// digest, the intent digest (which serializes the whole progress, so any change to its stored
/// shape moves it) and the migration summary. Identity fields are never among them.
const BUILD_DEPENDENT: [&str; 3] = ["candidate_digest", "intent_digest", "migration"];

/// An unfinished operation (mid-apply or recoverable failure) whose record another build wrote
/// and whose only mismatches are build-dependent digests. This build can never resume it, and
/// it is no concurrent operation: the binding, operation, starting settings and question catalog
/// all still match. The update retires it and applies the saved settings again (U4).
pub(super) fn left_by_other_build(store: &ProgressStore, progress: &SetupProgress) -> bool {
    if !matches!(
        progress.phase,
        ProgressPhase::Applying | ProgressPhase::RecoverableFailure
    ) {
        return false;
    }
    let Ok(relative) = path(&progress.operation_id) else {
        return false;
    };
    let Ok(Some(bytes)) = store.read_state(&relative, LIMIT) else {
        return false;
    };
    let Ok(receipt) = serde_json::from_slice::<Receipt>(&bytes) else {
        return false;
    };
    if receipt.package_version.as_deref() == Some(env!("HIVE_PACKAGE_VERSION"))
        || !matches!(
            receipt.phase,
            ProgressPhase::Applying | ProgressPhase::RecoverableFailure
        )
    {
        return false;
    }
    matches!(
        mismatch(&receipt, store, progress, true),
        Ok(Some(field)) if BUILD_DEPENDENT.contains(&field)
    )
}

/// Back up and quarantine one lifecycle record of this target's own operation.
fn set_aside(
    store: &ProgressStore,
    relative: &Path,
    field: &str,
    reason: &str,
) -> Result<(), SetupError> {
    let moved = store.quarantine(relative, field, reason)?;
    store.remember_set_aside(moved.into_iter().collect());
    Ok(())
}

/// The operation's own record exists but is not a readable record of this target, so the
/// operation can never complete. A read error (such as a live writer) is not damage.
pub(super) fn damaged(store: &ProgressStore, progress: &SetupProgress) -> bool {
    let Ok(relative) = path(&progress.operation_id) else {
        return false;
    };
    matches!(
        store.read_state(&relative, LIMIT),
        Ok(Some(bytes)) if validate_scope(store, &relative, &bytes).is_err()
    )
}

pub(super) fn cancel_for_monitor_review(
    store: &ProgressStore,
    old: &SetupProgress,
    replacement: &SetupProgress,
) -> Result<(), SetupError> {
    let relative = path(&old.operation_id)?;
    let current = store
        .read_state(&relative, LIMIT)?
        .ok_or_else(|| SetupError::Verification("cancelled setup intent is missing".into()))?;
    let mut receipt: Receipt = serde_json::from_slice(&current)
        .map_err(|_| SetupError::Verification("invalid cancelled setup intent".into()))?;
    if receipt.cancelled_by_operation.is_some() {
        return verify_monitor_replacement(
            store,
            &old.operation_id,
            &intent_digest(old)?,
            replacement,
        );
    }
    if receipt.phase == ProgressPhase::Complete {
        return Err(SetupError::Conflict(
            "completed setup cannot be cancelled as pending monitoring".into(),
        ));
    }
    record(store, old, ProgressPhase::RecoverableFailure)?;
    receipt.phase = ProgressPhase::RecoverableFailure;
    let expected =
        serde_json::to_vec_pretty(&receipt).map_err(|e| SetupError::Internal(e.to_string()))?;
    let before = store
        .read_state(&relative, LIMIT)?
        .ok_or_else(|| SetupError::Verification("setup cancellation record disappeared".into()))?;
    if before != expected {
        return Err(SetupError::Conflict(
            "setup cancellation record changed; preserved".into(),
        ));
    }
    let mut receipt: Receipt = serde_json::from_slice(&before)
        .map_err(|_| SetupError::Verification("invalid setup cancellation record".into()))?;
    receipt.cancelled_by_operation = Some(replacement.operation_id.clone());
    receipt.cancelled_replacement_digest = Some(intent_digest(replacement)?);
    receipt.after_digest = Some(store.base_config_digest.clone());
    receipt.completed_at_unix_nanos = Some(recorded_now()?);
    let bytes =
        serde_json::to_vec_pretty(&receipt).map_err(|e| SetupError::Internal(e.to_string()))?;
    store.write_state(&relative, Some(&before), Some(&bytes))
}

pub(super) fn verify_monitor_replacement(
    store: &ProgressStore,
    old_id: &str,
    old_intent: &str,
    replacement: &SetupProgress,
) -> Result<(), SetupError> {
    let relative = path(old_id)?;
    let bytes = store
        .read_state(&relative, LIMIT)?
        .ok_or_else(|| SetupError::Verification("cancelled setup record is missing".into()))?;
    let receipt: Receipt = serde_json::from_slice(&bytes)
        .map_err(|_| SetupError::Verification("invalid cancelled setup record".into()))?;
    if receipt.schema_version != 1
        || receipt.operation != "setup"
        || receipt.binding != store.binding
        || receipt.product_version != env!("CARGO_PKG_VERSION")
        || receipt.operation_id != old_id
        || receipt.intent_digest.as_deref() != Some(old_intent)
        || receipt.cancelled_by_operation.as_deref() != Some(&replacement.operation_id)
        || receipt.cancelled_replacement_digest.as_ref() != Some(&intent_digest(replacement)?)
        || receipt.phase != ProgressPhase::RecoverableFailure
        || receipt.completed_at_unix_nanos.is_none()
    {
        return Err(SetupError::Conflict(
            "cancelled setup replacement changed; preserved".into(),
        ));
    }
    Ok(())
}

pub(super) fn projection_binding(
    store: &ProgressStore,
    progress: &SetupProgress,
    desired: Option<&str>,
) -> Result<Option<String>, SetupError> {
    store.verify_directory_binding()?;
    let relative = path(&progress.operation_id)?;
    let before = store
        .read_state(&relative, LIMIT)?
        .ok_or_else(|| SetupError::Verification("setup intent record is missing".into()))?;
    let mut receipt: Receipt = serde_json::from_slice(&before)
        .map_err(|_| SetupError::Verification("invalid setup intent record".into()))?;
    if receipt.cancelled_by_operation.is_some() || !valid_cancel_marker(&receipt) {
        return Err(SetupError::Conflict(
            "cancelled setup cannot resume its old projection".into(),
        ));
    }
    if receipt.schema_version != 1
        || receipt.operation != "setup"
        || receipt.product_version != env!("CARGO_PKG_VERSION")
        || receipt.binding != store.binding
        || receipt.operation_id != progress.operation_id
        || receipt.before_digest != progress.base_config_digest
        || receipt.before_mode != progress.base_config_mode
        || receipt.candidate_digest
            != declaration_digest(&progress.answers).map_err(SetupError::Internal)?
        || receipt.intent_digest.as_ref() != Some(&intent_digest(progress)?)
        || receipt.catalog_digest != progress.catalog_digest
        || !migration_matches(&receipt, progress)
        || receipt.question_revision != progress.question_revision
    {
        return Err(SetupError::Conflict(
            "setup projection intent changed".into(),
        ));
    }
    if let Some(digest) = desired {
        if !super::valid_hash(digest)
            || receipt.phase == ProgressPhase::Complete
            || receipt
                .projection_digest
                .as_deref()
                .is_some_and(|prior| prior != digest)
        {
            return Err(SetupError::Conflict(
                "setup projection journal changed".into(),
            ));
        }
        if receipt.projection_digest.is_none() {
            receipt.projection_digest = Some(digest.into());
            let bytes = serde_json::to_vec_pretty(&receipt)
                .map_err(|error| SetupError::Internal(error.to_string()))?;
            store.write_state(&relative, Some(&before), Some(&bytes))?;
        }
    }
    Ok(receipt.projection_digest)
}

pub(super) fn retain_completed(store: &ProgressStore, current: &str) -> Result<(), SetupError> {
    store.verify_directory_binding()?;
    let mut directory = store
        .root
        .try_clone()
        .map_err(|error| SetupError::Conflict(error.to_string()))?;
    for component in Path::new(DIRECTORY).components() {
        directory = directory
            .open_dir_nofollow(component.as_os_str())
            .map_err(|error| SetupError::Conflict(error.to_string()))?;
    }
    let entries = directory
        .entries()
        .map_err(|error| SetupError::Conflict(error.to_string()))?;
    let mut completed = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| SetupError::Conflict(error.to_string()))?;
        if !entry
            .file_type()
            .map_err(|error| SetupError::Conflict(error.to_string()))?
            .is_file()
        {
            continue;
        }
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
            continue;
        };
        let Ok(relative) = path(id) else { continue };
        // Inspect scope before considering recovery; another project's write is not ours.
        let bytes = match read_user_setup_file(&store.root, &relative, LIMIT) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            // Only the trimming of old records reads this one, so it stays as it is.
            Err(error) if crate::user_install::backup::skipped::access_denied(&error) => {
                UNREAD.with_borrow_mut(|unread| {
                    unread.insert(format!("{DIRECTORY}/{id}.json"));
                });
                continue;
            }
            Err(error) => return Err(SetupError::Conflict(error)),
        };
        let Ok(receipt) = serde_json::from_slice::<Receipt>(&bytes) else {
            continue;
        };
        if receipt.schema_version == 1
            && receipt.operation == "setup"
            && receipt.operation_id == id
            && receipt.binding == store.binding
            && valid_cancel_marker(&receipt)
            && valid_migration(&receipt)
            && (receipt.phase == ProgressPhase::Complete
                || receipt.cancelled_by_operation.is_some())
        {
            if let Some(time) = receipt.completed_at_unix_nanos {
                completed.push((id == current, time, relative, bytes));
            }
        }
    }
    completed
        .sort_by(|left, right| (&right.0, &right.1, &right.2).cmp(&(&left.0, &left.1, &left.2)));
    for (_, _, relative, bytes) in completed.into_iter().skip(100) {
        store.write_state(&relative, Some(&bytes), None)?;
    }
    Ok(())
}

fn recorded_now() -> Result<u64, SetupError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
        .ok_or_else(|| SetupError::Internal("lifecycle clock is unavailable".into()))
}

fn receipt_predates_binary(recorded: &str) -> bool {
    let parse = |value: &str| -> Option<Vec<u64>> {
        value
            .split(['-', '+'])
            .next()?
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    };
    matches!(
        (parse(recorded), parse(env!("CARGO_PKG_VERSION"))),
        (Some(old), Some(new)) if old < new
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn migration_progress(store: &ProgressStore) -> SetupProgress {
        let mut progress = store
            .new_progress("usage-monitor-enabled".into(), json!({}))
            .unwrap();
        progress.legacy_migration = Some(super::super::LegacyMigration {
            migration_id: hive_core::sha256_digest(b"legacy selection"),
            monitor_choice: crate::usage_monitor::SavedMonitorChoice {
                configured: false,
                enabled: false,
                config_digest: "absent".into(),
            },
            from_schema: 1,
            questions: vec!["usage-monitor-enabled".into(), "usage-warnings".into()],
        });
        progress.phase = ProgressPhase::Applying;
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        progress
    }

    #[test]
    fn migration_summary_survives_completion_and_later_choices_but_rejects_changed_metadata() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = migration_progress(&store);
        let receipt_path = root.path().join(path(&progress.operation_id).unwrap());
        let original = fs::read(&receipt_path).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(
            record["migration"],
            json!({"migration_id":progress.legacy_migration.as_ref().unwrap().migration_id,
            "from_schema":1,"to_schema":3,"policy_version":env!("CARGO_PKG_VERSION")})
        );
        for (key, value) in [
            ("migration_id", json!(hive_core::sha256_digest(b"other"))),
            ("from_schema", json!(2)),
            ("to_schema", json!(1)),
            ("policy_version", json!("0.13.1")),
        ] {
            let mut altered = record.clone();
            altered["migration"][key] = value;
            let bytes = serde_json::to_vec(&altered).unwrap();
            fs::write(&receipt_path, &bytes).unwrap();
            assert!(store.record_failure(&progress).is_err());
            assert!(store.projection_binding(&progress, None).is_err());
            assert!(store.record_completion(&progress).is_err());
            assert_eq!(fs::read(&receipt_path).unwrap(), bytes);
        }
        fs::write(&receipt_path, &original).unwrap();
        store.record_completion(&progress).unwrap();
        let finished: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        assert_eq!(finished["migration"], record["migration"]);
        assert!(finished["after_digest"].as_str().is_some());
        assert_eq!(finished["phase"], "complete");
        let later = applying(&store, "later user choice");
        store.record_completion(&later).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(&receipt_path).unwrap()).unwrap(),
            finished
        );
    }

    #[test]
    fn older_migration_receipts_without_summary_keep_their_existing_recovery_contract() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = migration_progress(&store);
        let receipt_path = root.path().join(path(&progress.operation_id).unwrap());
        let mut old: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("migration");
        fs::write(&receipt_path, serde_json::to_vec(&old).unwrap()).unwrap();
        store
            .require_applying(&progress.operation_id, &progress.answers)
            .unwrap();
        store.record_failure(&progress).unwrap();
        store.record_completion(&progress).unwrap();
        store.record_completion(&progress).unwrap();
        let finished: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        assert!(finished.get("migration").is_none());
        assert_eq!(finished["phase"], "complete");
    }

    fn applying(store: &ProgressStore, text: &str) -> SetupProgress {
        let snapshot = store.load().unwrap();
        let mut progress = store
            .new_progress(
                "persona".into(),
                json!({"persona":{"custom_description":text}}),
            )
            .unwrap();
        progress.phase = ProgressPhase::Applying;
        store.save(&snapshot, &progress).unwrap();
        store.record_applying(&progress).unwrap();
        progress
    }

    #[test]
    fn completion_keeps_hashes_and_removes_free_form_answers_from_progress() {
        let root = crate::test_tempdir();
        let legacy = root.path().join(super::super::LEGACY_PROGRESS);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(
            &legacy,
            "schema_version: 1\nstep: persona\nanswers:\n  interface_language: ko\n",
        )
        .unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = applying(&store, "private preference body");
        let receipt_path = root.path().join(path(&progress.operation_id).unwrap());
        let before = fs::read_to_string(&receipt_path).unwrap();
        assert!(!before.contains("private preference body"));
        assert!(before.contains("applying"));
        store.record_completion(&progress).unwrap();
        let completed = store.load().unwrap().progress.unwrap();
        assert_eq!(completed.answers, json!({}));
        assert_eq!(completed.phase, ProgressPhase::Complete);
        assert!(!legacy.exists());
        assert!(!fs::read_to_string(root.path().join(&store.relative))
            .unwrap()
            .contains("private preference body"));
        let receipt: Receipt = serde_json::from_slice(&fs::read(receipt_path).unwrap()).unwrap();
        assert_eq!(receipt.phase, ProgressPhase::Complete);
        assert_eq!(receipt.after_digest, Some(store.base_config_digest.clone()));
        assert!(receipt.completed_at_unix_nanos.is_some());
    }

    #[test]
    fn retention_keeps_one_hundred_per_scope_and_never_removes_incomplete_or_foreign_records() {
        let root = crate::test_tempdir();
        let project = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let other = ProgressStore::open(root.path(), Some(project.path())).unwrap();
        let other_progress = applying(&other, "other");
        other.record_completion(&other_progress).unwrap();
        let incomplete = applying(&store, "unfinished");
        store.record_failure(&incomplete).unwrap();
        let foreign = root.path().join(DIRECTORY).join("foreign.json");
        fs::write(&foreign, "foreign bytes").unwrap();
        let mut ids = Vec::new();
        for index in 0..102 {
            let progress = applying(&store, &format!("choice {index}"));
            store.record_completion(&progress).unwrap();
            ids.push(progress.operation_id);
        }
        for (index, id) in ids.iter().enumerate() {
            assert_eq!(root.path().join(path(id).unwrap()).exists(), index >= 2);
        }
        assert!(root
            .path()
            .join(path(&incomplete.operation_id).unwrap())
            .exists());
        assert!(root
            .path()
            .join(path(&other_progress.operation_id).unwrap())
            .exists());
        assert_eq!(fs::read_to_string(foreign).unwrap(), "foreign bytes");
        assert_eq!(
            fs::read_dir(root.path().join(DIRECTORY)).unwrap().count(),
            103
        );
    }

    #[test]
    fn another_operation_cannot_finish_or_replace_the_current_receipt() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = applying(&store, "first");
        let path = root.path().join(path(&progress.operation_id).unwrap());
        let bytes = fs::read(&path).unwrap();
        let mut changed = progress.clone();
        changed.answers = json!({"interface_language":"en"});
        assert!(store.record_applying(&changed).is_err());
        assert!(store.record_completion(&changed).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn edited_execution_metadata_cannot_resume_apply_projection_or_completion() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = store
            .new_progress("usage-monitor-enabled".into(), json!({}))
            .unwrap();
        progress.legacy_migration = Some(super::super::LegacyMigration {
            migration_id: hive_core::sha256_digest(b"migration"),
            monitor_choice: crate::usage_monitor::SavedMonitorChoice {
                configured: true,
                enabled: true,
                config_digest: hive_core::sha256_digest(b"monitor"),
            },
            from_schema: 1,
            questions: vec!["usage-monitor-enabled".into(), "usage-warnings".into()],
        });
        progress.phase = ProgressPhase::Applying;
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        let receipt_path = root.path().join(path(&progress.operation_id).unwrap());
        let receipt = fs::read(&receipt_path).unwrap();
        for (pointer, value) in [
            ("/legacy_migration/monitor_choice/enabled", json!(false)),
            (
                "/legacy_migration/monitor_choice/config_digest",
                json!(hive_core::sha256_digest(b"other")),
            ),
            ("/legacy_migration/from_schema", json!(2)),
            ("/legacy_migration/questions", json!([])),
            (
                "/legacy_migration/migration_id",
                json!(hive_core::sha256_digest(b"other")),
            ),
            ("/legacy_migration", serde_json::Value::Null),
            ("/step", json!("usage-warnings")),
        ] {
            let mut altered = serde_json::to_value(&progress).unwrap();
            *altered.pointer_mut(pointer).unwrap() = value;
            let changed: SetupProgress = serde_json::from_value(altered).unwrap();
            store.save(&store.load().unwrap(), &changed).unwrap();
            assert!(
                store
                    .require_applying(&changed.operation_id, &changed.answers)
                    .is_err(),
                "{pointer}"
            );
            assert!(store.record_failure(&changed).is_err(), "{pointer}");
            assert!(
                store.projection_binding(&changed, None).is_err(),
                "{pointer}"
            );
            assert!(store.record_completion(&changed).is_err(), "{pointer}");
            assert_eq!(fs::read(&receipt_path).unwrap(), receipt);
        }
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_failure(&progress).unwrap();
        store.record_applying(&progress).unwrap();
        store.record_completion(&progress).unwrap();
        store.record_completion(&progress).unwrap();
    }

    #[test]
    fn missing_intent_or_different_product_cannot_authorize_recovery() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = applying(&store, "same answers");
        let receipt_path = root.path().join(path(&progress.operation_id).unwrap());
        let receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        for field in ["intent_digest", "product_version"] {
            let mut changed = receipt.clone();
            if field == "intent_digest" {
                changed.as_object_mut().unwrap().remove(field);
            } else {
                changed[field] = json!("0.0.0");
            }
            let bytes = serde_json::to_vec(&changed).unwrap();
            fs::write(&receipt_path, &bytes).unwrap();
            assert!(store.record_applying(&progress).is_err());
            assert!(store.projection_binding(&progress, None).is_err());
            assert!(store.record_completion(&progress).is_err());
            assert_eq!(fs::read(&receipt_path).unwrap(), bytes);
        }
    }
}
