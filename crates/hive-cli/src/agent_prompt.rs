//! ADR-0031: prompts a user pastes into an AI agent for work Hive leaves to the agent (merging a
//! backup into the current state, moving readable old-format files to the current format).
//! This module is the single source of their shared text and layout.
//!
//! One English prompt for every interface language, as the OV170-103 help page: the reply
//! language follows the Hive setting `interface_language`, which the prompt tells the agent
//! where to find. Paths are written from the Hive user root (`~/...`) or a project by name,
//! never as an absolute path, so a copied prompt does not carry an account name.
use std::path::Path;

/// The language line every Hive agent prompt starts its instructions with.
pub(crate) const LANGUAGE_LINE: &str = "Language: reply in the language set in my Hive settings. Check the `interface_language` value in `~/.hive/config/user-setup.yml` (or the language line in the Hive section of your instruction file such as CLAUDE.md or AGENTS.md). If you cannot find it, reply in the language I write to you in.";

/// The backup rule a prompt uses unless its task names a more specific one.
const BACKUP_RULE: &str = "Before changing a file, copy it next to itself with a `.before-agent` suffix, or confirm another backup of it exists.";

/// Rules every Hive agent prompt ends with: the user keeps control and nothing is lost.
const KEEP_RULES: [&str; 2] = [
    "Keep every value I set. Never delete or overwrite my settings, knowledge or project files on your own; stop and ask me whenever a choice or my approval is needed.",
    "Never ask for passwords or API keys.",
];

/// One prompt: what to do, the facts and items it covers, the rules of this task and how to
/// check the end.
pub(crate) struct AgentPrompt<'a> {
    pub(crate) task: &'a str,
    /// Facts the agent needs before the item list, one line each.
    pub(crate) context: Vec<String>,
    pub(crate) items: Vec<String>,
    pub(crate) rules: Vec<&'a str>,
    /// This task's backup rule; `None` uses the `.before-agent` copy rule.
    pub(crate) backup: Option<&'a str>,
    pub(crate) check: &'a str,
}

impl AgentPrompt<'_> {
    /// The prompt text: task, language line, context, the item list, rules, then the final check.
    pub(crate) fn render(&self) -> String {
        let list = |lines: Vec<&str>| {
            lines.into_iter().fold(String::new(), |mut text, line| {
                text.push_str("- ");
                text.push_str(line);
                text.push('\n');
                text
            })
        };
        let context = self.context.iter().fold(String::new(), |mut text, line| {
            text.push_str(line);
            text.push('\n');
            text
        });
        let items = if self.items.is_empty() {
            String::new()
        } else {
            format!(
                "\n{}",
                list(self.items.iter().map(String::as_str).collect())
            )
        };
        let rules = list(
            self.rules
                .iter()
                .copied()
                .chain([self.backup.unwrap_or(BACKUP_RULE)])
                .chain(KEEP_RULES)
                .collect(),
        );
        format!(
            "{}\n{LANGUAGE_LINE}\n{context}{items}\nRules:\n{rules}\nAt the end: {}\n",
            self.task, self.check
        )
    }
}

/// Everything a backup merge prompt names. Paths are relative to the Hive user root, the way
/// Hive's JSON results show them, or absolute for a backup folder chosen outside it.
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

/// How a prompt names the user root: `~` for the home folder, otherwise the folder itself,
/// because the agent must be able to find the files.
pub(crate) fn root_label(user_root: &Path) -> String {
    let home = crate::user_install::resolve_user_root_path()
        .ok()
        .and_then(|home| home.canonicalize().ok());
    let root = user_root.canonicalize().ok();
    if home.is_some() && home == root {
        "~".to_owned()
    } else {
        user_root.display().to_string()
    }
}

/// The prompt that merges a Hive backup with the current files. Hive never merges the two
/// itself: too much can differ between them, so an agent compares both and keeps only the
/// changes the person needs.
pub(crate) fn restore(root: &str, prompt: &RestorePrompt<'_>) -> String {
    let mut context = vec![
        format!("What happened: {}", prompt.situation),
        format!(
            "Paths below are relative to my Hive user folder `{root}` unless they are absolute."
        ),
        format!("Backup: `{}`", prompt.backup),
    ];
    if let Some(copy) = prompt.current_copy {
        context.push(format!(
            "Copy of my files before the latest change: `{copy}`"
        ));
    }
    context.push("Current files: the same paths under my Hive user folder.".to_owned());
    context.push(if prompt.items.is_empty() {
        "Items to compare: every file in the backup.".to_owned()
    } else {
        "Items to compare:".to_owned()
    });
    AgentPrompt {
        task: "Help me merge an Aigent Hive backup with my current files on this computer.",
        context,
        items: prompt.items.iter().map(|item| format!("`{item}`")).collect(),
        rules: vec![
            "Compare the backup with my current files and keep only the changes I need; do not simply copy the backup over my files, and keep every change I made after the backup unless I say otherwise.",
            "Never open sign-in or credential files.",
        ],
        backup: Some("Before you overwrite or delete any file, copy its current version to a new folder next to the backup and tell me where."),
        check: "report which files you changed, what you took from the backup, what you kept from my current files, and where the copies of the files you replaced are.",
    }
    .render()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_names_the_language_setting_its_items_rules_and_the_final_check() {
        let text = AgentPrompt {
            task: "Do the thing.",
            context: Vec::new(),
            items: vec!["`~/.hive/a.yml`".to_owned()],
            rules: vec!["Only touch the listed files."],
            backup: None,
            check: "run `hive doctor`.",
        }
        .render();
        assert!(text.starts_with("Do the thing.\nLanguage: reply in the language set"));
        assert!(text.contains("`interface_language`"));
        assert!(text.contains("\n- `~/.hive/a.yml`\n"));
        assert!(text.contains("\n- Only touch the listed files.\n"));
        for rule in [BACKUP_RULE].into_iter().chain(KEEP_RULES) {
            assert!(text.contains(rule), "{rule}");
        }
        assert!(text.ends_with("\nAt the end: run `hive doctor`.\n"));
    }

    #[test]
    fn the_restore_prompt_names_backup_items_rules_and_the_language_setting() {
        let items = vec![".claude/settings.json".to_owned()];
        let text = restore(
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
            "At the end: report",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
        for forbidden in ["irreversible", "cannot be undone", "되돌릴 수 없"] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
        assert!(
            !text.contains(BACKUP_RULE),
            "the restore backup rule replaces it"
        );
        for rule in KEEP_RULES {
            assert!(text.contains(rule), "{rule}");
        }
    }
}
