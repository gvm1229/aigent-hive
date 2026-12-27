//! OV170-392: files the user puts in Hive's plugin folders. An update finishes by itself, a
//! removal keeps them, and a preview says what the apply will do.
use super::uninstall_repair::{
    app_copy, assert_removed, everything, holds, installed, uninstall, NOTES,
};
use super::*;

const OPERATIONS: [UserOperation; 2] = [UserOperation::Install, UserOperation::Update];

fn run(
    home: &Path,
    operation: UserOperation,
    hosts: &[UserHost],
    mode: UserMode,
    runner: &EveryHostRunner,
) -> ActionResult {
    let command = UserCommandArguments {
        hosts: hosts.to_vec(),
        mode,
        user_root: home.canonicalize().expect("canonical root"),
    };
    execute_command(operation, &command, runner)
}

fn note(path: &Path) {
    fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    fs::write(path, NOTES).expect("file of the user");
}

/// One host alone, and all of them together.
fn host_sets() -> Vec<Vec<UserHost>> {
    let mut sets = EVERY_HOST.map(|host| vec![host]).to_vec();
    sets.push(EVERY_HOST.to_vec());
    sets
}

fn marketplace(host: UserHost, relative: &str) -> String {
    format!(".hive/marketplaces/{}/{relative}", host.as_str())
}

/// The files the user added to the folders of Antigravity, one by one and together, never stop an
/// install or an update. They are moved unread, and the result says where.
#[test]
fn an_update_moves_what_the_user_added_to_the_folders_of_antigravity() {
    let host = UserHost::Antigravity;
    let loaded = |path: &str| format!("{ANTIGRAVITY_STAGE_RELATIVE}/{path}");
    let every = [
        loaded("my-notes.txt"),
        loaded("mine/deep/Cargo.lock"),
        loaded("skills/product-update/extra.md"),
        plugin_file(host, "skills/mine/SKILL.md"),
    ];
    let mut cases = every
        .iter()
        .map(|path| vec![path.clone()])
        .collect::<Vec<_>>();
    cases.push(every.to_vec());
    for operation in OPERATIONS {
        for files in &cases {
            let hosts = if files.len() == 1 {
                if operation == UserOperation::Install {
                    continue;
                }
                vec![host]
            } else {
                EVERY_HOST.to_vec()
            };
            let context = format!("{files:?} {hosts:?}");
            let (temporary, runner) = installed(&hosts);
            let home = temporary.path();
            for file in files {
                note(&home.join(file));
            }
            let edited = append(
                &home.join(ANTIGRAVITY_STAGE_RELATIVE).join(PRODUCT_UPDATE),
                "my line",
            );
            let before = everything(home);
            let preview = run(home, operation, &hosts, UserMode::DryRun, &runner);
            assert_eq!(preview.exit_code, 0, "{context}: {}", preview.message);
            assert_eq!(everything(home), before, "{context}");
            assert!(
                preview.message.contains(ANTIGRAVITY_STAGE_RELATIVE)
                    || preview.message.contains(ANTIGRAVITY_SOURCE_RELATIVE),
                "{context}: {}",
                preview.message
            );

            let applied = run(home, operation, &hosts, UserMode::Apply, &runner);
            assert_eq!(applied.exit_code, 0, "{context}: {}", applied.message);
            assert!(applied.message.contains(".hive/quarantine/"), "{context}");
            let data = applied.data.expect("data");
            let moved = data["plugin_folder_recovery"]
                .as_array()
                .expect("moved items")
                .iter()
                .flat_map(|entry| entry["added"]["moved"].as_array().expect("list"))
                .collect::<Vec<_>>();
            assert_eq!(moved.len(), files.len(), "{context}: {data}");
            for item in moved {
                let from = item["path"].as_str().expect("path");
                let to = home.join(item["moved_to"].as_str().expect("place"));
                let file = files
                    .iter()
                    .find(|file| Path::new(file).starts_with(from))
                    .unwrap_or_else(|| panic!("{context}: {from}"));
                let rest = file[from.len()..].trim_start_matches('/');
                let kept = if rest.is_empty() { to } else { to.join(rest) };
                assert_eq!(fs::read(kept).expect("kept file"), NOTES, "{context}");
                assert!(!home.join(file).exists(), "{context}");
            }
            for place in [app_copy(home, host), home.join(plugin_file(host, ""))] {
                let now = fs::read(place.join(PRODUCT_UPDATE)).expect("edited Skill");
                assert_eq!(now, edited, "{context}");
            }
            let again = run(home, operation, &hosts, UserMode::Apply, &runner);
            assert_eq!(again.exit_code, 0, "{context}: {}", again.message);
            let data = again.data.expect("data");
            assert!(data.get("plugin_folder_recovery").is_none(), "{data}");
        }
    }
}

/// Other shapes in the copy Antigravity loads. A link is moved itself and its target stays.
#[test]
fn an_update_finishes_whatever_sits_in_the_copy_antigravity_loads() {
    let host = UserHost::Antigravity;
    for case in [
        "added-link",
        "link",
        "folder",
        "file",
        "empty",
        "huge",
        "manifest",
        "manifest-folder",
    ] {
        let (temporary, runner) = installed(&[host]);
        let home = temporary.path();
        let foreign = tempdir().expect("foreign folder");
        note(&foreign.path().join("notes.txt"));
        let clean = everything(home);
        let copy = home.join(ANTIGRAVITY_STAGE_RELATIVE);
        let skill = copy.join(PRODUCT_UPDATE);
        let manifest = copy.join("plugin.json");
        // `mklink` takes no path with "/".
        let link = |path: &Path| {
            crate::test_directory_link(foreign.path(), &path.components().collect::<PathBuf>());
        };
        match case {
            "added-link" => link(&copy.join("linked")),
            "link" => {
                fs::remove_file(&skill).expect("remove");
                link(&skill);
            }
            "folder" => {
                fs::remove_file(&skill).expect("remove");
                note(&skill.join("notes.txt"));
            }
            "file" => {
                fs::remove_dir_all(copy.join("skills")).expect("remove");
                note(&copy.join("skills"));
            }
            "empty" => fs::create_dir_all(copy.join("empty/deep")).expect("folder"),
            "huge" => {
                let huge = fs::File::create(copy.join("huge.bin")).expect("huge file");
                huge.set_len(MAX_USER_FILE_BYTES + 1).expect("size");
            }
            "manifest" => fs::remove_file(&manifest).expect("remove"),
            _ => {
                fs::remove_file(&manifest).expect("remove");
                note(&manifest.join("notes.txt"));
            }
        }
        let preview = run(
            home,
            UserOperation::Update,
            &[host],
            UserMode::DryRun,
            &runner,
        );
        assert_eq!(preview.exit_code, 0, "{case}: {}", preview.message);
        let applied = run(
            home,
            UserOperation::Update,
            &[host],
            UserMode::Apply,
            &runner,
        );
        assert_eq!(applied.exit_code, 0, "{case}: {}", applied.message);
        let named = applied
            .data
            .expect("data")
            .get("plugin_folder_recovery")
            .is_some();
        assert_eq!(named, !matches!(case, "empty" | "manifest"), "{case}");
        let now = everything(home);
        for (path, bytes) in clean
            .iter()
            .filter(|(path, _)| path.starts_with(ANTIGRAVITY_STAGE_RELATIVE))
        {
            assert_eq!(now.get(path), Some(bytes), "{case}: {path}");
        }
        if matches!(case, "folder" | "file" | "manifest-folder") {
            assert!(holds(&now, ".hive/quarantine/", NOTES), "{case}");
        }
        let target = fs::read(foreign.path().join("notes.txt"));
        assert_eq!(target.expect("foreign file"), NOTES, "{case}");
    }
}

/// Codex and Claude Code do not mind an added file, so an update leaves it where it is.
#[test]
fn an_update_leaves_added_files_of_the_other_hosts_in_place() {
    let hosts = [UserHost::Codex, UserHost::Claude];
    let (temporary, runner) = installed(&hosts);
    let home = temporary.path();
    let files = hosts.map(|host| home.join(plugin_file(host, "mine/notes.txt")));
    for file in &files {
        note(file);
    }
    for mode in [UserMode::DryRun, UserMode::Apply] {
        let result = run(home, UserOperation::Update, &hosts, mode, &runner);
        assert_eq!(result.exit_code, 0, "{}", result.message);
    }
    for file in &files {
        assert_eq!(fs::read(file).expect("file of the user"), NOTES);
    }
}

/// Without an install record of Hive the folder may be somebody else's plugin.
#[test]
fn a_first_install_never_moves_a_plugin_folder_that_was_there() {
    let host = UserHost::Antigravity;
    let temporary = tempdir().expect("tempdir");
    let home = temporary.path();
    write_operational_setup(home, &["antigravity"]);
    let file = home.join(ANTIGRAVITY_STAGE_RELATIVE).join("notes.txt");
    note(&file);
    let runner = EveryHostRunner::new(home);
    let result = run(
        home,
        UserOperation::Install,
        &[host],
        UserMode::Apply,
        &runner,
    );
    assert_eq!(result.exit_code, 3, "{}", result.message);
    assert_eq!(fs::read(file).expect("foreign file"), NOTES);
}

/// The removal deletes Hive's plugin folders and its safety backup leaves them out, so whatever
/// the user added there moves away first. The record is intact.
#[test]
fn uninstall_keeps_what_the_user_added_to_hives_plugin_folders() {
    let mut lost = Vec::new();
    for hosts in host_sets() {
        let context = format!("{hosts:?}");
        let (temporary, runner) = installed(&hosts);
        let home = temporary.path();
        let mut files = vec![
            ".hive/marketplaces/beside.txt".to_owned(),
            ".hive/plugins/mine/notes.txt".to_owned(),
        ];
        for host in &hosts {
            files.push(marketplace(*host, "my-notes.txt"));
            files.push(plugin_file(*host, "mine/Cargo.lock"));
            files.push(plugin_file(*host, "skills/product-update/extra.md"));
        }
        for (index, file) in files.iter().enumerate() {
            note(&home.join(file));
            fs::write(home.join(file), format!("mine {index}\n")).expect("own bytes");
        }
        let before = everything(home);
        let preview = uninstall::run_for_test(home, "--dry-run", &runner)
            .unwrap_or_else(|error| panic!("{context}: {}", error.message()));
        assert_eq!(everything(home), before, "{context}");
        let result = uninstall(home, &runner);
        assert_removed(home, &hosts, &result, &context);
        let now = everything(home);
        for (index, file) in files.iter().enumerate() {
            let kept = now
                .iter()
                .find(|(_, bytes)| **bytes == format!("mine {index}\n").into_bytes());
            let Some((path, _)) = kept else {
                lost.push(file.clone());
                continue;
            };
            assert!(path.starts_with(".hive/quarantine/"), "{context}: {path}");
            assert!(path.ends_with(file.as_str()), "{context}: {path}");
        }
        if !lost.is_empty() {
            continue;
        }
        let plan = &preview.data.as_ref().expect("data")["preview"];
        let repairs = plan["repairs"].as_array().expect("repairs");
        let listed = repairs
            .iter()
            .flat_map(|repair| repair["moved"].as_array().expect("moved"))
            .map(|path| path.as_str().expect("path"))
            .collect::<Vec<_>>();
        for file in &files {
            assert!(
                listed.iter().any(|item| Path::new(file).starts_with(item)),
                "{context}: {file} in {listed:?}"
            );
            assert!(plan["entries"].get(file).is_none(), "{context}: {file}");
        }
        assert!(result.message.contains(".hive/quarantine/"), "{context}");
        let report = &result.data.as_ref().expect("data")["record_recovery"];
        for entry in report.as_array().expect("report") {
            assert_eq!(entry["reason"], "added-files", "{context}: {entry}");
            let folder = entry["quarantine"].as_str().expect("folder");
            assert!(home.join(folder).is_dir(), "{context}: {entry}");
        }
        // Nothing of Hive itself was wrong.
        for text in ["바로잡음", "was repaired"] {
            assert!(!result.message.contains(text), "{}", result.message);
        }
    }
    assert!(lost.is_empty(), "deleted without a copy: {lost:#?}");
}

/// The same when no app has Hive any more, and without any app program.
#[test]
fn uninstall_keeps_added_files_when_no_host_is_left() {
    let temporary = tempdir().expect("tempdir");
    let home = temporary.path();
    write_operational_setup(home, &["codex"]);
    note(&home.join(".hive/marketplaces/old/notes.txt"));
    let runner = EveryHostRunner::new(home);
    let result = uninstall(home, &runner);
    assert_removed(home, &[], &result, "no host");
    assert!(holds(&everything(home), ".hive/quarantine/", NOTES));
}

/// An apply settles these first, so the preview says so instead of refusing.
#[test]
fn a_preview_does_not_refuse_a_change_in_hives_plugin_folder() {
    for case in ["edited", "deleted", "folder"] {
        for operation in OPERATIONS {
            for hosts in host_sets() {
                if operation == UserOperation::Install && hosts.len() == 1 {
                    continue;
                }
                let context = format!("{case} {hosts:?}");
                let (temporary, runner) = installed(&hosts);
                let home = temporary.path();
                let files = hosts
                    .iter()
                    .map(|host| plugin_file(*host, PRODUCT_UPDATE))
                    .collect::<Vec<_>>();
                let mut expected = Vec::new();
                for file in &files {
                    let path = home.join(file);
                    let shipped = fs::read(&path).expect("Hive's file");
                    expected.push(match case {
                        "edited" => append(&path, "my line"),
                        "deleted" => {
                            fs::remove_file(&path).expect("remove");
                            shipped
                        }
                        _ => {
                            fs::remove_file(&path).expect("remove");
                            note(&path.join("notes.txt"));
                            shipped
                        }
                    });
                }
                let before = everything(home);
                let preview = run(home, operation, &hosts, UserMode::DryRun, &runner);
                assert_eq!(preview.exit_code, 0, "{context}: {}", preview.message);
                assert_eq!(everything(home), before, "{context}");
                for file in &files {
                    assert!(
                        preview.message.contains(file.as_str()),
                        "{context}: {}",
                        preview.message
                    );
                }
                if let [_] = hosts.as_slice() {
                    assert_eq!(
                        preview.code, "hive.user-install-dry-run-plugin-files-planned",
                        "{context}"
                    );
                }
                let applied = run(home, operation, &hosts, UserMode::Apply, &runner);
                assert_eq!(applied.exit_code, 0, "{context}: {}", applied.message);
                for (file, bytes) in files.iter().zip(&expected) {
                    let now = fs::read(home.join(file)).expect("file");
                    assert_eq!(&now, bytes, "{context}");
                }
                let preview = run(home, operation, &hosts, UserMode::DryRun, &runner);
                assert_eq!(preview.exit_code, 0, "{context}: {}", preview.message);
                assert!(!preview.message.contains("first"), "{}", preview.message);
            }
        }
    }
}
