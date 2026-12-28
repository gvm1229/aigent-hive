//! Watch the usage values Claude Code and Antigravity already handed to Hive (OV170-251).
//!
//! The monitor measures Codex itself. For the other tools it only supervises the last value in
//! `.hive/runtime/usage-readings/tools/<tool>.json`: it never contacts a provider, starts a host
//! program or opens a login file. A value older than 15 minutes is shown, never announced.
//! What the monitor cannot do for a tool is said with its reason in `hive usage monitor status`.
use super::{now, POLL_SECONDS};
use crate::discord::NotificationOutcome;
use crate::usage_tools::{
    self as tools,
    reading::{self, Limit, ToolReading},
    Verdict,
};
use crate::user_setup::SelectedHost;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

/// Stored values change only while a host runs, so a slow pace is enough.
const WATCH_SECONDS: u64 = 60;
/// Tools the monitor cannot measure itself.
const STORED: [SelectedHost; 2] = [SelectedHost::Claude, SelectedHost::Antigravity];

/// Watches until dropped, whether or not the Codex app runs, on its own thread so a slow
/// Discord delivery never delays the heartbeat.
pub(super) struct Watch {
    _stop: mpsc::Sender<()>,
}

pub(super) fn watch(user_root: &Path) -> Watch {
    let (stop, stopped) = mpsc::channel::<()>();
    let user_root: PathBuf = user_root.to_path_buf();
    thread::spawn(move || loop {
        // Notices an app's hook could not send, such as one without the bot token (OV170-445).
        tools::send_pending(&user_root, now());
        check(&user_root, now(), tools::notify_stored);
        tools::notify_passed_resets(&user_root, now());
        match stopped.recv_timeout(Duration::from_secs(WATCH_SECONDS)) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    });
    Watch { _stop: stop }
}

/// Give every current stored value to the notice code the host hooks use. They share one
/// notice record, so a crossing is announced once whoever sees it first.
fn check(
    user_root: &Path,
    at: u64,
    mut notify: impl FnMut(&Path, &ToolReading, u64) -> Option<NotificationOutcome>,
) {
    for tool in STORED {
        if let Some(value) =
            reading::read(user_root, tool.as_str()).filter(|value| !value.stale(at))
        {
            let _ = notify(user_root, &value, at);
        }
    }
}

/// What the monitor cannot do for a tool, and why: `(code, Korean, English)`.
const fn limitation(tool: SelectedHost) -> Option<(&'static str, &'static str, &'static str)> {
    match tool {
        SelectedHost::Codex => None,
        SelectedHost::Claude => Some((
            "claude-login-not-used",
            "Claude Code 세션이 없는 동안에는 새 값을 잴 수 없음. 이유: 재려면 Claude 구독 로그인이 필요한데, Hive는 그 로그인을 Anthropic 앱 밖에서 쓰지 않음",
            "No new value while no Claude Code session runs. Reason: measuring would need the Claude subscription login, and Hive never uses it outside Anthropic's own apps",
        )),
        SelectedHost::Antigravity => Some((
            "antigravity-not-started-by-hive",
            "Antigravity CLI 세션이 없는 동안에는 새 값을 잴 수 없음. 이유: Hive는 `agy`를 자동으로 실행하지 않고, `agy usage --json`의 답에는 계정과 대화 번호가 없음. Antigravity IDE는 값을 넘겨주지 않음",
            "No new value while no Antigravity CLI session runs. Reason: Hive never starts `agy` by itself, and `agy usage --json` names no account or conversation. The Antigravity IDE hands over no value",
        )),
    }
}

/// When the monitor measures Codex on this operating system: `(code, Korean, English)`.
/// Codex is the one tool it measures itself, through the `codex` command of the saved `PATH`.
const fn codex_condition() -> (&'static str, &'static str, &'static str) {
    if cfg!(windows) {
        (
            "codex-desktop-app-running",
            "이 사용자의 Codex 데스크톱 앱이 실행 중일 때만 측정. 앱 없이 쓰는 Codex CLI 세션은 측정하지 않음. 이유: Windows에서는 설치된 데스크톱 앱 패키지로 사용 여부를 판단",
            "Measured only while this user's Codex desktop app runs; a Codex CLI session without the app is not measured. Reason: on Windows the installed desktop app package shows whether Codex is in use",
        )
    } else {
        (
            "codex-process-running",
            "이 사용자의 `codex` 프로그램(CLI 또는 Codex 데스크톱 앱)이 실행 중일 때만 측정. 실행 중인 프로그램이 없으면 대기. 이유: macOS·Linux에서는 실행 중인 프로세스로 사용 여부를 판단",
            "Measured only while a `codex` program of this user (the CLI or the Codex desktop app) runs; otherwise the monitor waits. Reason: on macOS and Linux the running processes show whether Codex is in use",
        )
    }
}

/// Every tool's last value as the monitor sees it, for `hive usage monitor status`.
pub(super) fn report(user_root: &Path) -> Value {
    report_at(user_root, now())
}

fn report_at(user_root: &Path, at: u64) -> Value {
    let Some(config) = tools::load_config(user_root) else {
        return json!([]);
    };
    let korean = tools::korean(&config);
    json!(tools::TOOLS
        .into_iter()
        .map(|tool| {
            let selected = config.selected_hosts.contains(&tool);
            let floors = tools::effective_limits(&config.usage_monitor, tool);
            let value = reading::read(user_root, tool.as_str());
            let state = state(selected, value.as_ref(), &floors, at);
            let limits: Vec<Value> = Limit::ALL
                .iter()
                .filter_map(|limit| {
                    let entry = value.as_ref()?.limit(*limit)?;
                    let resets_at = entry.resets_at_unix_seconds;
                    Some(json!({"limit":limit.as_str(),
                        "remaining_percent":entry.remaining_percent,
                        "floor_remaining_percent":floors.floor(*limit),
                        "resets_at":(resets_at != 0).then_some(resets_at),
                        "reset_passed":resets_at != 0 && resets_at <= at}))
                })
                .collect();
            let direct = tool == SelectedHost::Codex;
            json!({"tool":tool.as_str(),"selected":selected,
                "watch":if direct {"direct"} else {"last-received-value"},
                "check_seconds":if direct {POLL_SECONDS} else {WATCH_SECONDS},
                "state":state,"source":value.as_ref().map(|value| &value.source),
                "observed_at":value.as_ref().map(|value| value.observed_at_unix_seconds),
                "age_seconds":value.as_ref().map(|value| value.age(at)),
                "limits":limits,
                "limitation":limitation(tool).map(|(code, ko, en)|
                    json!({"code":code,"reason":if korean {ko} else {en}})),
                "measured_while":direct.then(|| {
                    let (code, ko, en) = codex_condition();
                    json!({"code":code,"reason":if korean {ko} else {en}})
                }),
                "summary":summary(tool, state, value.as_ref(), at, korean)})
        })
        .collect::<Vec<_>>())
}

fn state(
    selected: bool,
    value: Option<&ToolReading>,
    floors: &tools::EffectiveLimits,
    at: u64,
) -> &'static str {
    match value {
        _ if !selected => "not-selected",
        None => "no-value",
        Some(value) if value.stale(at) => "stale",
        Some(value) => match tools::evaluate(floors, Some(value), at) {
            Verdict::Below(_) => "below-floor",
            Verdict::Above => "above-floor",
            Verdict::Unknown(_) => "unknown",
        },
    }
}

/// One plain sentence per tool, in the user's language.
fn summary(
    tool: SelectedHost,
    state: &str,
    value: Option<&ToolReading>,
    at: u64,
    korean: bool,
) -> String {
    let name = tools::tool_name(tool);
    let Some(value) = value.filter(|_| state != "not-selected") else {
        return match (state, korean) {
            ("not-selected", true) => format!("{name}: 설정에서 고르지 않아 측정하지 않음"),
            ("not-selected", false) => format!("{name}: not watched; not selected in setup"),
            (_, true) => format!("{name}: 아직 받은 값 없음"),
            (_, false) => format!("{name}: no value received yet"),
        };
    };
    let mut parts = Vec::new();
    for limit in Limit::ALL {
        let Some(entry) = value.limit(limit) else {
            continue;
        };
        let (label, left) = (limit.label(korean), entry.remaining_percent);
        let passed = entry.resets_at_unix_seconds != 0 && entry.resets_at_unix_seconds <= at;
        parts.push(match (passed, korean) {
            (true, true) => {
                format!("{label} 초기화 시각이 지남(지난 값 {left:.0}%, 새 값은 다음 세션에서 받음)")
            }
            (true, false) => format!(
                "{label} reset time has passed (old value {left:.0}%; the next session brings a new one)"
            ),
            (false, true) => format!("{label} 남은 {left:.0}%"),
            (false, false) => format!("{label} {left:.0}% left"),
        });
    }
    let minutes = value.age(at) / 60;
    let age = match (state == "stale", korean) {
        (true, true) => format!("{minutes}분 전 값이라 알림에는 쓰지 않음"),
        (true, false) => format!("{minutes} min old, so not used for notices"),
        (false, true) => format!("{minutes}분 전 값"),
        (false, false) => format!("{minutes} min old"),
    };
    format!("{name}: {} ({age})", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const NOW: u64 = 2_000_000_000;

    fn user_root() -> tempfile::TempDir {
        let root = crate::test_tempdir();
        let path = root.path().join(reading::SETUP_PATH);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            "schema_version: 1\ninterface_language: ko\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\n  - claude\n  - antigravity\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {}\n  discord:\n    enabled: true\n    default_channel_id: '100000000000000001'\n    request_privacy: summary\n    message_fields:\n      - project\n",
        )
        .unwrap();
        root
    }

    fn value(tool: &str, age: u64, five_hour: f64, resets_at: u64) -> ToolReading {
        ToolReading::new(tool, "test-source", NOW - age)
            .with_limit(Limit::FiveHour, five_hour, resets_at)
            .with_limit(Limit::Weekly, 80.0, NOW + 86_400)
    }

    /// One monitor pass with a recording sender; returns the texts it would have sent.
    fn pass(root: &Path) -> Vec<String> {
        let sent = RefCell::new(Vec::new());
        check(root, NOW, |root, value, at| {
            tools::notify_stored_with(root, value, at, |_, _, text| {
                sent.borrow_mut().push(text.to_owned());
                NotificationOutcome::Sent
            })
        });
        sent.into_inner()
    }

    fn provider(root: &Path, tool: &str) -> Value {
        report_at(root, NOW)
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["tool"] == tool)
            .unwrap()
            .clone()
    }

    /// MS-1: no Codex state exists here at all, as when the Codex app never runs.
    #[test]
    fn a_stored_claude_or_antigravity_value_at_its_floor_sends_one_notice() {
        for (tool, name) in [("claude", "Claude"), ("antigravity", "Antigravity")] {
            let root = user_root();
            reading::write(root.path(), &value(tool, 60, 12.0, NOW + 3_600), NOW).unwrap();
            let sent = pass(root.path());
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert!(sent[0].contains(name), "{sent:?}");
            assert_eq!(provider(root.path(), tool)["state"], "below-floor");
            // The value on disk stays exactly as the host wrote it.
            assert_eq!(
                reading::read(root.path(), tool).unwrap(),
                value(tool, 60, 12.0, NOW + 3_600)
            );
        }
    }

    /// MS-2: whoever sees the crossing first announces it; the other stays quiet.
    #[test]
    fn the_hook_and_the_monitor_never_announce_the_same_crossing_twice() {
        let crossing = value("claude", 60, 12.0, NOW + 3_600);
        let hook = |root: &Path| {
            tools::record_with_for_test(root, &crossing, NOW, |_, _, _| NotificationOutcome::Sent)
        };
        let root = user_root();
        assert!(hook(root.path()).is_some());
        assert_eq!(pass(root.path()), Vec::<String>::new());
        let root = user_root();
        reading::write(root.path(), &crossing, NOW).unwrap();
        assert_eq!(pass(root.path()).len(), 1);
        assert!(hook(root.path()).is_none());
        assert_eq!(pass(root.path()), Vec::<String>::new());
    }

    /// MS-3: an old value is shown and never announced, even one below its floor.
    #[test]
    fn an_old_value_is_shown_but_never_announced() {
        let root = user_root();
        let age = reading::STALE_AFTER_SECONDS + 60;
        for tool in ["claude", "antigravity"] {
            reading::write(root.path(), &value(tool, age, 5.0, NOW + 3_600), NOW).unwrap();
        }
        assert_eq!(pass(root.path()), Vec::<String>::new());
        for tool in ["claude", "antigravity"] {
            let entry = provider(root.path(), tool);
            assert_eq!(entry["state"], "stale");
            assert_eq!(entry["age_seconds"], age);
            let text = entry["summary"].as_str().unwrap();
            assert!(text.contains("16분 전 값이라 알림에는 쓰지 않음"), "{text}");
        }
    }

    /// MS-4: a passed reset time is said, and the value from before it raises no notice.
    #[test]
    fn a_passed_reset_time_is_shown_and_its_old_value_raises_no_notice() {
        let root = user_root();
        reading::write(root.path(), &value("claude", 60, 5.0, NOW - 10), NOW).unwrap();
        assert_eq!(pass(root.path()), Vec::<String>::new());
        let entry = provider(root.path(), "claude");
        assert_eq!(entry["limits"][0]["reset_passed"], true);
        assert_eq!(entry["limits"][1]["reset_passed"], false);
        let text = entry["summary"].as_str().unwrap();
        assert!(text.contains("5시간 한도 초기화 시각이 지남"), "{text}");
    }

    /// MS-5: a tool without a value says why the monitor cannot measure it.
    #[test]
    fn a_tool_without_a_value_names_the_reason() {
        let root = user_root();
        for (tool, reason) in [("claude", "구독 로그인"), ("antigravity", "agy")] {
            let entry = provider(root.path(), tool);
            assert_eq!(entry["state"], "no-value");
            assert_eq!(entry["watch"], "last-received-value");
            assert!(entry["observed_at"].is_null());
            assert!(entry["limitation"]["reason"]
                .as_str()
                .unwrap()
                .contains(reason));
        }
        let codex = provider(root.path(), "codex");
        assert_eq!(codex["watch"], "direct");
        assert!(codex["limitation"].is_null());
        // Codex says when it is measured on this operating system; the other tools do not.
        let code = if cfg!(windows) {
            "codex-desktop-app-running"
        } else {
            "codex-process-running"
        };
        assert_eq!(codex["measured_while"]["code"], code);
        assert!(codex["measured_while"]["reason"]
            .as_str()
            .unwrap()
            .contains("이유"));
        for tool in ["claude", "antigravity"] {
            assert!(provider(root.path(), tool)["measured_while"].is_null());
        }
        // Without a global setup there is nothing to report and nothing is created.
        let empty = crate::test_tempdir();
        assert_eq!(report_at(empty.path(), NOW), json!([]));
        assert_eq!(pass(empty.path()), Vec::<String>::new());
        assert!(!empty.path().join(".hive").exists());
    }

    /// MS-6: login files are never needed or changed, and this module has no way to start a
    /// program or open a connection.
    #[test]
    fn watching_uses_no_login_file_program_or_connection() {
        let root = user_root();
        let login = root.path().join(".claude/.credentials.json");
        // A folder in place of the login file: any attempt to read it as a file fails.
        std::fs::create_dir_all(&login).unwrap();
        reading::write(root.path(), &value("claude", 60, 12.0, NOW + 3_600), NOW).unwrap();
        assert_eq!(pass(root.path()).len(), 1);
        assert_eq!(std::fs::read_dir(&login).unwrap().count(), 0);
        let source = include_str!("stored.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "Command",
            "platform::",
            "sensor::",
            "TcpStream",
            "http",
            "credentials",
            "std::fs",
        ] {
            assert!(!production.contains(forbidden), "{forbidden}");
        }
    }
}
