use serde_json::{Map, Value, json};

use crate::manifest::{Event, Host, Source, fill};

/// Returns `text`, a host's hook file, with Hive's hooks in it.
///
/// Everything else in the file stays. A hook that is already there is replaced in place,
/// because a host may tie the user's approval to the position. A status line of the user's
/// own is kept, and then Hive does not learn the usage from it.
pub fn install(host: &Host, text: &str, program: &str, windows: bool) -> Result<String, String> {
    if program.contains(['"', '$', '`', '%']) {
        return Err(format!("the path {program} has a character that is not safe in a hook"));
    }
    let prefix = if windows { host.config.windows_prefix.as_str() } else { "" };
    let shell = |arguments: &[&str]| format!("{prefix}\"{program}\" {}", arguments.join(" "));
    let text = edit(host, text, |event, entries| {
        let arguments = ["hook", &host.name, event.name()];
        let tools: Vec<&str> = host.tool.groups.values().flatten().map(String::as_str).collect();
        let values = [
            ("$PROGRAM", json!(program)),
            ("$ARGUMENTS", json!(arguments)),
            ("$SHELL", json!(shell(&arguments))),
            ("$TOOLS", json!(tools.join("|"))),
        ];
        let entry = fill(&host.hook(event).entry, &values);
        match entries.iter().position(|e| is_hives(host, event, e)) {
            Some(index) => entries[index] = entry,
            None => entries.push(entry),
        }
    })?;
    status_line(host, &text, |old, entry| {
        let mine = old.is_none_or(|old| is_hives_status_line(host, old));
        mine.then(|| fill(entry, &[("$SHELL", json!(shell(&["status-line", &host.name])))]))
            .or(old.cloned())
    })
}

/// Returns `text` without Hive's hooks.
pub fn uninstall(host: &Host, text: &str) -> Result<String, String> {
    let text = edit(host, text, |event, entries| entries.retain(|e| !is_hives(host, event, e)))?;
    status_line(host, &text, |old, _| old.filter(|old| !is_hives_status_line(host, old)).cloned())
}

/// Sets or removes the status line of a host that reports its limits there.
fn status_line(
    host: &Host,
    text: &str,
    change: impl FnOnce(Option<&Value>, &str) -> Option<Value>,
) -> Result<String, String> {
    let Some(Source::StatusLine { key, entry }) = &host.usage_source else {
        return Ok(text.to_owned());
    };
    let mut file: Map<String, Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match change(file.get(key), entry) {
        Some(value) => file.insert(key.clone(), value),
        None => file.shift_remove(key),
    };
    print(&file)
}

/// Whether another status line stands where Hive would learn the usage.
pub fn has_other_status_line(host: &Host, text: &str) -> bool {
    let Some(Source::StatusLine { key, .. }) = &host.usage_source else { return false };
    let file = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok();
    file.is_some_and(|file| file.get(key).is_some_and(|line| !is_hives_status_line(host, line)))
}

fn is_hives_status_line(host: &Host, entry: &Value) -> bool {
    let command = entry.get("command").and_then(Value::as_str).unwrap_or("");
    command.ends_with(&format!(" status-line {}", host.name))
}

fn print(file: &Map<String, Value>) -> Result<String, String> {
    Ok(serde_json::to_string_pretty(file).map_err(|e| e.to_string())? + "\n")
}

/// Checks that `text` has Hive's hooks for this program and that they can run.
pub fn verify(host: &Host, text: &str, program: &str, windows: bool) -> Result<(), String> {
    let parse = |text: &str| serde_json::from_str::<Value>(text).ok();
    let wanted = install(host, text, program, windows)?;
    if parse(text.trim_start_matches('\u{feff}')) != parse(&wanted) {
        return Err("Hive's hooks are missing or old; run `hive install`".to_owned());
    }
    let off = host.config.off_switch.as_deref();
    let off = off.filter(|key| parse(&wanted).is_some_and(|file| file[*key] == true));
    off.map_or(Ok(()), |key| Err(format!("`{key}` is on, so no hook runs")))
}

fn edit(
    host: &Host,
    text: &str,
    mut change: impl FnMut(Event, &mut Vec<Value>),
) -> Result<String, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut file: Map<String, Value> = if text.trim().is_empty() {
        Map::new()
    } else {
        serde_json::from_str(text).map_err(|e| format!("not a JSON object: {e}"))?
    };
    let key = &host.config.events_at;
    let events = file.entry(key).or_insert_with(|| json!({}));
    let events = events.as_object_mut().ok_or_else(|| format!("`{key}` is not an object"))?;
    for event in Event::ALL {
        let name = &host.hook(event).key;
        let entries = events.entry(name).or_insert_with(|| json!([]));
        let entries = entries.as_array_mut().ok_or_else(|| format!("`{name}` is not a list"))?;
        change(event, entries);
        if entries.is_empty() {
            events.shift_remove(name);
        }
    }
    if events.is_empty() {
        file.shift_remove(key);
    }
    print(&file)
}

/// True for an entry that runs this hook and nothing else.
fn is_hives(host: &Host, event: Event, entry: &Value) -> bool {
    let handler = match entry.get("hooks").and_then(Value::as_array) {
        Some(handlers) if handlers.len() == 1 => &handlers[0],
        Some(_) => return false,
        None => entry,
    };
    let mut command = handler.get("command").and_then(Value::as_str).unwrap_or("").to_owned();
    for argument in handler.get("args").and_then(Value::as_array).into_iter().flatten() {
        command.push(' ');
        command.push_str(argument.as_str().unwrap_or(""));
    }
    command.ends_with(&format!(" hook {} {}", host.name, event.name()))
}
