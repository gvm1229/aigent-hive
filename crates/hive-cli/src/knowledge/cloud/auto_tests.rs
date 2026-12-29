//! Tests SB-15 to SB-17 of OV170-275: the sync without a command, with a made-up cloud. The
//! separate process is tested with the real program in `tests/cloud_auto_sync.rs`.

use super::auto::{announce, session_start};
use super::command_tests::{choices, Computer, TODAY};
use super::cost::CloudProvider;
use super::record::Records;
use super::store::CloudError;
use crate::user_setup::InterfaceLanguage;
use std::cell::Cell;
use std::fs;
use std::rc::Rc;
use std::time::{Duration, Instant};

const LATER: &str = "2027-01-04";

fn records(computer: &Computer) -> Records {
    Records::new(computer.root.path())
}

fn hear(computer: &Computer, day: &str) -> Option<String> {
    announce(&records(computer), InterfaceLanguage::En, day)
}

fn sent(computer: &Computer) -> usize {
    let database = computer.world.database(CloudProvider::Neon);
    let count = database.borrow().items.len();
    count
}

/// A second computer of the same user, connected to the same database.
fn second(first: &Computer) -> Computer {
    let mut second = Computer::new();
    second.world.databases.clone_from(&first.world.databases);
    second.world.access = Rc::clone(&first.world.access);
    second.world.projects.clone_from(&first.world.projects);
    second.connect("neon");
    second
}

#[test]
fn sb15_without_internet_recording_and_reading_work_and_nothing_is_lost() {
    let mut computer = Computer::new();
    computer.connect("neon");
    assert_eq!(hear(&computer, TODAY), None);
    for error in [
        CloudError::Offline,
        CloudError::TimedOut,
        CloudError::Restricted,
        CloudError::Paused,
        CloudError::RateLimited(None),
    ] {
        computer.world.refuse_link.set(Some(error));
        let before = sent(&computer);
        let name = format!("key-{}", error.code().replace('.', "-"));
        computer.remember(&name, &format!("The user met {name}"));
        assert_eq!(computer.run("background").exit_code, 0);
        assert_eq!(sent(&computer), before);
        let status = computer.run("status").data.unwrap();
        assert_eq!(status["waiting"], 1, "{name}");

        // Said once, however often it fails again.
        let news = hear(&computer, TODAY).expect("news");
        assert!(news.contains("Waiting to sync: 1."), "{news}");
        computer.run("background");
        assert_eq!(hear(&computer, TODAY), None, "{name}");
        assert_eq!(hear(&computer, LATER), None, "{name}");

        // The next chance sends it, without a list of its own.
        computer.world.refuse_link.set(None);
        computer.run("background");
        assert_eq!(sent(&computer), before + 1);
        assert_eq!(computer.run("status").data.unwrap()["waiting"], 0);
        assert_eq!(hear(&computer, TODAY), None);
    }
    // The same trouble on the same day stays quiet; on another day it is news.
    computer.world.refuse_link.set(Some(CloudError::Offline));
    computer.on(TODAY, "background");
    assert_eq!(hear(&computer, TODAY), None);
    computer.world.refuse_link.set(None);
    computer.on(LATER, "background");
    computer.world.refuse_link.set(Some(CloudError::Offline));
    computer.on(LATER, "background");
    assert!(hear(&computer, LATER).is_some());
}

#[test]
fn a_paid_plan_and_a_full_database_are_said_once_and_block_nothing() {
    let mut computer = Computer::new();
    computer.connect("neon");
    let database = computer.world.database(CloudProvider::Neon);
    database.borrow_mut().bytes = 960_000_000;
    computer.remember("shell", "The user prefers a quiet shell");
    computer.run("background");
    let news = hear(&computer, TODAY).expect("news");
    assert!(news.contains("Uploads have stopped"), "{news}");
    assert!(news.contains("Waiting to sync: 1."), "{news}");
    // The number in the text changes, the news does not.
    database.borrow_mut().bytes = 970_000_000;
    computer.run("background");
    assert_eq!(hear(&computer, TODAY), None);
    database.borrow_mut().bytes = 1;

    computer.world.organizations = vec![("org-one", "Home", "launch")];
    let opened = computer.world.opened;
    computer.on(LATER, "background");
    computer.on(LATER, "background");
    assert_eq!(computer.world.opened, opened, "a paid plan is never used");
    assert!(hear(&computer, LATER).is_some());
    assert_eq!(hear(&computer, LATER), None);
    computer.remember("editor-size", "The user prefers large text");
}

#[test]
fn the_result_of_a_command_is_not_repeated_as_news() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.world.refuse_link.set(Some(CloudError::Offline));
    assert_eq!(computer.run("sync").code, "hive.cloud-offline");
    computer.run("background");
    assert_eq!(hear(&computer, TODAY), None);
}

#[test]
fn sb16_without_a_connection_nothing_happens_and_nothing_slows_down() {
    let computer = Computer::new();
    let runs = 200;
    let started = Instant::now();
    for _ in 0..runs {
        assert_eq!(session_start(computer.root.path()), None);
    }
    let each = started.elapsed() / runs;
    assert!(each < Duration::from_millis(5), "{each:?}");
    assert!(!computer.root.path().join(".hive/runtime/cloud").exists());
}

#[test]
fn sb16_turned_off_means_no_sync_until_it_is_turned_on() {
    let mut computer = Computer::new();
    assert_eq!(computer.run("auto off").code, "hive.cloud-off");
    computer.connect("neon");
    assert_eq!(computer.run("auto off").code, "hive.cloud-auto-off");
    assert_eq!(computer.run("auto sometimes").exit_code, 2);
    computer.remember("shell", "The user prefers a quiet shell");
    let opened = computer.world.opened;
    // The start of a session does not even ask for a sync.
    assert_eq!(session_start(computer.root.path()), None);
    assert!(!records(&computer).sync_requested());
    computer.run("background");
    assert_eq!(computer.world.opened, opened);
    assert_eq!(computer.run("status").data.unwrap()["automatic"], false);
    // A command of the user still works.
    assert_eq!(computer.run("sync").data.unwrap()["sent"], 1);
    assert_eq!(computer.run("auto on").code, "hive.cloud-auto-on");
    computer.remember("theme", "The user prefers a calm theme");
    let before = sent(&computer);
    computer.run("background");
    assert_eq!(sent(&computer), before + 1);
    // Disconnecting forgets all of it.
    computer.run("auto off");
    computer.run("disconnect");
    let left = fs::read_dir(computer.root.path().join(".hive/runtime/cloud")).unwrap();
    let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["work.lock"]);
}

#[test]
fn sb17_two_sessions_run_one_sync_and_the_second_change_still_goes_up() {
    let mut computer = Computer::new();
    computer.connect("neon");
    let opened = computer.world.opened;
    let lock = records(&computer).lock().unwrap();
    assert!(lock.is_some());
    assert_eq!(computer.run("background").exit_code, 0);
    assert_eq!(computer.world.opened, opened, "the other session does it");
    assert_eq!(hear(&computer, TODAY), None, "and nobody hears about it");
    drop(lock);

    // Another session asks while this one is at work: its own process finds the lock taken and
    // ends, and this one goes round once more.
    let asked = Rc::new(Cell::new(false));
    let (once, folder) = (Rc::clone(&asked), records(&computer));
    computer.world.meanwhile = Some(Box::new(move || {
        assert!(folder.lock().unwrap().is_none());
        if !once.replace(true) {
            folder.ask_for_sync();
        }
    }));
    computer.run("background");
    assert_eq!(computer.world.opened, opened + 2);
    assert!(!records(&computer).sync_requested());
}

#[test]
fn running_again_sends_nothing_twice_and_brings_nothing_back() {
    let mut first = Computer::new();
    first.connect("neon");
    let mut second = second(&first);
    second.remember("shell", "The user prefers a quiet shell");
    second.run("background");
    first.run("background");
    assert_eq!(first.claims(), second.claims());

    let name = second.claims()[0].clone();
    let folder = second.root.path().join(".hive/knowledge/Claims/user-root");
    fs::remove_file(folder.join(&name)).unwrap();
    let database = first.world.database(CloudProvider::Neon);
    second.run("background");
    let version = database.borrow().version;
    for _ in 0..3 {
        first.run("background");
        second.run("background");
    }
    assert_eq!(database.borrow().version, version, "nothing was sent again");
    assert!(!first.claims().contains(&name) && !second.claims().contains(&name));
}

#[test]
fn a_conflict_is_asked_once_and_the_answer_reaches_both_computers() {
    let mut first = Computer::new();
    first.connect("neon");
    let mut second = second(&first);
    first.remember("indent", "The user indents with tabs");
    second.remember("indent", "The user indents with spaces");
    first.run("background");
    second.run("background");

    let news = hear(&second, TODAY).expect("news");
    assert!(news.contains("hive knowledge cloud conflicts"), "{news}");
    assert_eq!(hear(&second, TODAY), None, "mentioned once");
    second.run("background");
    assert_eq!(hear(&second, TODAY), None, "also after the next sync");
    assert!(hear(&second, LATER).is_some(), "an open one comes up again");
    assert_eq!(second.run("status").data.unwrap()["conflicts"], 1);

    let screen = second.run("conflicts");
    assert_eq!(screen.code, "hive.cloud-conflict-question");
    assert_eq!((screen.status, screen.exit_code), ("needs-input", 2));
    for part in [
        "indent",
        "with tabs",
        "with spaces",
        "every connected computer",
    ] {
        assert!(screen.message.contains(part), "{part}: {}", screen.message);
    }
    let offered = choices(&screen);
    assert_eq!(offered.len(), 4);
    assert_eq!(offered[3], None, "deciding later is always possible");
    let cloud = offered
        .iter()
        .position(|command| {
            command
                .as_deref()
                .is_some_and(|command| command.ends_with("--answer cloud"))
        })
        .unwrap();
    let done = second.choose(&screen, cloud);
    assert_eq!(done.code, "hive.cloud-conflict-settled", "{}", done.message);
    assert_eq!(done.next_action, None);
    // The same answer again has nothing left to change.
    let again = second.choose(&screen, cloud);
    assert_eq!(again.code, "hive.cloud-conflict-changed");
    assert_eq!(second.run("conflicts").code, "hive.cloud-no-conflicts");

    second.run("background");
    first.run("background");
    assert_eq!(first.run("conflicts").code, "hive.cloud-no-conflicts");
    assert_eq!(
        hear(&first, TODAY),
        None,
        "answered before it was asked here"
    );
    assert_eq!(first.claims(), second.claims());
}

#[test]
fn both_facts_can_stay_and_each_gets_its_own_key() {
    let mut first = Computer::new();
    first.connect("neon");
    let mut second = second(&first);
    first.remember("indent", "The user indents with tabs");
    second.remember("indent", "The user indents with spaces");
    first.run("background");
    second.run("background");
    let screen = second.run("conflicts");
    let both = choices(&screen)
        .iter()
        .position(|command| {
            command
                .as_deref()
                .is_some_and(|command| command.ends_with("--answer both"))
        })
        .unwrap();
    assert_eq!(second.choose(&screen, both).exit_code, 0);
    // Changing one of them later replaces only that one.
    second.remember("indent-2", "The user indents with four spaces");
    second.run("background");
    first.run("background");
    // What was replaced before the cloud had it stays on the second computer.
    let current = |computer: &Computer| {
        let store = hive_wiki::store::RagStore::open(computer.root.path()).unwrap();
        let claims = store.load_canonical_snapshot(1).unwrap().claims;
        claims
            .into_iter()
            .filter(|claim| !hive_wiki::rag::is_retired(claim))
            .map(|claim| claim.claim_id)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(current(&first), current(&second));
    assert_eq!(first.claims().len() + 1, second.claims().len());
    assert_eq!(first.run("conflicts").code, "hive.cloud-no-conflicts");
}

#[test]
fn project_knowledge_staying_here_is_told_once_across_failed_days() {
    use super::auto::{note_problems, PROJECTS_STAY_HERE};

    let mut auto = super::record::Auto::default();
    let stays = [(PROJECTS_STAY_HERE, "stays".to_owned())];
    let failed = [("hive.cloud-local-problem", "failed".to_owned())];
    note_problems(&mut auto, &stays, "2026-12-25");
    auto.problems.get_mut(PROJECTS_STAY_HERE).unwrap().told_on = Some("2026-12-25".to_owned());
    for day in ["2026-12-27", "2026-12-28"] {
        note_problems(&mut auto, &failed, day);
    }
    note_problems(&mut auto, &stays, "2026-12-29");
    assert!(!auto.problems[PROJECTS_STAY_HERE].is_new());
}
