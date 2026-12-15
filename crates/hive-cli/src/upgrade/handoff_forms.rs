//! U7: every handoff form an older Hive sends to the new program still parses.
//!
//! The forms live in `tests/fixtures/handoff-forms/` (one file per parent group, read from the
//! old tags with `git show`). `scripts/check-schema-corpus.py` fails when a form file is deleted.
use serde_json::Value;

const FORMS: [(&str, &str); 5] = [
    (
        "a-0.8.0-0.9.4",
        include_str!("../../../../tests/fixtures/handoff-forms/a-0.8.0-0.9.4.json"),
    ),
    (
        "b-0.9.5-0.10.1",
        include_str!("../../../../tests/fixtures/handoff-forms/b-0.9.5-0.10.1.json"),
    ),
    (
        "c-0.10.2-0.13.1",
        include_str!("../../../../tests/fixtures/handoff-forms/c-0.10.2-0.13.1.json"),
    ),
    (
        "d-0.14.0-0.16.1",
        include_str!("../../../../tests/fixtures/handoff-forms/d-0.14.0-0.16.1.json"),
    ),
    (
        "e-0.17.0",
        include_str!("../../../../tests/fixtures/handoff-forms/e-0.17.0.json"),
    ),
];

#[test]
fn every_historical_handoff_form_is_accepted() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().to_str().unwrap().to_owned();
    let mut seen = 0;
    for (name, text) in FORMS {
        let file: Value = serde_json::from_str(text).unwrap();
        assert_eq!(file["schema_version"], 1, "{name}");
        for form in file["forms"].as_array().unwrap() {
            let arguments: Vec<String> = form["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|argument| argument.as_str().unwrap().replace("{user_root}", &root))
                .collect();
            let accepted = match form["entry"].as_str().unwrap() {
                "user-install" => crate::user_install::accepts_handoff(&arguments[1..]),
                "complete-user-update" => {
                    crate::user_setup::accepts_completion_handoff(&arguments[1..])
                }
                other => panic!("{name}: unknown entry {other}"),
            };
            assert!(accepted.is_ok(), "{name} {arguments:?}: {accepted:?}");
            assert_eq!(form["expected"]["exit_code"], 0, "{name}");
            seen += 1;
        }
    }
    assert_eq!(seen, 10);
}
