use crate::backup::backup;
use crate::{Computer, files, ran, skills};

/// Adds Hive's hooks and skills to every host here. Running it again changes nothing.
pub fn install(computer: &Computer) -> Result<(), String> {
    let program = computer.program.to_str().ok_or("the path of hive is not valid text")?;
    if program.contains("_npx") {
        return Err(
            "npx keeps programs only for a while; run `npm install -g aigent-hive`".to_owned()
        );
    }
    let hosts = computer.hosts();
    if hosts.is_empty() {
        return Err("found none of Claude Code, Codex and Antigravity".to_owned());
    }
    backup(computer)?;
    let change = |host: &hive_hosts::Host, text: &str| {
        hive_hosts::install(host, text, program, computer.windows)
    };
    for host in hooks(computer, &change)? {
        ran::installed(computer, &host)?;
    }
    for (host, folder) in hosts {
        skills::write(&computer.skills_folder(&host, &folder))?;
    }
    Ok(())
}

/// Takes Hive's hooks and skills out of every host. The user's data stays.
pub fn uninstall(computer: &Computer) -> Result<(), String> {
    backup(computer)?;
    hooks(computer, &hive_hosts::uninstall)?;
    ran::forget(computer)?;
    for (host, folder) in computer.hosts() {
        skills::remove(&computer.skills_folder(&host, &folder))?;
    }
    Ok(())
}

type Change<'a> = dyn Fn(&hive_hosts::Host, &str) -> Result<String, String> + 'a;

/// Works out every change before making the first, so one bad file stops them all.
/// Returns the hosts that changed.
fn hooks(computer: &Computer, change: &Change) -> Result<Vec<hive_hosts::Host>, String> {
    let mut changes = Vec::new();
    for (host, folder) in computer.hosts() {
        let file = host.hooks_file(&folder);
        let old = files::read(&file)?;
        let new = change(&host, &old).map_err(|e| files::at(&file, e))?;
        if new != old && !(old.is_empty() && new.trim() == "{}") {
            changes.push((host, file, new));
        }
    }
    let mut changed = Vec::new();
    for (host, file, new) in changes {
        files::write(&file, &new)?;
        changed.push(host);
    }
    Ok(changed)
}
