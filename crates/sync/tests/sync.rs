use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hive_core::{Language, Scope, Settings, Store, Trigger};
use hive_sync::{Sync, instructions_for};
use tempfile::TempDir;

/// Two computers, a project that both have, and a repository between them.
struct World {
    folder: TempDir,
}

fn git(folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("git").arg("-C").arg(folder).args(arguments).output().unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    if output.status.success() { Ok(text(output.stdout)) } else { Err(text(output.stderr)) }
}

impl World {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["a/.hive/local", "b/.hive/local", "remote"] {
            fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        git(&folder.path().join("remote"), &["init", "-q", "--bare"]).unwrap();
        Self { folder }
    }

    fn hive(&self, computer: &str) -> PathBuf {
        self.folder.path().join(computer).join(".hive")
    }

    fn remote(&self) -> String {
        self.folder.path().join("remote").to_str().unwrap().to_owned()
    }

    fn connect(&self, computer: &str) {
        Sync::new(&self.hive(computer), &git).connect(&self.remote()).unwrap();
    }

    fn round(&self, computer: &str) -> hive_sync::Round {
        Sync::new(&self.hive(computer), &git).round().unwrap()
    }

    fn write(&self, computer: &str, path: &str, text: &str) {
        let file = self.hive(computer).join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn read(&self, computer: &str, path: &str) -> Option<String> {
        fs::read_to_string(self.hive(computer).join(path)).ok()
    }

    /// The same project, cloned into another folder on each computer.
    fn project(&self, computer: &str) -> (PathBuf, Store) {
        let root = self.folder.path().join(computer).join(format!("code-{computer}"));
        fs::create_dir_all(root.join(".git")).unwrap();
        let config = "[remote \"origin\"]\n\turl = https://github.com/me/app.git\n";
        fs::write(root.join(".git/config"), config).unwrap();
        let store = Store::new(&self.hive(computer), &root);
        (root, store)
    }
}

#[test]
fn what_one_computer_learns_forgets_or_changes_the_other_does_too() {
    let world = World::new();
    world.write("a", "knowledge/global/tea.md", "Green.\n");
    world.write("a", "private/global/home.md", "Street 1\n");
    world.write("b", "knowledge/global/dog.md", "Brown.\n");
    world.connect("a");
    world.connect("b");
    // A new computer deletes nothing, whatever it has not got.
    assert_eq!(world.read("b", "knowledge/global/tea.md").unwrap(), "Green.\n");
    assert_eq!(world.read("b", "private/global/home.md").unwrap(), "Street 1\n");
    assert_eq!(world.round("a").came, 1);
    assert_eq!(world.read("a", "knowledge/global/dog.md").unwrap(), "Brown.\n");

    world.write("b", "knowledge/global/tea.md", "Black.\n");
    fs::remove_file(world.hive("b").join("knowledge/global/dog.md")).unwrap();
    world.round("b");
    world.round("a");
    assert_eq!(world.read("a", "knowledge/global/tea.md").unwrap(), "Black.\n");
    assert_eq!(world.read("a", "knowledge/global/dog.md"), None);
    assert_eq!(world.round("a"), hive_sync::Round::default(), "nothing is left to do");
}

#[test]
fn a_fact_changed_on_both_sides_is_kept_twice() {
    let world = World::new();
    world.write("a", "knowledge/global/tea.md", "Green.\n");
    world.connect("a");
    world.connect("b");
    world.write("a", "knowledge/global/tea.md", "Black.\n");
    world.write("b", "knowledge/global/tea.md", "White.\n");
    world.round("a");
    assert_eq!(world.round("b").double, ["tea"]);
    world.round("a");
    for computer in ["a", "b"] {
        assert_eq!(world.read(computer, "knowledge/global/tea.md").unwrap(), "White.\n");
        assert_eq!(world.read(computer, "knowledge/global/tea-other-1.md").unwrap(), "Black.\n");
    }
    // Changed here and deleted there: the change stays.
    world.write("a", "knowledge/global/tea.md", "Red.\n");
    fs::remove_file(world.hive("b").join("knowledge/global/tea.md")).unwrap();
    world.round("a");
    world.round("b");
    assert_eq!(world.read("b", "knowledge/global/tea.md").unwrap(), "Red.\n");
}

#[test]
fn a_round_that_stopped_halfway_deletes_nothing() {
    let world = World::new();
    world.write("a", "knowledge/global/tea.md", "Green.\n");
    world.connect("a");
    world.connect("b");
    world.write("a", "knowledge/global/dog.md", "Brown.\n");
    world.round("a");
    // B has fetched and merged, and was switched off before it brought anything over.
    let copy = world.hive("b").join("local/sync");
    git(&copy, &["fetch", "-q", "origin", "main"]).unwrap();
    git(&copy, &["merge", "-q", "FETCH_HEAD"]).unwrap();
    world.round("b");
    assert_eq!(world.read("b", "knowledge/global/dog.md").unwrap(), "Brown.\n");
    world.round("a");
    assert!(world.read("a", "knowledge/global/dog.md").is_some());
}

#[test]
fn instructions_follow_their_project_to_another_folder() {
    let world = World::new();
    let (_, a) = world.project("a");
    let (root, b) = world.project("b");
    let add = |store: &Store, text: &str| {
        store.update(|state| state.commit(text, Scope::Project, Trigger::Always, None)).unwrap()
    };
    let id = add(&a, "Commits in Korean");
    a.update(|s| s.commit("only here", Scope::Session("s".into()), Trigger::Always, None)).unwrap();
    world.connect("a");
    world.connect("b");
    // The project is new on B, so nothing stands there yet.
    assert_eq!(instructions_for(&world.hive("b"), &b, &root).unwrap(), 1);
    assert_eq!(instructions_for(&world.hive("b"), &b, &root).unwrap(), 0);
    let texts = |store: &Store| -> Vec<String> {
        store.read().unwrap().binding(None).iter().map(|one| one.text.clone()).collect()
    };
    assert_eq!(texts(&b), ["Commits in Korean"]);

    add(&b, "Small pull requests");
    world.round("b");
    a.update(|state| state.close(id, hive_core::Status::Withdrawn)).unwrap();
    world.round("a");
    assert_eq!(texts(&a), ["Small pull requests"]);
    world.round("b");
    assert_eq!(texts(&b), ["Small pull requests"]);
    world.round("a");
    assert_eq!(texts(&a), ["Small pull requests"], "an ended one does not come back");
    assert_eq!(instructions_for(&world.hive("b"), &b, &root).unwrap(), 0);
}

#[test]
fn settings_go_along_without_the_folders_of_one_computer() {
    let world = World::new();
    let mut settings = Settings::default();
    settings.language = Some(Language::Ko);
    settings.knowledge_folders = vec!["/a/notes".into()];
    settings.write(&world.hive("a")).unwrap();
    world.connect("a");
    world.connect("b");
    let mut there = Settings::read(&world.hive("b")).unwrap();
    assert_eq!((there.language, there.knowledge_folders.len()), (Some(Language::Ko), 0));
    there.slots = 7;
    there.write(&world.hive("b")).unwrap();
    world.round("b");
    world.round("a");
    let here = Settings::read(&world.hive("a")).unwrap();
    assert_eq!((here.slots, here.knowledge_folders.len()), (7, 1));
}

#[test]
fn confidential_facts_and_secrets_stay_when_they_should() {
    let world = World::new();
    world.write("a", "private/global/home.md", "Street 1\n");
    world.write("a", "knowledge/global/phone.md", "Call 010-1234-5678.\n");
    world.write("a", "knowledge/global/tea.md", "Green.\n");
    world.write("a", "knowledge/history/global.md", "old\n");
    world.connect("a");
    world.connect("b");
    let mut settings = Settings::default();
    settings.sync_confidential = false;
    for computer in ["a", "b"] {
        settings.write(&world.hive(computer)).unwrap();
    }
    // What was sent before is neither sent again nor deleted anywhere.
    world.write("a", "private/global/home.md", "Street 2\n");
    world.write("a", "knowledge/global/phone.md", "Call 010-9999-5678.\n");
    assert_eq!(world.round("a").held, ["phone"]);
    world.round("b");
    assert_eq!(world.read("b", "private/global/home.md").unwrap(), "Street 1\n");
    assert!(world.read("b", "knowledge/global/phone.md").unwrap().contains("1234"));
    assert_eq!(world.read("b", "knowledge/history/global.md"), None);

    world.write("a", "knowledge/global/key.md", &format!("ghp_{}\n", "a1".repeat(20)));
    let error = Sync::new(&world.hive("a"), &git).round().unwrap_err();
    assert!(error.contains("nothing was sent") && error.contains("key.md"), "{error}");
    world.round("b");
    assert_eq!(world.read("b", "knowledge/global/key.md"), None);
}

#[test]
fn a_repository_that_strangers_can_read_is_refused() {
    let world = World::new();
    let address = "https://github.com/me/notes.git";
    let ask = |reply: Result<String, String>| {
        let git = move |_: &Path, arguments: &[&str]| {
            assert!(arguments.contains(&"ls-remote"), "nothing happens before the answer");
            reply.clone()
        };
        Sync::new(&world.hive("a"), &git).connect(address).unwrap_err()
    };
    assert!(ask(Ok("abc HEAD".into())).contains("can be read by anyone"));
    assert!(ask(Err("Could not resolve host".into())).contains("could not make sure"));
    assert!(Sync::new(&world.hive("a"), &git).address().is_none());
    assert!(Sync::new(&world.hive("a"), &git).connect("--upload-pack=x").is_err());
}
