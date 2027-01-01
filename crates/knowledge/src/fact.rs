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
    /// Who said it and when, or the file or link that shows it.
    pub from: Option<String>,
    /// The title of a topic page, which sums up other facts.
    pub title: Option<String>,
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
                "from" if !value.is_empty() => fact.from = Some(value.to_owned()),
                "title" if !value.is_empty() => fact.title = Some(value.to_owned()),
                "until" if is_date(value) => fact.until = Some(value.to_owned()),
                _ => {}
            }
        }
        text.trim().clone_into(&mut fact.text);
        fact
    }

    pub(crate) fn print(&self) -> String {
        let mut text = "---\n".to_owned();
        if let Some(title) = &self.title {
            let _ = writeln!(text, "title: {title}");
        }
        if !self.names.is_empty() {
            let _ = writeln!(text, "names: {}", self.names.join(", "));
        }
        if !self.added.is_empty() {
            let _ = writeln!(text, "added: {}", self.added);
        }
        if let Some(until) = &self.until {
            let _ = writeln!(text, "until: {until}");
        }
        if let Some(from) = &self.from {
            let _ = writeln!(text, "from: {from}");
        }
        let _ = writeln!(text, "---\n{}", self.text);
        text
    }

    /// The keys in `[[key]]` links, each once. A link may have other words after a bar.
    pub fn links(&self) -> Vec<&str> {
        let mut links = Vec::new();
        for part in self.text.split("[[").skip(1) {
            let Some((link, _)) = part.split_once("]]") else { continue };
            let key = link.split('|').next().unwrap_or(link).trim();
            if !key.is_empty() && !links.contains(&key) {
                links.push(key);
            }
        }
        links
    }

    pub(crate) fn holds(&self, today: &str) -> bool {
        self.until.as_deref().is_none_or(|until| until >= today)
    }
}
