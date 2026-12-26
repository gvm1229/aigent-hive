//! OV170-357: a file the user made where this Hive ships a new one never stops an update. It is
//! saved and waits to be merged, and Hive's file is installed.
use super::*;

/// Every host gets this file, and no release before 0.17.0 had it.
const NEW: &str = "docs/migrations/0.17.0.md";

fn saved(home: &Path, bytes: &[u8]) -> Vec<u8> {
    let copy = user_edits::copy_path(NEW, &sha256_digest(bytes));
    fs::read(home.join(copy)).expect("saved copy")
}

fn listed(home: &Path) -> Option<serde_json::Value> {
    user_edits::report(&open_user_root(home).expect("root"))
}

fn update(home: &Path, host: UserHost, mode: UserMode) -> ActionResult {
    let arguments = args(home, host, mode);
    match host {
        UserHost::Antigravity => execute(
            UserOperation::Update,
            &arguments,
            &AntigravityRunner::new(home),
        ),
        _ => execute(
            UserOperation::Update,
            &arguments,
            &StatefulHostRunner::new(home, HostSabotage::None),
        ),
    }
    .unwrap_or_else(|error| panic!("{host:?} {mode:?}: {}", error.message()))
}

#[test]
fn an_update_saves_the_users_own_file_and_installs_the_new_one() {
    let clean = installed_0_16_1_everywhere();
    update_every_host(clean.path());
    let temporary = installed_0_16_1_everywhere();
    let home = temporary.path();
    for host in EVERY_HOST {
        let path = home.join(plugin_file(host, NEW));
        assert!(!path.exists(), "0.16.1 has no such file");
        fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        fs::write(&path, format!("mine {host:?}\n")).expect("own file");
        let planned = update(home, host, UserMode::DryRun);
        assert_eq!(planned.code, "hive.user-install-dry-run-own-files-planned");
        assert!(path.exists(), "a dry run changes nothing");
    }
    for _ in 0..2 {
        update_every_host(home);
        for host in EVERY_HOST {
            let mine = format!("mine {host:?}\n").into_bytes();
            let shipped = fs::read(clean.path().join(plugin_file(host, NEW))).expect("shipped");
            assert_eq!(
                fs::read(home.join(plugin_file(host, NEW))).expect("installed"),
                shipped
            );
            assert_eq!(saved(home, &mine), mine);
        }
        let report = listed(home).expect("waiting");
        assert_eq!(
            (&report["count"], &report["own_files"]),
            (&json!(3), &json!(3))
        );
        let text = user_edits::sentence(&report, false);
        assert!(text.starts_with("Files you made"), "{text}");
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
    }

    // A later change of Hive's file is an ordinary edit, and the first file still waits.
    let path = home.join(plugin_file(UserHost::Claude, NEW));
    let edited = append(&path, "my line");
    let root = open_user_root(home).expect("root");
    user_edits::settle(home, &root).expect("settle the edit");
    update_every_host(home);
    assert_eq!(fs::read(&path).expect("edited"), edited);
    let report = listed(home).expect("both wait");
    assert_eq!(
        (&report["count"], &report["own_files"]),
        (&json!(3), &json!(2))
    );
}

#[test]
fn a_file_that_already_holds_the_new_content_is_simply_taken_over() {
    let clean = installed_0_16_1_everywhere();
    update_every_host(clean.path());
    let temporary = installed_0_16_1_everywhere();
    let home = temporary.path();
    let relative = plugin_file(UserHost::Claude, NEW);
    let path = home.join(&relative);
    fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    fs::copy(clean.path().join(&relative), &path).expect("same content");
    update(home, UserHost::Claude, UserMode::Apply);
    assert_eq!(listed(home), None);
}

/// The agent merges the user's file like any other change, or takes Hive's.
#[test]
fn the_users_own_file_can_be_merged() {
    use user_edits::repair;
    let temporary = installed_0_16_1_everywhere();
    let home = temporary.path();
    let relative = plugin_file(UserHost::Claude, NEW);
    let path = home.join(&relative);
    fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    fs::write(&path, b"mine\n").expect("own file");
    update_every_host(home);
    let inspection = repair::inspect(home).expect("inspect");
    let needed = repair::materials(&inspection).expect("materials");
    let data = needed.data.expect("data");
    assert_eq!(data["files"][0]["path"], relative);
    assert!(data["files"][0]["before"].is_null());
    let merged = format!("{}\nmine\n", fs::read_to_string(&path).expect("installed"));
    let decisions = serde_json::from_value(json!({
        "repair_id": data["repair_id"],
        "files": [{"path": relative, "take": "merged", "content": merged}],
    }))
    .expect("decisions");
    let done = repair::finish(&inspection, decisions, &|_, host| {
        assert_eq!(host, UserHost::Claude);
        update(home, host, UserMode::Apply);
        Ok(())
    })
    .expect("finish");
    assert_eq!(done.exit_code, 0, "{}", done.message);
    assert_eq!(fs::read_to_string(&path).expect("merged"), merged);
    assert_eq!(listed(home), None);
}

/// The setup result keeps the installer's own classification, and with it the help section.
#[test]
fn a_conflict_stays_a_conflict() {
    let conflict = HostFailure::from(InstallError::Conflict("a".into()));
    let checked = HostFailure::from(InstallError::Verification("b".into()));
    assert_eq!((conflict.conflict, &*conflict), (true, "a"));
    assert_eq!((checked.conflict, &*checked), (false, "b"));
}
