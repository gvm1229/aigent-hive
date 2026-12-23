//! One Discord notice per tool per floor crossing (OV170-053 fix 3).
//!
//! Each tool has an "armed" flag in `.hive/runtime/usage-guard/tools/notices.json`. A reading at
//! or below a floor while armed sends one notice and disarms the tool. A later reading with every
//! guarded, reported limit above its floor (the usage reset) arms it again. Unknown readings
//! change nothing. The claim is written before the send, so two writers never both send.
use super::reading::{self, ToolReading};
use super::{
    effective_limits, evaluate, korean, load_config, tool_name, Crossing, EffectiveLimits, Verdict,
    DESKTOP_STOP_ENABLE, DESKTOP_STOP_WARNING_EN, DESKTOP_STOP_WARNING_KO,
};
use crate::discord::NotificationOutcome;
use crate::user_setup::{SelectedHost, UserSetupConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_STATE_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolNoticeState {
    pub(super) armed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) crossed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) limits: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) outcome: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NoticeState {
    pub(super) schema_version: u32,
    #[serde(default)]
    pub(super) tools: BTreeMap<String, ToolNoticeState>,
}

/// Update one tool's flag for `verdict`. Returns the crossings to announce, if a notice is due.
pub(super) fn observe(
    state: &mut NoticeState,
    tool: SelectedHost,
    verdict: &Verdict,
    now: u64,
) -> Option<Vec<Crossing>> {
    state.schema_version = 1;
    let entry = state
        .tools
        .entry(tool.as_str().to_owned())
        .or_insert(ToolNoticeState {
            armed: true,
            ..ToolNoticeState::default()
        });
    match verdict {
        Verdict::Below(crossings) if entry.armed => {
            entry.armed = false;
            entry.crossed_at = Some(now);
            entry.limits = crossings
                .iter()
                .map(|crossing| crossing.limit.as_str().to_owned())
                .collect();
            entry.outcome = None;
            Some(crossings.clone())
        }
        Verdict::Above => {
            entry.armed = true;
            None
        }
        _ => None,
    }
}

/// What the guard does for this tool, in one notice line.
fn mode_line(tool: SelectedHost, limits: &EffectiveLimits, stop: bool, korean: bool) -> String {
    match (tool, stop, korean) {
        (_, false, true) => "방식: 알림만(사용량 보호의 하한 차단이 꺼져 있음)".to_owned(),
        (_, false, false) => "Mode: notice only (the floor check is off)".to_owned(),
        (SelectedHost::Claude, true, true) => {
            "방식: 자동 중단. Hive 훅이 Claude Code CLI와 데스크톱 Code 탭의 다음 도구 호출·입력을 막음".to_owned()
        }
        (SelectedHost::Claude, true, false) => {
            "Mode: auto-stop. Hive hooks block the next tool call or prompt in Claude Code CLI and the desktop Code tab".to_owned()
        }
        (SelectedHost::Antigravity, true, true) => {
            "방식: Antigravity CLI는 Hive 훅을 등록했으면 자동 중단. IDE·앱은 알림만(실제 PC 확인 전)".to_owned()
        }
        (SelectedHost::Antigravity, true, false) => {
            "Mode: Antigravity CLI auto-stops when the Hive hook is registered. IDE and app: notice only (not yet proven on a real PC)".to_owned()
        }
        (SelectedHost::Codex, true, true) if limits.desktop_stop => format!(
            "방식: Hive가 시작한 작업은 turn/interrupt로, Codex Desktop 작업은 codex-ipc로 중단 요청({DESKTOP_STOP_WARNING_KO})"
        ),
        (SelectedHost::Codex, true, false) if limits.desktop_stop => format!(
            "Mode: Hive-started turns stop by turn/interrupt; Codex Desktop work by codex-ipc ({DESKTOP_STOP_WARNING_EN})"
        ),
        (SelectedHost::Codex, true, true) => format!(
            "방식: Hive가 시작한 작업만 turn/interrupt로 중단. Codex Desktop은 알림만. 켜기: `{DESKTOP_STOP_ENABLE}`({DESKTOP_STOP_WARNING_KO})"
        ),
        (SelectedHost::Codex, true, false) => format!(
            "Mode: only Hive-started turns stop by turn/interrupt. Codex Desktop is notice only. Enable: `{DESKTOP_STOP_ENABLE}` ({DESKTOP_STOP_WARNING_EN})"
        ),
    }
}

/// The Discord text of one crossing notice. Bounded, non-secret fields only.
pub(super) fn content(
    tool: SelectedHost,
    crossings: &[Crossing],
    limits: &EffectiveLimits,
    stop: bool,
    reading: &ToolReading,
    now: u64,
    korean: bool,
) -> String {
    let name = tool_name(tool);
    let mut lines = vec![if korean {
        "🛑 **Aigent Hive 사용량 보호**".to_owned()
    } else {
        "🛑 **Aigent Hive usage guard**".to_owned()
    }];
    lines.push(if korean {
        format!("{name}이(가) 설정한 사용량 하한에 도달했습니다.")
    } else {
        format!("{name} reached a usage floor you set.")
    });
    for crossing in crossings {
        lines.push(if korean {
            format!(
                "{name} {}: 남은 사용량 {:.0}% · 설정한 하한 {}%",
                crossing.limit.label(true),
                crossing.remaining_percent,
                crossing.floor
            )
        } else {
            format!(
                "{name} {}: {:.0}% left · floor {}%",
                crossing.limit.label(false),
                crossing.remaining_percent,
                crossing.floor
            )
        });
    }
    lines.push(mode_line(tool, limits, stop, korean));
    let minutes = reading.age(now) / 60;
    lines.push(if korean {
        format!("기록: {}, {minutes}분 전", reading.source)
    } else {
        format!("Reading: {}, {minutes} min old", reading.source)
    });
    let first = crossings
        .first()
        .map_or("weekly", |crossing| crossing.limit.as_str());
    lines.push(if korean {
        format!("하한 변경: `hive usage-guard set --tool {} --limit {first} --threshold <0..99>`. 사용량이 하한 위로 회복되면 다음 도달 때 다시 알림", tool.as_str())
    } else {
        format!("Change the floor: `hive usage-guard set --tool {} --limit {first} --threshold <0..99>`. After usage recovers above the floor, the next crossing sends a new notice", tool.as_str())
    });
    lines.join("\n")
}

fn state_path() -> PathBuf {
    PathBuf::from(".hive/runtime/usage-guard/tools/notices.json")
}

/// Claim a notice in the state file. `None` when no notice is due or the state is unreadable.
fn claim(
    user_root: &Path,
    tool: SelectedHost,
    verdict: &Verdict,
    now: u64,
) -> Option<Vec<Crossing>> {
    let root = reading::open_root(user_root)?;
    let path = state_path();
    for _ in 0..3 {
        let snapshot = root.snapshot_bounded(&path, MAX_STATE_BYTES).ok()?;
        let mut state = match snapshot.bytes() {
            Some(bytes) => serde_json::from_slice::<NoticeState>(bytes).ok()?,
            None => NoticeState::default(),
        };
        let before = state.clone();
        let due = observe(&mut state, tool, verdict, now);
        if state == before {
            return due;
        }
        let mut bytes = serde_json::to_vec(&state).ok()?;
        bytes.push(b'\n');
        match root.publish_runtime(&path, &snapshot, &bytes) {
            Ok(_) => return due,
            Err(crate::run::AdapterError::Conflict(_)) => {}
            Err(_) => return None,
        }
    }
    None
}

fn record_outcome(user_root: &Path, tool: SelectedHost, outcome: NotificationOutcome) {
    let Some(root) = reading::open_root(user_root) else {
        return;
    };
    let path = state_path();
    let Ok(snapshot) = root.snapshot_bounded(&path, MAX_STATE_BYTES) else {
        return;
    };
    let Some(mut state) = snapshot
        .bytes()
        .and_then(|bytes| serde_json::from_slice::<NoticeState>(bytes).ok())
    else {
        return;
    };
    if let Some(entry) = state.tools.get_mut(tool.as_str()) {
        entry.outcome = Some(outcome.as_str().to_owned());
    }
    if let Ok(mut bytes) = serde_json::to_vec(&state) {
        bytes.push(b'\n');
        let _ = root.publish_runtime(&path, &snapshot, &bytes);
    }
}

/// Store a reading, then send the tool's crossing notice when one is due. `send` gets the
/// Discord switch, the usage-guard channel and the text.
pub(crate) fn record_with<S>(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
    send: S,
) -> Option<NotificationOutcome>
where
    S: FnOnce(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let config = load_config(user_root)?;
    let tool = super::parse_tool(&stored.tool)?;
    if !config.selected_hosts.contains(&tool) {
        return None;
    }
    let _ = reading::write(user_root, stored);
    notify_from_config(&config, user_root, tool, stored, now, send)
}

fn notify_from_config<S>(
    config: &UserSetupConfig,
    user_root: &Path,
    tool: SelectedHost,
    stored: &ToolReading,
    now: u64,
    send: S,
) -> Option<NotificationOutcome>
where
    S: FnOnce(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let guard = &config.usage_guard;
    if !guard.projection_enabled() {
        return None;
    }
    let limits = effective_limits(guard, tool);
    let verdict = evaluate(&limits, Some(stored), now);
    let crossings = claim(user_root, tool, &verdict, now)?;
    let text = content(
        tool,
        &crossings,
        &limits,
        super::floor_stop_enabled(guard, tool),
        stored,
        now,
        korean(config),
    );
    let outcome = send(
        guard.discord.enabled,
        guard
            .discord
            .channel_for(crate::user_setup::DiscordCategory::UsageGuard),
        &text,
    );
    record_outcome(user_root, tool, outcome);
    Some(outcome)
}

/// Judge a value that is already stored, without writing it again (OV170-251). It shares the
/// notice record with [`record_with`], so one crossing sends one notice.
pub(crate) fn notify_stored_with<S>(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
    send: S,
) -> Option<NotificationOutcome>
where
    S: FnOnce(bool, Option<&str>, &str) -> NotificationOutcome,
{
    let config = load_config(user_root)?;
    let tool = super::parse_tool(&stored.tool)?;
    if !config.selected_hosts.contains(&tool) {
        return None;
    }
    notify_from_config(&config, user_root, tool, stored, now, send)
}

/// The monitor's production path for a stored value.
pub(crate) fn notify_stored(
    user_root: &Path,
    stored: &ToolReading,
    now: u64,
) -> Option<NotificationOutcome> {
    if crate::display_options::quiet() {
        return None;
    }
    notify_stored_with(user_root, stored, now, production_send)
}

/// Production path: store the reading and send through the one Hive Discord bot.
pub(crate) fn record_reading_and_notify(user_root: &Path, stored: &ToolReading) {
    if crate::display_options::quiet() {
        let _ = load_config(user_root)
            .filter(|config| {
                super::parse_tool(&stored.tool)
                    .is_some_and(|tool| config.selected_hosts.contains(&tool))
            })
            .map(|_| reading::write(user_root, stored));
        return;
    }
    let _ = record_with(user_root, stored, super::now(), production_send);
}

/// The one Hive bot. Unit tests never reach the network, whatever the environment holds.
#[cfg(not(test))]
fn production_send(enabled: bool, channel: Option<&str>, text: &str) -> NotificationOutcome {
    crate::discord::notify_content(enabled, channel, text)
}

#[cfg(test)]
fn production_send(enabled: bool, channel: Option<&str>, text: &str) -> NotificationOutcome {
    crate::discord::notify_content_with(enabled, channel, text, |_| None, |_| Err(()))
}
