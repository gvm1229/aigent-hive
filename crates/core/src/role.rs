use serde::Deserialize;

use crate::{Language, say};

/// A part of Hive with a name that is easy to remember and to say.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub name: String,
    pub title: String,
    /// Other spellings that the user may write or say.
    pub also: String,
    pub does: String,
    pub commands: Vec<String>,
    pub skills: Vec<String>,
}

impl Role {
    pub fn all() -> Vec<Self> {
        #[derive(Deserialize)]
        struct Roles {
            role: Vec<Role>,
        }
        let roles: Roles = toml::from_str(include_str!("../roles.toml")).expect("built-in roles");
        roles.role
    }

    pub fn find(name: &str) -> Result<Self, String> {
        let all = Self::all();
        let names: Vec<&str> = all.iter().map(|role| role.name.as_str()).collect();
        let index = names.iter().position(|known| known.eq_ignore_ascii_case(name));
        let index =
            index.ok_or_else(|| format!("unknown name {name}; use {}", names.join(", ")))?;
        Ok(all[index].clone())
    }
}

/// Tells the user which part of Hive did something, why, and what came of it. All in English,
/// as `say` knows it.
#[derive(Debug, PartialEq, Eq)]
pub struct Notice {
    /// The name of a role.
    pub role: &'static str,
    pub ran: String,
    pub why: String,
    pub result: String,
}

impl Notice {
    pub fn new(role: &'static str, ran: &str, why: &str, result: &str) -> Self {
        let [ran, why, result] = [ran, why, result].map(str::to_owned);
        Self { role, ran, why, result }
    }

    /// One line, for a host that shows it beside the conversation.
    pub fn line(&self, language: Language) -> String {
        let role = Role::find(self.role).expect("built-in role");
        let does = say(language, &role.does);
        format!("[Hive · {} · {does}] {}", role.title, self.text(language))
    }

    /// The name of the role, for a place that shows it apart from the text.
    pub fn title(&self) -> String {
        Role::find(self.role).expect("built-in role").title
    }

    /// What ran, why, and what came of it.
    pub fn text(&self, language: Language) -> String {
        let [ran, why, result] =
            [&self.ran, &self.why, &self.result].map(|text| say(language, text));
        let (because, so) = (language.pick("Why", "이유"), language.pick("Result", "결과"));
        format!("{ran}. {because}: {why}. {so}: {result}.")
    }
}

impl Role {
    /// A block of Markdown that an agent puts into its answer, for work that no hook sees.
    pub fn block(&self, language: Language, ran: &str, why: &str, result: &str) -> String {
        let does = say(language, &self.does);
        let what = language.pick("Ran", "실행");
        let (because, so) = (language.pick("Why", "이유"), language.pick("Result", "결과"));
        format!(
            "\n---\n**Hive · {}** · {does}\n\n- {what}: {ran}\n- {because}: {why}\n- {so}: {result}\n\n---",
            self.title
        )
    }
}
