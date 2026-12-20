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
        generation: 1,
        capacity: 3,
        slots: (1..=slots)
            .map(|slot| SlotRow {
                slot: u8::try_from(slot).unwrap(),
                task_id: format!("T-{slot}"),
                state: "running".to_owned(),
                model: Some("model-a".to_owned()),
                size: Some("small".to_owned()),
                elapsed_seconds: 600,
                context: vec![
                    "문맥: 12,000 / 200,000 토큰, 출처: 터미널 상태 줄".to_owned(),
                    "하위 에이전트: 측정 없음".to_owned(),
                ],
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
    assert!(contents(&bot).last().unwrap().contains("비어 있음"));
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
fn test_29_session_context_has_its_source_and_subagents_are_not_measured() {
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
    assert!(text.contains("하위 에이전트\\: 측정 없음"), "{text}");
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
        last.contains("\\`x\\`") && last.contains("\\[a\\]") && last.contains("\\<@\u{200B}123\\>")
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
