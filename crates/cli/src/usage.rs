//! What an agent and the user hear about how much of a subscription is used.

use std::env;

use hive_core::{Notice, Seen, Settings};
use hive_hosts::{Host, Window};

use crate::{hive_home, home, now, say};

/// Shows every host's limits.
pub fn show() -> Result<(), String> {
    for host in hive_hosts::all() {
        let windows = windows(&host)?;
        let text =
            if windows.is_empty() { "unknown".to_owned() } else { hive_usage::line(&windows) };
        say!("{}: {text}", host.title);
    }
    Ok(())
}

/// Tells a session once per limit that it is nearly used up, and what is left elsewhere. Also
/// gives the notice about it.
pub fn reminder(
    host: &Host,
    session: &str,
    settings: &Settings,
    seen: &mut Seen,
) -> Result<Option<(String, Notice)>, String> {
    let mut high = windows(host)?;
    high.retain(|window| {
        let level = settings.usage.notice(&host.name, &window.name);
        // A host may report the same reset a few seconds apart, so the hour is exact enough.
        let reset = (window.resets_at + 1800) / 3600;
        window.used >= f64::from(level)
            && seen.first(session, &format!("usage {} {} {reset}", host.name, window.name))
    });
    if high.is_empty() {
        return Ok(None);
    }
    let lines: Vec<String> = high.iter().map(|w| format!("{}, {}", one(w), resets(w))).collect();
    let mut text = format!(
        "{} usage is high: {}. Tell the user this once. They may use all of it, and nothing \
         stops. Run `hive note` now with what is done, what comes next and why, and again when \
         that changes, so that another app can go on at any moment.",
        host.title,
        lines.join("; ")
    );
    let others: Vec<String> = hive_hosts::all()
        .iter()
        .filter(|other| other.name != host.name)
        .filter_map(|other| Some((other, windows(other).ok().filter(|w| !w.is_empty())?)))
        .map(|(other, windows)| format!("{} {}", other.title, hive_usage::line(&windows)))
        .collect();
    if !others.is_empty() {
        text.push_str(&format!(" Used in the other apps: {}.", others.join("; ")));
    }
    let result = lines.join("; ");
    let notice = Notice::new("aither", "Checked the limits", "a limit reached your level", &result);
    Ok(Some((text, notice)))
}

/// Why `session` may not get an extra worker, if its host is above the user's level.
pub fn hold(session: &str, settings: &Settings, seen: &Seen) -> Result<Option<String>, String> {
    // A session that Hive never saw start has no known host, and unknown is never too much.
    let Some(host) = seen.find(session, "host ").and_then(|name| hive_hosts::find(name).ok())
    else {
        return Ok(None);
    };
    let level = f64::from(settings.usage.hold);
    let full = windows(&host)?.into_iter().find(|window| window.used >= level);
    Ok(full.map(|window| {
        format!(
            "{} has used {}, and above {level}% the user wants no extra worker; it {}. Work that \
             runs goes on. Only the user may change the level",
            host.title,
            one(&window),
            resets(&window)
        )
    }))
}

fn one(window: &Window) -> String {
    format!("{} {:.0}%", window.name, window.used)
}

fn resets(window: &Window) -> String {
    let minutes = window.resets_at.saturating_sub(now()).div_ceil(60);
    match minutes {
        0..120 => format!("resets in {minutes} minutes"),
        120..2880 => format!("resets in {} hours", minutes / 60),
        _ => format!("resets in {} days", minutes / 1440),
    }
}

fn windows(host: &Host) -> Result<Vec<Window>, String> {
    let folder = host.folder(&home()?, |name| env::var_os(name));
    hive_usage::read(&hive_home()?, host, &folder, now())
}
