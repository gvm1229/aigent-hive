//! One named test per approved spec item (OV170-053 fix 3). Temporary folders only; fake
//! Discord sender and fake Codex app-server; no real host, network or user folder.
use super::codex::{guard_hive_turns, interrupt_request, CodexAppServer, HiveTurn};
use super::hook::{decide, Event};
use super::notice::record_with;
use super::reading::{self, Limit, ToolReading};
use super::*;
use crate::discord::NotificationOutcome;
use serde_json::{json, Value};
use std::fs;

const NOW: u64 = 2_000_000_000;

fn root_with(hosts: &[&str], guard_extra: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join(".hive/config");
    fs::create_dir_all(&config).unwrap();
    let hosts = hosts.iter().fold(String::new(), |mut text, host| {
        text.push_str("  - ");
        text.push_str(host);
        text.push('\n');
        text
    });
    fs::write(
        config.join("user-setup.yml"),
        format!(
            "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n{hosts}skills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_guard:\n  enabled: true\n  stop_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n{guard_extra}  discord:\n    enabled: true\n    default_channel_id: '100000000000000001'\n    request_privacy: summary\n    message_fields:\n      - project\n"
        ),
    )
    .unwrap();
    root
}

fn all_hosts() -> tempfile::TempDir {
    root_with(&["codex", "claude", "antigravity"], "")
}

fn claude_reading(age: u64, five_hour: f64, weekly: f64) -> ToolReading {
    ToolReading::new("claude", "claude-statusline", NOW - age)
        .with_limit(Limit::FiveHour, five_hour, NOW + 3600)
        .with_limit(Limit::Weekly, weekly, NOW + 86_400)
}

fn store(root: &std::path::Path, stored: &ToolReading) {
    assert!(reading::write(root, stored).unwrap());
}

fn guard_of(root: &std::path::Path) -> crate::user_setup::UsageGuardPreferences {
    load_config(root).unwrap().usage_guard
}

#[test]
fn spec1_every_selected_tool_is_guarded_not_only_one_primary() {
    let root = all_hosts();
    store(root.path(), &claude_reading(60, 50.0, 50.0));
    let report = status_report(root.path());
    let tools: Vec<&str> = report["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["tool"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["codex", "claude", "antigravity"]);
    // A tool that is not selected is not listed.
    let two = root_with(&["claude"], "");
    assert_eq!(
        status_report(two.path())["tools"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn spec2_single_threshold_migrates_losslessly_into_both_limits_of_every_tool() {
    let root = root_with(
        &["codex", "claude", "antigravity"],
        "  host_windows:\n    claude:\n      five_hour_limit: true\n      guard: weekly\n      weekly_stop_remaining_percent: 30\n",
    );
    let guard = guard_of(root.path());
    // The single threshold (20) fills both limits of a tool without older per-app choices.
    let codex = effective_limits(&guard, SelectedHost::Codex);
    assert_eq!(
        (codex.five_hour, codex.weekly, codex.origin),
        (Some(20), Some(20), "single-threshold")
    );
    let antigravity = effective_limits(&guard, SelectedHost::Antigravity);
    assert_eq!(
        (antigravity.five_hour, antigravity.weekly),
        (Some(20), Some(20))
    );
    // An older per-app choice keeps its unguarded limit unguarded (lossless meaning).
    let claude = effective_limits(&guard, SelectedHost::Claude);
    assert_eq!(
        (claude.five_hour, claude.weekly, claude.origin),
        (None, Some(30), "host-windows")
    );
    assert!(!codex.desktop_stop);
    // A stored entry wins and the older keys are still read and kept.
    let root = root_with(
        &["codex"],
        "  tools:\n    codex:\n      five_hour_remaining_percent: 15\n      weekly_remaining_percent: 25\n",
    );
    let guard = guard_of(root.path());
    let codex = effective_limits(&guard, SelectedHost::Codex);
    assert_eq!(
        (codex.five_hour, codex.weekly, codex.origin),
        (Some(15), Some(25), "tools")
    );
    assert_eq!(guard.stop_remaining_percent, 20);
}

#[test]
fn spec2_set_command_stores_one_tool_limit_and_names_the_tool_and_limit() {
    let root = all_hosts();
    let update = crate::user_setup::set_tool_guard(
        root.path(),
        SelectedHost::Claude,
        crate::user_setup::ToolGuardChange::Threshold {
            five_hour: false,
            percent: 35,
        },
    )
    .unwrap();
    assert_eq!(update.previous.weekly_remaining_percent, 20);
    assert_eq!(update.current.weekly_remaining_percent, 35);
    assert_eq!(update.current.five_hour_remaining_percent, 20);
    let stored: Value =
        serde_yaml::from_slice(&fs::read(root.path().join(".hive/config/user-setup.yml")).unwrap())
            .unwrap();
    assert_eq!(
        stored["usage_guard"]["tools"]["claude"],
        json!({"five_hour_remaining_percent":20,"weekly_remaining_percent":35})
    );
    // The older single threshold stays stored; other tools keep migrating from it.
    assert_eq!(stored["usage_guard"]["stop_remaining_percent"], 20);
    assert!(stored["usage_guard"]["tools"].get("codex").is_none());
    // The same value again changes nothing.
    let again = crate::user_setup::set_tool_guard(
        root.path(),
        SelectedHost::Claude,
        crate::user_setup::ToolGuardChange::Threshold {
            five_hour: false,
            percent: 35,
        },
    )
    .unwrap();
    assert_eq!(again.changed_paths.len(), 0);
    // The CLI reports tool and limit.
    let result = run_set(&[
        "--tool".into(),
        "codex".into(),
        "--limit".into(),
        "five-hour".into(),
        "--threshold".into(),
        "10".into(),
        "--user-root".into(),
        root.path().to_string_lossy().into_owned(),
    ]);
    assert_eq!(
        result.code, "hive.usage-guard-updated",
        "{}",
        result.message
    );
    assert!(result.message.contains("Codex") && result.message.contains("5-hour limit"));
    assert!(run_set(&[
        "--tool".into(),
        "claude".into(),
        "--desktop-stop".into(),
        "on".into(),
        "--user-root".into(),
        root.path().to_string_lossy().into_owned()
    ])
    .message
    .contains("only for --tool codex"));
    // Status names each tool and limit.
    let real = now();
    store(
        root.path(),
        &ToolReading::new("claude", "claude-statusline", real - 120)
            .with_limit(Limit::FiveHour, 50.0, real + 3600)
            .with_limit(Limit::Weekly, 30.0, real + 86_400),
    );
    let summary = status_summary(&status_report(root.path()), false);
    assert!(
        summary.contains(
            "Claude Code: hard cap (mode question pending), auto-stop (claude-statusline, 2 min old)"
        ),
        "{summary}"
    );
    assert!(
        summary.contains("weekly limit 30% left, floor 35%"),
        "{summary}"
    );
}

#[test]
fn spec3_claude_hooks_deny_block_and_end_the_turn_at_the_floor() {
    let root = all_hosts();
    store(root.path(), &claude_reading(300, 50.0, 12.0));
    let denied = decide(Event::ClaudePreToolUse, &Value::Null, root.path(), NOW);
    assert_eq!(denied["continue"], false);
    assert_eq!(denied["hookSpecificOutput"]["permissionDecision"], "deny");
    let reason = denied["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap();
    assert!(reason.contains("Claude Code") && reason.contains("weekly limit 12% left (floor 20%)"));
    assert!(reason.contains("5 min old (claude-statusline)"));
    let blocked = decide(
        Event::ClaudeUserPromptSubmit,
        &Value::Null,
        root.path(),
        NOW,
    );
    assert_eq!(blocked["decision"], "block");
    assert_eq!(blocked["continue"], false);
    assert!(blocked["stopReason"]
        .as_str()
        .unwrap()
        .contains("weekly limit"));
    // Above every floor: nothing changes.
    store(root.path(), &claude_reading(0, 50.0, 60.0));
    assert_eq!(
        decide(Event::ClaudePreToolUse, &Value::Null, root.path(), NOW),
        json!({})
    );
}

#[test]
fn ov170_165_auto_mode_never_lets_the_floor_hooks_refuse_a_typed_request() {
    // A fresh install saves `auto`; a stored 15% reading is under the 20% floor.
    let root = root_with(&["codex", "claude", "antigravity"], "  mode: auto\n");
    store(root.path(), &claude_reading(60, 15.0, 15.0));
    store(
        root.path(),
        &ToolReading::new("antigravity", "antigravity-statusline", NOW - 60)
            .with_limit(Limit::FiveHour, 15.0, NOW + 3600)
            .with_limit(Limit::Weekly, 15.0, NOW + 86_400),
    );
    // A typed request is never refused; with the mode chosen it carries the OV170-172 notice.
    for event in [Event::ClaudePreToolUse, Event::ClaudeUserPromptSubmit] {
        let answer = decide(event, &Value::Null, root.path(), NOW);
        assert!(answer["systemMessage"].is_string(), "{answer}");
        assert!(answer.get("decision").is_none() && answer.get("continue").is_none());
    }
    assert_eq!(
        decide(
            Event::AntigravityPreInvocation,
            &Value::Null,
            root.path(),
            NOW
        ),
        json!({})
    );
    assert_eq!(
        decide(Event::AntigravityPreToolUse, &Value::Null, root.path(), NOW)["decision"],
        "ask"
    );
    let config = load_config(root.path()).unwrap();
    let status = tool_status(&config, root.path(), SelectedHost::Claude, NOW);
    assert_eq!(status["guard_mode"], "auto");
    assert_eq!(status["mode"], "notice-only");
    assert_eq!(status["state"], "below-floor");
    // A tool set to `hard-cap` keeps its floor stop while the others stay in `auto`.
    let mixed = root_with(
        &["codex", "claude", "antigravity"],
        "  mode: auto\n  tools:\n    claude:\n      five_hour_remaining_percent: 20\n      weekly_remaining_percent: 20\n      mode: hard-cap\n",
    );
    store(mixed.path(), &claude_reading(60, 15.0, 15.0));
    let blocked = decide(
        Event::ClaudeUserPromptSubmit,
        &Value::Null,
        mixed.path(),
        NOW,
    );
    assert_eq!(blocked["decision"], "block");
    assert_eq!(blocked["continue"], false);
}

#[test]
fn spec3_claude_stale_or_missing_reading_is_usage_unknown_and_never_blocks() {
    let root = all_hosts();
    assert_eq!(
        decide(Event::ClaudePreToolUse, &Value::Null, root.path(), NOW),
        json!({})
    );
    // 15 minutes old still counts; one second more is stale.
    store(root.path(), &claude_reading(15 * 60, 5.0, 5.0));
    assert_eq!(
        decide(Event::ClaudePreToolUse, &Value::Null, root.path(), NOW)["continue"],
        false
    );
    assert_eq!(
        decide(
            Event::ClaudeUserPromptSubmit,
            &Value::Null,
            root.path(),
            NOW + 1
        )["continue"],
        false,
        "a measured value past the floor holds until its reset (OV170-240)"
    );
    // An old value above the floor counts for nothing.
    fs::remove_dir_all(root.path().join(".hive/runtime")).unwrap();
    store(root.path(), &claude_reading(15 * 60, 50.0, 50.0));
    assert_eq!(
        decide(
            Event::ClaudeUserPromptSubmit,
            &Value::Null,
            root.path(),
            NOW + 1
        ),
        json!({})
    );
    let status = tool_status(
        &load_config(root.path()).unwrap(),
        root.path(),
        SelectedHost::Claude,
        NOW + 1,
    );
    assert_eq!(status["mode"], "usage-unknown");
    assert_eq!(status["unknown_reason"], "reading-stale");
    assert_eq!(status["reading_age_seconds"], 15 * 60 + 1);
}

#[test]
fn spec3_antigravity_hooks_terminate_and_deny_and_the_ide_stays_notice_only() {
    let root = all_hosts();
    let quota: std::collections::BTreeMap<String, Value> = serde_json::from_value(json!({
        "gemini-weekly": {"remaining_fraction": 0.1, "reset_time": "2033-05-20T03:33:20Z"},
        "3p-5h": {"remaining_fraction": 0.9, "reset_time": "2033-05-20T03:33:20Z"},
        "unknown-pool": {"remaining_fraction": 0.0, "reset_time": "2033-05-20T03:33:20Z"},
    }))
    .unwrap();
    let stored = reading::from_antigravity_quota(&quota, NOW).unwrap();
    assert_eq!(
        stored
            .limit(Limit::Weekly)
            .unwrap()
            .remaining_percent
            .round(),
        10.0
    );
    assert_eq!(
        stored
            .limit(Limit::FiveHour)
            .unwrap()
            .remaining_percent
            .round(),
        90.0
    );
    store(root.path(), &stored);
    let terminated = decide(
        Event::AntigravityPreInvocation,
        &Value::Null,
        root.path(),
        NOW,
    );
    assert_eq!(terminated["terminationBehavior"], "terminate");
    assert!(terminated["injectSteps"][0]["errorMessage"]["userMessage"]
        .as_str()
        .unwrap()
        .contains("Antigravity"));
    let denied = decide(Event::AntigravityPreToolUse, &Value::Null, root.path(), NOW);
    assert_eq!(denied["decision"], "deny");
    // Without the registered CLI hook the status is notice-only, and the IDE note says why.
    let status = tool_status(
        &load_config(root.path()).unwrap(),
        root.path(),
        SelectedHost::Antigravity,
        NOW,
    );
    assert_eq!(status["mode"], "notice-only");
    let surfaces = status["surfaces"].to_string();
    assert!(surfaces.contains(
        "antigravity-ide-and-app: notice-only until hooks are proven to fire there on a real PC"
    ));
    let hooks = root.path().join(".gemini/config");
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join("hooks.json"), r#"{"hive-usage":{"PreInvocation":[{"type":"command","command":"hive usage-guard hook --host antigravity --event PreInvocation --stdin-json"}]}}"#).unwrap();
    let status = tool_status(
        &load_config(root.path()).unwrap(),
        root.path(),
        SelectedHost::Antigravity,
        NOW,
    );
    assert_eq!(status["mode"], "auto-stop");
    // Unknown usage: PreToolUse keeps the host's own review, PreInvocation does nothing.
    let fresh = all_hosts();
    assert_eq!(
        decide(
            Event::AntigravityPreToolUse,
            &Value::Null,
            fresh.path(),
            NOW
        )["decision"],
        "ask"
    );
    assert_eq!(
        decide(
            Event::AntigravityPreInvocation,
            &Value::Null,
            fresh.path(),
            NOW
        ),
        json!({})
    );
}

struct FakeAppServer {
    remaining_weekly: Option<f64>,
    sent: Vec<Value>,
}

impl CodexAppServer for FakeAppServer {
    fn read_rate_limits(&mut self, now: u64) -> Result<ToolReading, String> {
        self.remaining_weekly
            .map(|weekly| {
                ToolReading::new("codex", "codex-app-server", now).with_limit(
                    Limit::Weekly,
                    weekly,
                    now + 86_400,
                )
            })
            .ok_or_else(|| "app-server-unavailable".to_owned())
    }

    fn send(&mut self, request: &Value) -> Result<(), String> {
        self.sent.push(request.clone());
        Ok(())
    }
}

#[test]
fn spec3_codex_interrupts_only_hive_started_turns_through_the_app_server() {
    let root = all_hosts();
    let hive_turns = [HiveTurn {
        thread_id: "thread-hive".into(),
        turn_id: "turn-hive".into(),
    }];
    let mut server = FakeAppServer {
        remaining_weekly: Some(8.0),
        sent: Vec::new(),
    };
    let outcome = guard_hive_turns(&mut server, root.path(), &hive_turns, NOW);
    assert!(matches!(outcome.verdict, Verdict::Below(_)));
    assert_eq!(server.sent, [interrupt_request(100, &hive_turns[0])]);
    assert_eq!(server.sent[0]["method"], "turn/interrupt");
    assert_eq!(
        server.sent[0]["params"],
        json!({"threadId":"thread-hive","turnId":"turn-hive"})
    );
    // The reading is stored with its official source.
    assert_eq!(
        reading::read(root.path(), "codex").unwrap().source,
        "codex-app-server"
    );
    // No Hive turn: nothing is interrupted, even below the floor.
    let mut idle = FakeAppServer {
        remaining_weekly: Some(8.0),
        sent: Vec::new(),
    };
    assert_eq!(
        guard_hive_turns(&mut idle, root.path(), &[], NOW)
            .interrupted
            .len(),
        0
    );
    assert_eq!(idle.sent.len(), 0);
    // Usage unknown interrupts nothing.
    let mut unknown = FakeAppServer {
        remaining_weekly: None,
        sent: Vec::new(),
    };
    let fresh = all_hosts();
    let outcome = guard_hive_turns(&mut unknown, fresh.path(), &hive_turns, NOW);
    assert!(matches!(outcome.verdict, Verdict::Unknown(_)));
    assert_eq!(unknown.sent.len(), 0);
}

#[test]
fn spec3_codex_desktop_stop_is_off_by_default_and_the_update_report_says_so_once() {
    let root = all_hosts();
    let guard = guard_of(root.path());
    assert!(!effective_limits(&guard, SelectedHost::Codex).desktop_stop);
    let status = tool_status(
        &load_config(root.path()).unwrap(),
        root.path(),
        SelectedHost::Codex,
        NOW,
    );
    assert_eq!(status["desktop_stop"], false);
    assert!(status["surfaces"].to_string().contains(
        "codex-desktop: notice-only; enable stop with `hive usage-guard set --tool codex --desktop-stop on`"
    ));
    let line = desktop_stop_update_line(root.path()).unwrap();
    assert!(line.contains("off by default") && line.contains(DESKTOP_STOP_ENABLE));
    assert!(line.contains(DESKTOP_STOP_WARNING_EN));
    assert!(
        desktop_stop_update_line(root.path()).is_none(),
        "shown once"
    );
    // Turning it on shows the warning in both languages and stores the opt-in.
    let result = run_set(&[
        "--tool".into(),
        "codex".into(),
        "--desktop-stop".into(),
        "on".into(),
        "--user-root".into(),
        root.path().to_string_lossy().into_owned(),
    ]);
    assert_eq!(
        result.code, "hive.usage-guard-updated",
        "{}",
        result.message
    );
    assert!(result.message.contains(DESKTOP_STOP_WARNING_EN));
    assert_eq!(
        result.data.as_ref().unwrap()["warning"]["ko"],
        DESKTOP_STOP_WARNING_KO
    );
    assert!(effective_limits(&guard_of(root.path()), SelectedHost::Codex).desktop_stop);
    // The monitor follows the same saved choice.
    let fresh = all_hosts();
    assert!(desktop_stop_update_line(fresh.path()).is_some());
    let codex_unselected = root_with(&["claude"], "");
    assert!(desktop_stop_update_line(codex_unselected.path()).is_none());
}

#[test]
fn spec4_one_discord_notice_per_tool_per_crossing_rearmed_after_reset() {
    let root = all_hosts();
    let mut sent = Vec::new();
    let mut observe = |reading: &ToolReading, now: u64| {
        record_with(root.path(), reading, now, |enabled, channel, text| {
            assert!(enabled);
            assert_eq!(channel, Some("100000000000000001"));
            sent.push(text.to_owned());
            NotificationOutcome::Sent
        })
    };
    // Above the floor: no notice.
    assert_eq!(observe(&claude_reading(0, 50.0, 50.0), NOW), None);
    // Crossing: one notice naming the tool and the limit.
    assert_eq!(
        observe(
            &ToolReading::new("claude", "claude-statusline", NOW + 1).with_limit(
                Limit::Weekly,
                15.0,
                NOW + 86_400
            ),
            NOW + 1
        ),
        Some(NotificationOutcome::Sent)
    );
    // Still below, even lower: no second notice for the same crossing.
    assert_eq!(
        observe(
            &ToolReading::new("claude", "claude-statusline", NOW + 2).with_limit(
                Limit::Weekly,
                5.0,
                NOW + 86_400
            ),
            NOW + 2
        ),
        None
    );
    // Another tool crosses on its own.
    assert_eq!(
        observe(
            &ToolReading::new("codex", "codex-app-server", NOW + 3).with_limit(
                Limit::FiveHour,
                3.0,
                NOW + 3600
            ),
            NOW + 3
        ),
        Some(NotificationOutcome::Sent)
    );
    // A measured weekly reset is said once; the next crossing sends again.
    let renewed = |left: f64, age: u64| {
        ToolReading::new("claude", "claude-statusline", NOW + age).with_limit(
            Limit::Weekly,
            left,
            NOW + 700_000,
        )
    };
    assert_eq!(
        observe(&renewed(100.0, 4), NOW + 4),
        Some(NotificationOutcome::Sent)
    );
    assert_eq!(observe(&renewed(99.0, 5), NOW + 5), None);
    assert_eq!(
        observe(&renewed(19.0, 6), NOW + 6),
        Some(NotificationOutcome::Sent)
    );
    assert_eq!(sent.len(), 4);
    assert!(
        sent[0].starts_with("⚠️ **Claude weekly usage: 15% left**\nThat is below the 20% floor"),
        "{}",
        sent[0]
    );
    // This setup's hard cap makes the Claude hook refuse the next step.
    assert!(
        sent[0].contains("Hive block Claude's next step"),
        "{}",
        sent[0]
    );
    assert!(
        sent[1].starts_with("⚠️ **Codex 5-hour usage: 3% left**"),
        "{}",
        sent[1]
    );
    // Codex Desktop stop is off by default: nothing was stopped and nothing claims it.
    assert!(
        sent[1].ends_with("Notice only. Running work was not stopped."),
        "{}",
        sent[1]
    );
    assert_eq!(
        sent[2],
        "✅ **Claude weekly usage was reset**\n100% is left now."
    );
    let state: Value = serde_json::from_slice(
        &fs::read(
            root.path()
                .join(".hive/runtime/usage-guard/tools/notices.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(state["tools"]["claude"]["outcome"], "sent");
    assert_eq!(state["tools"]["claude"]["crossed"]["weekly"], NOW + 700_000);
}

/// OV170-251: a 5-hour limit resets several times a day, so its reset is said only after its
/// floor was reached; each limit keeps its own record.
#[test]
fn a_five_hour_reset_is_said_only_after_its_floor_and_limits_are_independent() {
    let root = all_hosts();
    let mut sent = Vec::new();
    let mut observe = |five: f64, five_reset: u64, weekly: f64, at: u64| {
        let value = ToolReading::new("antigravity", "antigravity-statusline", at)
            .with_limit(Limit::FiveHour, five, five_reset)
            .with_limit(Limit::Weekly, weekly, NOW + 500_000);
        record_with(root.path(), &value, at, |_, _, text| {
            sent.push(text.to_owned());
            NotificationOutcome::Sent
        });
        std::mem::take(&mut sent)
    };
    assert_eq!(observe(60.0, NOW + 3_600, 50.0, NOW), Vec::<String>::new());
    // An ordinary 5-hour reset is quiet.
    assert_eq!(
        observe(100.0, NOW + 21_600, 50.0, NOW + 3_700),
        Vec::<String>::new()
    );
    let weekly = observe(90.0, NOW + 21_600, 20.0, NOW + 3_800);
    assert_eq!(weekly.len(), 1);
    assert!(
        weekly[0].contains("Antigravity weekly usage: 20% left"),
        "{weekly:?}"
    );
    assert!(
        weekly[0].contains("model pool with the least left"),
        "{weekly:?}"
    );
    // No Hive hook is registered for Antigravity here, so nothing claims to block.
    assert!(
        weekly[0].ends_with("Running work was not stopped."),
        "{weekly:?}"
    );
    let five = observe(10.0, NOW + 21_600, 19.0, NOW + 3_900);
    assert_eq!(
        five.len(),
        1,
        "the other limit is still announced: {five:?}"
    );
    assert!(five[0].contains("5-hour usage: 10% left"), "{five:?}");
    let reset = observe(100.0, NOW + 40_000, 19.0, NOW + 21_700);
    assert_eq!(
        reset,
        ["✅ **Antigravity 5-hour usage was reset**\n100% is left now."]
    );
}

/// OV170-251: the reset time of an announced limit passes with no session open.
#[test]
fn a_passed_reset_time_is_said_once_and_the_later_value_is_not_news() {
    let root = all_hosts();
    let deliver = |sent: &mut Vec<String>, text: &str| {
        sent.push(text.to_owned());
        NotificationOutcome::Sent
    };
    let mut sent = Vec::new();
    let value = |left: f64, reset: u64, at: u64| {
        ToolReading::new("claude", "claude-statusline", at).with_limit(Limit::Weekly, left, reset)
    };
    record_with(
        root.path(),
        &value(5.0, NOW + 100, NOW),
        NOW,
        |_, _, text| deliver(&mut sent, text),
    );
    notify_passed_resets_with(root.path(), NOW + 50, |_, _, text| deliver(&mut sent, text));
    assert_eq!(sent.len(), 1, "{sent:?}");
    for later in [NOW + 100, NOW + 200] {
        notify_passed_resets_with(root.path(), later, |_, _, text| deliver(&mut sent, text));
    }
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[1].contains("The next Claude session shows the new value."),
        "{sent:?}"
    );
    let at = NOW + 300;
    record_with(
        root.path(),
        &value(100.0, NOW + 600_000, at),
        at,
        |_, _, text| deliver(&mut sent, text),
    );
    assert_eq!(sent.len(), 2, "{sent:?}");
}

#[test]
fn spec6_status_and_doctor_list_each_tools_mode_source_and_age() {
    let root = all_hosts();
    store(root.path(), &claude_reading(180, 50.0, 50.0));
    store(
        root.path(),
        &ToolReading::new("codex", "codex-app-server", NOW - 30).with_limit(
            Limit::Weekly,
            70.0,
            NOW + 86_400,
        ),
    );
    let config = load_config(root.path()).unwrap();
    let modes: Vec<(String, Value, Value, Value)> = TOOLS
        .into_iter()
        .map(|tool| {
            let status = tool_status(&config, root.path(), tool, NOW);
            (
                status["tool"].as_str().unwrap().to_owned(),
                status["mode"].clone(),
                status["source"].clone(),
                status["reading_age_seconds"].clone(),
            )
        })
        .collect();
    assert_eq!(
        modes,
        [
            (
                "codex".to_owned(),
                json!("notice-only"),
                json!("codex-app-server"),
                json!(30)
            ),
            (
                "claude".to_owned(),
                json!("auto-stop"),
                json!("claude-statusline"),
                json!(180)
            ),
            (
                "antigravity".to_owned(),
                json!("usage-unknown"),
                Value::Null,
                Value::Null
            ),
        ]
    );
    // `hive doctor` embeds the same report under `data.usage_guard_tools`.
    let report = status_report(root.path());
    assert_eq!(report["configured"], true);
    assert!(report["tools"][0].get("stale_after_seconds").is_some());
    assert_eq!(
        status_report(tempfile::tempdir().unwrap().path())["configured"],
        false
    );
}

/// OV170-165 plan tests 2 and 60: `--mode` and `--auto` persist, answer the pending
/// question, and a refused value leaves the stored file byte for byte.
#[test]
fn ov170_165_mode_and_auto_settings_persist_and_refusals_keep_the_file() {
    let root = all_hosts();
    let path = root.path().join(".hive/config/user-setup.yml");
    let user = root.path().to_string_lossy().into_owned();
    assert_eq!(status_report(root.path())["mode_question_pending"], true);
    let set = |arguments: &[&str]| {
        let mut all: Vec<String> = arguments.iter().map(|value| (*value).to_owned()).collect();
        all.push("--user-root".into());
        all.push(user.clone());
        run_set(&all)
    };
    let result = set(&["--mode", "auto"]);
    assert_eq!(
        result.code, "hive.usage-guard-updated",
        "{}",
        result.message
    );
    let stored: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored["usage_guard"]["mode"], "auto");
    assert!(stored["usage_guard"].get("mode_question_pending").is_none());
    assert_eq!(
        guard_of(root.path()).mode,
        Some(hive_core::usage_guard::auto::GuardMode::Auto)
    );
    assert_eq!(set(&["--mode", "auto"]).code, "hive.usage-guard-unchanged");

    let result = set(&["--auto", "weekly_floor_percent=10"]);
    assert_eq!(
        result.code, "hive.usage-guard-updated",
        "{}",
        result.message
    );
    let stored: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored["usage_guard"]["auto"]["weekly_floor_percent"], 10);

    let result = set(&["--tool", "codex", "--mode", "hard-cap"]);
    assert_eq!(
        result.code, "hive.usage-guard-updated",
        "{}",
        result.message
    );
    let guard = guard_of(root.path());
    assert_eq!(
        guard.effective_mode("codex").0,
        hive_core::usage_guard::auto::GuardMode::HardCap
    );
    assert_eq!(
        guard.effective_mode("claude").0,
        hive_core::usage_guard::auto::GuardMode::Auto
    );

    let before = fs::read(&path).unwrap();
    for refused in [
        vec!["--auto", "weekly_floor_percent=100"],
        vec!["--auto", "unknown_key=1"],
        vec!["--auto", "max_slots=0"],
        vec!["--mode", "loose"],
        vec!["--mode", "auto", "--threshold", "10"],
    ] {
        let result = set(&refused);
        assert_ne!(result.exit_code, 0, "{refused:?} was accepted");
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "{refused:?} changed the file"
        );
    }
}

fn tool_call(tool: &str) -> Value {
    json!({"hook_event_name": "PreToolUse", "tool_name": tool, "session_id": "hook-session"})
}

/// Plan test 52 (OV170-172): in `auto` a direct tool call or prompt below the weekly floor
/// continues with a notice, while a call that starts a subagent is stopped.
#[test]
fn fifty_two_auto_hook_notices_direct_calls_and_stops_subagent_starts() {
    let root = root_with(&["claude", "antigravity"], "  mode: auto\n");
    store(root.path(), &claude_reading(30, 50.0, 3.0));
    let direct = decide(
        Event::ClaudePreToolUse,
        &tool_call("Bash"),
        root.path(),
        NOW,
    );
    assert!(direct.get("continue").is_none(), "{direct}");
    assert!(direct["systemMessage"]
        .as_str()
        .is_some_and(|line| line.contains("weekly limit 3%")));
    let prompt = decide(
        Event::ClaudeUserPromptSubmit,
        &Value::Null,
        root.path(),
        NOW,
    );
    assert!(prompt.get("decision").is_none(), "{prompt}");
    assert!(prompt["systemMessage"].as_str().is_some());
    for tool in super::hook::CLAUDE_SUBAGENT_TOOLS {
        let stopped = decide(Event::ClaudePreToolUse, &tool_call(tool), root.path(), NOW);
        assert_eq!(stopped["continue"], false, "{tool}");
        assert_eq!(
            stopped["hookSpecificOutput"]["permissionDecision"], "deny",
            "{tool}"
        );
        assert!(stopped["stopReason"]
            .as_str()
            .unwrap()
            .contains("hive.usage-auto-weekly-floor"));
    }
    // Antigravity: a direct tool call keeps its own permission review and gets the notice.
    let antigravity = ToolReading::new("antigravity", "antigravity-statusline", NOW - 30)
        .with_limit(Limit::Weekly, 3.0, NOW + 86_400);
    store(root.path(), &antigravity);
    let answer = decide(
        Event::AntigravityPreToolUse,
        &tool_call("run_command"),
        root.path(),
        NOW,
    );
    assert_eq!(answer["decision"], "ask");
    assert!(answer["reason"].as_str().unwrap().contains("auto pacing"));
    assert_eq!(
        decide(
            Event::AntigravityPreInvocation,
            &Value::Null,
            root.path(),
            NOW
        ),
        json!({})
    );
}

/// OV170-234 (maintainer decision D2): usage unknown never stops automatic work. No reading,
/// an old reading or a reading whose reset has passed lets a subagent or session start, with a
/// one-line notice; a direct call stays silent.
#[test]
fn ov170_234_unknown_usage_lets_subagent_and_session_starts_pass_with_a_notice() {
    let root = root_with(&["claude"], "  mode: auto\n");
    for tool in super::hook::CLAUDE_SUBAGENT_TOOLS {
        let answer = decide(Event::ClaudePreToolUse, &tool_call(tool), root.path(), NOW);
        assert!(answer.get("continue").is_none(), "{tool}: {answer}");
        assert!(
            answer.get("hookSpecificOutput").is_none(),
            "{tool}: {answer}"
        );
        let line = answer["systemMessage"].as_str().expect("one-line notice");
        assert!(!line.contains('\n'), "{line}");
    }
    // A reading past the line whose reset time has passed is unknown again: it passes.
    let reset_passed = ToolReading::new("claude", "claude-statusline", NOW - 7_200)
        .with_limit(Limit::FiveHour, 0.0, NOW - 60)
        .with_limit(Limit::Weekly, 2.0, NOW - 60);
    store(root.path(), &reset_passed);
    let start = decide(
        Event::ClaudePreToolUse,
        &tool_call("mcp__ccd_session__start_session"),
        root.path(),
        NOW,
    );
    assert!(start.get("continue").is_none(), "{start}");
    // A healthy reading older than 120 seconds no longer stops anything.
    store(root.path(), &claude_reading(3_000, 80.0, 80.0));
    let agent = decide(
        Event::ClaudePreToolUse,
        &tool_call("Agent"),
        root.path(),
        NOW,
    );
    assert!(agent.get("continue").is_none(), "{agent}");
    assert_eq!(
        decide(
            Event::ClaudePreToolUse,
            &tool_call("Read"),
            root.path(),
            NOW
        ),
        json!({})
    );
}

/// OV170-234 (D2): a measured reading inside the line lets automatic work start, also while
/// the 5-hour pace is tight; only a measured value past the line before its reset stops it,
/// however old the reading is, and the stop names the number and the reset.
#[test]
fn ov170_234_only_a_measured_value_past_the_line_before_reset_stops_automatic_work() {
    let root = root_with(&["claude"], "  mode: auto\n");
    let agent = tool_call("Agent");
    // Past the weekly line, measured an hour ago, reset still ahead: stop.
    store(root.path(), &claude_reading(3_600, 80.0, 3.0));
    let stopped = decide(Event::ClaudePreToolUse, &agent, root.path(), NOW);
    assert_eq!(stopped["continue"], false, "{stopped}");
    let reason = stopped["stopReason"].as_str().unwrap();
    assert!(reason.contains("hive.usage-auto-weekly-floor"), "{reason}");
    assert!(reason.contains("3%"), "{reason}");
    // A used-up 5-hour limit before its reset also stops.
    store(root.path(), &claude_reading(40, 0.0, 80.0));
    assert_eq!(
        decide(Event::ClaudePreToolUse, &agent, root.path(), NOW)["continue"],
        false
    );
    // Inside the line, including a nearly used 5-hour limit that resets soon.
    store(root.path(), &claude_reading(31, 5.0, 80.0));
    assert!(decide(Event::ClaudePreToolUse, &agent, root.path(), NOW)
        .get("continue")
        .is_none());
    store(root.path(), &claude_reading(30, 80.0, 80.0));
    assert_eq!(
        decide(Event::ClaudePreToolUse, &agent, root.path(), NOW),
        json!({})
    );
    // Direct work always passes.
    assert!(decide(
        Event::ClaudePreToolUse,
        &tool_call("Bash"),
        root.path(),
        NOW
    )
    .get("continue")
    .is_none());
}

/// OV170-234 defect 3: `hive usage session --action disable` really turns the hook off for
/// that session, in `auto` and in `hard-cap`; other sessions keep the guard.
#[test]
fn ov170_234_session_disable_really_turns_the_hook_off_for_that_session() {
    for extra in ["  mode: auto\n", "  mode: hard-cap\n"] {
        let root = root_with(&["claude"], extra);
        let project = tempfile::tempdir().unwrap();
        crate::usage_control::disable_session_for_test(
            project.path(),
            root.path(),
            "claude",
            "off-session",
        );
        store(root.path(), &claude_reading(30, 0.0, 0.0));
        let nested = project.path().join("src");
        fs::create_dir_all(&nested).unwrap();
        for tool in ["Agent", "Bash"] {
            let off = json!({"tool_name": tool, "session_id": "off-session",
                "cwd": nested.to_string_lossy()});
            assert_eq!(
                decide(Event::ClaudePreToolUse, &off, root.path(), NOW),
                json!({}),
                "{extra} {tool}"
            );
        }
        let other = json!({"tool_name": "Agent", "session_id": "other-session",
            "cwd": project.path().to_string_lossy()});
        assert_eq!(
            decide(Event::ClaudePreToolUse, &other, root.path(), NOW)["continue"],
            false,
            "{extra}"
        );
    }
}

/// OV170-240 A1: use inside one Claude limit window only grows, so a value past the floor counts
/// until that window's reset, however old it is. An old value above the floor, a passed or
/// unknown reset, and other tools' old values stay unknown.
#[test]
fn a_crossing_counts_until_its_reset_and_an_old_healthy_value_never_does() {
    let limits = effective_limits(&guard_of(all_hosts().path()), SelectedHost::Claude);
    let reading = |tool: &str, five_hour: f64, weekly: f64, weekly_reset: u64| {
        ToolReading::new(tool, "test", NOW)
            .with_limit(Limit::FiveHour, five_hour, NOW + 3_600)
            .with_limit(Limit::Weekly, weekly, weekly_reset)
    };
    let reset = NOW + 86_400;
    let crossed = reading("claude", 50.0, 12.0, reset);
    match evaluate(&limits, Some(&crossed), reset - 1) {
        Verdict::Below(crossings) => {
            assert_eq!(crossings.len(), 1);
            assert_eq!(crossings[0].limit, Limit::Weekly);
        }
        other => panic!("the crossing holds until its reset: {other:?}"),
    }
    let later = NOW + 3_000;
    for (stale, at) in [
        (crossed, reset),
        (reading("claude", 50.0, 50.0, reset), later),
        (reading("claude", 50.0, 12.0, 0), later),
        (reading("codex", 50.0, 12.0, reset), later),
        (reading("antigravity", 50.0, 12.0, reset), later),
    ] {
        assert_eq!(
            evaluate(&limits, Some(&stale), at),
            Verdict::Unknown("reading-stale"),
            "{stale:?} at {at}"
        );
    }
}

/// OV170-240 A2: `rate_limits` in the hook input is read as it is. Without it, or with a shape
/// Hive does not know, the hook answers from the stored reading as before.
#[test]
fn rate_limits_in_the_hook_input_are_used_and_their_absence_is_ignored() {
    let window = |used: f64, reset: u64| json!({"used_percentage": used, "resets_at": reset});
    let with = |limits: Value| {
        let mut input = tool_call("Bash");
        input["rate_limits"] = limits;
        input
    };
    let root = root_with(&["claude"], "  mode: hard-cap\n");
    let answer = |input: &Value| decide(Event::ClaudePreToolUse, input, root.path(), NOW);
    let crossing = with(json!({"seven_day": window(88.0, NOW + 86_400)}));
    // No stored reading: the input alone decides, and nothing is written.
    let stopped = answer(&crossing);
    assert_eq!(stopped["continue"], false, "{stopped}");
    assert!(stopped["stopReason"]
        .as_str()
        .unwrap()
        .contains("claude-hook-input"));
    assert!(reading::read(root.path(), "claude").is_none());
    let ignored = [
        tool_call("Bash"),
        with(Value::Null),
        with(json!("unknown shape")),
        with(json!({"seven_day": {"used_percentage": "88", "resets_at": NOW + 60}})),
        with(json!({"seven_day": {"used_percentage": -1.0, "resets_at": NOW + 60}})),
        with(json!({"seven_day": window(88.0, NOW)})),
        with(json!({"seven_day": {"used_percentage": 88.0}})),
    ];
    for input in &ignored {
        assert_eq!(answer(input), json!({}), "{input}");
    }
    // With a stored crossing the same inputs change nothing, and a newer healthy value wins.
    store(root.path(), &claude_reading(60, 50.0, 12.0));
    for input in &ignored {
        let stopped = answer(input);
        assert_eq!(stopped["continue"], false, "{input}");
        assert!(stopped["stopReason"]
            .as_str()
            .unwrap()
            .contains("claude-statusline"));
    }
    let healthy = with(json!({"seven_day": window(10.0, NOW + 86_400)}));
    assert_eq!(answer(&healthy), json!({}));
    // A limit the input leaves out keeps its stored value.
    let other = with(json!({"five_hour": window(10.0, NOW + 3_600)}));
    assert_eq!(answer(&other)["continue"], false);
    // Used past 100 percent is an empty limit; `auto` stops only the subagent start.
    let auto = root_with(&["claude"], "  mode: auto\n");
    let mut agent = tool_call("Agent");
    agent["rate_limits"] = json!({"five_hour": window(104.0, NOW + 3_600)});
    let stopped = decide(Event::ClaudePreToolUse, &agent, auto.path(), NOW);
    assert!(stopped["stopReason"]
        .as_str()
        .is_some_and(|reason| reason.contains("hive.usage-auto-exhausted")));
}

/// `hard-cap` and a setup still waiting for the mode question keep the old hook: a direct call
/// under the floor stops, and a missing reading never blocks (design 7th round).
#[test]
fn hard_cap_and_pending_question_keep_the_old_hook() {
    for extra in ["  mode: hard-cap\n", ""] {
        let root = root_with(&["claude"], extra);
        assert_eq!(
            decide(
                Event::ClaudePreToolUse,
                &tool_call("Agent"),
                root.path(),
                NOW
            ),
            json!({}),
            "{extra}"
        );
        store(root.path(), &claude_reading(30, 50.0, 3.0));
        for tool in ["Bash", "Agent"] {
            assert_eq!(
                decide(Event::ClaudePreToolUse, &tool_call(tool), root.path(), NOW)["continue"],
                false,
                "{extra} {tool}"
            );
        }
    }
}
