//! How long a decision question waits for its answer (OV170-075).
//!
//! Interactive setup asks this right after "When nobody answers". The catalog stores seconds
//! (60 to 86400), but people choose 30 minutes, 1 hour, 4 hours or 24 hours, or type their own
//! number of minutes (1 to 1440). `<` on the minutes screen returns to these choices. Answer
//! files and agents give the seconds directly through the catalog's integer question.

use super::interactive::{self, Conversation, Flow};
use super::terminal::{Reply, Terminal};
use crate::user_setup::progress_store::ProgressStore;
use crate::user_setup::SetupError;
use hive_core::overnight_decision::DEFAULT_DECISION_TIMEOUT_SECONDS;
use hive_core::setup::{Choice, InputKind, LocalizedText, Question};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// The catalog question this step answers.
pub(super) const ID: &str = "discord-decision-wait";
const ENTER_MINUTES: &str = "minutes";
/// The offered waiting times, in seconds.
const PRESETS: [u64; 4] = [1800, 3600, 4 * 3600, 24 * 3600];
const MAX_MINUTES: i64 = 24 * 60;

fn text(ko: impl Into<String>, en: impl Into<String>) -> LocalizedText {
    LocalizedText {
        ko: ko.into(),
        en: en.into(),
    }
}

/// A waiting time in words: `30분`/`30 min`, `4시간`/`4 hours`, `1시간 30분`/`1 h 30 min`.
pub(super) fn label(seconds: u64, korean: bool) -> String {
    let minutes = seconds.div_ceil(60);
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest, korean) {
        (0, _, true) => format!("{minutes}분"),
        (0, _, false) => format!("{minutes} min"),
        (_, 0, true) => format!("{hours}시간"),
        (1, 0, false) => "1 hour".to_owned(),
        (_, 0, false) => format!("{hours} hours"),
        (_, _, true) => format!("{hours}시간 {rest}분"),
        (_, _, false) => format!("{hours} h {rest} min"),
    }
}

/// The choice form of the question: four waiting times, then typing minutes.
fn present(question: &Question, current: Option<u64>) -> Question {
    let mut presented = question.clone();
    presented.input = InputKind::Choice;
    presented.minimum = None;
    presented.maximum = None;
    presented.prompt = text(
        "결정 질문의 답을 최대 얼마나 기다릴까요?",
        "How long at most should a decision question wait for its answer?",
    );
    presented.help = text(
        "이 시간이 지나도 답이 없으면 앞에서 고른 '답이 없을 때' 동작을 적용. 반복 작업의 scorecard에 더 짧은 시간이 있으면 그 시간 사용.",
        "When this time passes without an answer, the choice from \"When nobody answers\" applies. A loop whose scorecard sets a shorter time uses that.",
    );
    let mut options: Vec<Choice> = PRESETS
        .iter()
        .map(|seconds| Choice {
            value: seconds.to_string(),
            label: text(label(*seconds, true), label(*seconds, false)),
        })
        .collect();
    let custom = current.filter(|seconds| !PRESETS.contains(seconds));
    options.push(Choice {
        value: ENTER_MINUTES.to_owned(),
        label: match custom {
            Some(seconds) => text(
                format!("직접 입력(분, 지금 {})", label(seconds, true)),
                format!("Enter minutes (now {})", label(seconds, false)),
            ),
            None => text("직접 입력(분)", "Enter minutes"),
        },
    });
    presented.options = options;
    presented.default = Some(json!(DEFAULT_DECISION_TIMEOUT_SECONDS.to_string()));
    presented
}

/// The choice that holds the saved value: its preset, else typing minutes.
fn held(current: Option<u64>) -> Option<Value> {
    current.map(|seconds| {
        json!(if PRESETS.contains(&seconds) {
            seconds.to_string()
        } else {
            ENTER_MINUTES.to_owned()
        })
    })
}

/// The minutes screen: 1 to 1440 minutes, the current custom value kept with Enter.
fn minutes_question(question: &Question, current: Option<u64>) -> Question {
    let mut presented = question.clone();
    presented.input = InputKind::Integer;
    presented.options = Vec::new();
    presented.minimum = Some(1);
    presented.maximum = Some(MAX_MINUTES);
    presented.prompt = text(
        format!("기다릴 시간을 분 단위로 1부터 {MAX_MINUTES} 사이 정수로 입력해 주세요."),
        format!("Enter the waiting time in minutes, a whole number from 1 to {MAX_MINUTES}."),
    );
    presented.help = text("", "");
    presented.default = current
        .filter(|seconds| !PRESETS.contains(seconds))
        .map(|seconds| json!(seconds.div_ceil(60)));
    presented
}

/// Ask how long decision questions wait. `<` returns to the previous question.
pub(super) fn ask<R: BufRead, W: Write>(
    store: &ProgressStore,
    progress: &mut Conversation,
    question: &Question,
    step: Option<(usize, usize)>,
    back: bool,
    terminal: &mut Terminal<R, W>,
) -> Result<Flow, SetupError> {
    interactive::begin(store, progress, question)?;
    let current = progress
        .answers
        .pointer(&question.key)
        .and_then(Value::as_u64);
    let presented = present(question, current);
    let held = held(current);
    loop {
        let (value, origin) = match terminal.ask_reply(&presented, held.as_ref(), step, back)? {
            Reply::Answer { value, origin } => (value, origin),
            Reply::Back => return Ok(Flow::Back),
            Reply::Stop => return Ok(Flow::Stop),
        };
        if value.as_str() == Some(ENTER_MINUTES) {
            // `<` on the minutes screen returns to these choices.
            let minutes = minutes_question(question, current);
            match terminal.ask_reply(&minutes, None, step, true)? {
                Reply::Answer { value, origin } => {
                    let seconds = value.as_u64().unwrap_or(1).saturating_mul(60);
                    interactive::record(store, progress, question, json!(seconds), origin)?;
                    return Ok(Flow::Next);
                }
                Reply::Back => continue,
                Reply::Stop => return Ok(Flow::Stop),
            }
        }
        let seconds = value
            .as_str()
            .and_then(|seconds| seconds.parse::<u64>().ok())
            .unwrap_or(DEFAULT_DECISION_TIMEOUT_SECONDS);
        interactive::record(store, progress, question, json!(seconds), origin)?;
        return Ok(Flow::Next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_times_read_in_minutes_and_hours() {
        assert_eq!(label(1800, true), "30분");
        assert_eq!(label(3600, false), "1 hour");
        assert_eq!(label(14_400, true), "4시간");
        assert_eq!(label(86_400, false), "24 hours");
        assert_eq!(label(5400, true), "1시간 30분");
        assert_eq!(label(60, false), "1 min");
    }

    #[test]
    fn presets_come_first_and_a_custom_value_is_kept_on_the_minutes_choice() {
        let catalog = super::super::catalog().unwrap();
        let question = catalog.questions.iter().find(|q| q.id == ID).unwrap();
        let fresh = present(question, None);
        let values: Vec<&str> = fresh.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["1800", "3600", "14400", "86400", ENTER_MINUTES]);
        assert_eq!(fresh.default, Some(json!("1800")));
        assert_eq!(fresh.options[0].label.ko, "30분");
        let custom = present(question, Some(5400));
        assert!(custom.options[4].label.en.contains("1 h 30 min"));
        assert_eq!(held(Some(5400)), Some(json!(ENTER_MINUTES)));
        assert_eq!(held(Some(3600)), Some(json!("3600")));
        assert_eq!(held(None), None);
        assert_eq!(
            minutes_question(question, Some(5400)).default,
            Some(json!(90))
        );
    }
}
