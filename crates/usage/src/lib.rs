//! How much of a subscription is used, from what each host already leaves on this computer.
//! This is a sensor. It never logs in, calls a server or stops anyone's work.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use hive_hosts::{Host, Source, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Seconds for which limits read from logs are good enough. Hooks ask for them often.
const FRESH: u64 = 60;
/// Seconds after which a host's own command is asked again. It may go over the network.
const LAG: u64 = 30 * 60;
/// Session logs can be large. The newest limits are near the end.
const TAIL: u64 = 2 * 1024 * 1024;
/// How many of the newest logs to look into. A new session has no limits in it yet.
const LOGS: usize = 5;

/// Starts a program and returns what it prints.
pub type Run<'a> = &'a dyn Fn(&str, &[String]) -> Result<String, String>;

#[derive(Debug, Serialize, Deserialize)]
struct Seen {
    windows: Vec<Window>,
}

/// Keeps the limits a host put in its status line. Returns a short text to show there.
pub fn record(hive: &Path, host: &Host, input: &str) -> Result<String, String> {
    let input: Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let windows = host.usage(&input);
    if windows.is_empty() {
        // The host leaves limits out until the first reply. The last ones still hold.
        return Ok(String::new());
    }
    let text = line(&windows);
    save(hive, host, windows)?;
    Ok(text)
}

fn save(hive: &Path, host: &Host, windows: Vec<Window>) -> Result<(), String> {
    let folder = hive.join("usage");
    let file = file(hive, host);
    let at = |error: io::Error| format!("{}: {error}", file.display());
    fs::create_dir_all(&folder).map_err(at)?;
    // Several sessions write at once, so each uses its own temporary name.
    let next = folder.join(format!("{}.{}.next", host.name, std::process::id()));
    let json = serde_json::to_vec(&Seen { windows }).map_err(|e| e.to_string())?;
    fs::write(&next, json).map_err(at)?;
    fs::rename(&next, &file).map_err(at)
}

/// The limits saved last. None were saved yet means none.
fn saved(hive: &Path, host: &Host) -> Result<Vec<Window>, String> {
    match fs::read(file(hive, host)) {
        Ok(bytes) => Ok(serde_json::from_slice::<Seen>(&bytes).map_err(|e| e.to_string())?.windows),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// Whether the limits of a host that has a command for them were asked for too long ago.
pub fn stale(hive: &Path, host: &Host, now: u64) -> bool {
    let time = fs::metadata(asked(hive, host)).and_then(|data| data.modified()).ok();
    let time = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|t| t.as_secs());
    matches!(host.usage_source, Some(Source::Command { .. }))
        && time.is_none_or(|time| now.saturating_sub(time) >= LAG)
}

/// Asks a host's own command for its limits.
pub fn ask(hive: &Path, host: &Host, run: Run) -> Result<(), String> {
    let Some(Source::Command { program, arguments }) = &host.usage_source else { return Ok(()) };
    let mark = asked(hive, host);
    // Marked first, so a command that fails is not started again and again.
    fs::create_dir_all(hive.join("usage"))
        .and_then(|()| fs::write(&mark, "1"))
        .map_err(|e| format!("{}: {e}", mark.display()))?;
    let text = run(program, arguments)?;
    let start = text.find(['{', '[']).unwrap_or(0);
    let value: Value = serde_json::from_str(&text[start..]).map_err(|_| {
        format!("`{program}` printed no JSON: {}", text.chars().take(200).collect::<String>())
    })?;
    let windows = host.usage(&value);
    if windows.is_empty() {
        let shown: String = value.to_string().chars().take(300).collect();
        return Err(format!("`{program}` names no limits that Hive knows: {shown}"));
    }
    save(hive, host, windows)
}

fn asked(hive: &Path, host: &Host) -> PathBuf {
    hive.join("usage").join(format!("{}.asked", host.name))
}

/// The limits last seen for a host whose window has not reset since. Empty means unknown.
pub fn read(hive: &Path, host: &Host, folder: &Path, now: u64) -> Result<Vec<Window>, String> {
    let windows = match &host.usage_source {
        None => Vec::new(),
        Some(Source::StatusLine { .. } | Source::Command { .. }) => saved(hive, host)?,
        Some(Source::SessionLogs { logs }) => {
            let time = fs::metadata(file(hive, host)).and_then(|m| m.modified()).ok();
            let time = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
            let fresh =
                time.is_some_and(|time| (0..FRESH).contains(&now.wrapping_sub(time.as_secs())));
            if fresh {
                saved(hive, host)?
            } else {
                let found = from_logs(host, &folder.join(logs))?;
                save(hive, host, found.clone())?;
                found
            }
        }
    };
    Ok(windows.into_iter().filter(|w| w.resets_at > now).collect())
}

pub fn line(windows: &[Window]) -> String {
    let parts = windows.iter().map(|w| format!("{} {:.0}%", w.name, w.used));
    parts.collect::<Vec<_>>().join(", ")
}

fn file(hive: &Path, host: &Host) -> PathBuf {
    hive.join("usage").join(format!("{}.json", host.name))
}

fn from_logs(host: &Host, folder: &Path) -> Result<Vec<Window>, String> {
    let mut logs = Vec::new();
    newest(folder, &mut logs).map_err(|e| format!("{}: {e}", folder.display()))?;
    for log in logs {
        let found = last_limits(host, &log).map_err(|e| format!("{}: {e}", log.display()))?;
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

/// Collects the newest logs. Folders are named by date, so the last names are the newest.
fn newest(folder: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    let mut paths = entries.map(|e| Ok(e?.path())).collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths.into_iter().rev() {
        if found.len() == LOGS {
            break;
        }
        if path.is_dir() {
            newest(&path, found)?;
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            found.push(path);
        }
    }
    Ok(())
}

fn last_limits(host: &Host, log: &Path) -> io::Result<Vec<Window>> {
    let mut file = File::open(log)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))?;
    let mut last = Vec::new();
    // The first line may be cut, and the last may still be being written. Both fail to parse.
    for line in BufReader::new(file).split(b'\n') {
        if let Ok(value) = serde_json::from_slice(&line?) {
            let windows = host.usage(&value);
            if !windows.is_empty() {
                last = windows;
            }
        }
    }
    Ok(last)
}
