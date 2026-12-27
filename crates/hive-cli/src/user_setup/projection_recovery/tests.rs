use super::super::tests::valid_config;
use super::super::{
    apply_user_projection, canonical_config, parse_and_validate_catalog, plan_user_projection,
    resolve_skills, SelectedHost, ACTIVE_SKILLS,
};
use super::*;
use crate::user_install::backup::skipped::{NoRead, Why};
use std::fs;

const RECORD: &str = USER_PROJECTION_MANIFEST_RELATIVE;
const SKILL: &str = ".agents/skills/user-setup/SKILL.md";

struct Home {
    folder: tempfile::TempDir,
    root: Dir,
    config: UserSetupConfig,
    skills: Vec<String>,
    answers: Vec<u8>,
}

impl Home {
    fn new(host: SelectedHost) -> Self {
        let folder = crate::test_tempdir();
        let mut config = valid_config();
        config.selected_hosts = vec![host];
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skills");
        let answers = canonical_config(&config).expect("answers");
        let root = user_install::open_user_root_for_setup(folder.path()).expect("root");
        let home = Self {
            folder,
            root,
            config,
            skills,
            answers,
        };
        home.apply();
        home
    }

    fn apply(&self) -> AppliedProjection {
        apply_user_projection(&self.root, &self.config, &self.skills, &self.answers)
            .expect("a damaged record never stops the projection")
    }

    fn read(&self, path: &str) -> Vec<u8> {
        fs::read(self.folder.path().join(path)).expect(path)
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.folder.path().join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("parent");
        fs::write(path, bytes).expect("write");
    }

    fn damage(&self, kind: &str) {
        let path = self.folder.path().join(RECORD);
        let bytes = fs::read(&path).expect("record");
        match kind {
            "cut" => fs::write(&path, &bytes[..bytes.len() / 2]).expect("cut"),
            "empty" => fs::write(&path, b"").expect("empty"),
            "foreign" => fs::write(&path, b"{\"schema_version\":2}").expect("foreign"),
            "folder" => {
                fs::remove_file(&path).expect("remove");
                fs::create_dir(&path).expect("folder");
                fs::write(path.join("note.txt"), b"mine").expect("note");
            }
            _ => fs::remove_file(&path).expect("missing"),
        }
    }

    fn assert_settled(&self) {
        let again = plan_user_projection(&self.root, &self.config, &self.skills, &self.answers)
            .expect("second plan");
        assert!(again.changes.is_empty(), "a second run changes nothing");
        assert!(again.reports.iter().all(|report| report.path != RECORD));
    }
}

const DAMAGES: [&str; 5] = ["cut", "empty", "foreign", "missing", "folder"];

#[test]
fn every_damage_is_rebuilt_and_user_changes_stay() {
    for host in [
        SelectedHost::Claude,
        SelectedHost::Codex,
        SelectedHost::Antigravity,
    ] {
        for damage in DAMAGES {
            for state in ["unchanged", "gone", "edited"] {
                let home = Home::new(host);
                let label = format!("{host:?} {damage} {state}");
                let (record, directive) = (home.read(RECORD), home.read(DIRECTIVE));
                let has_skill = home.folder.path().join(SKILL).exists();
                assert_eq!(has_skill, host != SelectedHost::Codex);
                let mine = [&directive, b"- my own rule\n".as_slice()].concat();
                match state {
                    "gone" => fs::remove_file(home.folder.path().join(DIRECTIVE)).expect("gone"),
                    "edited" => {
                        home.write(DIRECTIVE, &mine);
                        if has_skill {
                            home.write(SKILL, b"my own Skill text\n");
                        }
                    }
                    _ => {}
                }
                home.damage(damage);

                let applied = home.apply();

                assert_eq!(home.read(RECORD), record, "{label}");
                let report = applied
                    .reports
                    .iter()
                    .find(|report| report.path == RECORD)
                    .expect("the report names the record");
                let reason = report.reason.as_deref().expect("reason");
                if matches!(damage, "cut" | "empty" | "foreign") {
                    let copy = reason.rsplit("copy ").next().expect("copy");
                    assert_eq!(
                        report.local_digest.as_deref(),
                        Some(sha256_digest(&home.read(copy)).as_str()),
                        "{label}"
                    );
                } else if damage == "missing" {
                    assert_eq!(reason, MISSING, "{label}");
                }
                if state == "edited" {
                    assert_eq!(home.read(DIRECTIVE), mine, "{label}");
                    if has_skill {
                        assert_eq!(home.read(SKILL), b"my own Skill text\n", "{label}");
                    }
                } else {
                    assert_eq!(home.read(DIRECTIVE), directive, "{label}");
                }
                home.assert_settled();
            }
        }
    }
}

#[test]
fn an_unreadable_record_is_moved_aside_with_its_content() {
    let home = Home::new(SelectedHost::Claude);
    home.damage("folder");
    home.apply();
    let mut pending = vec![home.folder.path().join(".hive/quarantine")];
    let mut found = Vec::new();
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder).expect("quarantine").flatten() {
            if entry.path().is_dir() {
                pending.push(entry.path());
            } else {
                found.push(fs::read(entry.path()).expect("kept"));
            }
        }
    }
    assert_eq!(found, [b"mine".to_vec()]);
}

/// OV170-394: the backup before an update runs before the record is rebuilt, so a record that
/// this account may not read must not end it.
#[test]
fn a_record_without_read_permission_is_set_aside_by_the_backup_and_rebuilt() {
    for host in [
        SelectedHost::Claude,
        SelectedHost::Codex,
        SelectedHost::Antigravity,
    ] {
        let home = Home::new(host);
        let record = home.read(RECORD);
        let Some(mut denied) = NoRead::new(&home.folder.path().join(RECORD)) else {
            return;
        };

        let skipped = backup::before_update(home.folder.path()).expect("the backup goes on");

        let [file] = skipped.as_slice() else {
            panic!("{host:?}: {skipped:?}");
        };
        assert_eq!(
            (file.path.as_str(), file.reason),
            (RECORD, Why::NoPermission)
        );
        let moved = file.moved_to.as_deref().expect("moved");
        assert!(moved.starts_with(".hive/quarantine/"), "{moved}");
        denied.moved_to(home.folder.path().join(moved));
        assert!(!home.folder.path().join(RECORD).exists());

        home.apply();
        assert_eq!(home.read(RECORD), record, "{host:?}");
        home.assert_settled();
        drop(denied);
        assert_eq!(home.read(moved), record, "the unread file kept its bytes");
        let again = backup::before_update(home.folder.path()).expect("backup");
        assert!(again.is_empty(), "{again:?}");
    }
}

#[test]
fn planning_over_a_damaged_record_writes_nothing() {
    for damage in DAMAGES {
        let home = Home::new(SelectedHost::Claude);
        home.damage(damage);
        let planned = plan_user_projection(&home.root, &home.config, &home.skills, &home.answers)
            .expect("plan");
        assert_eq!(planned.changed_paths, [RECORD], "{damage}");
        assert!(!home.folder.path().join(".hive/quarantine").exists());
        assert!(!home.folder.path().join(".hive/backups").exists());
    }
}

#[test]
fn an_older_original_from_a_backup_updates_the_directive_and_keeps_user_lines() {
    let home = Home::new(SelectedHost::Claude);
    let current = String::from_utf8(home.read(DIRECTIVE)).expect("text");
    let last = current.lines().last().expect("a rule").to_owned();
    // The text of an earlier release: its last rule read differently.
    let older = current.replace(&last, "- An earlier Hive rule that this release replaced.");
    let mut record: UserProjectionManifest =
        serde_json::from_slice(&home.read(RECORD)).expect("record");
    let digest = sha256_digest(older.as_bytes());
    for entry in record
        .entries
        .iter_mut()
        .filter(|entry| entry.path == DIRECTIVE)
    {
        entry.digest.clone_from(&digest);
    }
    for entry in record
        .base_entries
        .iter_mut()
        .filter(|entry| entry.path == DIRECTIVE)
    {
        entry.digest.clone_from(&digest);
        entry.content.clone_from(&older);
    }
    home.write(RECORD, &serde_json::to_vec(&record).expect("record"));
    home.write(ACTIVE_SKILLS, &home.read(ACTIVE_SKILLS));
    backup::before_update(home.folder.path()).expect("backup");

    // Unchanged by the user: replaced. With a user line: that line stays.
    for mine in ["", "\nMy own note stays.\n"] {
        home.write(DIRECTIVE, format!("{older}{mine}").as_bytes());
        home.damage("cut");
        home.apply();
        let text = String::from_utf8(home.read(DIRECTIVE)).expect("text");
        assert!(text.contains(&last), "{text}");
        assert!(!text.contains("An earlier Hive rule"), "{text}");
        assert_eq!(text.contains("My own note stays."), !mine.is_empty());
        home.assert_settled();
    }
}

#[test]
fn a_record_of_a_newer_hive_is_refused() {
    let home = Home::new(SelectedHost::Claude);
    let newer = b"{\"schema_version\":3,\"product_version\":\"99.0.0\"}";
    home.write(RECORD, newer);
    assert!(plan_user_projection(&home.root, &home.config, &home.skills, &home.answers).is_err());
    assert_eq!(home.read(RECORD), newer);
}

/// OV170-344: a directive that is not UTF-8 text never stops the projection, with a good record
/// or a damaged one. The bytes it replaces are in a backup.
#[test]
fn a_directive_that_is_not_utf8_is_settled_for_every_host() {
    for host in [
        SelectedHost::Claude,
        SelectedHost::Codex,
        SelectedHost::Antigravity,
    ] {
        for damage in ["none", "cut"] {
            for state in ["added line", "UTF-16", "binary"] {
                let home = Home::new(host);
                let label = format!("{host:?} {damage} {state}");
                let directive = home.read(DIRECTIVE);
                let text = String::from_utf8(directive.clone()).expect("text");
                let (stored, expected) = match state {
                    "added line" => {
                        let mine = [&directive, b"- \xb3\xbb mine\n".as_slice()].concat();
                        (mine.clone(), mine)
                    }
                    "UTF-16" => {
                        let mine = format!("{text}- mine\n");
                        let mut wide = b"\xff\xfe".to_vec();
                        wide.extend(mine.encode_utf16().flat_map(u16::to_le_bytes));
                        (wide, mine.into_bytes())
                    }
                    _ => (b"{{{ damaged \x00\xff".to_vec(), directive.clone()),
                };
                home.write(DIRECTIVE, &stored);
                if damage != "none" {
                    home.damage(damage);
                }

                let applied = home.apply();

                assert_eq!(home.read(DIRECTIVE), expected, "{label}");
                let reason = applied
                    .reports
                    .iter()
                    .find(|report| report.path == DIRECTIVE)
                    .and_then(|report| report.reason.clone());
                if stored == expected {
                    assert_eq!(reason, None, "{label}");
                } else {
                    let reason = reason.expect("the report names the copy");
                    let backup = reason.rsplit("backup ").next().expect("backup");
                    let copy = home
                        .folder
                        .path()
                        .join(backup)
                        .join("files")
                        .join(DIRECTIVE);
                    assert_eq!(fs::read(copy).expect("copy"), stored, "{label}");
                }
                home.assert_settled();
            }
        }
    }
}
