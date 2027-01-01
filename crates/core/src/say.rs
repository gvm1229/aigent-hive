//! Messages for people in their language. The code speaks English, and one table has the rest.
//! Agents always get the English text.

use std::collections::BTreeMap;

use crate::Language;

/// `text` in this language. What the table does not know stays as it is.
pub fn say(language: Language, text: &str) -> String {
    if language == Language::En {
        return text.to_owned();
    }
    let table: BTreeMap<String, String> =
        toml::from_str(include_str!("../korean.toml")).expect("built-in table");
    let mut patterns: Vec<(&str, &str)> =
        table.iter().filter(|(en, _)| en.contains("{1}")).map(|(en, ko)| (&**en, &**ko)).collect();
    // The one that says most about the text is tried first.
    patterns.sort_by_key(|(en, _)| std::cmp::Reverse(en.len()));
    let lines = text.split('\n').map(|line| one(&table, &patterns, line));
    lines.collect::<Vec<_>>().join("\n")
}

fn one(table: &BTreeMap<String, String>, patterns: &[(&str, &str)], line: &str) -> String {
    let text = line.trim_start();
    let indent = &line[..line.len() - text.len()];
    if let Some(known) = table.get(text) {
        return format!("{indent}{known}");
    }
    // A command or setting, and after some spaces what it does.
    if let Some((name, about)) = text.split_once("  ") {
        let gap = &about[..about.len() - about.trim_start().len()];
        // `note` at the start of a line is a word, and indented it is a command.
        let word = table.get(name).filter(|_| indent.is_empty()).map_or(name, String::as_str);
        return format!("{indent}{word}  {gap}{}", one(table, patterns, about.trim_start()));
    }
    for (en, ko) in patterns {
        if let Some(parts) = fit(en, text) {
            let mut said = (*ko).to_owned();
            for (index, part) in parts.iter().enumerate() {
                let part = one(table, patterns, part);
                said = said.replace(&format!("{{{}}}", index + 1), &part);
            }
            return format!("{indent}{said}");
        }
    }
    line.to_owned()
}

/// What stands in `text` where the pattern has `{1}`, `{2}` and so on, in this order.
fn fit<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut literals = pattern.split('{').map(|part| part.split_once('}').map_or(part, |p| p.1));
    let mut rest = text.strip_prefix(literals.next()?)?;
    let mut literals = literals.peekable();
    let mut parts = Vec::new();
    while let Some(literal) = literals.next() {
        let at = if literals.peek().is_none() {
            rest.len().checked_sub(literal.len()).filter(|_| rest.ends_with(literal))?
        } else {
            rest.find(literal)?
        };
        if at == 0 {
            return None;
        }
        parts.push(&rest[..at]);
        rest = &rest[at + literal.len()..];
    }
    Some(parts)
}
