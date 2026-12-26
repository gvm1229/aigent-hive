//! OV170-324: one `hive uninstall` finishes over a damaged install record and an interrupted
//! install, and deletes only what is proven to be Hive's.
use super::*;

const NOTES: &[u8] = b"my notes\n";
const BEFORE: &[u8] = b"My own rules.\r\n";
const AFTER: &[u8] = b"More of mine, no newline at the end";

/// Cut off, empty, another schema, one wrong digest, gone, and a write that was cut off.
const EVERY_DAMAGE: [&str; 6] = [
    "cut",
    "empty",
    "schema",
    "digest",
    "missing",
    "unfinished-write",
];

fn damage_record(home: &Path, host: UserHost, damage: &str) {
    let record = record_path(home, host);
    match damage {
        "empty" => fs::write(&record, b"").expect("empty record"),
        "folder" => {
            fs::remove_file(&record).expect("record");
            fs::create_dir(&record).expect("folder in its place");
        }
        "unfinished-write" => {
            let relative = format!(".hive/install/{}.json", host.as_str());
            let claim = home
                .join(".hive/install")
                .join(claim_name(Path::new(&relative)));
            fs::create_dir(&claim).expect("claim");
            fs::rename(&record, claim.join("claimed.bin")).expect("claimed record");
        }
        _ => break_record(home, host, damage),
    }
}

fn guidance_file(home: &Path, host: UserHost) -> PathBuf {
    home.join(match host {
        UserHost::Codex => ".codex/AGENTS.md",
        UserHost::Claude => ".claude/CLAUDE.md",
        UserHost::Antigravity => ".gemini/GEMINI.md",
    })
}

/// Installs the hosts into a home whose guidance files hold the user's own text.
fn installed(hosts: &[UserHost]) -> (tempfile::TempDir, EveryHostRunner) {
    let temporary = tempdir().expect("tempdir");
    let home = temporary.path();
    let names = hosts.iter().map(|host| host.as_str()).collect::<Vec<_>>();
    write_operational_setup(home, &names);
    for host in hosts {
        let guidance = guidance_file(home, *host);
        fs::create_dir_all(guidance.parent().expect("parent")).expect("host folder");
        fs::write(&guidance, BEFORE).expect("user text");
    }
    let runner = EveryHostRunner::new(home);
    let result = apply_to(home, UserOperation::Install, hosts, &runner);
    assert_eq!(result.exit_code, 0, "{}", result.message);
    // The real apps load a copy of their own, made before the user changes the plugin folder.
    for host in hosts.iter().filter(|host| CACHE_HOSTS.contains(host)) {
        host_copies_plugin(home, *host, env!("CARGO_PKG_VERSION"));
    }
    for host in hosts {
        let guidance = guidance_file(home, *host);
        let text = [fs::read(&guidance).expect("guidance"), AFTER.to_vec()].concat();
        fs::write(&guidance, text).expect("user text after the block");
    }
    (temporary, runner)
}

fn everything(home: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    files_below(home, home, &mut files);
    files
}

fn holds(files: &BTreeMap<String, Vec<u8>>, folder: &str, bytes: &[u8]) -> bool {
    files
        .iter()
        .any(|(path, found)| path.starts_with(folder) && found == bytes)
}

fn uninstall(home: &Path, runner: &impl CommandRunner) -> ActionResult {
    uninstall::run_for_test(home, "--confirm", runner)
        .unwrap_or_else(|error| panic!("uninstall: {}", error.message()))
}

/// Everything of Hive is gone; the program itself has no known owner in a test.
fn assert_removed(home: &Path, hosts: &[UserHost], result: &ActionResult, context: &str) {
    assert_eq!(result.code, "hive.user-uninstall-pending", "{context}");
    let data = result.data.as_ref().expect("data");
    assert_eq!(data["steps"]["files"], "removed", "{context}: {data}");
    assert!(data["diagnostic"].is_null(), "{context}: {data}");
    for folder in [
        ".hive/install",
        ".hive/marketplaces",
        ".hive/install-transactions",
    ] {
        assert!(!home.join(folder).exists(), "{context}: {folder}");
    }
    assert!(
        !home.join(ANTIGRAVITY_STAGE_RELATIVE).exists(),
        "{context}: host copy"
    );
    for host in hosts {
        let text = fs::read(guidance_file(home, *host)).unwrap_or_default();
        assert!(find_all(&text, USER_MARKER_START).is_empty(), "{context}");
    }
}

fn uninstalls_over(hosts: &[UserHost], damages: &[&str]) {
    for damage in damages {
        let (temporary, runner) = installed(hosts);
        let home = temporary.path();
        let edited = hosts
            .iter()
            .map(|host| append(&home.join(plugin_file(*host, PRODUCT_UPDATE)), "my line"))
            .collect::<Vec<_>>();
        for host in hosts {
            let notes = format!(".hive/marketplaces/{}/my-notes.txt", host.as_str());
            fs::write(home.join(notes), NOTES).expect("user file");
            damage_record(home, *host, damage);
        }

        let before = everything(home);
        let preview = uninstall::run_for_test(home, "--dry-run", &runner)
            .unwrap_or_else(|error| panic!("{damage}: {}", error.message()));
        assert_eq!(everything(home), before, "a dry run writes nothing");
        let plan = &preview.data.as_ref().expect("data")["preview"];
        let repairs = plan["repairs"].as_array().expect("planned repairs");
        assert_eq!(repairs.len(), hosts.len(), "{damage}: {repairs:?}");
        for (repair, host) in repairs.iter().zip(hosts) {
            let notes = format!(".hive/marketplaces/{}/my-notes.txt", host.as_str());
            assert_eq!(
                repair["changed"],
                json!([plugin_file(*host, PRODUCT_UPDATE)]),
                "{damage}"
            );
            assert_eq!(repair["moved"], json!([notes]), "{damage}");
            assert!(plan["entries"].get(&notes).is_none(), "{damage}");
        }

        let result = uninstall(home, &runner);
        assert_removed(home, hosts, &result, damage);
        let files = everything(home);
        for (host, bytes) in hosts.iter().zip(&edited) {
            assert_eq!(
                fs::read(guidance_file(home, *host)).expect("user text"),
                [BEFORE, AFTER].concat(),
                "{damage}"
            );
            assert!(holds(&files, user_edits::FOLDER, bytes), "{damage}");
        }
        assert!(holds(&files, ".hive/quarantine/", NOTES), "{damage}");
        assert!(result.message.contains(user_edits::FOLDER), "{damage}");
        let report = &result.data.as_ref().expect("data")["record_recovery"];
        for entry in report.as_array().expect("report") {
            assert_eq!(entry["kept_as_user_changes"]["count"], 1, "{entry}");
            assert_eq!(entry["moved_to_quarantine"]["count"], 1, "{entry}");
            let folder = entry["quarantine"].as_str().expect("folder");
            assert!(home.join(folder).is_dir(), "{entry}");
        }

        // Nothing is left to repair or to remove the second time.
        if *damage == damages[0] {
            let again = uninstall(home, &runner);
            let data = again.data.expect("data");
            assert!(data.get("record_recovery").is_none(), "{data}");
            let now = everything(home);
            let other = files
                .keys()
                .chain(now.keys())
                // Every removal writes its own receipt, monitor stop and safety backup.
                .filter(|path| {
                    ![
                        ".hive/history/",
                        ".hive/runtime/usage-monitor/",
                        "hive-backups/",
                    ]
                    .iter()
                    .any(|own| path.starts_with(own))
                })
                .filter(|path| files.get(*path) != now.get(*path))
                .collect::<BTreeSet<_>>();
            assert_eq!(other, BTreeSet::new(), "{damage}");
        }
    }
}

#[test]
fn uninstall_finishes_over_a_damaged_codex_record() {
    uninstalls_over(&[UserHost::Codex], &EVERY_DAMAGE);
}

#[test]
fn uninstall_finishes_over_a_damaged_claude_record() {
    uninstalls_over(&[UserHost::Claude], &EVERY_DAMAGE);
}

#[test]
fn uninstall_finishes_over_a_damaged_antigravity_record() {
    uninstalls_over(&[UserHost::Antigravity], &EVERY_DAMAGE);
}

#[test]
fn uninstall_finishes_when_every_record_is_damaged() {
    uninstalls_over(&EVERY_HOST, &["folder", "missing"]);
}

/// OV170-360: saving the first host's change also saved the Hive content behind it, and the same
/// content of the next host then passed for a version of the user. Its change was undone and left
/// out of the result. The list shown before the consent and the result name the same files.
#[test]
fn every_host_reports_its_own_change_whatever_the_other_hosts_hold() {
    for text in [
        ["my line"; 3],
        ["codex line", "claude line", "antigravity line"],
    ] {
        for (damage, install) in [("cut", false), ("missing", false), ("cut", true)] {
            let (temporary, runner) = installed(&EVERY_HOST);
            let home = temporary.path();
            let mut edited = Vec::new();
            for (host, line) in EVERY_HOST.into_iter().zip(text) {
                edited.push(append(&home.join(plugin_file(host, PRODUCT_UPDATE)), line));
                damage_record(home, host, damage);
            }
            if install {
                let root = open_user_root(home).expect("root");
                user_edits::settle(home, &root).expect("settle");
                for (host, bytes) in EVERY_HOST.into_iter().zip(&edited) {
                    let now = fs::read(home.join(plugin_file(host, PRODUCT_UPDATE)));
                    assert_eq!(&now.expect("file"), bytes, "{}", host.as_str());
                }
                continue;
            }
            let shown = uninstall::run_for_test(home, "--dry-run", &runner).expect("preview");
            let shown = shown.data.expect("data")["preview"]["repairs"].clone();
            let result = uninstall(home, &runner);
            let count = ["3개의 사본", "Copies of 3 files"];
            let named = count.iter().any(|count| result.message.contains(count));
            assert!(named, "{}", result.message);
            let done = result.data.expect("data")["record_recovery"].clone();
            for (index, host) in EVERY_HOST.into_iter().enumerate() {
                let file = json!([plugin_file(host, PRODUCT_UPDATE)]);
                assert_eq!(shown[index]["changed"], file, "{damage}: {shown}");
                let kept = &done[index]["kept_as_user_changes"];
                assert_eq!(
                    kept,
                    &json!({"count": 1, "files": file}),
                    "{damage}: {done}"
                );
                assert!(holds(&everything(home), user_edits::FOLDER, &edited[index]));
            }
        }
    }
}

/// Files of the user in the folders of Antigravity survive, although its own command deletes
/// the copy it loads.
#[test]
fn uninstall_keeps_the_users_files_in_the_antigravity_copy() {
    let hosts = [UserHost::Antigravity];
    let (temporary, runner) = installed(&hosts);
    let home = temporary.path();
    let stage = home.join(ANTIGRAVITY_STAGE_RELATIVE);
    let edited = append(&stage.join(PRODUCT_UPDATE), "changed only in the copy");
    fs::write(stage.join("my-notes.txt"), NOTES).expect("user file");
    let skill = home.join(".gemini/config/skills/mine/SKILL.md");
    fs::create_dir_all(skill.parent().expect("parent")).expect("own Skill");
    fs::write(&skill, NOTES).expect("own Skill");
    damage_record(home, UserHost::Antigravity, "cut");
    let result = uninstall(home, &runner);
    assert_removed(home, &hosts, &result, "copy");
    let files = everything(home);
    assert!(holds(&files, user_edits::FOLDER, &edited));
    assert!(holds(&files, ".hive/quarantine/", NOTES));
    assert_eq!(fs::read(skill).expect("own Skill"), NOTES);
}

/// Bytes nobody can prove, no plugin left and no record: nothing is taken for Hive's.
#[test]
fn uninstall_moves_leftovers_nobody_can_name() {
    for host in EVERY_HOST {
        let (temporary, runner) = installed(&[host]);
        let home = temporary.path();
        let source = home.join(host_uninstall_root(host));
        fs::remove_dir_all(&source).expect("plugin folder");
        fs::create_dir_all(&source).expect("plugin folder");
        fs::write(source.join("mine.bin"), NOTES).expect("user file");
        damage_record(home, host, "missing");
        let result = uninstall(home, &runner);
        assert_removed(home, &[host], &result, host.as_str());
        assert!(holds(&everything(home), ".hive/quarantine/", NOTES));
    }
}

/// A replacement without a journal, in the folder of each host.
#[test]
fn uninstall_ends_an_interrupted_replacement() {
    for host in EVERY_HOST {
        for lost_backups in [false, true] {
            let (temporary, runner) = installed(&[host]);
            let home = temporary.path();
            let path = plugin_file(host, PRODUCT_UPDATE);
            let file = home.join(&path);
            let claim = file.with_file_name(claim_name(Path::new(&path)));
            fs::create_dir(&claim).expect("claim");
            fs::copy(&file, claim.join("replacement.bin")).expect("replacement");
            fs::rename(&file, claim.join("claimed.bin")).expect("claimed file");
            if lost_backups {
                fs::remove_dir_all(home.join(".hive/backups/user-install")).expect("backups");
            }
            let before = everything(home);
            let preview = uninstall::run_for_test(home, "--dry-run", &runner).expect("preview");
            assert_eq!(everything(home), before);
            let repair = &preview.data.expect("data")["preview"]["repairs"][0];
            assert_eq!(repair["reason"], "interrupted-install", "{repair}");
            assert_eq!(repair["moved"], json!([]), "{repair}");
            let result = uninstall(home, &runner);
            assert_removed(home, &[host], &result, host.as_str());
            assert!(!home.join(user_edits::FOLDER).exists());
            assert!(!home.join(".hive/quarantine").exists());
        }
    }
}

/// An update from 0.16.1 dies at each file operation, with and without its journal afterwards.
fn uninstalls_after_a_killed_update(kind: usize, journal: &str) {
    let clean = cleanly_updated();
    let path = &swapped_paths(clean.path())[kind];
    for stop in 1.. {
        let temporary = installed_0_16_1_antigravity();
        let root = temporary.path();
        let runner = AntigravityRunner::new(root);
        if !killed_update(root, &runner, path, stop) {
            assert!(stop > 1, "{path} was never written");
            break;
        }
        let journal_file = root.join(".hive/install-transactions/antigravity.json");
        match journal {
            "lost" => {
                let _ = fs::remove_dir_all(root.join(".hive/install-transactions"));
                let _ = fs::remove_dir_all(root.join(".hive/backups/user-install"));
            }
            "damaged" if journal_file.exists() => {
                fs::write(&journal_file, b"{ cut").expect("damaged journal");
                // The record as well: the open journal must not hide that from the repair.
                let record = record_path(root, UserHost::Antigravity);
                if record.exists() {
                    fs::write(&record, b"{ cut").expect("damaged record");
                }
            }
            _ => {}
        }
        let context = format!("{path} stop {stop}, journal {journal}");
        let result = uninstall::run_for_test(root, "--confirm", &runner)
            .unwrap_or_else(|error| panic!("{context}: {}", error.message()));
        assert_removed(root, &[UserHost::Antigravity], &result, &context);
        let files = everything(root);
        assert!(
            !files
                .keys()
                .any(|path| path.starts_with(user_edits::FOLDER)),
            "{context}: Hive's own files are no change of the user"
        );
    }
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_replacing_a_file() {
    uninstalls_after_a_killed_update(0, "kept");
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_creating_a_file() {
    uninstalls_after_a_killed_update(1, "kept");
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_deleting_a_file() {
    uninstalls_after_a_killed_update(2, "kept");
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_writing_its_record() {
    uninstalls_after_a_killed_update(3, "kept");
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_replacing_a_file_without_a_journal() {
    uninstalls_after_a_killed_update(0, "lost");
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_writing_its_record_without_a_journal() {
    uninstalls_after_a_killed_update(3, "lost");
}

#[test]
fn uninstall_finishes_after_an_update_killed_while_replacing_a_file_with_a_damaged_journal() {
    uninstalls_after_a_killed_update(0, "damaged");
}

/// An install killed while it deleted its journal, its last step, leaves only the journal's claim
/// folder. The preview reads it, and the removal ends that step under the setup lock (OV170-336).
#[test]
fn uninstall_finishes_after_an_install_killed_while_deleting_its_journal() {
    for host in EVERY_HOST {
        let (temporary, runner) = installed(&[host]);
        let home = temporary.path();
        let journal = transaction_journal_relative(host);
        let claim = home.join(journal.with_file_name(claim_name(&journal)));
        fs::create_dir_all(&claim).expect("claim folder");
        fs::write(claim.join("claimed.bin"), b"{}").expect("claimed journal");
        let context = host.as_str();
        let before = everything(home);
        let preview = uninstall::run_for_test(home, "--dry-run", &runner).expect("preview");
        assert_eq!(everything(home), before, "{context}");
        let repairs = &preview.data.expect("data")["preview"]["repairs"];
        assert_eq!(repairs[0]["reason"], "unfinished-install", "{context}");
        let result = uninstall(home, &runner);
        assert_removed(home, &[host], &result, context);
    }
}

/// The record is fine, but the user changed one file and deleted another; or an update set the
/// older copy aside, as on a PC whose host did not answer, and one of its files is missing.
#[test]
fn uninstall_finishes_when_files_differ_from_a_good_record() {
    for host in EVERY_HOST {
        for away in [false, true] {
            let (temporary, runner) = installed(&[host]);
            let home = temporary.path();
            let edited = append(&home.join(plugin_file(host, PRODUCT_UPDATE)), "my line");
            let notes = plugin_file(host, "my-notes.txt");
            fs::write(home.join(&notes), NOTES).expect("user file");
            fs::remove_file(home.join(plugin_file(host, "skills/user-setup/SKILL.md")))
                .expect("deleted file");
            if away {
                let parked = home.join(".hive/install/pending-host-refresh");
                fs::create_dir_all(&parked).expect("parked");
                let source = home.join(format!(
                    ".hive/marketplaces/{}/plugins/aigent-hive",
                    host.as_str()
                ));
                fs::rename(source, parked.join(host.as_str())).expect("set aside");
            }
            let context = format!("{} away {away}", host.as_str());
            let before = everything(home);
            let preview = uninstall::run_for_test(home, "--dry-run", &runner)
                .unwrap_or_else(|error| panic!("{context}: {}", error.message()));
            assert_eq!(everything(home), before, "{context}");
            let plan = &preview.data.expect("data")["preview"];
            let repair = &plan["repairs"][0];
            let reason = if away {
                "set-aside-copy"
            } else {
                "changed-files"
            };
            assert_eq!(repair["reason"], reason, "{context}");
            assert_eq!(
                repair["changed"],
                json!([plugin_file(host, PRODUCT_UPDATE)]),
                "{context}"
            );
            assert_eq!(repair["moved"], json!([notes]), "{context}");
            let entries = plan["entries"].as_object().expect("entries");
            assert!(
                !entries.keys().any(|path| path.ends_with("my-notes.txt")),
                "{context}"
            );
            let result = uninstall(home, &runner);
            assert_removed(home, &[host], &result, &context);
            let files = everything(home);
            assert!(holds(&files, user_edits::FOLDER, &edited), "{context}");
            assert!(holds(&files, ".hive/quarantine/", NOTES), "{context}");
        }
    }
}

/// Without damage nothing about the removal changed: no repair, no quarantine, no new field in
/// the plan, so its digest is computed as before.
#[test]
fn an_ordinary_uninstall_repairs_nothing() {
    let (temporary, runner) = installed(&EVERY_HOST);
    let home = temporary.path();
    let preview = uninstall::run_for_test(home, "--dry-run", &runner).expect("preview");
    let plan = &preview.data.expect("data")["preview"];
    assert!(plan.get("repairs").is_none());
    assert_eq!(plan["hosts"], json!(["codex", "claude", "antigravity"]));
    assert_eq!(plan["native"].as_array().expect("native").len(), 3);
    let result = uninstall(home, &runner);
    assert_removed(home, &EVERY_HOST, &result, "healthy");
    assert!(result.data.expect("data").get("record_recovery").is_none());
    assert!(!home.join(".hive/quarantine").exists());
    assert!(!home.join(user_edits::FOLDER).exists());
    for host in EVERY_HOST {
        assert_eq!(
            fs::read(guidance_file(home, host)).expect("user text"),
            [BEFORE, AFTER].concat()
        );
    }
}

/// A missing host program, or a record of a newer Hive, stops before anything is written.
#[test]
fn uninstall_changes_nothing_when_it_cannot_finish() {
    let hosts = [UserHost::Antigravity];
    let (temporary, runner) = installed(&hosts);
    let home = temporary.path();
    let record = record_path(home, UserHost::Antigravity);
    let good = fs::read(&record).expect("record");
    damage_record(home, UserHost::Antigravity, "cut");
    *runner.antigravity.program_missing.lock().expect("program") = true;
    let before = everything(home);
    assert!(uninstall::run_for_test(home, "--confirm", &runner).is_err());
    assert_eq!(everything(home), before);

    *runner.antigravity.program_missing.lock().expect("program") = false;
    let mut newer: serde_json::Value = serde_json::from_slice(&good).expect("JSON");
    newer["product_version"] = json!("99.0.0");
    newer["schema_version"] = json!(2);
    fs::write(&record, json_line(&newer).expect("JSON")).expect("newer record");
    let before = everything(home);
    assert!(uninstall::run_for_test(home, "--confirm", &runner).is_err());
    assert_eq!(everything(home), before);
}
