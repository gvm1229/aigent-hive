//! The program that the hooks call, and newer versions of it.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{Computer, files};

const DAY: u64 = 24 * 60 * 60;
/// Beside the program of the hooks.
const VERSION_FILE: &str = "version.txt";

/// Runs npm with these arguments and returns what it prints.
pub type Npm<'a> = &'a dyn Fn(&[&str]) -> Result<String, String>;

impl Computer<'_> {
    /// Where the hooks find Hive. npm keeps the program in a folder that changes with the version
    /// of Node, so the hooks use a copy of their own.
    pub(crate) fn hook_program(&self) -> PathBuf {
        self.hive.join("bin").join(if self.windows { "hive.exe" } else { "hive" })
    }

    fn newest(&self) -> PathBuf {
        self.hive.join("local").join("newest.txt")
    }
}

/// Copies the running program to where the hooks look for it.
pub(crate) fn place_program(computer: &Computer) -> Result<(), String> {
    let target = computer.hook_program();
    if target == computer.program || same(computer)? {
        return Ok(());
    }
    let next = target.with_extension("next");
    files::make(target.parent().unwrap_or(&computer.hive))?;
    fs::copy(&computer.program, &next).map_err(|e| files::at(&next, e))?;
    set_aside(&target)?;
    fs::rename(&next, &target).map_err(|e| files::at(&target, e))?;
    files::write(&target.with_file_name(VERSION_FILE), env!("CARGO_PKG_VERSION"))
}

/// Whether the hooks run the same program as this one.
pub(crate) fn same(computer: &Computer) -> Result<bool, String> {
    let target = computer.hook_program();
    if target == computer.program {
        return Ok(true);
    }
    let size = |path: &Path| fs::metadata(path).map(|data| data.len()).ok();
    if size(&target).is_none() || size(&target) != size(&computer.program) {
        return Ok(false);
    }
    let read = |path: &Path| fs::read(path).map_err(|e| files::at(path, e));
    Ok(read(&target)? == read(&computer.program)?)
}

/// Whether the hooks run an older program than this one. Quick enough for every command.
pub fn behind(computer: &Computer) -> bool {
    let file = computer.hook_program().with_file_name(VERSION_FILE);
    let theirs = files::read(&file).unwrap_or_default();
    !theirs.is_empty() && is_newer(env!("CARGO_PKG_VERSION"), &theirs)
}

pub(crate) fn remove_program(computer: &Computer) -> Result<(), String> {
    let version = computer.hook_program().with_file_name(VERSION_FILE);
    if version.exists() {
        fs::remove_file(&version).map_err(|e| files::at(&version, e))?;
    }
    set_aside(&computer.hook_program())?;
    sweep(computer);
    Ok(())
}

/// Windows does not replace or delete a program while it runs, but lets it be renamed.
fn set_aside(program: &Path) -> Result<(), String> {
    if !program.exists() {
        return Ok(());
    }
    let name = |number: usize| program.with_extension(format!("old-{number}"));
    let free = (1..).map(name).find(|name| !name.exists()).unwrap_or_default();
    fs::rename(program, &free).map_err(|e| files::at(program, e))
}

/// Deletes programs that were set aside, here and by npm. One that still runs stays until later.
pub fn sweep(computer: &Computer) {
    let in_folder = |folder: &Path, start: &str| {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let old = entries.filter(|e| e.file_name().to_string_lossy().starts_with(start));
        old.map(|entry| entry.path()).collect::<Vec<_>>()
    };
    for old in in_folder(&computer.hive.join("bin"), "hive.old-") {
        let _ = fs::remove_file(old);
    }
    for page in in_folder(&computer.hive.join("local").join("screen"), "") {
        let age = fs::metadata(&page).and_then(|data| data.modified()).map(|time| time.elapsed());
        if age.is_ok_and(|age| age.is_ok_and(|age| age.as_secs() > 7 * DAY)) {
            let _ = fs::remove_file(page);
        }
    }
    if let Some(modules) = modules(&computer.program) {
        for old in in_folder(&modules, ".aigent-hive-") {
            let _ = fs::remove_dir_all(old);
        }
    }
}

/// The folder in which npm put Hive.
fn modules(program: &Path) -> Option<PathBuf> {
    let all = program.ancestors().filter(|path| path.ends_with("node_modules"));
    all.filter(|path| path.join("aigent-hive").is_dir()).last().map(Path::to_owned)
}

/// The newest version for someone who has `version`: test versions stay on test versions.
fn newest(version: &str, npm: Npm) -> Result<String, String> {
    let text = npm(&["view", "aigent-hive", "dist-tags", "--json"])?;
    let tags: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = |name: &str| tags[name].as_str().map(str::to_owned);
    let stable = tag("latest").ok_or("npm names no version of Hive")?;
    let test = tag("test").filter(|_| version.contains('-'));
    Ok(test.filter(|test| is_newer(test, &stable)).unwrap_or(stable))
}

/// Installs `version`. Returns the new program, which still has to run `install`.
pub fn update(computer: &Computer, version: &str, npm: Npm) -> Result<PathBuf, String> {
    let own = || "update Hive with the tool you installed it with, then run `hive install`";
    let root = npm(&["root", "-g"])?;
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if !real(&computer.program).starts_with(real(Path::new(root.trim()))) {
        return Err(own().to_owned());
    }
    crate::backup(computer)?;
    npm(&["install", "-g", &format!("aigent-hive@{version}")])?;
    Ok(computer.program.clone())
}

/// Whether a day has passed since Hive last asked for a newer version.
pub fn check_due(computer: &Computer) -> bool {
    let last = files::read(&computer.newest()).unwrap_or_default();
    let last = last.lines().nth(1).and_then(|line| line.parse::<u64>().ok()).unwrap_or(0);
    computer.now.saturating_sub(last) >= DAY
}

/// Asks for the newest version and keeps the answer. Without a network it tries again in a day.
pub fn check(computer: &Computer, version: &str, npm: Npm) -> Result<(), String> {
    let found = newest(version, npm);
    let known = found.as_deref().unwrap_or(version);
    files::write(&computer.newest(), format!("{known}\n{}\n", computer.now))?;
    found.map(|_| ())
}

/// The newer version that the last check found, if there is one.
pub fn news(computer: &Computer, version: &str) -> Option<String> {
    let text = files::read(&computer.newest()).ok()?;
    let found = text.lines().next()?;
    is_newer(found, version).then(|| found.to_owned())
}

/// Compares versions such as `0.17.0` and `0.17.0-test.41`. A test comes before its release.
fn is_newer(one: &str, other: &str) -> bool {
    let parts = |version: &str| {
        let (main, test) = version.split_once("-test.").unwrap_or((version, ""));
        let mut numbers = main.split('.').map(|part| part.parse().unwrap_or(0));
        let mut next = || numbers.next().unwrap_or(0);
        [next(), next(), next(), test.parse().unwrap_or(u64::MAX)]
    };
    parts(one) > parts(other)
}
