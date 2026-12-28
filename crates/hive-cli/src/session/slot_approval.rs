//! The user's approval of one task (OV170-461).
//!
//! `hive usage monitor approve` records the user's own words for one task id. While the record
//! is there, usage pacing holds no start of that task back: it belongs to the task, so it stays
//! across resets, sessions, worktrees and a handover of command. A `done` release or the user
//! ends it. It lives beside the slot record, because a task id means one task in one repository
//! only. A record that is missing, damaged or names another task is no approval.

use super::{
    lock, open_or_create_directory, open_record, read_json, replace_json, resolve_checkout,
    start::existing_record, Checkout, Outcome, Record, RecordProblemKind, TaskRecord,
};
use crate::bilingual::{self, either};
use cap_std::fs::Dir;
use hive_core::slot_ledger::done_file_name;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

const FOLDER: &str = "approvals";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct TaskApproval {
    pub(crate) schema_version: u8,
    pub(crate) task_id: String,
    /// The user's own words.
    pub(crate) approval: String,
    pub(crate) approved_at_unix_seconds: u64,
    /// "Go on, but stop at 35% left": from here on the user is asked once more.
    pub(crate) stop_at_remaining_percent: Option<u8>,
}

impl TaskApproval {
    fn valid(&self) -> bool {
        self.schema_version == 1
            && !self.approval.trim().is_empty()
            && self.stop_at_remaining_percent.is_none_or(|stop| stop <= 99)
    }

    /// The measured account limit at or below the user's stop value and what is left in percent.
    pub(crate) fn stopped_by<'a>(&self, auto: &'a Value) -> Option<(&'a Value, f64)> {
        let stop = f64::from(self.stop_at_remaining_percent?);
        auto["windows"].as_array()?.iter().find_map(|window| {
            let left = left_percent(window)?;
            (left <= stop).then_some((window, left))
        })
    }

    pub(crate) fn json(&self) -> Value {
        json!({
            "task_id": self.task_id,
            "approval": self.approval,
            "approved_at_unix_seconds": self.approved_at_unix_seconds,
            "stop_at_remaining_percent": self.stop_at_remaining_percent,
        })
    }
}

/// What a window of the `auto` bundle has left, in percent.
pub(crate) fn left_percent(window: &Value) -> Option<f64> {
    window["left"]
        .as_f64()
        .map(|left| (left * 10_000.0).round() / 100.0)
}

/// The approvals folder when it is there and a real folder.
fn folder(root: &Dir) -> Option<Dir> {
    root.symlink_metadata(FOLDER)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        .then(|| root.open_dir(FOLDER).ok())
        .flatten()
}

/// The approval of `task_id` in this record folder. Never an error: doubt is no approval.
pub(super) fn read(root: &Dir, task_id: &str) -> Option<TaskApproval> {
    read_json::<TaskApproval>(&folder(root)?, &done_file_name(task_id))
        .ok()?
        .filter(|approval| approval.valid() && approval.task_id == task_id)
}

/// The approval of `task_id` in the repository of `target`, read without creating anything.
pub(crate) fn find(target: &Path, task_id: &str) -> Option<TaskApproval> {
    let root = existing_record(&resolve_checkout(target).ok()?).ok()??;
    read(&root, task_id)
}

/// Remove the approval of `task_id`. Returns the removed file, or `None` when there was none.
pub(super) fn end(
    checkout: &Checkout,
    root: &Dir,
    task_id: &str,
) -> Result<Option<String>, String> {
    let Some(folder) = folder(root) else {
        return Ok(None);
    };
    let name = done_file_name(task_id);
    match folder.remove_file(&name) {
        Ok(()) => Ok(Some(format!("{}/{FOLDER}/{name}", checkout.ledger()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot remove {FOLDER}/{name}: {error}")),
    }
}

/// Why an approval could not be changed.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) next: String,
}

impl Refusal {
    fn blocked(message: String, korean: bool) -> Self {
        Self {
            code: "hive.slot-record-blocked",
            message: bilingual::error(message, korean),
            next: either(
                korean,
                "바뀐 것은 없음. 메시지에 나온 문제를 고친 뒤 다시 실행하기",
                "nothing changed; fix the problem the message names, then run the command again",
            )
            .to_owned(),
        }
    }
}

/// Run `work` on the shared record of `target` under its lock.
fn change<T>(
    target: &Path,
    korean: bool,
    now: u64,
    work: impl FnOnce(&Record<'_>) -> Result<T, Refusal>,
) -> Result<T, Refusal> {
    let blocked = |message| Refusal::blocked(message, korean);
    let problem = |problem: super::RecordProblem| {
        let code = match problem.kind {
            RecordProblemKind::Unavailable => "hive.slot-record-unavailable",
            RecordProblemKind::Locked => "hive.slot-record-locked",
        };
        let (message, next) = problem.words(korean);
        Refusal {
            code,
            message,
            next,
        }
    };
    let checkout = resolve_checkout(target).map_err(blocked)?;
    let root = open_record(&checkout).map_err(problem)?;
    let _lock = lock(&root).map_err(problem)?;
    let record = Record::open(&checkout, &root, now).map_err(blocked)?;
    work(&record)
}

/// Record the user's approval. Approving again replaces the words and the stop value. Returns the
/// written file.
pub(crate) fn approve(
    target: &Path,
    approval: &TaskApproval,
    korean: bool,
    now: u64,
) -> Result<String, Refusal> {
    let blocked = |message| Refusal::blocked(message, korean);
    change(target, korean, now, |record| {
        let task_id = &approval.task_id;
        let outcome = match record.find_task(task_id).map_err(blocked)? {
            TaskRecord::Done(done) => Some(done.outcome),
            TaskRecord::Trimmed(line) => Some(line.outcome),
            TaskRecord::Reserved(_) | TaskRecord::Unknown => None,
        };
        if matches!(outcome, Some(Outcome::Done | Outcome::Cancelled)) {
            return Err(Refusal {
                code: "hive.usage-approval-task-finished",
                message: either(
                    korean,
                    format!("{task_id} 작업은 이미 끝나 승인을 기록하지 않음"),
                    format!("task {task_id} already finished, so no approval was recorded"),
                ),
                next: either(
                    korean,
                    "작업 번호를 확인하기. 새 작업이면 그 번호로 승인받아 기록하기",
                    "check the task id; a new task needs the user's approval under its own id",
                )
                .to_owned(),
            });
        }
        let folder = open_or_create_directory(record.root, FOLDER).map_err(blocked)?;
        let name = done_file_name(task_id);
        replace_json(&folder, &name, approval).map_err(blocked)?;
        Ok(format!("{}/{FOLDER}/{name}", record.checkout.ledger()))
    })
}

/// The user took the approval back. `None` when there was none.
pub(crate) fn revoke(
    target: &Path,
    task_id: &str,
    korean: bool,
    now: u64,
) -> Result<Option<String>, Refusal> {
    change(target, korean, now, |record| {
        end(record.checkout, record.root, task_id)
            .map_err(|message| Refusal::blocked(message, korean))
    })
}

/// Every approval in force, oldest first, and the number of files that cannot be read as one.
pub(crate) fn list(target: &Path, korean: bool) -> Result<(Vec<TaskApproval>, usize), Refusal> {
    let read_all = || -> Result<_, String> {
        let mut approvals = Vec::new();
        let mut damaged = 0;
        let root = existing_record(&resolve_checkout(target)?)?;
        let Some(folder) = root.as_ref().and_then(folder) else {
            return Ok((approvals, damaged));
        };
        for name in super::names(&folder)? {
            if name.starts_with('.') {
                continue; // a write in progress
            }
            match read_json::<TaskApproval>(&folder, &name) {
                Ok(Some(found)) if found.valid() && done_file_name(&found.task_id) == name => {
                    approvals.push(found);
                }
                Ok(None) => {}
                Ok(Some(_)) | Err(_) => damaged += 1,
            }
        }
        approvals.sort_by_key(|found| found.approved_at_unix_seconds);
        Ok((approvals, damaged))
    };
    read_all().map_err(|message| Refusal::blocked(message, korean))
}
