//! "Keep only on this computer" as a mark in the knowledge itself (OV170-428).

use super::*;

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
    two.forget_last_sync();
    two.run("sync --local-only upload");
    assert!(!two.requests().contains(SECRET));
    // Removing the mark ends the answer, so the next sync sends it.
    two.run("sync --local-only keep");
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
        exported.message.contains("1 claim(s) marked to stay only"),
        "{}",
        exported.message
    );
    assert_eq!(exported.data.unwrap()["kept_here_excluded_count"], 1);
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
        yes.message.contains("stays only on this computer"),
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
