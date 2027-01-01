//! Questions an agent asks as a page with buttons. Every click is saved to a JSON file.

mod server;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use server::serve;

const SCHEMA: u32 = 1;

/// The questions, written by an agent.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checklist {
    schema: u32,
    title: String,
    #[serde(default)]
    intro: String,
    /// Words on the two buttons, when "Yes" and "No" do not say enough.
    #[serde(default)]
    yes: Option<String>,
    #[serde(default)]
    no: Option<String>,
    groups: Vec<Group>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    title: String,
    items: Vec<Item>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    title: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    suggest: Option<Suggestion>,
    /// Why the agent suggests it.
    #[serde(default)]
    why: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Suggestion {
    Yes,
    No,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Choice {
    Yes,
    No,
    /// The user has not decided. Never a yes and never a no.
    #[default]
    Postponed,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Answer {
    pub choice: Choice,
    #[serde(default)]
    pub note: String,
}

/// What the agent reads. Every question is in it from the start, as postponed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Answers {
    schema: u32,
    /// True once the user pressed the finish button.
    pub finished: bool,
    pub answers: BTreeMap<String, Answer>,
}

impl Checklist {
    pub fn read(file: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(file).map_err(|e| at(file, e))?;
        let list: Self = serde_json::from_str(&text).map_err(|e| at(file, e))?;
        list.check().map_err(|e| at(file, e))?;
        Ok(list)
    }

    fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!("schema {}, this Hive reads schema {SCHEMA}", self.schema));
        }
        let mut seen = BTreeSet::new();
        for id in self.ids() {
            if !seen.insert(id) {
                return Err(format!("the id \"{id}\" is used twice"));
            }
        }
        if seen.is_empty() { Err("there are no questions".to_owned()) } else { Ok(()) }
    }

    fn ids(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().flat_map(|g| &g.items).map(|item| item.id.as_str())
    }
}

/// The answers file of one checklist, and what is in it.
pub struct Sheet {
    pub path: PathBuf,
    pub answers: Answers,
}

impl Sheet {
    /// Opens `NAME.answers.json` next to `NAME.json`. Earlier answers are kept.
    pub fn open(list: &Checklist, file: &Path) -> Result<Self, String> {
        let path = file.with_extension("answers.json");
        let mut answers = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| at(&path, e))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Answers { schema: SCHEMA, finished: false, answers: BTreeMap::new() }
            }
            Err(error) => return Err(at(&path, error)),
        };
        answers.finished = false;
        for id in list.ids() {
            answers.answers.entry(id.to_owned()).or_default();
        }
        let mut sheet = Self { path, answers: answers.clone() };
        sheet.save(answers)?;
        Ok(sheet)
    }

    fn answer(&mut self, id: &str, answer: Answer) -> Result<(), String> {
        let mut next = self.answers.clone();
        *next.answers.get_mut(id).ok_or_else(|| format!("no question \"{id}\""))? = answer;
        self.save(next)
    }

    fn finish(&mut self) -> Result<(), String> {
        let next = Answers { finished: true, ..self.answers.clone() };
        self.save(next)
    }

    /// Memory changes only after the file did, so the page never shows an unsaved answer as saved.
    fn save(&mut self, next: Answers) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
        let side = self.path.with_extension("json.next");
        fs::write(&side, text + "\n").map_err(|e| at(&side, e))?;
        fs::rename(&side, &self.path).map_err(|e| at(&self.path, e))?;
        self.answers = next;
        Ok(())
    }

    pub fn count(&self, choice: Choice) -> usize {
        self.answers.answers.values().filter(|a| a.choice == choice).count()
    }
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}
