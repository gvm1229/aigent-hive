//! Pinned rules reach every prompt, with the session project's own pinned rules (OV170-107).

use super::*;

fn raw_remember(arguments: &[String]) -> KnowledgeResult {
    crate::knowledge::remember::run_remember(arguments).expect("remember result")
}

fn user_with_wiki() -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), true);
    write_empty_knowledge(user.path());
    user
}

fn context(user: &Path, prompt: &str, cwd: &Path) -> Option<String> {
    let event = json!({
        "prompt": prompt,
        "hook_event_name": "UserPromptSubmit",
        "cwd": cwd.to_string_lossy(),
    });
    prompt_context::prompt_context(&event.to_string(), user).map(|output| {
        serde_json::from_str::<Value>(&output).expect("hook JSON")["hookSpecificOutput"]
            ["additionalContext"]
            .as_str()
            .expect("context")
            .to_owned()
    })
}

const GLOBAL_RULE: &str =
    "At each milestone the agent ends the session and continues in a fresh one.";
const PROJECT_RULE: &str = "Run the shopfront smoke suite before every push.";

/// A user root with one pinned global rule and a project `shopfront` with one pinned rule.
fn pinned_world(user: &Path, parent: &Path) -> PathBuf {
    let global = raw_remember(&statement(
        user,
        GLOBAL_RULE,
        "session-per-milestone",
        "workflow/autonomy",
        &["--scope", "global", "--pin", "yes"],
    ));
    assert_eq!(global.status, "success", "{:?}", global.data);
    let folder = parent.join("shopfront");
    fs::create_dir_all(folder.join("src/deep")).expect("project folder");
    write_empty_knowledge(&folder);
    write_project_harness(&folder);
    let project = raw_remember(&statement(
        user,
        PROJECT_RULE,
        "shopfront-smoke",
        "testing/smoke",
        &[
            "--scope",
            "project",
            "--target",
            &folder.to_string_lossy(),
            "--pin",
            "yes",
        ],
    ));
    assert_eq!(project.status, "success", "{:?}", project.data);
    folder
}

#[test]
fn pinned_rules_reach_a_prompt_that_matches_nothing() {
    let user = user_with_wiki();
    let parent = temp_root();
    let elsewhere = temp_root();
    pinned_world(user.path(), parent.path());
    let text = context(user.path(), "zzqx unrelated words", elsewhere.path())
        .expect("pinned rules are always added");
    assert!(
        text.contains("Pinned rules the user marked to keep at all times"),
        "{text}"
    );
    assert!(text.contains(GLOBAL_RULE), "{text}");
    // Outside the project its pinned rule stays out.
    assert!(!text.contains(PROJECT_RULE), "{text}");
    assert!(!text.contains("Pinned rules of this project"), "{text}");
}

#[test]
fn the_session_projects_pinned_rules_join_from_any_folder_inside_it() {
    let user = user_with_wiki();
    let parent = temp_root();
    let folder = pinned_world(user.path(), parent.path());
    for cwd in [folder.clone(), folder.join("src/deep")] {
        let text = context(user.path(), "zzqx unrelated words", &cwd).expect("context");
        assert!(
            text.contains("Pinned rules of this project:"),
            "{}: {text}",
            cwd.display()
        );
        assert!(text.contains(PROJECT_RULE), "{text}");
        assert!(text.contains(GLOBAL_RULE), "{text}");
    }
}

#[test]
fn a_pinned_rule_found_by_the_search_is_shown_once() {
    let user = user_with_wiki();
    let parent = temp_root();
    let elsewhere = temp_root();
    pinned_world(user.path(), parent.path());
    let text = context(
        user.path(),
        "milestone session fresh agent ends continues",
        elsewhere.path(),
    )
    .expect("context");
    assert_eq!(text.matches(GLOBAL_RULE).count(), 1, "{text}");
}

#[test]
fn without_pins_a_prompt_that_matches_nothing_adds_nothing() {
    let user = user_with_wiki();
    let elsewhere = temp_root();
    let stored = raw_remember(&statement(
        user.path(),
        "Prefer short commit subjects.",
        "short-subjects",
        "git/commits",
        &["--scope", "global"],
    ));
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    assert_eq!(
        context(user.path(), "zzqx unrelated words", elsewhere.path()),
        None
    );
}

#[test]
fn the_question_reminder_lists_the_session_projects_pins() {
    let user = user_with_wiki();
    let parent = temp_root();
    let folder = pinned_world(user.path(), parent.path());
    let inside =
        json!({"hook_event_name": "PreToolUse", "cwd": folder.to_string_lossy()}).to_string();
    let rules = rule_reminder::pinned_rules(user.path(), &inside);
    assert_eq!(rules, vec![GLOBAL_RULE.to_owned(), PROJECT_RULE.to_owned()]);
    let outside = temp_root();
    let elsewhere =
        json!({"hook_event_name": "PreToolUse", "cwd": outside.path().to_string_lossy()})
            .to_string();
    assert_eq!(
        rule_reminder::pinned_rules(user.path(), &elsewhere),
        vec![GLOBAL_RULE.to_owned()]
    );
}

#[test]
fn an_ended_temporary_pinned_rule_is_not_delivered() {
    let user = user_with_wiki();
    let elsewhere = temp_root();
    let stored = raw_remember(&statement(
        user.path(),
        "Freeze payment deploys during the audit.",
        "audit-freeze",
        "deployment/freeze",
        &[
            "--scope",
            "global",
            "--pin",
            "yes",
            "--expires-at",
            "2026-01-01",
        ],
    ));
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    let text = context(user.path(), "zzqx unrelated words", elsewhere.path());
    assert!(
        text.as_deref()
            .is_none_or(|text| !text.contains("Freeze payment deploys")),
        "{text:?}"
    );
}
