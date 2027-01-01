use hive_core::{Scope, Settings, State, Status, Trigger};

fn session(id: &str) -> Scope {
    Scope::Session(id.to_owned())
}

#[test]
fn only_unmet_work_holds_a_stop() {
    let mut state = State::default();
    state.commit("Answer briefly", Scope::Project, Trigger::Always, None).unwrap();
    assert!(state.stop_reason("s", &Settings::default(), 0).is_none());
    let id = state.commit("Run the tests", Scope::Project, Trigger::BeforeStop, None).unwrap();
    assert!(state.stop_reason("s", &Settings::default(), 0).unwrap().contains("Run the tests"));
    state.meet(id, Some("s")).unwrap();
    assert!(state.stop_reason("s", &Settings::default(), 0).is_none());
    assert!(state.briefing("s", &Settings::default(), 0).contains("Answer briefly"));
}

#[test]
fn one_session_cannot_end_an_instruction_for_the_others() {
    let mut state = State::default();
    let standing = state.commit("Answer briefly", Scope::Project, Trigger::Always, None).unwrap();
    let check = state.commit("Run the tests", Scope::Project, Trigger::BeforeStop, None).unwrap();
    assert!(state.meet(standing, Some("a")).is_err());
    assert!(state.meet(check, None).is_err());
    state.meet(check, Some("a")).unwrap();
    assert!(state.stop_reason("a", &Settings::default(), 0).is_none());
    assert!(state.stop_reason("b", &Settings::default(), 0).is_some());
    assert!(state.briefing("a", &Settings::default(), 0).contains("Run the tests"));
    state.close(check, Status::Withdrawn).unwrap();
    assert!(state.stop_reason("b", &Settings::default(), 0).is_none());

    let own = state.commit("Mine", session("a"), Trigger::BeforeStop, None).unwrap();
    state.meet(own, None).unwrap();
    assert!(state.stop_reason("a", &Settings::default(), 0).is_none());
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
        state.stop_reason("a", &Settings::default(), 0).is_some()
            && state.stop_reason("b", &Settings::default(), 0).is_none()
    );
}
