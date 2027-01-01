//! Remembers when each hook last ran. A host can skip a hook without a word, for example Codex
//! after every change until the user approves it, and only this shows it.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use hive_hosts::{Event, Host};

use crate::{Computer, files};

/// Seconds after which a mark is renewed. Hooks run often, and the mark need not be exact.
const FRESH: u64 = 60 * 60;
/// Seconds the user has to try a host before another one mentions that its hooks never ran.
const PATIENCE: u64 = 24 * 60 * 60;
/// The hooks that run in every conversation.
const USUAL: [Event; 3] = [Event::SessionStart, Event::Prompt, Event::Stop];

/// Notes that this hook runs now.
pub fn hook_ran(computer: &Computer, host: &Host, event: Event) -> Result<(), String> {
    let mark = file(computer, host, event.name());
    let last = changed(&mark);
    let since = last.map_or(u64::MAX, |last| computer.now.saturating_sub(seconds(last)));
    if since < FRESH && last > changed(&file(computer, host, "installed")) {
        return Ok(());
    }
    touch(&mark)
}

/// Notes that Hive changed this host's hooks.
pub fn installed(computer: &Computer, host: &Host) -> Result<(), String> {
    touch(&file(computer, host, "installed"))
}

/// The hooks that have not run since Hive last changed them.
pub fn silent(computer: &Computer, host: &Host) -> Vec<Event> {
    let installed = changed(&file(computer, host, "installed"));
    let ran = |event: &Event| changed(&file(computer, host, event.name())) > installed;
    Event::ALL.into_iter().filter(|event| !ran(event)).collect()
}

/// Whether a host leaves out hooks that every conversation runs.
pub fn skips(silent: &[Event]) -> bool {
    silent.iter().any(|event| USUAL.contains(event))
}

/// The days since a conversation last started with Hive in this host.
pub fn days_since(computer: &Computer, host: &Host) -> u64 {
    let last = changed(&file(computer, host, Event::SessionStart.name()));
    last.map_or(0, |last| computer.now.saturating_sub(seconds(last)) / PATIENCE)
}

/// Hosts whose hooks never ran although there was time to try them. Each is named once after
/// every change of its hooks, because the user may simply not use it.
pub fn unheard(computer: &Computer) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for (host, _) in computer.hosts() {
        let installed = changed(&file(computer, &host, "installed"));
        let waited =
            installed.is_some_and(|time| computer.now.saturating_sub(seconds(time)) >= PATIENCE);
        let told = file(computer, &host, "told");
        if waited && changed(&told) < installed && skips(&silent(computer, &host)) {
            touch(&told)?;
            found.push(host.title);
        }
    }
    Ok(found)
}

/// Hosts that came to this computer after Hive, or whose hooks are old. Named once a day.
pub fn unhooked(computer: &Computer) -> Result<Vec<String>, String> {
    let program = computer.hook_program();
    let program = program.to_string_lossy();
    let mut found = Vec::new();
    for (host, folder) in computer.hosts() {
        let hooks = files::read(&host.hooks_file(&folder))?;
        if hive_hosts::verify(&host, &hooks, &program, computer.windows).is_ok() {
            continue;
        }
        let named = file(computer, &host, "unhooked");
        let recent = changed(&named)
            .is_some_and(|last| computer.now.saturating_sub(seconds(last)) < PATIENCE);
        if !recent {
            touch(&named)?;
            found.push(host.title);
        }
    }
    Ok(found)
}

/// Whether the user was told exactly this in this host within the hour. A lasting problem would otherwise
/// come back with every command.
pub fn told(computer: &Computer, host: &Host, notice: &str) -> Result<bool, String> {
    let file = file(computer, host, "notice");
    let recent =
        changed(&file).is_some_and(|last| computer.now.saturating_sub(seconds(last)) < FRESH);
    if recent && files::read(&file)? == notice {
        return Ok(true);
    }
    files::write(&file, notice)?;
    Ok(false)
}

/// Forgets every mark.
pub fn forget(computer: &Computer) -> Result<(), String> {
    let folder = folder(computer);
    if !folder.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&folder).map_err(|e| files::at(&folder, e))
}

fn touch(path: &std::path::Path) -> Result<(), String> {
    files::make(path.parent().unwrap_or(path))?;
    // The time of the file is the mark. An empty file written again may keep its old time.
    fs::write(path, "1").map_err(|e| files::at(path, e))
}

fn changed(path: &std::path::Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn file(computer: &Computer, host: &Host, name: &str) -> PathBuf {
    folder(computer).join(format!("{}-{name}", host.name))
}

fn folder(computer: &Computer) -> PathBuf {
    computer.hive.join("local").join("hooks")
}
