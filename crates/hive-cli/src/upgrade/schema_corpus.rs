//! U3: this Hive reads every old-format user data sample in `tests/fixtures/schema-corpus/`.
//!
//! `inventory.json` lists each kind and every `schema_version` it ever had; each version has a
//! folder of samples. `scripts/check-schema-corpus.py` checks the folders; this test reads
//! every sample with the reader the program itself uses.
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/schema-corpus")
}

pub(super) fn read(kind: &str, version: u64, text: &str, scratch: &Path) -> Result<(), String> {
    let root = scratch.to_string_lossy().replace('\\', "/");
    let text = text.replace("{root}", &root);
    let versioned = |found: u64| {
        (found == version)
            .then_some(())
            .ok_or_else(|| format!("schema_version {found} is not v{version}"))
    };
    match kind {
        "user-setup" => versioned(read_user_setup(&text)?),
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
        other => versioned(read_later_kind(other, &text, scratch)?),
    }
}

/// v2 differs only by its names, so it reads as the current version (OV170-255).
fn read_user_setup(text: &str) -> Result<u64, String> {
    let config = crate::user_setup::parse_and_validate_installed_config(text.as_bytes())
        .map_err(|error| error.message().to_owned())?;
    let written = serde_yaml::from_str::<Value>(text)
        .ok()
        .and_then(|value| value["schema_version"].as_u64())
        .ok_or("user setup has no schema_version")?;
    if written == 2 && config.schema_version == crate::user_setup::USER_SETUP_VERSION {
        return Ok(2);
    }
    Ok(u64::from(config.schema_version))
}

/// The kinds added after the first corpus, by group.
fn read_later_kind(kind: &str, text: &str, scratch: &Path) -> Result<u64, String> {
    if let Some(found) = read_project_config(kind, text, scratch)? {
        return Ok(found);
    }
    if let Some(found) = read_user_config(kind, text, scratch)? {
        return Ok(found);
    }
    read_state_record(kind, text, scratch)?.ok_or_else(|| format!("no reader for {kind}"))
}

/// Project settings files, read as the project upgrade reads them.
fn read_project_config(kind: &str, text: &str, scratch: &Path) -> Result<Option<u64>, String> {
    let versioned = |found: u64| Ok::<_, String>(Some(found));
    match kind {
        "project-harness"
        | "project-setup-answers"
        | "capability-resolution"
        | "project-active-skills"
        | "approved-skills"
        | "approved-hooks"
        | "skill-providers"
        | "project-overrides" => {
            let relative = match kind {
                "project-harness" => ".hive/config/harness.toml",
                "project-setup-answers" => ".hive/setup-answers.yml",
                "capability-resolution" => ".hive/config/capability-resolution.yml",
                "project-active-skills" => ".hive/config/active-skills.yml",
                "approved-skills" => ".hive/config/approved-skills.yml",
                "approved-hooks" => ".hive/config/approved-hooks.yml",
                "skill-providers" => ".hive/config/skill-providers.json",
                _ => ".hive/config/project-overrides.json",
            };
            std::fs::create_dir_all(scratch.join(".hive/config")).map_err(|e| e.to_string())?;
            std::fs::write(scratch.join(relative), text).map_err(|e| e.to_string())?;
            let found = match kind {
                "project-harness" => hive_render::corpus::reads_harness(scratch),
                "project-setup-answers" => hive_render::corpus::reads_setup_answers(scratch),
                "capability-resolution" => {
                    hive_render::corpus::reads_capability_resolution(scratch)
                }
                "project-active-skills" => hive_render::corpus::reads_active_skills(scratch),
                "approved-skills" => hive_render::corpus::reads_approved_skills(scratch),
                "approved-hooks" => hive_render::corpus::reads_approved_hooks(scratch),
                "skill-providers" => hive_render::corpus::reads_skill_providers(scratch),
                _ => crate::project_upgrade::reads_project_overrides(scratch),
            }?;
            versioned(u64::from(found))
        }
        // 0.17.0 never parses these: the project upgrade moves their bytes into project.toml.
        "role-seeds" => versioned(u64::from(crate::project_upgrade::reads_moved_setting(
            ".hive/config/role-seeds.yml",
            text,
        )?)),
        "knowledge-scope" => versioned(u64::from(crate::project_upgrade::reads_moved_setting(
            ".hive/config/knowledge-scope.yml",
            text,
        )?)),
        _ => Ok(None),
    }
}

/// User-root settings and knowledge files.
fn read_user_config(kind: &str, text: &str, scratch: &Path) -> Result<Option<u64>, String> {
    let versioned = |found: u64| Ok::<_, String>(Some(found));
    match kind {
        "rag-trust" => {
            let config = scratch.join(".hive/config");
            std::fs::create_dir_all(&config).map_err(|error| error.to_string())?;
            std::fs::write(config.join("rag-trust.json"), text).map_err(|e| e.to_string())?;
            let found = hive_wiki::store::RagStore::open(scratch)
                .and_then(|store| store.reads_rag_trust())
                .map_err(|error| error.to_string())?;
            versioned(u64::from(found))
        }
        "custom-subagent-profile" => versioned(u64::from(
            crate::custom_agent_cli::reads_custom_agent_profile(text.as_bytes())?,
        )),
        "custom-subagent-ownership" => {
            let config = scratch.join(".hive/config/custom-subagents");
            std::fs::create_dir_all(&config).map_err(|error| error.to_string())?;
            std::fs::write(config.join("OWNERSHIP.json"), text).map_err(|e| e.to_string())?;
            versioned(u64::from(
                crate::custom_agent_cli::reads_custom_agent_ledger(scratch)?,
            ))
        }
        "graphify-code-consent" => versioned(u64::from(crate::knowledge::reads_graphify_consent(
            scratch, text,
        )?)),
        "rule-coexistence" => {
            let config = scratch.join(".hive/config");
            std::fs::create_dir_all(&config).map_err(|error| error.to_string())?;
            std::fs::write(config.join("rule-coexistence.json"), text)
                .map_err(|e| e.to_string())?;
            hive_wiki::rule_gate::load_coexistence(scratch).map_err(|e| e.to_string())?;
            let found: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
            versioned(found["schema_version"].as_u64().unwrap_or(0))
        }
        "knowledge-graph-export" => versioned(u64::from(hive_wiki::graph::reads_graph_export(
            scratch,
            text.as_bytes(),
        )?)),
        "knowledge-optimize-draft" => versioned(u64::from(crate::knowledge::reads_optimize_draft(
            scratch, text,
        )?)),
        "knowledge-optimize-schedule" => versioned(u64::from(
            crate::knowledge::reads_optimize_schedule(scratch, text)?,
        )),
        "knowledge-optimize-deprecated" => versioned(u64::from(
            crate::knowledge::reads_deprecated_list(scratch, text)?,
        )),
        "hades-registry" => {
            let state = scratch.join(".hive/state");
            std::fs::create_dir_all(&state).map_err(|error| error.to_string())?;
            std::fs::write(state.join("hades-registry.json"), text).map_err(|e| e.to_string())?;
            let registry = crate::cleanup::registry::load(scratch)?;
            versioned(u64::from(registry.schema_version))
        }
        _ => Ok(None),
    }
}

/// State records, role and run documents and backup manifests.
fn read_state_record(kind: &str, text: &str, scratch: &Path) -> Result<Option<u64>, String> {
    let versioned = |found: u64| Ok::<_, String>(Some(found));
    match kind {
        "host-settings" => {
            let state = scratch.join(".hive/state");
            std::fs::create_dir_all(&state).map_err(|e| e.to_string())?;
            std::fs::write(state.join("host-settings.json"), text).map_err(|e| e.to_string())?;
            versioned(u64::from(
                crate::user_setup::host_settings_ledger::reads_ledger(scratch)?,
            ))
        }
        "host-memory" => {
            let state = scratch.join(".hive/state");
            std::fs::create_dir_all(&state).map_err(|e| e.to_string())?;
            std::fs::write(state.join("host-memory.json"), text).map_err(|e| e.to_string())?;
            versioned(u64::from(crate::user_setup::claude_memory::reads_decision(
                scratch,
            )?))
        }
        "claude-statusline-record" | "claude-browser-deny-record" => {
            let owner = kind.trim_end_matches("-record");
            let state = scratch.join(".hive/state");
            std::fs::create_dir_all(&state).map_err(|e| e.to_string())?;
            std::fs::write(state.join(format!("{owner}.json")), text).map_err(|e| e.to_string())?;
            versioned(u64::from(
                crate::user_setup::host_settings_ledger::reads_owner_record(scratch, owner)?,
            ))
        }
        "team-role" => {
            let frontmatter: Value =
                serde_json::from_str(text.lines().nth(1).ok_or("role without frontmatter")?)
                    .map_err(|e| e.to_string())?;
            let role_id = frontmatter["role_id"]
                .as_str()
                .ok_or("role without role_id")?;
            let document = hive_core::role::RoleDocument::parse(text.as_bytes(), role_id)
                .map_err(|e| e.to_string())?;
            document.validate_runtime().map_err(|e| e.to_string())?;
            versioned(u64::from(document.profile().schema_version))
        }
        "run-handoff" => {
            let frontmatter: Value =
                serde_json::from_str(text.lines().nth(1).ok_or("handoff without frontmatter")?)
                    .map_err(|e| e.to_string())?;
            let run_id = frontmatter["run_id"]
                .as_str()
                .ok_or("handoff without run_id")?;
            let roles = frontmatter["handoffs"]
                .as_object()
                .ok_or("handoff without entries")?;
            for role_id in roles.keys() {
                crate::role::handoff_entry(text.as_bytes(), role_id, run_id)
                    .map_err(|e| e.message().to_owned())?;
            }
            versioned(
                frontmatter["schema_version"]
                    .as_u64()
                    .ok_or("no schema_version")?,
            )
        }
        "user-install-backup" => versioned(u64::from(
            crate::user_install::reads_user_backup_manifest(text.as_bytes())?,
        )),
        _ => Ok(None),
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
    assert!(read_count >= 60, "{read_count}");
}
