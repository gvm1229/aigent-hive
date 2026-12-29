//! Compute which open work can start now, before a session rests (OV170-466).
//!
//! A session once reported "nothing is ready" from memory and idled for hours while an answer was
//! pending. So the agent does not judge here: every open item is ready unless the record names a
//! condition for it, and this command checks each condition itself. It writes nothing and stops
//! nothing.

use super::{failure_result, required, AdapterError};
use crate::user_setup::InterfaceLanguage;
use crate::{emit_action_result, ActionResult};
use hive_core::overclock::parse_utc;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const USAGE: &str = "\
Compute which open work can start now.

USAGE:
    hive run open-work --plan <file or folder> --record <file>
        [--output json]

--plan names one Markdown file, or a folder whose .md files are read.
Open items are its `- [ ]` lines. The id is the [ID] at the start, or
the whole line without one.
Every open item is ready unless --record, a file you write, names what
it waits for:
    - <id>: waits <condition>, <condition> | <note>
    - question <name>: <a question the user has not answered yet>
    - stop <id>: <the user's words on when to stop and ask> (not read)
A condition is one of these. Hive checks each one now:
    <id>            another open item
    pr:<number>     a pull request that is still open (gh)
    tag:<name>      a Git tag that is not on the remote yet
    question:<name> a question line in this record
    until:<time>    a UTC time at most 2 hours ahead, such as
                    2026-01-31T09:30:00Z, for a job Hive cannot see
Anything else, and a condition that is over, leaves the item ready.
Add a line for work you put off that no plan names, with an id of your
own. The answer also counts the done items of the plan.
Exit 0: nothing is ready. Exit 5: something is ready, or a
condition could not be checked.
";

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 512;
const MAX_LISTED: usize = 20;
const MAX_WAIT_SECONDS: u64 = 2 * 3600;
const PROBE_LIMIT: Duration = Duration::from_secs(30);

/// What the outside world says about a pull request or a tag: still waited for, or why unknown.
type Probe<'a> = &'a dyn Fn(&Outside) -> Result<bool, String>;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Outside {
    PullRequest(u64),
    Tag(String),
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty() || arguments == ["--help"] {
        out!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    emit_action_result(
        &check(arguments).unwrap_or_else(|error| failure_result("CheckOpenWork", &error)),
    )
}

fn check(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let options = super::parse_options(arguments, &["--plan", "--record"])?;
    let plan = PathBuf::from(required(&options, "--plan")?);
    let record = PathBuf::from(required(&options, "--record")?);
    let mut items = Items::default();
    for file in plan_files(&plan)? {
        items.read(&read(&file)?);
    }
    let folder = if plan.is_dir() {
        plan.as_path()
    } else {
        plan.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let probe = |outside: &Outside| ask(folder, outside);
    Ok(result(&compute(&items, &read(&record)?, now, &probe)))
}

fn unreadable(path: &Path, error: &std::io::Error) -> AdapterError {
    AdapterError::Input(format!("cannot read {}: {error}", path.display()))
}

fn read(path: &Path) -> Result<String, AdapterError> {
    let size = fs::metadata(path)
        .map_err(|error| unreadable(path, &error))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(AdapterError::Input(format!(
            "{} is larger than 4 MiB",
            path.display()
        )));
    }
    fs::read_to_string(path).map_err(|error| unreadable(path, &error))
}

fn plan_files(plan: &Path) -> Result<Vec<PathBuf>, AdapterError> {
    if !plan.is_dir() {
        return Ok(vec![plan.to_path_buf()]);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(plan).map_err(|error| unreadable(plan, &error))? {
        let path = entry.map_err(|error| unreadable(plan, &error))?.path();
        if path.is_file() && path.extension().is_some_and(|extension| extension == "md") {
            files.push(path);
        }
    }
    files.sort();
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(AdapterError::Input(format!(
            "{} must hold 1 to {MAX_FILES} .md files",
            plan.display()
        )));
    }
    Ok(files)
}

/// The check boxes of the plan files. An id that is open anywhere counts as open.
#[derive(Default)]
struct Items {
    open: BTreeSet<String>,
    done: BTreeSet<String>,
}

impl Items {
    fn read(&mut self, text: &str) {
        let mut fenced = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
            }
            if fenced {
                continue;
            }
            let Some(rest) = bullet(line) else { continue };
            if let Some(title) = rest.strip_prefix("[ ] ") {
                self.open.insert(id(title));
            } else if let Some(title) = rest.strip_prefix("[x] ").or(rest.strip_prefix("[X] ")) {
                self.done.insert(id(title));
            }
        }
    }
}

fn bullet(line: &str) -> Option<&str> {
    ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
        .map(str::trim)
}

fn id(title: &str) -> String {
    title
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        // `[text](link)` is a title that starts with a link, not an id.
        .filter(|(id, after)| !id.trim().is_empty() && !after.starts_with('('))
        .map_or(title, |(id, _)| id)
        .trim()
        .to_owned()
}

/// The record: what each item waits for, and the open questions.
#[derive(Default)]
struct Record<'a> {
    waits: BTreeMap<&'a str, Vec<&'a str>>,
    questions: BTreeSet<&'a str>,
}

impl<'a> Record<'a> {
    fn parse(text: &'a str) -> Self {
        let mut record = Self::default();
        for rest in text.lines().filter_map(|line| bullet(line.trim())) {
            if let Some((name, words)) = rest
                .strip_prefix("question ")
                .and_then(|question| question.split_once(": "))
            {
                if !words.trim().is_empty() {
                    record.questions.insert(name.trim());
                }
                continue;
            }
            // The user's stop conditions, for people and agents to read.
            if rest.starts_with("stop ") {
                continue;
            }
            // An id without brackets can hold ": " itself, so the last one before `waits` counts.
            if let Some((id, conditions)) = rest.rsplit_once(": waits ") {
                let conditions = conditions.split('|').next().unwrap_or_default();
                record.waits.entry(id.trim()).or_default().extend(
                    conditions
                        .split(", ")
                        .map(str::trim)
                        .filter(|condition| !condition.is_empty()),
                );
            } else if let Some((id, _)) = rest.split_once(": ") {
                // A reason in words only: the item is listed, and nothing holds it back.
                record.waits.entry(id.trim()).or_default();
            }
        }
        record
    }
}

/// What still holds an item back, in the order of [`Work::waiting`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Hold {
    Item,
    PullRequest,
    Tag,
    Question,
    Time,
}

#[derive(Debug, Default, Eq, PartialEq)]
struct Work {
    ready: Vec<String>,
    /// Waiting items by [`Hold`]; an item that waits for several counts once.
    waiting: [Vec<String>; 5],
    /// Items whose condition could not be checked, with the reason.
    unchecked: BTreeMap<String, String>,
    /// Check boxes of the plan: done, and all.
    plan: (usize, usize),
    /// Named conditions that hold nothing back: over, unknown or circular.
    over: BTreeMap<String, Vec<String>>,
}

fn compute(items: &Items, record: &str, now: u64, probe: Probe<'_>) -> Work {
    let record = Record::parse(record);
    // Finished work may still have a line; it is no open work.
    let open: BTreeSet<&str> = items
        .open
        .iter()
        .map(String::as_str)
        .chain(
            record
                .waits
                .keys()
                .copied()
                .filter(|id| !items.done.contains(*id)),
        )
        .collect();
    let mut answers: BTreeMap<Outside, Result<bool, String>> = BTreeMap::new();
    let done = items.done.difference(&items.open).count();
    let mut work = Work {
        plan: (done, done + items.open.len()),
        ..Work::default()
    };
    for id in &open {
        let mut hold = None;
        let mut unknown = None;
        for condition in record.waits.get(id).into_iter().flatten() {
            let state = if let Some(outside) = outside(condition) {
                answers
                    .entry(outside.clone())
                    .or_insert_with(|| probe(&outside))
                    .clone()
                    .map(|waits| {
                        waits.then_some(match outside {
                            Outside::PullRequest(_) => Hold::PullRequest,
                            Outside::Tag(_) => Hold::Tag,
                        })
                    })
            } else {
                Ok(here(id, condition, &open, &record, now))
            };
            match state {
                Ok(Some(found)) => hold = hold.or(Some(found)),
                Ok(None) => work
                    .over
                    .entry((*id).to_owned())
                    .or_default()
                    .push((*condition).to_owned()),
                Err(reason) => unknown = Some(format!("{condition}: {reason}")),
            }
        }
        match (hold, unknown) {
            (Some(hold), _) => work.waiting[hold as usize].push((*id).to_owned()),
            (None, Some(reason)) => {
                work.unchecked.insert((*id).to_owned(), reason);
            }
            (None, None) => work.ready.push((*id).to_owned()),
        }
    }
    work
}

fn outside(condition: &str) -> Option<Outside> {
    if let Some(number) = condition.strip_prefix("pr:") {
        return number.parse().ok().map(Outside::PullRequest);
    }
    condition
        .strip_prefix("tag:")
        .filter(|tag| {
            !tag.is_empty()
                && !tag.starts_with('-')
                && tag
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric() || "._-/+".contains(letter))
        })
        .map(|tag| Outside::Tag(tag.to_owned()))
}

/// A condition that needs nothing but the plan, the record and the clock.
fn here(
    id: &str,
    condition: &str,
    open: &BTreeSet<&str>,
    record: &Record<'_>,
    now: u64,
) -> Option<Hold> {
    if let Some(name) = condition.strip_prefix("question:") {
        return record.questions.contains(name).then_some(Hold::Question);
    }
    if let Some(time) = condition.strip_prefix("until:") {
        return parse_utc(time)
            .is_some_and(|until| until > now && until - now <= MAX_WAIT_SECONDS)
            .then_some(Hold::Time);
    }
    (open.contains(condition) && !leads_back(id, condition, record)).then_some(Hold::Item)
}

/// Whether `from` waits, directly or through other items, for `id`.
fn leads_back(id: &str, from: &str, record: &Record<'_>) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![from];
    while let Some(current) = next.pop() {
        if current == id {
            return true;
        }
        if seen.insert(current) {
            next.extend(record.waits.get(current).into_iter().flatten().copied());
        }
    }
    false
}

/// Ask GitHub or the Git remote. Our own child only, bounded in time and output.
fn ask(folder: &Path, outside: &Outside) -> Result<bool, String> {
    match outside {
        Outside::PullRequest(number) => {
            let mut command = Command::new("gh");
            command
                .args(["pr", "view", &number.to_string(), "--json=state"])
                .env("GH_PROMPT_DISABLED", "1")
                .env("NO_COLOR", "1");
            let text = answer(command.current_dir(folder), "gh")?;
            serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| value["state"].as_str().map(|state| state == "OPEN"))
                .ok_or_else(|| "gh returned an answer Hive cannot read".to_owned())
        }
        Outside::Tag(tag) => {
            let mut command = crate::user_install::git_command();
            command
                .args(["ls-remote", "origin"])
                .arg(format!("refs/tags/{tag}"))
                .env("GIT_TERMINAL_PROMPT", "0");
            Ok(answer(command.current_dir(folder), "git")?
                .trim()
                .is_empty())
        }
    }
}

fn answer(command: &mut Command, name: &str) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| format!("{name} is not available"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{name} output is unavailable"))?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.take(64 * 1024).read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < PROBE_LIMIT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} did not answer within 30 seconds"));
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    if status.success() {
        Ok(text)
    } else {
        Err(format!("{name} ended with {status}"))
    }
}

fn listed(ids: &[String]) -> String {
    let more = ids.len().saturating_sub(MAX_LISTED);
    let mut text = ids[..ids.len() - more].join(", ");
    if more > 0 {
        let _ = write!(text, " (+{more})");
    }
    text
}

fn result(work: &Work) -> ActionResult {
    let korean = crate::human_output::language() == InterfaceLanguage::Ko;
    let ready = work.ready.len();
    let [item, pull_request, tag, question, time] = work.waiting.each_ref().map(Vec::len);
    let unchecked = work.unchecked.len();
    let (done, all) = work.plan;
    let percent = (done * 100 + all / 2).checked_div(all).unwrap_or(100);
    // One line: the human output shows only the first.
    let mut message = if korean {
        format!("진행률 {percent}% ({done}/{all}), 준비된 일 {ready}, 기다리는 일: 다른 항목 {item}, PR {pull_request}, 태그 {tag}, 사용자의 답 {question}, 정한 시각 {time}")
    } else {
        format!("progress {percent}% ({done}/{all}), ready {ready}, waiting for: another item {item}, a pull request {pull_request}, a tag {tag}, the user's answer {question}, a set time {time}")
    };
    if ready > 0 {
        let label = if korean {
            "지금 시작할 일"
        } else {
            "Start now"
        };
        let _ = write!(message, ". {label}: {}", listed(&work.ready));
    }
    if unchecked > 0 {
        let label = if korean {
            "확인하지 못한 조건"
        } else {
            "Conditions not checked"
        };
        let reasons: Vec<String> = work
            .unchecked
            .iter()
            .map(|(id, reason)| format!("{id} ({reason})"))
            .collect();
        let _ = write!(message, ". {label}: {}", listed(&reasons));
    }
    let passed = ready == 0 && unchecked == 0;
    ActionResult {
        schema_version: 1,
        action: "CheckOpenWork",
        status: if passed {
            "success"
        } else {
            "verification-failed"
        },
        exit_code: if passed { 0 } else { 5 },
        code: if passed {
            "hive.open-work-none-ready"
        } else {
            "hive.open-work-left"
        },
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: (!passed).then(|| {
            if korean {
                "준비된 일을 시작하기. 정말 기다려야 하는 일이면 확인할 수 있는 조건을 기록에 적고 이 명령을 다시 실행"
            } else {
                "start the ready work. Where an item truly has to wait, name a condition Hive can check in the record, then run this command again"
            }
            .to_owned()
        }),
        data: Some(json!({
            "progress": {"done": done, "all": all, "percent": percent},
            "ready": work.ready,
            "waiting": {
                "item": work.waiting[0],
                "pull_request": work.waiting[1],
                "tag": work.waiting[2],
                "question": work.waiting[3],
                "time": work.waiting[4],
            },
            "unchecked": work.unchecked,
            "conditions_over_or_unknown": work.over,
        })),
    }
}

#[cfg(test)]
#[path = "open_work_tests.rs"]
mod tests;
