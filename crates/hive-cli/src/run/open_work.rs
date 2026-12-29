//! Check that every open plan item was sorted before a session rests (OV170-466).
//!
//! A session once reported "nothing is ready" from memory and idled for hours while an answer was
//! pending. This command reads the plan files itself and compares them with a small record the
//! agent writes, so "ready 0" is a checked number. It writes nothing and stops nothing.

use super::{failure_result, required, AdapterError};
use crate::user_setup::InterfaceLanguage;
use crate::{emit_action_result, ActionResult};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

pub(crate) const USAGE: &str = "\
Check before resting that every open plan item was sorted.

USAGE:
    hive run open-work --plan <file or folder> --record <file>
        [--max-age <minutes>] [--output json]

--plan names one Markdown file, or a folder whose .md files are read.
Open items are its `- [ ]` lines. The id is the [ID] at the start, or
the whole line without one.
--record names a file you write, with one line per open item:
    - <id>: ready
    - <id>: running <worker, job or pull request>
    - <id>: needs <id of another open item> <why its result is needed>
    - <id>: user <the question or approval it waits for>
    - <id>: outside <what must happen outside this work>
Add a line for work you put off that no plan names, with an id of your
own. Exit 0: every open item has a reason and none is ready. Exit 5: an
item is ready, missing, without a reason, or needs something that is
done or waits in a circle, or the record is older than --max-age
(60 minutes without it).
";

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 512;
const DEFAULT_MAX_AGE_MINUTES: u64 = 60;
const MAX_LISTED: usize = 20;
const CLASSES: [&str; 5] = ["ready", "running", "needs", "user", "outside"];

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if matches!(arguments, [] | [_]) && arguments.first().is_none_or(|first| first == "--help") {
        out!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    emit_action_result(
        &check(arguments).unwrap_or_else(|error| failure_result("CheckOpenWork", &error)),
    )
}

fn check(arguments: &[String]) -> Result<ActionResult, AdapterError> {
    let options = super::parse_options(arguments, &["--plan", "--record", "--max-age"])?;
    let plan = PathBuf::from(required(&options, "--plan")?);
    let record = PathBuf::from(required(&options, "--record")?);
    let minutes =
        super::optional(&options, "--max-age").map_or(Ok(DEFAULT_MAX_AGE_MINUTES), |value| {
            value
                .parse::<u64>()
                .ok()
                .filter(|minutes| (1..=1440).contains(minutes))
                .ok_or_else(|| {
                    AdapterError::Input("--max-age must be 1 to 1440 minutes".to_owned())
                })
        })?;
    let mut items = Items::default();
    for file in plan_files(&plan)? {
        items.read(&read(&file)?);
    }
    let age = fs::metadata(&record)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| unreadable(&record, &error))?;
    // A clock that ran backwards makes the record "new".
    let age = SystemTime::now().duration_since(age).unwrap_or_default();
    let stale = age > Duration::from_secs(minutes * 60);
    Ok(result(&sort(&items, &read(&record)?), stale))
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

/// One record line: the id, its class and the reason.
fn entry(line: &str) -> Option<(&str, &'static str, &str)> {
    let rest = bullet(line.trim())?;
    // An id without brackets can hold ": " itself, so the last one before a class counts.
    rest.rmatch_indices(": ").find_map(|(at, _)| {
        let answer = rest[at + 2..].trim();
        let word = answer.split_whitespace().next()?;
        let class = CLASSES.into_iter().find(|class| *class == word)?;
        Some((rest[..at].trim(), class, answer[word.len()..].trim()))
    })
}

#[derive(Debug, Default, Eq, PartialEq)]
struct Sorted {
    /// Items per class, in the order of `CLASSES`.
    counts: [usize; 5],
    ready: Vec<String>,
    missing: Vec<String>,
    /// A line without the reason its class requires, or an id named twice.
    unclear: Vec<String>,
    /// `needs` something that is no open item, or that waits for this item itself.
    outdated: Vec<String>,
}

impl Sorted {
    fn problems(&self) -> usize {
        self.ready.len() + self.missing.len() + self.unclear.len() + self.outdated.len()
    }
}

fn sort(items: &Items, record: &str) -> Sorted {
    let mut lines = BTreeMap::new();
    let mut sorted = Sorted::default();
    for (id, class, reason) in record.lines().filter_map(entry) {
        // A line for finished work is left over from an earlier check.
        if items.done.contains(id) && !items.open.contains(id) {
            continue;
        }
        if lines.insert(id, (class, reason)).is_some() {
            sorted.unclear.push(id.to_owned());
        }
    }
    sorted.missing = items
        .open
        .iter()
        .filter(|id| !lines.contains_key(id.as_str()))
        .cloned()
        .collect();
    for (id, (class, reason)) in &lines {
        let position = CLASSES.iter().position(|name| name == class).unwrap_or(0);
        sorted.counts[position] += 1;
        match *class {
            "ready" => sorted.ready.push((*id).to_owned()),
            _ if reason.is_empty() => sorted.unclear.push((*id).to_owned()),
            "needs" if !waits_for_open_work(id, &lines) => {
                sorted.outdated.push((*id).to_owned());
            }
            _ => {}
        }
    }
    sorted
}

/// Follow `needs` to an item that waits for something else than another item.
fn waits_for_open_work(start: &str, lines: &BTreeMap<&str, (&str, &str)>) -> bool {
    let mut seen = BTreeSet::from([start]);
    let mut current = start;
    while let Some(("needs", reason)) = lines.get(current) {
        // The longest match, because an id without brackets can hold spaces.
        let Some(next) = lines
            .keys()
            .filter(|id| {
                reason.strip_prefix(**id).is_some_and(|rest| {
                    rest.chars()
                        .next()
                        .is_none_or(|next| !next.is_alphanumeric() && !"-_".contains(next))
                })
            })
            .max_by_key(|id| id.len())
        else {
            return false;
        };
        if !seen.insert(next) {
            return false;
        }
        current = next;
    }
    true
}

fn result(sorted: &Sorted, stale: bool) -> ActionResult {
    let korean = crate::human_output::language() == InterfaceLanguage::Ko;
    let [ready, running, needs, user, outside] = sorted.counts;
    // One line: the human output shows only the first.
    let mut message = if korean {
        format!("준비된 일 {ready}, 도는 일 {running}, 다른 항목을 기다리는 일 {needs}, 사용자를 기다리는 일 {user}, 바깥 일을 기다리는 일 {outside}")
    } else {
        format!("ready {ready}, running {running}, needs another item {needs}, waits for the user {user}, waits for something outside {outside}")
    };
    for (ids, ko, en) in [
        (&sorted.ready, "지금 시작할 일", "Start now"),
        (&sorted.missing, "기록에 없는 항목", "Not in the record"),
        (
            &sorted.unclear,
            "이유가 없거나 두 번 적은 항목",
            "No reason, or named twice",
        ),
        (
            &sorted.outdated,
            "끝났거나 없는 일, 서로를 기다리는 항목",
            "Needs something done, unknown or circular",
        ),
    ] {
        if !ids.is_empty() {
            let more = ids.len().saturating_sub(MAX_LISTED);
            let list = ids[..ids.len() - more].join(", ");
            let _ = write!(message, ". {}: {list}", if korean { ko } else { en });
            if more > 0 {
                let _ = write!(message, " (+{more})");
            }
        }
    }
    if stale {
        message.push_str(if korean {
            ". 기록이 오래됨: 모든 항목을 다시 읽고 나누기"
        } else {
            ". The record is old: read and sort every item again"
        });
    }
    let passed = sorted.problems() == 0 && !stale;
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
                "준비된 일을 시작하고, 나머지 항목을 다시 나눠 기록한 뒤 이 명령을 다시 실행"
            } else {
                "start the ready work, sort the listed items again in the record, then run this command again"
            }
            .to_owned()
        }),
        data: Some(json!({
            "counts": {
                "ready": ready, "running": running, "needs": needs, "user": user, "outside": outside,
            },
            "ready": sorted.ready,
            "missing": sorted.missing,
            "unclear": sorted.unclear,
            "outdated": sorted.outdated,
            "record_is_old": stale,
        })),
    }
}

#[cfg(test)]
#[path = "open_work_tests.rs"]
mod tests;
