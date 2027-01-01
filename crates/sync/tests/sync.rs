use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hive_core::{Language, Scope, Settings, Store, Trigger};
use hive_sync::{Sync, instructions_for};
use tempfile::TempDir;

const NOW: u64 = 1_798_848_000;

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
        Sync::new(&self.hive(computer), &git, NOW).connect(&self.remote()).unwrap();
    }

    fn round(&self, computer: &str) -> hive_sync::Round {
        Sync::new(&self.hive(computer), &git, NOW).round(false).unwrap()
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
    settings.write(&world.hive("a")).unwrap();
    // What was sent before is neither sent again nor deleted anywhere.
    world.write("a", "private/global/home.md", "Street 2\n");
    world.write("a", "knowledge/global/phone.md", "Call 010-9999-5678.\n");
    assert_eq!(world.round("a").held, ["phone"]);
    world.round("b");
    assert_eq!(world.read("b", "private/global/home.md").unwrap(), "Street 1\n");
    assert!(world.read("b", "knowledge/global/phone.md").unwrap().contains("1234"));
    assert_eq!(world.read("b", "knowledge/history/global.md"), None);
    // What others send still comes, and the choice of one computer does not reach another.
    world.write("b", "private/global/car.md", "Blue\n");
    world.round("b");
    world.round("a");
    world.round("a");
    assert_eq!(world.read("a", "private/global/car.md").unwrap(), "Blue\n");
    world.round("b");
    assert!(world.read("b", "private/global/car.md").is_some());
    assert!(!Settings::read(&world.hive("a")).unwrap().sync_confidential);
    assert!(Settings::read(&world.hive("b")).unwrap().sync_confidential);

    world.write("a", "knowledge/global/key.md", &format!("ghp_{}\n", "a1".repeat(20)));
    let error = Sync::new(&world.hive("a"), &git, NOW).round(false).unwrap_err();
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
        Sync::new(&world.hive("a"), &git, NOW).connect(address).unwrap_err()
    };
    assert!(ask(Ok("abc HEAD".into())).contains("can be read by anyone"));
    assert!(ask(Err("Could not resolve host".into())).contains("could not make sure"));
    assert!(Sync::new(&world.hive("a"), &git, NOW).address().is_none());
    assert!(Sync::new(&world.hive("a"), &git, NOW).connect("--upload-pack=x").is_err());
    for key in
        ["https://me:pass@github.com/me/n.git", "https://ghp_a1b2a1b2a1b2a1b2a1b2a1@github.com/n"]
    {
        let error = Sync::new(&world.hive("a"), &git, NOW).connect(key).unwrap_err();
        assert!(error.contains("password or key") && !error.contains("ghp_"), "{error}");
    }
}

#[test]
fn a_first_sync_that_stopped_halfway_deletes_nothing() {
    let world = World::new();
    for number in 0..40 {
        world.write("a", &format!("knowledge/global/fact-{number}.md"), "Something.\n");
    }
    world.write("b", "knowledge/global/mine.md", "My own.\n");
    world.connect("a");
    // Git works until the merge, and then this computer is switched off.
    let stops = |folder: &Path, arguments: &[&str]| {
        let after =
            arguments[0] == "diff" && arguments.contains(&"--name-only") && arguments.len() == 5;
        if after { Err("switched off".to_owned()) } else { git(folder, arguments) }
    };
    let hive = world.hive("b");
    fs::create_dir_all(hive.join("local/sync")).unwrap();
    let copy = hive.join("local/sync");
    for arguments in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "x"],
        &["config", "user.email", "x"],
        &["remote", "add", "origin", &world.remote()],
    ] {
        git(&copy, arguments).unwrap();
    }
    assert!(Sync::new(&hive, &stops, NOW).round(false).unwrap_err().contains("switched off"));
    world.write("b", "knowledge/global/fact-1.md", "Something.\n");
    world.round("b");
    world.round("a");
    let count = |computer: &str| {
        fs::read_dir(world.hive(computer).join("knowledge/global")).unwrap().count()
    };
    assert_eq!((count("a"), count("b")), (41, 41));
}

#[test]
fn a_computer_that_lost_its_facts_does_not_delete_them_elsewhere() {
    let world = World::new();
    for number in 0..20 {
        world.write("a", &format!("knowledge/global/fact-{number}.md"), "Something.\n");
    }
    world.connect("a");
    world.connect("b");
    fs::remove_dir_all(world.hive("a").join("knowledge")).unwrap();
    let error = Sync::new(&world.hive("a"), &git, NOW).round(false).unwrap_err();
    assert!(error.contains("20 of 20 facts are gone"), "{error}");
    Sync::new(&world.hive("a"), &git, NOW).disconnect().unwrap();
    world.connect("a");
    assert!(world.read("a", "knowledge/global/fact-7.md").is_some(), "they come back");

    fs::remove_dir_all(world.hive("a").join("knowledge")).unwrap();
    Sync::new(&world.hive("a"), &git, NOW).round(true).unwrap();
    world.round("b");
    assert_eq!(world.read("b", "knowledge/global/fact-7.md"), None);
    // What went away because of another computer can still be read.
    let history = world.read("b", "knowledge/history/global.md").unwrap();
    assert!(history.contains("## fact-7 2027-01-02 removed") && history.contains("Something."));
}

#[test]
fn what_this_version_does_not_know_stays_as_it_is() {
    let world = World::new();
    let (_, a) = world.project("a");
    world.project("b");
    a.update(|s| s.commit("Korean", Scope::Project, Trigger::Always, None)).unwrap();
    world.write("a", "knowledge/global/tea.md", "Green.\n");
    world.connect("a");
    // A newer Hive, or the user, put other things there.
    let other = world.folder.path().join("other");
    git(world.folder.path(), &["clone", "-q", "-b", "main", &world.remote(), "other"]).unwrap();
    let project = fs::read_dir(other.join("instructions")).unwrap().next().unwrap().unwrap().path();
    let strange = [
        "knowledge/NOTES.md".to_owned(),
        "knowledge/global/deep/old.md".to_owned(),
        "knowledge/global/picture.txt".to_owned(),
        "knowledge/history/h.md".to_owned(),
        "settings.toml".to_owned(),
        format!("instructions/{}/x.json", project.file_name().unwrap().to_str().unwrap()),
    ];
    for path in &strange {
        let file = other.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = if path.ends_with(".toml") {
            "schema = 1\nfuture_thing = true\n"
        } else {
            r#"{"text": "x", "trigger": "before-push", "open": true}"#
        };
        fs::write(file, text).unwrap();
    }
    git(&other, &["add", "-A"]).unwrap();
    git(&other, &["-c", "user.name=x", "-c", "user.email=x", "commit", "-qm", "newer"]).unwrap();
    git(&other, &["push", "-q"]).unwrap();
    Settings::default().write(&world.hive("a")).unwrap();
    let round = world.round("a");
    assert_eq!(round.strange.len(), 2, "{round:?}");
    world.write("a", "knowledge/global/dog.md", "Brown.\n");
    world.round("a");
    world.round("a");
    git(&other, &["pull", "-q"]).unwrap();
    for path in &strange {
        assert!(other.join(path).is_file(), "{path}");
    }
    assert!(fs::read_to_string(other.join("settings.toml")).unwrap().contains("future_thing"));
    assert!(other.join("knowledge/global/dog.md").is_file());
    assert_eq!(world.read("a", "knowledge/NOTES.md"), None);
}
