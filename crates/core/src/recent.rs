use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const KEPT: usize = 5;
/// Characters kept of one message.
const LENGTH: usize = 1000;
/// Characters of one message that a new session is shown.
const SHOWN: usize = 300;
/// Seconds after which a message is forgotten.
const OLD: u64 = 7 * 24 * 60 * 60;

/// The user's last messages in one project, so another session or host can take over when a
/// limit ends the first one without warning. They stay on this computer.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub messages: Vec<Message>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub host: String,
    pub session: String,
    /// Seconds since 1970.
    pub at: u64,
    pub text: String,
}

impl Recent {
    /// Reads the messages kept in `folder`. No file means none.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let file = file(folder);
        match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| at(&file, e)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(at(&file, error)),
        }
    }

    /// Deletes every message kept in `folder`.
    pub fn forget(folder: &Path) -> Result<(), String> {
        match fs::remove_file(file(folder)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(at(folder, error)),
            _ => Ok(()),
        }
    }

    /// Adds a message and forgets old ones. False when this session sent it last: a host may
    /// call several times for one message.
    pub fn add(&mut self, mut message: Message) -> bool {
        message.text = cut(message.text.trim(), LENGTH);
        let last = self.messages.iter().rfind(|m| m.session == message.session);
        if message.text.is_empty() || last.is_some_and(|last| last.text == message.text) {
            return false;
        }
        let now = message.at;
        self.messages.retain(|m| now.saturating_sub(m.at) < OLD);
        self.messages.push(message);
        let extra = self.messages.len().saturating_sub(KEPT);
        self.messages.drain(..extra);
        true
    }

    pub fn write(&self, folder: &Path) -> Result<(), String> {
        fs::create_dir_all(folder).map_err(|e| at(folder, e))?;
        // Sessions may write at once, so each uses its own temporary name. The last one wins.
        let next = folder.join(format!("recent.{}.next", std::process::id()));
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_private(&next, &text).map_err(|e| at(&next, e))?;
        fs::rename(&next, file(folder)).map_err(|e| at(folder, e))
    }

    /// What `session` is told when the user last wrote in another session.
    pub fn handover(&self, session: &str, now: u64) -> Option<String> {
        let last = self.messages.last().filter(|last| last.session != session)?;
        if now.saturating_sub(last.at) >= OLD {
            return None;
        }
        let messages = self.messages.iter().filter(|m| m.session == last.session);
        let lines: Vec<String> =
            messages.map(|m| format!("- {}", cut(&m.text, SHOWN).replace('\n', " "))).collect();
        Some(format!(
            "The user last wrote here in another session, in {}, {} (`hive recent` shows \
             more of it):\n{}\nIf they want to go on with that, check what is already done in the \
             files and in Git first. Do not start over, and do not ask again what is said here.",
            last.host,
            last.ago(now),
            lines.join("\n")
        ))
    }
}

impl Message {
    /// How long ago it was written, in words.
    pub fn ago(&self, now: u64) -> String {
        let minutes = now.saturating_sub(self.at) / 60;
        let (count, unit) = match minutes {
            0 => return "just now".to_owned(),
            1..60 => (minutes, "minute"),
            60..2880 => (minutes / 60, "hour"),
            _ => (minutes / 1440, "day"),
        };
        format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
    }
}

/// Other accounts on this computer may not read what the user wrote.
fn write_private(path: &Path, text: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text)
}

fn cut(text: &str, length: usize) -> String {
    match text.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn file(folder: &Path) -> PathBuf {
    folder.join("recent.json")
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}
