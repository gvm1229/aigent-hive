//! Why a monitor command was refused, in the user's language (OV170-359).
//!
//! The code keeps one stable English text per cause: records, tests and callers compare it.
//! This table is the only place that says the same cause in Korean, so setup questions, answer
//! files, previews and `hive usage monitor` show the same reason. A test reads the sources and
//! fails when a new refusal has no Korean text.
use super::os::{launchd, systemd, UNKNOWN_USER};
use crate::user_setup::InterfaceLanguage;

/// `hive usage monitor enable` on a computer that cannot keep a monitor running.
pub(super) const ENABLE_UNAVAILABLE: &str = "monitor autostart unavailable: ";
/// The same refusal while an answers file is applied.
pub(crate) const SETUP_UNAVAILABLE: &str = "monitor activation is unavailable here: ";
pub(crate) const NO_HOST: &str = "no host is selected";
pub(crate) const NO_ADAPTER: &str = "this operating system has no monitor adapter";
pub(super) const STILL_BUSY: &str =
    "another Hive command is still changing the usage monitor after ";

/// Reasons that stand inside a sentence: why this computer cannot register a monitor.
const REASONS: &[(&str, &str)] = &[
    (
        launchd::NO_SESSION,
        "이 사용자의 그래픽 로그인 세션(launchd gui 영역) 없음",
    ),
    (launchd::NO_LAUNCHCTL, "launchctl 실행 불가"),
    (
        systemd::NO_SESSION,
        "이 사용자의 systemd 사용자 세션 없음(systemctl --user 연결 불가)",
    ),
    (
        systemd::NO_SYSTEMCTL,
        "systemctl 실행 불가(systemd 없는 컴퓨터)",
    ),
    (UNKNOWN_USER, "이 세션의 홈 폴더 또는 사용자 확인 불가"),
    (NO_HOST, "고른 호스트 없음"),
    (NO_ADAPTER, "이 운영체제용 모니터 연결 없음"),
];

/// Whole refusals. Causes a person handles the same way share one Korean sentence; the exact
/// English text stays beside it in the result.
const SENTENCES: &[(&[&str], &str)] = &[
    (
        &[
            "the usage monitor supports Windows, macOS and Linux only",
            "the usage monitor supports Windows only",
        ],
        "이 운영체제에서는 사용량 모니터를 쓸 수 없습니다.",
    ),
    (
        &[
            "turn on the usage monitor and the background measurement in setup first",
        ],
        "먼저 설정에서 사용량 모니터와 백그라운드 측정을 켜 주세요.",
    ),
    (
        &[
            "a Hive host installation of this version is required for monitor activation",
            "Hive installation and upgraded monitor versions differ",
            "matching Hive installation required for monitor update",
        ],
        "이 버전의 Hive가 설치된 앱이 없어 모니터를 켤 수 없습니다. 먼저 Hive 설치를 마쳐 주세요.",
    ),
    (
        &["this monitor activation consent was cancelled; request a fresh preview"],
        "취소된 동의입니다. 미리 보기를 새로 받아 다시 확인해 주세요.",
    ),
    (
        &["another monitor activation is incomplete; resume its recorded preview or keep it disabled"],
        "끝나지 않은 다른 모니터 켜기가 있습니다. 그 미리 보기로 이어서 하거나 꺼 둔 채로 두세요.",
    ),
    (
        &[
            "monitor preview changed",
            "monitor activation program or scope changed; request a fresh preview",
            "monitor selection changed during preview",
            "monitor scope changed during confirmation; review saved answers",
            "monitor scope changed after the setup preview",
            "monitor activation no longer matches the confirmed settings",
            "monitor setup selection changed",
            "monitor approval differs from the pending setup",
        ],
        "미리 보기 뒤에 내용이 바뀌었습니다. 미리 보기를 새로 받아 다시 확인해 주세요.",
    ),
    (
        &[
            "monitor already enabled",
            "monitor is already selected; no new activation is needed",
            "activation cannot replace an enabled selection",
        ],
        "모니터가 이미 켜져 있습니다.",
    ),
    (
        &[
            "a later disable selection cancelled this activation; no automatic reactivation",
            "a newer disable selection prevents activation write recovery; retained data preserved",
        ],
        "그 뒤에 모니터를 껐으므로 다시 켜지 않습니다. 켜려면 미리 보기부터 새로 받아 주세요.",
    ),
    (
        &["existing monitor registration differs from the disabled policy; use hive usage monitor disable for this user root before requesting a new activation"],
        "모니터를 끄도록 설정했지만 등록이 남아 있습니다. hive usage monitor disable로 끈 뒤 다시 켜 주세요.",
    ),
    (
        &["monitor activation requires --monitor-confirm <digest> from --dry-run or interactive setup"],
        "모니터를 켜려면 --dry-run이나 질문으로 진행하는 설정에서 받은 확인 값을 --monitor-confirm <digest>로 넣어 주세요.",
    ),
    (
        &["disabled monitoring cannot approve activation"],
        "측정을 끄는 설정에는 모니터 켜기 확인 값을 함께 쓸 수 없습니다.",
    ),
    (
        &[
            super::BUSY,
            super::upgrade::PAUSED_BY_SETUP,
        ],
        "다른 Hive 명령이 사용량 모니터를 바꾸는 중입니다. 그 명령이 끝난 뒤 다시 실행해 주세요.",
    ),
    (
        &["the monitor is turned off, but its running process has not ended yet"],
        "모니터를 껐지만 실행 중이던 프로그램이 아직 끝나지 않았습니다.",
    ),
    (
        &[
            "monitor confirmation does not match action",
            "missing monitor option value",
            "unknown or duplicate monitor option",
        ],
        "모니터 명령의 옵션이 맞지 않습니다. hive usage monitor --help를 확인해 주세요.",
    ),
    // The start-at-login entry: Windows task, launchd agent, systemd unit.
    (
        &[
            "autostart entry already exists; disable the owned monitor before replacing it",
            "existing monitor task differs or was disabled; preserved",
        ],
        "같은 이름의 자동 시작 등록이 이미 있어 그대로 두고 멈췄습니다. hive usage monitor disable로 끈 뒤 다시 켜 주세요.",
    ),
    (
        &["cannot enable the monitor agent in launchd"],
        "launchd에서 모니터를 켜지 못했습니다.",
    ),
    (
        &["launchd did not start the monitor agent"],
        "launchd가 모니터를 시작하지 못했습니다.",
    ),
    (
        &["systemd did not enable the monitor unit"],
        "systemd가 모니터 자동 시작을 켜지 못했습니다.",
    ),
    (
        &["systemd did not start the monitor unit"],
        "systemd가 모니터를 시작하지 못했습니다.",
    ),
    (
        &["owned autostart entry is absent, disabled, or changed; no start"],
        "모니터의 자동 시작 등록이 없거나 꺼졌거나 바뀌어 시작하지 않았습니다.",
    ),
    (
        &["owned autostart entry differs; no removal"],
        "자동 시작 등록의 내용이 Hive가 만든 것과 달라 지우지 않았습니다.",
    ),
    (
        &[
            "launchd still holds the monitor agent; no removal",
            "systemd did not stop and disable the monitor unit; no removal",
        ],
        "모니터가 멈추지 않아 자동 시작 등록을 지우지 않았습니다.",
    ),
    (
        &[
            "cannot remove the autostart entry",
            "cannot remove the autostart link",
        ],
        "자동 시작 등록 파일을 지우지 못했습니다.",
    ),
    (
        &[
            "invalid autostart entry path",
            "cannot create autostart folder",
            "cannot create autostart entry",
            "cannot write autostart entry",
            "cannot inspect autostart entry",
        ],
        "자동 시작 등록 파일을 읽거나 쓰지 못했습니다. 그 폴더의 권한을 확인해 주세요.",
    ),
    (
        &[
            "monitor registration state is unknown",
            "monitor registration outcome is unconfirmed",
            "previous owned monitor task removal is unconfirmed",
            "monitor task removal was not confirmed",
            "monitor registration changed during readiness check; preserved",
        ],
        "모니터의 자동 시작 등록 상태를 확인하지 못했습니다.",
    ),
    (
        &[
            "monitor startup outcome is unconfirmed",
            "monitor readiness was not verified",
            "monitor controller readiness was not verified",
            "monitor activation phase is incomplete",
            "monitor update incomplete: new controller and four fresh observations were not verified; choice and history preserved",
            "saved monitor readiness does not match the setup operation",
        ],
        "모니터가 시작해 측정하는지 확인하지 못했습니다.",
    ),
    // The bounded helper program each operating system runs.
    (
        &[
            "Windows monitor adapter timed out",
            "macOS monitor adapter timed out",
            "Linux monitor adapter timed out",
            "adapter output timed out",
        ],
        "운영체제의 등록 도구가 제시간에 답하지 않았습니다. 잠시 뒤 다시 실행해 주세요.",
    ),
    (
        &[
            "Windows monitor adapter failed",
            "cannot start Windows monitor adapter",
            "embedded Windows adapter exceeds source limit",
            "SystemRoot missing",
            "adapter input unavailable",
            "adapter input failed",
            "adapter stdout unavailable",
            "adapter stderr unavailable",
            "adapter serialization",
            "invalid adapter output",
            "invalid adapter JSON",
            "invalid owned monitor entry name",
            "invalid monitor executable",
            "unsupported monitor arguments",
            "unsupported monitor operation",
        ],
        "운영체제의 등록 도구를 실행하지 못했습니다.",
    ),
    (
        &["cannot inspect the current-user Codex desktop"],
        "이 사용자의 Codex 앱 상태를 확인하지 못했습니다.",
    ),
    (
        &[
            "invalid session identity request",
            "session process unavailable",
            "session owner mismatch",
        ],
        "모니터 프로그램이 이 사용자의 것인지 확인하지 못했습니다.",
    ),
    (
        &[
            "monitor must run independently through its scheduled task",
            "monitor has not been enabled",
        ],
        "모니터는 직접 실행하지 않습니다. hive usage monitor preview로 확인한 뒤 enable로 켜 주세요.",
    ),
    // The monitor's own program file.
    (
        &[
            "cannot identify monitor executable",
            "cannot fingerprint executable",
            "unknown executable",
            "cannot stage upgraded monitor executable",
            "cannot mark the staged monitor executable as runnable",
            "existing version-bound monitor binary differs; no overwrite",
            "monitor executable escaped its owned bin directory",
            "monitor executable changed during update",
            "monitor executable or configuration changed",
            "monitor executable does not match its saved choice",
            "prior monitor executable changed; no automatic restart",
        ],
        "모니터 프로그램 파일을 준비하거나 확인하지 못했습니다.",
    ),
    (
        &[
            "monitor root must be Unicode",
            "invalid monitor root",
            "monitor root identity unavailable",
            "normalized monitor root identity unavailable",
            "normalized monitor root identifies another directory",
            "prior monitor root identity unavailable",
            "cannot encode monitor root identity",
            "existing monitor root differs; no task changed",
            "existing monitor root identity differs; no task changed",
            "stopped monitor lease belongs to another user root",
        ],
        "모니터가 쓸 사용자 폴더를 확인하지 못했습니다.",
    ),
    (
        &[
            "cannot set monitor record permissions",
            "cannot pin lock parent",
            "unsafe monitor lock ancestor",
            "monitor lock is not a no-follow file",
            "cannot create monitor lock",
            "cannot inspect monitor lock",
            "cannot pin monitor lock",
            "monitor lock parent is absent or unsafe",
            "monitor lock is absent or unsafe",
            "monitor file permissions differ; existing permissions preserved",
            "monitor policy cache unavailable",
        ],
        "모니터 기록 폴더(.hive/runtime/usage-monitor)를 안전하게 열지 못했습니다. 폴더의 권한을 확인해 주세요.",
    ),
    // Something else edited the records while a command worked; nothing was overwritten.
    (
        &[
            "monitor choice changed during inspection",
            "monitor choice changed since setup preview",
            "monitor choice changed before activation",
            "monitor choice changed after setup paused it",
            "monitor choice changed before setup resume",
            "monitor configuration changed before activation pause",
            "monitor configuration changed during activation; preserved",
            "monitor configuration changed during stop",
            "monitor configuration removed during stop",
            "monitor configuration disappeared",
            "monitor selection changed before activation write",
            "monitor history changed during activation",
            "monitor activation changed during readiness check",
            "monitor activation record disappeared",
            "monitor activation data changed during recovery",
            "monitor activation write no longer matches",
            "monitor activation write intent changed",
            "monitor write intent removal changed",
            "monitor write intent publication changed",
            "monitor cancellation inputs changed; preserved",
            "monitor disable changed during write retirement; preserved",
            "activated monitor choice changed; preserved",
            "retained monitor choice changed; preserved",
            "retained monitor data changed",
            "staged monitor choice changed; preserved",
            "staged monitor data changed",
            "monitor changed before update",
            "monitor changed after setup; no automatic reactivation",
            "monitor changed after setup paused it; no automatic restart",
            super::upgrade::CHANGED_BEFORE_UPDATE,
            super::upgrade::CHANGED_DURING_UPDATE,
            super::upgrade::CHANGED_DURING_CHECK,
        ],
        "작업하는 동안 모니터 설정이나 기록이 바뀌어, 바뀐 내용을 그대로 두고 멈췄습니다. 상태를 확인한 뒤 다시 실행해 주세요.",
    ),
    (
        &[
            "monitor state serialization failed",
            "monitor state is malformed",
            "monitor state is invalid",
            "invalid monitor state before activation",
            "invalid prepared monitor state",
            "invalid retained monitor state",
            "invalid monitor configuration",
            "invalid prior monitor configuration",
            "invalid previous monitor configuration",
            "invalid retained monitor configuration",
            "invalid saved monitor configuration",
            "invalid retained monitor choice",
            "invalid staged monitor choice",
            "invalid saved monitor arguments",
            "invalid monitor activation record",
            "invalid monitor activation write intent",
            "invalid monitor disable selection record",
            "unsupported monitor disable selection record",
            "invalid monitor update record after readiness check",
            "activated monitor configuration missing",
            "missing monitor configuration has no matching unfinished write",
            "monitor activation record scope or payload changed",
            "monitor activation record exceeds its limit",
            "monitor activation write escaped its scope",
            "monitor claim has no bound write intent; preserved",
            "cancelled monitor write needs separate recovery; retained data preserved",
            "monitor activation has no newer disable selection",
            "monitor disable receipt is missing",
            "monitor disable has not completed",
            "monitor configuration missing",
            "monitor configuration missing after readiness check",
            "monitor configuration is missing; no executable cleanup without a current record",
            "monitor update configuration missing",
            "monitor stop record missing after readiness check",
            "monitor update record missing after readiness check",
            "setup monitor stop record is missing",
            "setup stop record missing",
            "monitor stop configuration is missing",
            "monitor stop receipt is missing",
            "monitor stop is incomplete or its saved configuration changed",
            "monitor history exists without its saved choice",
            "paused monitor configuration is not stopped",
            "the prior monitor choice cannot be rebuilt exactly; no automatic restart",
            "saved monitor launcher is not a Hive action",
            "saved monitor version or digest is invalid",
            "saved monitor does not match this update",
            "existing monitor arguments are not authenticated; no task changed",
            "existing monitor ownership is not authenticated; no task changed",
            "monitor preview has no valid scope",
            "invalid monitor settings",
            "invalid monitor setup answers",
            "missing monitor activation question",
        ],
        "저장된 모니터 기록이 없거나 예상과 달라 바꾸지 않고 멈췄습니다. hive usage monitor status로 상태를 확인해 주세요.",
    ),
    (
        &[
            "cannot identify monitor activation",
            "cannot identify monitor selection",
        ],
        "이번 작업에 붙일 식별 번호를 만들지 못했습니다. 다시 실행해 주세요.",
    ),
];

/// The adapter operations `platform::call` names after a cause.
const OPERATIONS: [(&str, &str); 6] = [
    ("inspect", "앱 확인"),
    ("register", "등록"),
    ("start", "시작"),
    ("inspect-task", "등록 상태 확인"),
    ("unregister", "등록 해제"),
    ("other", "기타"),
];

fn reason_ko(reason: &str) -> Option<&'static str> {
    REASONS
        .iter()
        .find(|(english, _)| *english == reason)
        .map(|(_, korean)| *korean)
}

/// The Korean form of an unavailability reason, for data that carries both languages.
pub(crate) fn reason_in_korean(reason: &str) -> &str {
    reason_ko(reason).unwrap_or(reason)
}

/// Why setup cannot turn the monitor on here and how to go on without it: `(Korean, English)`.
/// The preview and the real run both show exactly this.
pub(crate) fn setup_refusal(reason: &str) -> (String, String) {
    (
        format!("이 컴퓨터에서는 백그라운드 측정을 켤 수 없습니다(이유: {}). 답변 파일의 usage_monitor.midway.enabled를 false로 바꾸면 측정을 끄고 나머지 설정을 적용할 수 있습니다.", reason_in_korean(reason)),
        format!("Background measurement cannot be turned on here (reason: {reason}). Set usage_monitor.midway.enabled to false in the answers file to turn it off and apply the other settings."),
    )
}

/// The same computer when the settings asked for the monitor before: the apply goes on and the
/// monitor stays off. `(Korean, English)`.
pub(crate) fn setup_left_off(reason: &str) -> (String, String) {
    (
        format!("이 컴퓨터에서는 백그라운드 측정을 켤 수 없어(이유: {}) 꺼진 채로 두고 나머지 설정을 적용합니다.", reason_in_korean(reason)),
        format!("Background measurement cannot be turned on here (reason: {reason}), so it stays off and the other settings are applied."),
    )
}

/// The Korean text of a refusal, or `None` for a text this table does not know.
pub(crate) fn korean(message: &str) -> Option<String> {
    if let Some(reason) = message.strip_prefix(SETUP_UNAVAILABLE) {
        return Some(setup_refusal(reason).0);
    }
    if let Some(reason) = message.strip_prefix(ENABLE_UNAVAILABLE) {
        return Some(format!(
            "이 컴퓨터에서는 백그라운드 측정을 켤 수 없습니다(이유: {}).",
            reason_in_korean(reason)
        ));
    }
    if let Some(seconds) = message
        .strip_prefix(STILL_BUSY)
        .and_then(|rest| rest.split_once(' '))
        .map(|(seconds, _)| seconds)
    {
        return Some(format!("다른 Hive 명령이 {seconds}초가 지나도록 사용량 모니터를 바꾸고 있습니다. 이 명령은 끝나지 않았으니 다시 실행해 주세요."));
    }
    let sentence = |text: &str| {
        SENTENCES
            .iter()
            .find(|(english, _)| english.contains(&text))
            .map(|(_, korean)| (*korean).to_owned())
    };
    sentence(message)
        .or_else(|| {
            let (cause, operation) = message.rsplit_once(" during ")?;
            let (_, step) = OPERATIONS.iter().find(|(name, _)| *name == operation)?;
            Some(format!("{} (단계: {step})", sentence(cause)?))
        })
        .or_else(|| reason_ko(message).map(str::to_owned))
}

/// The refusal as this command's user reads it.
pub(crate) fn shown(message: &str) -> String {
    in_language(message, crate::human_output::language())
}

pub(crate) fn in_language(message: &str, language: InterfaceLanguage) -> String {
    (language == InterfaceLanguage::Ko)
        .then(|| korean(message))
        .flatten()
        .unwrap_or_else(|| message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The literal first argument of every error constructor in the product part of `source`.
    fn refusals(source: &str) -> Vec<String> {
        let source = source.replace("\r\n", "\n");
        let product = source
            .find("mod tests {")
            .map_or(source.as_str(), |end| &source[..end]);
        let mut found = Vec::new();
        for constructor in [
            "error(",
            "failure(",
            "::Input(",
            "::Conflict(",
            "::Safety(",
            "::Verification(",
            "::Unsupported(",
            "::Internal(",
        ] {
            for (at, _) in product.match_indices(constructor) {
                let Some(text) = product[at + constructor.len()..]
                    .trim_start()
                    .strip_prefix('"')
                    .and_then(|rest| rest.split_once('"'))
                    .map(|(text, _)| text)
                else {
                    continue;
                };
                if !text.starts_with("fixture") {
                    found.push(text.to_owned());
                }
            }
        }
        found
    }

    #[test]
    fn every_refusal_of_every_operating_system_has_a_korean_text() {
        let mut checked = 0;
        for (name, source) in [
            ("usage_monitor.rs", include_str!("../usage_monitor.rs")),
            ("activation.rs", include_str!("activation.rs")),
            ("journal.rs", include_str!("activation/journal.rs")),
            ("runner.rs", include_str!("activation/runner.rs")),
            ("platform.rs", include_str!("platform.rs")),
            ("os.rs", include_str!("os.rs")),
            ("launchd.rs", include_str!("os/launchd.rs")),
            ("systemd.rs", include_str!("os/systemd.rs")),
            ("process.rs", include_str!("os/process.rs")),
            ("preferences.rs", include_str!("preferences.rs")),
            ("readiness.rs", include_str!("readiness.rs")),
            ("transition.rs", include_str!("transition.rs")),
            ("upgrade.rs", include_str!("upgrade.rs")),
            (
                "monitor_start.rs",
                include_str!("../user_setup/setup_engine/monitor_start.rs"),
            ),
        ] {
            for text in refusals(source) {
                let korean = korean(&text);
                assert!(
                    korean
                        .as_deref()
                        .is_some_and(crate::human_output::has_hangul),
                    "{name}: no Korean text for {text:?}"
                );
                checked += 1;
            }
        }
        assert!(checked > 120, "the scan found only {checked} refusals");
    }

    #[test]
    fn unavailable_computers_name_the_same_reason_in_the_chosen_language() {
        for reason in [
            launchd::NO_SESSION,
            launchd::NO_LAUNCHCTL,
            systemd::NO_SESSION,
            systemd::NO_SYSTEMCTL,
            UNKNOWN_USER,
        ] {
            let ko = reason_ko(reason).expect(reason);
            let enable = format!("{ENABLE_UNAVAILABLE}{reason}");
            assert!(in_language(&enable, InterfaceLanguage::Ko).contains(ko));
            assert_eq!(in_language(&enable, InterfaceLanguage::En), enable);
            let (setup_ko, setup_en) = setup_refusal(reason);
            assert!(setup_ko.contains(ko) && setup_en.contains(reason));
            assert_eq!(
                korean(&format!("{SETUP_UNAVAILABLE}{reason}")),
                Some(setup_ko)
            );
        }
    }

    #[test]
    fn a_failed_adapter_step_and_a_busy_monitor_are_localized() {
        assert_eq!(
            korean("systemd did not enable the monitor unit during register").as_deref(),
            Some("systemd가 모니터 자동 시작을 켜지 못했습니다. (단계: 등록)")
        );
        assert!(korean(&format!("{STILL_BUSY}60 seconds; run it again"))
            .unwrap()
            .contains("60초"));
        assert_eq!(korean("an unknown text"), None);
        assert_eq!(
            in_language("an unknown text", InterfaceLanguage::Ko),
            "an unknown text"
        );
    }
}
