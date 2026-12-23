//! OV170-263: OT-1 to OT-4. OT-5 and OT-6 are contract tests in `tests/conformance/contracts/`.

use super::{title_output, MAX_REQUEST_CHARS};
use serde_json::{json, Value};

fn event(prompt: &str, title: Option<&str>) -> Value {
    let mut event = json!({
        "session_id": "s1",
        "transcript_path": "/tmp/s1.jsonl",
        "cwd": "/work/demo",
        "permission_mode": "default",
        "hook_event_name": "UserPromptSubmit",
        "prompt": prompt,
    });
    if let Some(title) = title {
        event["session_title"] = json!(title);
    }
    event
}

fn title(prompt: &str, current: Option<&str>) -> Option<String> {
    let output = title_output(&event(prompt, current).to_string())?;
    let output: Value = serde_json::from_str(&output).expect("hook JSON");
    let specific = output["hookSpecificOutput"].as_object().expect("output");
    assert_eq!(output.as_object().unwrap().len(), 1, "{output}");
    assert_eq!(specific.len(), 2, "{output}");
    assert_eq!(specific["hookEventName"], "UserPromptSubmit");
    Some(specific["sessionTitle"].as_str().expect("title").to_owned())
}

#[test]
fn ot1_orchestrator_call_puts_the_mark_before_the_current_title() {
    for prompt in [
        "/aigent-hive:orchestrator",
        "/aigent-hive:orchestrator finish the plan",
        "/orchestrator finish the plan",
        "  /orchestrator\nfinish the plan",
    ] {
        assert_eq!(
            title(prompt, Some("Release 1.0")).as_deref(),
            Some("[orchestrator] Release 1.0"),
            "{prompt}"
        );
    }
}

#[test]
fn ot2_marked_title_is_left_alone() {
    for current in ["[orchestrator] Release 1.0", "[orchestrator]"] {
        assert_eq!(title("/orchestrator go on", Some(current)), None);
    }
}

#[test]
fn ot3_other_skills_and_ordinary_messages_print_nothing() {
    for prompt in [
        "",
        "hello",
        "/aigent-hive:orchestrator-cloud run",
        "/orchestrator-cloud",
        "/orchestrators",
        "/other:orchestrator run",
        "/aigent-hive:overclock",
        "please use /orchestrator here",
        "how does orchestrator work?",
        "<pasted_content id=\"1\">\n/orchestrator\n</pasted_content id=\"1\">",
    ] {
        assert_eq!(title(prompt, Some("Release 1.0")), None, "{prompt}");
        assert_eq!(title(prompt, None), None, "{prompt}");
    }
}

#[test]
fn ot4_errors_print_nothing_and_a_missing_title_gets_a_short_one() {
    let mut wrong_event = event("/orchestrator", None);
    wrong_event["hook_event_name"] = json!("Stop");
    let mut wrong_title = event("/orchestrator", None);
    wrong_title["session_title"] = json!(7);
    let mut no_prompt = event("/orchestrator", None);
    no_prompt.as_object_mut().unwrap().remove("prompt");
    for input in [
        String::new(),
        "not json".to_owned(),
        "[]".to_owned(),
        wrong_event.to_string(),
        wrong_title.to_string(),
        no_prompt.to_string(),
    ] {
        assert_eq!(title_output(&input), None, "{input}");
    }

    // The first prompt of a new session carries no `session_title`.
    let first = "/aigent-hive:orchestrator  finish   the plan\nmore detail";
    for current in [None, Some(""), Some("  ")] {
        assert_eq!(
            title(first, current).as_deref(),
            Some("[orchestrator] finish the plan")
        );
    }
    assert_eq!(
        title("/orchestrator", None).as_deref(),
        Some("[orchestrator] demo")
    );
    let mut windows = event("/orchestrator", None);
    windows["cwd"] = json!("C:\\work\\demo\\");
    assert!(title_output(&windows.to_string())
        .unwrap()
        .contains("[orchestrator] demo"));
    windows.as_object_mut().unwrap().remove("cwd");
    assert!(title_output(&windows.to_string())
        .unwrap()
        .contains("\"[orchestrator]\""));

    let long = title(&format!("/orchestrator {}", "가".repeat(500)), None).unwrap();
    let request = long.strip_prefix("[orchestrator] ").unwrap();
    assert_eq!(request.chars().count(), MAX_REQUEST_CHARS);
    assert!(request.ends_with('…'));
}
