//! SB-43 to SB-46, SB-48 and SB-49 of OV170-284: cloud sync around an upgrade.

use super::super::command::{compare_again, copy_possible};
use super::*;
use crate::user_setup::{cloud_copy_in_a_terminal, cloud_copy_line};
use std::path::PathBuf;

/// The end of `hive update` in a terminal, with this computer's made-up services behind it.
fn update(computer: &mut Computer, input: &str) -> (String, Vec<KnowledgeResult>) {
    let root = computer.root.path().to_owned();
    let mut results = Vec::new();
    let shown =
        cloud_copy_in_a_terminal(&root, InterfaceLanguage::En, input, &mut |join, service| {
            let result = computer.run(&if join {
                format!("join {service}")
            } else {
                format!("connect --provider {service}")
            });
            let went_on = matches!(result.exit_code, 0 | 2);
            let screen = human(&serde_json::to_value(&result).unwrap(), false).unwrap();
            results.push(result);
            (went_on, screen)
        });
    (shown, results)
}

fn pending(computer: &Computer) -> PathBuf {
    let folder = computer.root.path().join(".hive/migrations");
    fs::create_dir_all(&folder).unwrap();
    let marker = folder.join(format!("{}.pending", env!("CARGO_PKG_VERSION")));
    fs::write(&marker, "{\"status\":\"failed\"}\n").unwrap();
    marker
}

fn facts(computer: &Computer) -> BTreeMap<String, String> {
    let folder = computer
        .root
        .path()
        .join(".hive/knowledge/Claims/user-root");
    computer
        .claims()
        .into_iter()
        .map(|name| {
            let text = fs::read_to_string(folder.join(&name)).unwrap();
            (name, text)
        })
        .collect()
}

fn holds(computer: &Computer, fact: &str) -> bool {
    facts(computer).values().any(|text| text.contains(fact))
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let place = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &place);
        } else {
            fs::copy(entry.path(), place).unwrap();
        }
    }
}

/// SB-43: one computer, a new copy, straight from the question.
#[test]
fn sb43_a_single_computer_gets_a_new_copy() {
    for (number, provider) in CloudProvider::ALL.into_iter().enumerate() {
        let mut computer = Computer::new();
        let (shown, results) = update(&mut computer, &format!("2\n{}\n", number + 1));
        assert!(shown.contains("The update is finished."), "{shown}");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].code, "hive.cloud-confirmation-needed");
        assert!(shown.contains(&results[0].message), "{shown}");
        assert_eq!(computer.world.changes(), Vec::<&String>::new());
        let done = computer.choose(&results[0], 0);
        assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
        let database = computer.world.database(provider);
        assert!(
            database.borrow().contents().knowledge == 1,
            "its one fact went up"
        );
        assert!(!copy_possible(computer.root.path()));
    }
}

/// SB-43: the other answer leads to the copy of the other computer and creates nothing.
#[test]
fn an_upgraded_second_computer_finds_the_existing_copy() {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    let (shown, results) = update(&mut two, "3\n1\n");
    assert_eq!(results.len(), 1, "{shown}");
    assert_eq!(results[0].code, "hive.cloud-confirmation-needed");
    let mut done = two.choose(&results[0], 0);
    while done.code == "hive.cloud-confirmation-needed" {
        done = two.choose(&done, 0);
    }
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert_eq!(facts(&two), facts(&one));
    assert!(!two
        .world
        .ran
        .iter()
        .any(|line| line.contains("projects create")));
}

/// SB-44: while an upgrade still converts something nothing is created, sent or received, with
/// a command or in the background. Afterwards everything goes on by itself.
#[test]
fn sb44_nothing_is_sent_while_a_conversion_waits() {
    let mut computer = Computer::new();
    let marker = pending(&computer);
    assert_eq!(update(&mut computer, "2\n1\n").0, "");
    let refused = computer.run("connect --provider neon");
    assert_eq!(refused.code, "hive.cloud-update-unfinished");
    assert!(
        refused.message.contains("hive update"),
        "{}",
        refused.message
    );
    assert_eq!(computer.world.ran, Vec::<String>::new());
    fs::remove_file(&marker).unwrap();
    computer.connect("neon");

    pending(&computer);
    computer.remember("shell", "The user prefers a quiet shell");
    let opened = computer.world.opened;
    let ran = computer.world.ran.len();
    assert_eq!(computer.run("sync").code, "hive.cloud-update-unfinished");
    computer.run("background");
    assert_eq!(
        (computer.world.opened, computer.world.ran.len()),
        (opened, ran)
    );
    let database = computer.world.database(CloudProvider::Neon);
    assert_eq!(database.borrow().contents().knowledge, 1);
    // The user hears about it from the command only, not as news of every session.
    assert_eq!(computer.records().auto().problems.len(), 0);
    fs::remove_file(&marker).unwrap();
    assert_eq!(computer.run("background").exit_code, 0);
    assert_eq!(database.borrow().contents().knowledge, 2);
}

/// SB-45: whatever stops the connection, the question ends well, the knowledge stays and the
/// next upgrade does not ask again.
#[test]
fn sb45_no_failure_of_the_cloud_reaches_the_update() {
    type Trouble = fn(&mut Fake);
    let troubles: [(&str, Trouble); 4] = [
        ("no program", |world| world.missing_cli = true),
        ("signed out or offline", |world| world.signed_in = false),
        ("no organization", |world| world.organizations.clear()),
        ("a paid plan", |world| {
            world.organizations = vec![("org-one", "Home", "scale")];
        }),
    ];
    for service in 1..=3 {
        for (name, trouble) in troubles {
            let mut computer = Computer::new();
            let before = facts(&computer);
            trouble(&mut computer.world);
            let (shown, results) = update(&mut computer, &format!("2\n{service}\n"));
            assert_eq!(results.len(), 1, "{name}: {shown}");
            assert!(shown.contains("The update is finished."), "{name}");
            assert!(computer.cloud().is_none(), "{name}");
            assert_eq!(facts(&computer), before, "{name}");
            assert_eq!(computer.world.changes(), Vec::<&String>::new(), "{name}");
            computer.remember("shell", "The user prefers a quiet shell");
            assert_eq!(update(&mut computer, "2\n1\n").0, "", "{name}");
        }
    }
}

/// SB-46: a connected computer keeps its connection through an upgrade: no question, no
/// sign-in. Ending the connection is an answer too.
#[test]
fn sb46_a_connected_computer_is_neither_asked_nor_signed_out() {
    for provider in CloudProvider::ALL {
        let mut computer = Computer::new();
        computer.connect(provider.as_str());
        let root = computer.root.path().to_owned();
        let saved = computer.cloud();
        let ran = computer.world.ran.len();
        assert_eq!(update(&mut computer, "2\n1\n").0, "");
        assert_eq!(cloud_copy_line(&root), None);
        assert_eq!(computer.world.ran.len(), ran);
        assert_eq!(computer.cloud(), saved);
        // The service's own program is signed out; the key of this computer is enough.
        computer.world.signed_in = false;
        computer.remember("shell", "The user prefers a quiet shell");
        let synced = computer.run("sync");
        assert_eq!(synced.code, "hive.cloud-synced", "{}", synced.message);
        assert_eq!(synced.data.unwrap()["sent"], 1);

        assert_eq!(computer.run("disconnect").code, "hive.cloud-disconnected");
        assert_eq!(cloud_copy_line(&root), None);
        assert_eq!(update(&mut computer, "2\n1\n").0, "");
    }
    // An attempt that waits for the user counts as well.
    let mut started = Computer::new();
    started.run("connect --provider neon");
    assert!(started.records().connecting().is_some());
    assert_eq!(cloud_copy_line(started.root.path()), None);
}

/// Settings of another computer that wait (OV170-283) and the question about a cloud copy never
/// meet in one session, and neither is said while a conversion waits.
#[test]
fn a_session_start_brings_the_settings_news_or_the_question_never_both() {
    use super::super::auto::session_start;
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    let root = two.root.path().to_owned();
    // Not connected: the question, and no news.
    assert!(session_start(&root).is_none() && cloud_copy_line(&root).is_some());
    two.join("neon");
    let setup = one.root.path().join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&setup).unwrap();
    assert!(text.contains("id: balanced"));
    fs::write(&setup, text.replace("id: balanced", "id: strict")).unwrap();
    one.run("sync");
    two.run("background");
    assert!(two.records().auto().settings.is_some(), "settings wait");
    // The news alone, without starting this test program as a sync.
    two.run("auto off");
    let marker = pending(&two);
    assert_eq!(session_start(&root), None);
    assert_eq!(cloud_copy_line(&root), None);
    for line in ["settings", "resolve --id x --answer cloud"] {
        assert_eq!(two.run(line).code, "hive.cloud-update-unfinished", "{line}");
    }
    fs::remove_file(marker).unwrap();
    let news = session_start(&root).expect("the news waited and was not lost");
    assert!(news.contains("settings of another computer"), "{news}");
    assert_eq!(cloud_copy_line(&root), None);
    assert_eq!(session_start(&root), None, "said once");
}

/// SB-48: a newer Hive changed the database. The older one stops, says so, keeps working here
/// and changes nothing there; after its own update it goes on.
#[test]
fn sb48_an_older_hive_pauses_and_loses_nothing() {
    for provider in CloudProvider::ALL {
        let mut one = Computer::new();
        one.connect(provider.as_str());
        let mut two = Computer::empty().sign_in_like(&one);
        assert_eq!(two.join(provider.as_str()).code, "hive.cloud-connected");
        let database = one.world.database(provider);
        database.borrow_mut().newer = true;
        let there = database.borrow().items.clone();
        two.remember("shell", "The user prefers a quiet shell");
        let paused = two.run("sync");
        assert_ne!(paused.exit_code, 0);
        assert!(paused.message.contains("hive update"), "{}", paused.message);
        assert_eq!(database.borrow().items, there);
        assert!(holds(&two, "a quiet shell") && holds(&two, "a dark editor"));
        database.borrow_mut().newer = false;
        assert_eq!(two.run("sync").code, "hive.cloud-synced");
        one.run("sync");
        assert_eq!(facts(&one), facts(&two));
    }
    // Columns added by a newer Hive alone stop nobody.
    let probe = CloudProbe {
        schema_version: 2,
        min_client_schema: 1,
        last_version: 0,
        database_bytes: 0,
    };
    assert!(probe.ensure_supported().is_ok());
}

/// Two computers in step, a copy of the second one's `.hive`, then changes on both.
fn rolled_back_pair() -> (Computer, Computer, tempfile::TempDir) {
    let mut one = Computer::new();
    one.connect("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.join("neon");
    let earlier = tempfile::tempdir().unwrap();
    copy(&two.root.path().join(".hive"), earlier.path());
    one.remember("shell", "The user prefers a quiet shell");
    one.run("sync");
    two.run("sync");
    two.remember("mouse", "The user prefers a small mouse");
    two.remember("editor", "The user prefers a bright editor");
    two.run("sync");
    one.run("sync");
    assert_eq!(facts(&one), facts(&two));
    (one, two, earlier)
}

/// SB-49: the update is undone by putting the whole `.hive` back, state included.
#[test]
fn sb49_after_a_full_rollback_the_next_sync_catches_up() {
    let (mut one, mut two, earlier) = rolled_back_pair();
    let current = facts(&one);
    let hive = two.root.path().join(".hive");
    fs::remove_dir_all(&hive).unwrap();
    copy(earlier.path(), &hive);
    assert!(!holds(&two, "a small mouse"));
    let caught_up = two.run("sync");
    assert_eq!(caught_up.code, "hive.cloud-synced", "{}", caught_up.message);
    assert_eq!(caught_up.data.unwrap()["sent"], 0);
    assert_eq!(facts(&two), current);
    one.run("sync");
    assert_eq!(facts(&one), current);
}

/// SB-49: only the knowledge goes back. Without comparing again its gaps would look like
/// deletions and its old text like new edits, on every computer.
#[test]
fn sb49_older_knowledge_alone_deletes_nothing_elsewhere() {
    let (mut one, mut two, earlier) = rolled_back_pair();
    let current = facts(&one);
    let claims = two.root.path().join(".hive/knowledge/Claims");
    fs::remove_dir_all(&claims).unwrap();
    copy(&earlier.path().join("knowledge/Claims"), &claims);
    hive_wiki::store::RagStore::open(two.root.path())
        .unwrap()
        .rebuild()
        .unwrap();
    compare_again(two.root.path());
    two.run("sync");
    assert!(holds(&two, "a small mouse") && holds(&two, "a quiet shell"));
    one.run("sync");
    let after = facts(&one);
    assert!(current.keys().all(|name| after.contains_key(name)));
    assert!(holds(&one, "a small mouse") && holds(&one, "a bright editor"));
}
