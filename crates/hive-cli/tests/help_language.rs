//! OV170-425, OV170-447: every command and action has a help screen in both languages.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};

/// The command names and their actions, read from the registry that help and suggestions use.
fn commands() -> Vec<(String, Vec<String>)> {
    include_str!("../src/cli_help.rs")
        .split("\n    command(\"")
        .skip(1)
        .map(|entry| {
            let name = entry.split('"').next().unwrap().to_owned();
            let actions = entry.split_once("&[").unwrap().1.split_once(']').unwrap().0;
            let actions = actions.split('"').skip(1).step_by(2);
            (name, actions.map(str::to_owned).collect())
        })
        .collect()
}

/// `hive <command> [<action>] --help` for the whole registry, so a new command needs both screens.
fn requests() -> Vec<Vec<String>> {
    let commands = commands();
    assert!(commands.len() > 30, "{}", commands.len());
    let mut requests = vec![vec!["--help".to_owned()]];
    for (name, actions) in commands {
        requests.push(vec![name.clone(), "--help".to_owned()]);
        for action in actions {
            requests.push(vec![name.clone(), action, "--help".to_owned()]);
        }
    }
    requests.push(["setup", "--join", "--help"].map(str::to_owned).to_vec());
    requests
}

/// Every file and folder under `root`, so a help request that wrote something is seen.
fn listing(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path.clone());
            }
            found.push(path);
        }
    }
    found.sort();
    found
}

fn columns(line: &str) -> usize {
    line.chars()
        .map(|c| {
            if ('\u{AC00}'..='\u{D7A3}').contains(&c) {
                2
            } else {
                1
            }
        })
        .sum()
}

/// The reasons why `arguments` have no proper help screen in `language`.
fn faults(home: &Path, arguments: &[String], language: &str) -> Vec<String> {
    let output = support::hive()
        .args(arguments)
        .current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let mut faults = Vec::new();
    if output.status.code() != Some(0) {
        faults.push(format!("exit {:?}", output.status.code()));
    }
    if text.trim().is_empty() {
        faults.push("no text".to_owned());
    }
    let korean = text.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c));
    if korean != (language == "ko") {
        faults.push(format!("Korean text is {korean}"));
    }
    if let Some(line) = text.lines().find(|line| columns(line) > 80) {
        faults.push(format!("wider than 80 columns: {line}"));
    }
    if let [_, action, _] = arguments {
        if !text.contains(action.as_str()) {
            faults.push(format!("does not name {action}"));
        }
    }
    faults
        .into_iter()
        .map(|fault| format!("hive {} ({language}): {fault}", arguments.join(" ")))
        .collect()
}

#[test]
fn every_command_and_action_has_help_in_both_languages() {
    let mut all = Vec::new();
    for language in ["ko", "en"] {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("user-setup.yml"),
            format!("interface_language: {language}\n"),
        )
        .unwrap();
        // The first request makes the folders that `support::hive` adds to the home.
        faults(home.path(), &["--help".to_owned()], language);
        let before = listing(home.path());
        for arguments in requests() {
            all.extend(faults(home.path(), &arguments, language));
        }
        assert_eq!(listing(home.path()), before, "a help request changed files");
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
}
