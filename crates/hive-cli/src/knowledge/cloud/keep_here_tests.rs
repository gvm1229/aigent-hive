//! "Keep only on this computer" as a mark in the knowledge itself (OV170-428).

use super::*;
use hive_wiki::collection::{CollectionKind, CollectionState, CollectionVisibility};
use hive_wiki::store::{CollectionRegistration, RagStore};

const SECRET: &str = "small mouse";
const EDITED: &str = "huge mouse";

impl Computer {
    fn record(&self, key: &str, fact: &str, more: &[&str]) {
        let root = self.root.path().to_str().unwrap();
        let mut arguments = vec![
            "--user-root",
            root,
            "--scope",
            "global",
            "--user-statement",
            fact,
            "--claim-key",
            key,
            "--kind",
            "preference",
            "--subject",
            "tools/editor",
            "--output",
            "json",
        ];
        arguments.extend(more);
        let arguments: Vec<_> = arguments.into_iter().map(str::to_owned).collect();
        let result = crate::knowledge::remember::run_remember(&arguments).unwrap();
        assert_eq!(result.exit_code, 0, "{}", result.message);
    }

    /// Identifier and text of every claim file.
    fn texts_of_claims(&self) -> Vec<(String, String)> {
        let folder = self.root.path().join(".hive/knowledge/Claims/user-root");
        self.claims()
            .into_iter()
            .map(|name| {
                let text = fs::read_to_string(folder.join(&name)).unwrap();
                (name.trim_end_matches(".md").to_owned(), text)
            })
            .collect()
    }

    fn id_holding(&self, fact: &str) -> String {
        let found = self.texts_of_claims().into_iter();
        let found = found.filter(|(_, text)| text.contains(fact));
        found
            .map(|(id, _)| id)
            .next()
            .expect("a claim with the fact")
    }

    fn marked(&self, fact: &str) -> bool {
        let id = self.id_holding(fact);
        let claims = self.texts_of_claims();
        let text = &claims.iter().find(|(known, _)| *known == id).unwrap().1;
        text.contains("keep_here: true")
    }

    fn keep_here(&mut self, fact: &str, answer: &str) -> KnowledgeResult {
        let id = self.id_holding(fact);
        self.run(&format!("keep-here --claim {id} --answer {answer}"))
    }

    /// Lose everything the last comparison said.
    fn forget_last_sync(&self) {
        fs::remove_file(self.root.path().join(".hive/runtime/cloud/state.json")).unwrap();
    }

    /// Every text any request of this computer's account tried to send.
    fn requests(&self) -> String {
        let databases = CloudProvider::ALL.map(|provider| self.world.database(provider));
        let pushed = databases
            .iter()
            .flat_map(|database| database.borrow().pushed.clone());
        pushed.collect()
    }
}

#[test]
fn kept_claim_is_never_sent() {
    let mut computer = Computer::new();
    computer.record("mouse", "The user prefers a small mouse", &[]);
    assert_eq!(computer.keep_here(SECRET, "yes").exit_code, 0);
    computer.connect("neon");
    computer.run("sync");
    assert!(!computer.requests().contains(SECRET));
    assert!(
        computer.requests().contains("dark editor"),
        "the rest went up"
    );

    computer.record("mouse", "The user prefers a huge mouse", &[]);
    assert!(computer.marked(EDITED), "the new text inherits the mark");
    computer.run("sync");
    computer.forget_last_sync();
    computer.run("sync");
    computer.run("sync --local-only upload");
    // Another, empty cloud.
    assert_eq!(computer.run("disconnect").exit_code, 0);
    computer.connect("supabase");
    computer.run("sync");
    let requests = computer.requests();
    assert!(
        !requests.contains(SECRET) && !requests.contains(EDITED),
        "{requests}"
    );
}

#[test]
fn send_all_leaves_a_marked_claim() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.record(
        "mouse",
        "The user prefers a small mouse",
        &["--expires-at", "2030-01-01"],
    );
    assert_eq!(computer.keep_here(SECRET, "yes").exit_code, 0);
    computer.forget_last_sync();
    computer.record("pen", "The user prefers a blue pen", &[]);
    computer.run("sync --local-only upload");
    computer.run("sync");
    assert!(computer.requests().contains("blue pen"));
    assert!(!computer.requests().contains(SECRET));
    assert!(computer.marked(SECRET), "sending all removes no mark");
}

#[test]
fn keeping_the_shown_knowledge_marks_it() {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.record("mouse", "The user prefers a small mouse", &[]);
    let screen = two.run("connect --provider neon");
    let step = two.choose(&screen, 0);
    assert_eq!(
        step.code, "hive.cloud-local-only-question",
        "{}",
        step.message
    );
    assert!(!two.marked(SECRET));
    let kept = two.run("sync --local-only keep");
    assert_eq!(kept.code, "hive.cloud-synced", "{}", kept.message);
    assert!(two.marked(SECRET));
    assert_eq!(kept.data.unwrap()["kept_here"], 1);
    two.run("sync --local-only upload");
    two.run("sync");
    assert!(!two.requests().contains(SECRET));
    // Removing the mark ends the answer, so the next sync sends it.
    assert_eq!(two.keep_here(SECRET, "no").exit_code, 0);
    two.run("sync");
    assert!(two.requests().contains(SECRET));
}

#[test]
fn a_marked_claim_that_ended_takes_nothing_along() {
    let mut computer = Computer::new();
    computer.record("mouse", "The user prefers a round mouse", &[]);
    computer.connect("neon");
    computer.run("sync");
    let public = computer.id_holding("round mouse");
    computer.record(
        "mouse",
        "The user prefers a small mouse",
        &["--expires-at", "2030-01-01"],
    );
    assert_eq!(computer.keep_here(SECRET, "yes").exit_code, 0);
    computer.run("sync");
    // The temporary claim ends and its file goes away.
    let gone = computer.id_holding(SECRET);
    let folder = computer
        .root
        .path()
        .join(".hive/knowledge/Claims/user-root");
    fs::remove_file(folder.join(format!("{gone}.md"))).unwrap();
    hive_wiki::store::RagStore::open(computer.root.path())
        .unwrap()
        .rebuild()
        .unwrap();
    computer.run("sync");
    computer.run("sync");
    let database = computer.world.database(CloudProvider::Neon);
    let database = database.borrow();
    let old = database
        .items
        .values()
        .find(|item| item.path.contains(&public))
        .unwrap();
    assert!(
        !old.deleted && !old.content.contains("superseded"),
        "{}",
        old.content
    );
    assert!(!computer.requests().contains(SECRET));
}

#[test]
fn answer_with_a_kept_side_leaves_the_other_computer_alone() {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.record("editor", "The user prefers a light editor", &[]);
    assert_eq!(two.keep_here("light editor", "yes").exit_code, 0);
    let joined = two.run("join neon --merge one-by-one");
    if joined.code == "hive.cloud-confirmation-needed" {
        two.choose(&joined, 0);
    }
    two.run("sync");
    let asked = two.run("conflicts");
    assert_eq!(
        asked.code, "hive.cloud-conflict-question",
        "{}",
        asked.message
    );
    let mine = choices(&asked)
        .into_iter()
        .flatten()
        .find(|line| line.ends_with("--answer this-computer"))
        .expect("a choice for this computer");
    let answered = two.run(mine.strip_prefix("hive knowledge cloud ").unwrap());
    assert_eq!(answered.exit_code, 0, "{}", answered.message);
    assert!(two.marked("light editor"));
    two.run("sync");
    one.run("sync");
    assert!(!two.requests().contains("light editor"));
    let kept = one.id_holding("dark editor");
    let text = one
        .texts_of_claims()
        .into_iter()
        .find(|(id, _)| *id == kept)
        .unwrap()
        .1;
    assert!(!text.contains("superseded"), "{text}");
}

#[test]
fn changing_another_setting_keeps_the_mark() {
    let mut computer = Computer::new();
    computer.record("mouse", "The user prefers a small mouse", &[]);
    assert_eq!(computer.keep_here(SECRET, "yes").exit_code, 0);
    for more in [
        ["--pin", "yes"],
        ["--expires-at", "2030-01-01"],
        ["--alias", "pointer"],
    ] {
        computer.record("mouse", "The user prefers a small mouse", &more);
        assert!(computer.marked(SECRET), "{more:?}");
    }
}

#[test]
fn kept_claim_is_in_backup_not_in_bundle() {
    let mut computer = Computer::new();
    computer.record("mouse", "The user prefers a round mouse", &[]);
    computer.record(
        "mouse",
        "The user prefers a small mouse",
        &["--expires-at", "2030-01-01"],
    );
    assert_eq!(computer.keep_here(SECRET, "yes").exit_code, 0);
    let root = computer.root.path().to_str().unwrap().to_owned();
    let out = tempfile::tempdir().unwrap();
    let bundle = out.path().canonicalize().unwrap().join("all.hivekb");
    let bundle = bundle.to_str().unwrap().to_owned();
    let arguments = [
        "--user-root",
        &root,
        "--scope",
        "global",
        "--bundle",
        &bundle,
    ];
    let exported = crate::knowledge::run_export(&arguments.map(str::to_owned)).unwrap();
    assert!(
        exported
            .message
            .contains("2 claim(s) kept only on this computer"),
        "{}",
        exported.message
    );
    assert_eq!(exported.data.unwrap()["kept_here_excluded_count"], 2);
    let fresh = Computer::empty();
    let root = fresh.root.path().canonicalize().unwrap();
    let root = root.to_str().unwrap();
    let arguments = ["--user-root", root, "--bundle", &bundle, "--apply"];
    crate::knowledge::run_import(&arguments.map(str::to_owned)).expect("the bundle imports");
    assert!(!fresh
        .texts_of_claims()
        .iter()
        .any(|(_, text)| text.contains(SECRET)));

    let root = computer.root.path().canonicalize().unwrap();
    let copy = crate::knowledge::optimize_apply::full_backup(&root, "keep").unwrap();
    let copy = holding(&root.join(copy), SECRET);
    assert!(copy
        .expect("the backup holds the claim")
        .contains("keep_here: true"));
}

fn holding(folder: &Path, fact: &str) -> Option<String> {
    for entry in fs::read_dir(folder).ok()? {
        let path = entry.ok()?.path();
        let found = if path.is_dir() {
            holding(&path, fact)
        } else {
            fs::read_to_string(&path)
                .ok()
                .filter(|text| text.contains(fact))
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

#[test]
fn keep_here_marks_unmarks_and_refuses() {
    let mut computer = Computer::new();
    computer.record("mouse", "The user prefers a small mouse", &[]);
    let unknown = computer.run("keep-here --claim claim-none --answer yes");
    assert_eq!(
        unknown.code, "hive.cloud-keep-here-unknown",
        "{}",
        unknown.message
    );
    // Without a cloud.
    let yes = computer.keep_here(SECRET, "yes");
    assert!(
        yes.message.contains("may still be in the cloud"),
        "{}",
        yes.message
    );
    assert!(computer
        .keep_here(SECRET, "yes")
        .message
        .contains("already stays"));
    let no = computer.keep_here(SECRET, "no");
    assert!(
        no.message.contains("No cloud is connected"),
        "{}",
        no.message
    );
    assert!(!computer.marked(SECRET));
    assert!(computer
        .keep_here(SECRET, "no")
        .message
        .contains("has no mark"));

    assert_eq!(computer.keep_here(SECRET, "yes").exit_code, 0);
    computer.connect("neon");
    computer.run("sync");
    assert!(computer
        .run("status")
        .message
        .contains("marked to stay only here: 1"));
    let no = computer.keep_here(SECRET, "no");
    assert!(no.message.contains("with the next sync"), "{}", no.message);
    computer.run("sync");
    assert!(
        computer.requests().contains(SECRET),
        "an unmarked claim goes up"
    );

    let refused = computer.keep_here(SECRET, "yes");
    assert_eq!(
        refused.code, "hive.cloud-keep-here-shared",
        "{}",
        refused.message
    );
    assert!(!computer.marked(SECRET));
}

#[test]
fn removing_a_project_mark_says_projects_stay_here() {
    let mut computer = Computer::new();
    let folder = tempfile::tempdir().unwrap();
    let id = format!("collection-{}", "b".repeat(64));
    hive_wiki::store::RagStore::open(computer.root.path())
        .unwrap()
        .register_collection(hive_wiki::store::CollectionRegistration {
            collection_id: Some(id),
            kind: hive_wiki::collection::CollectionKind::RegisteredProject,
            state: hive_wiki::collection::CollectionState::Attached,
            aliases: vec!["alpha".to_owned()],
            local_locator: Some(folder.path().canonicalize().unwrap()),
            source_project_id: Some("alpha".to_owned()),
            default_visibility: hive_wiki::collection::CollectionVisibility::ProjectPrivate,
            portable_identity: None,
            reviewed_inventory_digest: None,
        })
        .unwrap();
    fs::create_dir_all(folder.path().join(".hive/config")).unwrap();
    fs::write(
        folder.path().join(".hive/config/harness.toml"),
        "wiki_enabled = true\nwiki_language = \"en\"\n",
    )
    .unwrap();
    let root = computer.root.path().to_str().unwrap().to_owned();
    let target = folder.path().canonicalize().unwrap();
    let arguments = [
        "--user-root",
        &root,
        "--scope",
        "project",
        "--target",
        target.to_str().unwrap(),
        "--user-statement",
        "Alpha ships on Mondays",
        "--claim-key",
        "ship-day",
        "--kind",
        "decision",
        "--subject",
        "ops/ship",
        "--output",
        "json",
    ]
    .map(str::to_owned);
    let result = crate::knowledge::remember::run_remember(&arguments).unwrap();
    assert_eq!(result.exit_code, 0, "{}", result.message);
    let claims = hive_wiki::store::RagStore::open(computer.root.path())
        .unwrap()
        .load_canonical_snapshot(1)
        .unwrap()
        .claims;
    let claim = claims
        .iter()
        .find(|claim| claim.claim_key == "ship-day")
        .unwrap();
    let claim = claim.claim_id.clone();
    for answer in ["yes", "no"] {
        let done = computer.run(&format!("keep-here --claim {claim} --answer {answer}"));
        assert_eq!(done.exit_code, 0, "{}", done.message);
        if answer == "no" {
            assert!(
                done.message
                    .contains("does not send project knowledge to the cloud yet"),
                "{}",
                done.message
            );
        }
    }
}

/// Marking a claim takes what it replaced along, or the older text leaves (OV170-428).
#[test]
fn marking_takes_the_older_versions_along() {
    let mut computer = Computer::new();
    computer.record("pay", "The user prefers pay 100", &[]);
    computer.record("pay", "The user prefers pay 110", &[]);
    assert_eq!(computer.keep_here("pay 110", "yes").exit_code, 0);
    assert!(computer.marked("pay 100"));
    // Removing the mark is for the chosen claim only, so the older text stays.
    assert_eq!(computer.keep_here("pay 110", "no").exit_code, 0);
    computer.connect("neon");
    computer.run("sync");
    assert!(computer.requests().contains("pay 110"));
    assert!(!computer.requests().contains("pay 100"));
}

#[test]
fn marking_says_which_older_versions_the_cloud_has() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.record("pay", "The user prefers pay 100", &[]);
    computer.run("sync");
    computer.record("pay", "The user prefers pay 110", &[]);
    let result = computer.keep_here("pay 110", "yes");
    assert!(
        result
            .message
            .contains("Earlier versions already in the cloud stay there: 1."),
        "{}",
        result.message
    );
    assert!(!computer.marked("pay 100"));
}

/// "Both" gives the new key to the marked side, so no computer receives one text twice.
#[test]
fn both_keeps_the_public_text_under_its_key() {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.record("editor", "The user prefers a light editor", &[]);
    assert_eq!(two.keep_here("light editor", "yes").exit_code, 0);
    let joined = two.run("join neon --merge one-by-one");
    if joined.code == "hive.cloud-confirmation-needed" {
        two.choose(&joined, 0);
    }
    two.run("sync");
    let asked = two.run("conflicts");
    assert!(
        asked
            .message
            .contains("`The user prefers a light editor` is marked"),
        "{}",
        asked.message
    );
    let both = choices(&asked)
        .into_iter()
        .flatten()
        .find(|line| line.ends_with("--answer both"))
        .expect("a choice for both");
    let answered = two.run(both.strip_prefix("hive knowledge cloud ").unwrap());
    assert!(
        answered.message.contains("does not change"),
        "{}",
        answered.message
    );
    two.run("sync");
    one.run("sync");
    let current = |computer: &Computer| {
        let claims = computer.texts_of_claims().into_iter();
        claims
            .filter(|(_, text)| !text.contains("status: superseded"))
            .count()
    };
    assert_eq!(current(&one), 1, "{:?}", one.texts_of_claims());
    assert_eq!(current(&two), 2, "{:?}", two.texts_of_claims());
    assert!(two.marked("light editor"));
    assert!(!two.requests().contains("light editor"));
}

/// "Cloud" takes the other computers' text, which is public: the successor carries no mark.
#[test]
fn taking_the_cloud_side_leaves_no_mark_on_it() {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.record("editor", "The user prefers a light editor", &[]);
    assert_eq!(two.keep_here("light editor", "yes").exit_code, 0);
    let joined = two.run("join neon --merge one-by-one");
    if joined.code == "hive.cloud-confirmation-needed" {
        two.choose(&joined, 0);
    }
    two.run("sync");
    let asked = two.run("conflicts");
    let theirs = choices(&asked)
        .into_iter()
        .flatten()
        .find(|line| line.ends_with("--answer cloud"))
        .expect("a choice for the cloud");
    let settled = two.run(theirs.strip_prefix("hive knowledge cloud ").unwrap());
    let claims = two.texts_of_claims();
    let (_, text) = claims
        .iter()
        .find(|(_, text)| text.contains("dark editor") && !text.contains("status: superseded"))
        .unwrap_or_else(|| panic!("no current claim: {claims:?}"));
    assert!(!text.contains("keep_here"), "{text}");
    assert!(
        settled.message.contains("does not change"),
        "{}",
        settled.message
    );
}

#[test]
fn only_what_the_cloud_holds_now_counts_as_published() {
    use crate::knowledge::cloud::published_claims;
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.run("sync");
    let root = computer.root.path().to_owned();
    let id = computer.id_holding("dark editor");
    assert!(published_claims(&root).contains(&id));
    let folder = root.join(".hive/runtime/cloud");
    let state = fs::read_to_string(folder.join("state.json")).unwrap();
    let mut deleted: Value = serde_json::from_str(&state).unwrap();
    for (_, base) in deleted["state"]["base"].as_object_mut().unwrap() {
        base["sha256"] = Value::Null;
    }
    fs::write(folder.join("state.json"), deleted.to_string()).unwrap();
    assert!(published_claims(&root).is_empty(), "a deleted entry");
    fs::write(folder.join("state.json"), state).unwrap();
    fs::remove_file(folder.join("connection.json")).unwrap();
    assert!(published_claims(&root).is_empty(), "no connection");
}

#[test]
fn status_counts_only_current_marked_knowledge() {
    let mut computer = Computer::new();
    computer.record("pay", "The user prefers pay 100", &[]);
    computer.record("pay", "The user prefers pay 110", &[]);
    assert_eq!(computer.keep_here("pay 110", "yes").exit_code, 0);
    let status = computer.run("status");
    assert_eq!(status.data.unwrap()["kept_here"], 1);
}

#[test]
fn a_merge_adds_no_mark_to_a_claim_the_cloud_has() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.run("sync");
    let root = computer.root.path().to_owned();
    let store = hive_wiki::store::RagStore::open(&root).unwrap();
    let claims = store.load_canonical_snapshot(1).unwrap().claims;
    let survivor = claims[0].clone();
    let mut retired = survivor.clone();
    retired.claim_id = format!("claim-{}", "0".repeat(64));
    hive_wiki::rag::set_kept_here(&mut retired, true);
    let mut merged = retired.clone();
    merged.lifetime = Some(hive_wiki::rag::ClaimLifetime {
        deprecated: Some(hive_wiki::rag::ClaimDeprecation {
            at: "2026-12-25T00:00:00Z".to_owned(),
            reason: "same text".to_owned(),
            replaced_by: Some(survivor.claim_id.clone()),
        }),
        keep_here: true,
        ..hive_wiki::rag::ClaimLifetime::default()
    });
    let pairs = [(retired, merged)];
    let changed =
        crate::knowledge::optimize_apply::mark_survivors(&store, &root, &claims, &pairs).unwrap();
    assert!(changed.is_empty(), "{changed:?}");
}

#[test]
fn removing_a_mark_drops_the_old_answer_and_compares_everything() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.run("sync");
    let cloud = computer.cloud().unwrap();
    let records = Records::new(computer.root.path());
    let mut state = records.state(&cloud);
    let held = ".hive/portable/collections/user-root/Claims/claim-one.md".to_owned();
    state.held.insert(held.clone());
    state.last_version = 7;
    records.save_state(&cloud, &state).unwrap();
    records.send_after_unmarking("claim-one").unwrap();
    let state = records.state(&cloud);
    assert!(!state.held.contains(&held));
    assert_eq!(state.last_version, 0);
}

/// The answer "keep" is written into the knowledge before anything can stop the run.
#[test]
fn keeping_marks_even_when_the_plan_stops_the_sync() {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.record("mouse", "The user prefers a small mouse", &[]);
    let screen = two.run("connect --provider neon");
    let step = two.choose(&screen, 0);
    if step.code == "hive.cloud-confirmation-needed" {
        two.choose(&step, 0);
    }
    two.world.organizations[0].2 = "launch";
    let stopped = two.on("2027-04-02", "sync --local-only keep");
    assert_eq!(
        stopped.code, "hive.cloud-sync-stopped",
        "{}",
        stopped.message
    );
    assert!(two.marked(SECRET));
}

#[test]
fn removing_a_mark_removes_it_from_the_same_text() {
    use hive_wiki::scan::{
        build_inventory, validate_claims, ClaimEvidence, ClaimEvidenceKind,
        ClaimKind as ScanClaimKind, ReviewedClaim, ScanFileKind, ScanInputFile, ScanLimits,
        ScanOptions, ScanRootKind, SCAN_SCHEMA_VERSION,
    };
    let mut computer = Computer::new();
    let scanned = tempfile::tempdir().expect("scanned root");
    let evidence = b"promotion evidence\n";
    std::fs::write(scanned.path().join("README.md"), evidence).expect("evidence");
    let inventory = build_inventory(
        &[ScanInputFile {
            relative_path: "README.md",
            bytes: evidence,
            observed_byte_len: evidence.len(),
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
    let reviewed = ReviewedClaim {
        schema_version: SCAN_SCHEMA_VERSION,
        claim_id: "scanned-decision".to_owned(),
        kind: ScanClaimKind::Decision,
        statement: "Hive keeps scanned promotion apart from retrieval.".to_owned(),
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
    };
    let validated = validate_claims(&inventory, &[reviewed]).expect("reviewed claims");
    let store = RagStore::open(computer.root.path()).expect("store");
    let collection = store
        .register_scanned_collection_atomic(
            CollectionRegistration {
                collection_id: None,
                kind: CollectionKind::Directory,
                state: CollectionState::Attached,
                aliases: vec!["scanned".to_owned()],
                local_locator: Some(scanned.path().to_path_buf()),
                source_project_id: None,
                default_visibility: CollectionVisibility::ProjectPrivate,
                portable_identity: None,
                reviewed_inventory_digest: Some(validated.inventory_digest.clone()),
            },
            &validated,
        )
        .expect("scan registration")
        .collection;
    store
        .auto_promote_reviewed_scan_claims_atomic(&collection.collection_id)
        .expect("promotion");
    let claims = store.load_canonical_snapshot(1).expect("claims").claims;
    let id = |global: bool| {
        claims
            .iter()
            .find(|claim| {
                claim.normalized_fact.contains("scanned promotion")
                    && (claim.collection_id == "user-root") == global
            })
            .expect("claim")
            .claim_id
            .clone()
    };
    let (original, copy) = (id(false), id(true));
    for claim in [&original, &copy] {
        let marked = computer.run(&format!("keep-here --claim {claim} --answer yes"));
        assert_eq!(marked.exit_code, 0, "{}", marked.message);
    }
    let removed = computer.run(&format!("keep-here --claim {original} --answer no"));
    let message = &removed.message;
    assert!(
        message.contains(
            "Marks removed that kept this knowledge or its text here: 2. Projects: scanned."
        ),
        "{message}"
    );
    let claims = computer.texts_of_claims();
    assert!(
        !claims.iter().any(|(_, text)| text.contains("keep_here")),
        "{claims:?}"
    );
}

/// The claim under `key`.
fn id_under(computer: &Computer, key: &str) -> String {
    let line = format!("claim_key: {key}\n");
    let claims = computer.texts_of_claims();
    let (id, _) = claims
        .iter()
        .find(|(_, text)| text.contains(&line))
        .unwrap_or_else(|| panic!("no claim under {key}: {claims:?}"));
    id.clone()
}

#[test]
fn marking_says_that_the_same_text_is_in_the_cloud() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.record("pay", "The user prefers pay 100", &[]);
    computer.run("sync");
    computer.record("salary", "The user prefers pay 100", &[]);
    let id = id_under(&computer, "salary");
    let marked = computer.run(&format!("keep-here --claim {id} --answer yes"));
    assert!(
        marked
            .message
            .contains("Knowledge with the same text is already in the cloud."),
        "{}",
        marked.message
    );
}

/// A claim that only its text holds can be released too.
#[test]
fn removing_a_mark_works_from_a_claim_held_by_its_text() {
    let mut computer = Computer::new();
    computer.record("pay", "The user prefers pay 100", &[]);
    computer.record("salary", "The user prefers pay 100", &[]);
    let (pay, salary) = (id_under(&computer, "pay"), id_under(&computer, "salary"));
    let marked = computer.run(&format!("keep-here --claim {pay} --answer yes"));
    assert_eq!(marked.exit_code, 0, "{}", marked.message);
    computer.run(&format!("keep-here --claim {salary} --answer no"));
    let claims = computer.texts_of_claims();
    assert!(
        !claims.iter().any(|(_, text)| text.contains("keep_here")),
        "{claims:?}"
    );
}

/// What a mark keeps here without its own mark is named, counted apart and can be released.
#[test]
fn a_claim_held_along_with_a_mark_is_shown_and_released() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.record("pay", "The user prefers pay 100", &[]);
    computer.record("salary", "The user prefers pay 100", &[]);
    let (pay, salary) = (id_under(&computer, "pay"), id_under(&computer, "salary"));
    computer.run(&format!("keep-here --claim {pay} --answer yes"));
    let status = computer.run("status");
    let data = status.data.unwrap();
    assert_eq!(data["held_with_mark"][0]["claim_id"], salary.as_str());
    assert_eq!(data["held_with_mark"][0]["why"], "same-text");
    assert!(status.message.contains(&salary), "{}", status.message);

    let root = computer.root.path().canonicalize().unwrap();
    let bundle = root.join("along.hivekb").to_string_lossy().into_owned();
    let root = root.to_string_lossy().into_owned();
    let arguments = [
        "--user-root",
        &root,
        "--scope",
        "global",
        "--bundle",
        &bundle,
    ];
    let exported = crate::knowledge::run_export(&arguments.map(str::to_owned)).unwrap();
    assert!(
        exported
            .message
            .contains("1 claim(s) kept only on this computer")
            && exported.message.contains("1 claim(s) without a mark"),
        "{}",
        exported.message
    );

    computer.run(&format!("keep-here --claim {salary} --answer no"));
    let status = computer.run("status");
    assert_eq!(
        status.data.unwrap()["held_with_mark"],
        serde_json::json!([])
    );
}
