//! What [`super`] asks outside the plan and the record: GitHub, the Git remote, the worker slots
//! and the linked worktrees. Reads only; every child is ours, bounded in time and output.

use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PROBE_LIMIT: Duration = Duration::from_secs(20);
const MAX_WORKTREES: usize = 64;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Outside {
    PullRequest(u64),
    Tag(String),
    Worker(String),
}

impl Outside {
    pub(super) fn parse(condition: &str) -> Option<Self> {
        if let Some(number) = condition.strip_prefix("pr:") {
            return number.parse().ok().map(Self::PullRequest);
        }
        if let Some(task) = condition.strip_prefix("worker:") {
            return (!task.is_empty()).then(|| Self::Worker(task.to_owned()));
        }
        condition
            .strip_prefix("tag:")
            .filter(|tag| {
                !tag.is_empty()
                    && !tag.starts_with('-')
                    && tag
                        .chars()
                        .all(|letter| letter.is_ascii_alphanumeric() || "._-/+".contains(letter))
            })
            .map(|tag| Self::Tag(tag.to_owned()))
    }
}

/// Everything one command asks shares this deadline, so silent programs cannot add up.
pub(super) struct World<'a> {
    folder: &'a Path,
    deadline: Instant,
}

impl<'a> World<'a> {
    pub(super) fn new(folder: &'a Path) -> Self {
        Self {
            folder,
            deadline: Instant::now() + Duration::from_secs(60),
        }
    }

    /// Whether the condition still holds, or why nobody knows.
    pub(super) fn holds(&self, outside: &Outside) -> Result<bool, String> {
        match outside {
            Outside::PullRequest(number) => {
                let text = self.gh(&["pr", "view", &number.to_string(), "--json=state"])?;
                serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|value| value["state"].as_str().map(|state| state == "OPEN"))
                    .ok_or_else(|| "gh returned an answer Hive cannot read".to_owned())
            }
            Outside::Tag(tag) => Ok(self
                .git(&["ls-remote", "origin", &format!("refs/tags/{tag}")])?
                .trim()
                .is_empty()),
            Outside::Worker(task) => {
                Ok(crate::session::held_slot_tasks(self.folder)?.contains(task))
            }
        }
    }

    pub(super) fn open_pull_requests(&self) -> Result<Vec<u64>, String> {
        let text = self.gh(&[
            "pr",
            "list",
            "--state=open",
            "--author=@me",
            "--limit=100",
            "--json=number",
        ])?;
        serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| {
                value
                    .as_array()?
                    .iter()
                    .map(|pull_request| pull_request["number"].as_u64())
                    .collect()
            })
            .ok_or_else(|| "gh returned an answer Hive cannot read".to_owned())
    }

    /// Folder names of linked worktrees whose last commit is on no remote branch: work that only
    /// this computer has. Outside a repository there are none.
    pub(super) fn unpushed_worktrees(&self) -> Vec<String> {
        let Ok(list) = self.git(&["worktree", "list", "--porcelain"]) else {
            return Vec::new();
        };
        let list = list.replace("\r\n", "\n");
        // The first entry is the main checkout.
        let entries: Vec<(&str, &str)> = list
            .split("\n\n")
            .skip(1)
            .take(MAX_WORKTREES)
            .filter_map(|entry| {
                let value = |key: &str| entry.lines().find_map(|line| line.strip_prefix(key));
                let name = Path::new(value("worktree ")?).file_name()?.to_str()?;
                Some((name, value("HEAD ")?))
            })
            .collect();
        entries
            .into_iter()
            .filter(|(_, commit)| {
                // An empty answer: no remote branch holds the commit.
                self.git(&[
                    "for-each-ref",
                    "refs/remotes",
                    &format!("--contains={commit}"),
                ])
                .is_ok_and(|branches| branches.trim().is_empty())
            })
            .map(|(name, _)| name.to_owned())
            .collect()
    }

    fn gh(&self, arguments: &[&str]) -> Result<String, String> {
        let mut command = Command::new("gh");
        command
            .args(arguments)
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1");
        self.answer(command, "gh")
    }

    fn git(&self, arguments: &[&str]) -> Result<String, String> {
        let mut command = crate::user_install::git_command();
        command
            .args(arguments)
            // No question in a terminal and no sign-in window of the Windows credential manager.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_OPTIONAL_LOCKS", "0");
        self.answer(command, "git")
    }

    fn answer(&self, mut command: Command, name: &str) -> Result<String, String> {
        let end = self.deadline.min(Instant::now() + PROBE_LIMIT);
        let late = || format!("{name} did not answer in time");
        let mut child = command
            .current_dir(self.folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| format!("{name} is not available"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("{name} output is unavailable"))?;
        // A grandchild can keep the pipe open after the program ended, so nobody joins the reader.
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.take(256 * 1024).read_to_string(&mut text);
            let _ = sender.send(text);
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(late());
                }
            }
        };
        if !status.success() {
            return Err(format!("{name} ended with {status}"));
        }
        receiver
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .map_err(|_| late())
    }
}

/// Open pull requests that no `pr:<number>` in the record names.
pub(super) fn unnamed_pull_requests(record: &str, numbers: &[u64]) -> Vec<String> {
    let named: BTreeSet<u64> = record
        .match_indices("pr:")
        .filter_map(|(at, _)| {
            let digits: String = record[at + 3..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().ok()
        })
        .collect();
    numbers
        .iter()
        .filter(|number| !named.contains(number))
        .map(|number| format!("pr:{number}"))
        .collect()
}
