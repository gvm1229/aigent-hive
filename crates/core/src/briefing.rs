//! What agents are told. Short on purpose: every session pays for each word.

use crate::{Commitment, Language, Outcome, Question, Settings, State, Trigger, Work, WorkStatus};

/// Longer lists end with a pointer to the command that shows the rest.
const SHOWN: usize = 10;

const PRIMER: &str = "Hive keeps what the user decided for this project. It outlives compaction and sessions.\n\
When the user gives a lasting instruction, run `hive commitment add \"...\"` (`--before-stop` if it must be met before you stop, `--supersedes ID` if it replaces one).\n\
When you need a decision, run `hive question ask` and go on with work that does not depend on it.";

impl State {
    /// What a session is told when it starts or loses its context.
    pub fn briefing(&self, session: &str, settings: &Settings) -> String {
        let mut parts = vec![format!("{PRIMER}\nThis session's id for `--session`: {session}")];
        match settings.language {
            Some(Language::En) => parts.push("Talk to the user in English.".to_owned()),
            Some(Language::Ko) => parts.push("Talk to the user in Korean.".to_owned()),
            None => {}
        }
        if let Some(persona) = &settings.persona {
            parts.push(format!("How the user wants you to talk: {persona}"));
        }
        let commitments = self.binding(Some(session)).into_iter().map(commitment);
        parts.extend(section("Instructions in force, strongest first", commitments, "commitment"));
        let mine = self.owned(session).map(work);
        parts.extend(section("Work you started", mine, "work"));
        parts.extend(section("Work ready to start", self.ready().map(work), "work"));
        let questions = self.unanswered().into_iter().map(question);
        parts.extend(section("Questions the user has not answered", questions, "question"));
        parts.join("\n\n")
    }

    /// Why `session` may not stop yet. `None` when it may.
    pub fn stop_reason(&self, session: &str) -> Option<String> {
        let due = self.binding(Some(session)).into_iter();
        let due = due.filter(|c| c.trigger == Trigger::BeforeStop).map(commitment);
        let started = self.owned(session).filter(|w| self.waits_for(w).is_empty()).map(work);
        let lines: Vec<String> = due.chain(started).collect();
        (!lines.is_empty()).then(|| {
            format!(
                "This is still open:\n{}\nFinish it and run `hive commitment done ID` or `hive work \
                 done ID`. If only the user can unblock it, run `hive question ask --holds ID`. If you \
                 cannot finish, tell the user what is missing and why.",
                lines.join("\n")
            )
        })
    }

    fn owned(&self, session: &str) -> impl Iterator<Item = &Work> {
        self.work
            .iter()
            .filter(move |w| matches!(&w.status, WorkStatus::Started(owner) if owner == session))
    }
}

fn section(title: &str, lines: impl Iterator<Item = String>, command: &str) -> Option<String> {
    let mut lines: Vec<String> = lines.collect();
    if lines.is_empty() {
        return None;
    }
    let hidden = lines.len().saturating_sub(SHOWN);
    lines.truncate(SHOWN);
    if hidden > 0 {
        lines.push(format!("- {hidden} more: `hive {command} list`"));
    }
    Some(format!("{title}:\n{}", lines.join("\n")))
}

fn commitment(item: &Commitment) -> String {
    let mark = match item.trigger {
        Trigger::Always => "",
        Trigger::BeforeStop => " (before you stop)",
    };
    format!("- c{}{mark} {}", item.id, item.text)
}

fn work(item: &Work) -> String {
    format!("- w{} {}", item.id, item.title)
}

fn question(item: &Question) -> String {
    match &item.outcome {
        Outcome::Assumed(option) => format!("- q{} {} Going on with: {option}", item.id, item.text),
        _ => format!("- q{} {}", item.id, item.text),
    }
}
