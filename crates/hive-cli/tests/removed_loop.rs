//! OV170-432: `hive loop` is gone. Every input names what to use now, and no command changes the
//! records an older Hive left behind.
mod support;

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Output;

const ACTIONS: [&str; 14] = [
    "start",
    "status",
    "record",
    "stop",
    "ask",
    "answer",
    "wait",
    "resume",
    "initialize",
    "validate",
    "checkpoint",
    "steer",
    "prepare",
    "recover",
];

fn hive(home: &Path, project: &Path, arguments: &[&str]) -> Output {
    support::hive()
        .args(arguments)
        .current_dir(project)
        .env("USERPROFILE", home)
        .env("HOME", home)
        .output()
        .unwrap()
}

/// Every file and folder below `root` with its bytes and modification time.
fn tree(root: &Path) -> BTreeMap<String, (Option<Vec<u8>>, std::time::SystemTime)> {
    fn walk(
        root: &Path,
        folder: &Path,
        found: &mut BTreeMap<String, (Option<Vec<u8>>, std::time::SystemTime)>,
    ) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let modified = path.metadata().unwrap().modified().unwrap();
            let bytes = path.is_file().then(|| std::fs::read(&path).unwrap());
            let name = path.strip_prefix(root).unwrap().display().to_string();
            found.insert(name, (bytes, modified));
            if path.is_dir() {
                walk(root, &path, found);
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// The records `hive loop` 0.17.0-test.38 and older kept in a project.
fn old_project(root: &Path) {
    for (path, text) in [
        (
            ".hive/loops/site/loop.json",
            r#"{"schema_version":1,"loop_id":"site","status":"running"}"#,
        ),
        (".hive/loops/site/input.json", r#"{"schema_version":1}"#),
        (".hive/loops/site/report.md", "# site\n"),
        (
            ".hive/loops/site/decisions/publish.json",
            r#"{"schema_version":1,"loop_id":"site","decision_id":"publish"}"#,
        ),
        (
            ".hive/runs/run-1/graph/CURRENT.json",
            r#"{"schema_version":1,"revision":1}"#,
        ),
        (
            ".hive/runs/run-1/graph/revisions/1.md",
            "---\nrevision: 1\n---\n",
        ),
        (
            ".hive/roster.toml",
            "[providers.codex]\nautonomous_loop = \"deny\"\n",
        ),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

#[test]
fn every_loop_command_names_its_replacement_and_changes_no_file() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    old_project(project.path());
    std::fs::create_dir_all(home.path().join(".hive/state")).unwrap();
    std::fs::create_dir_all(home.path().join("AppData")).unwrap();
    let before = (tree(home.path()), tree(project.path()));
    let target = project.path().to_str().unwrap();
    let mut inputs: Vec<Vec<&str>> = vec![
        vec!["loop"],
        vec!["loop", "--help"],
        vec!["loop", "nonsense", "--unknown"],
    ];
    for action in ACTIONS {
        inputs.push(vec!["loop", action]);
        inputs.push(vec!["loop", action, "--help"]);
        inputs.push(vec![
            "loop", action, "--loop", "site", "--run", "run-1", "--target", target,
        ]);
    }
    for input in inputs {
        let answer = hive(home.path(), project.path(), &input);
        assert_eq!(answer.status.code(), Some(2), "{input:?}");
        assert!(answer.stdout.is_empty(), "{input:?}");
        let text = String::from_utf8(answer.stderr).unwrap();
        assert_eq!(text.lines().count(), 1, "{input:?}: {text}");
        assert!(
            text.contains("`/goal`") && text.contains("`autonomous-workflow`"),
            "{input:?}: {text}"
        );

        let json = hive(
            home.path(),
            project.path(),
            &[&input[..], &["--output", "json"]].concat(),
        );
        assert_eq!(json.status.code(), Some(2), "{input:?}");
        let value: Value = serde_json::from_slice(&json.stdout).unwrap();
        assert_eq!(value["code"], "hive.loop-removed", "{input:?}");
        assert_eq!(value["exit_code"], 2);
        assert_eq!(value["changed_paths"], serde_json::json!([]));
    }
    assert_eq!(before, (tree(home.path()), tree(project.path())));
}

/// The commands that used to read a loop, and the automatic cleanup, leave the records alone.
#[test]
fn other_commands_leave_old_loop_records_alone() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    old_project(project.path());
    std::fs::create_dir_all(home.path().join(".hive")).unwrap();
    let target = project.path().to_str().unwrap();
    let user_root = home.path().to_str().unwrap();
    let records = || {
        [".hive/loops", ".hive/runs/run-1/graph"].map(|folder| tree(&project.path().join(folder)))
    };
    let before = records();
    for arguments in [
        &["overclock", "status", "--target", target][..],
        &["overclock", "on", "--task", "site", "--target", target],
        &["session", "slot", "status", "--target", target],
        &["storage", "--user-root", user_root],
        &["prune", "--confirm", "--user-root", user_root],
        &["run", "closure", "--target", target, "--run", "run-1"],
        &["roster", "check", "--target", target],
    ] {
        hive(home.path(), project.path(), arguments);
        assert_eq!(before, records(), "{arguments:?}");
    }
    let roster = std::fs::read_to_string(project.path().join(".hive/roster.toml")).unwrap();
    assert_eq!(roster, "[providers.codex]\nautonomous_loop = \"deny\"\n");
}
