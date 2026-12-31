//! Commands that touch the hosts: their hook files, and the calls they make.

use std::io::{self, Read};
use std::path::Path;
use std::{env, fs};

use hive_core::Settings;
use hive_hosts::{Event, Host};

use crate::args::EventName;
use crate::{hive_home, home, store};

pub fn install() -> Result<(), String> {
    let program = env::current_exe().map_err(|e| e.to_string())?;
    let program = program.to_str().ok_or("the path of hive is not valid text")?;
    each_host(|host, text| hive_hosts::install(host, text, program, cfg!(windows)))
}

pub fn uninstall() -> Result<(), String> {
    each_host(hive_hosts::uninstall)
}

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

/// Rewrites the hook file of every host whose folder exists.
fn each_host(change: impl Fn(&Host, &str) -> Result<String, String>) -> Result<(), String> {
    let home = home()?;
    for host in hive_hosts::all() {
        let folder = host.folder(&home, |name| env::var_os(name));
        if !folder.is_dir() {
            println!("{}: not found, skipped", host.title);
            continue;
        }
        let file = host.hooks_file(&folder);
        let at = |error: String| format!("{}: {error}", file.display());
        let old = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(at(error.to_string())),
        };
        let new = change(&host, &old).map_err(at)?;
        if new != old {
            replace(&file, &new).map_err(|e| at(e.to_string()))?;
        }
        println!("{}: {}", host.title, file.display());
        for gap in &host.gaps {
            println!("  note: {gap}");
        }
    }
    Ok(())
}

fn replace(file: &Path, text: &str) -> io::Result<()> {
    // A linked file keeps its link.
    let file = if file.exists() { fs::canonicalize(file)? } else { file.to_owned() };
    let mut next = file.clone().into_os_string();
    next.push(".hive-next");
    fs::write(&next, text)?;
    fs::rename(&next, &file)
}
