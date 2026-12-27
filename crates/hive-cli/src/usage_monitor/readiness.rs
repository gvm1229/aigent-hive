//! What stops the monitor from being turned on right now (OV170-397).
//!
//! `enable` refuses with these answers and the preview shows the same ones, so a person is
//! never asked to approve a fingerprint that `enable` would turn down. Everything here only
//! reads.
use super::{
    activation::{Binding, Record},
    error, os, preferences, refusal, require_supported_os, upgrade, AdapterError, PinnedTarget,
};
use crate::user_setup::InterfaceLanguage;

const USAGE_SETUP: &str = "hive setup --scope user --section usage";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Refusal {
    UnsupportedSystem,
    /// Nothing on this computer can keep the monitor running.
    NoAutostart(&'static str),
    /// The needed settings that are off, by their key.
    SettingsOff(Vec<&'static str>),
    /// No installed host app has this program's version.
    VersionDiffers,
    /// An earlier activation stopped halfway and only its own fingerprint continues it.
    Unfinished,
    AlreadyOn,
}

pub(super) fn autostart(autostart: &os::Autostart) -> Option<Refusal> {
    if require_supported_os().is_err() {
        return Some(Refusal::UnsupportedSystem);
    }
    autostart.reason.map(Refusal::NoAutostart)
}

pub(super) fn installation(root: &PinnedTarget) -> Result<Option<Refusal>, AdapterError> {
    let off = preferences::switched_off(root)?;
    if !off.is_empty() {
        return Ok(Some(Refusal::SettingsOff(off)));
    }
    // Any installed host counts: the monitor also watches the values Claude Code and
    // Antigravity hand over, so it does not need Codex (OV170-232).
    Ok(upgrade::require_matching_installation(root)
        .is_err()
        .then_some(Refusal::VersionDiffers))
}

pub(super) fn earlier_activation(saved: Option<&Record>, approval: &str) -> Option<Refusal> {
    saved
        .filter(|record| record.approval != approval && record.unfinished())
        .map(|_| Refusal::Unfinished)
}

pub(super) fn selection(binding: &Binding) -> Option<Refusal> {
    binding.previous.enabled.then_some(Refusal::AlreadyOn)
}

impl Refusal {
    /// The refusal `enable` ends with. The English texts are stable: `refusal.rs` maps them.
    pub(super) fn error(&self) -> AdapterError {
        match self {
            Self::UnsupportedSystem => AdapterError::Unsupported(
                "the usage monitor supports Windows, macOS and Linux only".into(),
            ),
            Self::NoAutostart(reason) => {
                AdapterError::Unsupported(format!("{}{reason}", refusal::ENABLE_UNAVAILABLE))
            }
            Self::SettingsOff(_) => {
                error("turn on the usage monitor and the background measurement in setup first")
            }
            Self::VersionDiffers => {
                error("a Hive host installation of this version is required for monitor activation")
            }
            Self::Unfinished => error("another monitor activation is incomplete; resume its recorded preview or keep it disabled"),
            Self::AlreadyOn => error("monitor already enabled"),
        }
    }

    pub(super) const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedSystem | Self::NoAutostart(_) => {
                "hive.usage-monitor-autostart-unavailable"
            }
            Self::SettingsOff(_) => "hive.usage-monitor-settings-off",
            Self::VersionDiffers => "hive.usage-monitor-version-differs",
            Self::Unfinished => "hive.usage-monitor-activation-unfinished",
            Self::AlreadyOn => "hive.usage-monitor-already-on",
        }
    }

    pub(super) const fn next_action(&self) -> &'static str {
        match self {
            Self::UnsupportedSystem | Self::NoAutostart(_) | Self::SettingsOff(_) => USAGE_SETUP,
            Self::VersionDiffers => "hive update",
            Self::Unfinished => "hive usage monitor disable",
            Self::AlreadyOn => "hive usage monitor status",
        }
    }

    /// The reason and the next step, for the person who asked for the preview.
    pub(super) fn message(&self, language: InterfaceLanguage) -> String {
        let ko = language == InterfaceLanguage::Ko;
        let version = env!("CARGO_PKG_VERSION");
        match self {
            Self::UnsupportedSystem if ko => "이 운영체제에서는 백그라운드 측정을 켤 수 없습니다. 설정에서 백그라운드 측정을 꺼 주세요.".into(),
            Self::UnsupportedSystem => "Background measurement cannot be turned on with this operating system. Turn it off in setup.".into(),
            Self::NoAutostart(reason) if ko => format!("이 컴퓨터에서는 백그라운드 측정을 켤 수 없습니다(이유: {}). 이 컴퓨터에 직접 로그인한 화면에서 다시 확인하거나 설정에서 백그라운드 측정을 꺼 주세요.", refusal::reason_in_korean(reason)),
            Self::NoAutostart(reason) => format!("Background measurement cannot be turned on here (reason: {reason}). Check again while signed in at this computer, or turn background measurement off in setup."),
            Self::SettingsOff(off) => settings_off(off, ko),
            Self::VersionDiffers if ko => format!("지금은 백그라운드 측정을 켤 수 없습니다. 이 명령과 같은 버전({version})의 Hive가 설치된 앱이 없습니다. 먼저 Hive 업데이트를 마쳐 주세요."),
            Self::VersionDiffers => format!("Background measurement cannot be turned on yet. No app has the same Hive version as this command ({version}). Finish the Hive update first."),
            Self::Unfinished if ko => "지금은 백그라운드 측정을 새로 켤 수 없습니다. 전에 시작한 켜기가 끝나지 않았습니다. 그때 승인한 지문으로 이어서 켜거나, 측정을 끈 뒤 미리 보기를 새로 받아 주세요.".into(),
            Self::Unfinished => "Background measurement cannot be turned on anew. An earlier activation did not finish. Continue it with the fingerprint approved then, or turn the measurement off and get a new preview.".into(),
            Self::AlreadyOn if ko => "백그라운드 측정이 이미 켜져 있어 다시 켤 필요가 없습니다. 지금 상태를 확인해 주세요.".into(),
            Self::AlreadyOn => "Background measurement is already turned on, so there is nothing to approve. Check its current state.".into(),
        }
    }
}

/// Names each switched-off setting (OV170-382).
fn settings_off(off: &[&str], ko: bool) -> String {
    let names = off
        .iter()
        .map(|key| {
            let name = match (*key == preferences::MONITOR, ko) {
                (true, true) => "사용량 모니터",
                (true, false) => "Usage monitor",
                (false, true) => "백그라운드 측정",
                (false, false) => "Background measurement",
            };
            format!("{name}({key})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    if ko {
        format!(
            "지금은 백그라운드 측정을 켤 수 없습니다. 먼저 설정에서 꺼진 항목을 켜 주세요: {names}"
        )
    } else {
        format!("Background measurement cannot be turned on yet. First turn on in setup: {names}")
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        activation::{activate_fixture, fixture, stop_before_registration},
        run_preview, transition, write, Configuration, CONFIG,
    };
    use super::*;
    use crate::ActionResult;
    use serde_json::json;
    use std::time::Duration;

    const LANGUAGES: [InterfaceLanguage; 2] = [InterfaceLanguage::Ko, InterfaceLanguage::En];

    fn available() -> os::Autostart {
        os::Autostart {
            kind: os::Kind::current(),
            available: true,
            reason: None,
        }
    }

    /// The preview says why, in the chosen language, and offers nothing to approve.
    fn assert_refused(result: &ActionResult, refusal: &Refusal, language: InterfaceLanguage) {
        assert_eq!((result.status, result.exit_code), ("success", 0));
        assert_eq!(result.code, refusal.code());
        assert_eq!(result.next_action.as_deref(), Some(refusal.next_action()));
        assert_eq!(result.message, refusal.message(language));
        assert_eq!(
            crate::human_output::has_hangul(&result.message),
            language == InterfaceLanguage::Ko
        );
        let data = result.data.as_ref().unwrap();
        assert!(data.get("preview_digest").is_none(), "{data}");
        assert_eq!(data["enable_refusal"], refusal.error().message());
    }

    #[test]
    fn a_computer_without_autostart_gets_the_reason_instead_of_a_fingerprint() {
        let (_temp, root, _) = fixture();
        for reason in [os::launchd::NO_SESSION, os::systemd::NO_SYSTEMCTL] {
            let none = os::Autostart {
                available: false,
                reason: Some(reason),
                ..available()
            };
            for language in LANGUAGES {
                let result = run_preview(&root, &none, language).unwrap();
                assert_refused(&result, &Refusal::NoAutostart(reason), language);
                assert_eq!(
                    result.message.contains(reason),
                    language == InterfaceLanguage::En
                );
            }
        }
    }

    #[test]
    fn a_monitor_that_is_on_gets_no_new_fingerprint_and_the_same_refusal() {
        let (_temp, root, approval) = fixture();
        activate_fixture(&root, &approval).unwrap();
        for language in LANGUAGES {
            let result = run_preview(&root, &available(), language).unwrap();
            assert_refused(&result, &Refusal::AlreadyOn, language);
        }
        // `enable` turns the current fingerprint down with the same answer.
        let current = super::super::preview(root.requested_path()).unwrap();
        let refused =
            super::super::enable(&root, current["preview_digest"].as_str().unwrap()).unwrap_err();
        assert_eq!(refused.message(), Refusal::AlreadyOn.error().message());
    }

    #[test]
    fn another_installed_version_gets_the_update_instead_of_a_fingerprint() {
        let (temp, root, approval) = fixture();
        let manifest = temp.path().join(".hive/install/codex.json");
        for installed in [Some(json!({"product_version":"0.0.1"})), None] {
            match installed {
                Some(value) => std::fs::write(&manifest, value.to_string()).unwrap(),
                None => std::fs::remove_file(&manifest).unwrap(),
            }
            for language in LANGUAGES {
                let result = run_preview(&root, &available(), language).unwrap();
                assert_refused(&result, &Refusal::VersionDiffers, language);
            }
            let refused = super::super::enable(&root, &approval).unwrap_err();
            assert_eq!(refused.message(), Refusal::VersionDiffers.error().message());
        }
    }

    #[test]
    fn an_unfinished_activation_is_not_called_already_on_and_disable_clears_it() {
        let (_temp, root, approval) = fixture();
        stop_before_registration(&root, &approval);
        let saved: Configuration = super::super::load(&root, CONFIG).unwrap().unwrap();
        assert!(saved.enabled);
        for language in LANGUAGES {
            let result = run_preview(&root, &available(), language).unwrap();
            assert_refused(&result, &Refusal::Unfinished, language);
        }
        transition::disable(
            &root,
            |request, _| match request["operation"].as_str().unwrap() {
                "inspect-task" => Ok(json!({"present":false,"owned":true})),
                _ => Ok(json!({"removed":true})),
            },
            Duration::ZERO,
        )
        .unwrap();
        let result = run_preview(&root, &available(), InterfaceLanguage::En).unwrap();
        assert_eq!(result.code, "hive.usage-monitor-complete");
    }

    #[test]
    fn a_monitor_that_can_be_turned_on_keeps_its_fingerprint() {
        let (_temp, root, approval) = fixture();
        let result = run_preview(&root, &available(), InterfaceLanguage::Ko).unwrap();
        assert_eq!(result.code, "hive.usage-monitor-complete");
        assert_eq!(result.next_action, None);
        let data = result.data.unwrap();
        assert_eq!(data["preview_digest"], approval.as_str());
        assert!(data.get("enable_refusal").is_none());
        // A monitor that was turned off can be approved again.
        let mut off = super::super::configuration(root.requested_path()).unwrap();
        off.enabled = false;
        write(&root, CONFIG, &off).unwrap();
        let result = run_preview(&root, &available(), InterfaceLanguage::Ko).unwrap();
        assert!(result.data.unwrap()["preview_digest"].is_string());
    }
}
