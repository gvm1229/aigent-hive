//! OV170-437: the work style question in a terminal, in the next session and between two
//! sessions. Every user folder is temporary and no program of an app is started.
use super::*;
use crate::user_setup::USER_SETUP_RELATIVE;
use std::fs;
use std::io::Cursor;

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n";
const PROMPT: &str = "How should the AI work on a task you give it?";

fn home(setup: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join(".hive/config")).unwrap();
    fs::write(root.path().join(USER_SETUP_RELATIVE), setup).unwrap();
    root
}

fn read(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).unwrap_or_default()
}

fn without_apps(
    root: &Path,
    before: &Value,
    after: &Value,
) -> Result<(Vec<String>, Vec<String>), String> {
    shared_settings::apply_settings_without_apps(root, before, after)
        .map(|applied| (applied.changed_paths, Vec::new()))
}

/// The end of an update in a terminal: whether it asked and what it showed.
fn update(root: &Path, input: &str) -> (bool, String) {
    let mut terminal = Terminal {
        reader: Cursor::new(input.as_bytes().to_vec()),
        writer: Vec::new(),
        language: InterfaceLanguage::En,
    };
    let asked = ask(root, &mut terminal, &mut without_apps).expect("the question never fails");
    (asked, String::from_utf8(terminal.writer).unwrap())
}

fn agent(root: &Path, line: &str) -> Value {
    let mut words: Vec<_> = line.split(' ').map(str::to_owned).collect();
    words.extend(["--id", ID, "--output", "json", "--user-root"].map(str::to_owned));
    words.push(root.display().to_string());
    assert!(handles(&words));
    let result = parse(&words)
        .and_then(|request| run(&request, &mut without_apps))
        .unwrap();
    assert_eq!(result.exit_code, 0);
    serde_json::to_value(result).unwrap()
}

/// Make the fifteen minutes of the last claim pass.
fn later(root: &Path) {
    change(root, |record| {
        record
            .as_mut()
            .and_then(|record| record.claimed_at_unix.as_mut())
            .map(|claimed| *claimed -= 16 * 60)
            .is_some()
    })
    .unwrap();
}

#[test]
fn a_terminal_answer_is_saved_in_the_setup_and_never_asked_again() {
    for (input, style) in [("1\n", "entrust"), ("2\n", "together"), ("3\n", "short")] {
        let root = home(SETUP);
        let (asked, shown) = update(root.path(), input);
        assert!(asked && shown.contains(PROMPT), "{shown}");
        assert!(shown.contains("Enter: leave it undecided"), "{shown}");
        assert!(read(root.path(), USER_SETUP_RELATIVE).contains(&format!("work_style: {style}\n")));
        let record = read(root.path(), USER_FEATURE_ANSWERS_RELATIVE);
        assert!(record.starts_with("schema_version: 3\n"), "{record}");
        assert!(!record.contains("claimed_at_unix") && !record.contains(style));
        assert_eq!(update(root.path(), "1\n"), (false, String::new()));
        assert_eq!(session_line(root.path()), None);
        assert_eq!(
            agent(root.path(), "claim")["data"]["question_required"],
            false
        );
        assert_eq!(agent(root.path(), "status")["data"]["answer"], style);
    }
}

/// End of input, Enter, `:cancel` and a closed terminal change nothing, and the next session
/// asks at once.
#[test]
fn a_terminal_without_an_answer_keeps_everything_and_the_next_session_asks() {
    for input in ["", "\n", ":cancel\n", "9\n"] {
        let root = home(SETUP);
        let (asked, shown) = update(root.path(), input);
        assert!(asked, "{input:?}: {shown}");
        assert_eq!(read(root.path(), USER_SETUP_RELATIVE), SETUP, "{input:?}");
        assert!(session_line(root.path()).is_some(), "{input:?}");
        assert_eq!(
            agent(root.path(), "claim")["data"]["question_required"],
            true
        );
    }
}

#[test]
fn one_of_two_sessions_asks_and_an_unanswered_question_comes_back() {
    let root = home(SETUP);
    let asking: Vec<_> = std::thread::scope(|scope| {
        let sessions: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| agent(root.path(), "claim")["data"].clone()))
            .collect();
        sessions
            .into_iter()
            .map(|session| session.join().unwrap())
            .filter(|data| data["question_required"] == true)
            .collect()
    });
    assert_eq!(asking.len(), 1);
    let choices = asking[0]["question"]["choices"].as_array().unwrap();
    let ids: Vec<_> = choices.iter().map(|choice| &choice["id"]).collect();
    assert_eq!(ids, ["entrust", "together", "short"]);
    assert!(choices[1]["command"]
        .as_str()
        .unwrap()
        .starts_with("hive setup feature answer --id work-style --answer together "));
    // Hidden while that session asks, also from the end of an update.
    assert_eq!(session_line(root.path()), None);
    assert_eq!(update(root.path(), "1\n"), (false, String::new()));
    later(root.path());
    assert!(session_line(root.path()).is_some());
    assert_eq!(
        agent(root.path(), "claim")["data"]["question_required"],
        true
    );
    let saved = agent(root.path(), "answer --answer together");
    assert_eq!(saved["code"], "hive.user-feature-answer-saved");
    assert_eq!(saved["data"]["answer"], "together");
    assert_eq!(saved["data"]["question_pending"], false);
    assert!(saved["changed_paths"]
        .as_array()
        .unwrap()
        .contains(&json!(USER_SETUP_RELATIVE)));
}

/// Without a setup there is nothing to add to; whoever answered is not asked; a busy lock or an
/// unreadable record only postpones.
#[test]
fn nothing_is_asked_without_a_setup_after_an_answer_or_when_it_cannot_be_noted() {
    let empty = tempfile::tempdir().unwrap();
    assert!(!update(empty.path(), "1\n").0 && session_line(empty.path()).is_none());
    let answered = home(&format!("{SETUP}work_style: short\n"));
    assert!(!update(answered.path(), "1\n").0 && session_line(answered.path()).is_none());
    assert_eq!(read(answered.path(), USER_FEATURE_ANSWERS_RELATIVE), "");

    let busy = home(SETUP);
    let cap = crate::user_install::open_user_root_for_setup(busy.path()).unwrap();
    let held = setup_lock::try_lock(&cap).unwrap();
    assert_eq!(update(busy.path(), "1\n"), (false, String::new()));
    drop(held);
    assert!(update(busy.path(), "\n").0);

    let broken = home(SETUP);
    fs::write(broken.path().join(USER_FEATURE_ANSWERS_RELATIVE), "not: [").unwrap();
    assert_eq!(update(broken.path(), "1\n"), (false, String::new()));
}

/// The cloud copy is the second new question and waits for the first one.
#[test]
fn the_cloud_question_waits_for_the_work_style() {
    let root = home(SETUP);
    assert!(session_line(root.path()).is_some());
    assert_eq!(cloud_question::session_line(root.path()), None);
    agent(root.path(), "claim");
    assert_eq!(cloud_question::session_line(root.path()), None);
    agent(root.path(), "answer --answer entrust");
    assert!(cloud_question::session_line(root.path()).is_some());
}
