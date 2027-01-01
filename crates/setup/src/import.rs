//! Moving from an old Hive. An agent reads the old install and writes one file. This code
//! checks that file and does every step that changes something.

use std::fs;
use std::path::{Component, Path, PathBuf};

use hive_core::{Language, Scope, Settings, Store, Trigger, project_root};
use serde::Deserialize;

use crate::backup::{Moved, backup};
use crate::{Computer, convert, files};

/// Folders that hold more than Hive. Only things inside them may be moved away.
const SHARED: [&str; 7] =
    [".agents", ".claude", ".codex", ".gemini", ".gemini/config", ".hive", "hive-backups"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    schema: u32,
    language: Option<Language>,
    persona: Option<String>,
    /// A folder of Markdown to keep.
    knowledge: Option<PathBuf>,
    #[serde(default)]
    commitments: Vec<Kept>,
    /// Old files and folders to move into the backup.
    #[serde(default)]
    remove: Vec<PathBuf>,
    /// Old blocks inside files that belong to the user.
    #[serde(default)]
    cut: Vec<Cut>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    project: PathBuf,
    text: String,
    #[serde(default)]
    before_stop: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cut {
    file: PathBuf,
    /// The whole first line of the block.
    from: String,
    /// The whole last line of the block.
    to: String,
}

impl Import {
    pub fn parse(text: &str) -> Result<Self, String> {
        let import: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if import.schema != 1 {
            return Err(format!("schema {}, this Hive reads schema 1", import.schema));
        }
        Ok(import)
    }

    /// Checks everything and lists each step in words. It changes nothing.
    pub fn plan(&self, computer: &Computer) -> Result<Vec<String>, String> {
        let mut steps = Vec::new();
        for path in &self.remove {
            removable(computer, path)?;
            if fs::symlink_metadata(path).is_ok() {
                steps.push(format!("move to the backup: {}", path.display()));
            }
        }
        for cut in &self.cut {
            inside_home(computer, &cut.file)?;
            if let Some((_, lines)) = cut.apply()? {
                steps.push(format!("cut {lines} lines from {}", cut.file.display()));
            }
        }
        if let Some(folder) = &self.knowledge {
            if !folder.is_absolute() || !folder.is_dir() {
                return Err(files::at(
                    folder,
                    "knowledge must be an existing folder with a full path",
                ));
            }
            steps.push(format!("copy knowledge from {}", folder.display()));
        }
        if self.language.is_some() || self.persona.is_some() {
            steps.push("write your settings".to_owned());
        }
        for kept in &self.commitments {
            project_root(&kept.project).map_err(|e| files::at(&kept.project, e))?;
            steps.push(format!("keep for {}: {}", kept.project.display(), kept.text));
        }
        Ok(steps)
    }

    /// Does the steps of `plan`. Returns the backup folder. A second run finishes a broken first one.
    pub fn apply(&self, computer: &Computer) -> Result<PathBuf, String> {
        self.plan(computer)?;
        backup(computer)?;
        let moved = Moved::new(computer)?;
        for cut in &self.cut {
            if let Some((text, _)) = cut.apply()? {
                moved.copy(&cut.file)?;
                files::write(&cut.file, &text)?;
            }
        }
        // Copied to the side first: the source may be inside something that is moved away.
        let staged = computer.hive.join("knowledge.next");
        let mut projects = String::new();
        if let Some(folder) = &self.knowledge {
            // The old list of projects says which facts belong where.
            projects = files::read(&folder.with_file_name("config").join("collections.yml"))?;
            files::copy(folder, &staged)?;
        }
        for path in &self.remove {
            if fs::symlink_metadata(path).is_ok() {
                moved.take(path)?;
            }
        }
        if self.knowledge.is_some() {
            files::copy(&staged, &computer.hive.join("knowledge"))?;
            fs::remove_dir_all(&staged).map_err(|e| files::at(&staged, e))?;
            convert(computer, &projects)?;
        }
        if self.language.is_some() || self.persona.is_some() {
            let mut settings = Settings::read(&computer.hive)?;
            settings.language = self.language.or(settings.language);
            settings.persona = self.persona.clone().or(settings.persona);
            settings.write(&computer.hive)?;
        }
        for kept in &self.commitments {
            let root = project_root(&kept.project).map_err(|e| files::at(&kept.project, e))?;
            let trigger = if kept.before_stop { Trigger::BeforeStop } else { Trigger::Always };
            Store::new(&computer.hive, &root).update(|state| {
                if !state.binding(None).iter().any(|c| c.text == kept.text.trim()) {
                    state.commit(&kept.text, Scope::Project, trigger, None)?;
                }
                Ok(())
            })?;
        }
        Ok(moved.folder)
    }
}

impl Cut {
    /// The file without the block, and how many lines go. `None` when the block is not there.
    fn apply(&self) -> Result<Option<(String, usize)>, String> {
        let text = files::read(&self.file)?;
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let find = |wanted: &str| -> Vec<usize> {
            let matches =
                lines.iter().enumerate().filter(|(_, l)| l.trim_end() == wanted.trim_end());
            matches.map(|(index, _)| index).collect()
        };
        match (&find(&self.from)[..], &find(&self.to)[..]) {
            ([], []) => Ok(None),
            ([from], [to]) if from < to => {
                let kept = lines[..*from].iter().chain(&lines[to + 1..]).copied().collect();
                Ok(Some((kept, to + 1 - from)))
            }
            _ => Err(files::at(
                &self.file,
                "the block's first and last line must appear once, in order",
            )),
        }
    }
}

fn inside_home(computer: &Computer, path: &Path) -> Result<PathBuf, String> {
    let plain = path.components().all(|c| !matches!(c, Component::ParentDir | Component::CurDir));
    let inside =
        path.strip_prefix(&computer.home).ok().filter(|p| plain && p.file_name().is_some());
    inside
        .map(Path::to_owned)
        .ok_or_else(|| files::at(path, "must be a full path in your home folder"))
}

fn removable(computer: &Computer, path: &Path) -> Result<(), String> {
    let inside = inside_home(computer, path)?;
    let in_shared = SHARED.iter().any(|shared| inside.starts_with(shared));
    let whole = SHARED.iter().any(|shared| Path::new(shared).starts_with(&inside));
    let hives = ["projects", "settings.toml", "local", "private", "checklists", "bin"]
        .iter()
        .any(|n| path.starts_with(computer.hive.join(n)));
    // What signs the user in, what the host needs to start, and their conversations.
    let hosts = [
        "auth.json",
        ".credentials.json",
        "settings.json",
        "config.toml",
        "hooks.json",
        "projects",
        "sessions",
        "history.jsonl",
    ];
    let second = inside.components().nth(1).map(|part| part.as_os_str().to_string_lossy());
    let hives = hives
        || inside.components().count() == 2
            && second.is_some_and(|name| hosts.contains(&name.as_ref()));
    if !in_shared || whole || hives || inside.starts_with("hive-backups") {
        return Err(files::at(path, "this may not be removed; name an old Hive file or folder"));
    }
    Ok(())
}
