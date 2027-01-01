use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::date::is_date;
use crate::upkeep::{Concern, concerns};
use crate::words::{all_words, same, words};
use crate::{Fact, Sensitive, history, sensitive};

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
    pub from: Option<String>,
    /// Makes it a topic page.
    pub title: Option<String>,
    /// Why an older text with this key no longer holds.
    pub because: Option<String>,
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
    /// It holds in every project.
    pub everywhere: bool,
}

const GLOBAL: &str = "global";

impl Knowledge {
    /// The facts under Hive's own folder `home`, for a project known by these names.
    pub fn new(home: &Path, projects: Vec<String>) -> Self {
        Self { shared: home.join("knowledge"), private: home.join("private"), projects }
    }

    /// Every fact that holds here on the day `today`, the project's own first.
    pub fn facts(&self, today: &str) -> Result<Vec<Fact>, String> {
        let mut facts = self.all()?;
        facts.retain(|fact| fact.holds(today));
        Ok(facts)
    }

    /// What a person should look at.
    pub fn concerns(&self, today: &str) -> Result<Vec<Concern>, String> {
        Ok(concerns(&self.all()?, today))
    }

    /// Every fact, also those that ended.
    pub fn all(&self) -> Result<Vec<Fact>, String> {
        let mut found: BTreeMap<String, Fact> = BTreeMap::new();
        let mut order = Vec::new();
        for folder in self.folders() {
            for path in files(&folder)? {
                let mut fact = read(&path)?;
                fact.confidential = folder.starts_with(&self.private);
                if !found.contains_key(&fact.key) {
                    order.push(fact.key.clone());
                    found.insert(fact.key.clone(), fact);
                }
            }
        }
        Ok(order.iter().filter_map(|key| found.remove(key)).collect())
    }

    /// Saves a fact. One with the same key is replaced. What the new one does not say, its
    /// names, where it holds and that it is confidential, stays as it was.
    pub fn add(&self, mut new: New, today: &str) -> Result<Added, String> {
        new.text = new.text.replace("\r\n", "\n").trim().to_owned();
        let before = self.all()?.into_iter().find(|fact| fact.key == new.key);
        if let Some(before) = before {
            new.everywhere |= self.is_global(&new.key);
            // Only removing it makes a confidential fact an ordinary one.
            new.confidential |= before.confidential;
            if before.text == new.text {
                new.from = new.from.or(before.from);
            }
            new.title = new.title.or(before.title);
            if new.names.is_empty() {
                new.names = before.names;
            }
        }
        check(&new, today)?;
        let similar = self.similar(&new, today)?;
        let old = self.places(&new.key);
        let replaced = old.first().map(|path| read(path)).transpose()?.map(|fact| fact.text);
        let replaced = replaced.filter(|text| *text != new.text);
        if let (Some(text), Some(path)) = (&replaced, old.first()) {
            let because = new.because.as_deref();
            history::note(&self.history(path), &new.key, today, "replaced", because, text)?;
        }
        let fact = Fact {
            key: new.key,
            names: new.names,
            added: today.to_owned(),
            until: new.until,
            from: new.from,
            title: new.title,
            text: new.text,
            confidential: new.confidential,
        };
        let file = self.put(&fact, new.everywhere)?;
        for path in old.iter().filter(|path| **path != file) {
            fs::remove_file(path).map_err(|e| at(path, e))?;
        }
        Ok(Added { replaced, similar, everywhere: new.everywhere })
    }

    /// Writes a fact as it is, without the checks of `add`. Only for the facts of an old Hive,
    /// which were checked by then. It goes with that conversion.
    pub fn put(&self, fact: &Fact, everywhere: bool) -> Result<PathBuf, String> {
        let root = if fact.confidential { &self.private } else { &self.shared };
        let project = self.projects.first().map_or(GLOBAL, String::as_str);
        let folder = root.join(if everywhere { GLOBAL } else { project });
        let file = folder.join(format!("{}.md", fact.key));
        fs::create_dir_all(&folder).map_err(|e| at(&folder, e))?;
        write(&file, fact)?;
        Ok(file)
    }

    /// Gives a fact other names and leaves the rest of it alone.
    pub fn name(&self, key: &str, names: Vec<String>) -> Result<(), String> {
        check_names(&names)?;
        let places = self.places(key);
        let path = places.first().ok_or_else(|| format!("there is no fact {key}"))?;
        let fact = Fact { names, ..read(path)? };
        write(path, &fact)
    }

    /// Deletes a fact and returns its text, which goes to the history.
    pub fn remove(&self, key: &str, because: Option<&str>, today: &str) -> Result<String, String> {
        let places = self.places(key);
        let path = places.first().ok_or_else(|| format!("there is no fact {key}"))?;
        if because.is_some_and(|because| because.contains('\n') || sensitive(because).is_some()) {
            return Err("a reason is one line without personal data, passwords or keys".to_owned());
        }
        let text = read(path)?.text;
        history::note(&self.history(path), key, today, "removed", because, &text)?;
        for path in &places {
            fs::remove_file(path).map_err(|e| at(path, e))?;
        }
        Ok(text)
    }

    /// Deletes a fact and everything the history says about it.
    pub fn forget(&self, key: &str) -> Result<(), String> {
        for path in self.places(key) {
            fs::remove_file(&path).map_err(|e| at(&path, e))?;
        }
        for folder in self.folders() {
            history::forget(&self.history(&folder.join("any")), key)?;
        }
        Ok(())
    }

    /// What a fact said before.
    pub fn past(&self, key: &str) -> Result<Vec<String>, String> {
        let mut found = Vec::new();
        for folder in self.folders() {
            found.extend(history::of(&self.history(&folder.join("any")), key)?);
        }
        Ok(found)
    }

    /// The file that keeps the history for the folder of `fact`.
    fn history(&self, fact: &Path) -> PathBuf {
        let folder = fact.parent().unwrap_or(fact);
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        folder.with_file_name("history").join(format!("{name}.md"))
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

    fn is_global(&self, key: &str) -> bool {
        let global = [&self.private, &self.shared].map(|root| root.join(GLOBAL));
        self.places(key).iter().any(|path| global.iter().any(|folder| path.starts_with(folder)))
    }

    /// Every file that may hold this key, in the order they are read. Anything but a key could
    /// lead out of the store, so it has none.
    fn places(&self, key: &str) -> Vec<PathBuf> {
        if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Vec::new();
        }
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
    // Windows keeps these names for devices, and a fact may have to go there.
    let device = ["con", "prn", "aux", "nul"].contains(&new.key.as_str())
        || new.key.len() == 4 && ["com", "lpt"].iter().any(|name| new.key.starts_with(name));
    if device {
        return Err(format!("Windows cannot store a file named `{}`; use another key", new.key));
    }
    if new.text.trim().is_empty() {
        return Err("a fact needs text".to_owned());
    }
    check_names(&new.names)?;
    if let Some(until) = &new.until
        && (!is_date(until) || until.as_str() < today)
    {
        return Err(format!("`{until}` is not a coming day; write it like {today}"));
    }
    let one_line = |text: &Option<String>| text.as_ref().is_none_or(|text| !text.contains('\n'));
    if !one_line(&new.from) || !one_line(&new.title) || !one_line(&new.because) {
        return Err("a source, title or reason is one line".to_owned());
    }
    let more = [&new.from, &new.title, &new.because].map(|text| text.as_deref().unwrap_or(""));
    let all = format!("{}\n{}\n{}", new.text, new.names.join("\n"), more.join("\n"));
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

fn check_names(names: &[String]) -> Result<(), String> {
    if names.len() > 3 {
        return Err("use at most three other names".to_owned());
    }
    match names.iter().find(|name| name.contains([',', '\n']) || name.trim().is_empty()) {
        Some(name) => Err(format!("`{name}` is no name; use a few words without a comma")),
        None => Ok(()),
    }
}

/// A fact with its words: those that name the subject, and those of the text.
struct Entry {
    fact: Fact,
    subject: Vec<String>,
    text: Vec<String>,
}

impl Entry {
    fn new(fact: Fact) -> Self {
        let title = fact.title.as_deref().unwrap_or("");
        let subject = all_words(&format!("{} {title} {}", fact.key, fact.names.join(" ")));
        let text = all_words(&fact.text);
        Self { fact, subject, text }
    }

    /// How often a word comes up. One that names the subject counts twice.
    fn count(&self, word: &str) -> f64 {
        let count = |words: &[String]| words.iter().filter(|w| same(w, word)).count();
        as_float(2 * count(&self.subject) + count(&self.text))
    }

    fn length(&self) -> f64 {
        as_float(self.subject.len() + self.text.len())
    }
}

/// The places of the texts that match a query, best first. `least` words must match.
pub fn matching(query: &str, texts: &[&str], least: usize, most: usize) -> Vec<usize> {
    let fact = |(index, text): (usize, &&str)| Fact {
        key: index.to_string(),
        text: (*text).to_owned(),
        ..Fact::default()
    };
    let found = ranked(texts.iter().enumerate().map(fact).collect(), query, least, most);
    found.iter().filter_map(|fact| fact.key.parse().ok()).collect()
}

/// The facts that match best, by the usual measure for text (BM25). `least` words must match.
pub(crate) fn ranked(facts: Vec<Fact>, query: &str, least: usize, most: usize) -> Vec<Fact> {
    let query = words(query);
    let least = least.min(query.len()).max(1);
    let entries: Vec<Entry> = facts.into_iter().map(Entry::new).collect();
    let total = as_float(entries.len());
    let average = entries.iter().map(Entry::length).sum::<f64>() / total.max(1.0);
    // For each entry, how often each word of the query is in it.
    let counts: Vec<Vec<f64>> =
        entries.iter().map(|entry| query.iter().map(|word| entry.count(word)).collect()).collect();
    // A word that few facts have says more than one that is everywhere.
    let weights: Vec<f64> = (0..query.len())
        .map(|word| as_float(counts.iter().filter(|count| count[word] > 0.0).count()))
        .map(|having| (1.0 + total / having.max(1.0)).ln())
        .collect();
    let mut scored: Vec<(f64, &Entry)> = Vec::new();
    for (entry, counts) in entries.iter().zip(&counts) {
        if counts.iter().filter(|count| **count > 0.0).count() < least {
            continue;
        }
        // The second mention adds less than the first, and a long text matches by chance.
        let brake = 1.2 * (0.5 + 0.5 * entry.length() / average);
        let score = counts.iter().zip(&weights).map(|(n, weight)| weight * n * 2.2 / (n + brake));
        scored.push((score.sum(), entry));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.fact.added.cmp(&a.1.fact.added)));
    let mut best: Vec<&Entry> = Vec::new();
    for (_, entry) in scored {
        if best.len() == most {
            break;
        }
        // Two facts that say the same take one place.
        if !best.iter().any(|other| alike(&entry.text, &other.text) >= 0.8) {
            best.push(entry);
        }
    }
    best.into_iter().map(|entry| entry.fact.clone()).collect()
}

/// The share of words that two texts have in common, from 0 to 1.
pub(crate) fn alike(a: &[String], b: &[String]) -> f64 {
    let common = a.iter().filter(|word| b.iter().any(|other| same(word, other))).count();
    let all = a.len() + b.len() - common.min(b.len());
    if all == 0 { 0.0 } else { as_float(common) / as_float(all) }
}

fn as_float(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

/// Replaces a file in one step.
fn write(path: &Path, fact: &Fact) -> Result<(), String> {
    let next = path.with_extension(format!("{}.next", std::process::id()));
    fs::write(&next, fact.print()).map_err(|e| at(&next, e))?;
    fs::rename(&next, path).map_err(|e| at(path, e))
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
