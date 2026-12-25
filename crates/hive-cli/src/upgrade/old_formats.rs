//! U3 and ADR-0031 (Q5): readable old-format user data stays as written.
//!
//! The first run never rewrites a user data file this Hive still reads in an older
//! `schema_version` (`KEPT_AS_WRITTEN` in `migration_chain`). Instead it lists such files once,
//! and `hive migration old-formats` lists them again, with a prompt the user can give an AI
//! agent to move them to the current format. Only these kinds have a readable older version a
//! release wrote and no automatic rewrite: user setup v1, project setup answers v1 and a roster
//! without `schema_version` (v0). A file newer than this Hive, or one that does not parse, is
//! not listed.
use crate::agent_prompt::AgentPrompt;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const USER_SETUP: &str = ".hive/config/user-setup.yml";
const PROJECT_ANSWERS: &str = ".hive/setup-answers.yml";
const ROSTER: &str = ".hive/roster.toml";
/// Old files are small; a larger file is not read.
const MAX_BYTES: u64 = 1024 * 1024;

/// One readable old-format file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OldFormat {
    pub(crate) kind: &'static str,
    /// `~/...` for the user root, `<project folder name>/...` for a project.
    pub(crate) label: String,
    pub(crate) version: u64,
    pub(crate) current: u64,
}

impl OldFormat {
    /// Where the current format is described, and the Hive command that writes it, if any.
    fn schema(&self) -> &'static str {
        match self.kind {
            "user-setup" => "JSON Schema `schemas/user-setup.schema.json` of the Aigent Hive source (https://github.com/gvm1229/aigent-hive); `hive setup --scope user` also writes the current format from the answers it reads",
            "project-setup-answers" => "JSON Schema `schemas/setup-answers.schema.json` of the Aigent Hive source (https://github.com/gvm1229/aigent-hive); running `hive setup` again in that project also writes the current format from the answers it reads",
            _ => "`schema_version = 1` as the first key and the old `[gods]` table named `[sub_functions]`; every other table stays as it is (struct `Roster` in `crates/hive-core/src/roster.rs` of the Aigent Hive source)",
        }
    }

    pub(crate) fn json(&self) -> Value {
        json!({"kind": self.kind, "path": self.label, "schema_version": self.version,
            "current_schema_version": self.current, "current_format": self.schema()})
    }
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn yaml_version(text: &str) -> Option<u64> {
    serde_yaml::from_str::<serde_yaml::Value>(text).ok()?["schema_version"].as_u64()
}

fn user_setup(root: &Path) -> Option<OldFormat> {
    let text = read_small(&root.join(USER_SETUP))?;
    // The reader the program uses accepts it: a file that does not read is not "readable".
    let config = crate::user_setup::parse_and_validate_installed_config(text.as_bytes()).ok()?;
    (config.schema_version == 1).then(|| OldFormat {
        kind: "user-setup",
        label: format!("~/{USER_SETUP}"),
        version: 1,
        current: u64::from(crate::user_setup::USER_SETUP_VERSION),
    })
}

fn project_answers(project: &Path, name: &str) -> Option<OldFormat> {
    let text = read_small(&project.join(PROJECT_ANSWERS))?;
    (yaml_version(&text)? == 1).then(|| OldFormat {
        kind: "project-setup-answers",
        label: format!("{name}/{PROJECT_ANSWERS}"),
        version: 1,
        current: 2,
    })
}

fn roster(folder: &Path, label: String) -> Option<OldFormat> {
    let text = read_small(&folder.join(ROSTER))?;
    let table = toml::from_str::<toml::Table>(&text).ok()?;
    let version = match table.get("schema_version") {
        None => 0,
        Some(value) => u64::try_from(value.as_integer()?).ok()?,
    };
    (version == 0).then_some(OldFormat {
        kind: "roster",
        label,
        version: 0,
        current: 1,
    })
}

fn folder_name(project: &Path) -> String {
    project.file_name().map_or_else(
        || "project".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Every readable old-format file in the user root and the given projects, in a fixed order.
pub(crate) fn scan(root: &Path, projects: &[PathBuf]) -> Vec<OldFormat> {
    let mut found: Vec<OldFormat> = Vec::new();
    found.extend(user_setup(root));
    found.extend(roster(root, format!("~/{ROSTER}")));
    for project in projects {
        if project.as_path() == root || !project.join(".hive").is_dir() {
            continue;
        }
        let name = folder_name(project);
        found.extend(project_answers(project, &name));
        found.extend(roster(project, format!("{name}/{ROSTER}")));
    }
    found
}

/// The prompt that moves the listed files to the current format with an AI agent.
pub(crate) fn agent_prompt(files: &[OldFormat]) -> String {
    let items = files
        .iter()
        .map(|file| {
            format!(
                "`{}` ({}, schema_version {} -> {}). Current format: {}.",
                file.label,
                file.kind,
                file.version,
                file.current,
                file.schema()
            )
        })
        .collect();
    AgentPrompt {
        task: "Help me move these Aigent Hive files from an older format to the current one. Hive reads them as they are, so this is optional; it only makes them match the current format.",
        context: Vec::new(),
        items,
        rules: vec![
            "`~` is my Hive user root (normally my home folder). A path that starts with a project folder name is in that registered project; find its root in `~/.hive/config/projects.yml`.",
            "Change only the files listed above, and in each only what the current format needs.",
        ],
        backup: None,
        check: "run `hive migration old-formats` and confirm the files you changed are no longer listed, then run `hive doctor` and report what changed.",
    }
    .render()
}

/// The JSON a report or marker carries: the files and the prompt, or `null` when none is left.
pub(crate) fn report_value(files: &[OldFormat]) -> Value {
    if files.is_empty() {
        return Value::Null;
    }
    json!({"files": files.iter().map(OldFormat::json).collect::<Vec<_>>(),
        "agent_prompt": agent_prompt(files), "command": COMMAND})
}

/// The command that lists the files again with the prompt.
pub(crate) const COMMAND: &str = "hive migration old-formats";

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus(relative: &str) -> Vec<u8> {
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/schema-corpus")
                .join(relative),
        )
        .unwrap()
    }

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn readable_old_files_are_listed_and_current_newer_or_broken_ones_are_not() {
        let temp = crate::test_tempdir();
        let root = temp.path().join("account-name");
        let old = root.join("work/old-project");
        let new = root.join("work/new-project");
        write(
            &root.join(USER_SETUP),
            &corpus("user-setup/v1/0.13-operational.yml"),
        );
        write(
            &root.join(ROSTER),
            &corpus("roster/v0/0.16-gods-table.toml"),
        );
        write(
            &old.join(ROSTER),
            &corpus("roster/expected/v0/0.16-gods-table.toml"),
        );
        write(
            &old.join(PROJECT_ANSWERS),
            &corpus("project-setup-answers/v1/0.9.1-setup-answers.yml"),
        );
        write(
            &new.join(ROSTER),
            b"schema_version = 99\n[future]\nkept = true\n",
        );
        write(&new.join(PROJECT_ANSWERS), b"schema_version: [broken\n");

        let found = scan(&root, &[old.clone(), new.clone()]);
        let labels: Vec<_> = found.iter().map(|file| file.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "~/.hive/config/user-setup.yml",
                "~/.hive/roster.toml",
                "old-project/.hive/setup-answers.yml",
                "old-project/.hive/roster.toml",
            ]
        );
        let prompt = agent_prompt(&found);
        for label in &labels {
            assert!(prompt.contains(label), "{label}");
        }
        // No absolute path or account name reaches the prompt or the JSON.
        let value = report_value(&found).to_string();
        for text in [prompt.as_str(), value.as_str()] {
            assert!(!text.contains("account-name"), "{text}");
            assert!(!text.contains(&temp.path().display().to_string()));
        }
        assert!(prompt.contains("schemas/user-setup.schema.json"));
        assert!(prompt.contains("schemas/setup-answers.schema.json"));
        assert!(prompt.contains("[sub_functions]"));
        assert!(prompt.contains("`interface_language`"));
        assert!(prompt.contains(COMMAND));

        // Current files only: nothing listed, nothing reported.
        for path in [root.join(USER_SETUP), root.join(ROSTER), old.join(ROSTER)] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_file(old.join(PROJECT_ANSWERS)).unwrap();
        write(
            &root.join(ROSTER),
            &corpus("roster/v1/0.17-sub-functions.toml"),
        );
        assert_eq!(scan(&root, &[old, new]), Vec::new());
        assert_eq!(report_value(&[]), Value::Null);
    }
}
