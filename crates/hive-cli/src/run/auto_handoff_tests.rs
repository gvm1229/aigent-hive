use super::{holds_absolute_path, private_name, replace_block, Work, BLOCK_END, BLOCK_START};

#[test]
fn porcelain_entries_keep_names_with_spaces_and_skip_hive_files() {
    let id = "a".repeat(40);
    let entry =
        |code: &str, path: &str| format!("{code} N... 100644 100644 100644 {id} {id} {path}");
    let text = [
        format!("# branch.oid {id}"),
        "# branch.head main".to_owned(),
        "# branch.ab +2 -0".to_owned(),
        entry("1 .M", "a b.txt"),
        format!("2 R. N... 100644 100644 100644 {id} {id} R100 new name.txt"),
        "old name.txt".to_owned(),
        entry("1 .M", ".hive/runs/run-1/STATUS.md"),
        "? c d.txt".to_owned(),
        "? .hive/".to_owned(),
    ]
    .join("\0");
    let work = Work::parse(&text);
    assert_eq!(work.changed, ["a b.txt", "new name.txt", "c d.txt"]);
    assert_eq!(
        (work.branch.as_deref(), work.ahead),
        (Some("main"), Some(2))
    );
    let without_hive = Work::parse(&text.replace("\0? .hive/", ""));
    assert_eq!(work.fingerprint, without_hive.fingerprint);
    assert_ne!(
        work.fingerprint,
        Work::parse(&text.replace("c d", "e")).fingerprint
    );
}

#[test]
fn private_paths_and_names_are_recognized_without_catching_plain_words() {
    for text in [
        "see /Users/a/b",
        "in C:\\work\\x",
        "`~/notes`",
        "\\\\server\\share",
    ] {
        assert!(holds_absolute_path(text), "{text}");
    }
    for text in [
        "fix: run/resume 정리",
        "use / as root",
        "docs/a.md",
        "feat(a): b (#12)",
    ] {
        assert!(!holds_absolute_path(text), "{text}");
    }
    for name in [
        ".env.local",
        "keys/server.pem",
        "my-credentials.json",
        ".npmrc",
    ] {
        assert!(private_name(name), "{name}");
    }
    assert!(!private_name("src/keyboard.rs"));
}

#[test]
fn the_automatic_block_is_replaced_and_other_text_is_kept() {
    let block = |id: &str| format!("{BLOCK_START}{id} -->\nfacts {id}\n{BLOCK_END}");
    let first = replace_block("before", &block("one"));
    assert_eq!(first, format!("before\n\n{}", block("one")));
    let edited = format!("{first}\nafter");
    assert_eq!(
        replace_block(&edited, &block("two")),
        format!("before\n\n{}\nafter", block("two"))
    );
}
