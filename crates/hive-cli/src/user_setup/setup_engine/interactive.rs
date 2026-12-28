use super::{
    catalog,
    terminal::{Reply, Terminal},
};
use crate::update_advice::Stage;
use crate::user_install::setup_lock;
use crate::user_setup::{
    self,
    progress_store::{ProgressPhase, ProgressSnapshot, ProgressStore, SetupProgress},
    InterfaceLanguage, SetupError,
};
use hive_core::preferences::{
    DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
};
use hive_core::setup::{AnswerInput, InteractionMode, InteractionRequest, Question};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{self, BufRead, IsTerminal, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub(super) struct Conversation {
    pub(super) record: SetupProgress,
    pub(super) snapshot: ProgressSnapshot,
    pub(super) fresh: bool,
}
impl std::ops::Deref for Conversation {
    type Target = SetupProgress;
    fn deref(&self) -> &Self::Target {
        &self.record
    }
}
impl std::ops::DerefMut for Conversation {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.record
    }
}

pub(in crate::user_setup) fn handles(arguments: &[String]) -> bool {
    !arguments
        .iter()
        .any(|arg| matches!(arg.as_str(), "--answers" | "--quick-answers"))
}

// Independent CLI switches; parse rejects conflicting combinations before any write.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone)]
struct Options {
    root: PathBuf,
    interaction: InteractionRequest,
    resume: bool,
    review: bool,
    review_answers: Option<PathBuf>,
    show: bool,
    dry_run: bool,
    section: Option<String>,
    legacy_budget: Option<crate::update_bridge::LegacyBudget>,
    update_hosts: Vec<String>,
    discard_pending: bool,
    /// Lists the bot's Discord channels for the channel questions; tests pass a fake.
    discord_channels: super::discord_channels::ChannelSource,
    /// Registers who answers decision questions by reaction; tests pass a fake.
    discord_register: super::discord_decision_user::Registrar,
}

fn parse(arguments: &[String]) -> Result<Options, SetupError> {
    let mut options = Options {
        root: user_setup::resolve_user_root()?,
        interaction: InteractionRequest::default(),
        resume: false,
        review: false,
        review_answers: None,
        show: false,
        dry_run: false,
        section: None,
        legacy_budget: None,
        update_hosts: Vec::new(),
        discard_pending: false,
        discord_channels: crate::discord::channels::list_channels,
        discord_register: super::discord_decision_user::LIVE,
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut scope = None;
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        if !seen.insert(option) {
            return Err(SetupError::Input("duplicate setup option".to_owned()));
        }
        match option {
            "--interactive" => options.interaction.interactive = true,
            "--non-interactive" => options.interaction.non_interactive = true,
            "--resume" => options.resume = true,
            "--review" => options.review = true,
            "--show" => options.show = true,
            "--dry-run" => options.dry_run = true,
            "--discard-pending" => options.discard_pending = true,
            "--scope" | "--user-root" | "--output" | "--section" | "--review-answers" => {
                let value = arguments
                    .get(index + 1)
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| SetupError::Input("missing setup option value".to_owned()))?;
                match option {
                    "--scope" => scope = Some(value.as_str()),
                    "--user-root" => options.root = value.into(),
                    "--section" => options.section = Some(value.clone()),
                    "--review-answers" => options.review_answers = Some(value.into()),
                    _ if value == "json" => options.interaction.json = true,
                    _ => return Err(SetupError::Input("setup output must be json".to_owned())),
                }
                index += 1;
            }
            _ => {
                return Err(SetupError::Input(
                    "unknown interactive setup option".to_owned(),
                ))
            }
        }
        index += 1;
    }
    if scope != Some("user")
        || (options.show && (options.resume || options.dry_run || options.section.is_some()))
        || (options.resume && options.dry_run && !options.review)
        || (options.review && (!options.resume || options.show || options.section.is_some()))
        || (options.review_answers.is_some() && (!options.review || options.dry_run))
        || (options.discard_pending
            && (options.resume
                || options.review
                || options.show
                || options.dry_run
                || options.section.is_some()))
    {
        return Err(SetupError::Input(
            "choose user setup or a separate settings inspection".to_owned(),
        ));
    }
    options
        .interaction
        .resolve(false, false)
        .map_err(SetupError::Input)?;
    Ok(options)
}

pub(in crate::user_setup) fn run(arguments: &[String], summary: bool) -> ExitCode {
    let json_output = arguments
        .windows(2)
        .any(|pair| pair == ["--output", "json"]);
    let mut terminal = Terminal {
        reader: io::stdin().lock(),
        writer: crate::console::stderr(),
        language: super::messages::language(arguments),
    };
    let result = parse(arguments)
        .and_then(|options| {
            let mode = options
                .interaction
                .resolve(io::stdin().is_terminal(), io::stderr().is_terminal())
                .map_err(SetupError::Input)?;
            let mut result = execute(&options, mode, &mut terminal)?;
            // OV160-013 U4: the usage section offers consented status-line connections.
            if options.section.as_deref() == Some("usage") && result.exit_code == 0 {
                crate::user_setup::claude_statusline::offer(&options.root, &mut result);
                crate::user_setup::antigravity_statusline::offer(&options.root, &mut result);
            }
            // OV170-240: where Claude usage cannot be measured at all, setup says so once.
            if matches!(options.section.as_deref(), None | Some("usage"))
                && !options.dry_run
                && !options.show
            {
                crate::usage_control::unmeasured_after_setup(&options.root, &mut result);
            }
            // OV170-248: a host too old for a Hive feature, with the question where a person
            // can answer it.
            if matches!(options.section.as_deref(), None | Some("usage" | "hosts"))
                && !options.dry_run
                && !options.show
            {
                if mode == InteractionMode::Terminal {
                    crate::host_update::ask_in_terminal(
                        &options.root,
                        &mut terminal.reader,
                        &mut terminal.writer,
                        &mut result,
                    );
                } else {
                    crate::host_update::after_setup(&options.root, &mut result);
                }
            }
            // OV170-416: Discord that is on but cannot work names what is empty.
            if matches!(options.section.as_deref(), None | Some("notifications"))
                && !options.dry_run
                && !options.show
            {
                crate::discord::missing::after_setup(&options.root, &mut result);
            }
            // OV170-422: files of the user that this setup saved before it changed a host.
            if !options.dry_run && !options.show && mode != InteractionMode::NeedsInput {
                crate::user_install::user_edits::attach_saved(
                    &options.root,
                    terminal.language,
                    &mut result,
                );
            }
            // OV170-022: the tools section offers the consented Claude browser enforcement.
            if options.section.as_deref() == Some("tools") && result.exit_code == 0 {
                crate::user_setup::browser_report::report(&options.root, &mut result);
                crate::user_setup::claude_browser_deny::offer(&options.root, &mut result);
            }
            // OV170-076 S19: full setup and the tools section ask the host-memory question.
            if matches!(options.section.as_deref(), None | Some("tools")) && result.exit_code == 0 {
                crate::user_setup::claude_memory::offer(&options.root, &mut result);
            }
            // OV170-076 S12 (decision 29): full setup and the wiki section ask the cleanup period.
            if matches!(options.section.as_deref(), None | Some("wiki")) && result.exit_code == 0 {
                crate::knowledge::optimization_offer(&options.root, &mut result.data);
            }
            // OV170-274: the wiki section offers a cloud copy; nothing connects from setup itself.
            if options.section.as_deref() == Some("wiki") && result.exit_code == 0 {
                let line = crate::knowledge::cloud_offer(
                    &options.root,
                    terminal.language,
                    &mut result.data,
                );
                if let (Some(line), InteractionMode::Terminal) = (line, mode) {
                    result.message = format!("{} {line}", result.message);
                }
            }
            Ok(result)
        })
        .unwrap_or_else(|error| super::messages::failure(&error, terminal.language));
    let result = if json_output {
        super::compact_result(result, summary)
    } else {
        result
    };
    let code = show(&result, terminal.language);
    // OV170-281: the user asked in setup for the knowledge of another computer.
    let applied = result.exit_code == 0 && result.code == "hive.user-setup-complete";
    let root = parse(arguments).ok().filter(|options| {
        options.section.is_none() && !options.show && !options.dry_run && !json_output
    });
    match root {
        Some(options) if applied && io::stdin().is_terminal() && io::stderr().is_terminal() => {
            drop(terminal.reader);
            drop(terminal.writer);
            crate::user_setup::cloud_join::after_setup(&options.root, terminal.language)
                .unwrap_or(code)
        }
        _ => code,
    }
}

/// Print the result, and everything after it, in the language chosen in this setup.
fn show(result: &crate::ActionResult, language: InterfaceLanguage) -> ExitCode {
    crate::human_output::use_language(language);
    crate::emit_action_result(result)
}

pub(super) fn execute_update<R: BufRead, W: Write>(
    root: &Path,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
) -> Result<crate::ActionResult, SetupError> {
    let options = Options {
        root: root.to_owned(),
        interaction: InteractionRequest::default(),
        resume: true,
        review: false,
        review_answers: None,
        show: false,
        dry_run: false,
        section: None,
        legacy_budget: None,
        update_hosts: Vec::new(),
        discard_pending: false,
        discord_channels: crate::discord::channels::list_channels,
        discord_register: super::discord_decision_user::LIVE,
    };
    execute(&options, mode, terminal)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(in crate::user_setup) fn update_with_terminal<R: BufRead, W: Write>(
    root: &Path,
    reader: R,
    writer: W,
    budget: crate::update_bridge::LegacyBudget,
    hosts: &[String],
) -> crate::ActionResult {
    let options = Options {
        root: root.to_owned(),
        interaction: InteractionRequest::default(),
        resume: true,
        review: false,
        review_answers: None,
        show: false,
        dry_run: false,
        section: None,
        legacy_budget: Some(budget),
        update_hosts: hosts.to_vec(),
        discard_pending: false,
        discord_channels: crate::discord::channels::list_channels,
        discord_register: super::discord_decision_user::LIVE,
    };
    let mut terminal = Terminal {
        reader,
        writer,
        language: InterfaceLanguage::En,
    };
    let saved = crate::user_install::open_user_root_for_setup(root)
        .ok()
        .and_then(|cap| user_setup::load_operational_config(&cap).ok().flatten());
    let before = super::update_summary::baseline(root, saved.as_ref());
    let prior_version = crate::user_install::oldest_installed_product_version(root);
    let stage = if unfinished_operation(root) {
        Stage::Resume
    } else {
        Stage::Apply
    };
    let mut result = execute(&options, InteractionMode::Terminal, &mut terminal)
        .unwrap_or_else(|failure| super::messages::failure(&failure, terminal.language));
    if result.exit_code == 0 {
        let summary = (|| {
            let cap = crate::user_install::open_user_root_for_setup(root)
                .map_err(SetupError::Conflict)?;
            let saved = user_setup::load_operational_config(&cap)?
                .ok_or_else(|| SetupError::Verification("updated settings are missing".into()))?;
            super::update_summary::complete(
                root,
                before.as_ref(),
                prior_version.as_deref(),
                &saved,
                &mut result,
            )
        })();
        if let Err(error) = summary {
            result = super::messages::failure(&error, terminal.language);
        }
    }
    if result.exit_code != 0 {
        super::update::advise(root, stage, &mut result, terminal.language);
        super::update_summary::incomplete(root, &mut result);
    }
    let _ = writeln!(terminal.writer, "{}", result.message);
    for line in crate::update_activation::result_guidance(&result) {
        let _ = writeln!(terminal.writer, "{line}");
    }
    if let Some(next) = &result.next_action {
        let _ = writeln!(terminal.writer, "{next}");
    }
    let _ = terminal.writer.flush();
    result
}

/// Whether an earlier run left an operation half done, which a resume continues.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn unfinished_operation(root: &Path) -> bool {
    ProgressStore::open(root, None)
        .and_then(|store| store.load())
        .is_ok_and(|snapshot| {
            snapshot.progress.is_some_and(|progress| {
                matches!(
                    progress.phase,
                    ProgressPhase::Applying | ProgressPhase::RecoverableFailure
                )
            })
        })
}

fn execute<R: BufRead, W: Write>(
    options: &Options,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
) -> Result<crate::ActionResult, SetupError> {
    let execution = if options.review {
        terminal.language = super::messages::language_at(&options.root, None);
        super::monitor_review::run(
            &options.root,
            mode,
            options.dry_run,
            options.review_answers.as_deref(),
            terminal,
        )
    } else {
        execute_inner(options, mode, terminal)
    };
    let mut result = match execution {
        Err(error) if options.review => {
            let mut result = super::messages::failure(&error, terminal.language);
            result.next_action = Some("hive setup --scope user --resume".into());
            result
        }
        other => other?,
    };
    if result.next_action.as_deref() == Some("hive setup --scope user --resume") {
        let path = options.root.to_string_lossy();
        let quoted = if cfg!(windows) {
            path.replace('\'', "''")
        } else {
            path.replace('\'', "'\"'\"'")
        };
        route_pending_to_agent(&mut result, &quoted, options.review, terminal.language);
    }
    Ok(result)
}

/// A pending result never points only to a terminal: an AI agent continues through the status
/// and answer-file preview path, and a person can still resume in a terminal.
fn route_pending_to_agent(
    result: &mut crate::ActionResult,
    quoted_root: &str,
    review: bool,
    language: InterfaceLanguage,
) {
    let terminal = format!(
        "hive setup --scope user --resume --user-root '{quoted_root}'{}",
        if review { " --review" } else { "" }
    );
    let mut agent = if review {
        vec![
            format!("{terminal} --dry-run --output json"),
            format!("{terminal} --review-answers <answers-file> --output json"),
        ]
    } else {
        vec![
            format!("hive setup --scope user --user-root '{quoted_root}' --show --summary --output json"),
            format!(
                "hive setup --scope user --user-root '{quoted_root}' --answers <patch-file> --input-channel agent --dry-run --output json"
            ),
        ]
    };
    let incompatible = result
        .data
        .as_ref()
        .is_some_and(|data| data["pending_state"] == "incompatible");
    if incompatible {
        agent.push(format!(
            "hive setup --scope user --user-root '{quoted_root}' --discard-pending --output json"
        ));
        result.message.clone_from(&(if language == InterfaceLanguage::En {
            "The saved unfinished setup can no longer continue because the settings or questions changed after it started. It was never applied. Run --discard-pending to keep a copy and clear it (the settings file stays unchanged), or continue in a terminal to start again."
        } else {
            "저장된 미완료 설정은 그 뒤 설정이나 질문이 바뀌어 이어서 진행할 수 없습니다. 아직 적용하지 않은 답안입니다. --discard-pending으로 사본을 보관하고 정리하거나(설정 파일은 그대로), 터미널에서 다시 시작하세요."
        })
        .to_owned());
    }
    result.next_action = Some(agent.join("\n"));
    if review {
        result.message.clone_from(&(if language == InterfaceLanguage::En {
            "Monitor withdrawal review is pending. An AI agent previews it with --review --dry-run and confirms with --review-answers; a person can continue in a terminal."
        } else {
            "백그라운드 측정 종료 검토가 아직 끝나지 않았습니다. AI 에이전트는 --review --dry-run으로 미리 보고 --review-answers로 확인하며, 사람은 터미널에서 이어서 진행할 수 있습니다."
        })
        .to_owned());
    }
    let mut data = result.data.take().unwrap_or_else(|| json!({}));
    if let Some(object) = data.as_object_mut() {
        object.insert("agent_next_actions".into(), json!(agent));
        object.insert("terminal_next_action".into(), json!(terminal));
    }
    result.data = Some(data);
}

fn execute_inner<R: BufRead, W: Write>(
    options: &Options,
    mode: InteractionMode,
    terminal: &mut Terminal<R, W>,
) -> Result<crate::ActionResult, SetupError> {
    let (root_path, root_cap) =
        crate::user_install::open_canonical_user_root_for_setup(&options.root)
            .map_err(SetupError::Conflict)?;
    let existing = crate::user_install::read_user_setup_file(
        &root_cap,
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
    let store = ProgressStore::open(&root_path, None)?;
    if !options.show && !options.dry_run && mode != InteractionMode::NeedsInput {
        store.recover_monitor_handoff()?;
    }
    if !options.show && mode != InteractionMode::NeedsInput {
        store.recover_pending_state()?;
    }
    if !store.matches_config(existing.as_deref()) {
        return Err(SetupError::Conflict(
            "settings changed before setup could start".to_owned(),
        ));
    }
    let mut snapshot = store.load()?;
    if let Some(progress) = snapshot
        .progress
        .as_ref()
        .filter(|p| p.phase != ProgressPhase::Complete)
    {
        terminal.language = match progress.answers["interface_language"].as_str() {
            Some("ko") => InterfaceLanguage::Ko,
            Some("en") => InterfaceLanguage::En,
            _ => terminal.language,
        };
        super::host_scope::check_request(progress, &options.update_hosts)?;
    }
    if options.discard_pending {
        return discard_pending(&store, &snapshot, terminal.language);
    }
    if let Some(result) =
        preliminary_result(options, mode, &store, &snapshot, config.as_ref(), terminal)?
    {
        return Ok(result);
    }
    if !options.dry_run {
        retire_incompatible_draft(&store, &mut snapshot, terminal)?;
    }
    if let Some(result) = offer_restart(options, mode, &store, &mut snapshot, terminal)? {
        return Ok(result);
    }
    refresh_questions(options, &store, &mut snapshot, terminal)?;
    let record = match snapshot.progress.clone() {
        Some(progress) if progress.phase != ProgressPhase::Complete => {
            if !options.resume {
                return Ok(pending(terminal.language, "hive.setup-resume-required"));
            }
            if matches!(
                progress.phase,
                ProgressPhase::Applying | ProgressPhase::RecoverableFailure
            ) {
                return super::recovery::resume(
                    &root_path,
                    &progress,
                    terminal.language,
                    options.legacy_budget.is_some(),
                );
            }
            if !store.resume_ready(&progress) {
                return Ok(pending(terminal.language, "hive.setup-resume-required"));
            }
            progress
        }
        _ => initial_progress(&root_path, &store, config.as_ref())?,
    };
    let mut progress = Conversation {
        record,
        snapshot,
        fresh: config.is_none(),
    };
    let collected = collect_conversation(options, &root_path, &store, &mut progress, terminal)?;
    if !collected {
        return Ok(pending(terminal.language, "hive.setup-input-pending"));
    }
    preview_apply(
        options,
        &root_path,
        &root_cap,
        existing.as_deref(),
        &store,
        &mut progress,
        terminal,
    )
}

fn collect_conversation<R: BufRead, W: Write>(
    options: &Options,
    root: &Path,
    store: &ProgressStore,
    progress: &mut Conversation,
    terminal: &mut Terminal<R, W>,
) -> Result<bool, SetupError> {
    super::host_scope::bind(
        &mut progress.record,
        &options.update_hosts,
        progress.fresh,
        progress
            .snapshot
            .progress
            .as_ref()
            .is_none_or(|p| p.phase == ProgressPhase::Complete),
    )?;
    if progress.selected_section.is_none() {
        progress.selected_section.clone_from(&options.section);
    }
    let questions = catalog()?;
    if progress.legacy_migration.is_some() {
        super::legacy::collect(root, store, progress, terminal)
    } else {
        collect(store, progress, &questions.questions, options, terminal)
    }
}

/// A terminal run tells the person that an unconfirmed draft can no longer continue, keeps a copy,
/// and starts again from the saved settings. Nothing is applied and no consent is carried over.
fn retire_incompatible_draft<R: BufRead, W: Write>(
    store: &ProgressStore,
    snapshot: &mut ProgressSnapshot,
    terminal: &mut Terminal<R, W>,
) -> Result<(), SetupError> {
    let Some(progress) = snapshot.progress.as_ref() else {
        return Ok(());
    };
    if !store.incompatible_draft(progress)? {
        return Ok(());
    }
    let archive = store.abandon_draft(snapshot)?;
    *snapshot = store.load()?;
    terminal.say(
        &format!("저장된 미완료 설정은 그 뒤 설정 파일이나 질문 목록이 바뀌어 이어서 진행할 수 없습니다. 아직 적용하지 않은 답안이므로 현재 설정 파일은 그대로 두고, 미완료 답안은 {archive}에 보관했습니다. 현재 설정에서 다시 시작합니다. 새 백그라운드 측정는 다시 \"예\"라고 답하기 전에는 등록하지 않습니다."),
        &format!("The saved unfinished setup can no longer continue because the settings file or the question list changed after it started. It was never applied, so the current settings file is unchanged and the unfinished answers were kept at {archive}. Setup starts again from the current settings. New monitoring is not registered unless you answer yes again."),
    )
}

/// Explicitly retires an unconfirmed draft for a person or an AI agent. Confirmed operations
/// carry recovery evidence and must be resumed instead.
fn discard_pending(
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
    language: InterfaceLanguage,
) -> Result<crate::ActionResult, SetupError> {
    let Some(progress) = snapshot
        .progress
        .as_ref()
        .filter(|p| p.phase != ProgressPhase::Complete)
    else {
        return Ok(result(
            "success",
            0,
            "hive.setup-nothing-pending",
            language,
            "보관할 미완료 설정이 없습니다. 설정 파일은 바뀌지 않았습니다.",
            "No unfinished setup is pending. The settings file was not changed.",
            None,
            None,
        ));
    };
    if !user_setup::progress_store::unconfirmed(progress) {
        return Err(SetupError::Conflict(
            "a confirmed or migrating setup must be resumed with --resume so recovery can finish; nothing was discarded".into(),
        ));
    }
    let operation_id = progress.operation_id.clone();
    let archive = store.abandon_draft(snapshot)?;
    let mut done = result(
        "success",
        0,
        "hive.setup-pending-discarded",
        language,
        "아직 적용하지 않은 미완료 설정을 보관하고 정리했습니다. 설정 파일은 바뀌지 않았고 백그라운드 측정도 켜지지 않았습니다.",
        "The unapplied unfinished setup was kept as a copy and cleared. The settings file was not changed and monitoring was not turned on.",
        Some(json!({"operation_id":operation_id,"archived_draft":archive,"settings_changed":false})),
        None,
    );
    done.changed_paths = vec![store.relative.to_string_lossy().replace('\\', "/")];
    Ok(done)
}

/// Before a terminal run uses an unfinished draft, ask whether to continue it or start over.
/// Returns a finished result when the run ends or continues here, `None` to go on.
fn offer_restart<R: BufRead, W: Write>(
    options: &Options,
    mode: InteractionMode,
    store: &ProgressStore,
    snapshot: &mut ProgressSnapshot,
    terminal: &mut Terminal<R, W>,
) -> Result<Option<crate::ActionResult>, SetupError> {
    // A person who left setup unfinished chooses to continue or start over; it never continues
    // by itself. `--resume` already says "continue", and agents keep their pending result.
    if mode == InteractionMode::Terminal && !options.resume && !options.dry_run {
        if let Some(progress) = snapshot.progress.as_ref().filter(|progress| {
            user_setup::progress_store::unconfirmed(progress) && store.resume_ready(progress)
        }) {
            terminal.language = match progress.answers["interface_language"].as_str() {
                Some("en") => InterfaceLanguage::En,
                Some("ko") => InterfaceLanguage::Ko,
                _ => terminal.language,
            };
            match choose_resume(terminal)? {
                None => return Ok(Some(pending(terminal.language, "hive.setup-input-pending"))),
                Some(true) => {
                    let resumed = Options {
                        resume: true,
                        ..options.clone()
                    };
                    return execute_inner(&resumed, mode, terminal).map(Some);
                }
                Some(false) => {
                    let archive = store.abandon_draft(snapshot)?;
                    *snapshot = store.load()?;
                    terminal.say(
                        &format!("끝내지 않은 설정 답안을 {archive}에 보관하고 처음부터 다시 시작합니다. 저장된 설정 값은 그대로이며 현재값으로 보여 줍니다."),
                        &format!("The unfinished answers were kept at {archive}. Setup starts over; your saved settings are unchanged and shown as current values."),
                    )?;
                }
            }
        }
    }
    Ok(None)
}

/// Ask whether to continue an unfinished setup or start over. `Some(true)` continues,
/// `Some(false)` starts over, `None` stops.
fn choose_resume<R: BufRead, W: Write>(
    terminal: &mut Terminal<R, W>,
) -> Result<Option<bool>, SetupError> {
    let text = |ko: &str, en: &str| hive_core::setup::LocalizedText {
        ko: ko.to_owned(),
        en: en.to_owned(),
    };
    let choice = |value: &str, ko: &str, en: &str| hive_core::setup::Choice {
        value: value.to_owned(),
        label: text(ko, en),
    };
    let question = Question {
        id: "user-resume".to_owned(),
        revision: 1,
        section: "language".to_owned(),
        scope: PreferenceScope::User,
        key: "/setup_resume".to_owned(),
        input: hive_core::setup::InputKind::Choice,
        prompt: text(
            "지난번에 끝내지 않은 설정이 있습니다. 어떻게 할까요?",
            "You left a setup unfinished last time. What would you like to do?",
        ),
        help: text(
            "처음부터 다시 하면 끝내지 않은 답안은 보관 뒤 정리됩니다. 저장된 설정 값은 어느 쪽이든 그대로입니다.",
            "Starting over keeps a copy of the unfinished answers and clears them. Your saved settings stay unchanged either way.",
        ),
        options: vec![
            choice("continue", "이어서 하기(권장)", "Continue where I left off (recommended)"),
            choice("restart", "처음부터 다시", "Start over"),
        ],
        default: Some(json!("continue")),
        minimum: None,
        maximum: None,
        when: Vec::new(),
    };
    Ok(match terminal.ask(&question, None)? {
        AnswerInput::Answered { value, .. } => Some(value == json!("continue")),
        AnswerInput::Interrupted => None,
    })
}

fn refresh_questions<R: BufRead, W: Write>(
    options: &Options,
    store: &ProgressStore,
    snapshot: &mut ProgressSnapshot,
    terminal: &mut Terminal<R, W>,
) -> Result<(), SetupError> {
    if options.resume {
        if let Some(refreshed) = store.refresh_draft_questions(snapshot)? {
            *snapshot = refreshed;
            terminal.say("질문 목록 변경을 확인했습니다. 기존 값은 보존하고 바뀐 답안만 다시 확인합니다.",
                "The question catalog changed. Saved values are preserved; only affected answers need review.")?;
        }
    }
    Ok(())
}

fn initial_progress(
    root: &Path,
    store: &ProgressStore,
    config: Option<&user_setup::UserSetupConfig>,
) -> Result<SetupProgress, SetupError> {
    if let Some(progress) = super::legacy::initial_progress(root, store, config)? {
        return Ok(progress);
    }
    store.new_progress(
        "user-language".into(),
        config
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| SetupError::Internal(error.to_string()))?
            .unwrap_or_else(fresh_answers),
    )
}

fn preliminary_result<R: BufRead, W: Write>(
    options: &Options,
    mode: InteractionMode,
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
    config: Option<&user_setup::UserSetupConfig>,
    terminal: &mut Terminal<R, W>,
) -> Result<Option<crate::ActionResult>, SetupError> {
    if mode == InteractionMode::NeedsInput {
        return Ok(Some(pending(terminal.language, "hive.setup-needs-input")));
    }
    if options.resume
        && snapshot
            .progress
            .as_ref()
            .is_some_and(|p| p.phase == ProgressPhase::Complete && store.resume_ready(p))
        && config.is_none_or(|config| user_setup::migration::pending_questions(config).is_empty())
    {
        return Ok(Some(result(
            "success",
            0,
            "hive.user-setup-complete",
            terminal.language,
            "이미 적용·검증을 마친 설정입니다.",
            "This setup was already applied and verified.",
            None,
            None,
        )));
    }
    if options.section.as_ref().is_some_and(|section| {
        catalog().map_or(true, |c| {
            c.section(PreferenceScope::User, section).is_empty()
        })
    }) {
        return Err(SetupError::Input(
            "unknown setup question section".to_owned(),
        ));
    }
    if options.show {
        let mut shown = inspect_settings(
            &options.root,
            config,
            snapshot,
            terminal,
            options.interaction.json,
        )?;
        if let (Some(state), Some(data)) = (pending_state(store, snapshot)?, shown.data.as_mut()) {
            data["pending_state"] = json!(state);
        }
        return Ok(Some(shown));
    }
    let confirmed_resume = options.resume
        && snapshot.progress.as_ref().is_some_and(|p| {
            matches!(
                p.phase,
                ProgressPhase::Applying | ProgressPhase::RecoverableFailure
            )
        });
    if mode != InteractionMode::Terminal && !confirmed_resume {
        let mut result = pending(terminal.language, "hive.setup-needs-input");
        if pending_state(store, snapshot)? == Some("incompatible") {
            result.data = Some(json!({"pending_state":"incompatible"}));
        }
        return Ok(Some(result));
    }
    Ok(None)
}

/// How an unfinished operation can continue: `resumable` drafts continue with --resume,
/// `confirmed` operations finish recovery with --resume, and `incompatible` drafts can only be
/// retired with --discard-pending (a terminal run or an agent apply also retires them).
fn pending_state(
    store: &ProgressStore,
    snapshot: &ProgressSnapshot,
) -> Result<Option<&'static str>, SetupError> {
    let Some(progress) = snapshot
        .progress
        .as_ref()
        .filter(|p| p.phase != ProgressPhase::Complete)
    else {
        return Ok(None);
    };
    Ok(Some(if store.incompatible_draft(progress)? {
        "incompatible"
    } else if user_setup::progress_store::unconfirmed(progress) {
        "resumable"
    } else {
        "confirmed"
    }))
}

fn fresh_answers() -> Value {
    super::default_answers(None)
}

fn collect<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    questions: &[Question],
    options: &Options,
    terminal: &mut Terminal<R, W>,
) -> Result<bool, SetupError> {
    if !choose_section(
        store,
        progress,
        selected(questions, "user-section")?,
        terminal,
    )? {
        return Ok(false);
    }
    let needs_language = progress.answers.get("interface_language").is_none()
        || (progress.selected_section.as_deref() == Some("language")
            && !answered(progress, selected(questions, "user-language")?));
    let mut walk = Walk {
        store,
        questions,
        options,
        asks_other_computer: progress.fresh
            && progress.setup_mode.is_none()
            && progress.selected_section.is_none()
            && crate::knowledge::join_answer(&options.root).is_none(),
        asks_cloud_copy: super::cloud_question::unanswered(&options.root),
        asks_mode: progress.setup_mode.is_none() && progress.selected_section.is_none(),
        history: Vec::new(),
        revisit: BTreeSet::new(),
        steps: Steps::default(),
        index: 0,
        review: false,
    };
    let mut at = if needs_language {
        Some(Visit::Language)
    } else {
        after_language(progress, questions, terminal)?;
        Some(Visit::OtherComputer)
    };
    loop {
        let flow = match at.take() {
            Some(Visit::Language) => walk.language(progress, terminal)?,
            Some(Visit::OtherComputer) => {
                let Some(flow) = walk.other_computer(progress, terminal)? else {
                    at = Some(Visit::Mode);
                    continue;
                };
                flow
            }
            Some(Visit::Mode) => match walk.mode(progress, terminal)? {
                Some(flow) => flow,
                None => continue,
            },
            Some(Visit::Question(id)) => {
                walk.index = walk.position(progress, &id);
                continue;
            }
            Some(Visit::Discord(id)) => {
                walk.index = walk.position(progress, &id);
                walk.review = true;
                continue;
            }
            None => match walk.next(progress, terminal)? {
                Some(flow) => flow,
                None => return Ok(true),
            },
        };
        match flow {
            Flow::Stop => return Ok(false),
            // Only screens after the first offer `<`, so there is always one to return to.
            Flow::Back => at = walk.history.pop().map(|(visit, _)| visit),
            Flow::Next => {
                at = match walk.history.last() {
                    Some((Visit::Language, _)) => Some(Visit::OtherComputer),
                    Some((Visit::OtherComputer, _)) => Some(Visit::Mode),
                    _ => None,
                };
            }
        }
    }
}

fn selected<'a>(questions: &'a [Question], id: &str) -> Result<&'a Question, SetupError> {
    questions
        .iter()
        .find(|q| q.id == id)
        .ok_or_else(|| SetupError::Internal("missing setup question".to_owned()))
}

/// Where the user question loop is. History keeps the screens answered in this run so `<`
/// returns to the one before.
#[derive(Clone, Debug, PartialEq)]
enum Visit {
    Language,
    /// Whether another computer has Hive already, and which service keeps its knowledge.
    OtherComputer,
    Mode,
    /// A catalog question by id, found again in the expanded list because host questions move.
    Question(String),
    /// The Discord channel unit entered at this question; returning to it opens its summary.
    Discord(String),
}

/// What one question screen or question unit ended with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Flow {
    Next,
    Back,
    Stop,
}

/// Step numbers shown as `[number/total]`. The total follows the answers, so when an answer
/// adds or removes later questions the next screen first says why the total changed.
#[derive(Default)]
pub(super) struct Steps {
    last_total: Option<usize>,
}

impl Steps {
    pub(super) fn step<R: BufRead, W: Write>(
        &mut self,
        terminal: &mut Terminal<R, W>,
        number: usize,
        total: usize,
    ) -> Result<Option<(usize, usize)>, SetupError> {
        let total = total.max(number);
        if let Some(last) = self.last_total.filter(|last| *last != total) {
            terminal.say(
                &format!("앞 답에 따라 전체 질문 수가 {last}개에서 {total}개로 바뀌었습니다."),
                &format!("Your answers changed the number of questions from {last} to {total}."),
            )?;
        }
        self.last_total = Some(total);
        Ok(Some((number, total)))
    }
}

/// One pass through the user questions with a way back.
#[allow(clippy::struct_excessive_bools)] // Each one is a separate thing this run may ask.
struct Walk<'a> {
    store: &'a ProgressStore,
    questions: &'a [Question],
    options: &'a Options,
    /// Whether this run asks about other computers: only in a first setup, and only once.
    asks_other_computer: bool,
    /// Whether the user of a single computer is asked about a cloud copy next (OV170-284).
    asks_cloud_copy: bool,
    /// Whether this run asks how much to set up.
    asks_mode: bool,
    /// Screens answered in this run, newest last, with how many step numbers each used.
    history: Vec<(Visit, usize)>,
    /// Questions asked in this run: going back before one asks it again even on resume.
    revisit: BTreeSet<String>,
    steps: Steps,
    /// Position in the expanded question list.
    index: usize,
    /// Returning to the Discord unit opens its summary first.
    review: bool,
}

impl Walk<'_> {
    /// Step numbers used by the screens answered in this run.
    fn asked(&self) -> usize {
        self.history.iter().map(|(_, count)| count).sum()
    }

    /// Whether the loop asks `question`: as planned, or again because this run already asked
    /// it and the person went back before it.
    fn asks(&self, progress: &Conversation, question: &Question, quick: bool) -> bool {
        will_ask_user(progress, question, self.options, quick)
            || (self.revisit.contains(&question.id)
                && selected_question(progress, question, self.options, quick)
                && question.applicable(&progress.answers))
    }

    /// Questions still planned from `from` on with the current answers.
    fn planned(&self, progress: &Conversation, quick: bool, from: usize) -> usize {
        super::host_windows::expand(self.questions, &progress.answers)
            .get(from..)
            .unwrap_or_default()
            .iter()
            .filter(|q| self.asks(progress, q, quick))
            .count()
    }

    /// Position of question `id` in the expanded list, or the end when it no longer exists.
    fn position(&self, progress: &Conversation, id: &str) -> usize {
        let expanded = super::host_windows::expand(self.questions, &progress.answers);
        expanded
            .iter()
            .position(|q| q.id == id)
            .unwrap_or(expanded.len())
    }

    fn language<R: BufRead, W: Write>(
        &mut self,
        progress: &mut Conversation,
        terminal: &mut Terminal<R, W>,
    ) -> Result<Flow, SetupError> {
        let quick = progress.setup_mode.as_deref() != Some("custom");
        let asked = self.asked();
        let total = 1
            + usize::from(self.asks_other_computer)
            + usize::from(self.asks_other_computer && self.asks_cloud_copy)
            + usize::from(progress.setup_mode.is_none())
            + self.planned(progress, quick, 0);
        let step = self.steps.step(terminal, asked + 1, total)?;
        let question = selected(self.questions, "user-language")?;
        let back = !self.history.is_empty();
        let flow = ask_flow(self.store, progress, question, step, back, terminal)?;
        if flow == Flow::Next {
            self.history.push((Visit::Language, 1));
            after_language(progress, self.questions, terminal)?;
        }
        Ok(flow)
    }

    /// Ask the first setup question about other computers and, after a yes, for the service,
    /// or after "this is my first" whether to keep a cloud copy (OV170-284);
    /// `None` when this run does not ask. The answer is saved at once and nothing connects
    /// here: `hive setup --join` does that once setup is applied.
    fn other_computer<R: BufRead, W: Write>(
        &mut self,
        progress: &mut Conversation,
        terminal: &mut Terminal<R, W>,
    ) -> Result<Option<Flow>, SetupError> {
        if !self.asks_other_computer {
            return Ok(None);
        }
        let first = selected(self.questions, "user-other-computer")?;
        let service = selected(self.questions, "user-cloud-service")?;
        let copy = super::cloud_question::question(true)?;
        let asked = self.asked();
        let after = usize::from(self.asks_mode) + self.planned(progress, true, 0);
        let back = !self.history.is_empty();
        let mut copy_answer = None;
        let (value, count) = loop {
            progress.step.clone_from(&first.id);
            persist(self.store, progress)?;
            let more = usize::from(self.asks_cloud_copy);
            let step = self
                .steps
                .step(terminal, asked + 1, asked + 1 + more + after)?;
            let value = match terminal.ask_reply(first, None, step, back)? {
                Reply::Answer { value, .. } => value,
                Reply::Back => return Ok(Some(Flow::Back)),
                Reply::Stop => return Ok(Some(Flow::Stop)),
            };
            if value == "first" && self.asks_cloud_copy {
                progress.step.clone_from(&copy.id);
                persist(self.store, progress)?;
                let step = self.steps.step(terminal, asked + 2, asked + 2 + after)?;
                match terminal.ask_reply(&copy, None, step, true)? {
                    Reply::Answer { value: answer, .. } => {
                        copy_answer = Some(answer);
                        break (value, 2);
                    }
                    Reply::Back => continue,
                    Reply::Stop => return Ok(Some(Flow::Stop)),
                }
            }
            if value != "join" {
                break (value, 1);
            }
            progress.step.clone_from(&service.id);
            persist(self.store, progress)?;
            let step = self.steps.step(terminal, asked + 2, asked + 2 + after)?;
            match terminal.ask_reply(service, None, step, true)? {
                Reply::Answer { value, .. } => break (value, 2),
                Reply::Back => {}
                Reply::Stop => return Ok(Some(Flow::Stop)),
            }
        };
        let answer = value
            .as_str()
            .and_then(crate::knowledge::JoinAnswer::parse)
            .ok_or_else(|| SetupError::Internal("unknown answer about computers".to_owned()))?;
        if !self.options.dry_run {
            crate::knowledge::save_join_answer(&self.options.root, answer)
                .map_err(SetupError::Conflict)?;
            if let Some(answer) = copy_answer {
                super::cloud_question::save_from_setup(&self.options.root, &answer)?;
            }
        }
        self.history.push((Visit::OtherComputer, count));
        Ok(Some(Flow::Next))
    }

    /// Ask how much to set up; `None` when this run does not ask it.
    fn mode<R: BufRead, W: Write>(
        &mut self,
        progress: &mut Conversation,
        terminal: &mut Terminal<R, W>,
    ) -> Result<Option<Flow>, SetupError> {
        self.index = 0;
        if !self.asks_mode {
            if progress.setup_mode.is_none() {
                progress.setup_mode = Some("custom".to_owned());
                persist(self.store, progress)?;
            }
            return Ok(None);
        }
        "user-mode".clone_into(&mut progress.step);
        persist(self.store, progress)?;
        let asked = self.asked();
        let total = asked + 1 + self.planned(progress, true, 0);
        let step = self.steps.step(terminal, asked + 1, total)?;
        let current = progress.setup_mode.clone().map(Value::String);
        let question = selected(self.questions, "user-mode")?;
        let back = !self.history.is_empty();
        Ok(Some(
            match terminal.ask_reply(question, current.as_ref(), step, back)? {
                Reply::Answer { value, .. } => {
                    progress.setup_mode = value.as_str().map(str::to_owned);
                    persist(self.store, progress)?;
                    self.history.push((Visit::Mode, 1));
                    Flow::Next
                }
                Reply::Back => Flow::Back,
                Reply::Stop => Flow::Stop,
            },
        ))
    }

    /// Ask the next planned question from `index`; `None` when none is left.
    fn next<R: BufRead, W: Write>(
        &mut self,
        progress: &mut Conversation,
        terminal: &mut Terminal<R, W>,
    ) -> Result<Option<Flow>, SetupError> {
        // Host questions depend on the selected hosts, so expand again after every answer.
        let quick = progress.setup_mode.as_deref() == Some("expedited");
        let Some((found, question)) =
            super::host_windows::expand(self.questions, &progress.answers)
                .into_iter()
                .enumerate()
                .skip(self.index)
                .find(|(_, q)| self.asks(progress, q, quick))
        else {
            return Ok(None);
        };
        self.index = found;
        self.revisit.insert(question.id.clone());
        if super::discord_channels::in_block(&question.id) {
            return self
                .discord(progress, &question.id, quick, terminal)
                .map(Some);
        }
        let asked = self.asked();
        let total = asked + self.planned(progress, quick, self.index).max(1);
        let step = self.steps.step(terminal, asked + 1, total)?;
        let back = !self.history.is_empty();
        let flow = if question.id == super::discord_decision_user::ID {
            super::discord_decision_user::ask(
                self.store,
                progress,
                &question,
                self.options.discord_register,
                step,
                back,
                terminal,
            )?
        } else if question.id == super::discord_decision_wait::ID {
            super::discord_decision_wait::ask(
                self.store, progress, &question, step, back, terminal,
            )?
        } else {
            ask_flow(self.store, progress, &question, step, back, terminal)?
        };
        if flow == Flow::Next {
            self.history.push((Visit::Question(question.id.clone()), 1));
            self.index += 1;
        }
        Ok(Some(flow))
    }

    /// Ask the Discord channel unit and record it as one history entry.
    fn discord<R: BufRead, W: Write>(
        &mut self,
        progress: &mut Conversation,
        id: &str,
        quick: bool,
        terminal: &mut Terminal<R, W>,
    ) -> Result<Flow, SetupError> {
        let in_block = |q: &Question| super::discord_channels::in_block(&q.id);
        let (questions, options) = (self.questions, self.options);
        self.revisit.extend(
            questions
                .iter()
                .filter(|q| in_block(q))
                .map(|q| q.id.clone()),
        );
        let past = |progress: &Conversation| {
            let expanded = super::host_windows::expand(questions, &progress.answers);
            let at = expanded
                .iter()
                .rposition(in_block)
                .map_or(expanded.len(), |last| last + 1);
            (expanded, at)
        };
        // Questions planned after the unit.
        let after = |progress: &Conversation| {
            let (expanded, at) = past(progress);
            expanded
                .get(at..)
                .unwrap_or_default()
                .iter()
                .filter(|q| will_ask_user(progress, q, options, quick))
                .count()
        };
        let block = super::discord_channels::Block {
            source: options.discord_channels,
            asked: self.asked(),
            after: &after,
            review: std::mem::take(&mut self.review),
            back: !self.history.is_empty(),
        };
        let (flow, count) = super::discord_channels::ask_block(
            self.store,
            progress,
            questions,
            &block,
            &mut self.steps,
            terminal,
        )?;
        if flow == Flow::Next {
            self.history.push((Visit::Discord(id.to_owned()), count));
            self.index = past(progress).1;
        }
        Ok(flow)
    }
}

/// Work after the language is known: switch the terminal language and fill derived values.
fn after_language<R: BufRead, W: Write>(
    progress: &mut Conversation,
    questions: &[Question],
    terminal: &mut Terminal<R, W>,
) -> Result<(), SetupError> {
    terminal.language = if progress.answers["interface_language"] == "ko" {
        InterfaceLanguage::Ko
    } else {
        InterfaceLanguage::En
    };
    super::host_scope::announce(progress, terminal)?;
    if progress.fresh && progress.answers["preference_decisions"]["/wiki/language"].is_null() {
        progress.answers["wiki"]["language"] = progress.answers["interface_language"].clone();
    }
    record_unanswered_origins(progress, questions)
}

/// Give every stored value without a choice record the origin it really has: a fresh setup's
/// default, or an earlier value of unknown origin.
fn record_unanswered_origins(
    progress: &mut Conversation,
    questions: &[Question],
) -> Result<(), SetupError> {
    for question in super::host_windows::expand(questions, &progress.answers)
        .iter()
        .filter(|q| q.scope == PreferenceScope::User)
    {
        if let Some(value) = progress.answers.pointer(&question.key).cloned() {
            if progress.answers["preference_decisions"][&question.key].is_null() {
                let decision = PreferenceDecision::new(
                    &value,
                    if progress.fresh {
                        DecisionOrigin::Default
                    } else {
                        DecisionOrigin::LegacyUnknown
                    },
                    PreferenceInput::Terminal,
                    PreferenceScope::User,
                    env!("CARGO_PKG_VERSION"),
                    None,
                )
                .map_err(SetupError::Internal)?;
                progress.answers["preference_decisions"][&question.key] = json!(decision);
            }
        }
    }
    Ok(())
}

/// Whether the user question loop still asks `question` with the current answers.
fn will_ask_user(
    progress: &Conversation,
    question: &Question,
    options: &Options,
    quick: bool,
) -> bool {
    question.scope == PreferenceScope::User
        && !matches!(
            question.id.as_str(),
            "user-language"
                | "user-other-computer"
                | "user-cloud-service"
                | "user-cloud-copy"
                | "user-cloud-new-service"
                | "user-mode"
                | "user-section"
                | "user-index-rebuild"
                | "user-monitor-activation"
                | "user-vector-search"
        )
        && (question.id != "user-hosts" || progress.update_hosts.is_empty())
        // An update never asks the work style (OV170-436); its own question is OV170-437.
        && (question.id != super::terminal::WORK_STYLE
            || progress.fresh
            || (progress.update_hosts.is_empty() && options.legacy_budget.is_none()))
        && selected_question(progress, question, options, quick)
        && question.applicable(&progress.answers)
        && (!answered(progress, question) || !options.resume)
}

fn choose_section<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    terminal: &mut Terminal<R, W>,
) -> Result<bool, SetupError> {
    if progress.fresh || progress.selected_section.is_some() || progress.setup_mode.is_some() {
        return Ok(true);
    }
    progress.step.clone_from(&question.id);
    persist(store, progress)?;
    let AnswerInput::Answered { value, .. } = terminal.ask(question, None)? else {
        return Ok(false);
    };
    let section = value
        .as_str()
        .ok_or_else(|| SetupError::Input("invalid setting group".into()))?;
    progress.selected_section = (section != "all").then(|| section.to_owned());
    progress.setup_mode = Some("custom".into());
    progress
        .answered_questions
        .insert(question.id.clone(), question.revision);
    progress
        .question_bindings
        .insert(question.id.clone(), question.into());
    persist(store, progress)?;
    Ok(true)
}

/// Mark `question` as the current step and create its answer's parent object. The parent is
/// created after the save: a run killed at this question must not leave an empty tool entry,
/// which the next setup would read as an answer (OV170-359).
pub(super) fn begin(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
) -> Result<(), SetupError> {
    progress.step.clone_from(&question.id);
    super::host_windows::drop_empty(&mut progress.answers);
    persist(store, progress)?;
    super::host_windows::prepare(&mut progress.answers, question);
    super::discord_channels::prepare(&mut progress.answers, question);
    Ok(())
}

/// Questions whose unanswered state already means the shown default: no other provider
/// (OV170-163), the default backup folder (OV170-109) and 3 workers (OV170-187). Pressing Enter
/// on them while nothing is stored keeps the key absent, so a review that changes nothing leaves
/// the file unchanged.
const ABSENT_MEANS_DEFAULT: [&str; 3] = ["user-providers", "user-backup-mode", "user-worker-limit"];

/// Ask one question; with `back`, `<` returns [`Flow::Back`] and keeps the saved answer.
pub(super) fn ask_flow<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    step: Option<(usize, usize)>,
    back: bool,
    terminal: &mut Terminal<R, W>,
) -> Result<Flow, SetupError> {
    begin(store, progress, question)?;
    let mut shown = super::discord_channels::with_dashboard_channel(&progress.answers, question);
    let current = progress.answers.pointer(&question.key);
    // A review of saved settings offers no default for an unanswered work style (OV170-436):
    // Enter keeps it unanswered. Only a first setup offers the recommended one.
    if question.id == super::terminal::WORK_STYLE && !progress.fresh {
        shown.default = None;
    }
    let (value, origin) = loop {
        let (value, origin) = match terminal.ask_reply(&shown, current, step, back)? {
            Reply::Answer { value, origin } => (value, origin),
            Reply::Back => return Ok(Flow::Back),
            Reply::Stop => return Ok(Flow::Stop),
        };
        if question.id == super::terminal::WORK_STYLE && value.is_null() {
            return Ok(Flow::Next);
        }
        if question.id == "user-context-description"
            && value == json!(":clear")
            && (origin == DecisionOrigin::Explicit || current.is_none())
        {
            if progress.answers["profile"]["contexts"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
            {
                break (Value::Null, origin);
            }
            terminal.say(
                "배경 종류를 고르지 않았으므로 설명을 입력해 주세요.",
                "Enter a description because no background is selected.",
            )?;
            continue;
        }
        if config_answer_valid(question, &progress.answers, &value)? {
            if question.id == "usage-project-overrides"
                && !registered_overrides(store, &progress.answers, &value)?
            {
                terminal.say("등록된 프로젝트 식별자와 전역 기준 이상의 값을 입력해 주세요. 프로젝트 파일은 조사하지 않습니다.",
                    "Use registered identities and values at or above the global threshold. Project files are not inspected.")?;
                continue;
            }
            break (value, origin);
        }
        terminal.say(
            "입력한 구조가 이 설정의 형식과 맞지 않습니다. 이 항목만 다시 입력해 주세요.",
            "The structure does not match this setting. Enter this answer again.",
        )?;
    };
    if origin == DecisionOrigin::AcceptedDefault
        && current.is_none()
        && ABSENT_MEANS_DEFAULT.contains(&question.id.as_str())
    {
        return Ok(Flow::Next);
    }
    record(store, progress, question, value, origin)?;
    Ok(Flow::Next)
}

/// Store one validated answer with its choice record and settle the answers it affects.
/// `Value::Null` removes the stored value and records that it was cleared on purpose.
pub(super) fn record(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    value: Value,
    origin: DecisionOrigin,
) -> Result<(), SetupError> {
    let value = super::discord_channels::normalize(&progress.answers, question, value);
    if value.is_null() {
        if let Some((parent, key)) = question.key.rsplit_once('/') {
            if let Some(object) = progress
                .answers
                .pointer_mut(parent)
                .and_then(Value::as_object_mut)
            {
                object.remove(key);
            }
        }
    } else {
        set_value(&mut progress.answers, &question.key, value.clone())?;
    }
    let mut answered = std::mem::take(&mut progress.answered_questions);
    super::discord_channels::settle(&mut progress.answers, &mut answered, question, &value);
    progress.answered_questions = answered;
    if question.id == "user-wiki" && value == json!(false) {
        progress.index_rebuild_scope = None;
    }
    let mut decision = PreferenceDecision::new(
        &value,
        origin,
        PreferenceInput::Terminal,
        PreferenceScope::User,
        env!("CARGO_PKG_VERSION"),
        Some(user_setup::feature_now_unix()?),
    )
    .map_err(SetupError::Input)?;
    decision.question_id = Some(question.id.clone());
    decision.question_revision = Some(question.revision);
    progress.answers["preference_decisions"][&question.key] = json!(decision);
    progress
        .answered_questions
        .insert(question.id.clone(), question.revision);
    progress
        .question_bindings
        .insert(question.id.clone(), question.into());
    persist(store, progress)
}

pub(super) fn config_answer_valid(
    question: &Question,
    answers: &Value,
    value: &Value,
) -> Result<bool, SetupError> {
    let source = match question.scope {
        PreferenceScope::User => user_setup::USER_SETUP_SCHEMA,
        PreferenceScope::Project => {
            include_str!("../../../../../schemas/setup-answers.schema.json")
        }
    };
    let schema: Value =
        serde_json::from_str(source).map_err(|error| SetupError::Internal(error.to_string()))?;
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    let mut proposed = answers.clone();
    set_value(&mut proposed, &question.key, value.clone())?;
    // Other required answers may still be pending. Reject only errors in this answer's subtree.
    let nested = format!("{}/", question.key);
    let invalid = validator.iter_errors(&proposed).any(|error| {
        let path = error.instance_path().to_string();
        path == question.key || path.starts_with(&nested)
    });
    Ok(!invalid)
}

fn registered_overrides(
    store: &ProgressStore,
    answers: &Value,
    value: &Value,
) -> Result<bool, SetupError> {
    let values = value.as_object().expect("validated threshold map");
    if values.is_empty() {
        return Ok(true);
    }
    let threshold = answers["usage_monitor"]["threshold_remaining_percent"]
        .as_u64()
        .ok_or_else(|| SetupError::Input("global threshold must be selected first".into()))?;
    if values
        .values()
        .any(|value| value.as_u64().is_none_or(|value| value < threshold))
    {
        return Ok(false);
    }
    let registry = hive_wiki::shared::load_project_registry_metadata(store.user_root_path())
        .map_err(|error| {
            SetupError::Input(format!(
                "cannot read registered project identities: {error}"
            ))
        })?;
    Ok(values
        .keys()
        .all(|id| registry.projects.iter().any(|project| &project.id == id)))
}

pub(super) fn answered(progress: &SetupProgress, question: &Question) -> bool {
    progress.answered_questions.get(&question.id) == Some(&question.revision)
        && progress
            .question_bindings
            .get(&question.id)
            .is_some_and(|binding| {
                binding.revision == question.revision
                    && binding.key == question.key
                    && binding.input == question.input
            })
        && (progress
            .answers
            .pointer(&question.key)
            .is_some_and(|value| {
                question.validate_value(value).is_ok()
                    && config_answer_valid(question, &progress.answers, value).unwrap_or(false)
            })
            || cleared_description(&progress.answers, question))
}

/// An answer cleared on purpose: the description when a background is chosen, or a Discord
/// category that uses the default channel, or a skipped decision answerer.
fn cleared_description(answers: &Value, question: &Question) -> bool {
    ((question.id == "user-context-description"
        && answers["profile"]["contexts"]
            .as_array()
            .is_some_and(|items| !items.is_empty()))
        || super::discord_channels::category(&question.id).is_some()
        || question.id == super::discord_decision_user::ID)
        && answers.pointer(&question.key).is_none()
        && answers["preference_decisions"][&question.key]["value_digest"]
            == json!(
                hive_core::preferences::declaration_digest(&Value::Null).expect("null fingerprint")
            )
}

fn selected_question(
    progress: &Conversation,
    question: &Question,
    options: &Options,
    quick: bool,
) -> bool {
    // The backup folder is asked once per install, in quick and custom setup alike (OV170-189):
    // at first install, or in the first run after an update that brought the question, while
    // no answer is saved. Later it changes only when the person picks the backup group.
    let backup = question.section == "backup";
    if backup
        && !progress.fresh
        && progress.answers["backup"]["mode"].is_string()
        && !progress.answered_questions.contains_key("user-backup-mode")
        && progress.selected_section.as_deref() != Some("backup")
    {
        return false;
    }
    if options.resume
        && progress.answered_questions.contains_key(&question.id)
        && !answered(progress, question)
    {
        return true;
    }
    progress
        .selected_section
        .as_ref()
        .is_none_or(|section| &question.section == section)
        && (!quick
            || backup
            || (progress.fresh && question.id == super::terminal::WORK_STYLE)
            || matches!(question.id.as_str(), "user-contexts" | "user-hosts")
            || (question.id == "user-context-description"
                && progress.answers["profile"]["contexts"]
                    .as_array()
                    .is_some_and(Vec::is_empty)))
}

/// The default folder answer is saved too, so a later run knows it was asked (OV170-189); only
/// a folder typed before switching back to the default is dropped. A setup without a `backup`
/// group keeps none: indexing with `[]` here would insert `backup: null`.
fn drop_unused_backup_location(answers: &mut Value) {
    if let Some(backup) = answers.get_mut("backup").and_then(Value::as_object_mut) {
        if backup.get("mode").and_then(Value::as_str) != Some("custom") {
            backup.remove("location");
        }
    }
}

/// A worker count typed before switching away from the custom limit is dropped (OV170-187).
/// A setup without a `worker_limit` group keeps none.
fn drop_unused_worker_count(answers: &mut Value) {
    if let Some(limit) = answers
        .get_mut("worker_limit")
        .and_then(Value::as_object_mut)
    {
        if limit.get("mode").and_then(Value::as_str) != Some("custom") {
            limit.remove("count");
        }
    }
}

pub(super) fn set_value(
    document: &mut Value,
    pointer: &str,
    value: Value,
) -> Result<(), SetupError> {
    let (parent, key) = pointer
        .rsplit_once('/')
        .ok_or_else(|| SetupError::Internal("invalid preference pointer".to_owned()))?;
    // An optional group that an existing setup does not write yet, such as `backup`, starts
    // empty below the top level.
    if let Some(name) = parent.strip_prefix('/').filter(|name| !name.contains('/')) {
        if let Some(root) = document.as_object_mut() {
            root.entry(name.to_owned())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
        }
    }
    let object = document
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| SetupError::Internal("missing preference object".to_owned()))?;
    object.insert(key.replace("~1", "/").replace("~0", "~"), value);
    Ok(())
}

pub(super) fn persist(
    store: &ProgressStore,
    progress: &mut Conversation,
) -> Result<(), SetupError> {
    progress.snapshot = store.save(&progress.snapshot, &progress.record)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn preview_apply<R: BufRead, W: Write>(
    options: &Options,
    root: &Path,
    root_cap: &cap_std::fs::Dir,
    existing: Option<&[u8]>,
    store: &ProgressStore,
    progress: &mut Conversation,
    terminal: &mut Terminal<R, W>,
) -> Result<crate::ActionResult, SetupError> {
    terminal.checking_apps()?;
    if progress.answers["persona"]["id"] != "custom" {
        progress.answers["persona"]
            .as_object_mut()
            .expect("persona object")
            .remove("custom_description");
    }
    drop_unused_backup_location(&mut progress.answers);
    drop_unused_worker_count(&mut progress.answers);
    super::host_windows::drop_unfinished(&mut progress.answers);
    let bytes = serde_json::to_vec(&progress.answers)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    let mut input =
        tempfile::NamedTempFile::new().map_err(|error| SetupError::Internal(error.to_string()))?;
    input
        .write_all(&bytes)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    let mut args = user_setup::Arguments {
        answers: input.path().to_owned(),
        mode: user_setup::SetupMode::DryRun,
        user_root: root.to_owned(),
        root_cap: root_cap
            .try_clone()
            .map_err(|error| SetupError::Internal(error.to_string()))?,
    };
    let preview =
        user_setup::execute_answers(&args, &bytes, user_setup::SetupBase::Expected(existing))?;
    super::host_scope::bind_deactivations(&preview, &mut progress.record)?;
    super::host_scope::display_deactivations(&progress.record, terminal)?;
    if !super::vector_choice::collect(root_cap, store, progress, terminal)? {
        return Ok(pending(terminal.language, "hive.setup-input-pending"));
    }
    if !super::monitor_start::collect(root, existing, store, progress, terminal)? {
        return Ok(pending(terminal.language, "hive.setup-input-pending"));
    }
    super::monitor_stop::bind(root, &mut progress.record)?;
    if progress.monitor_stop.is_some() {
        terminal.say("Hive가 등록한 백그라운드 측정를 해제하고 종료를 확인합니다. 지난 사용량 기록은 보존합니다.",
            "Remove the owned Hive monitor registration and confirm that it stopped. Keep usage history.")?;
    }
    if !super::index_rebuild::collect(root, root_cap, store, progress, terminal)? {
        return Ok(pending(terminal.language, "hive.setup-input-pending"));
    }
    let displayed = display_preview(&progress.answers, terminal)?;
    super::vector_choice::display(&progress.record, terminal)?;
    progress.phase = ProgressPhase::Previewed;
    persist(store, progress)?;
    if options.dry_run {
        return Ok(pending(terminal.language, "hive.setup-input-pending"));
    }
    if !terminal.confirm()? {
        return Ok(declined(terminal.language, "hive.setup-input-pending"));
    }
    if options
        .legacy_budget
        .as_ref()
        .is_some_and(|budget| budget.apply_deadline().is_none())
    {
        return Ok(pending(terminal.language, "hive.update-input-pending"));
    }
    record_bundle_acceptance(progress, &displayed)?;
    super::monitor_start::preflight(root, &progress.record)?;
    // Held for this thread, so the apply worker of an older updater's child can join it.
    let _hold = setup_lock::hold(root_cap, setup_lock::WAIT).map_err(SetupError::Conflict)?;
    let bytes = serde_json::to_vec(&progress.answers)
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    input
        .as_file_mut()
        .set_len(0)
        .and_then(|()| input.rewind())
        .and_then(|()| input.write_all(&bytes))
        .map_err(|error| SetupError::Internal(error.to_string()))?;
    super::application::begin(store, &progress.snapshot, &mut progress.record)?;
    args.mode = user_setup::SetupMode::Apply;
    let application = if let Some(budget) = &options.legacy_budget {
        super::worker::apply(&args, &bytes, existing, &progress.operation_id, budget)
    } else {
        super::legacy::apply(&args, &bytes, existing, &progress.record)
    };
    let applied = super::application::finish(store, &progress.record, application)?;
    Ok(completed_result(
        &progress.operation_id,
        applied,
        terminal.language,
    ))
}

/// An unverified monitor keeps the success result but says so and names its retry command.
fn completed_result(
    operation_id: &str,
    applied: crate::ActionResult,
    language: InterfaceLanguage,
) -> crate::ActionResult {
    let unverified = applied
        .data
        .as_ref()
        .map(|data| data["monitor_activation"].clone())
        .filter(|report| report["runtime_verification"] == "unverified");
    let (ko, en) = if unverified.is_some() {
        (
            "Hive 전역 설정 적용 완료. 백그라운드 측정 작동은 확인하지 못함, 다시 시도 명령 안내",
            "Hive user setup applied; usage monitor unverified, retry command shown",
        )
    } else {
        (
            "Hive 전역 설정 적용·검증 완료",
            "Hive user setup applied and verified",
        )
    };
    let mut completed = result(
        "success",
        0,
        "hive.user-setup-complete",
        language,
        ko,
        en,
        Some(
            json!({"operation_id":operation_id,"changed_file_count":applied.changed_paths.len(),"model_calls":0}),
        ),
        None,
    );
    completed.changed_paths = applied.changed_paths;
    super::monitor_start::report_unverified(&mut completed, unverified);
    completed
}

fn record_bundle_acceptance(
    progress: &mut Conversation,
    displayed: &hive_core::setup::QuestionCatalog,
) -> Result<(), SetupError> {
    // The bundle confirmation records acceptance only for choices displayed above.
    let expanded = super::host_windows::expand(&displayed.questions, &progress.answers);
    let accepted_questions: Vec<_> = expanded
        .iter()
        .filter(|q| q.scope == PreferenceScope::User && q.applicable(&progress.answers))
        .collect();
    for question in accepted_questions {
        if progress.answers["preference_decisions"][&question.key]["origin"] == "default" {
            if let Some(value) = progress.answers.pointer(&question.key).cloned() {
                let mut decision = PreferenceDecision::new(
                    &value,
                    DecisionOrigin::AcceptedDefault,
                    PreferenceInput::Terminal,
                    PreferenceScope::User,
                    env!("CARGO_PKG_VERSION"),
                    Some(user_setup::feature_now_unix()?),
                )
                .map_err(SetupError::Internal)?;
                decision.question_id = Some(question.id.clone());
                decision.question_revision = Some(question.revision);
                progress.answers["preference_decisions"][&question.key] = json!(decision);
            }
        }
    }
    Ok(())
}

pub(super) fn display_preview<R: BufRead, W: Write>(
    answers: &Value,
    terminal: &mut Terminal<R, W>,
) -> Result<hive_core::setup::QuestionCatalog, SetupError> {
    use super::layout::{self, Row};
    let korean = terminal.language == InterfaceLanguage::Ko;
    let mut lines = vec![
        String::new(),
        layout::title(if korean {
            "적용 전 확인"
        } else {
            "Preview"
        }),
    ];
    lines.extend(layout::block(
        if korean {
            "선택한 앱의 Hive 설정과 지침 갱신. 기존 사용자 자료 보존."
        } else {
            "Update Hive settings and instructions for the selected apps. Preserve existing user data."
        },
        layout::INDENT,
    ));
    let displayed = catalog()?;
    let groups: [(&str, &str, &[&str]); 5] = [
        (
            "일반",
            "General",
            &[
                "language", "setup", "persona", "review", "tools", "backup", "profile", "hosts",
                "updates",
            ],
        ),
        ("기능", "Features", &["skills"]),
        ("지식", "Knowledge", &["wiki", "vector"]),
        ("사용량", "Usage", &["usage"]),
        ("알림", "Notifications", &["notifications"]),
    ];
    let mut rows: Vec<Vec<Row>> = groups.iter().map(|_| Vec::new()).collect();
    for question in super::host_windows::expand(&displayed.questions, answers)
        .iter()
        .filter(|q| q.scope == PreferenceScope::User && q.applicable(answers))
    {
        if let Some(value) = answers
            .pointer(&question.key)
            .or_else(|| cleared_description(answers, question).then_some(&Value::Null))
        {
            let group = groups
                .iter()
                .position(|(_, _, sections)| sections.contains(&question.section.as_str()))
                .unwrap_or(0);
            let mut values = layout::values(question, value, korean);
            if question.id == "discord-dashboard" {
                values.extend(
                    super::discord_channels::dashboard_target(answers, korean)
                        .and_then(|target| target["note"].as_str().map(str::to_owned)),
                );
            }
            rows[group].push(Row {
                name: layout::display_title(&question.id, korean),
                values,
            });
        }
    }
    for ((ko, en, _), rows) in groups.iter().zip(rows) {
        if rows.is_empty() {
            continue;
        }
        lines.push(String::new());
        lines.push(layout::section(if korean { ko } else { en }));
        lines.extend(layout::table(&rows).lines().map(str::to_owned));
    }
    for line in lines {
        writeln!(terminal.writer, "{line}")
            .map_err(|error| SetupError::Input(error.to_string()))?;
    }
    Ok(displayed)
}

fn inspect_settings<R: BufRead, W: Write>(
    root: &Path,
    config: Option<&user_setup::UserSetupConfig>,
    snapshot: &ProgressSnapshot,
    terminal: &mut Terminal<R, W>,
    json_output: bool,
) -> Result<crate::ActionResult, SetupError> {
    let manual_commands = config.map_or_else(Vec::new, |config| {
        config
            .selected_hosts
            .iter()
            .map(|host| crate::usage_control::manual_usage_command(root, host.as_str()))
            .collect::<Vec<_>>()
    });
    let migration = config
        .map(|config| user_setup::migration::inspect(root, config))
        .transpose()?
        .flatten();
    let policy = config
        .and_then(|c| c.usage_monitor.policy.as_ref())
        .or_else(|| {
            migration
                .as_ref()
                .and_then(|preview| preview.candidate.usage_monitor.policy.as_ref())
        });
    let usage_windows = config.map_or_else(Vec::new, |config| {
        config
            .selected_hosts
            .iter()
            .map(|host| {
                crate::usage_control::host_window_summary(&config.usage_monitor, host.as_str())
            })
            .collect::<Vec<_>>()
    });
    let monitor = crate::usage_monitor::setup_status(root);
    let root_cap =
        crate::user_install::open_user_root_for_setup(root).map_err(SetupError::Conflict)?;
    let (_, feature_preferences) = user_setup::load_feature_answers(&root_cap)?;
    if !json_output {
        if let Some(config) = migration
            .as_ref()
            .map(|preview| &preview.candidate)
            .or(config)
        {
            let values = serde_json::to_value(config)
                .map_err(|error| SetupError::Internal(error.to_string()))?;
            display_preview(&values, terminal)?;
        } else {
            terminal.say(
                "아직 저장된 설정이 없습니다.",
                "No settings have been saved yet.",
            )?;
        }
        display_monitor(&monitor, terminal)?;
        if !crate::display_options::quiet() && !manual_commands.is_empty() {
            terminal.say("경고는 이미 확인한 사용량을 이용하며 추가로 조회하지 않습니다. 설정을 바꾸지 않고 사용량을 직접 확인하려면 다음 명령을 실행하세요.",
                "Warnings reuse existing measurements without extra queries. To read usage without changing your settings, run one of these commands:")?;
            for command in &manual_commands {
                let command = command.strip_suffix(" --output json").unwrap_or(command);
                terminal.say(command, command)?;
            }
        }
    }
    Ok(result(
        "success",
        0,
        "hive.setup-shown",
        terminal.language,
        "저장된 설정과 미완료 질문 조회 완료",
        "Stored settings and pending questions inspected",
        Some(
            json!({"stored":config,"effective_usage":policy.map(|p| json!({"preflight":p.effective_preflight(),"midway":p.effective_midway()})),
            "pending":snapshot.progress.as_ref().filter(|p| p.phase != ProgressPhase::Complete),"actual_monitor_state":monitor,
            "feature_preferences":feature_preferences,"vector_runtime_verification":"not-performed",
            "manual_usage_commands":manual_commands,"usage_windows":usage_windows,
            "migration_preview":migration,"pending_questions":config.map_or_else(Vec::new, user_setup::migration::pending_questions)}),
        ),
        None,
    ))
}

pub(super) fn display_monitor<R: BufRead, W: Write>(
    monitor: &Value,
    terminal: &mut Terminal<R, W>,
) -> Result<(), SetupError> {
    let (saved_ko, saved_en) = match monitor["saved_enabled"].as_bool() {
        Some(true) => ("켜짐", "on"),
        Some(false) => ("꺼짐", "off"),
        None if monitor["configuration"] == "absent" => ("설정 없음", "not configured"),
        None => ("확인 못함", "unverified"),
    };
    let (state_ko, state_en) = match monitor["controller_state"].as_str() {
        Some("running") => ("실행 중", "running"),
        Some("stopped") => ("종료 확인", "stop confirmed"),
        Some("not-configured") => ("설정 없음", "not configured"),
        _ => ("확인 못함", "unverified"),
    };
    terminal.say(
        &format!("백그라운드 측정 저장 선택: {saved_ko}"),
        &format!("Saved monitoring selection: {saved_en}"),
    )?;
    terminal.say(
        &format!("확인한 백그라운드 측정 상태: {state_ko}"),
        &format!("Observed monitor state: {state_en}"),
    )?;
    if monitor["controller_state"] != "not-configured" {
        terminal.say(
            "사용량 모니터 알림: Discord로만 전송, 창 없음",
            "Usage-monitor alerts: Discord only, no window",
        )?;
        if monitor["notice"]["undelivered"] == true {
            terminal.say(
                "Discord로 보내지 못한 사용량 모니터 알림 있음. Discord 사용량 알림 설정 필요",
                "A usage-monitor alert did not reach Discord. Set up Discord usage notices",
            )?;
        }
    }
    if monitor["controller_state"] == "running" {
        terminal.say(
            if monitor["monitoring_verified"] == true {
                "백그라운드 측정과 제어: 정상 확인"
            } else {
                "백그라운드 측정과 제어: 확인 못함"
            },
            if monitor["monitoring_verified"] == true {
                "Observation and control: verified"
            } else {
                "Observation and control: unverified"
            },
        )?;
    }
    Ok(())
}

/// A person declined at the final confirmation; JSON keeps the pending code for agents.
pub(super) fn declined(language: InterfaceLanguage, code: &'static str) -> crate::ActionResult {
    let mut result = pending(language, code);
    result.data = Some(serde_json::json!({"declined": true}));
    result
}

pub(super) fn pending(language: InterfaceLanguage, code: &'static str) -> crate::ActionResult {
    result(
        "needs-input",
        2,
        code,
        language,
        "설정이 아직 끝나지 않았습니다. AI 에이전트는 설정 요약(--show --summary)과 답변 파일 미리보기(--input-channel agent --dry-run)로, 사람은 터미널에서 이어서 진행할 수 있습니다.",
        "Setup is pending. An AI agent continues with the setup summary (--show --summary) and an answer-file preview (--input-channel agent --dry-run); a person can continue in a terminal.",
        None,
        Some("hive setup --scope user --resume".to_owned()),
    )
}

#[allow(clippy::too_many_arguments)]
fn result(
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    language: InterfaceLanguage,
    ko: &str,
    en: &str,
    data: Option<Value>,
    next_action: Option<String>,
) -> crate::ActionResult {
    crate::ActionResult {
        schema_version: 1,
        action: "SetupHiveUser",
        status,
        exit_code,
        code,
        message: if language == InterfaceLanguage::Ko {
            ko
        } else {
            en
        }
        .to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_user_setup_offers_the_agent_path_before_the_terminal() {
        for review in [false, true] {
            let mut result = pending(InterfaceLanguage::En, "hive.setup-needs-input");
            route_pending_to_agent(&mut result, "/tmp/u", review, InterfaceLanguage::En);
            let next = result.next_action.as_deref().unwrap();
            let data = result.data.as_ref().unwrap();
            assert!(data["terminal_next_action"]
                .as_str()
                .unwrap()
                .contains("--resume"));
            assert_eq!(data["agent_next_actions"].as_array().unwrap().len(), 2);
            if review {
                assert!(next.contains("--review --dry-run"));
                assert!(next.contains("--review-answers <answers-file>"));
            } else {
                assert!(next.contains("--show --summary"));
                assert!(next.contains("--input-channel agent --dry-run"));
                assert!(!next.contains("--resume"));
            }
        }
        assert!(pending(InterfaceLanguage::En, "hive.setup-input-pending")
            .message
            .contains("--show --summary"));
    }

    #[test]
    fn an_unverified_monitor_keeps_the_terminal_setup_successful_with_its_retry() {
        let retry = "hive usage monitor enable --user-root 'u' --confirm d --output json";
        let mut applied = result(
            "success",
            0,
            "hive.user-setup-complete",
            InterfaceLanguage::En,
            "",
            "",
            Some(
                json!({"monitor_activation":{"runtime_verification":"unverified",
                "retry_command":retry}}),
            ),
            None,
        );
        applied.changed_paths = vec![".hive/config/user-setup.yml".into()];
        let completed = completed_result("op", applied, InterfaceLanguage::En);
        assert_eq!((completed.status, completed.exit_code), ("success", 0));
        assert_eq!(completed.code, "hive.user-setup-complete");
        assert!(completed.message.contains("unverified"));
        assert_eq!(completed.next_action.as_deref(), Some(retry));
        assert_eq!(completed.changed_paths, [".hive/config/user-setup.yml"]);
        let data = completed.data.unwrap();
        assert_eq!(data["operation_id"], "op");
        assert_eq!(data["monitor_activation"]["retry_command"], retry);
    }
    use crate::discord::bot::BotError;
    use std::io::Cursor;

    #[test]
    fn pending_language_change_controls_input_and_resume_notices_before_config_apply() {
        for (stored, pending) in [
            (InterfaceLanguage::Ko, InterfaceLanguage::En),
            (InterfaceLanguage::En, InterfaceLanguage::Ko),
        ] {
            let root = tempfile::tempdir().unwrap();
            let file = root.path().join(user_setup::USER_SETUP_RELATIVE);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let before = serde_json::to_vec(&super::super::default_answers(Some(stored))).unwrap();
            std::fs::write(&file, &before).unwrap();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let progress = store
                .new_progress(
                    "user-language".into(),
                    super::super::default_answers(Some(pending)),
                )
                .unwrap();
            store.save(&store.load().unwrap(), &progress).unwrap();
            for mode in [InteractionMode::NonInteractive, InteractionMode::Terminal] {
                let mut terminal = Terminal {
                    reader: Cursor::new(b""),
                    writer: Vec::new(),
                    language: stored,
                };
                let result = execute(&options(root.path()), mode, &mut terminal).unwrap();
                assert_eq!(result.status, "needs-input");
                assert_eq!(terminal.language, pending);
                // An agent sees nothing; a person is asked, in the draft's language, whether to
                // continue the unfinished setup before anything else.
                let shown = String::from_utf8(terminal.writer).unwrap();
                if mode == InteractionMode::NonInteractive {
                    assert_eq!(shown, "");
                } else {
                    let asked = if pending == InterfaceLanguage::Ko {
                        "지난번에 끝내지 않은 설정이 있습니다."
                    } else {
                        "You left a setup unfinished last time."
                    };
                    assert!(shown.contains(asked), "{shown}");
                }
                assert_eq!(std::fs::read(&file).unwrap(), before);
            }
        }
    }

    #[test]
    fn project_overrides_validate_registered_metadata_without_opening_project_directories() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("unavailable-project");
        let registry = json!({"schema_version":1,"projects":[{"id":"known-project","root":missing,
            "enabled":true,"language":"en","visibility":"shared"}]});
        let path = root
            .path()
            .join(hive_wiki::shared::PROJECT_REGISTRY_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = serde_json::to_vec(&registry).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.answers = super::super::default_answers(Some(InterfaceLanguage::En));
        let catalog = catalog().unwrap();
        let question = catalog
            .questions
            .iter()
            .find(|q| q.id == "usage-project-overrides")
            .unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new(b"{\"missing\":30}\n{\"known-project\":101}\n{\"known-project\":19}\n{\"known-project\":40}\n"),
            writer: Vec::new(), language: InterfaceLanguage::En,
        };
        assert_eq!(
            ask_flow(&store, &mut progress, question, None, false, &mut terminal).unwrap(),
            Flow::Next
        );
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
                .unwrap();
        user_setup::validate_registered_project_overrides(&config, root.path()).unwrap();
        assert_eq!(config.usage_monitor.project_overrides["known-project"], 40);
        assert_eq!(
            String::from_utf8(terminal.writer)
                .unwrap()
                .matches(&question.prompt.en)
                .count(),
            4
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert!(!missing.exists());
        assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
        let empty = tempfile::tempdir().unwrap();
        let empty_store = ProgressStore::open(empty.path(), None).unwrap();
        assert!(
            !registered_overrides(&empty_store, &progress.answers, &json!({"unknown":30})).unwrap()
        );
        assert!(registered_overrides(&empty_store, &progress.answers, &json!({})).unwrap());
        assert!(!empty.path().join(".hive").exists());
    }

    #[test]
    fn only_confirmed_noninteractive_resume_passes_the_input_gate() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut snapshot = store.load().unwrap();
        let mut record = store
            .new_progress("file-apply".into(), fresh_answers())
            .unwrap();
        let mut options = options(root.path());
        options.resume = true;
        let mut terminal = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        for (phase, needs_input) in [
            (ProgressPhase::AwaitingAnswers, true),
            (ProgressPhase::Previewed, true),
            (ProgressPhase::Applying, false),
            (ProgressPhase::RecoverableFailure, false),
        ] {
            record.phase = phase;
            snapshot.progress = Some(record.clone());
            assert_eq!(
                preliminary_result(
                    &options,
                    InteractionMode::NonInteractive,
                    &store,
                    &snapshot,
                    None,
                    &mut terminal,
                )
                .unwrap()
                .is_some(),
                needs_input
            );
        }
        assert!(parse(&[
            "--scope".into(),
            "user".into(),
            "--resume".into(),
            "--dry-run".into()
        ])
        .is_err());
        assert_eq!(terminal.writer, Vec::<u8>::new());
        assert!(!root.path().join(".hive").exists());
    }

    fn options(root: &Path) -> Options {
        Options {
            root: root.to_owned(),
            interaction: InteractionRequest::default(),
            resume: false,
            review: false,
            review_answers: None,
            show: false,
            dry_run: false,
            section: None,
            legacy_budget: None,
            update_hosts: Vec::new(),
            discard_pending: false,
            discord_channels: super::super::discord_channels::no_channels,
            discord_register: super::super::discord_decision_user::NO_TOKEN,
        }
    }

    fn conversation(store: &ProgressStore) -> Conversation {
        Conversation {
            record: store
                .new_progress("user-language".to_owned(), fresh_answers())
                .unwrap(),
            snapshot: store.load().unwrap(),
            fresh: true,
        }
    }

    #[test]
    fn notification_section_collects_privacy_and_fields_then_clears_a_disabled_reference() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.answers = super::super::default_answers(Some(InterfaceLanguage::En));
        progress.setup_mode = Some("custom".into());
        progress.selected_section = Some("notifications".into());
        let mut terminal = Terminal {
            reader: Cursor::new(b"no\nyes\n1\n123456789012345678\n\n\n\n\n\n2\n1,5\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
                .unwrap();
        assert_eq!(config.usage_monitor.popup_enabled, Some(false));
        assert!(config.usage_monitor.discord.enabled);
        // "One channel" asks only the default channel ID; no variable name is ever asked.
        let discord = &config.usage_monitor.discord;
        assert_eq!(discord.layout, user_setup::DiscordLayout::Single);
        assert_eq!(
            discord.default_channel_id.as_deref(),
            Some("123456789012345678")
        );
        assert!(discord.category_channels.is_empty());
        let asked = String::from_utf8(terminal.writer.clone()).unwrap();
        assert!(
            asked.contains("All Hive Discord messages in one channel"),
            "{asked}"
        );
        // Without a bot token the channel list falls back to typing the ID, in one line.
        assert!(
            asked.contains("HIVE_DISCORD_BOT_TOKEN is not set, so Hive cannot list"),
            "{asked}"
        );
        assert!(asked.contains("default Discord channel"), "{asked}");
        assert!(
            asked.contains("all Hive Discord messages → channel ID 123456789012345678"),
            "{asked}"
        );
        assert!(asked.contains("Copy Channel ID"), "{asked}");
        assert!(asked.contains("HIVE_DISCORD_BOT_TOKEN"), "{asked}");
        assert!(!asked.contains("environment variable name"), "{asked}");
        assert_eq!(
            config.usage_monitor.discord.request_privacy,
            user_setup::DiscordRequestPrivacy::RawPrompt
        );
        assert_eq!(
            progress.answers["usage_monitor"]["discord"]["message_fields"],
            json!(["remaining-usage", "host"])
        );
        assert_eq!(
            progress.answers["preference_decisions"]["/usage_monitor/discord/request_privacy"]
                ["origin"],
            "explicit"
        );
        assert!(!config.usage_monitor.policy.unwrap().monitor_enabled);
        assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
        let mut disable = Terminal {
            reader: Cursor::new(b"no\nno\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut disable
        )
        .unwrap());
        assert!(progress.answers["usage_monitor"]["discord"]
            .get("default_channel_id")
            .is_none());
        assert!(progress.answers["preference_decisions"]
            .get("/usage_monitor/discord/default_channel_id")
            .is_none());
        assert!(!String::from_utf8(disable.writer)
            .unwrap()
            .contains("How much request content"));
        user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
            .unwrap();
    }

    /// Run the notifications section with a fake registrar; returns the screen and answers.
    fn decision_user(
        registrar: super::super::discord_decision_user::Registrar,
        input: &[u8],
        language: InterfaceLanguage,
    ) -> (String, Value) {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.answers = super::super::default_answers(Some(language));
        progress.setup_mode = Some("custom".into());
        progress.selected_section = Some("notifications".into());
        let mut terminal = Terminal {
            reader: Cursor::new(input.to_vec()),
            writer: Vec::new(),
            language,
        };
        let mut options = options(root.path());
        options.discord_register = registrar;
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options,
            &mut terminal
        )
        .unwrap());
        user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
            .unwrap();
        (
            String::from_utf8(terminal.writer).unwrap(),
            progress.answers.clone(),
        )
    }

    const REGISTERED: &str = "111111111111111111";

    const FAKE_BOT: super::super::discord_decision_user::Registrar =
        super::super::discord_decision_user::Registrar {
            ready: || Ok(()),
            register: |channel, korean| {
                assert_eq!(channel, "123456789012345678");
                assert!(korean);
                Ok(REGISTERED.to_owned())
            },
        };

    #[test]
    fn the_decision_answerer_is_registered_by_reaction_and_shown() {
        // Popup off, Discord on, one channel by ID, confirm, register by reaction, privacy,
        // fields.
        let (screen, answers) = decision_user(
            FAKE_BOT,
            b"no\nyes\n1\n123456789012345678\n\n1\n\n\n\n1\n1\n",
            InterfaceLanguage::Ko,
        );
        assert_eq!(
            answers["usage_monitor"]["discord"]["allowed_user_ids"],
            json!([REGISTERED])
        );
        assert!(screen.contains("반응으로 등록(권장)"), "{screen}");
        assert!(screen.contains("결정 질문에 답할 사람"), "{screen}");
        assert!(
            screen.contains("✅를 누른 사람: 사용자 ID 111111111111111111"),
            "{screen}"
        );
        assert_eq!(
            answers["preference_decisions"]["/usage_monitor/discord/allowed_user_ids"]
                ["question_id"],
            "discord-decision-user"
        );
        // Enter on the next two screens keeps the recommended choices (OV170-075).
        assert_eq!(answers["usage_monitor"]["discord"]["no_reply_mode"], "auto");
        assert_eq!(
            answers["usage_monitor"]["discord"]["decision_wait_seconds"],
            1800
        );
        assert_eq!(
            answers["preference_decisions"]["/usage_monitor/discord/no_reply_mode"]["origin"],
            "accepted-default"
        );
    }

    #[test]
    fn no_reply_and_waiting_time_offer_their_choices_a_way_back_and_typed_minutes() {
        // Popup no, Discord on, one channel by ID, confirm, skip the answerer; "When nobody
        // answers": manual; "Waiting time": `<` back, independent; "Enter minutes", `<` back to
        // the choices, "Enter minutes" again, a bad value, 90 minutes; privacy, fields.
        let (screen, answers) = decision_user(
            super::super::discord_decision_user::NO_TOKEN,
            b"no\nyes\n1\n123456789012345678\n\n\n2\n<\n3\n5\n<\n5\n0\n90\n\n1\n1\n",
            InterfaceLanguage::Ko,
        );
        let discord = &answers["usage_monitor"]["discord"];
        assert_eq!(discord["no_reply_mode"], "independent");
        assert_eq!(discord["decision_wait_seconds"], 5400);
        for (key, id) in [
            ("/usage_monitor/discord/no_reply_mode", "discord-no-reply"),
            (
                "/usage_monitor/discord/decision_wait_seconds",
                "discord-decision-wait",
            ),
        ] {
            assert_eq!(answers["preference_decisions"][key]["question_id"], id);
            assert_eq!(answers["preference_decisions"][key]["origin"], "explicit");
        }
        for text in [
            "] 답이 없을 때",
            "1. 자동(권장) (기본값)",
            "2. 직접 승인",
            "3. 독립 작업",
            "4. 이전 질문으로 돌아가기 (<)",
            "] 기다리는 시간",
            "1. 30분 (기본값)",
            "2. 1시간",
            "3. 4시간",
            "4. 24시간",
            "5. 직접 입력(분)",
            "6. 이전 질문으로 돌아가기 (<)",
            "1부터 1440 사이",
            "<. 이전 질문으로 돌아가기",
        ] {
            assert!(screen.contains(text), "{text}\n{screen}");
        }
        // Going back from the waiting time reopened "When nobody answers".
        assert_eq!(screen.matches("] 답이 없을 때").count(), 2, "{screen}");
        assert!(screen.contains("백그라운드 에이전트"), "{screen}");
        // The pre-save summary shows both answers in words.
        let mut terminal = Terminal {
            reader: Cursor::new(Vec::new()),
            writer: Vec::new(),
            language: InterfaceLanguage::Ko,
        };
        display_preview(&answers, &mut terminal).unwrap();
        let preview = String::from_utf8(terminal.writer).unwrap();
        assert!(preview.contains("답이 없을 때"), "{preview}");
        assert!(preview.contains("독립 작업"), "{preview}");
        assert!(preview.contains("기다리는 시간"), "{preview}");
        assert!(preview.contains("1시간 30분"), "{preview}");
        // With Discord off neither question is asked nor saved.
        let (screen, answers) = decision_user(
            super::super::discord_decision_user::NO_TOKEN,
            b"no\nno\n",
            InterfaceLanguage::En,
        );
        assert!(!screen.contains("When nobody answers"), "{screen}");
        assert!(answers["usage_monitor"]["discord"]
            .get("no_reply_mode")
            .is_none());
        assert!(answers["usage_monitor"]["discord"]
            .get("decision_wait_seconds")
            .is_none());
    }

    #[test]
    fn without_a_token_the_answerer_is_typed_or_skipped_and_back_reopens_the_channels() {
        // `<` returns to the Discord channel summary; confirm; type IDs (one bad try); then
        // privacy and fields.
        let (screen, answers) = decision_user(
            super::super::discord_decision_user::NO_TOKEN,
            b"no\nyes\n1\n123456789012345678\n\n<\n\n1\nabc\n111111111111111111, 222222222222222222\n\n\n\n1\n1\n",
            InterfaceLanguage::En,
        );
        assert_eq!(
            answers["usage_monitor"]["discord"]["allowed_user_ids"],
            json!([REGISTERED, "222222222222222222"])
        );
        assert!(
            screen.contains("HIVE_DISCORD_BOT_TOKEN is not set, so registering by reaction"),
            "{screen}"
        );
        assert!(!screen.contains("Register by reaction"), "{screen}");
        assert!(
            screen.contains("Go back to the previous question"),
            "{screen}"
        );
        assert_eq!(
            screen.matches("] Discord channel check").count(),
            2,
            "{screen}"
        );
        assert!(
            screen.contains("The structure does not match this setting"),
            "{screen}"
        );
        // Skipping saves nothing and still counts as answered.
        let (_, skipped) = decision_user(
            super::super::discord_decision_user::NO_TOKEN,
            b"no\nyes\n1\n123456789012345678\n\n2\n\n\n\n1\n1\n",
            InterfaceLanguage::En,
        );
        assert!(skipped["usage_monitor"]["discord"]
            .get("allowed_user_ids")
            .is_none());
        assert!(
            skipped["preference_decisions"]["/usage_monitor/discord/allowed_user_ids"].is_object()
        );
    }

    #[test]
    fn turning_discord_off_drops_the_saved_answerer() {
        let mut answers = json!({"usage_monitor": {"discord": {
            "enabled": true, "allowed_user_ids": [REGISTERED], "no_reply_mode": "manual",
            "decision_wait_seconds": 3600}},
            "preference_decisions": {"/usage_monitor/discord/allowed_user_ids": {},
                "/usage_monitor/discord/no_reply_mode": {},
                "/usage_monitor/discord/decision_wait_seconds": {}}});
        let mut answered = std::collections::BTreeMap::from([
            ("discord-decision-user".to_owned(), 1),
            ("discord-no-reply".to_owned(), 1),
            ("discord-decision-wait".to_owned(), 1),
        ]);
        let catalog = catalog().unwrap();
        let enabled = catalog
            .questions
            .iter()
            .find(|q| q.id == "discord-enabled")
            .unwrap();
        super::super::discord_channels::settle(&mut answers, &mut answered, enabled, &json!(false));
        assert!(answers["usage_monitor"]["discord"]
            .get("allowed_user_ids")
            .is_none());
        assert!(answers["preference_decisions"]
            .get("/usage_monitor/discord/allowed_user_ids")
            .is_none());
        for key in ["no_reply_mode", "decision_wait_seconds"] {
            assert!(
                answers["usage_monitor"]["discord"].get(key).is_none(),
                "{key}"
            );
            assert!(answers["preference_decisions"]
                .get(format!("/usage_monitor/discord/{key}"))
                .is_none());
        }
        assert!(answered.is_empty());
    }

    /// Run the notifications section with simulated input and a fake channel source. Returns
    /// the screen text; `HIVE_SETUP_TRANSCRIPT_DIR` (tests only) also saves it for review.
    fn notifications(
        store: &ProgressStore,
        progress: &mut Conversation,
        root: &Path,
        source: super::super::discord_channels::ChannelSource,
        input: &str,
    ) -> String {
        let mut terminal = Terminal {
            reader: Cursor::new(input.as_bytes().to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let mut options = options(root);
        options.discord_channels = source;
        assert!(collect(
            store,
            progress,
            &catalog().unwrap().questions,
            &options,
            &mut terminal
        )
        .unwrap());
        String::from_utf8(terminal.writer).unwrap()
    }

    /// The bot sees five text channels in one server. It matches the channel source signature.
    #[allow(clippy::unnecessary_wraps)]
    fn five_channels() -> Result<Vec<crate::discord::channels::ListedChannel>, BotError> {
        Ok([
            ("100000000000000001", "sessions"),
            ("200000000000000002", "usage-monitor"),
            ("300000000000000003", "loops"),
            ("400000000000000004", "decisions"),
            ("500000000000000005", "mediation"),
        ]
        .into_iter()
        .map(|(id, name)| crate::discord::channels::ListedChannel {
            id: id.to_owned(),
            name: name.to_owned(),
            server: "Home".to_owned(),
        })
        .collect())
    }

    fn unreachable_discord() -> Result<Vec<crate::discord::channels::ListedChannel>, BotError> {
        Err(BotError::Unavailable)
    }

    fn notification_progress(store: &ProgressStore) -> Conversation {
        let mut progress = conversation(store);
        progress.answers = super::super::default_answers(Some(InterfaceLanguage::En));
        progress.setup_mode = Some("custom".into());
        progress.selected_section = Some("notifications".into());
        progress
    }

    fn saved_discord(progress: &Conversation) -> user_setup::DiscordNoticePreferences {
        user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
            .unwrap()
            .usage_monitor
            .discord
    }

    fn save_transcript(name: &str, screen: &str) {
        if let Some(dir) = std::env::var_os("HIVE_SETUP_TRANSCRIPT_DIR") {
            std::fs::write(Path::new(&dir).join(format!("{name}.txt")), screen).unwrap();
        }
    }

    const SESSIONS: &str = "100000000000000001";

    #[test]
    fn discord_single_channel_is_picked_by_name_from_the_bot_list() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // Popup no, Discord yes, one channel, #sessions, confirm, privacy and fields.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n1\n1\n\n\n\n\n\n1\n1\n",
        );
        save_transcript("single", &screen);
        assert!(screen.contains("1. #sessions (Home)"), "{screen}");
        assert!(screen.contains("6. Enter a channel ID"), "{screen}");
        assert!(
            screen.contains("all Hive Discord messages → #sessions"),
            "{screen}"
        );
        let discord = saved_discord(&progress);
        assert_eq!(discord.layout, user_setup::DiscordLayout::Single);
        assert_eq!(discord.default_channel_id.as_deref(), Some(SESSIONS));
        assert!(discord.category_channels.is_empty());
    }

    #[test]
    fn discord_maintainer_layout_needs_one_pick_beyond_the_default() {
        use user_setup::DiscordCategory::{Decision, Loop, Mediation, UsageMonitor};
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // Split, #sessions as default, #usage-monitor for alerts, Enter keeps the default for
        // the other kinds, confirm the summary.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n2\n1\n3\n\n\n\n\n\n\n\n\n1\n1\n",
        );
        save_transcript("split-maintainer", &screen);
        assert!(
            screen.contains("Choose a channel for each kind of message"),
            "{screen}"
        );
        assert!(
            screen.contains("1. Default (#sessions) (recommended) (current)"),
            "{screen}"
        );
        assert!(
            screen.contains("Choose the channel for decision questions answered by reaction."),
            "{screen}"
        );
        assert!(
            screen
                .contains("usage monitor notices → #usage-monitor\n  everything else → #sessions"),
            "{screen}"
        );
        let discord = saved_discord(&progress);
        assert_eq!(discord.layout, user_setup::DiscordLayout::Split);
        assert_eq!(
            discord.channel_for(UsageMonitor),
            Some("200000000000000002")
        );
        for category in [Loop, Decision, Mediation] {
            assert_eq!(discord.channel_for(category), Some(SESSIONS));
        }
        // Only usage monitor notices store a channel of their own; a default pick stores nothing
        // and a resumed setup does not ask it again.
        assert_eq!(discord.category_channels.len(), 1);
        let catalog = catalog().unwrap();
        let decision = catalog
            .questions
            .iter()
            .find(|q| q.id == "discord-channel-decision")
            .unwrap();
        assert!(answered(&progress, decision));
        // The channel of the removed `hive loop` is no longer asked (OV170-432).
        assert!(catalog
            .questions
            .iter()
            .all(|q| q.id != "discord-channel-loop"));
        assert!(!screen.contains("loop notifications"), "{screen}");
    }

    #[test]
    fn discord_split_can_use_own_channels_or_group_kinds_without_retyping_ids() {
        use user_setup::DiscordCategory::{Decision, Mediation, UsageMonitor};
        // Choices in the category questions: 1 Default, 2 #sessions (already the default),
        // 3 #usage-monitor, 4 #loops, 5 #decisions, 6 #mediation, 7 Enter a channel ID.
        for (name, picks, expected, summary) in [
            (
                "split-all",
                "3\n5\n6\n",
                [
                    "200000000000000002",
                    "400000000000000004",
                    "500000000000000005",
                ],
                "mediation notices → #mediation\n  worker slot dashboard → #decisions\n    1. Yes",
            ),
            (
                "split-2-1",
                "3\n3\n1\n",
                [
                    "200000000000000002",
                    "200000000000000002",
                    SESSIONS,
                ],
                "decision questions answered by reaction → #usage-monitor\n  worker slot dashboard → #usage-monitor\n  everything else → #sessions",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = notification_progress(&store);
            let screen = notifications(
                &store,
                &mut progress,
                root.path(),
                five_channels,
                &format!("no\nyes\n2\n1\n{picks}\n\n\n\n\n\n1\n1\n"),
            );
            save_transcript(name, &screen);
            assert!(screen.contains(summary), "{screen}");
            let discord = saved_discord(&progress);
            for (category, id) in [UsageMonitor, Decision, Mediation].into_iter().zip(expected) {
                assert_eq!(discord.channel_for(category), Some(id), "{name}");
            }
            // No ID was typed: every pick was a number.
            assert!(!screen.contains("Enter the ID"), "{screen}");
        }
    }

    /// OV170-432: a loop channel saved for the removed `hive loop` outlives a setup that no longer
    /// asks for it, and the slot dashboard still follows it.
    #[test]
    fn a_saved_loop_channel_is_kept_without_being_asked() {
        use user_setup::DiscordCategory::{Decision, Loop, Orchestrator};
        const LOOPS: &str = "300000000000000003";
        const LOOP_KEY: &str = "/usage_monitor/discord/category_channels/loop";
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        let record = json!({"origin": "explicit", "input_channel": "answers-file",
            "scope": "user", "question_id": "discord-channel-loop", "question_revision": 1,
            "policy_version": "0.17.0", "changed_in_version": "0.17.0", "decided_at": 1,
            "value_digest": hive_core::sha256_digest(json!(LOOPS).to_string().as_bytes())});
        let discord = &mut progress.answers["usage_monitor"]["discord"];
        discord["category_channels"] = json!({"loop": LOOPS});
        progress.answers["preference_decisions"][LOOP_KEY] = record.clone();
        // Split, #sessions as default, every kind keeps its first choice, confirm.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n2\n1\n\n\n\n\n\n\n\n\n\n1\n1\n",
        );
        assert!(!screen.contains("Discord loop channel"), "{screen}");
        assert_eq!(progress.answers["preference_decisions"][LOOP_KEY], record);
        let discord = saved_discord(&progress);
        assert_eq!(discord.category_channels.len(), 1);
        assert_eq!(discord.channel_for(Loop), Some(LOOPS));
        assert_eq!(discord.channel_for(Orchestrator), Some(LOOPS));
        assert_eq!(discord.channel_for(Decision), Some(SESSIONS));
    }

    #[test]
    fn discord_listing_failure_falls_back_to_ids_without_blocking_setup() {
        use user_setup::DiscordCategory::{Decision, Loop, UsageMonitor};
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // Split, type the default ID, usage-monitor: "Enter a channel ID" then its ID, others
        // keep the default, confirm.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            unreachable_discord,
            "no\nyes\n2\n100000000000000001\n2\n200000000000000002\n\n\n\n\n\n\n\n\n1\n1\n",
        );
        save_transcript("fallback", &screen);
        assert_eq!(
            screen
                .matches("Hive could not reach Discord to list your channels")
                .count(),
            1,
            "{screen}"
        );
        assert!(
            screen.contains("1. Default (channel ID 100000000000000001) (recommended)"),
            "{screen}"
        );
        assert!(screen.contains("2. Enter a channel ID"), "{screen}");
        assert!(
            screen.contains("usage monitor notices → channel ID 200000000000000002"),
            "{screen}"
        );
        let discord = saved_discord(&progress);
        assert_eq!(
            discord.channel_for(UsageMonitor),
            Some("200000000000000002")
        );
        assert_eq!(discord.channel_for(Loop), Some(SESSIONS));
        assert_eq!(discord.channel_for(Decision), Some(SESSIONS));
    }

    #[test]
    fn discord_summary_can_go_back_and_one_channel_clears_every_split_answer() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // Split with #usage-monitor, reopen the layout from the summary, choose one channel,
        // Enter keeps #sessions, confirm.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n2\n1\n3\n\n\n\n2\n1\n\n\n\n\n\n\n1\n1\n",
        );
        save_transcript("summary-back", &screen);
        assert_eq!(
            screen.matches("Discord channel check").count(),
            2,
            "{screen}"
        );
        assert!(
            screen.contains("2. Change: Discord channel layout"),
            "{screen}"
        );
        // Listing happens once even when going back.
        assert_eq!(
            screen
                .matches("Listing the Discord channels the Hive bot can see.")
                .count(),
            1
        );
        let discord = saved_discord(&progress);
        assert_eq!(discord.layout, user_setup::DiscordLayout::Single);
        assert!(discord.category_channels.is_empty());
        assert!(progress.answers["preference_decisions"]
            .get("/usage_monitor/discord/category_channels/usage-monitor")
            .is_none());
        assert!(progress.answers["preference_decisions"]
            .get("/usage_monitor/discord/category_channels/loop")
            .is_none());
    }

    #[test]
    fn discord_wrong_default_channel_can_be_changed_by_going_back() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // Popup no, Discord yes, one channel, #usage-monitor by mistake, `<` at the summary
        // returns to the default channel, #sessions, confirm, privacy and fields.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n1\n2\n<\n1\n\n\n\n\n\n1\n1\n",
        );
        save_transcript("back-default", &screen);
        assert_eq!(
            screen.matches("] Discord default channel").count(),
            2,
            "{screen}"
        );
        // Every screen after the first says how to go back; the first does not offer it.
        let first = screen.split("[2/").next().unwrap();
        assert!(!first.contains("<. Go back"), "{screen}");
        assert!(screen.contains("    <. Go back to the previous question"));
        let discord = saved_discord(&progress);
        assert_eq!(discord.default_channel_id.as_deref(), Some(SESSIONS));
    }

    #[test]
    fn going_back_from_split_to_one_channel_and_forward_again_asks_the_right_questions() {
        use user_setup::DiscordCategory::{Loop, UsageMonitor};
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // Split, #sessions, then `<` twice from the first kind back to the layout, one channel,
        // Enter keeps #sessions, confirm. At privacy `<` reopens the summary; change the
        // layout to split, keep the default, #usage-monitor for alerts, Enter for the rest.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n2\n1\n<\n<\n1\n\n\n<\n2\n2\n\n3\n\n\n\n\n\n\n\n\n1\n1\n",
        );
        save_transcript("back-layout", &screen);
        assert_eq!(
            screen.matches("] Discord channel layout").count(),
            3,
            "{screen}"
        );
        // The total changes with the layout, and the screen says why.
        assert!(
            screen.contains("Your answers changed the number of questions from"),
            "{screen}"
        );
        assert_eq!(
            screen.matches("] Discord channel check").count(),
            3,
            "{screen}"
        );
        let discord = saved_discord(&progress);
        assert_eq!(discord.layout, user_setup::DiscordLayout::Split);
        assert_eq!(
            discord.channel_for(UsageMonitor),
            Some("200000000000000002")
        );
        assert_eq!(discord.channel_for(Loop), Some(SESSIONS));
        assert_eq!(discord.category_channels.len(), 1);
    }

    #[test]
    fn going_back_on_the_id_screen_returns_to_the_channel_list() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        // One channel, "Enter a channel ID", `<` back to the list, #sessions, confirm.
        let screen = notifications(
            &store,
            &mut progress,
            root.path(),
            five_channels,
            "no\nyes\n1\n6\n<\n1\n\n\n\n\n\n1\n1\n",
        );
        assert_eq!(
            screen
                .matches("Choose the default Discord channel.")
                .count(),
            2,
            "{screen}"
        );
        assert_eq!(
            saved_discord(&progress).default_channel_id.as_deref(),
            Some(SESSIONS)
        );
    }

    #[test]
    fn going_back_reaches_the_mode_and_language_questions() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        // English, no other computer, no cloud copy, quick setup, the recommended work style,
        // then `<` four times from the
        // backup folder question back to the language, Korean, no other computer, no cloud copy,
        // quick setup, the default backup folder, a background and two apps.
        let mut terminal = Terminal {
            reader: Cursor::new(b"2\n\n\n\n\n<\n<\n<\n<\n1\n\n\n\n\n1\n1\n1 2\n\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        let screen = String::from_utf8(terminal.writer).unwrap();
        assert!(screen.contains("이전 질문으로 돌아가기 (<)"), "{screen}");
        assert_eq!(progress.answers["interface_language"], json!("ko"));
        assert_eq!(progress.setup_mode.as_deref(), Some("expedited"));
        assert_eq!(
            progress.answers["selected_hosts"],
            json!(["codex", "claude"])
        );
    }

    #[test]
    fn going_back_on_resume_asks_an_answered_question_again() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = notification_progress(&store);
        let mut options = options(root.path());
        options.resume = true;
        options.discord_channels = five_channels;
        // On resume only unanswered questions are asked; `<` still reaches the one before.
        let mut terminal = Terminal {
            reader: Cursor::new(b"no\n<\nyes\nyes\n1\n1\n\n\n\n\n\n1\n1\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options,
            &mut terminal
        )
        .unwrap());
        assert_eq!(
            progress.answers.pointer("/usage_monitor/discord/enabled"),
            Some(&json!(true))
        );
        assert_eq!(
            saved_discord(&progress).default_channel_id.as_deref(),
            Some(SESSIONS)
        );
    }

    #[test]
    fn usage_section_asks_each_selected_tool_once_and_stores_its_floors() {
        let cases: [(&[&str], &str, Value); 2] = [
            (
                &["claude"],
                "30\n10\n",
                json!({"claude":{"five_hour_remaining_percent":30,"weekly_remaining_percent":10}}),
            ),
            (
                &["codex", "claude", "antigravity"],
                "15\n25\n25\n5\n7\n8\n",
                json!({"codex":{"five_hour_remaining_percent":15,"weekly_remaining_percent":25},
                    "claude":{"five_hour_remaining_percent":25,"weekly_remaining_percent":5},
                    "antigravity":{"five_hour_remaining_percent":7,"weekly_remaining_percent":8}}),
            ),
        ];
        for (hosts, host_answers, expected) in cases {
            let root = tempfile::tempdir().unwrap();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = conversation(&store);
            progress.answers = super::super::default_answers(Some(InterfaceLanguage::Ko));
            progress.answers["selected_hosts"] = json!(hosts);
            progress.setup_mode = Some("custom".into());
            progress.selected_section = Some("usage".into());
            // The monitor on, then defaults for notices, threshold and project thresholds.
            let input = format!("yes\n\n\n\n{host_answers}{}", "\n".repeat(20));
            let mut terminal = Terminal {
                reader: Cursor::new(input.into_bytes()),
                writer: Vec::new(),
                language: InterfaceLanguage::Ko,
            };
            assert!(collect(
                &store,
                &mut progress,
                &catalog().unwrap().questions,
                &options(root.path()),
                &mut terminal
            )
            .unwrap());
            let screen = String::from_utf8(terminal.writer).unwrap();
            let heading = |host: &str| {
                format!(
                    "{} · 5시간 잔여량 기준",
                    super::super::host_windows::host_label(host)
                )
            };
            assert_eq!(screen.matches("· 5시간 잔여량 기준").count(), hosts.len());
            for (index, host) in hosts.iter().enumerate() {
                assert_eq!(screen.matches(&heading(host)).count(), 1);
                let position = screen.find(&heading(host)).expect("host heading");
                if let Some(next) = hosts.get(index + 1) {
                    assert!(position < screen.find(&heading(next)).unwrap());
                }
            }
            assert!(screen
                .lines()
                .all(|line| super::super::layout::width(line) <= 80));
            assert_eq!(progress.answers["usage_monitor"]["tools"], expected);
            let config = user_setup::parse_and_validate_config(
                &serde_json::to_vec(&progress.answers).unwrap(),
            )
            .unwrap();
            assert_eq!(config.usage_monitor.tools.len(), hosts.len());
            assert_eq!(
                progress.answers["preference_decisions"]
                    ["/usage_monitor/tools/claude/weekly_remaining_percent"]["origin"],
                "explicit"
            );
        }
    }

    /// OV170-359: a run killed at any question leaves only what `persist` wrote. An answers file
    /// applied afterwards must never read that draft as a complete, broken answer.
    #[test]
    fn a_run_killed_at_any_question_never_makes_the_next_answers_file_a_schema_error() {
        let mut stopped_at = BTreeSet::new();
        for answers in 0.. {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = conversation(&store);
            progress.answers = super::super::default_answers(Some(InterfaceLanguage::Ko));
            progress.answers["selected_hosts"] = json!(["codex", "claude", "antigravity"]);
            progress.setup_mode = Some("custom".into());
            progress.selected_section = Some("usage".into());
            let mut terminal = Terminal {
                reader: Cursor::new(format!("yes\n{}", "\n".repeat(answers)).into_bytes()),
                writer: Vec::new(),
                language: InterfaceLanguage::Ko,
            };
            let done = collect(
                &store,
                &mut progress,
                &catalog().unwrap().questions,
                &options(root.path()),
                &mut terminal,
            )
            .unwrap();
            if done {
                break;
            }
            let draft = store.load().unwrap().progress.unwrap();
            stopped_at.insert(draft.step.clone());
            let mut wanted = super::super::default_answers(Some(InterfaceLanguage::Ko));
            wanted["selected_hosts"] = json!(["codex", "claude", "antigravity"]);
            wanted["usage_monitor"]["tools"] = json!({"antigravity":
                {"five_hour_remaining_percent":41,"weekly_remaining_percent":42}});
            let refused = refused_apply(root.path(), &wanted);
            assert!(
                matches!(&refused, SetupError::Conflict(reason)
                    if reason.contains("resume the saved operation first")),
                "{}: {}",
                draft.step,
                refused.message()
            );
            // The answers given so far stay for `--resume`.
            assert_eq!(store.load().unwrap().progress.unwrap(), draft);
        }
        for id in [
            "usage-host-five-hour-threshold-antigravity",
            "usage-host-weekly-threshold-antigravity",
            "usage-host-five-hour-threshold-codex",
        ] {
            assert!(stopped_at.contains(id), "{id}: {stopped_at:?}");
        }
    }

    /// Drafts Hive 0.17.0-test.33 and earlier left on disk have an empty tool entry.
    #[test]
    fn partial_draft_shapes_already_on_disk_get_the_resume_guidance() {
        for tools in [
            json!({"antigravity":{}}),
            json!({"antigravity":{"five_hour_remaining_percent":20}}),
            json!({"codex":{"five_hour_remaining_percent":20,"weekly_remaining_percent":20},
                "antigravity":{}}),
        ] {
            let root = crate::test_tempdir();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = conversation(&store);
            progress.answers = super::super::default_answers(Some(InterfaceLanguage::Ko));
            progress.answers["usage_monitor"]["tools"] = tools.clone();
            persist(&store, &mut progress).unwrap();
            let mut wanted = super::super::default_answers(Some(InterfaceLanguage::Ko));
            wanted["usage_monitor"]["threshold_remaining_percent"] = json!(33);
            let refused = refused_apply(root.path(), &wanted);
            assert!(
                matches!(refused, SetupError::Conflict(_)),
                "{tools}: {}",
                refused.message()
            );
        }
    }

    /// A run killed at the very first question holds no answer: it is kept aside, not in the way.
    #[test]
    fn a_draft_without_any_answer_never_blocks_an_answers_file() {
        let root = crate::test_tempdir();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.answers = fresh_answers();
        persist(&store, &mut progress).unwrap();
        let (snapshot, retired) = super::super::file_apply::retire_incompatible(&store).unwrap();
        assert!(snapshot.progress.is_none());
        assert!(retired.unwrap()["archived_draft"].is_string());
    }

    fn refused_apply(root: &Path, answers: &Value) -> SetupError {
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(answers).unwrap()).unwrap();
        let arguments = user_setup::Arguments {
            answers: root.join("answers.json"),
            mode: user_setup::SetupMode::Apply,
            user_root: root.to_owned(),
            root_cap: crate::user_install::open_user_root_for_setup(root).unwrap(),
        };
        super::super::file_apply::apply(
            &arguments,
            &config,
            None,
            None,
            None,
            &super::super::file_input::FileOptions::default(),
        )
        .err()
        .expect("the unfinished draft is in the way")
    }

    #[test]
    fn profile_details_can_be_added_cleared_and_resumed_with_a_null_choice_record() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.answers = super::super::default_answers(Some(InterfaceLanguage::En));
        progress.setup_mode = Some("custom".into());
        progress.selected_section = Some("profile".into());
        let mut terminal = Terminal {
            reader: Cursor::new(b"1\nLocal tools\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        assert_eq!(progress.answers["profile"]["description"], "Local tools");
        let mut clear = Terminal {
            reader: Cursor::new(b"\n:clear\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut clear
        )
        .unwrap());
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
                .unwrap();
        assert!(config.profile.description.is_none());
        let decision = &config.preference_decisions["/profile/description"];
        assert_eq!(decision.origin, DecisionOrigin::Explicit);
        assert!(decision.matches_declaration(&Value::Null).unwrap());
        let mut preview = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        display_preview(&progress.answers, &mut preview).unwrap();
        assert!(String::from_utf8(preview.writer)
            .unwrap()
            .lines()
            .any(
                |line| line.trim_start().starts_with("More background") && line.ends_with(": None")
            ));
        let mut resume_options = options(root.path());
        resume_options.resume = true;
        let mut resumed = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &resume_options,
            &mut resumed
        )
        .unwrap());
        assert_eq!(resumed.writer, Vec::<u8>::new());
        assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
    }

    #[test]
    fn quick_setup_requires_details_when_no_background_is_selected_and_preserves_eof() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.answers = super::super::default_answers(Some(InterfaceLanguage::En));
        progress.setup_mode = Some("expedited".into());
        let mut first = Terminal {
            reader: Cursor::new(b"\n1\n[]\n:clear\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(!collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut first
        )
        .unwrap());
        assert!(!progress
            .answered_questions
            .contains_key("user-context-description"));
        assert!(String::from_utf8(first.writer)
            .unwrap()
            .contains("no background is selected"));
        let mut resume_options = options(root.path());
        resume_options.resume = true;
        let mut resumed = Terminal {
            reader: Cursor::new(b"Local work\n1\n\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &resume_options,
            &mut resumed
        )
        .unwrap());
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
                .unwrap();
        assert_eq!(config.profile.contexts, Vec::<String>::new());
        assert_eq!(config.profile.description.as_deref(), Some("Local work"));
        assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
    }

    #[test]
    fn legacy_show_reports_independent_zero_guard_without_saving_migration_or_reading_input() {
        let root = tempfile::tempdir().unwrap();
        let mut stored = fresh_answers();
        stored["schema_version"] = json!(1);
        stored["interface_language"] = json!("ko");
        stored["usage_monitor"] = json!({"enabled":false,"threshold_remaining_percent":5});
        let bytes = serde_json::to_vec(&stored).unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let mut options = options(root.path());
        options.show = true;
        options.interaction.json = true;
        let mut terminal = Terminal {
            reader: Cursor::new(b"no\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let shown = execute(&options, InteractionMode::NonInteractive, &mut terminal).unwrap();
        assert_eq!(shown.code, "hive.setup-shown");
        let data = shown.data.unwrap();
        assert_eq!(data["stored"]["schema_version"], 1);
        assert_eq!(
            data["effective_usage"]["preflight"]["threshold_enabled"],
            false
        );
        assert_eq!(
            data["effective_usage"]["preflight"]["zero_quota_enabled"],
            true
        );
        assert_eq!(data["migration_preview"]["candidate"]["schema_version"], 3);
        assert_eq!(
            data["actual_monitor_state"]["controller_state"],
            "not-configured"
        );
        assert_eq!(data["actual_monitor_state"]["sensor_queries"], 0);
        assert_eq!(data["usage_windows"][0]["mode"], "legacy");
        assert_eq!(data["usage_windows"][0]["threshold_remaining_percent"], 5);
        assert_eq!(
            data["actual_monitor_state"]["usage_windows"],
            data["usage_windows"][0]
        );
        assert_eq!(terminal.reader.position(), 0);
        assert_eq!(terminal.writer, Vec::<u8>::new());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert!(!root.path().join(".hive/runtime").exists());
        assert!(!root.path().join(".hive/config/setup-progress").exists());
    }

    #[test]
    fn show_and_monitor_status_report_the_same_per_host_windows() {
        let root = tempfile::tempdir().unwrap();
        let mut stored = fresh_answers();
        stored["interface_language"] = json!("en");
        stored["selected_hosts"] = json!(["codex", "claude"]);
        stored["usage_monitor"]["host_windows"] = json!({
            "codex":{"five_hour_limit":false,"windows":"weekly","weekly_threshold_remaining_percent":12}});
        let bytes = serde_json::to_vec(&stored).unwrap();
        user_setup::parse_and_validate_config(&bytes).unwrap();
        let path = root.path().join(user_setup::USER_SETUP_RELATIVE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let mut options = options(root.path());
        options.show = true;
        options.interaction.json = true;
        let mut terminal = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let data = execute(&options, InteractionMode::NonInteractive, &mut terminal)
            .unwrap()
            .data
            .unwrap();
        let codex = &data["usage_windows"][0];
        assert_eq!(codex["host"], "codex");
        assert_eq!(codex["mode"], "per-window");
        assert_eq!(
            codex["windows"],
            json!([{"window":"weekly","threshold_remaining_percent":12}])
        );
        assert_eq!(data["usage_windows"][1]["mode"], "legacy");
        assert_eq!(data["actual_monitor_state"]["usage_windows"], *codex);
        let mut text = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        display_preview(&stored, &mut text).unwrap();
        let screen = String::from_utf8(text.writer).unwrap();
        assert!(!screen.contains("Codex · Weekly threshold"));
        stored["usage_monitor"]["monitor_enabled"] = json!(true);
        stored["usage_monitor"]["tools"] = json!({
            "codex":{"five_hour_remaining_percent":15,"weekly_remaining_percent":12}});
        let mut text = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        display_preview(&stored, &mut text).unwrap();
        let screen = String::from_utf8(text.writer).unwrap();
        assert!(screen.contains("Codex · Weekly threshold"), "{screen}");
        assert!(screen.contains("Codex · 5-hour threshold"));
    }

    #[test]
    fn monitor_status_text_uses_the_selected_language_without_claiming_readiness() {
        for (language, off, stopped, unknown) in [
            (InterfaceLanguage::Ko, "꺼짐", "종료 확인", "확인 못함"),
            (InterfaceLanguage::En, "off", "stop confirmed", "unverified"),
        ] {
            let mut terminal = Terminal {
                reader: Cursor::new(b"unused\n"),
                writer: Vec::new(),
                language,
            };
            display_monitor(
                &json!({"saved_enabled":false,"controller_state":"stopped"}),
                &mut terminal,
            )
            .unwrap();
            let output = String::from_utf8(terminal.writer).unwrap();
            assert!(output.contains(off) && output.contains(stopped));
            terminal.writer = Vec::new();
            display_monitor(&json!({"saved_enabled":true,"controller_state":"running","monitoring_verified":false}), &mut terminal).unwrap();
            assert!(String::from_utf8(terminal.writer)
                .unwrap()
                .contains(unknown));
            assert_eq!(terminal.reader.position(), 0);
        }
    }

    #[test]
    fn quick_answers_are_valid_v2_without_any_model_or_settings_write() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        let mut terminal = Terminal {
            reader: Cursor::new("2\n\n\n\n\n1\n1\n1\n\n".as_bytes()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
                .unwrap();
        assert_eq!(config.schema_version, 3);
        assert_eq!(config.interface_language, InterfaceLanguage::En);
        assert!(!config.usage_monitor.policy.unwrap().monitor_enabled);
        assert_eq!(
            config.preference_decisions["/selected_hosts"].origin,
            DecisionOrigin::Explicit
        );
        assert_eq!(
            config.preference_decisions["/usage_monitor/monitor_enabled"].origin,
            DecisionOrigin::Default
        );
        assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
        assert!(!root.path().join(".hive/install").exists());
    }

    /// SB-34: the first setup asks once, right after the language, and only a yes leads to the
    /// service question.
    #[test]
    fn the_first_setup_asks_once_about_another_computer() {
        use crate::knowledge::{join_answer, JoinAnswer};
        let run = |root: &Path, input: &str| {
            let store = ProgressStore::open(root, None).unwrap();
            let mut progress = conversation(&store);
            let mut terminal = Terminal {
                reader: Cursor::new(input.as_bytes().to_vec()),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            let questions = catalog().unwrap().questions;
            collect(
                &store,
                &mut progress,
                &questions,
                &options(root),
                &mut terminal,
            )
            .unwrap();
            // The answer is no setting: the file it leads to stays valid.
            assert!(progress.answers.get("operation").is_none());
            String::from_utf8(terminal.writer).unwrap()
        };
        let asked = "Do you use Hive on another computer?";
        for (input, answer) in [
            ("2\n\n\n", JoinAnswer::First),
            ("2\n3\n", JoinAnswer::Separate),
            ("2\n2\n1\n", JoinAnswer::Neon),
            ("2\n2\n4\n", JoinAnswer::Unsure),
            // Back from the service question to a different first answer.
            ("2\n2\n<\n3\n", JoinAnswer::Separate),
        ] {
            let root = tempfile::tempdir().unwrap();
            let screen = run(root.path(), input);
            assert_eq!(join_answer(root.path()), Some(answer), "{screen}");
            assert_eq!(
                screen.contains("Which service keeps that knowledge?"),
                input.contains("2\n2\n"),
                "{screen}"
            );
            let (before, after) = screen.split_once(asked).unwrap();
            assert!(before.contains("Choose a language.") && after.contains("Setup mode"));
            assert!(before.contains("[2/"), "{screen}");
            let again = run(root.path(), "2\n");
            assert!(!again.contains(asked), "{again}");
        }
    }

    /// SB-42 for a new installation: the user of a single computer is asked about a cloud copy
    /// right away, without the answer that needs another computer, and never again.
    #[test]
    fn the_first_setup_asks_the_only_computer_about_a_cloud_copy() {
        let run = |root: &Path, input: &str| {
            let store = ProgressStore::open(root, None).unwrap();
            let mut progress = conversation(&store);
            let mut terminal = Terminal {
                reader: Cursor::new(input.as_bytes().to_vec()),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            let questions = catalog().unwrap().questions;
            let options = options(root);
            collect(&store, &mut progress, &questions, &options, &mut terminal).unwrap();
            String::from_utf8(terminal.writer).unwrap()
        };
        let saved = |root: &Path| {
            let cap = crate::user_install::open_user_root_for_setup(root).unwrap();
            let (_, answers) = user_setup::load_feature_answers(&cap).unwrap();
            answers
                .cloud_copy
                .and_then(|record| serde_json::to_value(record.answer).ok())
        };
        let asked = "Keep a copy of your Hive knowledge in a cloud too?";
        for (input, answer) in [
            ("2\n\n\n", "local"),
            ("2\n1\n2\n", "new"),
            ("2\n1\n3\n", "later"),
            // Back to the question before, and on again.
            ("2\n1\n<\n1\n2\n", "new"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let screen = run(root.path(), input);
            assert_eq!(saved(root.path()), Some(json!(answer)), "{screen}");
            assert!(!screen.contains("Another computer of mine"), "{screen}");
            assert!(!run(root.path(), "2\n").contains(asked));
        }
        for input in ["2\n3\n", "2\n2\n1\n"] {
            let root = tempfile::tempdir().unwrap();
            assert!(!run(root.path(), input).contains(asked));
            assert_eq!(saved(root.path()), None);
        }
    }

    #[test]
    fn a_computer_that_is_set_up_is_not_asked_about_others() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.fresh = false;
        let mut terminal = Terminal {
            reader: Cursor::new(b"1\n2\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal,
        )
        .unwrap();
        let screen = String::from_utf8(terminal.writer).unwrap();
        assert!(!screen.contains("another computer"), "{screen}");
    }

    #[test]
    fn one_interactive_setup_selects_several_apps() {
        for hosts in ["1,2", "1 2"] {
            let root = tempfile::tempdir().unwrap();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = conversation(&store);
            let mut terminal = Terminal {
                reader: Cursor::new(format!("2\n\n\n\n\n1\n1\n{hosts}\n\n").into_bytes()),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            assert!(collect(
                &store,
                &mut progress,
                &catalog().unwrap().questions,
                &options(root.path()),
                &mut terminal
            )
            .unwrap());
            assert!(String::from_utf8(terminal.writer)
                .unwrap()
                .contains("Choose one or more: enter numbers or names"));
            let bytes = serde_json::to_vec(&progress.answers).unwrap();
            let config = user_setup::parse_and_validate_config(&bytes).unwrap();
            assert_eq!(
                config.selected_hosts,
                [
                    user_setup::SelectedHost::Codex,
                    user_setup::SelectedHost::Claude
                ]
            );
            assert_eq!(
                config.preference_decisions["/selected_hosts"].origin,
                DecisionOrigin::Explicit
            );
            assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
        }
    }

    #[test]
    fn interruption_preserves_language_and_resume_does_not_repeat_answered_questions() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        let mut terminal = Terminal {
            reader: Cursor::new("1\n\n\n\n\n1\n1\n".as_bytes()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(!collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        assert_eq!(store.load().unwrap().progress.unwrap().step, "user-hosts");
        let mut options = options(root.path());
        options.resume = true;
        let mut resumed = Terminal {
            reader: Cursor::new("1\n\n".as_bytes()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options,
            &mut resumed
        )
        .unwrap());
        let shown = String::from_utf8(resumed.writer).unwrap();
        assert!(shown.contains("Hive를 사용할 앱"));
        assert!(!shown.contains("사용할 언어"));
        assert!(!shown.contains("배경이나 관심사"));
    }

    /// Start a fresh setup in English, say that there is no other computer and no cloud copy,
    /// and stop at the setup-mode question.
    fn leave_setup_unfinished(root: &Path) -> String {
        let mut first = Terminal {
            reader: Cursor::new(b"2\n\n\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let result = execute(&options(root), InteractionMode::Terminal, &mut first).unwrap();
        assert_eq!(result.code, "hive.setup-input-pending");
        let store = ProgressStore::open(root, None).unwrap();
        store.load().unwrap().progress.unwrap().operation_id
    }

    fn run_again(root: &Path, input: &str) -> (crate::ActionResult, String) {
        let mut again = Terminal {
            reader: Cursor::new(input.as_bytes().to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::Ko,
        };
        let result = execute(&options(root), InteractionMode::Terminal, &mut again).unwrap();
        (result, String::from_utf8(again.writer).unwrap())
    }

    #[test]
    fn an_unfinished_setup_asks_before_continuing() {
        let root = tempfile::tempdir().unwrap();
        let operation_id = leave_setup_unfinished(root.path());
        // Continue: the answered language is not asked again; the setup-mode question is next.
        let (result, screen) = run_again(root.path(), "1\n");
        assert_eq!(result.code, "hive.setup-input-pending");
        assert!(
            screen.contains("You left a setup unfinished last time."),
            "{screen}"
        );
        assert!(
            screen.contains("1. Continue where I left off (recommended) (default)"),
            "{screen}"
        );
        assert!(screen.contains("2. Start over"), "{screen}");
        let after = screen.split("Start over").nth(1).unwrap();
        assert!(after.contains("[1/5] Setup mode"), "{screen}");
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert_eq!(
            store.load().unwrap().progress.unwrap().operation_id,
            operation_id
        );
        // Stopping at the choice keeps the draft as it was.
        let (result, _) = run_again(root.path(), "");
        assert_eq!(result.code, "hive.setup-input-pending");
        assert_eq!(
            store.load().unwrap().progress.unwrap().operation_id,
            operation_id
        );
    }

    #[test]
    fn starting_over_keeps_a_copy_and_asks_from_the_first_question() {
        let root = tempfile::tempdir().unwrap();
        let operation_id = leave_setup_unfinished(root.path());
        let (result, screen) = run_again(root.path(), "2\n");
        assert_eq!(result.code, "hive.setup-input-pending");
        assert!(screen.contains("Setup starts over"), "{screen}");
        // The first question is asked again without a way back.
        let after = screen.split("Setup starts over").nth(1).unwrap();
        assert!(after.contains("[1/"), "{screen}");
        assert!(
            !after.contains("Go back to the previous question"),
            "{screen}"
        );
        assert!(root
            .path()
            .join(format!(
                ".hive/config/setup-progress/abandoned/{operation_id}.yml"
            ))
            .exists());
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert_ne!(
            store.load().unwrap().progress.unwrap().operation_id,
            operation_id
        );
    }

    #[test]
    fn agents_and_explicit_resume_never_see_the_continue_question() {
        let root = tempfile::tempdir().unwrap();
        let operation_id = leave_setup_unfinished(root.path());
        let mut terminal = Terminal {
            reader: Cursor::new(Vec::new()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let result = execute(
            &options(root.path()),
            InteractionMode::NonInteractive,
            &mut terminal,
        )
        .unwrap();
        assert_eq!(result.code, "hive.setup-needs-input");
        let mut resume = options(root.path());
        resume.resume = true;
        let result = execute(&resume, InteractionMode::Terminal, &mut terminal).unwrap();
        assert_eq!(result.code, "hive.setup-input-pending");
        let screen = String::from_utf8(terminal.writer).unwrap();
        assert!(!screen.contains("unfinished last time"), "{screen}");
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert_eq!(
            store.load().unwrap().progress.unwrap().operation_id,
            operation_id
        );
    }

    #[test]
    fn machine_mode_and_missing_terminal_never_read_stdin_or_create_progress() {
        let root = tempfile::tempdir().unwrap();
        for mode in [InteractionMode::NonInteractive, InteractionMode::NeedsInput] {
            let mut terminal = Terminal {
                reader: Cursor::new(b"yes\n"),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            let result = execute(&options(root.path()), mode, &mut terminal).unwrap();
            assert_eq!(result.code, "hive.setup-needs-input");
            hive_core::validate_json_schema(
                include_str!("../../../../../schemas/action-result.schema.json"),
                &serde_json::to_value(&result).unwrap(),
                "setup result",
            )
            .unwrap();
            assert_eq!(terminal.reader.position(), 0);
            assert_eq!(terminal.writer, Vec::<u8>::new());
            assert!(!root.path().join(".hive").exists());
        }
    }

    #[test]
    fn frozen_update_keeps_selected_apps_after_language_without_repeating_host_question() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        super::super::host_scope::bind(&mut progress.record, &["antigravity".into()], true, true)
            .unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new(b"1\n\n\n\n\n\n\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        let shown = String::from_utf8(terminal.writer).unwrap();
        assert!(shown.contains("앞서 선택한 앱에 갱신을 적용합니다: antigravity"));
        assert!(!shown.contains("Hive를 사용할 앱"));
        assert_eq!(progress.answers["selected_hosts"], json!(["antigravity"]));
        assert!(!progress.answered_questions.contains_key("user-hosts"));
    }

    #[test]
    fn resume_after_catalog_change_reasks_only_the_changed_answer() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        let questions = catalog().unwrap().questions;
        let mut initial = Terminal {
            reader: Cursor::new(b"1\n\n\n\n1\n1\n1\n\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &questions,
            &options(root.path()),
            &mut initial
        )
        .unwrap());
        let original_hosts = progress.answers["selected_hosts"].clone();
        progress.catalog_digest = hive_core::sha256_digest(b"older catalog");
        progress
            .answered_questions
            .insert("user-contexts".into(), 2);
        progress
            .question_bindings
            .get_mut("user-contexts")
            .unwrap()
            .revision = 2;
        std::fs::write(
            root.path().join(&store.relative),
            serde_yaml::to_string(&progress.record).unwrap(),
        )
        .unwrap();
        let refreshed = store
            .refresh_draft_questions(&store.load().unwrap())
            .unwrap()
            .unwrap();
        progress.record = refreshed.progress.clone().unwrap();
        progress.snapshot = refreshed;
        let mut options = options(root.path());
        options.resume = true;
        let mut resumed = Terminal {
            reader: Cursor::new(b"3\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::Ko,
        };
        assert!(collect(&store, &mut progress, &questions, &options, &mut resumed).unwrap());
        let shown = String::from_utf8(resumed.writer).unwrap();
        assert_eq!(shown.matches("관련된 배경이나 관심사").count(), 1);
        assert!(!shown.contains("사용할 언어"));
        assert!(!shown.contains("Hive를 사용할 앱"));
        assert_eq!(progress.answers["selected_hosts"], original_hosts);
        assert_eq!(
            progress.answers["profile"]["contexts"],
            json!(["non-developer"])
        );
        assert_eq!(progress.answered_questions["user-contexts"], 1);
    }

    #[test]
    fn wording_and_default_changes_do_not_replace_a_valid_answer_but_invalid_choices_need_review() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        let mut question = catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|q| q.id == "user-hosts")
            .unwrap();
        progress
            .answered_questions
            .insert(question.id.clone(), question.revision);
        progress.answers["selected_hosts"] = json!(["codex"]);
        assert!(answered(&progress, &question));
        question.prompt.ko = "다듬은 질문".into();
        question.default = Some(json!(["claude"]));
        assert!(answered(&progress, &question));
        question.options.retain(|choice| choice.value != "codex");
        assert!(!answered(&progress, &question));
        let mut options = options(root.path());
        options.resume = true;
        progress.selected_section = Some("persona".into());
        assert!(selected_question(&progress, &question, &options, true));
    }

    #[test]
    fn configured_users_select_a_group_and_language_changes_do_not_change_wiki_or_hosts() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.fresh = false;
        progress.answers["interface_language"] = json!("ko");
        progress.answers["wiki"]["language"] = json!("ko");
        let mut terminal = Terminal {
            reader: Cursor::new(b"language\n2\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::Ko,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        let shown = String::from_utf8(terminal.writer).unwrap();
        assert!(shown.contains("변경할 설정을 골라 주세요"));
        assert!(!shown.contains("설정 방식을 골라 주세요"));
        assert!(!shown.contains("Hive를 사용할 앱을 골라 주세요"));
        assert_eq!(progress.answers["interface_language"], "en");
        assert_eq!(progress.answers["wiki"]["language"], "ko");
        assert_eq!(progress.answers["selected_hosts"], json!(["codex"]));
        assert_eq!(terminal.language, InterfaceLanguage::En);
    }

    #[test]
    fn cancelled_group_selection_preserves_values_and_can_resume_a_single_group() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        progress.fresh = false;
        progress.answers["interface_language"] = json!("ko");
        let original = progress.answers.clone();
        let mut cancelled = Terminal {
            reader: Cursor::new(b":cancel\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::Ko,
        };
        assert!(!collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut cancelled
        )
        .unwrap());
        assert_eq!(progress.answers, original);
        assert!(!progress.answered_questions.contains_key("user-section"));
        let mut resumed = Terminal {
            reader: Cursor::new(b"persona\nfriendly\n\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::Ko,
        };
        let mut options = options(root.path());
        options.resume = true;
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options,
            &mut resumed
        )
        .unwrap());
        assert_eq!(progress.answers["persona"]["id"], "friendly");
        assert_eq!(progress.selected_section.as_deref(), Some("persona"));
        assert_eq!(
            progress.answers["selected_hosts"],
            original["selected_hosts"]
        );
        assert!(!root.path().join(user_setup::USER_SETUP_RELATIVE).exists());
        let catalog = catalog().unwrap();
        let menu = catalog
            .questions
            .iter()
            .find(|q| q.id == "user-section")
            .unwrap();
        for option in &menu.options {
            assert!(
                option.value == "all"
                    || !catalog
                        .section(PreferenceScope::User, &option.value)
                        .is_empty()
            );
        }
    }

    #[test]
    fn invalid_interaction_options_are_rejected_before_opening_settings() {
        let args = |tail: &[&str]| {
            [
                vec!["--scope".to_owned(), "user".to_owned()],
                tail.iter().map(|s| (*s).to_owned()).collect(),
            ]
            .concat()
        };
        assert!(parse(&args(&["--interactive", "--output", "json"])).is_err());
        assert!(parse(&args(&["--interactive", "--non-interactive"])).is_err());
        assert!(parse(&args(&["--show", "--resume"])).is_err());
    }

    #[test]
    fn invalid_structured_choice_repeats_only_that_question_without_saving_it() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store);
        let catalog = catalog().unwrap();
        let question = catalog
            .questions
            .iter()
            .find(|q| q.id == "user-skills")
            .unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new(b"{\"mode\":\"invalid\"}\n{\"mode\":\"all\"}\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert_eq!(
            ask_flow(&store, &mut progress, question, None, false, &mut terminal).unwrap(),
            Flow::Next
        );
        assert_eq!(progress.answers["skills"], json!({"mode":"all"}));
        assert_eq!(progress.answered_questions.len(), 1);
        assert!(String::from_utf8(terminal.writer)
            .unwrap()
            .contains("Enter this answer again"));
    }

    /// A draft interrupted at the monitor confirmation, made before the settings file changed.
    fn stale_monitor_draft(root: &Path) -> (std::path::PathBuf, String) {
        let store = ProgressStore::open(root, None).unwrap();
        let answers = super::super::default_answers(Some(InterfaceLanguage::En));
        let mut progress = store
            .new_progress("user-monitor-activation".into(), answers.clone())
            .unwrap();
        progress.setup_mode = Some("custom".into());
        progress.selected_section = Some("usage".into());
        progress
            .answered_questions
            .insert("user-monitor-activation".into(), 1);
        progress.phase = ProgressPhase::Previewed;
        store.save(&store.load().unwrap(), &progress).unwrap();
        // A later product step rewrote the saved settings while the draft waited.
        let settings = root.join(user_setup::USER_SETUP_RELATIVE);
        std::fs::write(&settings, serde_yaml::to_string(&answers).unwrap()).unwrap();
        (settings, progress.operation_id)
    }

    #[test]
    fn terminal_resume_retires_a_stale_monitor_draft_and_restarts_without_changing_settings() {
        let root = tempfile::tempdir().unwrap();
        let (settings, operation_id) = stale_monitor_draft(root.path());
        let saved = std::fs::read(&settings).unwrap();
        let mut options = options(root.path());
        options.resume = true;
        let mut terminal = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let result = execute(&options, InteractionMode::Terminal, &mut terminal).unwrap();
        let shown = String::from_utf8(terminal.writer).unwrap();
        // Before the fix this returned hive.setup-resume-required without asking anything.
        assert_eq!(result.code, "hive.setup-input-pending");
        assert!(shown.contains("can no longer continue"), "{shown}");
        assert!(shown.contains("New monitoring is not registered"));
        assert_eq!(std::fs::read(&settings).unwrap(), saved);
        let archive = root.path().join(format!(
            ".hive/config/setup-progress/abandoned/{operation_id}.yml"
        ));
        let archived: SetupProgress =
            serde_yaml::from_slice(&std::fs::read(archive).unwrap()).unwrap();
        assert_eq!(archived.step, "user-monitor-activation");
        assert_eq!(archived.phase, ProgressPhase::Previewed);
        let store = ProgressStore::open(root.path(), None).unwrap();
        let fresh = store.load().unwrap().progress.unwrap();
        assert_ne!(fresh.operation_id, operation_id);
        assert!(store.resume_ready(&fresh));
        assert!(fresh.monitor_start.is_none());
    }

    #[test]
    fn agents_see_an_incompatible_draft_and_can_discard_only_unconfirmed_drafts() {
        let root = tempfile::tempdir().unwrap();
        let (settings, operation_id) = stale_monitor_draft(root.path());
        let saved = std::fs::read(&settings).unwrap();
        let mut terminal = Terminal {
            reader: Cursor::new(b""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        let mut resume = options(root.path());
        resume.resume = true;
        let result = execute(&resume, InteractionMode::NonInteractive, &mut terminal).unwrap();
        assert_eq!(result.code, "hive.setup-needs-input");
        let data = result.data.as_ref().unwrap();
        assert_eq!(data["pending_state"], "incompatible");
        assert!(data["agent_next_actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action.as_str().unwrap().contains("--discard-pending")));
        let mut show = options(root.path());
        show.show = true;
        show.interaction.json = true;
        let shown = execute(&show, InteractionMode::NonInteractive, &mut terminal).unwrap();
        assert_eq!(
            shown.data.as_ref().unwrap()["pending_state"],
            "incompatible"
        );

        let mut discard = options(root.path());
        discard.discard_pending = true;
        let result = execute(&discard, InteractionMode::NonInteractive, &mut terminal).unwrap();
        assert_eq!(result.code, "hive.setup-pending-discarded");
        assert_eq!(result.data.as_ref().unwrap()["operation_id"], operation_id);
        assert_eq!(std::fs::read(&settings).unwrap(), saved);
        assert_eq!(terminal.reader.position(), 0);
        let store = ProgressStore::open(root.path(), None).unwrap();
        assert!(store.load().unwrap().progress.is_none());
        let again = execute(&discard, InteractionMode::NonInteractive, &mut terminal).unwrap();
        assert_eq!(again.code, "hive.setup-nothing-pending");

        // A confirmed operation keeps its recovery evidence and must be resumed instead.
        let mut confirmed = store
            .new_progress("file-apply".into(), super::super::default_answers(None))
            .unwrap();
        confirmed.phase = ProgressPhase::Applying;
        let bytes = serde_yaml::to_string(&confirmed).unwrap();
        std::fs::write(root.path().join(&store.relative), &bytes).unwrap();
        assert!(execute(&discard, InteractionMode::NonInteractive, &mut terminal).is_err());
        assert_eq!(
            std::fs::read_to_string(root.path().join(&store.relative)).unwrap(),
            bytes
        );
    }

    #[test]
    fn discard_pending_is_a_separate_command() {
        for extra in ["--resume", "--show", "--dry-run", "--review"] {
            let arguments: Vec<String> = ["--scope", "user", "--discard-pending", extra]
                .into_iter()
                .map(str::to_owned)
                .collect();
            assert!(parse(&arguments).is_err(), "{extra}");
        }
    }
}

#[cfg(test)]
mod backup_answer_tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn a_backup_answer_starts_its_group_in_an_older_setup() {
        // An existing setup file has no `backup` group; answering the new question adds it.
        let mut answers = json!({"persona": {"id": "balanced"}});
        set_value(&mut answers, "/backup/mode", json!("custom")).unwrap();
        set_value(&mut answers, "/backup/location", json!("F:\\hive-backups")).unwrap();
        assert_eq!(
            answers["backup"],
            json!({"mode": "custom", "location": "F:\\hive-backups"})
        );
        // Deeper missing groups are still refused.
        assert!(set_value(&mut answers, "/a/b/c", json!(1)).is_err());
        let questions = catalog().unwrap().questions;
        let location = questions
            .iter()
            .find(|question| question.id == "user-backup-location")
            .unwrap();
        assert!(location.applicable(&answers));
        assert!(!location.applicable(&json!({"backup": {"mode": "default"}})));
        assert!(!location.applicable(&json!({})));
    }

    fn options(root: &Path) -> Options {
        Options {
            root: root.to_owned(),
            interaction: InteractionRequest::default(),
            resume: false,
            review: false,
            review_answers: None,
            show: false,
            dry_run: false,
            section: None,
            legacy_budget: None,
            update_hosts: Vec::new(),
            discard_pending: false,
            discord_channels: super::super::discord_channels::no_channels,
            discord_register: super::super::discord_decision_user::NO_TOKEN,
        }
    }

    fn conversation(store: &ProgressStore, answers: Value, fresh: bool) -> Conversation {
        Conversation {
            record: store
                .new_progress("user-language".to_owned(), answers)
                .unwrap(),
            snapshot: store.load().unwrap(),
            fresh,
        }
    }

    fn backup_mode() -> Question {
        catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|question| question.id == "user-backup-mode")
            .unwrap()
    }

    const PROMPT: &str = "Where should Hive keep the backups";

    /// A run that never asked the backup folder (a first setup limited to another group, or a
    /// setup made before 0.17.0) applies its answers without a `backup` group.
    #[test]
    fn a_setup_without_a_backup_group_keeps_none_before_applying() {
        let mut answers = fresh_answers();
        answers["interface_language"] = json!("en");
        drop_unused_backup_location(&mut answers);
        assert!(answers.get("backup").is_none(), "{answers}");
        user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap()).unwrap();
        answers["backup"] = json!({"mode": "default", "location": "F:\\old"});
        drop_unused_backup_location(&mut answers);
        assert_eq!(answers["backup"], json!({"mode": "default"}));
        answers["backup"] = json!({"mode": "custom", "location": "F:\\hive-backups"});
        drop_unused_backup_location(&mut answers);
        assert_eq!(answers["backup"]["location"], "F:\\hive-backups");
    }

    /// OV170-189 (a)(b): a first install asks the backup folder once in quick setup, which
    /// skipped it before, and the default answer is saved instead of dropped.
    #[test]
    fn first_install_quick_setup_asks_once_and_saves_the_default_answer() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store, fresh_answers(), true);
        // English, no other computer, no cloud copy, quick setup, default backup folder, a
        // background.
        let mut terminal = Terminal {
            reader: Cursor::new(b"2\n\n\n\n1\n1\n1\n\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        assert_eq!(progress.setup_mode.as_deref(), Some("expedited"));
        let screen = String::from_utf8(terminal.writer).unwrap();
        assert_eq!(screen.matches(PROMPT).count(), 1, "{screen}");
        assert_eq!(progress.answers["backup"], json!({"mode": "default"}));
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&progress.answers).unwrap())
                .unwrap();
        assert_eq!(
            config.backup,
            user_setup::BackupPreferences::default_answer()
        );
        let saved = String::from_utf8(user_setup::canonical_config(&config).unwrap()).unwrap();
        assert!(saved.contains("backup:\n  mode: default\n"), "{saved}");
    }

    /// OV170-189 (a): custom setup on a first install asks it too, once.
    #[test]
    fn first_install_custom_setup_asks_the_backup_folder() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store, fresh_answers(), true);
        progress.setup_mode = Some("custom".into());
        let question = backup_mode();
        assert!(will_ask_user(
            &progress,
            &question,
            &options(root.path()),
            false
        ));
        assert!(will_ask_user(
            &progress,
            &question,
            &options(root.path()),
            true
        ));
        // Once answered, resuming the same first install does not ask again.
        progress.answers["backup"] = json!({"mode": "default"});
        progress
            .answered_questions
            .insert(question.id.clone(), question.revision);
        progress
            .question_bindings
            .insert(question.id.clone(), (&question).into());
        let mut resume = options(root.path());
        resume.resume = true;
        assert!(!will_ask_user(&progress, &question, &resume, false));
        assert!(!will_ask_user(&progress, &question, &resume, true));
    }

    /// OV170-189 (c): with a saved answer, quick and custom setup, a resumed run and an update
    /// that asks the questions again never ask the backup folder. Only choosing the backup group
    /// asks it.
    #[test]
    fn a_saved_answer_is_never_asked_again() {
        let question = backup_mode();
        let location = catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|question| question.id == "user-backup-location")
            .unwrap();
        let mut answered = fresh_answers();
        answered["interface_language"] = json!("en");
        let mut chosen = answered.clone();
        chosen["backup"] = json!({"mode": "custom", "location": "F:\\hive-backups"});
        answered["backup"] = json!({"mode": "default"});
        for answers in [answered, chosen] {
            let root = tempfile::tempdir().unwrap();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = conversation(&store, answers.clone(), false);
            for (setup_mode, resume) in [
                (None, false),
                (Some("expedited"), false),
                (Some("custom"), false),
                (Some("custom"), true),
            ] {
                progress.setup_mode = setup_mode.map(str::to_owned);
                let mut options = options(root.path());
                options.resume = resume;
                for quick in [true, false] {
                    assert!(!will_ask_user(&progress, &question, &options, quick));
                    assert!(!will_ask_user(&progress, &location, &options, quick));
                }
            }
            // Reviewing all settings in custom setup skips it; the screen never shows it.
            progress.setup_mode = None;
            let mut terminal = Terminal {
                reader: Cursor::new(b"all\n".to_vec()),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            let _ = collect(
                &store,
                &mut progress,
                &catalog().unwrap().questions,
                &options(root.path()),
                &mut terminal,
            );
            let screen = String::from_utf8(terminal.writer).unwrap();
            assert!(!screen.contains(PROMPT), "{screen}");
            assert_eq!(progress.answers.get("backup"), answers.get("backup"));
            // The person picks the backup group on purpose: then it is asked.
            progress.selected_section = Some("backup".into());
            assert!(will_ask_user(
                &progress,
                &question,
                &options(root.path()),
                false
            ));
        }
    }

    /// OV170-189 (d): a setup made before 0.17.0 has no saved answer, so the first quick or
    /// custom setup after the update asks it once; once saved, the next run does not.
    #[test]
    fn a_setup_without_an_answer_is_asked_once_after_the_update() {
        let question = backup_mode();
        let mut before_017 = fresh_answers();
        before_017["interface_language"] = json!("en");
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store, before_017, false);
        progress.setup_mode = Some("expedited".into());
        assert!(will_ask_user(
            &progress,
            &question,
            &options(root.path()),
            true
        ));
        let mut terminal = Terminal {
            reader: Cursor::new(b"1\n1\n1\n".to_vec()),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect(
            &store,
            &mut progress,
            &catalog().unwrap().questions,
            &options(root.path()),
            &mut terminal
        )
        .unwrap());
        let screen = String::from_utf8(terminal.writer).unwrap();
        assert_eq!(screen.matches(PROMPT).count(), 1, "{screen}");
        assert_eq!(progress.answers["backup"], json!({"mode": "default"}));
        // The same run still offers it when going back; a later run with the saved answer
        // does not.
        assert!(will_ask_user(
            &progress,
            &question,
            &options(root.path()),
            true
        ));
        let later = tempfile::tempdir().unwrap();
        let later_store = ProgressStore::open(later.path(), None).unwrap();
        let mut again = conversation(&later_store, progress.answers.clone(), false);
        for setup_mode in ["expedited", "custom"] {
            again.setup_mode = Some(setup_mode.into());
            for quick in [true, false] {
                assert!(!will_ask_user(
                    &again,
                    &question,
                    &options(later.path()),
                    quick
                ));
            }
        }
    }
}

#[cfg(test)]
mod provider_answer_tests {
    use super::*;

    fn providers() -> Question {
        catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|question| question.id == "user-providers")
            .unwrap()
    }

    /// OV170-163: custom setup and the apps group ask which other providers this person can use;
    /// quick setup does not, so nothing is declared and no other provider is ever called.
    #[test]
    fn custom_setup_and_the_apps_group_ask_the_other_providers() {
        let question = providers();
        assert_eq!(question.section, "hosts");
        assert_eq!(question.key, "/available_providers");
        let values: Vec<_> = question.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["claude", "codex", "none"]);
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = Conversation {
            record: store
                .new_progress("user-language".to_owned(), fresh_answers())
                .unwrap(),
            snapshot: store.load().unwrap(),
            fresh: true,
        };
        let options = provider_test_options(root.path());
        assert!(will_ask_user(&progress, &question, &options, false));
        assert!(!will_ask_user(&progress, &question, &options, true));
        progress.selected_section = Some("hosts".into());
        assert!(will_ask_user(&progress, &question, &options, false));
        progress.selected_section = Some("usage".into());
        assert!(!will_ask_user(&progress, &question, &options, false));
    }

    /// The answer is saved in the user setup and read back; `none` stands alone.
    #[test]
    fn the_answer_is_saved_and_reused() {
        let mut answers = fresh_answers();
        answers["interface_language"] = json!("en");
        let older =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap()).unwrap();
        assert_eq!(older.available_providers, None);
        let saved = String::from_utf8(user_setup::canonical_config(&older).unwrap()).unwrap();
        assert!(!saved.contains("available_providers"), "{saved}");

        set_value(&mut answers, "/available_providers", json!(["codex"])).unwrap();
        let config =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap()).unwrap();
        assert_eq!(config.available_providers, Some(vec!["codex".to_owned()]));
        let saved = String::from_utf8(user_setup::canonical_config(&config).unwrap()).unwrap();
        assert!(saved.contains("available_providers:\n- codex\n"), "{saved}");
        let reread = user_setup::parse_and_validate_config(saved.as_bytes()).unwrap();
        assert_eq!(reread.available_providers, config.available_providers);

        for refused in [
            json!(["none", "codex"]),
            json!(["gemini"]),
            json!(["antigravity"]),
        ] {
            answers["available_providers"] = refused.clone();
            assert!(
                user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap())
                    .is_err(),
                "{refused}"
            );
        }
    }

    /// Pressing Enter on the shown default while nothing is stored keeps the key absent, so a
    /// review that changes nothing leaves the file as it was; a typed `none` is still saved.
    #[test]
    fn enter_on_an_unset_default_keeps_the_key_absent() {
        let catalog = catalog().unwrap();
        for (id, key, typed, saved) in [
            (
                "user-providers",
                "/available_providers",
                "none",
                json!(["none"]),
            ),
            (
                "user-backup-mode",
                "/backup/mode",
                "custom",
                json!("custom"),
            ),
        ] {
            let question = catalog.questions.iter().find(|q| q.id == id).unwrap();
            let root = tempfile::tempdir().unwrap();
            let store = ProgressStore::open(root.path(), None).unwrap();
            let mut progress = Conversation {
                record: store
                    .new_progress("user-language".to_owned(), fresh_answers())
                    .unwrap(),
                snapshot: store.load().unwrap(),
                fresh: true,
            };
            assert!(progress.answers.pointer(key).is_none(), "{id}");
            let mut terminal = Terminal {
                reader: std::io::Cursor::new(b"\n".to_vec()),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            assert_eq!(
                ask_flow(&store, &mut progress, question, None, false, &mut terminal).unwrap(),
                Flow::Next
            );
            assert!(progress.answers.pointer(key).is_none(), "{id}");

            let mut terminal = Terminal {
                reader: std::io::Cursor::new(format!("{typed}\n").into_bytes()),
                writer: Vec::new(),
                language: InterfaceLanguage::En,
            };
            assert_eq!(
                ask_flow(&store, &mut progress, question, None, false, &mut terminal).unwrap(),
                Flow::Next
            );
            assert_eq!(progress.answers.pointer(key), Some(&saved), "{id}");
        }
    }

    fn provider_test_options(root: &Path) -> Options {
        Options {
            root: root.to_owned(),
            interaction: InteractionRequest::default(),
            resume: false,
            review: false,
            review_answers: None,
            show: false,
            dry_run: false,
            section: None,
            legacy_budget: None,
            update_hosts: Vec::new(),
            discard_pending: false,
            discord_channels: super::super::discord_channels::no_channels,
            discord_register: super::super::discord_decision_user::NO_TOKEN,
        }
    }
}

#[cfg(test)]
mod worker_limit_answer_tests {
    use super::*;

    fn question(id: &str) -> Question {
        catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|question| question.id == id)
            .unwrap()
    }

    /// OV170-187: custom setup and the apps group ask the worker limit, quick setup does not;
    /// the number is asked only for the custom choice.
    #[test]
    fn custom_setup_and_the_apps_group_ask_the_worker_limit() {
        let mode = question("user-worker-limit");
        assert_eq!(mode.section, "hosts");
        assert_eq!(mode.key, "/worker_limit/mode");
        let values: Vec<_> = mode.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["default", "custom", "unlimited"]);
        let count = question("user-worker-limit-count");
        assert_eq!(count.key, "/worker_limit/count");
        assert!(count.applicable(&json!({"worker_limit": {"mode": "custom"}})));
        assert!(!count.applicable(&json!({"worker_limit": {"mode": "unlimited"}})));
        assert!(!count.applicable(&json!({})));
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = Conversation {
            record: store
                .new_progress("user-language".to_owned(), fresh_answers())
                .unwrap(),
            snapshot: store.load().unwrap(),
            fresh: true,
        };
        let options = Options {
            root: root.path().to_owned(),
            interaction: InteractionRequest::default(),
            resume: false,
            review: false,
            review_answers: None,
            show: false,
            dry_run: false,
            section: None,
            legacy_budget: None,
            update_hosts: Vec::new(),
            discard_pending: false,
            discord_channels: super::super::discord_channels::no_channels,
            discord_register: super::super::discord_decision_user::NO_TOKEN,
        };
        assert!(will_ask_user(&progress, &mode, &options, false));
        assert!(!will_ask_user(&progress, &mode, &options, true));
        progress.selected_section = Some("hosts".into());
        assert!(will_ask_user(&progress, &mode, &options, false));
        progress.selected_section = Some("usage".into());
        assert!(!will_ask_user(&progress, &mode, &options, false));
    }

    /// The answer is saved in the user setup and read back; a setup without it keeps its bytes
    /// and means 3; a count goes only with the custom choice.
    #[test]
    fn the_answer_is_saved_and_reused() {
        let mut answers = fresh_answers();
        answers["interface_language"] = json!("en");
        let older =
            user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap()).unwrap();
        assert_eq!(older.worker_limit.limit(), Some(3));
        let saved = String::from_utf8(user_setup::canonical_config(&older).unwrap()).unwrap();
        assert!(!saved.contains("worker_limit"), "{saved}");

        for (group, limit, text) in [
            (
                json!({"mode": "custom", "count": 7}),
                Some(7),
                "worker_limit:\n  mode: custom\n  count: 7\n",
            ),
            (
                json!({"mode": "unlimited"}),
                None,
                "worker_limit:\n  mode: unlimited\n",
            ),
            (
                json!({"mode": "default"}),
                Some(3),
                "worker_limit:\n  mode: default\n",
            ),
        ] {
            answers["worker_limit"] = group;
            let config =
                user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap())
                    .unwrap();
            assert_eq!(config.worker_limit.limit(), limit);
            let saved = String::from_utf8(user_setup::canonical_config(&config).unwrap()).unwrap();
            assert!(saved.contains(text), "{saved}");
            let reread = user_setup::parse_and_validate_config(saved.as_bytes()).unwrap();
            assert_eq!(reread.worker_limit, config.worker_limit);
        }

        for refused in [
            json!({"mode": "custom"}),
            json!({"mode": "custom", "count": 0}),
            json!({"mode": "custom", "count": 100}),
            json!({"mode": "unlimited", "count": 3}),
            json!({"mode": "many"}),
            json!({"limit": 3}),
        ] {
            answers["worker_limit"] = refused.clone();
            assert!(
                user_setup::parse_and_validate_config(&serde_json::to_vec(&answers).unwrap())
                    .is_err(),
                "{refused}"
            );
        }

        answers["worker_limit"] = json!({"mode": "unlimited", "count": 4});
        drop_unused_worker_count(&mut answers);
        assert_eq!(answers["worker_limit"], json!({"mode": "unlimited"}));
        answers.as_object_mut().unwrap().remove("worker_limit");
        drop_unused_worker_count(&mut answers);
        assert!(answers.get("worker_limit").is_none());
    }

    /// OV170-412: before a first setup there is no saved language, so the command starts in
    /// English. The summary and the lines after it follow the language chosen in the setup.
    #[test]
    fn the_result_of_a_first_setup_speaks_the_language_chosen_in_it() {
        assert_eq!(crate::human_output::language(), InterfaceLanguage::En);
        let _ = show(
            &pending(InterfaceLanguage::Ko, "hive.setup-input-pending"),
            InterfaceLanguage::Ko,
        );
        assert_eq!(crate::human_output::language(), InterfaceLanguage::Ko);
    }
}

#[cfg(test)]
mod work_style_tests {
    use super::*;
    use crate::user_setup::WorkStyle;
    use std::io::Cursor;

    fn question() -> Question {
        catalog()
            .unwrap()
            .questions
            .into_iter()
            .find(|question| question.id == super::super::terminal::WORK_STYLE)
            .unwrap()
    }

    fn options(root: &Path) -> Options {
        Options {
            root: root.to_owned(),
            interaction: InteractionRequest::default(),
            resume: false,
            review: false,
            review_answers: None,
            show: false,
            dry_run: false,
            section: None,
            legacy_budget: None,
            update_hosts: Vec::new(),
            discard_pending: false,
            discord_channels: super::super::discord_channels::no_channels,
            discord_register: super::super::discord_decision_user::NO_TOKEN,
        }
    }

    fn conversation(store: &ProgressStore, fresh: bool) -> Conversation {
        let mut answers = super::super::default_answers(Some(InterfaceLanguage::En));
        answers["selected_hosts"] = json!(["claude"]);
        Conversation {
            record: store
                .new_progress("user-language".to_owned(), answers)
                .unwrap(),
            snapshot: store.load().unwrap(),
            fresh,
        }
    }

    /// Ask the question once with `input`; the saved answer and the screen.
    fn ask(fresh: bool, input: &str, korean: bool) -> (Option<Value>, String) {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut progress = conversation(&store, fresh);
        let mut terminal = Terminal {
            reader: Cursor::new(input.as_bytes().to_vec()),
            writer: Vec::new(),
            language: if korean {
                InterfaceLanguage::Ko
            } else {
                InterfaceLanguage::En
            },
        };
        let flow = ask_flow(
            &store,
            &mut progress,
            &question(),
            None,
            false,
            &mut terminal,
        )
        .unwrap();
        assert!(matches!(flow, Flow::Next));
        (
            progress.answers.get("work_style").cloned(),
            String::from_utf8(terminal.writer).unwrap(),
        )
    }

    /// OV170-436: entrust comes first and is recommended; the text names the three choices, how
    /// to change later and that approvals are still asked.
    #[test]
    fn a_first_setup_recommends_entrust_and_explains_the_choice() {
        let question = question();
        let values: Vec<_> = question.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["entrust", "together", "short"]);
        assert_eq!(question.section, "persona");
        for korean in [false, true] {
            let (saved, screen) = ask(true, "\n", korean);
            assert_eq!(saved, Some(json!("entrust")), "{screen}");
            let flat = screen.split_whitespace().collect::<Vec<_>>().join("");
            let wanted: [&str; 5] = if korean {
                [
                    "맡기기(추천)",
                    "함께하기",
                    "짧게끊기",
                    "승인이필요한일",
                    "scopeuser--section",
                ]
            } else {
                [
                    "Entrust(recommended)",
                    "Together",
                    "Shortsessions",
                    "needyourapproval",
                    "scopeuser--section",
                ]
            };
            for part in wanted {
                assert!(flat.contains(part), "{part}: {screen}");
            }
        }
        assert_eq!(ask(true, "3\n", false).0, Some(json!("short")));
    }

    /// OV170-436: reviewing a setup that never answered leaves it unanswered on Enter.
    #[test]
    fn a_review_keeps_an_unanswered_style_on_enter() {
        for korean in [false, true] {
            let (saved, screen) = ask(false, "\n", korean);
            assert_eq!(saved, None, "{screen}");
            assert!(
                screen.contains("leave it undecided") || screen.contains("정하지 않고"),
                "{screen}"
            );
        }
        assert_eq!(ask(false, "2\n", false).0, Some(json!("together")));
    }

    /// Quick and custom first setup and the persona group ask it; an update never does.
    #[test]
    fn who_is_asked() {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let question = question();
        let mut fresh = conversation(&store, true);
        let plain = options(root.path());
        assert!(will_ask_user(&fresh, &question, &plain, true));
        assert!(will_ask_user(&fresh, &question, &plain, false));
        fresh.selected_section = Some("hosts".into());
        assert!(!will_ask_user(&fresh, &question, &plain, false));

        let mut saved = conversation(&store, false);
        saved.selected_section = Some("persona".into());
        assert!(will_ask_user(&saved, &question, &plain, false));
        saved.update_hosts = vec!["codex".to_owned()];
        saved.selected_section = None;
        assert!(!will_ask_user(&saved, &question, &plain, false));
    }

    /// The three answers are saved and read back; a setup without one, such as one written by
    /// 0.16.1 or an earlier 0.17.0 test, keeps its bytes.
    #[test]
    fn answers_round_trip_and_an_unanswered_file_keeps_its_bytes() {
        let older = "schema_version: 1\ninterface_language: ko\nwiki:\n  language: ko\nprofile:\n  contexts: [non-developer]\npersona:\n  id: balanced\nselected_hosts: [codex]\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n";
        let config = user_setup::parse_and_validate_installed_config(older.as_bytes()).unwrap();
        assert_eq!(config.work_style, None);

        let mut answers = super::super::default_answers(Some(InterfaceLanguage::En));
        let parse = |answers: &Value| {
            user_setup::parse_and_validate_config(&serde_json::to_vec(answers).unwrap())
        };
        let unanswered = user_setup::canonical_config(&parse(&answers).unwrap()).unwrap();
        assert!(!String::from_utf8_lossy(&unanswered).contains("work_style"));
        let reread = user_setup::parse_and_validate_config(&unanswered).unwrap();
        assert_eq!(user_setup::canonical_config(&reread).unwrap(), unanswered);

        for (text, style) in [
            ("entrust", WorkStyle::Entrust),
            ("together", WorkStyle::Together),
            ("short", WorkStyle::Short),
        ] {
            answers["work_style"] = json!(text);
            let saved = user_setup::canonical_config(&parse(&answers).unwrap()).unwrap();
            assert!(String::from_utf8_lossy(&saved).contains(&format!("work_style: {text}\n")));
            let reread = user_setup::parse_and_validate_config(&saved).unwrap();
            assert_eq!(reread.work_style, Some(style));
        }
        answers["work_style"] = json!("alone");
        assert!(parse(&answers).is_err());
    }
}
