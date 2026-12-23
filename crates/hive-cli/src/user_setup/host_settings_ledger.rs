//! One Hive-owned ledger of what Hive changed in host settings files (OV170-043).
//!
//! The Claude status-line connection and the browser deny entries both edit
//! `<home>/.claude/settings.json`. Each owner keeps its revert record in this one ledger,
//! `.hive/state/host-settings.json`, under its own name. A record holds digests and the exact
//! values Hive added, never a copy of the settings file. Records written by 0.17.0 test packages
//! in their own files are still read, and move into the ledger on the next write.
use cap_std::fs::Dir;
use serde_json::{json, Map, Value};
use std::path::Path;

pub(crate) const LEDGER_PATH: &str = ".hive/state/host-settings.json";

/// The one contiguous edit Hive made: bytes kept before and after it, and the original bytes
/// it replaced (empty for a pure insertion). Undoing it restores the exact original file
/// without keeping a copy of the file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Splice {
    pub(crate) prefix: usize,
    pub(crate) suffix: usize,
    pub(crate) removed: String,
}

impl Splice {
    /// The edit that turns `before` into `after`.
    pub(crate) fn between(before: &str, after: &str) -> Self {
        let (old, new) = (before.as_bytes(), after.as_bytes());
        let mut prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        while !before.is_char_boundary(prefix) {
            prefix -= 1;
        }
        let limit = old.len().min(new.len()) - prefix;
        let mut suffix = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(limit)
            .take_while(|(a, b)| a == b)
            .count();
        while !before.is_char_boundary(old.len() - suffix) {
            suffix -= 1;
        }
        Self {
            prefix,
            suffix,
            removed: before[prefix..old.len() - suffix].to_owned(),
        }
    }

    /// The original text, or `None` when `after` is not the text this edit produced.
    pub(crate) fn undo(&self, after: &str) -> Option<String> {
        let end = after.len().checked_sub(self.suffix)?;
        if self.prefix > end || !after.is_char_boundary(self.prefix) || !after.is_char_boundary(end)
        {
            return None;
        }
        Some(format!(
            "{}{}{}",
            &after[..self.prefix],
            self.removed,
            &after[end..]
        ))
    }
}
const MAX_LEDGER_BYTES: u64 = 2 * 1024 * 1024;

fn read_json(root: &Dir, relative: &str) -> Result<Option<(Vec<u8>, Value)>, String> {
    crate::user_install::read_user_setup_file(root, Path::new(relative), MAX_LEDGER_BYTES)?
        .map(|bytes| {
            serde_json::from_slice::<Value>(&bytes)
                .map(|value| (bytes, value))
                .map_err(|_| format!("the Hive record {relative} is damaged"))
        })
        .transpose()
}

fn owners(ledger: Option<&Value>) -> Map<String, Value> {
    ledger
        .and_then(|value| value["owners"].as_object())
        .cloned()
        .unwrap_or_default()
}

/// The record of `owner`, from the ledger or from the owner's earlier file.
pub(crate) fn read(root: &Dir, owner: &str, legacy: &str) -> Result<Option<Value>, String> {
    if let Some((_, ledger)) = read_json(root, LEDGER_PATH)? {
        if let Some(record) = owners(Some(&ledger)).remove(owner) {
            return Ok(Some(record));
        }
    }
    Ok(read_json(root, legacy)?.map(|(_, value)| value))
}

/// Store (`Some`) or clear (`None`) the record of `owner`; the owner's earlier file goes away.
pub(crate) fn write(
    root: &Dir,
    owner: &str,
    legacy: &str,
    record: Option<&Value>,
) -> Result<(), String> {
    let current = read_json(root, LEDGER_PATH)?;
    let mut entries = owners(current.as_ref().map(|(_, value)| value));
    match record {
        Some(record) => {
            entries.insert(owner.to_owned(), record.clone());
        }
        None => {
            entries.remove(owner);
        }
    }
    let desired = if entries.is_empty() {
        None
    } else {
        let mut bytes = serde_json::to_vec_pretty(&json!({
            "schema_version": 1,
            "owners": entries,
        }))
        .map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        Some(bytes)
    };
    let existing = current.as_ref().map(|(bytes, _)| bytes.as_slice());
    if existing != desired.as_deref() {
        root.create_dir_all(".hive/state")
            .map_err(|error| error.to_string())?;
        crate::user_install::replace_user_setup_file(
            root,
            Path::new(LEDGER_PATH),
            existing,
            desired.as_deref(),
        )?;
    }
    if let Some(bytes) =
        crate::user_install::read_user_setup_file(root, Path::new(legacy), MAX_LEDGER_BYTES)?
    {
        crate::user_install::replace_user_setup_file(root, Path::new(legacy), Some(&bytes), None)?;
    }
    Ok(())
}

/// Owners that edit host settings, each with the record file an earlier test package used.
const OWNERS: [(&str, &str); 4] = [
    (
        "claude-browser-deny",
        ".hive/state/claude-browser-deny.json",
    ),
    ("claude-statusline", ".hive/state/claude-statusline.json"),
    ("claude-memory-off", ".hive/state/claude-memory-off.json"),
    (
        "antigravity-statusline",
        ".hive/state/antigravity-statusline.json",
    ),
];

/// U3 corpus test entry: the `schema_version` of `owner`'s record under `user_root` (from the
/// ledger or the owner's earlier file), read by the owner's own record reader.
#[cfg(test)]
pub(crate) fn reads_owner_record(user_root: &Path, owner: &str) -> Result<u32, String> {
    let root = crate::user_install::open_user_root_for_setup(user_root)?;
    let found = match owner {
        "claude-browser-deny" => super::claude_browser_deny::reads_record(&root),
        "claude-memory-off" => super::claude_memory::reads_record(&root),
        "antigravity-statusline" => super::antigravity_statusline::reads_record(&root),
        "claude-statusline" => super::claude_statusline::reads_record(&root),
        other => return Err(format!("unknown host-settings owner {other}")),
    }?;
    found.ok_or_else(|| format!("no {owner} record"))
}

/// U3 corpus test entry: reads the ledger under `user_root` and every owner record in it with
/// that owner's reader. Returns the ledger's `schema_version`.
#[cfg(test)]
pub(crate) fn reads_ledger(user_root: &Path) -> Result<u32, String> {
    let root = crate::user_install::open_user_root_for_setup(user_root)?;
    let (_, ledger) = read_json(&root, LEDGER_PATH)?.ok_or("the ledger is missing")?;
    let entries = owners(Some(&ledger));
    if entries.is_empty() {
        return Err("the ledger has no owner records".to_owned());
    }
    for owner in entries.keys() {
        if !OWNERS.iter().any(|(name, _)| name == owner) {
            return Err(format!("unknown host-settings owner {owner}"));
        }
        reads_owner_record(user_root, owner)?;
    }
    ledger["schema_version"]
        .as_u64()
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| "the ledger has no schema_version".to_owned())
}

/// What `hive uninstall` reverts: each owner that still has a record, with the record's
/// digest, so the confirmed inventory binds the exact records it will undo.
pub(crate) fn uninstall_preview(root: &Dir) -> Result<Value, String> {
    let mut owners = Vec::new();
    for (owner, legacy) in OWNERS {
        if let Some(record) = read(root, owner, legacy)? {
            let bytes = serde_json::to_vec(&record).map_err(|error| error.to_string())?;
            owners.push(json!({"owner": owner, "record_digest": hive_core::sha256_digest(&bytes)}));
        }
    }
    Ok(json!({
        "settings_path": ".claude/settings.json",
        "ledger": LEDGER_PATH,
        "owners": owners,
    }))
}

/// The owners named in an [`uninstall_preview`] value.
pub(crate) fn previewed_owners(preview: &Value) -> Vec<String> {
    preview["owners"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|owner| owner["owner"].as_str().map(str::to_owned))
        .collect()
}

/// Revert the host-settings changes of `owners`, for `hive uninstall` only. A change the user
/// edited afterwards is left in place and reported, so uninstall never fails on it. The
/// preserving reinstall must not call this: it keeps the user's consented settings.
pub(crate) fn revert_for_uninstall(user_root: &Path, owners: &[String]) -> Value {
    let mut reverted = Vec::new();
    let mut left = Vec::new();
    for (owner, _) in OWNERS {
        if !owners.iter().any(|name| name == owner) {
            continue;
        }
        let outcome = match owner {
            "claude-browser-deny" => super::claude_browser_deny::revert_for_uninstall(user_root),
            "claude-memory-off" => super::claude_memory::revert_for_uninstall(user_root),
            "antigravity-statusline" => {
                super::antigravity_statusline::revert_for_uninstall(user_root)
            }
            _ => super::claude_statusline::revert_for_uninstall(user_root),
        };
        match outcome {
            Ok(true) => reverted.push(owner),
            Ok(false) => {}
            Err(reason) => left.push(json!({"owner": owner, "reason": reason})),
        }
    }
    json!({"reverted": reverted, "left": left})
}

/// Claude settings carrying both Hive owners' changes, with their ledger records, as an
/// earlier `hive setup` leaves them. Returns the settings text.
#[cfg(test)]
pub(crate) fn seed_both_owners_for_test(user_root: &Path) -> String {
    let settings = "{\"model\": \"opus\", \"permissions\": {\"deny\": [\"Bash(rm:*)\", \"mcp__Claude_Browser__*\"]}, \"statusLine\": {\"type\": \"command\", \"command\": \"hive usage statusline --host claude\"}}\n";
    std::fs::create_dir_all(user_root.join(".claude")).unwrap();
    std::fs::create_dir_all(user_root.join(".hive/state")).unwrap();
    std::fs::write(user_root.join(".claude/settings.json"), settings).unwrap();
    let ledger = json!({"schema_version": 1, "owners": {
        "claude-browser-deny": {"schema_version": 1, "original_digest": "sha256:unknown",
            "applied_digest": "sha256:other", "added": ["mcp__Claude_Browser__*"]},
        "claude-statusline": {"schema_version": 1, "original_digest": "sha256:unknown",
            "applied_digest": "sha256:other", "previous_status_line": null,
            "connected_status_line": {"type": "command", "command": "hive usage statusline --host claude"}},
    }});
    std::fs::write(
        user_root.join(LEDGER_PATH),
        serde_json::to_vec_pretty(&ledger).unwrap(),
    )
    .unwrap();
    settings.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_splice_restores_the_exact_original() {
        for (before, after) in [
            (
                "{\"env\": {\"A\": \"secret\"}}\n",
                "{\"env\": {\"A\": \"secret\"},\"permissions\": {\"deny\":[\"x\"]}}\n",
            ),
            (
                "{\"statusLine\": {\"command\": \"old\"}, \"z\": 1}",
                "{\"statusLine\": {\n  \"command\": \"new\"\n}, \"z\": 1}",
            ),
            ("한글 {}", "한글 {\"a\": 1}"),
        ] {
            let splice = Splice::between(before, after);
            assert_eq!(splice.undo(after).as_deref(), Some(before));
            assert!(!splice.removed.contains("secret"));
        }
    }

    #[test]
    fn records_move_from_their_own_files_into_one_ledger() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join(".hive/state")).unwrap();
        let legacy = ".hive/state/claude-browser-deny.json";
        std::fs::write(folder.path().join(legacy), "{\"added\":[\"a\"]}").unwrap();
        let root = crate::user_install::open_user_root_for_setup(folder.path()).unwrap();
        assert_eq!(
            read(&root, "claude-browser-deny", legacy).unwrap().unwrap()["added"][0],
            "a"
        );
        write(
            &root,
            "claude-browser-deny",
            legacy,
            Some(&json!({"added": ["b"]})),
        )
        .unwrap();
        assert!(!folder.path().join(legacy).exists());
        write(
            &root,
            "claude-statusline",
            ".hive/state/claude-statusline.json",
            Some(&json!({"applied_digest": "x"})),
        )
        .unwrap();
        let ledger: Value =
            serde_json::from_slice(&std::fs::read(folder.path().join(LEDGER_PATH)).unwrap())
                .unwrap();
        assert_eq!(ledger["owners"]["claude-browser-deny"]["added"][0], "b");
        assert_eq!(ledger["owners"]["claude-statusline"]["applied_digest"], "x");
        write(&root, "claude-browser-deny", legacy, None).unwrap();
        write(
            &root,
            "claude-statusline",
            ".hive/state/claude-statusline.json",
            None,
        )
        .unwrap();
        assert!(!folder.path().join(LEDGER_PATH).exists());
    }

    #[test]
    fn uninstall_reverts_only_the_previewed_owners() {
        let folder = tempfile::tempdir().unwrap();
        seed_both_owners_for_test(folder.path());
        let root = crate::user_install::open_user_root_for_setup(folder.path()).unwrap();
        let preview = uninstall_preview(&root).unwrap();
        assert_eq!(
            previewed_owners(&preview),
            ["claude-browser-deny", "claude-statusline"]
        );
        let outcome = revert_for_uninstall(folder.path(), &["claude-statusline".to_owned()]);
        assert_eq!(
            outcome,
            json!({"reverted": ["claude-statusline"], "left": []})
        );
        let settings: Value = serde_json::from_slice(
            &std::fs::read(folder.path().join(".claude/settings.json")).unwrap(),
        )
        .unwrap();
        assert!(settings.get("statusLine").is_none());
        assert_eq!(
            settings["permissions"]["deny"],
            json!(["Bash(rm:*)", "mcp__Claude_Browser__*"])
        );
        assert_eq!(
            previewed_owners(&uninstall_preview(&root).unwrap()),
            ["claude-browser-deny"]
        );
    }
}
