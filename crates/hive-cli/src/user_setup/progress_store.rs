//! Resume data lives in the user root and is bound to one explicit setup target.

use super::{parse_progress_file, SetupError, MAX_USER_SETUP_BYTES, USER_SETUP_RELATIVE};
use crate::user_install::{
    open_canonical_user_root_for_setup, read_user_setup_file, replace_user_setup_file,
};
use cap_fs_ext::MetadataExt as CapMetadataExt;
use cap_std::fs::Dir;
use hive_core::{preferences::PreferenceScope, sha256_digest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

mod abandon;
mod history;
pub(crate) use history::{preflight, take_unread};
mod monitor_review;
mod questions;
mod state_io;
pub(super) use abandon::unconfirmed;
pub(super) use questions::QuestionBinding;

const LEGACY_PROGRESS: &str = ".hive/config/user-setup-progress.yml";
const CLEAR_REASON: &str = "setup progress cleared";
pub(crate) const USER_PROGRESS: &str = ".hive/config/setup-progress/user.yml";
const QUESTION_REVISION: u32 = 1;

/// The setup target a record belongs to. `target_id` is derived from `scope` and
/// `path_digest` only (upgrade contract U5): device and inode numbers change after an
/// operating system update or a restore, so they are never stored. A record written by an
/// earlier version with such a `target_id` is re-bound on read when its scope and path match.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "StoredBinding")]
pub(super) struct TargetBinding {
    pub scope: PreferenceScope,
    pub target_id: String,
    pub path_digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBinding {
    scope: PreferenceScope,
    #[allow(dead_code)]
    target_id: String,
    path_digest: String,
}

impl From<StoredBinding> for TargetBinding {
    fn from(stored: StoredBinding) -> Self {
        Self::new(stored.scope, stored.path_digest)
    }
}

impl TargetBinding {
    fn new(scope: PreferenceScope, path_digest: String) -> Self {
        Self {
            scope,
            target_id: sha256_digest(format!("setup-target-v2:{scope:?}:{path_digest}").as_bytes()),
            path_digest,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ProgressPhase {
    AwaitingAnswers,
    Previewed,
    Applying,
    RecoverableFailure,
    Complete,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetupProgress {
    pub schema_version: u32,
    pub answer_schema_version: u32,
    pub question_revision: u32,
    pub catalog_digest: String,
    pub binding: TargetBinding,
    pub base_config_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_config_mode: Option<u32>,
    pub operation_id: String,
    pub phase: ProgressPhase,
    pub step: String,
    pub answers: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_section: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub answered_questions: std::collections::BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_migration: Option<LegacyMigration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub update_hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub question_bindings: std::collections::BTreeMap<String, QuestionBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_context: Option<ProjectContext>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub reconfigure_roles: std::collections::BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_approval_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extras_draft: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extras_approval_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_rebuild_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_stop: Option<crate::usage_monitor::SavedMonitorChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_start: Option<super::setup_engine::monitor_start::Approval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_choice: Option<super::setup_engine::vector_choice::Selection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_deactivations: Vec<crate::user_install::deactivation::Plan>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectContext {
    pub global_digest: String,
    pub plan_digest: String,
    pub capabilities: Value,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LegacyMigration {
    pub migration_id: String,
    pub monitor_choice: crate::usage_monitor::SavedMonitorChoice,
    #[serde(default = "legacy_schema")]
    pub from_schema: u32,
    #[serde(default = "legacy_questions")]
    pub questions: Vec<String>,
}

const fn legacy_schema() -> u32 {
    1
}
fn legacy_questions() -> Vec<String> {
    vec!["usage-monitor-enabled".into(), "usage-warnings".into()]
}

pub(super) struct ProgressSnapshot {
    pub progress: Option<SetupProgress>,
    expected: Option<Vec<u8>>,
    legacy: Option<Vec<u8>>,
    /// Damaged progress that this load set aside instead of stopping (OV170-088).
    pub quarantined: Vec<crate::user_install::backup::Quarantined>,
}

#[derive(Debug)]
pub(super) struct ProgressStore {
    root: Dir,
    root_path: PathBuf,
    config_root: Dir,
    config_path: PathBuf,
    config_relative: PathBuf,
    pub binding: TargetBinding,
    pub relative: PathBuf,
    base_config_digest: String,
    base_config_mode: Option<u32>,
    catalog_digest: String,
    /// Derived files set aside during this store's life (OV170-088); `load()` reports them.
    set_aside: std::cell::RefCell<Vec<crate::user_install::backup::Quarantined>>,
}

/// Progress an earlier Hive left keeps its answers under the current names (OV170-255).
fn use_current_names(scope: PreferenceScope, progress: &mut SetupProgress) {
    use hive_core::usage_name_migration as names;
    if scope == PreferenceScope::Project {
        names::project_answers(&mut progress.answers);
        return;
    }
    names::user_setup(&mut progress.answers);
    progress.step = names::question_id(&progress.step).to_owned();
    progress.answered_questions = std::mem::take(&mut progress.answered_questions)
        .into_iter()
        .map(|(id, revision)| (names::question_id(&id).to_owned(), revision))
        .collect();
    progress.question_bindings = std::mem::take(&mut progress.question_bindings)
        .into_iter()
        .map(|(id, mut binding)| {
            binding.key = names::settings_pointer(&binding.key);
            (names::question_id(&id).to_owned(), binding)
        })
        .collect();
    if let Some(migration) = &mut progress.legacy_migration {
        for id in &mut migration.questions {
            *id = names::question_id(id).to_owned();
        }
        if migration.from_schema == 2 {
            migration.from_schema = super::USER_SETUP_VERSION;
        }
    }
}

impl ProgressStore {
    pub fn user_root_path(&self) -> &Path {
        &self.root_path
    }

    pub fn open(user_root: &Path, target: Option<&Path>) -> Result<Self, SetupError> {
        let (user_path, root) =
            open_canonical_user_root_for_setup(user_root).map_err(SetupError::Conflict)?;
        let (scope, path, config_root, config_relative) = if let Some(target) = target {
            hive_core::ensure_consumer_target(target)
                .map_err(|error| SetupError::Input(error.to_string()))?;
            let (path, project) =
                open_canonical_user_root_for_setup(target).map_err(SetupError::Conflict)?;
            (
                PreferenceScope::Project,
                path,
                project,
                PathBuf::from(".hive/setup-answers.yml"),
            )
        } else {
            let config_root = root.try_clone().map_err(|error| {
                SetupError::Internal(format!("cannot retain setup root: {error}"))
            })?;
            (
                PreferenceScope::User,
                user_path.clone(),
                config_root,
                PathBuf::from(USER_SETUP_RELATIVE),
            )
        };
        let base = read_user_setup_file(&config_root, &config_relative, MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?;
        let base_config_mode = if base.is_some() {
            crate::user_install::host_policy_mode(&config_root, &config_relative)
                .map_err(SetupError::Conflict)?
        } else {
            None
        };
        // Canonical path bytes avoid lossy display strings and contain no persisted private path.
        let path_digest = sha256_digest(path.as_os_str().as_encoded_bytes());
        let relative = match scope {
            PreferenceScope::User => PathBuf::from(USER_PROGRESS),
            PreferenceScope::Project => Path::new(".hive/config/setup-progress/projects")
                .join(format!("{}.yml", &path_digest[7..])),
        };
        Ok(Self {
            root,
            root_path: user_path,
            config_root,
            config_path: path,
            config_relative,
            binding: TargetBinding::new(scope, path_digest),
            relative,
            base_config_digest: optional_digest(base.as_deref()),
            base_config_mode,
            catalog_digest: catalog_digest(scope),
            set_aside: std::cell::RefCell::new(Vec::new()),
        })
    }

    /// Progress is derived state (upgrade contract U4): a record that cannot be read, has
    /// another schema, or belongs to another target is backed up, moved to
    /// `.hive/quarantine/`, and reported in `quarantined`; setup then starts fresh.
    pub fn load(&self) -> Result<ProgressSnapshot, SetupError> {
        self.verify_directory_binding()?;
        let mut expected = self.read(&self.relative)?;
        let mut legacy = if self.binding.scope == PreferenceScope::User {
            self.read(Path::new(LEGACY_PROGRESS))?
        } else {
            None
        };
        let mut quarantined = self.set_aside.take();
        let mut progress = None;
        if let Some(bytes) = &expected {
            match self.parse_scoped(bytes) {
                Ok(parsed) => progress = Some(parsed),
                Err((field, reason)) => {
                    quarantined.extend(self.quarantine(&self.relative, field, &reason)?);
                    expected = None;
                }
            }
        }
        if let Some(bytes) = &legacy {
            match parse_progress_file(bytes) {
                // Read compatibility only: the predecessor is retained until an explicit clear.
                Ok(old) if progress.is_none() && expected.is_none() => {
                    progress = Some(self.new_progress(old.step, old.answers)?);
                }
                Ok(_) => {}
                // A damaged predecessor is set aside even beside a current record: a later
                // clear validates the bytes it replaces and would stop on them.
                Err(error) => {
                    quarantined.extend(self.quarantine(
                        Path::new(LEGACY_PROGRESS),
                        "document",
                        error.message(),
                    )?);
                    legacy = None;
                }
            }
        }
        Ok(ProgressSnapshot {
            progress,
            expected,
            legacy,
            quarantined,
        })
    }

    /// Saved answers for display choices such as the interface language. Read-only: it never
    /// quarantines or fails, so choosing a language cannot change state.
    pub fn peek_answers(&self) -> Option<Value> {
        // The published file only: an interrupted write is never recovered or set aside here.
        let read = |path: &Path| {
            read_user_setup_file(&self.root, path, MAX_USER_SETUP_BYTES)
                .ok()
                .flatten()
        };
        if let Some(bytes) = read(&self.relative) {
            return self
                .parse_scoped(&bytes)
                .ok()
                .map(|progress| progress.answers);
        }
        if self.binding.scope != PreferenceScope::User {
            return None;
        }
        let bytes = read(Path::new(LEGACY_PROGRESS))?;
        parse_progress_file(&bytes).ok().map(|old| old.answers)
    }

    fn parse_scoped(&self, bytes: &[u8]) -> Result<SetupProgress, (&'static str, String)> {
        let mut progress: SetupProgress = serde_yaml::from_slice(bytes).map_err(|error| {
            (
                "document",
                format!("invalid scoped setup progress: {error}"),
            )
        })?;
        use_current_names(self.binding.scope, &mut progress);
        if let Some(field) = self.mismatched_field(&progress) {
            return Err((
                field,
                format!("setup progress field `{field}` does not match this target or version"),
            ));
        }
        self.validate(&progress)
            .map_err(|error| ("content", error.message().to_owned()))?;
        Ok(progress)
    }

    /// The first stored field that disagrees with this target and product.
    fn mismatched_field(&self, progress: &SetupProgress) -> Option<&'static str> {
        [
            ("schema_version", progress.schema_version != 2),
            ("answer_schema_version", progress.answer_schema_version != 2),
            ("question_revision", progress.question_revision == 0),
            (
                "binding.scope",
                progress.binding.scope != self.binding.scope,
            ),
            (
                "binding.path_digest",
                progress.binding.path_digest != self.binding.path_digest,
            ),
            ("catalog_digest", !valid_hash(&progress.catalog_digest)),
            (
                "base_config_digest",
                !valid_hash(&progress.base_config_digest),
            ),
            (
                "operation_id",
                progress.operation_id.len() != 64
                    || !progress
                        .operation_id
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit()),
            ),
            (
                "base_config_mode",
                progress.base_config_mode.is_some_and(|mode| mode > 0o7777),
            ),
            (
                "setup_mode",
                progress
                    .setup_mode
                    .as_deref()
                    .is_some_and(|mode| !matches!(mode, "expedited" | "custom")),
            ),
        ]
        .into_iter()
        .find_map(|(field, differs)| differs.then_some(field))
    }

    /// Remember derived files set aside outside `load()` so the next load reports them.
    fn remember_set_aside(&self, items: Vec<crate::user_install::backup::Quarantined>) {
        self.set_aside.borrow_mut().extend(items);
    }

    fn quarantine(
        &self,
        relative: &Path,
        field: &str,
        reason: &str,
    ) -> Result<Option<crate::user_install::backup::Quarantined>, SetupError> {
        let _lease =
            crate::user_install::lock_setup_state(&self.root, &self.binding.target_id[7..])
                .map_err(SetupError::Conflict)?;
        crate::user_install::backup::quarantine(&self.root, relative, field, reason)
            .map_err(SetupError::Conflict)
    }

    /// `hive setup --progress clear`: back up and remove this target's progress without
    /// reading or validating it, so damaged progress can always be cleared (upgrade contract
    /// U8). Returns the backup folder and the removed paths.
    pub fn clear_unchecked(&self) -> Result<(Option<String>, Vec<String>), SetupError> {
        self.verify_directory_binding()?;
        let _lease =
            crate::user_install::lock_setup_state(&self.root, &self.binding.target_id[7..])
                .map_err(SetupError::Conflict)?;
        let mut paths = vec![self.relative.clone()];
        if self.binding.scope == PreferenceScope::User {
            // Clear the fallback too, so a successful clear cannot resurrect old answers.
            paths.insert(0, PathBuf::from(LEGACY_PROGRESS));
        }
        // An interrupted write keeps the old bytes in its claim and write record; a later read
        // would restore the cleared progress from them, so they are set aside too (U4, U8).
        self.reset_interrupted_write(CLEAR_REASON)?;
        for path in &paths {
            let moved =
                crate::user_install::quarantine_setup_write_claim(&self.root, path, CLEAR_REASON)
                    .map_err(SetupError::Conflict)?;
            self.remember_set_aside(moved);
        }
        crate::user_install::backup::backup_then_remove(&self.root, "setup-progress-clear", &paths)
            .map_err(SetupError::Conflict)
    }

    pub fn new_progress(&self, step: String, answers: Value) -> Result<SetupProgress, SetupError> {
        let mut nonce = [0_u8; 16];
        getrandom::fill(&mut nonce).map_err(|error| {
            SetupError::Internal(format!("cannot identify setup operation: {error}"))
        })?;
        let operation_id = sha256_digest(&nonce)[7..].to_owned();
        let progress = SetupProgress {
            schema_version: 2,
            answer_schema_version: 2,
            question_revision: QUESTION_REVISION,
            catalog_digest: self.catalog_digest.clone(),
            binding: self.binding.clone(),
            base_config_digest: self.base_config_digest.clone(),
            base_config_mode: self.base_config_mode,
            operation_id,
            phase: ProgressPhase::AwaitingAnswers,
            step,
            answers,
            setup_mode: None,
            selected_section: None,
            answered_questions: std::collections::BTreeMap::new(),
            legacy_migration: None,
            update_hosts: Vec::new(),
            question_bindings: questions::capture(self.binding.scope)?,
            project_context: None,
            reconfigure_roles: std::collections::BTreeSet::new(),
            role_approval_digest: None,
            extras_draft: None,
            extras_approval_digest: None,
            index_rebuild_scope: None,
            monitor_stop: None,
            monitor_start: None,
            vector_choice: None,
            host_deactivations: Vec::new(),
        };
        self.validate(&progress)?;
        Ok(progress)
    }

    pub fn save(
        &self,
        snapshot: &ProgressSnapshot,
        progress: &SetupProgress,
    ) -> Result<ProgressSnapshot, SetupError> {
        self.verify_directory_binding()?;
        self.validate(progress)?;
        let current = read_user_setup_file(
            &self.config_root,
            &self.config_relative,
            MAX_USER_SETUP_BYTES,
        )
        .map_err(SetupError::Conflict)?;
        if progress.base_config_digest != self.base_config_digest
            || progress.base_config_mode != self.base_config_mode
            || progress.base_config_digest != optional_digest(current.as_deref())
            || progress.catalog_digest != self.catalog_digest
            || progress.question_revision != QUESTION_REVISION
        {
            return Err(SetupError::Conflict(
                "setup inputs or questions changed; inspect pending answers before resuming"
                    .to_owned(),
            ));
        }
        let desired = serde_yaml::to_string(progress).map_err(|error| {
            SetupError::Internal(format!("cannot serialize setup progress: {error}"))
        })?;
        if desired.len() > usize::try_from(MAX_USER_SETUP_BYTES).unwrap_or(usize::MAX) {
            return Err(SetupError::Input(
                "setup progress exceeds the size limit".to_owned(),
            ));
        }
        self.write_state(
            &self.relative,
            snapshot.expected.as_deref(),
            Some(desired.as_bytes()),
        )?;
        Ok(ProgressSnapshot {
            progress: Some(progress.clone()),
            expected: Some(desired.into_bytes()),
            legacy: snapshot.legacy.clone(),
            quarantined: Vec::new(),
        })
    }

    pub fn clear(&self, snapshot: &ProgressSnapshot) -> Result<Vec<String>, SetupError> {
        self.verify_directory_binding()?;
        let mut changed = Vec::new();
        // Clear the fallback first, so a successful clear cannot resurrect old answers.
        if let Some(bytes) = &snapshot.legacy {
            self.write_state(Path::new(LEGACY_PROGRESS), Some(bytes), None)?;
            changed.push(LEGACY_PROGRESS.to_owned());
        }
        if let Some(bytes) = &snapshot.expected {
            self.write_state(&self.relative, Some(bytes), None)?;
            changed.push(self.relative.to_string_lossy().into_owned());
        }
        Ok(changed)
    }

    pub fn resume_ready(&self, progress: &SetupProgress) -> bool {
        progress.base_config_digest == self.base_config_digest
            && progress.base_config_mode == self.base_config_mode
            && progress.catalog_digest == self.catalog_digest
            && progress.question_revision == QUESTION_REVISION
    }

    pub fn matches_config(&self, bytes: Option<&[u8]>) -> bool {
        self.base_config_digest == optional_digest(bytes)
    }

    pub fn record_completion(&self, prior: &SetupProgress) -> Result<(), SetupError> {
        self.recover_pending_state()?;
        if prior.catalog_digest != self.catalog_digest
            || prior.question_revision != QUESTION_REVISION
        {
            return Err(SetupError::Conflict(
                "setup questions changed before completion".into(),
            ));
        }
        let snapshot = self.load()?;
        if snapshot.progress.as_ref().is_some_and(|current| {
            current.phase == ProgressPhase::Complete
                && current.operation_id == prior.operation_id
                && self.resume_ready(current)
        }) {
            // A worker may have durably completed before its parent receives the reply.
            return history::confirm_completion(self, prior);
        }
        if snapshot.progress.as_ref() != Some(prior) {
            return Err(SetupError::Conflict(
                "setup progress changed before recording completion".to_owned(),
            ));
        }
        let mut complete = prior.clone();
        super::projection_journal::cleanup(
            &self.root,
            prior,
            self.projection_binding(prior, None)?.as_deref(),
        )?;
        #[cfg(debug_assertions)]
        if self.binding.scope == PreferenceScope::Project
            && std::env::var("HIVE_PROJECT_SETUP_INTERRUPT_AFTER").as_deref() == Ok("cleanup")
        {
            std::process::exit(87);
        }
        let backup = recovery_path(prior)?;
        if let Some(bytes) = self.read(&backup)? {
            if optional_digest(Some(&bytes)) != prior.base_config_digest {
                return Err(SetupError::Conflict("setup recovery backup changed".into()));
            }
            replace_user_setup_file(&self.root, &backup, Some(&bytes), None)
                .map_err(SetupError::Conflict)?;
        }
        if let Some(bytes) = &snapshot.legacy {
            self.write_state(Path::new(LEGACY_PROGRESS), Some(bytes), None)?;
        }
        history::record(self, prior, ProgressPhase::Complete)?;
        history::retain_completed(self, &prior.operation_id)?;
        complete
            .base_config_digest
            .clone_from(&self.base_config_digest);
        complete.base_config_mode = self.base_config_mode;
        complete.phase = ProgressPhase::Complete;
        // Completed progress is a resume receipt, not a second copy of free-form answers.
        complete.answers = serde_json::json!({});
        complete.project_context = None;
        complete.reconfigure_roles.clear();
        complete.role_approval_digest = None;
        complete.extras_draft = None;
        complete.extras_approval_digest = None;
        complete.index_rebuild_scope = None;
        complete.monitor_stop = None;
        complete.monitor_start = None;
        complete.answered_questions.clear();
        self.save(&snapshot, &complete).map(|_| ())
    }

    pub fn record_applying(&self, prior: &SetupProgress) -> Result<(), SetupError> {
        if self.load()?.progress.as_ref() != Some(prior) || !self.resume_ready(prior) {
            return Err(SetupError::Conflict(
                "setup changed before recording apply intent".to_owned(),
            ));
        }
        history::record(self, prior, ProgressPhase::Applying)
    }

    pub fn require_applying(
        &self,
        operation_id: &str,
        answers: &Value,
    ) -> Result<SetupProgress, SetupError> {
        let progress = self
            .load()?
            .progress
            .ok_or_else(|| SetupError::Conflict("setup apply has no saved operation".into()))?;
        if progress.operation_id != operation_id
            || progress.answers != *answers
            || progress.phase != ProgressPhase::Applying
            || !self.resume_ready(&progress)
        {
            return Err(SetupError::Conflict("setup apply operation changed".into()));
        }
        self.record_applying(&progress)?;
        Ok(progress)
    }

    pub fn record_failure(&self, prior: &SetupProgress) -> Result<(), SetupError> {
        history::record(self, prior, ProgressPhase::RecoverableFailure)
    }

    pub fn record_retired_failure(&self, prior: &SetupProgress) -> Result<(), SetupError> {
        history::record_retired_failure(self, prior)
    }

    pub fn projection_binding(
        &self,
        progress: &SetupProgress,
        desired: Option<&str>,
    ) -> Result<Option<String>, SetupError> {
        history::projection_binding(self, progress, desired)
    }

    /// A store that writes like an earlier product with another question catalog.
    #[cfg(test)]
    pub fn with_catalog_digest(mut self, digest: String) -> Self {
        self.catalog_digest = digest;
        self
    }

    pub fn questions_match(&self, progress: &SetupProgress) -> bool {
        progress.catalog_digest == self.catalog_digest
            && progress.question_revision == QUESTION_REVISION
    }

    /// The operation's lifecycle record exists but cannot be read for this target, so the
    /// operation can never complete. Such progress is retired instead of blocking (U4).
    pub fn lifecycle_damaged(&self, progress: &SetupProgress) -> bool {
        history::damaged(self, progress)
    }

    /// The unfinished operation was recorded by another build whose digests this build computes
    /// differently, so it can never resume here. Such progress is retired instead of blocking (U4).
    pub fn lifecycle_from_other_build(&self, progress: &SetupProgress) -> bool {
        history::left_by_other_build(self, progress)
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, SetupError> {
        if path == self.relative || path == Path::new(LEGACY_PROGRESS) {
            self.read_state(path, MAX_USER_SETUP_BYTES)
        } else {
            read_user_setup_file(&self.root, path, MAX_USER_SETUP_BYTES)
                .map_err(SetupError::Conflict)
        }
    }

    pub fn verify_journal_roots(&self, storage: &Dir, output: &Dir) -> Result<(), SetupError> {
        self.verify_directory_binding()?;
        if directory_identity(storage)? != directory_identity(&self.root)?
            || directory_identity(output)? != directory_identity(&self.config_root)?
        {
            return Err(SetupError::Conflict(
                "setup output belongs to another target".into(),
            ));
        }
        Ok(())
    }

    fn verify_directory_binding(&self) -> Result<(), SetupError> {
        for (path, pinned) in [
            (&self.root_path, &self.root),
            (&self.config_path, &self.config_root),
        ] {
            let (_, current) =
                open_canonical_user_root_for_setup(path).map_err(SetupError::Conflict)?;
            if directory_identity(&current)? != directory_identity(pinned)? {
                return Err(SetupError::Conflict(
                    "setup target directory changed; saved answers were preserved".into(),
                ));
            }
        }
        if self.binding.scope == PreferenceScope::Project {
            hive_core::ensure_consumer_target(&self.config_path)
                .map_err(|error| SetupError::Input(error.to_string()))?;
        }
        Ok(())
    }

    fn validate_operation_bindings(&self, progress: &SetupProgress) -> Result<(), SetupError> {
        if progress.monitor_stop.as_ref().is_some_and(|choice| {
            self.binding.scope != PreferenceScope::User
                || !choice.configured
                || !valid_hash(&choice.config_digest)
                || progress.legacy_migration.is_some()
        }) {
            return Err(SetupError::Verification(
                "invalid setup monitor stop binding".into(),
            ));
        }
        if progress.index_rebuild_scope.as_ref().is_some_and(|digest| {
            self.binding.scope != PreferenceScope::User
                || !valid_hash(digest)
                || progress.answers["wiki"]["enabled"] != true
        }) {
            return Err(SetupError::Verification(
                "index rebuild approval has an invalid scope".into(),
            ));
        }
        if progress.extras_draft.as_ref().is_some_and(|draft| {
            self.binding.scope != PreferenceScope::Project || super::progress_contains_secret(draft)
        }) {
            return Err(SetupError::Verification(
                "optional feature draft has an invalid scope or secret".into(),
            ));
        }
        if progress
            .extras_approval_digest
            .as_ref()
            .is_some_and(|digest| {
                self.binding.scope != PreferenceScope::Project || !valid_hash(digest)
            })
        {
            return Err(SetupError::Verification(
                "optional feature approval fingerprint is invalid".into(),
            ));
        }
        if progress.reconfigure_roles.is_empty() != progress.role_approval_digest.is_none()
            || progress
                .role_approval_digest
                .as_ref()
                .is_some_and(|digest| !valid_hash(digest))
        {
            return Err(SetupError::Verification(
                "role approval fingerprint is missing or invalid".into(),
            ));
        }
        if !progress.reconfigure_roles.is_empty()
            && (self.binding.scope != PreferenceScope::Project
                || progress.reconfigure_roles.iter().any(|id| {
                    !progress.answers["persistent_roles"]
                        .as_array()
                        .is_some_and(|roles| {
                            roles.iter().any(|role| role["role_id"] == id.as_str())
                        })
                }))
        {
            return Err(SetupError::Verification(
                "role approval does not match project answers".into(),
            ));
        }
        if let Some(context) = &progress.project_context {
            if self.binding.scope != PreferenceScope::Project
                || !valid_hash(&context.global_digest)
                || !valid_hash(&context.plan_digest)
            {
                return Err(SetupError::Verification(
                    "invalid project setup context scope".into(),
                ));
            }
            hive_core::run::CapabilityResolution::parse_json(
                &serde_json::to_vec(&context.capabilities)
                    .map_err(|error| SetupError::Internal(error.to_string()))?,
            )
            .map_err(|error| SetupError::Verification(error.to_string()))?;
        }
        Ok(())
    }

    fn validate(&self, progress: &SetupProgress) -> Result<(), SetupError> {
        super::setup_engine::validate_update_hosts(progress)?;
        super::setup_engine::monitor_start::validate(self.binding.scope, progress)?;
        questions::validate_bindings(&progress.question_bindings)?;
        self.validate_operation_bindings(progress)?;
        if progress.legacy_migration.as_ref().is_some_and(|migration| {
            self.binding.scope != PreferenceScope::User
                || !(1..=super::USER_SETUP_VERSION).contains(&migration.from_schema)
                || migration
                    .questions
                    .iter()
                    .any(|id| !matches!(id.as_str(), "usage-monitor-enabled" | "usage-warnings"))
                || !valid_hash(&migration.migration_id)
                || (migration.monitor_choice.enabled && !migration.monitor_choice.configured)
                || (migration.monitor_choice.config_digest != "absent"
                    && !valid_hash(&migration.monitor_choice.config_digest))
        }) {
            return Err(SetupError::Verification(
                "invalid legacy setup binding".into(),
            ));
        }
        if progress.schema_version != 2
            || progress.base_config_mode.is_some_and(|mode| mode > 0o7777)
            || progress.answer_schema_version != 2
            || progress.question_revision == 0
            || progress
                .setup_mode
                .as_deref()
                .is_some_and(|mode| !matches!(mode, "expedited" | "custom"))
            || progress.binding != self.binding
            || !valid_hash(&progress.catalog_digest)
            || !valid_hash(&progress.base_config_digest)
            || progress.operation_id.len() != 64
            || !progress
                .operation_id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            let field = self.mismatched_field(progress).unwrap_or("binding");
            return Err(SetupError::Verification(format!(
                "setup progress field `{field}` does not match this target or version"
            )));
        }
        super::validate_progress_step(&progress.step)?;
        if let Some(section) = &progress.selected_section {
            super::validate_progress_step(section)?;
        }
        for (question, revision) in &progress.answered_questions {
            super::validate_progress_step(question)?;
            if *revision == 0 {
                return Err(SetupError::Verification(
                    "invalid answered question revision".to_owned(),
                ));
            }
        }
        super::validate_progress_answers_for_scope(&progress.answers, self.binding.scope)
    }
}

/// Same-run check only (upgrade contract U5): compares an opened directory with a reopened
/// one inside one command. Never stored.
fn directory_identity(directory: &Dir) -> Result<(u64, u64), SetupError> {
    let metadata = directory
        .dir_metadata()
        .map_err(|error| SetupError::Conflict(error.to_string()))?;
    Ok((
        CapMetadataExt::dev(&metadata),
        CapMetadataExt::ino(&metadata),
    ))
}

pub(super) fn recovery_path(progress: &SetupProgress) -> Result<PathBuf, SetupError> {
    if progress.operation_id.len() != 64
        || !progress
            .operation_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(SetupError::Verification(
            "invalid recovery operation".into(),
        ));
    }
    Ok(Path::new(".hive/config/setup-progress/recovery")
        .join(format!("{}.yml", progress.operation_id)))
}

pub(super) fn optional_digest(bytes: Option<&[u8]>) -> String {
    // Absence and a present empty file have distinct fingerprints.
    let mut tagged = vec![u8::from(bytes.is_some())];
    tagged.extend_from_slice(bytes.unwrap_or_default());
    sha256_digest(&tagged)
}

pub(super) fn prepare_config_backup(
    root: &Dir,
    progress: &SetupProgress,
    expected: Option<&[u8]>,
) -> Result<(), SetupError> {
    let current = read_user_setup_file(root, Path::new(USER_SETUP_RELATIVE), MAX_USER_SETUP_BYTES)
        .map_err(SetupError::Conflict)?;
    if current.as_deref() != expected {
        return Err(SetupError::Conflict(
            "settings changed before backup".into(),
        ));
    }
    validate_config_snapshot(root, progress, current.as_deref())?;
    let relative = recovery_path(progress)?;
    if let Some(backup) =
        read_user_setup_file(root, &relative, MAX_USER_SETUP_BYTES).map_err(SetupError::Conflict)?
    {
        if optional_digest(Some(&backup)) != progress.base_config_digest {
            return Err(SetupError::Conflict("setup recovery backup changed".into()));
        }
    } else {
        if optional_digest(expected) != progress.base_config_digest {
            return Err(SetupError::Conflict("setup original is unavailable".into()));
        }
        if let Some(bytes) = expected {
            crate::user_install::replace_host_policy_file(root, &relative, None, Some(bytes), None)
                .map_err(SetupError::Conflict)?;
        }
    }
    validate_config_snapshot(root, progress, current.as_deref())
}

pub(super) fn recover_config(
    root: &Dir,
    store: &ProgressStore,
    progress: &SetupProgress,
) -> Result<(), SetupError> {
    store.projection_binding(progress, None)?;
    let backup = read_user_setup_file(root, &recovery_path(progress)?, MAX_USER_SETUP_BYTES)
        .map_err(SetupError::Conflict)?
        .or(crate::user_install::retained_user_setup_original(
            root,
            Path::new(USER_SETUP_RELATIVE),
        )
        .map_err(SetupError::Conflict)?);
    let before = match backup {
        Some(bytes) if optional_digest(Some(&bytes)) == progress.base_config_digest => Some(bytes),
        Some(_) => return Err(SetupError::Conflict("setup recovery backup changed".into())),
        None if progress.base_config_digest == optional_digest(None) => None,
        None => {
            let current =
                read_user_setup_file(root, Path::new(USER_SETUP_RELATIVE), MAX_USER_SETUP_BYTES)
                    .map_err(SetupError::Conflict)?;
            if current.as_deref() == Some(candidate_config(progress)?.as_slice()) {
                // Only complete the published candidate. Unexpected retained prior bytes
                // are rejected when the original backup has already been cleaned up.
                crate::user_install::recover_user_setup_file(
                    root,
                    Path::new(USER_SETUP_RELATIVE),
                    "absent",
                    &sha256_digest(current.as_deref().expect("present candidate")),
                    progress.base_config_mode,
                )
                .map_err(SetupError::Conflict)?;
                return validate_config_snapshot(root, progress, current.as_deref());
            }
            if optional_digest(current.as_deref()) != progress.base_config_digest {
                return Err(SetupError::Conflict(
                    "setup original is unavailable for recovery".into(),
                ));
            }
            current
        }
    };
    let desired = candidate_config(progress)?;
    crate::user_install::recover_user_setup_file(
        root,
        Path::new(USER_SETUP_RELATIVE),
        &before
            .as_deref()
            .map_or_else(|| "absent".into(), sha256_digest),
        &sha256_digest(&desired),
        progress.base_config_mode,
    )
    .map_err(SetupError::Conflict)?;
    let current = read_user_setup_file(root, Path::new(USER_SETUP_RELATIVE), MAX_USER_SETUP_BYTES)
        .map_err(SetupError::Conflict)?;
    validate_config_snapshot(root, progress, current.as_deref())
}

fn candidate_config(progress: &SetupProgress) -> Result<Vec<u8>, SetupError> {
    let answers = serde_json::to_vec(&progress.answers)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    super::canonical_config(&super::parse_and_validate_config(&answers)?)
}

fn validate_config_snapshot(
    root: &Dir,
    progress: &SetupProgress,
    current: Option<&[u8]>,
) -> Result<(), SetupError> {
    let mode = if optional_digest(current) == progress.base_config_digest {
        progress.base_config_mode
    } else if current == Some(candidate_config(progress)?.as_slice()) {
        if cfg!(unix) {
            Some(0o644)
        } else {
            None
        }
    } else {
        return Err(SetupError::Conflict(
            "settings changed outside the interrupted operation".into(),
        ));
    };
    if current.is_some()
        && crate::user_install::host_policy_mode(root, Path::new(USER_SETUP_RELATIVE))
            .map_err(SetupError::Conflict)?
            != mode
    {
        return Err(SetupError::Conflict(
            "settings permissions changed after preview".into(),
        ));
    }
    Ok(())
}

fn catalog_digest(scope: PreferenceScope) -> String {
    let schema = match scope {
        PreferenceScope::User => super::USER_SETUP_SCHEMA,
        PreferenceScope::Project => include_str!("../../../../schemas/setup-answers.schema.json"),
    };
    sha256_digest(
        format!(
            "{schema}\n{}\n{}",
            super::USER_SETUP_CATALOG,
            super::setup_engine::QUESTIONS
        )
        .as_bytes(),
    )
}

fn valid_hash(value: &str) -> bool {
    value
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn config_fixture() -> (tempfile::TempDir, Dir, SetupProgress, Vec<u8>, Vec<u8>) {
        let root = crate::test_tempdir();
        let prior = serde_json::to_vec(&json!({"schema_version":1,"interface_language":"ko",
            "wiki":{"language":"ko"},"profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},
            "selected_hosts":["codex"],"skills":{"mode":"all"},"usage_monitor":{"enabled":true,"threshold_remaining_percent":5}})).unwrap();
        let path = root.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, &prior).unwrap();
        let mut config = super::super::parse_and_validate_installed_config(&prior).unwrap();
        config.schema_version = super::super::USER_SETUP_VERSION;
        config.usage_monitor.policy = Some(hive_core::preferences::UsageMonitorPolicy::default());
        config.usage_monitor.popup_enabled = Some(false);
        let desired = super::super::canonical_config(&config).unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = store
            .new_progress(
                "usage-monitor-enabled".into(),
                serde_json::to_value(config).unwrap(),
            )
            .unwrap();
        progress.phase = ProgressPhase::Applying;
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        let (_, cap) = open_canonical_user_root_for_setup(root.path()).unwrap();
        prepare_config_backup(&cap, &progress, Some(&prior)).unwrap();
        (root, cap, progress, prior, desired)
    }

    #[test]
    fn interrupted_config_claim_recovers_the_original_or_keeps_the_published_opt_out() {
        for published in [false, true] {
            let (root, cap, progress, prior, desired) = config_fixture();
            crate::user_install::interrupt_setup_replace(
                &cap,
                Path::new(USER_SETUP_RELATIVE),
                &prior,
                &desired,
                published,
            );
            let store = ProgressStore::open(root.path(), None).unwrap();
            recover_config(&cap, &store, &progress).unwrap();
            let current = fs::read(root.path().join(USER_SETUP_RELATIVE)).unwrap();
            assert_eq!(
                current,
                if published {
                    desired.clone()
                } else {
                    prior.clone()
                }
            );
            assert!(crate::user_install::retained_user_setup_original(
                &cap,
                Path::new(USER_SETUP_RELATIVE)
            )
            .unwrap()
            .is_none());
            prepare_config_backup(&cap, &progress, Some(&current)).unwrap();
        }
    }

    #[test]
    fn completion_cleanup_gap_does_not_require_reinstalling_valid_saved_settings() {
        let (root, cap, progress, prior, desired) = config_fixture();
        replace_user_setup_file(
            &cap,
            Path::new(USER_SETUP_RELATIVE),
            Some(&prior),
            Some(&desired),
        )
        .unwrap();
        let backup = recovery_path(&progress).unwrap();
        replace_user_setup_file(&cap, &backup, Some(&prior), None).unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        recover_config(&cap, &store, &progress).unwrap();
        store.record_completion(&progress).unwrap();
        assert_eq!(
            store.load().unwrap().progress.unwrap().phase,
            ProgressPhase::Complete
        );
        assert_eq!(
            fs::read(root.path().join(USER_SETUP_RELATIVE)).unwrap(),
            desired
        );
    }

    #[test]
    fn changed_config_backup_is_preserved_and_cannot_restore_a_claim() {
        let (root, cap, progress, prior, desired) = config_fixture();
        crate::user_install::interrupt_setup_replace(
            &cap,
            Path::new(USER_SETUP_RELATIVE),
            &prior,
            &desired,
            false,
        );
        let backup = root.path().join(recovery_path(&progress).unwrap());
        fs::write(&backup, b"external backup edit").unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert!(recover_config(&cap, &store, &progress).is_err());
        assert!(!root.path().join(USER_SETUP_RELATIVE).exists());
        assert_eq!(fs::read(backup).unwrap(), b"external backup edit");
        assert_eq!(
            crate::user_install::retained_user_setup_original(&cap, Path::new(USER_SETUP_RELATIVE))
                .unwrap(),
            Some(prior)
        );
    }

    #[cfg(unix)]
    #[test]
    fn chmod_after_preview_cannot_be_overwritten_by_setup_recovery() {
        use std::os::unix::fs::PermissionsExt;
        let (root, cap, progress, prior, _) = config_fixture();
        fs::set_permissions(
            root.path().join(USER_SETUP_RELATIVE),
            fs::Permissions::from_mode(0o400),
        )
        .unwrap();
        assert!(prepare_config_backup(&cap, &progress, Some(&prior)).is_err());
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert!(!store.resume_ready(&progress));
        assert!(recover_config(&cap, &store, &progress).is_err());
        assert_eq!(
            fs::metadata(root.path().join(USER_SETUP_RELATIVE))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o400
        );
    }

    fn save_answer(store: &ProgressStore, value: Value) -> SetupProgress {
        let snapshot = store.load().unwrap();
        let progress = store.new_progress("profile".to_owned(), value).unwrap();
        store.save(&snapshot, &progress).unwrap();
        progress
    }

    #[test]
    fn global_and_two_project_answers_have_separate_locations_and_bindings() {
        let root = crate::test_tempdir();
        let first = crate::test_tempdir();
        let second = crate::test_tempdir();
        let user = ProgressStore::open(root.path(), None).unwrap();
        let a = ProgressStore::open(root.path(), Some(first.path())).unwrap();
        let b = ProgressStore::open(root.path(), Some(second.path())).unwrap();
        let user_record = save_answer(&user, json!({"interface_language":"ko"}));
        let a_record = save_answer(&a, json!({"project_name":"A"}));
        let b_record = save_answer(&b, json!({"project_name":"B"}));
        for (store, expected) in [(&user, user_record), (&a, a_record), (&b, b_record)] {
            assert_eq!(store.load().unwrap().progress.unwrap(), expected);
            assert!(!store.relative.is_absolute());
        }
        assert!(!first.path().join(".hive").exists());
        assert!(!second.path().join(".hive").exists());
        assert!(!root.path().join(USER_SETUP_RELATIVE).exists());
    }

    #[test]
    fn concurrent_progress_saves_preserve_the_first_completed_answer() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        save_answer(&store, json!({"profile":"expedited"}));
        let first = store.load().unwrap();
        let second = store.load().unwrap();
        let mut a = first.progress.as_ref().unwrap().clone();
        a.answers = json!({"profile":"custom"});
        store.save(&first, &a).unwrap();
        let mut b = second.progress.as_ref().unwrap().clone();
        b.answers = json!({"profile":"expedited","interface_language":"en"});
        assert!(store.save(&second, &b).is_err());
        assert_eq!(store.load().unwrap().progress.unwrap(), a);
    }

    #[test]
    fn copied_or_moved_project_cannot_adopt_the_previous_progress() {
        let root = crate::test_tempdir();
        let projects = crate::test_tempdir();
        let original = projects.path().join("original");
        let moved = projects.path().join("moved");
        fs::create_dir(&original).unwrap();
        let a = ProgressStore::open(root.path(), Some(&original)).unwrap();
        save_answer(&a, json!({"project_name":"A"}));
        let a_relative = a.relative.clone();
        drop(a);
        fs::rename(&original, &moved).unwrap();
        let b = ProgressStore::open(root.path(), Some(&moved)).unwrap();
        assert!(b.load().unwrap().progress.is_none());
        fs::copy(root.path().join(&a_relative), root.path().join(&b.relative)).unwrap();
        // Progress is derived state: another target's record is set aside, not adopted.
        let snapshot = b.load().unwrap();
        assert!(snapshot.progress.is_none());
        assert_eq!(snapshot.quarantined.len(), 1);
        assert_eq!(snapshot.quarantined[0].field, "binding.path_digest");
        assert!(!root.path().join(&b.relative).exists());
        assert!(root.path().join(&a_relative).exists());
    }

    #[test]
    fn a_directory_recreated_at_the_same_project_path_rebinds_saved_answers() {
        let user = crate::test_tempdir();
        let projects = crate::test_tempdir();
        let path = projects.path().join("project");
        fs::create_dir(&path).unwrap();
        let store = ProgressStore::open(user.path(), Some(&path)).unwrap();
        let progress = save_answer(&store, json!({"project_name":"original"}));
        let snapshot = store.load().unwrap();
        let progress_path = user.path().join(&store.relative);
        let prior = fs::read(&progress_path).unwrap();
        let binding = store.binding.clone();
        #[cfg(windows)]
        {
            // Windows pins this directory against rename while the capability is open.
            assert_eq!(
                fs::rename(&path, projects.path().join("moved"))
                    .unwrap_err()
                    .raw_os_error(),
                Some(32)
            );
            assert_eq!(store.load().unwrap().progress, snapshot.progress);
            assert_eq!(snapshot.progress.as_ref(), Some(&progress));
            drop(store);
        }
        fs::rename(&path, projects.path().join("moved")).unwrap();
        fs::create_dir(&path).unwrap();
        #[cfg(not(windows))]
        {
            assert!(store.load().is_err());
            assert!(store.save(&snapshot, &progress).is_err());
            assert!(store.clear(&snapshot).is_err());
        }
        // Upgrade contract U5: a later run identifies the target by scope and path only.
        // Same-run replacement is still refused above.
        let replacement = ProgressStore::open(user.path(), Some(&path)).unwrap();
        assert_eq!(replacement.binding, binding);
        assert_eq!(replacement.load().unwrap().progress, Some(progress));
        assert_eq!(fs::read(&progress_path).unwrap(), prior);
        assert!(!path.join(".hive").exists());
    }

    #[test]
    fn user_progress_at_the_same_path_survives_a_recreated_user_root() {
        let parent = crate::test_tempdir();
        let path = parent.path().join("user");
        fs::create_dir(&path).unwrap();
        let store = ProgressStore::open(&path, None).unwrap();
        save_answer(&store, json!({"interface_language":"ko"}));
        let original = fs::read(path.join(USER_PROGRESS)).unwrap();
        #[cfg(windows)]
        {
            assert_eq!(
                fs::rename(&path, parent.path().join("prior-user"))
                    .unwrap_err()
                    .raw_os_error(),
                Some(32)
            );
            drop(store);
        }
        fs::rename(&path, parent.path().join("prior-user")).unwrap();
        fs::create_dir_all(path.join(".hive/config/setup-progress")).unwrap();
        fs::write(path.join(USER_PROGRESS), &original).unwrap();
        #[cfg(not(windows))]
        assert!(store.load().is_err());
        // Device and inode numbers are not identity (U5): the same path resumes.
        assert!(ProgressStore::open(&path, None)
            .unwrap()
            .load()
            .unwrap()
            .progress
            .is_some());
        assert_eq!(fs::read(path.join(USER_PROGRESS)).unwrap(), original);
    }

    #[test]
    fn a_record_with_an_old_device_bound_target_id_is_rebound_silently() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = save_answer(&store, json!({"interface_language":"ko"}));
        let path = root.path().join(&store.relative);
        let text = fs::read_to_string(&path).unwrap();
        let old_id = sha256_digest(b"user:digest:66306:1234567");
        fs::write(&path, text.replace(&store.binding.target_id, &old_id)).unwrap();
        let snapshot = store.load().unwrap();
        assert!(snapshot.quarantined.is_empty());
        assert_eq!(snapshot.progress.as_ref(), Some(&progress));
        store.save(&snapshot, &progress).unwrap();
        let rewritten = fs::read_to_string(&path).unwrap();
        assert!(rewritten.contains(&store.binding.target_id));
        assert!(!rewritten.contains(&old_id));
    }

    #[test]
    fn damaged_progress_is_backed_up_quarantined_and_cleared_without_validation() {
        for (bytes, field) in [
            ("not: a-progress-record\n", "document"),
            ("{{{ broken", "document"),
        ] {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let path = root.path().join(&store.relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            let snapshot = store.load().unwrap();
            assert!(snapshot.progress.is_none());
            let item = &snapshot.quarantined[0];
            assert_eq!(item.field, field);
            assert_eq!(item.path, ".hive/config/setup-progress/user.yml");
            assert!(item.backup.starts_with("hive-backups/"), "{}", item.backup);
            assert!(item.moved_to.starts_with(".hive/quarantine/"));
            assert_eq!(
                fs::read_to_string(
                    root.path()
                        .join(&item.backup)
                        .join("files/.hive/config/setup-progress/user.yml")
                )
                .unwrap(),
                bytes
            );
            assert_eq!(
                fs::read_to_string(root.path().join(&item.moved_to)).unwrap(),
                bytes
            );
            assert!(!path.exists());

            // Clear never validates: damaged bytes are backed up and removed.
            fs::write(&path, bytes).unwrap();
            let (backup, removed) = store.clear_unchecked().unwrap();
            assert_eq!(removed, vec![".hive/config/setup-progress/user.yml"]);
            let backup = backup.unwrap();
            assert_eq!(
                fs::read_to_string(
                    root.path()
                        .join(backup)
                        .join("files/.hive/config/setup-progress/user.yml")
                )
                .unwrap(),
                bytes
            );
            assert!(!path.exists());
            assert_eq!(store.clear_unchecked().unwrap(), (None, Vec::new()));
        }
    }

    #[test]
    fn a_progress_record_from_another_scope_names_the_mismatched_field() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        save_answer(&store, json!({"interface_language":"ko"}));
        let path = root.path().join(&store.relative);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            text.replace("schema_version: 2\n", "schema_version: 9\n"),
        )
        .unwrap();
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.quarantined[0].field, "schema_version");
        assert!(snapshot.progress.is_none());
    }

    #[test]
    fn normal_project_file_changes_do_not_replace_the_target_identity() {
        let user = crate::test_tempdir();
        let project = crate::test_tempdir();
        let store = ProgressStore::open(user.path(), Some(project.path())).unwrap();
        let progress = save_answer(&store, json!({"project_name":"same"}));
        fs::write(project.path().join("README.md"), "new project text").unwrap();
        let reopened = ProgressStore::open(user.path(), Some(project.path())).unwrap();
        assert_eq!(reopened.load().unwrap().progress.as_ref(), Some(&progress));
        assert!(reopened.resume_ready(&progress));
    }

    #[test]
    fn changed_base_config_and_question_revision_do_not_overwrite_pending_answers() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let prior = save_answer(&store, json!({"interface_language":"ko"}));
        let snapshot = store.load().unwrap();
        let config = root.path().join(USER_SETUP_RELATIVE);
        fs::write(config, "externally changed\n").unwrap();
        assert!(store.save(&snapshot, &prior).is_err());
        let reopened = ProgressStore::open(root.path(), None).unwrap();
        assert!(!reopened.resume_ready(&prior));
        assert_eq!(reopened.load().unwrap().progress.unwrap(), prior);
        let mut different_questions = prior.clone();
        different_questions.question_revision += 1;
        assert!(reopened.save(&snapshot, &different_questions).is_err());
    }

    #[test]
    fn legacy_progress_is_read_without_writes_and_kept_until_explicit_clear() {
        let root = crate::test_tempdir();
        let path = root.path().join(LEGACY_PROGRESS);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "schema_version: 1\nstep: persona\nanswers:\n  interface_language: ko\n";
        fs::write(&path, original).unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let snapshot = store.load().unwrap();
        assert!(!root.path().join(USER_PROGRESS).exists());
        let progress = snapshot.progress.as_ref().unwrap();
        assert_eq!(progress.step, "persona");
        store.save(&snapshot, progress).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(store.load().unwrap().progress.unwrap(), *progress);
        let snapshot = store.load().unwrap();
        assert_eq!(store.clear(&snapshot).unwrap().len(), 2);
        assert!(store.load().unwrap().progress.is_none());
    }

    /// Upgrade contract U4 (OV170-088): a damaged old progress file beside a current record
    /// is set aside, so finishing or clearing the setup never stops on it.
    #[test]
    fn a_damaged_old_progress_file_beside_a_current_record_is_set_aside() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let current = save_answer(&store, json!({"interface_language":"ko"}));
        let path = root.path().join(LEGACY_PROGRESS);
        fs::write(&path, b"{{{ damaged \x00\xff").unwrap();

        let snapshot = store.load().unwrap();

        assert_eq!(snapshot.progress.as_ref(), Some(&current));
        assert_eq!(snapshot.quarantined.len(), 1);
        assert_eq!(snapshot.quarantined[0].path, LEGACY_PROGRESS);
        assert!(!path.exists());
        assert!(root
            .path()
            .join(&snapshot.quarantined[0].moved_to)
            .is_file());
        store.clear(&snapshot).unwrap();
        assert!(store.load().unwrap().progress.is_none());
    }

    #[test]
    fn corrupt_records_and_secret_answers_are_rejected_without_replacing_evidence() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        save_answer(&store, json!({"interface_language":"ko"}));
        assert!(store
            .new_progress("profile".to_owned(), json!({"password":"hidden"}))
            .is_err());
        assert!(store
            .new_progress(
                "profile".to_owned(),
                json!({"usage_monitor":{"token":"hidden"}})
            )
            .is_err());
        let path = root.path().join(&store.relative);
        fs::write(&path, "not: a-progress-record\n").unwrap();
        // Evidence is kept: a verified backup and the quarantined copy.
        let snapshot = store.load().unwrap();
        assert!(snapshot.progress.is_none());
        assert_eq!(
            fs::read_to_string(root.path().join(&snapshot.quarantined[0].moved_to)).unwrap(),
            "not: a-progress-record\n"
        );
    }

    #[test]
    fn source_workspace_never_becomes_a_project_progress_target() {
        let root = crate::test_tempdir();
        let source = crate::test_tempdir();
        fs::write(source.path().join("hive-source.json"), "{}").unwrap();
        assert!(ProgressStore::open(root.path(), Some(source.path())).is_err());
        assert!(!root.path().join(".hive").exists());
    }

    #[cfg(unix)]
    #[test]
    fn linked_progress_parent_cannot_redirect_writes_outside_the_user_root() {
        let root = crate::test_tempdir();
        let outside = crate::test_tempdir();
        fs::create_dir_all(root.path().join(".hive/config")).unwrap();
        std::os::unix::fs::symlink(
            outside.path(),
            root.path().join(".hive/config/setup-progress"),
        )
        .unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert!(store.load().is_err());
        assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
    }

    // #407 결함 18 재현
    #[test]
    fn clear_works_when_a_folder_sits_where_the_progress_file_belongs() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let path = root.path().join(&store.relative);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("stray"), b"x").unwrap();
        // `hive setup --progress clear` is the escape command for damaged progress (U8).
        let cleared = store.clear_unchecked();
        assert!(
            cleared.is_ok(),
            "clear failed on damaged state: {cleared:?}"
        );
        assert!(!path.exists());
        let quarantine = root.path().join(".hive/quarantine");
        let moved: Vec<_> = walk(&quarantine)
            .into_iter()
            .filter(|file| file.ends_with("stray"))
            .collect();
        assert_eq!(moved.len(), 1, "the folder was not set aside: {moved:?}");
        assert_eq!(fs::read(&moved[0]).unwrap(), b"x");
    }

    fn walk(folder: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(walk(&path));
            } else {
                found.push(path);
            }
        }
        found
    }
}
