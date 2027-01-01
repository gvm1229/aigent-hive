use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const KEPT: usize = 5;
/// Characters kept of one message.
const LENGTH: usize = 1000;
/// Characters of one message that a new session is shown.
const SHOWN: usize = 300;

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

    /// Adds a message and forgets the oldest. False when it is the one that came last: a host
    /// may call several times for one message.
    pub fn add(&mut self, mut message: Message) -> bool {
        message.text = cut(message.text.trim(), LENGTH);
        let last = self.messages.last();
        if message.text.is_empty()
            || last.is_some_and(|l| l.session == message.session && l.text == message.text)
        {
            return false;
        }
        self.messages.push(message);
        let extra = self.messages.len().saturating_sub(KEPT);
        self.messages.drain(..extra);
        true
    }

    pub fn write(&self, folder: &Path) -> Result<(), String> {
        fs::create_dir_all(folder).map_err(|e| at(folder, e))?;
        // Sessions may write at once, so each uses its own temporary name. The last one wins.
        let next = folder.join(format!("recent.{}.next", std::process::id()));
        fs::write(&next, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?)
            .map_err(|e| at(&next, e))?;
        fs::rename(&next, file(folder)).map_err(|e| at(folder, e))
    }

    /// What `session` is told when the user last wrote in another session.
    pub fn handover(&self, session: &str, now: u64) -> Option<String> {
        let last = self.messages.last().filter(|last| last.session != session)?;
        let minutes = now.saturating_sub(last.at) / 60;
        let ago = match minutes {
            0..60 => format!("{minutes} minutes"),
            60..2880 => format!("{} hours", minutes / 60),
            _ => format!("{} days", minutes / 1440),
        };
        let messages = self.messages.iter().filter(|m| m.session == last.session);
        let lines: Vec<String> =
            messages.map(|m| format!("- {}", cut(&m.text, SHOWN).replace('\n', " "))).collect();
        Some(format!(
            "The user last wrote here in another session, in {}, {ago} ago (`hive recent` shows \
             all of it):\n{}\nIf they want to go on with that, check what is already done in the \
             files and in Git first. Do not start over, and do not ask again what is said here.",
            last.host,
            lines.join("\n")
        ))
    }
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
