//! Explicit review of legacy effects using the shared question and progress contracts.
use super::{
    catalog,
    interactive::{persist, set_value, Conversation},
    terminal::Terminal,
};
use crate::user_setup::{
    self,
    progress_store::{LegacyMigration, ProgressStore, SetupProgress},
    SetupError, UserSetupConfig,
};
use hive_core::preferences::{
    DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope, UsageMonitorPolicy,
};
use hive_core::setup::{AnswerInput, Question};
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write},
    path::Path,
};

pub(super) fn initial_progress(
    root: &Path,
    store: &ProgressStore,
    config: Option<&UserSetupConfig>,
) -> Result<Option<SetupProgress>, SetupError> {
    let Some(config) =
        config.filter(|config| !user_setup::migration::pending_questions(config).is_empty())
    else {
        return Ok(None);
    };
    transition_progress(root, store, config).map(Some)
}

pub(super) fn transition_progress(
    root: &Path,
    store: &ProgressStore,
    config: &UserSetupConfig,
) -> Result<SetupProgress, SetupError> {
    let preview = user_setup::migration::review(root, config)?;
    let mut record = store.new_progress(
        "usage-monitor-enabled".into(),
        serde_json::to_value(&preview.candidate)
            .map_err(|error| SetupError::Internal(error.to_string()))?,
    )?;
    record.legacy_migration = Some(LegacyMigration {
        migration_id: preview.migration_id,
        monitor_choice: preview.monitor_choice,
        from_schema: config.schema_version,
        questions: preview
            .pending_questions
            .iter()
            .map(|id| (*id).into())
            .collect(),
    });
    record.setup_mode = Some("custom".into());
    Ok(record)
}

pub(super) fn collect<R: BufRead, W: Write>(
    root: &Path,
    store: &ProgressStore,
    progress: &mut Conversation,
    terminal: &mut Terminal<R, W>,
) -> Result<bool, SetupError> {
    let binding = progress
        .legacy_migration
        .as_ref()
        .expect("legacy collection");
    let current = crate::usage_monitor::inspect_setup_choice(root)
        .map_err(|error| SetupError::Conflict(error.message().into()))?;
    if current != binding.monitor_choice {
        return Err(SetupError::Conflict(
            "monitor choice changed; review migration again".into(),
        ));
    }
    let questions = catalog()?;
    let prefs = questions
        .questions
        .iter()
        .find(|q| q.id == "usage-monitor-enabled")
        .expect("usage monitor question");
    let warnings = questions
        .questions
        .iter()
        .find(|q| q.id == "usage-warnings")
        .expect("notice question");
    if progress
        .legacy_migration
        .as_ref()
        .expect("review")
        .questions
        .contains(&prefs.id)
        && !super::interactive::answered(progress, prefs)
    {
        show_effects(progress, terminal)?;
        terminal.say(
            "사용량 모니터를 계속 쓰려면 예, 알림·자동 작업 제한과 백그라운드 측정을 모두 끄려면 아니요를 선택해 주세요. 권장: 아니요. 잔여량 기준과 지난 기록은 보존합니다.",
            "Choose yes to keep the usage monitor, or no to turn off its notices, the automatic work limit and the background measurement. Recommended: no. Thresholds and past records are preserved.",
        )?;
        if !ask_choice(store, progress, prefs, terminal, true)? {
            return Ok(false);
        }
    }
    if progress
        .legacy_migration
        .as_ref()
        .expect("review")
        .questions
        .contains(&warnings.id)
        && !super::interactive::answered(progress, warnings)
    {
        return ask_choice(store, progress, warnings, terminal, false);
    }
    Ok(true)
}

fn ask_choice<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    terminal: &mut Terminal<R, W>,
    keeps_monitor: bool,
) -> Result<bool, SetupError> {
    progress.step.clone_from(&question.id);
    persist(store, progress)?;
    let AnswerInput::Answered { value, origin } = terminal.ask(question, None)? else {
        return Ok(false);
    };
    let enabled = value
        .as_bool()
        .ok_or_else(|| SetupError::Input("expected yes or no".into()))?;
    let mut changes = vec![(question.key.clone(), value)];
    if keeps_monitor && !enabled {
        let off = serde_json::to_value(UsageMonitorPolicy::default()).expect("typed policy");
        for key in [
            "/preflight/threshold_enabled",
            "/preflight/reset_enabled",
            "/preflight/zero_quota_enabled",
            "/preflight/observation_failure",
            "/midway/enabled",
            "/midway/threshold_enabled",
            "/midway/reset_enabled",
            "/midway/zero_quota_enabled",
            "/midway/observation_failure",
        ] {
            changes.push((
                format!("/usage_monitor{key}"),
                off.pointer(key).expect("policy field").clone(),
            ));
        }
    }
    for (key, value) in changes {
        record_choice(progress, question, &key, value, origin)?;
    }
    progress
        .answered_questions
        .insert(question.id.clone(), question.revision);
    progress
        .question_bindings
        .insert(question.id.clone(), question.into());
    persist(store, progress)?;
    Ok(true)
}

fn record_choice(
    progress: &mut Conversation,
    question: &Question,
    key: &str,
    value: Value,
    origin: DecisionOrigin,
) -> Result<(), SetupError> {
    let mut choice = PreferenceDecision::new(
        &value,
        origin,
        PreferenceInput::Terminal,
        PreferenceScope::User,
        env!("CARGO_PKG_VERSION"),
        Some(user_setup::feature_now_unix()?),
    )
    .map_err(SetupError::Input)?;
    choice.question_id = Some(question.id.clone());
    choice.question_revision = Some(question.revision);
    set_value(&mut progress.answers, key, value)?;
    progress.answers["preference_decisions"][key] = json!(choice);
    Ok(())
}

fn show_effects<R: BufRead, W: Write>(
    progress: &Conversation,
    terminal: &mut Terminal<R, W>,
) -> Result<(), SetupError> {
    terminal.say(
        "현재 사용량 모니터의 실제 효과:",
        "Current usage monitor effects:",
    )?;
    let threshold = &progress.answers["usage_monitor"]["threshold_remaining_percent"];
    terminal.say(
        &format!("현재 잔여량 기준: {threshold}%"),
        &format!("Current remaining-quota threshold: {threshold}%"),
    )?;
    for question in catalog()?.questions.iter().filter(|question| {
        question.scope == PreferenceScope::User
            && (question.key.starts_with("/usage_monitor/preflight/")
                || question.key.starts_with("/usage_monitor/midway/"))
    }) {
        if let Some(value) = progress.answers.pointer(&question.key) {
            let korean = terminal.language == user_setup::InterfaceLanguage::Ko;
            let explicit =
                progress.answers["preference_decisions"][&question.key]["origin"] == "explicit";
            let origin = match (explicit, korean) {
                (true, true) => "직접 선택",
                (true, false) => "explicit choice",
                (false, true) => "이전값",
                (false, false) => "legacy value",
            };
            writeln!(
                terminal.writer,
                "- {} {} [{origin}]",
                question.prompt.get(korean),
                super::terminal::display_value(question, value, korean)
            )
            .map_err(|_| SetupError::Input("terminal connection ended".into()))?;
        }
    }
    terminal.say(
        "옛 설정에서 직접 선택 여부를 확인할 수 없는 값은 출처 불명으로 보존합니다.",
        "Legacy values without a verified decision remain marked as unknown origin.",
    )
}

pub(super) fn checkpoint(
    arguments: &user_setup::Arguments,
    answers: &[u8],
    expected: Option<&[u8]>,
    progress: &SetupProgress,
) -> Result<Option<Vec<u8>>, SetupError> {
    checkpoint_inner(arguments, answers, expected, progress, None)
}

fn checkpoint_inner(
    arguments: &user_setup::Arguments,
    answers: &[u8],
    expected: Option<&[u8]>,
    progress: &SetupProgress,
    stopped: Option<&crate::usage_monitor::StoppedReader>,
) -> Result<Option<Vec<u8>>, SetupError> {
    if let Some(stopped) = stopped {
        stopped
            .verify_root(&arguments.user_root)
            .map_err(|e| SetupError::Conflict(e.message().into()))?;
    }
    user_setup::progress_store::prepare_config_backup(&arguments.root_cap, progress, expected)?;
    super::vector_choice::apply(&arguments.root_cap, progress)?;
    super::index_rebuild::preflight(arguments, progress)?;
    super::monitor_stop::validate_intent(progress)?;
    let baseline = if stopped.is_some() && progress.monitor_start.is_none() {
        checkpoint_using(arguments, answers, expected, progress, || Ok(()))?
    } else if let Some(choice) = progress
        .legacy_migration
        .as_ref()
        .map(|binding| &binding.monitor_choice)
        .or(progress.monitor_stop.as_ref())
    {
        checkpoint_using(arguments, answers, expected, progress, || {
            if stopped.is_some() {
                return Ok(None);
            }
            crate::usage_monitor::quiesce_for_setup(
                &arguments.user_root,
                choice,
                &progress.operation_id,
                brings_back(progress, &user_setup::parse_and_validate_config(answers)?),
            )
            .map(Some)
            .map_err(|failure| SetupError::Verification(failure.message().into()))
        })?
    } else {
        expected.map(<[u8]>::to_vec)
    };
    crate::user_install::deactivation::apply(&arguments.user_root, &progress.host_deactivations)
        .map_err(SetupError::Verification)?;
    super::index_rebuild::apply(arguments, progress)?;
    Ok(baseline)
}

fn checkpoint_using<T>(
    arguments: &user_setup::Arguments,
    answers: &[u8],
    expected: Option<&[u8]>,
    progress: &SetupProgress,
    stop_reader: impl FnOnce() -> Result<T, SetupError>,
) -> Result<Option<Vec<u8>>, SetupError> {
    use crate::user_install::{read_user_setup_file, replace_user_setup_file};
    let config = user_setup::parse_and_validate_config(answers)?;
    if config.schema_version != user_setup::USER_SETUP_VERSION {
        return Err(SetupError::Input(
            "migration requires current settings".into(),
        ));
    }
    let desired = user_setup::canonical_config(&config)?;
    let relative = Path::new(user_setup::USER_SETUP_RELATIVE);
    let actual = read_user_setup_file(
        &arguments.root_cap,
        relative,
        user_setup::MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?;
    let backup_path = user_setup::progress_store::recovery_path(progress)?;
    let backup = read_user_setup_file(
        &arguments.root_cap,
        &backup_path,
        user_setup::MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?;
    if actual.as_deref() == Some(desired.as_slice()) {
        let backup = backup.ok_or_else(|| {
            SetupError::Conflict("migration checkpoint has no recovery record".into())
        })?;
        if user_setup::progress_store::optional_digest(Some(&backup)) != progress.base_config_digest
        {
            return Err(SetupError::Conflict(
                "migration recovery record changed".into(),
            ));
        }
        if user_setup::progress_store::optional_digest(actual.as_deref())
            == progress.base_config_digest
        {
            let _reader = stop_reader()?;
        }
        return Ok(Some(desired));
    }
    let prior =
        expected.ok_or_else(|| SetupError::Conflict("legacy settings disappeared".into()))?;
    if actual.as_deref() != Some(prior)
        || user_setup::progress_store::optional_digest(Some(prior)) != progress.base_config_digest
        || user_setup::parse_and_validate_installed_config(prior)?.schema_version
            != progress
                .legacy_migration
                .as_ref()
                .map_or(user_setup::USER_SETUP_VERSION, |binding| {
                    binding.from_schema
                })
    {
        return Err(SetupError::Conflict(
            "legacy settings changed after preview".into(),
        ));
    }
    if backup.as_deref().is_some_and(|bytes| bytes != prior) {
        return Err(SetupError::Conflict(
            "migration recovery record changed".into(),
        ));
    }
    if backup.is_none() {
        replace_user_setup_file(&arguments.root_cap, &backup_path, None, Some(prior))
            .map_err(SetupError::Conflict)?;
    }
    let _reader = stop_reader()?;
    replace_user_setup_file(&arguments.root_cap, relative, Some(prior), Some(&desired))
        .map_err(SetupError::Conflict)?;
    // Subsequent harness rollback sees this confirmed policy as its baseline, including opt-out.
    Ok(Some(desired))
}

/// Whether this setup starts the monitor again that it stops.
fn brings_back(progress: &SetupProgress, config: &UserSetupConfig) -> bool {
    progress
        .legacy_migration
        .as_ref()
        .is_some_and(|binding| binding.monitor_choice.enabled)
        && wants_monitor(config)
}

/// Whether the confirmed settings keep the background measurement.
fn wants_monitor(config: &UserSetupConfig) -> bool {
    config
        .usage_monitor
        .policy
        .as_ref()
        .is_some_and(|policy| policy.monitor_enabled && policy.midway.enabled)
}

pub(super) fn finish_monitor(
    root: &Path,
    answers: &[u8],
    progress: &SetupProgress,
) -> Result<Option<serde_json::Value>, SetupError> {
    finish_monitor_using(
        root,
        answers,
        progress,
        crate::usage_monitor::resume_after_setup,
    )
}

/// `Some(report)` means every other step finished but the monitor stayed unverified. Settings
/// and host files are already in place, so a monitor that does not come back is a notice and
/// never a failed update (OV170-345).
fn finish_monitor_using(
    root: &Path,
    answers: &[u8],
    progress: &SetupProgress,
    resume: impl FnOnce(&Path, &str) -> Result<serde_json::Value, crate::run::AdapterError>,
) -> Result<Option<serde_json::Value>, SetupError> {
    super::monitor_stop::verify_finished(root, progress)?;
    if progress.legacy_migration.is_none() {
        return super::monitor_start::finish(root, answers, progress);
    }
    let config = user_setup::parse_and_validate_config(answers)?;
    let mut report = None;
    if brings_back(progress, &config) {
        if let Err(failure) = resume(root, &progress.operation_id) {
            // The prior monitor, if it can run, is replaced by the next command's refresh.
            restore_monitor(root, answers, progress, false);
            report = Some(super::monitor_start::not_resumed(&failure));
        }
    }
    Ok(super::monitor_start::finish(root, answers, progress)?.or(report))
}

pub(super) fn apply(
    arguments: &user_setup::Arguments,
    answers: &[u8],
    expected: Option<&[u8]>,
    progress: &SetupProgress,
) -> Result<crate::ActionResult, SetupError> {
    let root = &arguments.user_root;
    let mut applied = apply_settings(arguments, answers, expected, progress, None)
        .inspect_err(|_| restore_monitor(root, answers, progress, true))?;
    let unverified = finish_monitor(root, answers, progress)
        .inspect_err(|_| restore_monitor(root, answers, progress, false))?;
    super::monitor_start::report_unverified(&mut applied, unverified);
    Ok(applied)
}

/// OV170-068: a failure after this setup paused the usage monitor must not leave it off.
///
/// Best effort and silent: the original error stays the result, and the outcome is kept in
/// the monitor stop journal for the failure report. Only a monitor that ran before this
/// setup and that the confirmed answers still want is brought back. `try_new` is false when
/// the new monitor's own start already failed.
pub(super) fn restore_monitor(
    root: &Path,
    answers: &[u8],
    progress: &SetupProgress,
    try_new: bool,
) {
    let Some(binding) = &progress.legacy_migration else {
        return;
    };
    if !binding.monitor_choice.configured || !binding.monitor_choice.enabled {
        return;
    }
    let wanted =
        user_setup::parse_and_validate_config(answers).is_ok_and(|config| wants_monitor(&config));
    let _ = crate::usage_monitor::restore_after_failed_setup(
        root,
        &progress.operation_id,
        wanted,
        try_new,
    );
}

pub(super) fn apply_settings(
    arguments: &user_setup::Arguments,
    answers: &[u8],
    expected: Option<&[u8]>,
    progress: &SetupProgress,
    stopped: Option<&crate::usage_monitor::StoppedReader>,
) -> Result<crate::ActionResult, SetupError> {
    let baseline = if stopped.is_some() {
        checkpoint_inner(arguments, answers, expected, progress, stopped)?
    } else {
        checkpoint(arguments, answers, expected, progress)?
    };
    let mut applied = user_setup::execute_answers(
        arguments,
        answers,
        user_setup::SetupBase::Bound {
            expected: baseline.as_deref(),
            progress,
        },
    )?;
    let validation = user_setup::Arguments {
        answers: arguments.answers.clone(),
        mode: user_setup::SetupMode::Validate,
        user_root: arguments.user_root.clone(),
        root_cap: arguments
            .root_cap
            .try_clone()
            .map_err(|error| SetupError::Internal(error.to_string()))?,
    };
    let isolated = user_setup::unverified_hosts(&applied)
        .into_iter()
        .map(|(host, _)| host)
        .collect::<Vec<_>>();
    let validated = user_setup::execute_answers(
        &validation,
        answers,
        user_setup::SetupBase::AfterApply(&isolated),
    )?;
    user_setup::mark_unverified_hosts(&mut applied, &user_setup::unverified_hosts(&validated));
    Ok(applied)
}

pub(super) fn checkpoint_stopped(
    arguments: &user_setup::Arguments,
    answers: &[u8],
    expected: Option<&[u8]>,
    progress: &SetupProgress,
    stopped: &crate::usage_monitor::StoppedReader,
) -> Result<(), SetupError> {
    checkpoint_inner(arguments, answers, expected, progress, Some(stopped)).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use user_setup::progress_store::ProgressPhase;

    fn fixture(bits: u8) -> (tempfile::TempDir, ProgressStore, Conversation, Vec<u8>) {
        let root = tempfile::tempdir().unwrap();
        let raw = serde_json::to_vec(&json!({"schema_version":1,"interface_language":"ko",
            "wiki":{"language":"both"},"profile":{"contexts":["web-developer"]},
            "persona":{"id":"balanced"},"selected_hosts":["codex"],"skills":{"mode":"all"},
            "usage_monitor":{"enabled":bits & 1 != 0,"quota_reset_enabled":bits & 2 != 0,"threshold_remaining_percent":5}})).unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &raw).unwrap();
        let original = user_setup::parse_and_validate_installed_config(&raw).unwrap();
        let preview = user_setup::migration::prepare(
            &original,
            crate::usage_monitor::SavedMonitorChoice {
                enabled: bits & 4 != 0,
                configured: bits & 4 != 0,
                config_digest: if bits & 4 != 0 {
                    hive_core::sha256_digest(b"monitor fixture")
                } else {
                    "absent".into()
                },
            },
        )
        .unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut record = store
            .new_progress(
                "usage-monitor-enabled".into(),
                serde_json::to_value(preview.candidate).unwrap(),
            )
            .unwrap();
        record.legacy_migration = Some(LegacyMigration {
            migration_id: preview.migration_id,
            monitor_choice: preview.monitor_choice,
            from_schema: 1,
            questions: vec!["usage-monitor-enabled".into(), "usage-warnings".into()],
        });
        let progress = Conversation {
            record,
            snapshot: store.load().unwrap(),
            fresh: false,
        };
        (root, store, progress, raw)
    }

    #[test]
    fn every_legacy_combination_supports_keep_or_disable_with_real_answer_provenance() {
        for bits in 0..8 {
            for keep in [false, true] {
                let (root, store, mut progress, raw) = fixture(bits);
                let before = progress.answers.clone();
                let mut terminal = Terminal {
                    reader: Cursor::new(if keep { "yes\nno\n" } else { "\n\n" }),
                    writer: Vec::new(),
                    language: user_setup::InterfaceLanguage::Ko,
                };
                let questions = catalog().unwrap();
                for (id, keeps_monitor) in
                    [("usage-monitor-enabled", true), ("usage-warnings", false)]
                {
                    let question = questions
                        .questions
                        .iter()
                        .find(|question| question.id == id)
                        .unwrap();
                    assert!(ask_choice(
                        &store,
                        &mut progress,
                        question,
                        &mut terminal,
                        keeps_monitor
                    )
                    .unwrap());
                }
                let config = user_setup::parse_and_validate_config(
                    &serde_json::to_vec(&progress.answers).unwrap(),
                )
                .unwrap();
                let policy = config.usage_monitor.policy.unwrap();
                assert_eq!(policy.monitor_enabled, keep);
                assert_eq!(policy.warnings_enabled, !keep);
                assert_eq!(config.usage_monitor.threshold_remaining_percent, 5);
                assert_eq!(progress.answers["wiki"], before["wiki"]);
                assert_eq!(progress.answers["profile"], before["profile"]);
                if keep {
                    assert_eq!(
                        progress.answers["usage_monitor"]["preflight"],
                        before["usage_monitor"]["preflight"]
                    );
                    assert_eq!(
                        progress.answers["usage_monitor"]["midway"],
                        before["usage_monitor"]["midway"]
                    );
                } else {
                    assert_eq!(policy.preflight, UsageMonitorPolicy::default().preflight);
                    assert_eq!(policy.midway, UsageMonitorPolicy::default().midway);
                }
                let choice = &config.preference_decisions["/usage_monitor/monitor_enabled"];
                assert_eq!(
                    choice.origin,
                    if keep {
                        DecisionOrigin::Explicit
                    } else {
                        DecisionOrigin::AcceptedDefault
                    }
                );
                assert!(choice.decided_at.is_some());
                assert_eq!(
                    std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
                    raw
                );
            }
        }
    }

    fn keep_the_running_monitor(progress: &mut Conversation) -> Vec<u8> {
        progress
            .record
            .legacy_migration
            .as_mut()
            .unwrap()
            .monitor_choice = crate::usage_monitor::SavedMonitorChoice {
            enabled: true,
            configured: true,
            config_digest: hive_core::sha256_digest(b"monitor fixture"),
        };
        progress.answers["usage_monitor"]["monitor_enabled"] = json!(true);
        progress.answers["usage_monitor"]["midway"]["enabled"] = json!(true);
        serde_json::to_vec(&progress.answers).unwrap()
    }

    /// OV170-345: the update's own step, through the exact order that used to fail it.
    #[test]
    fn a_refresh_that_cuts_in_does_not_fail_the_update_step() {
        let (_root, _store, mut progress, _raw) = fixture(7);
        let answers = keep_the_running_monitor(&mut progress);
        let monitor = crate::usage_monitor::paused_root(&progress.operation_id);
        let report = finish_monitor_using(
            monitor.path(),
            &answers,
            &progress.record,
            crate::usage_monitor::resume_through_a_cut_in,
        )
        .unwrap();
        assert_eq!(report, None, "the monitor is on, nothing to report");
        assert!(crate::usage_monitor::monitor_is_on(monitor.path()));
    }

    /// OV170-349: only a monitor the user had on and keeps is noted as one to bring back.
    #[test]
    fn a_setup_notes_the_monitor_it_brings_back_and_no_other() {
        let (_root, _store, mut progress, _raw) = fixture(7);
        let noted = |progress: &Conversation| {
            let answers = serde_json::to_vec(&progress.answers).unwrap();
            let config = user_setup::parse_and_validate_config(&answers).unwrap();
            brings_back(&progress.record, &config)
        };
        keep_the_running_monitor(&mut progress);
        assert!(noted(&progress));
        progress.answers["usage_monitor"]["monitor_enabled"] = json!(false);
        assert!(!noted(&progress), "the answers turn it off");
        progress.answers["usage_monitor"]["monitor_enabled"] = json!(true);
        let binding = progress.record.legacy_migration.as_mut().unwrap();
        binding.monitor_choice.enabled = false;
        assert!(!noted(&progress), "it was off before");
        progress.record.legacy_migration = None;
        assert!(!noted(&progress), "a setup that only stops it");
    }

    /// OV170-345: every monitor failure after the files are in place is a notice.
    #[test]
    fn a_monitor_that_does_not_come_back_is_a_notice_and_not_a_failed_update() {
        use crate::run::AdapterError;
        for failure in [
            AdapterError::Conflict("busy".into()),
            AdapterError::Safety("changed".into()),
            AdapterError::Internal("scheduler".into()),
        ] {
            let (root, _store, mut progress, _raw) = fixture(7);
            let answers = keep_the_running_monitor(&mut progress);
            let detail = failure.message().to_owned();
            let report =
                finish_monitor_using(root.path(), &answers, &progress.record, |_, _| Err(failure))
                    .unwrap()
                    .expect("the notice");
            assert_eq!(report["runtime_verification"], "unverified");
            assert_eq!(report["detail"], detail);
            assert_eq!(report["retry_command"], "hive update");
        }
    }

    #[test]
    fn new_review_progress_uses_the_canonical_question_ids() {
        let (root, store, _, raw) = fixture(0);
        let config = user_setup::parse_and_validate_installed_config(&raw).unwrap();
        let progress = initial_progress(root.path(), &store, Some(&config))
            .unwrap()
            .unwrap();
        let questions = &progress.legacy_migration.as_ref().unwrap().questions;
        assert_eq!(questions, &["usage-monitor-enabled", "usage-warnings"]);
        store.save(&store.load().unwrap(), &progress).unwrap();
        for id in questions {
            assert!(catalog()
                .unwrap()
                .questions
                .iter()
                .any(|question| &question.id == id));
        }
    }

    #[test]
    fn cancel_and_eof_keep_the_old_selection_without_inventing_no() {
        for input in ["", ":cancel\n"] {
            let (root, store, mut progress, raw) = fixture(7);
            let before = progress.answers.clone();
            let question = catalog()
                .unwrap()
                .questions
                .into_iter()
                .find(|q| q.id == "usage-monitor-enabled")
                .unwrap();
            let mut terminal = Terminal {
                reader: Cursor::new(input),
                writer: Vec::new(),
                language: user_setup::InterfaceLanguage::Ko,
            };
            assert!(!ask_choice(&store, &mut progress, &question, &mut terminal, true).unwrap());
            assert_eq!(store.load().unwrap().progress.unwrap().answers, before);
            assert!(progress.answered_questions.is_empty());
            assert_eq!(
                std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
                raw
            );
        }
    }

    #[test]
    fn confirmed_opt_out_is_checkpointed_before_harness_work_and_retains_its_backup() {
        struct ReaderLease(std::path::PathBuf);
        impl Drop for ReaderLease {
            fn drop(&mut self) {
                let config = user_setup::parse_and_validate_installed_config(
                    &std::fs::read(&self.0).unwrap(),
                )
                .unwrap();
                assert_eq!(config.schema_version, user_setup::USER_SETUP_VERSION);
                assert!(!config.usage_monitor.policy.unwrap().monitor_enabled);
            }
        }
        let (root, store, mut progress, raw) = fixture(7);
        let question = catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|q| q.id == "usage-monitor-enabled")
            .unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new("no\n"),
            writer: Vec::new(),
            language: user_setup::InterfaceLanguage::Ko,
        };
        ask_choice(&store, &mut progress, &question, &mut terminal, true).unwrap();
        progress.phase = ProgressPhase::Applying;
        persist(&store, &mut progress).unwrap();
        store.record_applying(&progress.record).unwrap();
        let (user_root, root_cap) =
            crate::user_install::open_canonical_user_root_for_setup(root.path()).unwrap();
        let arguments = user_setup::Arguments {
            answers: "fixture".into(),
            mode: user_setup::SetupMode::Apply,
            user_root,
            root_cap,
        };
        let answers = serde_json::to_vec(&progress.answers).unwrap();
        let baseline = checkpoint_using(&arguments, &answers, Some(&raw), &progress.record, || {
            Ok(ReaderLease(
                root.path().join(user_setup::USER_SETUP_RELATIVE),
            ))
        })
        .unwrap();
        let backup = root
            .path()
            .join(user_setup::progress_store::recovery_path(&progress.record).unwrap());
        assert_eq!(std::fs::read(&backup).unwrap(), raw);
        // A later failing harness operation has this off policy as its rollback baseline.
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            baseline.clone().unwrap()
        );
        assert_eq!(
            checkpoint_using::<()>(
                &arguments,
                &answers,
                Some(&raw),
                &progress.record,
                || panic!("checkpoint retry must not repeat stop")
            )
            .unwrap(),
            baseline
        );
        let reopened = ProgressStore::open(root.path(), None).unwrap();
        assert_eq!(
            reopened.load().unwrap().progress.unwrap().phase,
            ProgressPhase::Applying
        );
        assert!(backup.exists());
        std::fs::write(
            root.path().join(user_setup::USER_SETUP_RELATIVE),
            b"external change",
        )
        .unwrap();
        assert!(checkpoint_using::<()>(
            &arguments,
            &answers,
            Some(&raw),
            &progress.record,
            || panic!("external edit must be preserved")
        )
        .is_err());
    }

    #[test]
    fn regular_v2_monitor_stop_keeps_opt_out_after_harness_failure_and_never_changes_on_stop_failure(
    ) {
        struct Stopped(std::path::PathBuf);
        impl Drop for Stopped {
            fn drop(&mut self) {
                let config =
                    user_setup::parse_and_validate_config(&std::fs::read(&self.0).unwrap())
                        .unwrap();
                assert!(
                    !config
                        .usage_monitor
                        .policy
                        .unwrap()
                        .effective_midway()
                        .enabled
                );
            }
        }
        for master_enabled in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let (user_root, root_cap) =
                crate::user_install::open_canonical_user_root_for_setup(root.path()).unwrap();
            let mut original =
                super::super::default_answers(Some(user_setup::InterfaceLanguage::Ko));
            original["usage_monitor"]["monitor_enabled"] = json!(true);
            original["usage_monitor"]["midway"]["enabled"] = json!(true);
            let raw = user_setup::canonical_config(
                &user_setup::parse_and_validate_config(&serde_json::to_vec(&original).unwrap())
                    .unwrap(),
            )
            .unwrap();
            crate::user_install::replace_user_setup_file(
                &root_cap,
                Path::new(user_setup::USER_SETUP_RELATIVE),
                None,
                Some(&raw),
            )
            .unwrap();
            let mut desired = original;
            desired["usage_monitor"]["monitor_enabled"] = json!(master_enabled);
            desired["usage_monitor"]["midway"]["enabled"] = json!(!master_enabled);
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = store.new_progress("usage-review".into(), desired).unwrap();
            progress.monitor_stop = Some(crate::usage_monitor::SavedMonitorChoice {
                configured: true,
                enabled: true,
                config_digest: hive_core::sha256_digest(b"owned monitor"),
            });
            progress.phase = ProgressPhase::Applying;
            store.save(&store.load().unwrap(), &progress).unwrap();
            store.record_applying(&progress).unwrap();
            let arguments = user_setup::Arguments {
                answers: "fixture:v2".into(),
                mode: user_setup::SetupMode::Apply,
                user_root,
                root_cap,
            };
            let bytes = serde_json::to_vec(&progress.answers).unwrap();
            assert!(
                checkpoint_using::<()>(&arguments, &bytes, Some(&raw), &progress, || Err(
                    SetupError::Verification("fixture: stop failed".into())
                ))
                .is_err()
            );
            let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
            assert_eq!(std::fs::read(&path).unwrap(), raw);
            let baseline = checkpoint_using(&arguments, &bytes, Some(&raw), &progress, || {
                Ok(Stopped(path.clone()))
            })
            .unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), baseline.clone().unwrap());
            assert_eq!(
                checkpoint_using::<()>(&arguments, &bytes, Some(&raw), &progress, || panic!(
                    "retry must not reactivate or repeat a completed stop"
                ))
                .unwrap(),
                baseline
            );
            assert_eq!(
                std::fs::read(
                    root.path()
                        .join(user_setup::progress_store::recovery_path(&progress).unwrap())
                )
                .unwrap(),
                raw
            );
        }
    }
}
