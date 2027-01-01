use std::env;

use std::fs;

use hive_core::Settings;

use crate::{Computer, backup, clean, convert, files, module, ran, skills, update};

/// One line of the report.
#[derive(Debug, PartialEq, Eq)]
pub enum Finding {
    Good(String),
    /// True and worth knowing, but nothing to fix.
    Note(String),
    /// Broken, with what to do about it.
    Problem(String),
}

/// Looks at everything Hive needs on this computer. It changes nothing.
pub fn doctor(computer: &Computer) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut check = |good: &str, result: Result<(), String>| {
        found.push(match result {
            Ok(()) => Finding::Good(good.to_owned()),
            Err(problem) => Finding::Problem(problem),
        });
    };
    check("settings can be read", Settings::read(&computer.hive).map(|_| ()));
    check("agents can run `hive`", on_path(computer));
    check("nothing is left of an old Hive", no_old_hive(computer));
    check("every fact can be found", no_old_facts(computer));
    check("no Git repository takes Hive's data along", outside_git(computer));
    let hosts = computer.hosts();
    if hosts.is_empty() {
        check("", Err("found none of Claude Code, Codex and Antigravity".to_owned()));
    }
    if !hosts.is_empty() {
        check(
            "the hooks run this version",
            update::same(computer).and_then(|same| {
                let old = "the hooks use another version of Hive; run `hive install`";
                same.then_some(()).ok_or_else(|| old.to_owned())
            }),
        );
    }
    let (mut taken, mut own) = (Vec::new(), Vec::new());
    for (host, folder) in &hosts {
        let title = &host.title;
        if let Some(file) = host.sandbox_file(folder) {
            let writes = files::read(&file).and_then(|text| {
                host.may_write(&text, &computer.hive).map_err(|e| files::at(&file, e))
            });
            check(&format!("{title}: agents can save to Hive"), writes);
        }
        let file = host.hooks_file(folder);
        let hooks = files::read(&file).and_then(|text| {
            let program = computer.hook_program();
            let program = program.to_string_lossy();
            hive_hosts::verify(host, &text, &program, computer.windows)
                .map_err(|e| files::at(&file, e))
        });
        check(&format!("{title}: hooks"), hooks);
        let text = files::read(&file).unwrap_or_default();
        if hive_hosts::has_other_status_line(host, &text) {
            own.push(Finding::Note(format!(
                "{title}: you have a status line of your own, so Hive does not learn the usage from \
                 terminal sessions"
            )));
        }
        if backup::holds_keys(&file) {
            own.push(Finding::Note(format!(
                "{title}: a key or password stands in {}, so backups leave that file out",
                file.display()
            )));
        }
        let current = skills::current(&computer.skills_folder(host, folder))
            .and_then(|same| Ok(same && module::current(computer, host, folder)?));
        let outdated = || format!("{title}: skills are missing or old; run `hive install`");
        check(
            &format!("{title}: skills"),
            current.and_then(|ok| ok.then_some(()).ok_or_else(outdated)),
        );
        if let Ok(names) = skills::taken(&computer.skills_folder(host, folder))
            && !names.is_empty()
        {
            taken.push(Finding::Note(format!(
                "{title}: you have your own skills named {}, so Hive left its own out. Rename yours \
                 and run `hive install` to get them",
                names.join(", ")
            )));
        }
    }
    found.extend(taken);
    found.extend(own);
    if Settings::read(&computer.hive).is_ok_and(|settings| !settings.ai_attribution) {
        found.push(Finding::Note(
            "agents may not credit an AI in commits; `hive settings ai-attribution true` allows it"
                .to_owned(),
        ));
    }
    if let Ok(bytes) = backup::used(computer) {
        let mb = bytes.div_ceil(1024 * 1024);
        found.push(Finding::Good(format!("Hive keeps {mb} MB in {}", computer.hive.display())));
    }
    found.push(match backup::summary(computer) {
        Ok(None) => Finding::Note("no backup yet; Hive makes one a day".to_owned()),
        Ok(Some((count, bytes, newest))) => {
            let days = computer.now.saturating_sub(newest) / (24 * 60 * 60);
            let mb = bytes.div_ceil(1024 * 1024);
            Finding::Good(format!("backups: {count}, {mb} MB, newest {days} days old"))
        }
        Err(problem) => Finding::Problem(problem),
    });
    for (host, _) in hosts {
        let silent = ran::silent(computer, &host);
        let title = &host.title;
        let names = silent.iter().map(|event| event.name()).collect::<Vec<_>>().join(", ");
        found.push(if ran::skips(&silent) {
            Finding::Note(format!(
                "{title}: these hooks have not run since Hive last changed them: {names}. Start a \
                 new session there and send a message. If this stays, the app skips Hive's hooks"
            ))
        } else {
            let days = ran::days_since(computer, &host);
            let rest = if names.is_empty() { names } else { format!("; not seen yet: {names}") };
            Finding::Good(format!("{title}: hooks run, last {days} days ago{rest}"))
        });
        let notes = host.gaps.iter().map(|gap| Finding::Note(format!("{}: {gap}", host.title)));
        found.extend(notes);
    }
    found
}

fn on_path(computer: &Computer) -> Result<(), String> {
    let path = (computer.variable)("PATH").unwrap_or_default();
    let names: &[&str] = if computer.windows { &["hive.exe", "hive.cmd"] } else { &["hive"] };
    let found =
        env::split_paths(&path).any(|dir| names.iter().any(|name| dir.join(name).is_file()));
    found.then_some(()).ok_or_else(|| {
        "`hive` is not on the PATH, so agents cannot run it; run `npm install -g aigent-hive`"
            .to_owned()
    })
}

/// A home folder kept in Git would take confidential facts to its remote.
fn outside_git(computer: &Computer) -> Result<(), String> {
    let Some(root) = computer.hive.ancestors().skip(1).find(|folder| folder.join(".git").exists())
    else {
        return Ok(());
    };
    let name = computer.hive.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let lists = [root.join(".gitignore"), root.join(".git").join("info").join("exclude")];
    let ignored = lists.iter().any(|list| {
        let text = files::read(list).unwrap_or_default();
        text.lines().any(|line| {
            let line = line.trim().trim_start_matches('/').trim_end_matches('/');
            line == "*" || line.ends_with(&name)
        })
    });
    ignored.then_some(()).ok_or_else(|| {
        files::at(
            root,
            format!("is a Git repository with Hive's data in it; add `{name}/` to its .gitignore"),
        )
    })
}

fn no_old_facts(computer: &Computer) -> Result<(), String> {
    match convert::old_facts(computer) {
        None => Ok(()),
        Some(folder) => {
            Err(files::at(&folder, "facts of an old Hive; run `hive knowledge convert`"))
        }
    }
}

/// Versions up to 0.17.0-test.39 kept their settings in a folder that this one does not use.
fn no_old_hive(computer: &Computer) -> Result<(), String> {
    let text = "left by an old Hive; ask your agent to use the hive-migrate skill";
    for name in ["config", "install", "marketplaces"] {
        let old = computer.hive.join(name);
        if old.exists() {
            return Err(files::at(&old, text));
        }
    }
    // An old block tells agents to follow rules that no longer exist.
    let hosts = computer.hosts().into_iter().map(|(_, folder)| folder);
    for folder in hosts.chain([computer.home.clone(), computer.home.join(".gemini")]) {
        for name in clean::SHARED {
            let file = folder.join(name);
            if fs::read_to_string(&file).is_ok_and(|rules| rules.contains(clean::MARK)) {
                return Err(files::at(&file, format!("has a block {text}")));
            }
        }
    }
    Ok(())
}
