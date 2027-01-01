use std::fs;
use std::path::{Component, Path, PathBuf};

/// Programs that delete what they are given.
const DELETE: [&str; 9] =
    ["rm", "del", "erase", "rd", "rmdir", "unlink", "shred", "remove-item", "ri"];
/// Programs that write to what they are given.
const WRITE: [&str; 15] = [
    "mv",
    "cp",
    "tee",
    "truncate",
    "dd",
    "move",
    "copy",
    "ren",
    "set-content",
    "add-content",
    "clear-content",
    "out-file",
    "move-item",
    "copy-item",
    "rename-item",
];
/// Words that only start another program.
const WRAPPERS: [&str; 6] = ["sudo", "command", "env", "time", "nohup", "&"];

/// What a shell command would destroy.
#[derive(Debug, PartialEq, Eq)]
pub enum Danger {
    /// It deletes this file, or a folder with it inside.
    Deletes(PathBuf),
    /// It writes to this file.
    Writes(PathBuf),
    /// It throws away changes that are not committed.
    LosesChanges(PathBuf),
    /// It deletes files that Git does not know.
    LosesUntracked(PathBuf),
}

/// What a command line run in `folder` would do to these files. `kept` may be changed and not
/// deleted, `locked` may not be changed either.
pub fn danger(line: &str, folder: &Path, kept: &[PathBuf], locked: &[PathBuf]) -> Option<Danger> {
    let mut folder = folder.to_owned();
    for words in commands(line) {
        let mut words: &[String] = &words;
        while words.first().is_some_and(|word| {
            WRAPPERS.contains(&word.as_str()) || (word.contains('=') && !word.starts_with('-'))
        }) {
            words = &words[1..];
        }
        let Some((program, arguments)) = words.split_first() else { continue };
        let program = name(program);
        if ["cd", "set-location", "pushd"].contains(&program.as_str()) {
            if let Some(next) = arguments.iter().find(|argument| !argument.starts_with('-')) {
                folder = full(&folder, next);
            }
            continue;
        }
        if program == "git" {
            if let Some(danger) = git(&folder, arguments) {
                return Some(danger);
            }
            continue;
        }
        let paths = || {
            let plain = |word: &&String| !word.starts_with('-') && *word != ">" && *word != ">>";
            arguments.iter().filter(plain).map(|word| full(&folder, word))
        };
        if DELETE.contains(&program.as_str()) {
            let hit = |file: &&PathBuf| {
                paths().any(|path| {
                    covers(&path, file) || is_one_of(&path, &folder, std::slice::from_ref(*file))
                })
            };
            if let Some(file) = kept.iter().chain(locked).find(hit) {
                return Some(Danger::Deletes(file.clone()));
            }
        }
        let in_place = ["sed", "perl"].contains(&program.as_str())
            && arguments.iter().any(|argument| argument.starts_with("-i"));
        if WRITE.contains(&program.as_str()) || in_place {
            let hit = |file: &&PathBuf| paths().any(|path| covers(&path, file));
            if let Some(file) = locked.iter().find(hit) {
                return Some(Danger::Writes(file.clone()));
            }
        }
        for pair in arguments.windows(2).filter(|pair| pair[0] == ">" || pair[0] == ">>") {
            let target = full(&folder, &pair[1]);
            if let Some(file) = locked.iter().find(|file| same(&target, file)) {
                return Some(Danger::Writes(file.clone()));
            }
        }
    }
    None
}

fn git(folder: &Path, arguments: &[String]) -> Option<Danger> {
    let mut folder = folder.to_owned();
    // Options before the command, such as `-C folder`, take the next word along.
    let mut words = arguments.iter().map(String::as_str);
    let command = loop {
        match words.next()? {
            "-C" => folder = full(&folder, words.next()?),
            "-c" | "--git-dir" | "--work-tree" => {
                words.next();
            }
            word if word.starts_with('-') => {}
            word => break word,
        }
    };
    let rest: Vec<&str> = words.collect();
    let flag = |long: &str, short: char| {
        rest.iter().any(|word| {
            *word == long
                || (word.starts_with('-') && !word.starts_with("--") && word.contains(short))
        })
    };
    let everything = rest.iter().any(|word| [".", "./", ":/", "*"].contains(word));
    match command {
        "reset" if rest.contains(&"--hard") => Some(Danger::LosesChanges(folder)),
        "checkout" | "switch" if flag("--force", 'f') || rest.contains(&"--discard-changes") => {
            Some(Danger::LosesChanges(folder))
        }
        "checkout" if everything => Some(Danger::LosesChanges(folder)),
        "restore" if everything && (!flag("--staged", 'S') || flag("--worktree", 'W')) => {
            Some(Danger::LosesChanges(folder))
        }
        "clean" if flag("--force", 'f') && !flag("--dry-run", 'n') => {
            Some(Danger::LosesUntracked(folder))
        }
        _ => None,
    }
}

/// Splits a line into commands and these into words. Quotes hold a word together, and what is
/// inside them is never a command.
fn commands(line: &str) -> Vec<Vec<String>> {
    let mut found = vec![Vec::new()];
    let mut word = String::new();
    let mut quote = None;
    let mut quoted = false;
    let end = |word: &mut String, quoted: &mut bool, found: &mut Vec<Vec<String>>| {
        if !word.is_empty() || *quoted {
            found.last_mut().expect("never empty").push(std::mem::take(word));
        }
        *quoted = false;
    };
    for c in line.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                quoted = true;
            }
            (None, '|' | ';' | '\n' | '&' | '(' | ')' | '{' | '}') => {
                end(&mut word, &mut quoted, &mut found);
                found.push(Vec::new());
            }
            (None, '>') => {
                end(&mut word, &mut quoted, &mut found);
                let words = found.last_mut().expect("never empty");
                if words.last().is_some_and(|last| last == ">") {
                    words.pop();
                    words.push(">>".to_owned());
                } else {
                    words.push(">".to_owned());
                }
            }
            (None, c) if c.is_whitespace() => end(&mut word, &mut quoted, &mut found),
            (None, c) => word.push(c),
        }
    }
    end(&mut word, &mut quoted, &mut found);
    found.retain(|words| !words.is_empty());
    found
}

fn name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name)
}

/// The path a word means, seen from `folder`. Steps up are taken without looking at the disk.
fn full(folder: &Path, word: &str) -> PathBuf {
    let word = drive(word);
    let mut path = PathBuf::new();
    for part in folder.join(word).components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            part => path.push(part),
        }
    }
    path
}

/// Git Bash writes `/c/Users` for `C:\Users`.
fn drive(word: &str) -> String {
    let mut letters = word.chars();
    match (letters.next(), letters.next(), letters.next()) {
        (Some('/'), Some(drive), Some('/')) if cfg!(windows) && drive.is_ascii_alphabetic() => {
            format!("{drive}:/{}", &word[3..])
        }
        _ => word.to_owned(),
    }
}

/// Whether deleting `path` deletes `file`: it is the file, a folder above it, or a pattern.
fn covers(path: &Path, file: &Path) -> bool {
    let (path, file) = (plain(path), plain(file));
    let (path, file): (Vec<&str>, Vec<&str>) =
        (path.split('/').collect(), file.split('/').collect());
    path.len() <= file.len() && path.iter().zip(&file).all(|(pattern, part)| fits(pattern, part))
}

/// Whether `path`, seen from `folder`, is one of these files or inside one of them.
pub fn is_one_of(path: &Path, folder: &Path, files: &[PathBuf]) -> bool {
    let path = plain(&full(folder, &path.to_string_lossy()));
    files.iter().map(|file| plain(file)).any(|file| {
        path.strip_prefix(&file).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn same(path: &Path, file: &Path) -> bool {
    plain(path) == plain(file)
}

/// The path behind links and short names of Windows, as far as it exists.
fn real(path: &Path) -> PathBuf {
    for known in path.ancestors() {
        if let (Ok(found), Ok(rest)) = (fs::canonicalize(known), path.strip_prefix(known)) {
            return found.join(rest);
        }
    }
    path.to_owned()
}

/// One spelling for every way to write a path.
fn plain(path: &Path) -> String {
    let path = real(path);
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text).trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) { text.to_lowercase() } else { text.to_owned() }
}

/// Whether a name fits a pattern with `*`.
fn fits(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let Some(last) = parts.next_back() else { return rest.is_empty() };
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}
