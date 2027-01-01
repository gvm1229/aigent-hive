//! What agents are told. Short on purpose: every session pays for each word.

use crate::{Commitment, Language, Outcome, Question, Settings, State, Trigger, Work};

/// Longer lists end with a pointer to the command that shows the rest.
const SHOWN: usize = 10;
/// Seconds after which a note about the work says nothing any more.
const OLD: u64 = 7 * 24 * 60 * 60;

const PRIMER: &str = "Hive keeps what the user decided for this project. It outlives compaction and sessions.\n\
When the user gives a lasting instruction, run `hive commitment add \"...\"` (`--before-stop` if it must be met before you stop, `--supersedes ID` if it replaces one).\n\
When you need a decision, run `hive question ask` and go on with work that does not depend on it.\n\
Hive also keeps facts about the user and their projects. Before you start on a request, search them once: `hive knowledge search` with 6 to 10 words, namely the subject in the user's language and in English, the usual synonyms, and the tool or rule you suspect behind it. Single words, no sentences. The knowledge-capture skill says what to save.\n\
A limit can end this session without warning. On work of more than a few steps, keep `hive note \"what is done, what comes next, why\"` up to date. Any app can then go on.";

impl State {
    /// What a session is told when it starts or loses its context.
    pub fn briefing(&self, session: &str, settings: &Settings, now: u64) -> String {
        let mut parts = vec![format!("{PRIMER}\nThis session's id for `--session`: {session}")];
        match settings.language {
            Some(Language::En) => parts.push("Talk to the user in English.".to_owned()),
            Some(Language::Ko) => parts.push("Talk to the user in Korean.".to_owned()),
            None => {}
        }
        if let Some(persona) = &settings.persona {
            parts.push(format!("How the user wants you to talk: {persona}"));
        }
        parts.extend(settings.work_style.map(|style| style.rule().to_owned()));
        if self.commander.as_deref() == Some(session) {
            parts.push(format!(
                "You lead the workers of this project. Follow the hive-orchestrate skill.\n{}",
                self.status(settings.slots(now))
            ));
        }
        let commitments = self.binding(Some(session)).into_iter().map(|c| commitment(c, session));
        parts.extend(section("Instructions in force, strongest first", commitments, "commitment"));
        let fresh = self.note.as_ref().filter(|note| now.saturating_sub(note.at) < OLD);
        parts.extend(fresh.map(|note| {
            let hours = now.saturating_sub(note.at) / 3600;
            format!("Where the work stood {hours} hours ago: {}", note.text)
        }));
        let mine = self.owned(session).map(work);
        parts.extend(section("Work you started", mine, "work"));
        // A worker has its own task. Anyone else may have to go on where a session ended.
        if self.commander.is_none() {
            let others = self.started().filter(|(_, owner)| *owner != session);
            let others = others.map(|(w, owner)| format!("{} (session {owner})", work(w)));
            parts.extend(section(
                "Work that other sessions started. If the user wants to go on with it here and that \
                 session has ended, run `hive work release ID` and `hive work start ID`",
                others,
                "work",
            ));
        }
        parts.extend(section("Work ready to start", self.ready().map(work), "work"));
        let questions = self.unanswered().into_iter().map(question);
        parts.extend(section("Questions the user has not answered", questions, "question"));
        parts.join("\n\n")
    }

    /// Why `session` may not stop yet. `None` when it may.
    pub fn stop_reason(&self, session: &str, settings: &Settings, now: u64) -> Option<String> {
        self.unfinished(session).or_else(|| self.idle_commander(session, settings.slots(now)))
    }

    /// Where the work stands, for the commander.
    pub fn status(&self, slots: usize) -> String {
        let progress = self.progress();
        let mut parts = vec![format!(
            "{} of {} done, {} of {slots} slots free",
            progress.done,
            progress.total,
            self.free_slots(slots)
        )];
        let started = self.started().map(|(w, session)| format!("{} ({session})", work(w)));
        parts.extend(section("Started", started, "work"));
        parts.extend(section("Ready", self.ready().map(work), "work"));
        let open = self.unanswered().into_iter().map(question);
        parts.extend(section("Questions for the user", open, "question"));
        parts.join("\n")
    }

    /// A commander may wait for workers or for the user, but not leave ready work and free slots.
    fn idle_commander(&self, session: &str, slots: usize) -> Option<String> {
        let idle = self.commander.as_deref() == Some(session)
            && self.free_slots(slots) > 0
            && self.ready().next().is_some();
        idle.then(|| {
            format!(
                "You lead this project and ready work has a free slot.\n{}\nStart it, or run `hive \
                 orchestrate stop` if the user wants to end here.",
                self.status(slots)
            )
        })
    }

    fn unfinished(&self, session: &str) -> Option<String> {
        let due = self.binding(Some(session)).into_iter();
        let due = due.filter(|c| c.trigger == Trigger::BeforeStop && !c.met(session));
        let due = due.map(|c| commitment(c, session));
        let started = self.owned(session).filter(|w| self.waits_for(w).is_empty()).map(work);
        let lines: Vec<String> = due.chain(started).collect();
        (!lines.is_empty()).then(|| {
            format!(
                "This is still open:\n{}\nFinish it and run `hive commitment done ID --session {session}` or \
                 `hive work done ID`. If only the user can unblock it, run `hive question ask --holds ID`. If you \
                 cannot finish, tell the user what is missing and why.",
                lines.join("\n")
            )
        })
    }

    fn owned(&self, session: &str) -> impl Iterator<Item = &Work> {
        self.started().filter(move |(_, owner)| *owner == session).map(|(work, _)| work)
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

fn commitment(item: &Commitment, session: &str) -> String {
    let mark = match item.trigger {
        _ if item.met(session) => " (met in this session)",
        Trigger::Always => "",
        Trigger::BeforeStop => " (before you stop)",
    };
    format!("- c{}{mark} {}", item.id, item.text)
}

fn work(item: &Work) -> String {
    let note = item.note.as_ref().map(|note| format!(" [{note}]")).unwrap_or_default();
    format!("- w{} {}{note}", item.id, item.title)
}

fn question(item: &Question) -> String {
    match &item.outcome {
        Outcome::Assumed(option) => format!("- q{} {} Going on with: {option}", item.id, item.text),
        _ => format!("- q{} {}", item.id, item.text),
    }
}
