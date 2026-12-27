//! A selected host Hive could not refresh during `hive update`: its app is gone (no
//! executable), it held its own files open (`reason=host-folder-locked`) or it did not answer
//! the read-only state check in time (OV170-260).
//!
//! The update finishes without that host, so Hive's own copy of the host plugin
//! (`.hive/marketplaces/<host>/plugins/aigent-hive`) would stay at the older release. Hive never
//! leaves it stale silently: a pending marker names the host, the reason and the next step, and
//! for Antigravity (whose app reads only its own stage copy) the older Hive copy is set aside
//! inside `.hive/install` so no older guidance stays where Hive installs it. The next
//! `hive update`, or the next ordinary command once the host is usable again, puts the copy back
//! (its ownership record still names those bytes), refreshes the host and clears the marker.
//! A host that did not answer can hold a command for the whole probe timeout, so ordinary
//! commands try it once a day; `hive update` always tries it.

use std::path::{Path, PathBuf};

use cap_std::fs::Dir;
use serde_json::{json, Value};

use crate::user_setup::{SelectedHost, SkipKind};

pub(super) const MARKER: &str = ".hive/install/pending-host-refresh.json";
const PARKED: &str = ".hive/install/pending-host-refresh";
/// The exact package version (`0.17.0-test.N`) behind each host's ownership record, which
/// names only the product version. An entry counts only while its record's digest matches.
pub(super) const PACKAGES: &str = ".hive/install/host-packages.json";
const PACKAGE_VERSION: &str = env!("HIVE_PACKAGE_VERSION");
const RETRY_WAIT_SECONDS: u64 = 24 * 60 * 60;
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

/// What the marker file holds.
enum Stored {
    Absent,
    Readable(Vec<u8>),
    /// Not a marker any more: the value read with it was rebuilt (OV170-337). No bytes: a
    /// folder, a link or an oversized file.
    Damaged(Option<Vec<u8>>),
}

fn read_marker(root: &Dir) -> Result<(Stored, Value), String> {
    let bytes = match super::read_optional_regular(root, Path::new(MARKER), LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok((Stored::Absent, json!({"schema_version":1,"hosts":{}}))),
        Err(super::InstallError::Conflict(_)) => return Ok((Stored::Damaged(None), rebuilt(root))),
        Err(error) => return Err(error.message().to_owned()),
    };
    let value = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(|value| {
            value["schema_version"] == 1
                && value["hosts"]
                    .as_object()
                    .is_some_and(|hosts| hosts.values().all(Value::is_object))
        });
    Ok(match value {
        Some(value) => (Stored::Readable(bytes), value),
        None => (Stored::Damaged(Some(bytes)), rebuilt(root)),
    })
}

/// A damaged marker no longer says which host was skipped, so every host with Hive files counts
/// as waiting. One refresh too many changes nothing; a lost one leaves old files for good.
fn rebuilt(root: &Dir) -> Value {
    let mut marker = json!({"schema_version":1,"hosts":{}});
    for host in [
        SelectedHost::Codex,
        SelectedHost::Claude,
        SelectedHost::Antigravity,
    ] {
        let set_aside = is_dir(root, &parked(host));
        if !set_aside
            && !is_dir(root, &source(host))
            && !matches!(ownership_record(root, name(host)), Ok(Some(_)))
        {
            continue;
        }
        marker["hosts"][name(host)] = json!({
            "reason": "the note about a skipped refresh was damaged, so the refresh is done again",
            "next": "run `hive update`",
            "installed_release": installed_release(root, host).ok().flatten(),
            "installed_package": installed_package(root, host),
            "attempted_at": null,
            "stale_hive_copy": source(host),
            "set_aside": set_aside,
            "set_aside_at": set_aside.then(|| parked(host)),
        });
    }
    marker
}

fn write_marker(root: &Dir, stored: &Stored, value: &Value) -> Result<(), String> {
    let before = match stored {
        Stored::Absent => None,
        Stored::Readable(bytes) => Some(bytes.as_slice()),
        // It is copied first and replaced in one step, so a killed command loses no host.
        Stored::Damaged(Some(bytes)) => {
            super::backup::keep_damaged_copy(
                root,
                Path::new(MARKER),
                "document",
                "the pending host refresh does not read",
            )?;
            Some(bytes.as_slice())
        }
        Stored::Damaged(None) => {
            super::claim_recovery::set_aside(root, Path::new(MARKER))
                .map_err(|error| error.message().to_owned())?;
            None
        }
    };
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

fn ownership_record(root: &Dir, host: &str) -> Result<Option<Vec<u8>>, String> {
    let path = PathBuf::from(format!(".hive/install/{host}.json"));
    super::read_user_setup_file(root, &path, 4 * 1024 * 1024)
}

fn installed_release(root: &Dir, host: SelectedHost) -> Result<Option<String>, String> {
    let Some(bytes) = ownership_record(root, name(host))? else {
        return Ok(None);
    };
    let recorded = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|record| record["product_version"].as_str().map(str::to_owned));
    // A damaged record names no version; the plugin copy still does (OV170-314).
    Ok(recorded.or_else(|| copy_release(root, host)))
}

/// The product version in the installed plugin copy, without a test number.
fn copy_release(root: &Dir, host: SelectedHost) -> Option<String> {
    let version = plugin_copy_version(root, host)?;
    version.split('-').next().map(str::to_owned)
}

pub(crate) fn plugin_copy_release(user_root: &Path, host: SelectedHost) -> Option<String> {
    copy_release(&open(user_root).ok()?, host)
}

fn read_packages(root: &Dir) -> (Option<Vec<u8>>, Value) {
    let bytes = super::read_user_setup_file(root, Path::new(PACKAGES), LIMIT)
        .ok()
        .flatten();
    let value = bytes
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .filter(|value| value["schema_version"] == 1 && value["hosts"].is_object())
        .unwrap_or_else(|| json!({"schema_version":1,"hosts":{}}));
    (bytes, value)
}

/// This program's files are installed and verified for `host`: note its exact version. The
/// note is derived state; when it cannot be written the product version is shown instead.
pub(crate) fn record_package(root: &Dir, host: &str) {
    let Ok(Some(record)) = ownership_record(root, host) else {
        return;
    };
    let (before, mut packages) = read_packages(root);
    packages["hosts"][host] = json!({
        "package_version": PACKAGE_VERSION,
        "record_digest": super::sha256_digest(&record),
    });
    let Ok(mut after) = serde_json::to_vec_pretty(&packages) else {
        return;
    };
    after.push(b'\n');
    if before.as_deref() != Some(after.as_slice()) {
        let _ = super::replace_user_setup_file(
            root,
            Path::new(PACKAGES),
            before.as_deref(),
            Some(&after),
        );
    }
}

/// The exact version of the installed Hive copy, when its note still matches its record.
fn installed_package(root: &Dir, host: SelectedHost) -> Option<String> {
    let record = ownership_record(root, name(host)).ok().flatten()?;
    let (_, packages) = read_packages(root);
    let entry = &packages["hosts"][name(host)];
    (entry["record_digest"] == super::sha256_digest(&record))
        .then(|| entry["package_version"].as_str().map(str::to_owned))
        .flatten()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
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
    let package = installed_package(&root, host);
    // Without an exact version, the same product version is not proven older.
    let stale = package.as_deref().map_or_else(
        || {
            release
                .as_deref()
                .is_some_and(|release| release != env!("CARGO_PKG_VERSION"))
        },
        |package| package != PACKAGE_VERSION,
    );
    if stale
        && host == SelectedHost::Antigravity
        // An open transaction restores the files of that copy.
        && !open_transaction(&root, host)
        && is_dir(&root, &source(host))
        && !is_dir(&root, &parked(host))
    {
        root.create_dir_all(PARKED)
            .map_err(|error| format!("cannot prepare {PARKED}: {error}"))?;
        let moved = root
            .rename(source(host), &root, parked(host))
            .map_err(|error| format!("cannot set aside the older Hive plugin copy: {error}"));
        // A copy another program holds open stays in place, and the marker says so.
        if let Err(error) = moved {
            if !held_by_app(user_root, host, &error) {
                return Err(error);
            }
        }
    }
    // The folder decides: an earlier marker also says so after the copy was put back.
    let set_aside = is_dir(&root, &parked(host));
    let (before, mut marker) = read_marker(&root)?;
    marker["hosts"][name(host)] = json!({
        "reason": reason,
        "next": hint,
        "installed_release": release,
        "installed_package": package,
        "attempted_at": now(),
        "stale_hive_copy": source(host),
        "set_aside": set_aside,
        "set_aside_at": set_aside.then(|| parked(host)),
    });
    write_marker(&root, &before, &marker)?;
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

/// Whether a killed command left the marker moved aside in the middle of its own rewrite.
pub(crate) fn marker_write_was_cut_off(user_root: &Path) -> bool {
    let marker = Path::new(MARKER);
    let claim = marker.with_file_name(super::claim_name(marker));
    open(user_root).is_ok_and(|root| is_dir(&root, &claim))
}

/// Puts such a marker back. The caller holds the setup lock.
pub(crate) fn restore_marker(user_root: &Path) -> Result<(), String> {
    super::claim_recovery::settle_shared(&open(user_root)?)
        .map_err(|error| error.message().to_owned())
}

/// Whether an ordinary command may try a silent host again now, once a day. The try is noted
/// first, so a command the user interrupts during the long wait does not repeat it.
pub(crate) fn claim_daily_retry(user_root: &Path, host: SelectedHost) -> bool {
    claim_daily_retry_at(user_root, host, now())
}

fn claim_daily_retry_at(user_root: &Path, host: SelectedHost, now: u64) -> bool {
    let Ok(root) = open(user_root) else {
        return false;
    };
    let Ok((before, mut marker)) = read_marker(&root) else {
        return false;
    };
    let entry = &mut marker["hosts"][name(host)];
    // A time in the future (the clock was set back) does not postpone the retry.
    let waiting = entry["attempted_at"]
        .as_u64()
        .and_then(|attempted| now.checked_sub(attempted))
        .is_some_and(|elapsed| elapsed < RETRY_WAIT_SECONDS);
    if waiting || !entry.is_object() {
        return false;
    }
    entry["attempted_at"] = json!(now);
    write_marker(&root, &before, &marker).is_ok()
}

/// The skipped hosts for `hive update`, `hive doctor` and session start: reason, next step, the
/// version of the Hive copy left behind and this program's version. Empty when none is pending.
pub(crate) fn report(user_root: &Path) -> serde_json::Map<String, Value> {
    let marker = open(user_root).and_then(|root| read_marker(&root));
    let Ok((_, marker)) = marker else {
        return serde_json::Map::new();
    };
    let Some(hosts) = marker["hosts"].as_object() else {
        return serde_json::Map::new();
    };
    hosts
        .iter()
        .filter(|(_, entry)| entry.is_object())
        .map(|(host, entry)| {
            let exact = entry["installed_package"].as_str();
            let installed = exact.or_else(|| entry["installed_release"].as_str());
            (
                host.clone(),
                json!({
                    "reason": entry["reason"],
                    "next": entry["next"],
                    "older_hive_copy_set_aside": entry["set_aside"],
                    "installed_version": installed,
                    "installed_version_exact": exact.is_some(),
                    "program_version": PACKAGE_VERSION,
                    "marker": MARKER,
                }),
            )
        })
        .collect()
}

/// One line per host of a [`report`], in the display language.
pub(crate) fn lines(report: &Value, korean: bool) -> Vec<String> {
    let Some(hosts) = report.as_object() else {
        return Vec::new();
    };
    hosts
        .iter()
        .map(|(host, entry)| line(host, entry, korean))
        .collect()
}

fn line(host: &str, entry: &Value, korean: bool) -> String {
    let program = entry["program_version"].as_str().unwrap_or(PACKAGE_VERSION);
    let exact = entry["installed_version_exact"] == true;
    let installed = match (entry["installed_version"].as_str(), korean) {
        (Some(version), _) if exact => version.to_owned(),
        (Some(version), true) => format!("{version}(시험판 번호 기록 없음)"),
        (Some(version), false) => format!("{version} (test number not recorded)"),
        (None, true) => "없음".to_owned(),
        (None, false) => "none".to_owned(),
    };
    let reason = entry["reason"].as_str().unwrap_or_default();
    let next = match (crate::user_setup::skip_kind(reason), korean) {
        (SkipKind::Locked, true) => format!("{host} 앱을 닫고 `hive update` 실행"),
        (SkipKind::Locked, false) => format!("close the {host} app, then run `hive update`"),
        (SkipKind::Missing, true) => format!("{host}를 다시 설치한 뒤 `hive update` 실행"),
        (SkipKind::Missing, false) => format!("reinstall {host}, then run `hive update`"),
        (SkipKind::Unresponsive | SkipKind::Other, true) => "`hive update` 다시 실행".to_owned(),
        (SkipKind::Unresponsive | SkipKind::Other, false) => "run `hive update` again".to_owned(),
    };
    if korean {
        format!("Aigent Hive: 지난 갱신에서 {host}를 건너뛰었습니다. 남은 Hive 플러그인 판: {installed}, 지금 Hive: {program}. 다음 행동: {next}")
    } else {
        format!("Aigent Hive: the last update skipped {host}. Hive plugin left there: {installed}; this Hive: {program}. Next: {next}")
    }
}

/// A host whose Hive files are older than this program: an update installed the program but did
/// not finish, or only the program was replaced (OV170-306).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Behind {
    pub(crate) host: SelectedHost,
    pub(crate) installed: String,
}

/// The exact version of the Hive files installed for `host`: its package note, else the version
/// in the plugin copy, which packages without that note also wrote, else the product version.
pub(crate) fn installed_version(root: &Dir, host: SelectedHost) -> Option<String> {
    let product = installed_release(root, host).ok().flatten()?;
    let of_product = |version: &String| {
        version
            .strip_prefix(&product)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    };
    installed_package(root, host)
        .or_else(|| plugin_copy_version(root, host).filter(of_product))
        .or(Some(product))
}

fn plugin_copy_version(root: &Dir, host: SelectedHost) -> Option<String> {
    let manifest = match host {
        // The Codex manifest keeps the product version; the Claude one beside it is exact.
        SelectedHost::Codex | SelectedHost::Claude => ".claude-plugin/plugin.json",
        SelectedHost::Antigravity => "plugin.json",
    };
    let bytes = super::read_user_setup_file(root, &source(host).join(manifest), LIMIT).ok()??;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value["version"].as_str().map(str::to_owned)
}

/// Hosts whose installed Hive files are older than this program. It only compares versions that
/// installs already recorded, and writes nothing. A host the last update skipped has its own
/// report.
pub(crate) fn behind(user_root: &Path) -> Vec<Behind> {
    behind_as(user_root, PACKAGE_VERSION)
}

fn behind_as(user_root: &Path, program: &str) -> Vec<Behind> {
    let Ok(root) = open(user_root) else {
        return Vec::new();
    };
    let skipped = read_marker(&root).map_or(Value::Null, |(_, marker)| marker);
    [
        SelectedHost::Codex,
        SelectedHost::Claude,
        SelectedHost::Antigravity,
    ]
    .into_iter()
    .filter(|host| !skipped["hosts"][name(*host)].is_object())
    .filter_map(|host| {
        let Some(installed) = installed_version(&root, host) else {
            return cut_off(&root, host, program);
        };
        crate::project_upgrade::is_older_package(&installed, program)
            .then_some(Behind { host, installed })
    })
    .collect()
}

/// A selected host whose install a killed Hive left without its record (OV170-374). An older
/// updater then sees no host at all and replaces only the program, so without this the host kept
/// its old files while the update counted as finished. The version is the plugin copy's.
fn cut_off(root: &Dir, host: SelectedHost, program: &str) -> Option<Behind> {
    let recorded = super::user_edits::HOSTS
        .into_iter()
        .find(|known| super::selected_host(*known) == host)?;
    if !super::record_recovery::lost(root, recorded)
        || !crate::user_setup::load_operational_config(root)
            .ok()
            .flatten()
            .is_some_and(|config| config.selected_hosts.contains(&host))
    {
        return None;
    }
    let installed =
        plugin_copy_version(root, host).unwrap_or_else(|| "(unfinished install)".to_owned());
    // A copy a newer Hive wrote is not this program's to replace.
    (!crate::project_upgrade::is_older_package(program, &installed))
        .then_some(Behind { host, installed })
}

/// The unfinished update in one line: what is old, and the command that finishes it.
pub(crate) fn unfinished_line(behind: &[Behind], korean: bool) -> Option<String> {
    if behind.is_empty() {
        return None;
    }
    let hosts = behind
        .iter()
        .map(|entry| format!("{} {}", name(entry.host), entry.installed))
        .collect::<Vec<_>>()
        .join(", ");
    Some(if korean {
        format!("Aigent Hive: 갱신이 끝나지 않았습니다. 지금 Hive: {PACKAGE_VERSION}, 앱에 남은 옛 Hive 파일: {hosts}. 마무리: 터미널에서 `hive update`, AI 에이전트는 사용자 승인 뒤 `hive update --non-interactive --confirm`")
    } else {
        format!("Aigent Hive: an update did not finish. This Hive: {PACKAGE_VERSION}; older Hive files left in: {hosts}. To finish, run `hive update` in a terminal; an AI agent, after the user approves, runs `hive update --non-interactive --confirm`")
    })
}

/// The [`lines`] of every pending host, a damaged install record, an unfinished update and the Hive files the user changed
/// (OV170-309) as one text, for a session start.
pub(crate) fn notice(user_root: &Path, korean: bool) -> Option<String> {
    let mut lines = lines(&Value::Object(report(user_root)), korean);
    let damaged = super::record_recovery::damaged(user_root);
    lines.extend(super::record_recovery::notice(
        user_root, &damaged, korean, true,
    ));
    lines.extend(unfinished_line(&behind(user_root), korean));
    lines.extend(super::user_edits::notice(
        user_root,
        korean,
        &super::user_edits::repair::agent_line(user_root, korean),
    ));
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Whether the host's plugin copy is set aside now, so its record names files that are away.
pub(super) fn copy_is_away(root: &Dir, host: SelectedHost) -> bool {
    is_dir(root, &parked(host)) && !is_dir(root, &source(host))
}

/// Where the files of a set-aside copy lie now: the folder they belong to, and the one they are in.
pub(super) fn away(root: &Dir, host: SelectedHost) -> Option<(String, String)> {
    copy_is_away(root, host).then(|| {
        (
            super::portable(&source(host)),
            super::portable(&parked(host)),
        )
    })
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
    if had || matches!(before, Stored::Damaged(_)) {
        write_marker(&root, &before, &marker)?;
    }
    if is_dir(&root, Path::new(PARKED)) {
        let _ = root.remove_dir(PARKED);
    }
    Ok(had)
}

/// A direct `hive update --scope user` or install refreshed the host: nothing is pending for it.
/// An entry whose older copy is still set aside stays for the retry that puts the copy back.
pub(crate) fn refreshed(user_root: &Path, host: SelectedHost) {
    if open(user_root).is_ok_and(|root| !is_dir(&root, &parked(host))) {
        let _ = clear(user_root, host);
    }
}

/// Whether Hive was installed for this host before (its ownership record exists).
pub(crate) fn was_installed(user_root: &Path, host: SelectedHost) -> bool {
    open(user_root).is_ok_and(|root| matches!(ownership_record(&root, name(host)), Ok(Some(_))))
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
    held(&user_root.join(super::ANTIGRAVITY_STAGE_RELATIVE), &|_| {
        true
    })
}

/// Whether another program has a file of Hive's Antigravity plugin folders open right now: a
/// sharing or lock violation, not a missing permission.
fn copy_in_use(user_root: &Path, host: SelectedHost) -> bool {
    cfg!(windows)
        && host == SelectedHost::Antigravity
        && [
            user_root.join(super::ANTIGRAVITY_STAGE_RELATIVE),
            user_root.join(source(host)),
        ]
        .iter()
        .any(|folder| {
            held(folder, &|error| {
                matches!(error.raw_os_error(), Some(32 | 33))
            })
        })
}

/// Whether `error` means that a running app holds a file of `host` open (OV170-340). Windows
/// answers a folder move, and a write over an open file, with "Access is denied" (os error 5),
/// the same as for a missing permission, and a host command may name its reason in another
/// language. Those count only while a file really is open.
pub(crate) fn held_by_app(user_root: &Path, host: SelectedHost, error: &str) -> bool {
    crate::user_setup::host_folder_locked(error)
        || ((error.contains("(os error 5)") || error.contains(" native plugin command "))
            && copy_in_use(user_root, host))
}

/// Refuses to start a change of several files that the open app would stop half way.
pub(super) fn refuse_while_in_use(
    user_root: &Path,
    host: SelectedHost,
) -> Result<(), super::InstallError> {
    if copy_in_use(user_root, host) {
        return Err(super::InstallError::Conflict(format!(
            "reason=host-folder-locked: the {} app holds Hive's plugin files open",
            name(host)
        )));
    }
    Ok(())
}

/// Files in the plugin folders a removal deletes that another program holds open so that nobody
/// can delete them (OV170-422). Paths below the user folder.
pub(super) fn undeletable(user_root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for folder in [".hive/marketplaces", super::ANTIGRAVITY_STAGE_RELATIVE] {
        add_undeletable(user_root, Path::new(folder), &mut found);
    }
    found
}

fn add_undeletable(user_root: &Path, folder: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(user_root.join(folder)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = folder.join(entry.file_name());
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => add_undeletable(user_root, &path, found),
            Ok(kind) if kind.is_file() && held_against_deletion(&entry.path()) => {
                found.push(super::portable(&path));
            }
            _ => {}
        }
    }
}

#[cfg(windows)]
fn held_against_deletion(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_ALL: u32 = 7;
    std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(SHARE_ALL)
        .open(path)
        .is_err_and(|error| matches!(error.raw_os_error(), Some(32 | 33)))
}

/// Only Windows refuses to delete an open file.
#[cfg(not(windows))]
const fn held_against_deletion(_: &Path) -> bool {
    false
}

fn open_transaction(root: &Dir, host: SelectedHost) -> bool {
    super::user_edits::HOSTS
        .into_iter()
        .filter(|known| known.as_str() == name(host))
        .any(|known| super::has_open_transaction_at(root, known).unwrap_or(true))
}

/// Whether a file below `directory` refuses to be opened alone, with an error that `counts`.
fn held(directory: &Path, counts: &dyn Fn(&std::io::Error) -> bool) -> bool {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if held(&path, counts) {
                return true;
            }
        } else if kind.is_file() && open_exclusively(&path).is_err_and(|error| counts(&error)) {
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

    fn note_package(base: &Path, host: &str, version: &str) {
        let record = fs::read(base.join(format!(".hive/install/{host}.json"))).unwrap();
        let note = json!({"schema_version":1,"hosts":{host:{"package_version":version,
            "record_digest":super::super::sha256_digest(&record)}}});
        fs::write(base.join(PACKAGES), note.to_string()).unwrap();
    }

    #[test]
    fn an_older_test_build_of_the_same_version_is_named_exactly() {
        // OV170-260 CP-6: the ownership record names only the product version.
        let temp = user_root();
        let base = temp.path();
        let older = format!("{}-test.1", env!("CARGO_PKG_VERSION"));
        let record = format!(r#"{{"product_version":"{}"}}"#, env!("CARGO_PKG_VERSION"));
        for host in ["codex", "antigravity"] {
            fs::write(base.join(format!(".hive/install/{host}.json")), &record).unwrap();
        }
        note_package(base, "codex", &older);
        park(base, SelectedHost::Codex, "silent", "retry").unwrap();
        let entry = report(base).remove("codex").unwrap();
        assert_eq!(entry["installed_version"], older);
        assert_eq!(entry["program_version"], PACKAGE_VERSION);
        for korean in [true, false] {
            let line = notice(base, korean).unwrap();
            assert!(line.contains("codex") && line.contains(&older), "{line}");
            assert!(line.contains(PACKAGE_VERSION), "{line}");
            assert!(line.contains("`hive update`"), "{line}");
        }
        // The note belongs to one record: another program's reinstall makes it stale.
        fs::write(base.join(".hive/install/codex.json"), format!("{record}\n")).unwrap();
        park(base, SelectedHost::Codex, "silent", "retry").unwrap();
        let entry = report(base).remove("codex").unwrap();
        assert_eq!(entry["installed_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(entry["installed_version_exact"], false);
        assert!(notice(base, false).unwrap().contains("not recorded"));
        // An older test build of Antigravity's copy is set aside like an older release.
        note_package(base, "antigravity", &older);
        assert!(park(base, SelectedHost::Antigravity, "silent", "retry").unwrap());
        clear(base, SelectedHost::Codex).unwrap();
        clear(base, SelectedHost::Antigravity).unwrap();
        assert_eq!(
            lines(&Value::Object(report(base)), true),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_silent_host_is_tried_by_ordinary_commands_once_a_day() {
        let temp = user_root();
        let base = temp.path();
        let codex = SelectedHost::Codex;
        assert!(!claim_daily_retry(base, codex), "nothing is pending");
        park(base, codex, "silent", "retry").unwrap();
        let parked_at = now();
        assert!(!claim_daily_retry(base, codex), "the update just tried it");
        let next_day = parked_at + RETRY_WAIT_SECONDS;
        assert!(claim_daily_retry_at(base, codex, next_day));
        assert!(!claim_daily_retry_at(base, codex, next_day + 1));
        // A clock set back does not postpone the retry.
        assert!(claim_daily_retry_at(base, codex, parked_at));
        assert_eq!(pending(base), vec![(codex, "silent".into())]);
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

    /// The files one install leaves: the ownership record, the plugin copy and, from
    /// 0.17.0-test.29 on, the package note.
    fn installed(home: &Path, host: SelectedHost, product: &str, copy: &str, note: Option<&str>) {
        let write = |path: PathBuf, value: Value| {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, value.to_string()).unwrap();
        };
        let record = json!({"product_version": product});
        write(
            PathBuf::from(format!(".hive/install/{}.json", name(host))),
            record.clone(),
        );
        let manifest = if host == SelectedHost::Antigravity {
            "plugin.json"
        } else {
            ".claude-plugin/plugin.json"
        };
        write(source(host).join(manifest), json!({"version": copy}));
        if let Some(note) = note {
            let digest = crate::user_install::sha256_digest(record.to_string().as_bytes());
            write(
                PathBuf::from(PACKAGES),
                json!({"schema_version": 1, "hosts": {name(host):
                    {"package_version": note, "record_digest": digest}}}),
            );
        }
    }

    /// OV170-306: a stopped update is seen from versions the installs already recorded, also
    /// between two tests of one product version, and nothing is written.
    #[test]
    fn an_unfinished_update_is_seen_from_the_recorded_versions() {
        let old = "0.17.0-test.28";
        for (product, copy, note, program, expected) in [
            // A stable release stopped at a question.
            ("0.16.1", "0.16.1", None, "0.17.0", Some("0.16.1")),
            ("0.16.1", "0.16.1", None, "0.17.0-dev", Some("0.16.1")),
            // Two tests of one product version: by the plugin copy, then by the note.
            ("0.17.0", old, None, "0.17.0-test.29", Some(old)),
            ("0.17.0", old, Some(old), "0.17.0-test.30", Some(old)),
            ("0.17.0", old, None, "0.17.0", Some(old)),
            // Finished, newer than this program, or not comparable.
            ("0.17.0", old, None, old, None),
            ("0.17.0", "0.17.0", None, "0.17.0", None),
            ("0.17.0", "0.17.0", None, "0.17.0-test.30", None),
            ("0.17.0", "0.17.0-test.30", None, "0.17.0-test.29", None),
            ("0.17.0", old, None, "0.17.0-dev", None),
            ("0.17.0", "0.17.0-dev", None, "0.17.0-test.30", None),
            ("0.17.0", "changed by hand", None, "0.17.0-test.30", None),
        ] {
            for host in [
                SelectedHost::Codex,
                SelectedHost::Claude,
                SelectedHost::Antigravity,
            ] {
                let home = crate::test_tempdir();
                installed(home.path(), host, product, copy, note);
                let found = behind_as(home.path(), program);
                let versions = found
                    .iter()
                    .map(|entry| (entry.host, entry.installed.as_str()))
                    .collect::<Vec<_>>();
                assert_eq!(
                    versions,
                    expected
                        .map(|version| (host, version))
                        .into_iter()
                        .collect::<Vec<_>>(),
                    "{host:?} {product} {copy} {note:?} -> {program}"
                );
                assert!(!home.path().join(MARKER).exists());
            }
        }
        assert_eq!(behind_as(crate::test_tempdir().path(), "0.17.0"), []);
    }

    /// OV170-374: a killed install can leave a selected host without its record. An older updater
    /// then replaces only the program (update matrix run 51975013194, macOS 0.10.1), and the
    /// first command of this program must still see the host.
    #[test]
    fn a_selected_host_without_its_record_is_an_unfinished_update() {
        for host in [
            SelectedHost::Codex,
            SelectedHost::Claude,
            SelectedHost::Antigravity,
        ] {
            let home = crate::test_tempdir();
            let base = home.path();
            installed(base, host, "0.10.1", "0.10.1", None);
            let record = base.join(format!(".hive/install/{}.json", name(host)));
            std::fs::remove_file(&record).unwrap();
            // Without saved settings no host is known to be wanted.
            assert_eq!(behind_as(base, "0.17.0"), []);
            let settings = |selected: SelectedHost| {
                let path = base.join(".hive/config/user-setup.yml");
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                let settings = json!({"schema_version": 1, "interface_language": "en",
                    "wiki": {"language": "en"}, "profile": {"contexts": ["non-developer"]},
                    "persona": {"id": "balanced"}, "selected_hosts": [name(selected)],
                    "skills": {"mode": "all"},
                    "usage_guard": {"enabled": false, "stop_remaining_percent": 20}});
                std::fs::write(path, settings.to_string()).unwrap();
            };
            settings(host);
            let expected = |installed: &str| {
                vec![Behind {
                    host,
                    installed: installed.to_owned(),
                }]
            };
            assert_eq!(behind_as(base, "0.17.0"), expected("0.10.1"), "{host:?}");
            // The kill may also come after this program replaced the plugin copy.
            assert_eq!(behind_as(base, "0.10.1"), expected("0.10.1"), "{host:?}");
            // A copy of a newer Hive is left alone.
            assert_eq!(behind_as(base, "0.9.5"), [], "{host:?}");
            // Only the open transaction is left.
            std::fs::remove_dir_all(base.join(".hive/marketplaces")).unwrap();
            assert_eq!(behind_as(base, "0.17.0"), []);
            let journal = base.join(format!(".hive/install-transactions/{}.json", name(host)));
            std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
            std::fs::write(&journal, "{}").unwrap();
            assert_eq!(behind_as(base, "0.17.0"), expected("(unfinished install)"));
            // The user no longer selects this host.
            settings(if host == SelectedHost::Codex {
                SelectedHost::Claude
            } else {
                SelectedHost::Codex
            });
            assert_eq!(behind_as(base, "0.17.0"), [], "{host:?}");
        }
    }

    /// A host the update skipped keeps its own report; the unfinished line does not repeat it.
    #[test]
    fn a_skipped_host_is_not_also_an_unfinished_update() {
        let home = crate::test_tempdir();
        installed(home.path(), SelectedHost::Codex, "0.16.1", "0.16.1", None);
        installed(home.path(), SelectedHost::Claude, "0.16.1", "0.16.1", None);
        park(home.path(), SelectedHost::Codex, "silent", "retry").unwrap();
        let left = behind_as(home.path(), "0.17.0");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].host, SelectedHost::Claude);
        let line = unfinished_line(&left, true).unwrap();
        assert!(line.contains("갱신이 끝나지 않았습니다"), "{line}");
        assert!(line.contains("claude 0.16.1"), "{line}");
        assert!(
            line.contains("`hive update --non-interactive --confirm`"),
            "{line}"
        );
        assert_eq!(unfinished_line(&[], true), None);
    }
}
