use std::fmt::Write;

use crate::date::is_date;

/// One thing worth knowing. Its key is the name of its file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    pub key: String,
    /// Other words for the subject, so a search in another language finds it.
    pub names: Vec<String>,
    /// The day it was written.
    pub added: String,
    /// The last day on which it holds.
    pub until: Option<String>,
    pub text: String,
    /// It is about a person. The folder says so, not the file.
    pub confidential: bool,
}

impl Fact {
    /// Reads a file. People edit these, so a strange line is ignored and a missing head is fine.
    pub(crate) fn parse(key: &str, file: &str) -> Self {
        let file = file.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let mut fact = Self { key: key.to_owned(), ..Self::default() };
        // The head may be empty, so the line break before it belongs to the search.
        let parts = file.strip_prefix("---").and_then(|rest| rest.split_once("\n---\n"));
        let Some((head, text)) = parts else {
            file.trim().clone_into(&mut fact.text);
            return fact;
        };
        for (name, value) in head.lines().filter_map(|line| line.split_once(':')) {
            let value = value.trim();
            match name.trim() {
                "names" => {
                    let names = value.split(',').map(str::trim).filter(|name| !name.is_empty());
                    fact.names = names.map(str::to_owned).collect();
                }
                "added" => value.clone_into(&mut fact.added),
                "until" if is_date(value) => fact.until = Some(value.to_owned()),
                _ => {}
            }
        }
        text.trim().clone_into(&mut fact.text);
        fact
    }

    pub(crate) fn print(&self) -> String {
        let mut text = "---\n".to_owned();
        if !self.names.is_empty() {
            let _ = writeln!(text, "names: {}", self.names.join(", "));
        }
        if !self.added.is_empty() {
            let _ = writeln!(text, "added: {}", self.added);
        }
        if let Some(until) = &self.until {
            let _ = writeln!(text, "until: {until}");
        }
        let _ = writeln!(text, "---\n{}", self.text);
        text
    }

    pub(crate) fn holds(&self, today: &str) -> bool {
        self.until.as_deref().is_none_or(|until| until >= today)
    }
}
