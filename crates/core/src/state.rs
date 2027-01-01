use serde::{Deserialize, Serialize};

use hive_guard::Protected;

use crate::{Commitment, Question, Work};

/// Everything Hive stores for one project. What follows from it is computed on read.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// The session that leads the others, if one does.
    pub commander: Option<String>,
    pub commitments: Vec<Commitment>,
    pub work: Vec<Work>,
    pub questions: Vec<Question>,
    /// Where the work stands, for whoever goes on with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Note>,
    /// Files that no agent may change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected: Vec<Protected>,
}

/// A short text that the next one replaces.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub text: String,
    /// Seconds since 1970.
    pub at: u64,
}

impl State {
    pub fn write_note(&mut self, note: &str, at: u64) -> Result<(), String> {
        self.note = Some(Note { text: text(note, "a note")?, at });
        Ok(())
    }
}

/// The next id after the largest one in use.
pub(crate) fn next(ids: impl Iterator<Item = u32>) -> u32 {
    ids.max().unwrap_or(0) + 1
}

/// Trims text a person or agent gave and refuses an empty one.
pub(crate) fn text(text: &str, what: &str) -> Result<String, String> {
    match text.trim() {
        "" => Err(format!("{what} needs text")),
        text => Ok(text.to_owned()),
    }
}
