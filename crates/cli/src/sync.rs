//! Syncing with the user's private repository, by hand and in the background.

use std::path::Path;
use std::process::{Command, Stdio};
use std::{env, fs};

use hive_core::{Settings, Store};
use hive_sync::{Round, Sync};

use crate::{args, hive_home, now, say, setup};

/// Minutes between two rounds in the background.
const PAUSE: u64 = 10;

pub fn run(command: Option<args::Sync>) -> Result<(), String> {
    let hive = hive_home()?;
    let sync = Sync::new(&hive, &git);
    match command {
        None => {
            let round = sync.round();
            remember(&hive, &round)?;
            tell(&round?);
        }
        Some(args::Sync::Connect { address }) => {
            let round = sync.connect(&address);
            round.as_ref().map_err(Clone::clone)?;
            remember(&hive, &round)?;
            say!("Connected. Facts, instructions and settings now sync in the background.");
            say!(
                "{}",
                if Settings::read(&hive)?.sync_confidential {
                    "Confidential facts go there too. `hive settings sync-confidential false` keeps \
                     them on this computer."
                } else {
                    "Confidential facts stay on this computer. `hive settings sync-confidential \
                     true` sends them too."
                }
            );
            tell(&round?);
        }
        Some(args::Sync::Status) => match sync.address() {
            None => say!("No repository is connected."),
            Some(address) => {
                say!("connected: {address}");
                if let Some((at, problem)) = last(&hive) {
                    say!("last sync: {} minutes ago", now().saturating_sub(at) / 60);
                    if !problem.is_empty() {
                        say!("it failed: {problem}");
                    }
                }
            }
        },
        Some(args::Sync::Disconnect) => {
            sync.disconnect()?;
            say!("Disconnected. Everything stays here and in the repository.");
        }
    }
    Ok(())
}

fn tell(round: &Round) {
    say!("In step with the repository. Files that came from other computers: {}.", round.came);
    if !round.double.is_empty() {
        let keys = round.double.join(", ");
        say!("Two computers changed the same fact, and both versions are kept: {keys}.");
    }
    if !round.held.is_empty() {
        say!("Not sent, because it looks personal: {}.", round.held.join(", "));
    }
}

/// Starts a round on its own if one is connected and the last is a while ago.
pub fn start() -> Result<(), String> {
    let hive = hive_home()?;
    let recent = last(&hive).is_some_and(|(at, _)| now().saturating_sub(at) < PAUSE * 60);
    if recent || Sync::new(&hive, &git).address().is_none() {
        return Ok(());
    }
    setup::start_alone(&["sync"])
}

/// What went wrong in the last round, if that one failed.
pub fn problem() -> Result<Option<String>, String> {
    let hive = hive_home()?;
    let connected = Sync::new(&hive, &git).address().is_some();
    let problem = last(&hive).map(|(_, problem)| problem).filter(|text| !text.is_empty());
    Ok(problem.filter(|_| connected))
}

/// Brings instructions from other computers to a project that is new here.
pub fn instructions(store: &Store, folder: &Path) -> Result<(), String> {
    let hive = hive_home()?;
    if Sync::new(&hive, &git).address().is_some() {
        let root = hive_core::project_root(folder).map_err(|e| e.to_string())?;
        hive_sync::instructions_for(&hive, store, &root)?;
    }
    Ok(())
}

/// Whether what is deleted here is still in the history of a repository.
pub fn connected() -> Result<bool, String> {
    Ok(Sync::new(&hive_home()?, &git).address().is_some())
}

fn remember(hive: &Path, round: &Result<Round, String>) -> Result<(), String> {
    let file = hive.join("local").join("sync.txt");
    let problem = round.as_ref().err().map(|error| error.replace('\n', " ")).unwrap_or_default();
    fs::write(&file, format!("{}\n{problem}\n", now()))
        .map_err(|e| format!("{}: {e}", file.display()))
}

fn last(hive: &Path) -> Option<(u64, String)> {
    let text = fs::read_to_string(hive.join("local").join("sync.txt")).ok()?;
    let mut lines = text.lines();
    Some((lines.next()?.parse().ok()?, lines.next().unwrap_or_default().to_owned()))
}

/// Runs Git without ever asking for a password: in the background nobody could answer.
fn git(folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(folder).args(arguments).stdin(Stdio::null());
    command.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("LC_ALL", "C");
    if env::var_os("GIT_SSH_COMMAND").is_none() {
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    // A hook of a repository sets these for its own.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_ASKPASS", "SSH_ASKPASS"] {
        command.env_remove(name);
    }
    let output = command.output().map_err(|e| format!("git: {e}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git {}: {}", arguments.first().unwrap_or(&""), error.trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
