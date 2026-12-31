use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The folder that identifies the project `start` belongs to.
///
/// Inside Git this is the main checkout, so every linked worktree shares one store.
/// Outside Git it is `start` itself.
pub fn project_root(start: &Path) -> io::Result<PathBuf> {
    let start = fs::canonicalize(start)?;
    for folder in start.ancestors() {
        let git = folder.join(".git");
        if git.is_dir() {
            return Ok(folder.to_owned());
        }
        if git.is_file() {
            return Ok(main_checkout(folder, &git)?.unwrap_or_else(|| folder.to_owned()));
        }
    }
    Ok(start)
}

/// Follows a worktree's `.git` file. A submodule has no `commondir` and stays its own project.
fn main_checkout(folder: &Path, git: &Path) -> io::Result<Option<PathBuf>> {
    let text = fs::read_to_string(git)?;
    let Some(link) = text.trim().strip_prefix("gitdir:") else { return Ok(None) };
    let private = folder.join(link.trim());
    let common = match fs::read_to_string(private.join("commondir")) {
        Ok(common) => fs::canonicalize(private.join(common.trim()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(common.parent().filter(|_| common.ends_with(".git")).map(Path::to_owned))
}
