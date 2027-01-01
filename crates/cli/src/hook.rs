//! Answers the calls that hosts make, and shows what they report.

use std::io::{self, Read};

use hive_core::{Message, Recent, Seen, Settings, Store};
use hive_hosts::{Event, Host, Request};
use hive_knowledge::{Sensitive, sensitive, today};

use crate::args::EventName;
use crate::{guard, hive_home, home, knowledge, now, setup, store, usage};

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
    let mut notices = Vec::new();
    setup::hook_ran(&host, event).unwrap_or_else(|error| notices.push(error));
    // What goes wrong inside Hive is told to the user in this answer. Nobody reads a log.
    let mut aside = None;
    let text = answer(&host, event, &mut notices, &mut aside).unwrap_or_else(|error| {
        notices.push(error);
        None
    });
    let notice = format!("Hive had a problem: {}. Run `hive doctor`.", notices.join("; "));
    let notice = (!notices.is_empty() && !setup::told(&host, event, &notice)).then_some(notice);
    if text.is_none()
        && notice.is_none()
        && let Some(answer) = aside.and_then(|aside: String| host.aside(event, &aside))
    {
        println!("{answer}");
        return Ok(());
    }
    if let Some(answer) = host.answer(event, text.as_deref(), notice.as_deref())? {
        println!("{answer}");
    }
    Ok(())
}

/// What the agent is told. Before a tool that is why it may not run, and `aside` is what the
/// agent should know while it does. Extras that fail become notices, so the rest still arrives.
fn answer(
    host: &Host,
    event: Event,
    notices: &mut Vec<String>,
    aside: &mut Option<String>,
) -> Result<Option<String>, String> {
    let request = host.request(event, &input()?)?;
    // Antigravity has conversations without a folder.
    let nowhere = request.folder.as_os_str().is_empty();
    let store = store(&if nowhere { home()? } else { request.folder.clone() })?;
    if event == Event::PreTool {
        let (settings, state) = (settings(notices), store.read()?);
        if let Some(reason) = guard::refusal(&request, &store, &state, &settings)? {
            return Ok(Some(reason));
        }
        // A long turn has no other moment to hear that a limit is near.
        let mut seen = Seen::read(store.local())?;
        let near = usage::reminder(host, &request.session, &settings, &mut seen)?;
        if near.is_some() {
            seen.write()?;
        }
        let parts: Vec<String> = guard::aside(&request, &state)?.into_iter().chain(near).collect();
        *aside = (!parts.is_empty()).then(|| parts.join("\n\n"));
        return Ok(None);
    }
    if event == Event::Prompt {
        return prompt(&store, host, request, notices);
    }
    let settings = settings(notices);
    let state = store.read()?;
    if event == Event::Stop {
        if !request.may_hold {
            return Ok(None);
        }
        let open = state.stop_reason(&request.session, &settings, now());
        let broken = guard::aftermath(&request, &store, &state, &settings)?;
        let parts: Vec<String> = broken.into_iter().chain(open).collect();
        return Ok((!parts.is_empty()).then(|| parts.join("\n\n")));
    }
    let mut parts = vec![state.briefing(&request.session, &settings, now())];
    let mut seen = Seen::read(store.local())?;
    // Whatever this session saw before is gone from its memory now.
    seen.forget(&request.session);
    seen.first(&request.session, &format!("host {}", host.name));
    let folder = if nowhere { home()? } else { request.folder.clone() };
    guard::start(&store, &folder, &request.session, &mut seen)
        .unwrap_or_else(|error| notices.push(error));
    parts.extend(guard::outside_a_project(&folder)?);
    // A worker follows its commander, and a cleared conversation starts afresh on purpose.
    let worker = state.commander.as_ref().is_some_and(|leader| *leader != request.session);
    if !worker && !request.cleared {
        match Recent::read(store.local()) {
            Ok(recent) => parts.extend(recent.handover(&request.session, now())),
            Err(error) => notices.push(error),
        }
    }
    if !worker {
        match knowledge::at_start(&folder) {
            Ok(text) => parts.extend(text),
            Err(error) => notices.push(error),
        }
    }
    match usage::reminder(host, &request.session, &settings, &mut seen) {
        Ok(text) => parts.extend(text),
        Err(error) => notices.push(format!("usage: {error}")),
    }
    seen.write().unwrap_or_else(|error| notices.push(error));
    match setup::unhooked() {
        Ok(hosts) if hosts.is_empty() => {}
        Ok(hosts) => parts.push(format!(
            "Tell the user once: {} on this computer does not have Hive's present hooks, so Hive \
             does not work there. `hive install` adds them.",
            hosts.join(" and ")
        )),
        Err(error) => notices.push(error),
    }
    match setup::unheard() {
        Ok(hosts) if hosts.is_empty() => {}
        Ok(hosts) => parts.push(format!(
            "Tell the user once: Hive's hooks have not run in {} since Hive last changed them. If \
             they used it since then, it skips the hooks. `hive doctor` says what to do.",
            hosts.join(" and ")
        )),
        Err(error) => notices.push(error),
    }
    setup::start_daily_backup().unwrap_or_else(|e| notices.push(format!("backup: {e}")));
    Ok(Some(parts.join("\n\n")))
}

/// The settings, or the defaults when the file cannot be read.
fn settings(notices: &mut Vec<String>) -> Settings {
    hive_home().and_then(|home| Settings::read(&home)).unwrap_or_else(|error| {
        notices.push(format!("{error}; using the default settings"));
        Settings::default()
    })
}

/// Keeps what the user wrote, for a session that has to take over, and finds facts about it.
fn prompt(
    store: &Store,
    host: &Host,
    request: Request,
    notices: &mut Vec<String>,
) -> Result<Option<String>, String> {
    let Some(text) = request.prompt else { return Ok(None) };
    if matches!(sensitive(&text), Some(Sensitive::Secret(_))) {
        return Ok(None);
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
        return Ok(None);
    }
    recent.write(store.local()).unwrap_or_else(|error| notices.push(error));
    let mut seen = Seen::read(store.local())?;
    let mut facts = knowledge::open(&request.folder)?.related(&text, FACTS, &today(now()))?;
    facts.retain(|fact| seen.first(&request.session, &format!("fact {}", fact.key)));
    let mut parts = Vec::new();
    if !facts.is_empty() {
        parts.push(knowledge::told(&facts));
    }
    match usage::reminder(host, &request.session, &settings(notices), &mut seen) {
        Ok(text) => parts.extend(text),
        Err(error) => notices.push(format!("usage: {error}")),
    }
    if !parts.is_empty() {
        seen.write()?;
    }
    Ok((!parts.is_empty()).then(|| parts.join("\n\n")))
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
