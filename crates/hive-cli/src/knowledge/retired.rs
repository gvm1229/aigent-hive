//! Deprecated memories kept as a "what was wrong" list (OV170-076 S10).
//!
//! A deprecated claim never returns on its own. When the claim that replaced it is retrieved,
//! one line "previously (now wrong): … · reason: …" goes with it; a deprecated claim without a
//! replacement goes, as one line, with a retrieved claim of the same subject. Lookups must stay
//! fast, so a small derived list of deprecated claims is written after every optimization
//! commit; each listed file is read again and used only while it is still deprecated. The list
//! can be deleted at any time: a lookup that finds no list builds it once from the claims, so
//! deprecation marks written by an older Hive or moved in by a knowledge transfer show without
//! waiting for the next optimization (OV170-077 PR 7). An empty list is kept as a file so the
//! lookup knows the claims were already read.

use super::Path;
use hive_wiki::rag::{parse_claim_markdown, CanonicalClaim};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Derived list of deprecated claims, relative to the user root.
pub(super) const LIST_RELATIVE: &str = ".hive/state/knowledge-optimize/deprecated.json";
/// Longest fact shown in one deprecated line, in characters.
const MAX_NOTE_CHARS: usize = 160;
/// Most deprecated claims the derived list holds.
const MAX_ENTRIES: usize = 5000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeprecatedList {
    schema_version: u32,
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    claim_id: String,
    collection_id: String,
    locator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaced_by: Option<String>,
    at: String,
}

fn deprecation(claim: &CanonicalClaim) -> Option<&hive_wiki::rag::ClaimDeprecation> {
    claim
        .lifetime
        .as_ref()
        .and_then(|lifetime| lifetime.deprecated.as_ref())
}

/// Write the derived list from the full claim set. A failure only loses the extra lines.
pub(super) fn refresh(user_root: &Path, claims: &[CanonicalClaim]) {
    let mut entries = claims
        .iter()
        .filter_map(|claim| {
            deprecation(claim).map(|mark| Entry {
                claim_id: claim.claim_id.clone(),
                collection_id: claim.collection_id.clone(),
                locator: claim.locator.clone(),
                subject: claim.subject.clone(),
                replaced_by: mark.replaced_by.clone(),
                at: mark.at.clone(),
            })
        })
        .collect::<Vec<_>>();
    // Newest first, so the first match is the most recent deprecation.
    entries.sort_by(|left, right| {
        right
            .at
            .cmp(&left.at)
            .then_with(|| left.claim_id.cmp(&right.claim_id))
    });
    entries.truncate(MAX_ENTRIES);
    let path = user_root.join(LIST_RELATIVE);
    let _ = super::optimize_apply::write_json(
        &path,
        &DeprecatedList {
            schema_version: 1,
            entries,
        },
        "deprecated claim list",
    );
}

fn read_list(user_root: &Path) -> Vec<Entry> {
    let path = user_root.join(LIST_RELATIVE);
    if !path.exists() {
        // No list yet: claims from an older Hive or a transfer. Build it once; a failure only
        // loses the extra lines.
        if let Ok(store) = super::RagStore::open(user_root) {
            refresh_from_store(&store, user_root);
        }
    }
    let Ok(metadata) = std::fs::metadata(&path) else {
        return Vec::new();
    };
    if metadata.len() > 4 * 1024 * 1024 {
        return Vec::new();
    }
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<DeprecatedList>(&bytes).ok())
        .filter(|list| list.schema_version == 1)
        .map_or_else(Vec::new, |list| list.entries)
}

/// U3 corpus test entry: reads an existing list with [`read_list`], which drops a list it
/// cannot read; returns 1 (the only `schema_version` it keeps) when the entries survive.
#[cfg(test)]
pub(super) fn reads_list(user_root: &Path) -> Result<u32, String> {
    if !user_root.join(LIST_RELATIVE).is_file() {
        return Err(format!("{LIST_RELATIVE} is missing"));
    }
    if read_list(user_root).is_empty() {
        return Err(format!(
            "{LIST_RELATIVE} was dropped as unreadable or empty"
        ));
    }
    Ok(1)
}

fn read_claim(user_root: &Path, locator: &str) -> Option<CanonicalClaim> {
    let file = locator.split('#').next()?;
    if !file.starts_with(".hive/knowledge/Claims/") || file.contains("..") {
        return None;
    }
    let text = std::fs::read_to_string(user_root.join(file)).ok()?;
    parse_claim_markdown(file, &text).ok()
}

fn shortened(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_NOTE_CHARS {
        return flat;
    }
    let mut cut = flat.chars().take(MAX_NOTE_CHARS).collect::<String>();
    cut.push('…');
    cut
}

/// The note of a listed claim, while its file still says it is deprecated.
fn note(user_root: &Path, entry: &Entry) -> Option<Value> {
    let claim = read_claim(user_root, &entry.locator)?;
    if claim.claim_id != entry.claim_id {
        return None;
    }
    let mark = deprecation(&claim)?;
    Some(json!({
        "claim_id": claim.claim_id,
        "fact": shortened(&claim.normalized_fact),
        "reason": shortened(&mark.reason),
        "replaced": mark.replaced_by.is_some(),
    }))
}

/// Add at most one `deprecated_note` to each claim hit: the newest claim it replaced, or else
/// the newest deprecated claim of the same subject without a replacement. No note repeats.
pub(super) fn annotate_hits(user_root: &Path, result: &mut Value) {
    let Some(hits) = result.get_mut("hits").and_then(Value::as_array_mut) else {
        return;
    };
    if hits.is_empty() {
        return;
    }
    let entries = read_list(user_root);
    if entries.is_empty() {
        return;
    }
    let mut used = BTreeSet::new();
    for hit in hits.iter_mut() {
        if hit["item_kind"] != "claim" {
            continue;
        }
        let Some(id) = hit["item_id"].as_str().map(str::to_owned) else {
            continue;
        };
        let replaced = entries
            .iter()
            .filter(|entry| entry.replaced_by.as_deref() == Some(id.as_str()))
            .filter(|entry| !used.contains(&entry.claim_id))
            .find_map(|entry| note(user_root, entry).map(|value| (entry, value)));
        let found = replaced.or_else(|| {
            let claim = read_claim(user_root, hit["locator"].as_str()?)?;
            let subject = claim.subject.as_deref()?;
            entries
                .iter()
                .filter(|entry| {
                    entry.replaced_by.is_none()
                        && entry.collection_id == claim.collection_id
                        && entry.subject.as_deref() == Some(subject)
                        && !used.contains(&entry.claim_id)
                })
                .find_map(|entry| note(user_root, entry).map(|value| (entry, value)))
        });
        if let Some((entry, value)) = found {
            used.insert(entry.claim_id.clone());
            hit["deprecated_note"] = value;
        }
    }
}

/// The text line of a hit's deprecated note for the automatic context, if it has one.
pub(super) fn note_line(hit: &Value) -> Option<String> {
    let note = hit.get("deprecated_note")?;
    let label = if note["replaced"].as_bool() == Some(true) {
        "previously (now wrong)"
    } else {
        "deprecated"
    };
    Some(format!(
        "{label}: {} · reason: {}",
        note["fact"].as_str()?,
        note["reason"].as_str()?
    ))
}

/// Every deprecated claim of the given collections, newest first, for an explicit lookup.
pub(super) fn list_all(claims: &[CanonicalClaim], collections: &BTreeSet<String>) -> Value {
    let mut listed = claims
        .iter()
        .filter(|claim| collections.contains(&claim.collection_id))
        .filter_map(|claim| deprecation(claim).map(|mark| (claim, mark)))
        .collect::<Vec<_>>();
    listed.sort_by(|left, right| right.1.at.cmp(&left.1.at));
    Value::Array(
        listed
            .into_iter()
            .map(|(claim, mark)| {
                json!({
                    "claim_id": claim.claim_id,
                    "claim_key": claim.claim_key,
                    "collection_id": claim.collection_id,
                    "fact": claim.normalized_fact,
                    "reason": mark.reason,
                    "deprecated_at": mark.at,
                    "replaced_by": mark.replaced_by,
                    "untrusted_content": true,
                })
            })
            .collect(),
    )
}

/// Refresh the derived list from the store after a commit. Errors are not fatal.
pub(super) fn refresh_from_store(store: &super::RagStore, user_root: &Path) {
    if let Ok(snapshot) = store.load_canonical_snapshot(1) {
        refresh(user_root, &snapshot.claims);
    }
}
