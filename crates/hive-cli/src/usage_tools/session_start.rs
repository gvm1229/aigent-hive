//! The advice line of a session start (OV170-257). One tool's judgment is said again only when
//! it changed; the last one said is kept in `.hive/runtime/usage-readings/tools/recommendations.json`.
use super::{korean, load_config, reading, tool_name};
use crate::user_setup::SelectedHost;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const STATE_PATH: &str = ".hive/runtime/usage-readings/tools/recommendations.json";
const MAX_STATE_BYTES: usize = 4 * 1024;

#[derive(Default, Deserialize, Serialize)]
struct Said {
    schema_version: u32,
    /// The judgment last said for each tool.
    tools: BTreeMap<String, String>,
}

/// One line for `tool`, or `None` without a current value or when the judgment is the one last
/// said. A judgment that cannot be recorded is not said, so it never repeats at every start.
pub(crate) fn session_start_line(user_root: &Path, tool: SelectedHost, now: u64) -> Option<String> {
    let config = load_config(user_root).filter(|config| config.selected_hosts.contains(&tool))?;
    let korean = korean(&config);
    let advice = crate::usage_control::recommend_reading(
        &config.usage_monitor,
        tool,
        reading::read(user_root, tool.as_str()).as_ref(),
        now,
        korean,
    )?;
    let root = reading::open_root(user_root)?;
    let path = Path::new(STATE_PATH);
    let snapshot = root.snapshot_bounded(path, MAX_STATE_BYTES).ok()?;
    let mut said = snapshot
        .bytes()
        .and_then(|bytes| serde_json::from_slice::<Said>(bytes).ok())
        .unwrap_or_default();
    let state = advice.state.as_str().to_owned();
    if said.tools.get(tool.as_str()) == Some(&state) {
        return None;
    }
    said.schema_version = 1;
    said.tools.insert(tool.as_str().to_owned(), state);
    let mut bytes = serde_json::to_vec(&said).ok()?;
    bytes.push(b'\n');
    root.publish_runtime(path, &snapshot, &bytes).ok()?;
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
