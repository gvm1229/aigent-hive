//! Commands that set Hive up, shown in words.

use std::path::Path;
use std::process::{Command, Stdio};
use std::{env, fs};

use hive_core::Settings;
use hive_setup::{Computer, Finding, Import};

use crate::{hive_home, home, now, say};

pub fn install() -> Result<(), String> {
    let computer = computer()?;
    hive_setup::install(&computer)?;
    let found = hive_setup::doctor(&computer);
    let good = found.iter().filter(|one| matches!(one, Finding::Good(_))).count();
    say!("Hive is installed. Checks passed: {good}.");
    let mut problems = 0;
    for finding in &found {
        if let Finding::Problem(text) = finding {
            problems += 1;
            line("PROBLEM", text);
        }
    }
    say!("\nNext:");
    for host in computer.installed() {
        if let Some(step) = &host.after_install {
            say!("- {}: {step}", host.title);
        }
    }
    if !Settings::path(&computer.hive).exists() {
        // Nobody chose a language yet.
        println!("- `hive setup`: choose how you want to work (원하는 작업 방식 고르기)");
    }
    say!("- `hive doctor`: what does not work in each app on this computer");
    if problems == 0 { Ok(()) } else { Err(format!("{problems} to fix")) }
}

/// One line of a check. The word before it takes the same room in every language.
fn line(word: &str, text: &str) {
    let out = std::io::stdout();
    let word = crate::local(word, &out);
    let wide: usize = word.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    println!("{word}{}{}", " ".repeat(9_usize.saturating_sub(wide)), crate::local(text, &out));
}

/// Whether the hooks still run an older program than this one.
pub fn behind() -> bool {
    computer().is_ok_and(|computer| hive_setup::behind(&computer))
}

pub fn uninstall() -> Result<(), String> {
    hive_setup::uninstall(&computer()?)?;
    say!(
        "Hive is out of every host. Your data is still in {}, and its copies in hive-backups.",
        hive_home()?.display()
    );
    Ok(())
}

pub fn doctor() -> Result<(), String> {
    let mut problems = 0;
    for finding in hive_setup::doctor(&computer()?) {
        match finding {
            Finding::Good(text) => line("ok", &text),
            Finding::Note(text) => line("note", &text),
            Finding::Problem(text) => {
                problems += 1;
                line("PROBLEM", &text);
            }
        }
    }
    if problems == 0 { Ok(()) } else { Err(format!("{problems} to fix")) }
}

pub fn backup() -> Result<(), String> {
    match hive_setup::backup(&computer()?)? {
        Some(folder) => say!("{}", folder.display()),
        None => say!("There is nothing to copy yet."),
    }
    Ok(())
}

pub fn old_backups(command: crate::args::Backup) -> Result<(), String> {
    use crate::args::Backup;
    let computer = computer()?;
    match command {
        Backup::List => {
            for copy in hive_setup::backups(&computer)? {
                let hours = computer.now.saturating_sub(copy.time) / 3600;
                let ago = if hours < 48 {
                    format!("{hours} hours ago")
                } else {
                    format!("{} days ago", hours / 24)
                };
                say!("{}  {ago}, {} files", copy.name, copy.files);
            }
        }
        Backup::Restore { copy, path } => {
            let (changed, before) = hive_setup::restore(&computer, &copy, path.as_deref())?;
            say!("{changed} files changed.");
            if path.is_none() && !Settings::read(&computer.hive)?.backup_confidential {
                say!("Confidential facts were left as they are, because backups do not hold them.");
            }
            if let Some(before) = before {
                say!("The state from just before is in {}.", before.display());
            }
        }
    }
    Ok(())
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The table that a daily job keeps current.
const MODELS: &str =
    "https://raw.githubusercontent.com/gvm1229/aigent-hive/chore/models/models/table.json";

/// Installs the newest version. The new program then sets the hooks and skills up again.
pub fn update() -> Result<(), String> {
    let computer = computer()?;
    hive_setup::check(&computer, VERSION, &npm)?;
    let Some(newest) = hive_setup::news(&computer, VERSION) else {
        say!("You have the newest version, {VERSION}.");
        return Ok(());
    };
    say!("Installing {newest} in place of {VERSION}.");
    let program = hive_setup::update(&computer, &newest, &npm)?;
    let done = Command::new(program).arg("install").status().map_err(|e| e.to_string())?;
    done.success()
        .then_some(())
        .ok_or_else(|| "the new version is there, and its check found something to fix".to_owned())
}

/// The newer version, if the last daily check found one.
pub fn news() -> Result<Option<String>, String> {
    Ok(hive_setup::news(&computer()?, VERSION))
}

fn npm(arguments: &[&str]) -> Result<String, String> {
    let name = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let output = Command::new(name).args(arguments).stdin(Stdio::null()).output();
    let output = output.map_err(|e| format!("npm: {e}"))?;
    if !output.status.success() {
        return Err(format!("npm: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn clean(project: &Path, yes: bool) -> Result<(), String> {
    let (project, computer) =
        (env::current_dir().map_err(|e| e.to_string())?.join(project), computer()?);
    let found = hive_setup::leftovers(&computer, &project)?;
    if found.old.is_empty() && found.blocks.is_empty() {
        say!("There is nothing of an old Hive in this project.");
        return Ok(());
    }
    for path in &found.old {
        say!("move to the backup: {}", path.display());
    }
    for (file, _) in &found.blocks {
        say!("cut Hive's block out of {}", file.display());
    }
    for path in &found.edited {
        say!("stays, because it was changed: {}", path.display());
    }
    if !yes {
        say!("Nothing has changed yet. Add --yes to do this.");
        return Ok(());
    }
    let (backup, facts) = hive_setup::clean(&computer, &project)?;
    if facts.kept + facts.retired + facts.secret.len() > 0 {
        tell(&facts);
    }
    say!("Done. Backup: {}", backup.display());
    Ok(())
}

/// What Hive does once a day on its own. Nobody sees what it prints.
pub fn daily() -> Result<(), String> {
    let computer = computer()?;
    hive_setup::sweep(&computer);
    if hive_setup::backup_due(&computer)? {
        hive_setup::backup(&computer)?;
    }
    if Settings::read(&computer.hive)?.update_check && hive_setup::check_due(&computer) {
        let checked = hive_setup::check(&computer, VERSION, &npm);
        // Without a new table the last one stays.
        let table = curl(MODELS).and_then(|text| hive_core::models::keep(&computer.hive, &text));
        checked.and(table)?;
    }
    Ok(())
}

fn curl(address: &str) -> Result<String, String> {
    let mut command = Command::new("curl");
    command
        .args(["-fsS", "--proto", "=https", "--max-time", "20", "--max-filesize", "65536", address])
        .stdin(Stdio::null());
    let output = command.output().map_err(|e| format!("curl: {e}"))?;
    if !output.status.success() {
        return Err(format!("curl: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Starts the daily work on its own, because it can take longer than a hook may.
pub fn start_daily() -> Result<(), String> {
    let computer = computer()?;
    let check = Settings::read(&computer.hive).is_ok_and(|settings| settings.update_check);
    if !hive_setup::backup_due(&computer)? && !(check && hive_setup::check_due(&computer)) {
        return Ok(());
    }
    start_alone(&["daily"])
}

/// Starts this program once more, without a window and without waiting for it.
pub fn start_alone(arguments: &[&str]) -> Result<(), String> {
    start_alone_in(&env::current_dir().map_err(|e| e.to_string())?, arguments)
}

pub fn start_alone_in(folder: &Path, arguments: &[&str]) -> Result<(), String> {
    let mut command = Command::new(env::current_exe().map_err(|e| e.to_string())?);
    command.args(arguments).current_dir(folder);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Whether the user already knows this. When that cannot be stored, only the start of a
/// session may say it, so it does not come back with every command.
pub fn told(host: &hive_hosts::Host, event: hive_hosts::Event, notice: &str) -> bool {
    computer()
        .and_then(|computer| hive_setup::told(&computer, host, notice))
        .unwrap_or(event != hive_hosts::Event::SessionStart)
}

pub fn unheard() -> Result<Vec<String>, String> {
    hive_setup::unheard(&computer()?)
}

pub fn unhooked() -> Result<Vec<String>, String> {
    hive_setup::unhooked(&computer()?)
}

pub fn hook_ran(host: &hive_hosts::Host, event: hive_hosts::Event) -> Result<(), String> {
    hive_setup::hook_ran(&computer()?, host, event)
}

/// Converts the facts of an old Hive and says what became of them.
pub fn convert(projects: Option<&Path>) -> Result<(), String> {
    let read = |file| fs::read_to_string(file).map_err(|e| format!("{}: {e}", Path::display(file)));
    let projects = projects.map(read).transpose()?.unwrap_or_default();
    let Some(done) = hive_setup::convert(&computer()?, &projects)? else {
        say!("There are no old facts.");
        return Ok(());
    };
    tell(&done);
    for (project, count) in &done.homeless {
        say!("{count} facts belong to a project that is not known here, kept as {project}.");
    }
    say!("The old files are in {}.", done.backup.display());
    Ok(())
}

fn tell(done: &hive_setup::Converted) {
    say!("Kept {} facts, {} of them as confidential.", done.kept, done.confidential);
    say!("Left out {} that no longer held.", done.retired);
    if !done.secret.is_empty() {
        say!(
            "Left out because they look like a password or key: {}. They are still in the backup, \
             so change those passwords or delete the files there.",
            done.secret.join(", ")
        );
    }
}

pub fn import(file: &Path, yes: bool) -> Result<(), String> {
    let at = |error: String| format!("{}: {error}", file.display());
    let text = fs::read_to_string(file).map_err(|e| at(e.to_string()))?;
    let import = Import::parse(&text).map_err(at)?;
    let computer = computer()?;
    for step in import.plan(&computer)? {
        say!("{step}");
    }
    if yes {
        say!("Done. Backup: {}", import.apply(&computer)?.display());
    } else {
        say!("Nothing has changed yet. Add --yes to do this.");
    }
    Ok(())
}

fn computer() -> Result<Computer<'static>, String> {
    Ok(Computer {
        home: home()?,
        hive: hive_home()?,
        program: env::current_exe().map_err(|e| e.to_string())?,
        windows: cfg!(windows),
        variable: &|name| env::var_os(name),
        now: now(),
    })
}
