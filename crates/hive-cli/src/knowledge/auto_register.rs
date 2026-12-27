//! First project-scoped record registers its Hive project (OV170-035).
//!
//! A folder with a valid Hive project file `.hive/config/harness.toml` that is missing from
//! `~/.hive/config/projects.yml` is added with the same rules as `hive project registry rebuild`,
//! so the record lands in the project instead of falling back to the user root. A git linked
//! worktree (`.git` is a file pointing at `…/worktrees/<name>`) and a folder without the project
//! file are never added; the refusal names the explicit registry command.

use super::{
    load_project_registry, shared_mutation_target, Path, SharedMutationTarget, Value, WikiError,
    UNREGISTERED_TARGET,
};
use hive_wiki::shared::{canonical_root, register_project, RegisteredProject};
use serde_json::json;
use std::fs;

pub(super) const HARNESS: &str = ".hive/config/harness.toml";
const MAX_GIT_FILE_BYTES: u64 = 4 * 1024;

/// Resolve a record target, registering its Hive project first when it is not listed yet.
///
/// Returns the shared target and, when a registration happened, the added entry.
pub(super) fn shared_record_target(
    target: &Path,
    user_root: &Path,
) -> Result<(SharedMutationTarget, Option<Value>), WikiError> {
    match shared_mutation_target(target, user_root, true) {
        Err(WikiError::InvalidInput(message)) if message == UNREGISTERED_TARGET => {
            let registered = register_record_target(target, user_root)?;
            let shared = shared_mutation_target(target, user_root, true)?;
            Ok((shared, Some(registered)))
        }
        other => other.map(|shared| (shared, None)),
    }
}

/// Register a Hive project folder through the first-record path (project catalog, PR-A).
///
/// Returns the added registry entry, or `None` when the folder was already listed. The same
/// refusals apply: a linked worktree, a folder without the Hive project file, or a project
/// whose Wiki is off is never added.
pub(crate) fn register_hive_project(
    target: &Path,
    user_root: &Path,
) -> Result<Option<Value>, WikiError> {
    shared_record_target(target, user_root).map(|(_, added)| added)
}

fn refusal(reason: &str, scan: &Path, user_root: &Path) -> WikiError {
    WikiError::InvalidInput(format!(
        "{UNREGISTERED_TARGET}; {reason}. To list a Hive project explicitly run `hive project registry rebuild --scan {} --user-root {}`",
        scan.display(),
        user_root.display()
    ))
}

fn register_record_target(target: &Path, user_root: &Path) -> Result<Value, WikiError> {
    let canonical_user = canonical_root(user_root)?;
    let folder = canonical_root(target)?;
    if let Some(main) = linked_worktree_main(&folder) {
        return Err(refusal(
            "this folder is a git linked worktree and is never registered automatically; record from the main checkout",
            &main,
            &canonical_user,
        ));
    }
    let harness = folder.join(HARNESS);
    if !fs::symlink_metadata(&harness).is_ok_and(|metadata| metadata.is_file()) {
        return Err(refusal(
            "this folder has no Hive project file .hive/config/harness.toml",
            &folder,
            &canonical_user,
        ));
    }
    let registration =
        crate::project_upgrade::project_registration(&folder, &harness, &canonical_user).map_err(
            |reason| {
                refusal(
                    &format!("its Hive project file is not usable: {reason}"),
                    &folder,
                    &canonical_user,
                )
            },
        )?;
    if !registration.enabled {
        return Err(refusal(
            "its project Wiki is turned off (wiki_enabled = false)",
            &folder,
            &canonical_user,
        ));
    }
    let registry = load_project_registry(&canonical_user)?;
    if let Some(listed) = registry
        .projects
        .iter()
        .find(|project| project.root == registration.root || project.id == registration.id)
    {
        return Err(refusal(
            &format!(
                "the registry already lists {} ({}) and it is left unchanged",
                listed.id,
                listed.root.display()
            ),
            &folder,
            &canonical_user,
        ));
    }
    let view = registered_view(&registration);
    register_project(&canonical_user, registration)?;
    Ok(view)
}

fn registered_view(project: &RegisteredProject) -> Value {
    json!({
        "id": project.id,
        "root": project.root,
        "enabled": project.enabled,
        "language": project.language,
        "visibility": project.visibility,
    })
}

/// The main checkout of a git linked worktree, or `None` when the folder is not one.
///
/// A linked worktree has a `.git` file `gitdir: <main>/.git/worktrees/<name>`. A submodule's
/// `.git` file points at `.git/modules/…` and is not a linked worktree.
pub(crate) fn linked_worktree_main(folder: &Path) -> Option<std::path::PathBuf> {
    let dot_git = folder.join(".git");
    let metadata = fs::symlink_metadata(&dot_git).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_GIT_FILE_BYTES {
        return None;
    }
    let text = fs::read_to_string(&dot_git).ok()?;
    let gitdir = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let gitdir = if Path::new(gitdir).is_absolute() {
        std::path::PathBuf::from(gitdir)
    } else {
        folder.join(gitdir)
    };
    let worktrees = gitdir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    let common = worktrees.parent()?;
    Some(
        if common.file_name().is_some_and(|name| name == ".git") {
            common.parent().unwrap_or(common)
        } else {
            common
        }
        .to_path_buf(),
    )
}
