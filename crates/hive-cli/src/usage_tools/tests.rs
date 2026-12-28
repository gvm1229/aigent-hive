//! One named test per approved spec item (OV170-053 fix 3) and per ADR-0032 rule (UM-1 to UM-3).
//! Temporary folders only; fake Discord sender; no real host, network or user folder.
use super::hook::{decide, Event};
use super::notice::{record_with, send_pending_with};
use super::reading::{self, Limit, LimitReading, ToolReading};
use super::*;
use crate::discord::NotificationOutcome;
use serde_json::{json, Value};
use std::fs;

const NOW: u64 = 2_000_000_000;

fn root_with(hosts: &[&str], extra: &str) -> tempfile::TempDir {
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
            "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n{hosts}skills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n{extra}  discord:\n    enabled: true\n    default_channel_id: '100000000000000001'\n    request_privacy: summary\n    message_fields:\n      - project\n"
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
    assert!(reading::write(root, stored, NOW).unwrap());
}

fn preferences_of(root: &std::path::Path) -> crate::user_setup::UsageMonitorPreferences {
    load_config(root).unwrap().usage_monitor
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
        "  host_windows:\n    claude:\n      five_hour_limit: true\n      windows: weekly\n      weekly_threshold_remaining_percent: 30\n",
    );
    let prefs = preferences_of(root.path());
    // The single threshold (20) fills both limits of a tool without older per-app choices.
    let codex = effective_limits(&prefs, SelectedHost::Codex);
    assert_eq!(
        (codex.five_hour, codex.weekly, codex.origin),
        (Some(20), Some(20), "single-threshold")
    );
    let antigravity = effective_limits(&prefs, SelectedHost::Antigravity);
    assert_eq!(
        (antigravity.five_hour, antigravity.weekly),
        (Some(20), Some(20))
    );
    // An older per-app choice keeps its unchecked limit unchecked (lossless meaning).
    let claude = effective_limits(&prefs, SelectedHost::Claude);
    assert_eq!(
        (claude.five_hour, claude.weekly, claude.origin),
        (None, Some(30), "host-windows")
    );
    // A stored entry wins and the older keys are still read and kept.
    let root = root_with(
        &["codex"],
        "  tools:\n    codex:\n      five_hour_remaining_percent: 15\n      weekly_remaining_percent: 25\n",
    );
    let prefs = preferences_of(root.path());
    let codex = effective_limits(&prefs, SelectedHost::Codex);
    assert_eq!(
        (codex.five_hour, codex.weekly, codex.origin),
        (Some(15), Some(25), "tools")
    );
    assert_eq!(prefs.threshold_remaining_percent, 20);
}

#[test]
fn spec2_set_command_stores_one_tool_limit_and_names_the_tool_and_limit() {
    let root = all_hosts();
    let update =
        crate::user_setup::set_tool_floor(root.path(), SelectedHost::Claude, false, 35).unwrap();
    assert_eq!(update.previous.weekly_remaining_percent, 20);
    assert_eq!(update.current.weekly_remaining_percent, 35);
    assert_eq!(update.current.five_hour_remaining_percent, 20);
    let stored: Value =
        serde_yaml::from_slice(&fs::read(root.path().join(".hive/config/user-setup.yml")).unwrap())
            .unwrap();
    assert_eq!(
        stored["usage_monitor"]["tools"]["claude"],
        json!({"five_hour_remaining_percent":20,"weekly_remaining_percent":35})
    );
    // The older single threshold stays stored; other tools keep migrating from it.
    assert_eq!(stored["usage_monitor"]["threshold_remaining_percent"], 20);
    assert!(stored["usage_monitor"]["tools"].get("codex").is_none());
    // The same value again changes nothing.
    let again =
        crate::user_setup::set_tool_floor(root.path(), SelectedHost::Claude, false, 35).unwrap();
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
        result.code, "hive.usage-monitor-updated",
        "{}",
        result.message
    );
    assert!(result.message.contains("Codex") && result.message.contains("5-hour limit"));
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
        summary.contains("Claude Code: on (claude-statusline, 2 min old)"),
        "{summary}"
    );
    assert!(
        summary.contains("weekly limit 30% left, floor 35%"),
        "{summary}"
    );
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
        sent[0].starts_with("⚠️ **Claude usage notice**\n\n📅 Weekly  🟥⬜⬜⬜⬜⬜⬜⬜⬜⬜ 15%\n🎯 Floor  20%\n\n🔄 Resets  <t:"),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].ends_with(
            "\n\n💡 Put off large work, do only small work\n▶️ Work you asked for goes on"
        ),
        "{}",
        sent[0]
    );
    assert!(
        sent[1].starts_with("⚠️ **Codex usage notice**\n\n⏱️ 5-hour  ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ 3%\n"),
        "{}",
        sent[1]
    );
    assert!(
        sent[1].ends_with("\n\n💡 Start with small work\n▶️ Work you asked for goes on"),
        "{}",
        sent[1]
    );
    assert_eq!(
        sent[2],
        "🎉 **Claude weekly usage was reset**\n\n📅 Weekly  🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 100%"
    );
    let state: Value = serde_json::from_slice(
        &fs::read(
            root.path()
                .join(".hive/runtime/usage-readings/tools/notices.json"),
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
        weekly[0].contains("📅 Weekly  🟨🟨⬜⬜⬜⬜⬜⬜⬜⬜ 20%"),
        "{weekly:?}"
    );
    // The other measured limit is shown too, and only the low one names its reset.
    assert!(
        weekly[0].contains("⏱️ 5-hour  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 90%"),
        "{weekly:?}"
    );
    assert_eq!(weekly[0].matches("🔄").count(), 1, "{weekly:?}");
    assert!(
        weekly[0].ends_with("▶️ Work you asked for goes on"),
        "{weekly:?}"
    );
    let five = observe(10.0, NOW + 21_600, 19.0, NOW + 3_900);
    assert_eq!(
        five.len(),
        1,
        "the other limit is still announced: {five:?}"
    );
    assert!(
        five[0].contains("⏱️ 5-hour  🟥⬜⬜⬜⬜⬜⬜⬜⬜⬜ 10%"),
        "{five:?}"
    );
    let reset = observe(100.0, NOW + 40_000, 19.0, NOW + 21_700);
    assert_eq!(
        reset,
        ["🎉 **Antigravity 5-hour usage was reset**\n\n⏱️ 5-hour  🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 100%"]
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
        sent[1].contains("👀 The next Claude session shows the new value"),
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
                json!("on"),
                json!("codex-app-server"),
                json!(30)
            ),
            (
                "claude".to_owned(),
                json!("on"),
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
    // `hive doctor` embeds the same report under `data.usage_tools`.
    let report = status_report(root.path());
    assert_eq!(report["configured"], true);
    assert!(report["tools"][0].get("stale_after_seconds").is_some());
    assert_eq!(
        status_report(tempfile::tempdir().unwrap().path())["configured"],
        false
    );
}

/// OV170-165 plan test 60: `--auto` persists, and a refused value or a removed stop option
/// leaves the stored file byte for byte.
#[test]
fn auto_settings_persist_and_refusals_keep_the_file() {
    let root = all_hosts();
    let path = root.path().join(".hive/config/user-setup.yml");
    let user = root.path().to_string_lossy().into_owned();
    let set = |arguments: &[&str]| {
        let mut all: Vec<String> = arguments.iter().map(|value| (*value).to_owned()).collect();
        all.push("--user-root".into());
        all.push(user.clone());
        run_set(&all)
    };
    let result = set(&["--auto", "weekly_floor_percent=10"]);
    assert_eq!(
        result.code, "hive.usage-monitor-updated",
        "{}",
        result.message
    );
    let stored: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored["usage_monitor"]["auto"]["weekly_floor_percent"], 10);
    assert_eq!(
        set(&["--auto", "weekly_floor_percent=10"]).code,
        "hive.usage-monitor-unchanged"
    );
    let result = set(&["--tool", "codex", "--auto", "max_slots=1"]);
    assert_eq!(
        result.code, "hive.usage-monitor-updated",
        "{}",
        result.message
    );
    let prefs = preferences_of(root.path());
    assert_eq!(prefs.auto_settings("codex").max_slots, 1);
    assert_eq!(prefs.auto_settings("claude").max_slots, 3);

    let before = fs::read(&path).unwrap();
    for refused in [
        vec!["--auto", "weekly_floor_percent=100"],
        vec!["--auto", "unknown_key=1"],
        vec!["--auto", "max_slots=0"],
        vec!["--auto", "max_slots=2", "--threshold", "10"],
        vec!["--mode", "auto"],
        vec!["--mode", "hard-cap"],
        vec!["--tool", "codex", "--desktop-stop", "on"],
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

/// Any answer that would stop a session, a request or a tool call.
fn stops(answer: &Value) -> bool {
    answer.get("continue").is_some()
        || answer.get("stopReason").is_some()
        || answer.get("terminationBehavior").is_some()
        || matches!(answer["decision"].as_str(), Some("block" | "deny"))
        || answer["hookSpecificOutput"]["permissionDecision"] == "deny"
}

const DIRECT: [(Event, &str); 5] = [
    (Event::ClaudePreToolUse, "Bash"),
    (Event::ClaudePreToolUse, "Edit"),
    (Event::ClaudePreToolUse, "Read"),
    (Event::ClaudeUserPromptSubmit, ""),
    (Event::AntigravityPreToolUse, "run_command"),
];

/// UM-1: whatever is left, 0% included, and whatever stop choice an older setup holds, a typed
/// request and a direct tool call are never blocked; at or below a floor they get a notice.
#[test]
fn um_1_direct_requests_and_tool_use_are_never_blocked() {
    let hard_cap = "  mode: hard-cap\n  tools:\n    claude:\n      five_hour_remaining_percent: 20\n      weekly_remaining_percent: 20\n      mode: hard-cap\n    codex:\n      five_hour_remaining_percent: 20\n      weekly_remaining_percent: 20\n      desktop_stop: true\n";
    for extra in ["", "  mode: auto\n", hard_cap] {
        let root = root_with(&["codex", "claude", "antigravity"], extra);
        for (at, left) in (0..).zip([100.0, 20.0, 12.0, 3.0, 0.0]) {
            for tool in ["claude", "antigravity"] {
                store(
                    root.path(),
                    &ToolReading::new(tool, "test", NOW - 100 + at)
                        .with_limit(Limit::FiveHour, left, NOW + 3_600)
                        .with_limit(Limit::Weekly, left, NOW + 86_400),
                );
            }
            for (event, tool) in DIRECT {
                let answer = decide(event, &tool_call(tool), root.path(), NOW);
                assert!(!stops(&answer), "{extra} {left} {event:?}: {answer}");
                let line = answer["systemMessage"]
                    .as_str()
                    .or_else(|| answer["reason"].as_str())
                    .unwrap_or_default();
                assert_eq!(
                    line.contains("auto pacing"),
                    left <= 20.0,
                    "{left} {event:?}: {answer}"
                );
            }
        }
    }
}

/// OV170-376: `ask` makes Antigravity open a permission prompt for every tool call, and the
/// reason of that prompt was English for a Korean user. Hive leaves the decision to the host.
#[test]
fn antigravity_tool_calls_open_no_hive_permission_prompt() {
    for (language, words) in [("ko", "Hive 사용량 자동 조절"), ("en", "Hive auto pacing")] {
        let root = all_hosts();
        let setup = root.path().join(".hive/config/user-setup.yml");
        let text = fs::read_to_string(&setup).unwrap();
        fs::write(
            &setup,
            text.replace(
                "interface_language: en",
                &format!("interface_language: {language}"),
            ),
        )
        .unwrap();
        let call = tool_call("run_command");
        let quiet = decide(Event::AntigravityPreToolUse, &call, root.path(), NOW);
        assert_eq!(quiet, json!({}), "{language}");
        store(
            root.path(),
            &ToolReading::new("antigravity", "test", NOW)
                .with_limit(Limit::FiveHour, 3.0, NOW + 3_600)
                .with_limit(Limit::Weekly, 3.0, NOW + 86_400),
        );
        let low = decide(Event::AntigravityPreToolUse, &call, root.path(), NOW);
        assert!(low.get("decision").is_none(), "{low}");
        assert!(low.get("permissionOverrides").is_none(), "{low}");
        assert!(low["reason"].as_str().unwrap().contains(words), "{low}");
    }
}

/// UM-2 at the hook: at or below a floor only a call that starts a subagent or a session is
/// denied. The denial is for that one call; it never ends the turn.
#[test]
fn um_2_the_hook_holds_back_only_new_subagents_and_sessions() {
    let root = all_hosts();
    for (five_hour, weekly, code) in [
        (50.0, 20.0, "hive.usage-auto-weekly-floor"),
        (50.0, 3.0, "hive.usage-auto-weekly-floor"),
        (20.0, 50.0, "hive.usage-auto-threshold"),
        (0.0, 50.0, "hive.usage-auto-exhausted"),
    ] {
        fs::remove_dir_all(root.path().join(".hive/runtime")).ok();
        store(root.path(), &claude_reading(30, five_hour, weekly));
        for tool in super::hook::CLAUDE_SUBAGENT_TOOLS {
            let held = decide(Event::ClaudePreToolUse, &tool_call(tool), root.path(), NOW);
            let output = &held["hookSpecificOutput"];
            assert_eq!(output["permissionDecision"], "deny", "{tool}: {held}");
            let reason = output["permissionDecisionReason"].as_str().unwrap();
            assert!(reason.contains(code), "{reason}");
            assert!(reason.contains("Work you ask for directly continues"));
            assert!(reason.contains("Reset time: 2"), "{reason}");
            assert!(held.get("continue").is_none(), "{held}");
        }
    }
    fs::remove_dir_all(root.path().join(".hive/runtime")).unwrap();
    store(root.path(), &claude_reading(0, 50.0, 60.0));
    assert_eq!(
        decide(
            Event::ClaudePreToolUse,
            &tool_call("Agent"),
            root.path(),
            NOW
        ),
        json!({})
    );
}

/// UM-3 at the hook and the notices: without a usable value nothing is blocked and nothing goes
/// to Discord.
#[test]
fn um_3_an_unusable_measurement_blocks_nothing_and_sends_nothing() {
    let root = all_hosts();
    let old = claude_reading(15 * 60 + 1, 50.0, 50.0);
    let past = ToolReading::new("claude", "claude-statusline", NOW - 60)
        .with_limit(Limit::FiveHour, 0.0, NOW - 1)
        .with_limit(Limit::Weekly, 0.0, NOW - 1);
    for stored in [None, Some(old), Some(past)] {
        fs::remove_dir_all(root.path().join(".hive/runtime")).ok();
        if let Some(stored) = &stored {
            let sent = record_with(root.path(), stored, NOW, |_, _, text| {
                panic!("nothing is announced: {text}")
            });
            assert_eq!(sent, None);
        }
        for (event, tool) in DIRECT {
            let answer = decide(event, &tool_call(tool), root.path(), NOW);
            assert_eq!(answer, Event::pass(), "{stored:?} {event:?}");
        }
        for tool in super::hook::CLAUDE_SUBAGENT_TOOLS {
            let answer = decide(Event::ClaudePreToolUse, &tool_call(tool), root.path(), NOW);
            assert!(!stops(&answer), "{stored:?} {tool}: {answer}");
        }
    }
    let status = tool_status(
        &load_config(root.path()).unwrap(),
        root.path(),
        SelectedHost::Claude,
        NOW,
    );
    assert_eq!(status["mode"], "usage-unknown");
}

/// The status names what Hive can hold back on each host and never promises a stop.
#[test]
fn the_status_names_what_each_host_can_hold_back() {
    let root = all_hosts();
    let config = load_config(root.path()).unwrap();
    for tool in TOOLS {
        let status = tool_status(&config, root.path(), tool, NOW);
        let text = status["surfaces"].to_string();
        assert!(text.contains("work-you-ask-for: notice only, never stopped"));
        assert_eq!(
            text.contains("held back by the Hive plugin hook"),
            tool == SelectedHost::Claude
        );
        for removed in ["desktop_stop", "stop_path", "guard_mode"] {
            assert!(status.get(removed).is_none(), "{removed}");
        }
    }
}

/// Antigravity quota pools map to the two limits; unknown pools are left out.
#[test]
fn antigravity_quota_pools_become_the_two_limits() {
    let quota: std::collections::BTreeMap<String, Value> = serde_json::from_value(json!({
        "gemini-weekly": {"remaining_fraction": 0.1, "reset_time": "2033-05-20T03:33:20Z"},
        "3p-5h": {"remaining_fraction": 0.9, "reset_time": "2033-05-20T03:33:20Z"},
        "unknown-pool": {"remaining_fraction": 0.0, "reset_time": "2033-05-20T03:33:20Z"},
    }))
    .unwrap();
    let stored = reading::from_antigravity_quota(&quota, NOW).unwrap();
    let left = |limit| stored.limit(limit).unwrap().remaining_percent.round();
    assert_eq!((left(Limit::Weekly), left(Limit::FiveHour)), (10.0, 90.0));
    assert_eq!(
        serde_json::to_value(&stored.pools).unwrap(),
        json!({"weekly": "gemini", "five-hour": "3p"})
    );
    // The name follows the pool with the least left, whatever the order of the buckets.
    let both: std::collections::BTreeMap<String, Value> = serde_json::from_value(json!({
        "3p-weekly": {"remaining_fraction": 0.5, "reset_time": "2033-05-20T03:33:20Z"},
        "gemini-weekly": {"remaining_fraction": 0.7, "reset_time": "2033-05-20T03:33:20Z"},
        "3p-5h": {"remaining_fraction": 0.8, "reset_time": "2033-05-20T03:33:20Z"},
        "gemini-5h": {"remaining_fraction": 0.2, "reset_time": "2033-05-20T03:33:20Z"},
    }))
    .unwrap();
    let stored = reading::from_antigravity_quota(&both, NOW).unwrap();
    assert_eq!(
        serde_json::to_value(&stored.pools).unwrap(),
        json!({"weekly": "3p", "five-hour": "gemini"})
    );
    // A stored value without pool names, from an earlier version, still reads.
    let mut old = serde_json::to_value(&stored).unwrap();
    old.as_object_mut().unwrap().remove("pools");
    let old: ToolReading = serde_json::from_value(old).unwrap();
    assert!(old.pools.is_empty());
}

/// OV170-234 (maintainer decision D2): usage unknown never stops automatic work. No reading,
/// an old reading or a reading whose reset has passed lets a subagent or session start, with a
/// one-line notice; a direct call stays silent.
#[test]
fn ov170_234_unknown_usage_lets_subagent_and_session_starts_pass_with_a_notice() {
    let root = root_with(&["claude"], "");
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
    let root = root_with(&["claude"], "");
    let agent = tool_call("Agent");
    // Past the weekly line, measured an hour ago, reset still ahead: stop.
    store(root.path(), &claude_reading(3_600, 80.0, 3.0));
    let stopped = decide(Event::ClaudePreToolUse, &agent, root.path(), NOW);
    assert!(stops(&stopped), "{stopped}");
    let reason = stopped["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap();
    assert!(reason.contains("hive.usage-auto-weekly-floor"), "{reason}");
    assert!(reason.contains("3%"), "{reason}");
    // A used-up 5-hour limit before its reset also stops.
    store(root.path(), &claude_reading(40, 0.0, 80.0));
    assert!(stops(&decide(
        Event::ClaudePreToolUse,
        &agent,
        root.path(),
        NOW
    )));
    // Inside the line: a 5-hour limit that is low but above the user's 20% passes.
    store(root.path(), &claude_reading(31, 25.0, 80.0));
    assert!(!stops(&decide(
        Event::ClaudePreToolUse,
        &agent,
        root.path(),
        NOW
    )));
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
/// that session; other sessions keep the check.
#[test]
fn ov170_234_session_disable_really_turns_the_hook_off_for_that_session() {
    let root = root_with(&["claude"], "");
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
            "{tool}"
        );
    }
    let other = json!({"tool_name": "Agent", "session_id": "other-session",
        "cwd": project.path().to_string_lossy()});
    assert!(stops(&decide(
        Event::ClaudePreToolUse,
        &other,
        root.path(),
        NOW
    )));
}

/// OV170-240 A1: use inside one Claude limit window only grows, so a value past the floor counts
/// until that window's reset, however old it is. An old value above the floor, a passed or
/// unknown reset, and other tools' old values stay unknown.
#[test]
fn a_crossing_counts_until_its_reset_and_an_old_healthy_value_never_does() {
    let limits = effective_limits(&preferences_of(all_hosts().path()), SelectedHost::Claude);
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

/// OV170-240 A1: Claude Code may leave out one limit on its own. That gap does not undo a
/// crossing measured before, and an omitted value above the line is not kept as if it were new.
#[test]
fn a_reading_that_leaves_out_a_limit_keeps_only_its_crossing() {
    let root = all_hosts();
    let send = |_: bool, _: Option<&str>, _: &str| NotificationOutcome::Sent;
    let partial = |tool: &str, at: u64| {
        ToolReading::new(tool, "test", at).with_limit(Limit::FiveHour, 60.0, NOW + 7_200)
    };
    let weekly = |tool: &str| {
        reading::read(root.path(), tool)
            .unwrap()
            .limit(Limit::Weekly)
            .map(|value| value.remaining_percent)
    };
    store(root.path(), &claude_reading(60, 50.0, 12.0));
    record_with(root.path(), &partial("claude", NOW), NOW, send);
    assert_eq!(weekly("claude"), Some(12.0));
    // A subagent start is still held back for the measured weekly value.
    let held = decide(
        Event::ClaudePreToolUse,
        &tool_call("Agent"),
        root.path(),
        NOW,
    );
    assert!(held["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .is_some_and(|reason| reason.contains("hive.usage-auto-weekly-floor")));
    // After the weekly reset nothing is kept.
    let reset = NOW + 86_400;
    record_with(root.path(), &partial("claude", reset), reset, send);
    assert_eq!(weekly("claude"), None);
    // A healthy value and other tools are not kept.
    let healthy = root_with(&["claude"], "");
    store(healthy.path(), &claude_reading(60, 50.0, 70.0));
    record_with(healthy.path(), &partial("claude", NOW), NOW, send);
    let kept = reading::read(healthy.path(), "claude").unwrap();
    assert!(kept.limit(Limit::Weekly).is_none());
    let codex =
        ToolReading::new("codex", "test", NOW - 60).with_limit(Limit::Weekly, 12.0, NOW + 86_400);
    store(root.path(), &codex);
    record_with(root.path(), &partial("codex", NOW), NOW, send);
    assert_eq!(weekly("codex"), None);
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
    let root = root_with(&["claude"], "");
    let line = |input: &Value| {
        decide(Event::ClaudePreToolUse, input, root.path(), NOW)["systemMessage"]
            .as_str()
            .map(str::to_owned)
    };
    let crossing = with(json!({"seven_day": window(88.0, NOW + 86_400)}));
    // No stored reading: the input alone decides, and nothing is written.
    assert!(line(&crossing).unwrap().contains("weekly limit 12%"));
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
        assert_eq!(line(input), None, "{input}");
    }
    // With a stored crossing the same inputs change nothing, and a newer healthy value wins.
    store(root.path(), &claude_reading(60, 50.0, 12.0));
    for input in &ignored {
        assert!(line(input).unwrap().contains("weekly limit 12%"), "{input}");
    }
    let healthy = with(json!({"seven_day": window(10.0, NOW + 86_400)}));
    assert_eq!(line(&healthy), None);
    // A limit the input leaves out keeps its stored value.
    let other = with(json!({"five_hour": window(10.0, NOW + 3_600)}));
    assert!(line(&other).unwrap().contains("weekly limit 12%"));
    // Used past 100 percent is an empty limit; it holds back only the subagent start.
    let fresh = root_with(&["claude"], "");
    let mut agent = tool_call("Agent");
    agent["rate_limits"] = json!({"five_hour": window(104.0, NOW + 3_600)});
    let held = decide(Event::ClaudePreToolUse, &agent, fresh.path(), NOW);
    assert!(held["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .is_some_and(|reason| reason.contains("hive.usage-auto-exhausted")));
}

/// UM-10: the status, the session start and the Discord notice (in its short form) give the same
/// advice in the user's language; a session start repeats it only when the judgment changed.
#[test]
fn um_10_every_surface_shows_the_advice_and_a_session_start_only_a_change() {
    let root = all_hosts();
    let path = root.path().join(".hive/config/user-setup.yml");
    let english = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        english.replace("interface_language: en", "interface_language: ko"),
    )
    .unwrap();
    let config = load_config(root.path()).unwrap();
    let start = |at: u64| session_start_line(root.path(), SelectedHost::Claude, Some("one"), at);
    let advice = "5시간 한도가 30%만 남았으니 작은 작업부터 하시는 것이 좋습니다. 초기화는 약 1시간 뒤이고, 시키신 일은 그대로 진행합니다.";

    store(root.path(), &claude_reading(60, 30.0, 80.0));
    let status = tool_status(&config, root.path(), SelectedHost::Claude, NOW);
    assert_eq!(
        status["recommendation"],
        json!({"state": "small-only", "line": advice})
    );
    let summary = status_summary(&json!({"tools": [status]}), true);
    assert!(summary.ends_with(&format!("\n  {advice}")), "{summary}");
    assert_eq!(
        start(NOW).unwrap(),
        format!("Aigent Hive 사용량 모니터 · Claude Code: {advice}")
    );
    // The same judgment with another amount is not said again; a changed one is, once.
    store(root.path(), &claude_reading(50, 28.0, 80.0));
    assert_eq!(start(NOW), None);
    // OV170-318: another session has not heard it, so it does.
    assert!(session_start_line(root.path(), SelectedHost::Claude, Some("two"), NOW).is_some());
    store(root.path(), &claude_reading(40, 90.0, 80.0));
    assert!(start(NOW)
        .unwrap()
        .contains("지금 큰 작업을 하시기 좋습니다"));
    assert_eq!(start(NOW), None);
    // Each tool keeps its own record.
    store(
        root.path(),
        &ToolReading::new("codex", "codex-app-server", NOW).with_limit(
            Limit::Weekly,
            90.0,
            NOW + 86_400,
        ),
    );
    let codex = session_start_line(root.path(), SelectedHost::Codex, Some("one"), NOW).unwrap();
    assert!(
        codex.contains("Codex: 주간 한도가 90% 남았으니 평소대로"),
        "{codex}"
    );

    let mut sent = Vec::new();
    record_with(
        root.path(),
        &claude_reading(0, 15.0, 80.0),
        NOW,
        |_, _, text| {
            sent.push(text.to_owned());
            NotificationOutcome::Sent
        },
    );
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].ends_with("\n\n💡 작은 작업부터 추천\n▶️ 시키신 일은 계속 진행"),
        "{}",
        sent[0]
    );
}

/// OV170-403: a session's own choice wins over the setting for every session, on and off, and a
/// start that stays quiet is not remembered as said.
#[test]
fn the_choice_of_a_session_decides_its_start_advice() {
    for tool in [
        SelectedHost::Claude,
        SelectedHost::Codex,
        SelectedHost::Antigravity,
    ] {
        let root = all_hosts();
        let stored = ToolReading::new(tool.as_str(), "test", NOW)
            .with_limit(Limit::FiveHour, 90.0, NOW + 3_600)
            .with_limit(Limit::Weekly, 90.0, NOW + 86_400);
        store(root.path(), &stored);
        let start =
            |session: Option<&str>| session_start_line(root.path(), tool, session, NOW).is_some();
        let choose = |session: &str, on: bool| {
            let change = Switches {
                advice: Some(on),
                ..Switches::default()
            };
            crate::usage_monitor::reminder::switch_session(root.path(), session, change, NOW)
                .unwrap();
        };
        choose("one", false);
        assert!(!start(Some("one")), "{tool:?}");
        assert!(start(Some("two")), "{tool:?}");
        choose("one", true);
        assert!(start(Some("one")), "{tool:?}");

        crate::user_setup::set_usage_switches(root.path(), Some(false), None).unwrap();
        choose("three", true);
        assert!(start(Some("three")), "{tool:?}");
        assert!(!start(Some("four")), "{tool:?}");
        assert!(!start(None), "{tool:?}");
    }
}

/// UM-11: whatever the advice is, a direct request and a direct tool call are never blocked.
#[test]
fn um_11_no_recommendation_blocks_direct_work() {
    let root = all_hosts();
    let mut seen = std::collections::BTreeSet::new();
    let reading = |five_hour: Option<(f64, u64)>, weekly: (f64, u64)| {
        let value = ToolReading::new("claude", "test", NOW);
        five_hour
            .into_iter()
            .fold(value, |value, (left, reset)| {
                value.with_limit(Limit::FiveHour, left, NOW + reset)
            })
            .with_limit(Limit::Weekly, weekly.0, NOW + weekly.1)
    };
    let week = (80.0, 86_400);
    let prefs = preferences_of(root.path());
    for (stored, no_five_hour) in [
        (reading(Some((90.0, 3_600)), week), false),
        (reading(None, week), true),
        (reading(Some((30.0, 7_200)), week), false),
        (reading(Some((90.0, 3_600)), (30.0, 500_000)), false),
        (reading(Some((10.0, 1_200)), week), false),
        (reading(Some((90.0, 3_600)), (3.0, 3_600)), false),
        (reading(Some((0.0, 7_200)), (0.0, 86_400)), false),
    ] {
        // Without a 5-hour limit in the plan the weekly limit alone decides.
        let tool = if no_five_hour {
            SelectedHost::Codex
        } else {
            SelectedHost::Claude
        };

        let advice =
            crate::usage_control::recommend_reading(&prefs, tool, Some(&stored), NOW, false)
                .unwrap();
        seen.insert(advice.state.as_str());
        fs::remove_dir_all(root.path().join(".hive/runtime")).ok();
        store(root.path(), &stored);
        for (event, name) in DIRECT {
            let answer = decide(event, &tool_call(name), root.path(), NOW);
            assert!(!stops(&answer), "{} {event:?}: {answer}", advice.line());
        }
    }
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        [
            "defer-large",
            "large-now",
            "normal",
            "small-only",
            "wait-reset"
        ]
    );
}

/// UM-12: a missing, old or incomplete value gives no advice anywhere, and says nothing at a
/// session start.
#[test]
fn um_12_without_a_current_value_there_is_no_recommendation() {
    let root = all_hosts();
    let config = load_config(root.path()).unwrap();
    let claude = || ToolReading::new("claude", "test", NOW);
    for stored in [
        None,
        // Older than 15 minutes, above and below the floor.
        Some(claude_reading(15 * 60 + 1, 50.0, 80.0)),
        Some(claude_reading(15 * 60 + 1, 3.0, 3.0)),
        // A reset time that passed or is not known.
        Some(
            claude()
                .with_limit(Limit::FiveHour, 50.0, NOW - 1)
                .with_limit(Limit::Weekly, 80.0, NOW + 86_400),
        ),
        Some(claude_reading(0, 50.0, 80.0).with_limit(Limit::Weekly, 3.0, 0)),
        // A limit that the plan has but the reading does not.
        Some(claude().with_limit(Limit::Weekly, 80.0, NOW + 86_400)),
    ] {
        fs::remove_dir_all(root.path().join(".hive/runtime")).ok();
        if let Some(stored) = &stored {
            store(root.path(), stored);
        }
        let status = tool_status(&config, root.path(), SelectedHost::Claude, NOW);
        assert_eq!(status["recommendation"], Value::Null, "{stored:?}");
        assert_eq!(
            session_start_line(root.path(), SelectedHost::Claude, Some("one"), NOW),
            None,
            "{stored:?}"
        );
    }
    // A floor notice whose advice cannot be judged keeps its plain last line.
    fs::remove_dir_all(root.path().join(".hive/runtime")).unwrap();
    let mut sent = Vec::new();
    record_with(
        root.path(),
        &claude().with_limit(Limit::Weekly, 3.0, 0),
        NOW,
        |_, _, text| {
            sent.push(text.to_owned());
            NotificationOutcome::Sent
        },
    );
    assert_eq!(
        sent[0].lines().last(),
        Some("▶️ Notice only, running work goes on")
    );
}

/// A Codex limit whose reset is more than a week away is the 30-day limit, not the weekly one.
#[test]
fn a_far_reset_is_named_as_the_30_day_limit() {
    let root = all_hosts();
    let stored =
        ToolReading::new("codex", "test", NOW).with_limit(Limit::Weekly, 70.0, NOW + 20 * 86_400);
    let advice = crate::usage_control::recommend_reading(
        &preferences_of(root.path()),
        SelectedHost::Codex,
        Some(&stored),
        NOW,
        false,
    )
    .unwrap();
    assert!(advice.line().starts_with("The 30-day limit has 70% left"));
}

fn agent_in(session: &str, cwd: &std::path::Path) -> Value {
    json!({"tool_name": "Agent", "session_id": session, "cwd": cwd.to_string_lossy()})
}

fn monitor(root: &std::path::Path, arguments: &[&str]) -> ActionResult {
    let mut all = arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect::<Vec<_>>();
    all.extend([
        "--user-root".to_owned(),
        root.to_string_lossy().into_owned(),
    ]);
    run_set(&all)
}

/// OV170-298 UG-1: a held start names the go-ahead command; the user's word lets every later start
/// of that session pass until the reset, in a folder without Hive, and no other session.
#[test]
fn ug_1_the_users_go_ahead_wins_until_the_reset() {
    let root = root_with(&["claude"], "");
    let folder = tempfile::tempdir().unwrap();
    store(root.path(), &claude_reading(30, 19.0, 50.0));
    let ask = |session: &str, at: u64| {
        decide(
            Event::ClaudePreToolUse,
            &agent_in(session, folder.path()),
            root.path(),
            at,
        )
    };
    let held = ask("s-1", NOW);
    assert!(stops(&held));
    let reason = held.to_string();
    assert!(
        reason.contains("hive usage monitor continue --session s-1`"),
        "{reason}"
    );
    assert!(reason.contains("ask once"), "{reason}");
    crate::usage_monitor::reminder::continue_for_test(root.path(), "s-1", false, NOW);
    for at in [NOW, NOW + 60, NOW + 3599] {
        assert_eq!(ask("s-1", at), json!({}), "{at}");
    }
    // The user knows, so no tool call repeats the notice either.
    let bash = json!({"tool_name": "Bash", "session_id": "s-1"});
    assert_eq!(
        decide(Event::ClaudePreToolUse, &bash, root.path(), NOW),
        json!({})
    );
    assert!(stops(&ask("s-2", NOW)));
    // A new window past the line asks again.
    store(
        root.path(),
        &ToolReading::new("claude", "claude-statusline", NOW + 3700)
            .with_limit(Limit::FiveHour, 10.0, NOW + 3600 + 18_000)
            .with_limit(Limit::Weekly, 50.0, NOW + 86_400),
    );
    assert!(stops(&ask("s-1", NOW + 3700)));
}

/// UG-2: a used-up limit is asked about once more, because paid usage may run; that answer wins.
#[test]
fn ug_2_a_used_up_limit_needs_the_paid_answer_once() {
    let root = root_with(&["claude"], "");
    store(root.path(), &claude_reading(30, 0.0, 50.0));
    let ask = || {
        decide(
            Event::ClaudePreToolUse,
            &agent_in("s-1", root.path()),
            root.path(),
            NOW,
        )
    };
    crate::usage_monitor::reminder::continue_for_test(root.path(), "s-1", false, NOW);
    let held = ask();
    assert!(stops(&held));
    assert!(held.to_string().contains("--paid-ok"), "{held}");
    crate::usage_monitor::reminder::continue_for_test(root.path(), "s-1", true, NOW);
    assert_eq!(ask(), json!({}));
}

/// UG-3: advice and the automatic limit switch off separately, for one session or for all, and
/// back on.
#[test]
fn ug_3_advice_and_the_limit_switch_off_separately() {
    let root = root_with(&["claude"], "");
    store(root.path(), &claude_reading(30, 10.0, 50.0));
    let answer = |session: &str, tool: &str| {
        decide(
            Event::ClaudePreToolUse,
            &json!({"tool_name": tool, "session_id": session}),
            root.path(),
            NOW,
        )
    };
    let state = |session: &str| {
        (
            answer(session, "Bash") != json!({}),
            stops(&answer(session, "Agent")),
        )
    };
    assert_eq!(state("a"), (true, true));
    let one = monitor(root.path(), &["--advice", "off", "--session", "a"]);
    assert_eq!(one.exit_code, 0, "{}", one.message);
    assert_eq!((state("a"), state("b")), ((false, true), (true, true)));
    monitor(root.path(), &["--automatic-limit", "off", "--session", "a"]);
    assert_eq!((state("a"), state("b")), ((false, false), (true, true)));
    // Every session; a session's own choice still wins.
    let all = monitor(
        root.path(),
        &["--advice", "off", "--automatic-limit", "off"],
    );
    assert_eq!(all.code, "hive.usage-monitor-updated", "{}", all.message);
    assert_eq!(state("b"), (false, false));
    let prefs = preferences_of(root.path());
    let reading = claude_reading(30, 10.0, 50.0);
    assert!(crate::usage_control::recommend_reading(
        &prefs,
        SelectedHost::Claude,
        Some(&reading),
        NOW,
        false
    )
    .is_none());
    monitor(root.path(), &["--automatic-limit", "on", "--session", "b"]);
    assert_eq!(state("b"), (false, true));
    monitor(root.path(), &["--advice", "on", "--automatic-limit", "on"]);
    assert_eq!(state("c"), (true, true));
    assert_eq!(monitor(root.path(), &["--advice", "maybe"]).exit_code, 2);
    assert_eq!(monitor(root.path(), &["--session", "a"]).exit_code, 2);
}

/// UG-4: the default 5% weekly floor never holds back a user who set a lower weekly threshold.
#[test]
fn ug_4_a_lower_weekly_threshold_beats_the_default_floor() {
    let root = root_with(&["claude"], "");
    store(root.path(), &claude_reading(30, 80.0, 4.0));
    let held = || {
        stops(&decide(
            Event::ClaudePreToolUse,
            &agent_in("s-1", root.path()),
            root.path(),
            NOW,
        ))
    };
    assert!(held());
    crate::user_setup::set_tool_floor(root.path(), SelectedHost::Claude, false, 2).unwrap();
    assert!(!held());
    // A floor the user stored on purpose still counts.
    crate::user_setup::set_usage_auto(root.path(), None, "weekly_floor_percent", &json!(6))
        .unwrap();
    assert!(held());
}

/// ST-1 and ST-9 (OV170-247): the orchestrator's start without a ticket is refused whatever the
/// usage settings are, by a denial that leaves the turn running.
#[test]
fn ov170_247_the_slot_check_refuses_whatever_the_usage_settings_are() {
    let project = tempfile::tempdir().unwrap();
    let project = hive_core::normalize_platform_root(project.path());
    let generation = project.join(".hive/runtime/orchestrator/generations/gen-0001");
    fs::create_dir_all(&generation).unwrap();
    fs::write(
        generation.join("owner.json"),
        json!({
            "schema_version": 1, "generation": 1, "host": "claude", "session_id": "hook-session",
            "process_id": 1, "started_at_unix_seconds": NOW, "reason": "first",
            "previous_generation": null,
        })
        .to_string(),
    )
    .unwrap();
    let mut start = tool_call("mcp__ccd_session__start_session");
    start["cwd"] = json!(project);
    start["tool_input"] = json!({"initiation": "user_asked", "prompt": "Write the parser"});
    let mut offered = start.clone();
    offered["tool_input"] = json!({"proposal_id": "p-1"});

    let no_setup = tempfile::tempdir().unwrap();
    let mut roots = vec![no_setup];
    for (from, to) in [
        ("", ""),
        (
            "  enabled: true\n  threshold",
            "  enabled: false\n  threshold",
        ),
        ("percent: 20\n", "percent: 20\n  mode: hard-cap\n"),
    ] {
        let root = all_hosts();
        let path = root.path().join(reading::SETUP_PATH);
        let setup = fs::read_to_string(&path).unwrap();
        assert!(setup.contains(from), "{from}");
        // Discord notices need the monitor, so the setup without it has none.
        let setup = setup.split("  discord:").next().unwrap();
        fs::write(&path, setup.replacen(from, to, 1)).unwrap();
        assert!(load_config(root.path()).is_some(), "{to}");
        roots.push(root);
    }
    for root in &roots {
        let answer = decide(Event::ClaudePreToolUse, &start, root.path(), NOW);
        let output = &answer["hookSpecificOutput"];
        assert_eq!(output["permissionDecision"], "deny", "{answer}");
        let reason = output["permissionDecisionReason"].as_str().unwrap();
        assert!(reason.contains("hive.slot-ticket-required"), "{reason}");
        assert!(reason.contains("hive session slot claim"), "{reason}");
        assert!(answer.get("continue").is_none(), "{answer}");
        // A picked proposal goes on, and its line joins the usage notice in one message.
        let answer = decide(Event::ClaudePreToolUse, &offered, root.path(), NOW);
        assert!(!stops(&answer), "{answer}");
        assert!(answer["systemMessage"]
            .as_str()
            .unwrap()
            .contains("proposal"));
    }
}

// ---- OV170-332: an older value never wins, one notice per period, a refill is a reset ----

const WEEK_END: u64 = NOW + 400_000;

fn weekly(left: f64, at: u64) -> ToolReading {
    ToolReading::new("claude", "claude-statusline", at).with_limit(Limit::Weekly, left, WEEK_END)
}

/// Record `value` as it arrives at `now` and return the texts it sent.
fn arrives(root: &std::path::Path, value: &ToolReading, now: u64) -> Vec<String> {
    let mut sent = Vec::new();
    record_with(root, value, now, |_, _, text| {
        sent.push(text.to_owned());
        NotificationOutcome::Sent
    });
    sent
}

/// One pass of the background monitor. It keeps nothing in memory, so every pass is a restart.
fn monitor_pass(root: &std::path::Path, now: u64) -> Vec<String> {
    let mut sent = Vec::new();
    if let Some(value) = reading::read(root, "claude") {
        notify_stored_with(root, &value, now, |_, _, text| {
            sent.push(text.to_owned());
            NotificationOutcome::Sent
        });
    }
    notify_passed_resets_with(root, now, |_, _, text| {
        sent.push(text.to_owned());
        NotificationOutcome::Sent
    });
    sent
}

fn weekly_left(root: &std::path::Path) -> f64 {
    let stored = reading::read(root, "claude").unwrap();
    stored.limit(Limit::Weekly).unwrap().remaining_percent
}

#[test]
#[allow(clippy::float_cmp)]
fn ov170_332_an_earlier_measurement_neither_replaces_a_newer_one_nor_sends() {
    let root = all_hosts();
    let quiet = Vec::<String>::new();
    assert_eq!(arrives(root.path(), &weekly(50.0, NOW), NOW), quiet);
    // Another session hands over what it measured ten minutes ago.
    assert_eq!(
        arrives(root.path(), &weekly(13.0, NOW - 600), NOW + 5),
        quiet
    );
    assert_eq!(weekly_left(root.path()), 50.0);
    assert_eq!(monitor_pass(root.path(), NOW + 6), quiet);
    // The same second: a little more use counts, a jump up or down proves nothing.
    assert_eq!(arrives(root.path(), &weekly(49.0, NOW), NOW + 7), quiet);
    assert_eq!(weekly_left(root.path()), 49.0);
    for unproven in [13.0, 100.0, 50.0] {
        assert_eq!(arrives(root.path(), &weekly(unproven, NOW), NOW + 8), quiet);
        assert_eq!(weekly_left(root.path()), 49.0);
    }
    // A desktop relay only stores its value; an older status line after it is still old.
    reading::write(root.path(), &weekly(48.0, NOW + 60), NOW + 60).unwrap();
    assert_eq!(
        arrives(root.path(), &weekly(12.0, NOW + 30), NOW + 61),
        quiet
    );
    assert_eq!(weekly_left(root.path()), 48.0);
    // A stored time from a wrong clock does not hold back real values.
    let ahead = NOW + 100_000;
    reading::write(root.path(), &weekly(47.0, ahead), ahead).unwrap();
    assert_eq!(
        arrives(root.path(), &weekly(46.0, NOW + 90), NOW + 90),
        quiet
    );
    assert_eq!(weekly_left(root.path()), 46.0);
}

#[test]
fn ov170_332_repeated_crossings_and_monitor_restarts_send_one_notice() {
    let root = all_hosts();
    let mut sent = Vec::new();
    for (step, left) in [21.0, 20.0, 21.0, 20.0, 23.0, 17.0, 24.0, 13.0]
        .into_iter()
        .enumerate()
    {
        let now = NOW + 60 * step as u64;
        sent.extend(arrives(root.path(), &weekly(left, now), now));
        sent.extend(monitor_pass(root.path(), now + 1));
    }
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("⬜ 20%\n"), "{sent:?}");
}

/// The record of 0.17.0-test.29 is taken over, and an unknown field of a later build stays
/// harmless: neither sends the same notice again.
#[test]
fn ov170_332_the_record_survives_a_reinstall() {
    let root = all_hosts();
    let path = root
        .path()
        .join(".hive/runtime/usage-readings/tools/notices.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({"schema_version": 2, "later_build": true, "tools": {"claude": {
            "crossed": {"weekly": WEEK_END}, "later_build": 1,
            "seen": {"weekly": {"remaining_percent": 20.0, "resets_at": WEEK_END}},
            "outcome": "sent"}}})
        .to_string(),
    )
    .unwrap();
    let quiet = Vec::<String>::new();
    assert_eq!(arrives(root.path(), &weekly(22.0, NOW), NOW), quiet);
    assert_eq!(
        arrives(root.path(), &weekly(17.0, NOW + 60), NOW + 60),
        quiet
    );
    assert_eq!(monitor_pass(root.path(), NOW + 61), quiet);
}

#[test]
fn ov170_332_a_refill_with_the_same_reset_time_is_said_once_and_rearms() {
    let root = all_hosts();
    let mut now = NOW;
    let mut next = |left: f64| {
        now += 60;
        let mut sent = arrives(root.path(), &weekly(left, now), now);
        sent.extend(monitor_pass(root.path(), now + 1));
        sent
    };
    let quiet = Vec::<String>::new();
    assert_eq!(next(13.0).len(), 1);
    assert_eq!(
        next(100.0),
        ["🎉 **Claude weekly usage was reset**\n\n📅 Weekly  🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 100%"]
    );
    assert_eq!(next(99.0), quiet);
    assert_eq!(next(25.0), quiet);
    let low = next(19.0);
    assert_eq!(low.len(), 1, "{low:?}");
    assert!(low[0].contains("⬜ 19%\n"), "{low:?}");
    // Small rises are rounding: neither a reset nor a new notice.
    assert_eq!(next(23.0), quiet);
    assert_eq!(next(18.0), quiet);
    // A refill above the floor counts from ten points; one that stays below the floor does not.
    assert_eq!(next(40.0).len(), 1);
    assert_eq!(next(49.0), quiet);
    assert_eq!(next(59.0).len(), 1);
    assert_eq!(next(2.0).len(), 1);
    assert_eq!(next(15.0), quiet);
}

#[test]
fn ov170_332_a_real_period_change_sends_a_reset_and_allows_the_next_notice() {
    let root = all_hosts();
    assert_eq!(arrives(root.path(), &weekly(15.0, NOW), NOW).len(), 1);
    let renewed = |left: f64, at: u64| {
        ToolReading::new("claude", "claude-statusline", at).with_limit(
            Limit::Weekly,
            left,
            WEEK_END + 604_800,
        )
    };
    let at = WEEK_END + 100;
    let reset = arrives(root.path(), &renewed(98.0, at), at);
    assert_eq!(reset.len(), 1);
    assert!(reset[0].contains("was reset"), "{reset:?}");
    assert_eq!(
        arrives(root.path(), &renewed(20.0, at + 900), at + 900).len(),
        1
    );
    let again = arrives(root.path(), &renewed(18.0, at + 960), at + 960);
    assert_eq!(again, Vec::<String>::new());
}

/// Two accounts, or two model pools, reporting side by side: one notice for each period.
#[test]
fn ov170_332_two_periods_side_by_side_do_not_repeat_their_notices() {
    let root = all_hosts();
    let mut low = 0;
    for step in 0..6 {
        let now = NOW + 60 * step;
        let (left, reset) = if step % 2 == 0 {
            (12.0, WEEK_END)
        } else {
            (15.0, WEEK_END + 90_000)
        };
        let value = ToolReading::new("claude", "claude-statusline", now).with_limit(
            Limit::Weekly,
            left,
            reset,
        );
        low += arrives(root.path(), &value, now)
            .iter()
            .filter(|text| text.contains("usage notice**"))
            .count();
    }
    assert_eq!(low, 2);
    // One account at its floor and one well above it: one notice and one start, not one a turn.
    let root = all_hosts();
    let mut sent = Vec::new();
    for step in 0..6 {
        let now = NOW + 60 * step;
        let (left, reset) = if step % 2 == 0 {
            (12.0, WEEK_END)
        } else {
            (80.0, WEEK_END + 90_000)
        };
        let value = ToolReading::new("claude", "claude-statusline", now).with_limit(
            Limit::Weekly,
            left,
            reset,
        );
        sent.extend(arrives(root.path(), &value, now));
    }
    assert_eq!(sent.len(), 2, "{sent:?}");
}

/// Session status lines as Claude Code sends them, through the measuring-time record.
struct Sessions<'a>(&'a std::path::Path);

impl Sessions<'_> {
    /// `api_s` and `running_s` are the session's own totals at `now`.
    fn draws(
        &self,
        session: &str,
        left: Option<f64>,
        api_s: u64,
        running_s: u64,
        now: u64,
    ) -> Vec<String> {
        let mut value = left.map_or_else(
            || ToolReading::new("claude", "claude-statusline", now),
            |left| weekly(left, now),
        );
        value.observed_at_unix_seconds = measured::observed_at(
            self.0,
            "claude",
            session,
            measured::SessionClock {
                api_ms: Some(api_s * 1000),
                running_ms: Some(running_s * 1000),
            },
            &value.limits,
            now * 1000,
        );
        if value.limits.is_empty() {
            return Vec::new();
        }
        arrives(self.0, &value, now)
    }
}

/// The real PC on 2026-12-25 (KST): four weekly notices, the last one false, and no reset.
#[test]
#[allow(clippy::float_cmp)]
fn ov170_332_the_reported_day_sends_one_notice_and_one_reset() {
    let root = all_hosts();
    let sessions = Sessions(root.path());
    let at = |hour: u64, minute: u64| NOW + (hour * 60 + minute) * 60;
    let mut sent = Vec::new();
    // Session A stops at 21% and session B at 13%; both stay open and keep drawing.
    sent.extend(sessions.draws("a", None, 0, 1, at(11, 0)));
    sent.extend(sessions.draws("b", None, 0, 1, at(11, 0)));
    sent.extend(sessions.draws("a", Some(21.0), 10, 3_900, at(12, 5)));
    sent.extend(sessions.draws("b", Some(20.0), 10, 3_960, at(12, 6)));
    assert_eq!(sent.len(), 1, "{sent:?}");
    sent.extend(sessions.draws("a", Some(21.0), 10, 4_500, at(12, 15)));
    sent.extend(monitor_pass(root.path(), at(12, 16)));
    sent.extend(sessions.draws("b", Some(20.0), 20, 4_740, at(12, 19)));
    sent.extend(sessions.draws("a", Some(21.0), 10, 10_000, at(13, 50)));
    sent.extend(sessions.draws("b", Some(17.0), 30, 10_500, at(13, 55)));
    sent.extend(sessions.draws("b", Some(13.0), 40, 20_000, at(16, 36)));
    assert_eq!(sent.len(), 1, "{sent:?}");
    // The reset ticket: the desktop relay stores 100% with the same reset time.
    reading::write(
        root.path(),
        &weekly(100.0, at(16, 40) + 49),
        at(16, 40) + 49,
    )
    .unwrap();
    // B draws its old value again. An answer that began before the ticket ends after it.
    sent.extend(sessions.draws("b", Some(13.0), 40, 20_300, at(16, 41)));
    sent.extend(sessions.draws("b", Some(13.0), 240, 20_400, at(16, 42)));
    // A session this record never saw proves nothing newer than its own start.
    sent.extend(sessions.draws("old", Some(13.0), 500, 30_000, at(16, 42)));
    sent.extend(monitor_pass(root.path(), at(16, 42) + 1));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].contains("🟨🟨⬜⬜⬜⬜⬜⬜⬜⬜ 20%"), "{sent:?}");
    assert_eq!(
        sent[1],
        "🎉 **Claude weekly usage was reset**\n\n📅 Weekly  🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 100%"
    );
    assert_eq!(weekly_left(root.path()), 100.0);
    // B's next answer is new, and a session started now counts at once.
    sent.extend(sessions.draws("b", Some(99.0), 250, 20_500, at(16, 45)));
    assert_eq!(weekly_left(root.path()), 99.0);
    sent.extend(sessions.draws("new", Some(98.0), 5, 30, at(16, 47)));
    assert_eq!(weekly_left(root.path()), 98.0);
    assert_eq!(sent.len(), 2, "{sent:?}");
}

/// A limit the host dropped is no new measurement of the other one.
#[test]
fn ov170_332_a_dropped_limit_does_not_make_the_rest_new() {
    let root = all_hosts();
    let draw = |value: &ToolReading, api: Option<u64>, now: u64| {
        measured::observed_at(
            root.path(),
            "claude",
            "one",
            measured::SessionClock {
                api_ms: api,
                running_ms: Some(1_000),
            },
            &value.limits,
            now * 1000,
        )
    };
    let both = claude_reading(0, 5.0, 13.0);
    let only_weekly = weekly(13.0, NOW).limits["weekly"];
    let mut dropped = both.clone();
    dropped.limits.remove("five-hour");
    assert_eq!(draw(&both, Some(10_000), NOW), NOW - 1);
    assert_eq!(draw(&dropped, Some(10_000), NOW + 600), NOW - 1);
    assert_eq!(draw(&both, Some(10_000), NOW + 601), NOW - 1);
    assert_eq!(draw(&both, Some(12_000), NOW + 700), NOW + 698);
    // Without an API time an unchanged value counts until another session disagrees.
    assert_eq!(draw(&both, None, NOW + 800), NOW + 800);
    let mut other = both.clone();
    other.observed_at_unix_seconds = NOW + 805;
    other.limits.insert(
        "weekly".to_owned(),
        LimitReading {
            remaining_percent: 100.0,
            ..only_weekly
        },
    );
    store(root.path(), &other);
    assert_eq!(draw(&both, None, NOW + 810), NOW + 800);
    // Only digests are kept, never the session ID.
    let text = fs::read_to_string(
        root.path()
            .join(".hive/runtime/usage-readings/tools/claude-sessions.json"),
    )
    .unwrap();
    assert!(
        text.contains("sha256:") && !text.contains("\"one\""),
        "{text}"
    );
}

/// OV170-373: the real Antigravity alert of 2026-12-26 in the shape the maintainer picked, end to
/// end: both limits at a 99% floor, the tighter one decides the advice.
#[test]
fn the_picked_alert_shape_is_sent_with_both_limits() {
    let root = all_hosts();
    let path = root.path().join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        text.replace("interface_language: en", "interface_language: ko")
            .replace(
                "threshold_remaining_percent: 20",
                "threshold_remaining_percent: 99",
            ),
    )
    .unwrap();
    let (five, week) = (NOW + 5 * 3_600 - 60, NOW + 7 * 86_400);
    let mut value = ToolReading::new("antigravity", "antigravity-statusline", NOW)
        .with_limit(Limit::FiveHour, 95.4, five)
        .with_limit(Limit::Weekly, 98.4, week);
    value.pools = [("five-hour", "gemini"), ("weekly", "3p")]
        .map(|(limit, pool)| (limit.to_owned(), pool.to_owned()))
        .into();
    assert_eq!(
        arrives(root.path(), &value, NOW),
        [format!("⚠️ **Antigravity 사용량 알림**\n\n⏱️ 5시간  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 95.4% · Gemini 모델\n📅 주간  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 98.4% · 타사 모델\n🎯 기준  99%\n\n🔄 5시간 초기화  <t:{five}:F> (<t:{five}:R>)\n🔄 주간 초기화  <t:{week}:F> (<t:{week}:R>)\n\n💡 작은 작업부터 추천\n▶️ 시키신 일은 계속 진행")]
    );
}

// ---- OV170-445: a notice that could not be sent waits for a process that can ----

/// A process whose every send ends with `outcome`; returns what reached Discord.
fn process(
    outcome: NotificationOutcome,
    run: impl FnOnce(&mut dyn FnMut(bool, Option<&str>, &str) -> NotificationOutcome),
) -> Vec<String> {
    let mut arrived = Vec::new();
    run(&mut |_, _, text| {
        if outcome == NotificationOutcome::Sent {
            arrived.push(text.to_owned());
        }
        outcome
    });
    arrived
}

fn hook_process(
    root: &std::path::Path,
    value: &ToolReading,
    now: u64,
    outcome: NotificationOutcome,
) -> Vec<String> {
    process(outcome, |send| {
        record_with(root, value, now, send);
    })
}

fn monitor_process(root: &std::path::Path, now: u64, outcome: NotificationOutcome) -> Vec<String> {
    process(outcome, |send| {
        send_pending_with(root, now, &mut *send);
        if let Some(value) = reading::read(root, "claude") {
            notify_stored_with(root, &value, now, &mut *send);
        }
        notify_passed_resets_with(root, now, send);
    })
}

const NO_TOKEN: NotificationOutcome = NotificationOutcome::MissingBotToken;
const WITH_TOKEN: NotificationOutcome = NotificationOutcome::Sent;

#[test]
fn ov170_445_a_floor_notice_of_a_hook_without_a_token_is_sent_once_by_the_monitor() {
    let root = all_hosts();
    let low = weekly(10.0, NOW);
    assert_eq!(
        hook_process(root.path(), &low, NOW, NO_TOKEN),
        Vec::<String>::new()
    );
    // Another tokenless event changes nothing.
    assert_eq!(
        hook_process(root.path(), &low, NOW + 5, NO_TOKEN),
        Vec::<String>::new()
    );
    let sent = monitor_process(root.path(), NOW + 60, WITH_TOKEN);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        monitor_process(root.path(), NOW + 120, WITH_TOKEN),
        Vec::<String>::new()
    );
    assert_eq!(
        hook_process(root.path(), &low, NOW + 130, WITH_TOKEN),
        Vec::<String>::new()
    );
}

#[test]
fn ov170_445_a_floor_notice_the_monitor_sent_first_is_not_queued_by_a_hook() {
    let root = all_hosts();
    let low = weekly(10.0, NOW);
    reading::write(root.path(), &low, NOW).unwrap();
    assert_eq!(monitor_process(root.path(), NOW, WITH_TOKEN).len(), 1);
    assert_eq!(
        hook_process(root.path(), &low, NOW + 5, NO_TOKEN),
        Vec::<String>::new()
    );
    assert_eq!(
        monitor_process(root.path(), NOW + 60, WITH_TOKEN),
        Vec::<String>::new()
    );
}

#[test]
fn ov170_445_a_hook_and_the_monitor_at_once_send_one_floor_notice() {
    for _ in 0..20 {
        let root = all_hosts();
        let low = weekly(10.0, NOW);
        reading::write(root.path(), &low, NOW).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let mut sent = std::thread::scope(|scope| {
            let hook = scope.spawn(|| {
                barrier.wait();
                hook_process(root.path(), &low, NOW, NO_TOKEN)
            });
            barrier.wait();
            let mut sent = monitor_process(root.path(), NOW, WITH_TOKEN);
            sent.extend(hook.join().unwrap());
            sent
        });
        sent.extend(monitor_process(root.path(), NOW + 60, WITH_TOKEN));
        sent.extend(monitor_process(root.path(), NOW + 120, WITH_TOKEN));
        assert_eq!(sent.len(), 1, "{sent:?}");
    }
}

/// The monitor was off. A notice is sent while its value is current and never a day later.
#[test]
fn ov170_445_a_monitor_that_starts_later_sends_only_a_current_notice() {
    for (later, expected) in [
        (NOW + reading::STALE_AFTER_SECONDS - 60, 1),
        (NOW + reading::STALE_AFTER_SECONDS + 1, 0),
        (NOW + 86_400, 0),
    ] {
        let root = all_hosts();
        hook_process(root.path(), &weekly(10.0, NOW), NOW, NO_TOKEN);
        let sent = monitor_process(root.path(), later, WITH_TOKEN);
        assert_eq!(sent.len(), expected, "{later}: {sent:?}");
    }
}

#[test]
fn ov170_445_both_reset_notices_wait_for_a_process_with_a_token() {
    // A measured reset seen by the tokenless hook.
    let root = all_hosts();
    hook_process(root.path(), &weekly(50.0, NOW), NOW, WITH_TOKEN);
    let next = ToolReading::new("claude", "claude-statusline", NOW + 60).with_limit(
        Limit::Weekly,
        100.0,
        WEEK_END + 600_000,
    );
    assert_eq!(
        hook_process(root.path(), &next, NOW + 60, NO_TOKEN),
        Vec::<String>::new()
    );
    let sent = monitor_process(root.path(), NOW + 90, WITH_TOKEN);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("was reset"), "{sent:?}");
    assert_eq!(
        monitor_process(root.path(), NOW + 150, WITH_TOKEN),
        Vec::<String>::new()
    );

    // A passed reset time seen by a monitor without a token; the next hook sends it.
    let root = all_hosts();
    let low = ToolReading::new("claude", "claude-statusline", NOW).with_limit(
        Limit::Weekly,
        5.0,
        NOW + 100,
    );
    assert_eq!(hook_process(root.path(), &low, NOW, WITH_TOKEN).len(), 1);
    assert_eq!(
        monitor_process(root.path(), NOW + 100, NO_TOKEN),
        Vec::<String>::new()
    );
    let sent = hook_process(root.path(), &low, NOW + 130, WITH_TOKEN);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("next Claude session"), "{sent:?}");
    assert_eq!(
        monitor_process(root.path(), NOW + 160, WITH_TOKEN),
        Vec::<String>::new()
    );
}

#[test]
fn ov170_445_a_failed_delivery_waits_a_minute_and_an_unused_discord_keeps_nothing() {
    let root = all_hosts();
    let failed = NotificationOutcome::DeliveryFailed;
    hook_process(root.path(), &weekly(10.0, NOW), NOW, failed);
    assert_eq!(
        monitor_process(root.path(), NOW + 30, WITH_TOKEN),
        Vec::<String>::new()
    );
    assert_eq!(
        monitor_process(root.path(), NOW + 60, failed),
        Vec::<String>::new()
    );
    assert_eq!(monitor_process(root.path(), NOW + 120, WITH_TOKEN).len(), 1);
    assert_eq!(
        monitor_process(root.path(), NOW + 180, WITH_TOKEN),
        Vec::<String>::new()
    );

    for outcome in [
        NotificationOutcome::Disabled,
        NotificationOutcome::ChannelNotConfigured,
    ] {
        let root = all_hosts();
        hook_process(root.path(), &weekly(10.0, NOW), NOW, outcome);
        assert_eq!(
            monitor_process(root.path(), NOW + 60, WITH_TOKEN),
            Vec::<String>::new()
        );
        let record = fs::read_to_string(
            root.path()
                .join(".hive/runtime/usage-readings/tools/notices.json"),
        )
        .unwrap();
        assert!(!record.contains("pending"), "{record}");
    }
}
