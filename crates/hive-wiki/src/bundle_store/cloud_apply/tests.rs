use super::*;
use crate::bundle_store::cloud_questions::CloudQuestionKind;
use crate::cloud_sync::{CloudConflict, CloudConflictKind};
use crate::collection::{CollectionKind, CollectionVisibility};
use crate::rag::{
    claim_digest, render_claim_markdown, AssertionStatus, CanonicalClaim, ClaimDeprecation,
    ClaimKind, ClaimLifetime, ClaimProvenance, RagVisibility, RememberSourceKind,
};
use crate::scan::{
    build_inventory, validate_claims, ClaimEvidence, ClaimEvidenceKind, ClaimKind as ScanClaimKind,
    ReviewedClaim, ScanFileKind, ScanInputFile, ScanLimits, ScanOptions, ScanRootKind,
    SCAN_SCHEMA_VERSION,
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
    pub(in crate::bundle_store) items: BTreeMap<String, CloudItem>,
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
        LocalFiles::read(&roots, &registry, super::super::SameText::NotApplied)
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
fn project_knowledge_stays_here_and_no_path_or_secret_leaves() {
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

    assert!(cloud.items.keys().all(|path| path.contains("/user-root/")));
    let waiting = second.sync(&mut cloud);
    assert_eq!(waiting.without_folder, 0);
    second.attach_project(there.path());
    second.sync(&mut cloud);
    assert!(!second.files().contains_key(&claim_path(&confidential)));
    assert!(!there.path().join(WIKI_RELATIVE).join("design.md").exists());

    // The folder disappears on the first computer: nothing may be deleted in the cloud.
    drop(here);
    let gone = first.sync(&mut cloud);
    assert_eq!(gone.uploads, Vec::new());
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
    // The project stays on the first computer, so the others keep the fact as global knowledge.
    assert!(second.files().contains_key(&claim_path(&global)));
    assert!(!second.files().contains_key(&claim_path(&moved)));

    // A third computer has a project copy: it is asked, the index stays valid.
    let mut third = Computer::new();
    let there = knowledge_folder();
    third.attach_project(there.path());
    third.write_claim(&moved);
    let asked = third.sync(&mut cloud);
    assert!(!third.files().contains_key(&claim_path(&global)));
    assert_eq!(
        asked.state.conflicts[&claim_path(&global)].kind,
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

// OV170-428 P0: project collections are numbered from a folder path, so nothing of them is
// received, sent or deleted. `seed` writes into the cloud what Hive 38 and 39 sent there.

fn seed(cloud: &mut Cloud, path: &str, content: &str) {
    let collection_id = path.split('/').nth(3).unwrap_or_default().to_owned();
    cloud
        .push(&CloudUpload {
            path: path.to_owned(),
            collection_id,
            sha256: sha256_digest(content.as_bytes()),
            content: content.to_owned(),
            base_version: 0,
            deleted: false,
        })
        .expect("seed");
}

/// The record, one claim and one page of the project of another computer.
fn seed_project(cloud: &mut Cloud) -> [String; 3] {
    let mut old = Cloud::default();
    let folder = knowledge_folder();
    let other = Computer::new();
    other.attach_project(folder.path());
    let fact = claim(&project_id(), 'e', "A fact of another project.");
    other.write_claim(&fact);
    seed(
        &mut old,
        &claim_path(&fact),
        &render_claim_markdown(&fact).expect("render"),
    );
    let paths = [
        record_path(&project_id()),
        claim_path(&fact),
        project_page("other"),
    ];
    seed(
        cloud,
        &paths[0],
        &format!(
            r#"{{"collection_id":"{}","kind":"registered-project","aliases":["project-alpha"],"source_project_id":"project-alpha","default_visibility":"project-private"}}"#,
            project_id()
        ),
    );
    seed(cloud, &paths[1], &old.items[&paths[1]].content);
    seed(cloud, &paths[2], &page("other", "Other project."));
    paths
}

fn project_page(id: &str) -> String {
    format!("{PORTABLE_COLLECTIONS}{}/Wiki/{id}.md", project_id())
}

fn project_ledger() -> String {
    format!("{PORTABLE_COLLECTIONS}{}/suppression.yml", project_id())
}

fn of_projects(uploads: &[CloudUpload]) -> Vec<&str> {
    uploads
        .iter()
        .map(|upload| upload.path.as_str())
        .filter(|path| !path.contains("/user-root/"))
        .collect()
}

fn global(id: char, fact: &str) -> CanonicalClaim {
    claim(USER_ROOT_COLLECTION_ID, id, fact)
}

/// `old` replaced by `new` under the same key.
fn replace(old: &mut CanonicalClaim, new: &mut CanonicalClaim) {
    new.claim_key.clone_from(&old.claim_key);
    new.supersedes.push(old.claim_id.clone());
    new.digest = claim_digest(new);
    old.status = AssertionStatus::Superseded;
    old.replacement = Some(new.claim_id.clone());
    old.digest = claim_digest(old);
}

/// Text that stays on this computer because it names a folder.
fn keep_back(claim: &mut CanonicalClaim) {
    claim.provenance.locator = "C:/Users/someone/file.md".to_owned();
    claim.digest = claim_digest(claim);
}

/// Facts in use on a computer that only the cloud told about.
fn active(cloud: &mut Cloud) -> Vec<String> {
    let mut fresh = Computer::new();
    fresh.sync(cloud);
    fresh
        .files()
        .into_iter()
        .filter(|(path, text)| path.contains("/Claims/") && is_active(path, text))
        .map(|(path, _)| path)
        .collect()
}

fn is_active(path: &str, text: &str) -> bool {
    let name = path.rsplit('/').next().expect("name");
    let claim =
        checked_portable_claim(USER_ROOT_COLLECTION_ID, name, text.as_bytes()).expect("claim");
    !crate::rag::is_retired(&claim)
}

#[test]
fn same_path_projects_never_mix() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let (here, there) = (knowledge_folder(), knowledge_folder());
    first.attach_project(here.path());
    second.attach_project(there.path());
    for (computer, folder, id) in [(&first, &here, 'a'), (&second, &there, 'b')] {
        computer.write_claim(&claim(&project_id(), id, "A project fact."));
        fs::write(
            folder.path().join(WIKI_RELATIVE).join("design.md"),
            page("design", &format!("Project {id}.")),
        )
        .expect("project page");
    }
    let before = (first.files(), second.files());
    for computer in [&mut first, &mut second] {
        let outcome = computer.sync(&mut cloud);
        assert_eq!(of_projects(&outcome.uploads), Vec::<&str>::new());
        assert_eq!((outcome.written, outcome.deleted), (Vec::new(), Vec::new()));
    }
    first.sync(&mut cloud);
    assert!(cloud.items.keys().all(|path| path.contains("/user-root/")));
    assert_eq!((first.files(), second.files()), before);
}

#[test]
fn old_number_items_are_left_alone() {
    let mut cloud = Cloud::default();
    let paths = seed_project(&mut cloud);
    seed(&mut cloud, ".hive/portable/projects/unknown.json", "{}");
    let seeded = cloud.items.clone();
    let mut first = Computer::new();
    first.write_claim(&global('a', "A global fact."));
    let seen = cloud.version;
    let outcome = first.sync(&mut cloud);
    assert_eq!(of_projects(&outcome.uploads), Vec::<&str>::new());
    assert_eq!(outcome.written, Vec::<String>::new());
    assert!(paths.iter().all(|path| !first.files().contains_key(path)));
    assert!(seeded.iter().all(|(path, item)| &cloud.items[path] == item));
    assert_eq!(outcome.state.last_version, seen, "all seen");
    let mut second = Computer::new();
    second.sync(&mut cloud);
    assert_eq!(second.files(), first.files());
}

#[test]
fn restored_list_sends_no_deletion() {
    let mut cloud = Cloud::default();
    let paths = seed_project(&mut cloud);
    let mut computer = Computer::new();
    // The state of after receiving under 39; the restored folder has none of the files.
    for path in &paths[1..] {
        let version = cloud.items[path].version;
        computer
            .state
            .record_upload(path, version, Some(&cloud.items[path].sha256));
    }
    let base = computer.state.base.clone();
    let outcome = computer.sync(&mut cloud);
    assert_eq!(of_projects(&outcome.uploads), Vec::<&str>::new());
    assert!(cloud.items.values().all(|item| !item.deleted));
    assert!(base
        .iter()
        .all(|(path, agreed)| computer.state.base.get(path) == Some(agreed)));
    assert_eq!(
        cloud_pull_from(computer.root.path(), &computer.state).expect("from"),
        computer.state.last_version,
        "nothing of a project makes it read everything again"
    );
}

#[test]
fn skipped_run_keeps_held() {
    let mut cloud = Cloud::default();
    let paths = seed_project(&mut cloud);
    let mut computer = Computer::new();
    computer.state.held = BTreeSet::from([project_page("waiting"), paths[1].clone()]);
    computer.state.conflicts.insert(
        paths[2].clone(),
        crate::cloud_sync::CloudConflict {
            kind: CloudConflictKind::BothChanged,
            cloud: cloud.items[&paths[2]].clone(),
        },
    );
    let (held, conflicts) = (
        computer.state.held.clone(),
        computer.state.conflicts.clone(),
    );
    computer.sync(&mut cloud);
    computer.sync(&mut cloud);
    assert_eq!(computer.state.held, held);
    assert_eq!(computer.state.conflicts, conflicts);
}

#[test]
fn one_damaged_record_stops_nothing_else() {
    let mut cloud = Cloud::default();
    seed(&mut cloud, &record_path(&project_id()), "{ damaged");
    let mut computer = Computer::new();
    computer.write_claim(&global('a', "A global fact."));
    computer.sync(&mut cloud);
    assert_eq!(active(&mut cloud).len(), 1);
}

#[test]
fn answer_for_a_held_page_sends_no_project_ledger() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let folder = knowledge_folder();
    computer.attach_project(folder.path());
    let text = page("design", "Project text.");
    fs::write(folder.path().join(WIKI_RELATIVE).join("design.md"), &text).expect("page");
    let ledger = format!(
        "schema_version: 1\nentries:\n- fingerprint: {}\n  source_locator: wiki:design\n  reason: user-request\n  timestamp: 2026-12-24T00:00:00Z\n",
        sha256_digest(b"old")
    );
    let ledger = canonical_suppression_bytes(ledger.as_bytes()).expect("ledger");
    // The list is in the project folder of this computer, so an answer could send it.
    fs::write(folder.path().join(SUPPRESSION_RELATIVE), &ledger).expect("ledger");
    computer.state.held = BTreeSet::from([project_page("design")]);
    let answer = BTreeMap::from([(project_page("design"), CloudDecision::KeepLocal)]);
    let outcome = computer.sync_with(&mut cloud, &answer, CloudPolicy::default());
    assert_eq!(of_projects(&outcome.uploads), Vec::<&str>::new());
    assert!(!cloud.items.contains_key(&project_ledger()));
    // An answer for a project changes nothing in its folder either.
    let kept = fs::read(folder.path().join(SUPPRESSION_RELATIVE)).expect("ledger");
    assert_eq!(kept, ledger);
    assert_eq!(
        computer.state.held,
        BTreeSet::from([project_page("design")])
    );
}

#[test]
fn moved_global_fact_stays_on_the_other_computer() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let folder = knowledge_folder();
    first.attach_project(folder.path());
    let mut old = global('a', "A fact.");
    first.write_claim(&old);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let moved = claim(&project_id(), 'b', "A fact.");
    old.lifetime = Some(ClaimLifetime {
        deprecated: Some(ClaimDeprecation {
            at: "2026-12-24T00:00:00Z".to_owned(),
            reason: "moved to project alpha".to_owned(),
            replaced_by: Some(moved.claim_id.clone()),
        }),
        ..ClaimLifetime::default()
    });
    first.write_claim(&moved);
    first.write_claim(&old);
    assert_eq!(first.sync(&mut cloud).uploads, Vec::new());
    second.sync(&mut cloud);
    let path = claim_path(&old);
    assert!(is_active(&path, &second.files()[&path]));
    assert_eq!(active(&mut cloud), [path]);
}

#[test]
fn replacement_goes_up_first() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let mut old = global('a', "Tabs.");
    first.write_claim(&old);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let mut new = global('b', "Spaces.");
    replace(&mut old, &mut new);
    first.write_claim(&new);
    first.write_claim(&old);
    let planned = first
        .run(
            &[],
            &BTreeMap::new(),
            CloudPolicy::default(),
            CloudSyncMode::Preview,
        )
        .expect("preview")
        .uploads;
    let order: Vec<_> = planned.iter().map(|upload| upload.path.clone()).collect();
    assert_eq!(order, [claim_path(&new), claim_path(&old)]);
    // The line breaks after the first one: the other computer has a current answer anyway.
    cloud.push(&planned[0]).expect("push");
    second.sync(&mut cloud);
    let path = claim_path(&new);
    assert!(is_active(&path, &second.files()[&path]));
}

#[test]
fn chain_waits_for_the_last_replacement() {
    for kept_back in [2, 1] {
        let mut cloud = Cloud::default();
        let mut computer = Computer::new();
        let mut a = global('a', "One.");
        computer.write_claim(&a);
        computer.sync(&mut cloud);
        let (mut b, mut c) = (global('b', "Two."), global('c', "Three."));
        replace(&mut a, &mut b);
        replace(&mut b, &mut c);
        keep_back(if kept_back == 2 { &mut c } else { &mut b });
        for claim in [&c, &b, &a] {
            computer.write_claim(claim);
        }
        let sent: Vec<_> = computer
            .sync(&mut cloud)
            .uploads
            .into_iter()
            .map(|upload| upload.path)
            .collect();
        if kept_back == 2 {
            assert_eq!(sent, Vec::<String>::new());
            assert_eq!(active(&mut cloud), [claim_path(&a)]);
        } else {
            assert_eq!(sent, [claim_path(&c), claim_path(&a)]);
            assert_eq!(active(&mut cloud), [claim_path(&c)]);
        }
    }
}

#[test]
fn old_project_base_does_not_hide_a_mass_delete() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    for n in 0..20 {
        fs::write(
            computer.page_path(&format!("p{n}")),
            page(&format!("p{n}"), "x"),
        )
        .expect("page");
    }
    computer.rebuild();
    computer.sync(&mut cloud);
    for n in 0..100 {
        computer.state.record_upload(
            &format!("{PORTABLE_COLLECTIONS}collection-gone/Wiki/{n}.md"),
            1,
            Some("sha256:old"),
        );
    }
    for n in 0..15 {
        fs::remove_file(computer.page_path(&format!("p{n}"))).expect("remove");
    }
    computer.rebuild();
    assert!(computer.sync(&mut cloud).mass_delete);
}

/// What a computer sends that changed `claim` without sending anything else, as Hive 39 does.
fn overwrite(cloud: &mut Cloud, claim: &CanonicalClaim) {
    let content = render_claim_markdown(claim).expect("render");
    let path = claim_path(claim);
    let base_version = cloud.items.get(&path).map_or(0, |item| item.version);
    cloud
        .push(&CloudUpload {
            path,
            collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
            sha256: sha256_digest(content.as_bytes()),
            content,
            base_version,
            deleted: false,
        })
        .expect("overwrite");
}

fn moved_mark(claim: &mut CanonicalClaim, to: Option<&str>) {
    claim.lifetime = Some(ClaimLifetime {
        deprecated: Some(ClaimDeprecation {
            at: "2026-12-24T00:00:00Z".to_owned(),
            reason: "moved".to_owned(),
            replaced_by: to.map(str::to_owned),
        }),
        ..ClaimLifetime::default()
    });
}

/// Nothing is written, sent, asked or read again for a mark that waits.
fn assert_waits(computer: &mut Computer, cloud: &mut Cloud, path: &str) {
    let before = (computer.files(), cloud.version);
    for _ in 0..3 {
        // A restart reads the saved state again.
        let saved = serde_json::to_string(&computer.state).expect("save");
        computer.state = serde_json::from_str(&saved).expect("load");
        let outcome = computer.sync(cloud);
        assert_eq!(outcome.uploads, Vec::new());
        assert_eq!(outcome.written, Vec::<String>::new());
        assert_eq!(outcome.deleted, Vec::<String>::new());
        assert_eq!((computer.files(), cloud.version), before);
        let conflict = &computer.state.conflicts[path];
        assert!(crate::cloud_sync::is_held_mark(path, conflict));
        assert_eq!(computer.state.conflicts.len(), 1);
        assert_eq!(
            cloud_pull_from(computer.root.path(), &computer.state).expect("from"),
            computer.state.last_version
        );
        let questions = crate::bundle_store::cloud_questions::cloud_questions(
            computer.root.path(),
            &computer.state,
            &BTreeSet::new(),
        )
        .expect("questions");
        assert_eq!(questions, Vec::new());
    }
}

/// A shares a fact; then only the mark that it moved arrives.
fn marked_before_its_replacement(
    superseded: bool,
) -> (Cloud, Computer, CanonicalClaim, CanonicalClaim) {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let mut old = global('a', "Tabs.");
    computer.write_claim(&old);
    computer.sync(&mut cloud);
    let mut new = global('b', "Spaces.");
    if superseded {
        replace(&mut old, &mut new);
    } else {
        moved_mark(&mut old, Some(&new.claim_id));
    }
    overwrite(&mut cloud, &old);
    (cloud, computer, old, new)
}

#[test]
fn a_received_mark_waits_for_its_replacement() {
    for superseded in [false, true] {
        let (mut cloud, mut computer, old, new) = marked_before_its_replacement(superseded);
        let path = claim_path(&old);
        assert_waits(&mut computer, &mut cloud, &path);
        assert!(is_active(&path, &computer.files()[&path]));
        // The mark is not in this pull any more.
        overwrite(&mut cloud, &new);
        computer.sync(&mut cloud);
        assert!(computer.state.conflicts.is_empty());
        assert!(!is_active(&path, &computer.files()[&path]));
        assert!(computer.files().contains_key(&claim_path(&new)));
        assert_eq!(computer.sync(&mut cloud).uploads, Vec::new());
    }
}

#[test]
fn a_computer_that_lost_its_state_keeps_the_marked_fact_too() {
    let (mut cloud, mut computer, old, _) = marked_before_its_replacement(false);
    computer.state = CloudState::default();
    let path = claim_path(&old);
    let sent = cloud.items[&path].version;
    computer.sync(&mut cloud);
    computer.sync(&mut cloud);
    assert!(is_active(&path, &computer.files()[&path]));
    assert_eq!(cloud.items[&path].version, sent);
}

#[test]
fn an_edit_while_a_mark_waits_becomes_the_normal_question() {
    let (mut cloud, mut computer, old, _) = marked_before_its_replacement(false);
    computer.sync(&mut cloud);
    let mine = global('a', "Tabs of four.");
    computer.write_claim(&mine);
    let version = cloud.version;
    let outcome = computer.sync(&mut cloud);
    assert_eq!((outcome.uploads, cloud.version), (Vec::new(), version));
    let path = claim_path(&old);
    assert!(computer.files()[&path].contains("Tabs of four."));
    assert_eq!(
        computer.state.conflicts[&path].kind,
        CloudConflictKind::BothChanged
    );
}

#[test]
fn a_mark_without_an_active_copy_or_without_a_replacement_applies() {
    let (mut cloud, _, old, _) = marked_before_its_replacement(false);
    let mut fresh = Computer::new();
    fresh.sync(&mut cloud);
    let path = claim_path(&old);
    assert!(!is_active(&path, &fresh.files()[&path]));
    assert!(fresh.state.conflicts.is_empty());

    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let mut fact = global('a', "Tabs.");
    computer.write_claim(&fact);
    computer.sync(&mut cloud);
    moved_mark(&mut fact, None);
    overwrite(&mut cloud, &fact);
    computer.sync(&mut cloud);
    assert!(!is_active(&path, &computer.files()[&path]));
}

/// Two computers add, move and synchronize in any order. A fact never disappears where nothing
/// took over, and repeated syncs end.
#[test]
fn two_computers_settle_after_moves_in_any_order() {
    for seed in 1_u64..=6 {
        let mut random = seed;
        let mut next = |bound: u64| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (random >> 33) % bound
        };
        let mut cloud = Cloud::default();
        let folder = knowledge_folder();
        let mut computers = [Computer::new(), Computer::new()];
        computers[0].attach_project(folder.path());
        let mut facts = vec![global('0', "Fact 0.")];
        computers[0].write_claim(&facts[0]);
        for turn in 1..10 {
            let who = usize::try_from(next(2)).expect("index");
            let id = char::from_digit(turn, 16).expect("digit");
            match next(5) {
                0 => {
                    let fact = global(id, "A new fact.");
                    computers[who].write_claim(&fact);
                    facts.push(fact);
                }
                // Move one into the project of the first computer.
                1 => {
                    let at = usize::try_from(next(facts.len() as u64)).expect("index");
                    let path = claim_path(&facts[at]);
                    if computers[0]
                        .files()
                        .get(&path)
                        .is_some_and(|text| is_active(&path, text))
                    {
                        let moved = claim(&project_id(), id, "Moved.");
                        moved_mark(&mut facts[at], Some(&moved.claim_id));
                        computers[0].write_claim(&moved);
                        computers[0].write_claim(&facts[at]);
                    }
                }
                _ => {
                    computers[who].sync(&mut cloud);
                }
            }
        }
        for _ in 0..3 {
            for computer in &mut computers {
                computer.sync(&mut cloud);
            }
        }
        let version = cloud.version;
        for computer in computers.iter_mut().rev() {
            assert_eq!(computer.sync(&mut cloud).uploads, Vec::new(), "seed {seed}");
        }
        assert_eq!(cloud.version, version, "seed {seed}");
        // The second computer has no project, so it keeps every global fact active.
        let second = computers[1].files();
        for (path, item) in &cloud.items {
            if path.contains("/Claims/") {
                assert!(is_active(path, &item.content), "seed {seed}");
                assert!(is_active(path, &second[path]), "seed {seed}");
            }
        }
    }
}

#[test]
fn moved_facts_of_one_computer_are_no_mass_deletion() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let folder = knowledge_folder();
    computer.attach_project(folder.path());
    let digits: Vec<char> = "0123456789abcdef".chars().collect();
    for id in &digits {
        computer.write_claim(&global(*id, "A fact."));
    }
    computer.sync(&mut cloud);
    for id in &digits[..12] {
        fs::remove_file(computer.root.path().join(global(*id, "").locator)).expect("move");
        computer.write_claim(&claim(&project_id(), *id, "A fact."));
    }
    let outcome = computer.sync(&mut cloud);
    assert!(!outcome.mass_delete);
    assert_eq!(outcome.uploads, Vec::new());
    assert!(cloud.items.values().all(|item| !item.deleted));
}

/// Each of the two gates alone: the answer filter is tested through a sync, this one directly.
#[test]
fn the_last_gate_lets_only_shared_paths_through() {
    let upload = |path: String, deleted| CloudUpload {
        path,
        collection_id: String::new(),
        content: String::new(),
        sha256: String::new(),
        base_version: 1,
        deleted,
    };
    let there = claim(&project_id(), 'a', "Moved.");
    let local = LocalFiles {
        files: BTreeMap::from([(
            claim_path(&there),
            render_claim_markdown(&there).expect("render").into_bytes(),
        )]),
        withheld: BTreeSet::new(),
        left_out: BTreeSet::new(),
        kept: BTreeSet::new(),
        held: Vec::new(),
        withheld_claims: Vec::new(),
    };
    let mut uploads = vec![
        upload(project_ledger(), false),
        upload(project_page("design"), false),
        upload(claim_path(&global('a', "")), true),
        upload(page_portable("guide"), false),
    ];
    let plan = CloudPlan {
        steps: BTreeMap::new(),
        cloud: BTreeMap::new(),
        last_version: 0,
    };
    gate_uploads(
        &mut uploads,
        &CloudState::default(),
        &plan,
        &local,
        &BTreeMap::new(),
        &[],
    );
    let left: Vec<_> = uploads.into_iter().map(|upload| upload.path).collect();
    assert_eq!(left, [page_portable("guide")]);
}

/// The last gate reads what it is about to send: a marked claim stays, whatever listed it.
#[test]
fn the_last_gate_refuses_a_marked_claim() {
    let mut marked = global('a', "Only here.");
    crate::rag::set_kept_here(&mut marked, true);
    let free = global('b', "For every computer.");
    let upload = |claim: &CanonicalClaim| CloudUpload {
        path: claim_path(claim),
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        content: render_claim_markdown(claim).expect("render"),
        sha256: String::new(),
        base_version: 0,
        deleted: false,
    };
    // The mark alone refuses, whatever is shared: a project claim and a deletion too.
    let mut project = claim(&project_id(), 'c', "Only here, in a project.");
    crate::rag::set_kept_here(&mut project, true);
    let empty = |kept: &[&CanonicalClaim]| LocalFiles {
        files: BTreeMap::new(),
        withheld: BTreeSet::new(),
        left_out: BTreeSet::new(),
        kept: kept.iter().map(|claim| claim_path(claim)).collect(),
        held: Vec::new(),
        withheld_claims: Vec::new(),
    };
    assert!(mark_keeps_here(&upload(&project), &empty(&[])));
    assert!(!mark_keeps_here(&upload(&free), &empty(&[])));
    let deletion = CloudUpload {
        content: String::new(),
        deleted: true,
        ..upload(&free)
    };
    assert!(mark_keeps_here(&deletion, &empty(&[&free])));
    assert!(!mark_keeps_here(&deletion, &empty(&[])));
    let mut uploads = vec![upload(&marked), upload(&free)];
    let plan = CloudPlan {
        steps: BTreeMap::new(),
        cloud: BTreeMap::new(),
        last_version: 0,
    };
    let local = LocalFiles {
        files: BTreeMap::new(),
        withheld: BTreeSet::new(),
        left_out: BTreeSet::new(),
        kept: BTreeSet::new(),
        held: Vec::new(),
        withheld_claims: Vec::new(),
    };
    gate_uploads(
        &mut uploads,
        &CloudState::default(),
        &plan,
        &local,
        &BTreeMap::new(),
        &[],
    );
    let left: Vec<_> = uploads.into_iter().map(|upload| upload.path).collect();
    assert_eq!(left, [claim_path(&free)]);
}

/// Two computers can hold one fact under one ID. A mark on one of them is neither overwritten
/// by the cloud's copy nor answered with a deletion (OV170-428).
#[test]
fn a_marked_claim_the_cloud_has_stays_as_it_is() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let fact = global('a', "The same fact.");
    let mut marked = fact.clone();
    crate::rag::set_kept_here(&mut marked, true);
    first.write_claim(&fact);
    first.sync(&mut cloud);
    second.write_claim(&marked);
    second.sync(&mut cloud);
    second.sync(&mut cloud);
    let here = fs::read_to_string(second.root.path().join(&marked.locator)).expect("claim");
    assert!(here.contains("keep_here: true"), "{here}");

    // Marked after it was sent: nothing changes or goes away in the cloud.
    let before = cloud.live();
    first.write_claim(&marked);
    let path = claim_path(&marked);
    first.state.deferred = BTreeSet::from([path.clone()]);
    first.state.conflicts.insert(
        path.clone(),
        CloudConflict {
            kind: CloudConflictKind::BothChanged,
            cloud: cloud.items[&path].clone(),
        },
    );
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.uploads, []);
    assert_eq!(cloud.live(), before);
    assert!(first.state.conflicts.is_empty());
}

/// A global page that cannot be read in a run keeps its waiting answer.
#[test]
fn a_skipped_global_path_stays_held() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    computer.write_page("mine", "Only here.");
    computer.state.held = BTreeSet::from([page_portable("mine")]);
    fs::write(computer.page_path("mine"), "# broken").expect("break");
    computer.rebuild();
    computer.sync(&mut cloud);
    assert_eq!(computer.state.held, BTreeSet::from([page_portable("mine")]));
}

/// An export must not say "replaced" about a claim whose replacement stays out of the file.
#[test]
fn an_export_drops_what_a_marked_claim_replaced() {
    let computer = Computer::new();
    let mut kept = global('a', "Pay 120.");
    crate::rag::set_kept_here(&mut kept, true);
    // A chain of two steps, both ways of retiring.
    let mut merged = global('b', "Pay 110.");
    merged.lifetime = Some(ClaimLifetime {
        deprecated: Some(ClaimDeprecation {
            at: "2026-08-01T00:00:00Z".to_owned(),
            reason: "merged".to_owned(),
            replaced_by: Some(kept.claim_id.clone()),
        }),
        ..ClaimLifetime::default()
    });
    let replaced = |id: char, by: &CanonicalClaim| {
        let mut claim = global(id, "An old fact.");
        claim.status = AssertionStatus::Superseded;
        claim.replacement = Some(by.claim_id.clone());
        claim.digest = claim_digest(&claim);
        claim
    };
    let older = replaced('c', &merged);
    // A cycle that reaches no marked claim ends too.
    let one = replaced('d', &global('e', "Unused."));
    let two = replaced('e', &one);
    for claim in [&kept, &merged, &older, &one, &two] {
        computer.write_claim(claim);
    }
    let export = crate::bundle_store::prepare_export_bundle(
        computer.root.path(),
        BundleScope::Global,
        crate::portable::BundleLimits::default(),
    )
    .expect("export");
    let paths: BTreeSet<_> = export
        .request
        .entries
        .iter()
        .map(|entry| entry.relative_path.clone())
        .collect();
    for claim in [&kept, &merged, &older] {
        assert!(!paths.contains(&claim_path(claim)), "{}", claim.claim_id);
    }
    for claim in [&one, &two] {
        assert!(paths.contains(&claim_path(claim)), "{}", claim.claim_id);
    }
    assert_eq!(export.exclusions.kept_here.len(), 3);
}

/// A marked claim moved into a project under its ID: no answer deletes it in the cloud.
#[test]
fn no_deletion_is_sent_for_a_marked_claim_that_moved_into_a_project() {
    let fact = global('a', "Only here.");
    let moved = claim(&project_id(), 'a', "Only here.");
    let local = LocalFiles {
        files: BTreeMap::new(),
        withheld: BTreeSet::new(),
        left_out: BTreeSet::new(),
        kept: BTreeSet::from([claim_path(&moved)]),
        held: vec![moved.clone()],
        withheld_claims: Vec::new(),
    };
    let mut uploads = vec![CloudUpload {
        path: claim_path(&fact),
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        content: String::new(),
        sha256: String::new(),
        base_version: 1,
        deleted: true,
    }];
    let plan = plan_cloud(&CloudPlanInput {
        local: &BTreeMap::new(),
        unobserved: &|_| false,
        state: &CloudState::default(),
        pulled: &[],
        decisions: &BTreeMap::new(),
        policy: CloudPolicy::default(),
    });
    gate_uploads(
        &mut uploads,
        &CloudState::default(),
        &plan,
        &local,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(uploads, []);
}

fn marked_claim(collection_id: &str, id: char, fact: &str) -> CanonicalClaim {
    let mut claim = claim(collection_id, id, fact);
    crate::rag::set_kept_here(&mut claim, true);
    claim
}

/// The claim moved into a project under its ID and is marked there: its old place says nothing.
#[test]
fn a_marked_claim_that_moved_keeps_what_both_sides_agreed_on() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let folder = knowledge_folder();
    computer.attach_project(folder.path());
    let fact = global('a', "Moves into a project.");
    computer.write_claim(&fact);
    computer.sync(&mut cloud);
    let agreed = computer.state.base[&claim_path(&fact)].clone();
    fs::remove_file(computer.root.path().join(&fact.locator)).expect("move away");
    computer.write_claim(&marked_claim(&project_id(), 'a', "Moves into a project."));
    let outcome = computer.sync(&mut cloud);
    assert_eq!(outcome.uploads.len(), 0);
    assert_eq!(computer.state.base[&claim_path(&fact)], agreed);
    assert_eq!(
        outcome.projects_kept_here, 1,
        "a marked project claim counts"
    );
}

/// A marked claim holds its ID, so a second copy from the cloud is not written beside it.
#[test]
fn a_marked_claim_holds_its_id() {
    let mut cloud = Cloud::default();
    let mut other = Computer::new();
    let fact = global('a', "From the cloud.");
    other.write_claim(&fact);
    other.sync(&mut cloud);
    let mut computer = Computer::new();
    let folder = knowledge_folder();
    computer.attach_project(folder.path());
    computer.write_claim(&marked_claim(&project_id(), 'a', "Only here."));
    computer.sync(&mut cloud);
    assert!(!computer.root.path().join(&fact.locator).exists());
}

/// A received "replaced by" applies when the replacement is here, marked.
#[test]
fn a_replacement_that_is_marked_counts_as_here() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let old = global('a', "The old way.");
    first.write_claim(&old);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let new = marked_claim(USER_ROOT_COLLECTION_ID, 'b', "The new way.");
    second.write_claim(&new);
    let mut retired = old.clone();
    retired.status = AssertionStatus::Superseded;
    retired.replacement = Some(new.claim_id.clone());
    retired.digest = claim_digest(&retired);
    let path = claim_path(&old);
    let content = render_claim_markdown(&retired).expect("render");
    cloud.push(&CloudUpload {
        path: path.clone(),
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        sha256: sha256_digest(content.as_bytes()),
        content,
        base_version: cloud.items[&path].version,
        deleted: false,
    });
    second.sync(&mut cloud);
    let here = fs::read_to_string(second.root.path().join(&old.locator)).expect("claim");
    assert!(here.contains("status: superseded"), "{here}");
}

/// Moved and marked claims are no deletions, so many of them do not stop the sync.
#[test]
fn moving_many_marked_claims_is_no_mass_deletion() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let folder = knowledge_folder();
    computer.attach_project(folder.path());
    let facts = "0123456789ab"
        .chars()
        .map(|id| (id, global(id, &format!("Fact {id}."))))
        .collect::<Vec<_>>();
    for (_, fact) in &facts {
        computer.write_claim(fact);
    }
    computer.sync(&mut cloud);
    for (id, fact) in &facts {
        fs::remove_file(computer.root.path().join(&fact.locator)).expect("move away");
        computer.write_claim(&marked_claim(&project_id(), *id, &fact.normalized_fact));
    }
    let outcome = computer.sync(&mut cloud);
    assert!(!outcome.mass_delete);
    assert_eq!(outcome.uploads, Vec::new());
}

/// Either link of a replacement alone takes the mark along.
#[test]
fn marking_follows_each_replacement_link_by_itself() {
    let computer = Computer::new();
    let superseded = global('a', "Named by its successor only.");
    let mut deprecated = global('b', "Names its successor only.");
    let mut chosen = global('c', "The current way.");
    chosen.supersedes.push(superseded.claim_id.clone());
    chosen.digest = claim_digest(&chosen);
    deprecated.lifetime = Some(ClaimLifetime {
        deprecated: Some(ClaimDeprecation {
            at: "2026-12-24T00:00:00Z".to_owned(),
            reason: "replaced".to_owned(),
            replaced_by: Some(chosen.claim_id.clone()),
        }),
        ..ClaimLifetime::default()
    });
    deprecated.digest = claim_digest(&deprecated);
    for claim in [&superseded, &deprecated, &chosen] {
        computer.write_claim(claim);
    }
    RagStore::open(computer.root.path())
        .expect("open store")
        .keep_here_with_history(&BTreeSet::from([chosen.claim_id.clone()]), &BTreeSet::new())
        .expect("mark");
    for claim in [&superseded, &deprecated] {
        let text = fs::read_to_string(computer.root.path().join(&claim.locator)).expect("claim");
        assert!(text.contains("keep_here"), "{text}");
    }
}

/// A public claim at the end of the chain keeps the old ones in the file.
#[test]
fn an_export_keeps_a_chain_that_ends_in_public_knowledge() {
    let computer = Computer::new();
    let mut old = global('a', "Pay 100.");
    let mut kept = global('b', "Pay 110.");
    let mut new = global('c', "Pay 120.");
    replace(&mut old, &mut kept);
    replace(&mut kept, &mut new);
    crate::rag::set_kept_here(&mut kept, true);
    kept.digest = claim_digest(&kept);
    for claim in [&old, &kept, &new] {
        computer.write_claim(claim);
    }
    let export = crate::bundle_store::prepare_export_bundle(
        computer.root.path(),
        BundleScope::Global,
        crate::portable::BundleLimits::default(),
    )
    .expect("export");
    let paths: BTreeSet<_> = export
        .request
        .entries
        .iter()
        .map(|entry| entry.relative_path.clone())
        .collect();
    assert!(paths.contains(&claim_path(&old)));
    assert!(!paths.contains(&claim_path(&kept)));
    assert!(paths.contains(&claim_path(&new)));
    assert_eq!(export.exclusions.kept_here.len(), 1);
}

/// The number left out counts only what this file would have held.
#[test]
fn an_export_counts_only_what_it_left_out() {
    let computer = Computer::new();
    let folder = knowledge_folder();
    computer.attach_project(folder.path());
    let mut old = claim(&project_id(), 'a', "Pay 100.");
    let mut kept = claim(&project_id(), 'b', "Pay 110.");
    replace(&mut old, &mut kept);
    crate::rag::set_kept_here(&mut kept, true);
    kept.digest = claim_digest(&kept);
    for claim in [&old, &kept] {
        computer.write_claim(claim);
    }
    let export = crate::bundle_store::prepare_export_bundle(
        computer.root.path(),
        BundleScope::Global,
        crate::portable::BundleLimits::default(),
    )
    .expect("export");
    assert_eq!(export.exclusions.kept_here, BTreeSet::new());
}

const X: &str = "Hive keeps scanned promotion apart from retrieval.";
const Y: &str = "Hive keeps scanned promotion next to retrieval.";

#[derive(Clone, Copy, Debug)]
enum Target {
    /// The claim for all projects that a scan made.
    Copy,
    /// The scanned claim of a folder.
    Original(usize),
    /// A fact recorded by hand.
    Hand,
}

/// One thing that happens on the first computer.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Review a folder with one fact under a review ID, then promote.
    Scan(usize, &'static str, &'static str),
    /// The same without the promotion: the moment between the two.
    Rescan(usize, &'static str, &'static str),
    Promote(usize),
    /// The person approves the promotion of the fact under the review ID "one".
    Approve(usize),
    /// The review names nothing any more.
    Drop(usize),
    Record,
    /// The files of the replaced originals of a folder are removed.
    RemoveOld(usize),
    /// The folder itself is deleted.
    RemoveFolder(usize),
    Mark(Target),
    Unmark(Target),
    Sync,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum End {
    /// The fact never left: not sent and not exported.
    NeverLeaves,
    /// The other computers still have it as a current answer.
    StaysCurrent,
    /// The other computers have it now.
    Arrives,
    /// It disappeared for good, also on the other computers.
    Gone,
}

struct Scenario {
    computer: Computer,
    cloud: Cloud,
    folders: [(TempDir, Option<String>); 2],
    reviews: usize,
    sent: String,
    /// A second computer that took the fact before anything else happened.
    other: Option<Computer>,
}

impl Scenario {
    fn new() -> Self {
        Self {
            computer: Computer::new(),
            cloud: Cloud::default(),
            folders: [(knowledge_folder(), None), (knowledge_folder(), None)],
            reviews: 0,
            sent: String::new(),
            other: None,
        }
    }

    fn store(&self) -> RagStore {
        RagStore::open(self.computer.root.path()).expect("open store")
    }

    fn claims(&self) -> Vec<CanonicalClaim> {
        self.store()
            .load_canonical_snapshot(1)
            .expect("claims")
            .claims
    }

    fn review(&mut self, folder: usize, review: Option<(&str, &str)>) {
        // New evidence each time, as a changed file gives.
        self.reviews += 1;
        let bytes = format!("evidence {}\n", self.reviews).into_bytes();
        let inventory = build_inventory(
            &[ScanInputFile {
                relative_path: "README.md",
                bytes: &bytes,
                observed_byte_len: bytes.len(),
                tracked: true,
                file_kind: ScanFileKind::Regular,
            }],
            ScanOptions {
                root_kind: ScanRootKind::Git,
                include_untracked: false,
                limits: ScanLimits::default(),
            },
            None,
        )
        .expect("inventory");
        let reviewed = review.map(|(claim_id, statement)| ReviewedClaim {
            schema_version: SCAN_SCHEMA_VERSION,
            claim_id: claim_id.to_owned(),
            kind: ScanClaimKind::Decision,
            statement: statement.to_owned(),
            version: None,
            revision: None,
            applicability: Some("All scanned Hive knowledge collections".to_owned()),
            evidence: vec![ClaimEvidence {
                locator: "README.md".to_owned(),
                content_digest: inventory.entries[0].content_digest.clone().expect("digest"),
                kind: ClaimEvidenceKind::Document,
            }],
            agent_reviewed: true,
            global_promotion_candidate: true,
        });
        let validated = validate_claims(&inventory, &reviewed.into_iter().collect::<Vec<_>>())
            .expect("reviewed claims");
        let store = self.store();
        if let Some(collection) = &self.folders[folder].1 {
            store
                .apply_reviewed_claims(collection, &validated)
                .expect("rescan");
            return;
        }
        let collection = store
            .register_scanned_collection_atomic(
                CollectionRegistration {
                    collection_id: None,
                    kind: CollectionKind::Directory,
                    state: CollectionState::Attached,
                    aliases: vec![format!("folder-{folder}")],
                    local_locator: Some(self.folders[folder].0.path().to_path_buf()),
                    source_project_id: None,
                    default_visibility: CollectionVisibility::ProjectPrivate,
                    portable_identity: None,
                    reviewed_inventory_digest: Some(validated.inventory_digest.clone()),
                },
                &validated,
            )
            .expect("scan")
            .collection
            .collection_id;
        self.folders[folder].1 = Some(collection);
    }

    fn promote(&self, folder: usize) {
        self.store()
            .auto_promote_reviewed_scan_claims_atomic(
                self.folders[folder].1.as_ref().expect("scanned"),
            )
            .expect("promotion");
    }

    fn approve(&self, folder: usize) {
        let collection = self.folders[folder].1.as_ref().expect("scanned");
        let store = self.store();
        let source = store
            .preview_reviewed_scan_promotions(collection)
            .expect("preview")
            .remove(0);
        let mut request = crate::store::automatic_scan_promotion_request(&source).expect("request");
        request.claim_key = "promoted.one".to_owned();
        store
            .promote_reviewed_scan_claim_atomic(collection, "one", &source.digest, &request)
            .expect("approved promotion");
    }

    /// The newest claim of the target, a current one before a retired one.
    fn target(&self, target: Target) -> String {
        let mut claims = self.claims();
        claims.retain(|claim| match target {
            Target::Copy => {
                claim.collection_id == USER_ROOT_COLLECTION_ID && claim.scan_metadata.is_some()
            }
            Target::Original(folder) => {
                Some(&claim.collection_id) == self.folders[folder].1.as_ref()
            }
            Target::Hand => claim.scan_metadata.is_none(),
        });
        claims.sort_by_key(|claim| (!crate::rag::is_retired(claim), claim.revision));
        claims.pop().expect("target").claim_id
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Scan(folder, id, fact) => {
                self.review(folder, Some((id, fact)));
                self.promote(folder);
            }
            Step::Rescan(folder, id, fact) => self.review(folder, Some((id, fact))),
            Step::Promote(folder) => self.promote(folder),
            Step::Approve(folder) => self.approve(folder),
            Step::Drop(folder) => self.review(folder, None),
            Step::Record => self.computer.write_claim(&global('f', X)),
            Step::RemoveOld(folder) => {
                let collection = self.folders[folder].1.clone().expect("scanned");
                for claim in self.claims() {
                    if claim.collection_id == collection && crate::rag::is_retired(&claim) {
                        fs::remove_file(self.computer.root.path().join(&claim.locator))
                            .expect("remove");
                    }
                }
                self.computer.rebuild();
            }
            Step::RemoveFolder(folder) => {
                fs::remove_dir_all(self.folders[folder].0.path()).expect("remove folder");
            }
            Step::Mark(target) => {
                let chosen = BTreeSet::from([self.target(target)]);
                let published = self
                    .cloud
                    .live()
                    .keys()
                    .filter_map(|path| claim_id(path).map(str::to_owned))
                    .collect();
                self.store()
                    .keep_here_with_history(&chosen, &published)
                    .expect("mark");
            }
            Step::Unmark(target) => {
                let chosen = self.target(target);
                self.store().remove_keep_here(&chosen).expect("unmark");
            }
            Step::Sync => {
                let outcome = self.computer.sync(&mut self.cloud);
                for upload in outcome.uploads {
                    self.sent.push_str(&upload.content);
                }
            }
        }
    }

    /// Path and text of every entry of an export of everything.
    fn exported(&self) -> Vec<(String, String)> {
        let export = crate::bundle_store::prepare_export_bundle(
            self.computer.root.path(),
            BundleScope::AllPortable,
            crate::portable::BundleLimits::default(),
        )
        .expect("export");
        export
            .request
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.relative_path.clone(),
                    String::from_utf8_lossy(&entry.bytes).into_owned(),
                )
            })
            .collect()
    }

    /// `keep-here --answer no` on any claim lets nothing leave that the answer does not name:
    /// whatever gets into an export is the chosen claim, lost its mark, or is listed as freed.
    fn assert_no_release_is_silent(&self, name: &str) {
        let claims = self.claims();
        let files = claims
            .iter()
            .map(|claim| self.computer.root.path().join(&claim.locator))
            .map(|path| (fs::read(&path).expect("claim"), path))
            .collect::<Vec<_>>();
        let out = || {
            let mut ids = self
                .exported()
                .iter()
                .filter_map(|(path, _)| claim_id(path).map(str::to_owned))
                .collect::<BTreeSet<_>>();
            ids.retain(|id| {
                claims
                    .iter()
                    .any(|claim| claim.claim_id == *id && !crate::rag::is_retired(claim))
            });
            ids
        };
        let before = out();
        for chosen in &claims {
            let result = self
                .store()
                .remove_keep_here(&chosen.claim_id)
                .expect("release");
            for id in out().difference(&before) {
                assert!(
                    result.removed.contains(id) || result.freed.contains(id),
                    "{name}: {id} left after `no` on {}",
                    chosen.claim_id
                );
            }
            for (bytes, path) in &files {
                fs::write(path, bytes).expect("restore");
            }
            self.computer.rebuild();
        }
    }

    /// What another computer has after it takes everything from the cloud.
    fn receiver_has(&mut self, fact: &str) -> bool {
        let mut other = self.other.take().unwrap_or_else(Computer::new);
        other.sync(&mut self.cloud);
        RagStore::open(other.root.path())
            .expect("open store")
            .load_canonical_snapshot(1)
            .expect("claims")
            .claims
            .iter()
            .any(|claim| claim.normalized_fact == fact && !crate::rag::is_retired(claim))
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one table of orders
fn no_order_of_marking_and_scanning_sends_or_loses_a_fact() {
    use End::{Arrives, Gone, NeverLeaves, StaysCurrent};
    use Step::{
        Approve, Drop, Mark, Promote, Record, RemoveFolder, RemoveOld, Rescan, Scan, Sync, Unmark,
    };
    use Target::{Copy, Hand, Original};
    let shared = [Scan(0, "one", X), Sync];
    let cases: &[(&str, &[Step], End)] = &[
        (
            "the review renames the fact",
            &[Scan(0, "one", X), Mark(Copy), Scan(0, "two", X)],
            NeverLeaves,
        ),
        (
            "another folder is scanned after the copy is gone",
            &[Scan(0, "one", X), Mark(Copy), Drop(0), Scan(1, "one", X)],
            NeverLeaves,
        ),
        (
            "a scan finds a marked hand-written fact",
            &[Record, Mark(Hand), Scan(0, "one", X)],
            NeverLeaves,
        ),
        (
            "the original is marked and scanned again",
            &[Scan(0, "one", X), Mark(Original(0)), Scan(0, "one", X)],
            NeverLeaves,
        ),
        (
            "the fact returns",
            &[Scan(0, "one", X), Mark(Copy), Drop(0), Scan(0, "one", X)],
            NeverLeaves,
        ),
        (
            "two folders, one leaves, the other is renamed",
            &[
                Scan(0, "one", X),
                Scan(1, "one", X),
                Mark(Copy),
                Drop(0),
                Scan(1, "two", X),
            ],
            NeverLeaves,
        ),
        (
            "the wording changes before the promotion",
            &[
                Scan(0, "one", X),
                Mark(Copy),
                Rescan(0, "one", Y),
                Promote(0),
            ],
            NeverLeaves,
        ),
        (
            "shared, between rescan and promotion",
            &[Mark(Original(0)), Rescan(0, "one", X)],
            StaysCurrent,
        ),
        (
            "shared, rescanned",
            &[Mark(Original(0)), Scan(0, "one", X)],
            StaysCurrent,
        ),
        (
            "shared, renamed",
            &[Mark(Original(0)), Scan(0, "two", X)],
            StaysCurrent,
        ),
        (
            "shared, new wording",
            &[Mark(Original(0)), Scan(0, "one", Y)],
            StaysCurrent,
        ),
        (
            "shared, mark removed on the copy",
            &[Mark(Original(0)), Unmark(Copy), Scan(0, "one", X)],
            StaysCurrent,
        ),
        (
            "shared, the folder is deleted after the rescan",
            &[Mark(Original(0)), Rescan(0, "one", X), RemoveFolder(0)],
            StaysCurrent,
        ),
        (
            "shared, new wording, the old original is removed",
            &[Mark(Original(0)), Rescan(0, "one", Y), RemoveOld(0)],
            StaysCurrent,
        ),
        ("shared, the review drops it", &[Drop(0)], Gone),
        (
            "shared, marked and dropped",
            &[Mark(Original(0)), Drop(0)],
            Gone,
        ),
        (
            "the wording changed before the mark, then renamed",
            &[
                Scan(0, "one", X),
                Scan(0, "one", Y),
                Mark(Copy),
                Scan(0, "two", Y),
            ],
            NeverLeaves,
        ),
        (
            "the wording changed before the mark, then dropped",
            &[Scan(0, "one", X), Scan(0, "one", Y), Mark(Copy), Drop(0)],
            NeverLeaves,
        ),
        (
            "dropped and back in new words before the mark",
            &[
                Scan(0, "one", X),
                Drop(0),
                Scan(0, "one", Y),
                Mark(Copy),
                Drop(0),
            ],
            NeverLeaves,
        ),
        (
            "the original is marked after the wording changed",
            &[
                Scan(0, "one", X),
                Scan(0, "one", Y),
                Mark(Original(0)),
                Drop(0),
            ],
            NeverLeaves,
        ),
        (
            "the old original of an earlier wording is removed",
            &[
                Scan(0, "one", X),
                Scan(0, "one", Y),
                Mark(Copy),
                RemoveOld(0),
            ],
            NeverLeaves,
        ),
        (
            "dropped and back, then the original is marked",
            &[
                Scan(0, "one", X),
                Drop(0),
                Scan(0, "one", Y),
                Mark(Original(0)),
                Drop(0),
            ],
            NeverLeaves,
        ),
        (
            "new wording after the old original is removed",
            &[
                Scan(0, "one", X),
                Mark(Copy),
                Rescan(0, "one", Y),
                RemoveOld(0),
                Promote(0),
            ],
            NeverLeaves,
        ),
        (
            "approved, marked and scanned again in new words",
            &[
                Rescan(0, "one", X),
                Approve(0),
                Mark(Hand),
                Scan(0, "one", Y),
            ],
            NeverLeaves,
        ),
        (
            "approved, marked and dropped",
            &[Rescan(0, "one", X), Approve(0), Mark(Hand), Drop(0)],
            NeverLeaves,
        ),
        (
            "mark removed",
            &[
                Scan(0, "one", X),
                Mark(Copy),
                Unmark(Copy),
                Scan(0, "one", X),
            ],
            Arrives,
        ),
    ];
    for (name, steps, end) in cases {
        let mut scenario = Scenario::new();
        if matches!(end, StaysCurrent | Gone) {
            for step in shared {
                scenario.step(step);
            }
            let mut other = Computer::new();
            other.sync(&mut scenario.cloud);
            scenario.other = Some(other);
        }
        for step in steps.iter().copied().chain([Sync]) {
            scenario.step(step);
        }
        // The next runs neither send, ask nor bring anything back.
        let files = scenario.computer.files();
        for _ in 0..2 {
            let again = scenario.computer.sync(&mut scenario.cloud);
            assert_eq!(again.uploads, Vec::new(), "{name}");
            assert!(again.state.conflicts.is_empty(), "{name}");
        }
        assert_eq!(scenario.computer.files(), files, "{name}");
        let exported = scenario.exported();
        match end {
            NeverLeaves => {
                for fact in [X, Y] {
                    assert!(!scenario.sent.contains(fact), "{name}: sent");
                    // Another folder's own claim goes into a file as it did.
                    let own = scenario.folders[0].1.clone().expect("scanned");
                    let hand = steps.iter().any(|step| matches!(step, Record));
                    assert!(
                        !exported.iter().any(|(path, text)| {
                            text.contains(fact)
                                && (path.contains("/user-root/") || (!hand && path.contains(&own)))
                        }),
                        "{name}: exported"
                    );
                }
            }
            StaysCurrent => {
                assert!(scenario.receiver_has(X), "{name}: lost");
                // Without a mark left, the export holds its history as it always did.
                let marked = scenario.claims().iter().any(crate::rag::is_kept_here);
                assert!(
                    !marked
                        || !exported.iter().any(|(path, text)| {
                            path.contains("/user-root/") && text.contains("status: superseded")
                        }),
                    "{name}: the export retires it"
                );
            }
            Arrives => assert!(scenario.receiver_has(X), "{name}: not sent"),
            Gone => assert!(!scenario.receiver_has(X), "{name}: still there"),
        }
        scenario.assert_no_release_is_silent(name);
    }
}

/// A computer that joins learns from what it pulls that the cloud has a claim, so a marked
/// claim with the same text does not keep the cloud's newer state away from it.
#[test]
fn a_claim_the_joining_computer_pulls_counts_as_in_the_cloud() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let fact = global('a', "The same fact.");
    let mut retired = fact.clone();
    retired.lifetime = Some(ClaimLifetime {
        deprecated: Some(ClaimDeprecation {
            at: "2026-12-24T00:00:00Z".to_owned(),
            reason: "no longer true".to_owned(),
            replaced_by: None,
        }),
        ..ClaimLifetime::default()
    });
    retired.digest = claim_digest(&retired);
    first.write_claim(&fact);
    first.sync(&mut cloud);
    first.write_claim(&retired);
    first.sync(&mut cloud);
    second.write_claim(&fact);
    second.write_claim(&marked_claim(
        USER_ROOT_COLLECTION_ID,
        'b',
        "The same fact.",
    ));
    second.sync(&mut cloud);
    let text = fs::read_to_string(second.root.path().join(&fact.locator)).expect("claim");
    assert!(text.contains("no longer true"), "{text}");
}

/// G is in the cloud and on both computers. The first one then marks S, which says the same.
fn shared_then_marked() -> (Cloud, Computer, Computer, CanonicalClaim, CanonicalClaim) {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let public = global('a', "Said twice.");
    first.write_claim(&public);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let marked = marked_claim(USER_ROOT_COLLECTION_ID, 'b', "Said twice.");
    first.write_claim(&marked);
    first.sync(&mut cloud);
    (cloud, first, second, public, marked)
}

/// The claim with the same text and another subject.
fn filed_under(claim: &CanonicalClaim, subject: &str) -> CanonicalClaim {
    let mut claim = claim.clone();
    claim.subject = Some(subject.to_owned());
    claim.digest = claim_digest(&claim);
    claim
}

fn assert_quiet(computer: &mut Computer, cloud: &mut Cloud) {
    let (files, version) = (computer.files(), cloud.version);
    let outcome = computer.sync(cloud);
    assert_eq!(outcome.uploads, Vec::new());
    assert_eq!(outcome.written, Vec::<String>::new());
    assert_eq!(outcome.deleted, Vec::<String>::new());
    assert_eq!((computer.files(), cloud.version), (files, version));
}

#[test]
fn a_shared_claim_with_the_text_of_a_marked_one_is_still_read_as_a_file() {
    let (_, first, _, public, _) = shared_then_marked();
    let path = claim_path(&public);
    let files = cloud_local_files(first.root.path(), std::slice::from_ref(&path)).expect("files");
    assert!(
        files.contains_key(&path),
        "no backup and no 'mine' without it"
    );
    let marked = cloud_marked_paths(first.root.path(), &first.state).expect("marked");
    assert!(!marked.contains(&path), "the cloud has it");
}

#[test]
fn a_cloud_change_to_a_claim_with_the_text_of_a_marked_one_is_taken() {
    let (mut cloud, mut first, mut second, public, _) = shared_then_marked();
    second.write_claim(&filed_under(&public, "tests/elsewhere"));
    second.sync(&mut cloud);
    let path = claim_path(&public);
    let preview = first
        .run(
            &cloud.since(first.state.last_version),
            &BTreeMap::new(),
            CloudPolicy::default(),
            CloudSyncMode::Preview,
        )
        .expect("preview");
    let backed = cloud_local_files(first.root.path(), &preview.written).expect("backup");
    assert!(backed.contains_key(&path), "prefer_cloud backs this up");
    first.sync(&mut cloud);
    assert_eq!(first.files()[&path], second.files()[&path]);
    assert_quiet(&mut first, &mut cloud);
}

#[test]
fn a_change_on_both_sides_to_such_a_claim_is_asked_as_one() {
    let (mut cloud, mut first, mut second, public, _) = shared_then_marked();
    second.write_claim(&filed_under(&public, "tests/elsewhere"));
    second.sync(&mut cloud);
    first.write_claim(&filed_under(&public, "tests/here"));
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.uploads, Vec::new());
    let questions = crate::bundle_store::cloud_questions::cloud_questions(
        first.root.path(),
        &first.state,
        &BTreeSet::new(),
    )
    .expect("questions");
    let kinds = questions.iter().map(|one| one.kind).collect::<Vec<_>>();
    assert_eq!(kinds, vec![CloudQuestionKind::BothChanged]);
    assert_eq!(questions[0].here.text.as_deref(), Some("Said twice."));
    assert_quiet(&mut first, &mut cloud);
}

#[test]
fn a_cloud_deletion_of_a_claim_with_the_text_of_a_marked_one_is_taken() {
    let (mut cloud, mut first, mut second, public, marked) = shared_then_marked();
    fs::remove_file(second.root.path().join(&public.locator)).expect("forget");
    second.rebuild();
    second.sync(&mut cloud);
    let path = claim_path(&public);
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.deleted, vec![path.clone()]);
    assert!(!first.files().contains_key(&path));
    assert!(first.root.path().join(&marked.locator).exists());
    assert!(!cloud.live().contains_key(&claim_path(&marked)));
    assert_quiet(&mut first, &mut cloud);
    assert_quiet(&mut second, &mut cloud);
}

/// G was deleted on the other computer while this one holds changed bytes of it.
fn deleted_while_changed_here() -> (Cloud, Computer, Computer, CanonicalClaim, CanonicalClaim) {
    let (mut cloud, mut first, mut second, public, marked) = shared_then_marked();
    fs::remove_file(second.root.path().join(&public.locator)).expect("forget");
    second.rebuild();
    second.sync(&mut cloud);
    first.write_claim(&filed_under(&public, "tests/here"));
    assert_quiet(&mut first, &mut cloud);
    (cloud, first, second, public, marked)
}

fn asked(computer: &Computer) -> Vec<CloudQuestionKind> {
    crate::bundle_store::cloud_questions::cloud_questions(
        computer.root.path(),
        &computer.state,
        &BTreeSet::new(),
    )
    .expect("questions")
    .iter()
    .map(|one| one.kind)
    .collect()
}

#[test]
fn a_cloud_deletion_of_such_a_claim_changed_here_sends_and_deletes_nothing() {
    let (mut cloud, mut first, _, public, _) = deleted_while_changed_here();
    let path = claim_path(&public);
    for _ in 0..2 {
        assert_quiet(&mut first, &mut cloud);
        assert_eq!(asked(&first), Vec::new());
        // Read from the agreed version on, not from the start.
        let from = cloud_pull_from(first.root.path(), &first.state).expect("from");
        assert_eq!(from, first.state.base[&path].version);
        assert!(from > 0 && from < first.state.last_version);
    }
    assert!(first.files().contains_key(&path));
    assert!(!cloud.live().contains_key(&path));
    let held = cloud_held_along(first.root.path(), &first.state).expect("held along");
    assert_eq!(held.len(), 1, "status does not count it as in the cloud");
}

#[test]
fn a_newer_change_after_such_a_deletion_arrives_once() {
    let (mut cloud, mut first, mut second, public, _) = deleted_while_changed_here();
    let other = global('c', "Something else.");
    second.write_claim(&other);
    second.sync(&mut cloud);
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.written, vec![claim_path(&other)]);
    assert_quiet(&mut first, &mut cloud);
    assert!(!cloud.live().contains_key(&claim_path(&public)));
}

#[test]
fn such_a_deletion_is_asked_about_once_the_claim_is_no_longer_held() {
    for unmark in [false, true] {
        let (mut cloud, mut first, _, public, marked) = deleted_while_changed_here();
        if unmark {
            RagStore::open(first.root.path())
                .expect("open store")
                .remove_keep_here(&marked.claim_id)
                .expect("unmark");
        } else {
            let mut changed = filed_under(&public, "tests/here");
            changed.normalized_fact = "Said another way.".to_owned();
            changed.digest = claim_digest(&changed);
            first.write_claim(&changed);
        }
        let outcome = first.sync(&mut cloud);
        assert!(outcome
            .uploads
            .iter()
            .all(|upload| upload.path != claim_path(&public)));
        assert_eq!(
            asked(&first),
            vec![CloudQuestionKind::DeletedInCloud],
            "{unmark}"
        );
    }
}

/// A claim that must not travel is read again and nothing else changes.
#[test]
fn a_change_to_a_claim_withheld_here_is_read_again_and_not_applied() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let public = global('a', "Fine.");
    first.write_claim(&public);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    second.write_claim(&filed_under(&public, "tests/elsewhere"));
    second.sync(&mut cloud);
    let mut private = public.clone();
    keep_back(&mut private);
    first.write_claim(&private);
    let path = claim_path(&public);
    for _ in 0..2 {
        assert_quiet(&mut first, &mut cloud);
        assert_eq!(asked(&first), Vec::new());
    }
    let from = cloud_pull_from(first.root.path(), &first.state).expect("from");
    assert_eq!(from, first.state.base[&path].version);
}

/// Every claim for all projects that was ever written, by its fact.
fn copy_of(scenario: &Scenario, fact: &str) -> String {
    let claims = scenario.claims();
    let found = claims.iter().find(|claim| {
        claim.collection_id == USER_ROOT_COLLECTION_ID && claim.normalized_fact == fact
    });
    found.expect("copy").claim_id.clone()
}

/// Releasing every mark that holds a claim lets current knowledge go; old words stay.
#[test]
fn releasing_a_later_or_an_earlier_scan_removes_the_marks_that_hold_it() {
    use Step::{Mark, Scan};
    for (steps, released) in [
        (
            [Scan(0, "one", X), Mark(Target::Copy), Scan(0, "one", Y)],
            Y,
        ),
        (
            [Scan(0, "one", X), Scan(0, "one", Y), Mark(Target::Copy)],
            X,
        ),
    ] {
        let mut scenario = Scenario::new();
        for step in steps {
            scenario.step(step);
        }
        let along = cloud_held_along(scenario.computer.root.path(), &scenario.computer.state)
            .expect("held along");
        let claims = scenario.claims();
        assert!(
            along.iter().all(|(id, _)| claims
                .iter()
                .any(|claim| claim.claim_id == *id && !crate::rag::is_retired(claim))),
            "{released}: status lists current knowledge only"
        );
        let chosen = copy_of(&scenario, released);
        // Each answer names what still holds it; releasing those ends it.
        let mut next = vec![chosen];
        while let Some(id) = next.pop() {
            let unmarked = scenario.store().remove_keep_here(&id).expect("release");
            next.extend(unmarked.held_by);
        }
        let held = cloud_held_along(scenario.computer.root.path(), &scenario.computer.state)
            .expect("held along");
        assert_eq!(held, Vec::new(), "{released}");
        scenario.step(Step::Sync);
        // The earlier words are history now, which the cloud never had: it stays without a mark.
        assert_eq!(
            scenario.sent.contains(released),
            released == Y,
            "{released}"
        );
    }
}

/// A first connection's question survives the syncs after it and its answer still applies.
#[test]
fn a_waiting_question_about_a_claim_with_the_text_of_a_marked_one_stays() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let public = global('a', "Said twice.");
    first.write_claim(&filed_under(&public, "tests/there"));
    first.sync(&mut cloud);
    let here = filed_under(&public, "tests/here");
    second.write_claim(&here);
    second.write_claim(&marked_claim(USER_ROOT_COLLECTION_ID, 'b', "Said twice."));
    second.sync(&mut cloud);
    let path = claim_path(&public);
    assert!(second.state.conflicts.contains_key(&path), "asked");
    for _ in 0..2 {
        assert_quiet(&mut second, &mut cloud);
        assert!(second.state.conflicts.contains_key(&path), "still asked");
    }
    let answer = BTreeMap::from([(path.clone(), CloudDecision::KeepLocal)]);
    let outcome = second.sync_with(&mut cloud, &answer, CloudPolicy::default());
    assert_eq!(outcome.uploads.len(), 1);
    assert!(cloud.live()[&path].contains("tests/here"));
}

/// A chain that ends in a confidential claim does not end in the file.
#[test]
fn an_export_holds_a_chain_whose_end_is_confidential() {
    let computer = Computer::new();
    let mut old = global('a', "Old.");
    let mut middle = marked_claim(USER_ROOT_COLLECTION_ID, 'b', "Middle.");
    let mut end = global('c', "End.");
    end.visibility = RagVisibility::Confidential;
    replace(&mut old, &mut middle);
    replace(&mut middle, &mut end);
    for claim in [&old, &middle, &end] {
        computer.write_claim(claim);
    }
    let export = crate::bundle_store::prepare_export_bundle(
        computer.root.path(),
        BundleScope::AllPortable,
        crate::portable::BundleLimits::default(),
    )
    .expect("export");
    let path = claim_path(&old);
    assert!(!export
        .request
        .entries
        .iter()
        .any(|entry| entry.relative_path == path));
}

/// An earlier version is found through its replacement, also when that file is gone.
#[test]
fn an_older_copy_is_held_when_the_replacing_scan_claim_is_gone() {
    let computer = Computer::new();
    let mut older = global('a', "Old words.");
    older.status = AssertionStatus::Superseded;
    older.replacement = Some(format!("claim-{}", "b".repeat(64)));
    older.digest = claim_digest(&older);
    let mut marked = marked_claim(USER_ROOT_COLLECTION_ID, 'c', "New words.");
    marked.provenance.locator = format!(
        ".hive/knowledge/Claims/{}/claim-{}.md",
        project_id(),
        "b".repeat(64)
    );
    marked.digest = claim_digest(&marked);
    computer.write_claim(&older);
    computer.write_claim(&marked);
    let export = crate::bundle_store::prepare_export_bundle(
        computer.root.path(),
        BundleScope::AllPortable,
        crate::portable::BundleLimits::default(),
    )
    .expect("export");
    let path = claim_path(&older);
    assert!(!export
        .request
        .entries
        .iter()
        .any(|entry| entry.relative_path == path));
}

/// Each replaced the one before: the cloud has the first, never the second.
fn replaced_twice() -> [CanonicalClaim; 3] {
    let mut first = global('a', "First.");
    let mut second = global('b', "Second.");
    let mut third = global('c', "Third.");
    replace(&mut first, &mut second);
    replace(&mut second, &mut third);
    [first, second, third]
}

fn found(computer: &Computer, query: &str) -> Vec<String> {
    let request = crate::rag::RetrievalRequest {
        scope: crate::rag::RetrievalScope::Global,
        current_collection_id: None,
        query: query.to_owned(),
        query_expansions: Vec::new(),
        top_k: 5,
        byte_budget: 4096,
        confidential_collection_id: None,
    };
    let result = RagStore::open(computer.root.path())
        .expect("open store")
        .retrieve(&request)
        .expect("search");
    result.hits.iter().map(|hit| hit.item_id.clone()).collect()
}

fn paths(uploads: &[CloudUpload]) -> BTreeSet<String> {
    uploads.iter().map(|upload| upload.path.clone()).collect()
}

#[test]
fn a_retired_claim_the_cloud_never_had_is_not_sent() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    first.write_claim(&global('a', "First."));
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    // `never` lies on the line from `old`, which the cloud has, so it goes, retired.
    let [old, never, current] = replaced_twice();
    // No line from the cloud leads to these two.
    let mut apart = global('d', "Apart.");
    apart.visibility = RagVisibility::Confidential;
    let mut after = global('e', "After.");
    replace(&mut apart, &mut after);
    let mut forgotten = global('f', "Forgotten.");
    forgotten.visibility = RagVisibility::Confidential;
    forgotten.digest = claim_digest(&forgotten);
    moved_mark(&mut forgotten, None);
    for claim in [&old, &never, &current, &apart, &after, &forgotten] {
        first.write_claim(claim);
    }
    let sent = first.sync(&mut cloud);
    let claims = paths(&sent.uploads)
        .into_iter()
        .filter(|path| claim_id(path).is_some())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        claims,
        [&old, &never, &current, &after].map(claim_path).into()
    );
    assert_eq!(sent.deleted, Vec::<String>::new());
    assert!(first.root.path().join(&apart.locator).exists());
    assert_quiet(&mut first, &mut cloud);
    assert!(!cloud.items.contains_key(&claim_path(&apart)));
    assert!(!cloud.items.contains_key(&claim_path(&forgotten)));
    for receiver in [&mut second, &mut Computer::new()] {
        receiver.sync(&mut cloud);
        assert!(receiver.state.conflicts.is_empty());
        let files = receiver.files();
        assert!(!files.contains_key(&claim_path(&apart)));
        assert!(files
            .get(&claim_path(&old))
            .is_none_or(|text| !is_active(&claim_path(&old), text)));
        assert_eq!(found(receiver, "Third"), vec![current.claim_id.clone()]);
        assert_eq!(found(receiver, "First"), Vec::<String>::new());
        assert_quiet(receiver, &mut cloud);
        crate::bundle_store::prepare_export_bundle(
            receiver.root.path(),
            BundleScope::AllPortable,
            crate::portable::BundleLimits::default(),
        )
        .expect("export");
    }
}

#[test]
fn a_first_connection_sends_current_claims_only() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let [old, never, current] = replaced_twice();
    let mut forgotten = global('d', "Forgotten.");
    moved_mark(&mut forgotten, None);
    for claim in [&old, &never, &current, &forgotten] {
        computer.write_claim(claim);
    }
    let sent = computer.sync(&mut cloud);
    let mut claims = paths(&sent.uploads);
    claims.retain(|path| claim_id(path).is_some());
    assert_eq!(claims, BTreeSet::from([claim_path(&current)]));
    assert_eq!(sent.marks_held_back, 0);
    assert!(sent.state.held.is_empty());
    let files = computer.files();
    let here = files.keys().filter(|path| claim_id(path).is_some()).count();
    assert_eq!(here, 4, "nothing is deleted here");
    assert_quiet(&mut computer, &mut cloud);
}

#[test]
fn after_a_lost_state_the_retirement_of_a_claim_in_the_cloud_still_goes() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let mut claim = global('a', "Once.");
    computer.write_claim(&claim);
    computer.sync(&mut cloud);
    moved_mark(&mut claim, None);
    computer.write_claim(&claim);
    computer.state = CloudState::default();
    let sent = computer.sync(&mut cloud);
    assert_eq!(paths(&sent.uploads), BTreeSet::from([claim_path(&claim)]));
}

/// Answering another question compares again with nothing pulled.
#[test]
fn a_second_pass_without_pulled_items_keeps_a_deletion_that_waits() {
    let (mut cloud, mut first, _, public, _) = deleted_while_changed_here();
    let path = claim_path(&public);
    assert!(first.state.deferred.contains(&path));
    let outcome = first
        .run(
            &[],
            &BTreeMap::new(),
            CloudPolicy::default(),
            CloudSyncMode::Apply,
        )
        .expect("second pass");
    first.state = outcome.state;
    assert!(first.state.deferred.contains(&path), "not forgotten");
    assert_quiet(&mut first, &mut cloud);
}

/// G is in the cloud and on both computers. On the first, H replaced G and was forgotten before
/// any sync.
fn replaced_then_forgotten() -> (Cloud, Computer, Computer, CanonicalClaim, CanonicalClaim) {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let mut shared = global('a', "Shared.");
    first.write_claim(&shared);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    // It names a folder, so the forgotten end does not go either.
    let mut next = global('b', "Next.");
    keep_back(&mut next);
    replace(&mut shared, &mut next);
    moved_mark(&mut next, None);
    first.write_claim(&shared);
    first.write_claim(&next);
    (cloud, first, second, shared, next)
}

#[test]
fn a_retirement_whose_only_replacement_was_forgotten_here_is_held_and_counted() {
    let (mut cloud, mut first, _, shared, next) = replaced_then_forgotten();
    for _ in 0..2 {
        let outcome = first.sync(&mut cloud);
        assert_eq!(outcome.uploads, Vec::new());
        assert_eq!(outcome.marks_held_back, 1);
    }
    let path = claim_path(&shared);
    assert!(is_active(&path, &cloud.live()[&path]));
    assert!(!cloud.items.contains_key(&claim_path(&next)));
}

/// The way out: the other computer forgets G too. The first one is asked once, and both
/// answers leave G forgotten everywhere.
#[test]
fn forgetting_the_shared_claim_elsewhere_ends_a_held_retirement() {
    for sync_first in [true, false] {
        for answer in [CloudDecision::UseCloud, CloudDecision::KeepLocal] {
            let (mut cloud, mut first, mut second, shared, next) = replaced_then_forgotten();
            if sync_first {
                first.sync(&mut cloud);
            }
            let mut forgotten = global('a', "Shared.");
            moved_mark(&mut forgotten, None);
            second.write_claim(&forgotten);
            second.sync(&mut cloud);
            first.sync(&mut cloud);
            assert_eq!(asked(&first), vec![CloudQuestionKind::BothChanged]);
            let path = claim_path(&shared);
            let answers = BTreeMap::from([(path.clone(), answer)]);
            first.sync_with(&mut cloud, &answers, CloudPolicy::default());
            first.sync(&mut cloud);
            second.sync(&mut cloud);
            assert_eq!(asked(&first), Vec::new(), "{answer:?}");
            let sides = [&first.files(), &second.files(), &cloud.live()];
            for files in sides {
                assert!(!is_active(&path, &files[&path]), "{answer:?}");
            }
            assert!(!cloud.items.contains_key(&claim_path(&next)));
            assert_quiet(&mut second, &mut cloud);
            // G is not current in the cloud any more, so nothing is held back.
            let last = first.sync(&mut cloud);
            assert_eq!(last.uploads, Vec::new());
            assert_eq!(last.marks_held_back, 0, "{answer:?}");
        }
    }
}

/// An earlier version sent the retirement of G without H, which an older merge retired for I
/// without I naming it. A receiver cannot follow G: it keeps G and never sends that back, until
/// the sender sends H too.
#[test]
fn a_receiver_that_cannot_follow_a_chain_never_sends_the_old_claim_back() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let mut shared = global('a', "Shared.");
    first.write_claim(&shared);
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let mut never = global('b', "Never.");
    let merged = global('c', "Merged.");
    replace(&mut shared, &mut never);
    moved_mark(&mut never, Some(&merged.claim_id));
    for claim in [&shared, &never, &merged] {
        first.write_claim(claim);
    }
    overwrite(&mut cloud, &shared);
    overwrite(&mut cloud, &merged);
    let path = claim_path(&shared);
    let retired = cloud.live()[&path].clone();
    let quiet = |second: &mut Computer, cloud: &mut Cloud| {
        for _ in 0..2 {
            let outcome = second.sync(cloud);
            assert!(outcome.uploads.iter().all(|upload| upload.path != path));
            assert_eq!(cloud.live()[&path], retired);
        }
    };
    quiet(&mut second, &mut cloud);
    second.write_claim(&global('d', "Unrelated."));
    quiet(&mut second, &mut cloud);
    second.state.compare_all();
    quiet(&mut second, &mut cloud);
    assert!(is_active(&path, &second.files()[&path]), "cannot follow");
    assert_eq!(asked(&second), Vec::new());
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    assert!(!is_active(&path, &second.files()[&path]));
    assert_eq!(asked(&second), Vec::new());
    assert_quiet(&mut first, &mut cloud);
    assert_quiet(&mut second, &mut cloud);
}

/// An answer for a held path or an open question does not let an old claim out either.
#[test]
fn an_upload_decision_sends_no_old_claim_the_cloud_never_had() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let mut old = global('a', "Forgotten.");
    moved_mark(&mut old, None);
    computer.write_claim(&old);
    computer.write_claim(&global('b', "Current."));
    let hold = CloudPolicy {
        hold_local_only: true,
        ..CloudPolicy::default()
    };
    computer.sync_with(&mut cloud, &BTreeMap::new(), hold);
    let answers = [claim_path(&old), claim_path(&global('b', "Current."))]
        .map(|path| (path, CloudDecision::KeepLocal));
    let outcome = computer.sync_with(&mut cloud, &answers.into(), CloudPolicy::default());
    assert_eq!(outcome.uploads.len(), 1);
    assert!(!cloud.items.contains_key(&claim_path(&old)));
    assert_quiet(&mut computer, &mut cloud);
}

// What a receiving computer has after a claim was edited or forgotten on the sender before a
// sync (OV170-428). The states come from the store functions the commands use.

thread_local! {
    /// The case letter of each claim the store functions made, by its ID.
    static LETTERS: std::cell::RefCell<BTreeMap<String, char>> = std::cell::RefCell::default();
}

fn chain_id(letter: char) -> String {
    LETTERS.with_borrow(|letters| {
        letters
            .iter()
            .find(|(_, known)| **known == letter)
            .map(|(id, _)| id.clone())
            .expect("a claim of this case")
    })
}

fn letter(id: &str) -> String {
    LETTERS.with_borrow(|letters| letters[id].to_uppercase().to_string())
}

fn current_claims(computer: &Computer) -> Vec<CanonicalClaim> {
    RagStore::open(computer.root.path())
        .expect("open store")
        .load_canonical_snapshot(1)
        .expect("snapshot")
        .claims
}

/// What `remember` does: a new claim that replaces `old` under the same key, or a first claim.
fn remember(computer: &Computer, letter: char, old: Option<char>, fact: &str, kind: &str) {
    let key = match old {
        _ if kind == "other-key" => format!("tests.chain-{letter}"),
        _ => "tests.chain".to_owned(),
    };
    let request = crate::rag::RememberRequest {
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        claim_key: key,
        claim_id: None,
        locator: format!("tests/{letter}"),
        kind: ClaimKind::Decision,
        status: AssertionStatus::UserStated,
        visibility: if kind == "confidential" {
            RagVisibility::Confidential
        } else {
            RagVisibility::ProjectPrivate
        },
        normalized_fact: fact.to_owned(),
        subject: None,
        provenance: global('a', "x").provenance,
        sources: Vec::new(),
        supersedes: old.into_iter().map(chain_id).collect(),
        expected_active_digest: None,
        observed_at: None,
        verified_at: None,
        lifetime: None,
    };
    let store = RagStore::open(computer.root.path()).expect("open store");
    let plan = crate::rag::plan_remember(&current_claims(computer), &request, 1).expect("plan");
    let id = plan.new_claim.as_ref().expect("new claim").claim_id.clone();
    store.apply_remember_plan(&plan).expect("remember");
    LETTERS.with_borrow_mut(|letters| letters.insert(id, letter));
}

/// What `optimize apply` does for a deprecation: forgetting, or merging into `by`.
fn deprecate(computer: &Computer, letter: char, by: Option<char>) {
    let original = current_claims(computer)
        .into_iter()
        .find(|claim| claim.claim_id == chain_id(letter))
        .expect("claim");
    let mut next = original.clone();
    let mut lifetime = next.lifetime.take().unwrap_or_default();
    lifetime.deprecated = Some(ClaimDeprecation {
        at: "2026-08-02T00:00:00Z".to_owned(),
        reason: "forgotten".to_owned(),
        replaced_by: by.map(chain_id),
    });
    next.lifetime = Some(lifetime);
    next.digest = claim_digest(&next);
    RagStore::open(computer.root.path())
        .expect("open store")
        .replace_active_claims(&[(original, next)])
        .expect("deprecate");
}

/// What `keep-here --answer yes` does when nothing says the cloud has the claim.
fn keep_here_yes(computer: &Computer, letter: char, published: &[char]) {
    RagStore::open(computer.root.path())
        .expect("open store")
        .keep_here_with_history(
            &BTreeSet::from([chain_id(letter)]),
            &published.iter().map(|letter| chain_id(*letter)).collect(),
        )
        .expect("keep here");
}

fn letter_of(path: &str) -> Option<String> {
    let id = path.rsplit_once("/Claims/")?.1.strip_suffix(".md")?;
    Some(letter(id))
}

fn shown(path: &str, text: &str) -> String {
    let name = path.rsplit('/').next().expect("name");
    let claim =
        checked_portable_claim(USER_ROOT_COLLECTION_ID, name, text.as_bytes()).expect("claim");
    let mut out = letter_of(path).expect("letter");
    if claim.status == AssertionStatus::Superseded {
        out.push_str("(superseded");
        if let Some(by) = claim.replacement.as_deref() {
            out = out + "→" + &letter(by);
        }
        out.push(')');
    } else if crate::rag::is_retired(&claim) {
        out.push_str("(forgotten");
        if let Some(by) = crate::rag::replaced_by(&claim) {
            out = out + "→" + &letter(by);
        }
        out.push(')');
    }
    if is_kept_here(&claim) {
        out.push_str("[marked]");
    }
    out
}

fn current_on(computer: &Computer) -> String {
    computer
        .files()
        .iter()
        .filter(|(path, text)| letter_of(path).is_some() && is_active(path, text))
        .map(|(path, _)| letter_of(path).expect("letter"))
        .collect::<Vec<_>>()
        .join("+")
}

fn start_path(start: char) -> String {
    format!(
        "{PORTABLE_COLLECTIONS}{USER_ROOT_COLLECTION_ID}/Claims/{}.md",
        chain_id(start)
    )
}

/// The same-key replacements `letters[0]`→`letters[1]`→…, where the claims in `blocked` cannot
/// travel: confidential, or with a folder in their text.
fn chain(computer: &Computer, letters: &[char], blocked: &str, kind: &str) {
    for pair in letters.windows(2) {
        let fact = if kind == "path" && blocked.contains(pair[1]) {
            format!("Notes of {} are in /Users/someone/notes.", pair[1])
        } else {
            format!("Fact {}.", pair[1])
        };
        let kind = if blocked.contains(pair[1]) { kind } else { "" };
        remember(computer, pair[1], Some(pair[0]), &fact, kind);
    }
}

struct Seen {
    sent: BTreeSet<String>,
    held: usize,
    second: String,
    fresh: String,
}

/// Two computers share `start`; the first edits and syncs, then the second.
fn edited_before_a_sync(start: char, edit: impl Fn(&Computer)) -> Seen {
    LETTERS.with_borrow_mut(BTreeMap::clear);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    remember(&first, start, None, &format!("Fact {start}."), "");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    edit(&first);
    let outcome = first.sync(&mut cloud);
    let sent = outcome
        .uploads
        .iter()
        .filter(|upload| letter_of(&upload.path).is_some())
        .map(|upload| shown(&upload.path, &upload.content))
        .collect();
    second.sync(&mut cloud);
    assert_quiet(&mut second, &mut cloud);
    second.state.compare_all();
    second.sync(&mut cloud);
    let mut fresh = Computer::new();
    fresh.sync(&mut cloud);
    for computer in [&mut first, &mut second, &mut fresh] {
        assert_eq!(asked(computer), Vec::new());
        assert_quiet(computer, &mut cloud);
    }
    Seen {
        sent,
        held: outcome.marks_held_back,
        second: current_on(&second),
        fresh: current_on(&fresh),
    }
}

fn assert_follows(name: &str, seen: &Seen, sent: &[&str], current: &str) {
    let sent = sent.iter().map(|text| (*text).to_owned()).collect();
    assert_eq!(seen.sent, sent, "{name}: sent");
    assert_eq!(seen.held, 0, "{name}: held");
    assert_eq!(seen.second, current, "{name}: second computer");
    assert_eq!(seen.fresh, current, "{name}: new computer");
}

#[test]
fn replacements_made_before_a_sync_leave_one_current_answer_everywhere() {
    let case = |name: &str, edit: &dyn Fn(&Computer), sent: &[&str], current: &str| {
        assert_follows(name, &edited_before_a_sync('g', edit), sent, current);
    };
    let two = ['g', 'm', 'h'];
    let three = ['g', 'm', 'n', 'h'];
    case(
        "one middle",
        &|c| chain(c, &two, "", ""),
        &["G(superseded→M)", "M(superseded→H)", "H"],
        "H",
    );
    case(
        "two middles",
        &|c| chain(c, &three, "", ""),
        &["G(superseded→M)", "M(superseded→N)", "N(superseded→H)", "H"],
        "H",
    );
    case(
        "forgotten end",
        &|c| {
            chain(c, &['g', 'm'], "", "");
            deprecate(c, 'm', None);
        },
        &["G(superseded→M)", "M(forgotten)"],
        "",
    );
    case(
        "forgotten end after a middle",
        &|c| {
            chain(c, &two, "", "");
            deprecate(c, 'h', None);
        },
        &["G(superseded→M)", "M(superseded→H)", "H(forgotten)"],
        "",
    );
    case(
        "marked middle",
        &|c| {
            chain(c, &two, "", "");
            keep_here_yes(c, 'm', &['g']);
        },
        &["G(superseded→M)", "H"],
        "H",
    );
    case(
        "marked second middle",
        &|c| {
            chain(c, &three, "", "");
            keep_here_yes(c, 'n', &['g']);
            RagStore::open(c.root.path())
                .expect("open store")
                .remove_keep_here(&chain_id('m'))
                .expect("no");
        },
        &["G(superseded→M)", "M(superseded→N)", "H"],
        "H",
    );
    case(
        "path",
        &|c| chain(c, &two, "m", "path"),
        &["G(superseded→M)", "H"],
        "H",
    );
    case(
        "path",
        &|c| chain(c, &three, "m", "path"),
        &["G(superseded→M)", "N(superseded→H)", "H"],
        "H",
    );
    case(
        "confidential middle",
        &|c| chain(c, &two, "m", "confidential"),
        &["G(superseded→M)", "M(superseded→H)", "H"],
        "H",
    );
    case(
        "two confidential middles",
        &|c| chain(c, &three, "mn", "confidential"),
        &["G(superseded→M)", "M(superseded→N)", "N(superseded→H)", "H"],
        "H",
    );
    case(
        "merged twice",
        &|c| {
            remember(c, 'h', None, "Fact h.", "other-key");
            deprecate(c, 'g', Some('h'));
            remember(c, 'i', None, "Fact i.", "other-key");
            deprecate(c, 'h', Some('i'));
        },
        &["G(forgotten→H)", "H(forgotten→I)", "I"],
        "I",
    );
}

/// An earlier version sent "replaced" for G and the answer H, without the steps between.
#[test]
fn a_retirement_sent_without_its_line_heals_on_the_next_sync() {
    LETTERS.with_borrow_mut(BTreeMap::clear);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    remember(&first, 'g', None, "Fact g.", "");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    chain(&first, &['g', 'm', 'n', 'h'], "", "");
    for claim in current_claims(&first) {
        if [chain_id('g'), chain_id('h')].contains(&claim.claim_id) {
            overwrite(&mut cloud, &claim);
        }
    }
    second.sync(&mut cloud);
    assert_eq!(current_on(&second), "H+G", "held there");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    assert!(!is_active(
        &start_path('g'),
        &second.files()[&start_path('g')]
    ));
    assert_eq!(current_on(&second), "H");
    assert_quiet(&mut first, &mut cloud);
    assert_quiet(&mut second, &mut cloud);
}

/// Two computers share G; the first replaced it twice over a middle that cannot go, and has not
/// synced since.
fn blocked_line(kind: &str) -> (Cloud, Computer, Computer) {
    LETTERS.with_borrow_mut(BTreeMap::clear);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    remember(&first, 'g', None, "Fact g.", "");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let letters = ['g', 'm', 'n', 'h'];
    if kind == "marked" {
        chain(&first, &letters, "", "");
        keep_here_yes(&first, 'n', &['g']);
    } else {
        chain(&first, &letters, "mn", kind);
    }
    (cloud, first, second)
}

fn new_computer_has(cloud: &mut Cloud) -> String {
    let mut fresh = Computer::new();
    fresh.sync(cloud);
    current_on(&fresh)
}

#[test]
fn a_line_a_receiver_cannot_follow_stays_here_whole() {
    for kind in ["path", "marked"] {
        let (mut cloud, mut first, mut second) = blocked_line(kind);
        let held = HeldLine {
            claim_id: chain_id('g'),
            held_by: if kind == "marked" {
                let mut marks = vec![chain_id('m'), chain_id('n')];
                marks.sort();
                marks
            } else {
                Vec::new()
            },
            cannot_be_sent: kind != "marked",
        };
        for _ in 0..3 {
            let outcome = first.sync(&mut cloud);
            assert_eq!(outcome.uploads, Vec::new(), "{kind}");
            assert_eq!(outcome.held_lines, vec![held.clone()], "{kind}");
            assert_eq!(outcome.marks_held_back, 1, "{kind}");
            // Nothing records a held claim as sent.
            for letter in ['m', 'n', 'h'] {
                assert!(!outcome
                    .state
                    .base
                    .keys()
                    .any(|path| claim_id(path) == Some(chain_id(letter).as_str())));
            }
        }
        second.sync(&mut cloud);
        assert_quiet(&mut second, &mut cloud);
        assert_eq!(current_on(&second), "G", "{kind}");
        assert_eq!(new_computer_has(&mut cloud), "G", "{kind}");
        assert_eq!(current_on(&first), "H", "{kind}");
    }
}

#[test]
fn a_line_over_two_confidential_middles_arrives_whole() {
    let (mut cloud, mut first, mut second) = blocked_line("confidential");
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.held_lines, Vec::new());
    assert_eq!(outcome.marks_held_back, 0);
    second.sync(&mut cloud);
    assert_quiet(&mut first, &mut cloud);
    assert_quiet(&mut second, &mut cloud);
    assert_eq!(current_on(&first), "H");
    assert_eq!(current_on(&second), "H");
    assert_eq!(new_computer_has(&mut cloud), "H");
}

/// The way out: the other computer forgets G. Each answer to the question ends with no old
/// answer, and H arrives.
#[test]
fn forgetting_the_old_claim_elsewhere_lets_the_new_one_go() {
    for answer in [CloudDecision::UseCloud, CloudDecision::KeepLocal] {
        let (mut cloud, mut first, mut second) = blocked_line("path");
        first.sync(&mut cloud);
        deprecate(&second, 'g', None);
        second.sync(&mut cloud);
        first.sync(&mut cloud);
        assert_eq!(asked(&first), vec![CloudQuestionKind::BothChanged]);
        let path = start_path('g');
        let answers = BTreeMap::from([(path.clone(), answer)]);
        first.sync_with(&mut cloud, &answers, CloudPolicy::default());
        first.sync(&mut cloud);
        second.sync(&mut cloud);
        assert_eq!(asked(&first), Vec::new());
        assert_eq!(current_on(&first), "H", "{answer:?}");
        assert_eq!(current_on(&second), "H", "{answer:?}");
        assert_eq!(new_computer_has(&mut cloud), "H", "{answer:?}");
        assert_quiet(&mut first, &mut cloud);
        assert_quiet(&mut second, &mut cloud);
    }
}

#[test]
fn removing_the_marks_lets_the_held_line_go() {
    let (mut cloud, mut first, mut second) = blocked_line("marked");
    first.sync(&mut cloud);
    for letter in ['n', 'm'] {
        RagStore::open(first.root.path())
            .expect("open store")
            .remove_keep_here(&chain_id(letter))
            .expect("no");
    }
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.held_lines, Vec::new());
    second.sync(&mut cloud);
    assert_eq!(current_on(&second), "H");
    assert_eq!(new_computer_has(&mut cloud), "H");
    assert_quiet(&mut first, &mut cloud);
    assert_quiet(&mut second, &mut cloud);
}

#[test]
fn a_marked_claim_the_cloud_has_keeps_its_line_here_after_no_connection_or_lost_sync_state() {
    let seen = edited_before_a_sync('m', |c| {
        chain(c, &['m', 'h'], "", "");
        // Only without a connection or a readable state: nothing is known to be in the cloud.
        keep_here_yes(c, 'm', &[]);
    });
    assert_eq!(seen.sent, BTreeSet::new());
    assert_eq!(seen.held, 1);
    assert_eq!(seen.second, "M");
    assert_eq!(seen.fresh, "M");
}

/// One new claim took over from two: while one line cannot be followed, both stay here.
#[test]
fn a_claim_merged_from_two_lines_waits_for_both() {
    LETTERS.with_borrow_mut(BTreeMap::clear);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    remember(&first, 'g', None, "Fact g.", "");
    remember(&first, 'k', None, "Fact k.", "other-key");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    chain(&first, &['g', 'm', 'n', 'i'], "mn", "path");
    deprecate(&first, 'k', Some('i'));
    let outcome = first.sync(&mut cloud);
    assert_eq!(outcome.uploads, Vec::new());
    assert_eq!(outcome.marks_held_back, 2);
    second.sync(&mut cloud);
    assert_eq!(current_on(&second).len(), 3, "G and K");
    assert!(!current_on(&second).contains('I'));
}

/// The answer is in the cloud already, so holding "replaced" would hide nothing.
#[test]
fn a_line_whose_end_the_cloud_has_is_not_held() {
    for answer in [CloudDecision::UseCloud, CloudDecision::KeepLocal] {
        let (mut cloud, mut first, mut second) = blocked_line("path");
        let end = current_claims(&first)
            .into_iter()
            .find(|claim| claim.claim_id == chain_id('h'))
            .expect("H");
        overwrite(&mut cloud, &end);
        let outcome = first.sync(&mut cloud);
        assert_eq!(outcome.held_lines, Vec::new());
        assert!(!is_active(
            &start_path('g'),
            &cloud.live()[&start_path('g')]
        ));
        second.sync(&mut cloud);
        // A receiver still cannot follow the two missing steps.
        assert_eq!(current_on(&second).len(), 3, "G and H");
        assert_eq!(new_computer_has(&mut cloud), "H");
        forget_g_there(&mut cloud, &mut first, &mut second, answer);
    }
}

/// The way out where G stays in use: forget it on that computer. That computer is then asked
/// once, and either answer ends with no old answer.
fn forget_g_there(
    cloud: &mut Cloud,
    first: &mut Computer,
    second: &mut Computer,
    answer: CloudDecision,
) {
    deprecate(second, 'g', None);
    second.sync(cloud);
    assert_eq!(asked(second), vec![CloudQuestionKind::BothChanged]);
    let answers = BTreeMap::from([(start_path('g'), answer)]);
    second.sync_with(cloud, &answers, CloudPolicy::default());
    for _ in 0..2 {
        first.sync(cloud);
        second.sync(cloud);
    }
    for computer in [&*first, &*second] {
        assert_eq!(asked(computer), Vec::new(), "{answer:?}");
        assert_eq!(current_on(computer), "H", "{answer:?}");
    }
    assert_eq!(new_computer_has(cloud), "H", "{answer:?}");
}

/// An older version sent only the "replaced", and the middles cannot go: the other computer
/// keeps G until it forgets it.
#[test]
fn a_retirement_sent_over_blocked_middles_ends_when_forgotten_there() {
    for answer in [CloudDecision::UseCloud, CloudDecision::KeepLocal] {
        let (mut cloud, mut first, mut second) = blocked_line("path");
        for claim in current_claims(&first) {
            if claim.claim_id == chain_id('g') {
                overwrite(&mut cloud, &claim);
            }
        }
        first.sync(&mut cloud);
        second.sync(&mut cloud);
        assert_eq!(current_on(&second), "G+H");
        forget_g_there(&mut cloud, &mut first, &mut second, answer);
    }
}

#[test]
fn a_claim_the_cloud_deleted_leads_no_middles_up() {
    LETTERS.with_borrow_mut(BTreeMap::clear);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    remember(&first, 'g', None, "Fact g.", "");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let path = start_path('g');
    let file = path.rsplit('/').next().expect("name");
    fs::remove_file(
        second
            .root
            .path()
            .join(CLAIMS_RELATIVE)
            .join(USER_ROOT_COLLECTION_ID)
            .join(file),
    )
    .expect("delete");
    second.rebuild();
    second.sync(&mut cloud);
    assert!(cloud.items[&path].deleted);
    chain(&first, &['g', 'm', 'h'], "", "");
    let m = chain_id('m');
    for _ in 0..3 {
        let outcome = first.sync(&mut cloud);
        assert!(outcome
            .uploads
            .iter()
            .all(|upload| claim_id(&upload.path) != Some(m.as_str())));
    }
}

#[test]
fn a_confidential_forgotten_end_leaves_no_old_answer() {
    let seen = edited_before_a_sync('g', |c| {
        chain(c, &['g', 'm'], "m", "confidential");
        deprecate(c, 'm', None);
    });
    assert_eq!(seen.second, "");
    assert_eq!(seen.fresh, "");
    assert_eq!(seen.held, 0);
}

/// Confidentiality travels with the claim: the other computer keeps it out of export files.
#[test]
fn a_received_retired_confidential_claim_stays_confidential() {
    LETTERS.with_borrow_mut(BTreeMap::clear);
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    remember(&first, 'g', None, "Fact g.", "");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    chain(&first, &['g', 'm', 'h'], "m", "confidential");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let received = current_claims(&second)
        .into_iter()
        .find(|claim| claim.claim_id == chain_id('m'))
        .expect("M");
    assert_eq!(received.visibility, RagVisibility::Confidential);
    assert_eq!(received.status, AssertionStatus::Superseded);
    let export = crate::bundle_store::preview_export_bundle(
        second.root.path(),
        BundleScope::AllPortable,
        crate::portable::BundleLimits::default(),
    )
    .expect("export");
    assert_eq!(export.confidential_excluded_count, 1);
}
