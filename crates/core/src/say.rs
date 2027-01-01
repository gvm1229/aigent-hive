//! Messages for people in their language. The code speaks English, and one table has the rest.
//! Agents always get the English text.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use crate::Language;

/// The English texts with the user's. Those with parts that change come again as patterns, the one
/// that says most about a text first.
struct Table {
    all: BTreeMap<String, String>,
    patterns: Vec<(String, String)>,
}

static KOREAN: LazyLock<Table> = LazyLock::new(|| {
    let all: BTreeMap<String, String> =
        toml::from_str(include_str!("../korean.toml")).expect("built-in table");
    let changing = all.iter().filter(|(en, _)| en.contains("{1}"));
    let mut patterns: Vec<_> = changing.map(|(en, ko)| (en.clone(), ko.clone())).collect();
    patterns.sort_by_key(|(en, _)| std::cmp::Reverse(en.len()));
    Table { all, patterns }
});

/// What joins several messages into one line.
const JOINTS: [&str; 3] = [": ", "; ", ", "];
/// A pattern with fewer letters than this fits much by chance.
const SHORT: usize = 12;

/// `text` in this language. What the table does not know stays as it is.
pub fn say(language: Language, text: &str) -> String {
    match language {
        Language::En => text.to_owned(),
        Language::Ko => text.split('\n').map(one).collect::<Vec<_>>().join("\n"),
    }
}

fn one(line: &str) -> String {
    let text = line.trim_start();
    let indent = &line[..line.len() - text.len()];
    format!("{indent}{}", translated(text, indent.is_empty()))
}

fn translated(text: &str, first: bool) -> String {
    let Table { all, patterns } = &*KOREAN;
    if let Some(known) = all.get(text) {
        return known.clone();
    }
    // A command or setting, and after some spaces what it does.
    if let Some((name, about)) = text.split_once("  ") {
        let gap = &about[..about.len() - about.trim_start().len()];
        // `note` at the start of a line is a word, and indented it is a command.
        let word = all.get(name).filter(|_| first).map_or(name, String::as_str);
        return format!("{word}  {gap}{}", translated(about.trim_start(), false));
    }
    // A label such as `slots: ` says more than what stands after it, so those come first.
    let (labels, rest): (Vec<_>, Vec<_>) = patterns.iter().partition(|(en, _)| is_label(en));
    if let Some(said) = labels.iter().find_map(|(en, ko)| by_pattern(en, ko, text)) {
        return said;
    }
    // A name before a message that is known as a whole.
    if let Some((name, rest)) = text.split_once(": ")
        && let Some(known) = all.get(rest)
    {
        return format!("{name}: {known}");
    }
    if let Some(said) = rest.iter().find_map(|(en, ko)| by_pattern(en, ko, text)) {
        return said;
    }
    for joint in JOINTS {
        if let Some((left, right)) = text.split_once(joint) {
            return format!("{}{joint}{}", translated(left, false), translated(right, false));
        }
    }
    text.to_owned()
}

/// Whether a pattern is a text with one part that changes at its end.
fn is_label(en: &str) -> bool {
    !en.starts_with('{') && en.ends_with(": {1}")
}

/// `text` by this pattern, with its parts translated as well. `None` when it does not fit.
fn by_pattern(en: &str, ko: &str, text: &str) -> Option<String> {
    let literals = en.split('{').map(|part| part.split_once('}').map_or(part, |p| p.1).len());
    let trusted = is_label(en) || literals.sum::<usize>() >= SHORT;
    let joined = |part: &&str| JOINTS.iter().any(|joint| part.contains(joint));
    let parts = fit(en, text).filter(|parts| trusted || !parts.iter().any(joined))?;
    let mut said = ko.to_owned();
    for (index, part) in parts.iter().enumerate() {
        said = said.replace(&format!("{{{}}}", index + 1), &translated(part, false));
    }
    Some(said)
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
