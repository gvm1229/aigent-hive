use serde::{Deserialize, Serialize};

use crate::State;
use crate::state::{next, text};

/// When a commitment is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trigger {
    /// A standing rule. It is shown to every session in scope.
    Always,
    /// Work that must be finished. It is shown, and an agent may not stop while it is open.
    BeforeStop,
}

/// Whom a commitment binds. A session's own instruction outranks the project's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    Project,
    Session(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Open,
    Done,
    Withdrawn,
    /// Replaced by the commitment with this id.
    Superseded(u32),
}

/// One instruction from the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commitment {
    pub id: u32,
    pub text: String,
    pub scope: Scope,
    pub trigger: Trigger,
    pub status: Status,
    /// Sessions that did this. It still binds the others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub met_by: Vec<String>,
}

impl Commitment {
    pub(crate) fn met(&self, session: &str) -> bool {
        self.met_by.iter().any(|one| one == session)
    }
}

impl State {
    /// Records an instruction. `supersedes` names the open one it replaces.
    pub fn commit(
        &mut self,
        instruction: &str,
        scope: Scope,
        trigger: Trigger,
        supersedes: Option<u32>,
    ) -> Result<u32, String> {
        let text = text(instruction, "a commitment")?;
        let id = next(self.commitments.iter().map(|c| c.id));
        if let Some(old) = supersedes {
            self.close(old, Status::Superseded(id))?;
        }
        let (status, met_by) = (Status::Open, Vec::new());
        self.commitments.push(Commitment { id, text, scope, trigger, status, met_by });
        Ok(id)
    }

    /// Marks an instruction as met. One that binds the project ends only for `session`:
    /// what one agent did says nothing about the next one.
    pub fn meet(&mut self, id: u32, session: Option<&str>) -> Result<(), String> {
        let commitment = self.open(id)?;
        if commitment.trigger == Trigger::Always {
            return Err(format!(
                "c{id} is a standing instruction. It ends when the user takes it back, with `hive \
                 commitment withdraw c{id}`"
            ));
        }
        match (&commitment.scope, session) {
            (Scope::Session(_), _) => commitment.status = Status::Done,
            (Scope::Project, Some(session)) => {
                if !commitment.met(session) {
                    commitment.met_by.push(session.to_owned());
                }
            }
            (Scope::Project, None) => {
                return Err(format!(
                    "c{id} binds every session. Add `--session` with your id to mark it as met in \
                     yours"
                ));
            }
        }
        Ok(())
    }

    /// Ends an open commitment. A closed one keeps its first outcome.
    pub fn close(&mut self, id: u32, status: Status) -> Result<(), String> {
        self.open(id)?.status = status;
        Ok(())
    }

    fn open(&mut self, id: u32) -> Result<&mut Commitment, String> {
        let found = self.commitments.iter_mut().find(|c| c.id == id);
        let commitment = found.ok_or_else(|| format!("there is no commitment c{id}"))?;
        if commitment.status != Status::Open {
            return Err(format!("commitment c{id} is already closed"));
        }
        Ok(commitment)
    }

    /// Open commitments that bind `session`, strongest first: the session's own before the
    /// project's, and newer before older.
    pub fn binding(&self, session: Option<&str>) -> Vec<&Commitment> {
        let mut found: Vec<&Commitment> = self
            .commitments
            .iter()
            .rev()
            .filter(|c| c.status == Status::Open)
            .filter(|c| match &c.scope {
                Scope::Project => true,
                Scope::Session(owner) => Some(owner.as_str()) == session,
            })
            .collect();
        found.sort_by_key(|c| c.scope == Scope::Project);
        found
    }
}
