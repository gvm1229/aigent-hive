//! Operation-scoped consent; a stored monitoring preference alone never starts a controller.
use super::{
    catalog,
    interactive::{persist, Conversation},
    terminal::Terminal,
};
use crate::usage_monitor::refusal;
use crate::user_setup::{
    self,
    progress_store::{ProgressStore, SetupProgress},
    Arguments, SetupError,
};
use hive_core::preferences::{
    declaration_digest, PreferenceDecision, PreferenceInput, PreferenceScope,
};
use hive_core::setup::AnswerInput;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write},
    path::Path,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::user_setup) struct Approval {
    native_preview: String,
    selection_digest: String,
    confirmation_digest: String,
    channel: PreferenceInput,
}

fn wanted(answers: &Value) -> bool {
    answers["usage_monitor"]["monitor_enabled"] == true
        && answers["usage_monitor"]["midway"]["enabled"] == true
}

fn previously_wanted(before: Option<&[u8]>) -> Result<bool, SetupError> {
    before
        .map(user_setup::parse_and_validate_installed_config)
        .transpose()
        .map(|config| {
            config
                .and_then(|c| c.usage_monitor.policy)
                .is_some_and(|p| p.monitor_enabled && p.midway.enabled)
        })
}

fn validate_existing_selection(preview: &Value, before: Option<&[u8]>) -> Result<(), SetupError> {
    let previous = before
        .map(user_setup::parse_and_validate_installed_config)
        .transpose()?;
    if enabled(preview)
        && previous.is_some_and(|config| {
            config.schema_version == user_setup::USER_SETUP_VERSION
                && config
                    .usage_monitor
                    .policy
                    .is_some_and(|p| !p.monitor_enabled || !p.midway.enabled)
        })
    {
        return Err(SetupError::Conflict("existing monitor registration differs from the disabled policy; use hive usage monitor disable for this user root before requesting a new activation".into()));
    }
    Ok(())
}

fn selection(answers: &Value) -> Result<String, SetupError> {
    let mut choices = answers.clone();
    choices
        .as_object_mut()
        .ok_or_else(|| SetupError::Input("invalid monitor settings".into()))?
        .remove("preference_decisions");
    declaration_digest(&choices).map_err(SetupError::Internal)
}

fn native(root: &Path) -> Result<Value, SetupError> {
    crate::usage_monitor::setup_activation_preview(root)
        .map_err(|e| SetupError::Conflict(e.message().into()))
}

fn approval(
    preview: &Value,
    answers: &Value,
    channel: PreferenceInput,
) -> Result<Approval, SetupError> {
    let digest = preview["preview_digest"]
        .as_str()
        .filter(|s| crate::is_sha256_digest(s))
        .ok_or_else(|| SetupError::Verification("monitor preview has no valid scope".into()))?
        .to_owned();
    let selection_digest = selection(answers)?;
    let confirmation_digest =
        declaration_digest(&json!({"monitor":digest,"settings":selection_digest}))
            .map_err(SetupError::Internal)?;
    Ok(Approval {
        native_preview: digest,
        selection_digest,
        confirmation_digest,
        channel,
    })
}

#[cfg(test)]
pub(in crate::user_setup) fn fixture_approval(answers: &Value) -> Approval {
    approval(
        &json!({"preview_digest":format!("sha256:{}","a".repeat(64))}),
        answers,
        PreferenceInput::Terminal,
    )
    .unwrap()
}

fn enabled(preview: &Value) -> bool {
    preview["activation_binding"]["previous"]["enabled"] == true
}
/// Any selected host is enough: the monitor measures Codex itself and watches the values
/// Claude Code and Antigravity hand over. What stops a registration is a computer that
/// cannot keep the monitor running; the preview says why.
fn supported(preview: &Value, answers: &Value) -> bool {
    preview["supports_current_os"] == true
        && answers["selected_hosts"]
            .as_array()
            .is_some_and(|hosts| !hosts.is_empty())
}

/// Why a new registration is not possible here, for the refusal and the setup question:
/// `(Korean, English)`.
fn unsupported_reason(preview: &Value) -> (&str, &str) {
    let reason = if preview["supports_current_os"] == true {
        refusal::NO_HOST
    } else {
        preview["autostart"]["reason"]
            .as_str()
            .unwrap_or(refusal::NO_ADAPTER)
    };
    (refusal::reason_in_korean(reason), reason)
}

pub(in crate::user_setup) fn validate(
    scope: PreferenceScope,
    progress: &SetupProgress,
) -> Result<(), SetupError> {
    if let Some(approved) = &progress.monitor_start {
        if scope != PreferenceScope::User
            || !wanted(&progress.answers)
            || progress.monitor_stop.is_some()
            || approved.channel == PreferenceInput::Migration
            || !crate::is_sha256_digest(&approved.native_preview)
            || selection(&progress.answers)? != approved.selection_digest
            || declaration_digest(
                &json!({"monitor":approved.native_preview,"settings":approved.selection_digest}),
            )
            .map_err(SetupError::Internal)?
                != approved.confirmation_digest
        {
            return Err(SetupError::Conflict(
                "monitor activation no longer matches the confirmed settings".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn collect<R: BufRead, W: Write>(
    root: &Path,
    before: Option<&[u8]>,
    store: &ProgressStore,
    progress: &mut Conversation,
    terminal: &mut Terminal<R, W>,
) -> Result<bool, SetupError> {
    collect_using(before, store, progress, terminal, || native(root))
}

fn collect_using<R: BufRead, W: Write>(
    before: Option<&[u8]>,
    store: &ProgressStore,
    progress: &mut Conversation,
    terminal: &mut Terminal<R, W>,
    preview: impl Fn() -> Result<Value, SetupError>,
) -> Result<bool, SetupError> {
    if !wanted(&progress.answers) {
        progress.monitor_start = None;
        return Ok(true);
    }
    progress.monitor_stop = None;
    let current = preview()?;
    validate_existing_selection(&current, before)?;
    if enabled(&current) {
        progress.monitor_start = None;
        return Ok(true);
    }
    let reviewing = progress
        .selected_section
        .as_deref()
        .is_none_or(|s| s == "usage");
    if previously_wanted(before)? && !reviewing {
        progress.monitor_start = None;
        return Ok(true);
    }
    let desired = approval(&current, &progress.answers, PreferenceInput::Terminal)?;
    if progress.monitor_start.as_ref() == Some(&desired) {
        return Ok(true);
    }
    progress.monitor_start = None;
    let question = catalog()?
        .questions
        .into_iter()
        .find(|q| q.id == "user-monitor-activation")
        .ok_or_else(|| SetupError::Internal("missing monitor activation question".into()))?;
    progress.step.clone_from(&question.id);
    persist(store, progress)?;
    loop {
        if !supported(&current, &progress.answers) {
            let (ko, en) = unsupported_reason(&current);
            terminal.say(&format!("현재 환경에서는 새 백그라운드 측정 등록을 지원하지 않습니다(이유: {ko}). 아니요를 고르면 측정을 끄고 다른 설정을 계속할 수 있습니다."),
                &format!("New monitoring is unsupported here (reason: {en}). Choose no to disable monitoring and continue other settings."))?;
        }
        let AnswerInput::Answered { value, origin } = terminal.ask(&question, None)? else {
            return Ok(false);
        };
        if value == json!(false) {
            progress.answers["usage_monitor"]["midway"]["enabled"] = json!(false);
            let mut decision = PreferenceDecision::new(
                &json!(false),
                origin,
                PreferenceInput::Terminal,
                PreferenceScope::User,
                env!("CARGO_PKG_VERSION"),
                Some(user_setup::feature_now_unix()?),
            )
            .map_err(SetupError::Internal)?;
            decision.question_id = Some(question.id.clone());
            decision.question_revision = Some(question.revision);
            progress.answers["preference_decisions"]["/usage_monitor/midway/enabled"] =
                json!(decision);
        } else {
            if !supported(&current, &progress.answers) {
                continue;
            }
            if approval(&preview()?, &progress.answers, PreferenceInput::Terminal)? != desired {
                return Err(SetupError::Conflict(
                    "monitor scope changed during confirmation; review saved answers".into(),
                ));
            }
            progress.monitor_start = Some(desired);
        }
        progress
            .answered_questions
            .insert(question.id.clone(), question.revision);
        progress
            .question_bindings
            .insert(question.id.clone(), (&question).into());
        persist(store, progress)?;
        return Ok(true);
    }
}

/// What an answers-file preview says about the monitor. Where it cannot be turned on, the
/// preview names the refusal and its reason with the text of the real run; it still succeeds,
/// because every other setting can be applied (OV170-359).
pub(super) fn describe(
    arguments: &Arguments,
    before: Option<&[u8]>,
    config: &user_setup::UserSetupConfig,
    result: &mut crate::ActionResult,
) -> Result<(), SetupError> {
    describe_using(before, config, result, || native(&arguments.user_root))
}

fn describe_using(
    before: Option<&[u8]>,
    config: &user_setup::UserSetupConfig,
    result: &mut crate::ActionResult,
    preview: impl FnOnce() -> Result<Value, SetupError>,
) -> Result<(), SetupError> {
    let answers = serde_json::to_value(config).map_err(|e| SetupError::Internal(e.to_string()))?;
    if !wanted(&answers) {
        return Ok(());
    }
    let preview = preview()?;
    if !enabled(&preview) {
        let approved = approval(&preview, &answers, PreferenceInput::AnswersFile)?;
        let eligible = supported(&preview, &answers);
        let mut activation = json!({
            "confirmation_digest":approved.confirmation_digest,"platform_eligible":eligible,"runtime_verification":"not-performed",
            "scope":preview["scope"],"login_registration":true,"requires_separate_confirmation":true});
        if !eligible {
            let (_, reason) = unsupported_reason(&preview);
            // An apply that only keeps an earlier choice goes on; a new choice is refused.
            let kept = previously_wanted(before)?;
            let (ko, en) = if kept {
                refusal::setup_left_off(reason)
            } else {
                refusal::setup_refusal(reason)
            };
            activation["refusal"] = json!({"apply":if kept {"continues-with-monitor-off"} else {"refused"},
                "reason":reason,"ko":ko,"en":en});
        }
        result.data.get_or_insert_with(|| json!({}))["monitor_activation"] = activation;
    }
    Ok(())
}

pub(super) fn bind_file(
    root: &Path,
    before: Option<&[u8]>,
    progress: &mut SetupProgress,
    requested: Option<&str>,
    channel: PreferenceInput,
) -> Result<(), SetupError> {
    bind_file_using(before, progress, requested, channel, || native(root))
}

fn bind_file_using(
    before: Option<&[u8]>,
    progress: &mut SetupProgress,
    requested: Option<&str>,
    channel: PreferenceInput,
    preview: impl FnOnce() -> Result<Value, SetupError>,
) -> Result<(), SetupError> {
    if !wanted(&progress.answers) {
        if requested.is_some() {
            return Err(SetupError::Input(
                "disabled monitoring cannot approve activation".into(),
            ));
        }
        progress.monitor_start = None;
        return Ok(());
    }
    let preview = preview()?;
    validate_existing_selection(&preview, before)?;
    if enabled(&preview) {
        if requested.is_some() {
            return Err(SetupError::Input(
                "monitor is already selected; no new activation is needed".into(),
            ));
        }
        progress.monitor_start = None;
        return Ok(());
    }
    if requested.is_none() && progress.monitor_start.is_none() && previously_wanted(before)? {
        return Ok(());
    }
    if !supported(&preview, &progress.answers) {
        return Err(SetupError::Input(format!(
            "{}{}",
            refusal::SETUP_UNAVAILABLE,
            unsupported_reason(&preview).1
        )));
    }
    let mut desired = approval(&preview, &progress.answers, channel)?;
    if requested.is_none() {
        if let Some(saved) = &progress.monitor_start {
            desired.channel = saved.channel;
        }
    }
    let selected = requested.or(progress
        .monitor_start
        .as_ref()
        .map(|a| a.confirmation_digest.as_str()));
    if selected != Some(desired.confirmation_digest.as_str()) {
        return Err(SetupError::Input("monitor activation requires --monitor-confirm <digest> from --dry-run or interactive setup".into()));
    }
    progress.monitor_start = Some(desired);
    Ok(())
}

pub(super) fn preflight(root: &Path, progress: &SetupProgress) -> Result<(), SetupError> {
    validate(PreferenceScope::User, progress)?;
    if let Some(approved) = &progress.monitor_start {
        if native(root)?["preview_digest"] != approved.native_preview {
            return Err(SetupError::Conflict(
                "monitor scope changed after the setup preview".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn check_file_replay(
    progress: &SetupProgress,
    requested: Option<&str>,
) -> Result<(), SetupError> {
    if requested.is_some_and(|digest| {
        progress
            .monitor_start
            .as_ref()
            .is_none_or(|saved| saved.confirmation_digest != digest)
    }) {
        return Err(SetupError::Conflict(
            "monitor approval differs from the pending setup".into(),
        ));
    }
    Ok(())
}

/// `Some(report)` means every other step finished but the monitor stayed unverified.
pub(super) fn finish(
    root: &Path,
    answers: &[u8],
    progress: &SetupProgress,
) -> Result<Option<Value>, SetupError> {
    finish_using(root, answers, progress, |digest| {
        crate::usage_monitor::activate_after_setup(root, digest)
    })
}

/// A Windows scheduled-task check that ran out of time proves nothing either way. The
/// activation journal keeps its place, so the exact `enable` command resumes it later.
fn unverified_report(root: &Path, digest: &str, reason: &str) -> Value {
    let path = root.to_string_lossy();
    let quoted = if cfg!(windows) {
        path.replace('\'', "''")
    } else {
        path.replace('\'', "'\"'\"'")
    };
    json!({"runtime_verification":"unverified","reason":reason,
        "other_steps":"completed","retry_command":format!(
            "hive usage monitor enable --user-root '{quoted}' --confirm {digest} --output json")})
}

/// OV170-345: everything else finished, but a monitor that ran before is not confirmed running.
/// The next `hive update` starts it again unless the user turned it off.
pub(super) fn not_resumed(failure: &crate::run::AdapterError) -> Value {
    json!({"runtime_verification":"unverified","reason":"monitor-not-resumed",
        "detail":refusal::shown(failure.message()),"other_steps":"completed","retry_command":"hive update"})
}

/// Copies an unverified monitor report into the finished setup result.
pub(super) fn report_unverified(result: &mut crate::ActionResult, report: Option<Value>) {
    let Some(report) = report else {
        return;
    };
    if result.next_action.is_none() {
        result.next_action = report["retry_command"].as_str().map(str::to_owned);
    }
    result.data.get_or_insert_with(|| json!({}))["monitor_activation"] = report;
}

fn finish_using(
    root: &Path,
    answers: &[u8],
    progress: &SetupProgress,
    activate: impl FnOnce(&str) -> Result<Value, crate::run::AdapterError>,
) -> Result<Option<Value>, SetupError> {
    let Some(approved) = &progress.monitor_start else {
        return Ok(None);
    };
    validate(PreferenceScope::User, progress)?;
    let actual: Value = serde_json::from_slice(answers)
        .map_err(|_| SetupError::Input("invalid monitor setup answers".into()))?;
    if selection(&actual)? != approved.selection_digest {
        return Err(SetupError::Conflict(
            "monitor setup selection changed".into(),
        ));
    }
    let result = match activate(&approved.native_preview) {
        Ok(result) => result,
        Err(failure) if crate::usage_monitor::is_inspect_task_timeout(&failure) => {
            return Ok(Some(unverified_report(
                root,
                &approved.native_preview,
                "inspect-task-timeout",
            )));
        }
        // OV170-345: other commands kept the monitor records busy for the whole wait.
        Err(crate::run::AdapterError::Conflict(_)) => {
            return Ok(Some(unverified_report(
                root,
                &approved.native_preview,
                "monitor-busy",
            )));
        }
        Err(failure) => return Err(SetupError::Verification(failure.message().into())),
    };
    if result["enabled"] != true || result["activation"] != "verified" {
        return Err(SetupError::Verification(
            "monitor controller readiness was not verified".into(),
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor};
    use user_setup::InterfaceLanguage;

    fn fixture() -> (tempfile::TempDir, ProgressStore, Conversation) {
        let root = tempfile::tempdir().unwrap();
        let store = ProgressStore::open(root.path(), None).unwrap();
        let mut answers = super::super::default_answers(Some(InterfaceLanguage::Ko));
        answers["usage_monitor"]["monitor_enabled"] = json!(true);
        answers["usage_monitor"]["midway"]["enabled"] = json!(true);
        let record = store.new_progress("usage-monitor".into(), answers).unwrap();
        let conversation = Conversation {
            record,
            snapshot: store.load().unwrap(),
            fresh: true,
        };
        (root, store, conversation)
    }
    fn preview(supported: bool) -> Value {
        json!({"preview_digest":format!("sha256:{}","a".repeat(64)),"supports_current_os":supported,
            "activation_binding":{"previous":{"enabled":false}},"scope":"current-user Codex"})
    }

    #[test]
    fn no_disables_the_choice_and_eof_preserves_it_in_both_languages() {
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            for input in ["no\n", "\n", ""] {
                let (root, store, mut progress) = fixture();
                let mut terminal = Terminal {
                    reader: Cursor::new(input),
                    writer: Vec::new(),
                    language,
                };
                let done = collect_using(None, &store, &mut progress, &mut terminal, || {
                    Ok(preview(true))
                })
                .unwrap();
                assert_eq!(done, !input.is_empty());
                assert_eq!(wanted(&progress.answers), input.is_empty());
                assert!(progress.monitor_start.is_none());
                assert!(!root.path().join(".hive/config/user-setup.yml").exists());
                if done {
                    let origin = if input == "\n" {
                        "accepted-default"
                    } else {
                        "explicit"
                    };
                    assert_eq!(
                        progress.answers["preference_decisions"]["/usage_monitor/midway/enabled"]
                            ["origin"],
                        origin
                    );
                    assert_eq!(progress.answers["usage_monitor"]["monitor_enabled"], true);
                }
            }
        }
    }

    #[test]
    fn yes_is_scope_bound_and_cached_without_repeating_the_question() {
        let (_root, store, mut progress) = fixture();
        let mut terminal = Terminal {
            reader: Cursor::new("yes\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(
            collect_using(None, &store, &mut progress, &mut terminal, || Ok(preview(
                true
            )))
            .unwrap()
        );
        let saved = progress.monitor_start.clone().unwrap();
        terminal.reader = Cursor::new("");
        terminal.writer.clear();
        assert!(
            collect_using(None, &store, &mut progress, &mut terminal, || Ok(preview(
                true
            )))
            .unwrap()
        );
        assert_eq!(terminal.writer, Vec::<u8>::new());
        assert_eq!(progress.monitor_start, Some(saved.clone()));
        finish_using(
            Path::new("user-root"),
            &serde_json::to_vec(&progress.answers).unwrap(),
            &progress,
            |digest| {
                assert_eq!(digest, saved.native_preview);
                Ok(json!({"enabled":true,"activation":"verified"}))
            },
        )
        .unwrap();
        assert!(finish_using(
            Path::new("user-root"),
            &serde_json::to_vec(&progress.answers).unwrap(),
            &progress,
            |_| { Ok(json!({"enabled":true,"activation":"awaiting-first-observation"})) }
        )
        .is_err());
        progress.answers["usage_monitor"]["threshold_remaining_percent"] = json!(35);
        assert!(finish_using(
            Path::new("user-root"),
            &serde_json::to_vec(&progress.answers).unwrap(),
            &progress,
            |_| panic!("changed selection activated")
        )
        .is_err());
    }

    #[test]
    fn an_inspect_task_timeout_completes_setup_with_an_unverified_monitor_and_retry() {
        let (_root, store, mut progress) = fixture();
        let mut terminal = Terminal {
            reader: Cursor::new("yes\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(
            collect_using(None, &store, &mut progress, &mut terminal, || Ok(preview(
                true
            )))
            .unwrap()
        );
        let saved = progress.answers.clone();
        let answers = serde_json::to_vec(&saved).unwrap();
        let digest = progress.monitor_start.clone().unwrap().native_preview;
        {
            let report = finish_using(Path::new("user-root"), &answers, &progress, |_| {
                Err(crate::usage_monitor::adapter_timeout("inspect-task"))
            })
            .expect("a timed-out task check never fails setup verification")
            .expect("a timed-out task check is reported");
            let retry = format!("hive usage monitor enable --user-root 'user-root' --confirm {digest} --output json");
            assert_eq!(report["runtime_verification"], "unverified");
            assert_eq!(report["other_steps"], "completed");
            assert_eq!(report["retry_command"], retry);
            let mut applied = crate::ActionResult {
                schema_version: 1,
                action: "setup",
                status: "success",
                exit_code: 0,
                code: "hive.user-setup-complete",
                message: "applied".into(),
                changed_paths: vec![".hive/config/user-setup.yml".into()],
                evidence: Vec::new(),
                next_action: None,
                data: Some(json!({"operation_id":"op"})),
            };
            report_unverified(&mut applied, Some(report));
            assert_eq!(applied.exit_code, 0);
            assert_eq!(applied.next_action.as_deref(), Some(retry.as_str()));
            assert_eq!(applied.data.as_ref().unwrap()["operation_id"], "op");
            assert_eq!(
                applied.data.as_ref().unwrap()["monitor_activation"]["runtime_verification"],
                "unverified"
            );
            assert_eq!(applied.changed_paths, [".hive/config/user-setup.yml"]);
            assert_eq!(progress.answers, saved);
            assert_eq!(
                progress.monitor_start.as_ref().unwrap().native_preview,
                digest
            );
        }
        let timeout_text = crate::usage_monitor::adapter_timeout("inspect-task")
            .message()
            .to_owned();
        for failure in [
            crate::usage_monitor::adapter_timeout("register"),
            crate::run::AdapterError::Safety(
                "Windows monitor adapter failed during inspect-task".into(),
            ),
            crate::run::AdapterError::Verification(timeout_text),
        ] {
            assert!(matches!(
                finish_using(Path::new("user-root"), &answers, &progress, |_| Err(
                    failure
                )),
                Err(SetupError::Verification(_))
            ));
        }
    }

    #[test]
    fn unsupported_yes_reasks_only_that_question_and_never_activates() {
        let (_root, store, mut progress) = fixture();
        let mut terminal = Terminal {
            reader: Cursor::new("yes\nno\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(
            collect_using(None, &store, &mut progress, &mut terminal, || Ok(preview(
                false
            )))
            .unwrap()
        );
        assert!(!wanted(&progress.answers));
        assert!(progress.monitor_start.is_none());
        assert!(String::from_utf8(terminal.writer)
            .unwrap()
            .contains("unsupported"));
    }

    /// OV170-232: Codex is not required, and a refusal says why this computer cannot register.
    #[test]
    fn any_selected_host_is_enough_and_a_refusal_names_the_reason() {
        let (_root, store, mut progress) = fixture();
        for host in ["claude", "codex", "antigravity"] {
            progress.answers["selected_hosts"] = json!([host]);
            assert!(supported(&preview(true), &progress.answers), "{host}");
            assert!(!supported(&preview(false), &progress.answers), "{host}");
        }
        let mut blocked = preview(false);
        blocked["autostart"] = json!({"kind":"systemd-user-unit","available":false,
            "reason":"this user has no systemd user session (systemctl --user cannot reach it)",
            "reason_ko":"이 사용자의 systemd 사용자 세션 없음(systemctl --user 연결 불가)"});
        let failure = bind_file_using(None, &mut progress, None, PreferenceInput::Agent, || {
            Ok(blocked.clone())
        })
        .unwrap_err();
        assert_eq!(
            failure.message(),
            "monitor activation is unavailable here: this user has no systemd user session (systemctl --user cannot reach it)"
        );
        assert!(progress.monitor_start.is_none());
        for (language, expected) in [
            (
                InterfaceLanguage::Ko,
                "이유: 이 사용자의 systemd 사용자 세션 없음",
            ),
            (
                InterfaceLanguage::En,
                "reason: this user has no systemd user session",
            ),
        ] {
            let mut terminal = Terminal {
                reader: Cursor::new("yes\nno\n"),
                writer: Vec::new(),
                language,
            };
            progress.answers["usage_monitor"]["midway"]["enabled"] = json!(true);
            assert!(
                collect_using(None, &store, &mut progress, &mut terminal, || Ok(
                    blocked.clone()
                ))
                .unwrap()
            );
            let shown = String::from_utf8(terminal.writer)
                .unwrap()
                .replace('\n', " ");
            let shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(shown.contains(expected), "{shown}");
            assert!(progress.monitor_start.is_none());
        }
        progress.answers["selected_hosts"] = json!([]);
        assert!(!supported(&preview(true), &progress.answers));
        assert_eq!(unsupported_reason(&preview(true)).1, "no host is selected");
        assert_eq!(
            unsupported_reason(&preview(false)).1,
            "this operating system has no monitor adapter"
        );
    }

    /// OV170-359: the preview, the refused apply and the question name one reason, in both languages.
    #[test]
    fn a_preview_names_the_refusal_of_the_real_run_and_still_succeeds() {
        let mut blocked = preview(false);
        blocked["autostart"] = json!({"reason":
            "systemctl could not be run (no systemd on this computer)"});
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let (_root, _store, mut progress) = fixture();
            progress.answers["interface_language"] = json!(language);
            let bytes = serde_json::to_vec(&progress.answers).unwrap();
            let config = user_setup::parse_and_validate_config(&bytes).unwrap();
            let shown = |before: Option<&[u8]>| {
                let mut result = user_setup::failure(&SetupError::Input(String::new()));
                (result.status, result.exit_code) = ("success", 0);
                describe_using(before, &config, &mut result, || Ok(blocked.clone())).unwrap();
                assert_eq!((result.status, result.exit_code), ("success", 0));
                serde_json::to_value(&result).unwrap()
            };
            let previewed = shown(None);
            let activation = &previewed["data"]["monitor_activation"];
            assert_eq!(activation["platform_eligible"], false);
            assert_eq!(activation["refusal"]["apply"], "refused");
            let refused =
                bind_file_using(None, &mut progress, None, PreferenceInput::Agent, || {
                    Ok(blocked.clone())
                })
                .unwrap_err();
            let real = super::super::messages::failure(&refused, language);
            let key = if language == InterfaceLanguage::Ko {
                "ko"
            } else {
                "en"
            };
            assert_eq!(activation["refusal"][key], real.message.as_str());
            assert!(
                crate::human_output::render(&previewed, language, "setup").contains(&real.message)
            );
            // Before, the same settings already asked for the monitor: the apply goes on.
            let kept = shown(Some(&bytes));
            assert_eq!(
                kept["data"]["monitor_activation"]["refusal"]["apply"],
                "continues-with-monitor-off"
            );
            bind_file_using(
                Some(&bytes),
                &mut progress,
                None,
                PreferenceInput::Agent,
                || Ok(blocked.clone()),
            )
            .unwrap();
        }
    }

    #[test]
    fn a_scope_change_during_yes_never_saves_an_approval() {
        let (_root, store, mut progress) = fixture();
        let calls = Cell::new(0);
        let mut terminal = Terminal {
            reader: Cursor::new("yes\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(
            collect_using(None, &store, &mut progress, &mut terminal, || {
                let mut value = preview(true);
                if calls.replace(calls.get() + 1) > 0 {
                    value["preview_digest"] = json!(format!("sha256:{}", "b".repeat(64)));
                }
                Ok(value)
            })
            .is_err()
        );
        assert!(progress.monitor_start.is_none());
    }

    #[test]
    fn file_confirmation_is_explicit_and_timestamp_metadata_does_not_change_its_scope() {
        let (_root, _store, mut progress) = fixture();
        let expected = approval(
            &preview(true),
            &progress.answers,
            PreferenceInput::AnswersFile,
        )
        .unwrap();
        assert!(
            bind_file_using(None, &mut progress, None, PreferenceInput::Agent, || Ok(
                preview(true)
            ))
            .is_err()
        );
        progress.answers["preference_decisions"] =
            json!({"/usage_monitor/midway/enabled":{"decided_at":123}});
        bind_file_using(
            None,
            &mut progress,
            Some(&expected.confirmation_digest),
            PreferenceInput::Agent,
            || Ok(preview(true)),
        )
        .unwrap();
        assert_eq!(
            progress.monitor_start.as_ref().unwrap().channel,
            PreferenceInput::Agent
        );
        validate(PreferenceScope::User, &progress).unwrap();
        assert!(validate(PreferenceScope::Project, &progress).is_err());
        assert!(check_file_replay(&progress, Some(&format!("sha256:{}", "c".repeat(64)))).is_err());
    }

    #[test]
    fn unrelated_terminal_and_file_changes_keep_a_manually_disabled_runtime_off() {
        let (_root, store, mut progress) = fixture();
        let before = serde_json::to_vec(&progress.answers).unwrap();
        progress.selected_section = Some("persona".into());
        let mut terminal = Terminal {
            reader: Cursor::new(""),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(
            collect_using(Some(&before), &store, &mut progress, &mut terminal, || Ok(
                preview(true)
            ))
            .unwrap()
        );
        assert!(terminal.writer.is_empty() && progress.monitor_start.is_none());
        bind_file_using(
            Some(&before),
            &mut progress,
            None,
            PreferenceInput::Agent,
            || Ok(preview(true)),
        )
        .unwrap();
        assert!(progress.monitor_start.is_none());
        finish_using(Path::new("user-root"), &before, &progress, |_| {
            panic!("unrelated setup activated runtime")
        })
        .unwrap();
    }

    #[test]
    fn file_resume_keeps_the_original_terminal_consent_channel() {
        let (_root, _store, mut progress) = fixture();
        progress.monitor_start =
            Some(approval(&preview(true), &progress.answers, PreferenceInput::Terminal).unwrap());
        bind_file_using(None, &mut progress, None, PreferenceInput::Agent, || {
            Ok(preview(true))
        })
        .unwrap();
        assert_eq!(
            progress.monitor_start.as_ref().unwrap().channel,
            PreferenceInput::Terminal
        );
    }

    #[test]
    fn a_disabled_v2_policy_never_reactivates_a_stale_enabled_registration() {
        let (_root, store, mut progress) = fixture();
        let mut previous = progress.answers.clone();
        previous["usage_monitor"]["monitor_enabled"] = json!(false);
        let previous = serde_json::to_vec(&previous).unwrap();
        let mut stale = preview(true);
        stale["activation_binding"]["previous"]["enabled"] = json!(true);
        let mut terminal = Terminal {
            reader: Cursor::new("yes\n"),
            writer: Vec::new(),
            language: InterfaceLanguage::En,
        };
        assert!(collect_using(
            Some(&previous),
            &store,
            &mut progress,
            &mut terminal,
            || Ok(stale.clone())
        )
        .is_err());
        assert!(terminal.writer.is_empty() && progress.monitor_start.is_none());
        assert!(bind_file_using(
            Some(&previous),
            &mut progress,
            None,
            PreferenceInput::Agent,
            || Ok(stale)
        )
        .is_err());
    }
}
