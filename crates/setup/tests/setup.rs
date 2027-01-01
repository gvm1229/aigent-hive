use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use hive_core::{Settings, Store, project_names, project_root};
use hive_knowledge::Knowledge;
use hive_setup::{
    Computer, Finding, Import, backup, backup_due, backups, behind, check, check_due, clean,
    convert, doctor, install, leftovers, news, restore, uninstall, update,
};
use tempfile::TempDir;

/// Runs `test` on a made-up computer that has the given host folders and `hive` on the PATH.
fn on_computer(hosts: &[&str], test: impl FnOnce(&Computer)) {
    let folder: TempDir = tempfile::tempdir().unwrap();
    let home = folder.path().to_owned();
    for host in hosts {
        fs::create_dir_all(home.join(host)).unwrap();
    }
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("hive"), "").unwrap();
    let variable = |name: &str| (name == "PATH").then(|| OsString::from(&bin));
    test(&Computer {
        hive: home.join(".hive"),
        program: bin.join("hive"),
        windows: false,
        variable: &variable,
        now: 1,
        home: home.clone(),
    });
}

const ALL: [&str; 3] = [".claude", ".codex", ".gemini/config"];

fn problems(computer: &Computer) -> Vec<String> {
    let found = doctor(computer).into_iter();
    found.filter_map(|f| if let Finding::Problem(text) = f { Some(text) } else { None }).collect()
}

/// Every file under the home folder with its content, without backups.
fn snapshot(computer: &Computer) -> BTreeMap<PathBuf, String> {
    fn visit(folder: &Path, found: &mut BTreeMap<PathBuf, String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("hive-backups") {
                continue;
            }
            if path.is_dir() {
                visit(&path, found);
            } else {
                found.insert(path.clone(), fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    visit(&computer.home, &mut found);
    found
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn install_makes_doctor_green_and_uninstall_leaves_nothing() {
    on_computer(&ALL, |computer| {
        write(&computer.home.join(".claude/settings.json"), "{\n  \"model\": \"opus\"\n}\n");
        write(&computer.home.join(".codex/config.toml"), "sandbox_mode = 'danger-full-access'");
        let before = snapshot(computer);
        assert!(!problems(computer).is_empty());
        install(computer).unwrap();
        assert_eq!(problems(computer), [""; 0]);
        let installed = snapshot(computer);
        install(computer).unwrap();
        assert_eq!(snapshot(computer), installed);
        uninstall(computer).unwrap();
        let mut after = snapshot(computer);
        after.retain(|_, text| text != "{}\n");
        assert_eq!(after, before);
    });
}

#[test]
fn one_file_that_cannot_be_read_stops_the_whole_install() {
    on_computer(&ALL, |computer| {
        write(&computer.home.join(".codex/hooks.json"), "// mine\n{}");
        let before = snapshot(computer);
        assert!(install(computer).unwrap_err().contains("hooks.json"));
        assert_eq!(snapshot(computer), before);
    });
}

#[test]
fn a_skill_of_the_same_name_that_is_not_hives_stays_and_the_others_come() {
    on_computer(&[".claude"], |computer| {
        let skills = computer.home.join(".claude/skills");
        let file = skills.join("design-curate/SKILL.md");
        write(&file, "mine");
        install(computer).unwrap();
        assert!(skills.join("wrap-up/SKILL.md").is_file());
        let module = fs::read_to_string(skills.join("hive-screen/hooks/register.js")).unwrap();
        assert!(module.contains("/.hive/bin/hive") && !module.contains("$PROGRAM"));
        let hades = fs::read_to_string(skills.join("hades/SKILL.md")).unwrap();
        assert!(hades.contains("`hive protect`") && hades.contains("hive notice hades"));
        assert!(!skills.join("design-curate/references").exists());
        let notes = doctor(computer).into_iter().filter_map(|finding| match finding {
            Finding::Note(text) => Some(text),
            _ => None,
        });
        assert!(notes.into_iter().any(|note| note.contains("skills named design-curate")));
        uninstall(computer).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
        assert!(!skills.join("wrap-up").exists() && !skills.join("hive-screen").exists());
    });
}

#[test]
fn a_skill_built_on_another_project_brings_its_text_and_licence() {
    on_computer(&[".claude"], |computer| {
        install(computer).unwrap();
        let folder = computer.home.join(".claude/skills/humanize-kor");
        let source = folder.join("references/im-not-ai.md");
        let licence = fs::read_to_string(folder.join("references/im-not-ai.LICENSE")).unwrap();
        assert!(licence.contains("MIT"));
        let text = fs::read_to_string(&source).unwrap();
        fs::write(&source, "changed").unwrap();
        install(computer).unwrap();
        assert_eq!(fs::read_to_string(&source).unwrap(), text);
        write(&folder.join("references/my-notes.md"), "mine");
        uninstall(computer).unwrap();
        assert!(!source.exists());
        assert!(folder.join("references/my-notes.md").is_file());
    });
}

#[test]
fn doctor_names_what_would_keep_hive_from_working() {
    on_computer(&[".claude"], |computer| {
        install(computer).unwrap();
        let file = computer.home.join(".claude/settings.json");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replacen('{', "{\"disableAllHooks\": true,", 1)).unwrap();
        fs::create_dir_all(computer.hive.join("config")).unwrap();
        fs::remove_file(computer.home.join("bin/hive")).unwrap();
        let found = problems(computer).join("\n");
        for part in ["disableAllHooks", "hive-migrate", "PATH"] {
            assert!(found.contains(part), "{part}: {found}");
        }
    });
    on_computer(&[], |computer| assert!(install(computer).is_err()));
}

/// An old install with a block in the user's rule file, and the import file for it.
fn old_hive(computer: &Computer) -> Import {
    let home = &computer.home;
    write(&home.join(".hive/config/user.yml"), "language: ko");
    write(&home.join(".hive/knowledge/Wiki/a.md"), "# 지식");
    write(
        &home.join(".claude/CLAUDE.md"),
        "mine\r\n<!-- old -->\r\nrules\r\n<!-- /old -->\r\nalso mine\r\n",
    );
    fs::create_dir_all(home.join("app")).unwrap();
    let text = "schema = 1\nlanguage = \"ko\"\nknowledge = 'HOME/.hive/knowledge'\n\
        remove = ['HOME/.hive/config', 'HOME/.hive/knowledge']\n\
        [[cut]]\nfile = 'HOME/.claude/CLAUDE.md'\nfrom = '<!-- old -->'\nto = '<!-- /old -->'\n\
        [[commitments]]\nproject = 'HOME/app'\ntext = 'Use tabs'\n";
    Import::parse(&text.replace("HOME", home.to_str().unwrap())).unwrap()
}

#[test]
fn import_moves_the_old_install_to_a_backup_and_keeps_what_matters() {
    on_computer(&[".claude"], |computer| {
        let import = old_hive(computer);
        let before = snapshot(computer);
        assert_eq!(import.plan(computer).unwrap().len(), 6);
        assert_eq!(snapshot(computer), before, "a plan changes nothing");

        let backup = import.apply(computer).unwrap();
        let read = |path: PathBuf| fs::read_to_string(path).unwrap();
        assert_eq!(read(computer.home.join(".claude/CLAUDE.md")), "mine\r\nalso mine\r\n");
        assert_eq!(read(computer.hive.join("knowledge/Wiki/a.md")), "# 지식");
        assert!(!computer.hive.join("config").exists());
        for (path, text) in &before {
            let inside = path.strip_prefix(&computer.home).unwrap();
            if !inside.starts_with("bin") {
                assert_eq!(&read(backup.join(inside)), text);
            }
        }
        assert!(Settings::read(&computer.hive).unwrap().language.is_some());
        let root = project_root(&computer.home.join("app")).unwrap();
        assert_eq!(
            Store::new(&computer.hive, &root).read().unwrap().commitments[0].text,
            "Use tabs"
        );
    });
}

#[test]
fn import_refuses_paths_that_are_not_an_old_hives() {
    on_computer(&ALL, |computer| {
        write(&computer.home.join("Documents/a.txt"), "mine");
        let home = computer.home.to_str().unwrap();
        for path in [
            "",
            "/.claude",
            "/.gemini",
            "/.hive",
            "/Documents/a.txt",
            "/.claude/../Documents",
            "/.hive/projects",
            "/.hive/projects/x",
            "/.hive/settings.toml",
            "/hive-backups/old",
        ] {
            let import = Import::parse(&format!("schema = 1\nremove = ['{home}{path}']")).unwrap();
            assert!(import.apply(computer).is_err(), "{path}");
        }
        assert!(
            Import::parse("schema = 1\nremove = ['.claude/x']").unwrap().plan(computer).is_err()
        );
        assert!(Import::parse("schema = 2").is_err());
        assert!(Import::parse("schema = 1\nother = 1").is_err());
        assert!(!computer.home.join("hive-backups").exists());
    });
}

#[test]
fn import_can_be_run_again() {
    on_computer(&[".claude"], |computer| {
        let import = old_hive(computer);
        import.apply(computer).unwrap();
        let once = snapshot(computer);
        // The knowledge folder now is the new one, which the file still names as old.
        import.apply(computer).unwrap();
        assert_eq!(snapshot(computer), once);
    });
}

/// The names in the backup folder, sorted.
fn kept(computer: &Computer) -> Vec<String> {
    let entries = fs::read_dir(computer.home.join("hive-backups")).unwrap();
    let mut names: Vec<String> =
        entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn backups_hold_the_users_data_and_stay_within_their_limits() {
    on_computer(&[".claude"], |computer| {
        assert!(!backup_due(computer).unwrap());
        assert_eq!(backup(computer).unwrap(), None);

        let note = computer.hive.join("knowledge/a.md");
        write(&note, "first");
        write(&computer.home.join("hive-backups/moved-1-0/only-copy.md"), "old");
        let mut computer = Computer {
            home: computer.home.clone(),
            hive: computer.hive.clone(),
            program: computer.program.clone(),
            now: 1_000_000,
            ..*computer
        };
        assert!(backup_due(&computer).unwrap());
        let folder = backup(&computer).unwrap().unwrap();
        assert_eq!(fs::read_to_string(folder.join(".hive/knowledge/a.md")).unwrap(), "first");
        assert!(!backup_due(&computer).unwrap());

        // The same data again only moves the date.
        computer.now += 100_000;
        assert!(backup_due(&computer).unwrap());
        backup(&computer).unwrap();
        assert_eq!(kept(&computer), ["copy-1100000", "moved-1-0"]);

        for round in 0..15 {
            computer.now += 1;
            write(&note, &format!("round {round}"));
            backup(&computer).unwrap();
        }
        let names = kept(&computer);
        assert_eq!(names.len(), 11, "ten copies and what import moved: {names:?}");
        assert!(
            names.contains(&"copy-1100015".to_owned()) && names.contains(&"moved-1-0".to_owned())
        );

        write(&computer.hive.join("settings.toml"), "schema = 1\nbackup_limit_mb = 1\n");
        write(&note, &"x".repeat(700 * 1024));
        computer.now += 1;
        backup(&computer).unwrap();
        write(&note, &"y".repeat(700 * 1024));
        computer.now += 1;
        backup(&computer).unwrap();
        assert_eq!(kept(&computer), ["copy-1100017", "moved-1-0"]);
    });
}

#[test]
fn install_and_uninstall_copy_everything_first() {
    on_computer(&[".claude"], |computer| {
        write(&computer.hive.join("knowledge/a.md"), "mine");
        write(&computer.home.join(".claude/settings.json"), "{}");
        install(computer).unwrap();
        let first = computer.home.join("hive-backups").join(&kept(computer)[0]);
        assert_eq!(fs::read_to_string(first.join(".claude/settings.json")).unwrap(), "{}");
        assert!(first.join(".hive/knowledge/a.md").exists());
        uninstall(computer).unwrap();
        assert_eq!(kept(computer).len(), 2);
    });
}

#[test]
fn old_facts_become_new_ones_and_the_old_files_go_to_a_backup() {
    on_computer(&[], |computer| {
        let app = computer.home.join("app");
        fs::create_dir_all(&app).unwrap();
        let claims = computer.hive.join("knowledge/Claims");
        let old = |folder: &str, name: &str, head: &str, text: &str| {
            let head = format!("---\nschema_version: 3\nclaim_key: {head}\n---\n\n{text}\n");
            write(&claims.join(folder).join(format!("{name}.md")), &head);
        };
        old("user-root", "a", "Tone.short\nstatus: user-stated", "Answer briefly.");
        old("user-root", "b", "tone.old\nstatus: superseded", "Answer at length.");
        old("user-root", "c", "gone\nlifetime:\n  deprecated:\n    at: x", "Old.");
        old("user-root", "d", "mail\nstatus: observed", "Write to me@mail.com");
        let names = "deploy\nsubject: release/flow\nlifetime:\n  recorded_at: 2026-12-05T17:44:44Z\n  aliases:\n  - 자동 배포\n  - 'auto'";
        old("collection-1", "e", names, "Deploys run alone.");
        old("collection-2", "f", "lost", "Nobody knows where.");
        let projects = format!(
            "collections:\n- collection_id: collection-1\n  local_locator: {}\n",
            app.display()
        );
        assert!(problems(computer).iter().any(|p| p.contains("hive knowledge convert")));
        let done = convert(computer, &projects).unwrap().unwrap();
        assert_eq!((done.kept, done.confidential, done.retired), (4, 1, 2));
        assert_eq!(done.homeless.len(), 1);
        assert!(done.backup.join(".hive/knowledge/Claims/user-root/b.md").is_file());
        assert!(!claims.exists());
        assert!(computer.hive.join("private/global/mail.md").is_file());

        let store = Knowledge::new(&computer.hive, project_names(&project_root(&app).unwrap()));
        let found = store.search("자동 배포", 1, "2027-01-02").unwrap();
        assert_eq!(found[0].key, "deploy");
        assert_eq!(found[0].names, ["자동 배포", "auto", "release flow"]);
        assert_eq!(found[0].added, "2026-12-05");
        assert_eq!(store.facts("2027-01-02").unwrap().len(), 3);
        assert_eq!(convert(computer, "").unwrap(), None);
    });
}

/// The same computer at another time.
fn later<'a>(computer: &Computer<'a>, now: u64) -> Computer<'a> {
    Computer {
        home: computer.home.clone(),
        hive: computer.hive.clone(),
        program: computer.program.clone(),
        now,
        ..*computer
    }
}

#[test]
fn a_restore_brings_everything_back_and_keeps_what_was_there() {
    on_computer(&[".claude"], |computer| {
        let note = computer.hive.join("knowledge/global/a.md");
        let extra = computer.hive.join("knowledge/global/b.md");
        let hooks = computer.home.join(".claude/settings.json");
        write(&note, "first");
        write(&hooks, "{}");
        let first = backup(&later(computer, 100)).unwrap().unwrap();
        let first = first.file_name().unwrap().to_str().unwrap().to_owned();
        write(&note, "second");
        write(&extra, "new");
        write(&hooks, "{\"a\": 1}");

        let (changed, before) = restore(&later(computer, 200), &first, None).unwrap();
        assert_eq!(changed, 2);
        assert_eq!(fs::read_to_string(&note).unwrap(), "first");
        assert!(!extra.exists());
        assert!(fs::read_to_string(&hooks).unwrap().contains('a'), "hooks only when named");
        let before = before.unwrap();
        assert_eq!(fs::read_to_string(before.join(".hive/knowledge/global/b.md")).unwrap(), "new");

        let second = before.file_name().unwrap().to_str().unwrap();
        let only = Path::new(".hive/knowledge/global/b.md");
        restore(&later(computer, 300), second, Some(only)).unwrap();
        assert!(extra.exists());
        assert_eq!(fs::read_to_string(&note).unwrap(), "first");
        for (copy, path) in [("copy-7", None), ("../x", None), (second, Some("../../x"))] {
            assert!(restore(computer, copy, path.map(Path::new)).is_err());
        }
        assert_eq!(backups(computer).unwrap()[0].time, 300);
    });
}

#[test]
fn a_restore_leaves_alone_what_the_copy_does_not_hold() {
    on_computer(&[], |computer| {
        let secret = computer.hive.join("private/global/phone.md");
        write(&secret, "mine");
        write(&computer.hive.join("knowledge/global/a.md"), "first");
        let mut settings = Settings::default();
        settings.backup_confidential = false;
        settings.write(&computer.hive).unwrap();
        backup(&later(computer, 100)).unwrap();
        write(&computer.hive.join("knowledge/global/a.md"), "second");
        restore(&later(computer, 200), "copy-100", None).unwrap();
        assert_eq!(fs::read_to_string(&secret).unwrap(), "mine");
    });
}

#[test]
fn a_restore_never_removes_confidential_facts_that_no_copy_holds() {
    on_computer(&[], |computer| {
        write(&computer.hive.join("private/global/old.md"), "old");
        backup(&later(computer, 100)).unwrap();
        let mut settings = Settings::default();
        settings.backup_confidential = false;
        settings.write(&computer.hive).unwrap();
        let secret = computer.hive.join("private/global/new.md");
        write(&secret, "new");
        restore(&later(computer, 200), "copy-100", None).unwrap();
        assert_eq!(fs::read_to_string(&secret).unwrap(), "new");
    });
}

#[test]
fn the_oldest_copy_can_be_restored_when_there_are_as_many_as_allowed() {
    on_computer(&[], |computer| {
        let note = computer.hive.join("knowledge/global/a.md");
        for round in 1..=11 {
            write(&note, &format!("round {round}"));
            if round < 11 {
                backup(&later(computer, round)).unwrap();
            }
        }
        restore(&later(computer, 20), "copy-1", None).unwrap();
        assert_eq!(fs::read_to_string(&note).unwrap(), "round 1");
    });
}

#[test]
fn backups_go_where_the_user_wants_without_what_they_leave_out() {
    on_computer(&[], |computer| {
        let drive = computer.home.join("drive");
        fs::create_dir(&drive).unwrap();
        write(&computer.hive.join("private/global/phone.md"), "secret");
        write(&computer.hive.join("knowledge/global/a.md"), "fact");
        let mut settings = Settings::default();
        settings.backup_place = Some(drive.clone());
        settings.backup_confidential = false;
        settings.write(&computer.hive).unwrap();
        let copy = backup(computer).unwrap().unwrap();
        assert!(copy.starts_with(&drive) && copy.join(".hive/knowledge/global/a.md").exists());
        assert!(!copy.join(".hive/private").exists());
        fs::remove_dir_all(&drive).unwrap();
        assert!(backup(computer).unwrap_err().contains("is its drive connected"));
    });
}

#[test]
fn doctor_finds_what_an_old_hive_left_outside_its_own_folder() {
    on_computer(&[".claude"], |computer| {
        install(computer).unwrap();
        assert!(problems(computer).is_empty());
        let rules = computer.home.join(".claude/CLAUDE.md");
        write(&rules, "mine\n<!-- AIGENT-HIVE:USER:START -->\nold rules\n");
        assert!(problems(computer).join("\n").contains("hive-migrate"));
        write(&rules, "mine\n");
        write(&computer.hive.join("marketplaces/x.json"), "{}");
        assert!(problems(computer).join("\n").contains("marketplaces"));
    });
}

#[test]
fn the_hooks_call_a_program_that_stays_where_it_is() {
    on_computer(&[".claude"], |computer| {
        install(computer).unwrap();
        let own =
            computer.hive.join("bin").join(if computer.windows { "hive.exe" } else { "hive" });
        let hooks = fs::read_to_string(computer.home.join(".claude/settings.json")).unwrap();
        let path = own.to_str().unwrap().replace('\\', "\\\\");
        assert!(hooks.contains(&path), "{path}");

        // A newer program at another place, as after a change of Node.
        fs::write(&computer.program, "newer").unwrap();
        assert!(problems(computer).join("\n").contains("another version of Hive"));
        install(computer).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "newer");
        assert!(!problems(computer).join("\n").contains("another version"));
        uninstall(computer).unwrap();
        assert!(!own.exists());
    });
}

#[test]
fn an_update_goes_to_the_newest_version_of_the_same_kind() {
    on_computer(&[], |computer| {
        let calls = std::cell::RefCell::new(Vec::new());
        let root = computer.program.parent().unwrap().display().to_string();
        let npm = |arguments: &[&str]| {
            calls.borrow_mut().push(arguments.join(" "));
            Ok(match arguments[0] {
                "view" => r#"{"latest": "0.17.0", "test": "0.18.0-test.2"}"#.to_owned(),
                "root" => root.clone(),
                _ => String::new(),
            })
        };
        for (have, newer) in [
            ("0.17.0", None),
            ("0.16.1", Some("0.17.0")),
            ("0.17.0-test.41", Some("0.18.0-test.2")),
            ("0.18.0-test.2", None),
        ] {
            check(computer, have, &npm).unwrap();
            assert_eq!(news(computer, have).as_deref(), newer, "{have}");
        }
        assert!(!check_due(computer) && check_due(&later(computer, 100_000)));
        update(computer, "0.17.0", &npm).unwrap();
        assert_eq!(calls.borrow().last().unwrap(), "install -g aigent-hive@0.17.0");

        let offline = |_: &[&str]| Err("no network".to_owned());
        let tomorrow = later(computer, 100_000);
        assert!(check(&tomorrow, "0.17.0", &offline).is_err());
        assert!(!check_due(&tomorrow), "it tries again in a day");
        let elsewhere = |_: &[&str]| Ok("/somewhere/else".to_owned());
        assert!(update(computer, "0.17.0", &elsewhere).unwrap_err().contains("the tool"));
    });
}

#[test]
fn an_old_hive_leaves_a_project_and_what_people_changed_stays() {
    on_computer(&[], |computer| {
        let root = computer.home.join("code/app");
        fs::create_dir_all(root.join(".git")).unwrap();
        write(&root.join(".claude/skills/athena/SKILL.md"), "hello\r\n");
        write(&root.join(".agents/directives/01.md"), "changed by me");
        let hello = "sha256:5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
        let entry = |path: &str| format!("[[files]]\npath = \"{path}\"\ndigest = \"{hello}\"\n");
        let lock =
            [".claude/skills/athena/SKILL.md", ".agents/directives/01.md", "../../x", "gone.md"];
        write(&root.join(".hive/project.lock"), &lock.map(entry).join("\n"));
        let fact = "---\nclaim_key: \"deploy-day\"\nstatus: active\n---\nFridays.\n";
        write(&root.join(".hive/knowledge/Wiki/deploy.md"), fact);
        let block = "mine\n<!-- AIGENT-HIVE:START -->\nold\n<!-- AIGENT-HIVE:END -->\nmine too\n";
        write(&root.join("AGENTS.md"), block);
        write(&root.join("CLAUDE.md"), "<!-- AIGENT-HIVE:START -->\n<!-- AIGENT-HIVE:END -->\n");

        let before = snapshot(computer);
        let found = leftovers(computer, &root).unwrap();
        assert_eq!((found.old.len(), found.blocks.len(), found.edited.len()), (2, 2, 1));
        assert_eq!(snapshot(computer), before, "looking changes nothing");

        let (backup, done) = clean(computer, &root).unwrap();
        assert_eq!(done.kept, 1);
        assert!(!root.join(".hive").exists() && !root.join(".claude").exists());
        assert!(!root.join("CLAUDE.md").exists());
        assert_eq!(fs::read_to_string(root.join("AGENTS.md")).unwrap(), "mine\nmine too\n");
        assert!(root.join(".agents/directives/01.md").is_file());
        for kept in
            ["AGENTS.md", "CLAUDE.md", ".hive/project.lock", ".claude/skills/athena/SKILL.md"]
        {
            assert!(backup.join("code/app").join(kept).is_file(), "{kept}");
        }
        let names = project_names(&project_root(&root).unwrap());
        let facts = Knowledge::new(&computer.hive, names).facts("2027-01-02").unwrap();
        assert_eq!(facts[0].key, "deploy-day");
        assert!(leftovers(computer, &root).unwrap().old.is_empty());
        assert!(clean(computer, &computer.home).is_err());

        // 0.16 kept another record of the same.
        let older = computer.home.join("code/older");
        write(&older.join(".agents/skills/x/SKILL.md"), "hello\n");
        let record = format!(
            r#"{{"schema_version": 1, "files": [{{"path": ".agents/skills/x/SKILL.md", "kind": "k",
            "content_digest": "{hello}", "content": ""}}]}}"#
        );
        write(&older.join(".hive/config/project-base.json"), &record);
        let found = leftovers(computer, &older).unwrap();
        assert!(found.old.contains(&older.join(".agents/skills/x/SKILL.md")));
    });
}

#[test]
fn an_import_never_moves_what_the_new_hive_keeps() {
    on_computer(&[], |computer| {
        for name in ["local", "private", "checklists", "projects", "settings.toml"] {
            let path = computer.hive.join(name);
            let text = format!("schema = 1\nremove = ['{}']\n", path.display());
            assert!(Import::parse(&text).unwrap().plan(computer).is_err(), "{name}");
        }
    });
}

#[test]
fn a_hosts_file_with_a_key_in_it_is_not_copied() {
    for (text, copied) in [
        (r#"{"env": {"MY_AUTH_TOKEN": "abc"}}"#, false),
        (r#"{"env": {"PLAIN": "ghp_a1b2a1b2a1b2a1b2a1b2a1b2"}}"#, false),
        (r#"{"env": {"EDITOR": "vim"}}"#, true),
    ] {
        on_computer(&[".claude"], |computer| {
            write(&computer.home.join(".claude/settings.json"), text);
            let folder = backup(computer).unwrap();
            let has = folder.is_some_and(|f| f.join(".claude/settings.json").exists());
            assert_eq!(has, copied, "{text}");
            install(computer).unwrap();
            let notes = doctor(computer).into_iter().filter_map(|one| match one {
                Finding::Note(text) => Some(text),
                _ => None,
            });
            let said = notes.into_iter().any(|note| note.contains("backups leave that file out"));
            assert_eq!(said, !copied, "{text}");
        });
    }
}

#[test]
fn an_import_never_moves_what_signs_the_user_in() {
    on_computer(&[], |computer| {
        for path in [".codex/auth.json", ".claude/projects", ".claude/settings.json"] {
            let text = format!("schema = 1\nremove = ['{}']\n", computer.home.join(path).display());
            assert!(Import::parse(&text).unwrap().plan(computer).is_err(), "{path}");
        }
    });
}

#[test]
fn a_hook_program_from_before_an_update_is_noticed() {
    on_computer(&[".claude"], |computer| {
        install(computer).unwrap();
        assert!(!behind(computer));
        write(&computer.hive.join("bin/version.txt"), "0.17.0-test.1");
        assert!(behind(computer));
    });
}
