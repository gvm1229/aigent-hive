//! OV170-428: what can change after two computers met the same project, and what must not mix.

use super::super::{choices, Computer};
use super::{copy, exchange, git, pair, repository, APP};
use crate::knowledge::cloud::cost::CloudProvider;
use hive_wiki::bundle_io::BundlePublishMode;
use hive_wiki::bundle_store::{export_bundle, import_bundle, BundleImportMode};
use hive_wiki::cloud_sync::CloudItem;
use hive_wiki::collection::{CollectionRecord, CollectionRegistry};
use hive_wiki::portable::{BundleLimits, BundleScope};
use hive_wiki::shared::{canonical_root, ProjectRegistry};
use hive_wiki::store::RagStore;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const STARTER: &str = "https://github.com/org/starter.git";
pub(super) const BLOG: &str = "https://github.com/me/blog.git";

pub(super) fn address(folder: &Path, remote: &str) {
    git(folder, &["remote", "set-url", "origin", remote]);
}

/// The project of `from` in another folder of `computer`.
pub(super) fn clone(
    computer: &Computer,
    from: &Path,
    place: &str,
    remote: Option<&str>,
) -> PathBuf {
    let folder = computer.place("clones").join(place);
    copy(from, &folder, remote);
    canonical_root(&folder).unwrap()
}

/// One repository in two folders that share their knowledge.
pub(super) fn joined() -> (Computer, PathBuf, Computer, PathBuf) {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();
    let there = clone(&two, &here, "app", Some(APP));
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    exchange(&mut one, &mut two);
    assert_eq!(one.id_of(&here), two.id_of(&there));
    assert_eq!(one.facts(&here), two.facts(&there));
    (one, here, two, there)
}

/// Give the project in `folder` the identifier another project has, as one path on two
/// computers does.
pub(super) fn same_path(computer: &Computer, folder: &Path, new: &CollectionRecord) {
    let old = computer.collection(folder).unwrap();
    // The name follows from the path, so registering the folder again has to find it as well.
    let mut place = folder.to_str().unwrap().to_owned();
    if cfg!(windows) {
        place = place.to_lowercase();
    }
    let mark = hive_core::sha256_digest(format!("hive-project-folder\0{place}").as_bytes());
    let mark = format!("zz-hive-folder-{}", &mark["sha256:".len()..]);
    for name in ["collections.yml", "projects.yml"] {
        let file = computer.root.path().join(".hive/config").join(name);
        let text = fs::read_to_string(&file).unwrap();
        let text = text
            .replace(&old.collection_id, &new.collection_id)
            .replace(
                old.source_project_id.as_ref().unwrap(),
                new.source_project_id.as_ref().unwrap(),
            );
        // Both lists are sorted by identifier.
        let text = if name == "collections.yml" {
            let mut registry: CollectionRegistry = serde_yaml::from_str(&text).unwrap();
            let mut records = registry.collections.iter_mut();
            let record = records.find(|record| record.collection_id == new.collection_id);
            record.unwrap().aliases.push(mark.clone());
            serde_yaml::to_string(&registry.canonicalized().unwrap())
        } else {
            let mut projects: ProjectRegistry = serde_yaml::from_str(&text).unwrap();
            projects
                .projects
                .sort_by(|left, right| left.id.cmp(&right.id));
            serde_yaml::to_string(&projects)
        };
        fs::write(&file, text.unwrap()).unwrap();
    }
    RagStore::open(computer.root.path())
        .unwrap()
        .rebuild()
        .unwrap();
}

/// Finding 1: the address of a template stays only as long as the folder has it.
#[test]
fn an_address_the_folder_no_longer_has_joins_nothing() {
    let (mut one, mut two) = pair();
    let blog = one.place("a/blog");
    repository(&blog, "starter", Some(STARTER));
    one.set_up(&blog);
    one.note(&blog, "blog.tool", "The blog uses zebrafish");
    one.settle_down();
    address(&blog, BLOG);
    one.settle_down();
    let shop = clone(&two, &blog, "shop", Some(STARTER));
    two.set_up(&shop);
    two.note(&shop, "shop.tool", "The shop uses armadillo");
    exchange(&mut one, &mut two);
    assert!(!two.finds(&shop, "zebrafish") && !one.finds(&blog, "armadillo"));
    two.answer(false);
    exchange(&mut one, &mut two);
    assert!(!two.finds(&shop, "zebrafish") && !one.finds(&blog, "armadillo"));
    // The new address proves the project.
    let clone = clone(&two, &blog, "blog", Some(BLOG));
    two.set_up(&clone);
    exchange(&mut one, &mut two);
    assert!(two.finds(&clone, "zebrafish") && !two.finds(&shop, "zebrafish"));
    assert!(!one.questions() && !two.questions());
}

#[test]
fn a_changed_address_stops_the_sharing_until_the_answer() {
    for same in [true, false] {
        let (mut one, here, mut two, there) = joined();
        address(&there, BLOG);
        two.note(&there, "new.tool", "The new part uses walrus");
        one.note(&here, "old.tool", "The old part uses pelican");
        exchange(&mut one, &mut two);
        assert!(!one.finds(&here, "walrus") && !two.finds(&there, "pelican"));
        two.answer(same);
        exchange(&mut one, &mut two);
        assert_eq!(one.finds(&here, "walrus"), same);
        assert_eq!(two.finds(&there, "pelican"), same);
        assert!(two.finds(&there, "armadillo") && two.finds(&there, "walrus"));
        assert!(one.finds(&here, "zebrafish") && one.finds(&here, "pelican"));
        assert_eq!(one.finds(&here, "armadillo"), same);
        assert_eq!(two.finds(&there, "zebrafish"), same);
        assert!(!one.questions() && !two.questions());
    }
}

/// Finding 2: what one cloud confirmed says nothing about another one.
#[test]
fn the_same_path_in_another_cloud_is_asked_again() {
    let mut one = Computer::new();
    one.connect("neon");
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();

    let mut two = Computer::new();
    two.connect("neon");
    let there = two.place("b/app");
    repository(&there, "blog", Some(BLOG));
    two.set_up(&there);
    same_path(&two, &there, &one.collection(&here).unwrap());
    two.note(&there, "test.tool", "The tests use armadillo");
    two.settle_down();
    two.settle_down();
    assert_eq!(two.run("disconnect").code, "hive.cloud-disconnected");
    let mut two = two.sign_in_like(&one);
    let mut screen = two.join("neon");
    while two.records().connection().is_none() {
        screen = two.choose(&screen, 0);
    }
    let sent = two.run("sync --local-only upload");
    assert_eq!(
        sent.code, "hive.cloud-synced",
        "{} {}",
        screen.message, sent.message
    );
    exchange(&mut one, &mut two);
    assert!(!two.finds(&there, "zebrafish") && !one.finds(&here, "armadillo"));
    two.answer(false);
    exchange(&mut one, &mut two);
    assert!(!two.finds(&there, "zebrafish") && !one.finds(&here, "armadillo"));
    assert!(two.finds(&there, "armadillo") && one.finds(&here, "zebrafish"));
}

/// Finding 3: a lost project list does not undo the connection.
#[test]
fn registering_again_keeps_the_shared_project() {
    for listed in [false, true] {
        let (mut one, here, mut two, there) = joined();
        let list = two.root.path().join(".hive/config/projects.yml");
        fs::remove_file(&list).unwrap();
        if listed {
            // Something looked at the projects in between, so no folder is attached any more.
            hive_wiki::shared::ensure_project_registry(two.root.path()).unwrap();
            let store = RagStore::open(two.root.path()).unwrap();
            hive_wiki::shared::sync_current_project_registry(two.root.path(), &store).unwrap();
        }
        two.set_up(&there);
        assert_eq!(two.id_of(&there), one.id_of(&here));
        assert!(two.finds(&there, "zebrafish"));
        two.note(&there, "new.tool", "The new part uses walrus");
        exchange(&mut one, &mut two);
        assert!(one.finds(&here, "walrus"));
    }
}

/// Finding 3: knowledge without a record of its project waits, and everything else goes on.
#[test]
fn knowledge_of_an_unknown_project_stops_nobody() {
    let (mut one, here, mut two, there) = joined();
    let lonely = one.place("c/lonely");
    one.set_up(&lonely);
    one.note(&lonely, "lonely.tool", "The lonely one uses walrus");
    let id = one.id_of(&lonely);
    one.settle_down();
    let database = one.world.database(CloudProvider::Neon);
    let path = format!(".hive/portable/collections/{id}/collection.json");
    let record: CloudItem = database.borrow_mut().items.remove(&path).unwrap();
    one.note(&here, "more.tool", "One more uses pelican");
    one.settle_down();
    two.settle_down();
    assert!(two.finds(&there, "pelican"));
    // The record comes later.
    {
        let mut database = database.borrow_mut();
        database.version += 1;
        let version = database.version;
        database.items.insert(path, CloudItem { version, ..record });
    }
    two.settle_down();
    let store = RagStore::open(two.root.path()).unwrap();
    assert_eq!(store.load_collection_claims(&id).unwrap().len(), 1);
}

/// A computer with a cloud of its own, which is another project of the service.
fn another_cloud() -> Computer {
    let mut computer = Computer::new();
    computer.world.renewed = Some("project-2");
    computer.connect("neon");
    computer
}

/// Go on with the cloud of `other`.
fn go_to(computer: &mut Computer, other: &Computer) {
    assert_eq!(computer.run("disconnect").code, "hive.cloud-disconnected");
    computer.use_account_of(other);
    let mut screen = computer.join("neon");
    while computer.records().connection().is_none() {
        screen = computer.choose(&screen, 0);
    }
    let sent = computer.run("sync --local-only upload");
    assert_eq!(sent.code, "hive.cloud-synced", "{}", sent.message);
}

/// Found by random orders (seed 1077): one computer leaves the address and says so, and the other
/// one, which did not hear it, goes on with another cloud. What was said in the first cloud does
/// not come along, so nothing connects the two there until both said where they are.
#[test]
fn an_address_told_to_an_earlier_cloud_proves_nothing_in_another_one() {
    for changed in [true, false] {
        let (mut one, mut two) = pair();
        let here = one.place("a/blog");
        repository(&here, "starter", Some(STARTER));
        one.set_up(&here);
        one.note(&here, "blog.tool", "The blog uses zebrafish");
        one.settle_down();
        two.settle_down();
        let there = clone(&two, &here, "shop", Some(STARTER));
        two.set_up(&there);
        two.note(&there, "shop.tool", "The shop uses armadillo");
        if changed {
            address(&here, BLOG);
            one.settle_down();
        }
        let other = another_cloud();
        go_to(&mut two, &other);
        two.settle_down();
        assert!(!two.finds(&there, "zebrafish") && !two.questions());
        // The copy that came first says nothing about its owner, so the owner is asked.
        go_to(&mut one, &other);
        assert!(!one.finds(&here, "armadillo"));
        one.answer(true);
        exchange(&mut one, &mut two);
        if changed {
            assert!(!two.finds(&there, "zebrafish") && !one.finds(&here, "armadillo"));
            two.answer(false);
            exchange(&mut one, &mut two);
        }
        // The same address, said by both in this cloud, is proof as ever.
        assert_eq!(two.finds(&there, "zebrafish"), !changed);
        assert_eq!(one.finds(&here, "armadillo"), !changed);
        assert!(!one.questions() && !two.questions());
    }
}

/// A folder whose project is in doubt, or whose address changed since the last sync, does not
/// share anything just because the next cloud does not know the project yet.
#[test]
fn a_changed_address_is_asked_in_another_cloud_as_well() {
    for (known_before, same) in [(true, false), (false, true)] {
        let (mut one, here, mut two, there) = joined();
        address(&there, BLOG);
        if known_before {
            two.settle_down();
        }
        two.note(&there, "new.tool", "The new part uses walrus");
        one.note(&here, "old.tool", "The old part uses pelican");
        let other = another_cloud();
        go_to(&mut two, &other);
        go_to(&mut one, &other);
        exchange(&mut one, &mut two);
        assert!(!one.finds(&here, "walrus") && !two.finds(&there, "pelican"));
        one.answer(same);
        exchange(&mut one, &mut two);
        assert_eq!(one.finds(&here, "walrus"), same);
        assert_eq!(two.finds(&there, "pelican"), same);
        assert!(two.finds(&there, "armadillo") && two.finds(&there, "walrus"));
        assert!(one.finds(&here, "zebrafish") && one.finds(&here, "pelican"));
        assert!(!one.questions() && !two.questions());
    }
}

/// An answer that was not sent yet waits for the return to its cloud.
#[test]
fn an_answer_counts_only_in_its_cloud_and_waits_there() {
    let (mut one, here, mut two, there) = joined();
    let line = format!("separate --target {} --confirm yes", there.display());
    assert_eq!(two.run(&line).code, "hive.cloud-separated");
    let first = Computer::empty().sign_in_like(&two);
    go_to(&mut two, &another_cloud());
    go_to(&mut two, &first);
    one.note(&here, "late.one", "Late one uses pelican");
    exchange(&mut one, &mut two);
    assert!(!two.finds(&there, "pelican") && !two.finds(&there, "zebrafish"));
    assert!(one.finds(&here, "zebrafish") && two.finds(&there, "armadillo"));
    assert!(!one.questions() && !two.questions());
}

/// Found by random orders (seed 4090): a copy without a folder is only as good as the cloud that
/// filled it. Back in the first cloud, its name means the project there.
#[test]
fn a_copy_another_cloud_filled_does_not_reach_the_first_one() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();
    two.settle_down();
    let mut three = another_cloud();
    let recipes = three.place("c/recipes");
    three.set_up(&recipes);
    same_path(&three, &recipes, &one.collection(&here).unwrap());
    three.note(&recipes, "cook.tool", "The recipes use walrus");
    three.settle_down();
    go_to(&mut two, &three);
    two.settle_down();
    go_to(&mut two, &one);
    exchange(&mut one, &mut two);
    three.settle_down();
    assert!(one.finds(&here, "zebrafish") && !one.finds(&here, "walrus"));
    assert!(three.finds(&recipes, "walrus") && !three.finds(&recipes, "zebrafish"));
}

/// Two connected computers that both go on with another cloud are not asked again.
#[test]
fn a_connection_goes_along_to_another_cloud() {
    let (mut one, here, mut two, there) = joined();
    let other = another_cloud();
    go_to(&mut two, &other);
    assert!(two.finds(&there, "zebrafish"));
    go_to(&mut one, &other);
    two.note(&there, "new.tool", "The new part uses walrus");
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "walrus"));
    assert_eq!(one.facts(&here), two.facts(&there));
    assert!(!one.questions() && !two.questions());
}

/// The user separated two folders with the same address. That decision holds in another cloud as
/// well: Hive asks, and until the answer nothing is shown or sent.
#[test]
fn a_separation_is_not_undone_by_another_cloud() {
    for (leaves_first, same) in [(true, false), (false, true)] {
        let (mut one, here, mut two, there) = joined();
        let line = format!("separate --target {} --confirm yes", there.display());
        assert_eq!(two.run(&line).code, "hive.cloud-separated");
        exchange(&mut one, &mut two);
        assert!(!one.questions() && !two.questions());
        one.note(&here, "late.one", "Late one uses pelican");
        two.note(&there, "late.two", "Late two uses walrus");
        let other = another_cloud();
        let order = if leaves_first {
            [&mut two, &mut one]
        } else {
            [&mut one, &mut two]
        };
        for computer in order {
            go_to(computer, &other);
        }
        // The first one brought a copy of the other project, whose owner says that it is its own.
        // That is no word about the project it was separated from.
        let owner = if leaves_first { &mut one } else { &mut two };
        owner.answer(true);
        exchange(&mut one, &mut two);
        let (mine, theirs) = (one.id_of(&here), two.id_of(&there));
        assert_ne!(mine, theirs);
        assert!(!one.finds(&here, "walrus") && !two.finds(&there, "pelican"));
        {
            let database = other.world.database(CloudProvider::Neon);
            let database = database.borrow();
            for item in database.items.values() {
                // Neither project got a fact of the other one, and nobody heard of the decision.
                let strange = if item.collection_id == mine {
                    "walrus"
                } else {
                    "pelican"
                };
                assert!(
                    !item.content.contains(strange)
                        || item.collection_id != theirs && item.collection_id != mine
                );
                assert!(!item.content.contains("careful"));
            }
        }
        let screen = two.run("conflicts");
        assert!(
            screen
                .message
                .contains("you once called this folder another project"),
            "{}",
            screen.message
        );
        two.answer(same);
        exchange(&mut one, &mut two);
        assert_eq!(one.finds(&here, "walrus"), same);
        assert_eq!(two.finds(&there, "pelican"), same);
        assert!(!one.questions() && !two.questions());
        let careful = two
            .registry()
            .iter()
            .any(|record| hive_wiki::project_link::ProjectLinks::of(record).careful);
        // "The same" connects this one project and takes nothing back.
        assert!(careful);
    }
}

/// "The same" about one project says nothing about the one the folder was kept apart from.
#[test]
fn an_answer_about_one_project_lets_no_other_one_in() {
    let (mut one, here, mut two, there) = joined();
    let line = format!("separate --target {} --confirm yes", there.display());
    assert_eq!(two.run(&line).code, "hive.cloud-separated");
    exchange(&mut one, &mut two);
    let mut three = another_cloud();
    let third = clone(&three, &here, "third", Some(APP));
    three.set_up(&third);
    three.note(&third, "third.tool", "The third one uses gazelle");
    three.settle_down();
    go_to(&mut two, &three);
    two.answer(true);
    exchange(&mut two, &mut three);
    assert!(two.finds(&there, "gazelle") && three.finds(&third, "armadillo"));
    assert!(!two.questions() && !three.questions());

    // The first project shows up, with the same address as both.
    one.note(&here, "late.one", "Late one uses pelican");
    go_to(&mut one, &three);
    // Its old copy of the facts that moved on with the other two goes away.
    let mut screen = one.run("conflicts");
    while screen.message.contains("was deleted on another computer") {
        let delete = choices(&screen).iter().position(|choice| {
            let command = choice.as_deref();
            command.is_some_and(|command| command.contains("--answer cloud"))
        });
        one.choose(&screen, delete.unwrap());
        screen = one.run("conflicts");
    }
    // The copy of its own project that came before.
    one.answer(true);
    for _ in 0..2 {
        exchange(&mut one, &mut two);
        three.settle_down();
    }
    assert!(!one.finds(&here, "gazelle") && !one.finds(&here, "armadillo"));
    assert!(!two.finds(&there, "pelican") && !three.finds(&third, "pelican"));
    assert!(one.questions() && two.questions());
    assert!(two.finds(&there, "gazelle"));
    // A no keeps the two connected ones together.
    two.answer(false);
    for _ in 0..2 {
        exchange(&mut one, &mut two);
        three.settle_down();
    }
    assert!(!one.finds(&here, "gazelle") && !two.finds(&there, "pelican"));
    assert!(two.finds(&there, "gazelle") && three.finds(&third, "armadillo"));
    assert!(!one.questions() && !two.questions() && !three.questions());
}

/// "Another project" as the answer to a question counts in the same way.
#[test]
fn a_no_is_not_undone_by_another_cloud() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();
    let there = clone(&two, &here, "app", Some(BLOG));
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    exchange(&mut one, &mut two);
    two.answer(false);
    exchange(&mut one, &mut two);
    // Now even the address is the same.
    address(&there, APP);
    let other = another_cloud();
    go_to(&mut one, &other);
    go_to(&mut two, &other);
    // The first one brought a copy of this very project.
    two.answer(true);
    exchange(&mut one, &mut two);
    assert!(!two.finds(&there, "zebrafish") && !one.finds(&here, "armadillo"));
    assert!(two.questions());
}

/// "The same project" was said about names that come from folder paths. In another cloud the name
/// the project had before can belong to a project of somebody else.
#[test]
fn a_connection_does_not_reach_the_old_name_in_another_cloud() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    let there = clone(&two, &here, "app", Some(APP));
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    let before = [&(&one, &here), &(&two, &there)].map(|(at, folder)| at.collection(folder));
    exchange(&mut one, &mut two);
    let shared = one.id_of(&here);
    assert_eq!(two.id_of(&there), shared);
    let [first, second] = before.map(Option::unwrap);
    let (mut moved, folder, old) = if first.collection_id == shared {
        (two, there, second)
    } else {
        (one, here, first)
    };
    assert_ne!(old.collection_id, shared);

    let mut three = another_cloud();
    let recipes = three.place("c/recipes");
    repository(&recipes, "recipes", Some(BLOG));
    three.set_up(&recipes);
    same_path(&three, &recipes, &old);
    three.note(&recipes, "cook.tool", "The recipes use walrus");
    three.settle_down();
    go_to(&mut moved, &three);
    exchange(&mut moved, &mut three);
    assert_eq!(three.id_of(&recipes), old.collection_id);
    assert!(!three.finds(&recipes, "zebrafish") && !three.finds(&recipes, "armadillo"));
    assert!(!moved.finds(&folder, "walrus"));
    assert!(!moved.questions() && !three.questions());
    assert_ne!(moved.id_of(&folder), old.collection_id);
}

fn export(computer: &Computer, name: &str) -> PathBuf {
    let file = computer.root.path().join(name);
    export_bundle(
        computer.root.path(),
        BundleScope::AllPortable,
        &file,
        &BundlePublishMode::CreateOnly,
        BundleLimits::default(),
    )
    .unwrap();
    file
}

/// Findings 4 and 5: bundles know nothing about the connection.
#[test]
fn export_and_import_work_before_and_after_the_connection() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    repository(&here, "app", Some(APP));
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    let early = export(&one, "early.hivekb");
    one.settle_down();
    let there = clone(&two, &here, "app", Some(APP));
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    let theirs = export(&two, "theirs.hivekb");
    exchange(&mut one, &mut two);

    let import = |computer: &Computer, file: &Path| {
        let mode = BundleImportMode::Apply;
        import_bundle(computer.root.path(), file, mode, BundleLimits::default()).unwrap();
    };
    for (computer, folder) in [(&one, &here), (&two, &there)] {
        let late = export(computer, "late.hivekb");
        let facts = computer.facts(folder);
        import(computer, &early);
        import(computer, &theirs);
        import(computer, &late);
        assert_eq!(computer.facts(folder), facts);
        let bytes = fs::read(&late).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("zz-hive-"));
    }
    exchange(&mut one, &mut two);
    assert_eq!(one.facts(&here).len(), 2);
    assert_eq!(one.facts(&here), two.facts(&there));
    assert!(!one.questions() && !two.questions());
}

/// Finding 6: a connection that was wrong ends on every computer and stays ended.
#[test]
fn separated_projects_stay_apart_and_keep_their_own_facts() {
    for leaving in [true, false] {
        let (mut one, here, mut two, there) = joined();
        one.note(&here, "late.one", "Late one uses pelican");
        two.note(&there, "late.two", "Late two uses walrus");
        exchange(&mut one, &mut two);
        let folder = if leaving { &there } else { &here };
        let computer = if leaving { &mut two } else { &mut one };
        let line = format!("separate --target {}", folder.display());
        let screen = computer.run(&line);
        assert_eq!(
            screen.code, "hive.cloud-separate-question",
            "{}",
            screen.message
        );
        assert!(screen.message.contains("2 facts"), "{}", screen.message);
        // The folder of a test has no blank, so the quotes can go.
        let command = choices(&screen)[1].clone().unwrap().replace('"', "");
        let done = computer.run(command.strip_prefix("hive knowledge cloud ").unwrap());
        assert_eq!(done.code, "hive.cloud-separated", "{}", done.message);
        exchange(&mut one, &mut two);
        for _ in 0..2 {
            assert!(one.finds(&here, "zebrafish") && one.finds(&here, "pelican"));
            assert!(two.finds(&there, "armadillo") && two.finds(&there, "walrus"));
            assert!(!one.finds(&here, "armadillo") && !one.finds(&here, "walrus"));
            assert!(!two.finds(&there, "zebrafish") && !two.finds(&there, "pelican"));
            assert!(!one.questions() && !two.questions());
            one.set_up(&here);
            two.set_up(&there);
            exchange(&mut one, &mut two);
        }
    }
}

/// Finding 7: an older Hive reads this file strictly.
#[test]
fn an_older_hive_can_read_the_saved_state() {
    let (one, _, two, _) = joined();
    for computer in [&one, &two] {
        let file = computer.root.path().join(".hive/runtime/cloud/state.json");
        let state: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        let known = [
            "base",
            "collections",
            "conflicts",
            "deferred",
            "divergent",
            "held",
            "last_version",
            "schema_version",
        ];
        for name in state["state"].as_object().unwrap().keys() {
            assert!(known.contains(&name.as_str()), "{name}");
        }
    }
}

/// Found by random orders: two clones on one computer cannot share one collection, so a third
/// computer that moves from one to the other must leave the facts of the first one there.
#[test]
fn a_project_that_moves_on_leaves_the_facts_of_the_others() {
    let (mut one, mut two) = pair();
    let mut clones = Vec::<PathBuf>::new();
    for place in ["a", "b"] {
        let folder = one.place(place).join("app");
        match clones.first() {
            None => repository(&folder, "app", Some(APP)),
            Some(first) => copy(first, &folder, Some(BLOG)),
        }
        let folder = canonical_root(&folder).unwrap();
        one.set_up(&folder);
        clones.push(folder);
    }
    one.note(&clones[0], "first.tool", "The first uses zebrafish");
    one.note(&clones[1], "second.tool", "The second uses walrus");
    one.settle_down();
    let there = clone(&two, &clones[0], "app", Some(APP));
    two.set_up(&there);
    two.note(&there, "test.tool", "The tests use armadillo");
    exchange(&mut one, &mut two);
    assert!(two.finds(&there, "zebrafish"));
    // The address changes, and the user connects the folder with the other clone as well.
    address(&there, BLOG);
    two.settle_down();
    two.answer(true);
    exchange(&mut one, &mut two);
    for _ in 0..3 {
        if two.questions() {
            two.answer(true);
        }
        if one.questions() {
            one.answer(true);
        }
        exchange(&mut one, &mut two);
    }
    assert!(one.finds(&clones[0], "zebrafish") && one.finds(&clones[1], "walrus"));
    assert!(two.finds(&there, "armadillo"));
}

/// Found by random orders: a folder that vanished while its project was in doubt.
#[test]
fn a_folder_that_vanishes_in_doubt_takes_nothing_from_the_others() {
    let (mut one, here, mut two, there) = joined();
    address(&there, BLOG);
    two.settle_down();
    two.note(&there, "new.tool", "The new part uses walrus");
    fs::rename(&there, there.with_file_name("gone")).unwrap();
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "zebrafish") && one.finds(&here, "armadillo"));
    assert!(!one.finds(&here, "walrus"));
    // The fact nobody else has is still on this computer.
    let store = RagStore::open(two.root.path()).unwrap();
    let kept = two.registry().iter().any(|record| {
        let claims = store.load_collection_claims(&record.collection_id).unwrap();
        claims
            .iter()
            .any(|claim| claim.normalized_fact.contains("walrus"))
    });
    assert!(kept);
}

/// Found by random orders: one computer says no while another one, not knowing it, says yes.
#[test]
fn an_answer_another_computer_overtook_is_asked_again() {
    let (mut one, mut two) = pair();
    let (here, there) = (one.place("a/notes"), two.place("b/notes"));
    one.set_up(&here);
    one.note(&here, "one.tool", "The first notes mention zebrafish");
    two.set_up(&there);
    two.note(&there, "two.tool", "The second notes mention armadillo");
    exchange(&mut one, &mut two);
    // The one that does not move hears of the other answer only after the connection.
    let one_moves = two.id_of(&there) < one.id_of(&here);
    let (stays, moves) = if one_moves {
        (&mut two, &mut one)
    } else {
        (&mut one, &mut two)
    };
    stays.answer(false);
    moves.answer(true);
    moves.settle_down();
    exchange(&mut one, &mut two);
    assert!(!one.finds(&here, "armadillo") || !two.finds(&there, "zebrafish"));
    let asked = if one_moves { &mut two } else { &mut one };
    asked.answer(false);
    exchange(&mut one, &mut two);
    two.note(&there, "new.tool", "The new notes mention walrus");
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "zebrafish") && two.finds(&there, "armadillo"));
    assert!(!one.finds(&here, "walrus"));
    assert!(!one.questions() && !two.questions());
}
