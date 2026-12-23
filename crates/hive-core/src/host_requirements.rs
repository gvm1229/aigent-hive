//! The one table of host program versions Hive features depend on (OV170-248).
//!
//! Every minimum or maximum host version lives here; a feature that needs one registers its row
//! first, and other code reads it from this table. `tests/conformance/contracts/
//! test_host_requirements.py` rejects a version limit written anywhere else. A row without
//! `minimum` is `unverified`: nothing proves the first working version, so it is listed but
//! never raises a notice.

/// `major.minor.patch`.
pub type HostVersion = (u64, u64, u64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Host {
    Codex,
    Claude,
    Antigravity,
}

impl Host {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Claude, Self::Antigravity];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }

    /// The program name people see.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity CLI",
        }
    }

    /// The executable and the fixed argument of the host's own update command.
    #[must_use]
    pub const fn update_command(self) -> (&'static str, &'static str) {
        match self {
            Self::Codex => ("codex", "update"),
            Self::Claude => ("claude", "update"),
            Self::Antigravity => ("agy", "update"),
        }
    }
}

/// Where the host runs. Each has its own copy and version of the host program.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Surface {
    Terminal,
    Desktop,
    Ide,
}

impl Surface {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Desktop => "desktop",
            Self::Ide => "ide",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostFeature {
    /// Hive connects to the host at all: the installer refuses anything older.
    Install,
    UsageMeasurement,
    /// Only accounts behind a gateway have one, and Hive cannot tell them from the outside.
    SpendLimit,
    PluginNotices,
    CustomAgents,
    SessionHooks,
}

impl HostFeature {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::UsageMeasurement => "usage-measurement",
            Self::SpendLimit => "spend-limit",
            Self::PluginNotices => "plugin-notices",
            Self::CustomAgents => "custom-agents",
            Self::SessionHooks => "session-hooks",
        }
    }

    #[must_use]
    pub const fn label(self, korean: bool) -> &'static str {
        match (self, korean) {
            (Self::Install, true) => "Hive 연결",
            (Self::Install, false) => "the Hive connection",
            (Self::UsageMeasurement, true) => "사용량 자동 측정",
            (Self::UsageMeasurement, false) => "automatic usage measurement",
            (Self::SpendLimit, true) => "지출 한도 측정(게이트웨이 계정만)",
            (Self::SpendLimit, false) => "spend limit measurement (gateway accounts only)",
            (Self::PluginNotices, true) => "Hive 알림 상자",
            (Self::PluginNotices, false) => "Hive notice boxes",
            (Self::CustomAgents, true) => "사용자 정의 에이전트",
            (Self::CustomAgents, false) => "custom agents",
            (Self::SessionHooks, true) => "새 세션 시작 안내",
            (Self::SessionHooks, false) => "session start notices",
        }
    }
}

/// One feature on one surface of one host.
#[derive(Clone, Copy, Debug)]
pub struct HostRequirement {
    pub host: Host,
    pub surface: Surface,
    pub feature: HostFeature,
    /// The first version that works; `None` while no evidence names one.
    pub minimum: Option<HostVersion>,
    /// What is missing below `minimum`.
    pub effect_ko: &'static str,
    pub effect_en: &'static str,
    pub evidence: &'static str,
}

impl HostRequirement {
    #[must_use]
    pub const fn effect(&self, korean: bool) -> &'static str {
        if korean {
            self.effect_ko
        } else {
            self.effect_en
        }
    }
}

const NOT_CONNECTED: (&str, &str) = (
    "Hive 플러그인을 설치하거나 갱신할 수 없음",
    "Hive cannot install or refresh its plugin",
);
const NOT_MEASURED: (&str, &str) = (
    "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음",
    "usage cannot be measured there, so automatic work is not stopped",
);
const NO_AGENTS: (&str, &str) = (
    "Hive가 만든 사용자 정의 에이전트를 쓸 수 없음",
    "custom agents made by Hive cannot run",
);
const NO_BOXES: (&str, &str) = (
    "하위 기능 알림이 상자로 보이지 않음",
    "sub-function notices are not shown as boxes",
);

const fn row(
    host: Host,
    surface: Surface,
    feature: HostFeature,
    minimum: Option<HostVersion>,
    effect: (&'static str, &'static str),
    evidence: &'static str,
) -> HostRequirement {
    HostRequirement {
        host,
        surface,
        feature,
        minimum,
        effect_ko: effect.0,
        effect_en: effect.1,
        evidence,
    }
}

const CLAUDE_MODS: &str =
    "docs/research/overhaul/OV170-245.md: plugin modules are on by default from this version";
const IDE_VERSION: &str = "docs/research/overhaul/OV170-248.md: no official way to read it";

#[rustfmt::skip]
pub const HOST_REQUIREMENTS: &[HostRequirement] = &[
    row(Host::Codex, Surface::Terminal, HostFeature::Install, Some((0, 145, 0)), NOT_CONNECTED,
        "installer contract since 0.11.0 (docs/research/host-contract-matrix-0.11.0.md)"),
    row(Host::Codex, Surface::Terminal, HostFeature::UsageMeasurement, Some((0, 145, 0)), NOT_MEASURED,
        "docs/research/codex-app-server-usage-sensor.md"),
    row(Host::Codex, Surface::Terminal, HostFeature::CustomAgents, Some((0, 147, 0)), NO_AGENTS,
        "custom agent contract (crates/hive-core/src/custom_agent.rs)"),
    row(Host::Codex, Surface::Terminal, HostFeature::SessionHooks, None,
        ("Hive 안내가 새 세션에 보이지 않을 수 있음", "Hive notices may not show in a new session"),
        "seen working on 0.174; no document names the first version"),
    row(Host::Codex, Surface::Ide, HostFeature::UsageMeasurement, None, NOT_MEASURED, IDE_VERSION),
    row(Host::Claude, Surface::Terminal, HostFeature::Install, Some((2, 1, 0)), NOT_CONNECTED,
        "installer contract since 0.11.0 (docs/research/host-contract-matrix-0.11.0.md)"),
    row(Host::Claude, Surface::Terminal, HostFeature::UsageMeasurement, Some((2, 1, 287)), NOT_MEASURED,
        CLAUDE_MODS),
    row(Host::Claude, Surface::Terminal, HostFeature::PluginNotices, Some((2, 1, 287)), NO_BOXES,
        CLAUDE_MODS),
    row(Host::Claude, Surface::Terminal, HostFeature::SpendLimit, Some((2, 1, 251)),
        ("지출 한도를 잴 수 없음", "the spend limit cannot be measured"),
        "status line field `spend_limit` (OV170-177)"),
    row(Host::Claude, Surface::Terminal, HostFeature::CustomAgents, Some((2, 1, 163)), NO_AGENTS,
        "custom agent contract (crates/hive-core/src/custom_agent.rs)"),
    row(Host::Claude, Surface::Desktop, HostFeature::UsageMeasurement, Some((2, 1, 286)), NOT_MEASURED,
        CLAUDE_MODS),
    row(Host::Claude, Surface::Desktop, HostFeature::PluginNotices, Some((2, 1, 286)), NO_BOXES,
        CLAUDE_MODS),
    row(Host::Claude, Surface::Ide, HostFeature::UsageMeasurement, None, NOT_MEASURED, IDE_VERSION),
    row(Host::Antigravity, Surface::Terminal, HostFeature::Install, Some((1, 1, 7)), NOT_CONNECTED,
        "installer contract (docs/research/user-plugin-host-surfaces.md)"),
    row(Host::Antigravity, Surface::Terminal, HostFeature::UsageMeasurement, Some((1, 1, 18)), NOT_MEASURED,
        "docs/research/antigravity-native-usage-sensor.md"),
    row(Host::Antigravity, Surface::Terminal, HostFeature::SessionHooks, None,
        ("Hive 안내가 새 세션에 보이지 않을 수 있음", "Hive notices may not show in a new session"),
        "changelog 1.2.3 repairs plugin hook discovery without naming the broken versions"),
    row(Host::Antigravity, Surface::Ide, HostFeature::UsageMeasurement, None, NOT_MEASURED, IDE_VERSION),
];

/// The first version of `host` this Hive has not been checked with.
#[must_use]
pub const fn ceiling(host: Host) -> HostVersion {
    match host {
        Host::Codex => (1, 0, 0),
        Host::Claude | Host::Antigravity => (3, 0, 0),
    }
}

/// The versions the installer accepts, as recorded in ownership manifests.
#[must_use]
pub const fn install_range(host: Host) -> &'static str {
    match host {
        Host::Codex => ">=0.145.0 <1.0.0",
        Host::Claude => ">=2.1.0 <3.0.0",
        // agy 1.x and 2.x keep the `plugin` subcommands and `plugin list` JSON schema.
        Host::Antigravity => ">=1.1.7 <3.0.0",
    }
}

/// The Antigravity versions whose status line reports usage.
pub const ANTIGRAVITY_USAGE_RANGE: &str = ">=1.1.18 <3.0.0";

/// The registered minimum of a feature.
///
/// # Panics
/// When the table has no verified row; a constant that reads it then fails to compile.
#[must_use]
pub const fn minimum(host: Host, surface: Surface, feature: HostFeature) -> HostVersion {
    let mut index = 0;
    while index < HOST_REQUIREMENTS.len() {
        let row = &HOST_REQUIREMENTS[index];
        if row.host as u8 == host as u8
            && row.surface as u8 == surface as u8
            && row.feature as u8 == feature as u8
        {
            if let Some(version) = row.minimum {
                return version;
            }
        }
        index += 1;
    }
    panic!("the feature has no verified minimum version in HOST_REQUIREMENTS")
}

#[must_use]
pub fn version_text(version: HostVersion) -> String {
    format!("{}.{}.{}", version.0, version.1, version.2)
}

/// Whether Hive may offer to run the host's own update command. `Ok` needs a run in a throwaway
/// environment that proves the command ends without input, replaces the right copy and survives
/// a running session (plan item OV170-248, "구현 전 확인"). Until then only the command is named.
///
/// # Errors
/// The reason the offer stays off.
pub const fn offers_update(host: Host) -> Result<(), &'static str> {
    match host {
        Host::Codex => Err("`codex update` was not run in a throwaway environment; its source runs the detected package manager and may restart the background server"),
        Host::Claude => Err("`claude update` was not run in a throwaway environment; WinGet installs can fail while a session holds the program file"),
        Host::Antigravity => Err("`agy update` was not run in a throwaway environment; its help names no option for running without input"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_ranges_say_what_the_table_says() {
        for host in Host::ALL {
            assert_eq!(
                install_range(host),
                format!(
                    ">={} <{}",
                    version_text(minimum(host, Surface::Terminal, HostFeature::Install)),
                    version_text(ceiling(host))
                )
            );
        }
        assert_eq!(
            ANTIGRAVITY_USAGE_RANGE,
            format!(
                ">={} <{}",
                version_text(minimum(
                    Host::Antigravity,
                    Surface::Terminal,
                    HostFeature::UsageMeasurement
                )),
                version_text(ceiling(Host::Antigravity))
            )
        );
    }

    #[test]
    fn every_row_is_unique_and_explained() {
        for (index, row) in HOST_REQUIREMENTS.iter().enumerate() {
            for text in [row.effect_ko, row.effect_en, row.evidence] {
                assert_ne!(text, "", "{row:?}");
            }
            assert!(!HOST_REQUIREMENTS[..index].iter().any(|other| {
                (other.host, other.surface) == (row.host, row.surface)
                    && other.feature == row.feature
            }));
            if let Some(version) = row.minimum {
                assert!(version < ceiling(row.host));
            }
        }
    }
}
