use hive_core::{Scope, Settings, State, Status, Trigger};

fn session(id: &str) -> Scope {
    Scope::Session(id.to_owned())
}

#[test]
fn only_unmet_work_holds_a_stop() {
    let mut state = State::default();
    state.commit("Answer briefly", Scope::Project, Trigger::Always, None).unwrap();
    assert!(state.stop_reason("s", &Settings::default()).is_none());
    let id = state.commit("Run the tests", Scope::Project, Trigger::BeforeStop, None).unwrap();
    assert!(state.stop_reason("s", &Settings::default()).unwrap().contains("Run the tests"));
    state.close(id, Status::Done).unwrap();
    assert!(state.stop_reason("s", &Settings::default()).is_none());
    assert!(state.briefing("s", &Settings::default()).contains("Answer briefly"));
}

#[test]
fn a_new_instruction_replaces_the_one_it_supersedes() {
    let mut state = State::default();
    let old = state.commit("Stop at 80%", Scope::Project, Trigger::Always, None).unwrap();
    let new = state.commit("Never stop", Scope::Project, Trigger::Always, Some(old)).unwrap();
    let texts: Vec<&str> = state.binding(None).iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["Never stop"]);
    assert_eq!(state.commitments[0].status, Status::Superseded(new));
    assert!(state.commit("Again", Scope::Project, Trigger::Always, Some(old)).is_err());
}

#[test]
fn a_session_instruction_binds_that_session_and_outranks_the_project() {
    let mut state = State::default();
    state.commit("Mine", session("a"), Trigger::BeforeStop, None).unwrap();
    state.commit("Older", Scope::Project, Trigger::Always, None).unwrap();
    state.commit("Newer", Scope::Project, Trigger::Always, None).unwrap();
    let seen = |id| state.binding(Some(id)).iter().map(|c| c.text.clone()).collect::<Vec<_>>();
    assert_eq!(seen("a"), ["Mine", "Newer", "Older"]);
    assert_eq!(seen("b"), ["Newer", "Older"]);
    assert!(
        state.stop_reason("a", &Settings::default()).is_some()
            && state.stop_reason("b", &Settings::default()).is_none()
    );
}
