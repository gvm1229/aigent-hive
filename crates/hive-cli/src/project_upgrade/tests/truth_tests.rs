//! OV170-407, OV170-408, OV170-409 and OV170-415: a sync and a repair say what really happened, and
//! no project stays stuck.
use super::stall_tests::{assert_not_stalled, managed, settled, written_by, HOSTS};
use super::*;
use repair::{project_stall, StallReason};

const OLDER: &str = "Older sentence.";
const SKILL_OLDER: &str = "description: Older. ";
const MINE: &[u8] = b"\nOur team's own rule.\n";

fn text(root: &Path, path: &str) -> String {
    String::from_utf8(lf_line_ends(fs::read(root.join(path)).unwrap())).unwrap()
}

fn add_line(root: &Path, path: &str) -> Vec<u8> {
    let mut bytes = fs::read(root.join(path)).unwrap();
    bytes.extend_from_slice(MINE);
    fs::write(root.join(path), &bytes).unwrap();
    bytes
}

/// Hive files that still hold the text of the earlier package.
fn older_files(root: &Path) -> Vec<String> {
    let mut paths = managed(root, "directive");
    paths.extend(managed(root, "skill"));
    paths.retain(|path| {
        root.join(path).is_file()
            && (text(root, path).contains(OLDER) || text(root, path).contains(SKILL_OLDER))
    });
    paths
}

/// Kill the upgrade of this project after `written` files; its journal and backups stay.
fn kill_upgrade(root: &Path, written: usize) {
    let cap = target_dir(root);
    let plan = prepare_with_reviewed_skills(&cap, None, None).unwrap();
    STOP_AFTER.with(|stop| stop.set(Some(written)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&cap, &plan)));
    STOP_AFTER.with(|stop| stop.set(None));
    assert!(stopped.is_err());
}

/// A stopped upgrade whose user then edited a file it had written. Returns that file.
fn stopped_and_edited(host: &str) -> (tempfile::TempDir, PathBuf, String) {
    let (keep, root) = settled(host);
    fs::create_dir_all(keep.path().join("home")).unwrap();
    written_by(&root, Some(1));
    kill_upgrade(&root, 4);
    let edited = managed(&root, "directive")
        .into_iter()
        .find(|path| !text(&root, path).contains(OLDER))
        .unwrap();
    add_line(&root, &edited);
    let stall = project_stall(&root).unwrap();
    assert_eq!(stall.reason, StallReason::UserEdited, "{host}");
    assert_eq!(stall.files, std::slice::from_ref(&edited), "{host}");
    (keep, root, edited)
}

/// Run the repair up to its decisions file, which answers every question with `take`.
fn decide(root: &Path, keep: &Path, take: &str) -> PathBuf {
    let needed = repair::execute(root, None, Some(keep.join("home"))).unwrap();
    assert_eq!(needed.code, repair::NEEDED, "{}", needed.message);
    let data = needed.data.unwrap();
    let files: Vec<_> = data["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| json!({"path": file["path"], "take": take}))
        .collect();
    let decisions = keep.join("decisions.json");
    let value = json!({"repair_id": data["repair_id"], "files": files});
    fs::write(&decisions, value.to_string()).unwrap();
    decisions
}

fn finish(root: &Path, keep: &Path, decisions: &Path) -> ProjectResult {
    repair::execute(root, Some(decisions), Some(keep.join("home")))
        .unwrap_or_else(|error| failure(&error))
}

/// OV170-407: the first attempt cannot use the record of a test package once the user takes this
/// Hive's text for one file. The second one reported success and left every other file old.
#[test]
fn a_finished_repair_leaves_no_older_hive_text() {
    for host in HOSTS {
        for take in ["incoming", "current"] {
            let case = format!("{host} {take}");
            let (keep, root, edited) = stopped_and_edited(host);
            let mine = fs::read(root.join(&edited)).unwrap();
            assert!(older_files(&root).len() > 3, "{case}");
            let decisions = decide(&root, keep.path(), take);
            let before = snapshot(&root);
            let done = finish(&root, keep.path(), &decisions);
            assert_eq!(done.code, "hive.project-repaired", "{case}: {done:?}");
            assert_eq!(older_files(&root), Vec::<String>::new(), "{case}");
            assert_eq!(
                fs::read(root.join(&edited)).unwrap() == mine,
                take == "current"
            );
            assert!(sync::check(&root).is_ok(), "{case}");
            // The result names what changed, not only what was asked.
            let after = snapshot(&root);
            for (path, bytes) in &after {
                let path = path.to_string_lossy().replace('\\', "/");
                if path.starts_with(".git/") || path.starts_with(".hive/runtime") {
                    continue;
                }
                let changed = before.get(Path::new(path.as_str())) != Some(bytes);
                if !path.starts_with(".hive/backups") {
                    assert_eq!(done.changed_paths.contains(&path), changed, "{case} {path}");
                }
            }
            commit_all(&root);
            assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
        }
    }
}

/// OV170-407: what such a false success left behind is found by the next sync. Edits stay, and so
/// does one file that a person put back to its older text.
#[test]
fn files_an_earlier_repair_left_behind_come_forward() {
    for host in HOSTS {
        for damaged in [true, false] {
            let case = format!("{host} damaged={damaged}");
            let (_keep, root) = settled(host);
            let directives = managed(&root, "directive");
            unfold_project_settings(&root).unwrap();
            let base = fs::read(root.join(BASE_PATH)).unwrap();
            record_project_settings(&root).unwrap();
            written_by(&root, Some(1));
            let behind = older_files(&root);
            let old: BTreeMap<String, Vec<u8>> = behind
                .iter()
                .map(|path| (path.clone(), fs::read(root.join(path)).unwrap()))
                .collect();
            let reverted = directives[1].clone();
            if !damaged {
                // A real sync, then a person puts one file back.
                sync::sync(&root).unwrap();
                fs::write(root.join(&reverted), &old[&reverted]).unwrap();
            }
            let mine = add_line(&root, &directives[0]);
            // The record of a later package names this Hive's text, and every other text is
            // recorded as an edit.
            unfold_project_settings(&root).unwrap();
            fs::write(root.join(BASE_PATH), &base).unwrap();
            let product = env!("CARGO_PKG_VERSION");
            mark_base_from_package(&root, &format!("{product}-test.2"));
            let ledger = read_base_ledger(&target_dir(&root), None).unwrap().unwrap();
            let overrides = ledger
                .files
                .iter()
                .filter(|file| !is_shared(&file.path) && text(&root, &file.path) != file.content)
                .map(|file| OverrideFile {
                    path: file.path.clone(),
                    base_digest: file.content_digest.clone(),
                    local_digest: sha256_digest(text(&root, &file.path).as_bytes()),
                    omitted_incoming_hunks: 0,
                })
                .collect();
            fs::write(
                root.join(OVERRIDES_PATH),
                render_override_ledger(product, overrides).unwrap(),
            )
            .unwrap();
            record_project_settings(&root).unwrap();
            commit_all(&root);
            assert_not_stalled(&root, &case);

            let synced = sync::sync(&root).unwrap();
            assert_eq!(synced.code, "hive.project-synced", "{case}: {synced:?}");
            assert_eq!(fs::read(root.join(&directives[0])).unwrap(), mine, "{case}");
            let left: Vec<_> = older_files(&root)
                .into_iter()
                .filter(|path| *path != directives[0])
                .collect();
            let brought = synced.data.unwrap()["brought_forward"].clone();
            if damaged {
                assert_eq!(left, Vec::<String>::new(), "{case}");
                assert_eq!(
                    brought.as_array().unwrap().len(),
                    behind.len() - 1,
                    "{case}"
                );
                assert!(synced.message.contains("earlier repair"), "{case}");
            } else {
                assert_eq!(left, [reverted], "{case}: a deliberate revert stays");
                assert_eq!(brought, json!([]), "{case}");
            }
            commit_all(&root);
            assert!(sync::check(&root).is_ok(), "{case}");
            assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
        }
    }
}

/// OV170-408: a Skill this Hive retired and the user edited. The sync ended with a conflict at
/// every session start; now the copy stays and the project moves on.
#[test]
fn an_edited_retired_skill_never_stops_a_sync() {
    for host in HOSTS {
        let (_keep, root) = settled(host);
        let folder = if host == "claude" {
            ".claude"
        } else {
            ".agents"
        };
        let files: Vec<String> = [
            "multi-goal/SKILL.md",
            "run/SKILL.md",
            "team-execution/SKILL.md",
            "usage-guard/SKILL.md",
            "usage-guard/references/control.md",
        ]
        .iter()
        .map(|file| format!("{folder}/skills/{file}"))
        .collect();
        unfold_project_settings(&root).unwrap();
        let base = root.join(BASE_PATH);
        let mut ledger: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
        let entries = ledger["files"].as_array_mut().unwrap();
        for path in &files {
            let name = skill_of(path).unwrap();
            let content = format!("---\nname: {name}\ndescription: former\n---\n");
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), &content).unwrap();
            entries.push(json!({"path": path, "kind": "skill", "content": content,
                "content_digest": sha256_digest(content.as_bytes())}));
        }
        entries.sort_by(|left, right| left["path"].as_str().cmp(&right["path"].as_str()));
        fs::write(&base, serde_json::to_vec(&ledger).unwrap()).unwrap();
        mark_base_from_package(&root, &format!("{}-test.18", env!("CARGO_PKG_VERSION")));
        record_project_settings(&root).unwrap();
        let (untouched, edited) = files.split_first().unwrap();
        let mine: Vec<_> = edited.iter().map(|path| add_line(&root, path)).collect();
        commit_all(&root);

        let synced = sync::sync(&root).unwrap_or_else(|error| panic!("{host}: {error}"));
        assert_eq!(synced.code, "hive.project-synced", "{host}: {synced:?}");
        assert!(!root.join(untouched).exists(), "{host}");
        for (path, bytes) in edited.iter().zip(&mine) {
            assert_eq!(&fs::read(root.join(path)).unwrap(), bytes, "{host} {path}");
            assert!(synced.message.contains(path.as_str()), "{}", synced.message);
        }
        assert_eq!(
            synced.data.unwrap()["kept_retired_files"],
            json!(edited),
            "{host}"
        );
        commit_all(&root);
        assert!(sync::check(&root).is_ok(), "{host}");
        assert_eq!(sync::sync(&root).unwrap().code, "hive.project-sync-current");
    }
}

/// OV170-409: a stopped upgrade names only files that exist.
#[test]
fn a_stopped_project_names_no_file_it_never_had() {
    for host in HOSTS {
        let (_keep, root) = settled(host);
        written_by(&root, Some(1));
        kill_upgrade(&root, 3);
        for folder in [".hive/runtime", ".hive/backups"] {
            let _ = fs::remove_dir_all(root.join(folder));
        }
        let gone = managed(&root, "skill").pop().unwrap();
        fs::remove_file(root.join(&gone)).unwrap();
        let stall = project_stall(&root).unwrap();
        assert!(!stall.files.is_empty(), "{host}");
        for path in &stall.files {
            assert!(root.join(path).is_file(), "{host}: {path}");
        }
        let error = sync::first_run(&root, &root, &root.join("unused"));
        let sync::FirstRun::Failed { reason } = error else {
            panic!("{host}: {error:?}");
        };
        assert!(!reason.contains(&gone), "{host}: {reason}");
    }
}

/// A process killed while it staged a new file left a cut copy that no recovery accepted.
#[test]
fn a_cut_staging_copy_does_not_block_the_recovery() {
    let (_keep, root) = settled("codex");
    written_by(&root, Some(1));
    let before = snapshot(&root);
    kill_upgrade(&root, 1);
    let journal = root.join(JOURNAL_PATH);
    let mut value: UpgradeJournal = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
    let new = "zz-new.md";
    let claim = root.join(claim_directory_path(Path::new(new)).unwrap());
    value.changes.push(JournalChange {
        path: new.to_owned(),
        claim_path: claim_recovery_path(Path::new(new))
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        before_digest: None,
        after_digest: Some(sha256_digest(b"the whole text")),
        backup_path: None,
    });
    value.journal_digest = String::new();
    let value = sign_journal(value).unwrap();
    fs::write(&journal, canonical_json(&value).unwrap()).unwrap();
    fs::create_dir_all(&claim).unwrap();
    fs::write(claim.join("replacement.bin"), b"the wh").unwrap();
    let cap = target_dir(&root);
    recover(&cap).unwrap();
    close_settings(&cap).unwrap();
    assert!(!claim.exists() && !root.join(new).exists());
    for (path, bytes) in &before {
        assert_eq!(
            fs::read(root.join(path)).unwrap(),
            *bytes,
            "{}",
            path.display()
        );
    }

    // The same cut while the journal itself was written: nothing had been applied.
    let claim = root.join(claim_directory_path(Path::new(JOURNAL_PATH)).unwrap());
    fs::create_dir_all(&claim).unwrap();
    fs::write(
        claim.join("replacement.bin"),
        b"{\"backup_root\":\".hive/ba",
    )
    .unwrap();
    recover(&cap).unwrap();
    assert!(!claim.exists());
}

/// OV170-415: the material folder can be in use, because an agent reads it from inside. The repair
/// is finished all the same, and the next command deletes the folder.
#[test]
fn a_material_folder_in_use_does_not_fail_a_finished_repair() {
    use crate::user_setup::InterfaceLanguage::{En, Ko};
    let folder = ".hive/runtime/project-repair";
    for later in ["repair", "sync"] {
        let (keep, root, edited) = stopped_and_edited("claude");
        let mine = fs::read(root.join(&edited)).unwrap();
        let decisions = decide(&root, keep.path(), "current");
        repair::MATERIALS_IN_USE.with(|used| used.set(true));
        let done = finish(&root, keep.path(), &decisions);
        repair::MATERIALS_IN_USE.with(|used| used.set(false));
        assert_eq!(
            (done.exit_code, done.code),
            (0, "hive.project-repaired"),
            "{done:?}"
        );
        assert!(done.message.contains(folder), "{}", done.message);
        assert_eq!(
            done.data.as_ref().unwrap()["leftover_folder"],
            json!(folder)
        );
        assert!(done.changed_paths.contains(&sync::PROJECT_LOCK.to_owned()));
        let value = serde_json::to_value(&done).unwrap();
        for (language, note) in [(Ko, "Hive가 지웁니다"), (En, "Hive deletes it")] {
            let shown = crate::human_output::render(&value, language, "project");
            assert!(shown.contains(folder) && shown.contains(note), "{shown}");
        }
        assert_eq!(fs::read(root.join(&edited)).unwrap(), mine);
        assert!(sync::check(&root).is_ok());
        assert!(root.join(folder).is_dir());

        if later == "repair" {
            let none = repair::execute(&root, None, Some(keep.path().join("home"))).unwrap();
            assert_eq!(none.code, "hive.project-repair-none");
        } else {
            // Also while the files of the repair wait for their commit.
            let waits = sync::sync(&root).unwrap();
            assert_eq!(waits.code, "hive.project-sync-skipped");
        }
        assert!(!root.join(folder).exists(), "{later}");
    }
}

/// Windows: another program has a project file open.
#[cfg(windows)]
mod held {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::time::Duration;

    const READ_ONLY: u32 = 1;

    fn hold(root: &Path, path: &str, share: u32) -> fs::File {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(share)
            .open(root.join(path))
            .unwrap()
    }

    /// OV170-407 and OV170-409: a refusal names the file and the next step and keeps every byte.
    #[test]
    fn a_repair_names_a_held_file_and_changes_nothing() {
        for host in HOSTS {
            let (keep, root, edited) = stopped_and_edited(host);
            let decisions = decide(&root, keep.path(), "incoming");
            let before = snapshot(&root);
            let skill = older_files(&root)
                .into_iter()
                .find(|path| path.ends_with("/SKILL.md"))
                .unwrap();
            for (path, share) in [
                (skill.as_str(), READ_ONLY),
                (skill.as_str(), 0),
                (edited.as_str(), 0),
                (BASE_PATH, READ_ONLY),
                (".hive/setup-answers.yml", 0),
                (JOURNAL_PATH, 0),
            ] {
                let case = format!("{host} {path} {share}");
                let held = hold(&root, path, share);
                let refused = finish(&root, keep.path(), &decisions);
                drop(held);
                assert!(matches!(refused.exit_code, 3 | 4), "{case}: {refused:?}");
                assert_ne!(refused.code, "hive.internal-error", "{case}");
                assert!(refused.message.contains(path), "{case}: {refused:?}");
                assert!(
                    refused.message.contains("open in another program"),
                    "{case}"
                );
                assert!(
                    refused.next_action.unwrap().contains("close the program"),
                    "{case}"
                );
                assert_eq!(snapshot(&root), before, "{case}");
            }
            // The same decisions still fit, and a hold that ends soon is waited out.
            let held = hold(&root, &skill, READ_ONLY);
            let release = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                drop(held);
            });
            let done = finish(&root, keep.path(), &decisions);
            release.join().unwrap();
            assert_eq!(done.code, "hive.project-repaired", "{host}: {done:?}");
            assert_eq!(older_files(&root), Vec::<String>::new(), "{host}");
        }
    }

    /// OV170-409: another program that reads a file for a moment does not end an upgrade.
    #[test]
    fn an_upgrade_waits_for_a_file_that_is_read_for_a_moment() {
        for host in HOSTS {
            let (_keep, root) = settled(host);
            written_by(&root, Some(1));
            let skill = older_files(&root).pop().unwrap();
            let held: Vec<_> = [sync::PROJECT_LOCK, skill.as_str()]
                .iter()
                .map(|path| hold(&root, path, READ_ONLY))
                .collect();
            let release = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                drop(held);
            });
            assert_eq!(upgrade_apply(&root, None), ExitCode::SUCCESS, "{host}");
            release.join().unwrap();
            assert_eq!(older_files(&root), Vec::<String>::new(), "{host}");
        }
    }

    /// A record that is only held started a rebuild that took every Hive file for the user's.
    #[test]
    fn a_held_record_never_starts_a_rebuild() {
        let (keep, root) = settled("codex");
        written_by(&root, Some(1));
        unfold_project_settings(&root).unwrap();
        let before = snapshot(&root);
        let held = hold(&root, BASE_PATH, 0);
        let failed = sync::first_run(&root, keep.path(), &keep.path().join("backups"));
        drop(held);
        let sync::FirstRun::Failed { reason } = failed else {
            panic!("{failed:?}");
        };
        assert!(reason.contains(BASE_PATH), "{reason}");
        assert_eq!(snapshot(&root), before);
    }
}
