//! The prompt a person gives an AI agent to merge a Hive backup with the current files
//! (ADR-0031). Hive never merges the two itself: too much can differ between them, so an
//! agent compares both and keeps only the changes the person needs.
//!
//! One English prompt for every interface language; the prompt tells the agent to reply in
//! the Hive `interface_language`, as the update help page prompt does (OV170-103).
use std::fmt::Write as _;
use std::path::Path;

/// Everything one prompt names. Paths are relative to the Hive user root, the way Hive's JSON
/// results show them, or absolute for a backup folder chosen outside it.
pub(crate) struct RestorePrompt<'a> {
    /// What happened, in one English sentence.
    pub(crate) situation: &'a str,
    /// The backup to compare with the current files.
    pub(crate) backup: &'a str,
    /// The copy of the current files that Hive made before it changed them, if any.
    pub(crate) current_copy: Option<&'a str>,
    /// The files, or host settings, that differ or that the interrupted change touched.
    pub(crate) items: &'a [String],
}

/// How the prompt names the user root: `~` for the home folder, otherwise the folder itself,
/// because the agent must be able to find the files.
pub(crate) fn root_label(user_root: &Path) -> String {
    let home = super::resolve_user_root()
        .ok()
        .and_then(|home| home.canonicalize().ok());
    let root = user_root.canonicalize().ok();
    if home.is_some() && home == root {
        "~".to_owned()
    } else {
        user_root.display().to_string()
    }
}

/// The single source of the agent restore prompt text.
pub(crate) fn render(root: &str, prompt: &RestorePrompt<'_>) -> String {
    let mut text = String::from(
        "Help me merge an Aigent Hive backup with my current files on this computer.\n\
         Language: reply in the language set in my Hive settings. Check the `interface_language` \
         value in `~/.hive/config/user-setup.yml` (or the language line in the Hive section of \
         your instruction file such as CLAUDE.md or AGENTS.md). If you cannot find it, reply in \
         the language I write to you in.\n",
    );
    let _ = writeln!(text, "What happened: {}", prompt.situation);
    let _ = writeln!(
        text,
        "Paths below are relative to my Hive user folder `{root}` unless they are absolute."
    );
    let _ = writeln!(text, "Backup: `{}`", prompt.backup);
    if let Some(copy) = prompt.current_copy {
        let _ = writeln!(text, "Copy of my files before the latest change: `{copy}`");
    }
    text.push_str("Current files: the same paths under my Hive user folder.\n");
    if prompt.items.is_empty() {
        text.push_str("Items to compare: every file in the backup.\n");
    } else {
        text.push_str("Items to compare:\n");
        for item in prompt.items {
            let _ = writeln!(text, "- `{item}`");
        }
    }
    text.push_str(
        "Compare the backup with my current files and keep only the changes I need; do not \
         simply copy the backup over my files.\n\
         Rules: keep every change I made after the backup unless I say otherwise. Before you \
         overwrite or delete any file, copy its current version to a new folder next to the \
         backup and tell me where. Never open sign-in or credential files and never ask for \
         passwords or API keys. Stop and ask me whenever a choice is needed.\n\
         At the end, report which files you changed, what you took from the backup, what you \
         kept from my current files, and where the copies of the files you replaced are.\n",
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_names_backup_items_rules_and_the_language_setting() {
        let items = vec![".claude/settings.json".to_owned()];
        let text = render(
            "~",
            &RestorePrompt {
                situation: "an update could not be undone",
                backup: ".hive/backups/user-install/claude/archived/1",
                current_copy: Some("hive-backups/2026-12-21-restore-ab"),
                items: &items,
            },
        );
        for expected in [
            "interface_language",
            "`~`",
            "Backup: `.hive/backups/user-install/claude/archived/1`",
            "`hive-backups/2026-12-21-restore-ab`",
            "- `.claude/settings.json`",
            "keep every change I made",
            "Before you overwrite or delete any file, copy its current version",
            "At the end, report",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
        for forbidden in ["irreversible", "cannot be undone", "되돌릴 수 없"] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
    }
}
