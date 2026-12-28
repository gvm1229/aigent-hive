//! The one question whether Hive knowledge should also be kept in a cloud (OV170-284).
//!
//! It is asked once: at the end of `hive update` in a terminal, in the first setup, or by the
//! agent of the next session through `hive setup feature claim --id cloud-copy`. Only "decide
//! later" brings it back, once, after the next upgrade. Being asked is written down before the
//! question appears, so a closed terminal or a second session never repeats it.
//!
//! Nothing here may turn a finished update into a failed one: an unreadable record, a busy lock
//! or a cloud that does not answer means no question or a short notice.
//!
//! The setup lock is held only while the record is read and written, never while a person or a
//! cloud answers. The state is read again under the lock afterwards.

use super::terminal::{Reply, Terminal};
use super::{catalog, messages, update, work_style_question};
use crate::project_upgrade::is_older_package;
use crate::user_install::setup_lock;
use crate::user_setup::{
    self, CloudCopyAnswer, CloudCopyQuestion, InterfaceLanguage, SetupError, UserFeatureAnswers,
    USER_FEATURE_ANSWERS_RELATIVE,
};
use crate::{knowledge, ActionResult};
use hive_core::setup::Question;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const ID: &str = "cloud-copy";
const PACKAGE: &str = env!("HIVE_PACKAGE_VERSION");
/// The first time and once more after "decide later".
const MOST_TIMES: u32 = 2;
/// Whoever holds the lock longer is installing; the next session asks then.
const ASK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

/// Whether this package may put the question to the user, judged by what is written down.
fn is_open(record: Option<&CloudCopyQuestion>, package: &str) -> bool {
    record.is_none_or(|record| {
        record.answer == Some(CloudCopyAnswer::Later)
            && record.times_asked < MOST_TIMES
            && is_older_package(&record.asked_in, package)
    })
}

fn record(root: &Path) -> Result<Option<CloudCopyQuestion>, SetupError> {
    let cap = crate::user_install::open_user_root_for_setup(root).map_err(SetupError::Conflict)?;
    Ok(user_setup::load_feature_answers(&cap)?.1.cloud_copy)
}

/// Whether the question would be asked now. Reads only; anything unreadable means no.
fn is_due(root: &Path, package: &str) -> bool {
    // One new question at a time: the work style comes first (OV170-437).
    !work_style_question::is_open(root)
        && record(root).is_ok_and(|record| is_open(record.as_ref(), package))
        && knowledge::cloud_copy_possible(root)
        && !crate::upgrade::first_run::unfinished(root)
}

/// Change the record under the setup lock. `edit` returns `false` to leave it as it is.
fn change(
    root: &Path,
    wait: Duration,
    edit: impl FnOnce(&mut Option<CloudCopyQuestion>) -> bool,
) -> Result<bool, SetupError> {
    let cap = crate::user_install::open_user_root_for_setup(root).map_err(SetupError::Conflict)?;
    let _hold = setup_lock::hold(&cap, wait).map_err(SetupError::Conflict)?;
    let (existing, mut answers): (_, UserFeatureAnswers) = user_setup::load_feature_answers(&cap)?;
    if !edit(&mut answers.cloud_copy) {
        return Ok(false);
    }
    user_setup::feature_answers_to_v2(&mut answers);
    user_setup::save_feature_answers(&cap, existing.as_deref(), &answers)?;
    Ok(true)
}

/// Write down that the question is being asked now. `false`: it is not due, another session
/// was faster, or this cannot be written, so nobody may ask.
fn claim(root: &Path, package: &str) -> bool {
    is_due(root, package)
        && change(root, ASK_WAIT, |record| {
            if !is_open(record.as_ref(), package) {
                return false;
            }
            *record = Some(CloudCopyQuestion {
                times_asked: record.as_ref().map_or(0, |known| known.times_asked) + 1,
                asked_in: package.to_owned(),
                answer: record.as_ref().and_then(|known| known.answer),
                answered_at_unix: record.as_ref().and_then(|known| known.answered_at_unix),
            });
            true
        })
        .unwrap_or(false)
}

pub(super) fn save(root: &Path, answer: CloudCopyAnswer, package: &str) -> Result<(), SetupError> {
    let now = user_setup::feature_now_unix()?;
    change(root, setup_lock::WAIT, |record| {
        *record = Some(CloudCopyQuestion {
            times_asked: record.as_ref().map_or(1, |known| known.times_asked.max(1)),
            asked_in: record
                .as_ref()
                .map_or_else(|| package.to_owned(), |known| known.asked_in.clone()),
            answer: Some(answer),
            answered_at_unix: Some(now),
        });
        true
    })
    .map(drop)
}

pub(super) fn save_from_setup(root: &Path, answer: &Value) -> Result<(), SetupError> {
    let answer = serde_json::from_value(answer.clone())
        .map_err(|_| SetupError::Internal("unknown answer about a cloud copy".to_owned()))?;
    save(root, answer, PACKAGE)
}

/// Whether the first setup still has to ask.
pub(super) fn unanswered(root: &Path) -> bool {
    record(root).is_ok_and(|record| record.is_none())
}

/// The connection was ended by the user. A question that was never asked is answered with that.
pub(in crate::user_setup) fn ended(root: &Path) {
    let Ok(now) = user_setup::feature_now_unix() else {
        return;
    };
    let _ = change(root, ASK_WAIT, |record| {
        if record.is_some() {
            return false;
        }
        *record = Some(CloudCopyQuestion {
            times_asked: 0,
            asked_in: PACKAGE.to_owned(),
            answer: Some(CloudCopyAnswer::Local),
            answered_at_unix: Some(now),
        });
        true
    });
}

pub(super) fn catalog_question(id: &str) -> Result<Question, SetupError> {
    catalog()?
        .questions
        .into_iter()
        .find(|question| question.id == id)
        .ok_or_else(|| SetupError::Internal(format!("missing setup question {id}")))
}

/// The question as it fits this user: whoever has Hive on one computer only is not offered the
/// connection of another one.
pub(super) fn question(only_computer: bool) -> Result<Question, SetupError> {
    let mut question = catalog_question("user-cloud-copy")?;
    if only_computer {
        question
            .options
            .retain(|option| option.value != "other-computer");
    }
    Ok(question)
}

fn question_for(root: &Path) -> Result<Question, SetupError> {
    question(knowledge::join_answer(root) == Some(knowledge::JoinAnswer::First))
}

/// The question about the service that follows an answer. `None`: the answer needs none.
fn service_question(answer: CloudCopyAnswer) -> Result<Option<Question>, SetupError> {
    match answer {
        CloudCopyAnswer::New => catalog_question("user-cloud-new-service").map(Some),
        CloudCopyAnswer::OtherComputer => catalog_question("user-cloud-service").map(Some),
        CloudCopyAnswer::Local | CloudCopyAnswer::Later => Ok(None),
    }
}

/// The command a service choice leads to.
fn service_command(answer: CloudCopyAnswer, service: &str) -> String {
    if answer == CloudCopyAnswer::OtherComputer {
        format!("hive setup --join {service}")
    } else {
        format!("hive knowledge cloud connect --provider {service}")
    }
}

// --- `hive update` in a terminal -----------------------------------------------------------

/// Starts the connection: the root, the answer and the service. Returns the screen to show and
/// whether the connection went on as planned.
type Start<'a> = &'a mut dyn FnMut(&Path, CloudCopyAnswer, &str) -> (bool, String);

fn start(root: &Path, answer: CloudCopyAnswer, service: &str) -> (bool, String) {
    knowledge::start_cloud_copy(root, service, answer == CloudCopyAnswer::OtherComputer)
}

/// The last step of `hive update`, with at most one new question: everything else is finished, reported and unlocked, and the
/// exit code is decided. So neither an error nor a panic in here can change the update.
pub(in crate::user_setup) fn after_update(arguments: &[String]) {
    let Some(root) = update::terminal_root(arguments) else {
        return;
    };
    let _ = std::panic::catch_unwind(|| {
        let mut terminal = Terminal {
            reader: io::stdin().lock(),
            writer: crate::console::stderr(),
            language: messages::language_at(&root, None),
        };
        if let Ok(false) =
            work_style_question::ask(&root, &mut terminal, &mut work_style_question::apply)
        {
            let _ = ask(&root, PACKAGE, &mut terminal, &mut start);
        }
    });
}

fn ask<R: BufRead, W: Write>(
    root: &Path,
    package: &str,
    terminal: &mut Terminal<R, W>,
    start: Start<'_>,
) -> Result<(), SetupError> {
    if !claim(root, package) {
        return Ok(());
    }
    terminal.say(
        "\n업데이트가 끝났습니다. 마지막으로 하나만 묻습니다.",
        "\nThe update is finished. One last question.",
    )?;
    let Reply::Answer { value, .. } =
        terminal.ask_reply(&question_for(root)?, None, None, false)?
    else {
        return suggest(
            terminal,
            "답이 없어 Hive 지식은 지금처럼 이 컴퓨터에만 보관합니다. 다시 묻지 않습니다. 나중에 쓰려면 이 명령을 실행하세요.",
            "Without an answer your Hive knowledge stays on this computer only, as before. Hive does not ask again. To start later, run this command.",
            &service_command(CloudCopyAnswer::New, "neon"),
        );
    };
    let answer: CloudCopyAnswer = serde_json::from_value(value)
        .map_err(|_| SetupError::Internal("unknown answer about a cloud copy".to_owned()))?;
    if save(root, answer, package).is_err() {
        // It was asked, so it stays unanswered and is not repeated.
        terminal.say(
            "답을 저장하지 못했습니다. 업데이트에는 영향이 없습니다.",
            "Your answer could not be saved. The update is not affected.",
        )?;
    }
    match answer {
        CloudCopyAnswer::Local => terminal.say(
            "지금처럼 이 컴퓨터에만 보관합니다. 다시 묻지 않습니다.",
            "Your knowledge stays on this computer only. Hive does not ask again.",
        ),
        CloudCopyAnswer::Later => {
            terminal.say("지금은 바꾸는 것이 없습니다.", "Nothing changes for now.")
        }
        CloudCopyAnswer::New | CloudCopyAnswer::OtherComputer => {
            connect(root, answer, terminal, start)
        }
    }
}

#[cfg(test)]
pub(in crate::user_setup) fn in_a_terminal(
    root: &Path,
    language: InterfaceLanguage,
    input: &str,
    start: &mut dyn FnMut(bool, &str) -> (bool, String),
) -> String {
    let mut terminal = Terminal {
        reader: io::Cursor::new(input.as_bytes().to_vec()),
        writer: Vec::new(),
        language,
    };
    let mut start =
        |_: &Path, answer, service: &str| start(answer == CloudCopyAnswer::OtherComputer, service);
    ask(root, PACKAGE, &mut terminal, &mut start).expect("the question never fails");
    String::from_utf8(terminal.writer).expect("UTF-8")
}

/// Ask for the service and take the first steps of the connection. Every end is a good end for
/// the command that asked; what is left to do is named.
fn connect<R: BufRead, W: Write>(
    root: &Path,
    answer: CloudCopyAnswer,
    terminal: &mut Terminal<R, W>,
    start: Start<'_>,
) -> Result<(), SetupError> {
    let Some(question) = service_question(answer)? else {
        return Ok(());
    };
    let Reply::Answer { value, .. } = terminal.ask_reply(&question, None, None, false)? else {
        return suggest(
            terminal,
            "연결은 시작하지 않았습니다. 원할 때 이 명령을 실행하세요.",
            "No connection was started. Run this command whenever you want.",
            &service_command(answer, "neon"),
        );
    };
    let service = value.as_str().unwrap_or("neon");
    terminal.say(
        "서비스에 연결하는 중입니다. 잠시 걸릴 수 있습니다.",
        "Reaching the service. This can take a moment.",
    )?;
    let (went_on, screen) = start(root, answer, service);
    print(terminal, &format!("\n{screen}"))?;
    if went_on {
        return Ok(());
    }
    suggest(
        terminal,
        "클라우드 연결만 아직 되지 않았습니다. Hive와 이 컴퓨터의 지식은 정상입니다. 나중에 이 명령으로 이어서 할 수 있습니다.",
        "Only the cloud connection is not done yet. Hive and the knowledge on this computer are fine. You can go on later with this command.",
        &service_command(answer, service),
    )
}

/// Unwrapped, so a command or an address in it can be copied.
fn print<R, W: Write>(terminal: &mut Terminal<R, W>, text: &str) -> Result<(), SetupError> {
    writeln!(terminal.writer, "{text}").map_err(|error| SetupError::Internal(error.to_string()))
}

fn suggest<R: BufRead, W: Write>(
    terminal: &mut Terminal<R, W>,
    ko: &str,
    en: &str,
    command: &str,
) -> Result<(), SetupError> {
    terminal.say(ko, en)?;
    print(terminal, &format!("  {command}"))
}

/// After a first setup in a terminal whose answer was a new cloud copy: go on with it.
pub(in crate::user_setup) fn after_setup(root: &Path, language: InterfaceLanguage) {
    let wanted = record(root)
        .ok()
        .flatten()
        .is_some_and(|record| record.answer == Some(CloudCopyAnswer::New));
    if wanted && knowledge::cloud_copy_possible(root) {
        let mut terminal = Terminal {
            reader: io::stdin().lock(),
            writer: crate::console::stderr(),
            language,
        };
        let _ = connect(root, CloudCopyAnswer::New, &mut terminal, &mut start);
    }
}

// --- the next session ----------------------------------------------------------------------

/// One line for the agent of a new session while the question is open. Reads only; the claim
/// the agent makes is what counts as asking.
pub(in crate::user_setup) fn session_line(root: &Path) -> Option<String> {
    if !is_due(root, PACKAGE) {
        return None;
    }
    Some(match messages::language_at(root, None) {
        InterfaceLanguage::Ko => "Aigent Hive: 지식을 클라우드에도 보관할지 아직 묻지 않았습니다. (에이전트: 사용자의 요청을 먼저 처리하고, 그 턴 끝에 `hive setup feature claim --id cloud-copy --output json`을 실행. `question_required`가 true이면 `question`을 선택형으로 한 번 묻고 고른 답의 `command`만 실행. 사용자가 답할 수 없는 자동 세션에서는 실행하지 않기. 사용자 답 없이 고르기 금지)",
        InterfaceLanguage::En => "Aigent Hive: the user was not asked yet whether to keep a cloud copy of the knowledge. (Agent: finish the user's request first; at the end of that turn run `hive setup feature claim --id cloud-copy --output json`. When `question_required` is true, ask its `question` once as a choice question and run only the `command` of the chosen answer. Do not run it in an automatic session where nobody can answer. Never choose without the user.)",
    }.to_owned())
}

// --- `hive setup feature ... --id cloud-copy` ------------------------------------------------

enum Action {
    Status,
    Claim,
    Answer(CloudCopyAnswer),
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
        .and_then(|request| run(&request, PACKAGE))
        .unwrap_or_else(|error| messages::failure(&error, messages::language(arguments)))
}

fn parse(arguments: &[String]) -> Result<Request, SetupError> {
    let usage = || {
        SetupError::Input(
            "setup feature --id cloud-copy takes status, claim, or answer with --answer local, new, other-computer or later"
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

fn run(request: &Request, package: &str) -> Result<ActionResult, SetupError> {
    let root = &request.root;
    let ko = messages::language_at(root, None) == InterfaceLanguage::Ko;
    let say = |ko_text: &str, en_text: &str| if ko { ko_text } else { en_text }.to_owned();
    let mut asked = false;
    let mut shown = None;
    let mut next_action = None;
    let (code, message) = match request.action {
        Action::Status => (
            "hive.user-feature-status",
            say(
                "클라우드 보관 질문의 상태를 확인했습니다.",
                "The question about a cloud copy was inspected.",
            ),
        ),
        Action::Claim if claim(root, package) => {
            asked = true;
            shown = Some(question_value(&question_for(root)?, ko, |answer| {
                format!(
                    "hive setup feature answer --id {ID} --answer {answer}{} --output json",
                    request.root_option
                )
            }));
            (
                "hive.user-feature-question-claimed",
                say(
                    "이 세션이 클라우드 보관 여부를 한 번 묻습니다.",
                    "This session asks once about a cloud copy.",
                ),
            )
        }
        Action::Claim => (
            "hive.user-feature-question-not-due",
            say(
                "지금은 클라우드 보관 여부를 묻지 않습니다.",
                "There is nothing to ask about a cloud copy now.",
            ),
        ),
        Action::Answer(answer) => {
            save(root, answer, package)?;
            if let Some(question) = service_question(answer)? {
                shown = Some(question_value(&question, ko, |service| {
                    format!(
                        "{}{} --output json",
                        service_command(answer, service),
                        request.root_option
                    )
                }));
                next_action = Some("Ask data.question once as a choice question, run the command of the chosen service, then follow the cloud reference of the knowledge-manage Skill.".to_owned());
            }
            (
                "hive.user-feature-answer-saved",
                say(
                    "클라우드 보관에 대한 답을 저장했습니다.",
                    "The answer about a cloud copy was saved.",
                ),
            )
        }
    };
    let changed = asked || matches!(request.action, Action::Answer(_));
    let saved = record(root)?;
    Ok(ActionResult {
        schema_version: 1,
        action: "ManageHiveUserFeature",
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths: changed
            .then(|| USER_FEATURE_ANSWERS_RELATIVE.to_owned())
            .into_iter()
            .collect(),
        evidence: Vec::new(),
        next_action,
        data: Some(json!({
            "id": ID,
            "answer": saved.as_ref().and_then(|saved| saved.answer),
            "times_asked": saved.as_ref().map_or(0, |saved| saved.times_asked),
            "question_required": asked,
            "question_pending": is_due(root, package),
            "question": shown,
        })),
    })
}

/// A question an agent can pass on as it is, with the command of every answer.
pub(super) fn question_value(
    question: &Question,
    ko: bool,
    command: impl Fn(&str) -> String,
) -> Value {
    let choices: Vec<_> = question
        .options
        .iter()
        .map(|option| {
            json!({
                "id": option.value,
                "label": option.label.get(ko),
                "default": question.default.as_ref().and_then(Value::as_str) == Some(option.value.as_str()),
                "command": command(&option.value),
            })
        })
        .collect();
    json!({
        "prompt": question.prompt.get(ko),
        "help": question.help.get(ko),
        "choices": choices,
    })
}

#[cfg(test)]
#[path = "cloud_question_tests.rs"]
mod tests;
