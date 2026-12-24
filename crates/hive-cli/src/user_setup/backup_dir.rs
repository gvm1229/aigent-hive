//! `hive setup --scope user --backup-dir <absolute-folder>|default` (OV170-109): choose the
//! backup folder without the interactive questions. The folder is checked, created and written
//! once before the choice is saved; saved answers stay through later setup and updates.
use crate::{emit_action_result, ActionResult};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;

pub(crate) fn handles(arguments: &[String]) -> bool {
    arguments.iter().any(|argument| argument == "--backup-dir")
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    emit_action_result(
        &parse(arguments)
            .and_then(|arguments| execute(&arguments))
            .unwrap_or_else(|(code, message)| failure(code, &message)),
    )
}

type Failure = (&'static str, String);

struct Arguments {
    folder: String,
    root: PathBuf,
}

fn parse(arguments: &[String]) -> Result<Arguments, Failure> {
    let (mut scope, mut folder, mut root) = (None, None, None);
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let value = arguments
            .get(index + 1)
            .filter(|value| !value.starts_with("--"))
            .cloned()
            .ok_or_else(|| input(format!("missing value for {option}")))?;
        let slot = match option {
            "--scope" => &mut scope,
            "--backup-dir" => &mut folder,
            "--user-root" => &mut root,
            "--output" if value == "json" => {
                index += 2;
                continue;
            }
            _ => return Err(input(format!("unknown backup folder option: {option}"))),
        };
        if slot.replace(value).is_some() {
            return Err(input(format!("duplicate option: {option}")));
        }
        index += 2;
    }
    if scope.as_deref() != Some("user") {
        return Err(input(
            "the backup folder is set with --scope user --backup-dir <absolute-folder>|default"
                .to_owned(),
        ));
    }
    let folder = folder.ok_or_else(|| input("--backup-dir requires a value".to_owned()))?;
    let root = match root {
        Some(root) => PathBuf::from(root),
        None => crate::user_install::resolve_user_root_path().map_err(input)?,
    };
    if !root.is_absolute() {
        return Err(input("--user-root must be absolute".to_owned()));
    }
    Ok(Arguments { folder, root })
}

fn execute(arguments: &Arguments) -> Result<ActionResult, Failure> {
    let update = super::set_backup_dir(&arguments.root, &arguments.folder)
        .map_err(|message| ("hive.backup-folder-invalid", message))?;
    let changed = !update.changed_paths.is_empty();
    let old_backups = update.current.is_some()
        && arguments
            .root
            .join(crate::user_install::backup::location::DEFAULT_DIR)
            .is_dir();
    Ok(ActionResult {
        schema_version: 1,
        action: "SetHiveBackupFolder",
        status: "success",
        exit_code: 0,
        code: if changed {
            "hive.backup-folder-set"
        } else {
            "hive.backup-folder-unchanged"
        },
        message: if changed {
            "the backup folder was saved; new backups go there. Earlier backups were not moved"
                .to_owned()
        } else {
            "the same backup folder was already saved; nothing was changed".to_owned()
        },
        changed_paths: update.changed_paths,
        evidence: Vec::new(),
        next_action: old_backups.then(|| {
            format!(
                "hive storage backup move --user-root \"{}\"",
                arguments.root.display()
            )
        }),
        data: Some(json!({
            "previous": update.previous,
            "current": update.current,
            "location": update.current.clone().unwrap_or_else(|| {
                crate::user_install::backup::location::DEFAULT_DIR.to_owned()
            }),
        })),
    })
}

fn input(message: String) -> Failure {
    ("hive.input", message)
}

fn failure(code: &'static str, message: &str) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "SetHiveBackupFolder",
        status: "error",
        exit_code: 2,
        code,
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {}\n";

    fn seeded() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        std::fs::create_dir_all(path.join(".hive/config")).unwrap();
        std::fs::write(path.join(".hive/config/user-setup.yml"), SETUP).unwrap();
        (root, path)
    }

    fn saved(root: &std::path::Path) -> String {
        std::fs::read_to_string(root.join(".hive/config/user-setup.yml")).unwrap()
    }

    #[test]
    fn a_chosen_folder_is_saved_kept_and_reset() {
        use crate::user_install::backup::{location, BackupLocation};
        let (_root, root) = seeded();
        let other = tempfile::tempdir().unwrap();
        let real = other.path().canonicalize().unwrap().display().to_string();
        // The saved path is the real folder without the Windows `\\?\` prefix.
        let folder = PathBuf::from(real.trim_start_matches(r"\\?\")).join("hive-backups");
        let text = folder.display().to_string();

        let set = execute(&Arguments {
            folder: text.clone(),
            root: root.clone(),
        })
        .unwrap();
        assert_eq!(set.code, "hive.backup-folder-set", "{}", set.message);
        assert!(set
            .changed_paths
            .contains(&".hive/config/user-setup.yml".to_owned()));
        assert!(folder.is_dir(), "the folder is created and written once");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        let config =
            super::super::parse_and_validate_installed_config(saved(&root).as_bytes()).unwrap();
        assert_eq!(config.backup.location.as_deref(), Some(text.as_str()));
        let cap = super::super::super::user_install::open_user_root_for_setup(&root).unwrap();
        assert_eq!(
            location::load(&cap).unwrap(),
            BackupLocation::Custom(folder.clone())
        );
        // Later setup and updates rewrite the file from the parsed answers: the choice stays.
        let rewritten = super::super::canonical_config(&config).unwrap();
        assert!(String::from_utf8(rewritten)
            .unwrap()
            .contains("mode: custom"));

        let again = execute(&Arguments {
            folder: text.clone(),
            root: root.clone(),
        })
        .unwrap();
        assert_eq!(again.code, "hive.backup-folder-unchanged");
        assert_eq!(again.changed_paths, Vec::<String>::new());

        let reset = execute(&Arguments {
            folder: "default".to_owned(),
            root: root.clone(),
        })
        .unwrap();
        assert_eq!(reset.code, "hive.backup-folder-set");
        // The default folder is saved as an answer (OV170-189), without a location.
        let reset_config =
            super::super::parse_and_validate_installed_config(saved(&root).as_bytes()).unwrap();
        assert_eq!(
            reset_config.backup,
            super::super::BackupPreferences::default_answer()
        );
        assert!(saved(&root).contains("mode: default"), "{}", saved(&root));
        assert_eq!(location::load(&cap).unwrap(), BackupLocation::Default);
        let same = execute(&Arguments {
            folder: "default".to_owned(),
            root: root.clone(),
        })
        .unwrap();
        assert_eq!(same.code, "hive.backup-folder-unchanged");
    }

    #[test]
    fn unsafe_folders_are_refused_and_nothing_is_saved() {
        let (_root, root) = seeded();
        let before = saved(&root);
        for bad in [
            "relative\\folder".to_owned(),
            root.join(".hive").join("backups").display().to_string(),
            root.display().to_string(),
        ] {
            assert!(
                execute(&Arguments {
                    folder: bad.clone(),
                    root: root.clone(),
                })
                .is_err(),
                "{bad}"
            );
        }
        assert_eq!(saved(&root), before);
    }

    #[test]
    fn saved_answers_must_agree_with_the_mode() {
        let parse = |extra: &str| {
            super::super::parse_and_validate_installed_config(format!("{SETUP}{extra}").as_bytes())
        };
        assert_eq!(
            parse("").unwrap().backup,
            super::super::BackupPreferences::default()
        );
        assert!(parse("backup:\n  location: /x/y\n").is_err());
        assert!(parse("backup:\n  mode: custom\n").is_err());
        assert!(parse("backup:\n  mode: custom\n  location: relative/x\n").is_err());
        assert!(parse("backup:\n  mode: custom\n  location: /x/../y\n").is_err());
        assert!(parse("backup:\n  mode: other\n").is_err());
        // No answer writes no key, so a setup made before 0.17.0 keeps its bytes.
        let canonical = super::super::canonical_config(&parse("").unwrap()).unwrap();
        assert!(!String::from_utf8(canonical).unwrap().contains("backup"));
        // A default answer is kept, so later setup knows the question was asked (OV170-189).
        let answered = parse("backup:\n  mode: default\n").unwrap();
        assert_eq!(
            answered.backup,
            super::super::BackupPreferences::default_answer()
        );
        let canonical = super::super::canonical_config(&answered).unwrap();
        assert!(String::from_utf8(canonical)
            .unwrap()
            .contains("backup:\n  mode: default\n"));
        assert!(parse("backup:\n  mode: default\n  location: /x/y\n").is_err());
    }

    #[test]
    fn the_scope_and_one_value_are_required() {
        assert!(handles(&arguments(&[
            "--scope",
            "user",
            "--backup-dir",
            "x"
        ])));
        assert!(parse(&arguments(&["--backup-dir", "x", "--user-root", "/r"])).is_err());
        assert!(parse(&arguments(&["--scope", "user", "--backup-dir"])).is_err());
        assert!(parse(&arguments(&[
            "--scope",
            "user",
            "--backup-dir",
            "a",
            "--backup-dir",
            "b"
        ]))
        .is_err());
    }
}
