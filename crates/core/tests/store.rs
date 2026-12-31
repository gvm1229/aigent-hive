use std::fs;
use std::path::Path;

use hive_core::{Language, Settings, Store, project_root};

fn store(home: &Path) -> Store {
    Store::new(home, Path::new("project"))
}

#[test]
fn a_rejected_change_alters_nothing() {
    let home = tempfile::tempdir().unwrap();
    let store = store(home.path());
    store.update(|s| s.add_work("One", vec![])).unwrap();
    let rejected = store.update(|s| {
        s.add_work("Two", vec![])?;
        s.add_work("Three", vec![9])
    });
    assert!(rejected.is_err());
    assert_eq!(store.read().unwrap().work.len(), 1);
}

#[test]
fn writers_take_turns_and_readers_always_see_a_whole_file() {
    let home = tempfile::tempdir().unwrap();
    let store = store(home.path());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..25 {
                    store.update(|s| s.add_work("x", vec![])).unwrap();
                }
            });
            scope.spawn(|| {
                for _ in 0..100 {
                    store.read().unwrap();
                }
            });
        }
    });
    let ids: Vec<u32> = store.read().unwrap().work.iter().map(|w| w.id).collect();
    assert_eq!(ids, (1..=200).collect::<Vec<_>>());
}

#[test]
fn a_file_from_a_newer_hive_is_refused_and_kept() {
    let home = tempfile::tempdir().unwrap();
    let store = store(home.path());
    store.update(|s| s.add_work("One", vec![])).unwrap();
    let folder = fs::read_dir(home.path().join("projects")).unwrap().next().unwrap().unwrap();
    let file = folder.path().join("state.json");
    let newer = fs::read_to_string(&file).unwrap().replace("\"schema\": 1", "\"schema\": 2");
    fs::write(&file, &newer).unwrap();
    assert!(store.read().unwrap_err().contains("schema 2"));
    assert!(store.update(|s| s.add_work("Two", vec![])).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
}

#[test]
fn worktrees_share_the_project_of_their_main_checkout() {
    let folder = tempfile::tempdir().unwrap();
    let main = folder.path().join("main");
    let private = main.join(".git/worktrees/side");
    let side = folder.path().join("side/src");
    fs::create_dir_all(&private).unwrap();
    fs::create_dir_all(&side).unwrap();
    fs::write(private.join("commondir"), "../..\n").unwrap();
    fs::write(folder.path().join("side/.git"), format!("gitdir: {}\n", private.display())).unwrap();
    assert_eq!(project_root(&side).unwrap(), fs::canonicalize(&main).unwrap());
    assert_eq!(project_root(&main).unwrap(), fs::canonicalize(&main).unwrap());
}

#[test]
fn settings_survive_a_round_trip_and_refuse_what_they_do_not_know() {
    let home = tempfile::tempdir().unwrap();
    let mut settings = Settings::read(home.path()).unwrap();
    assert_eq!(settings, Settings::default());
    settings.language = Some(Language::Ko);
    settings.persona = Some("짧게".to_owned());
    settings.write(home.path()).unwrap();
    assert_eq!(Settings::read(home.path()).unwrap(), settings);
    assert!(Settings::parse("schema = 1\nlanguage = \"xx\"").is_err());
    assert!(Settings::parse("schema = 1\nother = 1").is_err());
    assert!(Settings::parse("schema = 2\nother = 1").unwrap_err().contains("schema 2"));
}
