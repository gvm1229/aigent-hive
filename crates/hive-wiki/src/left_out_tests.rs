use super::*;
use crate::collection::USER_ROOT_COLLECTION_ID;
use crate::rag::{
    plan_remember, AssertionStatus, ClaimKind, ClaimProvenance, RagVisibility, RememberRequest,
    RememberSourceKind, RetrievalRequest, RetrievalScope,
};
use crate::shared::{KnowledgeLanguage, KnowledgeVisibility, RegisteredProject};
use crate::store::RagStore;
use hive_core::sha256_digest;
use std::fs;
use std::path::PathBuf;

const WIKI: &str = ".hive/knowledge/Wiki";
const CLAIMS: &str = ".hive/knowledge/Claims/user-root";
const RAW: &str = ".hive/knowledge/Raw";

/// What a user can leave as `my-note.md`; `None` is a folder with a file in it.
fn shapes() -> Vec<(&'static str, Option<Vec<u8>>, LeftOutReason)> {
    let text = |value: &str| Some(value.as_bytes().to_vec());
    vec![
        (
            "no header",
            text("# My note\n\nhello\n"),
            LeftOutReason::NoHeader,
        ),
        ("empty", text(""), LeftOutReason::Empty),
        ("blank", text(" \n\n"), LeftOutReason::Empty),
        (
            "broken YAML",
            text("---\nid: [a\n---\nbody\n"),
            LeftOutReason::BrokenHeader,
        ),
        (
            "other keys",
            text("---\ntitle: x\n---\nbody\n"),
            LeftOutReason::BrokenHeader,
        ),
        (
            "cut off",
            text("---\nid: my-note\n"),
            LeftOutReason::BrokenHeader,
        ),
        (
            "CP949",
            Some(b"# \xb3\xbb \xb0\xa1\n".to_vec()),
            LeftOutReason::NotText,
        ),
        (
            "binary",
            Some((0..=255).cycle().take(4096).collect()),
            LeftOutReason::NotText,
        ),
        (
            "too large",
            Some(vec![b'a'; 3 * 1024 * 1024]),
            LeftOutReason::TooLarge,
        ),
        (
            "secret",
            // The first line of a key file, joined here so that no scanner takes it for a real one.
            text(&["-----BEGIN", "PRIVATE", "KEY-----\n"].join(" ")),
            LeftOutReason::LikelySecret,
        ),
        ("folder", None, LeftOutReason::WrongKind),
    ]
}

fn put(path: &Path, content: Option<&[u8]>) {
    if path.is_dir() {
        fs::remove_dir_all(path).unwrap();
    } else if path.exists() {
        fs::remove_file(path).unwrap();
    }
    if let Some(bytes) = content {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    } else {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("inside.txt"), b"mine").unwrap();
    }
}

fn assert_kept(path: &Path, content: Option<&[u8]>, label: &str) {
    match content {
        Some(bytes) => assert!(fs::read(path).unwrap() == bytes, "{label}: bytes changed"),
        None => assert_eq!(
            fs::read(path.join("inside.txt")).unwrap(),
            b"mine",
            "{label}"
        ),
    }
}

fn remember(store: &RagStore, key: &str, fact: &str) {
    let request = RememberRequest {
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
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
    };
    let revision = store.pending_index_base().unwrap().generation + 1;
    let claims = store.load_canonical_snapshot(revision).unwrap().claims;
    let plan = plan_remember(&claims, &request, revision).unwrap();
    assert_eq!(
        store.apply_remember_plans_or_defer(&[plan]).unwrap().1,
        None
    );
}

fn hits(store: &RagStore, query: &str) -> usize {
    let request = RetrievalRequest {
        scope: RetrievalScope::Global,
        current_collection_id: None,
        query: query.to_owned(),
        query_expansions: Vec::new(),
        top_k: 5,
        byte_budget: 4096,
        confidential_collection_id: None,
    };
    store.checked_retrieve(&request).unwrap().hits.len()
}

fn store() -> (tempfile::TempDir, RagStore) {
    let root = tempfile::tempdir().unwrap();
    let store = RagStore::open(root.path()).unwrap();
    store.ensure_registry().unwrap();
    remember(&store, "first", "Buttons are filled.");
    let _ = take_left_out_notes();
    (root, store)
}

fn page(id: &str) -> String {
    format!("---\nschema_version: 1\nid: {id}\nkind: concept\nsummary: {id} summary\ntags:\n- stable\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: '2026-08-01T00:00:00Z'\nupdated_at: '2026-08-01T00:00:00Z'\n---\n\nLanterns glow.\n")
}

fn note_at(path: &str, reason: LeftOutReason) -> LeftOutNote {
    LeftOutNote {
        path: path.to_owned(),
        folder: None,
        reason,
        moved_to: None,
    }
}

#[test]
fn a_user_note_never_stops_the_store_and_keeps_its_bytes() {
    for folder in [WIKI, CLAIMS] {
        for (shape, content, reason) in shapes() {
            let label = format!("{shape} in {folder}");
            let (root, store) = store();
            let relative = format!("{folder}/my-note.md");
            let path = root.path().join(&relative);
            put(&path, content.as_deref());
            let expected = [note_at(&relative, reason)];

            assert_eq!(store.left_out_notes().unwrap(), expected, "{label}");
            assert_eq!(take_left_out_notes(), [], "{label}: a look leaves no trace");
            store
                .rebuild()
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!(take_left_out_notes(), expected, "{label}");
            assert_eq!(hits(&store, "filled buttons"), 1, "{label}");
            remember(&store, "second", "Cards have borders.");
            assert_eq!(hits(&store, "card borders"), 1, "{label}");

            // The path of an install and of a user setup.
            fs::remove_dir_all(root.path().join(".hive/index")).unwrap();
            store
                .ensure_user_setup_index()
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!(hits(&store, "filled buttons"), 1, "{label}");
            assert_kept(&path, content.as_deref(), &label);
        }
    }
}

#[test]
fn a_note_in_an_attached_project_is_named_with_its_folder() {
    let (_root, store) = store();
    let project = tempfile::tempdir().unwrap();
    put(
        &project.path().join(WIKI).join("lantern.md"),
        Some(page("lantern").as_bytes()),
    );
    put(
        &project.path().join(WIKI).join("my-note.md"),
        Some(b"hello"),
    );
    store
        .register_project_atomic(RegisteredProject {
            id: "my-project".into(),
            root: project.path().to_owned(),
            enabled: true,
            language: KnowledgeLanguage::En,
            visibility: KnowledgeVisibility::Shared,
        })
        .unwrap();
    store.rebuild().unwrap();
    let notes = store.left_out_notes().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].path, format!("{WIKI}/my-note.md"));
    let folder = PathBuf::from(notes[0].folder.as_deref().unwrap());
    assert_eq!(
        folder.canonicalize().unwrap(),
        project.path().canonicalize().unwrap()
    );
    assert_eq!(store.load_canonical_snapshot(1).unwrap().documents.len(), 1);
}

#[test]
fn unknown_claim_folders_and_a_file_in_the_place_of_a_folder_are_left_out() {
    let (root, store) = store();
    put(
        &root.path().join(".hive/knowledge/Claims/my-folder/a.md"),
        Some(b"mine"),
    );
    fs::write(root.path().join(WIKI), b"mine").unwrap();
    store.rebuild().unwrap();
    assert_eq!(
        take_left_out_notes(),
        [
            note_at(
                ".hive/knowledge/Claims/my-folder",
                LeftOutReason::UnknownCollection
            ),
            note_at(WIKI, LeftOutReason::WrongKind),
        ]
    );
    assert_eq!(hits(&store, "filled buttons"), 1);
}

/// Git and editors on Windows change line ends and add a byte order mark. That is still the
/// same knowledge.
#[test]
fn other_line_ends_and_a_byte_order_mark_keep_the_knowledge() {
    let (root, store) = store();
    let claim = only_claim(root.path());
    let windows = |text: String| format!("\u{feff}{}", text.replace('\n', "\r\n"));
    fs::write(&claim, windows(fs::read_to_string(&claim).unwrap())).unwrap();
    put(
        &root.path().join(WIKI).join("lantern.md"),
        Some(windows(page("lantern")).as_bytes()),
    );
    store.rebuild().unwrap();
    assert_eq!(take_left_out_notes(), []);
    assert_eq!(hits(&store, "filled buttons"), 1);
    assert_eq!(hits(&store, "lanterns glow"), 1);
}

fn only_claim(root: &Path) -> PathBuf {
    let mut files = fs::read_dir(root.join(CLAIMS)).unwrap();
    let path = files.next().unwrap().unwrap().path();
    assert!(files.next().is_none());
    path
}

#[test]
fn a_damaged_claim_is_kept_when_its_fact_is_recorded_again() {
    for (shape, content, reason) in shapes() {
        let (root, store) = store();
        let path = only_claim(root.path());
        let relative = format!("{CLAIMS}/{}", path.file_name().unwrap().to_string_lossy());
        put(&path, content.as_deref());
        store.rebuild().unwrap();
        assert_eq!(hits(&store, "filled buttons"), 0, "{shape}");
        let _ = take_left_out_notes();

        remember(&store, "first", "Buttons are filled.");
        assert_eq!(hits(&store, "filled buttons"), 1, "{shape}");
        let moved = take_left_out_notes()
            .into_iter()
            .find(|note| note.moved_to.is_some())
            .unwrap_or_else(|| panic!("{shape}: nothing was kept"));
        assert_eq!((moved.path, moved.reason), (relative, reason), "{shape}");
        let kept = moved.moved_to.unwrap();
        assert!(kept.starts_with(KEPT_RELATIVE), "{shape}: {kept}");
        assert_kept(&root.path().join(kept), content.as_deref(), shape);
    }
}

/// A fact that Hive wrote and cannot read for a moment is not left out: a new fact could
/// contradict it unseen.
#[cfg(windows)]
#[test]
fn a_held_claim_is_waited_for_and_a_held_note_is_left_out() {
    use std::os::windows::fs::OpenOptionsExt;
    let open_alone = |path: &Path| {
        fs::File::options()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap()
    };
    let (root, store) = store();
    let note = root.path().join(WIKI).join("my-note.md");
    put(&note, Some(b"hello"));
    let holder = open_alone(&note);
    store.rebuild().unwrap();
    assert_eq!(
        take_left_out_notes(),
        [note_at(
            &format!("{WIKI}/my-note.md"),
            LeftOutReason::Unreadable
        )]
    );
    drop(holder);
    let holder = open_alone(&only_claim(root.path()));
    let error = store.rebuild().unwrap_err().to_string();
    assert!(error.contains("another program may hold it"), "{error}");
    drop(holder);
    store.rebuild().unwrap();
    assert_eq!(hits(&store, "filled buttons"), 1);
}

#[cfg(unix)]
#[test]
fn a_link_is_never_followed() {
    let (root, store) = store();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("lantern.md");
    fs::write(&target, page("lantern")).unwrap();
    fs::create_dir_all(root.path().join(WIKI)).unwrap();
    std::os::unix::fs::symlink(&target, root.path().join(WIKI).join("lantern.md")).unwrap();
    store.rebuild().unwrap();
    assert_eq!(
        take_left_out_notes(),
        [note_at(
            &format!("{WIKI}/lantern.md"),
            LeftOutReason::WrongKind
        )]
    );
    assert_eq!(hits(&store, "lanterns glow"), 0);
}

/// The index and the checks of one project folder.
#[test]
fn a_user_note_never_stops_a_project_index() {
    for (folder, name) in [(WIKI, "my-note.md"), (RAW, "my-note.txt")] {
        for (shape, content, reason) in shapes() {
            // A folder is an ordinary part of the source folder, and its file is the note.
            let (name, reason) = match (folder, &content) {
                (RAW, None) => ("my-note.txt/inside.txt", LeftOutReason::NotAStoredSource),
                (RAW, Some(bytes)) if bytes.is_empty() => (name, LeftOutReason::Empty),
                (RAW, _) => (name, LeftOutReason::NotAStoredSource),
                _ => (name, reason),
            };
            let label = format!("{shape} in {folder}");
            let temporary = tempfile::tempdir().unwrap();
            let target = temporary.path().canonicalize().unwrap();
            fs::create_dir_all(target.join(RAW)).unwrap();
            fs::write(
                target.join(".hive/knowledge/suppression.yml"),
                "schema_version: 1\nentries: []\n",
            )
            .unwrap();
            put(
                &target.join(WIKI).join("lantern.md"),
                Some(page("lantern").as_bytes()),
            );
            let path = target.join(folder).join(name);
            if content.is_some() {
                put(&path, content.as_deref());
            } else {
                put(
                    &target.join(folder).join(name.split('/').next().unwrap()),
                    None,
                );
            }

            let outcome =
                crate::rebuild_index(&target).unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!((outcome.page_count, outcome.raw_count), (1, 0), "{label}");
            assert_eq!(crate::list_pages(&target, None, None, 5).unwrap().len(), 1);
            crate::read_page(&target, "lantern").unwrap();
            let _ = take_left_out_notes();
            let issues = crate::lint(&target).unwrap();
            let found = issues
                .iter()
                .filter(|issue| issue.code == "left-out-note")
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "{label}: {issues:?}");
            assert_eq!(found[0].locator, format!("{folder}/{name}"), "{label}");
            assert_eq!(found[0].severity, crate::LintSeverity::Warning);
            assert!(found[0].message.contains(reason.text(false)), "{label}");
            assert_eq!(take_left_out_notes(), [], "{label}");
        }
    }
}
