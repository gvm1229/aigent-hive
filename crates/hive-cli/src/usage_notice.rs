//! The words of every Discord usage notice (OV170-251). One shape for Codex, Claude and
//! Antigravity, at most five lines, and only facts Hive knows: an unknown value leaves its line
//! out. Hive stops nothing, so no notice names a stop.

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

/// A floor was reached. `measured_at` is given only when the value is not from just now. The
/// last line is `advice` on what to do now, or only that work was not stopped.
pub(crate) fn floor(
    host: &str,
    limits: &[Low],
    measured_at: Option<u64>,
    korean: bool,
    advice: Option<&str>,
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
    lines.push(
        advice
            .unwrap_or(if korean {
                "알림만 보냈습니다. 하던 작업은 멈추지 않았습니다."
            } else {
                "Notice only. Running work was not stopped."
            })
            .to_owned(),
    );
    lines.join("\n")
}

/// A measured reset.
pub(crate) fn reset(host: &str, limits: &[(&str, Option<f64>)], korean: bool) -> String {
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
                let korean = floor(host, &[low(window)], None, true, None);
                assert_eq!(
                    korean,
                    format!("{head_ko}알림만 보냈습니다. 하던 작업은 멈추지 않았습니다.")
                );
                plain(&korean);
                let english = floor(host, &[low(window)], None, false, None);
                assert_eq!(
                    english,
                    format!("{head_en}Notice only. Running work was not stopped.")
                );
                plain(&english);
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
                for (left, korean, english) in [
                    (
                        Some(100.0),
                        format!(
                            "✅ **{name} {ko} 사용량이 초기화되었습니다**\n지금 100% 남았습니다."
                        ),
                        format!("✅ **{name} {en} usage was reset**\n100% is left now."),
                    ),
                    (
                        None,
                        format!("✅ **{name} {ko} 사용량이 초기화되었습니다**"),
                        format!("✅ **{name} {en} usage was reset**"),
                    ),
                ] {
                    assert_eq!(reset(host, &[(window, left)], true), korean);
                    assert_eq!(reset(host, &[(window, left)], false), english);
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
            reset("codex", &[("five-hour", Some(100.0)), ("weekly", Some(98.0))], true),
            "✅ **Codex 5시간·주간 사용량이 초기화되었습니다**\n지금 5시간 100%, 주간 98% 남았습니다."
        );
    }

    #[test]
    fn unknown_values_leave_their_line_out_and_old_values_name_their_time() {
        let mut limit = low("weekly");
        limit.resets_at = None;
        assert_eq!(
            floor("claude", &[limit], None, true, None),
            "⚠️ **Claude 주간 사용량이 18% 남았습니다**\n설정한 기준 20%보다 적습니다.\n알림만 보냈습니다. 하던 작업은 멈추지 않았습니다."
        );
        limit.remaining_percent = 20.0;
        assert_eq!(
            floor("claude", &[limit], Some(AT), true, None),
            format!("⚠️ **Claude 주간 사용량이 20% 남았습니다**\n설정한 기준 20%에 닿았습니다. (측정: <t:{AT}:R>)\n알림만 보냈습니다. 하던 작업은 멈추지 않았습니다.")
        );
        let both = floor(
            "claude",
            &[low("five-hour"), low("weekly")],
            Some(AT),
            true,
            None,
        );
        assert!(
            both.contains("주간 사용량도 18% 남았습니다(기준 20%)."),
            "{both}"
        );
        plain(&both);
    }
}
