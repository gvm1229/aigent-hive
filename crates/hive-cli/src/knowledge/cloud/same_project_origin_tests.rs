//! OV170-428: which computer recorded a fact, and what happens when a sync ends in the middle.
//! Without proof of its origin a fact stays in both projects, and nobody loses one.

use super::super::{Computer, BEFORE_PUSH, END};
use super::change::{address, clone, joined, same_path, BLOG};
use super::{age, age_cloud, exchange, pair, repository, APP};
use crate::knowledge::cloud::cost::CloudProvider;
use hive_wiki::cloud_sync::CloudItem;
use hive_wiki::store::RagStore;
use std::fs;
use std::path::Path;

fn separate(computer: &mut Computer, folder: &Path) {
    let line = format!("separate --target {} --confirm yes", folder.display());
    let done = computer.run(&line);
    assert_eq!(done.code, "hive.cloud-separated", "{}", done.message);
}

/// The first sync after the update meets facts that nobody can place any more.
#[test]
fn after_an_update_a_different_project_takes_nothing_from_the_other_one() {
    let (mut one, here, mut two, there) = joined();
    age(&one);
    age(&two);
    age_cloud(&one);
    address(&there, BLOG);
    one.settle_down();
    two.settle_down();
    let screen = two.run("conflicts");
    // The question names the other computer, and calls no fact its own without proof.
    assert!(
        screen.message.contains("computer 1") && screen.message.contains("2 of unknown origin"),
        "{}",
        screen.message
    );
    two.answer(false);
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "zebrafish") && two.finds(&there, "armadillo"));
    // New facts are known to be from here, and they stay apart.
    two.note(&there, "new.tool", "The new part uses walrus");
    exchange(&mut one, &mut two);
    assert!(!one.finds(&here, "walrus"));
}

#[test]
fn after_an_update_a_separation_keeps_unknown_facts_on_both_sides() {
    let (mut one, here, mut two, there) = joined();
    age(&one);
    age(&two);
    age_cloud(&one);
    exchange(&mut one, &mut two);
    let screen = two.run(&format!("separate --target {}", there.display()));
    assert!(
        screen.message.contains("0 facts recorded in this folder")
            && screen.message.contains("2 facts whose origin is not known"),
        "{}",
        screen.message
    );
    separate(&mut two, &there);
    exchange(&mut one, &mut two);
    for (computer, folder) in [(&one, &here), (&two, &there)] {
        assert!(computer.finds(folder, "zebrafish") && computer.finds(folder, "armadillo"));
    }
}

/// Found by random orders (seed 1021): facts from before the update in a folder that only has the
/// same path. No cloud had them, so nobody loses them, and a copy would bring them to strangers.
#[test]
fn unknown_facts_that_no_cloud_had_go_only_with_their_folder() {
    let (mut one, mut two) = pair();
    let here = one.place("a/app");
    one.set_up(&here);
    one.note(&here, "build.tool", "The build uses zebrafish");
    one.settle_down();
    let there = two.place("b/recipes");
    two.set_up(&there);
    same_path(&two, &there, &one.collection(&here).unwrap());
    two.note(&there, "cook.tool", "The recipes use armadillo");
    fs::remove_file(two.root.path().join(".hive/runtime/cloud/recorded-here")).unwrap();
    exchange(&mut one, &mut two);
    two.answer(false);
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "zebrafish") && !one.finds(&here, "armadillo"));
    assert!(two.finds(&there, "armadillo") && !two.finds(&there, "zebrafish"));
}

/// An older Hive synced once in the same user folder, or Hive ended right after it wrote the
/// files.
#[test]
fn a_fact_that_came_without_a_note_is_not_taken_from_its_computer() {
    let (mut one, here, mut two, there) = joined();
    let notes = two.root.path().join(".hive/runtime/cloud/projects.json");
    let before = fs::read(&notes).unwrap();
    one.note(&here, "late.one", "Late one uses pelican");
    one.settle_down();
    two.settle_down();
    fs::write(&notes, before).unwrap();
    two.settle_down();
    separate(&mut two, &there);
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "pelican") && one.finds(&here, "zebrafish"));
}

/// The project of a computer with an older Hive stays complete when an updated one moves on.
#[test]
fn an_older_computer_keeps_its_facts_when_another_one_moves_on() {
    let (one, here, mut two, _) = joined();
    age(&one);
    age(&two);
    age_cloud(&one);
    let shared = one.id_of(&here);
    let mut three = Computer::empty().sign_in_like(&one);
    three.join("neon");
    let mut number = 0;
    loop {
        let place = clone(&three, &here, &format!("n{number}"), Some(APP));
        three.set_up(&place);
        if three.id_of(&place) < shared {
            break;
        }
        // Its name sorts behind, so the others would not move there.
        fs::rename(&place, place.with_file_name(format!("gone{number}"))).unwrap();
        number += 1;
        assert!(number < 60);
    }
    for _ in 0..2 {
        three.settle_down();
        two.settle_down();
    }
    let database = one.world.database(CloudProvider::Neon);
    let database = database.borrow();
    let kept = database.items.values().any(|item| {
        item.collection_id == shared && !item.deleted && item.content.contains("zebrafish")
    });
    assert!(kept);
}

/// The internet ends at every call that sends, during a connection and during a separation.
#[test]
fn a_sync_that_ends_in_the_middle_loses_and_mixes_nothing() {
    for (at, arrives) in [(0, false), (0, true), (1, false), (1, true), (2, true)] {
        let (mut one, mut two) = pair();
        let here = one.place("a/app");
        repository(&here, "app", Some(APP));
        one.set_up(&here);
        one.note(&here, "build.tool", "The build uses zebrafish");
        one.settle_down();
        let there = clone(&two, &here, "app", Some(APP));
        two.set_up(&there);
        two.note(&there, "test.tool", "The tests use armadillo");
        let interrupted = |one: &mut Computer, two: &mut Computer| {
            END.set(Some((at, arrives)));
            two.run("sync");
            one.run("sync");
            END.set(None);
            exchange(one, two);
        };
        interrupted(&mut one, &mut two);
        assert_eq!(one.facts(&here), two.facts(&there), "{at} {arrives}");
        assert_eq!(one.facts(&here).len(), 2, "{at} {arrives}");
        separate(&mut two, &there);
        interrupted(&mut one, &mut two);
        assert!(one.finds(&here, "zebrafish"), "{at} {arrives}");
        assert!(two.finds(&there, "armadillo"), "{at} {arrives}");
        assert!(!one.questions() && !two.questions());
    }
}

/// Another computer writes between receiving and sending of a separation.
#[test]
fn a_fact_that_comes_during_a_separation_stays_with_its_computer() {
    let (one, here, mut two, there) = joined();
    separate(&mut two, &there);
    let one = std::rc::Rc::new(std::cell::RefCell::new(one));
    let (other, place) = (std::rc::Rc::clone(&one), here.clone());
    BEFORE_PUSH.with(|before| {
        *before.borrow_mut() = Some(Box::new(move || {
            let mut one = other.borrow_mut();
            one.note(&place, "late.one", "Late one uses pelican");
            one.settle_down();
        }));
    });
    two.settle_down();
    let mut one = std::rc::Rc::into_inner(one).unwrap().into_inner();
    exchange(&mut one, &mut two);
    assert!(one.finds(&here, "zebrafish") && one.finds(&here, "pelican"));
    assert_eq!(two.facts(&there), ["The tests use armadillo"]);
    assert!(!one.questions() && !two.questions());
}

#[test]
fn both_computers_can_separate_at_once() {
    let (mut one, here, mut two, there) = joined();
    separate(&mut one, &here);
    separate(&mut two, &there);
    exchange(&mut one, &mut two);
    one.note(&here, "late.one", "Late one uses pelican");
    two.note(&there, "late.two", "Late two uses walrus");
    exchange(&mut one, &mut two);
    assert_eq!(one.facts(&here).len(), 2);
    assert_eq!(two.facts(&there).len(), 2);
    assert!(one.finds(&here, "zebrafish") && one.finds(&here, "pelican"));
    assert!(two.finds(&there, "armadillo") && two.finds(&there, "walrus"));
}

/// One damaged record stops only its own project.
#[test]
fn a_damaged_record_stops_only_its_own_project() {
    let (mut one, here, mut two, there) = joined();
    let id = |digit: &str| format!("collection-{}", digit.repeat(64));
    let database = one.world.database(CloudProvider::Neon);
    let damaged = [
        (id("a"), "{".to_owned()),
        (id("b"), "{\"collection_id\":\"x\"}".to_owned()),
        // Well-formed, but no registry can take it.
        (
            id("c"),
            format!("{{\"collection_id\":\"{}\",\"kind\":\"registered-project\",\"aliases\":[\"\"],\"source_project_id\":\"\",\"default_visibility\":\"project-private\"}}", id("c")),
        ),
    ];
    for (id, content) in &damaged {
        let mut database = database.borrow_mut();
        database.version += 1;
        let path = format!(".hive/portable/collections/{id}/collection.json");
        let item = CloudItem {
            path: path.clone(),
            collection_id: id.clone(),
            content: content.clone(),
            sha256: hive_core::sha256_digest(content.as_bytes()),
            version: database.version,
            deleted: false,
        };
        database.items.insert(path, item);
    }
    one.note(&here, "late.one", "Late one uses pelican");
    exchange(&mut one, &mut two);
    assert!(two.finds(&there, "pelican"));
    // Said every time until somebody repairs or removes it.
    let again = two.settle_down();
    for (id, _) in &damaged {
        assert!(again.message.contains(id), "{}", again.message);
    }
}

/// Going back on "another project" needs no command of its own: the folder is mapped to the
/// project of the other computer by hand.
#[test]
fn a_separation_by_mistake_can_be_taken_back() {
    let (mut one, here, mut two, there) = joined();
    separate(&mut two, &there);
    exchange(&mut one, &mut two);
    assert!(!two.finds(&there, "zebrafish"));
    let store = RagStore::open(two.root.path()).unwrap();
    for (collection, folder) in [
        (two.id_of(&there), None),
        (one.id_of(&here), Some(there.as_path())),
    ] {
        let (_, digest) = store.load_registry_snapshot().unwrap();
        store
            .set_collection_attachment(&collection, folder, &digest)
            .unwrap();
    }
    exchange(&mut one, &mut two);
    assert_eq!(two.id_of(&there), one.id_of(&here));
    assert!(two.finds(&there, "zebrafish") && one.finds(&here, "armadillo"));
    assert!(!one.questions() && !two.questions());
}

/// A corrected fact here and the same final fact there: the copy that goes away can be the one
/// another fact names as its replacement.
#[test]
fn facts_both_corrected_stay_whole() {
    let (mut one, here, mut two, there) = joined();
    for number in 0..6 {
        let key = format!("tool.k{number}");
        one.note(&here, &key, &format!("Tool {number} is the first choice"));
        for (computer, folder) in [(&one, &here), (&two, &there)] {
            computer.note(folder, &key, &format!("Tool {number} is the second choice"));
        }
    }
    exchange(&mut one, &mut two);
    one.note(&here, "tool.k0", "Tool 0 is the third choice");
    two.note(&there, "tool.k1", "Tool 1 is the third choice");
    exchange(&mut one, &mut two);
    assert_eq!(one.facts(&here), two.facts(&there));
    assert_eq!(one.facts(&here).len(), 8, "{:?}", one.facts(&here));
}
