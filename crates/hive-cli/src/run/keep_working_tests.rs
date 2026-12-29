use super::*;

fn watched() -> Watched {
    Watched {
        plan: PathBuf::from("plan"),
        ..Watched::default()
    }
}

fn checked(exit_code: u8, key: &str, items: &[&str]) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckOpenWork",
        status: "success",
        exit_code,
        code: "hive.open-work-left",
        message: format!("{key}: {}", items.join(", ")),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({ key: items })),
    }
}

fn goes_on(watched: &mut Watched, result: &ActionResult) -> bool {
    matches!(decide(watched, Some(result)), Decision::GoOn(_))
}

#[test]
fn only_work_that_somebody_can_do_keeps_a_turn_going() {
    for key in ["ready", "ask_user_first", "record_not_understood"] {
        assert!(goes_on(&mut watched(), &checked(5, key, &["A"])), "{key}");
    }
    assert_eq!(
        decide(&mut watched(), Some(&checked(0, "ready", &[]))),
        Decision::Rest
    );
    // GitHub without a network, another session's pull request, and a plan that is gone.
    let others = checked(5, "missing_from_record", &["pr:7"]);
    assert_eq!(decide(&mut watched(), Some(&others)), Decision::Rest);
    assert_eq!(
        decide(&mut watched(), Some(&checked(5, "unchecked", &["A"]))),
        Decision::Rest
    );
    assert_eq!(decide(&mut watched(), None), Decision::Rest);
}

#[test]
fn the_same_list_stops_after_two_rounds_and_any_list_after_six() {
    let mut same = watched();
    let list = checked(5, "ready", &["A"]);
    assert!(goes_on(&mut same, &list) && goes_on(&mut same, &list));
    assert_eq!(
        decide(&mut same, Some(&list)),
        Decision::GiveWay("ready: A".to_owned())
    );

    let mut moving = watched();
    let rounds = (0..10)
        .take_while(|round| goes_on(&mut moving, &checked(5, "ready", &[&round.to_string()])))
        .count();
    assert_eq!(rounds, 6);
}

/// Notices of other sessions wake a session again and again, each time as a fresh turn.
#[test]
fn a_list_the_user_was_told_about_holds_no_later_turn() {
    let mut state = watched();
    let list = checked(5, "ready", &["A"]);
    let mut rounds = 0;
    for _ in 0..20 {
        (state.rounds, state.same) = (0, 0);
        while goes_on(&mut state, &list) {
            rounds += 1;
        }
    }
    assert_eq!(rounds, 2);
    // Something new to do is another matter, up to the limit of a day.
    let (mut rounds, mut notices) = (0, 0);
    for wake in 0..100 {
        (state.rounds, state.same) = (0, 0);
        loop {
            match decide(&mut state, Some(&checked(5, "ready", &[&wake.to_string()]))) {
                Decision::GoOn(_) => rounds += 1,
                Decision::GiveWay(_) => {
                    notices += 1;
                    break;
                }
                Decision::Rest => break,
            }
        }
    }
    assert!(rounds <= 30, "{rounds}");
    // Past the limit of the day the user hears of it once, not at every wake.
    assert!(notices <= 12, "{notices}");
}
