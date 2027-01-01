use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use crate::Fact;

/// Writes down a text that no longer holds. Agents are never shown this file unasked.
pub(crate) fn note(
    file: &Path,
    key: &str,
    day: &str,
    what: &str,
    because: Option<&str>,
    text: &str,
) -> Result<(), String> {
    let at = |error: io::Error| format!("{}: {error}", file.display());
    fs::create_dir_all(file.parent().unwrap_or(file)).map_err(at)?;
    let because = because.map(|because| format!("\nReason: {because}\n")).unwrap_or_default();
    // A line of the text that looks like a head would split the entry.
    let text = format!("\n{text}").replace("\n## ", "\n ## ");
    let text = text.trim_start_matches('\n');
    let entry = format!("## {key} {day} {what}\n{because}\n{text}\n\n");
    let mut file_ = OpenOptions::new().create(true).append(true).open(file).map_err(at)?;
    file_.write_all(entry.as_bytes()).map_err(at)
}

/// Writes down the last text of a fact that goes, when something else than an agent removes its
/// file. `file` is where the fact was.
pub fn removed(file: &Path, day: &str, because: &str) -> Result<(), String> {
    let text = match fs::read_to_string(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other.map_err(|e| format!("{}: {e}", file.display()))?,
    };
    let key = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let folder = file.parent().unwrap_or(file);
    let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let history = folder.with_file_name("history").join(format!("{name}.md"));
    let fact = Fact::parse(&key, &text);
    note(&history, &key, day, "removed", Some(because), &fact.text)
}

/// The entries about one fact, oldest first.
pub(crate) fn of(file: &Path, key: &str) -> Result<Vec<String>, String> {
    Ok(entries(file)?.into_iter().filter(|entry| is_about(entry, key)).collect())
}

/// Removes every entry about one fact.
pub(crate) fn forget(file: &Path, key: &str) -> Result<(), String> {
    let all = entries(file)?;
    let kept: Vec<&String> = all.iter().filter(|entry| !is_about(entry, key)).collect();
    if kept.len() == all.len() {
        return Ok(());
    }
    let text: String = kept.into_iter().map(|entry| format!("## {entry}")).collect();
    fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))
}

fn entries(file: &Path) -> Result<Vec<String>, String> {
    let text = match fs::read_to_string(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other.map_err(|e| format!("{}: {e}", file.display()))?,
    };
    let text = format!("\n{text}");
    Ok(text.split("\n## ").skip(1).map(|entry| format!("{entry}\n")).collect())
}

fn is_about(entry: &str, key: &str) -> bool {
    entry.split(' ').next() == Some(key)
}
