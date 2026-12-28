//! What the real commands do to the state of a shared project (OV170-411 C1b). No command starts
//! sharing yet, so the tests make the state themselves.

mod support;

use hive_wiki::bundle_store::project_apply::{link_project, sync_project_local, ProjectSync};
use hive_wiki::project_columns::Shared;
use serde_json::Value;
use std::path::{Path, PathBuf};

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n";
const NOW: &str = "2026-12-29T00:00:00Z";

struct Computer(tempfile::TempDir);

impl Computer {
    fn new() -> Self {
        let temporary = hive_core::normalize_platform_root(&std::env::temp_dir());
        let computer = Self(tempfile::tempdir_in(temporary).unwrap());
        for folder in [
            "home/.hive/config",
            "home/.hive/knowledge/Wiki",
            "home/.hive/knowledge/Raw",
            "shop/.hive/config",
            "shop/.hive/knowledge/Wiki",
        ] {
            std::fs::create_dir_all(computer.0.path().join(folder)).unwrap();
        }
        let config = computer.home().join(".hive/config/user-setup.yml");
        std::fs::write(config, SETUP).unwrap();
        let project = computer.0.path().join("shop/.hive/config/harness.toml");
        std::fs::write(project, "wiki_enabled = true\nwiki_language = \"en\"\n").unwrap();
        // No network in a test.
        let roster = computer.home().join(".hive/roster.toml");
        std::fs::write(roster, "[model_table]\nrefresh = \"off\"\n").unwrap();
        computer
    }

    fn home(&self) -> PathBuf {
        self.0.path().join("home")
    }

    fn run(&self, words: &[&str]) -> (bool, Value) {
        let home = self.home();
        let mut command = support::hive();
        command
            .args(words)
            .arg("--target")
            .arg(self.0.path().join("shop"))
            .arg("--user-root")
            .arg(&home)
            .args(["--output", "json"]);
        for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
            command.env(name, &home);
        }
        let output = command.output().unwrap();
        let answer = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        (output.status.success(), answer)
    }

    fn ok(&self, words: &[&str]) -> Value {
        let (done, answer) = self.run(words);
        assert!(done, "{words:?}: {answer}");
        answer
    }

    fn remember(&self, text: &str) -> (bool, Value) {
        self.run(&[
            "knowledge",
            "remember",
            "--scope",
            "project",
            "--user-statement",
            text,
            "--claim-key",
            "deploy.day",
            "--subject",
            "release/day",
        ])
    }

    /// The number of the only project.
    fn collection(&self) -> String {
        let folders = std::fs::read_dir(self.home().join(".hive/knowledge/Claims")).unwrap();
        let mut names = folders
            .map(|folder| folder.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "user-root");
        names.next().unwrap()
    }

    fn sync(&self, cloud: &mut Shared) -> ProjectSync {
        let done = sync_project_local(&self.home(), &self.collection(), cloud, NOW).unwrap();
        cloud.merge(&done.send);
        done
    }
}

fn state_exists(home: &Path) -> bool {
    let folders = [
        ".hive/config/cloud-projects",
        ".hive/runtime/cloud/projects",
    ];
    folders.iter().any(|folder| home.join(folder).exists())
}

#[test]
fn the_switch_is_off() {
    let computer = Computer::new();
    for text in ["Deploy on Friday", "Deploy on Friday", "Deploy on Monday"] {
        let (done, answer) = computer.remember(text);
        assert!(done, "{answer}");
    }
    computer.ok(&["knowledge", "retrieve", "--query", "Monday"]);
    assert!(!state_exists(&computer.home()));
}

#[test]
fn the_remember_command_tells_the_other_computers() {
    let computer = Computer::new();
    assert!(computer.remember("Deploy on Friday").0);
    let mut cloud = Shared::default();
    let collection = computer.collection();
    link_project(
        &computer.home(),
        &collection,
        "shop",
        "computer 1",
        &cloud,
        NOW,
    )
    .unwrap();
    computer.sync(&mut cloud);
    let row = |cloud: &Shared| {
        cloud
            .columns
            .values()
            .next()
            .unwrap()
            .values()
            .next()
            .cloned()
    };
    let first = row(&cloud).unwrap();
    assert!(first.statement.as_ref().unwrap().before);

    // The same words again: no file changes, but now it was said by a command.
    assert!(computer.remember("Deploy on Friday").0);
    computer.sync(&mut cloud);
    let again = row(&cloud).unwrap();
    assert!(!again.statement.as_ref().unwrap().before && !again.former.is_empty());

    assert!(computer.remember("Deploy on Monday").0);
    computer.sync(&mut cloud);
    let rows = cloud.columns.values().flat_map(|rows| rows.values());
    let ended = rows.filter(|row| !row.ended.is_empty()).count();
    assert_eq!(ended, 1, "the change names what it replaced");

    // Without the received columns the command says what to do and changes nothing.
    let copy = computer.home().join(".hive/runtime/cloud/projects");
    std::fs::remove_file(copy.join(format!("{collection}.json"))).unwrap();
    for text in ["Deploy on Sunday", "Deploy on Monday"] {
        let (done, answer) = computer.remember(text);
        assert!(!done);
        assert!(
            answer.to_string().contains("connect once first"),
            "{answer}"
        );
    }
    let found = computer.ok(&["knowledge", "retrieve", "--query", "deploy"]);
    assert!(found.to_string().contains("Deploy on Monday"));
    assert!(!found.to_string().contains("Deploy on Sunday"));
}
