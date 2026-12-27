//! OV170-402: Codex runs a plugin's hooks only while the user's approval matches the plugin.
//!
//! The approval covers every file of the plugin, so each Hive update ends it: Codex then skips
//! Hive's session notices, automatic handoff and wrap-up reminder (OV170-441) and says nothing outside its own hook screens.
//! Hive asks Codex for the state (`hooks/list` of `codex app-server`) and tells the user where to
//! approve. The approval is the user's decision: Hive never writes it, never bypasses it and
//! never asks an agent to give it. A state Codex does not tell counts as unknown, not as approved.

use crate::usage::SensorError;
use crate::usage_tools::{korean, load_config};
use crate::user_setup::SelectedHost;
use hive_core::sha256_digest;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PLUGIN: &str = "aigent-hive@aigent-hive";
/// Codex reads every plugin's files for its answer; a slow one must not hold up an update.
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Trust {
    /// Codex has no active Hive hook: not installed there, or turned off by the user.
    Absent,
    Trusted,
    /// Codex waits for the user. `digest` changes with the content the user is asked about.
    Held {
        hooks: usize,
        digest: String,
    },
    Unknown,
}

impl Trust {
    /// What the user reads; `None` when there is nothing to do.
    pub(crate) fn line(&self, korean: bool) -> Option<String> {
        match (self, korean) {
            (Self::Absent | Self::Trusted, _) => None,
            (Self::Held { hooks, .. }, true) => Some(format!("Aigent Hive: Codex가 Hive의 자동 알림, 자동 인계, 마무리 알림(훅 {hooks}개)를 멈춰 두고 사용자의 허락을 기다립니다. Hive 파일이 바뀔 때마다 Codex가 다시 묻기 때문이며, 허락 전에는 Codex에서 세 기능이 작동하지 않습니다. 허락은 사용자만 할 수 있습니다. 터미널: `codex`를 열고 `/hooks`에서 `aigent-hive` 훅을 읽어 본 뒤 `t` 키. 앱: 입력창의 `Review hooks` 또는 `Settings > Hooks`")),
            (Self::Held { hooks, .. }, false) => Some(format!("Aigent Hive: Codex holds back Hive's automatic notices, handoff and wrap-up reminder ({hooks} hooks) until you approve them. Codex asks again whenever Hive's files change; until then none of them works in Codex. Only you can approve. Terminal: open `codex`, enter `/hooks`, read the `aigent-hive` hooks and press `t`. App: `Review hooks` in the composer, or `Settings > Hooks`")),
            (Self::Unknown, true) => Some("Aigent Hive: Codex가 Hive의 자동 알림을 실행하는지 확인하지 못했습니다. Codex 터미널의 `/hooks`나 앱의 `Settings > Hooks`에서 `aigent-hive` 훅이 허락을 기다리는지 볼 수 있습니다".to_owned()),
            (Self::Unknown, false) => Some("Aigent Hive: could not check whether Codex runs Hive's automatic notices. See `/hooks` in the Codex terminal or `Settings > Hooks` in the app for `aigent-hive` hooks that wait for approval".to_owned()),
        }
    }

    pub(crate) fn report(&self) -> Value {
        match self {
            Self::Absent => json!({"state": "absent"}),
            Self::Trusted => json!({"state": "trusted"}),
            Self::Held { hooks, .. } => json!({"state": "awaiting-user-approval", "hooks": hooks}),
            Self::Unknown => json!({"state": "unknown"}),
        }
    }

    /// One notice per content the user is asked about; an unknown state once per Hive version.
    fn key(&self) -> Option<String> {
        match self {
            Self::Absent | Self::Trusted => None,
            Self::Held { digest, .. } => Some(format!("codex-hooks/{digest}")),
            Self::Unknown => Some(format!(
                "codex-hooks/unknown/{}",
                env!("HIVE_PACKAGE_VERSION")
            )),
        }
    }
}

/// Whether a notice line is one of this module; no other host notice names this command.
pub(crate) fn is_notice(line: &str) -> bool {
    line.contains("`/hooks`")
}

/// The state behind one `hooks/list` answer.
fn judge(answer: Result<Value, SensorError>) -> Trust {
    let Ok(answer) = answer else {
        return Trust::Unknown;
    };
    let Some(entries) = answer["data"].as_array() else {
        return Trust::Unknown;
    };
    let hooks = entries
        .iter()
        .filter_map(|entry| entry["hooks"].as_array())
        .flatten()
        .filter(|hook| hook["pluginId"] == PLUGIN)
        .collect::<Vec<_>>();
    if hooks.is_empty() {
        // Codex drops a hook it cannot check from the list and leaves only a message.
        let trouble = entries
            .iter()
            .flat_map(|entry| [&entry["warnings"], &entry["errors"]])
            .any(|messages| messages.to_string().contains("aigent-hive"));
        return if trouble {
            Trust::Unknown
        } else {
            Trust::Absent
        };
    }
    let active = hooks
        .into_iter()
        .filter(|hook| hook["enabled"] != false)
        .collect::<Vec<_>>();
    if active.is_empty() {
        return Trust::Absent;
    }
    let held = active
        .iter()
        .filter(|hook| hook["trustStatus"] == "untrusted" || hook["trustStatus"] == "modified")
        .map(|hook| format!("{}={}", hook["key"], hook["currentHash"]))
        .collect::<Vec<_>>();
    if !held.is_empty() {
        return Trust::Held {
            hooks: held.len(),
            digest: sha256_digest(held.join("\n").as_bytes()),
        };
    }
    if active
        .iter()
        .all(|hook| hook["trustStatus"] == "trusted" || hook["trustStatus"] == "managed")
    {
        Trust::Trusted
    } else {
        Trust::Unknown
    }
}

fn read_with(
    user_root: &Path,
    moved: Option<&Path>,
    ask: impl FnOnce(Option<&Path>, &Path) -> Result<Value, SensorError>,
) -> Trust {
    let user_root = crate::disk_space::strip_verbatim(user_root);
    let codex_home = moved.map_or_else(|| user_root.join(".codex"), Path::to_path_buf);
    // Without Hive's plugin there is nothing to ask, and Codex does not start.
    if !codex_home.join("plugins/cache/aigent-hive").is_dir() {
        return Trust::Absent;
    }
    // Codex on Windows takes the home folder from the system and ignores USERPROFILE, so the
    // folder of this user root is named. Elsewhere the default stays as Codex spells it.
    let named = moved.is_none()
        && (cfg!(windows) || std::env::home_dir().as_deref() != Some(user_root.as_path()));
    judge(ask(named.then_some(codex_home.as_path()), &user_root))
}

/// The state now, for a user who chose Codex.
pub(crate) fn selected(user_root: &Path) -> Trust {
    let chosen = load_config(user_root)
        .is_some_and(|config| config.selected_hosts.contains(&SelectedHost::Codex));
    if !chosen {
        return Trust::Absent;
    }
    let moved = std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    read_with(user_root, moved.as_deref(), |home, folder| {
        crate::usage::codex_hooks_list(home, folder, TIMEOUT)
    })
}

/// The notice after an installation or an update, once per change.
pub(crate) fn claim(user_root: &Path) -> Option<String> {
    claim_state(user_root, &selected(user_root))
}

fn claim_state(user_root: &Path, trust: &Trust) -> Option<String> {
    let line = trust.line(korean(&load_config(user_root)?))?;
    crate::host_update::claim_once(user_root, &trust.key()?).then_some(line)
}

#[cfg(test)]
#[path = "codex_hook_trust_tests.rs"]
mod tests;
