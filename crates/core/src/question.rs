use serde::{Deserialize, Serialize};

use crate::State;
use crate::state::{next, text};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Waits for the user, and so does the work it holds.
    Open,
    /// Easy to undo, so work went on with this option. The user may still change it.
    Assumed(String),
    Answered(String),
}

/// One question for the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: u32,
    pub text: String,
    pub options: Vec<String>,
    pub recommended: Option<String>,
    /// Work that waits while the question is open.
    pub holds: Vec<u32>,
    pub outcome: Outcome,
}

/// A question as an agent puts it.
#[derive(Default)]
pub struct Ask {
    pub text: String,
    pub options: Vec<String>,
    pub recommended: Option<String>,
    pub holds: Vec<u32>,
    /// The choice is easy to undo.
    pub reversible: bool,
}

impl Question {
    pub(crate) fn holds(&self, work: u32) -> bool {
        self.outcome == Outcome::Open && self.holds.contains(&work)
    }
}

impl State {
    /// Queues a question. A reversible choice with a recommendation does not wait: the
    /// recommendation is taken and the user sees it as an assumption.
    pub fn ask(&mut self, ask: Ask) -> Result<&Question, String> {
        let text = text(&ask.text, "a question")?;
        if let Some(option) = &ask.recommended
            && !ask.options.contains(option)
        {
            return Err(format!("the recommendation \"{option}\" is not one of the options"));
        }
        for id in &ask.holds {
            self.work_item(*id)?;
        }
        let outcome = match &ask.recommended {
            Some(option) if ask.reversible => Outcome::Assumed(option.clone()),
            None if ask.reversible => {
                return Err("a reversible question needs a recommendation to go on with".to_owned());
            }
            _ => Outcome::Open,
        };
        let id = next(self.questions.iter().map(|q| q.id));
        let Ask { options, recommended, holds, .. } = ask;
        self.questions.push(Question { id, text, options, recommended, holds, outcome });
        Ok(&self.questions[self.questions.len() - 1])
    }

    /// Records the user's answer. Returns the assumption it overturns, if any.
    pub fn answer(&mut self, id: u32, answer: &str) -> Result<Option<String>, String> {
        let answer = text(answer, "an answer")?;
        let question = self.questions.iter_mut().find(|q| q.id == id);
        let question = question.ok_or_else(|| format!("there is no question q{id}"))?;
        let before = match &question.outcome {
            Outcome::Answered(old) => return Err(format!("q{id} was already answered: {old}")),
            Outcome::Assumed(option) if *option != answer => Some(option.clone()),
            Outcome::Assumed(_) | Outcome::Open => None,
        };
        question.outcome = Outcome::Answered(answer);
        Ok(before)
    }

    /// Questions the user has not answered, the ones that hold work first.
    pub fn unanswered(&self) -> Vec<&Question> {
        let answered = |q: &&Question| !matches!(q.outcome, Outcome::Answered(_));
        let mut found: Vec<&Question> = self.questions.iter().filter(answered).collect();
        found.sort_by_key(|q| q.outcome != Outcome::Open);
        found
    }
}
