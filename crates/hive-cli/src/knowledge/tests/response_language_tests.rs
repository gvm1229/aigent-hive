//! The saved response language is restated on every prompt and after compaction (OV170-241).

use super::*;
use prompt_context::PromptContextHost;
use rule_reminder::{response_language_line, ReminderLanguage};

const KO: &str = "응답 언어: 한국어(저장된 설정). 다른 언어 메시지로 바뀌지 않음.";
const EN: &str =
    "Response language: English (saved setting). A message in another language does not change it.";
/// Claude Code turns a longer hook text into a file path plus a short preview.
const CLAUDE_CONTEXT_CHARS: usize = 10_000;

fn user(language: &str, wiki_enabled: bool) -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), wiki_enabled);
    let setup = user.path().join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&setup).expect("setup").replace(
        "interface_language: en",
        &format!("interface_language: {language}"),
    );
    fs::write(&setup, text).expect("setup language");
    write_empty_knowledge(user.path());
    user
}

fn claude(user: &Path, prompt: &str) -> Option<String> {
    let event = json!({
        "prompt": prompt,
        "hook_event_name": "UserPromptSubmit",
        "cwd": user.to_string_lossy(),
    });
    prompt_context::prompt_context(&event.to_string(), user).map(|output| {
        serde_json::from_str::<Value>(&output).expect("hook JSON")["hookSpecificOutput"]
            ["additionalContext"]
            .as_str()
            .expect("context")
            .to_owned()
    })
}

#[test]
fn a_prompt_that_matches_nothing_still_restates_the_language() {
    for (language, line) in [("ko", KO), ("en", EN)] {
        for wiki_enabled in [true, false] {
            let user = user(language, wiki_enabled);
            for prompt in ["zzqx unrelated words", "   "] {
                let text = claude(user.path(), prompt).expect("language line");
                assert_eq!(text.trim_end(), line, "wiki {wiki_enabled}, {prompt:?}");
            }
        }
    }
}

#[test]
fn the_language_line_comes_before_pins_and_hits() {
    for (language, line) in [("ko", KO), ("en", EN)] {
        let user = user(language, true);
        for index in 0..5 {
            let stored = remember::run_remember(&statement(
                user.path(),
                &format!("Commit subjects stay short rule {index} {}", "x".repeat(60)),
                &format!("short-subjects-{index}"),
                "git/commits",
                &[
                    "--scope",
                    "global",
                    "--pin",
                    if index == 0 { "yes" } else { "no" },
                ],
            ))
            .expect("remember");
            assert_eq!(stored.status, "success", "{:?}", stored.data);
        }
        let text = claude(user.path(), "how short are commit subjects").expect("context");
        assert_eq!(text.lines().next(), Some(line), "{text}");
        assert_eq!(text.matches(line).count(), 1, "{text}");
        assert!(text.contains("Pinned rules the user marked"), "{text}");
        assert!(text.contains("Aigent Hive knowledge"), "{text}");
        assert!(text.chars().count() < CLAUDE_CONTEXT_CHARS);
    }
}

#[test]
fn antigravity_restates_the_language_once_per_prompt() {
    let user = user("ko", true);
    let run = |invocation: u64| {
        let event = json!({
            "invocationNum": invocation,
            "lastUserInput": "zzqx unrelated words",
            "workspacePaths": [user.path().to_string_lossy()],
        });
        prompt_context::prompt_context_for_host(
            &event.to_string(),
            user.path(),
            PromptContextHost::Antigravity,
        )
    };
    let output: Value = serde_json::from_str(&run(0).expect("language line")).expect("JSON");
    let text = output["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .expect("message");
    assert_eq!(text.trim_end(), KO);
    assert_eq!(run(1), None);
}

#[test]
fn compaction_restates_the_language_first_and_a_question_does_not() {
    let compact = json!({"hook_event_name": "SessionStart", "source": "compact"}).to_string();
    let question =
        json!({"hook_event_name": "PreToolUse", "tool_name": rule_reminder::QUESTION_TOOL})
            .to_string();
    for (language, line) in [(ReminderLanguage::Ko, KO), (ReminderLanguage::En, EN)] {
        let output = rule_reminder::rule_reminder(&compact, language).expect("reminder");
        let output: Value = serde_json::from_str(&output).expect("JSON");
        let text = output["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("context");
        assert_eq!(text.lines().next(), Some(line), "{text}");
        assert!(text.len() <= rule_reminder::MAX_REMINDER_BYTES);
        let output = rule_reminder::rule_reminder(&question, language).expect("reminder");
        assert!(!output.contains(line), "{output}");
    }
}

#[test]
fn the_line_is_short_and_silent_when_off_or_unknown() {
    assert_eq!(
        response_language_line(ReminderLanguage::Ko, false),
        Some(KO)
    );
    assert_eq!(
        response_language_line(ReminderLanguage::En, false),
        Some(EN)
    );
    assert!(KO.len() < 200 && EN.len() < 200);
    for language in [ReminderLanguage::Ko, ReminderLanguage::En] {
        assert_eq!(response_language_line(language, true), None);
    }
    assert_eq!(response_language_line(ReminderLanguage::Both, false), None);
    // Without a readable setup there is no saved language to restate.
    let bare = temp_root();
    assert_eq!(claude(bare.path(), "zzqx unrelated words"), None);
}
