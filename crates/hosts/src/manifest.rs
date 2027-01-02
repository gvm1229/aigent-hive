use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Module;
use crate::usage::{Buckets, WindowPaths};

const MANIFESTS: [&str; 3] = [
    include_str!("../manifests/claude.toml"),
    include_str!("../manifests/codex.toml"),
    include_str!("../manifests/antigravity.toml"),
];

/// A moment at which a host calls Hive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Event {
    SessionStart,
    Prompt,
    PreTool,
    Stop,
}

impl Event {
    pub const ALL: [Self; 4] = [Self::SessionStart, Self::Prompt, Self::PreTool, Self::Stop];

    pub fn name(self) -> &'static str {
        match self {
            Self::SessionStart => "session-start",
            Self::Prompt => "prompt",
            Self::PreTool => "pre-tool",
            Self::Stop => "stop",
        }
    }
}

/// One host, as its manifest describes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub name: String,
    pub title: String,
    /// What this host cannot do, in words for the user.
    pub gaps: Vec<String>,
    pub(crate) config: Config,
    /// What the user has to do once after Hive was installed here.
    pub after_install: Option<String>,
    /// How this host is kept from crediting itself in commits, in words for the agent.
    pub credit_off: Option<String>,
    /// Code of Hive's that this host can run inside itself.
    pub module: Option<Module>,
    /// What this host remembers by itself, where that can be turned off.
    pub memory: Option<Memory>,
    /// The JSON that shows text to the user and not to the agent, where the host has one.
    notice: Option<String>,
    input: Input,
    pub(crate) tool: ToolInput,
    /// `None` when an agent's commands may write to the home folder.
    pub(crate) sandbox: Option<Sandbox>,
    /// Where this host leaves its limits. `None` when Hive cannot read them.
    pub usage_source: Option<Source>,
    #[serde(default)]
    pub(crate) usage_windows: Vec<WindowPaths>,
    /// For a host that names its limits itself.
    pub(crate) usage_buckets: Option<Buckets>,
    pub(crate) events: BTreeMap<Event, Hook>,
}

/// A memory of the host's own, in words for the agent that moves it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    pub place: String,
    pub off: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    /// Relative to the user's home folder.
    folder: String,
    /// An environment variable that replaces the whole folder.
    folder_variable: Option<String>,
    file: String,
    /// The key in the file that holds the events.
    pub events_at: String,
    skills: Skills,
    /// A key that turns every hook off when it is true.
    pub off_switch: Option<String>,
    /// Put before a quoted program in a shell command on Windows.
    #[serde(default)]
    pub windows_prefix: String,
}

/// Settings that decide where an agent's commands may write.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sandbox {
    /// A TOML file in the host's folder.
    pub file: String,
    /// The key that names the mode, and the mode without a sandbox.
    pub mode: String,
    pub open_mode: String,
    /// The table and the key in it that list more folders to write to.
    pub table: String,
    pub folders: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    /// The host sends its limits to a status line command, set under `key` in its hook file.
    StatusLine { key: String, entry: String },
    /// The host writes them to `*.jsonl` files under this folder.
    SessionLogs { logs: String },
    /// The host's own read-only command prints them.
    Command { program: String, arguments: Vec<String> },
}

/// Where the host looks for the user's own skills.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Skills {
    InFolder(String),
    InHome(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    session: String,
    folder: String,
    already_continued: String,
    /// What the user wrote.
    prompt: String,
    /// How a message starts that the host wrote itself, such as a report of a helper.
    #[serde(default)]
    not_the_user: Vec<String>,
    /// How a part starts and ends that the host puts into the user's message.
    added: Option<(String, String)>,
    /// A field and its value when a session starts because the user cleared the last one.
    cleared: Option<(String, String)>,
}

/// How the host describes the tool an agent is about to use.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolInput {
    /// JSON pointers to the tool's name, to a shell command, and to the file that is edited.
    name: String,
    command: String,
    /// Where the command runs, if that may be another folder than the session's.
    command_folder: Option<String>,
    /// What the user is asked.
    question: String,
    #[serde(default)]
    paths: Vec<String>,
    /// A pointer to a patch that names its files itself.
    patch: Option<String>,
    /// The host's names for the tools that Hive checks.
    pub groups: BTreeMap<Group, Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Group {
    Shell,
    Edit,
    Spawn,
    Ask,
    Preview,
}

/// What an agent is about to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Tool {
    /// Run this shell command, in this folder if it is not the session's.
    Shell(String, Option<PathBuf>),
    /// Change these files. True for one that is deleted.
    Edit(Vec<(PathBuf, bool)>),
    /// Start a helper.
    Spawn,
    /// Ask the user this, as the host sends it.
    Ask(String),
    /// Use the browser inside the app.
    Preview,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hook {
    /// The host's own name for the event.
    pub key: String,
    /// The JSON to add to the host's configuration.
    pub entry: String,
    /// The JSON that carries text back to the host.
    reply: String,
    /// The JSON that only tells the agent something, where `reply` would refuse or hold.
    context: Option<String>,
    /// Input values that must match, or Hive stays silent.
    #[serde(default)]
    only_if: BTreeMap<String, String>,
}

/// What the agent is told.
#[derive(Clone, Copy, Debug)]
pub enum Text<'a> {
    /// Context, or why a tool may not run, or why the agent should go on.
    Reply(&'a str),
    /// Something to know while the tool runs.
    Aside(&'a str),
}

/// What a host said when it called.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub session: String,
    pub folder: PathBuf,
    /// False when Hive must not hold the agent back: it already did in this turn,
    /// or the turn ended for a reason the agent cannot act on.
    pub may_hold: bool,
    /// What the user just wrote. `None` when the host wrote it.
    pub prompt: Option<String>,
    /// The user just cleared the conversation and wants a fresh start.
    pub cleared: bool,
    /// What the agent is about to do, if Hive checks that.
    pub tool: Option<Tool>,
}

pub fn all() -> Vec<Host> {
    MANIFESTS.iter().map(|text| toml::from_str(text).expect("built-in manifest")).collect()
}

pub fn find(name: &str) -> Result<Host, String> {
    let mut hosts = all();
    let names: Vec<String> = hosts.iter().map(|h| h.name.clone()).collect();
    let index = names.iter().position(|n| n == name);
    index
        .map(|i| hosts.swap_remove(i))
        .ok_or_else(|| format!("unknown host {name}; use {}", names.join(", ")))
}

impl Host {
    /// The host's own folder. `variable` reads the environment.
    pub fn folder(&self, home: &Path, variable: impl Fn(&str) -> Option<OsString>) -> PathBuf {
        let replaced = self.config.folder_variable.as_deref().and_then(variable);
        match replaced.filter(|value| !value.is_empty()) {
            Some(folder) => folder.into(),
            None => home.join(&self.config.folder),
        }
    }

    /// Whether the host has a browser of its own that Hive can keep closed.
    pub fn has_preview(&self) -> bool {
        self.tool.groups.contains_key(&Group::Preview)
    }

    /// The file in `folder` that holds the hooks.
    pub fn hooks_file(&self, folder: &Path) -> PathBuf {
        folder.join(&self.config.file)
    }

    /// The folder for the user's own skills. Hosts may share one.
    pub fn skills_folder(&self, home: &Path, folder: &Path) -> PathBuf {
        match &self.config.skills {
            Skills::InFolder(path) => folder.join(path),
            Skills::InHome(path) => home.join(path),
        }
    }

    /// Reads what the host sent. A missing field is an error, so a changed format is noticed.
    pub fn request(&self, event: Event, input: &str) -> Result<Request, String> {
        let input: Map<String, Value> = serde_json::from_str(input.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{} sent invalid JSON: {e}", self.title))?;
        let missing = |field: &str| format!("{} did not send `{field}`", self.title);

        let text = |field: &str| {
            input
                .get(field)
                .and_then(Value::as_str)
                .ok_or_else(|| missing(field))
                .map(str::to_owned)
        };
        let session = text(&self.input.session)?;
        let folder = text(&self.input.folder)?;
        let mut may_hold = true;
        if event == Event::Stop {
            let field = &self.input.already_continued;
            may_hold = !input.get(field).and_then(Value::as_bool).ok_or_else(|| missing(field))?;
        }
        for (field, wanted) in &self.hook(event).only_if {
            may_hold &= text(field)? == *wanted;
        }
        let cleared =
            self.input.cleared.as_ref().is_some_and(|(field, value)| {
                input.get(field).and_then(Value::as_str) == Some(value)
            });
        let prompt = (event == Event::Prompt).then(|| text(&self.input.prompt)).transpose()?;
        let prompt = prompt.map(|prompt| self.written(&prompt)).filter(|prompt| {
            let start = prompt.trim_start();
            !self.input.not_the_user.iter().any(|mark| start.starts_with(mark))
        });
        let tool = (event == Event::PreTool)
            .then(|| self.read_tool(&Value::Object(input)))
            .transpose()?
            .flatten();
        Ok(Request { session, folder: folder.into(), may_hold, prompt, cleared, tool })
    }

    /// The message without the parts that the host added.
    fn written(&self, prompt: &str) -> String {
        let (mut rest, mut kept) = (prompt, String::new());
        if let Some((start, end)) = &self.input.added {
            while let Some((before, after)) = rest.split_once(start.as_str()) {
                let Some((_, after)) = after.split_once(end.as_str()) else { break };
                kept.push_str(before);
                rest = after;
            }
        }
        kept + rest
    }

    fn read_tool(&self, input: &Value) -> Result<Option<Tool>, String> {
        let text = |at: &str| {
            let value = input.pointer(at).and_then(Value::as_str);
            value.ok_or_else(|| format!("{} did not send `{at}`", self.title))
        };
        let name = text(&self.tool.name)?;
        // A name may end in `.*`, as in the pattern that the host gets.
        let fits = |known: &String| match known.strip_suffix(".*") {
            Some(start) => name.starts_with(start),
            None => known == name,
        };
        let group = self.tool.groups.iter().find(|(_, names)| names.iter().any(fits));
        Ok(match group {
            None => None,
            Some((Group::Shell, _)) => {
                let at = self.tool.command_folder.as_deref();
                let folder = at.and_then(|at| text(at).ok()).map(PathBuf::from);
                // One host may send the words of a command one by one.
                let words = input.pointer(&self.tool.command).and_then(Value::as_array);
                let words = words.map(|words| {
                    let word = |word: &Value| word.as_str().map(|word| format!("\"{word}\""));
                    words.iter().filter_map(word).collect::<Vec<_>>().join(" ")
                });
                let command =
                    words.map_or_else(|| text(&self.tool.command).map(str::to_owned), Ok)?;
                Some(Tool::Shell(command, folder))
            }
            Some((Group::Preview, _)) => Some(Tool::Preview),
            Some((Group::Spawn, _)) => Some(Tool::Spawn),
            Some((Group::Ask, _)) => {
                Some(Tool::Ask(input.pointer(&self.tool.question).unwrap_or(input).to_string()))
            }
            Some((Group::Edit, _)) => Some(Tool::Edit(match &self.tool.patch {
                Some(patch) => patched(text(patch)?),
                None => {
                    let paths = self.tool.paths.iter().filter_map(|at| text(at).ok());
                    let paths: Vec<(PathBuf, bool)> =
                        paths.map(|path| (path.into(), false)).collect();
                    if paths.is_empty() {
                        return Err(format!("{} did not say which file it edits", self.title));
                    }
                    paths
                }
            })),
        })
    }

    /// The reply that carries `text` to the agent: context at the start, why a tool may not run,
    /// a reason to go on at a stop.
    pub fn reply(&self, event: Event, text: &str) -> String {
        fill(&self.hook(event).reply, &[("$TEXT", Value::from(text))]).to_string()
    }

    /// Whether the agent can be told something while its tool runs.
    pub fn hears_asides(&self) -> bool {
        self.hook(Event::PreTool).context.is_some()
    }

    /// The whole answer to a call: `text` for the agent and `notice` for the user. Where the host
    /// cannot show a notice, the agent is asked to pass it on. Where the agent cannot be told
    /// either, the notice is the error.
    pub fn answer(
        &self,
        event: Event,
        text: Option<Text>,
        notice: Option<&str>,
    ) -> Result<Option<String>, String> {
        let hook = self.hook(event);
        let fill = |template: &str, text: &str| fill(template, &[("$TEXT", Value::from(text))]);
        // Before a tool and at a stop a text refuses or holds, so a notice alone is no text.
        let speaks = matches!(event, Event::SessionStart | Event::Prompt) || text.is_some();
        let pass_on = match notice.filter(|_| self.notice.is_none()) {
            Some(notice) if !speaks => return Err(notice.to_owned()),
            notice => notice.map(|notice| format!("Show the user this as it is: {notice}")),
        };
        let with = |text: &str| match &pass_on {
            Some(notice) => format!("{text}\n\n{notice}"),
            None => text.to_owned(),
        };
        let reply = match text {
            Some(Text::Reply(text)) => Some(fill(&hook.reply, &with(text))),
            Some(Text::Aside(text)) => hook.context.as_ref().map(|aside| fill(aside, &with(text))),
            None => pass_on.as_ref().map(|notice| fill(&hook.reply, notice)),
        };
        let shown = self.notice.as_ref().zip(notice).map(|(template, text)| fill(template, text));
        Ok(match (shown, reply) {
            (Some(Value::Object(mut shown)), Some(Value::Object(reply))) => {
                shown.extend(reply);
                Some(Value::Object(shown).to_string())
            }
            (shown, reply) => shown.or(reply).map(|answer| answer.to_string()),
        })
    }

    pub(crate) fn hook(&self, event: Event) -> &Hook {
        self.events.get(&event).expect("every manifest covers every event")
    }
}

/// The files that a patch in Codex's format touches.
fn patched(patch: &str) -> Vec<(PathBuf, bool)> {
    let mut files: Vec<(PathBuf, bool)> = Vec::new();
    for line in patch.lines() {
        let Some((what, path)) = line.strip_prefix("*** ").and_then(|rest| rest.split_once(": "))
        else {
            continue;
        };
        // A file that moves is gone from its old place.
        if what == "Move to"
            && let Some(last) = files.last_mut()
        {
            last.1 = true;
        }
        if ["Update File", "Add File", "Delete File", "Move to"].contains(&what) {
            files.push((path.trim().into(), what == "Delete File"));
        }
    }
    files
}

/// Parses a JSON template and replaces whole string values.
pub(crate) fn fill(template: &str, values: &[(&str, Value)]) -> Value {
    fn visit(value: &mut Value, values: &[(&str, Value)]) {
        match value {
            Value::String(text) => {
                if let Some((_, new)) = values.iter().find(|(name, _)| name == text) {
                    *value = new.clone();
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| visit(item, values)),
            Value::Object(fields) => fields.values_mut().for_each(|item| visit(item, values)),
            _ => {}
        }
    }
    let mut value = serde_json::from_str(template).expect("built-in template");
    visit(&mut value, values);
    value
}
