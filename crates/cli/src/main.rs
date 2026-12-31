//! The `hive` command. It parses and routes; the other crates do the work.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use clap::{Parser, Subcommand, ValueEnum};
use hive_core::{Status, Store, Trigger, project_root};
use hive_hosts::{Event, Host};

#[derive(Parser)]
#[command(name = "hive", version, about = "A small harness for Claude Code, Codex and Antigravity")]
enum Command {
    /// Instructions from the user that every session must follow
    #[command(subcommand)]
    Commitment(Commitment),
    /// Add Hive's hooks to each host on this computer
    Install,
    /// Remove Hive's hooks from each host
    Uninstall,
    /// Answer a host's hook. Hosts call this, not people
    #[command(hide = true)]
    Hook { host: String, event: EventName },
}

#[derive(Subcommand)]
enum Commitment {
    /// Store an instruction
    Add {
        text: String,
        /// The agent may not stop until this is done
        #[arg(long)]
        before_stop: bool,
        /// The older instruction this one replaces
        #[arg(long, value_name = "ID", value_parser = id)]
        supersedes: Option<u32>,
    },
    /// Show open instructions
    List,
    /// Mark an instruction as met
    Done {
        #[arg(value_parser = id)]
        id: u32,
    },
    /// Take an instruction back
    Withdraw {
        #[arg(value_parser = id)]
        id: u32,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum EventName {
    SessionStart,
    Stop,
}

/// Accepts `c3` and `3`.
fn id(text: &str) -> Result<u32, String> {
    text.strip_prefix('c').unwrap_or(text).parse().map_err(|_| "use an id such as c3".to_owned())
}

fn main() -> ExitCode {
    match run(Command::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("hive: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Commitment(command) => {
            let folder = env::current_dir().map_err(|e| e.to_string())?;
            commitment(&store(&folder)?, command)
        }
        Command::Install => {
            let program = env::current_exe().map_err(|e| e.to_string())?;
            let program = program.to_str().ok_or("the path of hive is not valid text")?;
            each_host(|host, text| hive_hosts::install(host, text, program, cfg!(windows)))
        }
        Command::Uninstall => each_host(hive_hosts::uninstall),
        Command::Hook { host, event } => hook(&hive_hosts::find(&host)?, event.into()),
    }
}

impl From<EventName> for Event {
    fn from(name: EventName) -> Self {
        match name {
            EventName::SessionStart => Self::SessionStart,
            EventName::Stop => Self::Stop,
        }
    }
}

fn commitment(store: &Store, command: Commitment) -> Result<(), String> {
    match command {
        Commitment::Add { text, before_stop, supersedes } => {
            let trigger = if before_stop { Trigger::BeforeStop } else { Trigger::Always };
            let id = store.update(|state| state.commit(&text, trigger, supersedes))?;
            println!("c{id}");
        }
        Commitment::List => {
            let state = store.read()?;
            println!("{}", state.briefing().unwrap_or_else(|| "No open commitments.".to_owned()));
        }
        Commitment::Done { id } => store.update(|state| state.close(id, Status::Done))?,
        Commitment::Withdraw { id } => store.update(|state| state.close(id, Status::Withdrawn))?,
    }
    Ok(())
}

fn hook(host: &Host, event: Event) -> Result<(), String> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    let request = host.request(event, &input)?;
    let state = store(&request.folder)?.read()?;
    let text = match event {
        Event::SessionStart => state.briefing(),
        Event::Stop => state.stop_reason().filter(|_| request.may_hold),
    };
    if let Some(text) = text {
        println!("{}", host.reply(event, &text));
    }
    Ok(())
}

/// Rewrites the hook file of every host whose folder exists.
fn each_host(change: impl Fn(&Host, &str) -> Result<String, String>) -> Result<(), String> {
    let home = home()?;
    for host in hive_hosts::all() {
        let folder = host.folder(&home, |name| env::var_os(name));
        if !folder.is_dir() {
            println!("{}: not found, skipped", host.title);
            continue;
        }
        let file = host.hooks_file(&folder);
        let at = |error: String| format!("{}: {error}", file.display());
        let old = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(at(error.to_string())),
        };
        let new = change(&host, &old).map_err(at)?;
        if new != old {
            replace(&file, &new).map_err(|e| at(e.to_string()))?;
        }
        println!("{}: {}", host.title, file.display());
        for gap in &host.gaps {
            println!("  note: {gap}");
        }
    }
    Ok(())
}

fn replace(file: &Path, text: &str) -> io::Result<()> {
    // A linked file keeps its link.
    let file = if file.exists() { fs::canonicalize(file)? } else { file.to_owned() };
    let mut next = file.clone().into_os_string();
    next.push(".hive-next");
    fs::write(&next, text)?;
    fs::rename(&next, &file)
}

fn store(folder: &Path) -> Result<Store, String> {
    let root = project_root(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(Store::new(&hive_home()?, &root))
}

fn hive_home() -> Result<PathBuf, String> {
    match env::var_os("HIVE_HOME").filter(|value: &OsString| !value.is_empty()) {
        Some(folder) => Ok(folder.into()),
        None => Ok(home()?.join(".hive")),
    }
}

fn home() -> Result<PathBuf, String> {
    env::home_dir().ok_or_else(|| "cannot find your home folder".to_owned())
}
