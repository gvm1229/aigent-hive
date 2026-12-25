//! OV170-282 with the real program: the line for another computer works exactly as Hive and the
//! guide print it. Without a finished first setup nothing starts and nothing is reached.

mod support;

use serde_json::Value;

fn run(arguments: &[&str]) -> Value {
    let home = tempfile::tempdir().unwrap();
    let output = support::hive()
        .args(arguments)
        .args(["--output", "json"])
        .current_dir(home.path())
        .env("USERPROFILE", home.path())
        .env("HOME", home.path())
        .output()
        .expect("hive runs");
    let text = String::from_utf8(output.stdout).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("{arguments:?}: {text}"))
}

#[test]
fn the_line_for_another_computer_needs_no_scope() {
    for service in ["neon", "mongodb", "supabase"] {
        let result = run(&["setup", "--join", service]);
        assert_eq!(result["code"], "hive.cloud-setup-first", "{result}");
    }
    let result = run(&["setup", "--join"]);
    assert_eq!(result["code"], "hive.cloud-service-question", "{result}");
    let result = run(&["setup", "--join", "unsure"]);
    assert_eq!(result["code"], "hive.cloud-account-question", "{result}");
    let screen = result["message"].as_str().unwrap();
    assert!(
        screen.contains("/docs/guides/multiple-computers"),
        "{screen}"
    );
}
