//! OV170-282 with the real program: the line for another computer works exactly as Hive and the
//! guide print it. Without a finished first setup nothing starts and nothing is reached.

mod support;

use serde_json::Value;

fn run(arguments: &[&str]) -> Value {
    let temporary = tempfile::tempdir().unwrap();
    // The temporary folder of macOS is below the link /var, and Hive refuses a linked target.
    let home = if cfg!(windows) {
        temporary.path().to_path_buf()
    } else {
        temporary.path().canonicalize().unwrap()
    };
    let output = support::hive()
        .args(arguments)
        .args(["--output", "json"])
        .current_dir(&home)
        .env("USERPROFILE", &home)
        .env("HOME", &home)
        .output()
        .expect("hive runs");
    let text = String::from_utf8(output.stdout).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("{arguments:?}: {text}"))
}

#[test]
fn the_line_for_another_computer_needs_no_scope() {
    for service in ["neon", "mongodb", "supabase"] {
        let result = run(&["setup", "--join", service]);
        assert_eq!(result["code"], "hive.cloud-setup-first", "{result}");
    }
    let result = run(&["setup", "--join"]);
    assert_eq!(result["code"], "hive.cloud-service-question", "{result}");
    let result = run(&["setup", "--join", "unsure"]);
    assert_eq!(result["code"], "hive.cloud-account-question", "{result}");
    let screen = result["message"].as_str().unwrap();
    assert!(
        screen.contains("/docs/guides/multiple-computers"),
        "{screen}"
    );
}

/// Exit code and screen of one command, as a person without a finished setup sees it.
fn screen(line: &str) -> (Option<i32>, String) {
    let home = tempfile::tempdir().unwrap();
    let output = support::hive()
        .args(line.split_whitespace())
        .current_dir(home.path())
        .env("USERPROFILE", home.path())
        .env("HOME", home.path())
        // No official CLI of a service can be found, so no login can start.
        .env("PATH", home.path())
        .output()
        .expect("hive runs");
    let text = [output.stdout, output.stderr].concat();
    let left: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name == ".hive")
        .collect();
    assert!(left.is_empty(), "{line} wrote {left:?}");
    (output.status.code(), String::from_utf8(text).unwrap())
}

/// OV170-354: the help a failed command points to must exist.
#[test]
fn joining_and_every_cloud_command_answer_help() {
    for words in ["--join", "--join neon", "--join mongodb", "--join supabase"] {
        for help in ["--help", "-h", "--user-root elsewhere --help"] {
            let (code, text) = screen(&format!("setup {words} {help}"));
            assert_eq!(code, Some(0), "{words} {help}: {text}");
            assert!(text.contains("hive setup --join neon"), "{text}");
            assert!(text.contains("--merge cloud|one-by-one"), "{text}");
            assert!(!text.contains("hive.cloud"), "{text}");
        }
    }
    for action in [
        "connect",
        "connect --provider neon",
        "status",
        "sync",
        "add-computer",
        "remove-computer",
        "auto",
        "auto on",
        "conflicts",
        "resolve",
        "settings",
        "settings --apply",
        "disconnect",
    ] {
        let name = action.split_whitespace().next().unwrap();
        for help in ["--help", "-h"] {
            let (code, text) = screen(&format!("knowledge cloud {action} {help}"));
            assert_eq!(code, Some(0), "{action} {help}: {text}");
            let syntax: Vec<_> = text
                .lines()
                .filter(|line| line.starts_with("    hive "))
                .collect();
            assert_eq!(syntax.len(), 1, "{action}: {text}");
            assert!(
                syntax[0].starts_with(&format!("    hive knowledge cloud {name}")),
                "{text}"
            );
        }
    }
}

#[test]
fn a_wrong_option_is_refused_and_every_option_the_message_names_works() {
    for (line, known) in [
        // Unknown everywhere, known elsewhere, and close to an option of another setup command.
        ("setup --join neon --bogus", "setup --join"),
        ("setup --join neon --region x", "setup --join"),
        ("setup --join neon --progres x", "setup --join"),
        ("knowledge cloud status --bogus", "knowledge cloud status"),
        (
            "knowledge cloud status --provider neon",
            "knowledge cloud status",
        ),
        (
            "knowledge cloud status --provder neon",
            "knowledge cloud status",
        ),
    ] {
        let (code, text) = screen(line);
        assert_eq!(code, Some(2), "{line}: {text}");
        assert!(text.contains("--help"), "{line}: {text}");
        let (code, help) = screen(&format!("{known} --help"));
        assert_eq!(code, Some(0), "{help}");
        let refused = line
            .split_whitespace()
            .rfind(|word| word.starts_with("--"))
            .unwrap();
        for word in text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|word| word.starts_with("--") && *word != "--help" && *word != refused)
        {
            assert!(help.contains(word), "{line} names {word}: {text}");
        }
        // A whole help command in the message is one that answers.
        for command in text.split("hive ").skip(1) {
            if let Some((command, _)) = command
                .split_once("--help")
                .filter(|(command, _)| !command.contains('\n'))
            {
                let (code, text) = screen(&format!("{command} --help"));
                assert_eq!(code, Some(0), "hive {command}--help: {text}");
            }
        }
    }
}
