//! Commands that set Hive up, shown in words.

use std::path::Path;
use std::process::{Command, Stdio};
use std::{env, fs};

use hive_setup::{Computer, Finding, Import};

use crate::{hive_home, home, now};

pub fn install() -> Result<(), String> {
    hive_setup::install(&computer()?)?;
    let first = !hive_core::Settings::path(&hive_home()?).exists();
    let done = doctor();
    if first {
        println!(
            "\nNext: `hive setup` asks how you want to work. 다음으로 `hive setup`을 실행하면 \
             원하는 작업 방식을 고를 수 있습니다."
        );
    }
    done
}

pub fn uninstall() -> Result<(), String> {
    hive_setup::uninstall(&computer()?)?;
    println!("Hive is out of every host. Your data is still in {}.", hive_home()?.display());
    Ok(())
}

pub fn doctor() -> Result<(), String> {
    let mut problems = 0;
    for finding in hive_setup::doctor(&computer()?) {
        match finding {
            Finding::Good(text) => println!("ok       {text}"),
            Finding::Note(text) => println!("note     {text}"),
            Finding::Problem(text) => {
                problems += 1;
                println!("PROBLEM  {text}");
            }
        }
    }
    if problems == 0 { Ok(()) } else { Err(format!("{problems} to fix")) }
}

pub fn backup(daily: bool) -> Result<(), String> {
    let computer = computer()?;
    if daily && !hive_setup::backup_due(&computer)? {
        return Ok(());
    }
    match hive_setup::backup(&computer)? {
        Some(folder) => println!("{}", folder.display()),
        None => println!("There is nothing to copy yet."),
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
                println!("{}  {ago}, {} files", copy.name, copy.files);
            }
        }
        Backup::Restore { copy, path } => {
            let (changed, before) = hive_setup::restore(&computer, &copy, path.as_deref())?;
            println!("{changed} files changed.");
            if let Some(before) = before {
                println!("The state from just before is in {}.", before.display());
            }
        }
    }
    Ok(())
}

/// Starts the daily backup on its own, because copying can take longer than a hook may.
pub fn start_daily_backup() -> Result<(), String> {
    let computer = computer()?;
    if !hive_setup::backup_due(&computer)? {
        return Ok(());
    }
    let mut command = Command::new(&computer.program);
    command.args(["backup", "--daily"]);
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
        println!("There are no old facts.");
        return Ok(());
    };
    println!("Kept {} facts, {} of them as confidential.", done.kept, done.confidential);
    println!("Left out {} that no longer held.", done.retired);
    if !done.secret.is_empty() {
        println!(
            "Left out because they look like a password or key: {}. They are still in the backup, \
             so change those passwords or delete the files there.",
            done.secret.join(", ")
        );
    }
    for (project, count) in &done.homeless {
        println!("{count} facts belong to a project that is not known here, kept as {project}.");
    }
    println!("The old files are in {}.", done.backup.display());
    Ok(())
}

pub fn import(file: &Path, yes: bool) -> Result<(), String> {
    let at = |error: String| format!("{}: {error}", file.display());
    let text = fs::read_to_string(file).map_err(|e| at(e.to_string()))?;
    let import = Import::parse(&text).map_err(at)?;
    let computer = computer()?;
    for step in import.plan(&computer)? {
        println!("{step}");
    }
    if yes {
        println!("Done. Backup: {}", import.apply(&computer)?.display());
    } else {
        println!("Nothing has changed yet. Add --yes to do this.");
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
