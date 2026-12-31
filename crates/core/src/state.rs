use serde::{Deserialize, Serialize};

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
