use super::*;

fn watched() -> Watched {
    Watched {
        schema_version: 1,
        plan: PathBuf::from("plan"),
        record: PathBuf::from("record"),
        rounds: 0,
        same: 0,
        list: String::new(),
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
    for key in [
        "ready",
        "ask_user_first",
        "record_not_understood",
        "missing_from_record",
    ] {
        assert!(goes_on(&mut watched(), &checked(5, key, &["A"])), "{key}");
    }
    assert_eq!(
        decide(&mut watched(), Some(&checked(0, "ready", &[]))),
        Decision::Rest
    );
    // GitHub without a network, and a plan that is gone.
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
