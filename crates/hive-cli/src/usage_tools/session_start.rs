//! The advice line of a session start (OV170-257). Every new session hears it; the same session
//! hears it again only when the judgment changed (OV170-318). What each session heard is kept in
//! `.hive/runtime/usage-readings/tools/recommendations.json`.
use super::{korean, load_config, reading, tool_name};
use crate::usage_monitor::session_choice::Choices;
use crate::user_setup::SelectedHost;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const STATE_PATH: &str = ".hive/runtime/usage-readings/tools/recommendations.json";
const MAX_STATE_BYTES: usize = 16 * 1024;
/// Sessions remembered; past this the oldest may hear the same advice once more.
const MAX_SESSIONS: usize = 64;

#[derive(Default, Deserialize, Serialize)]
struct Said {
    schema_version: u32,
    /// The judgment last said to each tool session.
    #[serde(default)]
    sessions: BTreeMap<String, String>,
}

/// One line for `tool`, or `None` without a current value or when this session already heard
/// this judgment. Without a session name the line is said. A judgment that cannot be recorded
/// is not said, so it never repeats at every start. The session's own choice to hear advice wins
/// over the setting for every session (OV170-403).
pub(crate) fn session_start_line(
    user_root: &Path,
    tool: SelectedHost,
    session: Option<&str>,
    now: u64,
) -> Option<String> {
    let mut config =
        load_config(user_root).filter(|config| config.selected_hosts.contains(&tool))?;
    config.usage_monitor.advice_enabled =
        Some(Choices::read(&config, user_root, session, now).advice);
    let korean = korean(&config);
    let advice = crate::usage_control::recommend_reading(
        &config.usage_monitor,
        tool,
        reading::read(user_root, tool.as_str()).as_ref(),
        now,
        korean,
    )?;
    if let Some(session) = session.filter(|session| !session.is_empty()) {
        record(user_root, tool, session, advice.state.as_str())?;
    }
    let (product, name) = (
        if korean {
            "Aigent Hive 사용량 모니터"
        } else {
            "Aigent Hive usage monitor"
        },
        tool_name(tool),
    );
    Some(format!("{product} · {name}: {}", advice.line()))
}

/// `Some` when this session had not heard `state` yet and that is now written down.
fn record(user_root: &Path, tool: SelectedHost, session: &str, state: &str) -> Option<()> {
    let root = reading::open_root(user_root)?;
    let path = Path::new(STATE_PATH);
    let snapshot = root.snapshot_bounded(path, MAX_STATE_BYTES).ok()?;
    let mut said = snapshot
        .bytes()
        .and_then(|bytes| serde_json::from_slice::<Said>(bytes).ok())
        .unwrap_or_default();
    let digest = hive_core::sha256_digest(session.as_bytes());
    let digest = digest.strip_prefix("sha256:").unwrap_or(&digest);
    let key = format!("{}/{}", tool.as_str(), digest.get(..16).unwrap_or(digest));
    if said.sessions.get(&key).map(String::as_str) == Some(state) {
        return None;
    }
    if said.sessions.len() >= MAX_SESSIONS {
        said.sessions.clear();
    }
    said.schema_version = 2;
    said.sessions.insert(key, state.to_owned());
    let mut bytes = serde_json::to_vec(&said).ok()?;
    bytes.push(b'\n');
    root.publish_runtime(path, &snapshot, &bytes).ok()?;
    Some(())
}
