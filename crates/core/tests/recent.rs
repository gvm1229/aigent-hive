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
