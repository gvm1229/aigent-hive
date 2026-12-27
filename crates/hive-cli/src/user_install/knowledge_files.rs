//! The user's own files in the knowledge folders never stop an install, update or setup
//! (OV170-361).
//!
//! A note that is not Hive knowledge stays where it is and out of the index
//! ([`hive_wiki::left_out`]). Only an item in the exact place of a file or folder that Hive
//! needs moves, unread, to `.hive/backups/knowledge-notes/`. The result names both.

use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use hive_wiki::left_out::{self, LeftOutReason};

use super::backup::skipped;
use super::{InstallError, UserArguments, MAX_USER_FILE_BYTES, ROOT_KNOWLEDGE_SEEDS};
use crate::user_setup::{markdown_wiki_on, UserSetupConfig, WikiPreferences};
use crate::{knowledge, ActionResult};

/// Move everything that blocks a knowledge file or folder of Hive. Does nothing while the
/// Markdown wiki is off: Hive writes nothing there then.
pub(crate) fn clear(root: &Dir, wiki: Option<&WikiPreferences>) -> Result<(), String> {
    if !wiki.is_some_and(markdown_wiki_on) {
        return Ok(());
    }
    // One item can block several places, so each place is looked at after the one before.
    for relative in needed_places() {
        if let Some(path) = blocked(root, relative)? {
            left_out::keep_item(root, &path, LeftOutReason::WrongKind)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// Whether an apply would move something: a dry run only says so.
pub(super) fn waiting(arguments: &UserArguments) -> bool {
    let root = &arguments.root_cap;
    let installed = crate::user_setup::load_operational_config(root).unwrap_or_default();
    let config = arguments.setup_override.as_ref().map(|(config, _)| config);
    config
        .or(installed.as_ref())
        .is_some_and(|config| markdown_wiki_on(&config.wiki))
        && needed_places().any(|relative| matches!(blocked(root, relative), Ok(Some(_))))
}

fn needed_places() -> impl Iterator<Item = &'static str> {
    // Claims have no file of their own at first, so any name stands for the folder.
    ROOT_KNOWLEDGE_SEEDS
        .iter()
        .map(|(relative, ..)| *relative)
        .chain([".hive/knowledge/Claims/user-root/claim.md"])
}

/// [`clear`] with the settings that are installed now. Unreadable settings are reported by the
/// step that needs them.
pub(super) fn clear_installed(root: &Dir) -> Result<(), InstallError> {
    let config: Option<UserSetupConfig> =
        crate::user_setup::load_operational_config(root).unwrap_or_default();
    clear(root, config.as_ref().map(|config| &config.wiki)).map_err(InstallError::Conflict)
}

/// What sits in the place of `relative`, or of a folder on the way to it. A linked folder is not
/// named: the install refuses it, because moving it could look like losing all knowledge.
pub(super) fn blocked(root: &Dir, relative: &str) -> Result<Option<PathBuf>, String> {
    let found = left_out::first_blocked(root, Path::new(relative), MAX_USER_FILE_BYTES);
    // Windows may also hide what kind of file a closed one is; the guide then stays (OV170-423).
    if relative == skipped::DISCORD_GUIDE
        && matches!(&found, Err(error) if skipped::access_denied(&error.to_string()))
    {
        return Ok(None);
    }
    found
        .map(|found| {
            found
                .filter(|item| !item.linked_folder)
                .map(|item| item.path)
        })
        .map_err(|error| error.to_string())
}

/// [`attach`] for a step inside a larger command, which may write its own result: the notes
/// stay for it.
pub(crate) fn attach_step(korean: bool, result: &mut ActionResult) {
    let notes = left_out::take_left_out_notes();
    left_out::restore(notes.clone());
    attach(korean, result);
    left_out::restore(notes);
}

/// Name the user's files that this command met, or nothing when there were none.
pub(crate) fn attach(korean: bool, result: &mut ActionResult) {
    knowledge::left_out::attach(korean, &mut result.message, &mut result.data);
}
