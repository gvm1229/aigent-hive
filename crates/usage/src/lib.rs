//! How much of a subscription is used, from what each host already leaves on this computer.
//! This is a sensor. It never logs in, calls a server or stops anyone's work.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use hive_hosts::{Host, Source, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// From this share on, a session is told.
const NOTICE: f64 = 80.0;
/// Session logs can be large. The newest limits are near the end.
const TAIL: u64 = 2 * 1024 * 1024;
/// How many of the newest logs to look into. A new session has no limits in it yet.
const LOGS: usize = 5;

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
    let folder = hive.join("usage");
    let file = file(hive, host);
    let at = |error: io::Error| format!("{}: {error}", file.display());
    fs::create_dir_all(&folder).map_err(at)?;
    // Several sessions write at once, so each uses its own temporary name.
    let next = folder.join(format!("{}.{}.next", host.name, std::process::id()));
    let json = serde_json::to_vec(&Seen { windows }).map_err(|e| e.to_string())?;
    fs::write(&next, json).map_err(at)?;
    fs::rename(&next, &file).map_err(at)?;
    Ok(text)
}

/// The limits last seen for a host whose window has not reset since. Empty means unknown.
pub fn read(hive: &Path, host: &Host, folder: &Path, now: u64) -> Result<Vec<Window>, String> {
    let windows = match &host.usage_source {
        None => Vec::new(),
        Some(Source::StatusLine { .. }) => match fs::read(file(hive, host)) {
            Ok(bytes) => serde_json::from_slice::<Seen>(&bytes).map_err(|e| e.to_string())?.windows,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.to_string()),
        },
        Some(Source::SessionLogs { logs }) => from_logs(host, &folder.join(logs))?,
    };
    Ok(windows.into_iter().filter(|w| w.resets_at > now).collect())
}

/// A sentence for the agent when a window is nearly used up.
pub fn notice(host: &Host, windows: &[Window]) -> Option<String> {
    let high: Vec<Window> = windows.iter().filter(|w| w.used >= NOTICE).cloned().collect();
    (!high.is_empty()).then(|| {
        format!(
            "{} usage is high: {}. Tell the user. Keep working unless they say otherwise.",
            host.title,
            line(&high)
        )
    })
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
