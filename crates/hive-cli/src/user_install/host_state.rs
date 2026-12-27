//! Internal host state implementation.

use cap_std::fs::Dir;

use super::{
    authenticated_antigravity_stage_tree, env, expected_host_state_after, insert_regular_tree_file,
    installed_file_permissions, persist_backup, portable, probe_host_snapshot,
    read_installed_manifest, read_optional_regular, read_optional_regular_tree, read_optional_tree,
    render_codex_marketplace, sha256_digest, write_atomic_with_permissions, AntigravityHostState,
    AntigravityPluginState, ClaudeHostState, ClaudeMarketplaceState, ClaudePluginState,
    CodexHostState, CodexMarketplaceState, CodexPluginState, CommandOutput, CommandRunner,
    HostMutation, HostStateSnapshot, HostTransitionPhase, InstallError, Path, PathBuf,
    PendingHostTransition, PluginSwitch, QualifiedExecutable, RegularTree, UserArguments,
    UserBackupManifest, UserHost, UserPlan, ANTIGRAVITY_SOURCE_RELATIVE,
    ANTIGRAVITY_STAGE_RELATIVE, COMMAND_OUTPUT_LIMIT, COMMAND_TIMEOUT, MAX_USER_FILE_BYTES,
};

pub(super) fn codex_compensation_command(mutation: HostMutation) -> &'static [&'static str] {
    match mutation {
        HostMutation::CodexMarketplaceAdded => {
            &["plugin", "marketplace", "remove", "aigent-hive", "--json"]
        }
        HostMutation::CodexPluginAdded => {
            &["plugin", "remove", "aigent-hive@aigent-hive", "--json"]
        }
        HostMutation::CodexPluginRefreshed => {
            &["plugin", "add", "aigent-hive@aigent-hive", "--json"]
        }
        HostMutation::ClaudeMarketplaceAdded
        | HostMutation::ClaudePluginInstalled
        | HostMutation::ClaudeMarketplaceRefreshed
        | HostMutation::ClaudePluginRefreshed
        | HostMutation::AntigravityPluginInstalled
        | HostMutation::AntigravityPluginRefreshed => unreachable!("Codex mutation required"),
    }
}

pub(super) fn probe_codex_state_if_required(
    arguments: &UserArguments,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<Option<CodexHostState>, InstallError> {
    if arguments.host != UserHost::Codex {
        return Ok(None);
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Codex executable is missing".to_owned())
    })?;
    probe_codex_state(executable, runner).map(Some)
}

pub(super) fn probe_codex_state(
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<CodexHostState, InstallError> {
    let marketplace_command = ["plugin", "marketplace", "list", "--json"];
    let marketplaces = run_codex_probe(executable, &marketplace_command, runner)?;
    let marketplace = parse_codex_marketplace_state(&marketplaces)?;
    // Codex lists plugins only from registered marketplaces, so without Hive's marketplace
    // there is nothing to ask for (a first install).
    let plugin = if marketplace.is_some() {
        parse_codex_plugin_state(&list_codex_hive_plugin(executable, runner)?)?
    } else {
        None
    };
    Ok(CodexHostState {
        marketplace,
        plugin,
    })
}

/// OV170-260: list only Hive's marketplace. Codex 0.179 can hang when it lists every
/// marketplace at once, so another marketplace must not decide whether Hive can update.
/// Only a Codex that rejects the option gets the full listing; a timeout never does.
fn list_codex_hive_plugin(
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<Vec<u8>, InstallError> {
    let narrow = ["plugin", "list", "--json", "--marketplace", "aigent-hive"];
    let output = run_codex_probe_output(executable, &narrow, runner)?;
    if !output.success && rejects_marketplace_option(&output) {
        return run_codex_probe(executable, &narrow[..3], runner);
    }
    codex_probe_stdout(&narrow, output)
}

/// The argument error of an older Codex: exit code 2 and a message naming the option.
fn rejects_marketplace_option(output: &CommandOutput) -> bool {
    output.exit_code == Some(2)
        && String::from_utf8_lossy(&output.stderr).contains("unexpected argument '--marketplace'")
}

pub(super) fn run_codex_probe(
    executable: &QualifiedExecutable,
    command: &[&str],
    runner: &impl CommandRunner,
) -> Result<Vec<u8>, InstallError> {
    codex_probe_stdout(
        command,
        run_codex_probe_output(executable, command, runner)?,
    )
}

fn run_codex_probe_output(
    executable: &QualifiedExecutable,
    command: &[&str],
    runner: &impl CommandRunner,
) -> Result<CommandOutput, InstallError> {
    runner
        .run(executable, command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
        .map_err(|error| {
            InstallError::Unsupported(format!(
                "Codex structured state probe `{}` failed: {error}",
                command.join(" ")
            ))
        })
}

fn codex_probe_stdout(command: &[&str], output: CommandOutput) -> Result<Vec<u8>, InstallError> {
    if !output.success {
        return Err(InstallError::Unsupported(format!(
            "Codex structured state probe exited unsuccessfully: {}",
            sanitized_command_diagnostic(command, &output)
        )));
    }
    Ok(output.stdout)
}

pub(super) fn probe_claude_state_if_required(
    arguments: &UserArguments,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<Option<ClaudeHostState>, InstallError> {
    if arguments.host != UserHost::Claude {
        return Ok(None);
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Claude executable is missing".to_owned())
    })?;
    probe_claude_state(executable, runner).map(Some)
}

pub(super) fn probe_claude_state(
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<ClaudeHostState, InstallError> {
    let marketplace_command = ["plugin", "marketplace", "list", "--json"];
    let plugin_command = ["plugin", "list", "--json"];
    let marketplaces = run_claude_probe(executable, &marketplace_command, runner)?;
    let plugins = run_claude_probe(executable, &plugin_command, runner)?;
    Ok(ClaudeHostState {
        marketplace: parse_claude_marketplace_state(&marketplaces)?,
        plugin: parse_claude_plugin_state(&plugins)?,
    })
}

pub(super) fn probe_antigravity_state_if_required(
    arguments: &UserArguments,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<Option<AntigravityHostState>, InstallError> {
    if arguments.host != UserHost::Antigravity {
        return Ok(None);
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Antigravity executable is missing".to_owned())
    })?;
    probe_antigravity_state(executable, runner).map(Some)
}

pub(super) fn probe_antigravity_state(
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<AntigravityHostState, InstallError> {
    let command = ["plugin", "list"];
    let output = runner
        .run(executable, &command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
        .map_err(|error| {
            InstallError::Unsupported(format!(
                "Antigravity structured state probe `{}` failed: {error}",
                command.join(" ")
            ))
        })?;
    if !output.success {
        return Err(InstallError::Unsupported(format!(
            "Antigravity structured state probe exited unsuccessfully: {}",
            sanitized_command_diagnostic(&command, &output)
        )));
    }
    if !antigravity_list_is_machine_readable(&output.stdout) {
        // Antigravity 1.5 prints a human list by default; its `--json` form is the
        // machine-readable one (OV170-067). 1.2 printed JSON without the flag.
        let command = ["plugin", "list", "--json"];
        let output = runner
            .run(executable, &command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
            .map_err(|error| {
                InstallError::Unsupported(format!(
                    "Antigravity structured state probe `{}` failed: {error}",
                    command.join(" ")
                ))
            })?;
        if !output.success {
            return Err(InstallError::Unsupported(format!(
                "Antigravity structured state probe exited unsuccessfully: {}",
                sanitized_command_diagnostic(&command, &output)
            )));
        }
        return parse_antigravity_plugin_state(&output.stdout)
            .map(|plugin| AntigravityHostState { plugin });
    }
    parse_antigravity_plugin_state(&output.stdout).map(|plugin| AntigravityHostState { plugin })
}

pub(super) fn antigravity_list_is_machine_readable(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        text.trim() == "No imported plugins."
            || serde_json::from_str::<serde_json::Value>(text).is_ok()
    })
}

pub(super) fn parse_antigravity_plugin_state(
    bytes: &[u8],
) -> Result<Option<AntigravityPluginState>, InstallError> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        InstallError::Verification(
            "Antigravity plugin state probe returned non-UTF-8 output".to_owned(),
        )
    })?;
    if text.trim() == "No imported plugins." {
        return Ok(None);
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| {
        InstallError::Verification(
            "Antigravity plugin state probe returned malformed structured output".to_owned(),
        )
    })?;
    if let Some(entries) = value.as_array() {
        return parse_antigravity_installed_plugins(entries);
    }
    let entries = value
        .get("imports")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            InstallError::Verification(
                "Antigravity plugin state probe omitted imports[]".to_owned(),
            )
        })?;
    let mut matched = entries.iter().filter(|entry| {
        entry.get("name").and_then(serde_json::Value::as_str) == Some("aigent-hive")
    });
    let first = matched.next();
    if matched.next().is_some() {
        return Err(InstallError::Verification(
            "Antigravity plugin state probe returned duplicate aigent-hive entries".to_owned(),
        ));
    }
    first
        .map(|entry| {
            let source = entry.get("source").and_then(serde_json::Value::as_str);
            let switch = entry.get("enabled").and_then(serde_json::Value::as_bool);
            let imported_at = entry.get("importedAt").and_then(serde_json::Value::as_str);
            let components = entry
                .get("components")
                .and_then(serde_json::Value::as_array)
                .and_then(|components| {
                    components
                        .iter()
                        .map(serde_json::Value::as_str)
                        .map(|component| component.map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                });
            match (source, imported_at, components) {
                (Some(source), Some(_), Some(components)) => Ok(AntigravityPluginState {
                    source: source.to_owned(),
                    components,
                    enabled: switch.unwrap_or(true),
                    switch_reported: switch.is_some(),
                }),
                _ => Err(InstallError::Verification(
                    "Antigravity aigent-hive plugin state omitted required fields".to_owned(),
                )),
            }
        })
        .transpose()
}

/// Antigravity 1.5 `plugin list --json`: one object per installed plugin with `name`,
/// `enabled`, `source` and component arrays such as `skills` (OV170-067).
fn parse_antigravity_installed_plugins(
    entries: &[serde_json::Value],
) -> Result<Option<AntigravityPluginState>, InstallError> {
    let mut matched = entries.iter().filter(|entry| {
        entry.get("name").and_then(serde_json::Value::as_str) == Some("aigent-hive")
    });
    let first = matched.next();
    if matched.next().is_some() {
        return Err(InstallError::Verification(
            "Antigravity plugin state probe returned duplicate aigent-hive entries".to_owned(),
        ));
    }
    let Some(entry) = first else {
        return Ok(None);
    };
    let source = entry.get("source").and_then(serde_json::Value::as_str);
    let enabled = entry.get("enabled").and_then(serde_json::Value::as_bool);
    let (Some(source), Some(enabled)) = (source, enabled) else {
        return Err(InstallError::Verification(
            "Antigravity aigent-hive plugin state omitted required fields".to_owned(),
        ));
    };
    // Antigravity 1.5.21 still lists the components of a disabled plugin; the flag is kept
    // apart so an update can keep the user's choice.
    let components = ["skills", "agents", "hooks", "mcpServers"]
        .into_iter()
        .filter(|key| {
            entry
                .get(*key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| !items.is_empty())
        })
        .map(str::to_owned)
        .collect();
    Ok(Some(AntigravityPluginState {
        source: source.to_owned(),
        components,
        enabled,
        switch_reported: true,
    }))
}

pub(super) fn expected_antigravity_plugin_state() -> AntigravityPluginState {
    AntigravityPluginState {
        source: "antigravity".to_owned(),
        components: vec!["skills".to_owned(), "hooks".to_owned()],
        enabled: true,
        switch_reported: true,
    }
}

/// Plugin registrations earlier published releases wrote (`harness/setup/
/// legacy-antigravity-plugin-shapes.json`). An update accepts them as Hive-owned prior state
/// and re-registers the current shape; any other shape stays a conflict.
const LEGACY_ANTIGRAVITY_PLUGIN_SHAPES: &str =
    include_str!("../../../../harness/setup/legacy-antigravity-plugin-shapes.json");

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyAntigravityShapes {
    schema_version: u32,
    #[allow(dead_code)]
    note: String,
    shapes: Vec<LegacyAntigravityShape>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyAntigravityShape {
    source: String,
    components: Vec<String>,
    #[allow(dead_code)]
    written_by: String,
}

pub(super) fn legacy_antigravity_plugin_states() -> &'static [AntigravityPluginState] {
    static STATES: std::sync::OnceLock<Vec<AntigravityPluginState>> = std::sync::OnceLock::new();
    STATES.get_or_init(|| {
        let registry: LegacyAntigravityShapes =
            serde_json::from_str(LEGACY_ANTIGRAVITY_PLUGIN_SHAPES)
                .expect("embedded legacy Antigravity plugin shapes");
        assert_eq!(
            registry.schema_version, 1,
            "legacy Antigravity plugin shapes schema"
        );
        registry
            .shapes
            .into_iter()
            .map(|shape| AntigravityPluginState {
                source: shape.source,
                components: shape.components,
                enabled: true,
                switch_reported: true,
            })
            .collect()
    })
}

/// The current registration or one an earlier published release wrote, compared as a set of
/// components and whether or not the user turned the plugin off.
pub(super) fn known_antigravity_plugin_state(state: &AntigravityPluginState) -> bool {
    state.same_shape(&expected_antigravity_plugin_state())
        || legacy_antigravity_plugin_states()
            .iter()
            .any(|legacy| state.same_shape(legacy))
}

pub(super) fn run_claude_probe(
    executable: &QualifiedExecutable,
    command: &[&str],
    runner: &impl CommandRunner,
) -> Result<Vec<u8>, InstallError> {
    let output = runner
        .run(executable, command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
        .map_err(|error| {
            InstallError::Unsupported(format!(
                "Claude structured state probe `{}` failed: {error}",
                command.join(" ")
            ))
        })?;
    if !output.success {
        return Err(InstallError::Unsupported(format!(
            "Claude structured state probe exited unsuccessfully: {}",
            sanitized_command_diagnostic(command, &output)
        )));
    }
    Ok(output.stdout)
}

pub(super) fn parse_claude_marketplace_state(
    bytes: &[u8],
) -> Result<Option<ClaudeMarketplaceState>, InstallError> {
    let entries: Vec<serde_json::Value> = serde_json::from_slice(bytes).map_err(|_| {
        InstallError::Verification(
            "Claude marketplace state probe returned malformed JSON".to_owned(),
        )
    })?;
    let mut matched = entries.iter().filter(|entry| {
        entry.get("name").and_then(serde_json::Value::as_str) == Some("aigent-hive")
    });
    let first = matched.next();
    if matched.next().is_some() {
        return Err(InstallError::Verification(
            "Claude marketplace state probe returned duplicate aigent-hive entries".to_owned(),
        ));
    }
    first
        .map(|entry| {
            let source = entry.get("source").and_then(serde_json::Value::as_str);
            let path = entry.get("path").and_then(serde_json::Value::as_str);
            match (source, path) {
                (Some(source), Some(path)) => Ok(ClaudeMarketplaceState {
                    source: source.to_owned(),
                    path: normalize_host_path(path),
                }),
                _ => Err(InstallError::Verification(
                    "Claude aigent-hive marketplace state omitted source or path".to_owned(),
                )),
            }
        })
        .transpose()
}

pub(super) fn parse_claude_plugin_state(
    bytes: &[u8],
) -> Result<Option<ClaudePluginState>, InstallError> {
    let entries: Vec<serde_json::Value> = serde_json::from_slice(bytes).map_err(|_| {
        InstallError::Verification("Claude plugin state probe returned malformed JSON".to_owned())
    })?;
    let mut matched = entries.iter().filter(|entry| {
        entry.get("id").and_then(serde_json::Value::as_str) == Some("aigent-hive@aigent-hive")
    });
    let first = matched.next();
    if matched.next().is_some() {
        return Err(InstallError::Verification(
            "Claude plugin state probe returned duplicate aigent-hive entries".to_owned(),
        ));
    }
    first
        .map(|entry| {
            let version = entry.get("version").and_then(serde_json::Value::as_str);
            let enabled = entry.get("enabled").and_then(serde_json::Value::as_bool);
            let scope = entry.get("scope").and_then(serde_json::Value::as_str);
            match (version, enabled, scope) {
                (Some(version), Some(enabled), Some(scope)) => Ok(ClaudePluginState {
                    version: version.to_owned(),
                    enabled,
                    scope: scope.to_owned(),
                }),
                _ => Err(InstallError::Verification(
                    "Claude aigent-hive plugin state omitted version, enabled, or scope".to_owned(),
                )),
            }
        })
        .transpose()
}

pub(super) fn parse_codex_marketplace_state(
    bytes: &[u8],
) -> Result<Option<CodexMarketplaceState>, InstallError> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| {
        InstallError::Verification(
            "Codex marketplace state probe returned malformed JSON".to_owned(),
        )
    })?;
    let entries = value
        .get("marketplaces")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            InstallError::Verification(
                "Codex marketplace state probe omitted marketplaces[]".to_owned(),
            )
        })?;
    let mut matched = entries.iter().filter(|entry| {
        entry.get("name").and_then(serde_json::Value::as_str) == Some("aigent-hive")
    });
    let first = matched.next();
    if matched.next().is_some() {
        return Err(InstallError::Verification(
            "Codex marketplace state probe returned duplicate aigent-hive entries".to_owned(),
        ));
    }
    first
        .map(|entry| {
            entry
                .get("root")
                .and_then(serde_json::Value::as_str)
                .map(|root| CodexMarketplaceState {
                    root: normalize_host_path(root),
                })
                .ok_or_else(|| {
                    InstallError::Verification(
                        "Codex aigent-hive marketplace state omitted root".to_owned(),
                    )
                })
        })
        .transpose()
}

pub(super) fn parse_codex_plugin_state(
    bytes: &[u8],
) -> Result<Option<CodexPluginState>, InstallError> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| {
        InstallError::Verification("Codex plugin state probe returned malformed JSON".to_owned())
    })?;
    let entries = value
        .get("installed")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            InstallError::Verification("Codex plugin state probe omitted installed[]".to_owned())
        })?;
    let mut matched = entries.iter().filter(|entry| {
        entry.get("pluginId").and_then(serde_json::Value::as_str) == Some("aigent-hive@aigent-hive")
    });
    let first = matched.next();
    if matched.next().is_some() {
        return Err(InstallError::Verification(
            "Codex plugin state probe returned duplicate aigent-hive entries".to_owned(),
        ));
    }
    first
        .map(|entry| {
            let version = entry.get("version").and_then(serde_json::Value::as_str);
            let enabled = entry.get("enabled").and_then(serde_json::Value::as_bool);
            let source_path = entry
                .get("source")
                .and_then(|source| source.get("path"))
                .and_then(serde_json::Value::as_str);
            let marketplace_source = entry
                .get("marketplaceSource")
                .and_then(|source| source.get("source"))
                .and_then(serde_json::Value::as_str);
            match (version, enabled, source_path, marketplace_source) {
                (Some(version), Some(enabled), Some(source_path), Some(marketplace_source)) => {
                    Ok(CodexPluginState {
                        version: version.to_owned(),
                        enabled,
                        source_path: normalize_host_path(source_path),
                        marketplace_source: normalize_host_path(marketplace_source),
                    })
                }
                _ => Err(InstallError::Verification(
                    "Codex aigent-hive plugin state omitted required fields".to_owned(),
                )),
            }
        })
        .transpose()
}

pub(super) fn expected_codex_marketplace_root(
    arguments: &UserArguments,
) -> Result<String, InstallError> {
    arguments
        .user_root
        .join(".hive")
        .join("marketplaces")
        .join("codex")
        .to_str()
        .map(normalize_host_path)
        .ok_or_else(|| {
            InstallError::Unsupported("Codex marketplace path is not valid UTF-8".to_owned())
        })
}

pub(super) fn expected_codex_plugin_source_path(
    arguments: &UserArguments,
) -> Result<String, InstallError> {
    arguments
        .user_root
        .join(".hive")
        .join("marketplaces")
        .join("codex")
        .join("plugins")
        .join("aigent-hive")
        .to_str()
        .map(normalize_host_path)
        .ok_or_else(|| {
            InstallError::Unsupported("Codex plugin source path is not valid UTF-8".to_owned())
        })
}

pub(super) fn expected_claude_marketplace_path(
    arguments: &UserArguments,
) -> Result<String, InstallError> {
    arguments
        .user_root
        .join(".hive")
        .join("marketplaces")
        .join("claude")
        .to_str()
        .map(normalize_host_path)
        .ok_or_else(|| {
            InstallError::Unsupported("Claude marketplace path is not valid UTF-8".to_owned())
        })
}

pub(super) fn normalize_host_path(path: &str) -> String {
    #[cfg(windows)]
    {
        let normalized = path.replace('/', "\\");
        if let Some(rest) = normalized.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = normalized.strip_prefix(r"\\?\") {
            rest.to_owned()
        } else {
            normalized
        }
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

pub(super) fn expected_antigravity_source_path(
    arguments: &UserArguments,
) -> Result<String, InstallError> {
    arguments
        .user_root
        .join(ANTIGRAVITY_SOURCE_RELATIVE)
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            InstallError::Unsupported(
                "Antigravity plugin source path is not valid UTF-8".to_owned(),
            )
        })
}

pub(super) fn validate_codex_prestate(
    arguments: &UserArguments,
    state: Option<&CodexHostState>,
) -> Result<(), InstallError> {
    let Some(state) = state else {
        return Ok(());
    };
    let expected_marketplace = expected_codex_marketplace_root(arguments)?;
    if state.plugin.is_some() && state.marketplace.is_none() {
        return Err(InstallError::Conflict(
            "Codex aigent-hive plugin exists without its structured marketplace state".to_owned(),
        ));
    }
    if state
        .marketplace
        .as_ref()
        .is_some_and(|marketplace| marketplace.root != expected_marketplace)
    {
        return Err(InstallError::Conflict(
            "Codex aigent-hive marketplace is bound to an unexpected root".to_owned(),
        ));
    }
    if state
        .plugin
        .as_ref()
        .is_some_and(|plugin| plugin.marketplace_source != expected_marketplace || !plugin.enabled)
    {
        return Err(InstallError::Conflict(
            "Codex aigent-hive plugin source or enabled state cannot be restored exactly"
                .to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_codex_activation(
    arguments: &UserArguments,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    if arguments.host != UserHost::Codex {
        return Ok(());
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Codex executable is missing".to_owned())
    })?;
    let state = probe_codex_state(executable, runner)?;
    let marketplace_root = expected_codex_marketplace_root(arguments)?;
    let plugin_source = expected_codex_plugin_source_path(arguments)?;
    let marketplace_valid = state
        .marketplace
        .as_ref()
        .is_some_and(|marketplace| marketplace.root == marketplace_root);
    let plugin_valid = state.plugin.as_ref().is_some_and(|plugin| {
        plugin.version == env!("CARGO_PKG_VERSION")
            && plugin.enabled
            && plugin.source_path == plugin_source
            && plugin.marketplace_source == marketplace_root
    });
    if marketplace_valid && plugin_valid {
        Ok(())
    } else {
        Err(InstallError::Verification(
            "Codex structured state probe did not confirm activated aigent-hive state".to_owned(),
        ))
    }
}

pub(super) fn validate_claude_prestate(
    arguments: &UserArguments,
    state: Option<&ClaudeHostState>,
) -> Result<(), InstallError> {
    let Some(state) = state else {
        return Ok(());
    };
    let expected_path = expected_claude_marketplace_path(arguments)?;
    if state.plugin.is_some() && state.marketplace.is_none() {
        return Err(InstallError::Conflict(
            "Claude aigent-hive plugin exists without its structured marketplace state".to_owned(),
        ));
    }
    if state.marketplace.as_ref().is_some_and(|marketplace| {
        marketplace.source != "directory" || marketplace.path != expected_path
    }) && dangling_claude_marketplace_path(arguments, Some(state))?.is_none()
    {
        return Err(InstallError::Conflict(
            "Claude aigent-hive marketplace is bound to an unexpected source".to_owned(),
        ));
    }
    if state
        .plugin
        .as_ref()
        .is_some_and(|plugin| plugin.scope != "user")
    {
        return Err(InstallError::Conflict(
            "Claude aigent-hive plugin is not installed at user scope".to_owned(),
        ));
    }
    Ok(())
}

/// Returns the registered path of a leaked `aigent-hive` directory marketplace that cannot
/// load and is safe to replace: no Hive ownership manifest claims it, its volume root (drive
/// or share) is reachable, and the registered path itself no longer exists. An unreachable
/// volume may only be unplugged, so that registration is refused as before.
pub(super) fn dangling_claude_marketplace_path(
    arguments: &UserArguments,
    state: Option<&ClaudeHostState>,
) -> Result<Option<String>, InstallError> {
    let Some(marketplace) = state.and_then(|state| state.marketplace.as_ref()) else {
        return Ok(None);
    };
    let path = Path::new(&marketplace.path);
    if marketplace.source != "directory"
        || marketplace.path == expected_claude_marketplace_path(arguments)?
        || !path.is_absolute()
        || read_optional_regular(
            &arguments.root_cap,
            Path::new(".hive/install/claude.json"),
            MAX_USER_FILE_BYTES,
        )?
        .is_some()
    {
        return Ok(None);
    }
    let volume_reachable = path
        .ancestors()
        .last()
        .is_some_and(|root| std::fs::metadata(root).is_ok_and(|metadata| metadata.is_dir()));
    let absent = matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    );
    Ok((volume_reachable && absent).then(|| marketplace.path.clone()))
}

/// Removes a dangling Claude `aigent-hive` registration before the transaction starts and
/// returns the re-probed prestate. The unloadable registration is not restored on rollback.
pub(super) fn remove_dangling_claude_marketplace(
    arguments: &UserArguments,
    state: Option<ClaudeHostState>,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<Option<ClaudeHostState>, InstallError> {
    let Some(state) = state else {
        return Ok(None);
    };
    if dangling_claude_marketplace_path(arguments, Some(&state))?.is_none() {
        return Ok(Some(state));
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Claude executable is missing".to_owned())
    })?;
    if state.plugin.is_some() {
        // An unloadable plugin may report failure even after uninstalling; the re-probe
        // decides, and a still-listed plugin aborts before the marketplace is touched.
        let _ = runner.run(
            executable,
            &[
                "plugin",
                "uninstall",
                "aigent-hive@aigent-hive",
                "--scope",
                "user",
            ],
            COMMAND_TIMEOUT,
            COMMAND_OUTPUT_LIMIT,
        );
        if probe_claude_state(executable, runner)?.plugin.is_some() {
            return Err(InstallError::Conflict(
                "Claude dangling aigent-hive plugin could not be uninstalled; external state was preserved"
                    .to_owned(),
            ));
        }
    }
    // A leaked registration may live only in Claude's known-marketplace list, which
    // `--scope user` leaves in place; without a scope Claude removes it everywhere.
    let command = ["plugin", "marketplace", "remove", "aigent-hive"];
    let output = runner
        .run(executable, &command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
        .map_err(|error| {
            InstallError::Unsupported(format!(
                "Claude dangling aigent-hive marketplace removal failed: {error}"
            ))
        })?;
    if !output.success {
        return Err(InstallError::Unsupported(format!(
            "Claude dangling aigent-hive marketplace removal exited unsuccessfully: {}",
            sanitized_command_diagnostic(&command, &output)
        )));
    }
    let observed = probe_claude_state(executable, runner)?;
    if observed.marketplace.is_some() || observed.plugin.is_some() {
        return Err(InstallError::Conflict(
            "Claude dangling aigent-hive registration was not removed; external state was preserved"
                .to_owned(),
        ));
    }
    Ok(Some(observed))
}

pub(super) fn validate_claude_activation(
    arguments: &UserArguments,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    if arguments.host != UserHost::Claude {
        return Ok(());
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Claude executable is missing".to_owned())
    })?;
    let state = probe_claude_state(executable, runner)?;
    let expected_path = expected_claude_marketplace_path(arguments)?;
    let marketplace_valid = state.marketplace.as_ref().is_some_and(|marketplace| {
        marketplace.source == "directory" && marketplace.path == expected_path
    });
    let plugin_valid = state.plugin.as_ref().is_some_and(|plugin| {
        plugin.version == env!("HIVE_PACKAGE_VERSION") && plugin.enabled && plugin.scope == "user"
    });
    if marketplace_valid && plugin_valid {
        Ok(())
    } else {
        Err(InstallError::Verification(
            "Claude structured state probe did not confirm activated aigent-hive state".to_owned(),
        ))
    }
}

pub(super) fn validate_antigravity_prestate(
    arguments: &UserArguments,
    plan: &UserPlan,
    state: Option<&AntigravityHostState>,
) -> Result<(), InstallError> {
    if arguments.host != UserHost::Antigravity {
        return Ok(());
    }
    let plugin = state.and_then(|state| state.plugin.as_ref());
    if plugin.is_some_and(|plugin| !known_antigravity_plugin_state(plugin)) {
        return Err(InstallError::Conflict(
            "Antigravity aigent-hive plugin has an unsupported native registration shape"
                .to_owned(),
        ));
    }
    let observed_stage =
        read_optional_regular_tree(&arguments.root_cap, Path::new(ANTIGRAVITY_STAGE_RELATIVE))?;
    match (&plan.expected_antigravity_stage, &observed_stage) {
        (None, None) if plugin.is_none() => Ok(()),
        (None, _) => Err(InstallError::Conflict(
            "Antigravity aigent-hive namespace is occupied without authenticated Hive ownership"
                .to_owned(),
        )),
        (Some(expected), Some(observed)) if expected == observed => {
            if plugin.is_some() && !plan.prior_antigravity_activation_source {
                return Err(InstallError::Conflict(
                    "Antigravity aigent-hive plugin is registered without an authenticated Hive source bundle"
                        .to_owned(),
                ));
            }
            Ok(())
        }
        (Some(expected), observed)
            if plugin.is_none()
                && observed.as_ref().is_none_or(|observed| {
                    observed.files.is_empty()
                        && observed.directories.is_subset(&expected.directories)
                }) =>
        {
            Ok(())
        }
        (Some(_), None) => Err(InstallError::Conflict(STAGE_MISSING.to_owned())),
        (Some(expected), Some(observed)) => Err(InstallError::Conflict(format!(
            "{STAGE_DIFFERS}: {}",
            differing(expected, observed)
        ))),
    }
}

const STAGE_MISSING: &str =
    "Antigravity aigent-hive plugin is registered without its authenticated host stage";
const STAGE_DIFFERS: &str =
    "Antigravity aigent-hive host stage differs from its authenticated prior package";

/// Up to three places where the two folders differ.
fn differing(expected: &RegularTree, observed: &RegularTree) -> String {
    let files = observed
        .files
        .iter()
        .filter(|(path, bytes)| expected.files.get(*path) != Some(*bytes))
        .map(|(path, _)| path);
    let lost = expected
        .files
        .keys()
        .filter(|path| !observed.files.contains_key(*path));
    let folders = observed.directories.difference(&expected.directories);
    files
        .chain(lost)
        .chain(folders)
        .take(3)
        .map(|path| portable(path))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the install record says Antigravity's own copy holds, and what it holds. `None`: there is
/// no copy, or no record of this layout to compare it with.
type StageComparison = Option<(RegularTree, RegularTree, Vec<PathBuf>)>;

fn compare_stage(root: &Dir) -> Result<StageComparison, InstallError> {
    let host = UserHost::Antigravity;
    let Some(manifest) =
        read_installed_manifest(root, Path::new(".hive/install/antigravity.json"), host)?
    else {
        return Ok(None);
    };
    let source = format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json");
    if !manifest.entries.iter().any(|entry| entry.path == source) {
        return Ok(None);
    }
    let Some((observed, other)) = read_optional_tree(root, Path::new(ANTIGRAVITY_STAGE_RELATIVE))?
    else {
        return Ok(None);
    };
    Ok(authenticated_antigravity_stage_tree(root, Some(&manifest))?
        .map(|expected| (expected, observed, other)))
}

/// Whether Antigravity's own copy differs from the install record. Antigravity deletes the whole
/// copy with its registration, so a removal first saves what is not Hive's (OV170-388).
pub(super) fn stage_differs(root: &Dir) -> Result<bool, InstallError> {
    Ok(
        compare_stage(root)?.is_some_and(|(expected, observed, other)| {
            let emptied =
                observed.files.is_empty() && observed.directories.is_subset(&expected.directories);
            !other.is_empty() || (observed != expected && !emptied)
        }),
    )
}

/// Whether the copy differs only by files of Hive that were changed or deleted.
pub(super) fn stage_can_be_settled(root: &Dir) -> bool {
    // Anything that cannot be compared keeps the installer's own refusal.
    let Ok(Some((expected, observed, other))) = compare_stage(root) else {
        return false;
    };
    other.is_empty()
        && observed.files != expected.files
        && observed.files.contains_key(Path::new("plugin.json"))
        && observed
            .files
            .keys()
            .all(|path| expected.files.contains_key(path))
        && observed.directories.is_subset(&expected.directories)
}

/// A removal lists and saves every item of the copy by name and must not go through a link, so
/// a copy it cannot list completely stops it before anything changes.
pub(super) fn require_listable_stage(root: &Dir) -> Result<(), InstallError> {
    let Some((tree, other)) = read_optional_tree(root, Path::new(ANTIGRAVITY_STAGE_RELATIVE))?
    else {
        return Ok(());
    };
    let unnamed = tree
        .files
        .keys()
        .chain(&tree.directories)
        .chain(&other)
        .find(|path| path.to_str().is_none());
    match unnamed {
        None => Ok(()),
        Some(path) => Err(InstallError::Conflict(format!(
            "Antigravity plugin stage contains a name Hive cannot list: {}",
            path.display()
        ))),
    }
}

/// What the user can do about a refusal that a repair of Hive does not end (OV170-388).
pub(super) fn next_step(action: &str, message: &str, korean: bool) -> Option<String> {
    let folder = format!("~/{ANTIGRAVITY_STAGE_RELATIVE}");
    let starts = |text: &str| message.starts_with(text);
    let (ko, en) = if starts(STAGE_DIFFERS)
        || starts("Antigravity plugin stage contains")
        || starts("Antigravity plugin stage exceeds")
    {
        (
            format!("{folder} 폴더에서 Hive가 설치하지 않은 항목을 다른 폴더로 옮긴 뒤 같은 명령을 다시 실행하세요."),
            format!("Move the items Hive did not install out of {folder}, then run the same command again."),
        )
    } else if starts("Antigravity plugin stage must be a no-follow directory") {
        (
            format!("{folder} 자리에 폴더가 아닌 링크나 파일이 있습니다. 다른 곳으로 옮기고 `agy plugin uninstall aigent-hive`를 실행한 뒤 같은 명령을 다시 실행하세요."),
            format!("{folder} is a link or a file, not a folder. Move it elsewhere, run `agy plugin uninstall aigent-hive`, then run the same command again."),
        )
    } else if starts(STAGE_MISSING) {
        (
            "`agy plugin uninstall aigent-hive`를 실행한 뒤 같은 명령을 다시 실행하세요."
                .to_owned(),
            "Run `agy plugin uninstall aigent-hive`, then run the same command again.".to_owned(),
        )
    } else if action == "UninstallHiveUser"
        && starts(
            "user installation path must be a bounded no-follow regular file: .hive/marketplaces/",
        )
    {
        (
            "이 자리에 있는 폴더나 링크를 다른 곳으로 옮긴 뒤 같은 명령을 다시 실행하세요."
                .to_owned(),
            "Move the folder or link in that place elsewhere, then run the same command again."
                .to_owned(),
        )
    } else if action == "UninstallHiveUser" && file_locked_or_busy(message) {
        (
            "Hive를 쓰는 앱을 모두 닫은 뒤 같은 명령을 다시 실행하세요.".to_owned(),
            "Close every app that uses Hive, then run the same command again.".to_owned(),
        )
    } else {
        return None;
    };
    Some(if korean { ko } else { en })
}

pub(super) fn validate_installed_host(
    arguments: &UserArguments,
    plan: &UserPlan,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<PluginSwitch, InstallError> {
    match arguments.host {
        UserHost::Codex => validate_codex_activation(arguments, Some(executable), runner)
            .map(|()| PluginSwitch::On),
        UserHost::Claude => validate_claude_activation(arguments, Some(executable), runner)
            .map(|()| PluginSwitch::On),
        UserHost::Antigravity => {
            validate_antigravity_activation(arguments, plan, Some(executable), runner)
        }
    }
}

pub(super) fn validate_antigravity_activation(
    arguments: &UserArguments,
    plan: &UserPlan,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<PluginSwitch, InstallError> {
    if arguments.host != UserHost::Antigravity {
        return Ok(PluginSwitch::On);
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified Antigravity executable is missing".to_owned())
    })?;
    let state = probe_antigravity_state(executable, runner)?;
    // The enabled flag is the user's; the transaction compares it with the state before.
    let Some(plugin) = state
        .plugin
        .filter(|plugin| plugin.same_shape(&expected_antigravity_plugin_state()))
    else {
        return Err(InstallError::Verification(
            "Antigravity structured state probe did not confirm activated aigent-hive state"
                .to_owned(),
        ));
    };
    validate_antigravity_stage(arguments, plan)?;
    Ok(match (plugin.enabled, plugin.switch_reported) {
        (false, _) => PluginSwitch::Off,
        (true, true) => PluginSwitch::On,
        (true, false) => PluginSwitch::Unreported,
    })
}

pub(super) fn planned_antigravity_stage(plan: &UserPlan) -> RegularTree {
    let source = Path::new(ANTIGRAVITY_SOURCE_RELATIVE);
    let mut expected = RegularTree::default();
    for (path, planned) in &plan.files {
        let Ok(relative) = path.strip_prefix(source) else {
            continue;
        };
        insert_regular_tree_file(&mut expected, relative, planned.bytes.clone());
    }
    expected
}

pub(super) fn validate_antigravity_stage(
    arguments: &UserArguments,
    plan: &UserPlan,
) -> Result<(), InstallError> {
    let expected = planned_antigravity_stage(plan);
    let observed =
        read_optional_regular_tree(&arguments.root_cap, Path::new(ANTIGRAVITY_STAGE_RELATIVE))?
            .ok_or_else(|| {
                InstallError::Verification(
                    "Antigravity native plugin staging directory is missing".to_owned(),
                )
            })?;
    if observed != expected {
        return Err(InstallError::Verification(
            "Antigravity native plugin staging differs from the authenticated source tree"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Windows refuses to move a folder that a running app keeps open (`Access is denied`, or a
/// sharing or lock violation). Closing the host app and retrying is the whole fix.
fn host_folder_locked(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["access is denied", "(os error 5)"]
        .iter()
        .any(|marker| lower.contains(marker))
        || file_locked_or_busy(text)
}

/// A file another process holds open or locked: Windows sharing or lock violation (os error 32
/// or 33) and "resource busy" (os error 16, Node `EBUSY`). The one list for host command output
/// and for Hive's own reads and writes of host files (#407 defect 14).
pub(crate) fn file_locked_or_busy(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "(os error 32)",
        "(os error 33)",
        "(os error 16)",
        "being used by another process",
        "another process has locked a portion",
        "resource busy",
        "ebusy",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

pub(super) fn sanitized_command_diagnostic(command: &[&str], output: &CommandOutput) -> String {
    let invalid_marketplace_source = [output.stdout.as_slice(), output.stderr.as_slice()]
        .iter()
        .any(|bytes| {
            String::from_utf8_lossy(bytes).contains(
                "Invalid marketplace source format. Try: owner/repo, https://..., or ./path",
            )
        });
    let reason = if invalid_marketplace_source {
        "invalid-marketplace-source (host rejected the marketplace path format)"
    } else if [output.stdout.as_slice(), output.stderr.as_slice()]
        .iter()
        .any(|bytes| host_folder_locked(&String::from_utf8_lossy(bytes)))
    {
        "host-folder-locked (the host app holds its own folder open)"
    } else {
        "unclassified"
    };
    format!(
        "argv=`{}`; exit-code={}; reason={reason}; output-bytes={}; output-digest={}; stderr-bytes={}; stderr-digest={}",
        command.join(" "),
        output.exit_code.map_or_else(|| "unknown".to_owned(), |code| code.to_string()),
        output.stdout.len(),
        sha256_digest(&output.stdout),
        output.stderr.len(),
        sha256_digest(&output.stderr)
    )
}

pub(super) fn compensate_host_mutations(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &mut UserBackupManifest,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
    allow_dangling_codex_recovery: bool,
) -> Result<(), InstallError> {
    restore_missing_codex_marketplace_manifest(arguments, backup)?;
    if backup.pending_host_transition.is_some() {
        let executable = executable.ok_or_else(|| {
            InstallError::Internal("qualified recovery host executable is missing".to_owned())
        })?;
        resolve_pending_host_transition(
            arguments,
            backup_relative,
            backup,
            executable,
            runner,
            allow_dangling_codex_recovery,
        )?;
    }
    if backup.host_mutations.is_empty() {
        return Ok(());
    }
    let executable = executable.ok_or_else(|| {
        InstallError::Internal("qualified recovery host executable is missing".to_owned())
    })?;
    match arguments.host {
        UserHost::Codex => {
            let desired = backup.codex_state_before.clone().ok_or_else(|| {
                InstallError::Verification(
                    "Codex transaction backup omitted the pre-mutation structured state".to_owned(),
                )
            })?;
            reconcile_codex_state(
                arguments,
                backup_relative,
                backup,
                &desired,
                executable,
                runner,
            )?;
        }
        UserHost::Claude => {
            let desired = backup.claude_state_before.clone().ok_or_else(|| {
                InstallError::Verification(
                    "Claude transaction backup omitted the pre-mutation structured state"
                        .to_owned(),
                )
            })?;
            reconcile_claude_state(
                arguments,
                backup_relative,
                backup,
                &desired,
                executable,
                runner,
            )?;
        }
        UserHost::Antigravity => {
            let desired = backup.antigravity_state_before.clone().ok_or_else(|| {
                InstallError::Verification(
                    "Antigravity transaction backup omitted the pre-mutation structured state"
                        .to_owned(),
                )
            })?;
            reconcile_antigravity_state(
                arguments,
                backup_relative,
                backup,
                &desired,
                executable,
                runner,
            )?;
        }
    }
    backup.host_mutations.clear();
    backup.host_owned_state = None;
    backup.pending_host_transition = None;
    backup.codex_plugin_was_latent_before_marketplace_add = false;
    persist_backup(arguments, backup_relative, backup)?;
    Ok(())
}

/// Codex cannot list a registered marketplace whose manifest is gone (codex-cli 0.178.0 still
/// removes it by name, checked 2026-12-16). When a
/// confirmed Hive marketplace registration outlived the Hive-created manifest, put back the
/// exact recorded installed bytes so compensation can probe and remove the registration;
/// the later file restore deletes them again.
pub(super) fn restore_missing_codex_marketplace_manifest(
    arguments: &UserArguments,
    backup: &UserBackupManifest,
) -> Result<(), InstallError> {
    if arguments.host != UserHost::Codex
        || backup
            .codex_state_before
            .as_ref()
            .is_none_or(|before| before.marketplace.is_some())
        || !backup
            .host_mutations
            .contains(&HostMutation::CodexMarketplaceAdded)
    {
        return Ok(());
    }
    let manifest = Path::new(".hive/marketplaces/codex/.agents/plugins/marketplace.json");
    let bytes = render_codex_marketplace();
    let recorded = backup.entries.iter().any(|entry| {
        Path::new(&entry.path) == manifest
            && !entry.existed
            && entry.installed_digest.as_deref() == Some(sha256_digest(&bytes).as_str())
    });
    if !recorded
        || read_optional_regular(&arguments.root_cap, manifest, MAX_USER_FILE_BYTES)?.is_some()
    {
        return Ok(());
    }
    write_atomic_with_permissions(
        &arguments.root_cap,
        manifest,
        &bytes,
        installed_file_permissions(false),
        None,
        None,
    )
}

pub(super) fn resolve_pending_host_transition(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &mut UserBackupManifest,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
    explicit_recovery: bool,
) -> Result<(), InstallError> {
    let pending = backup
        .pending_host_transition
        .as_ref()
        .ok_or_else(|| InstallError::Internal("pending host transition is missing".to_owned()))?;
    // An unchanged distinct prestate needs no compensation. This does not attribute
    // success or adopt the expected after-state, which could belong to another actor.
    if explicit_recovery
        && pending.phase == HostTransitionPhase::Forward
        && pending.before != pending.after
        && probe_host_snapshot(arguments.host, executable, runner)
            .is_ok_and(|observed| observed == pending.before)
    {
        backup.pending_host_transition = None;
        persist_backup(arguments, backup_relative, backup)?;
        return Ok(());
    }
    // A refresh reinstalls the same Hive plugin, so its recorded before and after match
    // and the observed state cannot tell whether it ran. While the host still shows that
    // registered state, nothing needs compensation: the next update repeats the refresh.
    if explicit_recovery
        && pending.phase == HostTransitionPhase::Forward
        && is_refresh(pending.mutation)
        && pending.before == pending.after
        && probe_host_snapshot(arguments.host, executable, runner)
            .is_ok_and(|observed| observed == pending.before)
    {
        backup.pending_host_transition = None;
        persist_backup(arguments, backup_relative, backup)?;
        return Ok(());
    }
    // OV170-085: a compensation step starts from Hive's own confirmed state. When the host
    // still shows exactly that state, the step did not take effect, so dropping the pending
    // record lets reconciliation repeat it. Its target state is never adopted here: another
    // actor could have produced it, so that case stays preserved for the user.
    if explicit_recovery
        && pending.phase == HostTransitionPhase::Compensation
        && backup.host_owned_state.as_ref() == Some(&pending.before)
        && probe_host_snapshot(arguments.host, executable, runner)
            .is_ok_and(|observed| observed == pending.before)
    {
        backup.pending_host_transition = None;
        persist_backup(arguments, backup_relative, backup)?;
        return Ok(());
    }
    if explicit_recovery && is_recoverable_dangling_codex_marketplace(arguments, backup)? {
        let probe_error = probe_host_snapshot(arguments.host, executable, runner)
            .err()
            .ok_or_else(|| {
                InstallError::Conflict(
                    "pending Codex marketplace transition still has a structured host state; external state was preserved"
                        .to_owned(),
                )
            })?;
        if !is_dangling_codex_marketplace_probe(&probe_error) {
            return Err(InstallError::Conflict(format!(
                "unresolved {:?} host transition {:?} cannot be attributed during recovery; external state was preserved",
                pending.phase, pending.mutation
            )));
        }
        let command = codex_compensation_command(HostMutation::CodexMarketplaceAdded);
        let output = runner
            .run(executable, command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
            .map_err(|error| {
                InstallError::Unsupported(format!(
                    "Codex Hive marketplace recovery command failed: {error}"
                ))
            })?;
        if !output.success {
            return Err(InstallError::Unsupported(format!(
                "Codex Hive marketplace recovery command exited unsuccessfully: {}",
                sanitized_command_diagnostic(command, &output)
            )));
        }
        let observed = probe_host_snapshot(arguments.host, executable, runner)?;
        if observed != pending.before {
            return Err(InstallError::Conflict(
                "Codex Hive marketplace recovery did not restore the authenticated pre-transaction state; external state was preserved"
                    .to_owned(),
            ));
        }
        backup.host_mutations.clear();
        backup.host_owned_state = None;
        backup.pending_host_transition = None;
        backup.codex_plugin_was_latent_before_marketplace_add = false;
        persist_backup(arguments, backup_relative, backup)?;
        return Ok(());
    }
    Err(InstallError::Conflict(format!(
        "unresolved {:?} host transition {:?} cannot be attributed during recovery; external state was preserved",
        pending.phase, pending.mutation
    )))
}

fn is_refresh(mutation: HostMutation) -> bool {
    matches!(
        mutation,
        HostMutation::CodexPluginRefreshed
            | HostMutation::ClaudeMarketplaceRefreshed
            | HostMutation::ClaudePluginRefreshed
            | HostMutation::AntigravityPluginRefreshed
    )
}

pub(super) fn is_recoverable_dangling_codex_marketplace(
    arguments: &UserArguments,
    backup: &UserBackupManifest,
) -> Result<bool, InstallError> {
    let Some(pending) = backup.pending_host_transition.as_ref() else {
        return Ok(false);
    };
    if arguments.host != UserHost::Codex
        || pending.phase != HostTransitionPhase::Forward
        || pending.mutation != HostMutation::CodexMarketplaceAdded
        || !backup.host_mutations.is_empty()
        || backup.host_owned_state.is_some()
    {
        return Ok(false);
    }
    let Some(before) = backup.codex_state_before.as_ref() else {
        return Ok(false);
    };
    if before.marketplace.is_some() || before.plugin.is_some() {
        return Ok(false);
    }
    let expected_before = HostStateSnapshot::Codex(before.clone());
    let expected_after = expected_host_state_after(
        arguments,
        HostMutation::CodexMarketplaceAdded,
        &expected_before,
    )?;
    if pending.before != expected_before || pending.after != expected_after {
        return Ok(false);
    }
    let manifest = Path::new(".hive/marketplaces/codex/.agents/plugins/marketplace.json");
    Ok(read_optional_regular(&arguments.root_cap, manifest, MAX_USER_FILE_BYTES)?.is_none())
}

pub(super) fn is_dangling_codex_marketplace_probe(error: &InstallError) -> bool {
    matches!(error, InstallError::Unsupported(message)
        if message.starts_with("Codex structured state probe exited unsuccessfully:")
            && message.contains("argv=`plugin marketplace list --json`"))
}

pub(super) struct CompensationContext<'a, R: CommandRunner> {
    arguments: &'a UserArguments,
    backup_relative: &'a Path,
    backup: &'a mut UserBackupManifest,
    executable: &'a QualifiedExecutable,
    runner: &'a R,
}

pub(super) fn reconcile_codex_state(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &mut UserBackupManifest,
    desired: &CodexHostState,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    let owned = backup.host_owned_state.clone().ok_or_else(|| {
        InstallError::Verification(
            "confirmed host mutations omitted their exact owned state".to_owned(),
        )
    })?;
    let observed = probe_host_snapshot(arguments.host, executable, runner)?;
    if observed != owned {
        return Err(InstallError::Conflict(
            "host state drifted after Hive's confirmed transition; recovery preserved external state"
                .to_owned(),
        ));
    }
    let HostStateSnapshot::Codex(mut current) = owned else {
        return Err(InstallError::Internal(
            "Codex compensation received non-Codex state".to_owned(),
        ));
    };
    let latent_plugin = backup.codex_plugin_was_latent_before_marketplace_add;
    let mut context = CompensationContext {
        arguments,
        backup_relative,
        backup,
        executable,
        runner,
    };
    if current.marketplace != desired.marketplace {
        if current.plugin.is_some() && !latent_plugin {
            let mut after = current.clone();
            after.plugin = None;
            current = run_codex_reconciliation_step(
                &mut context,
                codex_compensation_command(HostMutation::CodexPluginAdded),
                HostMutation::CodexPluginAdded,
                &current,
                &after,
            )?;
        }
        if current.marketplace.is_some() {
            let mut after = current.clone();
            after.marketplace = None;
            if latent_plugin {
                after.plugin = None;
            }
            current = run_codex_reconciliation_step(
                &mut context,
                codex_compensation_command(HostMutation::CodexMarketplaceAdded),
                HostMutation::CodexMarketplaceAdded,
                &current,
                &after,
            )?;
        }
        if let Some(marketplace) = desired.marketplace.as_ref() {
            let command = [
                "plugin",
                "marketplace",
                "add",
                marketplace.root.as_str(),
                "--json",
            ];
            let mut after = current.clone();
            after.marketplace = Some(marketplace.clone());
            current = run_codex_reconciliation_step(
                &mut context,
                &command,
                HostMutation::CodexMarketplaceAdded,
                &current,
                &after,
            )?;
        }
    }
    if current.plugin != desired.plugin {
        let command = if desired.plugin.is_some() {
            codex_compensation_command(HostMutation::CodexPluginRefreshed)
        } else {
            codex_compensation_command(HostMutation::CodexPluginAdded)
        };
        let mut after = current.clone();
        after.plugin.clone_from(&desired.plugin);
        current = run_codex_reconciliation_step(
            &mut context,
            command,
            HostMutation::CodexPluginRefreshed,
            &current,
            &after,
        )?;
    }
    if current == *desired {
        Ok(())
    } else {
        Err(InstallError::Verification(format!(
            "Codex compensation did not restore the pre-mutation structured state for {}",
            arguments.host.as_str()
        )))
    }
}

pub(super) fn reconcile_claude_state(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &mut UserBackupManifest,
    desired: &ClaudeHostState,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    let owned = backup.host_owned_state.clone().ok_or_else(|| {
        InstallError::Verification(
            "confirmed host mutations omitted their exact owned state".to_owned(),
        )
    })?;
    let observed = probe_host_snapshot(arguments.host, executable, runner)?;
    if observed != owned {
        return Err(InstallError::Conflict(
            "host state drifted after Hive's confirmed transition; recovery preserved external state"
                .to_owned(),
        ));
    }
    let HostStateSnapshot::Claude(mut current) = owned else {
        return Err(InstallError::Internal(
            "Claude compensation received non-Claude state".to_owned(),
        ));
    };
    let mut context = CompensationContext {
        arguments,
        backup_relative,
        backup,
        executable,
        runner,
    };
    current = reconcile_claude_marketplace(&mut context, current, desired)?;
    if !same_claude_registration(current.plugin.as_ref(), desired.plugin.as_ref()) {
        if current.plugin.is_some() {
            let mut after = current.clone();
            after.plugin = None;
            current = run_claude_reconciliation_step(
                &mut context,
                &[
                    "plugin",
                    "uninstall",
                    "aigent-hive@aigent-hive",
                    "--scope",
                    "user",
                ],
                HostMutation::ClaudePluginInstalled,
                &current,
                &after,
            )?;
        }
        if let Some(plugin) = desired.plugin.as_ref() {
            let mut after = current.clone();
            // Compensation runs before the file restore, so `install` registers the version
            // the Hive marketplace on disk names now; `realign_claude_plugin_version` returns
            // to the prior version after the restore (OV170-241).
            after.plugin = Some(ClaudePluginState {
                version: claude_marketplace_file_version(arguments)?
                    .unwrap_or_else(|| plugin.version.clone()),
                enabled: true,
                ..plugin.clone()
            });
            current = run_claude_reconciliation_step(
                &mut context,
                &[
                    "plugin",
                    "install",
                    "aigent-hive@aigent-hive",
                    "--scope",
                    "user",
                ],
                HostMutation::ClaudePluginInstalled,
                &current,
                &after,
            )?;
            if !plugin.enabled {
                let mut after = current.clone();
                after.plugin = Some(ClaudePluginState {
                    enabled: false,
                    ..after.plugin.clone().unwrap_or_else(|| plugin.clone())
                });
                current = run_claude_reconciliation_step(
                    &mut context,
                    &[
                        "plugin",
                        "disable",
                        "aigent-hive@aigent-hive",
                        "--scope",
                        "user",
                    ],
                    HostMutation::ClaudePluginRefreshed,
                    &current,
                    &after,
                )?;
            }
        }
    }
    if current.marketplace == desired.marketplace
        && same_claude_registration(current.plugin.as_ref(), desired.plugin.as_ref())
    {
        Ok(())
    } else {
        Err(InstallError::Verification(format!(
            "Claude compensation did not restore the pre-mutation structured state for {}",
            arguments.host.as_str()
        )))
    }
}

/// The same Claude registration apart from its version (OV170-241). The version follows the
/// Hive marketplace files, which the rollback restores only after host compensation.
fn same_claude_registration(
    current: Option<&ClaudePluginState>,
    desired: Option<&ClaudePluginState>,
) -> bool {
    match (current, desired) {
        (None, None) => true,
        (Some(current), Some(desired)) => {
            current.enabled == desired.enabled && current.scope == desired.scope
        }
        _ => false,
    }
}

const CLAUDE_MARKETPLACE_MANIFEST: &str =
    ".hive/marketplaces/claude/.claude-plugin/marketplace.json";

/// The plugin version the Hive Claude marketplace on disk names, which `plugin install` and
/// `plugin update` register; `None` when the file is absent or names no version.
pub(super) fn claude_marketplace_file_version(
    arguments: &UserArguments,
) -> Result<Option<String>, InstallError> {
    let Some(bytes) = read_optional_regular(
        &arguments.root_cap,
        Path::new(CLAUDE_MARKETPLACE_MANIFEST),
        MAX_USER_FILE_BYTES,
    )?
    else {
        return Ok(None);
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| {
        InstallError::Verification("Hive Claude marketplace manifest is malformed JSON".to_owned())
    })?;
    Ok(value
        .get("plugins")
        .and_then(serde_json::Value::as_array)
        .and_then(|plugins| {
            plugins.iter().find(|plugin| {
                plugin.get("name").and_then(serde_json::Value::as_str) == Some("aigent-hive")
            })
        })
        .and_then(|plugin| plugin.get("version"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned))
}

/// After the rollback restored the Hive marketplace files, register the Claude plugin version
/// the transaction started from again (OV170-241). Compensation reinstalled from the newer
/// files, and Claude Code reuses the cache folder still named after the earlier version, so
/// `plugin update` brings back the exact earlier copy. Only Hive's own registration with the
/// earlier enabled state and scope is touched; anything else stays as the user left it.
pub(super) fn realign_claude_plugin_version(
    arguments: &UserArguments,
    backup: &UserBackupManifest,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    if arguments.host != UserHost::Claude {
        return Ok(());
    }
    let Some(desired) = backup
        .claude_state_before
        .as_ref()
        .and_then(|state| state.plugin.as_ref())
    else {
        return Ok(());
    };
    let Some(executable) = executable else {
        return Ok(());
    };
    let observed = probe_claude_state(executable, runner)?;
    let Some(current) = observed.plugin.as_ref() else {
        return Ok(());
    };
    if current.version == desired.version || !same_claude_registration(Some(current), Some(desired))
    {
        return Ok(());
    }
    for command in [
        &["plugin", "marketplace", "update", "aigent-hive"][..],
        &[
            "plugin",
            "update",
            "aigent-hive@aigent-hive",
            "--scope",
            "user",
        ][..],
    ] {
        let output = runner
            .run(executable, command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
            .map_err(|error| {
                InstallError::Unsupported(format!(
                    "Claude plugin version realignment `{}` failed: {error}",
                    command.join(" ")
                ))
            })?;
        if !output.success {
            return Err(InstallError::Unsupported(format!(
                "Claude plugin version realignment exited unsuccessfully: {}",
                sanitized_command_diagnostic(command, &output)
            )));
        }
    }
    let realigned = probe_claude_state(executable, runner)?;
    if realigned
        .plugin
        .as_ref()
        .is_some_and(|plugin| plugin.version == desired.version)
    {
        Ok(())
    } else {
        Err(InstallError::Verification(format!(
            "Claude plugin stayed at a newer version than {} after the rollback; run hive update again",
            desired.version
        )))
    }
}

pub(super) fn reconcile_claude_marketplace(
    context: &mut CompensationContext<'_, impl CommandRunner>,
    mut current: ClaudeHostState,
    desired: &ClaudeHostState,
) -> Result<ClaudeHostState, InstallError> {
    if current.marketplace == desired.marketplace {
        return Ok(current);
    }
    if current.plugin.is_some() {
        let mut after = current.clone();
        after.plugin = None;
        current = run_claude_reconciliation_step(
            context,
            &[
                "plugin",
                "uninstall",
                "aigent-hive@aigent-hive",
                "--scope",
                "user",
            ],
            HostMutation::ClaudePluginInstalled,
            &current,
            &after,
        )?;
    }
    if current.marketplace.is_some() {
        let mut after = current.clone();
        after.marketplace = None;
        current = run_claude_reconciliation_step(
            context,
            &["plugin", "marketplace", "remove", "aigent-hive"],
            HostMutation::ClaudeMarketplaceAdded,
            &current,
            &after,
        )?;
    }
    if let Some(marketplace) = desired.marketplace.as_ref() {
        let command = [
            "plugin",
            "marketplace",
            "add",
            marketplace.path.as_str(),
            "--scope",
            "user",
        ];
        let mut after = current.clone();
        after.marketplace = Some(marketplace.clone());
        current = run_claude_reconciliation_step(
            context,
            &command,
            HostMutation::ClaudeMarketplaceAdded,
            &current,
            &after,
        )?;
    }
    Ok(current)
}

pub(super) fn reconcile_antigravity_state(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &mut UserBackupManifest,
    desired: &AntigravityHostState,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    let owned = backup.host_owned_state.clone().ok_or_else(|| {
        InstallError::Verification(
            "confirmed Antigravity mutation omitted its exact owned state".to_owned(),
        )
    })?;
    let observed = probe_host_snapshot(arguments.host, executable, runner)?;
    if observed != owned {
        return Err(InstallError::Conflict(
            "Antigravity state drifted after Hive's confirmed transition; recovery preserved external state"
                .to_owned(),
        ));
    }
    let HostStateSnapshot::Antigravity(mut current) = owned else {
        return Err(InstallError::Internal(
            "Antigravity compensation received non-Antigravity state".to_owned(),
        ));
    };
    let mut context = CompensationContext {
        arguments,
        backup_relative,
        backup,
        executable,
        runner,
    };
    if desired.plugin.is_none() && current.plugin.is_some() {
        let mut after = current.clone();
        after.plugin = None;
        current = run_antigravity_reconciliation_step(
            &mut context,
            &["plugin", "uninstall", "aigent-hive"],
            HostMutation::AntigravityPluginInstalled,
            &current,
            &after,
        )?;
    } else if desired.plugin.is_some() {
        // OV170-115: Antigravity copies the plugin source at install time. Put the earlier
        // source bytes back first, so the reinstall restores the earlier registration exactly
        // (an older release's `["skills"]`, not the current `["skills", "hooks"]`).
        super::restore_backup_files_under(
            context.arguments,
            context.backup_relative,
            context.backup,
            Path::new(super::ANTIGRAVITY_SOURCE_RELATIVE),
        )?;
        let source_path = expected_antigravity_source_path(arguments)?;
        let validate_command = ["plugin", "validate", source_path.as_str()];
        let output = runner
            .run(
                executable,
                &validate_command,
                COMMAND_TIMEOUT,
                COMMAND_OUTPUT_LIMIT,
            )
            .map_err(|error| {
                InstallError::Internal(format!(
                    "Antigravity compensation validation failed: {error}"
                ))
            })?;
        if !output.success {
            return Err(InstallError::Internal(format!(
                "Antigravity compensation validation returned a non-success result: {}",
                sanitized_command_diagnostic(&validate_command, &output)
            )));
        }
        let after = desired.clone();
        current = run_antigravity_reconciliation_step(
            &mut context,
            &["plugin", "install", source_path.as_str()],
            HostMutation::AntigravityPluginRefreshed,
            &current,
            &after,
        )?;
        validate_antigravity_recovered_stage(arguments, context.backup)?;
    }
    if current == *desired {
        Ok(())
    } else {
        Err(InstallError::Verification(
            "Antigravity compensation did not restore the pre-mutation structured state".to_owned(),
        ))
    }
}

pub(super) fn run_antigravity_reconciliation_step(
    context: &mut CompensationContext<'_, impl CommandRunner>,
    command: &[&str],
    mutation: HostMutation,
    before: &AntigravityHostState,
    after: &AntigravityHostState,
) -> Result<AntigravityHostState, InstallError> {
    let before = HostStateSnapshot::Antigravity(before.clone());
    let observed = run_compensation_transition(
        context,
        command,
        mutation,
        &before,
        HostStateSnapshot::Antigravity(after.clone()),
    )?;
    match observed {
        HostStateSnapshot::Antigravity(state) => Ok(state),
        HostStateSnapshot::Codex(_) | HostStateSnapshot::Claude(_) => Err(InstallError::Internal(
            "Antigravity compensation observed another host state".to_owned(),
        )),
    }
}

pub(super) fn validate_antigravity_recovered_stage(
    arguments: &UserArguments,
    backup: &UserBackupManifest,
) -> Result<(), InstallError> {
    let source = Path::new(ANTIGRAVITY_SOURCE_RELATIVE);
    let mut expected = RegularTree::default();
    for entry in &backup.entries {
        if !entry.existed {
            continue;
        }
        let source_path = Path::new(&entry.path);
        let Ok(relative) = source_path.strip_prefix(source) else {
            continue;
        };
        let source_bytes =
            read_optional_regular(&arguments.root_cap, source_path, MAX_USER_FILE_BYTES)?
                .ok_or_else(|| {
                    InstallError::Verification(format!(
                        "restored Antigravity source omitted {}",
                        relative.display()
                    ))
                })?;
        insert_regular_tree_file(&mut expected, relative, source_bytes);
    }
    if expected.files.is_empty() {
        return Err(InstallError::Verification(
            "Antigravity recovery has no authenticated prior source bundle".to_owned(),
        ));
    }
    let observed =
        read_optional_regular_tree(&arguments.root_cap, Path::new(ANTIGRAVITY_STAGE_RELATIVE))?
            .ok_or_else(|| {
                InstallError::Verification(
                    "restored Antigravity staging directory is missing".to_owned(),
                )
            })?;
    if observed != expected {
        return Err(InstallError::Verification(
            "restored Antigravity staging differs from the authenticated prior source tree"
                .to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn run_claude_reconciliation_step(
    context: &mut CompensationContext<'_, impl CommandRunner>,
    command: &[&str],
    mutation: HostMutation,
    before: &ClaudeHostState,
    after: &ClaudeHostState,
) -> Result<ClaudeHostState, InstallError> {
    let before = HostStateSnapshot::Claude(before.clone());
    let observed = run_compensation_transition(
        context,
        command,
        mutation,
        &before,
        HostStateSnapshot::Claude(after.clone()),
    )?;
    match observed {
        HostStateSnapshot::Claude(state) => Ok(state),
        HostStateSnapshot::Codex(_) | HostStateSnapshot::Antigravity(_) => Err(
            InstallError::Internal("Claude compensation observed Codex state".to_owned()),
        ),
    }
}

pub(super) fn run_codex_reconciliation_step(
    context: &mut CompensationContext<'_, impl CommandRunner>,
    command: &[&str],
    mutation: HostMutation,
    before: &CodexHostState,
    after: &CodexHostState,
) -> Result<CodexHostState, InstallError> {
    let before = HostStateSnapshot::Codex(before.clone());
    let observed = run_compensation_transition(
        context,
        command,
        mutation,
        &before,
        HostStateSnapshot::Codex(after.clone()),
    )?;
    match observed {
        HostStateSnapshot::Codex(state) => Ok(state),
        HostStateSnapshot::Claude(_) | HostStateSnapshot::Antigravity(_) => Err(
            InstallError::Internal("Codex compensation observed Claude state".to_owned()),
        ),
    }
}

pub(super) fn run_compensation_transition(
    context: &mut CompensationContext<'_, impl CommandRunner>,
    command: &[&str],
    mutation: HostMutation,
    before: &HostStateSnapshot,
    after: HostStateSnapshot,
) -> Result<HostStateSnapshot, InstallError> {
    let observed_before =
        probe_host_snapshot(context.arguments.host, context.executable, context.runner)?;
    if observed_before != *before || context.backup.host_owned_state.as_ref() != Some(before) {
        return Err(InstallError::Conflict(
            "host state drifted immediately before Hive compensation; external state was preserved"
                .to_owned(),
        ));
    }
    context.backup.pending_host_transition = Some(PendingHostTransition {
        mutation,
        phase: HostTransitionPhase::Compensation,
        before: before.clone(),
        after: after.clone(),
    });
    persist_backup(context.arguments, context.backup_relative, context.backup)?;
    let command_result = context.runner.run(
        context.executable,
        command,
        COMMAND_TIMEOUT,
        COMMAND_OUTPUT_LIMIT,
    );
    let observed_after =
        probe_host_snapshot(context.arguments.host, context.executable, context.runner)?;
    if matches!(&command_result, Ok(output) if output.success) && observed_after == after {
        context.backup.host_owned_state = Some(after.clone());
        context.backup.pending_host_transition = None;
        persist_backup(context.arguments, context.backup_relative, context.backup)?;
        return Ok(after);
    }
    match command_result {
        Ok(output) if output.success => Err(InstallError::Internal(format!(
            "{} reconciliation command did not reach its exact structured target state: {}",
            context.arguments.host.as_str(),
            sanitized_command_diagnostic(command, &output)
        ))),
        Ok(output) => Err(InstallError::Internal(format!(
            "{} reconciliation command returned a non-success result and remains unresolved: {}",
            context.arguments.host.as_str(),
            sanitized_command_diagnostic(command, &output)
        ))),
        Err(error) => Err(InstallError::Internal(format!(
            "{} reconciliation command `{}` failed before its exact structured target state was observed: {error}",
            context.arguments.host.as_str(),
            command.join(" ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // #407 결함 14
    #[test]
    fn lock_violation_and_busy_outputs_classify_as_host_folder_locked() {
        for stderr in [
            "Error: failed to rename plugin folder: The process cannot access the file because another process has locked a portion of the file. (os error 33)",
            "Error: failed to rename plugin folder: Device or resource busy (os error 16)",
        ] {
            let output = CommandOutput {
                stderr: stderr.as_bytes().to_vec(),
                exit_code: Some(1),
                success: false,
                stdout: Vec::new(),
            };
            let diagnostic =
                sanitized_command_diagnostic(&["plugin", "install", "source"], &output);
            assert!(
                diagnostic.contains("reason=host-folder-locked"),
                "{stderr} -> {diagnostic}"
            );
        }
    }
}
