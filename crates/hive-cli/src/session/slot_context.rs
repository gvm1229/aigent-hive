//! Per-session context records beside the shared slot record (OV170-180).
//!
//! Readings from the three sources in [`hive_core::session_context`] are written to
//! `.hive/runtime/orchestrator/context/<digest>.json` in the main checkout, one file per host
//! session or Codex thread, newest reading kept. `hive session slot status` links a slot to its
//! record through the worker identifier the slot holds (`confirm-launch --worker`, the worker's
//! host session ID or Codex thread ID).
//!
//! Display only: no usage decision, slot admission or automatic-dispatch check reads these
//! records. Writing one never changes the outcome of the command that carried the reading.

use super::open_or_create_directory;
use super::{open_record, read_json, replace_json, resolve_checkout};
use cap_std::fs::Dir;
use hive_core::session_context::{
    codex_reading, context_file_name, session_display, subagent_display, ContextReading,
    ContextSource, DisplayLanguage, SessionContextRecord, CONTEXT_FOLDER,
};
use hive_core::slot_ledger::{check_field, SLOT_LEDGER_DIRECTORY};
use serde_json::{json, Value};
use std::path::Path;

/// Record one reading for `session_id` in the slot record of `target`'s repository. The answer is
/// a small JSON report for the carrying command's result: `recorded`, or why not.
pub(crate) fn record(
    target: &Path,
    source: ContextSource,
    session_id: &str,
    reading: ContextReading,
    now: u64,
) -> Value {
    match write(target, source, session_id, reading, now) {
        Ok(Some(path)) => json!({"recorded": true, "source": source.as_str(), "path": path}),
        Ok(None) => {
            json!({"recorded": false, "source": source.as_str(), "reason": "no-slot-record"})
        }
        Err(error) => json!({
            "recorded": false,
            "source": source.as_str(),
            "reason": "error",
            "error": error.chars().take(200).collect::<String>(),
        }),
    }
}

/// A reading a source sent in a shape Hive does not know: nothing is written.
pub(crate) fn refused(source: ContextSource, reason: &str) -> Value {
    json!({
        "recorded": false,
        "source": source.as_str(),
        "reason": "shape-unknown",
        "error": reason.chars().take(200).collect::<String>(),
    })
}

fn write(
    target: &Path,
    source: ContextSource,
    session_id: &str,
    reading: ContextReading,
    now: u64,
) -> Result<Option<String>, String> {
    check_field("session ID", session_id)?;
    let checkout = resolve_checkout(target)?;
    // The record lives where the slot record lives; a folder without `.hive` has neither, and
    // a context reading never creates a Hive project.
    if !checkout.main.join(".hive").is_dir() {
        return Ok(None);
    }
    let orchestrator = open_record(&checkout).map_err(|problem| problem.reason)?;
    let folder = open_or_create_directory(&orchestrator, CONTEXT_FOLDER)?;
    let name = context_file_name(session_id);
    let record = SessionContextRecord::new(source, session_id, now, reading);
    if let Some(existing) = read_json::<SessionContextRecord>(&folder, &name)? {
        if !record.replaces(&existing) {
            return Ok(Some(path(&name)));
        }
    }
    replace_json(&folder, &name, &record)?;
    Ok(Some(path(&name)))
}

fn path(name: &str) -> String {
    format!("{SLOT_LEDGER_DIRECTORY}/{CONTEXT_FOLDER}/{name}")
}

/// Record a Codex `thread/tokenUsage/updated` notification, only for a thread Hive launched.
/// Hive 0.17.0 starts no app-server threads of its own yet, so only tests call this; the contract
/// is ready for the first Hive thread runner, like the turn guard of `usage_guard_tools::codex`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn record_codex_notification(
    target: &Path,
    notification: &Value,
    hive_threads: &[String],
    now: u64,
) -> Value {
    let source = ContextSource::CodexThreadTokenUsage;
    match codex_reading(notification) {
        Ok((thread, reading)) if hive_threads.contains(&thread) => {
            record(target, source, &thread, reading, now)
        }
        Ok(_) => {
            json!({"recorded": false, "source": source.as_str(), "reason": "not-a-hive-thread"})
        }
        Err(reason) => refused(source, &reason),
    }
}

/// The context block of one slot in `slot status`: the worker session's reading with its
/// source, and each subagent as "not measured".
pub(super) fn slot_context(folder: Option<&Dir>, worker: Option<&str>) -> Value {
    let record = match (folder, worker) {
        (Some(folder), Some(worker)) => {
            read_json::<SessionContextRecord>(folder, &context_file_name(worker))
        }
        _ => Ok(None),
    };
    let (session, record) = match record {
        Ok(Some(record)) => (
            json!({
                "status": match record.reading.status {
                    hive_core::session_context::ContextStatus::Measured => "measured",
                    hive_core::session_context::ContextStatus::Unavailable => "unavailable",
                },
                "source": record.source.as_str(),
                "host": record.host,
                "tokens": record.reading.tokens,
                "tokens_basis": record.reading.tokens_basis,
                "context_window": record.reading.context_window,
                "used_percent": record.reading.used_percent,
                "auto_compacts_at_percent": record.reading.auto_compacts_at_percent,
                "received_at_unix_seconds": record.received_at_unix_seconds,
            }),
            Some(record),
        ),
        Ok(None) => (json!({"status": "not-measured"}), None),
        Err(error) => (json!({"status": "damaged", "error": error}), None),
    };
    json!({
        "session": session,
        "subagents": {"status": "not-measured", "reason": "no source reports each subagent's context"},
        "used_for_usage_decisions": false,
        "display": {
            "ko": [session_display(record.as_ref(), DisplayLanguage::Korean), subagent_display(DisplayLanguage::Korean)],
            "en": [session_display(record.as_ref(), DisplayLanguage::English), subagent_display(DisplayLanguage::English)],
        },
    })
}

/// The context folder of an opened slot record, when one exists. Reading never creates it.
pub(super) fn open_folder(orchestrator: &Dir) -> Option<Dir> {
    orchestrator
        .symlink_metadata(CONTEXT_FOLDER)
        .ok()
        .filter(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        .and_then(|_| orchestrator.open_dir(CONTEXT_FOLDER).ok())
}
