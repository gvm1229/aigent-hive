use super::*;
use crate::rag::{
    plan_remember, AssertionStatus, ClaimKind, ClaimProvenance, RagVisibility, RememberRequest,
    RememberSourceKind, RetrievalRequest, RetrievalScope,
};
use std::collections::BTreeMap;
use std::fs;

const INDEX_FILES: [&str; 4] = [
    RAG_DIRTY_RELATIVE,
    RAG_MANIFEST_RELATIVE,
    RAG_TRUST_RELATIVE,
    SHARED_INDEX_RELATIVE,
];
const DAMAGE: [&[u8]; 3] = [b"{{{ damaged \x00\xff", b"not: [what, hive, wrote\n", b""];

fn request(key: &str, fact: &str) -> RememberRequest {
    RememberRequest {
        collection_id: "user-root".to_owned(),
        claim_key: key.to_owned(),
        claim_id: None,
        locator: "auto".to_owned(),
        kind: ClaimKind::Preference,
        status: AssertionStatus::Verified,
        visibility: RagVisibility::Shared,
        normalized_fact: fact.to_owned(),
        subject: None,
        provenance: ClaimProvenance {
            source_kind: RememberSourceKind::UserStatement,
            summary: "User statement".to_owned(),
            locator: "user-statement".to_owned(),
            digest: sha256_digest(fact.as_bytes()),
        },
        sources: vec!["user-statement".to_owned()],
        supersedes: Vec::new(),
        expected_active_digest: None,
        observed_at: None,
        verified_at: None,
        lifetime: None,
    }
}

fn remember(store: &RagStore, key: &str, fact: &str) -> Option<String> {
    let revision = store.pending_index_base().unwrap().generation + 1;
    let claims = store.load_canonical_snapshot(revision).unwrap().claims;
    let plan = plan_remember(&claims, &request(key, fact), revision).unwrap();
    store.apply_remember_plans_or_defer(&[plan]).unwrap().1
}

fn store() -> (tempfile::TempDir, RagStore) {
    let root = tempfile::tempdir().unwrap();
    let store = RagStore::open(root.path()).unwrap();
    store.ensure_registry().unwrap();
    assert_eq!(remember(&store, "first", "Buttons are filled."), None);
    (root, store)
}

fn hits(store: &RagStore, query: &str) -> Result<usize, WikiError> {
    store
        .checked_retrieve(&RetrievalRequest {
            scope: RetrievalScope::Global,
            current_collection_id: None,
            query: query.to_owned(),
            query_expansions: Vec::new(),
            top_k: 5,
            byte_budget: 4096,
            confidential_collection_id: None,
        })
        .map(|result| result.hits.len())
}

fn markdown(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.join(".hive/knowledge")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    found
}

/// Holds one file the way a program without sharing does. Unix has no such lock.
#[cfg(windows)]
fn hold(root: &Path, relative: &str) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::File::options()
        .read(true)
        .share_mode(0)
        .open(root.join(relative))
        .unwrap()
}

#[test]
fn every_damaged_index_file_is_kept_aside_and_built_again_from_markdown() {
    for relative in INDEX_FILES {
        for bytes in DAMAGE {
            let (root, store) = store();
            let before = markdown(root.path());
            fs::write(root.path().join(relative), bytes).unwrap();
            let IndexReadiness::Rebuilt { set_aside, .. } = store.ensure_index_ready().unwrap()
            else {
                panic!("{relative} was not repaired");
            };
            let kept = set_aside
                .iter()
                .find(|file| file.path == relative)
                .unwrap_or_else(|| panic!("{relative} was not kept"));
            assert_eq!(fs::read(root.path().join(&kept.moved_to)).unwrap(), bytes);
            assert_eq!(set_aside.len(), 1, "{relative}: {set_aside:?}");
            assert_eq!(hits(&store, "filled buttons").unwrap(), 1);
            assert_eq!(markdown(root.path()), before);
            assert_eq!(store.ensure_index_ready().unwrap(), IndexReadiness::Ready);
        }
    }
}

#[test]
fn all_index_files_damaged_at_once_are_built_again() {
    let (root, store) = store();
    for relative in INDEX_FILES {
        fs::write(root.path().join(relative), DAMAGE[0]).unwrap();
    }
    store.rebuild().unwrap();
    assert_eq!(hits(&store, "filled buttons").unwrap(), 1);
}

#[test]
fn a_truncated_or_missing_database_is_built_again() {
    let (root, store) = store();
    let path = root.path().join(SHARED_INDEX_RELATIVE);
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(
        store.ensure_index_ready().unwrap(),
        IndexReadiness::Rebuilt { .. }
    ));
    fs::remove_file(&path).unwrap();
    let IndexReadiness::Rebuilt { set_aside, .. } = store.ensure_index_ready().unwrap() else {
        panic!("missing database was not built");
    };
    assert_eq!(set_aside, []);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn an_intact_index_of_another_schema_is_replaced_without_a_quarantine_copy() {
    let (root, store) = store();
    let manifest_path = root.path().join(RAG_MANIFEST_RELATIVE);
    let trust_path = root.path().join(RAG_TRUST_RELATIVE);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["schema_version"] = 5.into();
    let bytes = serde_json::to_vec(&manifest).unwrap();
    fs::write(&manifest_path, &bytes).unwrap();
    let mut binding = readable_binding(&fs::read(&trust_path).unwrap()).unwrap();
    binding.manifest_digest = sha256_digest(&bytes);
    fs::write(&trust_path, json_bytes(&binding, "trust").unwrap()).unwrap();
    assert!(hits(&store, "filled buttons").is_err());
    let IndexReadiness::Rebuilt { set_aside, .. } = store.ensure_index_ready().unwrap() else {
        panic!("older schema was not replaced");
    };
    assert_eq!(set_aside, []);
    assert_eq!(hits(&store, "filled buttons").unwrap(), 1);
}

#[test]
fn a_new_write_over_an_unreadable_journal_goes_through() {
    let (root, store) = store();
    fs::write(root.path().join(RAG_DIRTY_RELATIVE), DAMAGE[0]).unwrap();
    store.ensure_registry().unwrap();
    assert!(!root.path().join(RAG_DIRTY_RELATIVE).exists());
}

#[test]
fn setup_continues_over_every_damaged_index_file() {
    for relative in INDEX_FILES {
        let (root, store) = store();
        fs::write(root.path().join(relative), DAMAGE[1]).unwrap();
        store.ensure_user_setup_index().unwrap();
        assert_eq!(hits(&store, "filled buttons").unwrap(), 1, "{relative}");
        assert!(root.path().join(".hive/quarantine").is_dir(), "{relative}");
    }
}

#[test]
fn a_malformed_collection_list_stops_the_repair_before_any_file_moves() {
    let (root, store) = store();
    fs::write(root.path().join(SHARED_INDEX_RELATIVE), DAMAGE[0]).unwrap();
    let list = root.path().join(crate::store::COLLECTION_REGISTRY_RELATIVE);
    fs::write(&list, b"not a list").unwrap();
    assert!(store.ensure_index_ready().is_err());
    assert_eq!(
        fs::read(root.path().join(SHARED_INDEX_RELATIVE)).unwrap(),
        DAMAGE[0]
    );
    assert_eq!(fs::read(list).unwrap(), b"not a list");
}

/// OV170-361: one ruined claim no longer keeps the damaged index and every other fact away.
#[test]
fn a_ruined_claim_is_left_out_of_the_repair_and_keeps_its_bytes() {
    let (root, store) = store();
    let claim = markdown(root.path()).into_keys().next().unwrap();
    assert_eq!(remember(&store, "second", "Cards have borders."), None);
    fs::write(root.path().join(SHARED_INDEX_RELATIVE), DAMAGE[0]).unwrap();
    fs::write(&claim, b"not a claim").unwrap();
    assert!(matches!(
        store.ensure_index_ready().unwrap(),
        IndexReadiness::Rebuilt { .. }
    ));
    assert_eq!(hits(&store, "filled buttons").unwrap(), 0);
    assert_eq!(hits(&store, "card borders").unwrap(), 1);
    assert_eq!(crate::left_out::take_left_out_notes().len(), 1);
    assert_eq!(fs::read(claim).unwrap(), b"not a claim");
}

#[cfg(windows)]
#[test]
fn facts_are_kept_in_markdown_while_another_program_holds_the_index() {
    for held in [SHARED_INDEX_RELATIVE, RAG_MANIFEST_RELATIVE] {
        let (root, store) = store();
        let before = markdown(root.path());
        let holder = hold(root.path(), held);
        assert!(matches!(
            store.ensure_index_ready().unwrap(),
            IndexReadiness::Unavailable(_)
        ));
        assert!(remember(&store, "second", "Corners are rounded.").is_some());
        assert!(remember(&store, "third", "Shadows are soft.").is_some());
        assert_eq!(markdown(root.path()).len(), before.len() + 2);
        // Still held: nothing is lost and the reason stays.
        assert!(matches!(
            store.ensure_index_ready().unwrap(),
            IndexReadiness::Unavailable(_)
        ));
        drop(holder);
        let IndexReadiness::Rebuilt { set_aside, .. } = store.ensure_index_ready().unwrap() else {
            panic!("the released index was not built");
        };
        assert_eq!(set_aside, []);
        for query in ["filled buttons", "rounded corners", "soft shadows"] {
            assert_eq!(hits(&store, query).unwrap(), 1, "{query}");
        }
    }
}

/// A reader that shares reads but not deletion: the index looks healthy until it is replaced.
#[cfg(windows)]
#[test]
fn a_fact_is_kept_when_only_replacing_the_index_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let (root, store) = store();
    let holder = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(root.path().join(SHARED_INDEX_RELATIVE))
        .unwrap();
    assert_eq!(store.ensure_index_ready().unwrap(), IndexReadiness::Ready);
    assert!(remember(&store, "second", "Corners are rounded.").is_some());
    drop(holder);
    store.ensure_index_ready().unwrap();
    assert_eq!(hits(&store, "rounded corners").unwrap(), 1);
}

#[cfg(unix)]
#[test]
fn a_file_this_account_may_not_read_moves_aside() {
    use std::os::unix::fs::PermissionsExt;
    let (root, store) = store();
    let path = root.path().join(SHARED_INDEX_RELATIVE);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    store.ensure_index_ready().unwrap();
    assert_eq!(hits(&store, "filled buttons").unwrap(), 1);
}

#[test]
fn a_journal_that_outlived_its_trust_record_still_recovers() {
    let (root, store) = store();
    store
        .begin_external_canonical_mutation(&[(
            PathBuf::from(super::super::COLLECTION_REGISTRY_RELATIVE),
            fs::read(root.path().join(super::super::COLLECTION_REGISTRY_RELATIVE)).unwrap(),
        )])
        .unwrap();
    fs::write(root.path().join(RAG_TRUST_RELATIVE), DAMAGE[0]).unwrap();
    store.ensure_index_ready().unwrap();
    assert_eq!(hits(&store, "filled buttons").unwrap(), 1);
}

fn link(target: &Path, at: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, at).is_ok();
    // Windows allows links only to some accounts; the folder case below always runs.
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(target, at).is_ok();
}

/// Every entry point that repairs or defers refuses the object and touches nothing.
fn assert_refused(root: &Path, store: &RagStore, relative: &str) {
    let refused = |error: WikiError| assert!(error.is_unsafe_index_path(), "{relative}: {error}");
    let before = markdown(root);
    refused(store.ensure_index_ready().unwrap_err());
    refused(store.rebuild().unwrap_err());
    refused(store.ensure_user_setup_index().unwrap_err());
    refused(store.preview_setup_index_rebuild().unwrap_err());
    let plan = plan_remember(&[], &request("second", "Corners are rounded."), 9).unwrap();
    refused(store.apply_remember_plans_or_defer(&[plan]).unwrap_err());
    assert_eq!(markdown(root), before, "{relative}");
    assert!(!root.join(".hive/quarantine").exists(), "{relative}");
}

#[test]
fn a_link_at_an_index_path_is_refused_and_never_moved_or_followed() {
    for relative in INDEX_FILES {
        for damaged in [false, true] {
            let (root, store) = store();
            let outside = tempfile::tempdir().unwrap();
            let target = outside.path().join("outside");
            let path = root.path().join(relative);
            let bytes = if damaged || relative == RAG_DIRTY_RELATIVE {
                DAMAGE[0].to_vec()
            } else {
                fs::read(&path).unwrap()
            };
            fs::write(&target, &bytes).unwrap();
            let _ = fs::remove_file(&path);
            if !link(&target, &path) {
                return;
            }
            assert_refused(root.path(), &store, relative);
            assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
            assert_eq!(fs::read(&target).unwrap(), bytes);
            assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
        }
    }
}

#[test]
fn a_folder_at_an_index_path_is_refused_and_stays() {
    for relative in INDEX_FILES {
        let (root, store) = store();
        let path = root.path().join(relative);
        let _ = fs::remove_file(&path);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("kept"), b"user data").unwrap();
        assert_refused(root.path(), &store, relative);
        assert_eq!(fs::read(path.join("kept")).unwrap(), b"user data");
    }
}

#[test]
fn a_link_or_folder_at_the_lock_path_is_refused_and_stays() {
    let (root, store) = store();
    let lock = root.path().join(".hive/index/.knowledge.lock");
    fs::create_dir(&lock).unwrap();
    assert!(store.rebuild().unwrap_err().is_unsafe_index_path());
    assert!(lock.is_dir());
    fs::remove_dir(&lock).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("outside");
    fs::write(&target, DAMAGE[0]).unwrap();
    if link(&target, &lock) {
        assert!(store.rebuild().unwrap_err().is_unsafe_index_path());
        assert!(fs::symlink_metadata(&lock).unwrap().is_symlink());
        assert_eq!(fs::read(&target).unwrap(), DAMAGE[0]);
    }
}

#[path = "unlocked_tests.rs"]
mod unlocked;
