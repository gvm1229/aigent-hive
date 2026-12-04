//! `hive knowledge rule-reminder`: decision-time reminder for Claude Code hooks (OV170-076 S16).
//!
//! Stored rules are easy to forget when an agent asks the user something or after a context
//! compaction. This hook re-adds one short reminder at those two moments: `PreToolUse` for the
//! question tool (`AskUserQuestion`) and `SessionStart` with source `compact`. Whether the host
//! shows the added context before the pending question is answered is unverified; it reaches at
//! least the agent's next decision. It only adds context: it never blocks or rewrites the question, never reads the
//! transcript, never persists the hook payload, and prints nothing on any failure or other event.
//! Its only write: after showing the one-time host-memory notice it records that it was shown.
//! `HIVE_RULE_REMINDER=off` turns it off.

use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_STDIN_BYTES: u64 = 1024 * 1024;
/// Upper bound for the injected reminder so it cannot become another source of noise.
pub(super) const MAX_REMINDER_BYTES: usize = 900;
/// Host question tool whose call receives the reminder.
pub(super) const QUESTION_TOOL: &str = "AskUserQuestion";
const OFF_SWITCH: &str = "HIVE_RULE_REMINDER";

const QUESTION_EN: &str = "Hive rule reminder before this question: ask for approval only for an action an instruction marks as needing approval, and then always ask (such as a stable release); otherwise proceed without asking and report. Make the question self-contained: what is decided, why it matters and what each option does, never only a number, file or earlier message the user must look up.";
const QUESTION_KO: &str = "Hive 규칙 상기(질문 직전): 승인은 지침에 승인 필요로 적힌 행동만 묻고, 그런 행동(예: 정식판 출시)은 반드시 질문. 그 밖에는 묻지 않고 진행한 뒤 보고. 질문은 그 자체로 이해되게: 무엇을 정하는지·왜 중요한지·선택지마다 무엇을 하는지 적고, 사용자가 찾아봐야 하는 번호·파일·이전 메시지만 가리키기 금지.";
const COMPACT_EN: &str = " This session was compacted; reread the always-on rules before deciding, and when the current unit of work is done, suggest starting a new session.";
const COMPACT_KO: &str = " 이 세션은 압축을 거침: 결정 전에 항상 지킬 규칙을 다시 확인하고, 지금 단락의 일이 끝나면 새 세션 시작을 권장.";
/// Once per pending answer at session start: the host-memory question (OV170-076 S19).
const MEMORY_EN: &str = "Hive setup question (shown once): Claude Code's own auto memory is on, so rules can be saved twice and drift apart. Handle the user's first request first; at the end of that turn ask once, as a self-contained choice question with the reasons from `hive setup --scope user --section tools --claude-memory-off status`: turn it off (recommended; tell them to record memos to keep in Hive first, preview, then apply after approval) or keep it (`decline`). Never change it without the user's answer.";
const MEMORY_KO: &str = "Hive 설정 질문(한 번만 표시): Claude Code 자체 자동 메모리가 켜져 있어 규칙이 두 곳에 따로 쌓일 수 있음. 사용자의 첫 요청을 먼저 처리하고 그 턴 끝에 `hive setup --scope user --section tools --claude-memory-off status`의 이유를 담은 자기완결 선택형 질문으로 한 번 질문: 끄기(권장, 남길 메모는 먼저 Hive 지식에 기록하라고 안내, preview 뒤 승인받아 apply) 또는 그대로 두기(`decline`). 사용자 답 없이 변경 금지.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReminderLanguage {
    En,
    Ko,
    Both,
}

pub(super) fn run_rule_reminder(arguments: &[String]) -> ExitCode {
    if arguments != ["--stdin-json"] {
        eprintln!("usage: hive knowledge rule-reminder --stdin-json");
        return ExitCode::from(2);
    }
    if switched_off(std::env::var(OFF_SWITCH).ok().as_deref()) {
        return ExitCode::SUCCESS;
    }
    let mut input = String::new();
    if std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut input)
        .is_err()
    {
        return ExitCode::SUCCESS;
    }
    let language = crate::user_install::resolve_user_root_path()
        .ok()
        .map_or(ReminderLanguage::Both, |root| interface_language(&root));
    let user_root = crate::user_install::resolve_user_root_path().ok();
    if let Some(output) = rule_reminder(&input, language) {
        println!("{output}");
    } else if let Some(root) =
        user_root.filter(|root| crate::user_setup::claude_memory::startup_notice_pending(root))
    {
        if let Some(output) = memory_notice(&input, language) {
            println!("{output}");
            // The notice is shown once; setup and `status` keep the question available.
            crate::user_setup::claude_memory::mark_announced(&root);
        }
    }
    ExitCode::SUCCESS
}

/// At a fresh session start, the pending host-memory question; `None` for any other event.
pub(super) fn memory_notice(input: &str, language: ReminderLanguage) -> Option<String> {
    let event: serde_json::Value = serde_json::from_str(input).ok()?;
    if event["hook_event_name"].as_str() != Some("SessionStart")
        || event["source"].as_str() != Some("startup")
    {
        return None;
    }
    let text = match language {
        ReminderLanguage::En => MEMORY_EN.to_owned(),
        ReminderLanguage::Ko => MEMORY_KO.to_owned(),
        ReminderLanguage::Both => format!("{MEMORY_EN}\n{MEMORY_KO}"),
    };
    Some(
        serde_json::json!({
            "hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}
        })
        .to_string(),
    )
}

fn interface_language(user_root: &Path) -> ReminderLanguage {
    let Ok(root) = crate::user_install::open_user_root_for_setup(user_root) else {
        return ReminderLanguage::Both;
    };
    match crate::user_setup::load_operational_config(&root) {
        Ok(Some(config)) => match config.interface_language {
            crate::user_setup::InterfaceLanguage::En => ReminderLanguage::En,
            crate::user_setup::InterfaceLanguage::Ko => ReminderLanguage::Ko,
        },
        _ => ReminderLanguage::Both,
    }
}

/// Return the hook output JSON, or `None` when this event gets no reminder.
pub(super) fn rule_reminder(input: &str, language: ReminderLanguage) -> Option<String> {
    let event: serde_json::Value = serde_json::from_str(input).ok()?;
    let name = event["hook_event_name"].as_str()?;
    let compacted = match name {
        "PreToolUse" if event["tool_name"].as_str() == Some(QUESTION_TOOL) => false,
        "SessionStart" if event["source"].as_str() == Some("compact") => true,
        _ => return None,
    };
    let text = reminder_text(language, compacted);
    // Fail closed on an oversized reminder instead of injecting noise.
    let limit = if language == ReminderLanguage::Both {
        MAX_REMINDER_BYTES * 2
    } else {
        MAX_REMINDER_BYTES
    };
    if text.len() > limit {
        return None;
    }
    Some(
        serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": name,
                "additionalContext": text,
            }
        })
        .to_string(),
    )
}

pub(super) fn reminder_text(language: ReminderLanguage, compacted: bool) -> String {
    let one = |question: &str, compact: &str| {
        if compacted {
            format!("{question}{compact}")
        } else {
            question.to_owned()
        }
    };
    match language {
        ReminderLanguage::En => one(QUESTION_EN, COMPACT_EN),
        ReminderLanguage::Ko => one(QUESTION_KO, COMPACT_KO),
        ReminderLanguage::Both => format!(
            "{}\n{}",
            one(QUESTION_EN, COMPACT_EN),
            one(QUESTION_KO, COMPACT_KO)
        ),
    }
}

fn switched_off(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{
        memory_notice, reminder_text, rule_reminder, switched_off, ReminderLanguage,
        MAX_REMINDER_BYTES, QUESTION_TOOL,
    };
    use serde_json::{json, Value};

    fn context(output: &str) -> String {
        let value: Value = serde_json::from_str(output).expect("json");
        value["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("context")
            .to_owned()
    }

    #[test]
    fn question_tool_receives_exactly_one_reminder() {
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": QUESTION_TOOL,
            "tool_input": {"questions": [{"question": "Build test.13?"}]},
        })
        .to_string();
        let output = rule_reminder(&input, ReminderLanguage::En).expect("reminder");
        let value: Value = serde_json::from_str(&output).expect("json");
        assert_eq!(value["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert!(value["hookSpecificOutput"]
            .get("permissionDecision")
            .is_none());
        let text = context(&output);
        assert_eq!(text.matches("Hive rule reminder").count(), 1);
        assert!(text.contains("always ask"));
        assert!(text.contains("self-contained"));
        assert!(!text.contains("compacted"));
        assert!(!output.contains("Build test.13"));
    }

    #[test]
    fn compaction_start_adds_the_new_session_line() {
        let input = json!({"hook_event_name": "SessionStart", "source": "compact"}).to_string();
        let text = context(&rule_reminder(&input, ReminderLanguage::Ko).expect("reminder"));
        assert!(text.contains("승인 필요로 적힌 행동만"));
        assert!(text.contains("새 세션 시작을 권장"));
    }

    #[test]
    fn other_events_tools_and_bad_input_print_nothing() {
        for input in [
            json!({"hook_event_name": "PreToolUse", "tool_name": "Write"}).to_string(),
            json!({"hook_event_name": "SessionStart", "source": "startup"}).to_string(),
            json!({"hook_event_name": "SessionStart", "source": "resume"}).to_string(),
            json!({"hook_event_name": "UserPromptSubmit", "prompt": "hi"}).to_string(),
            json!({"tool_name": QUESTION_TOOL}).to_string(),
            "not json".to_owned(),
            String::new(),
        ] {
            assert_eq!(
                rule_reminder(&input, ReminderLanguage::Both),
                None,
                "{input}"
            );
        }
    }

    #[test]
    fn every_reminder_stays_within_the_byte_budget() {
        for language in [
            ReminderLanguage::En,
            ReminderLanguage::Ko,
            ReminderLanguage::Both,
        ] {
            for compacted in [false, true] {
                let text = reminder_text(language, compacted);
                let limit = if language == ReminderLanguage::Both {
                    MAX_REMINDER_BYTES * 2
                } else {
                    MAX_REMINDER_BYTES
                };
                assert!(
                    text.len() <= limit,
                    "{language:?} {compacted}: {}",
                    text.len()
                );
            }
        }
    }

    #[test]
    fn memory_notice_appears_only_at_a_fresh_session_start() {
        let start = json!({"hook_event_name": "SessionStart", "source": "startup"}).to_string();
        let text = context(&memory_notice(&start, ReminderLanguage::En).expect("notice"));
        assert!(text.contains("--claude-memory-off status"));
        assert!(text.contains("recommended"));
        assert!(text.len() <= MAX_REMINDER_BYTES);
        for other in [
            json!({"hook_event_name": "SessionStart", "source": "compact"}).to_string(),
            json!({"hook_event_name": "PreToolUse", "tool_name": QUESTION_TOOL}).to_string(),
        ] {
            assert_eq!(memory_notice(&other, ReminderLanguage::Ko), None);
        }
        assert!(memory_notice(&start, ReminderLanguage::Ko)
            .expect("ko")
            .contains("끄기(권장"));
    }

    #[test]
    fn off_switch_accepts_only_explicit_off_words() {
        assert!(switched_off(Some("off")));
        assert!(switched_off(Some(" NO ")));
        assert!(!switched_off(Some("on")));
        assert!(!switched_off(None));
    }
}
