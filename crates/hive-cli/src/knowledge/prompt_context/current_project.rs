//! Which catalog projects the hook's working folder belongs to, so the pointer line never names
//! the project the session is already in.
//!
//! The host's `cwd` arrives in whatever spelling the host used: `C:\…`, `c:\…`, `C:/…`, or the
//! Git Bash form `/c/…` after the agent ran `cd`. Both the folder and every catalog locator go
//! through the same normalization before they are compared: the Git Bash drive form becomes a
//! Windows path, then [`hive_wiki::shared::canonical_root`] (the collection locator
//! normalization) resolves separators, `\\?\`, trailing separators, symlinks and junctions, and
//! the drive letter is compared without case. A folder counts as inside a project when it is
//! the project root, below it, or a Git worktree whose main checkout is below it. Unlike the
//! retrieval scope this never runs the consumer-target guard, so the Hive source checkout (which
//! carries `hive-source.json`) still recognizes itself.

use hive_wiki::collection::{CollectionRegistry, CollectionState};
use std::fs;
use std::path::{Path, PathBuf};

/// The folder spellings that were compared, and the attached projects that contain them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(in crate::knowledge) struct CurrentProjects {
    /// Canonical folder roots: the working folder, then a worktree's main checkout.
    pub(in crate::knowledge) roots: Vec<PathBuf>,
    /// Collection ids of attached projects containing one of `roots`.
    pub(in crate::knowledge) collection_ids: Vec<String>,
}

/// Resolve the attached projects the hook's working folder belongs to.
///
/// # Errors
///
/// Returns a reason when the payload carries no usable `cwd`, the folder cannot be
/// canonicalized, or a Git worktree link cannot be read. The caller must then show no pointer.
pub(super) fn current_projects(
    registry: &CollectionRegistry,
    cwd: Option<&str>,
) -> Result<CurrentProjects, String> {
    let cwd = cwd
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| "hook payload carries no cwd".to_owned())?;
    let folder = comparable(
        hive_wiki::shared::canonical_root(&host_path(cwd))
            .map_err(|error| format!("cwd `{cwd}` cannot be resolved: {error}"))?,
    );
    let mut roots = vec![folder.clone()];
    if let Some(main) = main_worktree_root(&folder)? {
        if !roots.contains(&main) {
            roots.push(main);
        }
    }
    let locators = registry
        .collections
        .iter()
        .filter(|collection| collection.state == CollectionState::Attached)
        .filter_map(|collection| {
            let locator = collection.local_locator.as_deref()?;
            // A locator that no longer resolves cannot contain an existing folder.
            let root = comparable(hive_wiki::shared::canonical_root(&host_path(locator)).ok()?);
            Some((root, collection.collection_id.as_str()))
        })
        .collect::<Vec<_>>();
    // Each folder belongs to its nearest enclosing project only, so a parent project or the
    // user root (whose locator contains every project) is still pointed at when named.
    let mut collection_ids = Vec::new();
    for folder in &roots {
        let nearest = locators
            .iter()
            .filter(|(root, _)| folder.starts_with(root))
            .map(|(root, _)| root.components().count())
            .max();
        collection_ids.extend(
            locators
                .iter()
                .filter(|(root, _)| {
                    folder.starts_with(root) && Some(root.components().count()) == nearest
                })
                .map(|(_, id)| (*id).to_owned()),
        );
    }
    collection_ids.sort();
    collection_ids.dedup();
    Ok(CurrentProjects {
        roots,
        collection_ids,
    })
}

/// Turn a host spelling into a native path: on Windows the Git Bash `/c/…` and
/// `/cygdrive/c/…` drive forms become `C:\…` and forward slashes become backslashes.
pub(super) fn host_path(value: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let unified = value.replace('\\', "/");
        let drive_form = unified
            .strip_prefix("/cygdrive/")
            .or_else(|| unified.strip_prefix('/'))
            .and_then(|rest| {
                let mut characters = rest.chars();
                let drive = characters.next().filter(char::is_ascii_alphabetic)?;
                let tail = characters.as_str();
                (tail.is_empty() || tail.starts_with('/')).then(|| {
                    format!(
                        "{}:\\{}",
                        drive.to_ascii_uppercase(),
                        tail.trim_start_matches('/')
                    )
                })
            });
        if !unified.starts_with("//") {
            if let Some(path) = drive_form {
                return PathBuf::from(path.replace('/', "\\"));
            }
        }
        PathBuf::from(value.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(value)
    }
}

/// Fold the drive letter so `c:\x` and `C:\x` compare equal; other platforms are unchanged.
fn comparable(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(text) = path.to_str() {
            let bytes = text.as_bytes();
            if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
                let mut folded = text.to_owned();
                folded.replace_range(..1, &text[..1].to_ascii_uppercase());
                return PathBuf::from(folded);
            }
        }
    }
    path
}

/// The main checkout of a Git worktree containing `folder`, or `None` when `folder` is not
/// inside a linked worktree.
fn main_worktree_root(folder: &Path) -> Result<Option<PathBuf>, String> {
    for ancestor in folder.ancestors() {
        let marker = ancestor.join(".git");
        let Ok(metadata) = fs::symlink_metadata(&marker) else {
            continue;
        };
        if !metadata.is_file() {
            // A `.git` folder is a main checkout; the ancestor check already covers it.
            return Ok(None);
        }
        let link = fs::read_to_string(&marker)
            .map_err(|error| format!("cannot read `{}`: {error}", marker.display()))?;
        let Some(git_dir) = link
            .lines()
            .find_map(|line| line.trim().strip_prefix("gitdir:"))
            .map(str::trim)
        else {
            return Err(format!("`{}` names no gitdir", marker.display()));
        };
        let git_dir = ancestor.join(host_path(git_dir));
        let common = match fs::read_to_string(git_dir.join("commondir")) {
            Ok(common) => git_dir.join(host_path(common.trim())),
            // A submodule's gitdir has no commondir; it is not a worktree.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(format!(
                    "cannot read the worktree link under `{}`: {error}",
                    git_dir.display()
                ))
            }
        };
        let common = hive_wiki::shared::canonical_root(&common)
            .map_err(|error| format!("worktree common dir cannot be resolved: {error}"))?;
        return Ok((common.file_name() == Some(".git".as_ref()))
            .then(|| common.parent().map(Path::to_path_buf))
            .flatten()
            .map(comparable));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{comparable, host_path};
    use std::path::PathBuf;

    #[cfg(windows)]
    #[test]
    fn host_spellings_become_one_windows_path() {
        for value in [
            r"C:\Users\me\repo",
            "C:/Users/me/repo",
            "/c/Users/me/repo",
            "/cygdrive/c/Users/me/repo",
        ] {
            assert_eq!(
                comparable(host_path(value)),
                PathBuf::from(r"C:\Users\me\repo"),
                "{value}"
            );
        }
        assert_eq!(
            comparable(host_path(r"c:\Users\me\repo")),
            PathBuf::from(r"C:\Users\me\repo")
        );
        assert_eq!(host_path("/c"), PathBuf::from(r"C:\"));
        assert_eq!(
            host_path("//server/share"),
            PathBuf::from(r"\\server\share")
        );
        // A root-level folder with a longer first name is not a drive.
        assert_eq!(host_path("/code/x"), PathBuf::from(r"\code\x"));
    }

    #[cfg(not(windows))]
    #[test]
    fn host_spellings_stay_native() {
        assert_eq!(host_path("/c/repo"), PathBuf::from("/c/repo"));
        assert_eq!(
            comparable(PathBuf::from("/c/repo")),
            PathBuf::from("/c/repo")
        );
    }
}
