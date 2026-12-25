//! UM-10: the exact Korean and English words of every judgment.
use super::*;
use hive_core::usage_policy::auto::{FloorSource, WeeklyFloor, DEFAULT_AUTO_SETTINGS};

const NOW: u64 = 2_000_000_000;
const HOUR: u64 = 3_600;
const DAY: u64 = 24 * HOUR;

/// `(remaining percent, seconds to the reset)` of the 5-hour and the weekly limit, judged with
/// a 5% weekly floor and a 5% five-hour line.
fn judged(five_hour: Option<(f64, u64)>, weekly: (f64, u64)) -> AutoDecision {
    let window = |name: &str, minutes, (left, reset): (f64, u64)| AutoWindow {
        name: name.to_owned(),
        quota_pool: None,
        window_minutes: Some(minutes),
        remaining_percent: left,
        resets_at_unix_seconds: NOW + reset,
    };
    let windows = five_hour
        .map(|value| window("session", 300, value))
        .into_iter()
        .chain([window("weekly", WEEK_MINUTES, weekly)])
        .collect::<Vec<_>>();
    let view = AutoView {
        settings: DEFAULT_AUTO_SETTINGS,
        floor: WeeklyFloor {
            percent: 5,
            source: FloorSource::Default,
        },
        five_hour_threshold: Some(5),
        ..AutoView::from_threshold(None)
    };
    judge_measured(&view, &windows, &[], NOW).unwrap()
}

#[test]
fn um_10_each_judgment_has_exact_korean_and_english_words() {
    let week = (80.0, 3 * DAY);
    let cases = [
        (
            judged(Some((82.0, 2 * HOUR)), week),
            AutoState::LargeNow,
            "주간 한도가 80% 남았으니 지금 큰 작업을 하시기 좋습니다. 초기화는 약 3일 뒤이고, 시키신 일은 그대로 진행합니다.",
            "The weekly limit has 80% left, so now is a good time for large work. It resets in about 3 days, and work you asked for goes on as it is.",
        ),
        (
            judged(None, week),
            AutoState::Normal,
            "주간 한도가 80% 남았으니 평소대로 작업하시면 됩니다. 초기화는 약 3일 뒤이고, 시키신 일은 그대로 진행합니다.",
            "The weekly limit has 80% left, so work as usual. It resets in about 3 days, and work you asked for goes on as it is.",
        ),
        (
            judged(Some((30.0, 2 * HOUR)), week),
            AutoState::SmallOnly,
            "5시간 한도가 30%만 남았으니 작은 작업부터 하시는 것이 좋습니다. 초기화는 약 2시간 뒤이고, 시키신 일은 그대로 진행합니다.",
            "The 5-hour limit has only 30% left, so start with small work. It resets in about 2 hours, and work you asked for goes on as it is.",
        ),
        (
            judged(Some((82.0, 2 * HOUR)), (30.0, 6 * DAY)),
            AutoState::DeferLarge,
            "주간 한도가 30% 남았고 빨리 줄고 있으니 큰 작업은 미루고 작은 작업만 하시는 것이 좋습니다. 초기화는 약 6일 뒤이고, 시키신 일은 그대로 진행합니다.",
            "The weekly limit has 30% left and is going down fast, so put off large work and do only small work. It resets in about 6 days, and work you asked for goes on as it is.",
        ),
        (
            judged(Some((10.0, 20 * 60)), week),
            AutoState::WaitReset,
            "5시간 한도가 10%만 남았고 곧 초기화되니 급하지 않은 작업은 그 뒤에 하시는 것이 좋습니다. 초기화는 약 20분 뒤이고, 시키신 일은 그대로 진행합니다.",
            "The 5-hour limit has only 10% left and resets soon, so leave work that is not urgent until then. It resets in about 20 minutes, and work you asked for goes on as it is.",
        ),
    ];
    for (decision, state, ko, en) in cases {
        assert_eq!(decision.state, state);
        for (korean, words) in [(true, ko), (false, en)] {
            let advice = recommend(&decision, NOW, korean).unwrap();
            assert_eq!(advice.state, state);
            assert_eq!(advice.line(), words);
        }
    }
}

/// OV170-318: the tighter limit speaks, and a long limit with too little left for large work
/// takes "large work now" back.
#[test]
fn the_tighter_limit_decides_the_advice() {
    let decision = judged(Some((92.0, 2 * HOUR)), (21.0, 2 * DAY));
    assert_eq!(decision.state, AutoState::LargeNow);
    let advice = recommend(&decision, NOW, true).unwrap();
    assert_eq!(advice.state, AutoState::Normal);
    assert!(
        advice
            .line()
            .starts_with("주간 한도가 21% 남았으니 평소대로"),
        "{}",
        advice.line()
    );
}

/// At the user's line the advice is never "large work now", and a used-up limit is said as it is.
#[test]
fn a_reached_line_never_recommends_large_work() {
    let cases = [
        (
            judged(Some((82.0, 2 * HOUR)), (4.0, HOUR)),
            AutoState::DeferLarge,
            "주간 한도가 4%만 남았으니 큰 작업은 미루고 작은 작업만 하시는 것이 좋습니다. 초기화는 약 1시간 뒤이고, 시키신 일은 그대로 진행합니다.",
            "The weekly limit has only 4% left, so put off large work and do only small work. It resets in about 1 hour, and work you asked for goes on as it is.",
        ),
        (
            judged(Some((0.0, 2 * HOUR)), (80.0, DAY)),
            AutoState::WaitReset,
            "5시간 한도를 다 썼으니 급하지 않은 작업은 초기화 뒤에 하시는 것이 좋습니다. 초기화는 약 2시간 뒤이고, Hive는 시키신 일을 멈추지 않지만 앱이 멈출 수 있습니다.",
            "The 5-hour limit is used up, so leave work that is not urgent until after the reset. It resets in about 2 hours, and work you asked for is not stopped by Hive, but the app may stop it.",
        ),
    ];
    for (decision, state, ko, en) in cases {
        assert!(decision.block.is_some());
        for (korean, words) in [(true, ko), (false, en)] {
            let advice = recommend(&decision, NOW, korean).unwrap();
            assert_eq!((advice.state, advice.line().as_str()), (state, words));
        }
    }
    // A threshold above the large-task share: the pace alone would say "large work now".
    let mut decision = judged(Some((45.0, 2 * HOUR)), (80.0, DAY));
    assert_eq!(decision.state, AutoState::LargeNow);
    decision.block = Some(AutoBlock::Threshold {
        window: "session".to_owned(),
        remaining_percent: 45.0,
        floor_percent: 50,
    });
    assert_eq!(
        recommend(&decision, NOW, true).unwrap().state,
        AutoState::SmallOnly
    );
}

/// UM-12: a pace without a known reset time is a guess, so nothing is recommended.
#[test]
fn um_12_an_unknown_reset_time_gives_no_advice() {
    let far = UNKNOWN_RESET_UNIX_SECONDS.unsigned_abs() - NOW;
    assert_eq!(recommend(&judged(None, (80.0, far)), NOW, true), None);
    // A measured value at the line still counts; only the reset time is left out.
    assert_eq!(
        recommend(&judged(None, (4.0, far)), NOW, false).unwrap().line(),
        "The weekly limit has only 4% left, so put off large work and do only small work. Work you asked for goes on as it is."
    );
}
