//! Answers the calls that hosts make, and shows what they report.

use std::env;
use std::io::{self, Read};

use hive_core::Settings;
use hive_hosts::{Event, Host, Window};

use crate::args::EventName;
use crate::{hive_home, home, now, setup, store};

pub fn hook(host: &str, event: EventName) -> Result<(), String> {
    let host = hive_hosts::find(host)?;
    let event = match event {
        EventName::SessionStart => Event::SessionStart,
        EventName::Stop => Event::Stop,
    };
    let request = host.request(event, &input()?)?;
    let state = store(&request.folder)?.read()?;
    let settings = Settings::read(&hive_home()?)?;
    let text = match event {
        Event::SessionStart => {
            let mut text = state.briefing(&request.session, &settings);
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
