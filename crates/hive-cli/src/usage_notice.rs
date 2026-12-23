//! The words of every Discord usage notice (OV170-251). One shape for Codex, Claude and
//! Antigravity, at most five lines, and only facts Hive knows: an unknown value leaves its line
//! out, and a stop is named only when Hive really asked for it or saw its result.

/// One limit in a floor notice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Low {
    /// `five-hour`, `weekly` or another window name.
    pub window: &'static str,
    pub remaining_percent: f64,
    pub floor: u8,
    /// Unix seconds of the reset; `None` when the source does not say.
    pub resets_at: Option<u64>,
}

/// What Hive did about running work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Work {
    /// Only this notice; nothing was stopped.
    NoticeOnly,
    /// The saved settings make Hive's host hook refuse this host's next step below the floor.
    BlockedNext,
    /// Hive asked the host to stop this many tasks. The result is not known yet.
    StopRequested(u64),
}

/// What came of a stop request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stopped {
    All(u64),
    NoneRunning,
    Unconfirmed,
}

pub(crate) fn host_name(host: &str) -> &str {
    match host {
        "codex" => "Codex",
        "claude" => "Claude",
        "antigravity" => "Antigravity",
        other => other,
    }
}

fn window_name(window: &str, korean: bool) -> &str {
    match (window, korean) {
        ("five-hour" | "session", true) => "5시간",
        ("five-hour" | "session", false) => "5-hour",
        ("weekly", true) => "주간",
        ("weekly", false) => "weekly",
        (_, true) => "전체",
        (_, false) => "overall",
    }
}

/// `18`, `18.5`: at most one decimal, none when it is zero.
pub(crate) fn percent(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

pub(crate) fn low_title(host: &str, window: &str, remaining: f64, korean: bool) -> String {
    let (host, window, left) = (
        host_name(host),
        window_name(window, korean),
        percent(remaining),
    );
    if korean {
        format!("⚠️ **{host} {window} 사용량이 {left}% 남았습니다**")
    } else {
        format!("⚠️ **{host} {window} usage: {left}% left**")
    }
}

/// The title when the reader chose not to share the remaining amount.
pub(crate) fn low_title_without_amount(host: &str, window: &str, korean: bool) -> String {
    let (host, window) = (host_name(host), window_name(window, korean));
    if korean {
        format!("⚠️ **{host} {window} 사용량이 설정한 기준에 닿았습니다**")
    } else {
        format!("⚠️ **{host} {window} usage reached the floor you set**")
    }
}

pub(crate) fn reset_title(host: &str, windows: &[&str], korean: bool) -> String {
    let host = host_name(host);
    let windows = windows
        .iter()
        .map(|window| window_name(window, korean))
        .collect::<Vec<_>>()
        .join(if korean { "·" } else { " and " });
    if korean {
        format!("✅ **{host} {windows} 사용량이 초기화되었습니다**")
    } else {
        format!("✅ **{host} {windows} usage was reset**")
    }
}

/// A floor was reached. `measured_at` is given only when the value is not from just now.
pub(crate) fn floor(
    host: &str,
    limits: &[Low],
    measured_at: Option<u64>,
    work: Work,
    korean: bool,
) -> String {
    let Some(first) = limits.first() else {
        return String::new();
    };
    let below = percent(first.remaining_percent)
        .parse::<f64>()
        .is_ok_and(|shown| shown < f64::from(first.floor));
    let mut about = match (below, korean) {
        (true, true) => format!("설정한 기준 {}%보다 적습니다.", first.floor),
        (true, false) => format!("That is below the {}% floor you set.", first.floor),
        (false, true) => format!("설정한 기준 {}%에 닿았습니다.", first.floor),
        (false, false) => format!("That is the {}% floor you set.", first.floor),
    };
    if host == "antigravity" {
        // Antigravity reports several model pools; Hive compares the lowest one.
        about.push_str(if korean {
            " 가장 적게 남은 모델 묶음의 값입니다."
        } else {
            " This is the model pool with the least left."
        });
    }
    if let Some(at) = measured_at {
        let measured = if korean { "측정:" } else { "measured" };
        about = format!("{about} ({measured} <t:{at}:R>)");
    }
    let mut lines = vec![
        low_title(host, first.window, first.remaining_percent, korean),
        about,
    ];
    for other in limits.iter().skip(1).take(1) {
        let (window, left) = (
            window_name(other.window, korean),
            percent(other.remaining_percent),
        );
        lines.push(if korean {
            format!(
                "{window} 사용량도 {left}% 남았습니다(기준 {}%).",
                other.floor
            )
        } else {
            format!(
                "The {window} limit also has {left}% left (floor {}%).",
                other.floor
            )
        });
    }
    if let Some(at) = first.resets_at {
        lines.push(if korean {
            format!("초기화: <t:{at}:F> (<t:{at}:R>)")
        } else {
            format!("Resets: <t:{at}:F> (<t:{at}:R>)")
        });
    }
    lines.push(work_line(host, first.window, work, korean));
    lines.join("\n")
}

fn work_line(host: &str, window: &str, work: Work, korean: bool) -> String {
    let name = host_name(host);
    match (work, korean) {
        (Work::NoticeOnly, true) => "알림만 보냈습니다. 하던 작업은 멈추지 않았습니다.".to_owned(),
        (Work::NoticeOnly, false) => "Notice only. Running work was not stopped.".to_owned(),
        (Work::BlockedNext, true) => format!("기준 아래에서는 Hive가 {name}의 다음 작업을 막도록 설정되어 있습니다. 계속하려면 기준을 낮추세요: `hive usage-guard set --tool {host} --limit {window} --threshold <0..99>`"),
        (Work::BlockedNext, false) => format!("Your settings make Hive block {name}'s next step below the floor. To go on, lower the floor: `hive usage-guard set --tool {host} --limit {window} --threshold <0..99>`"),
        (Work::StopRequested(count), korean) => requested(name, count, korean),
    }
}

fn requested(name: &str, count: u64, korean: bool) -> String {
    if korean {
        format!("{name} 작업 {count}개에 중단을 요청했습니다.")
    } else {
        format!(
            "Hive asked {name} to stop {count} task{}.",
            if count == 1 { "" } else { "s" }
        )
    }
}

/// A measured reset. `stop_requested` names the tasks Hive asked to stop for the new quota.
pub(crate) fn reset(
    host: &str,
    limits: &[(&str, Option<f64>)],
    stop_requested: Option<u64>,
    korean: bool,
) -> String {
    let windows = limits.iter().map(|(window, _)| *window).collect::<Vec<_>>();
    let mut lines = vec![reset_title(host, &windows, korean)];
    let known = limits
        .iter()
        .filter_map(|(window, left)| left.map(|left| (*window, percent(left))))
        .collect::<Vec<_>>();
    if let [(_, left)] = known.as_slice() {
        lines.push(if korean {
            format!("지금 {left}% 남았습니다.")
        } else {
            format!("{left}% is left now.")
        });
    } else if !known.is_empty() {
        let list = known
            .iter()
            .map(|(window, left)| format!("{} {left}%", window_name(window, korean)))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(if korean {
            format!("지금 {list} 남았습니다.")
        } else {
            format!("Left now: {list}.")
        });
    }
    if let Some(count) = stop_requested {
        let name = host_name(host);
        lines.push(requested(name, count, korean));
        lines.push(
            if korean {
                "새 한도를 지키기 위한 설정에 따른 것입니다."
            } else {
                "Your settings protect the new quota this way."
            }
            .to_owned(),
        );
    }
    lines.join("\n")
}

/// The reset time of a limit that had reached its floor has passed; no new value arrived yet.
pub(crate) fn reset_time_passed(host: &str, windows: &[&str], korean: bool) -> String {
    let name = host_name(host);
    let list = windows
        .iter()
        .map(|window| window_name(window, korean))
        .collect::<Vec<_>>()
        .join(if korean { "·" } else { " and " });
    if korean {
        format!("🕒 **{name} {list} 사용량의 초기화 시각이 지났습니다**\n새 값은 다음 {name} 세션에서 확인됩니다.")
    } else {
        format!("🕒 **The reset time of {name} {list} usage has passed**\nThe next {name} session shows the new value.")
    }
}

/// The result of a stop request that an earlier notice named.
pub(crate) fn stop_result(host: &str, result: Stopped, korean: bool) -> String {
    let name = host_name(host);
    match (result, korean) {
        (Stopped::All(count), true) => format!("⏹️ **{name} 작업 {count}개를 중단했습니다**\n계속하려면 {name}에서 새 메시지를 보내세요."),
        (Stopped::All(count), false) => format!("⏹️ **{name}: {count} task{} stopped**\nTo go on, send a new message in {name}.", if count == 1 { "" } else { "s" }),
        (Stopped::NoneRunning, true) => format!("ℹ️ **중단할 {name} 작업이 없었습니다**\n중단을 요청했을 때 실행 중인 작업이 없었습니다."),
        (Stopped::NoneRunning, false) => format!("ℹ️ **No {name} task was left to stop**\nNothing was running when the stop was requested."),
        (Stopped::Unconfirmed, true) => format!("⚠️ **{name} 작업이 중단됐는지 확인하지 못했습니다**\n{name}에서 작업 상태를 직접 확인해 주세요."),
        (Stopped::Unconfirmed, false) => format!("⚠️ **Hive could not confirm that {name} work stopped**\nCheck the task in {name}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u64 = 1_800_000_000;

    fn low(window: &'static str) -> Low {
        Low {
            window,
            remaining_percent: 18.0,
            floor: 20,
            resets_at: Some(AT),
        }
    }

    /// Words a usage notice must never hold: inner names, incident numbers, UTC copies and
    /// filler for unknown values.
    fn plain(text: &str) {
        assert!(text.lines().count() <= 5, "{text}");
        for word in [
            "감시기",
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
    }

    #[test]
    fn floor_notices_have_one_exact_shape_for_every_host_and_limit() {
        for (host, name) in [
            ("codex", "Codex"),
            ("claude", "Claude"),
            ("antigravity", "Antigravity"),
        ] {
            for (window, ko, en) in [
                ("five-hour", "5시간", "5-hour"),
                ("weekly", "주간", "weekly"),
            ] {
                let pool = host == "antigravity";
                let pool_ko = if pool {
                    " 가장 적게 남은 모델 묶음의 값입니다."
                } else {
                    ""
                };
                let pool_en = if pool {
                    " This is the model pool with the least left."
                } else {
                    ""
                };
                let head_ko = format!("⚠️ **{name} {ko} 사용량이 18% 남았습니다**\n설정한 기준 20%보다 적습니다.{pool_ko}\n초기화: <t:{AT}:F> (<t:{AT}:R>)\n");
                let head_en = format!("⚠️ **{name} {en} usage: 18% left**\nThat is below the 20% floor you set.{pool_en}\nResets: <t:{AT}:F> (<t:{AT}:R>)\n");
                for (work, tail_ko, tail_en) in [
                    (Work::NoticeOnly, "알림만 보냈습니다. 하던 작업은 멈추지 않았습니다.".to_owned(), "Notice only. Running work was not stopped.".to_owned()),
                    (Work::StopRequested(1), format!("{name} 작업 1개에 중단을 요청했습니다."), format!("Hive asked {name} to stop 1 task.")),
                    (Work::StopRequested(2), format!("{name} 작업 2개에 중단을 요청했습니다."), format!("Hive asked {name} to stop 2 tasks.")),
                    (Work::BlockedNext,
                     format!("기준 아래에서는 Hive가 {name}의 다음 작업을 막도록 설정되어 있습니다. 계속하려면 기준을 낮추세요: `hive usage-guard set --tool {host} --limit {window} --threshold <0..99>`"),
                     format!("Your settings make Hive block {name}'s next step below the floor. To go on, lower the floor: `hive usage-guard set --tool {host} --limit {window} --threshold <0..99>`")),
                ] {
                    let korean = floor(host, &[low(window)], None, work, true);
                    assert_eq!(korean, format!("{head_ko}{tail_ko}"));
                    plain(&korean);
                    let english = floor(host, &[low(window)], None, work, false);
                    assert_eq!(english, format!("{head_en}{tail_en}"));
                    plain(&english);
                    if work == Work::NoticeOnly {
                        assert!(!korean.contains("중단") && !english.contains("asked"));
                    }
                }
            }
        }
    }

    #[test]
    fn reset_notices_have_one_exact_shape_for_every_host_and_limit() {
        for (host, name) in [
            ("codex", "Codex"),
            ("claude", "Claude"),
            ("antigravity", "Antigravity"),
        ] {
            for (window, ko, en) in [
                ("five-hour", "5시간", "5-hour"),
                ("weekly", "주간", "weekly"),
            ] {
                for (left, stop, korean, english) in [
                    (Some(100.0), None,
                     format!("✅ **{name} {ko} 사용량이 초기화되었습니다**\n지금 100% 남았습니다."),
                     format!("✅ **{name} {en} usage was reset**\n100% is left now.")),
                    (None, None,
                     format!("✅ **{name} {ko} 사용량이 초기화되었습니다**"),
                     format!("✅ **{name} {en} usage was reset**")),
                    (Some(98.5), Some(1),
                     format!("✅ **{name} {ko} 사용량이 초기화되었습니다**\n지금 98.5% 남았습니다.\n{name} 작업 1개에 중단을 요청했습니다.\n새 한도를 지키기 위한 설정에 따른 것입니다."),
                     format!("✅ **{name} {en} usage was reset**\n98.5% is left now.\nHive asked {name} to stop 1 task.\nYour settings protect the new quota this way.")),
                ] {
                    assert_eq!(reset(host, &[(window, left)], stop, true), korean);
                    assert_eq!(reset(host, &[(window, left)], stop, false), english);
                    plain(&korean);
                    plain(&english);
                }
                let passed = reset_time_passed(host, &[window], true);
                assert_eq!(passed, format!("🕒 **{name} {ko} 사용량의 초기화 시각이 지났습니다**\n새 값은 다음 {name} 세션에서 확인됩니다."));
                plain(&passed);
                assert_eq!(
                    reset_time_passed(host, &[window], false),
                    format!("🕒 **The reset time of {name} {en} usage has passed**\nThe next {name} session shows the new value.")
                );
            }
        }
        assert_eq!(
            reset("codex", &[("five-hour", Some(100.0)), ("weekly", Some(98.0))], None, true),
            "✅ **Codex 5시간·주간 사용량이 초기화되었습니다**\n지금 5시간 100%, 주간 98% 남았습니다."
        );
    }

    #[test]
    fn unknown_values_leave_their_line_out_and_old_values_name_their_time() {
        let mut limit = low("weekly");
        limit.resets_at = None;
        assert_eq!(
            floor("claude", &[limit], None, Work::NoticeOnly, true),
            "⚠️ **Claude 주간 사용량이 18% 남았습니다**\n설정한 기준 20%보다 적습니다.\n알림만 보냈습니다. 하던 작업은 멈추지 않았습니다."
        );
        limit.remaining_percent = 20.0;
        assert_eq!(
            floor("claude", &[limit], Some(AT), Work::NoticeOnly, true),
            format!("⚠️ **Claude 주간 사용량이 20% 남았습니다**\n설정한 기준 20%에 닿았습니다. (측정: <t:{AT}:R>)\n알림만 보냈습니다. 하던 작업은 멈추지 않았습니다.")
        );
        let both = floor(
            "claude",
            &[low("five-hour"), low("weekly")],
            Some(AT),
            Work::BlockedNext,
            true,
        );
        assert!(
            both.contains("주간 사용량도 18% 남았습니다(기준 20%)."),
            "{both}"
        );
        plain(&both);
    }

    #[test]
    fn stop_results_say_only_what_was_seen() {
        for korean in [true, false] {
            for result in [Stopped::All(2), Stopped::NoneRunning, Stopped::Unconfirmed] {
                plain(&stop_result("codex", result, korean));
            }
        }
        assert!(stop_result("codex", Stopped::All(2), true).contains("작업 2개를 중단했습니다"));
        assert!(!stop_result("codex", Stopped::Unconfirmed, true).contains("중단했습니다"));
    }
}
