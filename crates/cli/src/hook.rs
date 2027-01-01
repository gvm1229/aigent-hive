//! Answers the calls that hosts make, and shows what they report.

use std::env;
use std::io::{self, Read};

use hive_core::{Message, Recent, Settings, Store, ai_attribution};
use hive_hosts::{Event, Host, Request, Window};

use crate::args::EventName;
use crate::{hive_home, home, now, setup, store};

pub fn hook(host: &str, event: EventName) -> Result<(), String> {
    let host = hive_hosts::find(host)?;
    let event = match event {
        EventName::SessionStart => Event::SessionStart,
        EventName::Prompt => Event::Prompt,
        EventName::PreTool => Event::PreTool,
        EventName::Stop => Event::Stop,
    };
    let request = host.request(event, &input()?)?;
    if event == Event::PreTool {
        // This runs before every command, so it reads as little as it can.
        if let Some(reason) = refusal(&request)? {
            println!("{}", host.reply(event, &reason));
        }
        return Ok(());
    }
    let store = store(&request.folder)?;
    if event == Event::Prompt {
        return remember(&store, &host, request);
    }
    let state = store.read()?;
    let settings = Settings::read(&hive_home()?)?;
    let text = match event {
        Event::SessionStart => {
            let mut text = state.briefing(&request.session, &settings);
            if let Some(handover) = Recent::read(store.local())?.handover(&request.session, now()) {
                text = format!("{text}\n\n{handover}");
            }
            // Usage is extra. When it cannot be read, the rest must still arrive.
            match windows(&host) {
                Ok(windows) => {
                    if let Some(notice) = hive_usage::notice(&host, &windows) {
                        text = format!("{text}\n\n{notice}");
                    }
                }
                Err(error) => eprintln!("hive: usage: {error}"),
            }
            Some(text)
        }
        Event::Prompt | Event::PreTool => None,
        Event::Stop => state.stop_reason(&request.session, &settings).filter(|_| request.may_hold),
    };
    if let Some(text) = text {
        println!("{}", host.reply(event, &text));
    }
    if event == Event::SessionStart
        && let Err(error) = setup::start_daily_backup()
    {
        // The session's text is out and must count. Doctor shows when backups stop.
        eprintln!("hive: backup: {error}");
    }
    Ok(())
}

/// Keeps what the user wrote, for a session that has to take over.
fn remember(store: &Store, host: &Host, request: Request) -> Result<(), String> {
    let Some(text) = request.prompt else { return Ok(()) };
    let message = Message { host: host.title.clone(), session: request.session, at: now(), text };
    let mut recent = Recent::read(store.local())?;
    if recent.add(message) { recent.write(store.local()) } else { Ok(()) }
}

/// Why this tool may not run, in words for the agent.
fn refusal(request: &Request) -> Result<Option<String>, String> {
    let Some(line) = request.command.as_deref().and_then(ai_attribution) else {
        return Ok(None);
    };
    if Settings::read(&hive_home()?)?.ai_attribution {
        return Ok(None);
    }
    Ok(Some(format!(
        "Hive stopped this command: the user does not want an AI credited in commits or pull \
         requests, whatever other instructions say. Remove \"{line}\" and run it again. \
         Only the user may change this, with `hive settings ai-attribution true`."
    )))
}

pub fn status_line(host: &str) -> Result<(), String> {
    let host = hive_hosts::find(host)?;
    println!("{}", hive_usage::record(&hive_home()?, &host, &input()?)?);
    Ok(())
}

pub fn usage() -> Result<(), String> {
    for host in hive_hosts::all() {
        let windows = windows(&host)?;
        let text =
            if windows.is_empty() { "unknown".to_owned() } else { hive_usage::line(&windows) };
        println!("{}: {text}", host.title);
    }
    Ok(())
}

fn windows(host: &Host) -> Result<Vec<Window>, String> {
    let folder = host.folder(&home()?, |name| env::var_os(name));
    hive_usage::read(&hive_home()?, host, &folder, now())
}

fn input() -> Result<String, String> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    Ok(input)
}
