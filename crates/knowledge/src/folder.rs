//! Folders of Markdown that the user connected. They are only read.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::Fact;
use crate::store::ranked;
use crate::words::{shortest, words};

/// More files than this in one folder are not looked at, so a wrong folder cannot stall a search.
const MOST_FILES: usize = 5000;
/// Bytes of one file that a search looks at. What a note is about stands near its top.
const LOOKED_AT: u64 = 8 * 1024;
/// Characters of a note that are shown.
const SHOWN: usize = 200;

/// A note in a connected folder.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub title: String,
    pub start: String,
    pub file: PathBuf,
}

/// The notes in these folders that best match a search, and the folders that cannot be read.
pub fn search_folders(folders: &[PathBuf], query: &str, most: usize) -> (Vec<Found>, Vec<String>) {
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for folder in folders {
        let limit = files.len() + MOST_FILES;
        match walk(folder, &mut files, limit) {
            Err(error) => problems.push(format!("{}: {error}", folder.display())),
            Ok(()) if files.len() >= limit => problems.push(format!(
                "{}: only the first {MOST_FILES} notes are searched",
                folder.display()
            )),
            Ok(()) => {}
        }
    }
    let starts: Vec<String> = words(query).iter().map(|word| shortest(word)).collect();
    let notes = files.iter().enumerate().filter_map(|(index, file)| {
        let mut bytes = Vec::new();
        fs::File::open(file).ok()?.take(LOOKED_AT).read_to_end(&mut bytes).ok()?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        // Comparing every word of every note takes seconds. Most have none of them.
        let lower = format!("{} {}", file.to_string_lossy(), text).to_lowercase();
        if !starts.iter().any(|start| lower.contains(start)) {
            return None;
        }
        let (title, body) = title(&text, file);
        // The search works on facts, so each note becomes one. Its key leads back to the file.
        Some(Fact { key: index.to_string(), names: vec![title], text: body, ..Fact::default() })
    });
    let best = ranked(notes.collect(), query, 1, most);
    let found = best.into_iter().filter_map(|mut note| {
        let file = files.get(note.key.parse::<usize>().ok()?)?.clone();
        let words: Vec<&str> = note.text.split_whitespace().collect();
        let start: String = words.join(" ").chars().take(SHOWN).collect();
        Some(Found { title: note.names.pop()?, start, file })
    });
    (found.collect(), problems)
}

/// The title of a note, and its text without the block of properties at the top.
fn title(text: &str, file: &Path) -> (String, String) {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let parts = text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---"));
    let (head, body) = parts.unwrap_or(("", &text));
    let named = head.lines().find_map(|line| line.strip_prefix("title:"));
    let named = named.map(|title| title.trim().trim_matches(['"', '\'']));
    let heading = body.lines().find_map(|line| line.strip_prefix("# ")).map(str::trim);
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let title = named.or(heading).filter(|title| !title.is_empty()).unwrap_or(&name);
    (title.to_owned(), body.to_owned())
}

fn walk(folder: &Path, files: &mut Vec<PathBuf>, limit: usize) -> std::io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(folder)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if files.len() >= limit || name.starts_with('.') || name == "node_modules" {
            continue;
        }
        // A link could lead out of the folder or in a circle.
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), files, limit)?;
        } else if kind.is_file() && name.to_lowercase().ends_with(".md") {
            files.push(entry.path());
        }
    }
    Ok(())
}
