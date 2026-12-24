//! Session-start lines about the monitor itself. They only inform: a monitor that is not running
//! or cannot measure never stops work, and its errors never go to Discord (OV170-251).

/// One session-start line for a monitor that is enabled but not running (#484, OV170-230).
pub(super) fn monitor_down_session_line(
    since: Option<u64>,
    error: Option<&str>,
    task: &str,
    korean: bool,
) -> String {
    let since = since.map(crate::discord::utc_time);
    if korean {
        format!(
            "Aigent Hive 사용량 모니터 · 백그라운드 측정이 {}실행 중이 아니라 사용량 하한·초기화 알림이 동작하지 않음{}. 다시 시작: `schtasks /Run /TN \"{task}\"`, 상태: `hive usage monitor status`",
            since.map_or_else(String::new, |at| format!("{at}부터 ")),
            error.map_or_else(String::new, |error| format!("(마지막 오류: {error})")),
        )
    } else {
        format!(
            "Aigent Hive usage monitor · the background measurement is not running{}, so usage-floor and reset notices do not work{}. Restart: `schtasks /Run /TN \"{task}\"`; status: `hive usage monitor status`",
            since.map_or_else(String::new, |at| format!(" since {at}")),
            error.map_or_else(String::new, |error| format!(" (last error: {error})")),
        )
    }
}

/// One session-start line for a running monitor that gets no Codex usage value (OV170-251).
pub(super) fn unmeasured_session_line(since: u64, error: Option<&str>, korean: bool) -> String {
    let since = crate::discord::utc_time(since);
    if korean {
        format!(
            "Aigent Hive 사용량 모니터 · {since}부터 Codex 사용량을 재지 못하고 있음{}. 작업은 멈추지 않음. 상태: `hive usage monitor status`",
            error.map_or_else(String::new, |error| format!("(마지막 오류: {error})")),
        )
    } else {
        format!(
            "Aigent Hive usage monitor · no Codex usage value since {since}{}. Work is not stopped. Status: `hive usage monitor status`",
            error.map_or_else(String::new, |error| format!(" (last error: {error})")),
        )
    }
}
