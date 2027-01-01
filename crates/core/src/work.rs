use serde::{Deserialize, Serialize};

use crate::State;
use crate::state::{next, text};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkStatus {
    Open,
    /// Taken by the session with this id.
    Started(String),
    Done,
    Dropped,
}

/// One piece of work. Whether it is ready is never stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub id: u32,
    pub title: String,
    /// Work that must be finished first. Only older items, so there is never a cycle.
    pub needs: Vec<u32>,
    pub status: WorkStatus,
    /// What is done, what comes next and why, for whoever takes it over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    /// Dropped work does not count.
    pub total: usize,
}

impl Work {
    pub fn finished(&self) -> bool {
        matches!(self.status, WorkStatus::Done | WorkStatus::Dropped)
    }
}

impl State {
    pub fn add_work(&mut self, title: &str, needs: Vec<u32>) -> Result<u32, String> {
        let title = text(title, "work")?;
        for id in &needs {
            self.work_item(*id)?;
        }
        let id = next(self.work.iter().map(|w| w.id));
        self.work.push(Work { id, title, needs, status: WorkStatus::Open, note: None });
        Ok(id)
    }

    /// Gives ready work to `session` when one of the `slots` is free. Two sessions can never
    /// both get it.
    pub fn start_work(&mut self, id: u32, session: &str, slots: usize) -> Result<(), String> {
        let session = text(session, "a session id")?;
        let work = self.work_item(id)?;
        match &work.status {
            WorkStatus::Open => {}
            WorkStatus::Started(owner) if *owner == session => return Ok(()),
            WorkStatus::Started(owner) => {
                return Err(format!(
                    "w{id} belongs to session {owner}. If that one has ended, run `hive work \
                     release w{id}` first"
                ));
            }
            WorkStatus::Done | WorkStatus::Dropped => return Err(format!("w{id} is finished")),
        }
        let waits = self.waits_for(work);
        if !waits.is_empty() {
            return Err(format!("w{id} waits for {}", waits.join(", ")));
        }
        if self.free_slots(slots) == 0 {
            return Err(format!("all {slots} slots are taken; finish or release work first"));
        }
        self.set_work(id, WorkStatus::Started(session))
    }

    pub fn free_slots(&self, slots: usize) -> usize {
        slots.saturating_sub(self.started().count())
    }

    /// Started work with the session that has it.
    pub fn started(&self) -> impl Iterator<Item = (&Work, &str)> {
        self.work.iter().filter_map(|w| match &w.status {
            WorkStatus::Started(session) => Some((w, session.as_str())),
            _ => None,
        })
    }

    /// Says where a piece of work stands.
    pub fn note_work(&mut self, id: u32, note: &str) -> Result<(), String> {
        let note = text(note, "a note")?;
        let work = self.work.iter_mut().find(|w| w.id == id);
        work.ok_or_else(|| format!("there is no work w{id}"))?.note = Some(note);
        Ok(())
    }

    /// Returns started work to the pool, for example when its session is gone.
    pub fn release_work(&mut self, id: u32) -> Result<(), String> {
        match self.work_item(id)?.status {
            WorkStatus::Started(_) => self.set_work(id, WorkStatus::Open),
            _ => Err(format!("w{id} is not started")),
        }
    }

    pub fn finish_work(&mut self, id: u32, dropped: bool) -> Result<(), String> {
        if self.work_item(id)?.finished() {
            return Err(format!("w{id} is already finished"));
        }
        self.set_work(id, if dropped { WorkStatus::Dropped } else { WorkStatus::Done })
    }

    /// Open work that nothing holds back, oldest first.
    pub fn ready(&self) -> impl Iterator<Item = &Work> {
        self.work.iter().filter(|w| w.status == WorkStatus::Open && self.waits_for(w).is_empty())
    }

    /// The unfinished work and open questions that hold `work` back.
    pub fn waits_for(&self, work: &Work) -> Vec<String> {
        let needs = work.needs.iter().copied();
        let needs = needs.filter(|id| self.work.iter().any(|w| w.id == *id && !w.finished()));
        let questions = self.questions.iter().filter(|q| q.holds(work.id));
        needs.map(|id| format!("w{id}")).chain(questions.map(|q| format!("q{}", q.id))).collect()
    }

    pub fn progress(&self) -> Progress {
        let count = |status: &WorkStatus| self.work.iter().filter(|w| w.status == *status).count();
        let dropped = count(&WorkStatus::Dropped);
        Progress { done: count(&WorkStatus::Done), total: self.work.len() - dropped }
    }

    pub(crate) fn work_item(&self, id: u32) -> Result<&Work, String> {
        self.work.iter().find(|w| w.id == id).ok_or_else(|| format!("there is no work w{id}"))
    }

    fn set_work(&mut self, id: u32, status: WorkStatus) -> Result<(), String> {
        let work = self.work.iter_mut().find(|w| w.id == id);
        work.ok_or_else(|| format!("there is no work w{id}"))?.status = status;
        Ok(())
    }
}
