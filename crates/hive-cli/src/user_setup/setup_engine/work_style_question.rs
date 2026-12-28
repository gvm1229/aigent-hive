//! The question about the work style for a user whose setup has no `work_style` yet (OV170-437).
//!
//! It stays open until the answer is in the user setup, so it does not matter which Hive started
//! the update: the end of `hive update` in a terminal asks it, and otherwise the next session does
//! through `hive setup feature claim --id work-style`. A claim hides it from other sessions for
//! fifteen minutes. Only that bookkeeping is kept here; the answer lives in the user setup.
//!
//! Nothing here may turn a finished update into a failed one: an unreadable record or setup, or a
//! busy lock, means no question.

use super::terminal::{Reply, Terminal};
use super::{cloud_question, shared_settings};
use crate::user_install::setup_lock;
use crate::user_setup::{
    self, InterfaceLanguage, SetupError, UserFeatureAnswers, WorkStyle, WorkStyleQuestion,
    USER_FEATURE_ANSWERS_RELATIVE,
};
use crate::{knowledge, ActionResult};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) const ID: &str = "work-style";
/// Whoever holds the lock longer is installing; the next session asks then.
const ASK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

/// Write the answered setup: the user root, the settings before and after. Returns the changed
/// paths and the apps that did not take the change yet.
pub(super) type Apply<'a> =
    &'a mut dyn FnMut(&Path, &Value, &Value) -> Result<(Vec<String>, Vec<String>), String>;

pub(super) fn apply(
    root: &Path,
    before: &Value,
    after: &Value,
) -> Result<(Vec<String>, Vec<String>), String> {
    let applied = shared_settings::apply_settings(root, before, after)?;
    let unverified = applied
        .unverified
        .iter()
        .map(|(host, reason)| format!("{}: {reason}", host.as_str()))
        .collect();
    Ok((applied.changed_paths, unverified))
}

/// Whether nobody answered yet: a finished setup without `work_style`, and no other computer of
/// the user sent one that waits to be taken over (OV170-283). Reads only; unreadable means no.
pub(super) fn is_open(root: &Path) -> bool {
    let Ok(cap) = crate::user_install::open_user_root_for_setup(root) else {
        return false;
    };
    user_setup::load_operational_config(&cap)
        .ok()
        .flatten()
        .is_some_and(|config| config.work_style.is_none())
        && !knowledge::cloud_setting_shared(root, "work_style")
}

fn record(root: &Path) -> Result<Option<WorkStyleQuestion>, SetupError> {
    let cap = crate::user_install::open_user_root_for_setup(root).map_err(SetupError::Conflict)?;
    Ok(user_setup::load_feature_answers(&cap)?.1.work_style)
}

fn is_hidden(record: Option<&WorkStyleQuestion>, now: u64) -> bool {
    user_setup::feature_claim_is_active(record.and_then(|record| record.claimed_at_unix), now)
}

/// Whether the question would be asked now. Reads only.
fn is_due(root: &Path) -> bool {
    let Ok(now) = user_setup::feature_now_unix() else {
        return false;
    };
    is_open(root) && record(root).is_ok_and(|record| !is_hidden(record.as_ref(), now))
}

/// Change the record under the setup lock. `edit` returns `false` to leave it as it is.
fn change(
    root: &Path,
    edit: impl FnOnce(&mut Option<WorkStyleQuestion>) -> bool,
) -> Result<bool, SetupError> {
    let cap = crate::user_install::open_user_root_for_setup(root).map_err(SetupError::Conflict)?;
    let _hold = setup_lock::hold(&cap, ASK_WAIT).map_err(SetupError::Conflict)?;
    let (existing, mut answers): (_, UserFeatureAnswers) = user_setup::load_feature_answers(&cap)?;
    if !edit(&mut answers.work_style) {
        return Ok(false);
    }
    user_setup::feature_answers_to_v3(&mut answers);
    user_setup::save_feature_answers(&cap, existing.as_deref(), &answers)?;
    Ok(true)
}

/// Write down that the question is being asked now. `false`: it is not due, another session is
/// asking, or this cannot be written, so nobody may ask.
fn claim(root: &Path) -> bool {
    let Ok(now) = user_setup::feature_now_unix() else {
        return false;
    };
    is_due(root)
        && change(root, |record| {
            if is_hidden(record.as_ref(), now) {
                return false;
            }
            *record = Some(WorkStyleQuestion {
                asked_at_unix: now,
                claimed_at_unix: Some(now),
            });
            true
        })
        .unwrap_or(false)
}

/// Give the question back, so the next session asks without waiting. A failure only means that
/// it waits out the fifteen minutes.
fn release(root: &Path) -> bool {
    change(root, |record| {
        record
            .as_mut()
            .is_some_and(|record| record.claimed_at_unix.take().is_some())
    })
    .unwrap_or(false)
}

/// Store the answer in the user setup, the one place it is kept.
fn save(
    root: &Path,
    style: WorkStyle,
    apply: Apply<'_>,
) -> Result<(Vec<String>, Vec<String>), SetupError> {
    let before = shared_settings::installed_settings(root).map_err(SetupError::Conflict)?;
    let mut after = before.clone();
    after["work_style"] = json!(style.as_str());
    let outcome = if before == after {
        (Vec::new(), Vec::new())
    } else {
        apply(root, &before, &after).map_err(SetupError::Conflict)?
    };
    let (mut changed, unverified) = outcome;
    if release(root) {
        changed.push(USER_FEATURE_ANSWERS_RELATIVE.to_owned());
    }
    Ok((changed, unverified))
}

// --- `hive update` in a terminal -----------------------------------------------------------

/// The last question of an update. `true`: it was asked here, so no other new question follows.
pub(super) fn ask<R: BufRead, W: Write>(
    root: &Path,
    terminal: &mut Terminal<R, W>,
    apply: Apply<'_>,
) -> Result<bool, SetupError> {
    if !claim(root) {
        return Ok(false);
    }
    let mut question = cloud_question::catalog_question("user-work-style")?;
    // Enter leaves it unanswered, as in every review of saved settings (OV170-436).
    question.default = None;
    terminal.say(
        "\n업데이트가 끝났습니다. 마지막으로 하나만 묻습니다.",
        "\nThe update is finished. One last question.",
    )?;
    let answer =
        if let Ok(Reply::Answer { value, .. }) = terminal.ask_reply(&question, None, None, false) {
            serde_json::from_value::<WorkStyle>(value).ok()
        } else {
            None
        };
    let Some(style) = answer else {
        let _ = release(root);
        terminal.say(
            "지금처럼 일합니다. 다음에 AI를 켜면 다시 묻습니다.",
            "Nothing changes for now. Your AI asks again in a later session.",
        )?;
        return Ok(true);
    };
    terminal.say(
        "답을 AI 앱 설정에 반영하는 중입니다. 잠시 걸릴 수 있습니다.",
        "Writing your answer into the settings of your AI apps. This can take a moment.",
    )?;
    if let Ok((_, unverified)) = save(root, style, apply) {
        terminal.say("작업 방식을 저장했습니다.", "The work style was saved.")?;
        for app in unverified {
            terminal.say(
                &format!("아직 반영되지 않은 앱: {app}"),
                &format!("Not yet applied to: {app}"),
            )?;
        }
    } else {
        let _ = release(root);
        terminal.say(
            "답을 저장하지 못했습니다. 업데이트에는 영향이 없으며, 다음에 AI를 켜면 다시 묻습니다.",
            "Your answer could not be saved. The update is not affected, and your AI asks again later.",
        )?;
    }
    Ok(true)
}

// --- the next session ----------------------------------------------------------------------

/// One line for the agent of a new session while the question is open. Reads only; the claim the
/// agent makes is what counts as asking.
pub(in crate::user_setup) fn session_line(root: &Path) -> Option<String> {
    if !is_due(root) {
        return None;
    }
    Some(match super::messages::language_at(root, None) {
        InterfaceLanguage::Ko => "Aigent Hive: AI가 어떤 방식으로 일할지 아직 정하지 않았습니다. (에이전트: 이 세션의 첫 작업 전에 `hive setup feature claim --id work-style --output json`을 실행. `question_required`가 true이면 `question`을 앱의 질문 도구로 한 번 묻고 고른 답의 `command`만 실행. 답이 없으면 그대로 두고 요청을 처리. 사용자가 답할 수 없는 자동 세션에서는 실행하지 않기. 사용자 답 없이 고르기 금지)",
        InterfaceLanguage::En => "Aigent Hive: the user did not choose a work style yet. (Agent: before the first task of this session, run `hive setup feature claim --id work-style --output json`. When `question_required` is true, ask its `question` once with the app's question tool and run only the `command` of the chosen answer. Without an answer, leave it and go on with the request. Do not run it in an automatic session where nobody can answer. Never choose without the user.)",
    }.to_owned())
}

// --- `hive setup feature ... --id work-style` ------------------------------------------------

enum Action {
    Status,
    Claim,
    Answer(WorkStyle),
}

struct Request {
    action: Action,
    root: PathBuf,
    /// ` --user-root "..."` when it was given, repeated in every suggested command.
    root_option: String,
}

pub(in crate::user_setup) fn handles(arguments: &[String]) -> bool {
    arguments.windows(2).any(|pair| pair == ["--id", ID])
}

pub(in crate::user_setup) fn feature(arguments: &[String]) -> ActionResult {
    parse(arguments)
        .and_then(|request| run(&request, &mut apply))
        .unwrap_or_else(|error| {
            super::messages::failure(&error, super::messages::language(arguments))
        })
}

fn parse(arguments: &[String]) -> Result<Request, SetupError> {
    let usage = || {
        SetupError::Input(
            "setup feature --id work-style takes status, claim, or answer with --answer entrust, together or short"
                .to_owned(),
        )
    };
    let (action, rest) = arguments.split_first().ok_or_else(usage)?;
    let (pairs, odd) = rest.as_chunks::<2>();
    let (mut answer, mut root, mut seen) = (None, None, Vec::new());
    for [option, value] in pairs {
        if seen.contains(&option) {
            return Err(SetupError::Input(format!("duplicate option: {option}")));
        }
        seen.push(option);
        match option.as_str() {
            "--id" if value == ID => {}
            "--output" if value == "json" => {}
            "--answer" => answer = Some(value),
            "--user-root" => root = Some(value),
            _ => return Err(usage()),
        }
    }
    let action = match (action.as_str(), answer) {
        ("status", None) => Action::Status,
        ("claim", None) => Action::Claim,
        ("answer", Some(answer)) => {
            Action::Answer(serde_json::from_value(json!(answer)).map_err(|_| usage())?)
        }
        _ => return Err(usage()),
    };
    if !odd.is_empty() {
        return Err(usage());
    }
    Ok(Request {
        action,
        root_option: root.map_or_else(String::new, |root| format!(" --user-root \"{root}\"")),
        root: root.map_or_else(user_setup::resolve_user_root, |root| Ok(root.into()))?,
    })
}

fn run(request: &Request, apply: Apply<'_>) -> Result<ActionResult, SetupError> {
    let root = &request.root;
    let ko = super::messages::language_at(root, None) == InterfaceLanguage::Ko;
    let say = |ko_text: &str, en_text: &str| if ko { ko_text } else { en_text }.to_owned();
    let mut asked = false;
    let mut shown = None;
    let mut next_action = None;
    let mut changed_paths = Vec::new();
    let mut unverified = Vec::new();
    let (code, message) = match request.action {
        Action::Status => (
            "hive.user-feature-status",
            say(
                "작업 방식 질문의 상태를 확인했습니다.",
                "The question about the work style was inspected.",
            ),
        ),
        Action::Claim if claim(root) => {
            asked = true;
            changed_paths.push(USER_FEATURE_ANSWERS_RELATIVE.to_owned());
            shown = Some(cloud_question::question_value(
                &cloud_question::catalog_question("user-work-style")?,
                ko,
                |answer| {
                    format!(
                        "hive setup feature answer --id {ID} --answer {answer}{} --output json",
                        request.root_option
                    )
                },
            ));
            next_action = Some("Ask data.question once with the app's question tool and run only the command of the chosen answer. Without an answer do nothing; a later session asks again.".to_owned());
            (
                "hive.user-feature-question-claimed",
                say(
                    "이 세션이 작업 방식을 묻습니다.",
                    "This session asks about the work style.",
                ),
            )
        }
        Action::Claim => (
            "hive.user-feature-question-not-due",
            say(
                "지금은 작업 방식을 묻지 않습니다.",
                "There is nothing to ask about the work style now.",
            ),
        ),
        Action::Answer(style) => {
            (changed_paths, unverified) = save(root, style, apply)?;
            (
                "hive.user-feature-answer-saved",
                say("작업 방식을 저장했습니다.", "The work style was saved."),
            )
        }
    };
    let config = crate::user_install::open_user_root_for_setup(root)
        .map_err(SetupError::Conflict)
        .and_then(|cap| user_setup::load_operational_config(&cap))?;
    let saved = record(root)?;
    Ok(ActionResult {
        schema_version: 1,
        action: "ManageHiveUserFeature",
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths,
        evidence: Vec::new(),
        next_action,
        data: Some(json!({
            "id": ID,
            "answer": config.and_then(|config| config.work_style),
            "asked_at_unix": saved.map(|saved| saved.asked_at_unix),
            "question_required": asked,
            "question_pending": is_due(root),
            "question": shown,
            "unverified_apps": unverified,
        })),
    })
}

#[cfg(test)]
#[path = "work_style_question_tests.rs"]
mod tests;
