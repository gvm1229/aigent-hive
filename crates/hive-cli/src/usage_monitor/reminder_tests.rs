//! UI-1 to UI-6 of plan OV170-258. UI-7 (run time) starts the program: `tests/usage_reminder.rs`.
//! Temporary folders and made-up values only; no host, network or real quota.
use super::*;
use std::fs;

const NOW: u64 = 2_000_000_000;
const FIVE_HOUR_RESET: u64 = NOW + 3 * 3600;
const WEEKLY_RESET: u64 = NOW + 4 * 86_400;
const SESSION: &str = "84e74894-b93d-4c4b-b0d1-70334c54dc5b";
const EVENTS: [Event; 3] = [
    Event::ClaudePostToolBatch,
    Event::CodexPostToolUse,
    Event::AntigravityPreInvocation,
];

fn home_with(language: &str, reminder: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".hive/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("user-setup.yml"),
        format!(
            "schema_version: 1\ninterface_language: {language}\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\n  - claude\n  - antigravity\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n{reminder}"
        ),
    )
    .unwrap();
    home
}

fn every_app(language: &str) -> tempfile::TempDir {
    home_with(
        language,
        "  wrap_up_reminder:\n    apps: [codex, claude, antigravity]\n",
    )
}

fn store(home: &Path, tool: &str, at: u64, five_hour: f64, weekly: f64) {
    let reading = ToolReading::new(tool, "test", at)
        .with_limit(Limit::FiveHour, five_hour, FIVE_HOUR_RESET)
        .with_limit(Limit::Weekly, weekly, WEEKLY_RESET);
    assert!(reading::write(home, &reading, reading.observed_at_unix_seconds).unwrap());
}

fn input(session: &str, agent: Option<&str>) -> HookInput {
    HookInput {
        session_id: Some(session.to_owned()),
        agent_id: agent.map(str::to_owned),
        ..HookInput::default()
    }
}

fn say(home: &Path, now: u64) -> Option<String> {
    say_to(home, SESSION, None, now)
}

fn say_to(home: &Path, session: &str, agent: Option<&str>, now: u64) -> Option<String> {
    let answer = decide(
        Event::ClaudePostToolBatch,
        &input(session, agent),
        home,
        now,
    )?;
    Some(
        answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

/// OV170-240 A2: the reminder reads `rate_limits` of its hook input like the other hooks. A
/// field that is absent or has an unknown shape changes nothing.
#[test]
fn rate_limits_in_the_hook_input_come_before_the_stored_reading() {
    let answer = |home: &Path, event: Event, limits: Value| {
        let mut given = input(SESSION, None);
        given.rate_limits = limits;
        decide(event, &given, home, NOW).map(|answer| answer.to_string())
    };
    let window = |used: f64| json!({"used_percentage": used, "resets_at": WEEKLY_RESET});
    let claude = Event::ClaudePostToolBatch;
    let low = json!({"seven_day": window(98.0)});
    let empty = every_app("en");
    for ignored in [Value::Null, json!("unknown shape"), json!({"seven_day": 3})] {
        assert_eq!(answer(empty.path(), claude, ignored), None);
    }
    assert_eq!(
        answer(empty.path(), Event::CodexPostToolUse, low.clone()),
        None
    );
    let said = answer(empty.path(), claude, low).unwrap();
    assert!(said.contains("weekly limit has 2% left"), "{said}");
    // A newer healthy value wins over the stored one; a limit left out keeps the stored value.
    let stored = every_app("en");
    store(stored.path(), "claude", NOW - 60, 60.0, 2.0);
    let healthy = json!({"seven_day": window(10.0)});
    assert_eq!(answer(stored.path(), claude, healthy), None);
    let other = json!({"five_hour": {"used_percentage": 10.0, "resets_at": FIVE_HOUR_RESET}});
    let said = answer(stored.path(), claude, other).unwrap();
    assert!(said.contains("weekly limit has 2% left"), "{said}");
    // The same input as the host would send it.
    let parsed: HookInput =
        serde_json::from_str(r#"{"session_id": "s", "rate_limits": {"seven_day": null}}"#).unwrap();
    assert!(parsed.rate_limits.is_object());
}

#[test]
fn ui_1_stage_boundaries() {
    let settings = WrapUpReminder::default();
    for (remaining, expected) in [
        (100.0, None),
        (20.1, None),
        (20.0, Some(Stage::SlowDown)),
        (3.1, Some(Stage::SlowDown)),
        (3.0, Some(Stage::WrapUp)),
        (0.1, Some(Stage::WrapUp)),
        (0.0, Some(Stage::PaidUsage)),
    ] {
        assert_eq!(stage(&settings, remaining, None), expected, "{remaining}");
    }
    // Paid usage known to be off: nothing is spent, so the last request is to wrap up.
    assert_eq!(stage(&settings, 0.0, Some(false)), Some(Stage::WrapUp));
    let changed = WrapUpReminder {
        slow_down_remaining_percent: 40,
        wrap_up_remaining_percent: 10,
        ..WrapUpReminder::default()
    };
    assert_eq!(stage(&changed, 40.0, None), Some(Stage::SlowDown));
    assert_eq!(stage(&changed, 10.0, None), Some(Stage::WrapUp));
    let only_paid = WrapUpReminder {
        early_enabled: false,
        ..WrapUpReminder::default()
    };
    assert_eq!(stage(&only_paid, 1.0, None), None);
    assert_eq!(stage(&only_paid, 0.0, None), Some(Stage::PaidUsage));
    let only_early = WrapUpReminder {
        paid_enabled: false,
        ..WrapUpReminder::default()
    };
    assert_eq!(stage(&only_early, 0.0, None), Some(Stage::WrapUp));
}

#[test]
fn ui_1_once_per_session_and_every_ten_minutes_in_later_stages() {
    let home = every_app("en");
    let home = home.path();
    store(home, "claude", NOW, 20.0, 90.0);
    assert!(say(home, NOW).unwrap().contains("20% left"));
    // Stage 1 is said once, however long the work goes on.
    store(home, "claude", NOW + 1200, 15.0, 90.0);
    assert_eq!(say(home, NOW + 1200), None);
    // Another session hears it on its own.
    assert!(say_to(home, "other", None, NOW + 1200).is_some());

    store(home, "claude", NOW + 1300, 3.0, 90.0);
    assert!(say(home, NOW + 1300).unwrap().contains("handoff note"));
    assert_eq!(say(home, NOW + 1300 + 599), None);
    assert!(say(home, NOW + 1300 + 600).is_some());

    store(home, "claude", NOW + 2000, 0.0, 90.0);
    assert!(say(home, NOW + 2000).unwrap().contains("used up"));
    assert_eq!(say(home, NOW + 2599), None);
    assert!(say(home, NOW + 2600).is_some());
    // After a later stage the earlier ones stay quiet in the same limit period.
    store(home, "claude", NOW + 2700, 2.0, 90.0);
    assert_eq!(say(home, NOW + 2700), None);
}

#[test]
fn ui_1_a_subagent_is_asked_to_return_its_result_without_using_up_the_main_reminder() {
    let home = every_app("en");
    let home = home.path();
    store(home, "claude", NOW, 2.0, 90.0);
    let sub = say_to(home, SESSION, Some("agent-1"), NOW).unwrap();
    assert!(sub.contains("subagent") && sub.contains("return just the result so far, and end"));
    assert!(!sub.contains("handoff"));
    assert_eq!(say_to(home, SESSION, Some("agent-1"), NOW + 1), None);
    assert!(say(home, NOW + 1).unwrap().contains("handoff note"));
    // Antigravity names a subagent by a conversation that is not the root one.
    let child = HookInput {
        conversation_id: Some("child".into()),
        root_conversation_id: Some("root".into()),
        ..HookInput::default()
    };
    assert_eq!(
        (child.session(), child.subagent()),
        (Some("root"), Some("child"))
    );
    let root = HookInput {
        conversation_id: Some("root".into()),
        root_conversation_id: Some("root".into()),
        ..HookInput::default()
    };
    assert_eq!((root.session(), root.subagent()), (Some("root"), None));
}

#[test]
fn ui_2_no_value_or_an_old_value_gives_no_reminder() {
    let home = every_app("en");
    let home = home.path();
    assert_eq!(say(home, NOW), None);
    store(home, "claude", NOW, 2.0, 90.0);
    assert_eq!(say(home, NOW + 15 * 60 + 1), None);
    assert!(say(home, NOW + 15 * 60).is_some());
    // A used-up value counts until its reset, whatever its age, and not after it.
    store(home, "claude", NOW + 1000, 0.0, 90.0);
    assert!(say(home, FIVE_HOUR_RESET - 1).is_some());
    assert_eq!(say_to(home, "late", None, FIVE_HOUR_RESET), None);
    // An old used-up value without a reset time counts for nothing.
    let unknown = ToolReading::new("claude", "test", NOW + 2000).with_limit(Limit::Weekly, 0.0, 0);
    assert!(reading::write(home, &unknown, unknown.observed_at_unix_seconds).unwrap());
    assert_eq!(say_to(home, "unknown", None, NOW + 2000 + 901), None);
    assert!(say_to(home, "unknown", None, NOW + 2000).is_some());
}

#[test]
fn ui_2_a_turned_off_or_unselected_reminder_is_silent() {
    for reminder in [
        "  wrap_up_reminder:\n    early_enabled: false\n    paid_enabled: false\n",
        "  wrap_up_reminder:\n    apps: [codex]\n",
    ] {
        let home = home_with("en", reminder);
        store(home.path(), "claude", NOW, 0.0, 0.0);
        assert_eq!(say(home.path(), NOW), None, "{reminder}");
        assert!(!home.path().join(RECORDS).exists());
    }
    // Without a saved choice every selected app gets it (OV170-441).
    let home = home_with("en", "");
    for tool in ["claude", "codex", "antigravity"] {
        store(home.path(), tool, NOW, 2.0, 90.0);
    }
    let spoken = EVENTS.map(|event| {
        let session = event.tool().as_str();
        decide(event, &input(session, None), home.path(), NOW).is_some()
    });
    assert_eq!(spoken, [true, true, true]);
}

#[test]
fn ui_3_continue_silences_the_session_until_its_reset() {
    let home = every_app("en");
    let home = home.path();
    store(home, "claude", NOW, 3.0, 90.0);
    assert!(say(home, NOW).is_some());
    let result = continue_session(home, SESSION, "claude", false, NOW + 10).unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(
        result.data.unwrap()["until_unix_seconds"],
        json!(FIVE_HOUR_RESET)
    );
    store(home, "claude", NOW + 700, 1.0, 90.0);
    assert_eq!(say(home, NOW + 700), None);
    assert_eq!(say_to(home, SESSION, Some("agent-1"), NOW + 700), None);
    assert!(say_to(home, "other", None, NOW + 700).is_some());

    // After the reset the same session hears the next period's reminder again.
    let next = ToolReading::new("claude", "test", FIVE_HOUR_RESET + 60).with_limit(
        Limit::FiveHour,
        18.0,
        FIVE_HOUR_RESET + 5 * 3600,
    );
    assert!(reading::write(home, &next, next.observed_at_unix_seconds).unwrap());
    assert!(say(home, FIVE_HOUR_RESET + 60)
        .unwrap()
        .contains("18% left"));
}

#[test]
fn ui_3_the_paid_question_needs_its_own_answer() {
    let home = every_app("en");
    let home = home.path();
    store(home, "claude", NOW, 3.0, 90.0);
    assert!(say(home, NOW).is_some());
    continue_session(home, SESSION, "claude", false, NOW).unwrap();
    store(home, "claude", NOW + 60, 0.0, 90.0);
    assert!(say(home, NOW + 60).unwrap().contains("paid credits"));
    continue_session(home, SESSION, "claude", false, NOW + 61).unwrap();
    assert_eq!(say(home, NOW + 3600), None);
}

#[test]
fn ui_3_continue_before_any_reminder_lasts_until_the_first_reset() {
    let home = every_app("en");
    let home = home.path();
    let result = continue_session(home, SESSION, "claude", false, NOW).unwrap();
    assert_eq!(result.data.unwrap()["until_unix_seconds"], Value::Null);
    store(home, "claude", NOW, 10.0, 90.0);
    assert_eq!(say(home, NOW), None);
    let next = ToolReading::new("claude", "test", FIVE_HOUR_RESET + 60).with_limit(
        Limit::FiveHour,
        18.0,
        FIVE_HOUR_RESET + 5 * 3600,
    );
    assert!(reading::write(home, &next, next.observed_at_unix_seconds).unwrap());
    assert!(say(home, FIVE_HOUR_RESET + 60).is_some());
    // Without a global setup nothing is written.
    let empty = tempfile::tempdir().unwrap();
    assert!(continue_session(empty.path(), SESSION, "claude", false, NOW).is_err());
    assert!(!empty.path().join(".hive").exists());
}

#[test]
fn ui_4_each_app_gets_its_official_output_shape() {
    let home = every_app("en");
    for tool in ["claude", "codex", "antigravity"] {
        store(home.path(), tool, NOW, 2.0, 90.0);
    }
    let [claude, codex, antigravity] = EVENTS.map(|event| {
        let session = format!("session-{}", event.tool().as_str());
        decide(event, &input(&session, None), home.path(), NOW).unwrap()
    });
    for (answer, event) in [(&claude, "PostToolBatch"), (&codex, "PostToolUse")] {
        let text = answer["hookSpecificOutput"]["additionalContext"].clone();
        assert!(text.is_string());
        assert_eq!(
            *answer,
            json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}})
        );
    }
    let text = antigravity["injectSteps"][0]["systemMessage"]["systemMessage"].clone();
    assert!(text.is_string());
    assert_eq!(
        antigravity,
        json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]})
    );
    for (host, event) in [
        ("claude", "PreToolUse"),
        ("claude", "Stop"),
        ("codex", "PostToolBatch"),
        ("antigravity", "PreToolUse"),
        ("other", "PostToolUse"),
    ] {
        assert_eq!(Event::parse(host, event), None, "{host} {event}");
    }
}

fn keys(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                found.push(key.clone());
                keys(value, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| keys(item, found)),
        _ => {}
    }
}

#[test]
fn ui_5_no_answer_can_stop_a_tool_a_prompt_or_a_turn() {
    for remaining in [20.0, 3.0, 0.0] {
        let home = every_app("ko");
        for event in EVENTS {
            store(home.path(), event.tool().as_str(), NOW, remaining, 90.0);
            for agent in [None, Some("agent-1")] {
                let session = event.tool().as_str();
                let answer = decide(event, &input(session, agent), home.path(), NOW).unwrap();
                let mut found = Vec::new();
                keys(&answer, &mut found);
                found.retain(|key| {
                    !matches!(
                        key.as_str(),
                        "hookSpecificOutput"
                            | "hookEventName"
                            | "additionalContext"
                            | "injectSteps"
                            | "systemMessage"
                    )
                });
                assert!(found.is_empty(), "{event:?} {remaining}: {found:?}");
            }
        }
    }
}

fn due_at(stage: Stage, remaining_percent: f64, paid: Option<bool>) -> Due {
    Due {
        stage,
        limit: Limit::FiveHour,
        remaining_percent,
        resets_at: Some(FIVE_HOUR_RESET),
        paid,
    }
}

#[test]
fn ui_6_korean_and_english_wording() {
    let claude = SelectedHost::Claude;
    let slow = due_at(Stage::SlowDown, 20.0, None);
    assert_eq!(
        text(claude, &slow, SESSION, false, true),
        "Aigent Hive 사용량 모니터의 마무리 알림. 사용자가 Hive 설정에서 켜 둔 부탁이며, 도구와 요청은 그대로 동작함. Claude Code의 5시간 한도가 20% 남음. 초기화 시각은 2033-05-18 15:33 (UTC+09:00). 사용자의 부탁: 새 큰 작업과 하위 에이전트 시작은 자제하고 지금 하는 작업을 끝내기. 사용자가 이 세션에서 계속하라고 했으면 그 말이 우선이며 계속하면 됨. 그때 `hive usage monitor continue --session 84e74894-b93d-4c4b-b0d1-70334c54dc5b`를 실행하면 초기화 전까지 같은 알림이 오지 않음."
    );
    assert_eq!(
        text(claude, &slow, SESSION, false, false),
        "Wrap-up reminder from the Aigent Hive usage monitor. It is a request the user turned on in their Hive settings; tools and prompts keep working. The Claude Code 5-hour limit has 20% left. It resets at 2033-05-18 15:33 (UTC+09:00). What the user asks: hold off on new large work and new subagents, and finish the work in progress. If the user said in this session to go on, their words win and the work goes on. In that case `hive usage monitor continue --session 84e74894-b93d-4c4b-b0d1-70334c54dc5b` keeps this reminder quiet until the reset."
    );
    let wrap = due_at(Stage::WrapUp, 2.5, None);
    let (ko, en) = (
        text(claude, &wrap, SESSION, false, true),
        text(claude, &wrap, SESSION, false, false),
    );
    assert!(
        ko.contains("2.5% 남음") && ko.contains("인계 기록을 남긴 뒤"),
        "{ko}"
    );
    assert!(
        en.contains("2.5% left") && en.contains("end this turn"),
        "{en}"
    );
    for tool in crate::usage_tools::TOOLS {
        for (paid, ko_words, en_words) in [
            (Some(true), "쓰이는 중", "are being used now"),
            (None, "쓰일 수 있음", "may be in use now"),
        ] {
            let due = due_at(Stage::PaidUsage, 0.0, paid);
            let ko = text(tool, &due, SESSION, false, true);
            let en = text(tool, &due, SESSION, false, false);
            assert!(
                ko.contains(ko_words) && ko.contains("계속할지 사용자에게 묻기"),
                "{ko}"
            );
            assert!(
                en.contains(en_words) && en.contains("ask whether to go on"),
                "{en}"
            );
            assert!(ko.contains("Settings > Usage") && en.contains("Settings > Usage"));
        }
    }
    // Names never promise more than a request does (ADR-0032).
    for stage in [Stage::SlowDown, Stage::WrapUp, Stage::PaidUsage] {
        for subagent in [false, true] {
            for korean in [false, true] {
                let said = text(claude, &due_at(stage, 0.0, None), SESSION, subagent, korean);
                let lower = said.to_lowercase();
                for word in ["guard", "enforce", "보호", "차단"] {
                    assert!(!lower.contains(word), "{said}");
                }
                assert!(said.chars().count() < 2000);
            }
        }
    }
    // An id that would need quoting is not put into a command.
    assert!(!text(claude, &slow, "a b; c", false, false).contains("--session"));
}

#[test]
fn ui_6_status_says_it_is_a_request_and_not_yet_confirmed() {
    let home = home_with("ko", "");
    let config = load_config(home.path()).unwrap();
    let claude = status(&config, SelectedHost::Claude);
    assert_eq!(claude["state"], "on");
    assert_eq!(
        status_line(&claude, true).unwrap(),
        "마무리 알림: 켜짐(남은 20%에 줄이기, 3%에 마무리, 소진 뒤 유료 사용 확인). AI 에이전트에게 하는 부탁이며 보장이 아님"
    );
    assert_eq!(
        status_line(&claude, false).unwrap(),
        "wrap-up reminder: on (slow down at 20% left, wrap up at 3%, ask about paid usage once used up). A request to the AI agent, not a guarantee"
    );
    // The other two apps say what has to be there first and that nobody saw the effect yet.
    for (tool, ko, en) in [
        (
            SelectedHost::Codex,
            "`/hooks`에서 Hive 훅을 허락",
            "approve the Hive hooks in Codex",
        ),
        (
            SelectedHost::Antigravity,
            "Antigravity CLI가 15분 안에",
            "the Antigravity CLI measured",
        ),
    ] {
        let status = status(&config, tool);
        assert_eq!(status["state"], "on");
        let (korean, english) = (
            status_line(&status, true).unwrap(),
            status_line(&status, false).unwrap(),
        );
        assert!(
            korean.contains(ko) && korean.contains("보장이 아님. 실제 효과는 아직 미확인"),
            "{korean}"
        );
        assert!(
            english.contains(en)
                && english.contains("not a guarantee; the effect is not confirmed yet"),
            "{english}"
        );
    }
    let off = home_with("ko", "  wrap_up_reminder:\n    apps: [claude]\n");
    let config = load_config(off.path()).unwrap();
    assert_eq!(status(&config, SelectedHost::Codex)["state"], "off");
}

fn parsed(value: &Value) -> HookInput {
    serde_json::from_str(&value.to_string()).unwrap()
}

/// OV170-441: the input of Codex 0.180.0 (`PostToolUseCommandInput`). A subagent keeps the
/// session id of its parent and adds `agent_id`.
#[test]
fn codex_is_asked_once_per_stage_and_its_subagents_apart() {
    let home = every_app("en");
    let home = home.path();
    let input = |agent: Option<&str>| {
        let mut input = json!({"session_id": SESSION, "turn_id": "1", "transcript_path": null,
            "cwd": "C:/work", "hook_event_name": "PostToolUse", "model": "gpt-6.1-terra",
            "permission_mode": "default", "tool_name": "Bash", "tool_use_id": "call_1",
            "tool_input": {"command": "ls"}, "tool_response": "a"});
        if let Some(agent) = agent {
            input["agent_id"] = json!(agent);
            input["agent_type"] = json!("worker");
        }
        parsed(&input)
    };
    let say = |agent: Option<&str>, now: u64| {
        decide(Event::CodexPostToolUse, &input(agent), home, now)
            .map(|answer| answer["hookSpecificOutput"]["additionalContext"].to_string())
    };
    assert_eq!(say(None, NOW), None, "no measurement");
    store(home, "claude", NOW, 0.0, 0.0);
    assert_eq!(say(None, NOW), None, "another app's value");
    store(home, "codex", NOW - 901, 2.0, 90.0);
    assert_eq!(say(None, NOW), None, "an old value");
    store(home, "codex", NOW, 60.0, 90.0);
    assert_eq!(say(None, NOW), None, "enough left");
    store(home, "codex", NOW + 1, 15.0, 90.0);
    let sub = say(Some("agent-1"), NOW + 1).unwrap();
    assert!(sub.contains("this subagent"), "{sub}");
    let main = say(None, NOW + 1).unwrap();
    assert!(
        main.contains("The Codex 5-hour limit has 15% left"),
        "{main}"
    );
    assert!(
        main.contains(&format!("continue --session {SESSION} --host codex")),
        "{main}"
    );
    assert_eq!(say(None, NOW + 2), None);
    assert_eq!(say(Some("agent-1"), NOW + 2), None);
    store(home, "codex", NOW + 3, 2.0, 90.0);
    assert!(say(None, NOW + 3).unwrap().contains("handoff note"));
    continue_session(home, SESSION, "codex", false, NOW + 4).unwrap();
    assert_eq!(say(None, NOW + 3 + REPEAT_SECONDS), None);
}

/// OV170-441: Antigravity runs the hook before every model call, the first one included.
#[test]
fn antigravity_is_asked_only_while_work_is_under_way_and_about_its_own_models() {
    let home = every_app("en");
    let home = home.path();
    let say = |conversation: &str, call: u64, model: &str, now: u64| {
        let input = parsed(&json!({"invocationNum": call, "initialNumSteps": 10,
            "hookEventName": "PreInvocation", "conversationId": conversation,
            "rootConversationId": conversation, "workspacePaths": ["C:/work"],
            "cwd": "C:/work", "modelName": model, "lastUserInput": "go"}));
        decide(Event::AntigravityPreInvocation, &input, home, now)
            .map(|answer| answer["injectSteps"][0]["systemMessage"]["systemMessage"].to_string())
    };
    let gemini = "gemini-3.6-flash-medium";
    assert_eq!(say("a", 1, gemini, NOW), None, "no measurement");
    let mut reading = ToolReading::new("antigravity", "test", NOW).with_limit(
        Limit::FiveHour,
        2.0,
        FIVE_HOUR_RESET,
    );
    reading.pools.insert("five-hour".into(), "3p".into());
    assert!(reading::write(home, &reading, NOW).unwrap());
    assert_eq!(
        say("a", 0, "claude-opus", NOW),
        None,
        "the user has just spoken"
    );
    assert_eq!(say("a", 1, gemini, NOW), None, "the quota of other models");
    let said = say("a", 1, "claude-opus", NOW).unwrap();
    assert!(
        said.contains("Antigravity 5-hour limit has 2% left"),
        "{said}"
    );
    assert!(
        said.contains("continue --session a --host antigravity"),
        "{said}"
    );
    assert_eq!(say("a", 2, "claude-opus", NOW + 1), None);
    // A name that tells nothing is not a reason for silence.
    assert!(say("b", 1, "model-12", NOW).is_some());
    assert_eq!(say("c", 1, "claude-opus", NOW + 901), None, "an old value");
}

#[test]
fn old_session_records_are_removed_and_broken_ones_replaced() {
    let home = every_app("en");
    let home = home.path();
    store(home, "claude", NOW, 2.0, 90.0);
    let folder = home.join(RECORDS);
    fs::create_dir_all(&folder).unwrap();
    let old = folder.join("old.json");
    let file = fs::File::create(&old).unwrap();
    file.set_modified(SystemTime::now() - RECORD_LIFE - Duration::from_mins(1))
        .unwrap();
    drop(file);
    fs::write(home.join(record_path(SESSION)), b"broken").unwrap();
    assert!(say(home, NOW).is_some());
    assert_eq!(say(home, NOW + 1), None);
    assert!(say_to(home, "new", None, NOW).is_some());
    assert!(!old.exists());
    // The record holds no session id.
    let bytes = fs::read_to_string(home.join(record_path(SESSION))).unwrap();
    assert!(!bytes.contains(SESSION));
}
