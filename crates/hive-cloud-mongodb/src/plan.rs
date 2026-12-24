//! What a push stores, decided without a connection. The same rules as `hive_push` in
//! `crates/hive-cli/src/knowledge/cloud/schema.sql`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Most changes in one request, as in the SQL functions.
pub(crate) const MAX_ITEMS: usize = 500;
/// Text bytes of one page. The first row always travels, whatever its size.
pub(crate) const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// One change from a computer, with the names the SQL functions use.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PushItem {
    pub(crate) path: String,
    pub(crate) collection_id: String,
    pub(crate) content: String,
    pub(crate) sha256: String,
    pub(crate) base_version: u64,
    pub(crate) deleted: bool,
    pub(crate) computer_id: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct Outcome {
    pub(crate) path: String,
    pub(crate) status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<u64>,
}

pub(crate) struct Plan<'a> {
    /// One entry per sent change, in the sent order.
    pub(crate) outcomes: Vec<Outcome>,
    /// The newest stored change of each path.
    pub(crate) stored: Vec<(&'a PushItem, u64)>,
    pub(crate) last_version: u64,
}

/// Number the changes whose base is the stored version and refuse the others.
///
/// `current` holds the stored version of every path in `items` that exists.
pub(crate) fn decide(
    items: &[PushItem],
    mut current: HashMap<String, u64>,
    mut last_version: u64,
) -> Plan<'_> {
    let mut stored: HashMap<&str, (&PushItem, u64)> = HashMap::new();
    let mut outcomes = Vec::with_capacity(items.len());
    for item in items {
        let fits = current.get(&item.path).copied().unwrap_or(0) == item.base_version;
        if fits {
            last_version += 1;
            current.insert(item.path.clone(), last_version);
            stored.insert(&item.path, (item, last_version));
        }
        outcomes.push(Outcome {
            path: item.path.clone(),
            status: if fits { "stored" } else { "conflict" },
            version: fits.then_some(last_version),
        });
    }
    let mut stored: Vec<_> = stored.into_values().collect();
    stored.sort_unstable_by_key(|(_, version)| *version);
    Plan {
        outcomes,
        stored,
        last_version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SB-54: the shared cases that the Postgres functions also pass.
    #[test]
    fn the_shared_cases_get_the_shared_answers() {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/cloud/same-results.json"
        ))
        .unwrap();
        let mut current: HashMap<String, u64> = HashMap::new();
        let mut last = 0;
        let mut pushes = 0;
        for step in cases["steps"].as_array().unwrap() {
            let Some(items) = step.get("push") else {
                continue;
            };
            let items: Vec<PushItem> = serde_json::from_value(items.clone()).unwrap();
            let plan = decide(&items, current.clone(), last);
            assert_eq!(
                serde_json::to_value(&plan.outcomes).unwrap(),
                step["answer"]
            );
            for (item, version) in &plan.stored {
                current.insert(item.path.clone(), *version);
            }
            last = plan.last_version;
            pushes += 1;
        }
        assert!(pushes > 2);
    }

    #[test]
    fn a_path_sent_twice_is_stored_once_with_its_newest_text() {
        let item = |base_version, content: &str| PushItem {
            path: "a".into(),
            collection_id: "user-root".into(),
            content: content.into(),
            sha256: "sha256:x".into(),
            base_version,
            deleted: false,
            computer_id: "computer-1".into(),
        };
        let items = [item(0, "one"), item(1, "two"), item(1, "late")];
        let plan = decide(&items, HashMap::new(), 0);
        let shown: Vec<_> = plan.outcomes.iter().map(|one| one.version).collect();
        assert_eq!(shown, [Some(1), Some(2), None]);
        assert_eq!(plan.stored.len(), 1);
        assert_eq!(
            (plan.stored[0].0.content.as_str(), plan.stored[0].1),
            ("two", 2)
        );
        assert_eq!(plan.last_version, 2);
    }
}
