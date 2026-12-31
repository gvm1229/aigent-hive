use std::fs;
use std::path::Path;

use hive_core::{State, Status, Store, Trigger, project_root};

#[test]
fn only_unmet_work_blocks_a_stop() {
    let mut state = State::default();
    state.commit("Answer in Korean", Trigger::Always, None).unwrap();
    assert!(state.stop_reason().is_none());
    let id = state.commit("Run the tests", Trigger::BeforeStop, None).unwrap();
    assert!(state.stop_reason().unwrap().contains("c2 [before stop] Run the tests"));
    state.close(id, Status::Done).unwrap();
    assert!(state.stop_reason().is_none());
    assert!(state.briefing().unwrap().contains("Answer in Korean"));
}

#[test]
fn a_new_instruction_replaces_the_one_it_supersedes() {
    let mut state = State::default();
    let old = state.commit("Stop at 80%", Trigger::Always, None).unwrap();
    let new = state.commit("Never stop for usage", Trigger::Always, Some(old)).unwrap();
    let briefing = state.briefing().unwrap();
    assert!(briefing.contains("Never stop for usage") && !briefing.contains("Stop at 80%"));
    assert_eq!(state.commitments[0].status, Status::Superseded(new));
}

#[test]
fn a_rejected_change_alters_nothing() {
    let home = tempfile::tempdir().unwrap();
    let store = Store::new(home.path(), Path::new("project"));
    store.update(|s| s.commit("One", Trigger::Always, None)).unwrap();
    assert!(store.update(|s| s.commit("Two", Trigger::Always, Some(9))).is_err());
    assert!(store.update(|s| s.commit("  ", Trigger::Always, None)).is_err());
    assert_eq!(store.read().unwrap().commitments.len(), 1);
}

#[test]
fn writers_take_turns_and_readers_always_see_a_whole_file() {
    let home = tempfile::tempdir().unwrap();
    let store = Store::new(home.path(), Path::new("project"));
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..25 {
                    store.update(|s| s.commit("x", Trigger::Always, None)).unwrap();
                }
            });
            scope.spawn(|| {
                for _ in 0..100 {
                    store.read().unwrap();
                }
            });
        }
    });
    let ids: Vec<u32> = store.read().unwrap().commitments.iter().map(|c| c.id).collect();
    assert_eq!(ids, (1..=200).collect::<Vec<_>>());
}

#[test]
fn a_file_from_a_newer_hive_is_refused_and_kept() {
    let home = tempfile::tempdir().unwrap();
    let store = Store::new(home.path(), Path::new("project"));
    store.update(|s| s.commit("One", Trigger::Always, None)).unwrap();
    let folder = fs::read_dir(home.path().join("projects")).unwrap().next().unwrap().unwrap();
    let file = folder.path().join("state.json");
    let newer = fs::read_to_string(&file).unwrap().replace("\"schema\": 1", "\"schema\": 2");
    fs::write(&file, &newer).unwrap();
    assert!(store.read().unwrap_err().contains("schema 2"));
    assert!(store.update(|s| s.commit("Two", Trigger::Always, None)).is_err());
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
