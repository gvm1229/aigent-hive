use hive_core::Seen;

#[test]
fn a_session_is_told_once_until_it_loses_its_memory() {
    let folder = tempfile::tempdir().unwrap();
    let first = |session: &str| {
        let mut seen = Seen::read(folder.path()).unwrap();
        let first = seen.first(session, "fact font");
        seen.write().unwrap();
        first
    };
    assert_eq!([first("a"), first("a"), first("ab")], [true, false, true]);
    let mut seen = Seen::read(folder.path()).unwrap();
    assert_eq!(seen.find("a", "fact "), Some("font"));
    assert_eq!(seen.find("b", "fact "), None);
    seen.forget("a");
    seen.write().unwrap();
    assert_eq!([first("a"), first("ab")], [true, false]);
}

#[test]
fn a_project_with_many_sessions_still_says_things_once() {
    let folder = tempfile::tempdir().unwrap();
    for session in 0..300 {
        let mut seen = Seen::read(folder.path()).unwrap();
        for name in ["host claude", "head abc"] {
            seen.first(&format!("s{session}"), name);
        }
        seen.write().unwrap();
    }
    let mut seen = Seen::read(folder.path()).unwrap();
    assert!(seen.first("s299", "fact a"));
    seen.write().unwrap();
    let mut seen = Seen::read(folder.path()).unwrap();
    assert!(!seen.first("s299", "fact a"));
    assert_eq!(seen.find("s299", "host "), Some("claude"));
    assert_eq!(seen.find("s0", "host "), None, "the oldest session went");
}
