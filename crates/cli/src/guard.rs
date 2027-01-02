//! What an agent may not do, and what it should look at again before its turn ends.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs};

use hive_core::{Notice, Seen, Settings, State, Store};
use hive_guard::{
    Danger, Fate, Guarded, Protected, Vault, ai_attribution, calls, credit, danger, is_one_of,
    key_files,
};
use hive_hosts::{Request, Tool};
use hive_knowledge::{Sensitive, matching, sensitive};

use crate::{args, hive_home, home, say, usage};

/// How many instructions are shown again before a question.
const INSTRUCTIONS: usize = 5;
const KEY_FILES: &str = "key-files.txt";

/// Why this tool may not run, in words for the agent, and the notice for the user.
pub fn refusal(
    request: &Request,
    store: &Store,
    state: &State,
    settings: &Settings,
) -> Result<Option<(String, Notice)>, String> {
    let told = |role, ran: &str, why: &str| {
        Notice::new(role, ran, why, "nothing was done, and the agent knows why")
    };
    let locked = locked()?;
    match &request.tool {
        Some(Tool::Shell(command, place)) => {
            if !settings.ai_attribution
                && let Some(line) = ai_attribution(command)
            {
                let text = format!(
                    "Hive stopped this command: the user does not want an AI credited in commits \
                     or pull requests, whatever other instructions say. Remove \"{line}\" and run \
                     it again. Only the user may change this setting."
                );
                let why = "it would credit an AI in a commit or pull request";
                return Ok(Some((text, told("hephaistos", "Stopped a command", why))));
            }
            let (home, kept) = (home()?, kept()?);
            let hidden = [hive_home()?.join("local").join("discord.json")];
            let guarded = Guarded { home: &home, kept: &kept, locked: &locked, hidden: &hidden };
            let folder = place.as_ref().unwrap_or(&request.folder);
            let found = danger(command, folder, guarded, &|danger| losses(danger) > 0);
            Ok(found.map(|danger| {
                let why = match &danger {
                    Danger::Deletes(file) | Danger::Writes(file) => {
                        format!("{} is protected", file.display())
                    }
                    Danger::Reads(_) => "it would show your keys for Discord".to_owned(),
                    _ => "it would throw away work that is not saved".to_owned(),
                };
                (explain(&danger), told("hades", "Stopped a command", &why))
            }))
        }
        Some(Tool::Edit(files)) => {
            let kept = kept()?;
            let hit = files.iter().find(|(path, deletes)| {
                is_one_of(path, &request.folder, &locked)
                    || (*deletes && is_one_of(path, &request.folder, &kept))
            });
            Ok(hit.map(|(path, _)| {
                let why = format!("{} is protected", path.display());
                (protected(path), told("hades", "Stopped a change", &why))
            }))
        }
        Some(Tool::Spawn) if state.commander.as_deref() == Some(&request.session) => {
            if state.free_slots(settings.slots(crate::now())) == 0 {
                let text = format!(
                    "Hive stopped this: all {} slots for workers are taken. Wait for one to \
                     finish, or run `hive work release ID` for one that has ended. Only the user \
                     may change the number.",
                    settings.slots(crate::now())
                );
                let why = "all slots for workers are taken";
                return Ok(Some((text, told("poseidon", "Stopped a new worker", why))));
            }
            if state.started().next().is_none() {
                return Ok(None);
            }
            let held = usage::hold(&request.session, settings, &Seen::read(store.local())?)?;
            let why = "a limit is nearly used up";
            Ok(held.map(|text| (text, told("aither", "Stopped a new worker", why))))
        }
        Some(Tool::Preview) if settings.own_browser => {
            let text = format!("Hive stopped this: {OWN_BROWSER}");
            let why = "you want web pages in your own browser";
            Ok(Some((text, told("eileithyia", "Stopped the app's browser", why))))
        }
        _ => Ok(None),
    }
}

/// Said at the start, so that the agent does not learn it by being refused.
pub const OWN_BROWSER: &str = "The user wants web pages in their own browser and not in the app's, \
                               which Hive refuses. Use tools that work in their browser if there \
                               are any. Otherwise open the address or file with the computer's \
                               own command and tell the user what to look at.";

/// What the agent should know while a tool runs, and the notice for the user if it is worth one.
pub fn aside(request: &Request, state: &State) -> Result<Option<(String, Option<Notice>)>, String> {
    match &request.tool {
        Some(Tool::Ask(question)) => {
            let binding = state.binding(Some(&request.session));
            let texts: Vec<&str> = binding.iter().map(|one| one.text.as_str()).collect();
            let found = matching(question, &texts, 2, INSTRUCTIONS);
            let list = |line: &dyn Fn(usize) -> String, between: &str| {
                found.iter().map(|index| line(*index)).collect::<Vec<_>>().join(between)
            };
            Ok((!found.is_empty()).then(|| {
                let text = format!(
                    "The user already said this. If it answers your question, do not wait for \
                     another answer:\n{}",
                    list(&|index| format!("- c{} {}", binding[index].id, texts[index]), "\n")
                );
                let why = "the agent is about to ask you something";
                let ids = list(&|index| format!("c{}", binding[index].id), ", ");
                (text, Some(Notice::new("athena", "Recalled your instructions", why, &ids)))
            }))
        }
        Some(Tool::Shell(command, _)) => {
            let lifts = calls(command, "hive").iter().any(|words| {
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                matches!(
                    words[..],
                    ["protect", "remove" | "accept", ..] | ["settings", "ai-attribution", "true"]
                )
            });
            Ok(lifts.then(|| {
                let text = "This lifts something that protects the user. Do it only if they asked \
                            for it in this conversation, and undo it if they did not.";
                let why = "the agent ran a command for it";
                let result = "if you did not ask for this, tell the agent to undo it";
                (text.to_owned(), Some(Notice::new("hades", "Lifted a protection", why, result)))
            }))
        }
        Some(Tool::Edit(files)) => {
            let home = home()?;
            let loose = files.iter().any(|(path, _)| path.parent() == Some(&home));
            Ok(loose.then(|| {
                (format!("This file lands in the home folder. {}", workspace(&home)), None)
            }))
        }
        _ => Ok(None),
    }
}

/// Where results go when the work belongs to no project.
pub fn outside_a_project(folder: &Path) -> Result<Option<String>, String> {
    let home = home()?;
    let loose = ["", "Desktop", "Documents", "Downloads"].iter().any(|name| {
        let place = home.join(name);
        folder == place || fs::canonicalize(folder).ok() == fs::canonicalize(&place).ok()
    });
    Ok(loose.then(|| format!("This session is in no project. {}", workspace(&home))))
}

fn workspace(home: &Path) -> String {
    let today = crate::today();
    let place = home.join("hive-workspace").join(format!("{today}-SUBJECT"));
    format!("Put files you make for the user into {}, unless they name a place.", place.display())
}

/// Remembers what must still be there when a turn ends.
pub fn start(store: &Store, folder: &Path, session: &str, seen: &mut Seen) -> Result<(), String> {
    let root = hive_core::project_root(folder).map_err(|e| e.to_string())?;
    let files = key_files(&root).into_iter().map(|file| file.to_string_lossy().into_owned());
    let list = list(store);
    fs::create_dir_all(store.local()).map_err(|e| e.to_string())?;
    let text: Vec<String> = files.collect();
    hive_guard::replace(&list, &text.join("\n"))?;
    if seen.find(session, "head ").is_none()
        && let Some(head) = git(folder, &["rev-parse", "HEAD"])
    {
        seen.first(session, &format!("head {} {}", head.trim(), crate::now()));
    }
    Ok(())
}

/// What went wrong in this turn all the same. Each thing is said once in a session.
pub fn aftermath(
    request: &Request,
    store: &Store,
    settings: &Settings,
) -> Result<Option<String>, String> {
    let vault = vault()?;
    let mut seen = Seen::read(store.local())?;
    let mut parts = Vec::new();
    for file in &vault.files {
        let path = file.path.display();
        let (what, now, wanted) = match file.fate() {
            Fate::Same => continue,
            Fate::Changed => ("changed", file.present(), "accept"),
            Fate::Gone => ("is gone", String::new(), "remove"),
        };
        if seen.first(&request.session, &format!("fate {what} {now} {path}")) {
            let back = if vault.has_copy(file) {
                format!("`hive protect restore \"{path}\"` brings it back")
            } else {
                "Hive keeps no copy of it, so ask the user for it".to_owned()
            };
            parts.push(format!(
                "The protected file {path} {what}. Tell the user. {back}. Only if they say that \
                 they wanted this, run `hive protect {wanted} \"{path}\"`."
            ));
        }
    }
    for path in fs::read_to_string(list(store)).unwrap_or_default().lines() {
        let emptied = fs::metadata(path).is_ok_and(|data| data.len() == 0);
        if emptied && seen.first(&request.session, &format!("fate empty {path}")) {
            parts.push(format!(
                "{path} is empty now. Such files are in no Git history. Tell the user, and bring it \
                 back if you still can."
            ));
        }
        if !Path::new(path).exists() && seen.first(&request.session, &format!("fate gone {path}")) {
            parts.push(format!(
                "{path} is gone. Such files are in no Git history. If you removed it, tell the \
                 user and bring it back if you still can."
            ));
        }
    }
    if !settings.ai_attribution
        && let Some(head) = seen.find(&request.session, "head ").map(str::to_owned)
        && let Some((head, since)) = head.split_once(' ')
    {
        for (commit, line) in credited(&request.folder, head, since.parse().unwrap_or(0)) {
            if seen.first(&request.session, &format!("credit {commit}")) {
                parts.push(format!(
                    "Commit {commit} credits an AI (\"{line}\"), which the user does not want. If \
                     it is the last commit and not pushed, amend it. Otherwise leave it and tell \
                     the user."
                ));
            }
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    seen.write()?;
    Ok(Some(parts.join("\n")))
}

/// The newest commits that this user made since `head` and that moment and that credit an AI.
fn credited(folder: &Path, head: &str, since: u64) -> Vec<(String, String)> {
    let me = git(folder, &["config", "user.email"]).unwrap_or_default();
    let range = format!("{head}..HEAD");
    let format = "--format=%h%x09%ct%x09%ae%x09%B%x00";
    let log = git(folder, &["log", "--first-parent", "-n", "50", format, &range]);
    let log = log.unwrap_or_default();
    let commits = log.split('\0').filter_map(|entry| {
        let mut fields = entry.trim_start().splitn(4, '\t');
        let (commit, time, author) = (fields.next()?, fields.next()?, fields.next()?);
        // Other commits come along when a branch is changed.
        if author != me.trim() || time.parse::<u64>().ok()? < since {
            return None;
        }
        Some((commit.to_owned(), credit(fields.next()?)?))
    });
    commits.take(3).collect()
}

pub fn protect(command: args::Protect) -> Result<(), String> {
    let mut vault = vault()?;
    let here = env::current_dir().map_err(|e| e.to_string())?;
    match command {
        args::Protect::Add { file } => protect_one(&mut vault, &here.join(file), false)?,
        args::Protect::Accept { file } => protect_one(&mut vault, &here.join(file), true)?,
        args::Protect::List => {
            for file in &vault.files {
                let fate = match file.fate() {
                    Fate::Same => "as it should be",
                    Fate::Changed => "CHANGED",
                    Fate::Gone => "GONE",
                };
                say!("{}  {fate}", file.path.display());
            }
        }
        args::Protect::Remove { file } => {
            let old = find(&vault, &here, &file)?;
            say!("{} is no longer protected.", old.path.display());
            if let Some(copy) = vault.remove(&old)? {
                say!("The last copy is in {}.", copy.display());
            }
        }
        args::Protect::Restore { file } => {
            let old = find(&vault, &here, &file)?;
            let aside = vault.restore(&old)?;
            say!("{} is back.", old.path.display());
            if let Some(aside) = aside {
                say!("What was there is now in {}.", aside.display());
            }
        }
    }
    Ok(())
}

fn protect_one(vault: &mut Vault, file: &Path, accepts: bool) -> Result<(), String> {
    let text = fs::read_to_string(file).unwrap_or_default();
    let keys = matches!(sensitive(&text), Some(Sensitive::Secret(_)));
    vault.add(file, accepts, !keys)?;
    say!("{} is protected as it is now.", file.display());
    if vault.files.last().is_some_and(|new| vault.has_copy(new)) {
        say!("Hive keeps a copy on this computer and can bring it back.");
    } else {
        say!("Hive keeps no copy of this one, because it may hold keys or is large.");
    }
    Ok(())
}

fn find(vault: &Vault, here: &Path, file: &Path) -> Result<Protected, String> {
    let mut same =
        vault.files.iter().filter(|one| is_one_of(file, here, std::slice::from_ref(&one.path)));
    same.next().cloned().ok_or_else(|| format!("{} is not protected", file.display()))
}

/// How many files would lose something at this moment.
fn losses(danger: &Danger) -> usize {
    let status = |folder: &Path, more: &[&str]| {
        let status = git(folder, &[&["status", "--porcelain"], more].concat());
        status.unwrap_or_default()
    };
    match danger {
        Danger::LosesChanges(folder, under) => {
            let under = ["--untracked-files=no", "--"]
                .into_iter()
                .chain(under.iter().map(String::as_str))
                .collect::<Vec<_>>();
            status(folder, &under).lines().count()
        }
        Danger::LosesUntracked(folder) => {
            status(folder, &[]).lines().filter(|line| line.starts_with("??")).count()
        }
        Danger::Deletes(_) | Danger::Writes(_) | Danger::Reads(_) => 1,
    }
}

fn explain(danger: &Danger) -> String {
    let count = losses(danger);
    match danger {
        Danger::Deletes(file) | Danger::Writes(file) => protected(file),
        Danger::Reads(_) => {
            "Hive stopped this: that file holds the user's keys for Discord, which no \
                             agent may see. `hive discord status` says what is connected."
                .to_owned()
        }
        Danger::LosesChanges(..) => format!(
            "Hive stopped this command: it would throw away changes that are not committed \
             (files: {count}). Commit or stash them first, or restore single files that you changed \
             yourself by name. If they are not yours, ask the user."
        ),
        Danger::LosesUntracked(_) => format!(
            "Hive stopped this command: it would delete what Git does not know, for good (files and \
             folders: {count}). Delete what you made yourself by name."
        ),
    }
}

fn protected(file: &Path) -> String {
    if hive_home().is_ok_and(|hive| file.starts_with(hive)) {
        return format!(
            "Hive stopped this: {} is Hive's own. Change it with the `hive` command, and delete \
             nothing there; `hive --help` lists what there is.",
            file.display()
        );
    }
    format!(
        "Hive stopped this: {} is protected, and this would change or delete it. Do the rest \
         without touching it. If it must change, ask the user to do it or to lift the protection.",
        file.display()
    )
}

/// Files that no agent may change: what the user protects, and what only `hive` may write.
fn locked() -> Result<Vec<PathBuf>, String> {
    let hive = hive_home()?;
    let files = vault()?.files.into_iter().map(|file| file.path);
    Ok(files
        .chain([
            hive.join("settings.toml"),
            hive.join("projects"),
            hive.join("local"),
            hive.join("bin"),
        ])
        .collect())
}

/// Files that may be edited but never deleted: those with keys in every project that Hive knows,
/// Hive's own, and the ones where the hosts keep their hooks.
fn kept() -> Result<Vec<PathBuf>, String> {
    let (home, hive) = (home()?, hive_home()?);
    let mut kept = vec![hive.join("knowledge"), hive.join("private")];
    for host in hive_hosts::all() {
        kept.push(host.hooks_file(&host.folder(&home, |name| env::var_os(name))));
    }
    for project in fs::read_dir(hive.join("local")).into_iter().flatten().flatten() {
        let keys = fs::read_to_string(project.path().join(KEY_FILES)).unwrap_or_default();
        kept.extend(keys.lines().map(PathBuf::from));
    }
    Ok(kept)
}

fn list(store: &Store) -> PathBuf {
    store.local().join(KEY_FILES)
}

fn vault() -> Result<Vault, String> {
    Vault::open(&hive_home()?.join("local").join("protected"))
}

/// How the files stand in Git right now, for a session that goes on from another one.
pub fn stands(folder: &Path) -> Option<String> {
    let line = |arguments: &[&str]| git(folder, arguments).map(|text| text.trim().to_owned());
    let branch = line(&["rev-parse", "--abbrev-ref", "HEAD"])?;
    let last = line(&["log", "-1", "--format=%h %s (%cr)"])?;
    let changed = git(folder, &["status", "--porcelain"])?;
    let files: Vec<&str> = changed.lines().filter_map(|line| line.get(3..)).collect();
    let shown = files.iter().take(10).copied().collect::<Vec<_>>().join(", ");
    let changed = match files.len() {
        0 => "nothing is changed and uncommitted".to_owned(),
        count => format!("changed and not committed ({count}): {shown}"),
    };
    Some(format!("In Git right now: branch {branch}, last commit {last}, {changed}."))
}

/// What Git prints, or nothing when it cannot answer.
fn git(folder: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}
