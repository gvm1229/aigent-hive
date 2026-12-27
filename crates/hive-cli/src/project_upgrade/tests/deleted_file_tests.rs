//! OV170-364: a Hive file the user deleted stays deleted, and `sync`, `sync --check`,
//! `project upgrade --validate` and `hive doctor` all say so.
use super::stall_tests::{assert_not_stalled, managed, settled, written_by, HOSTS};
use super::*;

const EARLIER: Option<u32> = Some(1);

fn data(result: &ProjectResult) -> &Value {
    result.data.as_ref().unwrap()
}

/// Every command that looks at the project agrees on what is deleted.
fn assert_agree(root: &Path, deleted: &[String], case: &str) {
    let synced = sync::sync(root).unwrap_or_else(|error| panic!("{case}: {error}"));
    assert_eq!(synced.code, "hive.project-sync-current", "{case}");
    assert_eq!(data(&synced)["deleted_files"], json!(deleted), "{case}");
    let checked = sync::check(root).unwrap_or_else(|error| panic!("{case}: {error}"));
    assert_eq!(data(&checked)["deleted_files"], json!(deleted), "{case}");
    for path in deleted {
        assert!(checked.message.contains(path), "{case}: {checked:?}");
        assert!(
            data(&checked)["files"]
                .as_array()
                .unwrap()
                .contains(&json!({"path": path, "state": "user-deleted"})),
            "{case}"
        );
    }
    let cap = target_dir(root);
    let empty = hive_render::skill_delivery::VerifiedPlugins::default();
    let plan = prepare_with_plugin(&cap, &empty).unwrap();
    assert_eq!(plan.changed_paths, Vec::<String>::new(), "{case}");
    assert_eq!(deleted_files(root), deleted, "{case}: hive doctor");
    assert_not_stalled(root, case);
}

fn some_files(root: &Path) -> Vec<String> {
    let mut files = vec![
        managed(root, "directive").remove(0),
        managed(root, "skill")
            .into_iter()
            .find(|path| path.ends_with("/SKILL.md"))
            .unwrap(),
        "AGENTS.md".to_owned(),
    ];
    files.sort();
    files
}

#[test]
fn a_deleted_hive_file_is_no_failure_for_any_command_and_host() {
    for host in HOSTS {
        let (_temporary, root) = settled(host);
        let files = some_files(&root);
        for path in &files {
            fs::remove_file(root.join(path)).unwrap();
        }
        // Before the commit the sync waits, and the check already accepts the deletion.
        assert!(sync::check(&root).is_ok(), "{host}");
        commit_all(&root);
        assert_agree(&root, &files, host);
        for path in &files {
            assert!(!root.join(path).exists(), "{host}: {path}");
        }
    }
}

#[test]
fn a_deleted_hive_file_stays_deleted_across_an_update() {
    for host in HOSTS {
        let (_temporary, root) = settled(host);
        let files = some_files(&root);
        written_by(&root, EARLIER);
        for path in &files {
            fs::remove_file(root.join(path)).unwrap();
        }
        commit_all(&root);
        let synced = sync::sync(&root).unwrap_or_else(|error| panic!("{host}: {error}"));
        assert_eq!(synced.code, "hive.project-synced", "{host}");
        commit_all(&root);
        assert_agree(&root, &files, host);
        for path in &files {
            assert!(!root.join(path).exists(), "{host}: {path}");
        }
    }
}

/// The user took Hive's block out of a file with their own text: the text stays as it is.
#[test]
fn a_removed_hive_block_keeps_the_text_of_the_user() {
    let (_temporary, root) = settled("claude");
    let own = b"# Our rules\n\nOnly ours.\n";
    let files = [".prettierignore", "AGENTS.md"].map(str::to_owned);
    for path in &files {
        fs::write(root.join(path), own).unwrap();
    }
    commit_all(&root);
    assert_agree(&root, &files, "current");
    written_by(&root, EARLIER);
    sync::sync(&root).unwrap();
    commit_all(&root);
    assert_agree(&root, &files, "updated");
    for path in &files {
        assert_eq!(fs::read(root.join(path)).unwrap(), own, "{path}");
    }
}

/// A sync that records an edit names the file to commit that exists, and reports no moved file.
#[test]
fn a_sync_names_only_files_that_exist() {
    let (_temporary, root) = settled("codex");
    let path = managed(&root, "directive").remove(0);
    let mut text = fs::read(root.join(&path)).unwrap();
    text.extend_from_slice(b"\nOur own rule.\n");
    fs::write(root.join(&path), text).unwrap();
    commit_all(&root);
    let synced = sync::sync(&root).unwrap();
    assert!(
        synced.message.contains(".hive/project.lock: commit it"),
        "{synced:?}"
    );
    for word in ["project-overrides.json", "old settings files"] {
        assert!(!synced.message.contains(word), "{synced:?}");
    }
    assert_eq!(data(&synced)["moved_settings"], json!([]));
    assert!(synced
        .changed_paths
        .contains(&sync::PROJECT_LOCK.to_owned()));
    for changed in &synced.changed_paths {
        assert!(root.join(changed).exists(), "{changed}");
    }
    commit_all(&root);
    assert!(sync::check(&root).is_ok());
}

/// Each next step of a failed check, once done, ends in a passing check.
#[test]
fn a_failed_check_names_the_file_and_a_step_that_works() {
    let (_temporary, root) = settled("antigravity");
    let path = managed(&root, "directive").remove(0);
    let mut text = fs::read(root.join(&path)).unwrap();
    text.extend_from_slice(b"\nOur own rule.\n");
    fs::write(root.join(&path), text).unwrap();
    let failed = |root: &Path| sync::check(root).unwrap_err().to_string();

    // A sync would only wait for the commit, so the commit comes first.
    let error = failed(&root);
    assert!(
        error.contains(&format!("commit or undo the changes in {path}, then run")),
        "{error}"
    );
    commit_all(&root);
    let error = failed(&root);
    assert!(
        error.contains("| run `hive project sync --target"),
        "{error}"
    );
    sync::sync(&root).unwrap();
    assert!(sync::check(&root).is_ok());
    commit_all(&root);

    // A deleted project.toml is refused by the sync: only Git has it.
    let settings = fs::read(root.join(sync::PROJECT_TOML)).unwrap();
    fs::remove_file(root.join(sync::PROJECT_TOML)).unwrap();
    let error = failed(&root);
    assert!(
        error.contains("restore .hive/project.toml from Git"),
        "{error}"
    );
    fs::write(root.join(sync::PROJECT_TOML), settings).unwrap();
    assert!(sync::check(&root).is_ok());

    // Outside Git a sync always waits; the upgrade does not.
    fs::remove_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(&path), "Only ours.\n").unwrap();
    let error = failed(&root);
    assert!(error.contains("| run `hive project upgrade"), "{error}");
    assert_eq!(
        format!("{:?}", upgrade_apply(&root, None)),
        format!("{:?}", ExitCode::SUCCESS)
    );
    assert!(sync::check(&root).is_ok());
}

/// The recovery advice runs as printed: the command needs the project.
#[test]
fn the_recovery_advice_names_the_project() {
    let mut failed = failure(&UpdateError::RecoveryRequired("stopped".to_owned()));
    name_target(Path::new("my project"), &mut failed);
    assert_eq!(
        failed.next_action.as_deref(),
        Some("run `hive project upgrade --target \"my project\" --recover`")
    );
}
