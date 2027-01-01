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
        // The sessions that were busy least lately go first, and go whole.
        let mut extra = self.lines.len().saturating_sub(KEPT);
        let mut sizes: Vec<(String, usize)> = Vec::new();
        for line in self.lines.iter().rev() {
            let session = line.split(' ').next().unwrap_or_default();
            match sizes.iter_mut().find(|(name, _)| name == session) {
                Some((_, size)) => *size += 1,
                None => sizes.push((session.to_owned(), 1)),
            }
        }
        // The last one written stays whole, however much it saw.
        for (session, size) in sizes.iter().skip(1).rev() {
            if extra > 0 {
                self.lines.retain(|line| line.split(' ').next() != Some(session));
                extra = extra.saturating_sub(*size);
            }
        }
        let at = |error: io::Error| format!("{}: {error}", self.file.display());
        fs::create_dir_all(self.file.parent().unwrap_or(&self.file)).map_err(at)?;
        // Two sessions may write at once. Then something is said twice, which does no harm.
        let next = self.file.with_extension(format!("{}.next", std::process::id()));
        fs::write(&next, self.lines.join("\n") + "\n").map_err(at)?;
        fs::rename(&next, &self.file).map_err(at)
    }
}
