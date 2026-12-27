//! OV170-425: an English help screen holds no Korean, for every command and action.

#[allow(dead_code)]
mod support;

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

#[test]
fn no_english_help_screen_holds_korean() {
    let commands = commands();
    assert!(commands.len() > 30, "{}", commands.len());
    let folder = tempfile::tempdir().unwrap();
    let mut requests = vec![vec!["--help".to_owned()]];
    for (name, actions) in commands {
        requests.push(vec![name.clone(), "--help".to_owned()]);
        for action in actions {
            requests.push(vec![name.clone(), action, "--help".to_owned()]);
        }
    }
    requests.push(["setup", "--join", "--help"].map(str::to_owned).to_vec());
    let korean: Vec<String> = requests
        .iter()
        .filter_map(|arguments| {
            let output = support::hive()
                .args(arguments)
                .current_dir(folder.path())
                .output()
                .unwrap();
            let text = [output.stdout, output.stderr].concat();
            let text = String::from_utf8_lossy(&text);
            text.lines()
                .find(|line| line.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)))
                .map(|line| format!("hive {}: {line}", arguments.join(" ")))
        })
        .collect();
    assert_eq!(korean, Vec::<String>::new());
}
