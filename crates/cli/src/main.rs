//! The `hive` command. It parses and routes; the other crates do the work.

mod args;
mod checklist;
mod discord;
mod guard;
mod hook;
mod knowledge;
mod questions;
mod setup;
mod sync;
mod usage;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{
    env,
    fmt::Write,
    io::{self, IsTerminal},
};

use args::{
    Command, Commitment, LanguageName, Model, Orchestrate, Question, Settings, Work, WorkStyleName,
};
use clap::Parser;
use hive_core::{
    Ask, Language, Outcome, Scope, State, Status, Store, Trigger, WorkStatus, WorkStyle,
};

/// Prints a message for people, in their language.
macro_rules! say {
    ($($message:tt)*) => {
        println!("{}", $crate::local(&format!($($message)*), &std::io::stdout()))
    };
}
pub(crate) use say;

fn main() -> ExitCode {
    // `hive ... | head` closes the pipe early. That is no fault of anybody.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info.to_string().contains("failed printing to stdout") {
            std::process::exit(0);
        }
        usual(info);
    }));
    let command = Command::try_parse().unwrap_or_else(|error| {
        if language(&io::stdout()) != Language::En {
            let text = local(&error.render().to_string(), &io::stdout());
            if error.use_stderr() {
                eprint!("{text}")
            } else {
                print!("{text}")
            }
            std::process::exit(error.exit_code());
        }
        error.exit()
    });
    let quiet = matches!(
        command,
        Command::Install
            | Command::Uninstall
            | Command::Doctor
            | Command::Daily
            | Command::RefreshUsage { .. }
            | Command::Hook { .. }
    );
    let done = run(command);
    // An agent reads this as well, and it may be the first to run the new program.
    if !quiet && setup::behind() {
        let text = "note: the hooks use an older version of Hive; run `hive install`";
        eprintln!("{}", local(text, &io::stderr()));
    }
    // A person at a terminal has no session that would tell them.
    if !quiet
        && io::stderr().is_terminal()
        && let Ok(hosts) = setup::unhooked()
        && !hosts.is_empty()
    {
        let text =
            format!("note: Hive does not work in {} yet; run `hive install`", hosts.join(", "));
        eprintln!("{}", local(&text, &io::stderr()));
    }
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{}", local(&format!("hive: {message}"), &io::stderr()));
            ExitCode::FAILURE
        }
    }
}

fn local(text: &str, out: &impl IsTerminal) -> String {
    hive_core::say(language(out), text)
}

/// The user's language when a person reads it, and English for an agent. `HIVE_LANGUAGE` decides
/// where that guess is wrong.
fn language(out: &impl IsTerminal) -> Language {
    match forced_language() {
        Some(language) => language,
        _ if !out.is_terminal() => Language::En,
        _ => {
            let settings = hive_home().and_then(|home| hive_core::Settings::read(&home));
            settings.ok().and_then(|settings| settings.language).unwrap_or_else(system_language)
        }
    }
}

fn forced_language() -> Option<Language> {
    match env::var("HIVE_LANGUAGE").as_deref() {
        Ok("ko") => Some(Language::Ko),
        Ok("en") => Some(Language::En),
        _ => None,
    }
}

/// The language of this computer, for a user who has not chosen one.
fn system_language() -> Language {
    forced_language().unwrap_or_else(|| {
        let korean = sys_locale::get_locale().is_some_and(|name| name.starts_with("ko"));
        if korean { Language::Ko } else { Language::En }
    })
}

fn notice(role: &str, ran: &str, why: &str, result: &str) -> Result<(), String> {
    let role = hive_core::Role::find(role)?;
    let settings = hive_core::Settings::read(&hive_home()?)?;
    if settings.notices {
        let language = settings.language.unwrap_or_else(system_language);
        println!("{}", role.block(language, ran, why, result));
    } else {
        println!("The user turned notices off. Show none.");
    }
    Ok(())
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Commitment(command) => commitment(&here()?, command),
        Command::Work(command) => work(&here()?, command),
        Command::Question(command) => question(&here()?, command),
        Command::Orchestrate(command) => orchestrate(&here()?, command),
        Command::Model(command) => model(command),
        Command::Knowledge(command) => knowledge::run(command),
        Command::Setup { language, terminal } => questions::run(language.map(chosen), terminal),
        Command::Protect(command) => guard::protect(command),
        Command::Note { text } => note(&here()?, text),
        Command::Recent { forget } => recent(&here()?, forget),
        Command::Usage => usage::show(),
        Command::RefreshUsage { host } => usage::refresh(&host),
        Command::StatusLine { host } => hook::status_line(&host),
        Command::Settings(command) => settings(command),
        Command::Checklist { file, no_open } => checklist::ask(&file, !no_open),
        Command::Install => setup::install(),
        Command::Uninstall => setup::uninstall(),
        Command::Doctor => setup::doctor(),
        Command::Backup { command: Some(command) } => setup::old_backups(command),
        Command::Backup { command: None } => setup::backup(),
        Command::Discord(command) => discord::run(command),
        Command::Sync { command, deletions } => sync::run(command, deletions),
        Command::Update => setup::update(),
        Command::Clean { project, yes } => setup::clean(&project, yes),
        Command::Daily => setup::daily(),
        Command::Import { file, yes } => setup::import(&file, yes),
        Command::Notice { role, ran, why, result } => notice(&role, &ran, &why, &result),
        Command::Hook { host, event } => hook::hook(&host, event),
    }
}

fn commitment(store: &Store, command: Commitment) -> Result<(), String> {
    match command {
        Commitment::Add { text, before_stop, session, supersedes } => {
            let trigger = if before_stop { Trigger::BeforeStop } else { Trigger::Always };
            let scope = session.map_or(Scope::Project, Scope::Session);
            let before = store.read()?;
            let id = store.update(|state| state.commit(&text, scope, trigger, supersedes))?;
            println!("c{id}");
            similar(&before, &text, supersedes);
        }
        Commitment::List { session } => {
            for item in store.read()?.binding(session.as_deref()) {
                let mark = if item.trigger == Trigger::BeforeStop { " (before stop)" } else { "" };
                println!("c{}{mark} {}", item.id, item.text);
            }
        }
        Commitment::Done { id, session } => {
            store.update(|state| state.meet(id, session.as_deref()))?;
        }
        Commitment::Withdraw { id } => store.update(|state| state.close(id, Status::Withdrawn))?,
    }
    Ok(())
}

/// Shows instructions on the same subject. Only the agent and the user can tell a conflict.
fn similar(before: &State, text: &str, supersedes: Option<u32>) {
    let others: Vec<_> =
        before.binding(None).into_iter().filter(|one| Some(one.id) != supersedes).collect();
    let texts: Vec<&str> = others.iter().map(|one| one.text.as_str()).collect();
    let found = hive_knowledge::matching(text, &texts, 3, 3);
    if found.is_empty() {
        return;
    }
    println!(
        "These instructions may be about the same. If they conflict with the new one, ask the user \
         whether it replaces them, joins them or both stay, then use `hive commitment withdraw ID`:"
    );
    for index in found {
        println!("- c{} {}", others[index].id, texts[index]);
    }
}

fn work(store: &Store, command: Work) -> Result<(), String> {
    match command {
        Work::Add { title, needs } => {
            println!("w{}", store.update(|state| state.add_work(&title, needs))?);
        }
        Work::List => print!("{}", work_list(&store.read()?)),
        Work::Start { id, session } => {
            let settings = hive_core::Settings::read(&hive_home()?)?;
            let seen = hive_core::Seen::read(store.local())?;
            store.update(|state| {
                let extra = state.started().any(|(_, owner)| owner != session);
                if extra && let Some(reason) = usage::hold(&session, &settings, &seen)? {
                    return Err(reason);
                }
                state.start_work(id, &session, settings.slots(now()))
            })?;
        }
        Work::Note { id, text } => store.update(|state| state.note_work(id, &text))?,
        Work::Release { id } => store.update(|state| state.release_work(id))?,
        Work::Done { id } => store.update(|state| state.finish_work(id, false))?,
        Work::Drop { id } => store.update(|state| state.finish_work(id, true))?,
    }
    Ok(())
}

fn orchestrate(store: &Store, command: Orchestrate) -> Result<(), String> {
    let commander = match command {
        Orchestrate::Start { session } => Some(session),
        Orchestrate::Stop => None,
        Orchestrate::Status => {
            let slots = hive_core::Settings::read(&hive_home()?)?.slots(now());
            println!("{}", store.read()?.status(slots));
            return Ok(());
        }
    };
    store.update(|state| {
        if let (Some(old), Some(new)) = (&state.commander, &commander)
            && old != new
        {
            return Err(format!(
                "session {old} leads this project; run `hive orchestrate stop` first"
            ));
        }
        state.commander = commander;
        Ok(())
    })
}

fn note(store: &Store, text: Option<String>) -> Result<(), String> {
    match text {
        Some(text) => store.update(|state| state.write_note(&text, now())),
        None => {
            let note = store.read()?.note;
            println!("{}", note.map_or("There is no note.".to_owned(), |note| note.text));
            Ok(())
        }
    }
}

fn recent(store: &Store, forget: bool) -> Result<(), String> {
    if forget {
        hive_core::Recent::forget(store.local())?;
        say!("Forgotten.");
        return Ok(());
    }
    let messages = hive_core::Recent::read(store.local())?.messages;
    if messages.is_empty() {
        say!("Hive keeps no messages here.");
    }
    for message in messages {
        let ago = message.ago(now());
        println!("{}, session {}, {ago}:\n{}\n", message.host, message.session, message.text);
    }
    Ok(())
}

fn model(command: Model) -> Result<(), String> {
    let home = hive_home()?;
    let mut settings = hive_core::Settings::read(&home)?;
    match command {
        Model::List => {
            for (kind, hosts) in &settings.models {
                for (host, model) in hosts {
                    println!("{kind} {host} {model}");
                }
            }
            for (host, kinds) in hive_core::models::suggested(&home) {
                for (kind, model) in kinds {
                    let chosen = settings.models.get(&kind).is_some_and(|h| h.contains_key(&host));
                    if !chosen {
                        println!("{kind} {host} {model} (suggested)");
                    }
                }
            }
            return Ok(());
        }
        Model::Set { kind, host, model } => {
            hive_hosts::find(&host)?;
            settings.models.entry(kind).or_default().insert(host, model);
        }
        Model::Clear { kind, host } => {
            let hosts = settings.models.get_mut(&kind);
            hosts
                .and_then(|h| h.remove(&host))
                .ok_or_else(|| format!("no choice for {kind} {host}"))?;
            settings.models.retain(|_, hosts| !hosts.is_empty());
        }
    }
    settings.write(&home)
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
            let question = store.update(|state| state.ask(ask).cloned())?;
            println!("{}", describe(&question));
            let here = env::current_dir().map_err(|e| e.to_string())?;
            let project = hive_core::project_root(&here).map_err(|e| e.to_string())?;
            // The question is kept either way.
            match discord::ask(store, &project, &question) {
                Err(error) => println!("It cannot be answered from Discord: {error}"),
                Ok(true) => println!(
                    "It is in Discord too. Run `hive question wait` in the background to hear the \
                     answer. An answer that comes later reaches the next session."
                ),
                Ok(false) => {}
            }
        }
        Question::List => {
            for item in store.read()?.unanswered() {
                println!("{}", describe(item));
            }
        }
        Question::Wait { minutes } => discord::wait(store, minutes)?,
        Question::Look => discord::look(store)?,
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
            say!("language: {language}");
            say!("slots: {}", settings.slots(now()));
            say!("work style: {}", settings.work_style.map_or("not set", WorkStyle::name));
            for folder in &settings.knowledge_folders {
                say!("connected folder: {}", folder.display());
            }
            say!("usage notice from: {}%", settings.usage.notice);
            for (host, levels) in &settings.usage.hosts {
                for (limit, level) in levels {
                    say!("usage notice from: {level}% in {host} {limit}");
                }
            }
            say!("no extra worker from: {}%", settings.usage.hold);
            say!("backup limit: {} MB", settings.backup_limit_mb);
            let place = settings.backup_place.as_deref().unwrap_or(Path::new("default"));
            say!("backup place: {}", place.display());
            say!("confidential facts in backups: {}", settings.backup_confidential);
            say!("confidential facts in the sync: {}", settings.sync_confidential);
            say!("web pages in your own browser: {}", settings.own_browser);
            let credit = if settings.ai_attribution { "allowed" } else { "refused" };
            say!("AI credit in commits: {credit}");
            say!("notices: {}", settings.notices);
            say!("daily check for a new version: {}", settings.update_check);
            say!("persona: {}", settings.persona.as_deref().unwrap_or("not set"));
            return Ok(());
        }
        Settings::Language { language } => {
            settings.language = Some(chosen(language));
        }
        Settings::WorkStyle { style } => {
            settings.work_style = Some(match style {
                WorkStyleName::HandOver => WorkStyle::HandOver,
                WorkStyleName::Together => WorkStyle::Together,
                WorkStyleName::Short => WorkStyle::Short,
            });
        }
        Settings::Slots { slots, hours: Some(hours) } => {
            // Checked like the usual number, which stays.
            settings.clone().set_slots(slots.into())?;
            settings.more_slots = Some((slots.into(), now() + u64::from(hours) * 3600));
        }
        Settings::Slots { slots, hours: None } => {
            settings.set_slots(slots.into())?;
        }
        Settings::BackupLimit { mb } => settings.backup_limit_mb = mb,
        Settings::UsageNotice { percent, host: Some(host), limit } => {
            hive_hosts::find(&host)?;
            let known = |limit: &String| {
                let (count, unit) = limit.split_once(' ').unwrap_or_default();
                // A host may have names of its own, such as `gemini-weekly`.
                let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
                !limit.is_empty() && limit.chars().all(plain)
                    || count.parse::<u32>().is_ok() && ["minutes", "hours", "days"].contains(&unit)
            };
            if limit.as_ref().is_some_and(|limit| !known(limit)) {
                return Err("name the limit as `hive usage` shows it, such as \"7 days\"".into());
            }
            let levels = settings.usage.hosts.entry(host).or_default();
            levels.insert(limit.unwrap_or_default(), percent);
        }
        Settings::UsageNotice { percent, .. } => settings.usage.notice = percent,
        Settings::UsageHold { percent } => settings.usage.hold = percent,
        Settings::BackupPlace { folder } if folder.as_os_str() == "default" => {
            settings.backup_place = None;
        }
        Settings::BackupPlace { folder } => {
            settings.set_backup_place(&folder, &home)?;
            say!(
                "New backups go there. The old ones stay where they are. They hold the \
                 confidential facts too, so whoever can open that place can read them. `hive \
                 settings backup-confidential false` leaves those out."
            );
        }
        Settings::BackupConfidential { included } => {
            settings.backup_confidential = included;
            say!(
                "{}",
                if included {
                    "Backups hold the confidential facts. Nothing is lost when this computer \
                     breaks, if the backups are on another drive. Whoever can open that place can \
                     read them."
                } else {
                    "Backups leave the confidential facts out. They cannot leak from there. They \
                     are lost with this computer, and a restore cannot bring them back."
                }
            );
        }
        Settings::OwnBrowser { own } => settings.own_browser = own,
        Settings::AiAttribution { allowed } => settings.ai_attribution = allowed,
        Settings::SyncConfidential { sent } => {
            settings.sync_confidential = sent;
            say!(
                "{}",
                if sent {
                    "Confidential facts sync to your private repository. You have them on every \
                     computer. Whoever gets into that account can read them."
                } else {
                    "The confidential facts of this computer stay here. They cannot leak from the \
                     repository, and your other computers do not get them. Those that others send \
                     still arrive. What was sent before stays there until you delete the \
                     repository."
                }
            );
        }
        Settings::UpdateCheck { on } => settings.update_check = on,
        Settings::Notices { shown } => settings.notices = shown,
        Settings::Persona { text } => {
            settings.persona = Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        }
    }
    settings.write(&home)
}

fn chosen(language: LanguageName) -> Language {
    match language {
        LanguageName::En => Language::En,
        LanguageName::Ko => Language::Ko,
    }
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

/// The user's present day. Just after midnight it is another one than in London.
fn today() -> String {
    let offset = i64::from(chrono::Local::now().offset().local_minus_utc());
    hive_knowledge::today(now().saturating_add_signed(offset))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
