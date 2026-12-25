//! Sync without a command (OV170-275).
//!
//! Two moments start it: the beginning of a session and the end of a command that wrote
//! knowledge. Both only start a separate process and go on at once, so nothing the user does
//! waits for the cloud or fails with it. The process does one ordinary sync and writes down what
//! the user should hear; the next of the two moments says it, once.
//!
//! A change that could not be sent needs no list: the next comparison finds it again.

use super::job::{Job, Stop};
use super::record::{Auto, Connection, Problem, Records, SettingsNews};
use super::settings;
use super::sync_run::{sync, unsent, SyncOptions, SyncReport};
use crate::knowledge::lifetime::{days_from_civil, today};
use crate::upgrade::first_run::unfinished;
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_questions::{cloud_questions, cloud_shared_keys};
use hive_wiki::WikiError;
use std::path::Path;

/// The hidden command of the separate process.
pub(super) const WORKER: &str = "__auto-sync";
/// A session that wrote while another one was syncing gets this many more rounds.
const ROUNDS: usize = 3;
/// A question nobody answered is mentioned again after this many days.
const REPEAT_DAYS: i64 = 7;

/// At a session start: what the last syncs left to say, and a new sync in the background.
/// Without a connection this looks for one file and does nothing else.
pub(crate) fn session_start(user_root: &Path) -> Option<String> {
    let records = Records::new(user_root);
    // While an upgrade still converts something the news waits too: its questions lead to
    // commands that would change what is being converted (OV170-284).
    if !records.connected() || unfinished(user_root) {
        return None;
    }
    let words = announce(&records, crate::human_output::language(), &today());
    start(user_root);
    words
}

/// After a command that wrote knowledge: the same as at a session start.
pub(crate) fn after_write(user_root: &Path) -> Option<String> {
    session_start(user_root)
}

/// Start the separate process. A failure is quiet: the next moment tries again.
pub(super) fn start(user_root: &Path) {
    let records = Records::new(user_root);
    if !records.connected() || records.auto_off() || unfinished(user_root) {
        return;
    }
    // Written first, so a sync that runs right now goes round again for this change.
    records.ask_for_sync();
    if let Ok(program) = std::env::current_exe() {
        let _ = spawn(&program, user_root);
    }
}

/// The process must not hold the output of a hook open: the host would wait for it. Windows
/// hands every inheritable handle to a child unless that is turned off, which the standard
/// library cannot do yet.
#[cfg(windows)]
fn spawn(program: &Path, user_root: &Path) -> Result<(), String> {
    use winsafe::{co, CreateProcess, STARTUPINFO};
    let program = program.to_str().ok_or("program path")?;
    let root = user_root.to_str().ok_or("user root path")?;
    // A closing backslash would escape the quote after it.
    let end = root.len() - root.trim_end_matches('\\').len();
    let line = format!(
        "\"{program}\" knowledge cloud {WORKER} --user-root \"{root}{}\"",
        "\\".repeat(end)
    );
    CreateProcess(
        Some(program),
        Some(&line),
        None,
        None,
        false,
        co::CREATE::NO_WINDOW,
        &[],
        // Another folder would be locked while the process runs.
        Some(root),
        &mut STARTUPINFO::default(),
    )
    .map(drop)
    .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn spawn(program: &Path, user_root: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new(program)
        .args(["knowledge", "cloud", WORKER, "--user-root"])
        .arg(user_root)
        .current_dir(user_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Closing the terminal of the session does not end it.
        .process_group(0)
        .spawn()
        .map(drop)
        .map_err(|error| error.to_string())
}

/// The work of the separate process. It never asks and never reports: another sync at work, a
/// connection that ended meanwhile and every failure just end it.
pub(super) fn work(job: &mut Job<'_>) {
    // Lets a test prove that a hook does not wait for this process.
    #[cfg(debug_assertions)]
    if let Some(time) = std::env::var("HIVE_TEST_CLOUD_DELAY_MS")
        .ok()
        .and_then(|time| time.parse().ok())
    {
        job.world.wait(std::time::Duration::from_millis(time));
    }
    for _ in 0..ROUNDS {
        let Ok(Some(lock)) = job.records.lock() else {
            // The one at work sees the request when it is done.
            return;
        };
        job.records.take_request();
        // An upgrade that still converts something syncs nothing yet (OV170-284).
        if job.records.auto_off() || unfinished(job.user_root) {
            return;
        }
        let Ok(Some(cloud)) = job.saved() else {
            return;
        };
        let Some(mut connection) = job
            .records
            .connection()
            .filter(|known| known.is_for(&cloud))
        else {
            return;
        };
        if sync(job, &mut connection, &cloud, &SyncOptions::default()).is_err() {
            return;
        }
        drop(lock);
        if !job.records.sync_requested() {
            return;
        }
    }
}

/// Write down what one sync means for later: changes that wait, questions and problems. Runs
/// under the lock of that sync. A failure here must not turn a good sync into a bad one.
pub(super) fn remember(
    job: &Job<'_>,
    connection: &mut Connection,
    cloud: &CloudWikiPreferences,
    result: &mut Result<SyncReport, Stop>,
) {
    let mut auto = job.records.auto();
    let problems = match result {
        Ok(report) => {
            if let Err(error) = note_questions(job, cloud, &mut auto, &report.written) {
                report.notices.push(error.to_string());
            }
            report.questions = auto.questions.len();
            report.settings_waiting = auto.settings.as_ref().map_or(0, |news| news.count);
            report.problems.clone()
        }
        Err(stop) => {
            if let Ok(waiting) = unsent(job, cloud) {
                connection.waiting = waiting;
                let _ = job.records.save_connection(connection);
            }
            match stop {
                // Another command was writing; the next sync does it.
                Stop::Local(error) if error.is_lock_timeout() => return,
                Stop::Local(error) => {
                    let text = job.say(
                        "이 컴퓨터의 지식을 읽거나 쓰지 못해 맞추지 못했습니다.",
                        "Hive could not read or write the knowledge on this computer.",
                    );
                    vec![("hive.cloud-local-problem", format!("{text} ({error})"))]
                }
                Stop::Failed { code, text } => vec![(*code, text.clone())],
                Stop::Next { code, text, .. } => {
                    let command = job.command("sync", &[]);
                    let next = if job.language == InterfaceLanguage::Ko {
                        format!("이어서 하려면 `{command}`를 실행하고 안내를 따르세요.")
                    } else {
                        format!("To go on, run `{command}` and follow its result.")
                    };
                    vec![(*code, format!("{text}\n{next}"))]
                }
            }
        }
    };
    note_problems(&mut auto, &problems, &job.today);
    let _ = job.records.save_auto(&auto);
}

/// Keep one entry per open question, with the day it was last mentioned.
pub(super) fn note_questions(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    auto: &mut Auto,
    written: &[String],
) -> Result<(), WikiError> {
    let state = job.records.state(cloud);
    auto.arrived.extend(
        written
            .iter()
            .filter(|path| path.contains("/Claims/"))
            .cloned(),
    );
    let (offer, mut open) = settings::waiting(job, cloud);
    let known = auto.settings.take();
    auto.settings = offer.map(|offer| SettingsNews {
        told_on: known
            .filter(|known| known.id == offer.id)
            .and_then(|known| known.told_on),
        id: offer.id,
        count: offer.count,
    });
    if !state.conflicts.is_empty() || !auto.arrived.is_empty() {
        auto.arrived = cloud_shared_keys(job.user_root, &auto.arrived)?;
        open.extend(cloud_questions(job.user_root, &state, &auto.arrived)?);
    }
    let known = std::mem::take(&mut auto.questions);
    auto.questions = open
        .into_iter()
        .map(|question| {
            let told = known.get(&question.id).cloned().flatten();
            (question.id, told)
        })
        .collect();
    Ok(())
}

/// A problem is said once while it lasts, and not twice on one day when it comes and goes.
fn note_problems(auto: &mut Auto, now: &[(&str, String)], today: &str) {
    auto.problems.retain(|code, problem| {
        problem.over = !now.iter().any(|(present, _)| present == code);
        !problem.over || problem.told_on.as_deref() == Some(today)
    });
    for (code, text) in now {
        auto.problems
            .entry((*code).to_owned())
            .or_insert_with(|| Problem {
                text: String::new(),
                told_on: None,
                over: false,
            })
            .text
            .clone_from(text);
    }
}

/// Everything that is new to the user, in one text. Marks it as said. While a sync is at work
/// the next moment says it.
pub(super) fn announce(
    records: &Records,
    language: InterfaceLanguage,
    today: &str,
) -> Option<String> {
    let mut auto = records.auto();
    let due = |told: Option<&String>| {
        told.is_none_or(|told| {
            let days = |day: &str| days_from_civil(day).unwrap_or(0);
            days(today) - days(told) >= REPEAT_DAYS
        })
    };
    let news = auto.problems.values().any(Problem::is_new)
        || auto.questions.values().any(|told| due(told.as_ref()))
        || auto
            .settings
            .as_ref()
            .is_some_and(|news| due(news.told_on.as_ref()));
    if !news {
        return None;
    }
    let _lock = records.lock().ok()??;
    // Read again: a sync may have ended in between.
    auto = records.auto();
    let ko = language == InterfaceLanguage::Ko;
    let mut lines = Vec::new();
    for problem in auto
        .problems
        .values_mut()
        .filter(|problem| problem.is_new())
    {
        lines.push(problem.text.clone());
        problem.told_on = Some(today.to_owned());
    }
    let waiting = records.connection().map_or(0, |known| known.waiting);
    if !lines.is_empty() && waiting > 0 {
        lines.push(if ko {
            format!("동기화 대기 {waiting}개. 다음 기회에 Hive가 알아서 다시 시도합니다.")
        } else {
            format!("Waiting to sync: {waiting}. Hive tries again by itself at the next chance.")
        });
    }
    if auto.questions.values().any(|told| due(told.as_ref())) {
        let count = auto.questions.len();
        lines.push(if ko {
            format!("두 컴퓨터에서 서로 다르게 바뀐 Hive 지식이나 설정이 {count}개 있어 사용자의 선택이 필요합니다. 지금은 두 내용 모두 안전하게 남아 있습니다. (에이전트: 사용자의 요청을 먼저 처리하고, 그 턴 끝에 `hive knowledge cloud conflicts --output json`을 실행해 나온 질문을 선택형으로 한 번 묻고 고른 답의 명령을 실행. 사용자 답 없이 고르기 금지)")
        } else {
            format!("{count} pieces of Hive knowledge or settings were changed differently on two computers and need the user's choice. Both versions are safe for now. (Agent: finish the user's request first; at the end of that turn run `hive knowledge cloud conflicts --output json`, ask its question once as a choice question, then run the command of the chosen answer. Never choose without the user.)")
        });
        for told in auto.questions.values_mut() {
            *told = Some(today.to_owned());
        }
    }
    if let Some(news) = auto
        .settings
        .as_mut()
        .filter(|news| due(news.told_on.as_ref()))
    {
        let count = news.count;
        lines.push(if ko {
            format!("다른 컴퓨터의 Hive 설정 {count}개를 이 컴퓨터에도 적용할 수 있습니다. 아직 바뀐 것은 없습니다. (에이전트: 사용자의 요청을 먼저 처리하고, 그 턴 끝에 `hive knowledge cloud settings --output json`을 실행해 나온 질문을 선택형으로 한 번 묻고 고른 답의 명령을 실행. 사용자 답 없이 적용 금지)")
        } else {
            format!("{count} Hive settings of another computer can be used here too. Nothing changed yet. (Agent: finish the user's request first; at the end of that turn run `hive knowledge cloud settings --output json`, ask its question once as a choice question, then run the command of the chosen answer. Never apply without the user.)")
        });
        news.told_on = Some(today.to_owned());
    }
    records.save_auto(&auto).ok()?;
    (!lines.is_empty()).then(|| {
        let name = if ko {
            "Aigent Hive 클라우드 동기화"
        } else {
            "Aigent Hive cloud sync"
        };
        format!("{name} · {}", lines.join("\n"))
    })
}

/// The user read the result of a command, so nothing of it is news any more.
pub(super) fn told(job: &Job<'_>) {
    let mut auto = job.records.auto();
    for problem in auto.problems.values_mut().filter(|problem| !problem.over) {
        problem.told_on = Some(job.today.clone());
    }
    if let Some(news) = &mut auto.settings {
        news.told_on = Some(job.today.clone());
    }
    let _ = job.records.save_auto(&auto);
}
