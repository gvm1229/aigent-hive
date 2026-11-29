//! `hive msg prune`: archive finished messages, old hook event records and hook responses
//! (OV170-013).
//!
//! Every hook call reads every message in every role inbox, so the inbox must not grow without
//! end. `preview` lists what would move and returns an approval digest; `apply --confirm
//! <digest>` moves exactly that set into `.hive/mediation/archive/<archive-id>/` and writes one
//! manifest; `restore --archive <archive-id>` puts every file back byte for byte.
//!
//! A message moves only when nothing can still change it or hand it back: state `acknowledged`
//! with its result already handed back by a hook (a delivery record), `expired` or `cancelled`;
//! no active stop covers it; it is not a flow step; its claim lease is over; and it was created
//! at least `--older-than` seconds ago. Quarantined, dispatch-uncertain, queued and claimed
//! messages always stay. A hook event record (and its stored response) moves when it was recorded
//! at least `--older-than` seconds ago.
//!
//! Idempotency keys and sequence reservations stay in place, so a later `msg send` with the same
//! key never re-creates an archived message: `archived/<message-id>.json` names the archive and
//! the send is refused until the archive is restored. Order of `apply`: archive copies, manifest,
//! markers, then exact-byte removal of the originals. Nothing is deleted without a verified copy.
use super::{
    checked_id, list_entries, load, option, publish_new, read_record, record_bytes, success,
    Context, EntryKind, MsgError, Published,
};
use crate::run::{parse_options, required, PinnedTarget};
use crate::ActionResult;
use hive_core::containment;
use hive_core::flow;
use hive_core::hook_events::{self, HookEventRecord};
use hive_core::mediation::{self, MessageState, MAX_DURATION_SECONDS, MEDIATION_ROOT};
use hive_core::{sha256_digest, validate_project_relative};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) const ARCHIVE_SCHEMA_VERSION: u32 = 1;
const DEFAULT_OLDER_THAN_SECONDS: u64 = 24 * 60 * 60;
/// Largest single mediation file (a result) plus room; the bound for every copy.
const MAX_ARCHIVED_FILE_BYTES: usize = 512 * 1024;
const MAX_MANIFEST_BYTES: usize = 32 * 1024 * 1024;
const MAX_LISTED_SKIPPED: usize = 50;

fn archive_root() -> String {
    format!("{MEDIATION_ROOT}/archive")
}

fn manifest_path(archive_id: &str) -> String {
    format!("{}/{archive_id}/manifest.json", archive_root())
}

/// `.hive/mediation/archive/<archive-id>/files/<path below .hive/mediation/>`
fn archived_copy_path(archive_id: &str, original: &str) -> Option<String> {
    let below = original.strip_prefix(&format!("{MEDIATION_ROOT}/"))?;
    Some(format!("{}/{archive_id}/files/{below}", archive_root()))
}

/// `.hive/mediation/archived/<message-id>.json`: the message lives in an archive.
fn marker_path(message_id: &str) -> String {
    format!("{MEDIATION_ROOT}/archived/{message_id}.json")
}

#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchivedFile {
    pub path: String,
    pub digest: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchiveManifest {
    pub schema_version: u32,
    pub archive_id: String,
    pub created_at: u64,
    pub older_than: u64,
    pub approval_digest: String,
    pub messages: Vec<String>,
    pub events: Vec<String>,
    pub files: Vec<ArchivedFile>,
}

impl ArchiveManifest {
    fn validate(&self, archive_id: &str) -> Result<(), String> {
        if self.schema_version != ARCHIVE_SCHEMA_VERSION || self.archive_id != archive_id {
            return Err("archive manifest does not name this archive".into());
        }
        let archive = archive_root();
        for file in &self.files {
            let inside = file.path.starts_with(&format!("{MEDIATION_ROOT}/"))
                && !file.path.starts_with(&format!("{archive}/"))
                && !file
                    .path
                    .starts_with(&format!("{MEDIATION_ROOT}/archived/"));
            if !inside
                || validate_project_relative(Path::new(&file.path)).is_err()
                || !hive_core::policy::valid_digest(&file.digest)
            {
                return Err(format!(
                    "archive manifest names an unsafe path: {}",
                    file.path
                ));
            }
        }
        if self
            .messages
            .iter()
            .chain(&self.events)
            .any(|id| !mediation::is_valid_id(id))
        {
            return Err("archive manifest names an unsafe id".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ArchiveMarker {
    schema_version: u32,
    message_id: String,
    archive_id: String,
}

/// Archive that holds `message_id`, when a prune moved it.
pub(super) fn archived_in(
    target: &PinnedTarget,
    message_id: &str,
) -> Result<Option<String>, MsgError> {
    Ok(
        read_record::<ArchiveMarker>(target, &marker_path(message_id))?
            .and_then(Result::ok)
            .filter(|marker| marker.message_id == message_id)
            .map(|marker| marker.archive_id),
    )
}

/// Refuse a resumed send whose message a prune archived: never re-create it from its key.
pub(super) fn refuse_resend(
    target: &PinnedTarget,
    resumed: bool,
    message_id: &str,
) -> Result<(), MsgError> {
    if !resumed {
        return Ok(());
    }
    match archived_in(target, message_id)? {
        Some(archive_id) => Err(archived_error(message_id, &archive_id)),
        None => Ok(()),
    }
}

/// Refusal for a command that names an archived message.
pub(super) fn archived_error(message_id: &str, archive_id: &str) -> MsgError {
    MsgError::blocked(
        "hive.msg-archived",
        format!("message {message_id} was archived by msg prune in {archive_id}"),
    )
    .with_next_action(format!(
        "Restore it with `hive msg prune restore --archive {archive_id}`, or send a new request with a new --key."
    ))
}

pub(super) fn run(arguments: &[String]) -> Result<ActionResult, MsgError> {
    let rest = arguments.get(1..).unwrap_or_default();
    match arguments.first().map(String::as_str) {
        Some("preview") => preview(rest),
        Some("apply") => apply(rest),
        Some("restore") => restore(rest),
        Some(other) => Err(MsgError::input(format!(
            "unknown msg prune command: {other}; use preview, apply or restore"
        ))),
        None => Err(MsgError::input(
            "missing msg prune command; use preview, apply or restore",
        )),
    }
}

fn older_than(options: &[(&str, &str)]) -> Result<u64, MsgError> {
    let Some(value) = option(options, "--older-than") else {
        return Ok(DEFAULT_OLDER_THAN_SECONDS);
    };
    value
        .parse::<u64>()
        .ok()
        .filter(|seconds| *seconds <= MAX_DURATION_SECONDS)
        .ok_or_else(|| {
            MsgError::input(format!(
                "--older-than must be 0..={MAX_DURATION_SECONDS} seconds"
            ))
        })
}

/// The exact set one prune would move.
struct Plan {
    older_than: u64,
    messages: Vec<String>,
    events: Vec<String>,
    files: Vec<(String, Vec<u8>)>,
    skipped: Vec<Value>,
    skipped_total: usize,
    approval_digest: String,
}

impl Plan {
    fn skip(&mut self, id: &str, reason: impl Into<String>) {
        self.skipped_total += 1;
        if self.skipped.len() < MAX_LISTED_SKIPPED {
            self.skipped
                .push(json!({"id": id, "reason": reason.into()}));
        }
    }

    fn manifest_files(&self) -> Vec<ArchivedFile> {
        self.files
            .iter()
            .map(|(path, bytes)| ArchivedFile {
                path: path.clone(),
                digest: sha256_digest(bytes),
                bytes: bytes.len() as u64,
            })
            .collect()
    }

    fn view(&self, archives: &[String]) -> Value {
        json!({
            "older_than": self.older_than,
            "messages": self.messages,
            "events": self.events,
            "file_count": self.files.len(),
            "bytes": self.files.iter().map(|(_, bytes)| bytes.len() as u64).sum::<u64>(),
            "skipped": self.skipped,
            "skipped_total": self.skipped_total,
            "approval_digest": self.approval_digest,
            "archives": archives,
            "deletes": false,
        })
    }
}

fn read_file(target: &PinnedTarget, relative: &str) -> Result<Option<Vec<u8>>, MsgError> {
    Ok(target.read_optional(Path::new(relative), MAX_ARCHIVED_FILE_BYTES)?)
}

/// Names in one mediation directory, grouped by the message id before the first `-<suffix>`.
fn by_message_prefix(
    target: &PinnedTarget,
    directory: &str,
) -> Result<BTreeMap<String, Vec<String>>, MsgError> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, kind) in list_entries(target, Path::new(directory))?.unwrap_or_default() {
        if kind != EntryKind::File {
            continue;
        }
        // Message ids are `msg-<hex>`: the id ends at the second hyphen.
        let Some(rest) = name.strip_prefix("msg-") else {
            continue;
        };
        let Some((hex, _)) = rest.split_once('-') else {
            continue;
        };
        grouped
            .entry(format!("msg-{hex}"))
            .or_default()
            .push(format!("{directory}/{name}"));
    }
    Ok(grouped)
}

fn plan(context: &Context, older_than: u64) -> Result<Plan, MsgError> {
    let target = &context.target;
    let cutoff = context.now.saturating_sub(older_than);
    let mut plan = Plan {
        older_than,
        messages: Vec::new(),
        events: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        skipped_total: 0,
        approval_digest: String::new(),
    };
    let announcements = by_message_prefix(target, &format!("{MEDIATION_ROOT}/announcements"))?;
    let quarantined = by_message_prefix(target, &format!("{MEDIATION_ROOT}/quarantine"))?;
    let inbox = Path::new(MEDIATION_ROOT).join("inbox");
    let mut found = Vec::new();
    for (role, kind) in list_entries(target, &inbox)?.unwrap_or_default() {
        if kind != EntryKind::Dir || !mediation::is_valid_id(&role) {
            continue;
        }
        for (name, kind) in list_entries(target, &inbox.join(&role))?.unwrap_or_default() {
            let Some(message_id) = name.strip_suffix(".json") else {
                continue;
            };
            if kind == EntryKind::File && mediation::is_valid_id(message_id) {
                found.push((role.clone(), message_id.to_owned()));
            }
        }
    }
    for (role, message_id) in found {
        let Ok(loaded) = load(context, &role, &message_id) else {
            plan.skip(&message_id, "records cannot be read");
            continue;
        };
        let Ok(envelope) = loaded.verified.clone() else {
            plan.skip(&message_id, "quarantined");
            continue;
        };
        let (state, _) = loaded.state(context.now);
        let delivery = hook_events::delivery_path(&message_id);
        let reason = if loaded.stopped_by.is_some() {
            Some("an active stop covers it".to_owned())
        } else if !matches!(
            state,
            MessageState::Acknowledged | MessageState::Expired | MessageState::Cancelled
        ) {
            Some(format!("state {} is kept", state.as_str()))
        } else if read_file(target, &flow::message_link_path(&message_id))?.is_some() {
            Some("flow step messages are kept".to_owned())
        } else if state == MessageState::Acknowledged && read_file(target, &delivery)?.is_none() {
            Some("result not yet handed back by a hook".to_owned())
        } else if loaded
            .claim
            .as_ref()
            .and_then(|claim| claim.as_ref().ok())
            .is_some_and(|claim| claim.lease_until > context.now)
        {
            Some("claim lease still running".to_owned())
        } else if envelope.created_at > cutoff {
            Some("newer than --older-than".to_owned())
        } else {
            None
        };
        if let Some(reason) = reason {
            plan.skip(&message_id, reason);
            continue;
        }
        let mut paths = vec![
            mediation::envelope_path(&role, &message_id),
            mediation::body_path(&role, &message_id),
            mediation::claim_path(&message_id),
            mediation::receipt_path(&message_id),
            mediation::result_path(&message_id),
            delivery,
            containment::cancel_receipt_path(&message_id),
            containment::policy_path(&message_id),
            super::measure::measurement_path(&message_id),
        ];
        paths.extend(announcements.get(&message_id).cloned().unwrap_or_default());
        paths.extend(quarantined.get(&message_id).cloned().unwrap_or_default());
        for path in paths {
            if let Some(bytes) = read_file(target, &path)? {
                plan.files.push((path, bytes));
            }
        }
        plan.messages.push(message_id);
    }
    plan_events(context, cutoff, &mut plan)?;
    plan.approval_digest = sha256_digest(
        &serde_json::to_vec(&json!({
            "schema_version": ARCHIVE_SCHEMA_VERSION,
            "older_than": older_than,
            "messages": plan.messages,
            "events": plan.events,
            "files": plan.manifest_files(),
        }))
        .map_err(|error| MsgError::new("error", 10, "hive.internal-error", error.to_string()))?,
    );
    Ok(plan)
}

/// Hook event records recorded before the cutoff, each with its stored response.
fn plan_events(context: &Context, cutoff: u64, plan: &mut Plan) -> Result<(), MsgError> {
    let target = &context.target;
    let events = format!("{MEDIATION_ROOT}/events");
    for (bucket, kind) in list_entries(target, Path::new(&events))?.unwrap_or_default() {
        if kind != EntryKind::Dir || !mediation::is_valid_id(&bucket) {
            continue;
        }
        let directory = format!("{events}/{bucket}");
        for (name, kind) in list_entries(target, Path::new(&directory))?.unwrap_or_default() {
            let Some(event_id) = name.strip_suffix(".json") else {
                continue;
            };
            if kind != EntryKind::File || !mediation::is_valid_id(event_id) {
                continue;
            }
            let path = format!("{directory}/{name}");
            let Some(bytes) = read_file(target, &path)? else {
                continue;
            };
            let Ok(record) = serde_json::from_slice::<HookEventRecord>(&bytes) else {
                plan.skip(event_id, "event record cannot be read");
                continue;
            };
            if record.event_id != event_id || record.recorded_at_ms / 1000 > cutoff {
                continue;
            }
            plan.files.push((path, bytes));
            let response = hook_events::response_path(event_id);
            if let Some(bytes) = read_file(target, &response)? {
                plan.files.push((response, bytes));
            }
            plan.events.push(event_id.to_owned());
        }
    }
    Ok(())
}

fn archives(target: &PinnedTarget) -> Result<Vec<String>, MsgError> {
    Ok(list_entries(target, Path::new(&archive_root()))?
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, kind)| *kind == EntryKind::Dir && mediation::is_valid_id(name))
        .map(|(name, _)| name)
        .filter(|name| {
            target
                .read_optional(Path::new(&manifest_path(name)), MAX_MANIFEST_BYTES)
                .is_ok_and(|bytes| bytes.is_some())
        })
        .collect())
}

fn preview(arguments: &[String]) -> Result<ActionResult, MsgError> {
    let options = parse_options(
        arguments,
        &["--older-than", "--now", "--target", "--user-root"],
    )?;
    let context = Context::open(&options)?;
    let planned = plan(&context, older_than(&options)?)?;
    let count = planned.messages.len() + planned.events.len();
    let mut outcome = success(
        "hive.msg-prune-preview",
        format!(
            "prune preview only; nothing changed. {} messages and {} hook events would move to an archive",
            planned.messages.len(),
            planned.events.len()
        ),
        planned.view(&archives(&context.target)?),
    );
    if count > 0 {
        outcome.next_action = Some(format!(
            "Move them with `hive msg prune apply --confirm {}`; `hive msg prune restore --archive <archive-id>` puts them back.",
            planned.approval_digest
        ));
    }
    Ok(outcome)
}

fn apply(arguments: &[String]) -> Result<ActionResult, MsgError> {
    let options = parse_options(
        arguments,
        &[
            "--older-than",
            "--confirm",
            "--now",
            "--target",
            "--user-root",
        ],
    )?;
    let context = Context::open(&options)?;
    let confirmation = required(&options, "--confirm")?;
    let planned = plan(&context, older_than(&options)?)?;
    if confirmation != planned.approval_digest {
        return Err(MsgError::conflict(
            "hive.msg-prune-changed",
            "--confirm differs from the current prune preview; preview again and confirm the exact digest",
        ));
    }
    if planned.files.is_empty() {
        return Ok(success(
            "hive.msg-pruned",
            "nothing to archive; nothing changed",
            json!({"archive_id": Value::Null, "messages": [], "events": [], "file_count": 0,
                "deletes": false}),
        ));
    }
    let target = &context.target;
    let hex = planned.approval_digest.trim_start_matches("sha256:");
    let archive_id = format!("prune-{}-{}", context.now, hex.get(..12).unwrap_or(hex));
    let owned = Path::new(MEDIATION_ROOT);
    // 1. Verified copies. A different file at a copy path stops before anything is removed.
    for (path, bytes) in &planned.files {
        let copy = archived_copy_path(&archive_id, path)
            .ok_or_else(|| MsgError::input(format!("{path} is outside the mediation tree")))?;
        if let Published::Different(_) = publish_new(target, &copy, bytes)? {
            return Err(MsgError::conflict(
                "hive.msg-conflict",
                format!("{copy} already holds different bytes; nothing was removed"),
            ));
        }
    }
    // 2. The manifest is the commit point: from here `restore` can put everything back.
    let manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        archive_id: archive_id.clone(),
        created_at: context.now,
        older_than: planned.older_than,
        approval_digest: planned.approval_digest.clone(),
        messages: planned.messages.clone(),
        events: planned.events.clone(),
        files: planned.manifest_files(),
    };
    manifest.validate(&archive_id).map_err(MsgError::input)?;
    let manifest_file = manifest_path(&archive_id);
    if let Published::Different(_) = publish_new(target, &manifest_file, &record_bytes(&manifest)?)?
    {
        return Err(MsgError::conflict(
            "hive.msg-conflict",
            format!("{manifest_file} already holds a different manifest; nothing was removed"),
        ));
    }
    // 3. Markers keep a resend with the same key from re-creating an archived message.
    for message_id in &planned.messages {
        let marker = ArchiveMarker {
            schema_version: ARCHIVE_SCHEMA_VERSION,
            message_id: message_id.clone(),
            archive_id: archive_id.clone(),
        };
        publish_new(target, &marker_path(message_id), &record_bytes(&marker)?)?;
    }
    // 4. Exact-byte removal of each original; a changed file stays and stops the prune.
    for (path, bytes) in &planned.files {
        target
            .remove_owned(Path::new(path), owned, bytes)
            .map_err(|error| {
                MsgError::conflict(
                    "hive.msg-conflict",
                    format!("{}; the archive is complete", error.message()),
                )
                .with_next_action(format!(
                    "Run `hive msg prune restore --archive {archive_id}` to put every file back."
                ))
            })?;
    }
    let mut outcome = success(
        "hive.msg-pruned",
        format!(
            "archived {} messages and {} hook events in {archive_id}; nothing was deleted",
            planned.messages.len(),
            planned.events.len()
        ),
        json!({"archive_id": archive_id, "manifest": manifest_file,
            "messages": planned.messages, "events": planned.events,
            "file_count": planned.files.len(), "deletes": false}),
    );
    outcome.changed_paths = vec![manifest_file];
    outcome.next_action = Some(format!(
        "Restore with `hive msg prune restore --archive {archive_id}` if a message is needed again."
    ));
    Ok(outcome)
}

fn restore(arguments: &[String]) -> Result<ActionResult, MsgError> {
    let options = parse_options(
        arguments,
        &["--archive", "--now", "--target", "--user-root"],
    )?;
    let context = Context::open(&options)?;
    let target = &context.target;
    let archive_id = checked_id(required(&options, "--archive")?, "--archive")?;
    let manifest_file = manifest_path(&archive_id);
    let manifest_bytes = target
        .read_optional(Path::new(&manifest_file), MAX_MANIFEST_BYTES)?
        .ok_or_else(|| {
            MsgError::new(
                "error",
                2,
                "hive.msg-not-found",
                format!("archive not found: {archive_id}"),
            )
        })?;
    let manifest: ArchiveManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| MsgError::input(format!("unreadable {manifest_file}: {error}")))?;
    manifest
        .validate(&archive_id)
        .map_err(|reason| MsgError::blocked("hive.msg-path-refused", reason))?;
    // Check everything before the first write: each copy matches its digest, and each original
    // is missing or already holds the same bytes.
    let mut copies = Vec::new();
    for file in &manifest.files {
        let copy = archived_copy_path(&archive_id, &file.path).ok_or_else(|| {
            MsgError::input(format!("{} is outside the mediation tree", file.path))
        })?;
        let original = read_file(target, &file.path)?;
        let archived = read_file(target, &copy)?;
        let bytes = match (archived, original) {
            // `(None, Some)`: an interrupted earlier restore already moved this file back.
            (Some(bytes), _) | (None, Some(bytes)) if sha256_digest(&bytes) == file.digest => bytes,
            _ => {
                return Err(MsgError::blocked(
                    "hive.msg-archive-damaged",
                    format!("{copy} is missing or differs from the manifest; nothing was restored"),
                ))
            }
        };
        if let Some(existing) = read_file(target, &file.path)? {
            if existing != bytes {
                return Err(MsgError::conflict(
                    "hive.msg-conflict",
                    format!(
                        "{} already holds different bytes; nothing was restored",
                        file.path
                    ),
                ));
            }
        }
        copies.push((file.path.clone(), copy, bytes));
    }
    for (path, _, bytes) in &copies {
        publish_new(target, path, bytes)?;
    }
    let owned = Path::new(MEDIATION_ROOT);
    for message_id in &manifest.messages {
        let marker = marker_path(message_id);
        if archived_in(target, message_id)?.as_deref() == Some(archive_id.as_str()) {
            if let Some(bytes) = read_file(target, &marker)? {
                target.remove_owned(Path::new(&marker), owned, &bytes)?;
            }
        }
    }
    for (_, copy, bytes) in &copies {
        target.remove_owned(Path::new(copy), owned, bytes)?;
    }
    target.remove_owned(Path::new(&manifest_file), owned, &manifest_bytes)?;
    let mut outcome = success(
        "hive.msg-restored",
        format!(
            "restored {} messages and {} hook events from {archive_id}",
            manifest.messages.len(),
            manifest.events.len()
        ),
        json!({"archive_id": archive_id, "messages": manifest.messages,
            "events": manifest.events, "file_count": copies.len()}),
    );
    outcome.changed_paths = copies.into_iter().map(|(path, _, _)| path).collect();
    Ok(outcome)
}
