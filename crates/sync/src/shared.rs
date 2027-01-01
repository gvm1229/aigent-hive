//! What goes to the other computers, and how it comes back.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hive_core::{Scope, Settings, State, Status, Store, Trigger, project_names, text_id};
use hive_knowledge::{Sensitive, sensitive};
use serde::{Deserialize, Serialize};

use crate::{Round, at, copy, read};

pub(crate) const SETTINGS: &str = "settings.toml";
const INSTRUCTIONS: &str = "instructions";
const PRIVATE: &str = "private";
/// The folders with facts.
const PLACES: [&str; 2] = ["knowledge", PRIVATE];
/// More deletions than this at once, and more than half of all, look like an accident.
const MANY: usize = 10;

/// An instruction of a project. Numbers differ between computers, so its text is its name.
#[derive(Debug, Serialize, Deserialize)]
struct Instruction {
    text: String,
    trigger: Trigger,
    /// False once it was done, taken back or replaced somewhere.
    open: bool,
}

/// Writes what this computer knows into the copy. Returns the facts that are held back.
pub(crate) fn export(
    hive: &Path,
    copy: &Path,
    settings: &Settings,
    deletions: bool,
) -> Result<Vec<String>, String> {
    let mut held = Vec::new();
    for place in PLACES {
        // What others sent stays as it is while this computer sends none.
        if place == PRIVATE && !settings.sync_confidential {
            continue;
        }
        let target = copy.join(place);
        let mut now = facts(&hive.join(place))?;
        let before: BTreeMap<_, _> = facts(&target)?.into_iter().collect();
        now.retain_mut(|(path, text)| {
            let personal = matches!(sensitive(text), Some(Sensitive::Personal(_)));
            if !personal || settings.sync_confidential {
                return true;
            }
            held.push(path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
            // One that was sent before must not look deleted to the others.
            before.get(path).is_some_and(|sent| {
                sent.clone_into(text);
                true
            })
        });
        let gone = before.keys().filter(|path| !now.iter().any(|(one, _)| one == *path));
        let gone: Vec<&PathBuf> = gone.collect();
        if !deletions && gone.len() > MANY && gone.len() * 2 > before.len() {
            return Err(format!(
                "{} of {} facts are gone from this computer, so nothing was sent. If you deleted \
                 them, run `hive sync --deletions`. If not, `hive sync disconnect` and then \
                 `hive sync connect` bring them back",
                gone.len(),
                before.len()
            ));
        }
        for path in gone {
            remove(&target.join(path))?;
        }
        for (path, text) in now {
            write(&target.join(path), &text)?;
        }
    }
    // Files of projects that are gone here stay, since others may still have them.
    let mut all: BTreeMap<PathBuf, Instruction> = BTreeMap::new();
    for (names, state) in projects(hive)? {
        for one in instructions(&state) {
            // Two folders of one project: what one of them still holds to is open.
            let open = one.open;
            all.entry(place(copy, &names[0], &one.text)).or_insert(one).open |= open;
        }
    }
    for (file, instruction) in all {
        // One that a newer Hive wrote says more than this version knows.
        if read(&file)?.is_none_or(|text| serde_json::from_str::<Instruction>(&text).is_ok()) {
            write(&file, &print(&instruction))?;
        }
    }
    let known = read(&copy.join(SETTINGS))?.is_none_or(|text| Settings::parse(&text).is_ok());
    if known && Settings::path(hive).exists() {
        let text = toml::to_string(&settings.shared()).map_err(|e| e.to_string())?;
        write(&copy.join(SETTINGS), &text)?;
    }
    Ok(held)
}

/// Where things are brought to, and the day it is there.
pub(crate) struct Here<'a> {
    pub hive: &'a Path,
    pub copy: &'a Path,
    pub day: &'a str,
}

/// Brings files that others changed to where Hive reads them. Nothing is lost: a fact that goes
/// stays in the history, and one that changed here in the meantime stays beside the new one.
pub(crate) fn bring(
    here: &Here,
    changed: &[&str],
    before: &dyn Fn(&str) -> Option<String>,
    round: &mut Round,
) -> Result<(), String> {
    let Here { hive, copy, day } = here;
    let mut told = Vec::new();
    for path in changed {
        let new = read(&copy.join(path))?;
        if *path == SETTINGS {
            // Settings of a newer Hive wait until this one is updated. Facts need not.
            match new.as_deref().map(Settings::parse) {
                Some(Ok(shared)) => {
                    shared.with_own(&Settings::read(hive)?).write(hive)?;
                    round.settings = true;
                }
                Some(Err(_)) => round.strange.push((*path).to_owned()),
                None => {}
            }
        } else if path.starts_with(INSTRUCTIONS) {
            told.push(*path);
        } else if is_fact(path) {
            let target = hive.join(path);
            let now = read(&target)?.map(|text| text.replace("\r\n", "\n"));
            let untouched = now == before(path);
            match new {
                Some(text) if untouched => write(&target, &text)?,
                Some(text) if now.as_ref() != Some(&text) => {
                    write(&free_name(&target), &text)?;
                    let key = target.file_stem().unwrap_or_default().to_string_lossy();
                    round.double.push(key.into_owned());
                }
                None if untouched => {
                    hive_knowledge::removed(&target, day, "another computer removed it")?;
                    remove(&target)?;
                }
                _ => continue,
            }
            round.came += 1;
        }
    }
    let mut new = Vec::new();
    for path in told {
        let Some(text) = read(&copy.join(path))? else { continue };
        match serde_json::from_str::<Instruction>(&text) {
            Ok(one) => new.push((path, one)),
            Err(_) => round.strange.push(path.to_owned()),
        }
    }
    for root in roots(hive)? {
        let store = Store::new(hive, &root);
        let name = &project_names(&root)[0];
        for (_, one) in new.iter().filter(|(path, _)| path.split('/').nth(1) == Some(name)) {
            round.came += usize::from(store.update(|state| follow(state, one))?);
        }
    }
    Ok(())
}

/// Whether a path in the repository is that of a fact. Anything else there is not Hive's.
fn is_fact(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let [place, folder, file] = parts[..] else { return false };
    let plain = |name: &str| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    PLACES.contains(&place)
        && folder != "history"
        && plain(folder)
        && file.strip_suffix(".md").is_some_and(|key| !key.is_empty() && plain(key))
}

/// Instructions from other computers for a project that is new on this one. Returns how many.
pub fn instructions_for(hive: &Path, store: &Store, root: &Path) -> Result<usize, String> {
    let folder = copy(hive).join(INSTRUCTIONS).join(&project_names(root)[0]);
    let known = store.read()?;
    let mut new = Vec::new();
    for (_, text) in files(&folder, ".json")? {
        // One that only a newer Hive understands waits for the update.
        let Ok(one) = serde_json::from_str::<Instruction>(&text) else { continue };
        // One that was known here and ended here does not come back.
        if one.open && !known.commitments.iter().any(|old| old.text == one.text) {
            new.push(one);
        }
    }
    if !new.is_empty() {
        store.update(|state| new.iter().try_for_each(|one| follow(state, one).map(|_| ())))?;
    }
    Ok(new.len())
}

/// Makes an instruction here the same as elsewhere. True when something changed.
fn follow(state: &mut State, new: &Instruction) -> Result<bool, String> {
    let open = state.binding(None).into_iter().find(|old| old.text == new.text).map(|old| old.id);
    match (open, new.open) {
        (Some(id), false) => state.close(id, Status::Withdrawn).map(|()| true),
        (None, true) => state.commit(&new.text, Scope::Project, new.trigger, None).map(|_| true),
        _ => Ok(false),
    }
}

/// Both sides of an instruction: the one where it ended.
pub(crate) fn closed(ours: &str, theirs: &str) -> String {
    let open = serde_json::from_str(ours).is_ok_and(|one: Instruction| one.open);
    if open { theirs.to_owned() } else { ours.to_owned() }
}

/// A name for the second version of a fact, which is its key as well.
pub(crate) fn free_name(file: &Path) -> PathBuf {
    let key = file.file_stem().unwrap_or_default().to_string_lossy();
    let key: String = key.chars().take(70).collect();
    let name = |number: usize| file.with_file_name(format!("{key}-other-{number}.md"));
    (1..).map(name).find(|file| !file.exists()).unwrap_or_default()
}

/// Every fact under a folder. What they said before stays on its computer.
fn facts(folder: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut found = Vec::new();
    for name in names(folder)? {
        if name != "history" {
            let facts = files(&folder.join(&name), ".md")?;
            let all = facts.into_iter().map(|(file, text)| (Path::new(&name).join(file), text));
            let is_ours = |path: &Path| {
                is_fact(&format!("knowledge/{}", path.to_string_lossy().replace('\\', "/")))
            };
            found.extend(all.filter(|(path, _)| is_ours(path)));
        }
    }
    Ok(found)
}

fn instructions(state: &State) -> Vec<Instruction> {
    let mut all: BTreeMap<&str, Instruction> = BTreeMap::new();
    for one in state.commitments.iter().filter(|one| one.scope == Scope::Project) {
        let open = one.status == Status::Open;
        let (text, trigger) = (one.text.clone(), one.trigger);
        let old = all.entry(&one.text).or_insert(Instruction { text, trigger, open });
        old.open |= open;
    }
    all.into_values().collect()
}

/// The folder of every project that Hive knows.
fn roots(hive: &Path) -> Result<Vec<PathBuf>, String> {
    #[derive(Deserialize)]
    struct Head {
        project: PathBuf,
    }
    let all = hive.join("projects");
    let mut found = Vec::new();
    for name in names(&all)? {
        let folder = all.join(name);
        if let Some(text) = read(&folder.join("state.json"))? {
            let head: Head = serde_json::from_str(&text).map_err(|e| at(&folder, e))?;
            found.push(head.project);
        }
    }
    Ok(found)
}

fn projects(hive: &Path) -> Result<Vec<(Vec<String>, State)>, String> {
    let roots = roots(hive)?.into_iter();
    roots.map(|root| Ok((project_names(&root), Store::new(hive, &root).read()?))).collect()
}

fn place(copy: &Path, project: &str, text: &str) -> PathBuf {
    copy.join(INSTRUCTIONS).join(project).join(format!("{}.json", text_id(text)))
}

fn print(instruction: &Instruction) -> String {
    serde_json::to_string_pretty(instruction).expect("plain text") + "\n"
}

fn names(folder: &Path) -> Result<Vec<String>, String> {
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(folder).map_err(|e| at(folder, e))?.flatten();
    let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    let mut names: Vec<String> =
        folders.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    Ok(names)
}

fn files(folder: &Path, ending: &str) -> Result<Vec<(PathBuf, String)>, String> {
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| at(folder, e))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(ending) && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let text = read(&entry.path())?.unwrap_or_default();
            found.push((PathBuf::from(name), text.replace("\r\n", "\n")));
        }
    }
    found.sort();
    Ok(found)
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    fs::create_dir_all(file.parent().unwrap_or(file)).map_err(|e| at(file, e))?;
    let next = file.with_extension(format!("{}.next", std::process::id()));
    fs::write(&next, text).and_then(|()| fs::rename(&next, file)).map_err(|e| at(file, e))
}

fn remove(path: &Path) -> Result<(), String> {
    let done = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    match done {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(at(path, error)),
        _ => Ok(()),
    }
}
