use std::fs;
use std::path::PathBuf;

use crate::backup::backup;
use crate::update::{place_program, remove_program};
use crate::{Computer, files, module, ran, skills};

/// Adds Hive's hooks and skills to every host here. Running it again changes nothing.
pub fn install(computer: &Computer) -> Result<(), String> {
    let program = computer.hook_program();
    let program = program.to_str().ok_or("the path of hive is not valid text")?;
    let hosts = computer.hosts();
    if hosts.is_empty() {
        return Err("found none of Claude Code, Codex and Antigravity".to_owned());
    }
    backup(computer)?;
    let change = |host: &hive_hosts::Host, text: &str| {
        hive_hosts::install(host, text, program, computer.windows)
    };
    let changes = hooks(computer, &change)?;
    place_program(computer)?;
    for host in write(changes)? {
        ran::installed(computer, &host)?;
    }
    for (host, folder) in hosts {
        skills::write(&computer.skills_folder(&host, &folder))?;
        module::write(computer, &host, &folder)?;
    }
    Ok(())
}

/// Takes Hive's hooks and skills out of every host. The user's data stays.
pub fn uninstall(computer: &Computer) -> Result<(), String> {
    backup(computer)?;
    for (host, file, text) in hooks(computer, &hive_hosts::uninstall)? {
        if text.trim() == "{}" {
            fs::remove_file(&file).map_err(|e| files::at(&file, e))?;
        } else {
            write(vec![(host, file, text)])?;
        }
    }
    ran::forget(computer)?;
    remove_program(computer)?;
    for (host, folder) in computer.hosts() {
        skills::remove(&computer.skills_folder(&host, &folder))?;
        module::remove(computer, &host, &folder)?;
        // Goes only when nothing is left in it.
        let _ = fs::remove_dir(computer.skills_folder(&host, &folder));
    }
    Ok(())
}

/// A host, its hook file and the new text of it.
type New = (hive_hosts::Host, PathBuf, String);
type Change<'a> = dyn Fn(&hive_hosts::Host, &str) -> Result<String, String> + 'a;

/// Works out every change before making the first, so one bad file stops them all.
fn hooks(computer: &Computer, change: &Change) -> Result<Vec<New>, String> {
    let mut changes = Vec::new();
    for (host, folder) in computer.hosts() {
        let file = host.hooks_file(&folder);
        let old = files::read(&file)?;
        let new = change(&host, &old).map_err(|e| files::at(&file, e))?;
        if new != old && !(old.is_empty() && new.trim() == "{}") {
            changes.push((host, file, new));
        }
    }
    Ok(changes)
}

/// Returns the hosts that changed.
fn write(changes: Vec<New>) -> Result<Vec<hive_hosts::Host>, String> {
    let mut changed = Vec::new();
    for (host, file, new) in changes {
        files::write(&file, &new)?;
        changed.push(host);
    }
    Ok(changed)
}
