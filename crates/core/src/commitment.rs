use serde::{Deserialize, Serialize};

/// When a commitment is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trigger {
    /// A standing rule. It is shown to every session.
    Always,
    /// Work that must be finished. It is shown, and an agent may not stop while it is open.
    BeforeStop,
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
pub struct Commitment {
    pub id: u32,
    pub text: String,
    pub trigger: Trigger,
    pub status: Status,
}

/// Everything Hive stores for one project.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub commitments: Vec<Commitment>,
}

impl State {
    /// Records an instruction. `supersedes` names the open one it replaces.
    pub fn commit(
        &mut self,
        text: &str,
        trigger: Trigger,
        supersedes: Option<u32>,
    ) -> Result<u32, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("a commitment needs text".to_owned());
        }
        let id = self.commitments.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        if let Some(old) = supersedes {
            self.close(old, Status::Superseded(id))?;
        }
        let text = text.to_owned();
        self.commitments.push(Commitment { id, text, trigger, status: Status::Open });
        Ok(id)
    }

    /// Ends an open commitment. A closed one keeps its first outcome.
    pub fn close(&mut self, id: u32, status: Status) -> Result<(), String> {
        let found = self.commitments.iter_mut().find(|c| c.id == id);
        let commitment = found.ok_or_else(|| format!("there is no commitment c{id}"))?;
        if commitment.status != Status::Open {
            return Err(format!("commitment c{id} is already closed"));
        }
        commitment.status = status;
        Ok(())
    }

    pub fn open(&self) -> impl Iterator<Item = &Commitment> {
        self.commitments.iter().filter(|c| c.status == Status::Open)
    }

    /// What a session is told when it starts. `None` when nothing is open.
    pub fn briefing(&self) -> Option<String> {
        let lines: Vec<String> = self.open().map(line).collect();
        (!lines.is_empty()).then(|| {
            format!(
                "Instructions from the user for this project, kept by Hive. They still hold after \
                 a compaction or a new session.\n{}\nWhen one marked \"before stop\" is met, run \
                 `hive commitment done <id>`. Only the user may withdraw one.",
                lines.join("\n")
            )
        })
    }

    /// Why an agent may not stop yet. `None` when it may.
    pub fn stop_reason(&self) -> Option<String> {
        let unmet = self.open().filter(|c| c.trigger == Trigger::BeforeStop);
        let lines: Vec<String> = unmet.map(line).collect();
        (!lines.is_empty()).then(|| {
            format!(
                "The user asked for this before you stop:\n{}\nFinish it, then run `hive commitment \
                 done <id>`. If you cannot, tell the user what is missing and why.",
                lines.join("\n")
            )
        })
    }
}

fn line(commitment: &Commitment) -> String {
    let mark = match commitment.trigger {
        Trigger::Always => "always",
        Trigger::BeforeStop => "before stop",
    };
    format!("- c{} [{mark}] {}", commitment.id, commitment.text)
}
