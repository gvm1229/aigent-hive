//! `hive usage monitor approve|approvals|revoke`: the user's approval of one task (OV170-461).
//! The record and its rules live in [`crate::session::slot_approval`].

use super::reminder::{action, parse, user_root, Options};
use crate::bilingual::{self, either};
use crate::session::slot_approval::{self, Refusal, TaskApproval};
use crate::{emit_action_result, ActionResult};
use hive_core::slot_ledger::check_field;
use serde_json::json;
use std::path::Path;
use std::process::ExitCode;

pub(crate) const USAGE: &str = "\
hive usage monitor approve --target <dir> --task <id> --approval <the user's words> [--stop-at <0..99>] [--user-root <dir>] [--output json]
hive usage monitor approvals --target <dir> [--user-root <dir>] [--output json]
hive usage monitor revoke --target <dir> --task <id> [--user-root <dir>] [--output json]
";
const MAX_WORDS_BYTES: usize = 2000;

pub(super) fn run(name: &str, arguments: &[String]) -> ExitCode {
    let result = answer(name, arguments, super::now());
    let result = result.unwrap_or_else(|message| {
        let korean = bilingual::asks_korean(arguments);
        action(
            2,
            "hive.invalid-input",
            bilingual::error(message, korean),
            json!({"usage": USAGE}),
            Vec::new(),
        )
    });
    emit_action_result(&result)
}

pub(crate) fn answer(name: &str, arguments: &[String], now: u64) -> Result<ActionResult, String> {
    let allowed: &[&str] = match name {
        "approve" => &[
            "--target",
            "--task",
            "--approval",
            "--stop-at",
            "--user-root",
            "--output",
        ],
        "revoke" => &["--target", "--task", "--user-root", "--output"],
        _ => &["--target", "--user-root", "--output"],
    };
    let options = parse(arguments, allowed)?;
    crate::user_install::reject_dot_hive_user_root(&user_root(&options)?)?;
    let korean = bilingual::asks_korean(arguments);
    let target = Path::new(options.target.ok_or("missing required option --target")?);
    let done = match name {
        "approve" => approve(&options, target, korean, now)?,
        "revoke" => revoke(task(&options)?, target, korean, now),
        _ => list(target, korean),
    };
    Ok(done.unwrap_or_else(|refusal| ActionResult {
        status: "blocked",
        next_action: Some(refusal.next),
        ..action(
            3,
            refusal.code,
            refusal.message,
            json!({"changed": false}),
            Vec::new(),
        )
    }))
}

fn task<'a>(options: &Options<'a>) -> Result<&'a str, String> {
    let task = options.task.ok_or("missing required option --task")?;
    check_field("--task", task)?;
    Ok(task)
}

fn approve(
    options: &Options<'_>,
    target: &Path,
    korean: bool,
    now: u64,
) -> Result<Result<ActionResult, Refusal>, String> {
    let task_id = task(options)?.to_owned();
    let words = options
        .approval
        .ok_or("missing required option --approval")?;
    // Line breaks in the user's message are fine; the record keeps one line.
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() || words.len() > MAX_WORDS_BYTES || words.chars().any(char::is_control) {
        return Err(format!(
            "--approval must be 1 to {MAX_WORDS_BYTES} bytes without control characters"
        ));
    }
    let stop = options
        .stop_at
        .map(|value| {
            value
                .parse::<u8>()
                .ok()
                .filter(|stop| *stop <= 99)
                .ok_or("--stop-at must be an integer from 0 to 99")
        })
        .transpose()?;
    let approval = TaskApproval {
        schema_version: 1,
        task_id,
        approval: words,
        approved_at_unix_seconds: now,
        stop_at_remaining_percent: stop,
    };
    Ok(slot_approval::approve(target, &approval, korean, now).map(|path| {
        let task_id = &approval.task_id;
        let mut message = either(
            korean,
            format!("{task_id} 작업의 사용자 승인을 기록함. 작업이 끝나거나 사용자가 거둘 때까지 사용량 때문에 미루거나 다시 묻지 않음"),
            format!("The user's approval of task {task_id} is recorded. Until the task is done or the user takes it back, usage pacing neither holds it back nor asks again"),
        );
        if let Some(stop) = stop {
            message.push_str(&either(
                korean,
                format!(". 남은 양이 {stop}% 이하가 되면 멈추고 한 번 묻기"),
                format!(". At {stop}% left or less it stops and asks once"),
            ));
        }
        message.push_str(either(
            korean,
            ". 사용자가 정한 하한과 다 쓴 한도의 질문은 그대로 유지",
            ". The floor the user set and the question about a used-up limit still apply",
        ));
        action(0, "hive.usage-task-approved", message, approval.json(), vec![path])
    }))
}

fn revoke(task: &str, target: &Path, korean: bool, now: u64) -> Result<ActionResult, Refusal> {
    slot_approval::revoke(target, task, korean, now).map(|path| {
        let message = match (&path, korean) {
            (Some(_), true) => format!("{task} 작업의 사용자 승인을 끝냄"),
            (Some(_), false) => format!("The approval of task {task} has ended"),
            (None, true) => format!("{task} 작업에는 기록된 승인이 없음"),
            (None, false) => format!("Task {task} has no recorded approval"),
        };
        action(
            0,
            "hive.usage-approval-ended",
            message,
            json!({"task_id": task, "changed": path.is_some()}),
            path.into_iter().collect(),
        )
    })
}

fn list(target: &Path, korean: bool) -> Result<ActionResult, Refusal> {
    slot_approval::list(target, korean).map(|(approvals, damaged)| {
        let mut lines = vec![either(
            korean,
            format!("사용자가 승인한 작업: {}개", approvals.len()),
            format!("Tasks the user approved: {}", approvals.len()),
        )];
        for found in &approvals {
            let at = crate::local_time::local_time(found.approved_at_unix_seconds);
            let stop = found
                .stop_at_remaining_percent
                .map_or_else(String::new, |stop| {
                    either(
                        korean,
                        format!(", 남은 {stop}%에서 멈춤"),
                        format!(", stops at {stop}% left"),
                    )
                });
            lines.push(format!(
                "- {} ({at}{stop}): {}",
                found.task_id, found.approval
            ));
        }
        if damaged > 0 {
            lines.push(either(
                korean,
                format!("읽을 수 없어 승인으로 치지 않은 기록: {damaged}개"),
                format!("Records that cannot be read and count as no approval: {damaged}"),
            ));
        }
        action(
            0,
            "hive.usage-task-approvals",
            lines.join("\n"),
            json!({
                "approvals": approvals.iter().map(TaskApproval::json).collect::<Vec<_>>(),
                "unreadable": damaged,
            }),
            Vec::new(),
        )
    })
}
