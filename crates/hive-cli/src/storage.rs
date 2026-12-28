//! Read-only storage report, a preview-first cleanup of retired monitor executables and of the
//! temporary items Hive left behind (the same rules its automatic cleanup applies, see
//! `crate::cleanup`), and a preview-first move of old items directly under the home folder
//! (OV170-050).

use crate::{emit_action_result, ActionResult};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PREFIX: &str = "[Hades]";
const HIVE: &str = ".hive";
const MONITOR_BIN: &str = ".hive/runtime/usage-monitor/bin";

/// Ordered categories; the first matching prefix owns a file.
const CATEGORIES: &[(&str, &str)] = &[
    ("vector", ".hive/index/vector"),
    ("index", ".hive/index"),
    ("knowledge", ".hive/knowledge"),
    ("monitor-binaries", MONITOR_BIN),
    ("backups", ".hive/backups"),
];

struct Options {
    user_root: PathBuf,
    mode: Option<&'static str>,
}

fn parse(arguments: &[String], prune: bool) -> Result<Options, String> {
    let mut user_root = None;
    let mut mode = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--user-root" => {
                index += 1;
                let value = arguments.get(index).ok_or("--user-root requires a path")?;
                user_root = Some(PathBuf::from(value));
            }
            "--output" => {
                index += 1;
                if arguments.get(index).map(String::as_str) != Some("json") {
                    return Err("--output accepts only json".to_owned());
                }
            }
            "--dry-run" if prune && mode.is_none() => mode = Some("dry-run"),
            "--confirm" if prune && mode.is_none() => mode = Some("confirm"),
            other => return Err(format!("unsupported option: {other}")),
        }
        index += 1;
    }
    if prune && mode.is_none() {
        return Err("prune requires --dry-run or --confirm".to_owned());
    }
    let user_root = match user_root {
        Some(root) => root,
        None => crate::user_install::resolve_user_root_path()?,
    };
    if !user_root.is_absolute() {
        return Err("--user-root must be absolute".to_owned());
    }
    Ok(Options { user_root, mode })
}

/// Sum regular-file bytes per category without following symbolic links.
/// Category name, regular-file bytes and file count.
type CategoryRow = (String, u64, u64);

fn measure(user_root: &Path) -> Result<(Vec<CategoryRow>, u64), String> {
    let mut totals: Vec<CategoryRow> = CATEGORIES
        .iter()
        .map(|(name, _)| ((*name).to_owned(), 0, 0))
        .chain(std::iter::once(("other".to_owned(), 0, 0)))
        .collect();
    let mut total = 0;
    let root = user_root.join(HIVE);
    let mut pending = vec![root.clone()];
    while let Some(directory) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "read: cannot list {}: {error}",
                    directory.display()
                ))
            }
        };
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("read: cannot read directory entry: {error}"))?;
            let path = entry.path();
            // Other commands add and remove lock and temporary files meanwhile. The listing holds
            // the size on Windows, where a file that is just being removed cannot be opened.
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(format!("read: cannot inspect {}: {error}", path.display()))
                }
            };
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                let relative = path
                    .strip_prefix(user_root)
                    .map_err(|_| "storage walk escaped the user root".to_owned())?
                    .to_string_lossy()
                    .replace('\\', "/");
                let slot = CATEGORIES
                    .iter()
                    .position(|(_, prefix)| {
                        relative == *prefix || relative.starts_with(&format!("{prefix}/"))
                    })
                    .unwrap_or(CATEGORIES.len());
                totals[slot].1 += metadata.len();
                totals[slot].2 += 1;
                total += metadata.len();
            }
        }
    }
    Ok((totals, total))
}

/// Bytes and files of every backup folder: the chosen one and the default one that earlier
/// backups used (OV170-109). Measured only; nothing in them is ever a cleanup candidate.
fn backup_folders(user_root: &Path) -> Vec<Value> {
    use crate::user_install::backup::{location, BackupLocation};
    let current = location::load_path(user_root).unwrap_or(BackupLocation::Default);
    let mut folders = vec![(current.clone(), true)];
    if current != BackupLocation::Default {
        folders.push((BackupLocation::Default, false));
    }
    folders
        .into_iter()
        .map(|(folder, chosen)| {
            let (bytes, files) = folder_size(&folder.path(user_root));
            json!({"location": folder.label(), "current": chosen, "bytes": bytes, "files": files})
        })
        .collect()
}

/// Regular-file bytes and count below `folder`, without following links; unreadable parts
/// count as empty.
fn folder_size(folder: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    let mut pending = vec![folder.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                bytes += metadata.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

/// A chosen backup folder directly under the home folder is never a tidy candidate.
fn is_chosen_backup_folder(home: &Path, name: &str) -> bool {
    matches!(
        crate::user_install::backup::location::load_path(home),
        Ok(crate::user_install::backup::BackupLocation::Custom(path))
            if path.parent().is_some_and(|parent| {
                parent.to_string_lossy().to_lowercase() == home.to_string_lossy().to_lowercase()
                    || parent.canonicalize().ok() == home.canonicalize().ok()
            }) && path.file_name().is_some_and(|file| file.to_string_lossy().eq_ignore_ascii_case(name))
    )
}

fn result(
    action: &'static str,
    code: &'static str,
    message: String,
    changed: Vec<String>,
    data: Value,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths: changed,
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

fn failure(action: &'static str, message: String) -> ExitCode {
    // Read failures are verification errors; everything else is invalid input.
    let (status, exit_code, code, message) = match message.strip_prefix("read: ") {
        Some(read) => (
            "verification-failed",
            1,
            "hive.storage-read-failed",
            read.to_owned(),
        ),
        None => ("failed", 2, "hive.storage-input-invalid", message),
    };
    emit_action_result(&ActionResult {
        schema_version: 1,
        action,
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    })
}

pub(crate) const STORAGE_USAGE: &str = "Usage:\n  hive storage [--user-root <dir>] [--output json]\n  hive prune --dry-run|--confirm [--user-root <dir>] [--output json]\n  hive storage backup list [--user-root <dir>] [--output json]\n  hive storage backup restore --id <backup> [--path <file>] [--confirm <sha256>] [--user-root <dir>] [--output json]\n  hive storage backup move [--confirm <sha256>] [--user-root <dir>] [--output json]\n  hive storage home [--move <name>]... [--confirm] [--date <YYYY-MM-DD>] [--user-root <dir>] [--output json]\n  hive storage worktree register --path <worktree> [--base <branch>] [--host <name>] [--user-root <dir>]\n  hive storage worktree unregister --path <worktree> | list | config [--idle-hours <n>]\n  hive storage scratch register --path <folder> --plan-item <id> [--user-root <dir>]\n  hive storage scratch close --plan-item <id> | unregister --path <folder> | list\n\nstorage reports Hive file bytes by category and changes nothing. It also shows each drive's\nfree space against the floor of 10% of the drive: below it, or when free space cannot be\nmeasured, Hive starts no new automatic work (worker slots, resumed runs).\nprune lists or removes monitor executables that the saved monitor records do not use and the\ntemporary items Hive left behind; Hive also removes those on its own before ordinary commands.\nstorage also lists cleanup items still waiting (in use, locked or inside a retention window).\nstorage backup lists or restores the copies that Hive keeps in hive-backups, outside .hive, or\nin the backup folder chosen in setup. After the folder changes, list also shows the backups\nstill in hive-backups; move copies them to the chosen folder, verifies each file by SHA-256\nand only then removes the old copies. Without --confirm it only previews.\nstorage home lists items directly under the home folder that could be tidied; with --move and\n--confirm it moves only the named items to ~/hive-workspace/_archive-<date>/. Nothing is deleted.\nstorage worktree register records a Hades marker for a worktree an agent created. Hades removes\nit only when it is merged into its base branch, clean, without an open pull request, not any\nprocess's working folder and unused for the idle time (default 24 hours, see config).\nstorage scratch register records a scratch folder against a plan item; Hades removes it only\nafter scratch close marks that item closed. Hades never removes an unregistered folder; prune\n--dry-run lists those as unregistered and shows what would be removed and why.\n";

/// Whether the parser of `hive storage|prune <arguments>` accepts them. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String], prune: bool) -> Result<(), String> {
    match arguments.first().map(String::as_str) {
        Some("home") if !prune => parse_home(&arguments[1..]).map(drop),
        Some("worktree") if !prune => {
            crate::cleanup::registry::check_arguments(true, &arguments[1..])
        }
        Some("scratch") if !prune => {
            crate::cleanup::registry::check_arguments(false, &arguments[1..])
        }
        _ => parse(arguments, prune).map(drop),
    }
}

fn is_help(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), "--help" | "-h"))
}

pub(crate) fn run_storage(arguments: &[String]) -> ExitCode {
    if is_help(arguments) {
        out!("{STORAGE_USAGE}");
        return ExitCode::SUCCESS;
    }
    if arguments.first().is_some_and(|first| first == "backup") {
        return run_backup(&arguments[1..]);
    }
    if arguments.first().is_some_and(|first| first == "home") {
        return run_home(&arguments[1..]);
    }
    // Hades markers: agent worktrees and plan-item scratch folders it may remove.
    if let Some(family @ ("worktree" | "scratch")) = arguments.first().map(String::as_str) {
        let (action, outcome) = if family == "worktree" {
            (
                "ManageAgentWorktrees",
                crate::cleanup::registry::worktree_command(&arguments[1..]),
            )
        } else {
            (
                "ManageScratchFolders",
                crate::cleanup::registry::scratch_command(&arguments[1..]),
            )
        };
        return match outcome {
            Ok(result) => emit_action_result(&result),
            Err(message) => failure(action, message),
        };
    }
    let options = match parse(arguments, false) {
        Ok(options) => options,
        Err(message) => return failure("ReportStorage", message),
    };
    let (categories, total) = match measure(&options.user_root) {
        Ok(measured) => measured,
        Err(message) => return failure("ReportStorage", message),
    };
    let rows: Vec<Value> = categories
        .iter()
        .map(|(name, bytes, files)| json!({"category":name,"bytes":bytes,"files":files}))
        .collect();
    // Hades: what the automatic cleanup will remove next, and what still waits and why.
    let cleanup = crate::cleanup::run(
        &crate::cleanup::Roots::for_user_root(&options.user_root),
        std::time::SystemTime::now(),
        false,
        usize::MAX,
    );
    // OV170-188: free space and the 10% floor on the drives of the user root and this folder.
    let current = std::env::current_dir().ok();
    let mut drives = vec![options.user_root.as_path()];
    drives.extend(current.as_deref());
    let disk = crate::disk_space::report(&drives);
    emit_action_result(&result(
        "ReportStorage",
        "hive.storage-reported",
        format!("{PREFIX} Hive storage measured without changes"),
        Vec::new(),
        json!({"user_root":options.user_root,"categories":rows,"total_bytes":total,"disk":disk,
            "backup_folders":backup_folders(&options.user_root),
            "cleanup_candidates":cleanup.candidates,"pending":cleanup.pending,
            "unregistered":cleanup.unregistered,
            "agent_worktree_idle_hours":cleanup.worktree_idle_hours
                .unwrap_or(crate::cleanup::registry::DEFAULT_IDLE_HOURS),
            "cleanup_errors":cleanup.errors}),
    ))
}

/// `hive storage backup list|restore|move` (OV160-023, OV170-109).
fn run_backup(arguments: &[String]) -> ExitCode {
    let parsed = (|| -> Result<ActionResult, String> {
        let (mut user_root, mut id, mut path, mut confirm) = (None, None, None, None);
        let (action, options) = arguments
            .split_first()
            .ok_or("storage backup requires list, restore or move")?;
        let (restoring, moving) = match action.as_str() {
            "list" => (false, false),
            "restore" => (true, false),
            "move" => (false, true),
            other => return Err(format!("unsupported backup action: {other}")),
        };
        let mut options = options.iter();
        while let Some(option) = options.next() {
            let value = options
                .next()
                .ok_or_else(|| format!("{option} requires a value"))?;
            let slot = match option.as_str() {
                "--output" if value == "json" => continue,
                "--user-root" => &mut user_root,
                "--id" if restoring => &mut id,
                "--path" if restoring => &mut path,
                "--confirm" if restoring || moving => &mut confirm,
                other => return Err(format!("unsupported option: {other}")),
            };
            if slot.replace(value.as_str()).is_some() {
                return Err(format!("{option} may be given once"));
            }
        }
        let root = match user_root {
            Some(root) => PathBuf::from(root),
            None => crate::user_install::resolve_user_root_path()?,
        };
        if !root.is_absolute() {
            return Err("--user-root must be absolute".to_owned());
        }
        Ok(if restoring {
            let id = id.ok_or("storage backup restore requires --id")?;
            crate::user_install::backup::restore_command(&root, id, path, confirm)
        } else if moving {
            crate::user_install::backup::move_command(&root, confirm)
        } else {
            crate::user_install::backup::list_command(&root)
        })
    })();
    match parsed {
        Ok(result) => emit_action_result(&result),
        Err(message) => failure("ManageHiveBackups", message),
    }
}

/// One item directly under the home folder that may be tidied.
#[derive(Debug, PartialEq, Eq)]
struct HomeCandidate {
    name: String,
    kind: &'static str,
}

/// Items directly under `home`, without operating-system, app, dot-prefixed or Hive items.
fn home_candidates(home: &Path) -> Result<Vec<HomeCandidate>, String> {
    let entries = fs::read_dir(home)
        .map_err(|error| format!("read: cannot list {}: {error}", home.display()))?;
    let mut candidates = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("read: cannot read directory entry: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if hive_core::workspace::is_cleanup_excluded(&name) || is_chosen_backup_folder(home, &name)
        {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|error| format!("read: cannot inspect {name}: {error}"))?;
        let kind = if file_type.is_symlink() {
            "link"
        } else if file_type.is_dir() {
            "folder"
        } else {
            "file"
        };
        candidates.push(HomeCandidate { name, kind });
    }
    candidates.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(candidates)
}

struct HomeOptions {
    home: PathBuf,
    moves: Vec<String>,
    confirm: bool,
    date: String,
}

fn parse_home(arguments: &[String]) -> Result<HomeOptions, String> {
    let (mut home, mut moves, mut confirm, mut date) = (None, Vec::new(), false, None);
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let mut value = || {
            index += 1;
            arguments
                .get(index)
                .cloned()
                .ok_or_else(|| format!("{option} requires a value"))
        };
        match option {
            "--user-root" => home = Some(PathBuf::from(value()?)),
            "--move" => moves.push(value()?),
            "--date" => date = Some(value()?),
            "--output" => {
                if value()? != "json" {
                    return Err("--output accepts only json".to_owned());
                }
            }
            "--confirm" => confirm = true,
            other => return Err(format!("unsupported option: {other}")),
        }
        index += 1;
    }
    let home = match home {
        Some(home) => home,
        None => crate::user_install::resolve_user_root_path()?,
    };
    if !home.is_absolute() {
        return Err("--user-root must be absolute".to_owned());
    }
    if confirm && moves.is_empty() {
        return Err("--confirm needs at least one --move <name>".to_owned());
    }
    let date = date.unwrap_or_else(hive_core::workspace::local_today);
    hive_core::workspace::archive_dir(&home, &date)?;
    Ok(HomeOptions {
        home,
        moves,
        confirm,
        date,
    })
}

/// Move only the named candidates into the archive folder. Every name is checked before the
/// first move; an existing destination is never replaced and nothing is deleted.
fn move_home_items(home: &Path, names: &[String], date: &str) -> Result<Vec<String>, String> {
    let archive = hive_core::workspace::archive_dir(home, date)?;
    let candidates = home_candidates(home)?;
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        let plain = Path::new(name)
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .eq([name.clone()]);
        if !plain || name == "." || name == ".." {
            return Err(format!(
                "--move takes one name directly under the home folder: {name}"
            ));
        }
        if !seen.insert(name.as_str()) {
            return Err(format!("--move names {name} twice"));
        }
        if !candidates.iter().any(|candidate| &candidate.name == name) {
            return Err(format!(
                "{name} is not a cleanup candidate; run `hive storage home --user-root \"{}\"` first",
                home.display()
            ));
        }
        if fs::symlink_metadata(archive.join(name)).is_ok() {
            return Err(format!(
                "{} already exists; nothing was moved",
                archive.join(name).display()
            ));
        }
    }
    fs::create_dir_all(&archive)
        .map_err(|error| format!("read: cannot create {}: {error}", archive.display()))?;
    let mut moved = Vec::new();
    for name in names {
        let destination = archive.join(name);
        if fs::symlink_metadata(&destination).is_ok() {
            return Err(format!(
                "{} appeared during the move; moved so far: {moved:?}",
                destination.display()
            ));
        }
        fs::rename(home.join(name), &destination).map_err(|error| {
            format!("read: cannot move {name}: {error}; moved so far: {moved:?}")
        })?;
        moved.push(destination.to_string_lossy().into_owned());
    }
    Ok(moved)
}

/// `hive storage home`: preview, then move only the items the user picked (OV170-050).
fn run_home(arguments: &[String]) -> ExitCode {
    let options = match parse_home(arguments) {
        Ok(options) => options,
        Err(message) => return failure("TidyHomeFolder", message),
    };
    let archive = hive_core::workspace::archive_dir(&options.home, &options.date)
        .unwrap_or_else(|_| options.home.join(hive_core::workspace::WORKSPACE_DIR));
    if !options.confirm {
        let candidates = match home_candidates(&options.home) {
            Ok(candidates) => candidates,
            Err(message) => return failure("TidyHomeFolder", message),
        };
        let rows: Vec<Value> = candidates
            .iter()
            .map(|candidate| json!({"name": candidate.name, "kind": candidate.kind}))
            .collect();
        return emit_action_result(&result(
            "TidyHomeFolder",
            "hive.storage-home-previewed",
            format!(
                "{PREFIX} {} item(s) directly under the home folder could be moved; nothing changed. Pick names with --move <name> --confirm",
                rows.len()
            ),
            Vec::new(),
            json!({"mode": "preview", "home": options.home, "archive": archive, "candidates": rows, "selected": options.moves}),
        ));
    }
    match move_home_items(&options.home, &options.moves, &options.date) {
        Ok(moved) => emit_action_result(&result(
            "TidyHomeFolder",
            "hive.storage-home-moved",
            format!(
                "{PREFIX} moved {} item(s) to {}; nothing was deleted",
                moved.len(),
                archive.display()
            ),
            moved.clone(),
            json!({"mode": "move", "home": options.home, "archive": archive, "moved": moved}),
        )),
        Err(message) => failure("TidyHomeFolder", message),
    }
}

pub(crate) fn run_prune(arguments: &[String]) -> ExitCode {
    if is_help(arguments) {
        out!("{STORAGE_USAGE}");
        return ExitCode::SUCCESS;
    }
    let options = match parse(arguments, true) {
        Ok(options) => options,
        Err(message) => return failure("PruneStorage", message),
    };
    let confirm = options.mode == Some("confirm");
    let mut report = match crate::usage_monitor::prune_unused(&options.user_root, confirm) {
        Ok(report) => report,
        Err(error) => {
            return emit_action_result(&ActionResult {
                schema_version: 1,
                action: "PruneStorage",
                status: error.status(),
                exit_code: error.exit_code(),
                code: "hive.storage-prune-refused",
                message: format!("{PREFIX} {}", error.message()),
                changed_paths: Vec::new(),
                evidence: Vec::new(),
                next_action: Some(
                    "inspect `hive usage monitor status`; nothing was removed".into(),
                ),
                data: None,
            });
        }
    };
    // The same rules the automatic cleanup applies before ordinary commands.
    crate::cleanup::run(
        &crate::cleanup::Roots::for_user_root(&options.user_root),
        std::time::SystemTime::now(),
        confirm,
        usize::MAX,
    )
    .merge_into(&mut report);
    let list = |key: &str| report[key].as_array().cloned().unwrap_or_default();
    let (candidates, removed, skipped) = (list("candidates"), list("removed"), list("skipped"));
    let changed = removed
        .iter()
        .filter_map(|path| path.as_str().map(str::to_owned))
        .collect();
    emit_action_result(&result(
        "PruneStorage",
        if confirm {
            "hive.storage-pruned"
        } else {
            "hive.storage-prune-previewed"
        },
        if confirm {
            format!(
                "{PREFIX} {} removed, {} skipped",
                removed.len(),
                skipped.len()
            )
        } else {
            format!(
                "{PREFIX} {} cleanup candidate(s) listed; nothing changed",
                candidates.len()
            )
        },
        changed,
        json!({"mode":options.mode,"report":report}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str, bytes: &[u8]) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn storage_categories_sum_to_every_regular_file_byte() {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), ".hive/knowledge/Wiki/a.md", &[1; 100]);
        write(root.path(), ".hive/index/hive.sqlite3", &[2; 200]);
        write(root.path(), ".hive/index/vector/v.bin", &[3; 300]);
        write(root.path(), ".hive/backups/user-install/b.tar", &[4; 400]);
        write(root.path(), ".hive/config/user-setup.yml", &[5; 50]);
        write(
            root.path(),
            ".hive/runtime/usage-monitor/bin/hive-a.exe",
            &[6; 10],
        );
        let (categories, total) = measure(root.path()).unwrap();
        let by_name = |name: &str| categories.iter().find(|row| row.0 == name).unwrap().1;
        assert_eq!(by_name("knowledge"), 100);
        assert_eq!(by_name("index"), 200);
        assert_eq!(by_name("vector"), 300);
        assert_eq!(by_name("backups"), 400);
        assert_eq!(by_name("monitor-binaries"), 10);
        assert_eq!(by_name("other"), 50);
        assert_eq!(categories.iter().map(|row| row.1).sum::<u64>(), total);
        assert_eq!(total, 1060);
    }

    /// OV170-464: lock and temporary files of other commands come and go during the walk.
    #[test]
    fn files_that_disappear_meanwhile_do_not_stop_the_measurement() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = tempfile::tempdir().unwrap();
        write(root.path(), ".hive/index/hive.sqlite3", &[2; 200]);
        let index = root.path().join(".hive/index");
        let done = AtomicBool::new(false);
        let failures = std::thread::scope(|scope| {
            for writer in 0..3 {
                let (index, done) = (&index, &done);
                scope.spawn(move || {
                    while !done.load(Ordering::Relaxed) {
                        for number in 0..20 {
                            let lock = index.join(format!(".lock-{writer}-{number}"));
                            // A virus scanner may hold a file for a moment; the next round retries.
                            let _ = fs::write(&lock, b"x");
                            let _ = fs::remove_file(&lock);
                        }
                    }
                });
            }
            let failures = (0..60)
                .filter_map(|_| measure(root.path()).err())
                .collect::<Vec<_>>();
            done.store(true, Ordering::Relaxed);
            failures
        });
        assert_eq!(failures, Vec::<String>::new());
    }

    fn home_fixture() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        for folder in [
            "AppData",
            "OneDrive",
            "OneDrive - Company",
            "Library",
            "Documents",
            ".claude",
            "hive-workspace",
            "hive-backups",
            "des-temp",
            "hive-012-screen",
        ] {
            fs::create_dir_all(home.path().join(folder)).unwrap();
        }
        for file in [
            "NTUSER.DAT",
            "ntuser.dat.LOG1",
            ".gitconfig",
            "SCHEDULE_HANDOFF_CC.md",
            "codex-bank-reset-check.ps1",
        ] {
            fs::write(home.path().join(file), "x").unwrap();
        }
        home
    }

    #[test]
    fn home_preview_lists_no_excluded_items() {
        let home = home_fixture();
        let names: Vec<String> = home_candidates(home.path())
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.name)
            .collect();
        assert_eq!(
            names,
            [
                "SCHEDULE_HANDOFF_CC.md",
                "codex-bank-reset-check.ps1",
                "des-temp",
                "hive-012-screen"
            ]
        );
    }

    #[test]
    fn home_move_moves_only_selected_items_and_deletes_nothing() {
        let home = home_fixture();
        let before = home_candidates(home.path()).unwrap().len();
        let moved = move_home_items(
            home.path(),
            &["des-temp".to_owned(), "SCHEDULE_HANDOFF_CC.md".to_owned()],
            "2026-11-29",
        )
        .unwrap();
        assert_eq!(moved.len(), 2);
        let archive = home.path().join("hive-workspace/_archive-2026-11-29");
        assert!(archive.join("des-temp").is_dir());
        assert_eq!(
            fs::read_to_string(archive.join("SCHEDULE_HANDOFF_CC.md")).unwrap(),
            "x"
        );
        assert!(!home.path().join("des-temp").exists());
        assert!(home.path().join("hive-012-screen").is_dir());
        assert!(home.path().join("codex-bank-reset-check.ps1").is_file());
        assert_eq!(home_candidates(home.path()).unwrap().len(), before - 2);
        // Excluded, missing, nested and repeated names are refused before anything moves.
        for refused in [
            vec!["AppData".to_owned()],
            vec![".claude".to_owned()],
            vec!["NTUSER.DAT".to_owned()],
            vec!["missing".to_owned()],
            vec!["Documents/x".to_owned()],
            vec!["..".to_owned()],
            vec!["hive-012-screen".to_owned(), "hive-012-screen".to_owned()],
            vec!["hive-012-screen".to_owned(), "AppData".to_owned()],
        ] {
            assert!(
                move_home_items(home.path(), &refused, "2026-11-29").is_err(),
                "{refused:?}"
            );
            assert!(home.path().join("hive-012-screen").is_dir());
            assert!(home.path().join("AppData").is_dir());
        }
        // An existing archive entry is never replaced.
        fs::create_dir_all(archive.join("hive-012-screen")).unwrap();
        assert!(
            move_home_items(home.path(), &["hive-012-screen".to_owned()], "2026-11-29").is_err()
        );
        assert!(home.path().join("hive-012-screen").is_dir());
    }

    #[test]
    fn home_options_require_names_before_confirm() {
        let root = |extra: &[&str]| {
            let home = if cfg!(windows) {
                r"C:\Users\u"
            } else {
                "/home/u"
            };
            let mut arguments = vec!["--user-root".to_owned(), home.to_owned()];
            arguments.extend(extra.iter().map(|value| (*value).to_owned()));
            arguments
        };
        assert!(parse_home(&root(&["--confirm"])).is_err());
        assert!(parse_home(&root(&["--date", "2026-02-30x"])).is_err());
        let options = parse_home(&root(&[
            "--move",
            "a",
            "--move",
            "b",
            "--confirm",
            "--date",
            "2026-11-29",
        ]))
        .unwrap();
        assert_eq!(options.moves, ["a", "b"]);
        assert!(options.confirm);
        assert!(!parse_home(&root(&[])).unwrap().confirm);
    }

    #[test]
    fn prune_requires_an_explicit_mode() {
        assert!(parse(&[], true).is_err());
        assert!(parse(&["--dry-run".into(), "--confirm".into()], true).is_err());
        assert!(is_help(&["--help".into()]));
    }
}
