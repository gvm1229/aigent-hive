//! Provider-neutral invariants shared by Aigent Hive commands.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::fs;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

pub mod automation_terms;
pub mod autonomous_loop;
pub mod containment;
pub mod custom_agent;
pub mod decision;
pub mod discord_decision;
pub mod disk_floor;
pub mod file_ops;
pub mod flow;
pub mod held_file;
pub mod held_lock;
pub mod hook_events;
pub mod host_receipt;
pub mod host_requirements;
pub mod judge;
pub mod judge_auth;
pub mod korean;
pub mod loop_decision;
pub mod loop_graph;
pub mod mediation;
pub mod model_table;
pub mod native_workflow;
pub mod orchestration;
pub mod overclock;
pub mod policy;
pub mod preferences;
pub mod project_profile;
pub mod project_store;
pub mod provider_bridge;
#[cfg(test)]
mod provider_bridge_docs;
pub mod review_permit;
pub mod role;
pub mod roster;
pub mod run;
pub mod session_context;
pub mod setup;
pub mod slot_ledger;
pub mod state_registry;
pub mod sub_functions;
pub mod token_accounting;
pub mod usage_name_migration;
pub mod usage_policy;
pub mod workspace;
pub mod write_access;

/// Validate a JSON value against one embedded Draft 2020-12 schema.
///
/// # Errors
///
/// Returns a bounded diagnostic when the embedded schema is invalid or the value violates it.
pub fn validate_json_schema(
    schema: &str,
    instance: &serde_json::Value,
    label: &str,
) -> Result<(), String> {
    let schema: serde_json::Value = serde_json::from_str(schema)
        .map_err(|error| format!("embedded {label} schema is invalid JSON: {error}"))?;
    jsonschema::meta::validate(&schema)
        .map_err(|error| format!("embedded {label} schema is invalid: {error}"))?;
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|error| format!("cannot compile embedded {label} schema: {error}"))?;
    validator
        .validate(instance)
        .map_err(|error| format!("{label} violates the JSON Schema contract: {error}"))
}
/// Marker that distinguishes the Hive source workspace from a consumer project.
pub const SOURCE_MARKER_FILE: &str = "hive-source.json";

/// Normalize the macOS-owned `/var` compatibility spelling for no-follow I/O.
///
/// macOS exposes `/var` as its fixed `/private/var` system alias. Filesystem
/// capability walkers correctly reject arbitrary symlink components, but must
/// begin from the physical spelling for this operating-system alias. Other
/// paths and platforms are left byte-for-byte unchanged.
#[must_use]
pub fn normalize_platform_root(path: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(relative) = path.strip_prefix("/var") {
            return Path::new("/private/var").join(relative);
        }
    }
    path.to_owned()
}
/// Errors raised before a command is allowed to mutate a target project.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum TargetGuardError {
    /// The target is the Hive source workspace, where consumer artifacts are forbidden.
    SourceWorkspace { marker: PathBuf },
    /// A target ancestor is a symbolic link, so writes could escape the project.
    SymlinkAncestor { path: PathBuf },
    /// A target path could not be inspected safely.
    PathInspectionFailed { path: PathBuf },
    /// A managed path is not a safe, project-relative lexical path.
    UnsafeRelativePath { path: PathBuf },
    /// A path addresses a namespace that Hive must never inspect or mutate.
    ForbiddenNamespace { path: PathBuf },
}

impl Display for TargetGuardError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceWorkspace { marker } => write!(
                formatter,
                "consumer setup is forbidden in the Hive source workspace: {}",
                marker.display()
            ),
            Self::SymlinkAncestor { path } => {
                write!(
                    formatter,
                    "target path contains a symbolic link: {}",
                    path.display()
                )
            }
            Self::PathInspectionFailed { path } => write!(
                formatter,
                "target path could not be inspected safely: {}",
                path.display()
            ),
            Self::UnsafeRelativePath { path } => {
                write!(
                    formatter,
                    "path must be a safe project-relative path: {}",
                    path.display()
                )
            }
            Self::ForbiddenNamespace { path } => {
                write!(
                    formatter,
                    "Hive must not access foreign namespace: {}",
                    path.display()
                )
            }
        }
    }
}

impl Error for TargetGuardError {}

/// Return the source marker path for a target directory.
#[must_use]
pub fn source_marker_path(target: &Path) -> PathBuf {
    target.join(SOURCE_MARKER_FILE)
}

/// Reject a target directory when it is the Hive source workspace.
///
/// This check must run before setup, render, migration, or update opens any
/// destination file for writing.
///
/// # Errors
///
/// Returns [`TargetGuardError::SourceWorkspace`] when the target contains the
/// Hive source marker.
pub fn ensure_consumer_target(target: &Path) -> Result<(), TargetGuardError> {
    ensure_target_ancestors_are_directories(target)?;
    let marker = source_marker_path(target);
    match fs::symlink_metadata(&marker) {
        Ok(metadata) if metadata.is_file() => {
            return Err(TargetGuardError::SourceWorkspace { marker });
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => {
            return Err(TargetGuardError::PathInspectionFailed { path: marker });
        }
    }
    Ok(())
}

fn ensure_target_ancestors_are_directories(target: &Path) -> Result<(), TargetGuardError> {
    if target
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(TargetGuardError::PathInspectionFailed {
            path: target.to_path_buf(),
        });
    }
    let absolute = if target.is_absolute() {
        target.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|_| TargetGuardError::PathInspectionFailed {
                path: target.to_path_buf(),
            })?
            .join(target)
    };
    let mut ancestors = absolute.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    for ancestor in ancestors {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(TargetGuardError::SymlinkAncestor {
                    path: ancestor.to_path_buf(),
                });
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(TargetGuardError::PathInspectionFailed {
                    path: ancestor.to_path_buf(),
                });
            }
            Ok(_) => {}
            Err(_) => {
                return Err(TargetGuardError::PathInspectionFailed {
                    path: ancestor.to_path_buf(),
                });
            }
        }
    }
    Ok(())
}

/// Validate a path without touching the filesystem.
///
/// Only non-empty relative paths made of normal components are accepted.
/// Foreign runtime and host configuration namespaces are rejected.
///
/// # Errors
///
/// Returns an error for absolute paths, traversal, platform prefixes, empty
/// paths, or forbidden first components.
pub fn validate_project_relative(path: &Path) -> Result<(), TargetGuardError> {
    let portable = validate_relative_lexical(path)?;
    if portable
        .split('/')
        .any(|part| matches!(part, ".omx" | ".omc" | ".codex" | ".claude" | ".agents"))
    {
        return Err(TargetGuardError::ForbiddenNamespace {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Validate one exact Hive-managed host Skill projection path.
///
/// This is the only lexical validation surface that permits a path below a
/// host discovery namespace. It accepts only
/// `.agents/skills/<safe-name>/SKILL.md`,
/// `.agents/skills/<safe-name>/agents/openai.yaml`, or
/// `.claude/skills/<safe-name>/SKILL.md`.
///
/// # Errors
///
/// Returns an error for any unsafe lexical form or any path that is not one
/// exact host Skill projection file.
pub fn validate_hive_skill_projection_relative(path: &Path) -> Result<(), TargetGuardError> {
    let _ = validate_relative_lexical(path)?;
    if !is_hive_skill_projection_path(path) {
        return Err(TargetGuardError::ForbiddenNamespace {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Validate one exact provider-neutral project directive projection path.
///
/// This is the only non-Skill surface that permits Hive writes below
/// `.agents/`. Accepted paths are `.agents/directives/<safe-name>.md`.
///
/// # Errors
///
/// Returns a lexical or forbidden-namespace error for every other path.
pub fn validate_hive_directive_projection_relative(path: &Path) -> Result<(), TargetGuardError> {
    let _ = validate_relative_lexical(path)?;
    if !is_hive_directive_projection_path(path) {
        return Err(TargetGuardError::ForbiddenNamespace {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

fn validate_relative_lexical(path: &Path) -> Result<String, TargetGuardError> {
    let Some(raw) = path.to_str() else {
        return Err(TargetGuardError::UnsafeRelativePath {
            path: path.to_path_buf(),
        });
    };
    #[cfg(windows)]
    let portable = raw.replace('\\', "/");
    #[cfg(not(windows))]
    let portable = raw.to_owned();
    #[cfg(windows)]
    let has_foreign_separator = false;
    #[cfg(not(windows))]
    let has_foreign_separator = raw.contains('\\');
    if portable.is_empty()
        || path.is_absolute()
        || has_foreign_separator
        || portable.contains(':')
        || portable.starts_with("//")
        || portable
            .split('/')
            .any(|part| part.is_empty() || part == "..")
    {
        return Err(TargetGuardError::UnsafeRelativePath {
            path: path.to_path_buf(),
        });
    }
    if path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(TargetGuardError::UnsafeRelativePath {
            path: path.to_path_buf(),
        });
    }
    Ok(portable)
}

/// Return whether a path is one exact Hive-managed host Skill projection.
///
/// Host discovery namespaces remain foreign by default. The only accepted
/// exception is `<host-root>/skills/<safe-name>/SKILL.md` under `.agents` or
/// `.claude`, plus Codex Skill metadata at
/// `.agents/skills/<safe-name>/agents/openai.yaml`. This function never accepts
/// a directory or another file.
#[must_use]
pub fn is_hive_skill_projection_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    #[cfg(windows)]
    let portable = raw.replace('\\', "/");
    #[cfg(not(windows))]
    let portable = raw.to_owned();
    #[cfg(not(windows))]
    if raw.contains('\\') {
        return false;
    }
    is_hive_skill_projection_portable(&portable)
}

/// Return whether a path is one exact Hive-managed project directive.
#[must_use]
pub fn is_hive_directive_projection_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    #[cfg(windows)]
    let portable = raw.replace('\\', "/");
    #[cfg(not(windows))]
    let portable = raw.to_owned();
    let mut components = portable.split('/');
    let (Some(".agents"), Some("directives"), Some(name), None) = (
        components.next(),
        components.next(),
        components.next(),
        components.next(),
    ) else {
        return false;
    };
    let Some(stem) = name.strip_suffix(".md") else {
        return false;
    };
    valid_directive_projection_name(stem)
}

fn is_hive_skill_projection_portable(path: &str) -> bool {
    let parts = path.split('/').collect::<Vec<_>>();
    // Vendored upstream sources travel byte-for-byte under `references/upstream/<source>/`.
    if parts.len() >= 7
        && matches!(parts[0], ".agents" | ".claude")
        && parts[1] == "skills"
        && matches!(
            parts[2],
            "ai-slop-cleaner" | "design-curate" | "humanize-kor"
        )
        && parts[3] == "references"
        && parts[4] == "upstream"
        && parts.len() <= 12
    {
        return valid_skill_projection_name(parts[5])
            && parts[6..].iter().all(|part| valid_vendored_component(part));
    }
    if parts.len() == 5
        && matches!(parts[0], ".agents" | ".claude")
        && parts[1] == "skills"
        && parts[3] == "references"
    {
        return matches!(
            (parts[2], parts[4]),
            // `usage-guard` was renamed in 0.17.0 (OV170-255); kept so authenticated upgrades
            // can remove it.
            ("usage-monitor" | "usage-guard", "control.md" | "sensors.md")
                | (
                    "project-setup",
                    "advanced-setup.md" | "directive-recovery.md" | "structured-choices.md"
                )
                | ("knowledge-recall", "confidential.md")
                | ("knowledge-capture", "ingest.md" | "scan.md")
                | (
                    "knowledge-manage",
                    "cloud.md" | "maintenance.md" | "promote.md" | "transfer.md"
                )
                | (
                    // `run` and `team-execution` retired in 0.17.0; kept so authenticated
                    // upgrades can remove them.
                    "athena" | "run",
                    "checkpoint.md" | "handoff.md" | "resume.md" | "policy-review.md"
                )
                | ("advisor" | "judge", "adversarial.md" | "evidence.md")
                | ("orchestrator", "worker-sessions.md")
                | ("poseidon" | "team-execution", "mediation.md")
                | (
                    "ai-slop-cleaner",
                    "code.md" | "design.md" | "hive-overrides.md" | "writing.md"
                )
                | ("design-curate", "conflicts.md")
                // run-checkpoint retired before 0.16.0; kept so authenticated upgrades can remove it.
                | ("run-checkpoint", "policy-review.md")
                | ("amend-directive", "rule-writing.md" | "transplant.md")
        );
    }
    (parts.len() == 4
        && matches!(parts[0], ".agents" | ".claude")
        && parts[1] == "skills"
        && valid_skill_projection_name(parts[2])
        && parts[3] == "SKILL.md")
        || (parts.len() == 5
            && parts[0] == ".agents"
            && parts[1] == "skills"
            && valid_skill_projection_name(parts[2])
            && parts[3] == "agents"
            && parts[4] == "openai.yaml")
}

fn valid_vendored_component(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        && !name.contains("..")
}

fn valid_skill_projection_name(name: &str) -> bool {
    (2..=63).contains(&name.len())
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_directive_projection_name(name: &str) -> bool {
    (2..=63).contains(&name.len())
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Reject a destination when an existing component below `target` is a symlink.
///
/// # Errors
///
/// Returns [`TargetGuardError::SymlinkAncestor`] for the first symlink found.
pub fn ensure_no_symlink_ancestors(target: &Path, relative: &Path) -> Result<(), TargetGuardError> {
    validate_project_relative(relative)?;
    ensure_no_symlink_ancestors_validated(target, relative)
}

/// Inspect a host-owned edit target without granting Hive ownership of its namespace.
///
/// This read-only hook check may observe foreign host files. Hive mutation callers
/// must still use their narrower namespace and ownership validation.
///
/// # Errors
/// Rejects unsafe lexical paths and existing symlink components.
pub fn inspect_host_edit_path(target: &Path, relative: &Path) -> Result<(), TargetGuardError> {
    let _ = validate_relative_lexical(relative)?;
    ensure_no_symlink_ancestors_validated(target, relative)
}

/// Reject a projected Skill destination when an existing component below
/// `target` is a symlink.
///
/// # Errors
///
/// Returns a lexical validation error unless `relative` is one exact host
/// Skill projection path, or [`TargetGuardError::SymlinkAncestor`] for the
/// first symlink found.
pub fn ensure_no_symlink_ancestors_for_hive_skill_projection(
    target: &Path,
    relative: &Path,
) -> Result<(), TargetGuardError> {
    validate_hive_skill_projection_relative(relative)?;
    ensure_no_symlink_ancestors_validated(target, relative)
}

/// Reject a projected directive destination when an existing component below
/// `target` is a symlink.
///
/// # Errors
///
/// Returns a lexical error unless the path is an exact Hive directive
/// projection, or a symlink error for the first unsafe component.
pub fn ensure_no_symlink_ancestors_for_hive_directive_projection(
    target: &Path,
    relative: &Path,
) -> Result<(), TargetGuardError> {
    validate_hive_directive_projection_relative(relative)?;
    ensure_no_symlink_ancestors_validated(target, relative)
}

fn ensure_no_symlink_ancestors_validated(
    target: &Path,
    relative: &Path,
) -> Result<(), TargetGuardError> {
    let target = normalize_platform_root(target);
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(TargetGuardError::SymlinkAncestor {
                path: target.clone(),
            });
        }
        Ok(metadata) if !metadata.is_dir() => {
            return Err(TargetGuardError::PathInspectionFailed {
                path: target.clone(),
            });
        }
        Ok(_) => {}
        Err(_) => {
            return Err(TargetGuardError::PathInspectionFailed {
                path: target.clone(),
            });
        }
    }
    let mut current = target;
    for component in relative.components() {
        let Component::Normal(part) = component else {
            unreachable!("validated path contains only normal components");
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(TargetGuardError::SymlinkAncestor { path: current });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => {
                return Err(TargetGuardError::PathInspectionFailed { path: current });
            }
        }
    }
    Ok(())
}

/// Return a lowercase SHA-256 digest with the product prefix.
#[must_use]
pub fn sha256_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(71);
    output.push_str("sha256:");
    for byte in digest {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::ensure_no_symlink_ancestors;
    use super::{
        ensure_consumer_target, is_hive_skill_projection_path, sha256_digest, source_marker_path,
        validate_hive_skill_projection_relative, validate_project_relative, TargetGuardError,
    };
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_directory(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_nanos();
        fs::canonicalize(std::env::temp_dir())
            .expect("temporary root should have a stable path")
            .join(format!("aigent-hive-{name}-{}-{nonce}", std::process::id()))
    }

    #[test]
    fn accepts_a_consumer_directory_without_the_source_marker() {
        let target = temporary_directory("consumer");
        fs::create_dir_all(&target).expect("temporary target should be created");

        let result = ensure_consumer_target(&target);

        fs::remove_dir_all(&target).expect("temporary target should be removed");
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn rejects_the_hive_source_workspace_before_mutation() {
        let target = temporary_directory("source");
        fs::create_dir_all(&target).expect("temporary target should be created");
        let marker = source_marker_path(&target);
        fs::write(&marker, b"{}").expect("source marker should be written");

        let result = ensure_consumer_target(&target);

        fs::remove_dir_all(&target).expect("temporary target should be removed");
        assert_eq!(result, Err(TargetGuardError::SourceWorkspace { marker }));
    }

    #[test]
    fn rejects_traversal_absolute_and_foreign_paths() {
        for unsafe_path in [
            "../escape",
            "safe/../escape",
            r"..\escape",
            r"safe\..\escape",
            r"C:\escape",
            "C:escape",
            r"\\server\share",
            "//server/share",
            ".codex/hooks",
            ".claude/hooks",
            ".agents/hooks",
            "nested/.omx/state",
            "nested/.omc/state",
        ] {
            assert!(
                validate_project_relative(PathBuf::from(unsafe_path).as_path()).is_err(),
                "unsafe path was accepted: {unsafe_path}"
            );
        }
        assert!(matches!(
            validate_project_relative(PathBuf::from(".omx/state").as_path()),
            Err(TargetGuardError::ForbiddenNamespace { .. })
        ));
    }

    #[test]
    fn permits_only_exact_safe_host_skill_projection_files() {
        for path in [
            ".agents/skills/hive-simple-question/SKILL.md",
            ".agents/skills/hive-simple-question/agents/openai.yaml",
            ".agents/skills/local-inspect/SKILL.md",
            ".claude/skills/setup-harness/SKILL.md",
            ".agents/skills/project-setup/references/advanced-setup.md",
            ".claude/skills/project-setup/references/directive-recovery.md",
            ".agents/skills/project-setup/references/structured-choices.md",
            ".agents/skills/ai-slop-cleaner/references/hive-overrides.md",
            ".claude/skills/ai-slop-cleaner/references/upstream/hallmark/scripts/sloplint.mjs",
            ".agents/skills/humanize-kor/references/upstream/im-not-ai/references/quick-rules.md",
            ".agents/skills/design-curate/references/upstream/impeccable/scripts/impeccable.cmd",
            ".agents/skills/design-curate/references/upstream/hallmark/references/themes/riso.jpg",
        ] {
            let path = PathBuf::from(path);
            assert!(is_hive_skill_projection_path(&path));
            assert!(
                validate_project_relative(&path).is_err(),
                "generic validation must keep host namespaces forbidden: {path:?}"
            );
            assert!(validate_hive_skill_projection_relative(&path).is_ok());
        }

        for path in [
            ".agents",
            ".agents/skills",
            ".agents/skills/local-inspect",
            ".agents/skills/local-inspect/README.md",
            ".agents/skills/local-inspect/references/extra.md",
            ".agents/skills/amend-directive/references/extra.md",
            ".agents/skills/project-setup/references/extra.md",
            ".agents/skills/ai-slop-cleaner/references/extra.md",
            ".agents/skills/local-inspect/references/upstream/hallmark/SKILL.md",
            ".agents/skills/design-curate/references/upstream/Bad/SKILL.md",
            ".agents/skills/design-curate/references/upstream/hallmark/.hidden",
            ".agents/skills/design-curate/references/upstream/hallmark/a..b",
            ".agents/skills/design-curate/references/upstream/hallmark",
            ".agents/skills/local-inspect/agents",
            ".agents/skills/local-inspect/agents/other.yaml",
            ".claude/skills/local-inspect/agents/openai.yaml",
            ".agents/skills/../outside/SKILL.md",
            ".agents/skills/a/SKILL.md",
            ".agents/skills/Upper/SKILL.md",
            ".agents/skills/bad:name/SKILL.md",
            ".agents/skills/bad\\name/SKILL.md",
            ".claude/hooks/local-inspect/SKILL.md",
            ".codex/skills/local-inspect/SKILL.md",
            "nested/.agents/skills/local-inspect/SKILL.md",
        ] {
            let path = PathBuf::from(path);
            assert!(!is_hive_skill_projection_path(&path), "{path:?}");
            assert!(
                validate_project_relative(&path).is_err(),
                "near-miss host path was accepted: {path:?}"
            );
            assert!(
                validate_hive_skill_projection_relative(&path).is_err(),
                "near-miss projection path was accepted: {path:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn accepts_native_windows_separators_for_internal_relative_paths() {
        let relative = PathBuf::from(".hive").join("knowledge").join("Raw");
        assert!(validate_project_relative(&relative).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symlinked_destination_ancestor() {
        use std::os::unix::fs::symlink;

        let target = temporary_directory("symlink");
        let outside = temporary_directory("outside");
        fs::create_dir_all(&target).expect("target should be created");
        fs::create_dir_all(&outside).expect("outside should be created");
        symlink(&outside, target.join(".hive")).expect("symlink should be created");

        let result =
            ensure_no_symlink_ancestors(&target, PathBuf::from(".hive/config/a").as_path());

        fs::remove_dir_all(&target).expect("target should be removed");
        fs::remove_dir_all(&outside).expect("outside should be removed");
        assert!(matches!(
            result,
            Err(TargetGuardError::SymlinkAncestor { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_target_below_a_symlinked_parent() {
        use std::os::unix::fs::symlink;

        let temporary = temporary_directory("target-parent-symlink");
        fs::create_dir_all(&temporary).expect("temporary root should be created");
        let temporary =
            fs::canonicalize(&temporary).expect("temporary root should have a stable path");
        let actual = temporary.join("actual");
        let target = actual.join("consumer");
        let alias = temporary.join("alias");
        fs::create_dir_all(&target).expect("target should be created");
        symlink(&actual, &alias).expect("parent alias should be created");

        let result = ensure_consumer_target(&alias.join("consumer"));

        fs::remove_dir_all(&temporary).expect("temporary root should be removed");
        assert!(matches!(
            result,
            Err(TargetGuardError::SymlinkAncestor { .. })
        ));
    }

    #[test]
    fn digest_is_stable() {
        assert_eq!(
            sha256_digest(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
