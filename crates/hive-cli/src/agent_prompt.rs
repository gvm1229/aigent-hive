//! ADR-0031: prompts a user pastes into an AI agent for work Hive leaves to the agent (merging a
//! backup into the current state, moving readable old-format files to the current format).
//!
//! One English prompt for every interface language, as the OV170-103 help page: the reply
//! language follows the Hive setting `interface_language`, which the prompt tells the agent
//! where to find. Paths are written from the Hive user root (`~/...`) or a project by name,
//! never as an absolute path, so a copied prompt does not carry an account name.

/// The language line every Hive agent prompt starts its instructions with.
pub(crate) const LANGUAGE_LINE: &str = "Language: reply in the language set in my Hive settings. Check the `interface_language` value in `~/.hive/config/user-setup.yml` (or the language line in the Hive section of your instruction file such as CLAUDE.md or AGENTS.md). If you cannot find it, reply in the language I write to you in.";

/// Rules every Hive agent prompt ends with: the user keeps control and nothing is lost.
const COMMON_RULES: [&str; 3] = [
    "Before changing a file, copy it next to itself with a `.before-agent` suffix, or confirm another backup of it exists.",
    "Keep every value I set. Never delete or overwrite my settings, knowledge or project files on your own; stop and ask me whenever a choice or my approval is needed.",
    "Never ask for passwords or API keys.",
];

/// One prompt: what to do, the items it covers, the rules of this task and how to check the end.
pub(crate) struct AgentPrompt<'a> {
    pub(crate) task: &'a str,
    pub(crate) items: Vec<String>,
    pub(crate) rules: Vec<&'a str>,
    pub(crate) check: &'a str,
}

impl AgentPrompt<'_> {
    /// The prompt text: task, language line, the item list, rules, then the final check.
    pub(crate) fn render(&self) -> String {
        let list = |lines: Vec<&str>| {
            lines.into_iter().fold(String::new(), |mut text, line| {
                text.push_str("- ");
                text.push_str(line);
                text.push('\n');
                text
            })
        };
        let items = if self.items.is_empty() {
            String::new()
        } else {
            format!(
                "\n{}",
                list(self.items.iter().map(String::as_str).collect())
            )
        };
        let rules = list(self.rules.iter().copied().chain(COMMON_RULES).collect());
        format!(
            "{}\n{LANGUAGE_LINE}\n{items}\nRules:\n{rules}\nAt the end: {}\n",
            self.task, self.check
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_names_the_language_setting_its_items_rules_and_the_final_check() {
        let text = AgentPrompt {
            task: "Do the thing.",
            items: vec!["`~/.hive/a.yml`".to_owned()],
            rules: vec!["Only touch the listed files."],
            check: "run `hive doctor`.",
        }
        .render();
        assert!(text.starts_with("Do the thing.\nLanguage: reply in the language set"));
        assert!(text.contains("`interface_language`"));
        assert!(text.contains("\n- `~/.hive/a.yml`\n"));
        assert!(text.contains("\n- Only touch the listed files.\n"));
        for rule in COMMON_RULES {
            assert!(text.contains(rule), "{rule}");
        }
        assert!(text.ends_with("\nAt the end: run `hive doctor`.\n"));
    }
}
