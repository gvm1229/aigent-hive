use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, SystemTime},
};

fn old_file(root: &Path, relative: &str, days: u64) -> std::path::PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"x").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(days * 86_400))
        .unwrap();
    path
}

fn run(root: &Path, arguments: &[&str]) -> (bool, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(arguments)
        .arg("--user-root")
        .arg(root)
        .args(["--output", "json"])
        .env("HIVE_FIRST_RUN_MIGRATION", "off")
        .output()
        .unwrap();
    let line = String::from_utf8_lossy(&output.stdout);
    let value = serde_json::from_str(line.lines().last().unwrap_or("null")).unwrap();
    (output.status.success(), value)
}

#[test]
fn an_ordinary_command_removes_leftovers_names_each_one_and_survives_a_cleanup_error() {
    let temporary = tempfile::tempdir().unwrap();
    let root = hive_core::normalize_platform_root(temporary.path());
    let expired = old_file(&root, ".hive/mediation/quarantine/m-0001.result", 10);
    let quarantined = old_file(&root, ".hive/quarantine/old.json", 40);
    let retained = old_file(&root, ".hive/quarantine/recent.json", 3);
    let knowledge = old_file(&root, ".hive/knowledge/Claims/a.md", 400);
    // A file where a cleanup folder is expected: listing it fails, the command must not.
    old_file(&root, ".hive/backups/project-upgrade", 1);

    let target = root.to_str().unwrap();
    let (success, result) = run(&root, &["workspace", "show", "--target", target]);
    assert!(success, "{result}");
    let cleanup = &result["hades_cleanup"];
    let removed: Vec<&str> = cleanup["removed"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(removed.len(), 2, "{cleanup}");
    for path in [&expired, &quarantined] {
        assert!(!path.exists(), "{}", path.display());
    }
    assert!(retained.exists() && knowledge.exists());
    assert_eq!(cleanup["errors"].as_array().unwrap().len(), 1, "{cleanup}");
    let notice = result["notice_markdown"].as_str().unwrap();
    assert!(notice.contains("# Hades "), "{notice}");
    for name in ["m-0001.result", "old.json"] {
        assert!(notice.contains(name), "{name}: {notice}");
    }

    // Nothing left to remove: the next command's result carries no cleanup section.
    let (success, result) = run(&root, &["workspace", "show", "--target", target]);
    assert!(success);
    assert!(
        result["hades_cleanup"]["removed"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{result}"
    );

    // `hive storage` lists what still waits and when it becomes removable.
    let (success, report) = run(&root, &["storage"]);
    assert!(success);
    let pending = report["data"]["pending"].as_array().unwrap();
    assert!(
        pending.iter().any(
            |item| item["path"].as_str().unwrap().ends_with("recent.json")
                && item["removable_on"].is_string()
        ),
        "{report}"
    );
}
