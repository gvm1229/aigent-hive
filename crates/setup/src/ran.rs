//! Remembers when each hook last ran. A host can skip a hook without a word, for example Codex
//! after every change until the user approves it, and only this shows it.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use hive_hosts::{Event, Host};

use crate::{Computer, files};

/// Seconds after which a mark is renewed. Hooks run often, and the mark need not be exact.
const FRESH: u64 = 60 * 60;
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

/// The usual hooks that have not run since Hive last changed them.
pub fn silent(computer: &Computer, host: &Host) -> Vec<&'static str> {
    let installed = changed(&file(computer, host, "installed"));
    let ran = |event: &Event| changed(&file(computer, host, event.name())) > installed;
    USUAL.iter().filter(|event| !ran(event)).map(|event| event.name()).collect()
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
