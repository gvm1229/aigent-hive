//! Compute which open work can start now, before a session rests (OV170-466).
//!
//! A session once reported "nothing is ready" from memory and idled for hours while an answer was
//! pending. So the agent does not judge here: every open item is ready unless the record names a
//! condition for it, and this command checks each condition itself. What it cannot read or check
//! is a failure, never a silent zero. It only remembers which plan the session named, for the check
//! at the end of each turn ([`super::keep_working`]).

use super::{failure_result, keep_working, required, AdapterError};
use crate::user_setup::InterfaceLanguage;
use crate::{emit_action_result, ActionResult};
use hive_core::overclock::parse_utc;
use outside::{unnamed_pull_requests, Outside, World};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod outside;

pub(crate) const USAGE: &str = "\
Compute which open work can start now.

USAGE:
    hive run open-work --plan <file or folder> --record <file>
        [--output json]
    hive run open-work --off --reason \"<the user's words>\"

--plan names one Markdown file, or a folder whose .md files are read.
Open items are its `- [ ]` lines. The id is the [ID] at the start, or
the whole line without one.
Every open item is ready unless --record, a file you write, names what
it waits for. The record holds these list lines and no others:
    - <id>: waits <condition>, <condition> | <note>
    - <id>: <words>                (ready: words hold nothing back)
    - question <name> since <UTC time>: <a question without an answer>
        End it with | waits <condition> while a check it rests on runs.
    - stop <id>: \"<the user's words on when to stop and ask>\"
        <id> * is every item. `after 2 problems: ` before the words sets
        how many problems it takes; without it one is enough.
    - problem <id>: <what a check or review found>
    - settled <id>: \"<the user's answer>\" (earlier problems are over)
A condition is one of these. Hive checks each one now:
    <id>            another open item
    pr:<number>     a pull request that is still open (gh)
    tag:<name>      a Git tag that is not on the remote yet
    worker:<task>   a worker slot this task still holds
    question:<name> a question line in this record
    until:<time>    a UTC time at most 2 hours ahead, such as
                    2026-01-31T09:30:00Z, for a job Hive cannot see. To
                    extend it add a second one and keep the first; a
                    third holds nothing back.
Give work you put off that no plan names a line with an id of your own.
Exit 0: nothing is ready. Exit 5: something is ready, a condition or a
line could not be checked or read, a stop condition is met and its item
waits for no open question, or the record does not name your open pull
request (pr:) or a linked worktree whose commits are on no remote (its
folder name).
In Claude Code and Codex the first call turns on the same check at the
end of each turn of this session: work left keeps the turn going, a few
rounds at most. --off ends that when the user says to stop.
HIVE_OPEN_WORK_HOOK=off turns it off everywhere.
";

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 512;
const MAX_LISTED: usize = 20;
const MAX_WORDS: usize = 160;
const MAX_WAIT_SECONDS: u64 = 2 * 3600;
/// The first time and one extension.
const MAX_TIMES: usize = 2;

/// Whether an outside condition still holds, or why nobody knows.
type Probe<'a> = &'a dyn Fn(&Outside) -> Result<bool, String>;

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty() || arguments == ["--help"] {
        out!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if arguments[0] == "hook" {
        return keep_working::hook(&arguments[1..]);
    }
    let result = if arguments[0] == "--off" {
        keep_working::off(&arguments[1..])
    } else {
        check(arguments)
    };
    emit_action_result(&result.unwrap_or_else(|error| failure_result("CheckOpenWork", &error)))
}

fn check(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let options = super::parse_options(arguments, &["--plan", "--record"])?;
    let plan = PathBuf::from(required(&options, "--plan")?);
    let record = PathBuf::from(required(&options, "--record")?);
    let mut result = judge(&plan, &record, Duration::from_secs(60))?;
    let watched = keep_working::watch(&plan, &record);
    if let Some(data) = &mut result.data {
        data["checked_at_the_end_of_each_turn"] = json!(watched);
    }
    Ok(result)
}

/// What the plan and the record say now. Writes nothing.
pub(super) fn judge(
    plan: &Path,
    record: &Path,
    time: Duration,
) -> Result<ActionResult, AdapterError> {
    let mut items = Items::default();
    for file in plan_files(plan)? {
        items
            .read(&read(&file)?)
            .map_err(|reason| AdapterError::Input(format!("{}: {reason}", file.display())))?;
    }
    if items.open.is_empty() && items.done.is_empty() {
        return Err(AdapterError::Input(format!(
            "{} holds no `- [ ]` or `- [x]` item, so it does not show what is left",
            plan.display()
        )));
    }
    // Without a record nothing waits: every open item is ready.
    let record = if record.exists() {
        read(record)?
    } else {
        String::new()
    };
    let folder = if plan.is_dir() {
        plan
    } else {
        plan.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    };
    let world = World::new(folder, time);
    let mut work = compute(&items, &record, now(), &|outside| world.holds(outside));
    match world.open_pull_requests() {
        Ok(numbers) => work.unlisted = unnamed_pull_requests(&record, &numbers),
        Err(reason) => work.unlistable = Some(reason),
    }
    work.unlisted.extend(
        world
            .unpushed_worktrees()
            .into_iter()
            .filter(|name| !record.contains(name.as_str())),
    );
    Ok(result(&work))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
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
    fs::read_to_string(path)
        .map(|text| text.trim_start_matches('\u{feff}').to_owned())
        .map_err(|error| unreadable(path, &error))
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

/// The check boxes of the plan files, with how often each id occurs. An id that is open anywhere
/// counts as open.
#[derive(Default)]
struct Items {
    open: BTreeMap<String, usize>,
    done: BTreeMap<String, usize>,
}

impl Items {
    fn read(&mut self, text: &str) -> Result<(), String> {
        let mut fence: Option<&str> = None;
        for line in text.lines().map(str::trim) {
            let marks = fence_marks(line);
            if let Some(open) = fence {
                // A longer or equal run of the same mark alone on its line closes the block.
                if marks.is_some_and(|marks| marks.starts_with(open) && marks == line) {
                    fence = None;
                }
                continue;
            }
            // "```echo```" on one line is inline code.
            if let Some(marks) = marks.filter(|marks| !line[marks.len()..].contains('`')) {
                fence = Some(marks);
                continue;
            }
            let Some((mark, title)) = list_text(line).and_then(check_box) else {
                continue;
            };
            let list = if matches!(mark, 'x' | 'X') {
                &mut self.done
            } else {
                // Also `[~]` and `[-]`: what is not done is open.
                &mut self.open
            };
            *list.entry(id(title)).or_default() += 1;
        }
        match fence {
            Some(_) => Err("a code block is never closed, so later items are hidden".to_owned()),
            None => Ok(()),
        }
    }

    fn counts(&self) -> (usize, usize) {
        let done = self.done.values().sum();
        (done, done + self.open.values().sum::<usize>())
    }
}

fn fence_marks(line: &str) -> Option<&str> {
    ['`', '~'].into_iter().find_map(|mark| {
        let end = line.find(|letter| letter != mark).unwrap_or(line.len());
        (end >= 3).then(|| &line[..end])
    })
}

/// The text of a list line, also in a quote or a numbered list.
fn list_text(line: &str) -> Option<&str> {
    let line = line.trim_start_matches(['>', ' ', '\t']);
    let digits = line
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(0);
    let rest = if digits > 0 {
        line[digits..].strip_prefix(['.', ')'])
    } else {
        line.strip_prefix(['-', '*', '+'])
    }?;
    rest.starts_with([' ', '\t']).then(|| rest.trim())
}

fn check_box(text: &str) -> Option<(char, &str)> {
    let mut letters = text.strip_prefix('[')?.chars();
    let mark = letters.next()?;
    let title = letters.as_str().strip_prefix(']')?;
    // `[1](link)` and `[a] text` are no boxes: a mark is a space, x or a sign.
    (title.starts_with([' ', '\t']) && (matches!(mark, 'x' | 'X') || !mark.is_alphanumeric()))
        .then(|| (mark, title.trim()))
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

struct Question<'a> {
    since: u64,
    text: &'a str,
    /// Conditions under which it is not to be asked yet.
    after: Vec<&'a str>,
}

struct Stop<'a> {
    /// An item, or `*`.
    item: &'a str,
    /// The number of problems that stops it.
    problems: usize,
    words: &'a str,
}

/// The record: what each item waits for, the open questions and the user's stop conditions.
#[derive(Default)]
struct Record<'a> {
    waits: BTreeMap<&'a str, Vec<&'a str>>,
    questions: BTreeMap<&'a str, Question<'a>>,
    stops: Vec<Stop<'a>>,
    /// Problems per item since the user last settled it.
    problems: BTreeMap<&'a str, usize>,
    /// What the user answered to the problems of an item.
    answers: Vec<(&'a str, &'a str)>,
    /// Items that a `stop`, `problem` or `settled` line names.
    named: BTreeSet<&'a str>,
    /// List lines that say nothing this command understands.
    unread: Vec<&'a str>,
}

fn conditions(text: &str) -> Vec<&str> {
    text.split('|')
        .next()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|condition| !condition.is_empty())
        .collect()
}

/// The user's exact words stand in quotes on this one line; without the closing one they are cut.
fn quoted(words: &str) -> Option<&str> {
    words
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"'))
        .is_some_and(|(said, _)| !said.trim().is_empty())
        .then_some(words)
}

impl<'a> Record<'a> {
    fn parse(text: &'a str) -> Self {
        let mut record = Self::default();
        for line in text.lines() {
            if let Some(rest) = list_text(line.trim()) {
                if record.line(rest).is_none() {
                    record.unread.push(rest);
                }
            }
        }
        record
    }

    fn line(&mut self, rest: &'a str) -> Option<()> {
        for kind in ["question ", "stop ", "problem ", "settled "] {
            let Some(rest) = rest.strip_prefix(kind) else {
                continue;
            };
            let (item, words) = rest.split_once(": ")?;
            let (item, words) = (item.trim(), words.trim());
            match kind {
                "question " => {
                    let (name, since) = item.split_once(" since ")?;
                    let (text, after) = words.rsplit_once("| waits ").unwrap_or((words, ""));
                    let question = Question {
                        since: parse_utc(since.trim())?,
                        text: text.trim(),
                        after: conditions(after),
                    };
                    if question.text.is_empty()
                        || self.questions.insert(name.trim(), question).is_some()
                    {
                        return None;
                    }
                }
                "stop " => {
                    let (problems, words) = match words.strip_prefix("after ") {
                        Some(rest) => {
                            let (count, words) = rest.split_once(" problems: ")?;
                            (count.parse().ok().filter(|count| *count > 0)?, words)
                        }
                        None => (1, words),
                    };
                    let words = quoted(words)?;
                    if item != "*" {
                        self.named.insert(item);
                    }
                    self.stops.push(Stop {
                        item,
                        problems,
                        words,
                    });
                }
                "problem " => {
                    *self.problems.entry(item).or_default() += 1;
                    self.named.insert(item);
                }
                _ => {
                    self.answers.push((item, quoted(words)?));
                    self.problems.remove(item);
                    self.named.insert(item);
                }
            }
            return Some(());
        }
        // An id without brackets can hold ": " itself, so the last one before `waits` counts.
        if let Some((id, named)) = rest.rsplit_once(": waits ") {
            self.waits
                .entry(id.trim())
                .or_default()
                .extend(conditions(named));
        } else {
            self.waits
                .entry(rest.split_once(": ")?.0.trim())
                .or_default();
        }
        Some(())
    }

    fn stops_of(&self, id: &str) -> impl Iterator<Item = &Stop<'a>> + use<'_, 'a> {
        let id = id.to_owned();
        self.stops
            .iter()
            .filter(move |stop| stop.item == id || stop.item == "*")
    }

    /// The user wanted to be asked about this item, and no open question holds it.
    fn must_ask(&self, id: &str) -> bool {
        let found = self.problems.get(id).copied().unwrap_or(0);
        let asked = self.waits.get(id).into_iter().flatten().any(|condition| {
            condition
                .strip_prefix("question:")
                .is_some_and(|name| self.questions.contains_key(name))
        });
        !asked && self.stops_of(id).any(|stop| found >= stop.problems)
    }
}

/// What still holds an item back, in the order of [`Work::waiting`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Hold {
    Item,
    PullRequest,
    Tag,
    Worker,
    Question,
    Time,
}

#[derive(Debug, Default, Eq, PartialEq)]
struct Work {
    ready: Vec<String>,
    /// Items whose stop condition is met: ask the user before anything else happens to them.
    ask: Vec<String>,
    /// Waiting items by [`Hold`]; an item that waits for several counts once.
    waiting: [Vec<String>; 6],
    /// Items that nothing holds for sure, with the condition nobody could check.
    unchecked: BTreeMap<String, String>,
    /// The same for items that another condition holds.
    also_unchecked: BTreeMap<String, String>,
    /// Record lines this command does not understand, or that name no open item.
    unread: Vec<String>,
    /// Open pull requests and unpushed worktrees the record does not name.
    unlisted: Vec<String>,
    /// Why the open pull requests could not be listed.
    unlistable: Option<String>,
    /// Open questions with their age and text: to ask now, and later.
    questions: [Vec<String>; 2],
    /// Items that wait for an extended time.
    extended: Vec<String>,
    /// The user's words for each item that a stop condition names.
    stops: Vec<String>,
    /// The user's answers that ended earlier problems of an item.
    answers: Vec<String>,
    /// Check boxes of the plan: done, and all.
    plan: (usize, usize),
    /// Named conditions that hold nothing back: over, unknown or circular.
    over: BTreeMap<String, Vec<String>>,
}

/// One condition: what holds, nothing, or why nobody knows. Each outside answer is asked once.
struct Checker<'a> {
    items: &'a Items,
    open: BTreeSet<&'a str>,
    record: Record<'a>,
    now: u64,
    probe: Probe<'a>,
    answers: BTreeMap<Outside, Result<bool, String>>,
}

impl Checker<'_> {
    fn check(&mut self, id: &str, condition: &str) -> Result<Option<Hold>, String> {
        let Some(outside) = Outside::parse(condition) else {
            return Ok(self.here(id, condition));
        };
        let hold = match outside {
            Outside::PullRequest(_) => Hold::PullRequest,
            Outside::Tag(_) => Hold::Tag,
            Outside::Worker(_) => Hold::Worker,
        };
        let probe = self.probe;
        self.answers
            .entry(outside.clone())
            .or_insert_with(|| probe(&outside))
            .clone()
            .map(|holds| holds.then_some(hold))
    }

    /// A condition that needs nothing but the plan, the record and the clock.
    fn here(&self, id: &str, condition: &str) -> Option<Hold> {
        if let Some(name) = condition.strip_prefix("question:") {
            return self
                .record
                .questions
                .contains_key(name)
                .then_some(Hold::Question);
        }
        if let Some(time) = condition.strip_prefix("until:") {
            let times = self
                .record
                .waits
                .get(id)
                .into_iter()
                .flatten()
                .filter(|condition| condition.starts_with("until:"))
                .count();
            return parse_utc(time)
                .is_some_and(|until| {
                    times <= MAX_TIMES && until > self.now && until - self.now <= MAX_WAIT_SECONDS
                })
                .then_some(Hold::Time);
        }
        // Two items with one id: nobody knows which one is meant.
        let clear = self
            .items
            .open
            .get(condition)
            .is_none_or(|count| *count == 1);
        (clear && self.open.contains(condition) && !self.leads_back(id, condition))
            .then_some(Hold::Item)
    }

    /// Whether `from` waits, directly or through other items, for `id`.
    fn leads_back(&self, id: &str, from: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut next = vec![from];
        while let Some(current) = next.pop() {
            if current == id {
                return true;
            }
            if seen.insert(current) {
                next.extend(
                    self.record
                        .waits
                        .get(current)
                        .into_iter()
                        .flatten()
                        .copied(),
                );
            }
        }
        false
    }

    fn item(&mut self, id: &str, work: &mut Work) {
        for stop in self.record.stops_of(id).filter(|stop| stop.item != "*") {
            work.stops.push(format!("{id} {}", stop.words));
        }
        for (_, words) in self.record.answers.iter().filter(|(item, _)| *item == id) {
            work.answers.push(format!("{id} {words}"));
        }
        if self.record.must_ask(id) {
            work.ask.push(id.to_owned());
            return;
        }
        // One line cannot say which of two items with the same id it means.
        let count = self.items.open.get(id).copied().unwrap_or(1);
        let named = self.record.waits.get(id).cloned().unwrap_or_default();
        if count > 1 {
            work.ready
                .push(format!("{id} ({count}x, each needs its own id)"));
            if !named.is_empty() {
                let named = named.into_iter().map(str::to_owned).collect();
                work.over.insert(id.to_owned(), named);
            }
            return;
        }
        let mut hold = None;
        let mut unknown = None;
        for condition in named {
            match self.check(id, condition) {
                Ok(Some(found)) => hold = hold.or(Some(found)),
                Ok(None) => work
                    .over
                    .entry(id.to_owned())
                    .or_default()
                    .push(condition.to_owned()),
                Err(reason) => unknown = Some(format!("{condition}: {reason}")),
            }
        }
        let extended = work
            .over
            .get(id)
            .is_some_and(|over| over.iter().any(|condition| condition.starts_with("until:")));
        if hold == Some(Hold::Time) && extended {
            work.extended.push(id.to_owned());
        }
        match (hold, unknown) {
            (Some(hold), unknown) => {
                work.waiting[hold as usize].push(id.to_owned());
                work.also_unchecked
                    .extend(unknown.map(|reason| (id.to_owned(), reason)));
            }
            (None, Some(reason)) => {
                work.unchecked.insert(id.to_owned(), reason);
            }
            (None, None) => work.ready.push(id.to_owned()),
        }
    }
}

fn compute<'a>(items: &'a Items, record: &'a str, now: u64, probe: Probe<'a>) -> Work {
    let record = Record::parse(record);
    let done = |id: &str| items.done.contains_key(id) && !items.open.contains_key(id);
    let open: BTreeSet<&str> = items
        .open
        .keys()
        .map(String::as_str)
        .chain(record.waits.keys().copied().filter(|id| !done(id)))
        .collect();
    let mut work = Work {
        plan: items.counts(),
        unread: record.unread.iter().map(|line| clip(line)).collect(),
        ..Work::default()
    };
    // A line for finished work hides what its words say, and a problem of no item stops nothing.
    let of_done = record.waits.keys().filter(|id| done(id));
    let of_nothing = record.named.iter().filter(|id| !open.contains(*id));
    work.unread
        .extend(of_done.chain(of_nothing).map(|id| clip(id)));
    let mut checker = Checker {
        items,
        open: open.clone(),
        record,
        now,
        probe,
        answers: BTreeMap::new(),
    };
    let every = checker.record.stops.iter().filter(|stop| stop.item == "*");
    work.stops
        .extend(every.map(|stop| format!("* {}", stop.words)));
    let questions: Vec<(String, Vec<&str>)> = checker
        .record
        .questions
        .iter()
        .map(|(name, question)| {
            let hours = now.saturating_sub(question.since) / 3600;
            (
                format!("{name} ({hours}h: {})", clip(question.text)),
                question.after.clone(),
            )
        })
        .collect();
    for (question, after) in questions {
        // What nobody can check does not keep a question from the user.
        let later = after
            .iter()
            .any(|condition| matches!(checker.check("", condition), Ok(Some(_))));
        work.questions[usize::from(later)].push(question);
    }
    for id in open {
        checker.item(id, &mut work);
    }
    work
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_WORDS {
        text.to_owned()
    } else {
        text.chars().take(MAX_WORDS).chain(['…']).collect()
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

fn reasons(unchecked: &BTreeMap<String, String>) -> Vec<String> {
    unchecked
        .iter()
        .map(|(id, reason)| format!("{id} ({reason})"))
        .collect()
}

/// One line, because the human output shows only the first.
fn message(work: &Work, percent: usize, korean: bool) -> String {
    let (done, all) = work.plan;
    let ready = work.ready.len();
    let [item, pull_request, tag, worker, question, time] = work.waiting.each_ref().map(Vec::len);
    let mut message = if korean {
        format!("진행률 {percent}% ({done}/{all}), 준비된 일 {ready}, 기다리는 일: 다른 항목 {item}, PR {pull_request}, 태그 {tag}, 작업자 {worker}, 사용자의 답 {question}, 정한 시각 {time}")
    } else {
        format!("progress {percent}% ({done}/{all}), ready {ready}, waiting for: another item {item}, a pull request {pull_request}, a tag {tag}, a worker {worker}, the user's answer {question}, a set time {time}")
    };
    for (ids, ko, en) in [
        (&work.ready, "지금 시작할 일", "Start now"),
        (
            &work.ask,
            "멈춤 조건에 닿음, 고치지 말고 먼저 물을 항목",
            "Stop condition met, do not go on but ask the user",
        ),
        (
            &reasons(&work.unchecked),
            "확인하지 못한 조건",
            "Conditions not checked",
        ),
        (
            &reasons(&work.also_unchecked),
            "다른 조건이 막고 있으나 확인하지 못한 조건",
            "Not checked, but another condition holds",
        ),
        (
            &work.unread,
            "읽을 수 없거나 열린 항목이 아닌 기록",
            "Record lines not understood or for no open item",
        ),
        (
            &work.unlisted,
            "기록에 없는 열린 PR이나 올리지 않은 작업 폴더",
            "Open pull requests or unpushed worktrees missing from the record",
        ),
        (
            &work.questions[0],
            "사용자의 답을 기다리는 질문",
            "Questions for the user",
        ),
        (
            &work.questions[1],
            "근거를 확인하는 중이라 아직 묻지 않을 질문",
            "Questions to ask later, a check still runs",
        ),
        (
            &work.stops,
            "사용자가 정한 멈춤 조건",
            "Stop conditions of the user",
        ),
        (
            &work.answers,
            "앞선 문제에 대한 사용자의 답",
            "Answers of the user to earlier problems",
        ),
        (
            &work.extended,
            "시각을 한 번 미룬 일",
            "Waits for an extended time",
        ),
    ] {
        if !ids.is_empty() {
            let label = if korean { ko } else { en };
            let _ = write!(message, ". {label}: {}", listed(ids));
        }
    }
    if let Some(reason) = &work.unlistable {
        let label = if korean {
            "열린 PR 목록은 확인하지 못함"
        } else {
            "The list of open pull requests was not checked"
        };
        let _ = write!(message, ". {label} ({reason})");
    }
    message
}

fn result(work: &Work) -> ActionResult {
    let korean = crate::human_output::language() == InterfaceLanguage::Ko;
    let (done, all) = work.plan;
    let percent = (done * 100).checked_div(all).unwrap_or(100);
    let passed = work.ready.is_empty()
        && work.ask.is_empty()
        && work.unchecked.is_empty()
        && work.unread.is_empty()
        && work.unlisted.is_empty();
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
        message: message(work, percent, korean),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: (!passed).then(|| {
            if korean {
                "준비된 일을 시작하고, 멈춤 조건에 닿은 항목은 고치지 말고 질문을 기록에 적기. 정말 기다려야 하는 일이면 확인할 수 있는 조건을 기록에 적고 이 명령을 다시 실행. 기록의 문법은 `hive run open-work`"
            } else {
                "start the ready work, and write down a question for an item whose stop condition is met instead of going on with it. Where an item truly has to wait, name a condition Hive can check in the record, then run this command again. `hive run open-work` prints the grammar of the record"
            }
            .to_owned()
        }),
        data: Some(json!({
            "progress": {"done": done, "all": all, "percent": percent},
            "ready": work.ready,
            "ask_user_first": work.ask,
            "waiting": {
                "item": work.waiting[0],
                "pull_request": work.waiting[1],
                "tag": work.waiting[2],
                "worker": work.waiting[3],
                "question": work.waiting[4],
                "time": work.waiting[5],
            },
            "unchecked": work.unchecked,
            "also_unchecked": work.also_unchecked,
            "record_not_understood": work.unread,
            "missing_from_record": work.unlisted,
            "open_pull_requests_not_checked": work.unlistable,
            "questions": {"now": work.questions[0], "later": work.questions[1]},
            "stops": work.stops,
            "answers": work.answers,
            "extended": work.extended,
            "conditions_over_or_unknown": work.over,
        })),
    }
}

#[cfg(test)]
#[path = "open_work_tests.rs"]
mod tests;
