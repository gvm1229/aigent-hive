//! How often each claim is retrieved (OV170-076 S11, decision 9).
//!
//! Lookups add one to the count of every returned claim and remember the day. The request text
//! is never stored: only claim IDs, counts and dates. The file is derived state of this PC: it
//! is not canonical knowledge, it is not moved by a knowledge transfer, and losing it only
//! loses the counts. A failure to record never stops a lookup. Sessions update the file without
//! a lock, so two lookups at the same moment may lose one count (the file itself stays whole);
//! the counts are an approximation for cleanup suggestions. Companion hits count too, so a claim
//! shown with its subject is not called unused. `HIVE_KNOWLEDGE_USAGE=off` stops recording.

use super::Path;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Derived usage counts, relative to the user root.
pub(super) const USAGE_RELATIVE: &str = ".hive/state/knowledge-usage.json";
/// Largest usage file that is read; a larger one is treated as absent.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Environment switch that stops recording (`off`), for read-only environments.
const OFF_SWITCH: &str = "HIVE_KNOWLEDGE_USAGE";
/// Most claims the file keeps; the least recently used drop out first.
const MAX_CLAIMS: usize = 20_000;

/// One claim's count and last retrieval day.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct ClaimUse {
    pub(super) count: u64,
    /// Last retrieval day, `YYYY-MM-DD`.
    pub(super) last: String,
}

/// The whole usage file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct UsageLog {
    pub(super) schema_version: u32,
    /// Day counting started, `YYYY-MM-DD`: a claim without an entry was not retrieved since.
    pub(super) started: String,
    pub(super) claims: BTreeMap<String, ClaimUse>,
}

/// Read the usage file, or `None` when it is absent or unreadable.
pub(super) fn load(user_root: &Path) -> Option<UsageLog> {
    let path = user_root.join(USAGE_RELATIVE);
    if std::fs::metadata(&path).ok()?.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_slice::<UsageLog>(&std::fs::read(&path).ok()?)
        .ok()
        .filter(|log| log.schema_version == 1 && log.started.len() == 10)
}

fn save(user_root: &Path, log: &UsageLog) {
    let path = user_root.join(USAGE_RELATIVE);
    let Some(parent) = path.parent() else { return };
    if let Err(error) = std::fs::create_dir_all(parent) {
        note_refusal(&error);
        return;
    }
    let Ok(bytes) = serde_json::to_vec(log) else {
        return;
    };
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(error) = std::fs::write(&temporary, bytes) {
        note_refusal(&error);
    } else if std::fs::rename(&temporary, &path).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

/// A sandbox that allows reading only is named in the result; other failures stay silent.
fn note_refusal(error: &std::io::Error) {
    if hive_core::write_access::is_refusal(error) {
        hive_core::write_access::note_skipped("knowledge-usage-counts");
    }
}

/// Count one retrieval of each claim ID on `today`. Errors are ignored.
pub(super) fn record<'a>(user_root: &Path, ids: impl IntoIterator<Item = &'a str>, today: &str) {
    if std::env::var(OFF_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return;
    }
    let mut ids = ids.into_iter().peekable();
    if ids.peek().is_none() {
        return;
    }
    let mut log = load(user_root).unwrap_or_else(|| UsageLog {
        schema_version: 1,
        started: today.to_owned(),
        claims: BTreeMap::new(),
    });
    for id in ids {
        let entry = log.claims.entry(id.to_owned()).or_default();
        entry.count = entry.count.saturating_add(1);
        today.clone_into(&mut entry.last);
    }
    if log.claims.len() > MAX_CLAIMS {
        let mut by_day = log
            .claims
            .iter()
            .map(|(id, entry)| (entry.last.clone(), id.clone()))
            .collect::<Vec<_>>();
        by_day.sort();
        for (_, id) in by_day.iter().take(log.claims.len() - MAX_CLAIMS) {
            log.claims.remove(id);
        }
    }
    save(user_root, &log);
}

/// Count the claim hits of a retrieval result. Errors are ignored.
pub(super) fn record_hits(user_root: &Path, result: &Value, today: &str) {
    let Some(hits) = result["hits"].as_array() else {
        return;
    };
    let mut ids = hits
        .iter()
        .filter(|hit| hit["item_kind"] == "claim")
        .filter_map(|hit| hit["item_id"].as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    record(user_root, ids, today);
}

/// Keep only entries of claims that still exist (after an optimization commit).
pub(super) fn forget_missing(user_root: &Path, existing: &std::collections::BTreeSet<&str>) {
    let Some(mut log) = load(user_root) else {
        return;
    };
    let before = log.claims.len();
    log.claims.retain(|id, _| existing.contains(id.as_str()));
    if log.claims.len() != before {
        save(user_root, &log);
    }
}

#[cfg(test)]
mod tests {
    use super::{load, record, record_hits, USAGE_RELATIVE};
    use serde_json::json;

    #[test]
    fn counts_and_days_are_recorded_without_the_request() {
        let root = tempfile::tempdir().expect("root");
        record(root.path(), ["a", "b"], "2026-12-01");
        record_hits(
            root.path(),
            &json!({"query": "secret question", "hits": [
                {"item_kind": "claim", "item_id": "a"},
                {"item_kind": "claim", "item_id": "a"},
                {"item_kind": "wiki", "item_id": "page"}
            ]}),
            "2026-12-07",
        );
        let log = load(root.path()).expect("log");
        assert_eq!(log.started, "2026-12-01");
        assert_eq!(log.claims["a"].count, 2, "one lookup counts a claim once");
        assert_eq!(log.claims["a"].last, "2026-12-07");
        assert_eq!(log.claims["b"].last, "2026-12-01");
        assert!(!log.claims.contains_key("page"));
        let text = std::fs::read_to_string(root.path().join(USAGE_RELATIVE)).expect("file");
        assert!(!text.contains("secret"), "the request is never stored");
        std::fs::write(root.path().join(USAGE_RELATIVE), b"{broken").expect("break");
        record(root.path(), ["c"], "2026-12-08");
        assert_eq!(load(root.path()).expect("recovered").started, "2026-12-08");
    }
}
