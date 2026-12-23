//! A selected host Hive could not refresh during `hive update`: its app is gone (no
//! executable) or it held its own files open (`reason=host-folder-locked`).
//!
//! The update finishes without that host, so Hive's own copy of the host plugin
//! (`.hive/marketplaces/<host>/plugins/aigent-hive`) would stay at the older release. Hive never
//! leaves it stale silently: a pending marker names the host, the reason and the next step, and
//! for Antigravity (whose app reads only its own stage copy) the older Hive copy is set aside
//! inside `.hive/install` so no older guidance stays where Hive installs it. The next
//! `hive update`, or the next ordinary command once the host is usable again, puts the copy back
//! (its ownership record still names those bytes), refreshes the host and clears the marker.

use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use serde_json::{json, Value};

use crate::user_setup::SelectedHost;

const MARKER: &str = ".hive/install/pending-host-refresh.json";
const PARKED: &str = ".hive/install/pending-host-refresh";
const LIMIT: u64 = 64 * 1024;

fn name(host: SelectedHost) -> &'static str {
    host.as_str()
}

fn source(host: SelectedHost) -> PathBuf {
    PathBuf::from(format!(
        ".hive/marketplaces/{}/plugins/aigent-hive",
        name(host)
    ))
}

fn parked(host: SelectedHost) -> PathBuf {
    Path::new(PARKED).join(name(host))
}

fn open(user_root: &Path) -> Result<Dir, String> {
    super::open_canonical_user_root_for_setup(user_root).map(|(_, root)| root)
}

fn read_marker(root: &Dir) -> Result<(Option<Vec<u8>>, Value), String> {
    let bytes = super::read_user_setup_file(root, Path::new(MARKER), LIMIT)?;
    let value = match &bytes {
        Some(bytes) => serde_json::from_slice(bytes)
            .map_err(|_| "pending host refresh marker is not valid JSON".to_owned())?,
        None => json!({"schema_version":1,"hosts":{}}),
    };
    Ok((bytes, value))
}

fn write_marker(root: &Dir, before: Option<&[u8]>, value: &Value) -> Result<(), String> {
    let empty = value["hosts"]
        .as_object()
        .is_none_or(serde_json::Map::is_empty);
    let after = if empty {
        None
    } else {
        let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        Some(bytes)
    };
    if before.is_none() && after.is_none() {
        return Ok(());
    }
    super::replace_user_setup_file(root, Path::new(MARKER), before, after.as_deref())
}

fn installed_release(root: &Dir, host: SelectedHost) -> Result<Option<String>, String> {
    let path = PathBuf::from(format!(".hive/install/{}.json", name(host)));
    let Some(bytes) = super::read_user_setup_file(root, &path, 4 * 1024 * 1024)? else {
        return Ok(None);
    };
    let manifest: Value = serde_json::from_slice(&bytes)
        .map_err(|_| format!("{} ownership record is not valid JSON", name(host)))?;
    Ok(manifest["product_version"].as_str().map(str::to_owned))
}

fn is_dir(root: &Dir, path: &Path) -> bool {
    root.symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_dir())
}

/// Record that `host` was skipped for `reason` with `hint`. Its older Hive plugin copy is set
/// aside when the host is Antigravity. Returns whether the copy was set aside.
pub(crate) fn park(
    user_root: &Path,
    host: SelectedHost,
    reason: &str,
    hint: &str,
) -> Result<bool, String> {
    let root = open(user_root)?;
    let release = installed_release(&root, host)?;
    let stale = release
        .as_deref()
        .is_some_and(|release| release != env!("CARGO_PKG_VERSION"));
    let mut set_aside = false;
    if stale
        && host == SelectedHost::Antigravity
        && is_dir(&root, &source(host))
        && !is_dir(&root, &parked(host))
    {
        root.create_dir_all(PARKED)
            .map_err(|error| format!("cannot prepare {PARKED}: {error}"))?;
        root.rename(source(host), &root, parked(host))
            .map_err(|error| format!("cannot set aside the older Hive plugin copy: {error}"))?;
        set_aside = true;
    }
    let (before, mut marker) = read_marker(&root)?;
    let previous = marker["hosts"][name(host)].clone();
    let set_aside = set_aside || previous["set_aside"].as_bool() == Some(true);
    marker["hosts"][name(host)] = json!({
        "reason": reason,
        "next": hint,
        "installed_release": release,
        "stale_hive_copy": source(host),
        "set_aside": set_aside,
        "set_aside_at": set_aside.then(|| parked(host)),
    });
    write_marker(&root, before.as_deref(), &marker)?;
    Ok(set_aside)
}

/// Hosts the marker lists, with the recorded reason.
pub(crate) fn pending(user_root: &Path) -> Vec<(SelectedHost, String)> {
    let Ok(root) = open(user_root) else {
        return Vec::new();
    };
    let Ok((_, marker)) = read_marker(&root) else {
        return Vec::new();
    };
    [
        SelectedHost::Codex,
        SelectedHost::Claude,
        SelectedHost::Antigravity,
    ]
    .into_iter()
    .filter_map(|host| {
        let entry = &marker["hosts"][name(host)];
        entry.is_object().then(|| {
            (
                host,
                entry["reason"].as_str().unwrap_or_default().to_owned(),
            )
        })
    })
    .collect()
}

/// Put a set-aside copy back where its ownership record expects it, before Hive refreshes the
/// host. Nothing to do when nothing was set aside.
pub(crate) fn restore(user_root: &Path, host: SelectedHost) -> Result<(), String> {
    let root = open(user_root)?;
    if is_dir(&root, &parked(host)) && !is_dir(&root, &source(host)) {
        root.rename(parked(host), &root, source(host))
            .map_err(|error| format!("cannot restore the set-aside Hive plugin copy: {error}"))?;
    }
    Ok(())
}

/// The host was refreshed: drop its entry (and the marker when it was the last one).
pub(crate) fn clear(user_root: &Path, host: SelectedHost) -> Result<bool, String> {
    let root = open(user_root)?;
    let (before, mut marker) = read_marker(&root)?;
    let had = marker["hosts"]
        .as_object_mut()
        .and_then(|hosts| hosts.remove(name(host)))
        .is_some();
    if had {
        write_marker(&root, before.as_deref(), &marker)?;
    }
    if is_dir(&root, Path::new(PARKED)) {
        let _ = root.remove_dir(PARKED);
    }
    Ok(had)
}

/// Whether Hive was installed for this host before (its ownership record exists).
pub(crate) fn was_installed(user_root: &Path, host: SelectedHost) -> bool {
    open(user_root).is_ok_and(|root| matches!(installed_release(&root, host), Ok(Some(_))))
}

/// Whether the host's executable can be found now.
pub(crate) fn executable_available(host: SelectedHost) -> bool {
    use crate::usage::CommandRunner;
    let program = match host {
        SelectedHost::Codex => "codex",
        SelectedHost::Claude => "claude",
        SelectedHost::Antigravity => "agy",
    };
    crate::usage::SystemCommandRunner.qualify(program).is_ok()
}

/// Whether the host app still holds a file of its Hive plugin stage open (Windows sharing).
pub(crate) fn stage_locked(user_root: &Path, host: SelectedHost) -> bool {
    if !cfg!(windows) || host != SelectedHost::Antigravity {
        return false;
    }
    held(&user_root.join(super::ANTIGRAVITY_STAGE_RELATIVE))
}

fn held(directory: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if held(&path) {
                return true;
            }
        } else if kind.is_file() && open_exclusively(&path).is_err() {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn open_exclusively(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
}

#[cfg(not(windows))]
fn open_exclusively(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn user_root() -> tempfile::TempDir {
        let temp = crate::test_tempdir();
        let base = temp.path();
        fs::create_dir_all(base.join(".hive/install")).unwrap();
        fs::create_dir_all(
            base.join(".hive/marketplaces/antigravity/plugins/aigent-hive/skills/x"),
        )
        .unwrap();
        fs::write(
            base.join(".hive/marketplaces/antigravity/plugins/aigent-hive/skills/x/SKILL.md"),
            b"older guidance",
        )
        .unwrap();
        fs::write(
            base.join(".hive/install/antigravity.json"),
            br#"{"product_version":"0.16.1"}"#,
        )
        .unwrap();
        temp
    }

    #[test]
    fn a_skipped_host_sets_aside_the_older_copy_and_the_next_refresh_puts_it_back() {
        let temp = user_root();
        let base = temp.path();
        let copy = base.join(".hive/marketplaces/antigravity/plugins/aigent-hive");
        assert!(park(
            base,
            SelectedHost::Antigravity,
            "host-folder-locked: held",
            "close it"
        )
        .unwrap());
        assert!(
            !copy.exists(),
            "no older guidance stays where Hive installs it"
        );
        let marker: Value = serde_json::from_slice(&fs::read(base.join(MARKER)).unwrap()).unwrap();
        assert_eq!(
            marker["hosts"]["antigravity"]["reason"],
            "host-folder-locked: held"
        );
        assert_eq!(marker["hosts"]["antigravity"]["next"], "close it");
        assert_eq!(pending(base).len(), 1);
        // A second skipped run keeps the record and the set-aside copy.
        assert!(park(
            base,
            SelectedHost::Antigravity,
            "host-folder-locked: held",
            "close it"
        )
        .unwrap());
        restore(base, SelectedHost::Antigravity).unwrap();
        assert_eq!(
            fs::read(copy.join("skills/x/SKILL.md")).unwrap(),
            b"older guidance"
        );
        assert!(clear(base, SelectedHost::Antigravity).unwrap());
        assert!(!base.join(MARKER).exists());
        assert!(!base.join(PARKED).exists());
        assert_eq!(pending(base), Vec::new());
    }

    #[test]
    fn a_current_copy_or_another_host_is_recorded_but_left_in_place() {
        let temp = user_root();
        let base = temp.path();
        fs::write(
            base.join(".hive/install/antigravity.json"),
            format!(r#"{{"product_version":"{}"}}"#, env!("CARGO_PKG_VERSION")),
        )
        .unwrap();
        assert!(!park(base, SelectedHost::Antigravity, "missing", "reinstall").unwrap());
        assert!(base
            .join(".hive/marketplaces/antigravity/plugins/aigent-hive")
            .is_dir());
        assert_eq!(
            pending(base),
            vec![(SelectedHost::Antigravity, "missing".into())]
        );
    }
}
