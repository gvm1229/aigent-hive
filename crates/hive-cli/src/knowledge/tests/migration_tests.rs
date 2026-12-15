//! Memory written by released binaries moves to this Hive without loss (OV170-077 PR 7).
//!
//! `tests/fixtures/knowledge-claim-migration/<version>/` holds the claim files a real released
//! binary wrote (`scripts/make-knowledge-claim-corpus.py`) and `expected.json`, what that binary
//! was asked to keep. Each copy is read by this Hive's own store and lookups: every key, fact,
//! kind, subject, replacement link, end date, review date, alias, pin and deprecation mark must
//! come back, the files must stay byte for byte, and a second pass must give the same result.

use super::*;
use hive_wiki::rag::{parse_claim_markdown, AssertionStatus, CanonicalClaim};
use std::collections::BTreeMap;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/knowledge-claim-migration")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("target folder");
    for entry in fs::read_dir(from).expect("fixture folder") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.is_dir() {
            copy_tree(&path, &to.join(entry.file_name()));
        } else {
            fs::copy(&path, to.join(entry.file_name())).expect("copy claim");
        }
    }
}

/// Every claim file under the user root, by path relative to it, with its bytes.
fn claim_bytes(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(folder: &Path, root: &Path, found: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(folder).expect("claims folder") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, root, found);
            } else if path.extension().is_some_and(|extension| extension == "md") {
                let relative = path
                    .strip_prefix(root)
                    .expect("inside root")
                    .to_string_lossy()
                    .replace('\\', "/");
                found.insert(relative, fs::read(&path).expect("claim bytes"));
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(&root.join(".hive/knowledge/Claims"), root, &mut found);
    found
}

fn parsed(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, CanonicalClaim> {
    files
        .iter()
        .map(|(locator, bytes)| {
            let text = std::str::from_utf8(bytes).expect("UTF-8 claim");
            let claim = parse_claim_markdown(locator, text)
                .unwrap_or_else(|error| panic!("{locator}: {error}"));
            (claim.claim_id.clone(), claim)
        })
        .collect()
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map_or_else(Vec::new, |items| items.iter().filter_map(text).collect())
}

/// Compare one stored claim with what the released binary was asked to keep.
fn check_claim(version: &str, key: &str, want: &Value, claim: &CanonicalClaim) {
    let label = format!("{version} {key}");
    assert_eq!(
        claim.claim_key,
        key.split('#').next().unwrap_or(key),
        "{label}"
    );
    assert_eq!(
        Some(claim.normalized_fact.clone()),
        text(&want["fact"]),
        "{label}"
    );
    assert_eq!(
        serde_json::to_value(claim.kind).expect("kind"),
        want["kind"],
        "{label}"
    );
    assert_eq!(claim.subject, text(&want["subject"]), "{label}");
    let state = want["state"].as_str().expect("state");
    assert_eq!(
        claim.status == AssertionStatus::Superseded,
        state == "superseded",
        "{label}: status {:?}",
        claim.status
    );
    assert_eq!(claim.replacement, text(&want["replacement"]), "{label}");
    if want.get("supersedes").is_some() {
        assert_eq!(claim.supersedes, strings(&want["supersedes"]), "{label}");
    }
    let lifetime = claim.lifetime.clone().unwrap_or_default();
    assert_eq!(lifetime.expires_at, text(&want["expires_at"]), "{label}");
    assert_eq!(
        lifetime.review_after,
        text(&want["review_after"]),
        "{label}"
    );
    assert_eq!(lifetime.aliases, strings(&want["aliases"]), "{label}");
    assert_eq!(lifetime.pinned, want["pin"] == true, "{label}");
    match (&lifetime.deprecated, state) {
        (Some(mark), "deprecated") => {
            assert_eq!(mark.replaced_by, text(&want["replaced_by"]), "{label}");
            assert!(!mark.reason.is_empty() && !mark.at.is_empty(), "{label}");
        }
        (None, "active" | "superseded") => {}
        (mark, state) => panic!("{label}: deprecation {mark:?} for state {state}"),
    }
}

fn retrieve(root: &Path, query: &str, extra: &[&str]) -> Value {
    let mut arguments = vec![
        "--user-root".to_owned(),
        root.to_string_lossy().into_owned(),
        "--target".to_owned(),
        root.to_string_lossy().into_owned(),
        "--scope".to_owned(),
        "auto".to_owned(),
        "--query".to_owned(),
        query.to_owned(),
    ];
    arguments.extend(extra.iter().map(|value| (*value).to_owned()));
    run_retrieve(&arguments)
        .unwrap_or_else(|error| panic!("retrieve {query}: {error}"))
        .data
        .expect("retrieve data")
}

fn hit_ids(data: &Value) -> Vec<String> {
    data["hits"].as_array().map_or_else(Vec::new, |hits| {
        hits.iter()
            .filter_map(|hit| text(&hit["item_id"]))
            .collect()
    })
}

/// One lookup pass: what each fact's own question returns, by claim key.
fn lookups(root: &Path, expected: &serde_json::Map<String, Value>) -> BTreeMap<String, Value> {
    let mut seen = BTreeMap::new();
    for (key, want) in expected {
        let id = text(&want["claim_id"]).expect("claim id");
        let fact = text(&want["fact"]).expect("fact");
        let data = retrieve(root, &fact, &[]);
        let ids = hit_ids(&data);
        if want["state"] == "active" {
            assert!(ids.contains(&id), "{key}: its own fact finds it: {ids:?}");
        } else {
            assert!(!ids.contains(&id), "{key}: retired claims are never hits");
        }
        let notes = data["hits"].as_array().map_or_else(Vec::new, |hits| {
            hits.iter()
                .filter_map(|hit| text(&hit["deprecated_note"]["claim_id"]))
                .collect::<Vec<_>>()
        });
        seen.insert(key.clone(), json!({"hits": ids, "notes": notes}));
    }
    seen
}

#[test]
fn memory_written_by_released_binaries_moves_without_loss() {
    let mut versions = fs::read_dir(fixtures())
        .expect("migration fixtures")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    versions.sort();
    assert!(
        versions.len() >= 2,
        "0.16.1 and a 0.17.0 numbered test: {versions:?}"
    );
    let mut lifetime_checked = false;
    for folder in versions {
        let version = folder
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        let document: Value =
            serde_json::from_slice(&fs::read(folder.join("expected.json")).expect("expected"))
                .expect("expected JSON");
        assert_eq!(document["binary_version"], version.as_str());
        let expected = document["claims"].as_object().expect("claims").clone();

        let user = temp_root();
        let root = user.path();
        write_user_setup(root, true);
        write_empty_knowledge(root);
        copy_tree(&folder.join("Claims"), &root.join(".hive/knowledge/Claims"));
        let original = claim_bytes(root);
        assert_eq!(
            original.len(),
            expected.len(),
            "{version}: one file per kept fact"
        );

        // 1. The current reader keeps every field the old binary wrote.
        let claims = parsed(&original);
        for (key, want) in &expected {
            let id = text(&want["claim_id"]).expect("claim id");
            let claim = claims
                .get(&id)
                .unwrap_or_else(|| panic!("{version} {key}: claim {id} is missing"));
            check_claim(&version, key, want, claim);
        }

        // 2. The store rebuilds its index from them and holds the same claims. The collection
        // registry is its own sampled kind (`schema-corpus/collections`); here it is made new.
        let store = RagStore::open(root).expect("store");
        store.ensure_registry().expect("registry");
        store.rebuild().expect("rebuild");
        let snapshot = store.load_canonical_snapshot(1_000).expect("snapshot");
        let stored = snapshot
            .claims
            .iter()
            .map(|claim| (claim.claim_id.clone(), claim.clone()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(stored, claims, "{version}: the store reads the same claims");

        // 3. Lookups: live facts are found, replaced and deprecated ones never return alone,
        // deprecated ones stay listed, and a replaced duplicate shows as its keeper's note.
        let first = lookups(root, &expected);
        let deprecated = expected
            .values()
            .filter(|want| want["state"] == "deprecated")
            .filter_map(|want| text(&want["claim_id"]))
            .collect::<Vec<_>>();
        if !deprecated.is_empty() {
            lifetime_checked = true;
            let listed = retrieve(root, "anything", &["--include-deprecated", "yes"]);
            let listed = listed["deprecated"]
                .as_array()
                .expect("deprecated list")
                .iter()
                .filter_map(|entry| text(&entry["claim_id"]))
                .collect::<Vec<_>>();
            for id in &deprecated {
                assert!(listed.contains(id), "{version}: {id} listed: {listed:?}");
            }
            for (key, want) in &expected {
                let Some(keeper) = text(&want["replaced_by"]) else {
                    continue;
                };
                let keeper_key = expected
                    .iter()
                    .find(|(_, other)| text(&other["claim_id"]).as_deref() == Some(&keeper))
                    .map(|(key, _)| key.clone())
                    .expect("keeper in expected");
                let notes = strings(&first[&keeper_key]["notes"]);
                let id = text(&want["claim_id"]).expect("id");
                assert!(
                    notes.contains(&id),
                    "{version} {key}: the keeper's hit names the claim it replaced: {notes:?}"
                );
            }
        }

        // 4. Nothing was rewritten, and a second pass gives the same answers.
        assert_eq!(
            claim_bytes(root),
            original,
            "{version}: claim files unchanged"
        );
        store.rebuild().expect("second rebuild");
        assert_eq!(lookups(root, &expected), first, "{version}: second pass");
        assert_eq!(claim_bytes(root), original, "{version}: still unchanged");
    }
    assert!(
        lifetime_checked,
        "a fixture with deprecation marks was checked"
    );
}

/// Local check on a copy of a real store (never the store itself): every claim file under
/// `HIVE_MIGRATION_COPY` (a copied `.hive/knowledge/Claims` folder) reads with this Hive.
/// Ignored in CI; run with `--ignored` and report counts only, never claim text.
#[test]
#[ignore = "reads a copied real store named by HIVE_MIGRATION_COPY"]
fn a_copied_real_store_reads_in_this_hive() {
    let Some(folder) = std::env::var_os("HIVE_MIGRATION_COPY").map(PathBuf::from) else {
        return;
    };
    let root = folder
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent);
    let root = root.expect("<root>/.hive/knowledge/Claims");
    let files = claim_bytes(root);
    let claims = parsed(&files);
    assert_eq!(
        claims.len(),
        files.len(),
        "every file is one distinct claim"
    );
    let deprecated = claims
        .values()
        .filter(|claim| {
            claim
                .lifetime
                .as_ref()
                .is_some_and(|lifetime| lifetime.deprecated.is_some())
        })
        .count();
    println!("claims {} deprecated {deprecated}", claims.len());
}
