//! Every command, in one place.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(name = "hive", version, about = "A small harness for Claude Code, Codex and Antigravity")]
pub enum Command {
    /// Instructions from the user that agents must follow
    #[command(subcommand)]
    Commitment(Commitment),
    /// Pieces of work and what they wait for
    #[command(subcommand)]
    Work(Work),
    /// Decisions that only the user can make
    #[command(subcommand)]
    Question(Question),
    /// Lead several worker sessions
    #[command(subcommand)]
    Orchestrate(Orchestrate),
    /// Your model for each kind of work
    #[command(subcommand)]
    Model(Model),
    /// Save and find what agents should know again later
    #[command(subcommand)]
    Knowledge(Knowledge),
    /// Choose how Hive and your agents behave, on a page in your browser
    Setup {
        /// The language of the page: en or ko
        #[arg(long)]
        language: Option<LanguageName>,
        /// Ask here instead, on a computer without a browser
        #[arg(long)]
        terminal: bool,
    },
    /// Keep files from being changed or deleted by agents
    #[command(subcommand)]
    Protect(Protect),
    /// Say where the work stands, so another session or app can go on. Without text, show it
    Note { text: Option<String> },
    /// Show the user's last messages in this project, from any session
    Recent {
        /// Delete them
        #[arg(long)]
        forget: bool,
    },
    /// Show how much of each subscription is used
    Usage,
    /// Show or change your settings
    #[command(subcommand)]
    Settings(Settings),
    /// Ask the user the questions in a JSON file on a page with buttons
    Checklist {
        file: PathBuf,
        /// Only print the address
        #[arg(long)]
        no_open: bool,
    },
    /// Set Hive up in every host on this computer, then check it
    Install,
    /// Take Hive out of every host. Your data stays
    Uninstall,
    /// Check that Hive works on this computer
    Doctor,
    /// Copy Hive's data and the hosts' hook files now. Hive also does this once a day and
    /// before it installs, uninstalls or imports
    Backup {
        #[command(subcommand)]
        command: Option<Backup>,
    },
    /// Send notices and questions to your own Discord channel
    #[command(subcommand)]
    Discord(Discord),
    /// Carry facts, instructions and settings between your computers, through a private Git
    /// repository of your own. Alone it syncs now
    Sync {
        /// Many facts are gone here because you deleted them. Delete them everywhere
        #[arg(long)]
        deletions: bool,
        #[command(subcommand)]
        command: Option<Sync>,
    },
    /// Install the newest version of Hive, after a backup
    Update,
    /// Take what an old Hive left in a project out of it. Files you changed stay
    Clean {
        /// The folder of the project
        project: PathBuf,
        /// Do it. Without this the files are only listed
        #[arg(long)]
        yes: bool,
    },
    /// Back up and look for a newer version, if it is time. Hive starts this itself
    #[command(hide = true)]
    Daily,
    /// Move from an old Hive with a file your agent wrote
    Import {
        file: PathBuf,
        /// Do the steps. Without this they are only listed
        #[arg(long)]
        yes: bool,
    },
    /// Show the user which part of Hive did something, as text for the agent's answer
    Notice {
        /// The name of the part, for example: hades
        role: String,
        /// What ran, such as the name of a skill
        ran: String,
        /// Why it ran
        #[arg(long)]
        why: String,
        /// What came of it
        #[arg(long)]
        result: String,
    },
    /// Answer a host's hook. Hosts call this, not people
    #[command(hide = true)]
    Hook { host: String, event: EventName },
    /// Ask hosts for their limits. Hive starts this itself
    #[command(hide = true)]
    RefreshUsage { host: String },
    /// Fill a host's status line. Hosts call this, not people
    #[command(hide = true)]
    StatusLine { host: String },
}

#[derive(Subcommand)]
pub enum Discord {
    /// Connect a channel. Run this yourself, since it asks for keys that no agent should see
    Connect,
    /// Say what is connected
    Status,
    /// Send a short text, such as that the work is done
    Send { text: String },
    /// Delete the keys from this computer
    Disconnect,
}

#[derive(Subcommand)]
pub enum Sync {
    /// Start with this repository. Hive refuses one that anyone can read
    Connect { address: String },
    /// Show the repository and how the last sync went
    Status,
    /// Stop. Everything stays here and in the repository
    Disconnect,
}

#[derive(Subcommand)]
pub enum Commitment {
    /// Store an instruction
    Add {
        text: String,
        /// The agent may not stop until this is done
        #[arg(long)]
        before_stop: bool,
        /// Bind only this session, not the whole project
        #[arg(long, value_name = "SESSION")]
        session: Option<String>,
        /// The older instruction this one replaces
        #[arg(long, value_name = "ID", value_parser = commitment_id)]
        supersedes: Option<u32>,
    },
    /// Show the instructions in force
    List {
        #[arg(long)]
        session: Option<String>,
    },
    /// Mark an instruction as met. One for the whole project then still binds other sessions
    Done {
        #[arg(value_parser = commitment_id)]
        id: u32,
        /// Your session
        #[arg(long)]
        session: Option<String>,
    },
    /// Take an instruction back. Only the user decides this
    Withdraw {
        #[arg(value_parser = commitment_id)]
        id: u32,
    },
}

#[derive(Subcommand)]
pub enum Work {
    /// Add a piece of work
    Add {
        title: String,
        /// Work that must be finished first
        #[arg(long, value_name = "ID", value_parser = work_id)]
        needs: Vec<u32>,
    },
    /// Show unfinished work, what it waits for, and progress
    List,
    /// Take ready work for a session
    Start {
        #[arg(value_parser = work_id)]
        id: u32,
        #[arg(long)]
        session: String,
    },
    /// Say where a piece of work stands
    Note {
        #[arg(value_parser = work_id)]
        id: u32,
        text: String,
    },
    /// Give started work back
    Release {
        #[arg(value_parser = work_id)]
        id: u32,
    },
    /// Mark work as finished
    Done {
        #[arg(value_parser = work_id)]
        id: u32,
    },
    /// Decide not to do this work
    Drop {
        #[arg(value_parser = work_id)]
        id: u32,
    },
}

#[derive(Subcommand)]
pub enum Question {
    /// Put a question to the user and go on with other work
    Ask {
        text: String,
        #[arg(long = "option", value_name = "TEXT")]
        options: Vec<String>,
        /// The option you would choose
        #[arg(long, value_name = "OPTION")]
        recommend: Option<String>,
        /// Easy to undo: go on with the recommendation now
        #[arg(long)]
        reversible: bool,
        /// Work that waits for the answer
        #[arg(long, value_name = "ID", value_parser = work_id)]
        holds: Vec<u32>,
    },
    /// Show questions without an answer
    List,
    /// Wait for an answer from Discord. Run it in the background
    Wait {
        #[arg(long, default_value_t = 480)]
        minutes: u32,
    },
    /// Take answers from Discord that came while nobody waited. Hive starts this itself
    #[command(hide = true)]
    Look,
    /// Record the user's answer
    Answer {
        #[arg(value_parser = question_id)]
        id: u32,
        answer: String,
    },
}

#[derive(Subcommand)]
pub enum Protect {
    /// Protect a file as it is now
    Add { file: PathBuf },
    /// Show the protected files and whether they are as they should be
    List,
    /// Lift the protection
    Remove { file: PathBuf },
    /// Bring a file back as it was when it was protected
    Restore { file: PathBuf },
    /// Protect the file as it is now, because the change was wanted
    Accept { file: PathBuf },
}

#[derive(Subcommand)]
pub enum Backup {
    /// Show every copy, newest first
    List,
    /// Bring Hive's data back as it was. The present state is copied first
    Restore {
        /// The copy, for example: copy-1798848000
        copy: String,
        /// Only this file or folder, as it is in the copy, for example: .hive/settings.toml
        path: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum Knowledge {
    /// Save a fact. One with the same key is replaced
    Add {
        /// Names the subject, for example: commit-language
        key: String,
        #[arg(required_unless_present = "file")]
        text: Option<String>,
        /// Read the text from a file
        #[arg(long, conflicts_with = "text")]
        file: Option<PathBuf>,
        /// Who said it and when, or the file or link that shows it
        #[arg(long, value_name = "SOURCE")]
        from: Option<String>,
        /// Make it a topic page with this title, which sums up other facts
        #[arg(long, value_name = "TITLE")]
        page: Option<String>,
        /// Why the older text with this key no longer holds
        #[arg(long, value_name = "REASON")]
        because: Option<String>,
        /// Another word for the subject, such as the same in another language. At most three
        #[arg(long = "name", value_name = "WORDS")]
        names: Vec<String>,
        /// The last day on which it holds, for example: 2027-01-31
        #[arg(long, value_name = "DAY")]
        until: Option<String>,
        /// It holds in every project
        #[arg(long)]
        global: bool,
        /// It is about a person, such as an address. Kept apart from the rest
        #[arg(long)]
        confidential: bool,
        /// It looks personal and is not
        #[arg(long, conflicts_with = "confidential")]
        not_personal: bool,
    },
    /// Find facts. Give 6 to 10 words: the subject in both languages, synonyms, the tool
    Search {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Show every fact of this project and the global ones
    List {
        /// Only those without other names, which a search in the other language misses
        #[arg(long)]
        unnamed: bool,
    },
    /// Give a fact other names, at most three
    Name {
        key: String,
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Show one fact in full, with its source and links
    Show { key: String },
    /// Show what a fact said before
    History { key: String },
    /// List what should be looked at: ended, double, unclear, broken. It changes nothing
    Check,
    /// Delete a fact. Its text goes to the history
    Remove {
        key: String,
        #[arg(long, value_name = "REASON")]
        because: Option<String>,
        /// Delete it from the history too
        #[arg(long, conflicts_with = "because")]
        forget: bool,
    },
    /// Let searches also look into a folder of Markdown of your own. Hive only reads it
    Connect { folder: PathBuf },
    /// Stop looking into a folder
    Disconnect { folder: PathBuf },
    /// Turn the facts of an old Hive into new ones. The old files go to a backup
    Convert {
        /// The old `collections.yml`, which says where the projects were
        #[arg(long, value_name = "FILE")]
        projects: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum Orchestrate {
    /// Make a session the commander of this project
    Start {
        #[arg(long)]
        session: String,
    },
    /// Show progress, slots, ready work and open questions
    Status,
    /// End the commander's role. Work stays as it is
    Stop,
}

#[derive(Subcommand)]
pub enum Model {
    /// Show every choice
    List,
    /// Choose a model, for example: hive model set review codex gpt-5
    Set { kind: String, host: String, model: String },
    /// Forget a choice
    Clear { kind: String, host: String },
}

#[derive(Subcommand)]
pub enum Settings {
    /// Show the settings
    Show,
    /// Set the language agents use with you: en or ko
    Language { language: LanguageName },
    /// Set how many pieces of work may run at once
    Slots {
        slots: u8,
        /// Only for so many hours. Then the usual number holds again
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..))]
        hours: Option<u8>,
    },
    /// Say how much agents do before they come back: hand-over, together or short
    WorkStyle { style: WorkStyleName },
    /// Set how much space backups may take. The oldest go first, and the newest always stays
    BackupLimit {
        #[arg(value_name = "MB")]
        mb: u64,
    },
    /// Set the percent of a limit from which a session is told. 80 is recommended
    UsageNotice {
        #[arg(value_parser = clap::value_parser!(u8).range(1..=100))]
        percent: u8,
        /// Only in this host, for example: codex
        #[arg(long)]
        host: Option<String>,
        /// Only for this limit of the host, for example: 7 days
        #[arg(long, requires = "host")]
        limit: Option<String>,
    },
    /// Set the percent of a limit from which no extra worker starts. 90 is recommended
    UsageHold {
        #[arg(value_parser = clap::value_parser!(u8).range(1..=100))]
        percent: u8,
    },
    /// Put backups on another drive or folder. `default` is `hive-backups` in your home folder
    BackupPlace { folder: PathBuf },
    /// Say whether backups hold the confidential facts: true or false
    BackupConfidential {
        #[arg(action = clap::ArgAction::Set)]
        included: bool,
    },
    /// Open web pages in your own browser instead of the one in the app: true or false. Only
    /// Claude's desktop app can be made to do this
    OwnBrowser {
        #[arg(action = clap::ArgAction::Set)]
        own: bool,
    },
    /// Say whether agents may credit an AI in commits and pull requests: true or false
    AiAttribution {
        #[arg(action = clap::ArgAction::Set)]
        allowed: bool,
    },
    /// Say whether this computer sends confidential facts to your private repository: true or false
    SyncConfidential {
        #[arg(action = clap::ArgAction::Set)]
        sent: bool,
    },
    /// Say whether Hive looks online once a day for a newer version and suggested models: true
    /// or false
    UpdateCheck {
        #[arg(action = clap::ArgAction::Set)]
        on: bool,
    },
    /// Say whether you see a line when a part of Hive does something: true or false
    Notices {
        #[arg(action = clap::ArgAction::Set)]
        shown: bool,
    },
    /// Say how agents should talk. Empty text clears it
    Persona { text: String },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum LanguageName {
    En,
    Ko,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum EventName {
    SessionStart,
    Prompt,
    PreTool,
    Stop,
}

fn commitment_id(text: &str) -> Result<u32, String> {
    id(text, 'c')
}

fn work_id(text: &str) -> Result<u32, String> {
    id(text, 'w')
}

fn question_id(text: &str) -> Result<u32, String> {
    id(text, 'q')
}

/// Accepts `c3` and `3`. The letter catches an id of the wrong kind.
fn id(text: &str, letter: char) -> Result<u32, String> {
    let number = text.strip_prefix(letter).unwrap_or(text);
    number.parse().map_err(|_| format!("use an id such as {letter}3"))
}

#[derive(Clone, Copy, ValueEnum)]
pub enum WorkStyleName {
    HandOver,
    Together,
    Short,
}
