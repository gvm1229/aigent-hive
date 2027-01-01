//! Taking an old Hive out of a project. It had put rules, skills and its own folder there.

use std::fs;
use std::path::{Component, Path, PathBuf};

use hive_core::project_root;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::backup::Moved;
use crate::{Computer, Converted, convert, files};

/// Files of the user's in which an old Hive kept a block.
pub(crate) const SHARED: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"];
/// Every mark of an old Hive starts like this. The one in the home folder says more after it.
pub(crate) const MARK: &str = "<!-- AIGENT-HIVE:";
const START: &str = "AIGENT-HIVE:START";
const END: &str = "AIGENT-HIVE:END";

/// What an old Hive left in a project.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// Files as Hive wrote them, and its own folder. They go to the backup.
    pub old: Vec<PathBuf>,
    /// Files with a block of Hive's, and what is left without it.
    pub blocks: Vec<(PathBuf, String)>,
    /// Files that somebody changed since. They stay.
    pub edited: Vec<PathBuf>,
}

/// The record that an old Hive kept of its files.
#[derive(Default, Deserialize)]
struct Lock {
    #[serde(default)]
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: PathBuf,
    /// 0.16 had another name for it.
    #[serde(alias = "content_digest")]
    digest: String,
}

/// Looks into the top folder of a project and changes nothing.
pub fn leftovers(computer: &Computer, root: &Path) -> Result<Leftovers, String> {
    let hive = root.join(".hive");
    let real = |path: &Path| fs::canonicalize(path).ok();
    let own = hive.is_dir() && real(&hive) == real(&computer.hive);
    if real(root).is_none() || real(root) == real(&computer.home) || own {
        return Err(files::at(root, "this is not the folder of a project"));
    }
    let mut found = Leftovers::default();
    let lock = files::read(&hive.join("project.lock"))?;
    let mut lock: Lock = toml::from_str(&lock).map_err(|e| files::at(&hive, e))?;
    let older = files::read(&hive.join("config").join("project-base.json"))?;
    if lock.files.is_empty() && !older.is_empty() {
        lock = serde_json::from_str(&older).map_err(|e| files::at(&hive, e))?;
    }
    for entry in lock.files {
        let plain = entry.path.components().all(|part| matches!(part, Component::Normal(_)));
        let file = root.join(&entry.path);
        // Hive's own folder goes as a whole, and blocks are cut out.
        let apart =
            entry.path.starts_with(".hive") || SHARED.iter().any(|n| entry.path == Path::new(n));
        if !plain || apart || !fs::symlink_metadata(&file).is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let text = fs::read(&file).map_err(|e| files::at(&file, e))?;
        // Git may have changed the line breaks.
        let plain = String::from_utf8_lossy(&text).replace("\r\n", "\n");
        let same = [print(&text), print(plain.as_bytes())].contains(&entry.digest);
        if same { found.old.push(file) } else { found.edited.push(file) }
    }
    for name in SHARED {
        let file = root.join(name);
        let text = files::read(&file)?;
        if let Some(rest) = without_block(&text).map_err(|e| files::at(&file, e))? {
            found.blocks.push((file, rest));
        }
    }
    if hive.is_dir() {
        found.old.push(hive);
    }
    Ok(found)
}

/// Moves the old files to a backup, cuts the blocks out and takes the knowledge over. Returns the
/// backup, and what became of the knowledge.
pub fn clean(computer: &Computer, root: &Path) -> Result<(PathBuf, Converted), String> {
    let found = leftovers(computer, root)?;
    let moved = Moved::new(computer)?;
    let knowledge = root.join(".hive").join("knowledge").join("Wiki");
    let mut done = Converted::default();
    if knowledge.is_dir() {
        let project = project_root(root).map_err(|e| files::at(root, e))?;
        convert::take_over(computer, &knowledge, &project, &mut done)?;
    }
    for (file, rest) in &found.blocks {
        moved.copy(file)?;
        if rest.trim().is_empty() {
            fs::remove_file(file).map_err(|e| files::at(file, e))?;
        } else {
            files::write(file, rest)?;
        }
    }
    for path in &found.old {
        moved.take(path)?;
        // Folders that held nothing else. One with something in it stays.
        for folder in path.ancestors().skip(1).take_while(|folder| *folder != root) {
            if fs::remove_dir(folder).is_err() {
                break;
            }
        }
    }
    Ok((moved.folder, done))
}

/// The text without the block that stands between Hive's two marks.
fn without_block(text: &str) -> Result<Option<String>, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let find = |mark: &str| -> Vec<usize> {
        let hits = lines.iter().enumerate().filter(|(_, line)| {
            let line = line.trim();
            line.starts_with("<!--") && line.contains(mark)
        });
        hits.map(|(index, _)| index).collect()
    };
    match (&find(START)[..], &find(END)[..]) {
        ([], []) => Ok(None),
        ([from], [to]) if from < to => {
            Ok(Some(lines[..*from].iter().chain(&lines[to + 1..]).copied().collect()))
        }
        _ => Err("the marks of Hive's block must each appear once, in order".to_owned()),
    }
}

fn print(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().fold("sha256:".to_owned(), |text, byte| text + &format!("{byte:02x}"))
}
