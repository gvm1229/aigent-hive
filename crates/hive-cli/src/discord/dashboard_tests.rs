//! Fake-bot tests for the slot dashboard (OV170-169, design tests 27–32). Nothing here calls
//! Discord.

use super::*;
use crate::discord::{separated, MESSAGE_SEPARATOR};

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Create(String),
    Edit(String, String),
}

#[derive(Default)]
struct FakeBot {
    calls: Vec<Call>,
    next_id: u64,
    fail_edits: bool,
    deleted: bool,
}

impl DiscordBot for &mut FakeBot {
    fn create_message(&mut self, _channel: &str, content: &str) -> Result<String, BotError> {
        self.calls.push(Call::Create(separated(content)));
        self.next_id += 1;
        Ok(format!("{}", 100_000_000_000_000_000 + self.next_id))
    }

    fn add_reaction(&mut self, _: &str, _: &str, _: &str) -> Result<(), BotError> {
        unreachable!("the dashboard never reacts")
    }

    fn reaction_users(&mut self, _: &str, _: &str, _: &str) -> Result<Vec<String>, BotError> {
        unreachable!("the dashboard never reads reactions")
    }

    fn edit_message(&mut self, _: &str, message: &str, content: &str) -> Result<(), BotError> {
        if self.fail_edits {
            return Err(BotError::Rejected(500));
        }
        if self.deleted {
            self.deleted = false;
            return Err(BotError::Rejected(404));
        }
        self.calls
            .push(Call::Edit(message.to_owned(), separated(content)));
        Ok(())
    }
}

const CHANNEL: &str = "200000000000000009";

fn settings() -> Settings {
    Settings {
        discord_enabled: true,
        dashboard_on: true,
        channel_id: Some(CHANNEL.to_owned()),
        min_interval_seconds: 60,
    }
}

fn view(slots: usize) -> View {
    View {
        repository: "demo-repo".to_owned(),
        capacity: 3,
        overclock: false,
        slots: (1..=slots)
            .map(|slot| SlotRow {
                slot: u8::try_from(slot).unwrap(),
                task_id: format!("T-{slot}"),
                state: "running".to_owned(),
                model: Some("model-a".to_owned()),
                elapsed_seconds: 600,
                context: vec!["문맥: 12,000 / 200,000 토큰, 출처: 터미널 상태 줄".to_owned()],
            })
            .collect(),
        korean: true,
    }
}

fn auto(state: &str) -> AutoSnapshot {
    AutoSnapshot {
        state: state.to_owned(),
        reason_code: format!("hive.usage-auto-{state}"),
        halted: false,
        resets_at: Some(1_900_000_000),
        windows: vec![WindowBar {
            label: "5-hour".to_owned(),
            remaining_percent: 42.0,
            resets_at: 1_900_000_000,
        }],
        last_known_state: None,
    }
}

fn trigger(auto: Option<AutoSnapshot>) -> Trigger {
    Trigger {
        generation: 1,
        immediate: false,
        auto,
    }
}

fn run(
    bot: &mut FakeBot,
    state: &mut DashboardState,
    settings: &Settings,
    trigger: &Trigger,
    view: &View,
    now: u64,
) -> Report {
    update(state, settings, trigger, view, now, || Ok(bot))
}

fn contents(bot: &FakeBot) -> Vec<&str> {
    bot.calls
        .iter()
        .map(|call| match call {
            Call::Create(text) | Call::Edit(_, text) => text.as_str(),
        })
        .collect()
}

#[test]
fn test_27_one_message_then_at_most_five_spaced_edits_each_with_one_separator() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    let first = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(Some(auto("normal"))),
        &view(1),
        1000,
    );
    assert_eq!(first.outcome, "created");
    // Five slot changes, two inside the interval: those wait for the next command.
    for (index, now) in [1010_u64, 1070, 1080, 1140, 1300].into_iter().enumerate() {
        run(
            &mut bot,
            &mut state,
            &settings(),
            &trigger(None),
            &view(index % 3 + 1),
            now,
        );
    }
    let creates = bot
        .calls
        .iter()
        .filter(|call| matches!(call, Call::Create(_)))
        .count();
    let edits = bot
        .calls
        .iter()
        .filter(|call| matches!(call, Call::Edit(..)))
        .count();
    assert_eq!(creates, 1);
    assert!((1..=5).contains(&edits), "{edits}");
    assert_eq!(edits, 3, "1010 and 1080 fall inside the 60-second interval");
    for text in contents(&bot) {
        assert!(
            text.starts_with(&format!("{MESSAGE_SEPARATOR}\n")),
            "{text}"
        );
        assert_eq!(text.matches(MESSAGE_SEPARATOR).count(), 1);
        assert!(text.chars().count() <= 2000);
    }
    let Call::Edit(message, _) = &bot.calls[1] else {
        panic!("second call edits");
    };
    assert_eq!(Some(message), state.message_id.as_ref());
}

#[test]
fn a_skipped_edit_is_marked_unsent_and_the_last_release_is_sent_at_once() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        1000,
    );
    let skipped = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(2),
        1010,
    );
    assert_eq!(skipped.outcome, "deferred");
    assert!(state.pending);
    let last = Trigger {
        immediate: true,
        ..trigger(None)
    };
    let sent = run(&mut bot, &mut state, &settings(), &last, &view(0), 1020);
    assert_eq!(sent.outcome, "edited");
    assert!(!state.pending);
    assert_eq!(state.sent_sequence, state.sequence);
    assert!(contents(&bot)
        .last()
        .unwrap()
        .contains("💤 일하는 작업자 없음 (기본 3명)"));
}

#[test]
fn test_28_one_notice_on_worsening_and_only_an_edit_on_recovery() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(Some(auto("large-now"))),
        &view(1),
        1000,
    );
    let worse = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(Some(auto("wait-reset"))),
        &view(1),
        1010,
    );
    assert!(worse.notified);
    let better = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(Some(auto("normal"))),
        &view(1),
        1100,
    );
    assert!(!better.notified);
    let creates: Vec<_> = bot
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Create(text) => Some(text),
            Call::Edit(..) => None,
        })
        .collect();
    // The dashboard itself and exactly one notice.
    assert_eq!(creates.len(), 2);
    assert!(creates[1].contains("5시간 한도 부족"), "{}", creates[1]);
    assert!(creates[1].contains("<t:1900000000:R>"));
    assert!(matches!(bot.calls.last(), Some(Call::Edit(..))));
}

#[test]
fn test_29_a_measured_session_context_has_its_source() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        1000,
    );
    let text = contents(&bot)[0];
    assert!(text.contains("12,000 / 200,000 토큰"), "{text}");
    assert!(text.contains("출처"), "{text}");
    assert!(!text.contains("측정 없음"), "{text}");
}

#[test]
fn test_30_off_disabled_or_unset_channel_sends_nothing_and_reports_unset_once() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    let off = Settings {
        dashboard_on: false,
        ..settings()
    };
    let disabled = Settings {
        discord_enabled: false,
        ..settings()
    };
    for settings in [off, disabled] {
        let report = run(
            &mut bot,
            &mut state,
            &settings,
            &trigger(None),
            &view(1),
            1000,
        );
        assert_eq!(report.outcome, "off");
        assert!(report.tell_user.is_none() && !report.changed);
    }
    let unset = Settings {
        channel_id: None,
        ..settings()
    };
    let first = run(&mut bot, &mut state, &unset, &trigger(None), &view(1), 1000);
    let second = run(&mut bot, &mut state, &unset, &trigger(None), &view(1), 2000);
    assert_eq!(first.outcome, "channel-not-configured");
    assert!(first.tell_user.is_some());
    assert!(second.tell_user.is_none());
    assert_eq!(bot.calls, Vec::<Call>::new());
}

#[test]
fn test_31_failures_are_warnings_and_three_in_a_row_report_once() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        1000,
    );
    bot.fail_edits = true;
    let mut reports = 0;
    for step in 1..=5_u64 {
        let report = run(
            &mut bot,
            &mut state,
            &settings(),
            &trigger(None),
            &view(1),
            1000 + step * 100,
        );
        assert_eq!(report.outcome, "failed");
        assert!(report
            .warnings
            .iter()
            .any(|warning| warning.contains("discord-rejected-500")));
        reports += usize::from(report.tell_user.is_some());
    }
    assert_eq!(reports, 1);
    assert_eq!(state.consecutive_failures, 5);
    assert_eq!(state.last_error.as_deref(), Some("discord-rejected-500"));
    assert!(state.pending);
    bot.fail_edits = false;
    let recovered = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        2000,
    );
    assert_eq!(recovered.outcome, "edited");
    assert_eq!(state.consecutive_failures, 0);
}

#[test]
fn a_missing_token_is_a_failure_without_any_call() {
    let mut state = DashboardState::default();
    let report = update::<&mut FakeBot, _>(
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        1000,
        || Err(BotError::MissingToken),
    );
    assert_eq!(report.outcome, "failed");
    assert_eq!(state.last_error.as_deref(), Some("missing-bot-token"));
}

#[test]
fn test_32_a_halt_rings_nothing_and_the_text_has_no_path_or_account() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(Some(auto("normal"))),
        &view(1),
        1000,
    );
    let halt = AutoSnapshot {
        state: "stopped".to_owned(),
        reason_code: "hive.usage-auto-weekly-floor".to_owned(),
        halted: true,
        ..AutoSnapshot::default()
    };
    // Inside the interval: a stop is still edited at once, but never rung here.
    let report = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(Some(halt)),
        &view(1),
        1005,
    );
    assert!(!report.notified);
    assert_eq!(report.outcome, "edited");
    assert_eq!(
        bot.calls
            .iter()
            .filter(|call| matches!(call, Call::Create(_)))
            .count(),
        1
    );
    let mut hostile = view(1);
    hostile.slots[0].task_id = "@everyone `x` [a](https://e.example) <@123>".to_owned();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &Trigger {
            immediate: true,
            ..trigger(None)
        },
        &hostile,
        1006,
    );
    for text in contents(&bot) {
        assert!(!text.contains("/home/") && !text.contains(":\\") && !text.contains("/Users/"));
    }
    let last = *contents(&bot).last().unwrap();
    assert!(last.contains("@\u{200B}everyone"), "{last}");
    assert!(
        last.contains("'x'") && last.contains("\\[a\\]") && last.contains("\\<@\u{200B}123\\>")
    );
    assert!(!last.contains("https://"));
}

#[test]
fn an_older_generation_is_refused_and_a_newer_one_takes_the_message() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &Trigger {
            generation: 2,
            ..trigger(None)
        },
        &view(1),
        1000,
    );
    let message = state.message_id.clone();
    let refused = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        2000,
    );
    assert_eq!(refused.outcome, "stale-generation");
    assert_eq!(refused.warnings.len(), 1);
    let newer = Trigger {
        generation: 3,
        immediate: true,
        auto: None,
    };
    let taken = run(&mut bot, &mut state, &settings(), &newer, &view(1), 2010);
    assert_eq!(taken.outcome, "edited");
    assert_eq!(state.generation, 3);
    assert_eq!(state.message_id, message);
}

#[test]
fn a_deleted_message_is_replaced_by_one_new_message() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        1000,
    );
    let first = state.message_id.clone();
    bot.deleted = true;
    let report = run(
        &mut bot,
        &mut state,
        &settings(),
        &trigger(None),
        &view(1),
        2000,
    );
    assert_eq!(report.outcome, "created");
    assert_ne!(state.message_id, first);
}

fn row(slot: u8, task_id: &str, state: &str) -> SlotRow {
    SlotRow {
        slot,
        task_id: task_id.to_owned(),
        state: state.to_owned(),
        model: Some("claude-opus-5-6".to_owned()),
        elapsed_seconds: 42 * 60,
        context: Vec::new(),
    }
}

fn shown(slots: Vec<SlotRow>, overclock: bool, korean: bool) -> String {
    let view = View {
        repository: "aigent-hive".to_owned(),
        capacity: 3,
        overclock,
        slots,
        korean,
    };
    content(&view, &DashboardState::default(), 1000)
}

/// OV170-373: the shape the maintainer picked on 2026-12-26.
#[test]
fn the_picked_shape_has_exact_korean_and_english_words() {
    let two = || {
        vec![
            row(1, "OV170-370", "running"),
            row(2, "OV170-373", "running"),
        ]
    };
    assert_eq!(
        shown(two(), true, true),
        "👷 **작업자 현황 · aigent-hive**\n⚡ 2명 일하는 중 (기본 3명, overclock 켜짐)\n\n1️⃣ OV170-370\n🏃 일하는 중 · ⏱️ 42분 · 🤖 Opus 5.6\n\n2️⃣ OV170-373\n🏃 일하는 중 · ⏱️ 42분 · 🤖 Opus 5.6\n\n🔄 마지막 수정 <t:1000:t>"
    );
    assert_eq!(
        shown(two(), false, false),
        "👷 **Workers · aigent-hive**\n⚡ 2 workers busy (limit 3)\n\n1️⃣ OV170-370\n🏃 Working · ⏱️ 42m · 🤖 Opus 5.6\n\n2️⃣ OV170-373\n🏃 Working · ⏱️ 42m · 🤖 Opus 5.6\n\n🔄 Last edit <t:1000:t>"
    );
    assert_eq!(
        shown(Vec::new(), false, true),
        "👷 **작업자 현황 · aigent-hive**\n💤 일하는 작업자 없음 (기본 3명)\n\n🔄 마지막 수정 <t:1000:t>"
    );
    assert!(shown(Vec::new(), false, false).contains("💤 No workers right now (limit 3)"));
}

/// OV170-373: the real board showed 3 of 5 held slots while overclock was on.
#[test]
fn every_held_slot_is_shown_above_the_base_limit_and_above_ten() {
    let held = |count: u8| {
        (1..=count)
            .map(|slot| row(slot, &format!("T-{slot}"), "running"))
            .collect::<Vec<_>>()
    };
    let five = shown(held(5), true, true);
    assert!(
        five.contains("⚡ 5명 일하는 중 (기본 3명, overclock 켜짐)"),
        "{five}"
    );
    assert!(
        five.contains("4️⃣ T-4\n") && five.contains("5️⃣ T-5\n"),
        "{five}"
    );
    let left_over = shown(held(5), false, true);
    assert!(
        left_over.contains("(기본 3명, 기본보다 많음)"),
        "{left_over}"
    );
    // A free slot below a held one is no gap in the text.
    let gap = shown(vec![row(5, "T-5", "running")], true, true);
    assert!(gap.contains("⚡ 1명") && gap.contains("5️⃣ T-5\n"), "{gap}");
    let twelve = shown(held(12), true, false);
    for line in ["\u{1f51f} T-10\n", "#️⃣ 11 T-11\n", "#️⃣ 12 T-12\n"] {
        assert!(twelve.contains(line), "{line}: {twelve}");
    }
    // Far too many for one message: whole slots leave from the end and are counted.
    let crowd = shown(held(99), true, true);
    assert!(separated(&crowd).chars().count() <= 2000);
    assert!(crowd.contains("➕ 외 ") && crowd.ends_with("🔄 마지막 수정 <t:1000:t>"));
}

#[test]
fn every_slot_state_has_its_icon_and_words() {
    use hive_core::slot_ledger::SlotState;
    let words = [
        ("🚀 시작하는 중", "🚀 Starting"),
        ("🏃 일하는 중", "🏃 Working"),
        ("📬 PR 열림", "📬 PR open"),
        ("🔀 병합하는 중", "🔀 Merging"),
        ("🧹 정리하는 중", "🧹 Cleaning up"),
        ("❓ 결과 확인 필요", "❓ Needs a check"),
    ];
    for (state, (ko, en)) in SlotState::ALL.into_iter().zip(words) {
        assert_eq!(state_words(state.as_str(), true), ko);
        assert_eq!(state_words(state.as_str(), false), en);
    }
    assert_eq!(model_name("claude-opus-5-6"), "Opus 5.6");
    assert_eq!(model_name("claude-haiku-5-5"), "Haiku 5.5");
    assert_eq!(model_name("gpt-5.6-terra"), "gpt-5.6-terra");
    assert_eq!(model_name("opus"), "opus");
}

/// OV170-373: a task name pings nobody, styles nothing, adds no line and is cut.
#[test]
fn hostile_task_names_stay_plain_and_short() {
    let calm = shown(vec![row(1, "T-1", "running")], true, true);
    for name in [
        "@everyone",
        "@here",
        "<@123>",
        "<@&456>",
        "<#789>",
        "**bold**",
        "__under__ ~~gone~~ ||hidden||",
        "`code",
        "```\nblock",
        "[a](https://e.example)",
        "https://e.example/x",
        "one\n# two\n> three",
        "\u{202E}desrever",
    ] {
        let text = shown(vec![row(1, name, "running")], true, true);
        assert_eq!(text.lines().count(), calm.lines().count(), "{text}");
        let line = text.lines().find(|line| line.starts_with("1️⃣")).unwrap();
        for live in [
            "@e", "@h", "@1", "@&", " <", " **", " __", " ~~", " ||", "`", " [", "https:/",
            "\u{202E}",
        ] {
            assert!(!line.contains(live), "{live}: {line}");
        }
    }
    let long = shown(vec![row(1, &"가".repeat(5000), "running")], true, true);
    let line = long.lines().find(|line| line.starts_with("1️⃣")).unwrap();
    assert_eq!(line.matches('가').count(), TASK_NAME_CHARS - 1);
    assert!(line.ends_with('…'));
}

#[test]
fn a_reading_adds_its_usage_group_and_worsening_notices_have_exact_words() {
    let state = DashboardState {
        auto: Some(auto("normal")),
        ..DashboardState::default()
    };
    let ko = content(&view(0), &state, 1000);
    assert!(ko.contains("\n\n🚦 자동 작업  평소대로 진행\n⏱️ 5시간  🟨🟨🟨🟨⬜⬜⬜⬜⬜⬜ 42%\n🔄 5시간 초기화  <t:1900000000:R>\n\n"), "{ko}");
    let reset = "<t:1900000000:R>\n# ⏰ <t:1900000000:F>";
    for (name, ko, en) in [
        (
            "defer-large",
            format!("🟠 **주간 한도가 빠듯함**\n\n🐢 큰 작업은 미루고 작은 작업만 1개씩 진행\n\n🔄 주간 초기화  {reset}"),
            format!("🟠 **The weekly limit is tight**\n\n🐢 Large tasks wait, one small task at a time\n\n🔄 Weekly reset  {reset}"),
        ),
        (
            "wait-reset",
            format!("⏳ **5시간 한도 부족**\n\n▶️ 실행 중인 작업은 계속 진행\n🔁 새 작업은 초기화 뒤 자동으로 이어감\n\n🔄 초기화  {reset}"),
            format!("⏳ **The 5-hour limit is low**\n\n▶️ Running work goes on\n🔁 New work continues after the reset\n\n🔄 Reset  {reset}"),
        ),
        (
            "small-only",
            format!("🟡 **5시간 한도 부족**\n\n🐢 초기화까지 멀어 작은 작업만 진행\n\n🔄 초기화  {reset}"),
            format!("🟡 **The 5-hour limit is low**\n\n🐢 The reset is far off, so only small tasks run\n\n🔄 Reset  {reset}"),
        ),
    ] {
        assert_eq!(notice(&auto(name), true), Some(ko));
        assert_eq!(notice(&auto(name), false), Some(en));
    }
}

/// Maintainer rule (2026-12-23): a failed measurement never reaches Discord. The board shows no
/// line for it and rings nothing, and a real worsening after it still rings once.
#[test]
fn unreadable_usage_never_reaches_discord_and_hides_no_later_worsening() {
    let mut bot = FakeBot::default();
    let mut state = DashboardState::default();
    let mut unread = auto("unknown");
    unread.windows.clear();
    let steps = [
        ("normal", 0),
        ("unknown", 0),
        ("unknown", 0),
        ("wait-reset", 1),
        ("unknown", 0),
        // The same state as before the failed reading is no news.
        ("wait-reset", 0),
    ];
    for (now, (name, rings)) in (1000_u64..).step_by(100).zip(steps) {
        let reading = if name == "unknown" {
            unread.clone()
        } else {
            auto(name)
        };
        let report = run(
            &mut bot,
            &mut state,
            &settings(),
            &trigger(Some(reading)),
            &view(1),
            now,
        );
        assert_eq!(report.notified, rings == 1, "{name} at {now}");
        // The local record still knows the state and its cause.
        assert_eq!(state.auto.as_ref().unwrap().state, name);
    }
    for text in contents(&bot) {
        crate::usage_notice::no_measurement_failure(text);
    }
    let unread_boards = contents(&bot)
        .iter()
        .filter(|text| !text.contains("🚦") && text.contains("👷"))
        .count();
    assert_eq!(unread_boards, 3);
    for korean in [true, false] {
        assert_eq!(notice(&unread, korean), None);
    }
}
