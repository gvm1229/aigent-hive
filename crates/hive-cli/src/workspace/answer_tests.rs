use super::super::hooks::{session_start, stop};
use super::*;
use hive_core::workspace::CHOICES_FILE;
use std::fs;

const TODAY: &str = "2026-12-25";
const ID: &str = "s1";

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    folder: PathBuf,
}

/// A home with one folder whose session started without a saved answer.
fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(root.path()).unwrap().join("home");
    let folder = home.join("Documents/it's notes");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    let fixture = Fixture {
        _root: root,
        home,
        folder,
    };
    assert!(start(&fixture).contains("ask the user once"));
    fixture
}

fn start(f: &Fixture) -> String {
    let input = json!({"session_id": ID, "cwd": f.folder, "source": "startup"});
    session_start(&input, &f.home, TODAY).map_or_else(String::new, |output| text(&output))
}

fn text(output: &Value) -> String {
    output["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn key(f: &Fixture) -> PathBuf {
    PathBuf::from(folder_key(&f.folder))
}

fn answered(f: &Fixture, question: &Value, picked: &str) -> Value {
    let asked = question["question"].as_str().unwrap();
    json!({
        "session_id": ID,
        "cwd": f.folder,
        "hook_event_name": "PostToolUse",
        "tool_name": "AskUserQuestion",
        "tool_input": {"questions": [question]},
        "tool_response": {"questions": [question], "answers": {asked: picked}},
    })
}

fn saved(f: &Fixture) -> Option<FolderChoice> {
    read_choices(&f.home)
        .unwrap()
        .exact(&f.folder)
        .map(|(_, choice)| choice)
}

/// Make every save fail the way a refused write does: the choice file's place is a folder.
fn block_saving(f: &Fixture) {
    fs::create_dir_all(f.home.join(CHOICES_FILE)).unwrap();
}

#[test]
fn each_picked_option_is_saved_and_the_next_session_does_not_ask() {
    for korean in [true, false] {
        for (index, choice) in CHOICES.into_iter().enumerate() {
            let f = fixture();
            let question = question(&key(&f), korean);
            let picked = question["options"][index]["label"].as_str().unwrap();
            let output = answer(&answered(&f, &question, picked), &f.home).unwrap();
            assert_eq!(output["hookSpecificOutput"]["hookEventName"], "PostToolUse");
            assert!(text(&output).contains("Hive saved the user's answer"));
            assert_eq!(saved(&f), Some(choice));
            assert!(!start(&f).contains("ask the user"), "{choice:?}");
        }
    }
}

#[test]
fn the_session_start_text_carries_the_question_the_hook_accepts() {
    let f = fixture();
    let shown = start(&f);
    let matches = [true, false]
        .into_iter()
        .filter(|korean| shown.contains(&question(&key(&f), *korean).to_string()))
        .count();
    assert_eq!(matches, 1, "{shown}");
    assert!(!shown.contains("so Hive never asks again"));
}

#[test]
fn the_recommended_mark_may_move_or_be_missing() {
    let f = fixture();
    let mut question = question(&key(&f), true);
    question["options"][0]["label"] = json!("전용 작업 폴더 사용");
    question["options"][1]["label"] = json!("이 폴더에서 바로 작업 (Recommended)");
    let picked = "이 폴더에서 바로 작업 (Recommended)";
    answer(&answered(&f, &question, picked), &f.home).unwrap();
    assert_eq!(saved(&f), Some(FolderChoice::Direct));
}

#[test]
fn unmarked_or_changed_questions_save_nothing() {
    let f = fixture();
    let good = question(&key(&f), false);
    let picked = "Work in this folder";
    let mut reworded = good.clone();
    reworded["question"] = json!("Where should new files go?");
    let mut relabelled = good.clone();
    relabelled["options"][0]["label"] = json!("Delete everything");
    let mut fewer = good.clone();
    fewer["options"].as_array_mut().unwrap().pop();
    let mut extra = good.clone();
    let option = json!({"label": "Something else", "description": ""});
    extra["options"].as_array_mut().unwrap().push(option);
    // OV170-335: the labels are Hive's, but the words that explain them are not.
    let mut misdescribed = good.clone();
    misdescribed["options"][1]["description"] = json!("Hive asks again next time.");
    let mut undescribed = good.clone();
    undescribed["options"][1]
        .as_object_mut()
        .unwrap()
        .remove("description");
    let mut swapped = good.clone();
    swapped["options"][0]["description"] = good["options"][1]["description"].clone();
    swapped["options"][1]["description"] = good["options"][0]["description"].clone();
    let mut previewed = good.clone();
    previewed["options"][1]["preview"] = json!("Nothing is saved.");
    let mut multi = good.clone();
    multi["multiSelect"] = json!(true);
    let elsewhere = question(&f.home.join("Other"), false);
    for changed in [
        &reworded,
        &relabelled,
        &fewer,
        &extra,
        &misdescribed,
        &undescribed,
        &swapped,
        &previewed,
        &multi,
        &elsewhere,
    ] {
        let output = answer(&answered(&f, changed, picked), &f.home);
        assert!(output.is_none(), "{changed}");
    }
    let mut twice = answered(&f, &good, picked);
    twice["tool_input"]["questions"] = json!([good, good]);
    assert!(answer(&twice, &f.home).is_none());
    let mut other_tool = answered(&f, &good, picked);
    other_tool["tool_name"] = json!("Bash");
    assert!(answer(&other_tool, &f.home).is_none());
    let mut other_session = answered(&f, &good, picked);
    other_session["session_id"] = json!("s2");
    assert!(answer(&other_session, &f.home).is_none());
    assert!(!f.home.join(CHOICES_FILE).exists());
}

#[test]
fn an_answer_the_user_did_not_give_saves_nothing() {
    let f = fixture();
    let question = question(&key(&f), false);
    let asked = question["question"].as_str().unwrap().to_owned();
    // The agent can write `answers` into the tool input; only the tool result counts.
    for response in [
        json!({"questions": [question], "answers": {}}),
        json!({"answers": {asked.as_str(): " "}}),
        json!("The user declined to answer"),
        Value::Null,
    ] {
        let mut input = answered(&f, &question, "");
        input["tool_input"]["answers"] = json!({asked.as_str(): "Work in this folder"});
        input["tool_response"] = response;
        assert!(answer(&input, &f.home).is_none(), "{input}");
    }
    let typed = answer(&answered(&f, &question, "you decide"), &f.home).unwrap();
    assert!(text(&typed).contains("nothing was saved"));
    assert!(!f.home.join(CHOICES_FILE).exists());
}

#[test]
fn a_failed_save_shows_the_command_once_and_stops_asking_in_this_session() {
    let f = fixture();
    block_saving(&f);
    let question = question(&key(&f), true);
    let input = answered(&f, &question, "전용 작업 폴더 사용 (권장)");
    let first = text(&answer(&input, &f.home).unwrap());
    let command = save_command(&key(&f), FolderChoice::Workspace);
    assert!(first.contains("was not saved"), "{first}");
    assert!(first.contains(&command), "{first}");
    assert!(!first.contains("Hive saved"), "{first}");
    let second = text(&answer(&input, &f.home).unwrap());
    assert!(second.contains("was not saved"), "{second}");
    assert!(!second.contains(&command), "{second}");
    // A compaction starts the same session again: the answer holds and nothing is asked.
    let again = start(&f);
    assert!(again.contains("already answered `workspace`"), "{again}");
    assert!(!again.contains("ask the user once"), "{again}");
    // Once saving works, the same question saves the answer.
    fs::remove_dir(f.home.join(CHOICES_FILE)).unwrap();
    assert!(text(&answer(&input, &f.home).unwrap()).contains("Hive saved"));
    assert_eq!(saved(&f), Some(FolderChoice::Workspace));
}

#[test]
fn a_folder_that_became_a_project_is_not_given_a_workspace() {
    let f = fixture();
    fs::create_dir(f.folder.join(".hive")).unwrap();
    let question = question(&key(&f), false);
    let input = answered(&f, &question, "Use a workspace folder (Recommended)");
    let output = text(&answer(&input, &f.home).unwrap());
    assert!(output.contains("already a Hive project"), "{output}");
    assert!(!f.home.join(CHOICES_FILE).exists());
}

#[test]
fn the_turn_end_check_follows_an_answer_the_hook_saved() {
    let f = fixture();
    fs::write(f.folder.join("draft.md"), "x").unwrap();
    let end = json!({"session_id": ID, "cwd": f.folder, "stop_hook_active": false});
    assert!(stop(&end, &f.home, TODAY).is_none());
    let question = question(&key(&f), false);
    let input = answered(&f, &question, "Use a workspace folder (Recommended)");
    answer(&input, &f.home).unwrap();
    let reported = stop(&end, &f.home, TODAY).unwrap();
    assert!(reported["reason"].as_str().unwrap().contains("draft.md"));
}

#[test]
fn hosts_without_the_question_hook_get_the_command_route() {
    let folder = Path::new("/work/notes");
    let plain = ask_text(folder, None, false, true);
    assert!(plain.contains("ask the user once"));
    assert!(plain.contains("hive workspace set --target"));
    assert!(plain.contains("do not ask again in this session"));
    assert!(!plain.contains(QUESTION_TOOL));
    assert!(!plain.contains("Hive hook saves"));
}
