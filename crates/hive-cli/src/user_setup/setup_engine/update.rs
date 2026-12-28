//! The newly activated executable completes settings and harness work on the selected input channel.
use super::{interactive, legacy, recovery, terminal::Terminal};
use crate::update_advice::Stage;
use crate::user_install::backup::{self, skipped::Skipped};
use crate::user_install::knowledge_files;
use crate::user_install::record_recovery::{self, Recovered};
use crate::user_install::setup_lock::{self, SetupHold};
use crate::user_install::user_edits;
use crate::user_setup::{
    self,
    progress_store::{ProgressPhase, ProgressSnapshot, ProgressStore},
    InterfaceLanguage, SetupError, UserSetupConfig,
};
use crate::ActionResult;
use hive_core::setup::{InteractionMode, InteractionRequest};
use serde_json::json;
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

pub(in crate::user_setup) fn run(arguments: &[String]) -> ExitCode {
    let mut terminal = Terminal {
        reader: io::stdin().lock(),
        writer: crate::console::stderr(),
        language: super::messages::language(arguments),
    };
    let parsed = parse(arguments);
    let handoff = parsed
        .as_ref()
        .ok()
        .map(|handoff| (handoff.root.clone(), handoff.protocol));
    let mut result = parsed
        .and_then(|handoff| {
            let mode = handoff
                .request
                .resolve(io::stdin().is_terminal(), io::stderr().is_terminal())
                .map_err(SetupError::Input)?;
            Ok(finish_update(&handoff.root, mode, &mut terminal))
        })
        .unwrap_or_else(|error| super::messages::failure(&error, terminal.language));
    result.action = crate::user_install::HANDOFF_ACTION;
    // OV170-103: a 0.17.0 or later parent prints the help link itself; an older one (0.14.0 to
    // 0.16.1) prints the message, so the link goes there.
    if let Some((root, protocol)) = handoff {
        let delivery = if protocol {
            crate::update_help::Delivery::Protocol
        } else {
            crate::update_help::Delivery::Message
        };
        crate::update_help::settle(&root, &mut result, None, delivery);
    }
    crate::emit_action_result(&result)
}

/// The user root of a handoff whose user sits at this terminal.
pub(super) fn terminal_root(arguments: &[String]) -> Option<PathBuf> {
    let handoff = parse(arguments).ok()?;
    let mode = handoff
        .request
        .resolve(io::stdin().is_terminal(), io::stderr().is_terminal())
        .ok()?;
    (mode == InteractionMode::Terminal).then_some(handoff.root)
}

/// U7: whether a historical `__complete-user-update` handoff still parses.
#[cfg(test)]
pub(in crate::user_setup) fn accepts_handoff(arguments: &[String]) -> Result<(), String> {
    parse(arguments)
        .map(|_| ())
        .map_err(|error| error.message().to_owned())
}

/// One `__complete-user-update` handoff.
struct Handoff {
    root: PathBuf,
    request: InteractionRequest,
    /// The parent sent the handoff protocol number (0.17.0 and later).
    protocol: bool,
}

/// U7 and OV170-103 3.1 item 8: the four historical arguments stay as they were. A later parent
/// adds `--protocol <n>` and possibly options this build does not know yet; both are optional
/// pairs, and an unknown `--option value` pair is ignored.
fn parse(arguments: &[String]) -> Result<Handoff, SetupError> {
    let mut root = None;
    let mut mode = None;
    let mut protocol = None;
    let (pairs, rest) = arguments.as_chunks::<2>();
    if arguments.len() < 4 || !rest.is_empty() {
        return Err(SetupError::Input(
            "invalid update completion arguments".into(),
        ));
    }
    for pair in pairs {
        match pair[0].as_str() {
            "--user-root" if root.is_none() => root = Some(PathBuf::from(&pair[1])),
            "--interaction" if mode.is_none() => mode = Some(pair[1].as_str()),
            crate::update_help::PROTOCOL_OPTION if protocol.is_none() => {
                protocol = Some(pair[1].as_str());
            }
            option
                if option.starts_with("--")
                    && !matches!(
                        option,
                        "--user-root" | "--interaction" | crate::update_help::PROTOCOL_OPTION
                    ) => {}
            _ => {
                return Err(SetupError::Input(
                    "unknown or duplicate update completion argument".into(),
                ))
            }
        }
    }
    let root = root
        .filter(|root| root.is_absolute())
        .ok_or_else(|| SetupError::Input("absolute update user root required".into()))?;
    let request = match mode {
        Some("terminal") => InteractionRequest {
            interactive: true,
            ..InteractionRequest::default()
        },
        Some("non-interactive") => InteractionRequest {
            non_interactive: true,
            ..InteractionRequest::default()
        },
        _ => return Err(SetupError::Input("invalid update interaction mode".into())),
    };
    Ok(Handoff {
        root,
        request,
        protocol: protocol.is_some(),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    Questions,
    Recover,
    PreserveDraft,
    ApplySaved,
    NeedsInput,
}

fn route(
    config: Option<&UserSetupConfig>,
    phase: Option<ProgressPhase>,
    start_over: bool,
    mode: InteractionMode,
) -> Route {
    if mode == InteractionMode::NeedsInput {
        return Route::NeedsInput;
    }
    if phase.is_some_and(|phase| {
        matches!(
            phase,
            ProgressPhase::Applying | ProgressPhase::RecoverableFailure
        )
    }) {
        return Route::Recover;
    }
    // OV170-089 3.3: an update asks no preference question. Saved settings keep their values,
    // new preferences keep their defaults, and the questions wait for the next
    // `hive setup --scope user`. Only a user root without any settings needs the setup itself.
    if config.is_none() {
        return if mode == InteractionMode::Terminal {
            Route::Questions
        } else {
            Route::NeedsInput
        };
    }
    if phase.is_some_and(|phase| phase != ProgressPhase::Complete) {
        return Route::PreserveDraft;
    }
    // After another build's unfinished update was retired, the person chose to answer the
    // setup questions again; the saved settings stay as they are until then.
    if start_over {
        return Route::Questions;
    }
    Route::ApplySaved
}

/// Whether this update asks the one-time backup question (OV170-189): only a saved setup that
/// never answered it, and only on a terminal update that no older parent drives.
fn asks_backup(config: &UserSetupConfig, mode: InteractionMode, legacy_parent: bool) -> bool {
    config.backup.mode.is_none() && mode == InteractionMode::Terminal && !legacy_parent
}

/// OV170-189: a setup without a backup answer (made before 0.17.0) gets the backup question
/// once, on its first update with a terminal; the answer joins the saved settings. Without a
/// terminal the update does not wait: the default folder stays and the question waits for the
/// next interactive setup or update.
///
/// Ask the backup folder questions once. `None` when the person stops (end of input or
/// `:cancel`): nothing is saved, the default folder stays and the question is asked later.
fn ask_backup_once<R: BufRead, W: Write>(
    root: &Path,
    terminal: &mut Terminal<R, W>,
) -> Result<Option<user_setup::BackupPreferences>, SetupError> {
    use crate::user_install::backup::{location, BackupLocation};
    use hive_core::setup::AnswerInput;
    let catalog = super::catalog()?;
    let question = |id: &str| {
        catalog
            .questions
            .iter()
            .find(|question| question.id == id)
            .ok_or_else(|| SetupError::Internal(format!("missing setup question {id}")))
    };
    terminal.say(
        "이번 버전부터 Hive가 만드는 백업의 위치를 고를 수 있습니다. 이 질문은 한 번만 묻습니다.",
        "From this version you can choose where Hive keeps its backups. This is asked only once.",
    )?;
    let AnswerInput::Answered { value, .. } = terminal.ask(question("user-backup-mode")?, None)?
    else {
        return Ok(None);
    };
    if value != "custom" {
        return Ok(Some(user_setup::BackupPreferences::default_answer()));
    }
    let location_question = question("user-backup-location")?;
    loop {
        let AnswerInput::Answered { value, .. } = terminal.ask(location_question, None)? else {
            return Ok(None);
        };
        let text = value.as_str().unwrap_or_default();
        let checked = location::validate_choice(root, text).and_then(|choice| match choice {
            BackupLocation::Default => Ok(user_setup::BackupPreferences::default_answer()),
            BackupLocation::Custom(path) => {
                location::probe_writable(&path)?;
                Ok(user_setup::BackupPreferences {
                    mode: Some(user_setup::BackupMode::Custom),
                    location: Some(path.display().to_string()),
                })
            }
        });
        match checked {
            Ok(backup) => return Ok(Some(backup)),
            Err(reason) => terminal.say(&reason, &reason)?,
        }
    }
}

/// Takes the setup lock like a direct install does, then the verified backup that every update
/// completion starts from. The completion keeps the lock, so no other command gets in between.
fn hold_with_backup(root: &Path) -> Result<(SetupHold, Vec<Skipped>), (Stage, SetupError)> {
    let failed = |stage| move |reason| (stage, SetupError::Conflict(reason));
    let cap = crate::user_install::open_user_root_for_setup(root).map_err(failed(Stage::Start))?;
    let hold = setup_lock::hold(&cap, setup_lock::WAIT).map_err(failed(Stage::Start))?;
    user_setup::progress_store::preflight(root).map_err(failed(Stage::Start))?;
    let skipped = backup::before_update(root).map_err(failed(Stage::Backup))?;
    Ok((hold, skipped))
}

/// Runs `work` under the lock and after the backup. The result names what the backup could not
/// hold, also when the work failed later (OV170-394).
fn after_backup<R, W>(
    root: &Path,
    terminal: &mut Terminal<R, W>,
    work: impl FnOnce(&mut Terminal<R, W>, SetupHold) -> Result<ActionResult, SetupError>,
) -> ActionResult {
    let (hold, skipped) = match hold_with_backup(root) {
        Ok(held) => held,
        Err(failure) => return failed(root, &failure, terminal.language),
    };
    let mut result = work(terminal, hold)
        .unwrap_or_else(|error| failed(root, &(Stage::Start, error), terminal.language));
    backup::skipped::attach(&skipped, terminal.language, &mut result);
    result
}

/// The whole update completion in this program: the lock, the backup and the work. A failure
/// always carries its own next step (U8).
fn finish_update<R: BufRead, W: Write>(
    root: &Path,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
) -> ActionResult {
    after_backup(root, terminal, |terminal, hold| {
        complete_held(root, mode, terminal, Some(hold))
    })
}

fn failed(
    root: &Path,
    (stage, error): &(Stage, SetupError),
    language: InterfaceLanguage,
) -> ActionResult {
    let mut result = super::messages::failure(error, language);
    advise(root, *stage, &mut result, language);
    result
}

/// The next step of an update that did not finish here, for the reader and as machine data.
pub(super) fn advise(
    root: &Path,
    stage: Stage,
    result: &mut ActionResult,
    language: InterfaceLanguage,
) {
    let next =
        crate::update_advice::after_failure(root, stage, result, language == InterfaceLanguage::Ko);
    result.data.get_or_insert_with(|| json!({}))["resume_command"] = json!(next);
    result.next_action = Some(next);
}

#[cfg(test)]
pub(super) fn complete<R: BufRead, W: Write>(
    root: &Path,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
) -> Result<ActionResult, SetupError> {
    complete_held(root, mode, terminal, None)
}

fn complete_held<R: BufRead, W: Write>(
    root: &Path,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
    hold: Option<SetupHold>,
) -> Result<ActionResult, SetupError> {
    let mut result = complete_bound(root, mode, terminal, None, hold)?;
    // OV170-248: only a person in this terminal can answer. An older parent waits with a
    // deadline and never comes here, so its user is asked in the next session instead.
    if mode == InteractionMode::Terminal {
        crate::host_update::ask_in_terminal(
            root,
            &mut terminal.reader,
            &mut terminal.writer,
            &mut result,
        );
    }
    Ok(result)
}

struct LegacyCompletion<'a> {
    budget: &'a crate::update_bridge::LegacyBudget,
    hosts: &'a [String],
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(in crate::user_setup) fn legacy_noninteractive(
    root: &Path,
    hosts: &[String],
    budget: &crate::update_bridge::LegacyBudget,
) -> ActionResult {
    let mut terminal = Terminal {
        reader: io::empty(),
        writer: io::sink(),
        language: super::messages::language_at(root, None),
    };
    // OV170-103 3.1 item 2: an older parent's non-interactive path starts only after a verified
    // backup, like every other update completion. No backup, no start.
    after_backup(root, &mut terminal, |terminal, hold| {
        complete_bound(
            root,
            InteractionMode::NonInteractive,
            terminal,
            Some(&LegacyCompletion { budget, hosts }),
            Some(hold),
        )
    })
}

/// OV170-089 U2: the first command of a newer Hive finishes the user-level update the same way
/// a handoff does, without a terminal and without questions. A verified backup comes first.
pub(in crate::user_setup) fn first_run(root: &Path) -> ActionResult {
    let mut terminal = Terminal {
        reader: io::empty(),
        writer: io::sink(),
        language: super::messages::language_at(root, None),
    };
    let mut result = finish_update(root, InteractionMode::NonInteractive, &mut terminal);
    result.action = crate::user_install::HANDOFF_ACTION;
    if result.exit_code == 0 {
        // OV170-103: the update finished here, so a recorded unfinished update is over.
        crate::update_help::clear(root);
    }
    result
}

fn complete_bound<R: BufRead, W: Write>(
    root: &Path,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
    legacy_parent: Option<&LegacyCompletion<'_>>,
    hold: Option<SetupHold>,
) -> Result<ActionResult, SetupError> {
    if legacy_parent.is_some_and(|context| {
        !context.budget.is_connected() || context.budget.apply_deadline().is_none()
    }) {
        let mut result = interactive::pending(terminal.language, "hive.update-input-pending");
        advise(root, Stage::Start, &mut result, terminal.language);
        return Ok(result);
    }
    let (root, cap) = crate::user_install::open_canonical_user_root_for_setup(root)
        .map_err(SetupError::Conflict)?;
    let Prepared {
        mut hold,
        existing,
        config,
        store,
        snapshot,
        selected,
        asked,
    } = prepare(&root, &cap, mode, terminal, legacy_parent, hold)?;
    let recovered = settle_user_edits(&root, &cap, selected, legacy_parent, config.as_ref())?;
    if selected == Route::Questions {
        // The person answers first; the setup takes the lock itself when it applies.
        hold = None;
    }
    let before = super::update_summary::baseline(&root, config.as_ref());
    let prior_version = crate::user_install::oldest_installed_product_version(&root);
    let application = match selected {
        Route::NeedsInput => Ok(interactive::pending(
            terminal.language,
            "hive.update-input-pending",
        )),
        Route::Questions => interactive::execute_update(&root, mode, terminal),
        Route::Recover => recovery::resume(
            &root,
            snapshot.progress.as_ref().expect("recoverable progress"),
            terminal.language,
            legacy_parent.is_some(),
        ),
        Route::PreserveDraft if legacy_parent.is_some() => Ok(interactive::pending(
            terminal.language,
            "hive.update-input-pending",
        )),
        Route::PreserveDraft => preserve_draft(
            &root,
            cap,
            existing.as_deref().expect("saved configuration"),
        ),
        Route::ApplySaved => {
            let mut base = config.expect("saved configuration");
            if let Some(backup) = asked.backup {
                base.backup = backup;
            }
            if mode == InteractionMode::Terminal && legacy_parent.is_none() {
                terminal.finishing_update()?;
            }
            let prior = existing.as_deref();
            apply_saved(&root, cap, &store, &snapshot, &base, prior, legacy_parent)
        }
    };
    let mut result = finish_result(
        &root,
        (selected, asked.restart.fresh),
        terminal,
        (before.as_ref(), prior_version.as_deref()),
        application,
    )?;
    drop(hold);
    record_recovery::attach(&recovered, terminal.language, &mut result);
    knowledge_files::attach(terminal.language == InterfaceLanguage::Ko, &mut result);
    Ok(result)
}

/// The state an update starts from, read under `hold`.
struct Prepared {
    hold: Option<SetupHold>,
    existing: Option<Vec<u8>>,
    config: Option<UserSetupConfig>,
    store: ProgressStore,
    snapshot: ProgressSnapshot,
    selected: Route,
    asked: Answers,
}

/// Takes the lock, reads the state and asks what only a person can answer.
fn prepare<R: BufRead, W: Write>(
    root: &Path,
    cap: &cap_std::fs::Dir,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
    legacy_parent: Option<&LegacyCompletion<'_>>,
    mut hold: Option<SetupHold>,
) -> Result<Prepared, SetupError> {
    let mut asked = Answers::default();
    // Everything is read under the lock. A person may take any time to answer, so the lock is
    // released for a question and the state is read again afterwards.
    loop {
        // Without input this only reports, so it changes nothing and needs no lock.
        if mode == InteractionMode::NeedsInput {
            hold = None;
        } else if hold.is_none() {
            hold = Some(setup_lock::hold(cap, setup_lock::WAIT).map_err(SetupError::Conflict)?);
        }
        let existing = crate::user_install::read_user_setup_file(
            cap,
            Path::new(user_setup::USER_SETUP_RELATIVE),
            user_setup::MAX_USER_SETUP_BYTES,
        )
        .map_err(SetupError::Conflict)?;
        let config = existing
            .as_deref()
            .map(user_setup::parse_and_validate_installed_config)
            .transpose()?;
        if let Some(config) = &config {
            terminal.language = config.interface_language;
        }
        let store = ProgressStore::open(root, None)?;
        if mode != InteractionMode::NeedsInput {
            store.recover_pending_state()?;
        }
        let mut snapshot = store.load()?;
        let Some(restart) = restart_choice(
            &store,
            &snapshot,
            existing.is_some(),
            mode,
            terminal,
            asked.start_over,
        )?
        else {
            hold = None;
            asked.start_over = Some(ask_start_over(terminal)?);
            continue;
        };
        asked.restart.questions |= restart.questions;
        asked.restart.fresh |= restart.fresh;
        if mode != InteractionMode::NeedsInput
            && retire_unresumable(root, cap, &store, &snapshot, existing.as_deref())?
        {
            snapshot = store.load()?;
        }
        if let (Some(context), Some(progress)) = (
            legacy_parent,
            snapshot
                .progress
                .as_ref()
                .filter(|p| p.phase != ProgressPhase::Complete),
        ) {
            super::host_scope::check_request(progress, context.hosts)?;
        }
        let selected = route(
            config.as_ref(),
            snapshot.progress.as_ref().map(|progress| progress.phase),
            asked.restart.questions,
            mode,
        );
        if selected == Route::ApplySaved
            && !asked.backup_done
            && config
                .as_ref()
                .is_some_and(|saved| asks_backup(saved, mode, legacy_parent.is_some()))
        {
            hold = None;
            asked.backup = ask_backup_once(root, terminal)?;
            asked.backup_done = true;
            continue;
        }
        return Ok(Prepared {
            hold,
            existing,
            config,
            store,
            snapshot,
            selected,
            asked,
        });
    }
}

/// What a person already answered during this update, so no question comes twice.
#[derive(Default)]
struct Answers {
    start_over: Option<bool>,
    restart: Restart,
    backup_done: bool,
    /// `None` after the question: the person stopped there, so it waits.
    backup: Option<user_setup::BackupPreferences>,
}

/// OV170-309: before any setting or host changes, list what the user changed in Hive's own
/// installed files, so the update always ends with the program, settings and hosts in step.
/// A selected host whose app holds its files open is recorded as pending here (OV170-340); the
/// apply that follows tries it once more and otherwise leaves it to a later command. The
/// caller holds the setup lock.
fn settle_user_edits(
    root: &Path,
    cap: &cap_std::fs::Dir,
    selected: Route,
    legacy_parent: Option<&LegacyCompletion<'_>>,
    config: Option<&UserSetupConfig>,
) -> Result<Vec<Recovered>, SetupError> {
    let legacy_parent = legacy_parent.is_some();
    // These routes only ask or report, so they change nothing.
    if selected == Route::NeedsInput || (legacy_parent && selected == Route::PreserveDraft) {
        return Ok(Vec::new());
    }
    let settled = user_edits::settle(root, cap).map_err(SetupError::Conflict)?;
    for host in settled.held {
        if config.is_none_or(|config| config.selected_hosts.contains(&host)) {
            user_setup::park_held_host(root, host).map_err(SetupError::Conflict)?;
        }
    }
    Ok(settled.recovered)
}

/// How the update restarts after an unfinished operation it cannot resume.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Restart {
    /// Ask the setup questions again instead of applying the saved settings.
    questions: bool,
    /// The operation's record is damaged or bound to another target (OV170-088), so nothing of
    /// that operation is reused: it is set aside and this update starts fresh.
    fresh: bool,
}

/// With saved settings and an unfinished operation (mid-apply or recoverable failure):
/// - its record is damaged or bound to another target: start fresh. A terminal says so and
///   asks the setup questions again; a machine run says so in its result.
/// - another build left it (only answer, intent or migration digests differ): a terminal asks
///   whether to continue with the saved settings or start over. `None`: ask that question
///   ([`ask_start_over`]) and come back with the answer in `start_over`.
fn restart_choice<R: BufRead, W: Write>(
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
    saved: bool,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
    start_over: Option<bool>,
) -> Result<Option<Restart>, SetupError> {
    let Some(progress) = snapshot.progress.as_ref().filter(|progress| {
        saved
            && mode != InteractionMode::NeedsInput
            && matches!(
                progress.phase,
                ProgressPhase::Applying | ProgressPhase::RecoverableFailure
            )
    }) else {
        return Ok(Some(Restart::default()));
    };
    let terminal_mode = mode == InteractionMode::Terminal;
    if store.lifecycle_damaged(progress) {
        if terminal_mode {
            let (ko, en) = fresh_start_sentence();
            terminal.say(ko, en)?;
        }
        return Ok(Some(Restart {
            questions: terminal_mode,
            fresh: true,
        }));
    }
    if !terminal_mode || !store.lifecycle_from_other_build(progress) {
        return Ok(Some(Restart::default()));
    }
    Ok(start_over.map(|questions| Restart {
        questions,
        fresh: false,
    }))
}

fn fresh_start_sentence() -> (&'static str, &'static str) {
    (
        "끝나지 않은 설정 갱신의 기록이 손상됐거나 다른 위치의 것이라 그 작업의 답을 쓰지 않고 증거로 따로 보관했습니다. 이번 갱신은 처음부터 새로 시작합니다.",
        "An unfinished settings update had a damaged record or one bound to another location, so its answers are not reused; it was kept aside as evidence. This update starts fresh.",
    )
}

/// A fresh start is reported in the message (human output) and in `data` (JSON).
fn with_fresh_start_notice(
    mut result: ActionResult,
    fresh: bool,
    language: InterfaceLanguage,
) -> ActionResult {
    if !fresh {
        return result;
    }
    let (ko, en) = fresh_start_sentence();
    let sentence = if language == InterfaceLanguage::Ko {
        ko
    } else {
        en
    };
    result.message = format!("{} {sentence}", result.message);
    let data = result.data.get_or_insert_with(|| json!({}));
    data["lifecycle_start_fresh"] = json!(true);
    data["lifecycle_answers_reused"] = json!(false);
    result
}

/// An earlier build left an unfinished update that this build cannot resume. Continuing (the
/// default, also on empty input or end of input) applies the saved settings again; starting over
/// asks the setup questions again. Either way the old operation is set aside as evidence.
fn ask_start_over<R: BufRead, W: Write>(terminal: &mut Terminal<R, W>) -> Result<bool, SetupError> {
    terminal.say(
        "이전 빌드가 끝내지 못한 설정 갱신이 남아 있습니다. 이 빌드는 그 작업을 이어 갈 수 없어 기록을 따로 보관합니다.
    1. 저장된 설정으로 계속 (권장)
    2. 설정 질문부터 다시 시작
선택 [1]:",
        "An earlier build left a settings update unfinished. This build cannot resume it, so its record is kept aside.
    1. Continue with the saved settings (recommended)
    2. Start over from the setup questions
Choice [1]:",
    )?;
    let mut line = String::new();
    terminal
        .reader
        .read_line(&mut line)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    Ok(line.trim() == "2")
}

/// Retire interrupted progress that the current executable could never finish.
fn retire_unresumable(
    root: &Path,
    cap: &cap_std::fs::Dir,
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
    existing: Option<&[u8]>,
) -> Result<bool, SetupError> {
    if retire_stale_monitor_preview(root, cap, store, snapshot, existing)? {
        return Ok(true);
    }
    // Only with valid saved settings: the fresh update applies them again.
    if existing.is_none() {
        return Ok(false);
    }
    retire_other_catalog_progress(cap, store, &store.load()?)
}

/// An interrupted update recorded by an earlier product binds that product's question catalog.
/// An operation another build left unfinished is retired the same way: that build computed its
/// answer or intent digests differently, so this build can never resume it.
/// The same holds when the operation's lifecycle record is damaged (OV170-088): it can never
/// complete, so it is retired and the damaged record is quarantined as evidence.
/// The new executable can neither resume it (`setup recovery inputs changed`) nor discard it (a
/// confirmed setup must be resumed), so the user would be stuck forever. Retire it as a
/// recoverable failure and keep the saved settings exactly as they are: they already passed
/// validation, and the fresh update applies them again with the current catalog.
fn retire_other_catalog_progress(
    cap: &cap_std::fs::Dir,
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
) -> Result<bool, SetupError> {
    let stale = |snapshot: &ProgressSnapshot| {
        snapshot.progress.as_ref().is_some_and(|progress| {
            matches!(
                progress.phase,
                ProgressPhase::Applying | ProgressPhase::RecoverableFailure
            ) && (!store.questions_match(progress)
                || store.lifecycle_damaged(progress)
                || store.lifecycle_from_other_build(progress))
        })
    };
    if !stale(snapshot) {
        return Ok(false);
    }
    let _lease = crate::user_install::lock_user_setup(cap).map_err(SetupError::Conflict)?;
    // Recheck under the lease: another process may have advanced the operation meanwhile.
    let snapshot = store.load()?;
    if !stale(&snapshot) {
        return Ok(false);
    }
    store.record_retired_failure(snapshot.progress.as_ref().expect("stale progress"))?;
    store.clear(&snapshot)?;
    Ok(true)
}

/// An interrupted update that never checkpointed settings can bind a monitor choice that no
/// longer exists; resuming it would fail the same way forever. Retire that operation as a
/// recoverable failure so the next route previews the live monitor choice again. Answered
/// questions or a recorded monitor stop for the operation keep the saved progress.
fn retire_stale_monitor_preview(
    root: &Path,
    cap: &cap_std::fs::Dir,
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
    existing: Option<&[u8]>,
) -> Result<bool, SetupError> {
    if stale_monitor_candidate(snapshot, existing).is_none() {
        return Ok(false);
    }
    let _lease = crate::user_install::lock_user_setup(cap).map_err(SetupError::Conflict)?;
    // Recheck under the lease: another process may have advanced the operation meanwhile.
    let snapshot = store.load()?;
    let existing = crate::user_install::read_user_setup_file(
        cap,
        Path::new(user_setup::USER_SETUP_RELATIVE),
        user_setup::MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?;
    let Some((progress, saved)) = stale_monitor_candidate(&snapshot, existing.as_deref()) else {
        return Ok(false);
    };
    let monitor_error =
        |error: crate::run::AdapterError| SetupError::Conflict(error.message().into());
    if crate::usage_monitor::setup_stop_recorded(root, &progress.operation_id, &saved.config_digest)
        .map_err(monitor_error)?
        || crate::usage_monitor::inspect_setup_choice(root).map_err(monitor_error)? == *saved
    {
        return Ok(false);
    }
    store.record_retired_failure(progress)?;
    let backup = user_setup::progress_store::recovery_path(progress)?;
    if let Some(bytes) =
        crate::user_install::read_user_setup_file(cap, &backup, user_setup::MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?
            .filter(|bytes| {
                user_setup::progress_store::optional_digest(Some(bytes))
                    == progress.base_config_digest
            })
    {
        crate::user_install::replace_user_setup_file(cap, &backup, Some(&bytes), None)
            .map_err(SetupError::Conflict)?;
    }
    store.clear(&snapshot)?;
    Ok(true)
}

/// Interrupted progress whose settings were never checkpointed and whose monitor-bound
/// questions are unanswered, with the monitor choice its preview saved.
fn stale_monitor_candidate<'a>(
    snapshot: &'a ProgressSnapshot,
    existing: Option<&[u8]>,
) -> Option<(
    &'a user_setup::progress_store::SetupProgress,
    &'a crate::usage_monitor::SavedMonitorChoice,
)> {
    let progress = snapshot.progress.as_ref().filter(|progress| {
        matches!(
            progress.phase,
            ProgressPhase::Applying | ProgressPhase::RecoverableFailure
        )
    })?;
    let saved = progress
        .legacy_migration
        .as_ref()
        .map(|binding| &binding.monitor_choice)
        .or(progress.monitor_stop.as_ref())?;
    let answered = match &progress.legacy_migration {
        Some(binding) => binding
            .questions
            .iter()
            .any(|id| progress.answered_questions.contains_key(id)),
        None => !progress.answered_questions.is_empty(),
    };
    (!answered
        && user_setup::progress_store::optional_digest(existing) == progress.base_config_digest)
        .then_some((progress, saved))
}

fn finish_result<R: BufRead, W: Write>(
    root: &Path,
    (selected, fresh): (Route, bool),
    terminal: &mut Terminal<R, W>,
    (before, prior_version): (Option<&serde_json::Value>, Option<&str>),
    application: Result<ActionResult, SetupError>,
) -> Result<ActionResult, SetupError> {
    let mut result =
        application.unwrap_or_else(|error| super::messages::failure(&error, terminal.language));
    result.action = crate::user_install::HANDOFF_ACTION;
    if result.exit_code != 0 {
        let stage = if selected == Route::Recover {
            Stage::Resume
        } else {
            Stage::Apply
        };
        advise(root, stage, &mut result, terminal.language);
        super::update_summary::incomplete(root, &mut result);
    }
    if result.exit_code == 0 {
        let cap =
            crate::user_install::open_user_root_for_setup(root).map_err(SetupError::Conflict)?;
        let saved = user_setup::load_operational_config(&cap)?
            .ok_or_else(|| SetupError::Verification("updated settings are missing".into()))?;
        terminal.language = saved.interface_language;
        let pending = user_setup::migration::pending_questions(&saved);
        result.code = if pending.is_empty() {
            "hive.user-update-complete"
        } else {
            "hive.user-update-complete-pending-input"
        };
        result.data.get_or_insert_with(|| json!({}))["settings_draft_preserved"] =
            json!(selected == Route::PreserveDraft);
        super::update_summary::complete(root, before, prior_version, &saved, &mut result)?;
        result.message = match terminal.language {
            InterfaceLanguage::Ko => if pending.is_empty() {"사용자 설정과 지침 갱신·검증 완료"} else {"사용자 지침 갱신·검증 완료. 기존 사용량 모니터 선택을 보존했으며 선택 질문은 보류했습니다."},
            InterfaceLanguage::En => if pending.is_empty() {"User settings and guidance updated and verified"} else {"User guidance updated and verified. Your usage monitor choice was kept; optional questions remain."},
        }.into();
        if result
            .data
            .as_ref()
            .is_some_and(|data| data["monitor_activation"]["runtime_verification"] == "unverified")
        {
            result.message.push_str(match terminal.language {
                InterfaceLanguage::Ko => " 사용량 모니터가 다시 켜졌는지는 확인하지 못했습니다. 확인: `hive usage monitor status`",
                InterfaceLanguage::En => " Hive could not confirm that the usage monitor is running again. Check: `hive usage monitor status`",
            });
        }
        if let Some(line) = unfinished_hosts(result.data.as_ref(), terminal.language) {
            result.message.push_str(&line);
        }
        if saved.backup.mode.is_none() {
            // OV170-189: no terminal answered the one-time backup question; it waits. Only a
            // flag, so the machine result stays within its 8 KiB budget.
            result.data.get_or_insert_with(|| json!({}))["backup_question_pending"] = json!(true);
        }
        rename_sub_function_settings(root, terminal.language, &mut result);
    }
    user_edits::attach(root, terminal.language, &mut result);
    Ok(with_fresh_start_notice(result, fresh, terminal.language))
}

/// OV170-357: a host this update could not finish is named in the message as well, unless its
/// own pending notice names it already.
fn unfinished_hosts(
    data: Option<&serde_json::Value>,
    language: InterfaceLanguage,
) -> Option<String> {
    let data = data?;
    let hosts = data["unverified_hosts"]
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .filter(|host| !data["pending_host_refresh"][*host].is_object())
        .map(|host| {
            data["unverified_reasons"][host]
                .as_str()
                .map_or_else(|| host.to_owned(), |reason| format!("{host} ({reason})"))
        })
        .collect::<Vec<_>>()
        .join(", ");
    (!hosts.is_empty()).then(|| match language {
        InterfaceLanguage::Ko => {
            format!(". 다음 호스트는 갱신하거나 확인하지 못했습니다: {hosts}.")
        }
        InterfaceLanguage::En => {
            format!(". These hosts could not be updated or checked: {hosts}.")
        }
    })
}

/// OV170-072: rename the user roster's old `[gods]` table to `[sub_functions]`, and list it in
/// `data.renamed_settings`. A roster that cannot be renamed safely is left as it is, reported
/// for a rename by hand.
fn rename_sub_function_settings(
    root: &Path,
    language: InterfaceLanguage,
    result: &mut ActionResult,
) {
    // The update itself already succeeded; a failed rename leaves the readable old names.
    let entries = match crate::roster::rename_user_roster(root) {
        Ok(entries) if entries.is_empty() => return,
        Ok(entries) => entries,
        Err(reason) => vec![json!({"path": ".hive/roster.toml", "from": "[gods]",
            "to": "[sub_functions]", "status": "refused", "reason": reason})],
    };
    let renamed = entries.iter().any(|entry| entry["status"] == "renamed");
    if renamed {
        result.changed_paths.push(".hive/roster.toml".to_owned());
    }
    let pairs = entries
        .iter()
        .map(|entry| {
            format!(
                "{} → {}",
                entry["from"].as_str().unwrap_or(""),
                entry["to"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let reason = entries
        .first()
        .and_then(|entry| entry["reason"].as_str())
        .unwrap_or("");
    let sentence = match (language, renamed) {
        (InterfaceLanguage::Ko, true) => {
            format!(" ~/.hive/roster.toml의 옛 이름을 바꿨습니다({pairs}).")
        }
        (InterfaceLanguage::En, true) => {
            format!(" Renamed old names in ~/.hive/roster.toml ({pairs}).")
        }
        (InterfaceLanguage::Ko, false) => {
            format!(
                " ~/.hive/roster.toml은 옛 이름을 그대로 둡니다({pairs}). 직접 바꿔 주세요: {reason}"
            )
        }
        (InterfaceLanguage::En, false) => format!(
            " ~/.hive/roster.toml keeps its old names ({pairs}); rename them by hand: {reason}"
        ),
    };
    result.message.push_str(&sentence);
    let data = result.data.get_or_insert_with(|| json!({}));
    data["renamed_settings"] = json!(entries);
}

/// The caller holds the setup lock; an older updater's apply worker joins it.
fn apply_saved(
    root: &Path,
    cap: cap_std::fs::Dir,
    store: &ProgressStore,
    snapshot: &user_setup::progress_store::ProgressSnapshot,
    config: &UserSetupConfig,
    existing: Option<&[u8]>,
    legacy_parent: Option<&LegacyCompletion<'_>>,
) -> Result<ActionResult, SetupError> {
    let mut progress = legacy::transition_progress(root, store, config)?;
    if let Some(context) = legacy_parent {
        if !context.budget.is_connected() || context.budget.apply_deadline().is_none() {
            return Ok(interactive::pending(
                config.interface_language,
                "hive.update-input-pending",
            ));
        }
        super::host_scope::bind(&mut progress, context.hosts, false, true)?;
    }
    super::application::begin(store, snapshot, &mut progress)?;
    let bytes = serde_json::to_vec(&progress.answers)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    let arguments = user_setup::Arguments {
        answers: "saved:update".into(),
        mode: user_setup::SetupMode::Apply,
        user_root: root.to_owned(),
        root_cap: cap,
    };
    let applied = if let Some(context) = legacy_parent {
        super::worker::apply(
            &arguments,
            &bytes,
            existing,
            &progress.operation_id,
            context.budget,
        )
    } else {
        legacy::apply(&arguments, &bytes, existing, &progress)
    };
    super::application::finish(store, &progress, applied)
}

fn preserve_draft(
    root: &Path,
    cap: cap_std::fs::Dir,
    existing: &[u8],
) -> Result<ActionResult, SetupError> {
    let _lease = crate::user_install::lock_user_setup(&cap).map_err(SetupError::Conflict)?;
    let mut arguments = user_setup::Arguments {
        answers: "saved:update-preserve-draft".into(),
        mode: user_setup::SetupMode::Validate,
        user_root: root.to_owned(),
        root_cap: cap,
    };
    let mut applied = if let Ok(validated) = user_setup::execute_answers(
        &arguments,
        existing,
        user_setup::SetupBase::Expected(Some(existing)),
    ) {
        validated
    } else {
        arguments.mode = user_setup::SetupMode::Apply;
        let applied = user_setup::execute_answers(
            &arguments,
            existing,
            user_setup::SetupBase::Expected(Some(existing)),
        )?;
        arguments.mode = user_setup::SetupMode::Validate;
        user_setup::execute_answers(&arguments, existing, user_setup::SetupBase::Current)?;
        applied
    };
    // OV170-345: settings and host files are in place; a monitor that is not is only a notice.
    if let Err(failure) = crate::usage_monitor::upgrade_existing(root) {
        super::monitor_start::report_unverified(
            &mut applied,
            Some(super::monitor_start::not_resumed(&failure)),
        );
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn existing() -> UserSetupConfig {
        user_setup::parse_and_validate_installed_config(&serde_json::to_vec(&json!({"schema_version":1,"interface_language":"ko",
            "wiki":{"language":"ko"},"profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},
            "selected_hosts":["codex"],"skills":{"mode":"all"},"usage_monitor":{"enabled":false,"threshold_remaining_percent":5}})).unwrap()).unwrap()
    }

    /// OV170-189 (d): a setup made before 0.17.0 has no backup answer. A terminal update asks
    /// the backup question once; a machine update or an older parent's update never asks and
    /// keeps the default folder. A setup that already answered is never asked.
    #[test]
    fn only_a_terminal_update_of_an_unanswered_setup_asks_the_backup_folder() {
        let old = existing();
        assert_eq!(old.backup, user_setup::BackupPreferences::default());
        for mode in [InteractionMode::NonInteractive, InteractionMode::Terminal] {
            assert_eq!(route(Some(&old), None, false, mode), Route::ApplySaved);
        }
        assert!(asks_backup(&old, InteractionMode::Terminal, false));
        assert!(!asks_backup(&old, InteractionMode::Terminal, true));
        assert!(!asks_backup(&old, InteractionMode::NonInteractive, false));
        assert!(!asks_backup(&old, InteractionMode::NeedsInput, false));
        // The unanswered setup is rewritten without a `backup` group: its bytes stay.
        let saved = String::from_utf8(user_setup::canonical_config(&old).unwrap()).unwrap();
        assert!(!saved.contains("backup"), "{saved}");
        let mut answered = old.clone();
        answered.backup = user_setup::BackupPreferences::default_answer();
        assert!(!asks_backup(&answered, InteractionMode::Terminal, false));
        answered.backup = user_setup::BackupPreferences {
            mode: Some(user_setup::BackupMode::Custom),
            location: Some("F:\\hive-backups".into()),
        };
        assert!(!asks_backup(&answered, InteractionMode::Terminal, false));
    }

    fn ask(root: &Path, input: &str) -> (Option<user_setup::BackupPreferences>, String) {
        let mut terminal = Terminal {
            reader: Cursor::new(input.as_bytes().to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let answer = ask_backup_once(root, &mut terminal).unwrap();
        (answer, String::from_utf8(terminal.writer).unwrap())
    }

    /// OV170-189 (b)(d): the update's one question saves the default answer too; stopping
    /// saves nothing, so the question waits; a refused folder is asked again.
    #[test]
    fn the_update_backup_question_saves_an_answer_or_waits() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let (answer, screen) = ask(&root, "1\n");
        assert_eq!(
            answer,
            Some(user_setup::BackupPreferences::default_answer())
        );
        assert_eq!(
            screen.matches("Where should Hive keep the backups").count(),
            1
        );
        assert!(screen.contains("This is asked"), "{screen}");
        assert_eq!(
            ask(&root, "\n").0,
            Some(user_setup::BackupPreferences::default_answer())
        );
        assert_eq!(ask(&root, "").0, None);
        assert_eq!(ask(&root, ":cancel\n").0, None);
        assert_eq!(ask(&root, "2\n").0, None);
        let other = tempfile::tempdir().unwrap();
        let real = other.path().canonicalize().unwrap().display().to_string();
        let folder = PathBuf::from(real.trim_start_matches(r"\\?\")).join("hive-backups");
        let input = format!("2\nrelative\\folder\n{}\n", folder.display());
        let (answer, screen) = ask(&root, &input);
        assert_eq!(
            answer,
            Some(user_setup::BackupPreferences {
                mode: Some(user_setup::BackupMode::Custom),
                location: Some(folder.display().to_string()),
            })
        );
        assert_eq!(screen.matches("Enter the full path").count(), 2, "{screen}");
        assert!(folder.is_dir());
    }

    /// OV170-189 (d): a machine update (handoff, first run) of a setup without a backup answer
    /// never reads input or shows the backup question, so it cannot wait for an answer.
    #[test]
    fn a_machine_update_never_waits_for_the_backup_question() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, user_setup::canonical_config(&existing()).unwrap()).unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new(b"2\nF:\\hive-backups\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let _ = complete(root.path(), InteractionMode::NonInteractive, &mut terminal);
        assert_eq!(terminal.reader.position(), 0);
        let screen = String::from_utf8(terminal.writer).unwrap();
        assert!(
            !screen.contains("Where should Hive keep the backups"),
            "{screen}"
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("backup:"), "{saved}");
    }

    /// OV170-187: an update never asks the worker limit, answered or not; a saved answer stays
    /// and a setup without one keeps its bytes (3 workers).
    #[test]
    fn an_update_never_asks_the_worker_limit() {
        let mut answered = existing();
        answered.backup = user_setup::BackupPreferences::default_answer();
        let mut custom = answered.clone();
        custom.worker_limit = user_setup::WorkerLimitPreferences {
            mode: Some(user_setup::WorkerLimitMode::Custom),
            count: Some(5),
        };
        for (saved, expected) in [(answered, None), (custom, Some(5))] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = user_setup::canonical_config(&saved).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            for mode in [InteractionMode::NonInteractive, InteractionMode::Terminal] {
                let mut terminal = Terminal {
                    reader: Cursor::new(b"3\n7\n".to_vec()),
                    writer: Vec::new(),
                    language: InterfaceLanguage::En,
                };
                let _ = complete(root.path(), mode, &mut terminal);
                assert_eq!(terminal.reader.position(), 0);
                let screen = String::from_utf8(terminal.writer).unwrap();
                assert!(!screen.contains("How many workers"), "{screen}");
                // OV170-436: an update asks no work style either.
                assert!(!screen.contains("How should the AI work"), "{screen}");
            }
            let reread =
                user_setup::parse_and_validate_installed_config(&std::fs::read(&path).unwrap())
                    .unwrap();
            assert_eq!(reread.worker_limit.count, expected);
            assert_eq!(reread.work_style, None);
            if expected.is_none() {
                assert_eq!(reread.worker_limit.limit(), Some(3));
                assert!(!String::from_utf8(std::fs::read(&path).unwrap())
                    .unwrap()
                    .contains("worker_limit"));
            }
        }
    }

    #[test]
    fn machine_updates_preserve_existing_choices_and_unconfirmed_drafts() {
        let old = existing();
        assert_eq!(
            route(Some(&old), None, false, InteractionMode::NonInteractive),
            Route::ApplySaved
        );
        // OV170-089 3.3: a terminal update defers the questions too.
        assert_eq!(
            route(Some(&old), None, false, InteractionMode::Terminal),
            Route::ApplySaved
        );
        assert_eq!(
            route(
                Some(&old),
                Some(ProgressPhase::AwaitingAnswers),
                true,
                InteractionMode::NonInteractive
            ),
            Route::PreserveDraft
        );
        assert_eq!(
            route(
                Some(&old),
                Some(ProgressPhase::AwaitingAnswers),
                true,
                InteractionMode::Terminal
            ),
            Route::PreserveDraft
        );
        assert_eq!(
            route(
                Some(&old),
                Some(ProgressPhase::Applying),
                true,
                InteractionMode::NonInteractive
            ),
            Route::Recover
        );
    }

    #[test]
    fn fresh_noninteractive_completion_returns_input_needed_without_writes_or_reads() {
        let root = tempfile::tempdir().unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new(b"yes\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let result = complete(root.path(), InteractionMode::NonInteractive, &mut terminal).unwrap();
        assert_eq!(result.code, "hive.update-input-pending");
        assert_eq!(terminal.reader.position(), 0);
        assert_eq!(terminal.writer, Vec::<u8>::new());
        assert!(!root.path().join(".hive").exists());
    }

    #[test]
    fn completion_rejects_ambiguous_or_relative_input_modes() {
        assert!(parse(&[
            "--user-root".into(),
            "relative".into(),
            "--interaction".into(),
            "terminal".into()
        ])
        .is_err());
        assert!(parse(&[
            "--interaction".into(),
            "terminal".into(),
            "--interaction".into(),
            "non-interactive".into()
        ])
        .is_err());
        assert_eq!(
            route(
                None,
                Some(ProgressPhase::Applying),
                false,
                InteractionMode::NonInteractive
            ),
            Route::Recover
        );
        assert_eq!(
            route(None, None, false, InteractionMode::Terminal),
            Route::Questions
        );
    }

    #[test]
    fn legacy_machine_completion_never_reads_input_or_replaces_an_unconfirmed_draft() {
        let root = tempfile::tempdir().unwrap();
        let config = existing();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = user_setup::canonical_config(&config).unwrap();
        std::fs::write(&path, &original).unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let progress = legacy::transition_progress(root.path(), &store, &config).unwrap();
        store.save(&store.load().unwrap(), &progress).unwrap();
        let draft_path = root.path().join(&store.relative);
        let draft = std::fs::read(&draft_path).unwrap();
        let budget = crate::update_bridge::LegacyBudget::testing();
        let context = LegacyCompletion {
            budget: &budget,
            hosts: &["codex".into()],
        };
        let mut terminal = Terminal {
            reader: Cursor::new(b"yes\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let result = complete_bound(
            root.path(),
            InteractionMode::NonInteractive,
            &mut terminal,
            Some(&context),
            None,
        )
        .unwrap();
        assert_eq!(result.status, "needs-input");
        assert_eq!(terminal.reader.position(), 0);
        assert_eq!(terminal.writer, Vec::<u8>::new());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read(&draft_path).unwrap(), draft);
        assert!(!root.path().join(".hive/history/lifecycle").exists());
    }

    fn stale_legacy_progress(
        root: &Path,
        configure: impl FnOnce(&mut user_setup::progress_store::SetupProgress),
    ) -> (ProgressStore, Vec<u8>) {
        let config = existing();
        let path = root.join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = user_setup::canonical_config(&config).unwrap();
        std::fs::write(&path, &original).unwrap();
        let store = ProgressStore::open(root, None).unwrap();
        let mut progress = legacy::transition_progress(root, &store, &config).unwrap();
        // The preview saw a monitor configuration that the failed update no longer has.
        progress.legacy_migration.as_mut().unwrap().monitor_choice =
            crate::usage_monitor::SavedMonitorChoice {
                enabled: false,
                configured: true,
                config_digest: hive_core::sha256_digest(b"vanished monitor configuration"),
            };
        progress.phase = ProgressPhase::Applying;
        configure(&mut progress);
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        (store, original)
    }

    fn retire(root: &Path, store: &ProgressStore, original: &[u8]) -> bool {
        let cap = crate::user_install::open_user_root_for_setup(root).unwrap();
        retire_stale_monitor_preview(root, &cap, store, &store.load().unwrap(), Some(original))
            .unwrap()
    }

    #[test]
    fn resumed_legacy_update_rederives_preview_when_saved_monitor_choice_is_gone() {
        let root = tempfile::tempdir().unwrap();
        let (store, original) = stale_legacy_progress(root.path(), |_| {});

        assert!(retire(root.path(), &store, &original));

        assert!(store.load().unwrap().progress.is_none());
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            original
        );
        let config = existing();
        let fresh = legacy::transition_progress(root.path(), &store, &config).unwrap();
        assert_eq!(
            fresh.legacy_migration.unwrap().monitor_choice,
            crate::usage_monitor::inspect_saved_choice(root.path()).unwrap()
        );
    }

    #[test]
    fn update_retires_progress_bound_to_an_earlier_question_catalog() {
        let root = tempfile::tempdir().unwrap();
        let config = existing();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = user_setup::canonical_config(&config).unwrap();
        std::fs::write(&path, &original).unwrap();
        // The earlier product saved progress and its lifecycle intent with its own catalog.
        let earlier = ProgressStore::open(root.path(), None)
            .unwrap()
            .with_catalog_digest(hive_core::sha256_digest(b"earlier product catalog"));
        let mut progress = legacy::transition_progress(root.path(), &earlier, &config).unwrap();
        progress.phase = ProgressPhase::Applying;
        progress
            .answered_questions
            .insert("usage-monitor-enabled".into(), 1);
        earlier.save(&earlier.load().unwrap(), &progress).unwrap();
        earlier.record_applying(&progress).unwrap();

        let store = ProgressStore::open(root.path(), None).unwrap();
        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
        assert!(!store.questions_match(store.load().unwrap().progress.as_ref().unwrap()));

        assert!(retire_other_catalog_progress(&cap, &store, &store.load().unwrap()).unwrap());

        assert!(store.load().unwrap().progress.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let receipt: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.path().join(format!(
                ".hive/history/lifecycle/{}.json",
                progress.operation_id
            )))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(receipt["phase"], "recoverable-failure");
        // Current-catalog progress is never retired by this rule.
        let (current, _) = stale_legacy_progress(root.path(), |_| {});
        assert!(!retire_other_catalog_progress(&cap, &current, &current.load().unwrap()).unwrap());
        assert!(current.load().unwrap().progress.is_some());
    }

    #[test]
    fn update_retires_progress_whose_lifecycle_record_is_damaged() {
        let root = tempfile::tempdir().unwrap();
        let config = existing();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = user_setup::canonical_config(&config).unwrap();
        std::fs::write(&path, &original).unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = legacy::transition_progress(root.path(), &store, &config).unwrap();
        progress.phase = ProgressPhase::Applying;
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        let receipt = root.path().join(format!(
            ".hive/history/lifecycle/{}.json",
            progress.operation_id
        ));
        std::fs::write(&receipt, b"{damaged").unwrap();
        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();

        assert!(retire_other_catalog_progress(&cap, &store, &store.load().unwrap()).unwrap());

        // The operation can never complete, so it is retired; settings stay exactly as saved
        // and the damaged record is kept in quarantine (OV170-088, U4).
        let snapshot = store.load().unwrap();
        assert!(snapshot.progress.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!receipt.exists());
        let item = &snapshot.quarantined[0];
        assert_eq!(item.field, "document");
        assert_eq!(
            std::fs::read(root.path().join(&item.moved_to)).unwrap(),
            b"{damaged"
        );
    }

    /// The PC state after a 0.17.0-test.14 update failed midway (an Antigravity plugin move was
    /// denied), anonymized: progress mid-apply at `usage-monitor-enabled` with saved answers, and a
    /// `recoverable-failure` record without `package_version` whose intent digest that build
    /// computed over its own `target_id` form (device-bound, before U5 re-binding). Returns the
    /// store, the saved settings, the record path and the saved progress answers.
    fn left_by_test_14(
        root: &Path,
        edit: impl FnOnce(&mut serde_json::Value),
    ) -> (ProgressStore, Vec<u8>, PathBuf, serde_json::Value) {
        let config = existing();
        let path = root.join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = user_setup::canonical_config(&config).unwrap();
        std::fs::write(&path, &original).unwrap();
        let store = ProgressStore::open(root, None).unwrap();
        let mut progress = legacy::transition_progress(root, &store, &config).unwrap();
        progress.phase = ProgressPhase::Applying;
        progress.step = "usage-monitor-enabled".into();
        progress.setup_mode = Some("custom".into());
        progress.answers["preference_decisions"] = json!({"/interface_language": {
            "changed_in_version": "0.15.2", "decided_at": 1_794_741_780_u64,
            "input_channel": "answers-file", "origin": "explicit", "policy_version": "0.15.2",
            "question_id": null, "question_revision": null, "scope": "user",
            "value_digest": hive_core::sha256_digest(b"ko")}});
        store.save(&store.load().unwrap(), &progress).unwrap();
        store.record_applying(&progress).unwrap();
        let receipt_path = root.join(format!(
            ".hive/history/lifecycle/{}.json",
            progress.operation_id
        ));
        // test.14 stored and digested a target_id that test.15 re-binds on read.
        let legacy_target = hive_core::sha256_digest(b"setup-target-v1:user:device:inode");
        let mut earlier = serde_json::to_value(&progress).unwrap();
        earlier["binding"]["target_id"] = json!(legacy_target);
        earlier.as_object_mut().unwrap().remove("phase");
        let progress_path = root.join(&store.relative);
        let stored = std::fs::read_to_string(&progress_path).unwrap();
        let current_target = progress.binding.target_id.clone();
        assert!(stored.contains(&current_target));
        std::fs::write(
            &progress_path,
            stored.replace(&current_target, &legacy_target),
        )
        .unwrap();
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
        receipt.as_object_mut().unwrap().remove("package_version");
        receipt["binding"]["target_id"] = json!(legacy_target);
        receipt["phase"] = json!("recoverable-failure");
        receipt["intent_digest"] =
            json!(hive_core::preferences::declaration_digest(&earlier).unwrap());
        edit(&mut receipt);
        std::fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt).unwrap()).unwrap();
        (store, original, receipt_path, progress.answers)
    }

    #[test]
    fn update_retires_an_operation_another_build_left_in_recoverable_failure() {
        let root = tempfile::tempdir().unwrap();
        let (store, original, receipt_path, answers) = left_by_test_14(root.path(), |_| {});
        let progress = store.load().unwrap().progress.unwrap();
        assert_eq!(progress.answers, answers);
        // Before the fix, resuming refused with an unnamed "lifecycle operation changed".
        let refused = store.record_failure(&progress).unwrap_err();
        assert!(refused.message().contains("`intent_digest`"), "{refused:?}");
        assert!(store.lifecycle_from_other_build(&progress));
        let receipt_bytes = std::fs::read(&receipt_path).unwrap();
        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();

        assert!(retire_other_catalog_progress(&cap, &store, &store.load().unwrap()).unwrap());

        // The operation is set aside with its record kept as evidence; the saved settings stay
        // exactly as they were and the update applies them again.
        let snapshot = store.load().unwrap();
        assert!(snapshot.progress.is_none());
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            original
        );
        assert!(!receipt_path.exists());
        let item = &snapshot.quarantined[0];
        assert_eq!(item.field, "operation");
        assert!(item.reason.contains("`intent_digest`"), "{}", item.reason);
        assert_eq!(
            std::fs::read(root.path().join(&item.moved_to)).unwrap(),
            receipt_bytes
        );
        assert_eq!(
            route(
                Some(&existing()),
                None,
                false,
                InteractionMode::NonInteractive
            ),
            Route::ApplySaved
        );
    }

    /// OV170-374: an apply that a killed 0.16.1 left unfinished holds its answers under the names
    /// of that release (update matrix run 51975013194, macOS 0.16.1). Retiring it checks those
    /// very bytes; every update stopped there with "setup progress contains an unknown setting".
    #[test]
    fn update_retires_a_killed_apply_that_holds_the_names_of_an_earlier_release() {
        let root = tempfile::tempdir().unwrap();
        let (store, original, _, _) = left_by_test_14(root.path(), |_| {});
        let path = root.path().join(&store.relative);
        let mut stored: serde_json::Value =
            serde_yaml::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let answers = stored["answers"].as_object_mut().unwrap();
        let mut usage = answers.remove("usage_monitor").unwrap();
        let group = usage.as_object_mut().unwrap();
        let threshold = group.remove("threshold_remaining_percent").unwrap();
        group.insert("stop_remaining_percent".into(), threshold);
        answers.insert("usage_guard".into(), usage);
        std::fs::write(&path, serde_yaml::to_string(&stored).unwrap()).unwrap();
        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();

        assert!(retire_other_catalog_progress(&cap, &store, &store.load().unwrap()).unwrap());

        assert!(store.load().unwrap().progress.is_none());
        assert!(!path.exists());
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            original
        );
    }

    #[test]
    fn update_refuses_a_same_build_or_tampered_lifecycle_record_by_field() {
        type Edit = fn(&mut serde_json::Value);
        let cases: [(&str, Edit); 3] = [
            // The record names this very build, so a digest change is not a build difference.
            ("candidate_digest", |receipt| {
                receipt["package_version"] = json!(env!("HIVE_PACKAGE_VERSION"));
                receipt["candidate_digest"] = json!(hive_core::sha256_digest(b"other answers"));
            }),
            ("before_digest", |receipt| {
                receipt["before_digest"] = json!(hive_core::sha256_digest(b"other settings"));
            }),
            ("catalog_digest", |receipt| {
                receipt["catalog_digest"] = json!(hive_core::sha256_digest(b"other catalog"));
            }),
        ];
        // A record bound to another target is not this target's record at all: OV170-088
        // sets it aside and the update starts fresh
        // (`a_record_bound_to_another_target_starts_fresh_without_its_answers`).
        for (field, edit) in cases {
            let root = tempfile::tempdir().unwrap();
            let (store, original, receipt_path, _) = left_by_test_14(root.path(), edit);
            let progress = store.load().unwrap().progress.unwrap();
            assert!(!store.lifecycle_from_other_build(&progress), "{field}");
            let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
            assert!(
                !retire_other_catalog_progress(&cap, &store, &store.load().unwrap()).unwrap(),
                "{field}"
            );
            let refused = store.record_failure(&progress).unwrap_err();
            let message = refused.message();
            assert!(
                message.contains(&format!("`{field}`")),
                "{field}: {message}"
            );
            assert!(
                !message.contains("lifecycle operation changed"),
                "{message}"
            );
            assert!(receipt_path.exists(), "{field}");
            assert!(store.load().unwrap().progress.is_some(), "{field}");
            assert_eq!(
                std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
                original
            );
        }
    }

    #[test]
    fn a_record_bound_to_another_target_starts_fresh_without_its_answers() {
        let root = tempfile::tempdir().unwrap();
        let (store, original, receipt_path, _) = left_by_test_14(root.path(), |receipt| {
            receipt["binding"]["path_digest"] = json!(hive_core::sha256_digest(b"elsewhere"));
        });
        let snapshot = store.load().unwrap();
        let progress = snapshot.progress.as_ref().unwrap();
        assert!(store.lifecycle_damaged(progress));
        assert!(!store.lifecycle_from_other_build(progress));
        let mut machine = Terminal {
            reader: Cursor::new(&b""[..]),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let restart = restart_choice(
            &store,
            &snapshot,
            true,
            InteractionMode::NonInteractive,
            &mut machine,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            restart,
            Restart {
                questions: false,
                fresh: true
            }
        );
        assert_eq!(machine.writer, Vec::<u8>::new());
        let mut person = Terminal {
            reader: Cursor::new(&b"1\n"[..]),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let restart = restart_choice(
            &store,
            &snapshot,
            true,
            InteractionMode::Terminal,
            &mut person,
            None,
        )
        .unwrap()
        .unwrap();
        // The terminal offers only a fresh start: the setup questions, never the record's answers.
        assert_eq!(
            restart,
            Restart {
                questions: true,
                fresh: true
            }
        );
        assert_eq!(person.reader.position(), 0);
        let shown = String::from_utf8(person.writer).unwrap().replace('\n', " ");
        assert!(shown.contains("This update starts fresh"), "{shown}");
        assert_eq!(
            route(
                Some(&existing()),
                None,
                restart.questions,
                InteractionMode::Terminal
            ),
            Route::Questions
        );

        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
        assert!(retire_other_catalog_progress(&cap, &store, &snapshot).unwrap());
        // The operation and its answers are gone; the record is kept aside as evidence.
        let after = store.load().unwrap();
        assert!(after.progress.is_none());
        assert!(!receipt_path.exists());
        assert!(!after.quarantined.is_empty());
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            original
        );
        let result = with_fresh_start_notice(completed(), true, InterfaceLanguage::En);
        assert!(
            result.message.ends_with("This update starts fresh."),
            "{}",
            result.message
        );
        let data = result.data.unwrap();
        assert_eq!(data["lifecycle_start_fresh"], true);
        assert_eq!(data["lifecycle_answers_reused"], false);
        let plain = with_fresh_start_notice(completed(), false, InterfaceLanguage::En);
        assert_eq!(plain.message, "done");
    }

    /// OV170-309: a waiting change is named in every result, with the conflict section's link after
    /// a success, and the suggested command holds no Windows verbatim prefix.
    #[test]
    fn every_result_names_the_waiting_user_edits() {
        let root = tempfile::tempdir().unwrap();
        let path = ".hive/marketplaces/antigravity/plugins/aigent-hive/skills/ship/SKILL.md";
        let folder = root.path().join(".hive/backups/user-edits");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("record.json"),
            serde_json::to_vec(&json!({"schema_version":1,"files":[{"host":"antigravity",
                "path":path,"original_digest":"sha256:00","edited_digest":"sha256:11",
                "waiting":true,"in_place":true}]}))
            .unwrap(),
        )
        .unwrap();
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            for exit_code in [0, 5] {
                let mut result = interactive::pending(language, "test");
                result.exit_code = exit_code;
                user_edits::attach(root.path(), language, &mut result);
                assert!(result.message.contains(path), "{}", result.message);
                let data = result.data.unwrap();
                assert_eq!(data["user_edits"]["count"], 1);
                assert_eq!(data["user_edits"]["files"][0]["path"], path);
                assert_eq!(
                    data["help_url"]
                        .as_str()
                        .is_some_and(|url| url.ends_with("#conflict")),
                    exit_code == 0
                );
                let next = result.next_action.unwrap_or_default();
                assert_eq!(next.contains("hive update repair"), exit_code == 0);
            }
        }
        let empty = tempfile::tempdir().unwrap();
        let mut quiet = interactive::pending(InterfaceLanguage::En, "test");
        let before = quiet.message.clone();
        user_edits::attach(empty.path(), InterfaceLanguage::En, &mut quiet);
        assert_eq!(quiet.message, before);
        #[cfg(windows)]
        assert_eq!(
            crate::update_bridge::resume_command(Path::new(r"\\?\C:\Users\me")),
            r"hive update --user-root 'C:\Users\me'"
        );
    }

    /// After this build's own update failed (an Antigravity-only user whose plugin folder was
    /// locked), the rerun resumes the recorded operation with its saved answers: no restart, no
    /// retirement and no question, in a terminal too.
    #[test]
    fn rerun_after_a_locked_host_resumes_without_questions() {
        let root = tempfile::tempdir().unwrap();
        let (store, original) = stale_legacy_progress(root.path(), |_| {});
        let progress = store.load().unwrap().progress.unwrap();
        store.record_failure(&progress).unwrap();
        let snapshot = store.load().unwrap();
        let mut person = Terminal {
            reader: Cursor::new(&b"2\n"[..]),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert_eq!(
            restart_choice(
                &store,
                &snapshot,
                true,
                InteractionMode::Terminal,
                &mut person,
                None
            )
            .unwrap()
            .unwrap(),
            Restart::default()
        );
        assert_eq!(person.reader.position(), 0);
        assert_eq!(person.writer, Vec::<u8>::new());
        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
        assert!(!retire_other_catalog_progress(&cap, &store, &snapshot).unwrap());
        assert_eq!(
            route(
                Some(&existing()),
                Some(ProgressPhase::Applying),
                false,
                InteractionMode::Terminal
            ),
            Route::Recover
        );
        assert_eq!(
            store.load().unwrap().progress.unwrap().answers,
            progress.answers
        );
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            original
        );
    }

    /// OV170-446: the record of an unfinished operation is needed to go on, so an update that
    /// may not read it stops before its first change and names it.
    #[test]
    fn an_unreadable_record_of_an_unfinished_operation_stops_before_any_change() {
        let root = tempfile::tempdir().unwrap();
        let (store, original) = stale_legacy_progress(root.path(), |_| {});
        let progress = store.load().unwrap().progress.unwrap();
        let record = format!(".hive/history/lifecycle/{}.json", progress.operation_id);
        let draft = root.path().join(&store.relative);
        let before = std::fs::read(&draft).unwrap();
        let Some(denied) =
            crate::user_install::backup::skipped::NoRead::new(&root.path().join(&record))
        else {
            return;
        };

        let result = first_run(root.path());

        assert_eq!(result.exit_code, 3, "{}", result.message);
        assert!(result.message.contains(&record), "{}", result.message);
        let next = result.next_action.unwrap().replace('\\', "/");
        let tool = if cfg!(windows) { "icacls" } else { "chmod" };
        assert!(next.contains(&record) && next.contains(tool), "{next}");
        drop(denied);
        assert_eq!(std::fs::read(&draft).unwrap(), before);
        assert_eq!(
            std::fs::read(root.path().join(user_setup::USER_SETUP_RELATIVE)).unwrap(),
            original
        );
        assert!(!root.path().join("hive-backups").exists());
    }

    fn completed() -> ActionResult {
        ActionResult {
            schema_version: 1,
            action: "UpdateHiveUser",
            status: "success",
            exit_code: 0,
            code: "hive.user-update-complete",
            message: "done".into(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: None,
        }
    }

    #[test]
    fn terminal_update_asks_to_continue_or_start_over_after_another_build() {
        for (input, start_over) in [
            (&b"\n"[..], false),
            (b"1\n", false),
            (b"2\n", true),
            (b"", false),
        ] {
            let mut terminal = Terminal {
                reader: Cursor::new(input),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            assert_eq!(ask_start_over(&mut terminal).unwrap(), start_over);
            let shown = String::from_utf8(terminal.writer).unwrap();
            assert!(
                shown.contains("Continue with the saved settings"),
                "{shown}"
            );
        }
    }

    #[test]
    fn resumed_update_retires_stale_preview_started_by_an_earlier_product() {
        let root = tempfile::tempdir().unwrap();
        let (store, original) = stale_legacy_progress(root.path(), |_| {});
        // The stuck operation was recorded by the public build this update replaces.
        let operation_id = store.load().unwrap().progress.unwrap().operation_id;
        let receipt_path = root
            .path()
            .join(format!(".hive/history/lifecycle/{operation_id}.json"));
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
        receipt["product_version"] = json!("0.0.1");
        receipt["migration"]["policy_version"] = json!("0.0.1");
        std::fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt).unwrap()).unwrap();

        assert!(retire(root.path(), &store, &original));

        assert!(store.load().unwrap().progress.is_none());
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
        assert_eq!(receipt["product_version"], "0.0.1");
        assert_eq!(receipt["phase"], "recoverable-failure");
    }

    #[test]
    fn resumed_legacy_update_keeps_answered_or_already_stopped_progress() {
        let answered = tempfile::tempdir().unwrap();
        let (store, original) = stale_legacy_progress(answered.path(), |progress| {
            progress
                .answered_questions
                .insert("usage-monitor-enabled".into(), 1);
        });
        assert!(!retire(answered.path(), &store, &original));
        assert!(store.load().unwrap().progress.is_some());

        let stopped = tempfile::tempdir().unwrap();
        let (store, original) = stale_legacy_progress(stopped.path(), |_| {});
        let operation_id = store.load().unwrap().progress.unwrap().operation_id;
        let journal = stopped
            .path()
            .join(".hive/runtime/usage-monitor/disable.json");
        std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
        std::fs::write(
            &journal,
            serde_json::to_vec(&json!({
                "operation_id": operation_id,
                "before_digest": hive_core::sha256_digest(b"vanished monitor configuration"),
                "after_digest": "absent"
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(!retire(stopped.path(), &store, &original));
        assert!(store.load().unwrap().progress.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn legacy_missing_settings_or_disconnected_parent_leave_no_new_progress() {
        let root = tempfile::tempdir().unwrap();
        let budget = crate::update_bridge::LegacyBudget::testing();
        let hosts = ["codex".into()];
        for disconnected in [false, true] {
            if disconnected {
                budget.disconnect();
            }
            let result = legacy_noninteractive(root.path(), &hosts, &budget);
            assert_eq!(result.status, "needs-input");
            assert!(result.next_action.is_some());
            assert!(!root.path().join(".hive").exists());
        }
    }

    // #407 결함 7 재현 (시작)
    /// `.hive/runtime/usage-monitor/` is registered as derived (`StartEmpty`), so U4 asks a
    /// damaged copy to be backed up, quarantined and started again. Today the saved-update
    /// route (`apply_saved` -> `legacy::transition_progress` -> `migration::review` ->
    /// `inspect_saved_choice`) returns `SetupError::Verification` instead.
    #[test]
    fn issue_407_defect_7_damaged_derived_monitor_state_does_not_block_an_update() {
        assert!(matches!(
            hive_core::state_registry::classify(".hive/runtime/usage-monitor/config.json")
                .map(|entry| entry.class),
            Some(hive_core::state_registry::StateClass::Derived)
        ));
        for (path, bytes) in [
            (
                ".hive/runtime/usage-monitor/config.json",
                &b"{\"enabled\": tr"[..],
            ),
            (".hive/runtime/usage-monitor/state.json", &b"{}"[..]),
        ] {
            let root = tempfile::tempdir().unwrap();
            let file = root.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, bytes).unwrap();
            let review = user_setup::migration::review(root.path(), &existing());
            assert!(review.is_ok(), "{path}: {:?}", review.err());
            let review = review.unwrap();
            assert!(!review.monitor_choice.configured, "{path}");
            assert!(!file.exists(), "{path} was not set aside");
            let moved = root
                .path()
                .join(".hive/quarantine")
                .read_dir()
                .unwrap()
                .flatten()
                .map(|day| {
                    day.path()
                        .join("runtime/usage-monitor")
                        .join(file.file_name().unwrap())
                })
                .find(|moved| moved.exists())
                .unwrap_or_else(|| panic!("{path} has no quarantined copy"));
            assert_eq!(std::fs::read(moved).unwrap(), bytes, "{path}");
        }
    }
    // #407 결함 7 재현 (끝)

    // #407 결함 12 재현: an old parent's update with a draft left by the old
    // `.hive/config/user-setup-progress.yml` ends in needs-input (exit 2).
    #[test]
    #[ignore = "#407 defect 12 reproduction"]
    fn issue_407_defect_12_legacy_parent_with_an_old_progress_file_finishes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, user_setup::canonical_config(&existing()).unwrap()).unwrap();
        std::fs::write(
            root.path().join(".hive/config/user-setup-progress.yml"),
            b"schema_version: 1\nstep: profile\nanswers: {}\n",
        )
        .unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert_eq!(
            store
                .load()
                .unwrap()
                .progress
                .map(|progress| progress.phase),
            Some(ProgressPhase::AwaitingAnswers),
            "precondition: the old file becomes an unconfirmed draft"
        );
        let budget = crate::update_bridge::LegacyBudget::testing();
        let context = LegacyCompletion {
            budget: &budget,
            hosts: &["codex".into()],
        };
        let mut terminal = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let result = complete_bound(
            root.path(),
            InteractionMode::NonInteractive,
            &mut terminal,
            Some(&context),
            None,
        )
        .unwrap();
        assert_ne!(
            (result.status, result.code),
            ("needs-input", "hive.update-input-pending")
        );
    }

    // #407 결함 12 재현: `preserve_draft` hands the saved v1 bytes to the strict parser, so a
    // `skills.mode: all` setup without `usage_monitor.threshold_remaining_percent` (0.8.0) fails.
    #[test]
    fn issue_407_defect_12_preserve_draft_accepts_an_installed_v1_setup() {
        let root = tempfile::tempdir().unwrap();
        let bytes = b"schema_version: 1\ninterface_language: ko\nwiki:\n  language: ko\nprofile:\n  contexts: [non-developer]\npersona:\n  id: balanced\nselected_hosts: [codex]\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n";
        user_setup::parse_and_validate_installed_config(bytes)
            .expect("precondition: the installed setup is valid");
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let (root, cap) =
            crate::user_install::open_canonical_user_root_for_setup(root.path()).unwrap();
        // The setup itself must be accepted. Unit tests never find an installed host program
        // (`usage::qualify_program`), so host activation then fails with the missing Codex;
        // that is not the refusal this test guards. Only `SetupError::Input` is a refusal.
        match preserve_draft(&root, cap, bytes) {
            Ok(_) => {}
            Err(SetupError::Input(message)) => panic!("the installed setup was refused: {message}"),
            Err(other) => assert!(
                other.message().contains("executable is unavailable"),
                "{other:?}"
            ),
        }
    }
    // #407 결함 12 재현 끝

    /// OV170-336 finding 6: while another command holds the setup lock, no completion touches
    /// anything, whoever started it, and the first run does not count that as a failed update.
    #[test]
    fn a_completion_waits_for_the_setup_lock_and_changes_nothing_without_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, user_setup::canonical_config(&existing()).unwrap()).unwrap();
        let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
        let entries = || {
            let mut names = std::fs::read_dir(root.path().join(".hive"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        let lease = setup_lock::lock(&cap).unwrap();
        let before = entries();
        let budget = crate::update_bridge::LegacyBudget::testing();
        for result in [
            first_run(root.path()),
            legacy_noninteractive(root.path(), &["codex".into()], &budget),
        ] {
            assert_eq!(result.exit_code, 3, "{}", result.message);
            assert!(
                result.message.contains("다른 Hive 명령")
                    && result.message.contains(&std::process::id().to_string()),
                "{}",
                result.message
            );
            assert_eq!(entries(), before);
        }
        drop(lease);

        // From the backup to the end nobody else gets the lock.
        let (hold, _) = hold_with_backup(root.path()).unwrap();
        let other = cap.try_clone().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let waiting = std::thread::spawn(move || {
            let lease = setup_lock::lock_within(&other, std::time::Duration::from_mins(1)).unwrap();
            send.send(()).unwrap();
            drop(lease);
        });
        let mut terminal = Terminal {
            reader: io::empty(),
            writer: io::sink(),
            language: InterfaceLanguage::En,
        };
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(receive.try_recv().is_err(), "held after the backup");
        let _ = complete_held(
            root.path(),
            InteractionMode::NonInteractive,
            &mut terminal,
            Some(hold),
        );
        receive
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the lock is free after the completion");
        waiting.join().unwrap();
    }

    /// A person may think as long as they like: the lock is free while a question is open.
    #[test]
    fn a_question_of_an_update_does_not_keep_the_lock() {
        struct Answers {
            root: cap_std::fs::Dir,
            asked: usize,
        }
        impl io::Read for Answers {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                drop(setup_lock::try_lock(&self.root).expect("free while the question is open"));
                assert_eq!(setup_lock::hand_over(&self.root), None);
                self.asked += 1;
                buffer[0] = b'\n';
                Ok(1)
            }
        }
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, user_setup::canonical_config(&existing()).unwrap()).unwrap();
        let mut terminal = Terminal {
            reader: io::BufReader::new(Answers {
                root: crate::user_install::open_user_root_for_setup(root.path()).unwrap(),
                asked: 0,
            }),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let (hold, _) = hold_with_backup(root.path()).unwrap();
        let _ = complete_bound(
            root.path(),
            InteractionMode::Terminal,
            &mut terminal,
            None,
            Some(hold),
        );
        assert_eq!(terminal.reader.get_ref().asked, 1, "asked once");
    }
}
