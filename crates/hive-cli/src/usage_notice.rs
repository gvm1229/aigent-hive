//! The words of every Discord usage notice (OV170-251, OV170-373). One shape for Codex, Claude and
//! Antigravity: a short title, blank lines between groups, one fact per line, and only facts Hive
//! knows: an unknown value leaves its line out. Hive stops nothing, so no notice names a stop.
//!
//! Discord shows a proportional font, so labels and values never line up in columns. Two spaces
//! separate them, and a bar always has its number as text for screen readers.

const BAR_CELLS: usize = 10;

/// One limit in a floor notice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    /// `five-hour`, `weekly` or another window name.
    pub window: &'static str,
    pub remaining_percent: f64,
    /// `None` when the user left this limit unchecked.
    pub floor: Option<u8>,
    /// Unix seconds of the reset; `None` when the source does not say.
    pub resets_at: Option<u64>,
    /// The model pool this value belongs to: the one with the least left (Antigravity).
    pub pool: Option<&'static str>,
}

impl Shown {
    fn low(&self) -> bool {
        self.floor
            .is_some_and(|floor| self.remaining_percent <= f64::from(floor))
    }
}

/// The two short closing lines of a floor notice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Advice {
    /// The work size that fits now.
    pub hint: &'static str,
    /// What happens to the work the user asked for.
    pub goes_on: &'static str,
}

pub(crate) fn host_name(host: &str) -> &str {
    match host {
        "codex" => "Codex",
        "claude" => "Claude",
        "antigravity" => "Antigravity",
        other => other,
    }
}

/// The model pool of an Antigravity limit; a pool Hive does not know has no name to show.
pub(crate) fn pool_name(pool: &str, korean: bool) -> Option<&'static str> {
    Some(match (pool, korean) {
        ("gemini", true) => "Gemini 모델",
        ("gemini", false) => "Gemini models",
        ("3p", true) => "타사 모델",
        ("3p", false) => "third-party models",
        _ => return None,
    })
}

/// The localized name of a known window; `None` for any other.
pub(crate) fn known_window(window: &str, korean: bool) -> Option<&'static str> {
    Some(match (window, korean) {
        ("five-hour" | "session" | "5-hour", true) => "5시간",
        ("five-hour" | "session" | "5-hour", false) => "5-hour",
        ("weekly", true) => "주간",
        ("weekly", false) => "Weekly",
        _ => return None,
    })
}

fn window_name(window: &str, korean: bool) -> &'static str {
    known_window(window, korean).unwrap_or(if korean { "전체" } else { "Overall" })
}

pub(crate) fn window_icon(window: &str) -> &'static str {
    match window {
        "five-hour" | "session" | "5-hour" => "⏱️",
        "weekly" => "📅",
        _ => "📊",
    }
}

/// `18`, `18.5`: at most one decimal, none when it is zero.
pub(crate) fn percent(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

/// Ten cells of the remaining share, rounded down: green from 50%, yellow from 20%, red below.
pub(crate) fn bar(remaining: f64) -> String {
    let left = remaining.clamp(0.0, 100.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let filled = (left / 10.0).floor() as usize;
    let cell = if left >= 50.0 {
        "🟩"
    } else if left >= 20.0 {
        "🟨"
    } else {
        "🟥"
    };
    format!(
        "{}{}",
        cell.repeat(filled),
        "⬜".repeat(BAR_CELLS.saturating_sub(filled))
    )
}

/// `⏱️ 5시간  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 95.4%`
pub(crate) fn usage_line(window: &str, remaining: f64, korean: bool) -> String {
    format!(
        "{} {}  {} {}%",
        window_icon(window),
        window_name(window, korean),
        bar(remaining),
        percent(remaining)
    )
}

/// The limit's line when the reader chose not to share the remaining amount.
pub(crate) fn reached_line(window: &str, korean: bool) -> String {
    format!(
        "{} {}  {}",
        window_icon(window),
        window_name(window, korean),
        if korean {
            "설정한 기준에 닿음"
        } else {
            "reached the floor you set"
        }
    )
}

pub(crate) fn title(host: &str, korean: bool) -> String {
    let host = host_name(host);
    if korean {
        format!("⚠️ **{host} 사용량 알림**")
    } else {
        format!("⚠️ **{host} usage notice**")
    }
}

/// Join groups of lines with one blank line; an empty group leaves no trace.
pub(crate) fn groups(groups: &[Vec<String>]) -> String {
    groups
        .iter()
        .filter(|lines| !lines.is_empty())
        .map(|lines| lines.join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// One floor for every limit shown, or each limit's own.
fn floor_line(limits: &[Shown], korean: bool) -> Option<String> {
    let floors = limits
        .iter()
        .filter_map(|limit| limit.floor.map(|floor| (limit.window, floor)))
        .collect::<Vec<_>>();
    let (_, first) = floors.first()?;
    let value = if floors.len() == limits.len() && floors.iter().all(|(_, floor)| floor == first) {
        format!("{first}%")
    } else {
        floors
            .iter()
            .map(|(window, floor)| format!("{} {floor}%", window_name(window, korean)))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    Some(format!(
        "🎯 {}  {value}",
        if korean { "기준" } else { "Floor" }
    ))
}

/// The reset of every limit at its floor. Two such limits name themselves.
fn reset_lines(limits: &[Shown], korean: bool) -> Vec<String> {
    let low = limits
        .iter()
        .filter(|limit| limit.low())
        .collect::<Vec<_>>();
    low.iter()
        .filter_map(|limit| {
            let at = limit.resets_at?;
            let name = window_name(limit.window, korean);
            let label = match (low.len() > 1, korean) {
                (true, true) => format!("{name} 초기화"),
                (true, false) => format!("{name} reset"),
                (false, true) => "초기화".to_owned(),
                (false, false) => "Resets".to_owned(),
            };
            Some(format!("🔄 {label}  <t:{at}:F> (<t:{at}:R>)"))
        })
        .collect()
}

/// A floor was reached. `limits` are all measured limits of the tool, so the other limit is seen
/// too. `measured_at` is given only when the value is not from just now.
pub(crate) fn floor(
    host: &str,
    limits: &[Shown],
    measured_at: Option<u64>,
    korean: bool,
    advice: Option<Advice>,
) -> String {
    let mut usage = limits
        .iter()
        .map(|limit| {
            // Behind the number, so a narrow screen wraps the name and never the bar.
            let line = usage_line(limit.window, limit.remaining_percent, korean);
            limit
                .pool
                .map_or(line.clone(), |pool| format!("{line} · {pool}"))
        })
        .collect::<Vec<_>>();
    usage.extend(floor_line(limits, korean));
    if let Some(at) = measured_at {
        usage.push(measured_line(at, korean));
    }
    let closing = match (advice, korean) {
        (Some(advice), _) => vec![
            format!("💡 {}", advice.hint),
            format!("▶️ {}", advice.goes_on),
        ],
        (None, true) => vec!["▶️ 알림만 보냄, 하던 작업은 계속 진행".to_owned()],
        (None, false) => vec!["▶️ Notice only, running work goes on".to_owned()],
    };
    groups(&[
        vec![title(host, korean)],
        usage,
        reset_lines(limits, korean),
        closing,
    ])
}

pub(crate) fn measured_line(at: u64, korean: bool) -> String {
    format!(
        "🕒 {}  <t:{at}:R>",
        if korean { "측정" } else { "Measured" }
    )
}

fn window_list(windows: &[&str], korean: bool) -> String {
    windows
        .iter()
        .map(|window| match (*window, korean) {
            ("weekly", false) => "weekly",
            (window, _) => window_name(window, korean),
        })
        .collect::<Vec<_>>()
        .join(if korean { "·" } else { " and " })
}

/// A measured reset: good news, so it looks unlike the floor notice.
pub(crate) fn reset(host: &str, limits: &[(&str, Option<f64>)], korean: bool) -> String {
    let name = host_name(host);
    let windows = limits.iter().map(|(window, _)| *window).collect::<Vec<_>>();
    let list = window_list(&windows, korean);
    let title = if korean {
        format!("🎉 **{name} {list} 사용량 초기화 완료**")
    } else {
        format!("🎉 **{name} {list} usage was reset**")
    };
    let left = limits
        .iter()
        .filter_map(|(window, left)| left.map(|left| usage_line(window, left, korean)))
        .collect();
    groups(&[vec![title], left])
}

/// The reset time of a limit that had reached its floor has passed; no new value arrived yet.
pub(crate) fn reset_time_passed(host: &str, windows: &[&str], korean: bool) -> String {
    let name = host_name(host);
    let list = window_list(windows, korean);
    if korean {
        groups(&[
            vec![format!("🕒 **{name} {list} 초기화 시각 지남**")],
            vec![format!("👀 새 값은 다음 {name} 세션에서 확인")],
        ])
    } else {
        groups(&[
            vec![format!("🕒 **{name} {list} reset time has passed**")],
            vec![format!("👀 The next {name} session shows the new value")],
        ])
    }
}

/// Fails when a Discord text speaks of a failed or missing measurement (maintainer rule
/// 2026-12-23). An account without any limit is no failure, so its exception notice may say so.
#[cfg(test)]
pub(crate) fn no_measurement_failure(text: &str) {
    let lower = text.to_lowercase();
    for words in [
        "읽지 못",
        "재지 못",
        "잴 수 없",
        "측정 없",
        "측정 실패",
        "측정값 없",
        "측정 불가",
        "읽을 수 없",
        "could not be read",
        "cannot measure",
        "not measured",
        "unreadable",
        "unavailable",
        "measurement failed",
    ] {
        assert!(!lower.contains(words), "{words}: {text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u64 = 1_800_000_000;
    const HOSTS: [(&str, &str); 3] = [
        ("codex", "Codex"),
        ("claude", "Claude"),
        ("antigravity", "Antigravity"),
    ];

    fn shown(window: &'static str, remaining_percent: f64) -> Shown {
        Shown {
            window,
            remaining_percent,
            floor: Some(20),
            resets_at: Some(AT),
            pool: None,
        }
    }

    /// Words a usage notice must never hold: inner names, incident numbers, UTC copies and
    /// filler for unknown values. Also the pacing: no long line and no two blank lines.
    fn plain(text: &str) {
        for word in [
            "백그라운드 측정",
            "감지기",
            "사건",
            "incident",
            "monitor",
            "sensor",
            "UTC",
            "확인 필요",
            "알 수 없음",
            "unknown",
            "sha256",
            "None",
        ] {
            assert!(!text.contains(word), "{word} in {text}");
        }
        no_measurement_failure(text);
        assert!(!text.contains("\n\n\n"), "{text}");
        assert!(
            text.lines().all(|line| line.chars().count() <= 60),
            "{text}"
        );
        assert!(crate::discord::separated(text).chars().count() < 600);
    }

    #[test]
    fn a_bar_has_ten_cells_rounds_down_and_changes_color_at_its_lines() {
        for (left, cell, filled) in [
            (0.0, "", 0),
            (0.4, "", 0),
            (9.9, "", 0),
            (10.0, "🟥", 1),
            (19.9, "🟥", 1),
            (20.0, "🟨", 2),
            (49.9, "🟨", 4),
            (50.0, "🟩", 5),
            (99.9, "🟩", 9),
            (100.0, "🟩", 10),
            (120.0, "🟩", 10),
            (-3.0, "", 0),
        ] {
            let expected = format!("{}{}", cell.repeat(filled), "⬜".repeat(10 - filled));
            assert_eq!(bar(left), expected, "{left}");
        }
        assert_eq!(
            usage_line("weekly", 0.4, false),
            "📅 Weekly  ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ 0.4%"
        );
    }

    #[test]
    fn floor_notices_have_one_exact_shape_for_every_host_and_limit() {
        let advice = |korean| {
            Some(if korean {
                Advice {
                    hint: "작은 작업부터 추천",
                    goes_on: "시키신 일은 계속 진행",
                }
            } else {
                Advice {
                    hint: "Start with small work",
                    goes_on: "Work you asked for goes on",
                }
            })
        };
        for (host, name) in HOSTS {
            for (window, icon, ko, en) in [
                ("five-hour", "⏱️", "5시간", "5-hour"),
                ("weekly", "📅", "주간", "Weekly"),
            ] {
                let korean = floor(host, &[shown(window, 18.0)], None, true, advice(true));
                assert_eq!(korean, format!("⚠️ **{name} 사용량 알림**\n\n{icon} {ko}  🟥⬜⬜⬜⬜⬜⬜⬜⬜⬜ 18%\n🎯 기준  20%\n\n🔄 초기화  <t:{AT}:F> (<t:{AT}:R>)\n\n💡 작은 작업부터 추천\n▶️ 시키신 일은 계속 진행"));
                plain(&korean);
                let english = floor(host, &[shown(window, 18.0)], None, false, advice(false));
                assert_eq!(english, format!("⚠️ **{name} usage notice**\n\n{icon} {en}  🟥⬜⬜⬜⬜⬜⬜⬜⬜⬜ 18%\n🎯 Floor  20%\n\n🔄 Resets  <t:{AT}:F> (<t:{AT}:R>)\n\n💡 Start with small work\n▶️ Work you asked for goes on"));
                plain(&english);
            }
        }
    }

    #[test]
    fn two_low_limits_name_their_resets_and_one_low_limit_does_not() {
        let both = [shown("five-hour", 18.0), shown("weekly", 3.0)];
        let ko = floor("claude", &both, None, true, None);
        assert_eq!(ko, format!("⚠️ **Claude 사용량 알림**\n\n⏱️ 5시간  🟥⬜⬜⬜⬜⬜⬜⬜⬜⬜ 18%\n📅 주간  ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ 3%\n🎯 기준  20%\n\n🔄 5시간 초기화  <t:{AT}:F> (<t:{AT}:R>)\n🔄 주간 초기화  <t:{AT}:F> (<t:{AT}:R>)\n\n▶️ 알림만 보냄, 하던 작업은 계속 진행"));
        plain(&ko);
        let en = floor("claude", &both, None, false, None);
        assert!(en.contains("🔄 5-hour reset  <t:") && en.contains("🔄 Weekly reset  <t:"));
        assert!(en.ends_with("\n\n▶️ Notice only, running work goes on"));
        plain(&en);
        // One low limit, different floors, and a limit the user left unchecked.
        let mut other = shown("weekly", 60.0);
        other.floor = Some(10);
        let one = floor(
            "codex",
            &[shown("five-hour", 20.0), other],
            None,
            true,
            None,
        );
        assert!(one.contains("\n🎯 기준  5시간 20% · 주간 10%\n"), "{one}");
        assert!(one.contains("\n\n🔄 초기화  <t:"), "{one}");
        assert_eq!(one.matches("🔄").count(), 1, "{one}");
        other.floor = None;
        let one = floor(
            "codex",
            &[shown("five-hour", 20.0), other],
            None,
            false,
            None,
        );
        assert!(one.contains("\n🎯 Floor  5-hour 20%\n"), "{one}");
    }

    #[test]
    fn a_model_pool_is_named_on_its_own_limit_line() {
        let mut five = shown("five-hour", 18.0);
        five.pool = pool_name("gemini", true);
        let mut week = shown("weekly", 60.0);
        week.pool = pool_name("3p", true);
        let ko = floor("antigravity", &[five, week], None, true, None);
        assert!(ko.contains("\n⏱️ 5시간  🟥⬜⬜⬜⬜⬜⬜⬜⬜⬜ 18% · Gemini 모델\n📅 주간  🟩🟩🟩🟩🟩🟩⬜⬜⬜⬜ 60% · 타사 모델\n"), "{ko}");
        plain(&ko);
        five.pool = pool_name("gemini", false);
        week.pool = pool_name("3p", false);
        let en = floor("antigravity", &[five, week], None, false, None);
        assert!(
            en.contains(" 18% · Gemini models\n") && en.contains(" 60% · third-party models\n"),
            "{en}"
        );
        plain(&en);
        assert_eq!(pool_name("new-pool", true), None);
    }

    #[test]
    fn reset_notices_have_one_exact_shape_for_every_host_and_limit() {
        for (host, name) in HOSTS {
            for (window, icon, ko, en, label) in [
                ("five-hour", "⏱️", "5시간", "5-hour", "5-hour"),
                ("weekly", "📅", "주간", "weekly", "Weekly"),
            ] {
                let bar = "🟩".repeat(10);
                let title_ko = format!("🎉 **{name} {ko} 사용량 초기화 완료**");
                let title_en = format!("🎉 **{name} {en} usage was reset**");
                for (left, korean, english) in [
                    (
                        Some(100.0),
                        format!("{title_ko}\n\n{icon} {ko}  {bar} 100%"),
                        format!("{title_en}\n\n{icon} {label}  {bar} 100%"),
                    ),
                    (None, title_ko.clone(), title_en.clone()),
                ] {
                    assert_eq!(reset(host, &[(window, left)], true), korean);
                    assert_eq!(reset(host, &[(window, left)], false), english);
                    plain(&korean);
                    plain(&english);
                }
                let passed = reset_time_passed(host, &[window], true);
                assert_eq!(passed, format!("🕒 **{name} {ko} 초기화 시각 지남**\n\n👀 새 값은 다음 {name} 세션에서 확인"));
                plain(&passed);
                assert_eq!(
                    reset_time_passed(host, &[window], false),
                    format!("🕒 **{name} {en} reset time has passed**\n\n👀 The next {name} session shows the new value")
                );
            }
        }
        assert_eq!(
            reset("codex", &[("five-hour", Some(100.0)), ("weekly", Some(98.0))], true),
            "🎉 **Codex 5시간·주간 사용량 초기화 완료**\n\n⏱️ 5시간  🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 100%\n📅 주간  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 98%"
        );
    }

    #[test]
    fn unknown_values_leave_their_line_out_and_old_values_name_their_time() {
        let mut limit = shown("weekly", 20.0);
        limit.resets_at = None;
        assert_eq!(
            floor("claude", &[limit], None, true, None),
            "⚠️ **Claude 사용량 알림**\n\n📅 주간  🟨🟨⬜⬜⬜⬜⬜⬜⬜⬜ 20%\n🎯 기준  20%\n\n▶️ 알림만 보냄, 하던 작업은 계속 진행"
        );
        let old = floor("claude", &[limit], Some(AT), true, None);
        assert!(
            old.contains(&format!("🎯 기준  20%\n🕒 측정  <t:{AT}:R>\n\n")),
            "{old}"
        );
        plain(&old);
    }
}
