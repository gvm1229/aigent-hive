//! Answers the calls that hosts make, and shows what they report.

use std::fs;
use std::io::{self, Read};

use hive_core::{Language, Message, Notice, Recent, Seen, Settings, Store};
use hive_hosts::{Event, Host, Request, Text};
use hive_knowledge::{Sensitive, sensitive};

use serde_json::{Value, json};

use crate::args::EventName;
use crate::{discord, guard, hive_home, home, knowledge, now, setup, store, sync, today, usage};

/// How many facts one message may bring along.
const FACTS: usize = 5;

pub fn hook(host: &str, event: EventName) -> Result<(), String> {
    let host = hive_hosts::find(host)?;
    let event = match event {
        EventName::SessionStart => Event::SessionStart,
        EventName::Prompt => Event::Prompt,
        EventName::PreTool => Event::PreTool,
        EventName::Stop => Event::Stop,
    };
    let mut answer = Answer::default();
    setup::hook_ran(&host, event).unwrap_or_else(|error| answer.problems.push(error));
    // What goes wrong inside Hive is told to the user in this answer. Nobody reads a log.
    if let Err(error) = fill(&mut answer, &host, event) {
        answer.problems.push(error);
    }
    let settings = settings(&mut answer.problems);
    let text = match (&answer.reply, &answer.aside) {
        (Some(text), _) => Some(Text::Reply(text)),
        (None, Some(text)) if host.hears_asides() => Some(Text::Aside(text)),
        _ => None,
    };
    // A notice says what the agent was told, so it goes along with that or not at all.
    let shown = settings.notices && text.is_some();
    let language = settings.language.unwrap_or_else(crate::system_language);
    let mut lines: Vec<String> =
        answer.notices.iter().filter(|_| shown).map(|notice| notice.line(language)).collect();
    if host.module.is_some() {
        let shown: &[Notice] = if shown { &answer.notices } else { &[] };
        screen(&answer.session, event, shown, language)
            .unwrap_or_else(|error| answer.problems.push(error));
    }
    if !answer.problems.is_empty() {
        answer.problems.dedup();
        let problems = answer.problems.join("; ");
        let problem = format!("Hive had a problem: {problems}. Run `hive doctor`.");
        if !setup::told(&host, event, &problem) {
            lines.push(hive_core::say(language, &problem));
        }
    }
    let notice = (!lines.is_empty()).then(|| lines.join("\n"));
    if let Some(answer) = host.answer(event, text, notice.as_deref())? {
        println!("{answer}");
    }
    Ok(())
}

/// What Hive answers to one call.
#[derive(Default)]
struct Answer {
    session: String,
    /// What the agent is told. Before a tool that is why it may not run.
    reply: Option<String>,
    /// What the agent should know while its tool runs.
    aside: Option<String>,
    /// What the user sees about it.
    notices: Vec<Notice>,
    /// What went wrong in extras, so that the rest still arrives.
    problems: Vec<String>,
}

fn fill(answer: &mut Answer, host: &Host, event: Event) -> Result<(), String> {
    let mut request = host.request(event, &input()?)?;
    request.session.clone_into(&mut answer.session);
    // Antigravity has conversations without a folder.
    if request.folder.as_os_str().is_empty() {
        request.folder = home()?;
    }
    let store = store(&request.folder)?;
    match event {
        Event::SessionStart => session_start(answer, &store, host, &request),
        Event::Prompt => prompt(answer, &store, host, request),
        Event::PreTool => pre_tool(answer, &store, host, &request),
        Event::Stop => stop(answer, &store, host, &request),
    }
}

fn pre_tool(
    answer: &mut Answer,
    store: &Store,
    host: &Host,
    request: &Request,
) -> Result<(), String> {
    let settings = settings(&mut answer.problems);
    // Files stay guarded when the state of the project cannot be read.
    let state = store.read().unwrap_or_else(|error| {
        answer.problems.push(error);
        hive_core::State::default()
    });
    if let Some((reason, notice)) = guard::refusal(request, store, &state, &settings)? {
        answer.reply = Some(reason);
        answer.notices.push(notice);
        return Ok(());
    }
    let mut parts = Vec::new();
    if let Some((text, notice)) = guard::aside(request, &state)? {
        parts.push(text);
        answer.notices.extend(notice);
    }
    // A long turn has no other moment to hear that a limit is near.
    if host.hears_asides() {
        let mut seen = Seen::read(store.local())?;
        if let Some((text, notice)) = usage::reminder(host, &request.session, &settings, &mut seen)?
        {
            parts.push(text);
            answer.notices.push(notice);
            seen.write()?;
        }
    }
    answer.aside = (!parts.is_empty()).then(|| parts.join("\n\n"));
    Ok(())
}

fn stop(answer: &mut Answer, store: &Store, host: &Host, request: &Request) -> Result<(), String> {
    if !request.may_hold {
        return Ok(());
    }
    let (settings, state) = (settings(&mut answer.problems), store.read()?);
    let result = "the agent looks at it before it stops";
    let mut parts = Vec::new();
    if let Some(text) = guard::aftermath(request, store, &settings)? {
        parts.push(text);
        let why = "something is not as you left it";
        answer.notices.push(Notice::new("hades", "Checked what changed", why, result));
    }
    if let Some(text) = state.stop_reason(&request.session, &settings, now()) {
        parts.push(text);
        let why = "something you asked for is still open";
        answer.notices.push(Notice::new("athena", "Kept the agent at work", why, result));
    }
    answer.reply = (!parts.is_empty()).then(|| parts.join("\n\n"));
    usage::start_refresh(host)?;
    sync::start()
}

fn session_start(
    answer: &mut Answer,
    store: &Store,
    host: &Host,
    request: &Request,
) -> Result<(), String> {
    let settings = settings(&mut answer.problems);
    let problems = &mut answer.problems;
    sync::instructions(store, &request.folder).unwrap_or_else(|error| problems.push(error));
    let state = store.read()?;
    let mut parts = vec![state.briefing(&request.session, &settings, now())];
    if settings.own_browser && host.has_preview() {
        parts.push(guard::OWN_BROWSER.to_owned());
    }
    let mut seen = Seen::read(store.local())?;
    // Whatever this session saw before is gone from its memory now.
    seen.forget(&request.session);
    seen.first(&request.session, &format!("host {}", host.name));
    guard::start(store, &request.folder, &request.session, &mut seen)
        .unwrap_or_else(|error| problems.push(error));
    parts.extend(guard::outside_a_project(&request.folder)?);
    // A worker follows its commander, and a cleared conversation starts afresh on purpose.
    let worker = state.commander.as_ref().is_some_and(|leader| *leader != request.session);
    if !worker && !request.cleared {
        match Recent::read(store.local()) {
            Ok(recent) => {
                if let Some(text) = recent.handover(&request.session, now()) {
                    parts.push(text);
                    parts.extend(guard::stands(&request.folder));
                    // Without work left open this is only background, and no news for the user.
                    if state.note.is_some() || state.started().next().is_some() {
                        answer.notices.push(Notice::new(
                            "poseidon",
                            "Passed the work on",
                            "this session goes on from another one",
                            "the agent knows your last messages and the note",
                        ));
                    }
                }
            }
            Err(error) => problems.push(error),
        }
    }
    if !worker {
        match knowledge::at_start(&request.folder) {
            Ok(text) => parts.extend(text),
            Err(error) => problems.push(error),
        }
    }
    match usage::reminder(host, &request.session, &settings, &mut seen) {
        Ok(found) => {
            if let Some((text, notice)) = found {
                parts.push(text);
                answer.notices.push(notice);
            }
        }
        Err(error) => problems.push(format!("usage: {error}")),
    }
    match setup::unhooked() {
        Ok(hosts) if hosts.is_empty() => {}
        Ok(hosts) => parts.push(format!(
            "Tell the user once: {} on this computer does not have Hive's present hooks, so Hive \
             does not work there. `hive install` adds them.",
            hosts.join(" and ")
        )),
        Err(error) => problems.push(error),
    }
    match setup::unheard() {
        Ok(hosts) if hosts.is_empty() => {}
        Ok(hosts) => parts.push(format!(
            "Tell the user once: Hive's hooks have not run in {} since Hive last changed them. If \
             they used it since then, it skips the hooks. `hive doctor` says what to do.",
            hosts.join(" and ")
        )),
        Err(error) => problems.push(error),
    }
    match setup::news() {
        Ok(Some(version)) if settings.update_check => {
            let day = format!("version {version} {}", today());
            if seen.first("any", &day) {
                parts.push(format!(
                    "Tell the user once: Hive {version} is out. `hive update` installs it when they \
                     want it."
                ));
                let why = "a new version is out";
                let result = format!("`hive update` installs {version}");
                answer.notices.push(Notice::new(
                    "eileithyia",
                    "Looked for a new version",
                    why,
                    &result,
                ));
            }
        }
        Ok(_) => {}
        Err(error) => problems.push(error),
    }
    seen.write().unwrap_or_else(|error| problems.push(error));
    match sync::news() {
        Ok(Some(problem)) if seen.first("any", &format!("sync {} {problem}", today())) => {
            parts.push(format!("Tell the user once: {problem}."));
            seen.write().unwrap_or_else(|error| problems.push(error));
        }
        Ok(_) => {}
        Err(error) => problems.push(error),
    }
    sync::start().unwrap_or_else(|error| problems.push(format!("sync: {error}")));
    usage::start_refresh(host).unwrap_or_else(|error| problems.push(format!("usage: {error}")));
    match discord::news(store, &state, |name| seen.first(&request.session, name)) {
        Ok(Some(text)) => {
            parts.push(text);
            seen.write().unwrap_or_else(|error| problems.push(error));
        }
        Ok(None) => {}
        Err(error) => problems.push(error),
    }
    if discord::waits(store) {
        setup::start_alone_in(&request.folder, &["question", "look"])
            .unwrap_or_else(|error| problems.push(format!("Discord: {error}")));
    }
    setup::start_daily().unwrap_or_else(|e| problems.push(format!("daily work: {e}")));
    answer.reply = Some(parts.join("\n\n"));
    Ok(())
}

/// Writes down what the user should see, for a module that shows it in the host. Each message of
/// the user starts a new page.
fn screen(
    session: &str,
    event: Event,
    notices: &[Notice],
    language: Language,
) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if session.is_empty() || !session.chars().all(plain) {
        return Ok(());
    }
    let folder = hive_home()?.join("local").join("screen");
    let file = folder.join(format!("{session}.json"));
    let old = fs::read(&file).ok().filter(|_| event != Event::Prompt);
    let mut page: Value =
        old.and_then(|old| serde_json::from_slice(&old).ok()).unwrap_or(json!({"notices": []}));
    if notices.is_empty() {
        if event == Event::Prompt {
            let _ = fs::remove_file(&file);
        }
        return Ok(());
    }
    if let Some(list) = page["notices"].as_array_mut() {
        list.extend(
            notices.iter().map(|one| json!({"title": one.title(), "text": one.text(language)})),
        );
        // More than this covers the conversation.
        let extra = list.len().saturating_sub(4);
        list.drain(..extra);
    }
    let count = page["notices"].as_array().map_or(0, Vec::len);
    page["at"] = json!(format!("{} {count} {}", now(), std::process::id()));
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    hive_guard::replace(&file, &page.to_string())
}

/// The settings, or the defaults when the file cannot be read.
fn settings(notices: &mut Vec<String>) -> Settings {
    hive_home().and_then(|home| Settings::read(&home)).unwrap_or_else(|error| {
        notices.push(format!("{error}; using the default settings"));
        Settings::default()
    })
}

/// Keeps what the user wrote, for a session that has to take over, and finds facts about it.
fn prompt(answer: &mut Answer, store: &Store, host: &Host, request: Request) -> Result<(), String> {
    let Some(text) = request.prompt else { return Ok(()) };
    if matches!(sensitive(&text), Some(Sensitive::Secret(_))) {
        return Ok(());
    }
    let message = Message {
        host: host.title.clone(),
        session: request.session.clone(),
        at: now(),
        text: text.clone(),
    };
    // Five messages are not worth a repair. A file that cannot be read starts again.
    let mut recent = Recent::read(store.local()).unwrap_or_default();
    if !recent.add(message) {
        return Ok(());
    }
    recent.write(store.local()).unwrap_or_else(|error| answer.problems.push(error));
    let mut seen = Seen::read(store.local())?;
    let mut facts = knowledge::open(&request.folder)?.related(&text, FACTS, &today())?;
    facts.retain(|fact| seen.first(&request.session, &format!("fact {}", fact.key)));
    let mut parts = Vec::new();
    if !facts.is_empty() {
        parts.push(knowledge::told(&facts));
        let keys: Vec<&str> = facts.iter().map(|fact| fact.key.as_str()).collect();
        let why = "your message is about them";
        answer.notices.push(Notice::new("apollon", "Found facts", why, &keys.join(", ")));
    }
    match discord::news(store, &store.read()?, |name| seen.first(&request.session, name)) {
        Ok(text) => parts.extend(text),
        Err(error) => answer.problems.push(error),
    }
    let settings = settings(&mut answer.problems);
    match usage::reminder(host, &request.session, &settings, &mut seen) {
        Ok(found) => {
            if let Some((text, notice)) = found {
                parts.push(text);
                answer.notices.push(notice);
            }
        }
        Err(error) => answer.problems.push(format!("usage: {error}")),
    }
    if !parts.is_empty() {
        seen.write()?;
    }
    answer.reply = (!parts.is_empty()).then(|| parts.join("\n\n"));
    Ok(())
}

pub fn status_line(host: &str) -> Result<(), String> {
    let host = hive_hosts::find(host)?;
    println!("{}", hive_usage::record(&hive_home()?, &host, &input()?)?);
    Ok(())
}

fn input() -> Result<String, String> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    Ok(input)
}
