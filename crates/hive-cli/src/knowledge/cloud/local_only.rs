//! Knowledge that only this computer has after its first sync (OV170-281). It may be new, or
//! deleted on the other computers long ago, so the user sees a list before any of it moves.

use super::job::{question, Choice, Job, Stop};
use crate::user_setup::InterfaceLanguage;
use hive_wiki::bundle_store::cloud_apply::{cloud_local_files, cloud_marked_paths};
use hive_wiki::cloud_sync::{is_shared_path, CloudState};
use hive_wiki::rag::{is_retired, parse_claim_markdown, CanonicalClaim, RagVisibility};
use hive_wiki::WikiError;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// More would not be read on one screen.
const SHOWN: usize = 20;
const MAX_FACT_CHARS: usize = 100;

pub(super) struct Entry {
    /// The fact or page name. Confidential knowledge only says that it is confidential.
    pub(super) text: String,
    /// The day the file was written here last.
    pub(super) written_on: Option<String>,
}

/// Describe the held paths, oldest first.
pub(super) fn entries(job: &Job<'_>, held: &[String]) -> Result<Vec<Entry>, WikiError> {
    let files = cloud_local_files(job.user_root, held)?;
    let mut entries: Vec<_> = files
        .iter()
        .map(|(path, bytes)| Entry {
            text: describe(job, path, bytes),
            written_on: written_on(job.user_root, path),
        })
        .collect();
    entries.sort_by(|left, right| left.written_on.cmp(&right.written_on));
    Ok(entries)
}

/// `.hive/portable/collections/<collection>/Claims/<file>`.
fn claim_parts(path: &str) -> Option<(&str, &str)> {
    let (folder, file) = path.split_once("/Claims/")?;
    Some((folder.rsplit('/').next()?, file))
}

/// The held paths the user has to decide about, or decided to keep only here. Two facts under one
/// key are a question of their own (`questions`), and a fact that something else replaced, such
/// as the side dropped in a conflict, is only history (OV170-358).
pub(super) fn kept(user_root: &Path, state: &CloudState) -> Result<Vec<String>, WikiError> {
    let mut held: Vec<_> = state
        .held
        .iter()
        .filter(|path| is_shared_path(path))
        .cloned()
        .collect();
    // A marked claim is answered already; only `keep-here` changes that.
    let had = state
        .base
        .iter()
        .filter(|(_, base)| base.sha256.is_some())
        .map(|(path, _)| path.clone())
        .collect();
    let marked = cloud_marked_paths(user_root, &had)?;
    held.retain(|path| !marked.contains(path));
    let topics = replaced_by_cloud(user_root, state)?;
    let files = cloud_local_files(user_root, &held)?;
    held.retain(|path| {
        let claim = files.get(path).and_then(|bytes| parse(path, bytes));
        !topics.contains(path) && !claim.is_some_and(|claim| is_retired(&claim))
    });
    Ok(held)
}

/// The held facts that say something else about what an agreed fact already tells: the same
/// key in the same collection. Every wording is a file of its own, so without this both would
/// stay active here.
pub(super) fn replaced_by_cloud(
    user_root: &Path,
    state: &CloudState,
) -> Result<Vec<String>, WikiError> {
    let shared = |path: &&String| is_shared_path(path);
    let held: Vec<_> = state.held.iter().filter(shared).cloned().collect();
    let agreed: Vec<_> = state.base.keys().filter(shared).cloned().collect();
    let keys = |paths: &[String]| {
        let files = cloud_local_files(user_root, paths)?;
        let keys = files.iter().filter_map(|(path, bytes)| {
            let claim = parse(path, bytes).filter(|claim| !is_retired(claim))?;
            Some((path.clone(), (claim.collection_id, claim.claim_key)))
        });
        Ok::<_, WikiError>(keys.collect::<Vec<_>>())
    };
    let agreed: BTreeSet<_> = keys(&agreed)?.into_iter().map(|(_, key)| key).collect();
    let held = keys(&held)?.into_iter();
    Ok(held
        .filter(|(_, key)| agreed.contains(key))
        .map(|(path, _)| path)
        .collect())
}

fn parse(path: &str, bytes: &[u8]) -> Option<CanonicalClaim> {
    let (collection, name) = claim_parts(path)?;
    let text = std::str::from_utf8(bytes).ok()?;
    let locator = format!(".hive/knowledge/Claims/{collection}/{name}");
    parse_claim_markdown(&locator, text).ok()
}

fn describe(job: &Job<'_>, path: &str, bytes: &[u8]) -> String {
    let file = path.rsplit('/').next().unwrap_or(path).to_owned();
    match parse(path, bytes) {
        Some(claim) if claim.visibility == RagVisibility::Confidential => job
            .say(
                "기밀 표시 지식(내용 숨김)",
                "confidential knowledge (hidden)",
            )
            .to_owned(),
        Some(claim) => {
            let fact = claim.normalized_fact.replace(['\n', '\r'], " ");
            let mut text: String = fact.chars().take(MAX_FACT_CHARS).collect();
            if fact.chars().count() > MAX_FACT_CHARS {
                text.push('…');
            }
            text
        }
        None => file,
    }
}

fn written_on(user_root: &Path, path: &str) -> Option<String> {
    let (collection, file) = claim_parts(path)?;
    let place = user_root
        .join(".hive/knowledge/Claims")
        .join(collection)
        .join(file);
    let written = std::fs::metadata(place).ok()?.modified().ok()?;
    let seconds = written.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let days = i64::try_from(seconds / 86_400).ok()?;
    Some(hive_core::workspace::civil_date(days))
}

/// Show the list and ask what should happen. `done` tells what the sync did before.
pub(super) fn ask(job: &Job<'_>, done: &str, entries: &[Entry]) -> Stop {
    let count = entries.len();
    let ko = job.language == InterfaceLanguage::Ko;
    let mut lines = vec![
        done.to_owned(),
        if ko {
            format!("이 컴퓨터에만 있는 지식이 {count}개 있습니다. 다른 컴퓨터에서 이미 지운 것일 수 있어 아직 올리지 않았습니다. 어떻게 할까요?")
        } else {
            format!("Only this computer has these {count} pieces of knowledge. They may be deleted on your other computers already, so Hive has not sent them. What should happen to them?")
        },
    ];
    lines.extend(entries.iter().take(SHOWN).map(|entry| {
        let day = entry.written_on.as_deref();
        day.map_or_else(
            || format!("- {}", entry.text),
            |day| format!("- {day} · {}", entry.text),
        )
    }));
    if count > SHOWN {
        let more = count - SHOWN;
        lines.push(if ko {
            format!("- 그 밖에 {more}개")
        } else {
            format!("- and {more} more")
        });
    }
    let choice = |label: &str, value: &str| Choice {
        label: label.to_owned(),
        command: Some(job.command("sync", &[("--local-only", value)])),
    };
    let choices = vec![
        choice(
            job.say(
                "모두 올려 다른 컴퓨터에서도 쓰기",
                "Send all of them, so the other computers get them",
            ),
            "upload",
        ),
        choice(
            job.say(
                "이 컴퓨터에만 두기(나중에도 올리지 않음)",
                "Keep them only here (they are not sent later either)",
            ),
            "keep",
        ),
        choice(
            job.say(
                "백업한 뒤 이 컴퓨터에서 지우기",
                "Back them up, then delete them here",
            ),
            "delete",
        ),
    ];
    question("hive.cloud-local-only-question", lines.join("\n"), choices)
}
