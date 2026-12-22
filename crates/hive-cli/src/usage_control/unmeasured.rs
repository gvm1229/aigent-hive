//! The one-time notice where Hive cannot measure Claude usage at all (OV170-240 A5).
//!
//! The Hive plugin measures by itself in the terminal and the desktop app, and the status line is
//! the older way. Only where neither can give a value does `auto` have nothing to stop on, so the
//! user hears that once at setup and once at first use. Without clear evidence nothing is said:
//! an unknown Claude Code version or a session that has not answered yet is no evidence.
use super::ActionResult;
use crate::run::FileSnapshot;
use crate::usage_guard_tools::{korean, load_config, now, reading};
use crate::user_setup::{ModeSource, SelectedHost, UserSetupConfig};
use hive_core::usage_guard::auto::GuardMode;
use serde_json::json;
use std::path::{Path, PathBuf};

/// A reading this recent proves that some screen of this user measures.
const RECENT_SECONDS: u64 = 24 * 60 * 60;
/// The first terminal Claude Code whose plugins can measure (OV170-245).
const FIRST_MEASURING_VERSION: (u64, u64, u64) = (2, 1, 287);

/// Why nothing can be measured.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Cause {
    /// `disableAllHooks` stops plugin code and the status line together.
    HooksDisabled,
    /// Claude Code is older than the first measuring version and has no Hive status line.
    OldVersion,
    /// This session ran a shell command and neither source had sent a value.
    NothingArrived,
}

/// `text` names only what the evidence showed.
fn text(cause: Cause, korean: bool) -> String {
    let (reason, line, slots) = if korean {
        (
            match cause {
                Cause::HooksDisabled => "Claude 설정 `disableAllHooks`가 플러그인과 상태 줄을 모두 막음. 재려면 그 설정을 끔",
                Cause::OldVersion => "터미널 Claude Code가 2.1.287보다 오래됨. 재려면 `claude update`",
                Cause::NothingArrived => "이 세션에는 플러그인도 상태 줄도 사용량을 보내지 않음",
            },
            "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음",
            "작업자 세션 자리를 예약할 때는 사용량 확인을 따로 요구할 수 있음",
        )
    } else {
        (
            match cause {
                Cause::HooksDisabled => "the Claude setting `disableAllHooks` blocks both the plugin and the status line; turn it off to measure",
                Cause::OldVersion => "the terminal Claude Code is older than 2.1.287; run `claude update` to measure",
                Cause::NothingArrived => "neither the plugin nor the status line sent usage for this session",
            },
            "Usage cannot be measured on this screen, so automatic work is not stopped",
            "Reserving a worker session slot may still ask for a measurement",
        )
    };
    format!("{line} ({reason}). {slots}.")
}

/// The setup where the notice can matter: protection on, Claude selected, `auto` chosen, and no
/// recent reading from any screen.
fn relevant(user_root: &Path) -> Option<UserSetupConfig> {
    let config = load_config(user_root)?;
    let (mode, source) = config.usage_guard.effective_mode("claude");
    let measured = reading::read(user_root, "claude")
        .is_some_and(|reading| !reading.limits.is_empty() && reading.age(now()) <= RECENT_SECONDS);
    (config.usage_guard.enabled
        && config.selected_hosts.contains(&SelectedHost::Claude)
        && mode == GuardMode::Auto
        && source != ModeSource::PendingQuestion
        && !measured)
        .then_some(config)
}

fn marker(kind: &str) -> PathBuf {
    PathBuf::from(format!(
        ".hive/runtime/usage-notices/unmeasured-{kind}.json"
    ))
}

fn shown(user_root: &Path, kind: &str) -> bool {
    user_root.join(marker(kind)).exists()
}

/// `true` for the one caller that may show the notice. An unwritable marker shows nothing, so
/// the notice can never repeat.
fn claim(user_root: &Path, kind: &str) -> bool {
    let Some(root) = reading::open_root(user_root) else {
        return false;
    };
    let path = marker(kind);
    root.snapshot_bounded(&path, 4096).is_ok_and(|snapshot| {
        matches!(snapshot, FileSnapshot::Missing)
            && root
                .publish_runtime(&path, &snapshot, b"{\"schema_version\":1}\n")
                .unwrap_or(false)
    })
}

fn add(result: &mut ActionResult, line: &str) {
    result.message = format!("{}\n{line}", result.message);
    result.data.get_or_insert_with(|| json!({}))["unmeasured_notice"] = json!(line);
}

/// After a finished setup that covers usage: say it once when this computer clearly cannot
/// measure Claude usage.
pub(crate) fn after_setup(user_root: &Path, result: &mut ActionResult) {
    if result.exit_code != 0 {
        return;
    }
    if let Some(line) = setup_notice(user_root, || {
        crate::user_install::inspect_setup_host(SelectedHost::Claude).1
    }) {
        add(result, &line);
    }
}

fn setup_notice(user_root: &Path, version: impl FnOnce() -> Option<String>) -> Option<String> {
    if shown(user_root, "setup") {
        return None;
    }
    let config = relevant(user_root)?;
    let settings = crate::user_setup::claude_measurement_settings(user_root)?;
    let cause = if settings.hooks_disabled {
        Cause::HooksDisabled
    } else if !settings.status_line_connected
        && version()
            .and_then(|version| crate::user_install::parse_three_part_version(&version).ok())
            .is_some_and(|version| version < FIRST_MEASURING_VERSION)
    {
        Cause::OldVersion
    } else {
        return None;
    };
    claim(user_root, "setup").then(|| text(cause, korean(&config)))
}

/// The Claude session whose shell runs this command, from Claude Code's own variables.
pub(super) fn calling_session() -> Option<String> {
    std::env::var_os("CLAUDECODE")?;
    std::env::var("CLAUDE_CODE_SESSION_ID").ok()
}

/// After a direct `hive usage enforce` without a measurement. The plugin sends a reading right
/// before each shell command, so a command from this very session without one shows that neither
/// source works here.
pub(super) fn first_use(
    user_root: Option<&Path>,
    session_id: &str,
    calling_session: Option<&str>,
    result: &mut ActionResult,
) {
    let Some(user_root) = user_root else {
        return;
    };
    let nothing_arrived = result.code == "hive.usage-observation-warning"
        && result.data.as_ref().is_some_and(|data| {
            data["host_scope"] == "claude"
                && matches!(
                    data["observation_cause"].as_str(),
                    Some("no-measurement" | "relay-required")
                )
        });
    if !nothing_arrived || calling_session != Some(session_id) || shown(user_root, "first-use") {
        return;
    }
    let Some(config) = relevant(user_root) else {
        return;
    };
    if claim(user_root, "first-use") {
        add(result, &text(Cause::NothingArrived, korean(&config)));
    }
}

#[cfg(test)]
#[path = "unmeasured_tests.rs"]
mod tests;
