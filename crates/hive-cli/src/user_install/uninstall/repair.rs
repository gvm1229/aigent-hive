//! Puts a host in order before Hive is removed from it (OV170-324).
//!
//! Removal follows the host's install record. When that record was damaged or gone, or an
//! install was cut off, removal stopped and the user first had to install again. Now the same
//! repair an install runs ([`super::super::record_recovery`], [`super::super::claim_recovery`])
//! comes first, after the user approved the removal.
//!
//! Only bytes Hive is known to have shipped are deleted without another copy. The user's version
//! of a Hive file is copied to `.hive/backups/user-edits/`, and a file Hive never shipped moves
//! out of Hive's folders to `.hive/quarantine/`. Removal keeps both folders.
use std::collections::BTreeMap;
use std::path::Path;

use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::super::{
    claim_name, claim_recovery, deactivation, find_all, host_state, host_uninstall_root,
    owned_path_exists, pending_host, plugin_shape, read_installed_manifest, read_optional_regular,
    record_recovery, recover, selected_host, settle_open_transaction, transaction_journal_relative,
    user_edits, InstallError, UserArguments, UserHost, UserMode, UserUninstallArguments,
    ANTIGRAVITY_SOURCE_RELATIVE, ANTIGRAVITY_STAGE_RELATIVE, MAX_USER_FILE_BYTES,
    USER_MARKER_START,
};
use super::{entry, Entry};
use crate::usage::CommandRunner;
use crate::ActionResult;

const UNFINISHED: &str = "unfinished-install";
const INTERRUPTED: &str = "interrupted-install";
/// The record is fine, but a file it names, or the app's copy of one, is gone or was changed.
const CHANGED: &str = "changed-files";
/// An update could not refresh the host and moved its older copy out of the way.
const SET_ASIDE: &str = "set-aside-copy";
/// Record and files agree, but the user added files to Hive's plugin folder (OV170-392). The
/// removal deletes that folder, and its safety backup leaves the plugin folders out.
const ADDED: &str = "added-files";
/// The quarantine folder of a removal. The cleanup never empties it.
pub(crate) const QUARANTINED: &str = "uninstall";
/// A result names this many files and counts the rest.
const LISTED: usize = 5;

/// What one host needs, or needed, before its removal.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Repair {
    pub(super) host: UserHost,
    reason: String,
    /// Files with exactly the bytes Hive shipped. They are removed.
    proven: Vec<String>,
    /// The user's versions of Hive files. A copy of each is kept.
    changed: Vec<String>,
    /// Files Hive never shipped, inside Hive's folders. They move to the quarantine.
    moved: Vec<String>,
    /// Files Hive cannot prove to be its own outside Hive's folders. They stay in place.
    untouched: Vec<String>,
    /// Where the moved files are.
    quarantine: Option<String>,
    /// The folder a set-aside copy belongs to, and the one it is in until the repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    away: Option<(String, String)>,
}

/// Folders that a removal empties completely.
fn emptied(path: &str) -> bool {
    [
        ".hive/marketplaces",
        ".hive/plugins",
        ANTIGRAVITY_STAGE_RELATIVE,
    ]
    .iter()
    .any(|folder| Path::new(path).starts_with(folder))
}

impl Repair {
    fn new(host: UserHost, reason: &str, found: record_recovery::Foreseen) -> Self {
        let (moved, untouched) = found.unknown.into_iter().partition(|path| emptied(path));
        Self {
            host,
            reason: reason.to_owned(),
            proven: found.proven,
            changed: found.changed,
            moved,
            untouched,
            quarantine: None,
            away: None,
        }
    }

    /// Paths the plan does not list as removed. A damaged record moves to the backups first.
    pub(super) fn skipped(&self) -> Vec<String> {
        let mut paths = self.moved.clone();
        if let Some((source, parked)) = &self.away {
            paths.extend(
                self.moved
                    .iter()
                    .map(|path| path.replacen(source, parked, 1)),
            );
        }
        paths.push(format!(".hive/install/{}.json", self.host.as_str()));
        paths.push(super::portable(&transaction_journal_relative(self.host)));
        paths
    }

    /// The user's versions of Hive files.
    pub(super) fn changed(&self) -> impl Iterator<Item = (UserHost, String)> + '_ {
        self.changed.iter().map(|path| (self.host, path.clone()))
    }

    pub(super) fn removed(&self) -> impl Iterator<Item = &String> {
        self.proven.iter()
    }

    /// One line of the human listing.
    pub(super) fn line(&self, ko: bool) -> String {
        let host = self.host.as_str();
        let mut line = if self.reason == ADDED {
            format!("{host}:")
        } else if ko {
            format!("{host}: 설치 기록과 실제 파일이 서로 달라, 먼저 바로잡은 뒤 제거합니다.")
        } else {
            format!(
                "{host}: its install record and its files do not agree; that is repaired first."
            )
        };
        line.push_str(&kept(std::slice::from_ref(self), ko));
        line
    }
}

/// A removal has no size limit for its result, so it names more files than an update.
fn changed_names(paths: &[&String], ko: bool) -> String {
    record_recovery::first_names(paths, 30, ko)
}

/// Which files of the user survive, and where.
fn kept(repairs: &[Repair], ko: bool) -> String {
    let all = |list: fn(&Repair) -> &Vec<String>| repairs.iter().flat_map(list).collect::<Vec<_>>();
    let mut text = String::new();
    let changed = all(|repair| &repair.changed);
    if !changed.is_empty() {
        let (count, names, folder) = (
            changed.len(),
            changed_names(&changed, ko),
            user_edits::FOLDER,
        );
        let line = if ko {
            format!(" 직접 고친 파일 {count}개의 사본은 {folder}에 보존: {names}.")
        } else {
            format!(" Copies of {count} files you changed are kept in {folder}: {names}.")
        };
        text.push_str(&line);
    }
    let moved = all(|repair| &repair.moved);
    if !moved.is_empty() {
        let (count, names) = (moved.len(), changed_names(&moved, ko));
        let folder = repairs
            .iter()
            .find_map(|repair| repair.quarantine.as_deref())
            .unwrap_or(claim_recovery::QUARANTINE);
        let line = if ko {
            format!(
                " Hive가 설치하지 않은 파일 {count}개는 지우지 않고 {folder}(으)로 이동: {names}."
            )
        } else {
            format!(" {count} files Hive did not install go to {folder} instead of being deleted: {names}.")
        };
        text.push_str(&line);
    }
    let untouched = all(|repair| &repair.untouched);
    if !untouched.is_empty() {
        let (count, names) = (untouched.len(), record_recovery::names(&untouched, ko));
        let line = if ko {
            format!(" Hive 파일인지 확인하지 못한 파일 {count}개는 그대로 둠: {names}.")
        } else {
            format!(" {count} files Hive could not prove to be its own stay in place: {names}.")
        };
        text.push_str(&line);
    }
    text
}

/// Tells the result what was repaired and what was kept.
pub(super) fn attach(repairs: &[Repair], ko: bool, result: &mut ActionResult) {
    if repairs.is_empty() {
        return;
    }
    let hosts = repairs
        .iter()
        .filter(|repair| repair.reason != ADDED)
        .map(|repair| repair.host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if !result.message.ends_with(['.', '!', '?']) {
        result.message.push('.');
    }
    let line = if hosts.is_empty() {
        String::new()
    } else if ko {
        format!(" 제거 전에 설치 기록과 다른 파일을 바로잡음: {hosts}.")
    } else {
        format!(" An install record that did not match its files was repaired before the removal: {hosts}.")
    };
    result.message.push_str(&line);
    result.message.push_str(&kept(repairs, ko));
    let listed = |paths: &[String]| json!({"count": paths.len(), "files": paths.iter().take(LISTED).collect::<Vec<_>>()});
    result.data.get_or_insert_with(|| json!({}))["record_recovery"] = repairs
        .iter()
        .map(|repair| {
            json!({
                "host": repair.host.as_str(),
                "reason": repair.reason,
                "proven_files": repair.proven.len(),
                "kept_as_user_changes": listed(&repair.changed),
                "moved_to_quarantine": listed(&repair.moved),
                "left_untouched": listed(&repair.untouched),
                "quarantine": repair.quarantine,
            })
        })
        .collect::<Value>();
}

/// Whether the copy the app loads holds something that is not Hive's (OV170-388). The app drops
/// that copy with its registration, so it is saved first.
fn app_copy_differs(root: &Dir, host: UserHost) -> Result<bool, InstallError> {
    match host {
        UserHost::Antigravity => host_state::stage_differs(root),
        _ => Ok(!user_edits::host_copies::changed_paths(root, host).is_empty()),
    }
}

/// Why `host` cannot be removed as it is. Reads only. A record of a newer Hive is no damage.
/// `repaired`: [`apply`] just ran, so whatever the app's copy still holds is saved.
fn reason(
    root: &Dir,
    host: UserHost,
    repaired: bool,
) -> Result<Option<&'static str>, InstallError> {
    let journal = transaction_journal_relative(host);
    let journal_claim = journal.with_file_name(claim_name(&journal));
    if record_recovery::exists(root, &journal) || record_recovery::exists(root, &journal_claim) {
        return Ok(Some(UNFINISHED));
    }
    let record = user_edits::manifest_relative(host);
    let source = owned_path_exists(root, host_uninstall_root(host))?;
    if pending_host::copy_is_away(root, selected_host(host)) {
        return Ok(Some(SET_ASIDE));
    }
    // Only then, because every host shares some of the files an interrupted write can leave.
    if (source || record_recovery::exists(root, &record)) && claim_recovery::waiting(root, host) {
        return Ok(Some(INTERRUPTED));
    }
    if let Some(damage) = record_recovery::damage(root, host) {
        return Ok(Some(damage.as_str()));
    }
    // Leftovers that hold no plugin any more.
    let missing = source && read_installed_manifest(root, &record, host)?.is_none();
    if missing {
        return Ok(Some("missing"));
    }
    if user_edits::differs(root, host)? || !repaired && app_copy_differs(root, host)? {
        return Ok(Some(CHANGED));
    }
    let added = !repaired
        && (!plugin_shape::added_to_source(root, host).is_empty()
            || !beside_the_hosts(root, host)?.is_empty());
    Ok(added.then_some(ADDED))
}

/// Whether Hive's files or record of `host` exist.
fn present(root: &Dir, host: UserHost) -> Result<bool, InstallError> {
    Ok(owned_path_exists(root, host_uninstall_root(host))?
        || record_recovery::exists(root, &user_edits::manifest_relative(host)))
}

/// What the user added outside the folder of every host. The first present host saves it, or
/// Codex when none is left.
fn beside_the_hosts(root: &Dir, host: UserHost) -> Result<Vec<String>, InstallError> {
    let mut hosts = Vec::new();
    for known in user_edits::HOSTS {
        if present(root, known)? {
            hosts.push(known);
        }
    }
    if *hosts.first().unwrap_or(&UserHost::Codex) != host {
        return Ok(Vec::new());
    }
    Ok(plugin_shape::beside_the_hosts(root, &hosts))
}

fn arguments(
    target: &UserUninstallArguments,
    host: UserHost,
) -> Result<UserArguments, InstallError> {
    Ok(UserArguments {
        host,
        mode: UserMode::Apply,
        user_root: target.user_root.clone(),
        root_cap: target
            .root_cap
            .try_clone()
            .map_err(|error| InstallError::Internal(error.to_string()))?,
        setup_override: None,
    })
}

/// What [`apply`] will do for `host`, or `None` when it needs nothing. Reads only.
pub(super) fn plan(
    target: &UserUninstallArguments,
    host: UserHost,
    repaired: bool,
    runner: &impl CommandRunner,
) -> Result<Option<Repair>, InstallError> {
    let root = &target.root_cap;
    let Some(reason) = reason(root, host, repaired)? else {
        return Ok(None);
    };
    if host == UserHost::Antigravity {
        host_state::require_listable_stage(root)?;
    }
    // The registration cannot be undone without the host's program, so nothing starts.
    if reason != ADDED || present(root, host)? {
        deactivation::require_program(&arguments(target, host)?, runner)?;
    }
    let mut found = foresee(&target.user_root, root, host)?;
    add_changed(
        &mut found,
        user_edits::host_copies::changed_paths(root, host),
    );
    let mut repair = Repair::new(host, reason, found);
    repair.away = pending_host::away(root, selected_host(host));
    Ok(Some(repair))
}

/// The files of `host`, and what the user added beside the folders of the hosts.
fn foresee(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
) -> Result<record_recovery::Foreseen, InstallError> {
    let mut found = record_recovery::foresee(user_root, root, host)?;
    found.unknown.extend(beside_the_hosts(root, host)?);
    found.unknown.sort();
    Ok(found)
}

/// Names more files that the user changed.
fn add_changed(found: &mut record_recovery::Foreseen, paths: Vec<String>) {
    for path in paths {
        if !found.changed.contains(&path) {
            found.proven.retain(|proven| *proven != path);
            found.changed.push(path);
        }
    }
    found.changed.sort();
}

/// Moves what Hive never installed out of the copy Antigravity loads, before that copy is
/// compared file by file: a link or a folder in the place of a file stops the comparison.
fn clear_stage(
    root: &Dir,
    unknown: &[String],
    quarantine: &Path,
) -> Result<Vec<String>, InstallError> {
    let mut moved = Vec::new();
    for path in unknown {
        if Path::new(path).starts_with(ANTIGRAVITY_STAGE_RELATIVE) {
            claim_recovery::move_aside(root, Path::new(path), &quarantine.join(path))?;
            moved.push(path.clone());
        }
    }
    plugin_shape::drop_empty_folders(root, ANTIGRAVITY_STAGE_RELATIVE);
    Ok(moved)
}

/// Lists Hive's block in every guidance file the host may read. A lost record no longer says
/// which one it was; text around the block stays.
pub(super) fn guidance(
    root: &Dir,
    host: UserHost,
    entries: &mut BTreeMap<String, Entry>,
) -> Result<(), InstallError> {
    let files: &[&str] = match host {
        UserHost::Codex => &[".codex/AGENTS.md", ".codex/AGENTS.override.md"],
        UserHost::Claude => &[".claude/CLAUDE.md"],
        UserHost::Antigravity => &[".gemini/GEMINI.md"],
    };
    for file in files {
        let bytes = read_optional_regular(root, Path::new(file), MAX_USER_FILE_BYTES)?;
        if bytes.is_some_and(|bytes| !find_all(&bytes, USER_MARKER_START).is_empty()) {
            entry(root, Path::new(file), "marker", entries)?;
        }
    }
    Ok(())
}

/// Repairs the approved hosts. The caller holds the setup lock and removes nothing before this
/// returns.
pub(super) fn apply(
    target: &UserUninstallArguments,
    planned: &[Repair],
    runner: &impl CommandRunner,
) -> Result<Vec<Repair>, InstallError> {
    let (user_root, root) = (&target.user_root, &target.root_cap);
    // The list of the user's changes comes first: it says which bytes are not Hive's (OV170-337).
    user_edits::list_repair::heal(user_root, root)?;
    let quarantine = claim_recovery::quarantine_folder(QUARANTINED)?;
    let mut done = Vec::new();
    for Repair { host, reason, .. } in planned {
        let host = *host;
        let arguments = arguments(target, host)?;
        // Also ends a journal write that was cut off, which alone counts as unfinished above.
        if settle_open_transaction(root, host)? {
            if let Err(error) = recover(&arguments, runner) {
                // Some transactions end with an error although they are settled and set aside.
                if settle_open_transaction(root, host)? {
                    return Err(error);
                }
            }
        }
        pending_host::restore(user_root, selected_host(host)).map_err(InstallError::Conflict)?;
        let interrupted = claim_recovery::settle(user_root, root, host)?
            || matches!(reason.as_str(), UNFINISHED | SET_ASIDE);
        // The same look at the same files as in the list the user approved. The copies are saved
        // and the result is written from it, so no later step can lose a file (OV170-360).
        let shown = foresee(user_root, root, host)?;
        for path in &shown.changed {
            keep_versions(root, path)?;
        }
        let in_app_copy = user_edits::host_copies::changed_paths(root, host);
        let cleared = if host == UserHost::Antigravity {
            clear_stage(root, &shown.unknown, &quarantine)?
        } else {
            Vec::new()
        };
        record_recovery::heal_for_removal(user_root, host, interrupted)?;
        user_edits::settle_host(root, host, true)?;
        user_edits::host_copies::keep(root, host)?;
        let mut found = foresee(user_root, root, host)?;
        for path in &found.changed {
            keep_versions(root, path)?;
        }
        add_changed(&mut found, shown.changed);
        add_changed(&mut found, in_app_copy);
        let mut repair = Repair::new(host, reason, found);
        for path in &repair.moved {
            claim_recovery::move_aside(root, Path::new(path), &quarantine.join(path))?;
        }
        repair.moved.extend(cleared);
        repair.moved.sort();
        if !repair.moved.is_empty() {
            repair.quarantine = Some(super::portable(&quarantine));
        }
        done.push(repair);
    }
    Ok(done)
}

/// A copy of the user's version, and of another one in the copy Antigravity loads.
fn keep_versions(root: &Dir, path: &str) -> Result<(), InstallError> {
    let stage = path
        .strip_prefix(ANTIGRAVITY_SOURCE_RELATIVE)
        .map(|rest| format!("{ANTIGRAVITY_STAGE_RELATIVE}{rest}"));
    for place in [Some(path.to_owned()), stage].into_iter().flatten() {
        if let Some(bytes) = read_optional_regular(root, Path::new(&place), MAX_USER_FILE_BYTES)? {
            user_edits::keep_copy(root, path, &bytes)?;
        }
    }
    Ok(())
}
