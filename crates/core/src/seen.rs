use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Lines kept, over all sessions of a project.
const KEPT: usize = 500;

/// What each session was already told, so that nothing is said twice. One line is a session and
/// the name of what it saw.
pub struct Seen {
    file: PathBuf,
    lines: Vec<String>,
}

impl Seen {
    /// Reads the list kept in `folder`. No file means nothing was said.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let file = folder.join("seen.txt");
        let text = match fs::read_to_string(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            other => other.map_err(|e| format!("{}: {e}", file.display()))?,
        };
        Ok(Self { file, lines: text.lines().map(str::to_owned).collect() })
    }

    /// Notes that `session` sees `name`. False when it has before.
    pub fn first(&mut self, session: &str, name: &str) -> bool {
        let line = format!("{session} {name}");
        let first = !self.lines.contains(&line);
        if first {
            self.lines.push(line);
        }
        first
    }

    /// The rest of the first name that `session` saw and that starts with `start`.
    pub fn find(&self, session: &str, start: &str) -> Option<&str> {
        self.lines
            .iter()
            .find_map(|line| line.strip_prefix(session)?.strip_prefix(' ')?.strip_prefix(start))
    }

    /// Starts again for a session that lost its memory. Where its commits began stays true.
    pub fn forget(&mut self, session: &str) {
        let start = format!("{session} head ");
        self.lines
            .retain(|line| line.split(' ').next() != Some(session) || line.starts_with(&start));
    }

    pub fn write(&mut self) -> Result<(), String> {
        let mut extra = self.lines.len().saturating_sub(KEPT);
        // Which host a session runs in, and where its commits began, is needed to the end.
        self.lines.retain(|line| {
            let lasting = [" host ", " head "].iter().any(|mark| line.contains(mark));
            let goes = extra > 0 && !lasting;
            extra -= usize::from(goes);
            !goes
        });
        let at = |error: io::Error| format!("{}: {error}", self.file.display());
        fs::create_dir_all(self.file.parent().unwrap_or(&self.file)).map_err(at)?;
        // Two sessions may write at once. Then something is said twice, which does no harm.
        let next = self.file.with_extension(format!("{}.next", std::process::id()));
        fs::write(&next, self.lines.join("\n") + "\n").map_err(at)?;
        fs::rename(&next, &self.file).map_err(at)
    }
}
