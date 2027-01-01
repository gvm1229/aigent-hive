use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::protected::is_env;

/// What a program does to the paths it is given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Delete,
    Write,
    /// The last path is written, and the others only read.
    Copy,
    /// The others are gone afterwards.
    Move,
}

const PROGRAMS: [(&str, Act); 24] = [
    ("rm", Act::Delete),
    ("del", Act::Delete),
    ("erase", Act::Delete),
    ("rd", Act::Delete),
    ("rmdir", Act::Delete),
    ("unlink", Act::Delete),
    ("shred", Act::Delete),
    ("remove-item", Act::Delete),
    ("ri", Act::Delete),
    ("tee", Act::Write),
    ("truncate", Act::Write),
    ("dd", Act::Write),
    ("set-content", Act::Write),
    ("add-content", Act::Write),
    ("clear-content", Act::Write),
    ("out-file", Act::Write),
    ("cp", Act::Copy),
    ("copy", Act::Copy),
    ("copy-item", Act::Copy),
    ("mv", Act::Move),
    ("move", Act::Move),
    ("move-item", Act::Move),
    ("ren", Act::Move),
    ("rename-item", Act::Move),
];
/// Words that only start another program.
const WRAPPERS: [&str; 15] = [
    "sudo", "command", "env", "time", "nohup", "exec", "!", "if", "then", "else", "elif", "while",
    "until", "do", "xargs",
];
const SHELLS: [&str; 7] = ["bash", "sh", "zsh", "dash", "cmd", "powershell", "pwsh"];
/// Stand for the home folder and the present one until a path is made of them.
const HOME: char = '\u{1}';
const HERE: char = '\u{2}';

/// What a shell command would destroy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Danger {
    /// It deletes this file, or a folder with it inside.
    Deletes(PathBuf),
    /// It writes to this file.
    Writes(PathBuf),
    /// It names this file, which no agent may see.
    Reads(PathBuf),
    /// It throws away changes that are not committed, in this folder or only in some paths there.
    LosesChanges(PathBuf, Vec<String>),
    /// It deletes files that Git does not know.
    LosesUntracked(PathBuf),
}

/// The files an agent's commands are checked against.
#[derive(Clone, Copy, Debug)]
pub struct Guarded<'a> {
    pub home: &'a Path,
    /// May be changed and not deleted.
    pub kept: &'a [PathBuf],
    /// May not be changed either.
    pub locked: &'a [PathBuf],
    /// May not even be read.
    pub hidden: &'a [PathBuf],
}

/// What a command line run in `folder` would destroy. Whether Git has something to lose at this
/// moment is for `real` to say, and one command that loses nothing does not excuse the next.
pub fn danger(
    line: &str,
    folder: &Path,
    guarded: Guarded,
    real: &dyn Fn(&Danger) -> bool,
) -> Option<Danger> {
    let Guarded { home, kept, locked, hidden } = guarded;
    let full = |folder: &Path, word: &str| full(folder, word, home);
    let mut folder = folder.to_owned();
    let mut outside = Vec::new();
    let (mut saved, mut added) = (false, false);
    for words in commands(line) {
        match words[0].as_str() {
            "(" => outside.push(folder.clone()),
            ")" => folder = outside.pop().unwrap_or(folder),
            _ => {}
        }
        for pair in words.windows(2).filter(|pair| pair[0] == ">" || pair[0] == ">>") {
            if is_one_of(&full(&folder, &pair[1]), &folder, locked) {
                return Some(Danger::Writes(full(&folder, &pair[1])));
            }
        }
        let Some((program, arguments)) = program(&words) else { continue };
        let named = |file: &&PathBuf| words.iter().any(|word| is(&full(&folder, word), file));
        if let Some(file) = hidden.iter().find(named) {
            return Some(Danger::Reads(file.clone()));
        }
        if ["cd", "set-location", "pushd"].contains(&program.as_str()) {
            if let Some(next) = arguments.iter().find(|argument| !argument.starts_with('-')) {
                folder = full(&folder, next);
            }
            continue;
        }
        if SHELLS.contains(&program.as_str()) {
            let line = arguments.iter().position(|word| {
                let word = word.to_lowercase();
                word == "/c"
                    || (word.starts_with("-c") || word.ends_with('c')) && word.starts_with('-')
            });
            if let Some(at) = line
                && let Some(found) = danger(&arguments[at + 1..].join(" "), &folder, guarded, real)
            {
                return Some(found);
            }
            continue;
        }
        if program == "git" {
            let (found, saves) = git(&folder, arguments, guarded);
            let has = |word: &str| arguments.iter().any(|argument| argument == word);
            let commits = has("commit") && !has("--dry-run");
            saved |= saves || (added && commits);
            added |= has("add") && (has("-A") || has("--all") || has("."));
            let hit = found.into_iter().find(|danger| match danger {
                Danger::LosesChanges(..) => !saved && real(danger),
                Danger::LosesUntracked(_) => real(danger),
                _ => true,
            });
            if hit.is_some() {
                return hit;
            }
            continue;
        }
        if program == "find" {
            if let Some(file) = found(&folder, arguments, guarded) {
                return Some(Danger::Deletes(file));
            }
            continue;
        }
        let in_place = ["sed", "perl"].contains(&program.as_str())
            && arguments.iter().any(|word| {
                let letters = word.trim_start_matches('-');
                let letters = letters.split(|c: char| !c.is_ascii_alphabetic()).next();
                word.starts_with("--in-place")
                    || word.starts_with('-')
                        && !word.starts_with("--")
                        && letters.unwrap_or("").contains('i')
            });
        let act = PROGRAMS.iter().find(|(name, _)| *name == program).map(|(_, act)| *act);
        let Some(act) = act.or(in_place.then_some(Act::Write)) else { continue };
        // PowerShell joins paths with commas.
        let paths: Vec<PathBuf> = arguments
            .iter()
            .filter(|word| !word.starts_with('-') && !word.starts_with('>'))
            .flat_map(|word| {
                std::iter::once(word.as_str()).chain(word.split(',').filter(move |p| *p != word))
            })
            .filter(|word| !word.is_empty())
            .map(|word| full(&folder, word.strip_prefix("of=").unwrap_or(word)))
            .collect();
        let Some((last, sources)) = paths.split_last() else { continue };
        let deleted = |path: &PathBuf| {
            let all = kept.iter().chain(locked);
            let named = path.file_name().is_some_and(|name| is_env(&name.to_string_lossy()));
            let known = all.clone().find(|file| covers(path, file) || inside(path, file));
            known.cloned().or_else(|| (named && path.is_file()).then(|| path.clone()))
        };
        let written = |path: &PathBuf| {
            locked.iter().find(|file| is(path, file) || inside(path, file)).cloned()
        };
        // Into a folder, a file keeps its name.
        let arrives = || {
            let names = sources.iter().filter_map(|source| source.file_name());
            names.map(|name| last.join(name)).find_map(|path| written(&path))
        };
        let hit = match act {
            Act::Delete => paths.iter().find_map(deleted).map(Danger::Deletes),
            Act::Write => paths.iter().find_map(written).map(Danger::Writes),
            Act::Copy => written(last).or_else(arrives).map(Danger::Writes),
            Act::Move => {
                // What moves is gone from where it is looked for.
                let gone = sources.iter().find_map(deleted);
                gone.or_else(|| written(last)).or_else(arrives).map(Danger::Writes)
            }
        };
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// The words after every call of `name` in this line.
pub fn calls(line: &str, name: &str) -> Vec<Vec<String>> {
    let all = commands(line);
    let calls = all.iter().filter_map(|words| program(words));
    calls.filter(|(program, _)| program == name).map(|(_, rest)| rest.to_vec()).collect()
}

/// The program that a command runs, and its arguments.
pub(crate) fn program(mut words: &[String]) -> Option<(String, &[String])> {
    while words.first().is_some_and(|word| {
        WRAPPERS.contains(&word.as_str()) || (word.contains('=') && !word.starts_with('-'))
    }) {
        words = &words[1..];
    }
    let (program, arguments) = words.split_first()?;
    Some((name(program), arguments))
}

/// What `find` would delete.
fn found(folder: &Path, arguments: &[String], guarded: Guarded) -> Option<PathBuf> {
    let deletes = arguments.iter().any(|word| word == "-delete")
        || arguments.windows(2).any(|pair| pair[0].starts_with("-exec") && name(&pair[1]) == "rm");
    let start = arguments.first().filter(|word| !word.starts_with('-'));
    let start = full(folder, start.map_or(".", String::as_str), guarded.home);
    let pattern = arguments.windows(2).find(|pair| pair[0] == "-name" || pair[0] == "-iname");
    let named = |file: &&PathBuf| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        pattern.is_none_or(|pair| fits(&pair[1], &name))
    };
    let mut all = guarded.kept.iter().chain(guarded.locked);
    all.find(|file| deletes && covers(&start, file) && named(file)).cloned()
}

/// What a Git command may destroy, and whether it puts the present changes in a safe place.
fn git(folder: &Path, arguments: &[String], guarded: Guarded) -> (Vec<Danger>, bool) {
    let full = |folder: &Path, word: &str| full(folder, word, guarded.home);
    let mut folder = folder.to_owned();
    // Options before the command, such as `-C folder`, take the next word along.
    let mut words = arguments.iter().map(String::as_str);
    let command = loop {
        match words.next() {
            None => return (Vec::new(), false),
            Some("-C") => folder = full(&folder, words.next().unwrap_or(".")),
            Some("-c" | "--git-dir" | "--work-tree") => {
                words.next();
            }
            Some(word) if word.starts_with('-') => {}
            Some(word) => break word,
        }
    };
    let rest: Vec<&str> = words.collect();
    let short = |letter: char| {
        rest.iter().any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains(letter))
    };
    let flag = |long: &str, letter: char| rest.contains(&long) || short(letter);
    let paths: Vec<&str> = rest.iter().copied().filter(|word| !word.starts_with('-')).collect();
    let under = |file: &&PathBuf| paths.iter().any(|path| covers(&full(&folder, path), file));
    let locked = || guarded.locked.iter().find(under).cloned();
    let mut dangers = Vec::new();
    match command {
        "reset" if rest.contains(&"--hard") => {
            dangers.push(Danger::LosesChanges(folder, Vec::new()));
        }
        "checkout" | "switch" if flag("--force", 'f') || rest.contains(&"--discard-changes") => {
            dangers.push(Danger::LosesChanges(folder, Vec::new()));
        }
        "checkout" | "restore" => {
            if command == "restore" && flag("--staged", 'S') && !flag("--worktree", 'W') {
                return (dangers, false);
            }
            let named = |file: &&PathBuf| paths.iter().any(|path| is(&full(&folder, path), file));
            dangers.extend(guarded.locked.iter().find(named).cloned().map(Danger::Writes));
            // One file by name is a choice. A folder or a pattern takes along what nobody saw.
            let wide = |path: &&str| {
                [".", ":/"].contains(path) || path.contains('*') || full(&folder, path).is_dir()
            };
            let wide: Vec<String> = paths.iter().copied().filter(wide).map(str::to_owned).collect();
            if !wide.is_empty() {
                dangers.push(Danger::LosesChanges(folder, wide));
            }
        }
        "rm" if !rest.contains(&"--cached") => {
            dangers.extend(
                guarded.kept.iter().find(under).cloned().or_else(locked).map(Danger::Deletes),
            );
        }
        "mv" => dangers.extend(locked().map(Danger::Writes)),
        "clean" if flag("--force", 'f') && !flag("--dry-run", 'n') => {
            // Files with keys are ignored by Git, and only these letters delete ignored ones.
            if short('x') || short('X') {
                let mut all = guarded.kept.iter().chain(guarded.locked);
                let hit = all.find(|file| match paths.is_empty() {
                    true => covers(&folder, file),
                    false => under(file),
                });
                dangers.extend(hit.cloned().map(Danger::Deletes));
            }
            if !short('X') {
                dangers.push(Danger::LosesUntracked(folder));
            }
        }
        "worktree" if paths.first() == Some(&"remove") && flag("--force", 'f') => {
            if let Some(path) = paths.get(1) {
                dangers.push(Danger::LosesChanges(full(&folder, path), Vec::new()));
            }
        }
        // Only these put every change in a safe place.
        "stash" => return (dangers, paths.is_empty() || paths == ["push"] || paths == ["save"]),
        "commit" => {
            let all = flag("--all", 'a') && !rest.contains(&"--dry-run");
            return (dangers, all);
        }
        _ => {}
    }
    (dangers, false)
}

/// Splits a line into commands and these into words. Quotes hold a word together, and what is
/// inside them is never a command. A parenthesis is a command of its own.
pub(crate) fn commands(line: &str) -> Vec<Vec<String>> {
    let mut line = without_documents(line);
    for (names, sign) in [
        (&["${HOME}", "$HOME", "$env:USERPROFILE", "$env:HOME", "%USERPROFILE%"][..], HOME),
        (&["${PWD}", "$PWD"][..], HERE),
    ] {
        for name in names {
            line = line.replace(name, &sign.to_string());
        }
    }
    let mut found = vec![Vec::new()];
    let mut word = String::new();
    let mut quote = None;
    let mut quoted = false;
    let mut before = ' ';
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
            // `>|` writes even where the shell would refuse to.
            (None, '|') if before == '>' => {}
            (None, '|' | ';' | '\n' | '&' | '(' | ')' | '{' | '}') => {
                end(&mut word, &mut quoted, &mut found);
                if matches!(c, '(' | ')') {
                    found.push(vec![c.to_string()]);
                }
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
        before = c;
    }
    end(&mut word, &mut quoted, &mut found);
    found.retain(|words| !words.is_empty());
    found
}

/// The line without the texts that `<<WORD` feeds to a command. They are no commands.
fn without_documents(line: &str) -> String {
    let mut kept = Vec::new();
    let mut ends: Option<String> = None;
    for one in line.split('\n') {
        if let Some(end) = &ends {
            if one.trim() == end {
                ends = None;
            }
            continue;
        }
        kept.push(one);
        let word = one.split_once("<<").map(|(_, rest)| {
            let rest = rest.trim_start_matches(['-', ' ']).trim_start_matches(['"', '\'']);
            rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<String>()
        });
        ends = word.filter(|word| !word.is_empty());
    }
    kept.join("\n")
}

fn name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name)
}

/// The path a word means, seen from `folder`. Steps up are taken without looking at the disk.
fn full(folder: &Path, word: &str, home: &Path) -> PathBuf {
    let (start, rest) = match word.chars().next() {
        Some('~') if word.len() == 1 || word[1..].starts_with(['/', '\\']) => (home, &word[1..]),
        Some(HOME) => (home, &word[1..]),
        Some(HERE) => (folder, &word[1..]),
        _ => (folder, word),
    };
    let rest = if rest.len() < word.len() { rest.trim_start_matches(['/', '\\']) } else { rest };
    let mut path = PathBuf::new();
    for part in start.join(drive(rest)).components() {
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
    let path = full(folder, &path.to_string_lossy(), folder);
    files.iter().any(|file| inside(&path, file))
}

/// Whether `path` is `file`, or lies in it when it is a folder.
fn inside(path: &Path, file: &Path) -> bool {
    let (path, file) = (plain(path), plain(file));
    path.strip_prefix(&file).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether `path` is the file, also as a pattern.
fn is(path: &Path, file: &Path) -> bool {
    path.components().count() == file.components().count() && covers(path, file)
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
