use hive_core::{Ask, Outcome, Progress, Settings, State};

fn ready(state: &State) -> Vec<u32> {
    state.ready().map(|w| w.id).collect()
}

fn ask(text: &str, holds: &[u32], reversible: bool) -> Ask {
    Ask {
        text: text.to_owned(),
        options: vec!["A".to_owned(), "B".to_owned()],
        recommended: Some("A".to_owned()),
        holds: holds.to_vec(),
        reversible,
    }
}

#[test]
fn work_becomes_ready_when_what_it_needs_is_finished() {
    let mut state = State::default();
    let first = state.add_work("Design", vec![]).unwrap();
    let second = state.add_work("Build", vec![first]).unwrap();
    assert_eq!(ready(&state), [first]);
    assert!(state.start_work(second, "s", 3).unwrap_err().contains("waits for w1"));
    state.finish_work(first, false).unwrap();
    assert_eq!(ready(&state), [second]);
    assert_eq!(state.progress(), Progress { done: 1, total: 2 });
    state.finish_work(second, true).unwrap();
    assert_eq!(state.progress(), Progress { done: 1, total: 1 });
    assert!(state.add_work("Loop", vec![9]).is_err());
}

#[test]
fn another_session_sees_where_the_work_stands() {
    let hour = 3600;
    let mut state = State::default();
    let id = state.add_work("Build", vec![]).unwrap();
    state.start_work(id, "a", 3).unwrap();
    state.note_work(id, "the parser is done, tests are next").unwrap();
    state.write_note("login works, logout is next", 10 * hour).unwrap();
    let told = state.briefing("b", &Settings::default(), 12 * hour);
    for part in ["2 hours ago: login works", "the parser is done", "session a", "work release"] {
        assert!(told.contains(part), "{part}: {told}");
    }
    assert!(!state.briefing("a", &Settings::default(), 0).contains("other sessions started"));
    assert!(!state.briefing("b", &Settings::default(), 400 * hour).contains("login works"));
    assert!(state.write_note(" ", 0).is_err());
}

#[test]
fn work_has_one_owner_who_may_not_leave_it() {
    let mut state = State::default();
    let id = state.add_work("Build", vec![]).unwrap();
    state.start_work(id, "a", 3).unwrap();
    state.start_work(id, "a", 3).unwrap();
    assert!(state.start_work(id, "b", 3).unwrap_err().contains("session a"));
    assert!(
        state.stop_reason("a", &Settings::default(), 0).is_some()
            && state.stop_reason("b", &Settings::default(), 0).is_none()
    );
    state.release_work(id).unwrap();
    assert!(state.stop_reason("a", &Settings::default(), 0).is_none());
    state.start_work(id, "b", 3).unwrap();
}

#[test]
fn an_open_question_holds_only_the_work_that_depends_on_it() {
    let mut state = State::default();
    let held = state.add_work("Depends", vec![]).unwrap();
    let free = state.add_work("Free", vec![]).unwrap();
    state.start_work(held, "s", 3).unwrap();
    let question = state.ask(ask("Which one?", &[held], false)).unwrap().id;
    assert_eq!(ready(&state), [free]);
    assert!(
        state.stop_reason("s", &Settings::default(), 0).is_none(),
        "waiting for the user is a reason to stop"
    );
    assert_eq!(state.answer(question, "B").unwrap(), None);
    assert!(state.stop_reason("s", &Settings::default(), 0).is_some());
    assert!(state.answer(question, "A").is_err());
}

#[test]
fn a_reversible_question_goes_on_with_the_recommendation() {
    let mut state = State::default();
    let work = state.add_work("Depends", vec![]).unwrap();
    let question = state.ask(ask("Which one?", &[work], true)).unwrap();
    assert_eq!(question.outcome, Outcome::Assumed("A".to_owned()));
    let id = question.id;
    assert_eq!(ready(&state), [work]);
    assert!(state.briefing("s", &Settings::default(), 0).contains("Going on with: A"));
    assert_eq!(state.answer(id, "B").unwrap(), Some("A".to_owned()));
    assert!(state.unanswered().is_empty());
}

#[test]
fn a_question_must_make_sense() {
    let mut state = State::default();
    let wrong = Ask { recommended: Some("C".to_owned()), ..ask("Which?", &[], false) };
    assert!(state.ask(wrong).is_err());
    assert!(state.ask(Ask { recommended: None, ..ask("Which?", &[], true) }).is_err());
    assert!(state.ask(ask("Which?", &[7], false)).is_err());
    assert!(state.questions.is_empty());
}

#[test]
fn a_long_list_is_cut_and_says_so() {
    let mut state = State::default();
    for number in 0..12 {
        state.add_work(&format!("Item {number}"), vec![]).unwrap();
    }
    let briefing = state.briefing("s", &Settings::default(), 0);
    assert!(briefing.contains("Item 9") && !briefing.contains("Item 10"));
    assert!(briefing.contains("2 more: `hive work list`"));
}

#[test]
fn slots_limit_how_much_runs_at_once() {
    let mut state = State::default();
    for _ in 0..3 {
        state.add_work("Piece", vec![]).unwrap();
    }
    state.start_work(1, "a", 2).unwrap();
    state.start_work(2, "b", 2).unwrap();
    assert!(state.start_work(3, "c", 2).unwrap_err().contains("all 2 slots"));
    state.finish_work(1, false).unwrap();
    state.start_work(3, "c", 2).unwrap();
}

#[test]
fn a_commander_keeps_its_role_and_does_not_leave_ready_work() {
    let mut settings = Settings::default();
    settings.slots = 1;
    let mut state = State { commander: Some("boss".to_owned()), ..State::default() };
    assert!(state.stop_reason("boss", &settings, 0).is_none());
    state.add_work("One", vec![]).unwrap();
    state.add_work("Two", vec![]).unwrap();
    assert!(state.stop_reason("boss", &settings, 0).unwrap().contains("0 of 2 done"));
    assert!(state.stop_reason("other", &settings, 0).is_none());
    state.start_work(1, "worker", 1).unwrap();
    assert!(state.stop_reason("boss", &settings, 0).is_none(), "waiting for a worker is fine");
    assert!(state.briefing("boss", &settings, 0).contains("You lead"));
    assert!(!state.briefing("worker", &settings, 0).contains("You lead"));
}
