use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::Fact;

/// Lines kept, over all sessions of a project.
const KEPT: usize = 500;

/// Which facts each session has seen, so that none is shown twice. One line is a session and
/// a key.
pub struct Shown {
    file: PathBuf,
    lines: Vec<String>,
}

impl Shown {
    /// Reads the list kept in `folder`. No file means nothing was shown.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let file = folder.join("shown.txt");
        let text = match fs::read_to_string(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            other => other.map_err(|e| format!("{}: {e}", file.display()))?,
        };
        Ok(Self { file, lines: text.lines().map(str::to_owned).collect() })
    }

    /// Takes out what `session` has seen and notes the rest as seen.
    pub fn new_for(&mut self, session: &str, facts: Vec<Fact>) -> Result<Vec<Fact>, String> {
        let line = |fact: &Fact| format!("{session} {}", fact.key);
        let facts: Vec<Fact> =
            facts.into_iter().filter(|fact| !self.lines.contains(&line(fact))).collect();
        if !facts.is_empty() {
            self.lines.extend(facts.iter().map(line));
            self.write()?;
        }
        Ok(facts)
    }

    /// Starts again for a session that lost its memory.
    pub fn forget(&mut self, session: &str) -> Result<(), String> {
        let before = self.lines.len();
        self.lines.retain(|line| line.split(' ').next() != Some(session));
        if self.lines.len() == before { Ok(()) } else { self.write() }
    }

    fn write(&mut self) -> Result<(), String> {
        let extra = self.lines.len().saturating_sub(KEPT);
        self.lines.drain(..extra);
        let at = |error: io::Error| format!("{}: {error}", self.file.display());
        fs::create_dir_all(self.file.parent().unwrap_or(&self.file)).map_err(at)?;
        // Two sessions may write at once. Then a fact is shown twice, which does no harm.
        let next = self.file.with_extension(format!("{}.next", std::process::id()));
        fs::write(&next, self.lines.join("\n") + "\n").map_err(at)?;
        fs::rename(&next, &self.file).map_err(at)
    }
}
