//! U3: this Hive reads every old-format user data sample in `tests/fixtures/schema-corpus/`.
//!
//! `inventory.json` lists each kind and every `schema_version` it ever had; each version has a
//! folder of samples. `scripts/check-schema-corpus.py` checks the folders; this test reads
//! every sample with the reader the program itself uses.
use serde_json::Value;
use std::path::{Path, PathBuf};

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/schema-corpus")
}

fn read(kind: &str, version: u64, text: &str, scratch: &Path) -> Result<(), String> {
    let root = scratch.to_string_lossy().replace('\\', "/");
    let text = text.replace("{root}", &root);
    let versioned = |found: u64| {
        (found == version)
            .then_some(())
            .ok_or_else(|| format!("schema_version {found} is not v{version}"))
    };
    match kind {
        "user-setup" => {
            let config = crate::user_setup::parse_and_validate_installed_config(text.as_bytes())
                .map_err(|error| error.message().to_owned())?;
            versioned(u64::from(config.schema_version))
        }
        "user-feature-answers" => versioned(u64::from(crate::user_setup::reads_feature_answers(
            text.as_bytes(),
        )?)),
        "project-registry" => {
            let config = scratch.join(".hive/config");
            std::fs::create_dir_all(&config).map_err(|error| error.to_string())?;
            std::fs::write(config.join("projects.yml"), &text).map_err(|e| e.to_string())?;
            let registry = hive_wiki::shared::load_project_registry_metadata(scratch)
                .map_err(|error| error.to_string())?;
            versioned(u64::from(registry.schema_version))
        }
        "folder-workspaces" => {
            let choices: hive_core::workspace::FolderChoices =
                toml::from_str(&text).map_err(|error| error.to_string())?;
            versioned(u64::from(choices.schema_version))
        }
        "roster" => {
            let user = scratch.join("user");
            let project = scratch.join("project");
            std::fs::create_dir_all(user.join(".hive")).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(project.join(".hive")).map_err(|e| e.to_string())?;
            std::fs::write(user.join(".hive/roster.toml"), &text).map_err(|e| e.to_string())?;
            hive_core::roster::Roster::load(&user, &project)?;
            let found: toml::Table = toml::from_str(&text).map_err(|error| error.to_string())?;
            versioned(
                found
                    .get("schema_version")
                    .and_then(toml::Value::as_integer)
                    .map_or(0, |value| u64::try_from(value).unwrap_or(u64::MAX)),
            )
        }
        "project-settings" => {
            crate::project_upgrade::reads_project_settings(&text)?;
            let found: toml::Table = toml::from_str(&text).map_err(|error| error.to_string())?;
            versioned(
                found
                    .get("schema_version")
                    .and_then(toml::Value::as_integer)
                    .map_or(0, |value| u64::try_from(value).unwrap_or(u64::MAX)),
            )
        }
        "project-lock" => versioned(u64::from(crate::project_upgrade::reads_project_lock(
            &text,
        )?)),
        "collections" => {
            let config = scratch.join(".hive/config");
            std::fs::create_dir_all(&config).map_err(|error| error.to_string())?;
            // The user-root locator must be the store's own native root path.
            let native = hive_wiki::shared::canonical_root(scratch)
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .into_owned();
            let text = text.replace(&root, &native);
            std::fs::write(config.join("collections.yml"), &text).map_err(|e| e.to_string())?;
            let registry = hive_wiki::store::RagStore::open(scratch)
                .and_then(|store| store.load_registry())
                .map_err(|error| error.to_string())?;
            versioned(u64::from(registry.schema_version))
        }
        "knowledge-page" => {
            let page = hive_wiki::parse_page_bytes(text.as_bytes(), "wiki/concept-page.md")
                .map_err(|error| error.to_string())?;
            versioned(u64::from(page.frontmatter.schema_version))
        }
        "knowledge-claim" => {
            // The version follows the optional parts (subject, lifetime); the reader checks it.
            let claim = hive_wiki::rag::parse_claim_markdown(
                ".hive/knowledge/Claims/user-root/sample.md",
                &text,
            )
            .map_err(|error| error.to_string())?;
            let found = text
                .lines()
                .find_map(|line| line.strip_prefix("schema_version: "))
                .and_then(|value| value.trim().parse::<u64>().ok())
                .ok_or("claim frontmatter has no schema_version")?;
            if claim.claim_id.is_empty() {
                return Err("claim without an id".to_owned());
            }
            versioned(found)
        }
        other => Err(format!("no reader for {other}")),
    }
}

#[test]
fn every_old_user_data_sample_reads_in_this_hive() {
    let inventory: Value =
        serde_json::from_slice(&std::fs::read(corpus().join("inventory.json")).unwrap()).unwrap();
    let mut read_count = 0;
    for kind in inventory["kinds"].as_array().unwrap() {
        let name = kind["name"].as_str().unwrap();
        for version in kind["versions"].as_array().unwrap() {
            let version = version.as_u64().unwrap();
            let folder = corpus().join(name).join(format!("v{version}"));
            let mut samples: Vec<_> = std::fs::read_dir(&folder)
                .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
                .map(|entry| entry.unwrap().path())
                .collect();
            samples.sort();
            assert!(!samples.is_empty(), "{name} v{version} has no sample");
            for sample in samples {
                let scratch = tempfile::tempdir().unwrap();
                let text = std::fs::read_to_string(&sample).unwrap();
                let outcome = read(name, version, &text, scratch.path());
                assert!(outcome.is_ok(), "{}: {outcome:?}", sample.display());
                read_count += 1;
            }
        }
    }
    assert!(read_count >= 20, "{read_count}");
}
