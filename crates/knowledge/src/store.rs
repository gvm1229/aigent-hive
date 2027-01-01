use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::date::is_date;
use crate::words::{same, words};
use crate::{Fact, Sensitive, sensitive};

/// The facts of one project and those that hold everywhere.
///
/// Confidential facts live in a folder of their own, so nothing that copies the other one can
/// take them along by mistake.
pub struct Knowledge {
    shared: PathBuf,
    private: PathBuf,
    /// Names of the project's folder. New facts go to the first.
    projects: Vec<String>,
}

/// A fact to save.
#[derive(Debug, Default)]
pub struct New {
    pub key: String,
    pub text: String,
    pub names: Vec<String>,
    pub until: Option<String>,
    pub everywhere: bool,
    pub confidential: bool,
    /// The user or agent looked at what seemed personal and says it is not.
    pub not_personal: bool,
}

/// What saving a fact did.
#[derive(Debug, PartialEq, Eq)]
pub struct Added {
    /// The text that had this key before.
    pub replaced: Option<String>,
    /// Other facts that say nearly the same.
    pub similar: Vec<Fact>,
}

const GLOBAL: &str = "global";

impl Knowledge {
    /// The facts under Hive's own folder `home`, for a project known by these names.
    pub fn new(home: &Path, projects: Vec<String>) -> Self {
        Self { shared: home.join("knowledge"), private: home.join("private"), projects }
    }

    /// Every fact that holds here on the day `today`, the project's own first.
    pub fn facts(&self, today: &str) -> Result<Vec<Fact>, String> {
        let mut found: BTreeMap<String, Fact> = BTreeMap::new();
        let mut order = Vec::new();
        for folder in self.folders() {
            for path in files(&folder)? {
                let mut fact = read(&path)?;
                fact.confidential = folder.starts_with(&self.private);
                if fact.holds(today) && !found.contains_key(&fact.key) {
                    order.push(fact.key.clone());
                    found.insert(fact.key.clone(), fact);
                }
            }
        }
        Ok(order.iter().filter_map(|key| found.remove(key)).collect())
    }

    /// Saves a fact. One with the same key is replaced, wherever it was.
    pub fn add(&self, new: New, today: &str) -> Result<Added, String> {
        check(&new, today)?;
        let similar = self.similar(&new, today)?;
        let old = self.places(&new.key);
        let replaced = old.first().map(|path| read(path)).transpose()?.map(|fact| fact.text);
        let fact = Fact {
            key: new.key,
            names: new.names,
            added: today.to_owned(),
            until: new.until,
            text: new.text.trim().to_owned(),
            confidential: new.confidential,
        };
        let file = self.put(&fact, new.everywhere)?;
        for path in old.iter().filter(|path| **path != file) {
            fs::remove_file(path).map_err(|e| at(path, e))?;
        }
        Ok(Added { replaced: replaced.filter(|text| *text != fact.text), similar })
    }

    /// Writes a fact as it is, without the checks of `add`.
    pub fn put(&self, fact: &Fact, everywhere: bool) -> Result<PathBuf, String> {
        let root = if fact.confidential { &self.private } else { &self.shared };
        let project = self.projects.first().map_or(GLOBAL, String::as_str);
        let folder = root.join(if everywhere { GLOBAL } else { project });
        let file = folder.join(format!("{}.md", fact.key));
        fs::create_dir_all(&folder).map_err(|e| at(&folder, e))?;
        let next = folder.join(format!("{}.{}.next", fact.key, std::process::id()));
        fs::write(&next, fact.print()).map_err(|e| at(&next, e))?;
        fs::rename(&next, &file).map_err(|e| at(&file, e))?;
        Ok(file)
    }

    /// Deletes a fact and returns its text.
    pub fn remove(&self, key: &str) -> Result<String, String> {
        let places = self.places(key);
        let text = read(places.first().ok_or_else(|| format!("there is no fact {key}"))?)?.text;
        for path in places {
            fs::remove_file(&path).map_err(|e| at(&path, e))?;
        }
        Ok(text)
    }

    /// The facts that best match a search, best first.
    pub fn search(&self, query: &str, most: usize, today: &str) -> Result<Vec<Fact>, String> {
        Ok(ranked(self.facts(today)?, query, 1, most))
    }

    /// The facts worth showing without being asked. One shared word is often chance, so two
    /// must match when the message has two.
    pub fn related(&self, message: &str, most: usize, today: &str) -> Result<Vec<Fact>, String> {
        Ok(ranked(self.facts(today)?, message, 2, most))
    }

    fn similar(&self, new: &New, today: &str) -> Result<Vec<Fact>, String> {
        let wanted = words(&new.text);
        let mut facts = self.facts(today)?;
        facts.retain(|fact| fact.key != new.key && alike(&wanted, &words(&fact.text)) >= 0.5);
        facts.truncate(3);
        Ok(facts)
    }

    /// Every file that may hold this key, in the order they are read.
    fn places(&self, key: &str) -> Vec<PathBuf> {
        let files = self.folders().into_iter().map(|folder| folder.join(format!("{key}.md")));
        files.filter(|path| path.is_file()).collect()
    }

    fn folders(&self) -> Vec<PathBuf> {
        let names = self.projects.iter().map(String::as_str).chain([GLOBAL]);
        names.flat_map(|name| [self.private.join(name), self.shared.join(name)]).collect()
    }
}

fn check(new: &New, today: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if !(3..=80).contains(&new.key.len()) || !new.key.chars().all(plain) {
        return Err(format!(
            "`{}` is no key; use 3 to 80 small letters, digits and dashes, like `commit-language`",
            new.key
        ));
    }
    if new.text.trim().is_empty() {
        return Err("a fact needs text".to_owned());
    }
    if new.names.len() > 3 {
        return Err("use at most three other names".to_owned());
    }
    if let Some(until) = &new.until
        && (!is_date(until) || until.as_str() < today)
    {
        return Err(format!("`{until}` is not a coming day; write it like {today}"));
    }
    let all = format!("{}\n{}", new.text, new.names.join("\n"));
    match sensitive(&all) {
        Some(Sensitive::Secret(what)) => {
            Err(format!("this looks like {what}; Hive never stores passwords or keys"))
        }
        Some(Sensitive::Personal(what)) if !new.confidential && !new.not_personal => Err(format!(
            "this looks like {what}; add `--confidential`, or `--not-personal` if it is not about \
             a person"
        )),
        _ => Ok(()),
    }
}

fn ranked(facts: Vec<Fact>, query: &str, least: usize, most: usize) -> Vec<Fact> {
    let query = words(query);
    let least = least.min(query.len()).max(1);
    let text = |fact: &Fact| words(&format!("{} {} {}", fact.key, fact.names.join(" "), fact.text));
    let facts: Vec<(Vec<String>, Fact)> = facts.into_iter().map(|f| (text(&f), f)).collect();
    let has = |words: &[String], word: &String| words.iter().any(|w| same(w, word));
    // A word that few facts have says more than one that is everywhere.
    let weight = |word: &String| {
        let count = facts.iter().filter(|(words, _)| has(words, word)).count();
        (1.0 + as_float(facts.len()) / as_float(count.max(1))).ln()
    };
    let weights: Vec<f64> = query.iter().map(weight).collect();
    let mut scored: Vec<(f64, &Vec<String>, &Fact)> = Vec::new();
    for (words, fact) in &facts {
        let hits = || query.iter().zip(&weights).filter(|(word, _)| has(words, word));
        if hits().count() >= least {
            scored.push((hits().map(|(_, weight)| weight).sum(), words, fact));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.2.added.cmp(&a.2.added)));
    let mut best: Vec<(&Vec<String>, &Fact)> = Vec::new();
    for (_, words, fact) in scored {
        if best.len() == most {
            break;
        }
        // Two facts that say the same take one place.
        if !best.iter().any(|(other, _)| alike(words, other) >= 0.8) {
            best.push((words, fact));
        }
    }
    best.into_iter().map(|(_, fact)| fact.clone()).collect()
}

/// The share of words that two texts have in common, from 0 to 1.
fn alike(a: &[String], b: &[String]) -> f64 {
    let common = a.iter().filter(|word| b.iter().any(|other| same(word, other))).count();
    let all = a.len() + b.len() - common.min(b.len());
    if all == 0 { 0.0 } else { as_float(common) / as_float(all) }
}

fn as_float(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

fn read(path: &Path) -> Result<Fact, String> {
    let key = path.file_stem().unwrap_or_default().to_string_lossy();
    let text = fs::read_to_string(path).map_err(|e| at(path, e))?;
    Ok(Fact::parse(&key, &text))
}

/// The fact files directly in a folder. No folder means none.
fn files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other.map_err(|e| at(folder, e))?,
    };
    let paths = entries.map(|e| Ok(e?.path())).collect::<io::Result<Vec<_>>>();
    let mut paths = paths.map_err(|e| at(folder, e))?;
    paths.retain(|path| path.extension().is_some_and(|e| e == "md"));
    paths.sort();
    Ok(paths)
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}
