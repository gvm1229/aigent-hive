//! The `hive` command. It parses and routes; the other crates do the work.

mod args;
mod hook;
mod setup;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fmt::Write};

use args::{Command, Commitment, LanguageName, Question, Settings, Work};
use clap::Parser;
use hive_core::{Ask, Language, Outcome, Scope, State, Status, Store, Trigger, WorkStatus};

fn main() -> ExitCode {
    match run(Command::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("hive: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Commitment(command) => commitment(&here()?, command),
        Command::Work(command) => work(&here()?, command),
        Command::Question(command) => question(&here()?, command),
        Command::Settings(command) => settings(command),
        Command::Install => setup::install(),
        Command::Uninstall => setup::uninstall(),
        Command::Doctor => setup::doctor(),
        Command::Backup => setup::backup(),
        Command::Import { file, yes } => setup::import(&file, yes),
        Command::Hook { host, event } => hook::hook(&host, event),
    }
}

fn commitment(store: &Store, command: Commitment) -> Result<(), String> {
    match command {
        Commitment::Add { text, before_stop, session, supersedes } => {
            let trigger = if before_stop { Trigger::BeforeStop } else { Trigger::Always };
            let scope = session.map_or(Scope::Project, Scope::Session);
            let id = store.update(|state| state.commit(&text, scope, trigger, supersedes))?;
            println!("c{id}");
        }
        Commitment::List { session } => {
            for item in store.read()?.binding(session.as_deref()) {
                let mark = if item.trigger == Trigger::BeforeStop { " (before stop)" } else { "" };
                println!("c{}{mark} {}", item.id, item.text);
            }
        }
        Commitment::Done { id } => store.update(|state| state.close(id, Status::Done))?,
        Commitment::Withdraw { id } => store.update(|state| state.close(id, Status::Withdrawn))?,
    }
    Ok(())
}

fn work(store: &Store, command: Work) -> Result<(), String> {
    match command {
        Work::Add { title, needs } => {
            println!("w{}", store.update(|state| state.add_work(&title, needs))?);
        }
        Work::List => print!("{}", work_list(&store.read()?)),
        Work::Start { id, session } => store.update(|state| state.start_work(id, &session))?,
        Work::Release { id } => store.update(|state| state.release_work(id))?,
        Work::Done { id } => store.update(|state| state.finish_work(id, false))?,
        Work::Drop { id } => store.update(|state| state.finish_work(id, true))?,
    }
    Ok(())
}

fn work_list(state: &State) -> String {
    let progress = state.progress();
    let mut text = format!("{} of {} done\n", progress.done, progress.total);
    for item in state.work.iter().filter(|w| !w.finished()) {
        let waits = state.waits_for(item);
        let status = match &item.status {
            _ if !waits.is_empty() => format!("waits for {}", waits.join(", ")),
            WorkStatus::Started(session) => format!("started by {session}"),
            _ => "ready".to_owned(),
        };
        let _ = writeln!(text, "w{} [{status}] {}", item.id, item.title);
    }
    text
}

fn question(store: &Store, command: Question) -> Result<(), String> {
    match command {
        Question::Ask { text, options, recommend: recommended, reversible, holds } => {
            let ask = Ask { text, options, recommended, holds, reversible };
            println!("{}", store.update(|state| state.ask(ask).map(describe))?);
        }
        Question::List => {
            for item in store.read()?.unanswered() {
                println!("{}", describe(item));
            }
        }
        Question::Answer { id, answer } => {
            if let Some(option) = store.update(|state| state.answer(id, &answer))? {
                println!("Work went on with \"{option}\". Change it to match this answer.");
            }
        }
    }
    Ok(())
}

fn describe(item: &hive_core::Question) -> String {
    let mut text = format!("q{} {}", item.id, item.text);
    for option in &item.options {
        let mark = if item.recommended.as_ref() == Some(option) { " (recommended)" } else { "" };
        let _ = write!(text, "\n  - {option}{mark}");
    }
    let _ = match &item.outcome {
        Outcome::Open if item.holds.is_empty() => write!(text, "\n  Waits for the user."),
        Outcome::Open => {
            let held: Vec<String> = item.holds.iter().map(|id| format!("w{id}")).collect();
            write!(text, "\n  Waits for the user. Holds {}.", held.join(", "))
        }
        Outcome::Assumed(option) => write!(text, "\n  Going on with \"{option}\"."),
        Outcome::Answered(answer) => write!(text, "\n  Answered: {answer}"),
    };
    text
}

fn settings(command: Settings) -> Result<(), String> {
    let home = hive_home()?;
    let mut settings = hive_core::Settings::read(&home)?;
    match command {
        Settings::Show => {
            let language = settings.language.map_or("not set", |language| match language {
                Language::En => "en",
                Language::Ko => "ko",
            });
            println!("language: {language}");
            println!("persona: {}", settings.persona.as_deref().unwrap_or("not set"));
            return Ok(());
        }
        Settings::Language { language } => {
            settings.language = Some(match language {
                LanguageName::En => Language::En,
                LanguageName::Ko => Language::Ko,
            });
        }
        Settings::Persona { text } => {
            settings.persona = Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        }
    }
    settings.write(&home)
}

/// The store of the project in the current folder.
fn here() -> Result<Store, String> {
    store(&env::current_dir().map_err(|e| e.to_string())?)
}

fn store(folder: &Path) -> Result<Store, String> {
    let root = hive_core::project_root(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(Store::new(&hive_home()?, &root))
}

fn hive_home() -> Result<PathBuf, String> {
    match env::var_os("HIVE_HOME").filter(|value: &OsString| !value.is_empty()) {
        Some(folder) => Ok(folder.into()),
        None => Ok(home()?.join(".hive")),
    }
}

fn home() -> Result<PathBuf, String> {
    env::home_dir().ok_or_else(|| "cannot find your home folder".to_owned())
}
