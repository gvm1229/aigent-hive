use super::*;
use crate::collection::{CollectionKind, CollectionVisibility};
use crate::rag::{
    claim_digest, render_claim_markdown, AssertionStatus, CanonicalClaim, ClaimDeprecation,
    ClaimKind, ClaimLifetime, ClaimProvenance, RagVisibility, RememberSourceKind,
};
use crate::store::{CollectionRegistration, RagStore};
use std::fs;
use tempfile::TempDir;

const EMPTY_LEDGER: &str = "schema_version: 1\nentries: []\n";

pub(in crate::bundle_store) fn project_id() -> String {
    format!("collection-{}", "a".repeat(64))
}

pub(in crate::bundle_store) fn knowledge_folder() -> TempDir {
    let folder = tempfile::tempdir().expect("temporary folder");
    fs::create_dir_all(folder.path().join(".hive/config")).expect("config");
    fs::create_dir_all(folder.path().join(WIKI_RELATIVE)).expect("Wiki");
    fs::create_dir_all(folder.path().join(".hive/knowledge/Raw")).expect("Raw");
    fs::write(folder.path().join(SUPPRESSION_RELATIVE), EMPTY_LEDGER).expect("ledger");
    folder
}

pub(in crate::bundle_store) fn claim(collection_id: &str, id: char, fact: &str) -> CanonicalClaim {
    let claim_id = format!("claim-{}", id.to_string().repeat(64));
    let mut claim = CanonicalClaim {
        locator: format!("{CLAIMS_RELATIVE}/{collection_id}/{claim_id}.md"),
        claim_id,
        claim_key: format!("tests.cloud-{id}"),
        collection_id: collection_id.to_owned(),
        document_id: None,
        kind: ClaimKind::Decision,
        status: AssertionStatus::UserStated,
        visibility: RagVisibility::ProjectPrivate,
        normalized_fact: fact.to_owned(),
        subject: None,
        provenance: ClaimProvenance {
            source_kind: RememberSourceKind::UserStatement,
            summary: "cloud sync fixture".to_owned(),
            locator: "request:cloud".to_owned(),
            digest: sha256_digest(b"cloud"),
        },
        scan_metadata: None,
        revision: 1,
        sources: Vec::new(),
        supersedes: Vec::new(),
        replacement: None,
        observed_at: None,
        verified_at: None,
        digest: String::new(),
        lifetime: None,
    };
    claim.digest = claim_digest(&claim);
    claim
}

fn page(id: &str, body: &str) -> String {
    format!("---\nschema_version: 1\nid: {id}\nkind: concept\nsummary: {id} summary\ntags:\n- stable\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: '2026-08-01T00:00:00Z'\nupdated_at: '2026-08-01T00:00:00Z'\n---\n\n{body}\n")
}

/// The cloud tables with the same compare-and-swap rule as `hive_push`.
#[derive(Default)]
pub(in crate::bundle_store) struct Cloud {
    version: u64,
    items: BTreeMap<String, CloudItem>,
}

impl Cloud {
    fn push(&mut self, upload: &CloudUpload) -> Option<u64> {
        let current = self.items.get(&upload.path).map_or(0, |item| item.version);
        if current != upload.base_version {
            return None;
        }
        self.version += 1;
        self.items.insert(
            upload.path.clone(),
            CloudItem {
                path: upload.path.clone(),
                collection_id: upload.collection_id.clone(),
                content: upload.content.clone(),
                sha256: upload.sha256.clone(),
                version: self.version,
                deleted: upload.deleted,
            },
        );
        Some(self.version)
    }

    fn since(&self, version: u64) -> Vec<CloudItem> {
        self.items
            .values()
            .filter(|item| item.version > version)
            .cloned()
            .collect()
    }

    fn live(&self) -> BTreeMap<String, String> {
        self.items
            .iter()
            .filter(|(path, item)| !item.deleted && !is_record_path(path))
            .map(|(path, item)| (path.clone(), item.content.clone()))
            .collect()
    }
}

pub(in crate::bundle_store) struct Computer {
    pub(in crate::bundle_store) root: TempDir,
    pub(in crate::bundle_store) state: CloudState,
}

impl Computer {
    pub(in crate::bundle_store) fn new() -> Self {
        let root = knowledge_folder();
        RagStore::open(root.path())
            .expect("open store")
            .ensure_registry()
            .expect("registry");
        Self {
            root,
            state: CloudState::default(),
        }
    }

    pub(in crate::bundle_store) fn attach_project(&self, folder: &Path) {
        RagStore::open(self.root.path())
            .expect("open store")
            .register_collection(CollectionRegistration {
                collection_id: Some(project_id()),
                kind: CollectionKind::RegisteredProject,
                state: CollectionState::Attached,
                aliases: vec!["project-alpha".to_owned()],
                local_locator: Some(folder.to_path_buf()),
                source_project_id: Some("project-alpha".to_owned()),
                default_visibility: CollectionVisibility::ProjectPrivate,
                portable_identity: None,
                reviewed_inventory_digest: None,
            })
            .expect("attach project");
    }

    pub(in crate::bundle_store) fn write_claim(&self, claim: &CanonicalClaim) {
        let path = self.root.path().join(&claim.locator);
        fs::create_dir_all(path.parent().expect("parent")).expect("claim folder");
        fs::write(path, render_claim_markdown(claim).expect("render")).expect("claim");
        self.rebuild();
    }

    pub(in crate::bundle_store) fn write_page(&self, id: &str, body: &str) {
        fs::write(self.page_path(id), page(id, body)).expect("page");
        self.rebuild();
    }

    pub(in crate::bundle_store) fn page_path(&self, id: &str) -> PathBuf {
        self.root
            .path()
            .join(WIKI_RELATIVE)
            .join(format!("{id}.md"))
    }

    pub(in crate::bundle_store) fn rebuild(&self) {
        RagStore::open(self.root.path())
            .expect("open store")
            .rebuild()
            .expect("rebuild index");
    }

    fn run(
        &self,
        pulled: &[CloudItem],
        decisions: &BTreeMap<String, CloudDecision>,
        policy: CloudPolicy,
        mode: CloudSyncMode,
    ) -> Result<CloudSyncOutcome, WikiError> {
        sync_cloud_local(
            self.root.path(),
            &CloudSyncRequest {
                state: &self.state,
                pulled,
                decisions,
                policy,
                projects: &CloudProjects::default(),
                complete: false,
            },
            mode,
        )
    }

    pub(in crate::bundle_store) fn sync_with(
        &mut self,
        cloud: &mut Cloud,
        decisions: &BTreeMap<String, CloudDecision>,
        policy: CloudPolicy,
    ) -> CloudSyncOutcome {
        let from = cloud_pull_from(self.root.path(), &self.state).expect("pull version");
        let outcome = self
            .run(&cloud.since(from), decisions, policy, CloudSyncMode::Apply)
            .expect("sync");
        self.state = outcome.state.clone();
        for upload in &outcome.uploads {
            let version = cloud
                .push(upload)
                .expect("no other computer sent in between");
            upload.accepted(&mut self.state, version);
        }
        RagStore::open(self.root.path())
            .expect("open store")
            .validate_current()
            .expect("index matches the canonical files");
        outcome
    }

    pub(in crate::bundle_store) fn sync(&mut self, cloud: &mut Cloud) -> CloudSyncOutcome {
        self.sync_with(cloud, &BTreeMap::new(), CloudPolicy::default())
    }

    pub(in crate::bundle_store) fn files(&self) -> BTreeMap<String, String> {
        let path = crate::shared::canonical_root(self.root.path()).expect("root");
        let root = pin_absolute_directory(&path, "root").expect("pin");
        let registry = load_registry(&path, &root).expect("registry").registry;
        let roots = visible_roots(&root, &registry).expect("roots");
        LocalFiles::read(&roots, &registry)
            .expect("files")
            .files
            .into_iter()
            .map(|(path, bytes)| (path, String::from_utf8(bytes).expect("UTF-8")))
            .collect()
    }
}

pub(in crate::bundle_store) fn claim_path(claim: &CanonicalClaim) -> String {
    format!(
        "{PORTABLE_COLLECTIONS}{}/Claims/{}.md",
        claim.collection_id, claim.claim_id
    )
}

pub(in crate::bundle_store) fn page_portable(id: &str) -> String {
    format!("{PORTABLE_COLLECTIONS}{USER_ROOT_COLLECTION_ID}/Wiki/{id}.md")
}

#[test]
fn two_computers_share_additions_changes_and_deletions() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    first.write_claim(&claim("user-root", 'a', "가짜 사실 하나."));
    first.write_page("guide", "First text.");
    first.sync(&mut cloud);
    let joined = second.sync(&mut cloud);
    assert!(joined.canonical_mutation);
    assert_eq!(first.files(), second.files());
    assert_eq!(cloud.live(), second.files());

    second.write_page("guide", "Second text.");
    second.sync(&mut cloud);
    fs::remove_file(first.root.path().join(claim("user-root", 'a', "").locator))
        .expect("forget claim");
    first.rebuild();
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    assert_eq!(first.files(), second.files());
    assert_eq!(cloud.live(), first.files());
    assert_eq!(first.files().len(), 2, "one page and one ledger remain");

    let before = cloud.version;
    for computer in [&mut first, &mut second] {
        let settled = computer.sync(&mut cloud);
        assert!(!settled.canonical_mutation && settled.uploads.is_empty());
    }
    assert_eq!(cloud.version, before);
}

#[test]
fn a_preview_changes_nothing_and_names_what_apply_would_do() {
    let mut cloud = Cloud::default();
    let (mut first, second) = (Computer::new(), Computer::new());
    first.write_page("guide", "Text.");
    first.sync(&mut cloud);
    let before = second.files();
    let preview = second
        .run(
            &cloud.since(0),
            &BTreeMap::new(),
            CloudPolicy::default(),
            CloudSyncMode::Preview,
        )
        .expect("preview");
    assert_eq!(preview.written, [page_portable("guide")]);
    assert!(!preview.canonical_mutation);
    assert_eq!(second.files(), before);
}

#[test]
fn different_edits_wait_for_the_user_and_both_answers_work() {
    for answer in [CloudDecision::KeepLocal, CloudDecision::UseCloud] {
        let mut cloud = Cloud::default();
        let (mut first, mut second) = (Computer::new(), Computer::new());
        first.write_page("guide", "Start.");
        first.sync(&mut cloud);
        second.sync(&mut cloud);
        first.write_page("guide", "From first.");
        second.write_page("guide", "From second.");
        first.sync(&mut cloud);
        let conflicted = second.sync(&mut cloud);
        let path = page_portable("guide");
        assert_eq!(
            conflicted.state.conflicts[&path].kind,
            CloudConflictKind::BothChanged
        );
        assert!(second.files()[&path].contains("From second."), "kept here");
        assert_eq!(conflicted.uploads, Vec::new());

        second.sync_with(
            &mut cloud,
            &BTreeMap::from([(path.clone(), answer)]),
            CloudPolicy::default(),
        );
        first.sync(&mut cloud);
        let expected = match answer {
            CloudDecision::KeepLocal => "From second.",
            _ => "From first.",
        };
        assert!(first.files()[&path].contains(expected));
        assert_eq!(first.files(), second.files());
        assert!(second.state.conflicts.is_empty());
    }
}

#[test]
fn claims_that_differ_only_in_lifetime_merge_without_a_question() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let plain = claim("user-root", 'a', "Same fact.");
    first.write_claim(&plain);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let mut pinned = plain.clone();
    pinned.lifetime = Some(ClaimLifetime {
        pinned: true,
        ..ClaimLifetime::default()
    });
    first.write_claim(&pinned);
    let mut retired = plain;
    retired.lifetime = Some(ClaimLifetime {
        deprecated: Some(ClaimDeprecation {
            at: "2026-12-24T00:00:00Z".to_owned(),
            reason: "no longer true".to_owned(),
            replaced_by: None,
        }),
        ..ClaimLifetime::default()
    });
    second.write_claim(&retired);
    first.sync(&mut cloud);
    let merged = second.sync(&mut cloud);
    assert!(merged.state.conflicts.is_empty());
    first.sync(&mut cloud);
    assert_eq!(first.files(), second.files());
    let text = &first.files()[&claim_path(&retired)];
    assert!(text.contains("no longer true") && text.contains("pinned"));
}

/// SB-47: an old computer has the same facts in the formats of an older Hive.
#[test]
fn sb47_the_same_facts_in_an_older_format_are_no_conflict() {
    let old = claim("user-root", 'a', "Same fact.");
    let mut current = old.clone();
    current.subject = Some("tools/editor".to_owned());
    current.revision += 4;
    current.lifetime = Some(ClaimLifetime {
        recorded_at: Some("2026-12-24T00:00:00Z".to_owned()),
        ..ClaimLifetime::default()
    });
    current.digest = claim_digest(&current);
    let version = |claim: &CanonicalClaim| {
        let text = render_claim_markdown(claim).expect("render");
        text.lines().nth(1).expect("version").to_owned()
    };
    assert_eq!(version(&old), "schema_version: 1");
    assert_eq!(version(&current), "schema_version: 3");
    // Whichever side comes first, both computers end with the newer format.
    for newer_first in [true, false] {
        let mut cloud = Cloud::default();
        let (mut first, mut second) = (Computer::new(), Computer::new());
        first.write_claim(if newer_first { &current } else { &old });
        second.write_claim(if newer_first { &old } else { &current });
        first.sync(&mut cloud);
        let met = second.sync(&mut cloud);
        assert!(met.state.conflicts.is_empty(), "newer first: {newer_first}");
        first.sync(&mut cloud);
        assert_eq!(first.files(), second.files());
        assert_eq!(
            first.files()[&claim_path(&current)],
            render_claim_markdown(&current).expect("render")
        );
        for computer in [&mut first, &mut second] {
            let settled = computer.sync(&mut cloud);
            assert!(!settled.canonical_mutation && settled.uploads.is_empty());
        }
    }
    // Another subject, or another fact, still is the user's decision.
    let mut other = current.clone();
    other.subject = Some("tools/terminal".to_owned());
    other.digest = claim_digest(&other);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    first.write_claim(&current);
    second.write_claim(&other);
    first.sync(&mut cloud);
    assert_eq!(second.sync(&mut cloud).state.conflicts.len(), 1);
}

#[test]
fn a_failed_write_restores_files_index_and_state() {
    let mut cloud = Cloud::default();
    let (mut first, second) = (Computer::new(), Computer::new());
    first.write_page("guide", "Text.");
    first.write_claim(&claim("user-root", 'a', "A fact."));
    first.sync(&mut cloud);
    second.write_page("mine", "Stays.");
    let before = second.files();
    super::super::FAIL_AFTER_CANONICAL_WRITES.with(|failure| failure.set(true));
    let failed = second.run(
        &cloud.since(0),
        &BTreeMap::new(),
        CloudPolicy::default(),
        CloudSyncMode::Apply,
    );
    assert!(failed.is_err());
    assert_eq!(second.files(), before);
    RagStore::open(second.root.path())
        .expect("open store")
        .validate_current()
        .expect("index restored");
}

#[test]
fn a_mass_deletion_stops_before_any_change() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    for n in 0..12 {
        fs::write(
            first.page_path(&format!("p{n}")),
            page(&format!("p{n}"), "x"),
        )
        .expect("page");
    }
    first.rebuild();
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    for n in 0..12 {
        fs::remove_file(first.page_path(&format!("p{n}"))).expect("remove");
    }
    first.rebuild();
    let stopped = first.sync(&mut cloud);
    assert!(stopped.mass_delete && stopped.uploads.is_empty());
    let allowed = CloudPolicy {
        allow_mass_delete: true,
        ..CloudPolicy::default()
    };
    first.sync_with(&mut cloud, &BTreeMap::new(), allowed);
    let kept = second.files();
    assert!(second.sync(&mut cloud).mass_delete);
    assert_eq!(second.files(), kept);
    second.sync_with(&mut cloud, &BTreeMap::new(), allowed);
    assert_eq!(second.files(), first.files());
}

#[test]
fn tampered_cloud_content_is_refused_whole() {
    let mut cloud = Cloud::default();
    let (mut first, second) = (Computer::new(), Computer::new());
    first.write_page("guide", "Text.");
    first.sync(&mut cloud);
    let before = second.files();
    let good = cloud.items[&page_portable("guide")].clone();
    let mut bad = Vec::new();
    for path in [
        ".hive/portable/collections/user-root/Wiki/../../evil.md",
        ".hive/portable/collections/user-root/Wiki/other.md",
        ".hive/portable/collections/user-root/Merge/x.json",
        ".hive/portable/collections/collection-unknown/Wiki/guide.md",
        ".hive/portable/collections/user-root/Wiki/a\\guide.md",
        "C:/Users/guide.md",
    ] {
        bad.push(CloudItem {
            path: path.to_owned(),
            ..good.clone()
        });
    }
    bad.push(CloudItem {
        content: good.content.replace("Text.", "Changed."),
        ..good.clone()
    });
    bad.push(CloudItem {
        version: 0,
        ..good.clone()
    });
    for item in bad {
        let path = item.path.clone();
        let result = second.run(
            &[item],
            &BTreeMap::new(),
            CloudPolicy::default(),
            CloudSyncMode::Apply,
        );
        assert!(result.is_err(), "accepted {path}");
        assert_eq!(second.files(), before);
    }
    assert!(second
        .run(
            &[good.clone(), good],
            &BTreeMap::new(),
            CloudPolicy::default(),
            CloudSyncMode::Apply
        )
        .is_err());
}

#[test]
fn project_knowledge_waits_for_its_folder_and_no_path_or_secret_leaves() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let (here, there) = (knowledge_folder(), knowledge_folder());
    first.attach_project(here.path());
    fs::write(
        here.path().join(WIKI_RELATIVE).join("design.md"),
        page("design", "Project text."),
    )
    .expect("project page");
    let mut confidential = claim(&project_id(), 'c', "A confidential project fact.");
    confidential.visibility = RagVisibility::Confidential;
    confidential.digest = claim_digest(&confidential);
    first.write_claim(&confidential);
    let mut bound = claim("user-root", 'd', "Names a folder.");
    bound.provenance.locator = "C:/Users/someone/file.md".to_owned();
    bound.digest = claim_digest(&bound);
    first.write_claim(&bound);
    let sent = first.sync(&mut cloud);
    assert_eq!(sent.withheld, [claim_path(&bound)]);
    let folder = here
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let user = first
        .root
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    for item in cloud.items.values() {
        for text in [&item.path, &item.content] {
            assert!(!text.contains(&folder) && !text.contains(&user) && !text.contains("C:/"));
        }
    }

    let waiting = second.sync(&mut cloud);
    assert_eq!(waiting.without_folder, 2, "one page and one ledger");
    assert!(second.files().contains_key(&claim_path(&confidential)));
    second.attach_project(there.path());
    second.sync(&mut cloud);
    assert!(there.path().join(WIKI_RELATIVE).join("design.md").is_file());

    // The folder disappears on the first computer: nothing may be deleted in the cloud.
    drop(here);
    let gone = first.sync(&mut cloud);
    assert_eq!(gone.uploads, Vec::new());
    assert!(cloud
        .live()
        .keys()
        .any(|path| path.ends_with("/Wiki/design.md")));
}

/// OV170-412: a text that names a folder stays here as the user wrote it. Everything else about
/// the file goes on: it is received, compared and sent again once the folder is out of it.
#[test]
fn a_text_that_names_a_folder_stays_here_unchanged() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let own = first.root.path().join("work").display().to_string();
    first.write_page("mine", &format!("The code is in {own}."));
    first.write_page("other", "On the Mac it is in /Users/someone/app.");
    first.write_page("shared", "Settings live in ~/.hive.");
    let fact = claim("user-root", 'f', "Projects live below D:/work/clients.");
    first.write_claim(&fact);
    let before = first.files();
    let sent = first.sync(&mut cloud);
    let mut withheld = sent.withheld.clone();
    withheld.sort();
    let mut expected = vec![
        claim_path(&fact),
        page_portable("mine"),
        page_portable("other"),
    ];
    expected.sort();
    assert_eq!(withheld, expected);
    assert_eq!(first.files(), before);
    let live = cloud.live();
    assert!(live.contains_key(&page_portable("shared")));
    assert!(expected.iter().all(|path| !live.contains_key(path)));

    // A page both have: the new text stays here, the last shared one stays in the cloud.
    second.sync(&mut cloud);
    first.write_page("shared", "Settings live in C:/Users/someone/.hive.");
    let sent = first.sync(&mut cloud);
    assert!(sent.withheld.contains(&page_portable("shared")));
    assert_eq!(sent.uploads, Vec::new());
    assert!(cloud.live()[&page_portable("shared")].contains("~/.hive"));

    // Without the folder it goes up and reaches the other computer.
    first.write_page("shared", "Settings live in the home folder.");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    assert_eq!(
        second.files()[&page_portable("shared")],
        first.files()[&page_portable("shared")]
    );
}

#[test]
fn a_claim_moved_to_another_collection_does_not_appear_twice() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let folder = knowledge_folder();
    first.attach_project(folder.path());
    let global = claim("user-root", 'a', "A fact.");
    first.write_claim(&global);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let moved = claim(&project_id(), 'a', "A fact.");
    fs::remove_file(first.root.path().join(&global.locator)).expect("move");
    first.write_claim(&moved);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    assert!(second.files().contains_key(&claim_path(&moved)));
    assert!(!second.files().contains_key(&claim_path(&global)));

    // A third computer still has its own global copy: it is asked, the index stays valid.
    let mut third = Computer::new();
    third.write_claim(&global);
    let asked = third.sync(&mut cloud);
    assert!(third.files().contains_key(&claim_path(&global)));
    assert_eq!(
        asked.state.conflicts[&claim_path(&moved)].kind,
        CloudConflictKind::ClaimElsewhere
    );
}

#[test]
fn forgetting_a_page_travels_and_a_changed_page_is_not_lost() {
    let mut cloud = Cloud::default();
    let (mut first, mut second, mut third) = (Computer::new(), Computer::new(), Computer::new());
    first.write_page("old", "Forget me.");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    third.sync(&mut cloud);
    let ledger = format!(
        "schema_version: 1\nentries:\n- fingerprint: {}\n  source_locator: wiki:old\n  reason: user-request\n  timestamp: 2026-12-24T00:00:00Z\n",
        sha256_digest(b"old")
    );
    let ledger = canonical_suppression_bytes(ledger.as_bytes()).expect("ledger");
    fs::remove_file(first.page_path("old")).expect("forget");
    fs::write(first.root.path().join(SUPPRESSION_RELATIVE), ledger).expect("ledger");
    first.rebuild();
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    assert_eq!(second.files(), first.files());

    third.write_page("old", "Changed here.");
    third.sync(&mut cloud);
    assert!(third.page_path("old").is_file());
    assert!(!third.state.conflicts.is_empty());
}

#[test]
fn an_older_computer_can_follow_the_cloud_and_keep_its_own_extras() {
    let mut cloud = Cloud::default();
    let (mut main, mut old) = (Computer::new(), Computer::new());
    main.write_page("guide", "New text.");
    main.sync(&mut cloud);
    old.write_page("guide", "Outdated text.");
    old.write_page("extra", "Only here.");
    let joined = old.sync_with(
        &mut cloud,
        &BTreeMap::new(),
        CloudPolicy {
            prefer_cloud: true,
            hold_local_only: true,
            allow_mass_delete: false,
        },
    );
    assert!(old.files()[&page_portable("guide")].contains("New text."));
    assert_eq!(joined.state.held, BTreeSet::from([page_portable("extra")]));
    assert_eq!(joined.uploads, Vec::new());
    assert!(old.sync(&mut cloud).uploads.is_empty(), "still waiting");
    old.sync_with(
        &mut cloud,
        &BTreeMap::from([(page_portable("extra"), CloudDecision::KeepLocal)]),
        CloudPolicy::default(),
    );
    main.sync(&mut cloud);
    assert_eq!(main.files(), old.files());
}

#[test]
fn a_computer_without_any_registry_receives_everything() {
    let mut cloud = Cloud::default();
    let mut main = Computer::new();
    main.write_page("guide", "Text.");
    main.write_claim(&claim(
        USER_ROOT_COLLECTION_ID,
        'a',
        "The user prefers tabs.",
    ));
    main.sync(&mut cloud);
    let mut new = Computer {
        root: knowledge_folder(),
        state: CloudState::default(),
    };
    let registry = new.root.path().join(COLLECTION_REGISTRY_RELATIVE);
    assert!(!registry.exists());
    new.sync(&mut cloud);
    assert!(registry.exists());
    assert_eq!(new.files(), main.files());
    assert_eq!(new.sync(&mut cloud).uploads, Vec::new());
}

/// OV170-361: a file that broke here exists, so it is never read as deleted by the user.
#[test]
fn a_broken_file_here_is_neither_deleted_in_the_cloud_nor_overwritten() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let fact = claim("user-root", 'a', "가짜 사실 하나.");
    first.write_claim(&fact);
    first.write_page("guide", "First text.");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let before = cloud.live();

    let broken: [(PathBuf, &[u8]); 3] = [
        (first.root.path().join(&fact.locator), b"half a cla"),
        (first.page_path("guide"), b"# My own words"),
        (first.page_path("my-note"), b"never knowledge"),
    ];
    for (path, bytes) in &broken {
        fs::write(path, bytes).expect("break the file");
    }
    first.rebuild();
    let outcome = first.sync(&mut cloud);
    assert_eq!((outcome.uploads, outcome.deleted), (Vec::new(), Vec::new()));
    assert_eq!(cloud.live(), before);

    second.write_page("guide", "Second text.");
    second.sync(&mut cloud);
    first.sync(&mut cloud);
    for (path, bytes) in &broken {
        assert_eq!(&fs::read(path).expect("still there"), bytes);
    }
}

/// OV170-428: one fact that arrived on two ways is kept once, and that is no mass deletion.
#[test]
fn a_repeated_fact_is_kept_once_on_every_computer() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let hex = "0123456789abcdef".chars().collect::<Vec<_>>();
    for (at, low) in hex[..12].iter().enumerate() {
        let mut one = claim("user-root", *low, &format!("Fact number {at}."));
        one.claim_key = format!("key.{at}");
        one.digest = claim_digest(&one);
        first.write_claim(&one);
        let mut other = one.clone();
        other.claim_id = format!("claim-{}{}", "f".repeat(63), low);
        other.locator = format!("{CLAIMS_RELATIVE}/user-root/{}.md", other.claim_id);
        other.digest = claim_digest(&other);
        first.write_claim(&other);
    }
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let gone = RagStore::open(first.root.path())
        .unwrap()
        .merge_twin_claims("user-root")
        .unwrap();
    assert_eq!(gone.len(), 12);
    assert!(gone.iter().all(|(old, kept)| kept < old));
    let projects = CloudProjects {
        merged: gone.keys().cloned().collect(),
        ..CloudProjects::default()
    };
    let request = CloudSyncRequest {
        state: &first.state,
        pulled: &[],
        decisions: &BTreeMap::new(),
        policy: CloudPolicy::default(),
        projects: &projects,
        complete: false,
    };
    let outcome = sync_cloud_local(first.root.path(), &request, CloudSyncMode::Apply).unwrap();
    assert!(!outcome.mass_delete);
    assert_eq!(outcome.uploads.len(), 12);
    first.state = outcome.state;
    for upload in &outcome.uploads {
        let version = cloud.push(upload).unwrap();
        upload.accepted(&mut first.state, version);
    }
    let done = second.sync(&mut cloud);
    assert!(!done.mass_delete);
    assert_eq!(done.deleted.len(), 12);
    assert_eq!(first.files(), second.files());
}
