//! OV170-411: the same project on two computers, and everything that only looks like it.

use super::{choices, Computer};
use crate::knowledge::cloud::cost::CloudProvider;
use crate::knowledge::KnowledgeResult;
use hive_wiki::collection::{CollectionRecord, CollectionState};
use hive_wiki::project_link::is_link_alias;
use hive_wiki::store::RagStore;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const HARNESS: &str = "wiki_enabled = true\nwiki_language = \"both\"\n";
const APP: &str = "https://github.com/me/app.git";

fn git(folder: &Path, arguments: &[&str]) {
    let output = crate::user_install::git_command()
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{arguments:?}: {output:?}");
}

/// A repository with one commit whose content decides the first commit.
fn repository(folder: &Path, content: &str, remote: Option<&str>) {
    fs::create_dir_all(folder.join("part")).unwrap();
    fs::create_dir_all(folder.join("other")).unwrap();
    git(folder, &["init", "--quiet"]);
    for name in ["read.me", "part/read.me", "other/read.me"] {
        fs::write(folder.join(name), content).unwrap();
    }
    git(folder, &["add", "."]);
    git(folder, &["commit", "--quiet", "-m", content]);
    if let Some(remote) = remote {
        git(folder, &["remote", "add", "origin", remote]);
    }
}

fn copy(from: &Path, to: &Path, remote: Option<&str>) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    let place = to.to_str().unwrap();
    git(from, &["clone", "--quiet", ".", place]);
    git(to, &["remote", "remove", "origin"]);
    if let Some(remote) = remote {
        git(to, &["remote", "add", "origin", remote]);
    }
}

impl Computer {
    /// A folder on this computer.
    fn place(&self, relative: &str) -> PathBuf {
        let folder = self.root.path().join("code").join(relative);
        fs::create_dir_all(&folder).unwrap();
        hive_wiki::shared::canonical_root(&folder).unwrap()
    }

    fn set_up(&self, folder: &Path) {
        fs::create_dir_all(folder.join(".hive/config")).unwrap();
        fs::create_dir_all(folder.join(".hive/knowledge/Wiki")).unwrap();
        fs::write(folder.join(".hive/config/harness.toml"), HARNESS).unwrap();
        hive_wiki::shared::ensure_project_registry(self.root.path()).unwrap();
        crate::knowledge::auto_register::register_hive_project(folder, self.root.path()).unwrap();
        crate::project_catalog::after_project_change(self.root.path(), folder);
        assert!(self.collection(folder).is_some(), "registered");
    }

    fn note(&self, folder: &Path, key: &str, fact: &str) {
        let (root, folder) = (self.root.path().to_str().unwrap(), folder.to_str().unwrap());
        let arguments = [
            "--user-root",
            root,
            "--target",
            folder,
            "--scope",
            "project",
            "--user-statement",
            fact,
            "--claim-key",
            key,
            "--kind",
            "decision",
            "--subject",
            "project/build",
            "--output",
            "json",
        ]
        .map(str::to_owned);
        let result = crate::knowledge::remember::run_remember(&arguments).unwrap();
        assert_eq!(result.exit_code, 0, "{}", result.message);
    }

    /// What a search in the folder finds of project knowledge.
    fn finds(&self, folder: &Path, word: &str) -> bool {
        let (root, folder) = (self.root.path().to_str().unwrap(), folder.to_str().unwrap());
        let arguments = [
            "--user-root",
            root,
            "--target",
            folder,
            "--scope",
            "auto",
            "--query",
            word,
            "--output",
            "json",
        ]
        .map(str::to_owned);
        let result = crate::knowledge::retrieve::run_retrieve(&arguments).unwrap();
        serde_json::to_string(&result.data).unwrap().contains(word)
    }

    fn registry(&self) -> Vec<CollectionRecord> {
        let store = RagStore::open(self.root.path()).unwrap();
        store.validate_current().unwrap();
        store.load_registry().unwrap().collections
    }

    fn collection(&self, folder: &Path) -> Option<CollectionRecord> {
        let folder = folder.to_str().unwrap();
        self.registry().into_iter().find(|record| {
            record.state == CollectionState::Attached
                && record.local_locator.as_deref() == Some(folder)
        })
    }

    fn id_of(&self, folder: &Path) -> String {
        self.collection(folder).unwrap().collection_id
    }

    fn facts(&self, folder: &Path) -> Vec<String> {
        let store = RagStore::open(self.root.path()).unwrap();
        let claims = store.load_collection_claims(&self.id_of(folder)).unwrap();
        let mut facts: Vec<_> = claims
            .iter()
            .filter(|claim| !hive_wiki::rag::is_retired(claim))
            .map(|claim| claim.normalized_fact.clone())
            .collect();
        facts.sort();
        facts
    }

    /// Sync until nothing moves any more.
    fn settle_down(&mut self) -> KnowledgeResult {
        let result = self.run("sync");
        assert_eq!(result.exit_code, 0, "{}", result.message);
        result
    }

    /// The open question, answered: `true` for the same project.
    #[track_caller]
    fn answer(&mut self, same: bool) {
        let screen = self.run("conflicts");
        assert_eq!(
            screen.code, "hive.cloud-conflict-question",
            "{}",
            screen.message
        );
        assert!(
            screen
                .message
                .contains("the same one you use on another computer"),
            "{}",
            screen.message
        );
        assert_eq!(choices(&screen).len(), 3);
        let done = self.choose(&screen, usize::from(!same));
        assert_eq!(done.code, "hive.cloud-conflict-settled", "{}", done.message);
    }

    /// The two collections of the first question about a project, the own one first.
    fn open_question(&self) -> (String, String) {
        let cloud = self.cloud().unwrap();
        let state = self.records().state(&cloud);
        super::super::same_project::first_open(self.root.path(), &state).unwrap()
    }

    fn questions(&mut self) -> bool {
        self.run("conflicts").code != "hive.cloud-no-conflicts"
    }
}

/// Connected computers that already share the global knowledge.
fn pair() -> (Computer, Computer) {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    assert_eq!(two.join("neon").code, "hive.cloud-connected");
    (one, two)
}

fn exchange(one: &mut Computer, two: &mut Computer) {
    for _ in 0..3 {
        one.settle_down();
        two.settle_down();
    }
}

/// Every text of the made-up cloud and of the Hive folders of a computer.
fn stored(computer: &Computer) -> String {
    let database = computer.world.database(CloudProvider::Neon);
    let mut text = serde_json::to_string(&database.borrow().items).unwrap();
    for name in ["collections.yml", "projects.yml"] {
        text += &fs::read_to_string(computer.root.path().join(".hive/config").join(name)).unwrap();
    }
    text
}

#[test]
fn the_same_repository_in_another_folder_shares_knowledge_both_ways() {
    let (mut one, mut two) = pair();
    let here = one.place("work/app");
    repository(
        &here,
        "app",
        Some("https://me:ghp_hidden@github.com/me/App.git"),
    );
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();

    let there = two.place("Projekte/my app").join("clone");
    copy(&here, &there, Some("git@github.com:me/app.git"));
    let there = hive_wiki::shared::canonical_root(&there).unwrap();
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    assert_ne!(two.id_of(&there), one.id_of(&here));
    let done = two.settle_down();
    assert!(
        done.message.contains("Connected with the same project"),
        "{}",
        done.message
    );
    assert!(done.message.contains("project-join"), "{}", done.message);
    assert!(two.finds(&there, "zebrafish"));
    one.settle_down();
    assert!(one.finds(&here, "armadillo"));
    assert_eq!(two.id_of(&there), one.id_of(&here));

    // Writing goes on in both directions, and the setup does not undo the connection.
    two.set_up(&there);
    let user_root = two.root.path().to_path_buf();
    let known = hive_wiki::project_link::project_id_for(&user_root, &there).unwrap();
    assert_eq!(
        two.collection(&there).unwrap().source_project_id,
        Some(known)
    );
    two.note(&there, "lint.tool", "The linter is called pelican");
    one.note(&here, "docs.tool", "The docs are written by a walrus");
    exchange(&mut one, &mut two);
    assert_eq!(one.facts(&here), two.facts(&there));
    assert_eq!(one.facts(&here).len(), 4);
    assert!(!one.questions() && !two.questions());
    assert_eq!(two.settle_down().data.unwrap()["sent"], 0);
    for text in [stored(&one), stored(&two)] {
        assert!(
            !text.contains("ghp_hidden") && !text.contains("github.com"),
            "{text}"
        );
    }
}

#[test]
fn projects_from_before_are_joined_once_without_losing_or_doubling_a_fact() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    let there = two.place("b/app");
    repository(&here, "app", Some(APP));
    fs::remove_dir(&there).unwrap();
    copy(&here, &there, Some(APP));
    one.set_up(&here);
    two.set_up(&there);
    for number in 0..15 {
        one.note(
            &here,
            &format!("one.k{number}"),
            &format!("Fact {number} of one"),
        );
        two.note(
            &there,
            &format!("two.k{number}"),
            &format!("Fact {number} of two"),
        );
    }
    for (computer, folder) in [(&one, &here), (&two, &there)] {
        computer.note(folder, "both.same", "Both know this");
    }
    one.note(&here, "both.other", "One says left");
    two.note(&there, "both.other", "Two says right");
    one.settle_down();
    two.settle_down();
    exchange(&mut one, &mut two);
    assert_eq!(one.id_of(&here), two.id_of(&there));
    assert_eq!(one.facts(&here), two.facts(&there));
    assert_eq!(one.facts(&here).len(), 33, "{:?}", one.facts(&here));
    // Only the topic both decided differently needs the user.
    let screen = one.run("conflicts");
    assert!(screen.message.contains("both.other"), "{}", screen.message);
}

/// The cloud and the files as 0.17.0-test.38 leaves them: no marks, no kept records and nothing
/// that tells where a fact was recorded.
fn age(computer: &Computer) {
    for name in ["projects.json", "recorded-here"] {
        let _ = fs::remove_file(computer.root.path().join(".hive/runtime/cloud").join(name));
    }
    let store = RagStore::open(computer.root.path()).unwrap();
    store
        .update_project_links(|registry| {
            for record in &mut registry.collections {
                record.aliases.retain(|alias| !is_link_alias(alias));
            }
        })
        .unwrap();
    let file = computer.root.path().join(".hive/runtime/cloud/state.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["state"].as_object_mut().unwrap().remove("records");
    fs::write(&file, state.to_string()).unwrap();
}

/// The records in the cloud as an older Hive writes them.
fn age_cloud(computer: &Computer) {
    let database = computer.world.database(CloudProvider::Neon);
    for item in database
        .borrow_mut()
        .items
        .values_mut()
        .filter(|item| item.path.ends_with("collection.json"))
    {
        if let Ok(mut record) = serde_json::from_str::<Value>(&item.content) {
            let aliases = record["aliases"].as_array_mut().unwrap();
            aliases.retain(|alias| !is_link_alias(alias.as_str().unwrap()));
            item.content = record.to_string();
            item.sha256 = hive_core::sha256_digest(item.content.as_bytes());
        }
    }
}

#[test]
fn an_older_computer_is_not_disturbed_and_joins_after_its_update() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();
    age(&one);
    age_cloud(&one);
    let there = two.place("b").join("app");
    copy(&here, &there, Some(APP));
    let there = hive_wiki::shared::canonical_root(&there).unwrap();
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    two.settle_down();
    two.settle_down();
    assert!(!two.finds(&there, "zebrafish"));
    assert!(one.finds(&here, "zebrafish"));
    // The older version reads these records strictly: the same fields, one more alias.
    let database = one.world.database(CloudProvider::Neon);
    for item in database
        .borrow()
        .items
        .values()
        .filter(|item| item.path.ends_with("collection.json"))
    {
        if let Ok(record) = serde_json::from_str::<Value>(&item.content) {
            let names: Vec<_> = record.as_object().unwrap().keys().cloned().collect();
            let known = [
                "aliases",
                "collection_id",
                "default_visibility",
                "kind",
                "source_project_id",
            ];
            assert_eq!(names, known);
        }
    }

    exchange(&mut one, &mut two);
    assert_eq!(one.facts(&here), two.facts(&there));
    assert_eq!(one.facts(&here).len(), 2);
}

#[test]
fn a_fork_a_copy_and_a_renamed_address_are_asked_and_the_answer_stays() {
    for (remote, same) in [
        (Some("https://github.com/you/app.git"), false),
        (Some("https://github.com/me/renamed.git"), true),
        (None, true),
    ] {
        let (mut one, mut two) = pair();
        let here = one.place("a/app");
        repository(&here, "app", Some(APP));
        one.set_up(&here);
        one.note(&here, "build.tool", "The build uses zebrafish");
        one.settle_down();
        let there = two.place("b").join("other");
        copy(&here, &there, remote);
        let there = hive_wiki::shared::canonical_root(&there).unwrap();
        two.set_up(&there);
        two.note(&there, "test.tool", "The tests use armadillo");
        exchange(&mut one, &mut two);
        assert!(!two.finds(&there, "zebrafish"), "{remote:?}");
        assert!(!one.finds(&here, "armadillo"), "{remote:?}");

        two.answer(same);
        two.set_up(&there);
        exchange(&mut one, &mut two);
        assert_eq!(two.finds(&there, "zebrafish"), same, "{remote:?}");
        assert_eq!(one.finds(&here, "armadillo"), same, "{remote:?}");
        assert!(!one.questions() && !two.questions(), "{remote:?}");
    }
}

#[test]
fn unrelated_projects_and_parts_of_one_repository_stay_apart() {
    let (mut one, mut two) = pair();
    let whole = one.place("mono");
    repository(&whole, "mono", Some("git@github.com:me/mono.git"));
    let (part, other) = (whole.join("part"), whole.join("other"));
    one.set_up(&part);
    one.set_up(&other);
    one.note(&part, "part.tool", "The part uses zebrafish");
    one.note(&other, "other.tool", "The other uses walrus");
    let app = one.place("x/app");
    repository(&app, "one kind of app", Some(APP));
    one.set_up(&app);
    one.note(&app, "app.tool", "The app uses pelican");
    one.settle_down();

    let copied = two.place("y").join("whole");
    copy(&whole, &copied, Some("https://github.com/me/mono"));
    let part_two = hive_wiki::shared::canonical_root(&copied.join("part")).unwrap();
    two.set_up(&part_two);
    let app_two = two.place("z/app");
    repository(
        &app_two,
        "another kind of app",
        Some("https://github.com/me/app2"),
    );
    two.set_up(&app_two);
    exchange(&mut one, &mut two);
    assert!(two.finds(&part_two, "zebrafish"));
    assert!(!two.finds(&part_two, "walrus"));
    assert!(!two.finds(&app_two, "pelican"));
    assert!(!one.questions() && !two.questions());
}

#[test]
fn a_second_clone_on_one_computer_keeps_its_own_knowledge() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    let clone = one.place("b").join("app");
    copy(&here, &clone, Some(APP));
    let clone = hive_wiki::shared::canonical_root(&clone).unwrap();
    one.set_up(&here);
    one.set_up(&clone);
    one.note(&here, "first.tool", "The first uses zebrafish");
    one.note(&clone, "second.tool", "The second uses walrus");
    let there = two.place("c").join("app");
    copy(&here, &there, Some(APP));
    let there = hive_wiki::shared::canonical_root(&there).unwrap();
    two.set_up(&there);
    exchange(&mut one, &mut two);
    assert_ne!(one.id_of(&here), one.id_of(&clone));
    assert!(!one.finds(&here, "walrus") && !one.finds(&clone, "zebrafish"));
    // The other computer shares exactly one of them.
    assert_ne!(two.finds(&there, "zebrafish"), two.finds(&there, "walrus"));
}

#[test]
fn folders_without_git_are_asked_by_name_only() {
    let (mut one, mut two) = pair();
    let (notes, there) = (one.place("a/Notes"), two.place("b/notes"));
    let stranger = two.place("b/recipes");
    one.set_up(&notes);
    one.note(&notes, "note.tool", "The notes mention zebrafish");
    one.settle_down();
    two.set_up(&there);
    two.set_up(&stranger);
    exchange(&mut one, &mut two);
    assert!(!two.finds(&there, "zebrafish"));
    two.answer(true);
    assert!(!two.questions());
    exchange(&mut one, &mut two);
    assert!(two.finds(&there, "zebrafish"));
    assert!(!two.finds(&stranger, "zebrafish"));
}

/// Two computers with the same user name and folder give different projects one ID.
#[test]
fn different_projects_in_the_same_path_do_not_mix() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();
    let own = one.collection(&here).unwrap();

    // The second computer has its own project under exactly this ID.
    let there = two.place("b/app");
    two.set_up(&there);
    let old = two.collection(&there).unwrap();
    let registry = two.root.path().join(".hive/config/collections.yml");
    let projects = two.root.path().join(".hive/config/projects.yml");
    let (old_id, own_id) = (
        old.source_project_id.unwrap(),
        own.source_project_id.unwrap(),
    );
    for file in [registry, projects] {
        let text = fs::read_to_string(&file).unwrap();
        let text = text
            .replace(&old.collection_id, &own.collection_id)
            .replace(&old_id, &own_id);
        fs::write(&file, text).unwrap();
    }
    RagStore::open(two.root.path()).unwrap().rebuild().unwrap();
    two.note(&there, "test.tool", "The tests use armadillo");
    exchange(&mut one, &mut two);
    assert_eq!(two.id_of(&there), own.collection_id);
    assert!(!two.finds(&there, "zebrafish"));
    assert!(!one.finds(&here, "armadillo"));

    two.answer(false);
    exchange(&mut one, &mut two);
    assert_ne!(two.id_of(&there), own.collection_id);
    assert!(two.finds(&there, "armadillo") && !two.finds(&there, "zebrafish"));
    assert!(one.finds(&here, "zebrafish") && !one.finds(&here, "armadillo"));
    assert!(!one.questions() && !two.questions());
}

/// Mapping by hand gave reading only, and the next setup undid it. That answer now counts.
#[test]
fn a_project_mapped_by_hand_is_connected_for_good() {
    let (mut one, mut two) = pair();
    let (notes, there) = (one.place("a/one"), two.place("b/two"));
    one.set_up(&notes);
    one.note(&notes, "note.tool", "The notes mention zebrafish");
    one.settle_down();
    two.set_up(&there);
    two.settle_down();
    let store = RagStore::open(two.root.path()).unwrap();
    for (collection, folder) in [
        (two.id_of(&there), None),
        (one.id_of(&notes), Some(there.as_path())),
    ] {
        let (_, digest) = store.load_registry_snapshot().unwrap();
        store
            .set_collection_attachment(&collection, folder, &digest)
            .unwrap();
    }
    two.settle_down();
    two.set_up(&there);
    assert_eq!(two.id_of(&there), one.id_of(&notes));
    two.note(&there, "test.tool", "The tests use armadillo");
    exchange(&mut one, &mut two);
    assert!(one.finds(&notes, "armadillo") && two.finds(&there, "zebrafish"));
}

/// The first folder is gone, and only a clone of it is left on this computer.
#[test]
fn a_missing_folder_does_not_stop_the_sync_of_its_clone() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", None);
    let clone = one.place("b").join("app");
    copy(&here, &clone, Some(APP));
    let clone = hive_wiki::shared::canonical_root(&clone).unwrap();
    one.set_up(&here);
    one.note(&here, "first.tool", "The first uses zebrafish");
    one.settle_down();
    // The address came after the first sync.
    git(&here, &["remote", "add", "origin", APP]);
    one.settle_down();
    one.set_up(&clone);
    fs::rename(&here, here.with_file_name("gone")).unwrap();
    exchange(&mut one, &mut two);
    assert!(!one.finds(&clone, "zebrafish"));
    let there = two.place("c").join("app");
    copy(&clone, &there, Some(APP));
    let there = hive_wiki::shared::canonical_root(&there).unwrap();
    two.set_up(&there);
    exchange(&mut one, &mut two);
    assert!(two.finds(&there, "zebrafish"));
}

/// Without `.hive/` the first commit is the ID, which a copy of a template shares.
#[test]
fn copies_of_a_template_without_a_hive_folder_stay_apart_until_the_answer() {
    let (mut one, mut two) = pair();
    let here = one.place("a/shop");
    repository(&here, "template", Some("https://github.com/me/shop"));
    let register = |computer: &Computer, folder: &Path| {
        let result = crate::project_catalog::register_for_test(computer.root.path(), folder, &[]);
        assert_eq!(result["status"], "success", "{result}");
    };
    register(&one, &here);
    one.settle_down();
    two.settle_down();
    let other = two.place("b").join("blog");
    copy(&here, &other, Some("https://github.com/me/blog"));
    let other = hive_wiki::shared::canonical_root(&other).unwrap();
    register(&two, &other);
    assert_ne!(two.id_of(&other), one.id_of(&here));
    exchange(&mut one, &mut two);
    two.answer(false);
    exchange(&mut one, &mut two);
    assert_ne!(two.id_of(&other), one.id_of(&here));
    assert!(!one.questions() && !two.questions());

    let clone = two.place("c").join("shop-clone");
    copy(&here, &clone, Some("git@github.com:me/shop.git"));
    let clone = hive_wiki::shared::canonical_root(&clone).unwrap();
    register(&two, &clone);
    exchange(&mut one, &mut two);
    assert_eq!(two.id_of(&clone), one.id_of(&here));
}

#[path = "same_project_change_tests.rs"]
mod change;
#[path = "same_project_origin_tests.rs"]
mod origin;
#[path = "same_project_random_tests.rs"]
mod random;
