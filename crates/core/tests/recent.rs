use hive_core::{Message, Recent};

fn message(session: &str, at: u64, text: &str) -> Message {
    Message { host: "Codex".into(), session: session.into(), at, text: text.into() }
}

#[test]
fn only_the_last_five_messages_are_kept() {
    let folder = tempfile::tempdir().unwrap();
    let mut recent = Recent::read(folder.path()).unwrap();
    for n in 0..8 {
        assert!(recent.add(message("a", n, &format!("message {n}"))));
    }
    assert!(!recent.add(message("a", 9, "message 7")), "a host may send one message twice");
    assert!(!recent.add(message("a", 9, "  ")));
    recent.write(folder.path()).unwrap();
    let texts: Vec<String> =
        Recent::read(folder.path()).unwrap().messages.into_iter().map(|m| m.text).collect();
    assert_eq!(texts, ["message 3", "message 4", "message 5", "message 6", "message 7"]);
}

#[test]
fn a_host_that_repeats_a_message_does_not_push_others_out() {
    let mut recent = Recent::default();
    for (session, text) in [("a", "x"), ("b", "y"), ("a", "x"), ("b", "z"), ("a", "x")] {
        recent.add(message(session, 0, text));
    }
    let texts: Vec<&str> = recent.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["x", "y", "z"]);
}

#[test]
fn old_messages_are_forgotten() {
    let week = 7 * 24 * 60 * 60;
    let mut recent = Recent::default();
    recent.add(message("a", 0, "old"));
    assert!(recent.handover("b", week - 1).is_some());
    assert_eq!(recent.handover("b", week), None);
    recent.add(message("b", week, "new"));
    assert_eq!(recent.messages.len(), 1);
    let folder = tempfile::tempdir().unwrap();
    recent.write(folder.path()).unwrap();
    Recent::forget(folder.path()).unwrap();
    Recent::forget(folder.path()).unwrap();
    assert_eq!(Recent::read(folder.path()).unwrap(), Recent::default());
}

#[test]
fn another_session_learns_what_the_user_last_wanted() {
    let mut recent = Recent::default();
    assert_eq!(recent.handover("b", 0), None);
    recent.add(message("old", 0, "something else"));
    recent.add(message("a", 60, "fix the\nlogin"));
    recent.add(message("a", 120, &"가".repeat(2000)));
    assert_eq!(recent.handover("a", 120), None, "the session that wrote it already knows");
    let text = recent.handover("b", 120 + 7200).unwrap();
    assert!(text.contains("in Codex, 2 hours ago") && text.contains("- fix the login"));
    assert!(!text.contains("something else"));
    assert!(text.chars().count() < 1000);
}
