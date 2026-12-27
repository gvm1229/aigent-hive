//! `hive knowledge rule-reminder`: decision-time reminder for Claude Code hooks (OV170-076 S16).
//!
//! Stored rules are easy to forget when an agent asks the user something or after a context
//! compaction. This hook re-adds one short reminder at those two moments: `PreToolUse` for the
//! question tool (`AskUserQuestion`) and `SessionStart` with source `compact`. Whether the host
//! shows the added context before the pending question is answered is unverified; it reaches at
//! least the agent's next decision. It only adds context: it never blocks or rewrites the question, never reads the
//! transcript, never persists the hook payload, and prints nothing on any failure or other event.
//! Its only writes: after showing the one-time host-memory notice it records that it was shown,
//! and when a pinned rule matches a question it adds one to a per-day count (no content). At a
//! fresh start it also shows the due knowledge-optimization line (S12), which records the day it
//! was shown in the schedule state; `HIVE_RULE_REMINDER=off` does not turn that line off.
//! `HIVE_RULE_REMINDER=off` turns the rule reminders off, including the saved response-language
//! line (OV170-242) that opens the compaction reminder and every `prompt-context` answer.

use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_STDIN_BYTES: u64 = 1024 * 1024;
/// Upper bound for the injected reminder so it cannot become another source of noise.
pub(super) const MAX_REMINDER_BYTES: usize = 1100;
/// Host question tool whose call receives the reminder.
pub(super) const QUESTION_TOOL: &str = "AskUserQuestion";
pub(super) const ANTIGRAVITY_QUESTION_TOOL: &str = "ask_question";
const OFF_SWITCH: &str = "HIVE_RULE_REMINDER";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReminderHost {
    Claude,
    Antigravity,
}

const QUESTION_EN: &str = "Hive rule reminder before this question: offer selectable options (fixed rule). Ask for approval only for an action an instruction marks as needing approval, and then always ask, except the repeats below (never a stable release); otherwise proceed without asking and report. Only while the `autonomous-workflow` Skill is active: a question halts the whole session, so mid-stage ask only about a blocker of all later work or a seeming reversal of an earlier user decision; if the recommended option is clear, reversible and not approval-required, or this repeats an action the user already approved in this session (same purpose and target, no higher risk), decide and log it; save the rest for the end. Make the question self-contained: what is decided, why it matters and what each option does, never only a number, file or earlier message to look up.";
const QUESTION_KO: &str = "Hive 규칙 상기(질문 직전): 선택지를 주는 질문(고정 규칙). 승인은 지침에 승인 필요로 적힌 행동만 묻고, 아래 승인 반복 말고는 반드시 질문(정식판 출시는 항상). 그 밖은 묻지 않고 진행 후 보고. `autonomous-workflow` Skill이 켜진 동안에만: 질문은 세션 전체를 멈추므로 도중에는 모든 뒷일을 막는 걸림돌과 이전 결정을 뒤집는 듯한 말만 질문; 권장안이 분명하고 되돌릴 수 있으며 승인이 필요 없거나 이 세션에서 이미 승인받은 일의 반복(같은 목적·대상, 위험 증가 없음)이면 정한 뒤 기록, 나머지는 끝에 질문. 질문은 그 자체로 이해되게: 무엇을·왜 정하는지와 선택지마다 결과를 적고, 찾아봐야 하는 번호·파일·이전 메시지만 가리키기 금지.";
const COMPACT_EN: &str = " This session was compacted; reread the always-on rules before deciding, and when the current unit of work is done, suggest starting a new session.";
const COMPACT_KO: &str = " 이 세션은 압축을 거침: 결정 전에 항상 지킬 규칙을 다시 확인하고, 지금 단락의 일이 끝나면 새 세션 시작을 권장.";
/// The saved response language (OV170-242); shown first so a shortened context keeps it.
const LANGUAGE_EN: &str =
    "Response language: English (saved setting). A message in another language does not change it.";
const LANGUAGE_KO: &str = "응답 언어: 한국어(저장된 설정). 다른 언어 메시지로 바뀌지 않음.";
/// Once per pending answer at session start: the host-memory question (OV170-076 S19).
const MEMORY_EN: &str = "Hive setup question (shown once): Claude Code's own auto memory is on, so rules can be saved twice and drift apart. Handle the user's first request first; at the end of that turn ask once, as a self-contained choice question with the reasons from `hive setup --scope user --section tools --claude-memory-off status`: turn it off (recommended; tell them to record memos to keep in Hive first, preview, then apply after approval) or keep it (`decline`). Never change it without the user's answer.";
const MEMORY_KO: &str = "Hive 설정 질문(한 번만 표시): Claude Code 자체 자동 메모리가 켜져 있어 규칙이 두 곳에 따로 쌓일 수 있음. 사용자의 첫 요청을 먼저 처리하고 그 턴 끝에 `hive setup --scope user --section tools --claude-memory-off status`의 이유를 담은 자기완결 선택형 질문으로 한 번 질문: 끄기(권장, 남길 메모는 먼저 Hive 지식에 기록하라고 안내, preview 뒤 승인받아 apply) 또는 그대로 두기(`decline`). 사용자 답 없이 변경 금지.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReminderLanguage {
    En,
    Ko,
    Both,
}

/// The line restating the saved response language, or `None` when the reminders are off or no
/// setup names a language.
pub(super) fn response_language_line(
    language: ReminderLanguage,
    off: bool,
) -> Option<&'static str> {
    match language {
        _ if off => None,
        ReminderLanguage::En => Some(LANGUAGE_EN),
        ReminderLanguage::Ko => Some(LANGUAGE_KO),
        ReminderLanguage::Both => None,
    }
}

/// [`response_language_line`] for the setup stored under this user root.
pub(super) fn saved_language_line(user_root: &Path) -> Option<&'static str> {
    let off = switched_off(std::env::var(OFF_SWITCH).ok().as_deref());
    response_language_line(interface_language(user_root), off)
}

pub(super) fn run_rule_reminder(arguments: &[String]) -> ExitCode {
    let mut host = ReminderHost::Claude;
    let mut stdin_json = false;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--stdin-json" => stdin_json = true,
            "--host" => {
                index += 1;
                match arguments.get(index).map(String::as_str) {
                    Some("claude") => host = ReminderHost::Claude,
                    Some("antigravity") => host = ReminderHost::Antigravity,
                    _ => {
                        eprintln!("usage: hive knowledge rule-reminder [--host claude|antigravity] --stdin-json");
                        return ExitCode::from(2);
                    }
                }
            }
            _ => {
                eprintln!(
                    "usage: hive knowledge rule-reminder [--host claude|antigravity] --stdin-json"
                );
                return ExitCode::from(2);
            }
        }
        index += 1;
    }
    if !stdin_json {
        eprintln!("usage: hive knowledge rule-reminder [--host claude|antigravity] --stdin-json");
        return ExitCode::from(2);
    }
    // The off switch covers the rule reminders; the optimization notice below is separate.
    let off = switched_off(std::env::var(OFF_SWITCH).ok().as_deref());
    let mut input = String::new();
    if std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut input)
        .is_err()
    {
        if host == ReminderHost::Antigravity {
            println!("{{}}");
        }
        return ExitCode::SUCCESS;
    }
    let language = crate::user_install::resolve_user_root_path()
        .ok()
        .map_or(ReminderLanguage::Both, |root| interface_language(&root));
    let pinned = crate::user_install::resolve_user_root_path()
        .ok()
        .map(|root| (pinned_rules(&root, &input), root));
    let user_root = crate::user_install::resolve_user_root_path().ok();
    let (rules, root) = pinned.map_or((Vec::new(), None), |(rules, root)| (rules, Some(root)));
    match host {
        ReminderHost::Claude => {
            if let Some((output, matched)) = (!off)
                .then(|| rule_reminder_with_pins(&input, language, &rules))
                .flatten()
            {
                println!("{output}");
                if matched {
                    if let Some(root) = root {
                        count_pinned_match(&root);
                    }
                }
            } else if let Some(root) = user_root.filter(|_| is_fresh_start(&input)) {
                claude_startup(&root, &input, language, off);
            }
        }
        ReminderHost::Antigravity => {
            if let Some((output, matched)) = (!off)
                .then(|| antigravity_question_reminder(&input, language, &rules))
                .flatten()
            {
                println!("{output}");
                if matched {
                    if let Some(root) = root {
                        count_pinned_match(&root);
                    }
                }
            } else if let Some(root) = user_root.filter(|_| is_antigravity_session_start(&input)) {
                let optimize =
                    super::schedule::reminder(&root, &super::lifetime::today()).is_some();
                let update = update_notice(&root, language);
                if let Some(output) =
                    antigravity_startup_notice(language, optimize, update.as_deref())
                {
                    println!("{output}");
                } else {
                    println!("{{}}");
                }
            } else {
                println!("{{}}");
            }
        }
    }
    ExitCode::SUCCESS
}

/// A fresh Claude Code session start: the one-time memory question, the due optimization line
/// and the unfinished update, as one hook answer.
fn claude_startup(root: &Path, input: &str, language: ReminderLanguage, off: bool) {
    let memory = !off && crate::user_setup::claude_memory::startup_notice_pending(root);
    // Shown at most once a day when the chosen cleanup period has passed (OV170-076 S12).
    let optimize = super::schedule::reminder(root, &super::lifetime::today()).is_some();
    // OV170-103: once per session, the update an older updater left unfinished.
    let update = update_notice(root, language);
    if let Some(output) = startup_notice(input, language, memory, optimize, update.as_deref()) {
        println!("{output}");
        if memory {
            // The notice is shown once; setup and `status` keep the question available.
            crate::user_setup::claude_memory::mark_announced(root);
        }
    }
}

fn is_antigravity_session_start(input: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(input)
        .is_ok_and(|event| event["hookEventName"].as_str() == Some("SessionStart"))
}

/// The unfinished-update line for this session's language (Korean only when the settings say so).
fn update_notice(root: &Path, language: ReminderLanguage) -> Option<String> {
    crate::update_help::next_run_notice(root, language == ReminderLanguage::Ko)
}

pub(super) fn antigravity_startup_notice(
    language: ReminderLanguage,
    optimize: bool,
    update: Option<&str>,
) -> Option<String> {
    if !optimize && update.is_none() {
        return None;
    }
    let mut parts = Vec::new();
    if optimize {
        parts.push(match language {
            ReminderLanguage::En => super::schedule::REMINDER.to_owned(),
            ReminderLanguage::Ko => super::schedule::REMINDER_KO.to_owned(),
            ReminderLanguage::Both => format!(
                "{}\n{}",
                super::schedule::REMINDER,
                super::schedule::REMINDER_KO
            ),
        });
    }
    parts.extend(update.map(str::to_owned));
    let text = parts.join("\n");
    Some(
        serde_json::json!({
            "injectSteps": [{
                "systemMessage": {
                    "systemMessage": text
                }
            }]
        })
        .to_string(),
    )
}

pub(super) fn antigravity_question_reminder(
    input: &str,
    language: ReminderLanguage,
    pinned: &[String],
) -> Option<(String, bool)> {
    let event: serde_json::Value = serde_json::from_str(input).ok()?;
    if event["hookEventName"].as_str() != Some("PreToolUse")
        || event["toolCall"]["name"].as_str() != Some(ANTIGRAVITY_QUESTION_TOOL)
    {
        return None;
    }
    let base = reminder_text(language, false);
    let limit = if language == ReminderLanguage::Both {
        MAX_REMINDER_BYTES * 2
    } else {
        MAX_REMINDER_BYTES
    };
    if base.len() > limit {
        return None;
    }
    let mut text = base;
    let mut matched_flag = false;
    if !pinned.is_empty() {
        let question = event["toolCall"]["args"].to_string();
        let matched = pinned
            .iter()
            .find(|rule| hive_wiki::rule_gate::shared_meaningful_words(rule, &question) >= 2);
        let (heading, applies) = match language {
            ReminderLanguage::Ko => ("\n고정 규칙:", "\n이 질문에 해당할 수 있는 고정 규칙: "),
            _ => (
                "\nPinned rules:",
                "\nA pinned rule that may apply to this question: ",
            ),
        };
        text.push_str(heading);
        for rule in pinned {
            text.push_str("\n- ");
            text.push_str(rule);
        }
        if let Some(rule) = matched {
            matched_flag = true;
            text.push_str(applies);
            text.push_str(rule);
        }
    }
    Some((
        serde_json::json!({
            "decision": "allow",
            "reason": text,
        })
        .to_string(),
        matched_flag,
    ))
}

fn is_fresh_start(input: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(input).is_ok_and(|event| {
        event["hook_event_name"].as_str() == Some("SessionStart")
            && event["source"].as_str() == Some("startup")
    })
}

/// At a fresh session start, the pending host-memory question; `None` for any other event.
#[cfg(test)]
pub(super) fn memory_notice(input: &str, language: ReminderLanguage) -> Option<String> {
    startup_notice(input, language, true, false, None)
}

/// At a fresh session start, the pending host-memory question and the due optimization
/// notice, as one hook answer; `None` for any other event or when neither is pending.
pub(super) fn startup_notice(
    input: &str,
    language: ReminderLanguage,
    memory: bool,
    optimize: bool,
    update: Option<&str>,
) -> Option<String> {
    if !is_fresh_start(input) || !(memory || optimize || update.is_some()) {
        return None;
    }
    let pick = |en: &str, ko: &str| match language {
        ReminderLanguage::En => en.to_owned(),
        ReminderLanguage::Ko => ko.to_owned(),
        ReminderLanguage::Both => format!(
            "{en}
{ko}"
        ),
    };
    let mut parts = Vec::new();
    if memory {
        parts.push(pick(MEMORY_EN, MEMORY_KO));
    }
    if optimize {
        parts.push(pick(
            super::schedule::REMINDER,
            super::schedule::REMINDER_KO,
        ));
    }
    parts.extend(update.map(str::to_owned));
    let text = parts.join(
        "
",
    );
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

/// File that counts, per day, how often a pinned rule matched a question (no content stored).
const MATCH_COUNTS: &str = ".hive/state/rule-reminder-counts.json";

/// Pinned rules for the hook's session: the user-wide ones, then those of the catalog project
/// its working folder belongs to (OV170-107); empty on any read failure.
pub(super) fn pinned_rules(user_root: &Path, input: &str) -> Vec<String> {
    let Ok(store) = hive_wiki::store::RagStore::open(user_root) else {
        return Vec::new();
    };
    let event = serde_json::from_str::<serde_json::Value>(input).unwrap_or_default();
    let cwd = event["cwd"]
        .as_str()
        .or_else(|| event["workspacePaths"][0].as_str());
    let projects = store.load_registry().map_or_else(
        |_| Vec::new(),
        |registry| super::prompt_context::session_projects(&registry, cwd),
    );
    super::lifetime::session_pins(&store, &projects).all()
}

/// Add one to today's match count. Failures are ignored: the hook never blocks.
fn count_pinned_match(user_root: &Path) {
    let path = user_root.join(MATCH_COUNTS);
    let mut counts = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter(|value| value["schema_version"] == 1)
        .unwrap_or_else(|| serde_json::json!({"schema_version": 1, "days": {}}));
    let today = super::lifetime::today();
    let current = counts["days"][&today].as_u64().unwrap_or(0);
    counts["days"][&today] = serde_json::Value::from(current + 1);
    if let Ok(bytes) = serde_json::to_vec_pretty(&counts) {
        let _ = std::fs::create_dir_all(user_root.join(".hive/state"));
        let _ = std::fs::write(path, bytes);
    }
}

/// The reminder with the pinned rules appended, and whether a pinned rule matched the question
/// text (two or more shared meaningful words). Matching is counted, never stored as content.
pub(super) fn rule_reminder_with_pins(
    input: &str,
    language: ReminderLanguage,
    pinned: &[String],
) -> Option<(String, bool)> {
    let output = rule_reminder(input, language)?;
    if pinned.is_empty() {
        return Some((output, false));
    }
    let mut value: serde_json::Value = serde_json::from_str(&output).ok()?;
    let event: serde_json::Value = serde_json::from_str(input).ok()?;
    let question = event["tool_input"].to_string();
    let matched = pinned.iter().find(|rule| {
        event["hook_event_name"] == "PreToolUse"
            && hive_wiki::rule_gate::shared_meaningful_words(rule, &question) >= 2
    });
    let mut text = value["hookSpecificOutput"]["additionalContext"]
        .as_str()?
        .to_owned();
    let (heading, applies) = match language {
        ReminderLanguage::Ko => ("\n고정 규칙:", "\n이 질문에 해당할 수 있는 고정 규칙: "),
        _ => (
            "\nPinned rules:",
            "\nA pinned rule that may apply to this question: ",
        ),
    };
    text.push_str(heading);
    for rule in pinned {
        text.push_str("\n- ");
        text.push_str(rule);
    }
    if let Some(rule) = matched {
        text.push_str(applies);
        text.push_str(rule);
    }
    value["hookSpecificOutput"]["additionalContext"] = serde_json::Value::String(text);
    Some((value.to_string(), matched.is_some()))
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
    let text = match language {
        ReminderLanguage::En => one(QUESTION_EN, COMPACT_EN),
        ReminderLanguage::Ko => one(QUESTION_KO, COMPACT_KO),
        ReminderLanguage::Both => format!(
            "{}\n{}",
            one(QUESTION_EN, COMPACT_EN),
            one(QUESTION_KO, COMPACT_KO)
        ),
    };
    // The caller already honours the off switch for the whole reminder.
    match response_language_line(language, false) {
        Some(line) if compacted => format!("{line}\n{text}"),
        _ => text,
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
        // OV170-327: only while the Skill is active, autonomous work decides clear choices and repeats of an approved action.
        assert!(text.contains("Only while the `autonomous-workflow` Skill is active:"));
        // OV170-426: a possible reversal of an earlier user decision is asked mid-stage too.
        assert!(text.contains("a seeming reversal of an earlier user decision"));
        assert!(text.contains("clear, reversible and not approval-required"));
        assert!(text.contains("repeats an action the user already approved in this session"));
        assert!(!text.contains("compacted"));
        assert!(!output.contains("Build test.13"));
    }

    #[test]
    fn compaction_start_adds_the_new_session_line() {
        let input = json!({"hook_event_name": "SessionStart", "source": "compact"}).to_string();
        let text = context(&rule_reminder(&input, ReminderLanguage::Ko).expect("reminder"));
        assert!(text.contains("승인 필요로 적힌 행동만"));
        assert!(text.contains("`autonomous-workflow` Skill이 켜진 동안에만:"));
        assert!(text.contains("이전 결정을 뒤집는 듯한 말만 질문"));
        assert!(text.contains("이미 승인받은 일의 반복"));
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
    fn the_due_optimization_line_joins_the_startup_notice_only_at_a_fresh_start() {
        let start = json!({"hook_event_name": "SessionStart", "source": "startup"}).to_string();
        let compact = json!({"hook_event_name": "SessionStart", "source": "compact"}).to_string();
        assert_eq!(
            super::startup_notice(&start, ReminderLanguage::En, false, false, None),
            None
        );
        assert_eq!(
            super::startup_notice(&compact, ReminderLanguage::En, false, true, None),
            None
        );
        let alone = context(
            &super::startup_notice(&start, ReminderLanguage::En, false, true, None).expect("due"),
        );
        assert!(alone.contains("optimize plan") && alone.contains("plan.groups"));
        assert!(!alone.contains("claude-memory-off"));
        let both = context(
            &super::startup_notice(&start, ReminderLanguage::Ko, true, true, None).expect("both"),
        );
        assert!(both.contains("끄기(권장") && both.contains("지식 정리 기한 도래"));
    }

    #[test]
    fn an_unfinished_update_is_named_once_at_a_fresh_start() {
        let start = json!({"hook_event_name": "SessionStart", "source": "startup"}).to_string();
        let compact = json!({"hook_event_name": "SessionStart", "source": "compact"}).to_string();
        let line =
            "Aigent Hive: the last update to 0.17.0 did not finish (hive.update-input-pending).";
        let text = context(
            &super::startup_notice(&start, ReminderLanguage::En, false, false, Some(line))
                .expect("update notice"),
        );
        assert_eq!(text, line);
        assert_eq!(
            super::startup_notice(&compact, ReminderLanguage::En, false, false, Some(line)),
            None
        );
        let antigravity =
            super::antigravity_startup_notice(ReminderLanguage::En, false, Some(line))
                .expect("antigravity update notice");
        assert!(antigravity.contains("did not finish"));
    }

    #[test]
    fn pinned_rules_are_appended_and_a_matching_question_is_flagged() {
        let pinned = vec!["Numbered test releases proceed without asking".to_owned()];
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": QUESTION_TOOL,
            "tool_input": {"questions": [{"question": "Build and publish the numbered test release?"}]},
        })
        .to_string();
        let (output, matched) =
            super::rule_reminder_with_pins(&input, ReminderLanguage::En, &pinned).expect("out");
        assert!(matched);
        let text = context(&output);
        assert!(text.contains("Pinned rules:"));
        assert!(text.contains("may apply to this question"));
        let unrelated = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": QUESTION_TOOL,
            "tool_input": {"questions": [{"question": "Which font do you like?"}]},
        })
        .to_string();
        let (_, matched) =
            super::rule_reminder_with_pins(&unrelated, ReminderLanguage::En, &pinned).expect("out");
        assert!(!matched);
        let (_, matched) =
            super::rule_reminder_with_pins(&input, ReminderLanguage::En, &[]).expect("no pins");
        assert!(!matched);
    }

    #[test]
    fn off_switch_accepts_only_explicit_off_words() {
        assert!(switched_off(Some("off")));
        assert!(switched_off(Some(" NO ")));
        assert!(!switched_off(Some("on")));
        assert!(!switched_off(None));
    }

    #[test]
    fn antigravity_question_and_startup_use_protojson() {
        let pinned = vec!["Numbered test releases proceed without asking".to_owned()];
        let input = json!({
            "hookEventName": "PreToolUse",
            "toolCall": {
                "name": super::ANTIGRAVITY_QUESTION_TOOL,
                "args": {"questions": [{"question": "Build and publish the numbered test release?"}]}
            }
        })
        .to_string();
        let (output, matched) =
            super::antigravity_question_reminder(&input, ReminderLanguage::En, &pinned)
                .expect("antigravity reminder");
        assert!(matched);
        let parsed: Value = serde_json::from_str(&output).expect("json");
        assert_eq!(parsed["decision"], "allow");
        assert!(parsed["reason"].as_str().unwrap().contains("Pinned rules:"));

        let startup = super::antigravity_startup_notice(ReminderLanguage::En, true, None)
            .expect("startup notice");
        let parsed_startup: Value = serde_json::from_str(&startup).expect("json");
        assert!(
            parsed_startup["injectSteps"][0]["systemMessage"]["systemMessage"]
                .as_str()
                .unwrap()
                .contains("optimize plan")
        );
        assert_eq!(
            super::antigravity_startup_notice(ReminderLanguage::En, false, None),
            None
        );
    }
}
