//! The one-time notice where Hive cannot measure usage at all (OV170-240 A5).
//!
//! The Hive plugin measures by itself in the terminal and the desktop app, and the status line is
//! the older way. Only where neither can give a value does Hive have nothing to judge, so the
//! user hears that once at setup and once at first use. Without clear evidence nothing is said:
//! an unknown Claude Code version or a session that has not answered yet is no evidence.
//!
//! Automatic work never waits for a measurement (OV170-329): without a usable value it starts with
//! the "usage unconfirmed" label, whatever the reason and the app. The worker limit, the disk floor
//! and every measured value past a line keep holding. The evidence above only decides whether the
//! notice may say that this screen cannot measure.
use super::{ActionResult, AutoView};
use crate::run::FileSnapshot;
use crate::usage_tools::{judge_stored, korean, load_config, now, parse_tool, reading};
use crate::user_setup::{SelectedHost, UserSetupConfig};
use hive_core::host_requirements::{minimum, Host, HostFeature, HostVersion, Surface};
use serde_json::json;
use std::path::{Path, PathBuf};

/// A reading this recent proves that some screen of this user measures.
const RECENT_SECONDS: u64 = 24 * 60 * 60;
/// The first terminal Claude Code whose plugins can measure (OV170-245).
const FIRST_MEASURING_VERSION: HostVersion = minimum(
    Host::Claude,
    Surface::Terminal,
    HostFeature::UsageMeasurement,
);

/// Why nothing can be measured.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Cause {
    /// `disableAllHooks` stops plugin code and the status line together.
    HooksDisabled,
    /// Claude Code is older than the first measuring version and has no Hive status line. The
    /// host version notice (`crate::host_update`) says this one, so no second notice does.
    OldVersion,
    /// This session ran a shell command and neither source had sent a value.
    NothingArrived,
    /// Codex or Antigravity gave Hive no current value.
    NoHostValue,
    /// A Claude session has no usable value now, and nothing proves that none can come.
    NoCurrentValue,
}

impl Cause {
    const fn as_str(self) -> &'static str {
        match self {
            Self::HooksDisabled => "hooks-disabled",
            Self::OldVersion => "old-version",
            Self::NothingArrived => "nothing-arrived",
            Self::NoHostValue => "no-host-value",
            Self::NoCurrentValue => "no-current-value",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [
            Self::HooksDisabled,
            Self::OldVersion,
            Self::NothingArrived,
            Self::NoHostValue,
            Self::NoCurrentValue,
        ]
        .into_iter()
        .find(|cause| cause.as_str() == value)
    }
}

/// Names only what the evidence showed; `None` where another notice already says it, or where the
/// label alone says enough.
fn text(cause: Cause, korean: bool) -> Option<String> {
    let (reason, line) = if korean {
        (
            match cause {
                Cause::HooksDisabled => "Claude 설정 `disableAllHooks`가 플러그인과 상태 줄을 모두 막음. 재려면 그 설정을 끔",
                Cause::OldVersion | Cause::NoCurrentValue => return None,
                Cause::NothingArrived => "이 세션에는 플러그인도 상태 줄도 사용량을 보내지 않음",
                Cause::NoHostValue => "이 앱에서 지금 사용량 값을 받지 못함",
            },
            "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음",
        )
    } else {
        (
            match cause {
                Cause::HooksDisabled => "the Claude setting `disableAllHooks` blocks both the plugin and the status line; turn it off to measure",
                Cause::OldVersion | Cause::NoCurrentValue => return None,
                Cause::NothingArrived => "neither the plugin nor the status line sent usage for this session",
                Cause::NoHostValue => "this app gave no current usage value",
            },
            "Usage cannot be measured on this screen, so automatic work is not stopped",
        )
    };
    Some(format!("{line} ({reason})."))
}

/// The setup where the notice can matter: the usage monitor on, `tool` selected and no
/// recent reading from any screen.
fn relevant(user_root: &Path, tool: SelectedHost) -> Option<UserSetupConfig> {
    let config = load_config(user_root)?;
    let measured = reading::read(user_root, tool.as_str())
        .is_some_and(|reading| !reading.limits.is_empty() && reading.age(now()) <= RECENT_SECONDS);
    (config.usage_monitor.enabled && config.selected_hosts.contains(&tool) && !measured)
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

pub(super) fn add(result: &mut ActionResult, line: &str) {
    result.message = format!("{}\n{line}", result.message);
    result.data.get_or_insert_with(|| json!({}))["unmeasured_notice"] = json!(line);
}

/// After a finished setup that covers usage: say it once when this computer clearly cannot
/// measure Claude usage.
pub(crate) fn after_setup(user_root: &Path, result: &mut ActionResult) {
    if result.exit_code != 0 {
        return;
    }
    if let Some(line) = setup_notice(user_root) {
        add(result, &line);
    }
}

fn setup_notice(user_root: &Path) -> Option<String> {
    if shown(user_root, "setup") {
        return None;
    }
    let config = relevant(user_root, SelectedHost::Claude)?;
    let line = text(setup_cause(user_root, || None)?, korean(&config))?;
    claim(user_root, "setup").then_some(line)
}

/// Why this computer's settings or terminal Claude Code cannot measure.
fn setup_cause(user_root: &Path, version: impl FnOnce() -> Option<String>) -> Option<Cause> {
    let settings = crate::user_setup::claude_measurement_settings(user_root)?;
    if settings.hooks_disabled {
        Some(Cause::HooksDisabled)
    } else if !settings.status_line_connected
        && version()
            .and_then(|version| crate::user_install::parse_three_part_version(&version).ok())
            .is_some_and(|version| version < FIRST_MEASURING_VERSION)
    {
        Some(Cause::OldVersion)
    } else {
        None
    }
}

/// The Claude Code shell that runs this command, from Claude Code's own variables.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ClaudeShell {
    /// Absent in versions that do not name the session.
    pub(crate) session: Option<String>,
    /// The desktop app, whose agents can relay usage with `get_usage`.
    pub(crate) desktop: bool,
}

fn calling_shell() -> Option<ClaudeShell> {
    #[cfg(test)]
    if let Some(shell) = TEST_SHELL.with_borrow(|shells| shells.last().cloned()) {
        return shell;
    }
    std::env::var_os("CLAUDECODE")?;
    Some(ClaudeShell {
        session: std::env::var("CLAUDE_CODE_SESSION_ID").ok(),
        desktop: std::env::var("CLAUDE_CODE_ENTRYPOINT")
            .is_ok_and(|entry| entry.starts_with("claude-desktop")),
    })
}

/// The Claude Code session that runs this command, when its shell names one.
pub(crate) fn calling_claude_session() -> Option<String> {
    calling_shell()?.session
}

/// Whether the agent of this shell has the desktop app's `get_usage` tool, so a relay can be
/// suggested to it.
pub(crate) fn can_relay() -> bool {
    in_claude_desktop_app()
}

/// Whether this command runs in a session of the Claude desktop app.
pub(crate) fn in_claude_desktop_app() -> bool {
    calling_shell().is_some_and(|shell| shell.desktop)
}

/// Evidence that neither source can measure `session_id`. The plugin sends a reading right before
/// each shell command, so a command from this very session without one shows that neither source
/// works here. A version that does not name the session is judged by the settings and its version.
fn evidence(user_root: Option<&Path>, session_id: &str) -> Option<Cause> {
    let shell = calling_shell().filter(|shell| !shell.desktop)?;
    if let Some(session) = shell.session {
        return (session == session_id).then_some(Cause::NothingArrived);
    }
    let user_root = user_root?;
    relevant(user_root, SelectedHost::Claude)?;
    setup_cause(user_root, || {
        crate::user_install::inspect_setup_host(SelectedHost::Claude).1
    })
}

/// Give automatic work its usual worker limit when `result` has no usable measurement: missing,
/// old, damaged or another session's (OV170-329). Only an account without any limit is left out;
/// the structural exception answers for it. Every screen of one account shares its limits, so a
/// Claude reading of any screen past the user's line still holds automatic work back until that
/// limit resets.
pub(super) fn open_slots(
    user_root: Option<&Path>,
    session_id: &str,
    view: &AutoView,
    result: &mut ActionResult,
) {
    let Some(data) = result.data.as_mut() else {
        return;
    };
    let Some(tool) = data["host_scope"].as_str().and_then(parse_tool) else {
        return;
    };
    let unknown = data["auto"]["unknown"]["cause"].as_str();
    if unknown.is_none()
        || unknown == Some(NO_TARGET)
        || data["observation_cause"].as_str() == Some(NO_TARGET)
    {
        return;
    }
    let cause = match tool {
        SelectedHost::Claude => evidence(user_root, session_id).unwrap_or(Cause::NoCurrentValue),
        SelectedHost::Codex | SelectedHost::Antigravity => Cause::NoHostValue,
    };
    let past_line = root_or_default(user_root).and_then(|user_root| {
        judge_stored(
            &load_config(&user_root)?,
            tool,
            holding(&user_root, tool, now()).as_ref(),
            view,
            now(),
        )
        .filter(|decision| decision.block.is_some())
    });
    let auto = &mut data["auto"];
    if let Some(decision) = past_line {
        auto["block"] = json!(decision.block);
        auto["reason_code"] = json!(decision.reason_code);
        return;
    }
    auto["allowed_slots"] = auto["effective"]["max_slots"].clone();
    auto["task_size"] = json!("normal");
    auto["reason_code"] = json!("hive.usage-observation-warning");
    auto["unmeasurable"] = json!(cause.as_str());
}

/// The user-level reading that can still hold work back. Only a Claude crossing is known to last
/// until the reset (OV170-240).
fn holding(user_root: &Path, tool: SelectedHost, now: u64) -> Option<reading::ToolReading> {
    reading::read(user_root, tool.as_str())
        .filter(|reading| tool == SelectedHost::Claude || !reading.stale(now))
}

/// Every limit of that reading past the line of `view`, with its reset.
pub(super) fn crossed_limits(
    user_root: &Path,
    host: &str,
    view: &AutoView,
    now: u64,
) -> Vec<(reading::Limit, u64)> {
    let Some((config, tool)) = load_config(user_root).zip(parse_tool(host)) else {
        return Vec::new();
    };
    let Some(stored) = holding(user_root, tool, now) else {
        return Vec::new();
    };
    reading::Limit::ALL
        .into_iter()
        .filter_map(|limit| {
            let mut alone = stored.clone();
            alone.limits.retain(|name, _| name == limit.as_str());
            judge_stored(&config, tool, Some(&alone), view, now)?.block?;
            Some((limit, stored.limit(limit)?.resets_at_unix_seconds))
        })
        .collect()
}

/// The cause of an account that has no limit to measure.
const NO_TARGET: &str = "no-measurement-target";

fn root_or_default(user_root: Option<&Path>) -> Option<PathBuf> {
    user_root
        .map(Path::to_path_buf)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
}

fn cause_of(result: &ActionResult) -> Option<Cause> {
    Cause::parse(result.data.as_ref()?["auto"]["unmeasurable"].as_str()?)
}

fn tool_of(result: &ActionResult) -> Option<SelectedHost> {
    parse_tool(result.data.as_ref()?["host_scope"].as_str()?)
}

/// Each app says it once.
fn first_use_marker(tool: SelectedHost) -> &'static str {
    match tool {
        SelectedHost::Claude => "first-use",
        SelectedHost::Codex => "first-use-codex",
        SelectedHost::Antigravity => "first-use-antigravity",
    }
}

/// Whether [`open_slots`] let automatic work go on without a usable measurement.
pub(super) fn unmeasurable(result: &ActionResult) -> bool {
    cause_of(result).is_some()
}

/// Whether the user's setup asks for Korean.
pub(crate) fn speaks_korean(user_root: Option<&Path>) -> bool {
    root_or_default(user_root)
        .and_then(|root| load_config(&root))
        .is_some_and(|config| korean(&config))
}

/// The words every report of such work shows.
pub(super) fn label(user_root: Option<&Path>) -> &'static str {
    super::exception::report_label(if speaks_korean(user_root) { "ko" } else { "en" })
}

/// The one notice for automatic work that starts without a measurement; `None` once shown.
pub(super) fn start_notice(user_root: Option<&Path>, result: &ActionResult) -> Option<String> {
    let cause = cause_of(result)?;
    let user_root = root_or_default(user_root)?;
    let kind = first_use_marker(tool_of(result)?);
    if shown(&user_root, kind) {
        return None;
    }
    let line = text(cause, korean(&load_config(&user_root)?))?;
    claim(&user_root, kind).then_some(line)
}

/// After a direct `hive usage check` where nothing can measure. A recent reading from another
/// screen keeps this quiet; the notice then comes with the first automatic start.
pub(super) fn first_use(user_root: Option<&Path>, result: &mut ActionResult) {
    let relevant = tool_of(result)
        .zip(user_root)
        .and_then(|(tool, user_root)| relevant(user_root, tool));
    if relevant.is_none() {
        return;
    }
    if let Some(line) = start_notice(user_root, result) {
        add(result, &line);
    }
}

#[cfg(test)]
thread_local! {
    /// The last entry replaces what the environment says on this test thread.
    static TEST_SHELL: std::cell::RefCell<Vec<Option<ClaudeShell>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Run `work` as if called from `shell`.
#[cfg(test)]
pub(crate) fn from_shell<T>(shell: Option<ClaudeShell>, work: impl FnOnce() -> T) -> T {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_SHELL.with_borrow_mut(Vec::pop);
        }
    }
    TEST_SHELL.with_borrow_mut(|shells| shells.push(shell));
    let _restore = Restore;
    work()
}

#[cfg(test)]
#[path = "unmeasured_tests.rs"]
mod tests;
