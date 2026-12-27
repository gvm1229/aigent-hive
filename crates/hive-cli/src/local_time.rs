//! Times in human messages, in the computer's own time zone (OV170-384). Data keeps Unix seconds.

/// `YYYY-MM-DD HH:MM (UTC+09:00)` in the local time zone; `YYYY-MM-DD HH:MM (UTC)` when the system
/// does not tell its zone. The offset is the current one, so a time after a daylight saving change
/// is still the right moment.
pub(crate) fn local_time(at: u64) -> String {
    time_at(at, offset_minutes())
}

fn time_at(at: u64, offset: Option<i64>) -> String {
    let minute = hive_core::workspace::local_minute_at(at, offset.unwrap_or(0));
    let Some(offset) = offset else {
        return format!("{minute} (UTC)");
    };
    let sign = if offset < 0 { '-' } else { '+' };
    let offset = offset.unsigned_abs();
    format!("{minute} (UTC{sign}{:02}:{:02})", offset / 60, offset % 60)
}

/// Asked once per process: the answer comes from a system command, and one message may name
/// several times.
#[cfg(not(test))]
fn offset_minutes() -> Option<i64> {
    static OFFSET: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(hive_core::workspace::local_offset_minutes)
}

#[cfg(test)]
thread_local! {
    /// Tests never read the machine's zone: Seoul, unless [`with_offset`] says otherwise.
    static TEST_OFFSET: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(Some(540)) };
}

#[cfg(test)]
fn offset_minutes() -> Option<i64> {
    TEST_OFFSET.get()
}

/// Run `check` in a time zone `offset` minutes east of UTC, or in an unknown one.
#[cfg(test)]
pub(crate) fn with_offset<T>(offset: Option<i64>, check: impl FnOnce() -> T) -> T {
    let before = TEST_OFFSET.replace(offset);
    let result = check();
    TEST_OFFSET.set(before);
    result
}

#[cfg(test)]
mod tests {
    use super::{local_time, with_offset};
    use crate::usage_control::reset_time;

    /// 2026-12-27 06:00:00 UTC, the reset of the reported message.
    const RESET: u64 = 1_798_351_200;

    #[test]
    fn a_time_is_shown_in_the_local_zone_and_names_it() {
        for (offset, shown) in [
            (Some(540), "2026-12-27 15:00 (UTC+09:00)"),
            (Some(0), "2026-12-27 06:00 (UTC+00:00)"),
            (Some(-480), "2026-12-26 22:00 (UTC-08:00)"),
            (Some(-210), "2026-12-27 02:30 (UTC-03:30)"),
            (Some(1_110), "2026-12-28 00:30 (UTC+18:30)"),
            (None, "2026-12-27 06:00 (UTC)"),
        ] {
            assert_eq!(with_offset(offset, || local_time(RESET)), shown);
        }
    }

    #[test]
    fn a_reset_time_is_local_in_both_languages_and_unknown_stays_unknown() {
        for (korean, unknown) in [(true, "알 수 없음"), (false, "unknown")] {
            assert_eq!(
                reset_time(Some(RESET), korean),
                "2026-12-27 15:00 (UTC+09:00)"
            );
            assert_eq!(
                with_offset(None, || reset_time(Some(RESET), korean)),
                "2026-12-27 06:00 (UTC)"
            );
            assert_eq!(reset_time(None, korean), unknown);
        }
    }
}
