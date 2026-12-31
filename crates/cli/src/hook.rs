//! Answers the calls that hosts make.

use std::io::{self, Read};

use hive_core::Settings;
use hive_hosts::Event;

use crate::args::EventName;
use crate::{hive_home, store};

pub fn hook(host: &str, event: EventName) -> Result<(), String> {
    let host = hive_hosts::find(host)?;
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    let (event, text) = match event {
        EventName::SessionStart => {
            let request = host.request(Event::SessionStart, &input)?;
            let state = store(&request.folder)?.read()?;
            let settings = Settings::read(&hive_home()?)?;
            (Event::SessionStart, Some(state.briefing(&request.session, &settings)))
        }
        EventName::Stop => {
            let request = host.request(Event::Stop, &input)?;
            let state = store(&request.folder)?.read()?;
            let reason = state.stop_reason(&request.session);
            (Event::Stop, reason.filter(|_| request.may_hold))
        }
    };
    if let Some(text) = text {
        println!("{}", host.reply(event, &text));
    }
    Ok(())
}
