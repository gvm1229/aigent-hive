//! The two languages of the slot and automatic-work commands (OV170-385).
//!
//! `hive session slot`, `hive overclock`, `hive usage authorize`, `hive usage relay`, `hive usage
//! exception` and `hive usage monitor continue` write each message in the user's saved language. Their option parsers are shared with
//! other commands and keep one English text; [`input_ko`] knows its fixed shapes.

use std::path::Path;

/// The Korean or the English form of one message.
pub(crate) fn either<T>(korean: bool, ko: T, en: T) -> T {
    if korean {
        ko
    } else {
        en
    }
}

/// Whether the user who typed `arguments` reads Korean, also when they cannot be parsed.
pub(crate) fn asks_korean(arguments: &[String]) -> bool {
    let named = arguments
        .windows(2)
        .find(|pair| pair[0] == "--user-root")
        .map(|pair| Path::new(&pair[1]));
    crate::usage_control::speaks_korean(named)
}

/// An error in the saved language. A cause without Korean words, such as a file system error,
/// stays as it was written and is marked as the English original.
pub(crate) fn error(message: String, korean: bool) -> String {
    if !korean || crate::human_output::has_hangul(&message) {
        return message;
    }
    input_ko(&message)
        .unwrap_or_else(|| format!("요청을 처리하지 못함. 원인(영문 원문): {message}"))
}

const JSON_ONLY: &str = "출력 형식은 --output json만 쓸 수 있음";

/// Whole messages with one form.
const EXACT: &[(&str, &str)] = &[
    ("session slot requires --output json", JSON_ONLY),
    ("usage control commands require --output json", JSON_ONLY),
    ("--output accepts only json", JSON_ONLY),
    ("overclock accepts only --output json", JSON_ONLY),
    (
        "overclock requires on, off, status, or renew",
        "hive overclock 다음에는 on, off, status, renew 중 하나가 필요함",
    ),
    (
        "usage relay requires --stdin-json exactly once",
        "usage relay에는 --stdin-json을 한 번만 써야 함",
    ),
    (
        "usage relay requires --host claude",
        "usage relay에는 --host claude만 쓸 수 있음",
    ),
    (
        "usage relay requires --source ccd.get_usage",
        "usage relay에는 --source ccd.get_usage만 쓸 수 있음",
    ),
    (
        "session slot requires status, takeover, claim, confirm-launch, verify, update, release, watch, or permit",
        "hive session slot 다음에는 status, takeover, claim, confirm-launch, verify, update, release, watch, permit 중 하나가 필요함",
    ),
    (
        "session slot update needs at least one change",
        "session slot update에는 바꿀 값이 하나 이상 필요함",
    ),
    (
        "session slot release with --ticket takes no --host, --session-id, --process-id, --generation, --task, --worker or --worker-ended",
        "session slot release에 --ticket을 쓰면 --host, --session-id, --process-id, --generation, --task, --worker, --worker-ended는 함께 쓸 수 없음",
    ),
    (
        "session slot release --slot without --task clears a folder that has no record; it takes no --pull-request, --worker or --worker-ended",
        "--task 없는 session slot release --slot은 기록이 없는 폴더를 비우는 명령이라 --pull-request, --worker, --worker-ended를 함께 쓸 수 없음",
    ),
    (
        "missing required option --worker-ended: first confirm in the host session list that no worker of this reservation is still running, or stop it",
        "필수 옵션 누락: --worker-ended. 이 예약의 작업자가 아직 실행 중인지 AI 도구의 세션 목록에서 먼저 확인하고, 실행 중이면 멈추기",
    ),
    (
        "session slot release needs either --ticket or --slot",
        "session slot release에는 --ticket과 --slot 중 하나만 필요함",
    ),
    (
        "session slot claim needs --review-permit and --product-version together",
        "session slot claim의 --review-permit과 --product-version은 함께 써야 함",
    ),
    (
        "--stop-at must be an integer from 0 to 99",
        "--stop-at 값은 0부터 99까지의 정수여야 함",
    ),
    (
        "--branch must be a plain local branch name",
        "--branch 값은 일반 로컬 브랜치 이름이어야 함",
    ),
    (
        "--product-version must be a stable version such as 0.17.0",
        "--product-version 값은 0.17.0 같은 정식판 버전이어야 함",
    ),
    (
        "session id must use 1..128 ASCII letters, digits, dot, hyphen, or underscore",
        "--session-id 값은 영문자, 숫자, 점, 붙임표, 밑줄로 된 1–128자여야 함",
    ),
    (
        "--session-id must contain 1 through 256 non-control characters",
        "--session-id 값은 제어 문자 없이 1–256바이트여야 함",
    ),
    (
        "--session needs the session id from the reminder",
        "--session에는 알림에 나온 세션 번호가 필요함",
    ),
    (
        "name the AI tool with --host outside a Hive project",
        "Hive 프로젝트가 아닌 폴더에서는 --host로 AI 도구를 지정해야 함",
    ),
    (
        "automatic dispatch requires an exact host session and positive process id",
        "자동 작업에는 정확한 세션 번호와 1 이상의 프로세스 번호가 필요함",
    ),
    (
        "usage exception grant requires exactly one of --preview or --confirm <fingerprint>",
        "usage exception grant에는 --preview와 --confirm <fingerprint> 중 하나만 필요함",
    ),
    (
        "usage exception requires grant, revoke or status",
        "hive usage exception 다음에는 grant, revoke, status 중 하나가 필요함",
    ),
    (
        "the confirmation fingerprint does not match the current preview (session, policy or setting changed); preview again",
        "확인 지문이 지금의 미리 보기와 다름(세션, 사용량 기준, 설정 중 하나가 바뀜). 다시 미리 보기",
    ),
    (
        "the exception record changed at the same moment; check again",
        "같은 순간에 예외 기록이 바뀜. 다시 확인하기",
    ),
    (
        "a permit with the same ID already exists",
        "같은 번호의 허가 표가 이미 있음. 다시 확인하기",
    ),
];

/// The Korean form of the option parsers' fixed errors; `None` for any other cause.
fn input_ko(message: &str) -> Option<String> {
    if let Some((_, ko)) = EXACT.iter().find(|(en, _)| *en == message) {
        return Some((*ko).to_owned());
    }
    let after = |starts: &[&str]| starts.iter().find_map(|start| message.strip_prefix(start));
    if let Some(rest) = after(&["unknown --kind "]) {
        let (kind, kinds) = rest.split_once("; use one of ")?;
        return Some(format!(
            "알 수 없는 --kind 값: {kind}. 쓸 수 있는 값: {kinds}"
        ));
    }
    if let Some(rest) = after(&["unknown usage exception action: "]) {
        let (action, _) = rest.split_once(';')?;
        return Some(format!(
            "알 수 없는 usage exception 동작: {action}. 쓸 수 있는 동작: grant, revoke, status"
        ));
    }
    if let Some(kind) = after(&["usage exception grant requires --kind "]) {
        return Some(format!(
            "usage exception grant에 쓸 수 있는 --kind 값: {kind}"
        ));
    }
    // The human output reads the option back from these two (`missing_option`).
    if let Some(option) = after(&["missing required option "]) {
        return Some(format!("필수 옵션 누락: {option}"));
    }
    if let Some(option) =
        after(&["missing value for "]).or_else(|| message.strip_suffix(" requires a value"))
    {
        return Some(format!("값 누락: {option}"));
    }
    if let Some(option) = after(&[
        "duplicate session slot option: ",
        "duplicate overclock option: ",
        "duplicate option: ",
    ])
    .or_else(|| message.strip_suffix(" was given twice"))
    {
        return Some(format!("두 번 지정한 옵션: {option}"));
    }
    if let Some(option) = after(&[
        "unknown session slot option: ",
        "unknown or duplicate option: ",
        "unknown option: ",
    ])
    .or_else(|| {
        message
            .strip_prefix("unknown session slot ")
            .or_else(|| message.strip_prefix("unknown overclock "))?
            .strip_suffix(" option for this action")
    }) {
        return Some(format!("이 명령에서 쓸 수 없는 옵션: {option}"));
    }
    if let Some(value) = message
        .strip_prefix("--for ")
        .and_then(|rest| rest.split_once(" is not a duration from "))
        .map(|(value, _)| value)
    {
        return Some(format!(
            "--for {value} 값은 10m부터 24h까지의 기간이 아님. <숫자>m 또는 <숫자>h로 적기"
        ));
    }
    if let Some(limit) = message
        .strip_prefix("automatic work needs a work ID of 1 to ")
        .and_then(|rest| rest.strip_suffix(" bytes without control characters"))
    {
        return Some(format!(
            "자동 작업의 작업 번호는 제어 문자 없이 1–{limit}바이트여야 함"
        ));
    }
    let (name, rule) = message.split_once(" must be ")?;
    let name = name.strip_prefix("session ").unwrap_or(name);
    if !name.starts_with("--") {
        return None;
    }
    if rule.starts_with("a positive ") {
        return Some(format!("{name} 값은 1 이상의 정수여야 함"));
    }
    if let Some(limit) = rule
        .strip_prefix("1 to ")
        .and_then(|rest| rest.strip_suffix(" bytes without control characters"))
    {
        return Some(format!("{name} 값은 제어 문자 없이 1–{limit}바이트여야 함"));
    }
    let values: Vec<&str> = rule
        .split([',', ' '])
        .filter(|word| !word.is_empty() && *word != "or")
        .collect();
    values
        .iter()
        .all(|word| {
            word.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        })
        .then(|| format!("{name} 값은 {} 중 하나여야 함", values.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_errors_have_korean_words_and_keep_their_names() {
        for (english, korean) in [
            ("missing required option --task", "필수 옵션 누락: --task"),
            ("missing value for --ticket", "값 누락: --ticket"),
            ("--host requires a value", "값 누락: --host"),
            (
                "duplicate session slot option: --slot",
                "두 번 지정한 옵션: --slot",
            ),
            ("--host was given twice", "두 번 지정한 옵션: --host"),
            (
                "unknown session slot --worker option for this action",
                "이 명령에서 쓸 수 없는 옵션: --worker",
            ),
            (
                "unknown overclock --worker option for this action",
                "이 명령에서 쓸 수 없는 옵션: --worker",
            ),
            (
                "duplicate overclock option: --for",
                "두 번 지정한 옵션: --for",
            ),
            (
                "--for 25h is not a duration from 10m to 24h; use <number>m or <number>h",
                "--for 25h 값은 10m부터 24h까지의 기간이 아님. <숫자>m 또는 <숫자>h로 적기",
            ),
            ("unknown option: --x", "이 명령에서 쓸 수 없는 옵션: --x"),
            (
                "--slot must be a positive whole number",
                "--slot 값은 1 이상의 정수여야 함",
            ),
            (
                "session --host must be codex, claude, or antigravity",
                "--host 값은 codex, claude, antigravity 중 하나여야 함",
            ),
            (
                "--size must be large or small",
                "--size 값은 large, small 중 하나여야 함",
            ),
            (
                "--task must be 1 to 512 bytes without control characters",
                "--task 값은 제어 문자 없이 1–512바이트여야 함",
            ),
            (
                "unknown --kind x; use one of slot, retry",
                "알 수 없는 --kind 값: x. 쓸 수 있는 값: slot, retry",
            ),
        ] {
            assert_eq!(error(english.to_owned(), true), korean);
            assert_eq!(error(english.to_owned(), false), english);
        }
        let other = error("cannot open slot-1: access denied".to_owned(), true);
        assert!(
            other.contains("원인(영문 원문): cannot open slot-1"),
            "{other}"
        );
        assert_eq!(error("이미 한국어".to_owned(), true), "이미 한국어");
    }
}
