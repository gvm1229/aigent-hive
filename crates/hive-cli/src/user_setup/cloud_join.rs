//! `hive setup --join`: connect this computer to the cloud knowledge of another one
//! (OV170-281). The steps live in `knowledge::cloud`; this file puts them behind the first
//! setup, which has to come first on a new computer.

use super::{setup_engine, InterfaceLanguage};
use crate::knowledge::{self, JoinAnswer};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub(super) fn handles(arguments: &[String]) -> bool {
    arguments.iter().any(|argument| argument == "--join")
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let terminal = io::stdin().is_terminal() && io::stderr().is_terminal();
    if let Some((root, answer)) = needs_setup(arguments).filter(|_| terminal) {
        if knowledge::save_join_answer(&root, answer).is_ok() {
            // Setup skips the question that is answered here and joins at its end.
            let root = root.to_string_lossy().into_owned();
            let setup = ["--scope", "user", "--user-root", &root].map(str::to_owned);
            return setup_engine::run(&setup, false);
        }
    }
    knowledge::run_cloud_join(arguments)
}

/// The user root and the chosen service when a person starts on a computer without a finished
/// first setup. Any other form of the command goes its normal way, which reports mistakes.
fn needs_setup(arguments: &[String]) -> Option<(PathBuf, JoinAnswer)> {
    let value = |name: &str| {
        let at = arguments.iter().position(|argument| argument == name)?;
        arguments.get(at + 1)
    };
    let answer = JoinAnswer::parse(value("--join")?).filter(|answer| answer.joins())?;
    let plain = arguments.len() == 2 || (arguments.len() == 4 && value("--user-root").is_some());
    if !plain {
        return None;
    }
    let root = value("--user-root")
        .map_or_else(|| super::resolve_user_root().ok(), |root| Some(root.into()))?;
    let set_up = super::is_set_up(&root).ok()?;
    (!set_up).then_some((root, answer))
}

/// After a finished setup in a terminal: go on with the connection the user asked for in it.
pub(super) fn after_setup(root: &Path, language: InterfaceLanguage) -> Option<ExitCode> {
    let Some(answer) = knowledge::pending_join(root) else {
        // OV170-284: setup is finished whatever becomes of a new cloud copy.
        setup_engine::cloud_question::after_setup(root, language);
        return None;
    };
    eprintln!(
        "\n{}",
        match language {
            InterfaceLanguage::Ko => "설정을 마쳤습니다. 이어서 다른 컴퓨터의 지식을 연결합니다.",
            InterfaceLanguage::En =>
                "Setup is done. Next, Hive connects the knowledge of your other computer.",
        }
    );
    let root = root.to_string_lossy().into_owned();
    let join = ["--join", answer.as_str(), "--user-root", &root].map(str::to_owned);
    Some(knowledge::run_cloud_join(&join))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_join_on_a_new_computer_starts_the_first_setup() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().to_str().unwrap();
        let ask = |line: &[&str]| {
            let line: Vec<_> = line.iter().map(ToString::to_string).collect();
            assert!(handles(&line));
            needs_setup(&line).map(|(_, answer)| answer)
        };
        let neon = ask(&["--join", "neon", "--user-root", root]);
        assert_eq!(neon, Some(JoinAnswer::Neon));
        let unsure = ask(&["--join", "unsure", "--user-root", root]);
        assert_eq!(unsure, Some(JoinAnswer::Unsure));
        for line in [
            &["--join", "--user-root", root][..],
            &["--join", "separate", "--user-root", root],
            &["--join", "firebase", "--user-root", root],
            &["--join", "neon", "--user-root", root, "--output", "json"],
        ] {
            assert_eq!(ask(line), None, "{line:?}");
        }
    }
}
