//! User-facing removal requires a stable, displayed inventory. Internal repair stays separate.
use super::{
    capability_parent, deactivation, emit_action_result, failure, file_permissions, host_state,
    host_uninstall_root, io_internal, open_canonical_user_root, owned_path_exists, parse_uninstall,
    pending_host, portable, read_installed_manifest, read_optional_regular, selected_host,
    user_edits, FilePermissions, InstallError, UserHost, UserUninstallArguments, UNINSTALL_FILES,
    UNINSTALL_TREES,
};
use crate::usage::{CommandRunner, SystemCommandRunner};
use crate::ActionResult;
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;
use std::io::{BufRead, IsTerminal, Write};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, io,
    path::{Path, PathBuf},
    process::ExitCode,
};
mod in_use;
mod remaining;
mod removal;
mod repair;
pub(crate) use remaining::lines as remaining_lines;
pub(super) use removal::complete_helper;
pub(crate) use removal::unfinished_notice;
pub(crate) use repair::QUARANTINED;

const PRESERVED: &[&str] = &[
    ".hive/knowledge",
    ".hive/history",
    ".hive/backups",
    "hive-backups",
    ".hive/config/user-setup.yml",
    ".hive/config/user-feature-answers.yml",
    ".hive/config/user-preferences.json",
    ".hive/config/setup-progress",
    "project-source-files",
    "foreign-content-outside-Hive-markers",
    ".hive/config/projects.yml",
    ".hive/runtime/usage-monitor/config.json",
    ".hive/runtime/usage-monitor/disable.json",
    ".hive/runtime/usage-monitor/control.lock",
    ".hive/runtime/usage-monitor/controller.lock",
];

struct Request {
    target: UserUninstallArguments,
    dry_run: bool,
    confirmed: bool,
    json: bool,
    resume: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    kind: String,
    digest: Option<String>,
    after_digest: Option<String>,
    permissions: Option<FilePermissions>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    root: PathBuf,
    /// Device and inode numbers written by 0.16 and earlier. Never written again (upgrade
    /// contract U5); kept in place only so an old plan keeps its digest.
    #[serde(
        default,
        rename = "root_identity",
        skip_serializing_if = "Option::is_none"
    )]
    legacy_root_identity: Option<serde_json::Value>,
    entries: BTreeMap<String, Entry>,
    hosts: Vec<UserHost>,
    monitor: Value,
    /// Host settings entries Hive added and uninstall reverts (OV170-043).
    host_settings: Value,
    core: Value,
    native: Vec<deactivation::Plan>,
    preserved: Vec<String>,
    /// Hosts whose damaged record or interrupted install is repaired first (OV170-324): what
    /// will happen in a plan that waits for consent, what happened in a plan being applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    repairs: Vec<repair::Repair>,
    /// Files the user added to a plugin copy that Claude Code or Codex deletes with its
    /// registration. A copy of each is saved first (OV170-420).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    app_files: Vec<(UserHost, String)>,
}

fn parse(arguments: &[String]) -> Result<Request, InstallError> {
    let (mut dry_run, mut confirmed, mut json) = (false, false, false);
    let mut resume = None;
    let mut filtered = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--dry-run" if !dry_run => dry_run = true,
            "--confirm" if !confirmed => confirmed = true,
            "--resume" if resume.is_none() => {
                let id = arguments
                    .get(index + 1)
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or_else(|| {
                        InstallError::Input("--resume needs a removal operation ID".into())
                    })?;
                resume = Some(id.clone());
                index += 1;
            }
            "--output" if !json => {
                if arguments.get(index + 1).map(String::as_str) != Some("json") {
                    return Err(InstallError::Input(
                        "uninstall --output must be json".into(),
                    ));
                }
                json = true;
                index += 1;
            }
            "--user-root" => {
                let path = arguments
                    .get(index + 1)
                    .ok_or_else(|| InstallError::Input("missing user root".into()))?;
                filtered.extend([arguments[index].clone(), path.clone()]);
                index += 1;
            }
            option => {
                return Err(InstallError::Input(format!(
                    "unknown or duplicate uninstall option: {option}"
                )))
            }
        }
        index += 1;
    }
    if dry_run && (confirmed || resume.is_some()) {
        return Err(InstallError::Input(
            "--dry-run conflicts with --confirm or --resume".into(),
        ));
    }
    Ok(Request {
        target: parse_uninstall(&filtered)?,
        dry_run,
        confirmed,
        json,
        resume,
    })
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let mut reader = io::stdin().lock();
    let mut writer = crate::console::stderr();
    let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
    let result = parse(arguments)
        .and_then(|request| {
            execute(
                &request,
                interactive,
                &mut reader,
                &mut writer,
                &SystemCommandRunner,
            )
        })
        .unwrap_or_else(|error| failure("UninstallHiveUser", &error));
    emit_action_result(&result)
}

fn entry(
    root: &Dir,
    path: &Path,
    kind: &'static str,
    entries: &mut BTreeMap<String, Entry>,
) -> Result<(), InstallError> {
    let name = portable(path);
    if !inventoried(&name) {
        return Ok(());
    }
    if entries.len() >= 16_384 {
        return Err(InstallError::Conflict(
            "removal inventory exceeds its entry limit".into(),
        ));
    }
    let bytes = match read_optional_regular(root, path, 128 * 1024 * 1024) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(()),
        Err(_) if vanished(root, path) => return Ok(()),
        Err(error) => return Err(error),
    };
    let after = if kind == "marker" {
        Some(sha256_digest(&deactivation::without_marker(&bytes)?))
    } else {
        None
    };
    let kind = if matches!(
        name.as_str(),
        ".hive/runtime/usage-monitor/config.json" | ".hive/runtime/usage-monitor/disable.json"
    ) {
        "preserved"
    } else {
        kind
    };
    let permissions = match file_permissions(root, path) {
        Ok(value) => value,
        Err(_) if vanished(root, path) => return Ok(()),
        Err(error) => return Err(error),
    };
    entries.insert(
        name,
        Entry {
            kind: kind.into(),
            digest: Some(sha256_digest(&bytes)),
            after_digest: after,
            permissions: Some(permissions),
        },
    );
    Ok(())
}

/// Lock files of the usage monitor. The monitor holds a byte-range lock on them while it runs,
/// and Windows then refuses every read from another process (os error 33). Uninstall previews
/// while the monitor still runs, so it never reads them; they hold no bytes worth verifying.
const MONITOR_LOCKS: [&str; 3] = [
    ".hive/runtime/usage-monitor/control.lock",
    ".hive/runtime/usage-monitor/controller.lock",
    ".hive/runtime/usage-monitor/state.lock",
];

/// Whether an entry's bytes belong in the confirmed inventory and its digest.
/// Live monitor locks and observations stay out: a running monitor locks, rewrites or removes
/// them at any time. Apply removes the observations and the state lock by name.
fn inventoried(name: &str) -> bool {
    !MONITOR_LOCKS.contains(&name) && !MONITOR_VOLATILE.contains(&name)
}

/// Monitor observations that the running monitor may replace or remove at any time.
pub(super) const MONITOR_VOLATILE: [&str; 2] = [
    ".hive/runtime/usage-monitor/state.json",
    ".hive/runtime/usage-monitor/startup.json",
];

/// True when an entry disappeared after it was listed; there is nothing left to remove.
fn vanished(root: &Dir, path: &Path) -> bool {
    match capability_parent(root, path, false) {
        Ok(None) => true,
        Ok(Some((parent, name))) => matches!(
            parent.symlink_metadata(&name),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        ),
        Err(_) => false,
    }
}

fn tree(
    root: &Dir,
    path: &Path,
    entries: &mut BTreeMap<String, Entry>,
    skip: &BTreeSet<String>,
) -> Result<(), InstallError> {
    if skip.contains(&portable(path)) {
        return Ok(());
    }
    let Some((parent, name)) = capability_parent(root, path, false)? else {
        return Ok(());
    };
    let metadata = match parent.symlink_metadata(&name) {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_internal("inspect removal inventory", path, e)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(InstallError::Conflict(format!(
            "removal directory is unsafe: {}",
            path.display()
        )));
    }
    if entries.len() >= 16_384 {
        return Err(InstallError::Conflict(
            "removal inventory exceeds its entry limit".into(),
        ));
    }
    let directory = match parent.open_dir_nofollow(&name) {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_internal("pin removal directory", path, e)),
    };
    entries.insert(
        portable(path),
        Entry {
            kind: "directory".into(),
            digest: None,
            after_digest: None,
            permissions: None,
        },
    );
    for child in directory
        .entries()
        .map_err(|e| io_internal("list removal directory", path, e))?
    {
        let child = child.map_err(|e| io_internal("read removal entry", path, e))?;
        let relative = path.join(child.file_name());
        // Any Hive command may make this empty lock at any moment, removal itself included.
        if skip.contains(&portable(&relative)) || relative == Path::new(crate::run::RUNTIME_LOCK) {
            continue;
        }
        // A running usage monitor may replace or remove its own runtime files
        // between listing and inspection; a vanished entry has nothing to remove.
        let metadata = match directory.symlink_metadata(child.file_name()) {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_internal("inspect removal entry", &relative, e)),
        };
        if metadata.file_type().is_symlink() {
            return Err(InstallError::Conflict(format!(
                "removal entry is a symlink: {}",
                relative.display()
            )));
        }
        if metadata.is_dir() {
            tree(root, &relative, entries, skip)?;
        } else if metadata.is_file() {
            entry(root, &relative, "file", entries)?;
        } else {
            return Err(InstallError::Conflict(
                "removal entry is not a regular file or directory".into(),
            ));
        }
    }
    Ok(())
}

/// `repaired` names the hosts [`repair::apply`] just put in order; their files are proven.
fn preview(
    arguments: &UserUninstallArguments,
    executable: &Path,
    repaired: &[UserHost],
    runner: &impl CommandRunner,
) -> Result<Preview, InstallError> {
    #[cfg(test)]
    tests::PREVIEWS.set(tests::PREVIEWS.get() + 1);
    let root = &arguments.root_cap;
    let mut entries = BTreeMap::new();
    let mut hosts = Vec::new();
    let mut repairs = Vec::new();
    // Kept in its place, or moved to the backups and the quarantine before the removal.
    let mut skip = BTreeSet::new();
    for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
        if let Some(planned) = repair::plan(arguments, host, repaired.contains(&host), runner)? {
            hosts.push(host);
            skip.extend(planned.skipped());
            for path in planned.removed() {
                entry(root, Path::new(path), "file", &mut entries)?;
            }
            repair::guidance(root, host, &mut entries)?;
            repairs.push(planned);
            continue;
        }
        if repaired.contains(&host) {
            repair::guidance(root, host, &mut entries)?;
        }
        let path = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
        let manifest = read_installed_manifest(root, &path, host)?;
        if let Some(manifest) = manifest {
            // `deactivation::preview` below builds and checks this host's install plan.
            hosts.push(host);
            for owned in manifest.entries {
                let path = Path::new(&owned.path);
                if path.starts_with(".hive/knowledge") {
                    continue;
                }
                let kind = if owned.ownership == "shared-marker" {
                    "marker"
                } else {
                    "file"
                };
                entry(root, path, kind, &mut entries)?;
            }
        } else if owned_path_exists(root, host_uninstall_root(host))? {
            return Err(InstallError::Conflict(
                "host source has no ownership manifest; preserved".into(),
            ));
        }
    }
    for path in crate::user_setup::verified_uninstall_projection_paths(root)
        .map_err(|e| InstallError::Conflict(e.message().into()))?
    {
        entry(root, &path, "file", &mut entries)?;
    }
    for path in UNINSTALL_TREES {
        tree(root, Path::new(path), &mut entries, &skip)?;
    }
    for path in UNINSTALL_FILES
        .iter()
        .filter(|path| **path != ".hive/config/projects.yml")
    {
        entry(root, Path::new(path), "file", &mut entries)?;
    }
    let monitor = crate::usage_monitor::inspect_saved_choice(&arguments.user_root)
        .map_err(|e| InstallError::Conflict(e.message().into()))?;
    let host_settings = crate::user_setup::host_settings_ledger::uninstall_preview(root)
        .map_err(InstallError::Conflict)?;
    let core = crate::update_activation::uninstall_owner_preview(executable)
        .unwrap_or_else(|reason| json!({"owner":"unverified","preserved":true,"reason":reason}));
    let selected = hosts
        .iter()
        .filter(|host| !repairs.iter().any(|repair| repair.host == **host))
        .map(|host| selected_host(*host))
        .collect::<Vec<_>>();
    let native = deactivation::preview_repaired(&arguments.user_root, &selected, repaired, runner)
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?;
    Ok(Preview {
        root: arguments.user_root.clone(),
        legacy_root_identity: None,
        entries,
        hosts,
        monitor: json!(monitor),
        host_settings,
        core,
        native,
        preserved: preserved(&arguments.user_root),
        repairs,
        app_files: user_edits::HOSTS
            .into_iter()
            .flat_map(|host| {
                let files = user_edits::saved::unsaved(root, host);
                files.into_iter().map(move |path| (host, path))
            })
            .collect(),
    })
}

/// What removal keeps. A backup folder the user chose (OV170-109) is named too; removal never
/// enters it, wherever it is.
fn preserved(user_root: &Path) -> Vec<String> {
    let mut kept: Vec<String> = PRESERVED.iter().map(|s| (*s).to_owned()).collect();
    if let Ok(location @ super::backup::BackupLocation::Custom(_)) =
        super::backup::location::load_path(user_root)
    {
        kept.push(location.label());
    }
    kept
}

fn digest(preview: &Preview) -> Result<String, InstallError> {
    serde_json::to_vec(preview)
        .map(|bytes| sha256_digest(&bytes))
        .map_err(|e| InstallError::Internal(e.to_string()))
}

fn verify(
    arguments: &UserUninstallArguments,
    executable: &Path,
    expected: &Preview,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    let (user_root, root_cap) = open_canonical_user_root(&arguments.user_root)?;
    let current = preview(
        &UserUninstallArguments {
            user_root,
            root_cap,
        },
        executable,
        &[],
        runner,
    )?;
    if digest(&current)? != digest(expected)? {
        return Err(InstallError::Conflict(
            "removal inventory changed after confirmation; nothing was removed".into(),
        ));
    }
    Ok(())
}

fn report(
    preview: &Preview,
    status: &'static str,
    code: &'static str,
    exit_code: u8,
    ko: bool,
) -> Result<ActionResult, InstallError> {
    let mut result = ActionResult {
        schema_version: 1,
        action: "UninstallHiveUser",
        status,
        code,
        exit_code,
        message: if ko {
            "제거 대상과 보존 자료 확인. 아직 삭제한 항목은 없습니다."
        } else {
            "Removal and preservation inspected. Nothing has been removed."
        }
        .into(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(
            json!({"preview":preview,"preview_digest":digest(preview)?,"confirmation_required":true}),
        ),
    };
    let mut planned = preview.app_files.clone();
    planned.extend(preview.repairs.iter().flat_map(repair::Repair::changed));
    user_edits::saved::name_planned(&planned, ko, &mut result);
    user_edits::saved::name_kept(&preview.root, ko, false, &mut result);
    Ok(result)
}

/// The human listing of a removal plan: what goes, what stays, the monitor and the program.
fn describe(plan: &Preview, ko: bool, writer: &mut impl Write) -> Result<(), InstallError> {
    writeln!(writer, "{}", if ko { "제거 대상:" } else { "Remove:" })
        .map_err(|e| InstallError::Internal(e.to_string()))?;
    for (path, entry) in plan
        .entries
        .iter()
        .filter(|(_, entry)| entry.kind != "preserved")
    {
        writeln!(writer, "  {path} ({})", entry.kind)
            .map_err(|e| InstallError::Internal(e.to_string()))?;
    }
    for repair in &plan.repairs {
        writeln!(writer, "{}", repair.line(ko))
            .map_err(|e| InstallError::Internal(e.to_string()))?;
    }
    for owner in crate::user_setup::host_settings_ledger::previewed_owners(&plan.host_settings) {
        writeln!(
            writer,
            "  .claude/settings.json ({}: {owner})",
            if ko {
                "Hive 추가 설정 되돌림"
            } else {
                "revert Hive's entries"
            }
        )
        .map_err(|e| InstallError::Internal(e.to_string()))?;
    }
    writeln!(
        writer,
        "{} {}",
        if ko { "보존:" } else { "Preserve:" },
        plan.preserved.join(", ")
    )
    .map_err(|e| InstallError::Internal(e.to_string()))?;
    writeln!(
        writer,
        "{}",
        match (ko, plan.monitor["configured"] == true) {
            (true, true) => "먼저 이 사용자 폴더의 Hive 감시를 종료합니다.",
            (true, false) => "등록된 감시가 없습니다.",
            (false, true) => "Stop the owned Hive monitor before removal.",
            (false, false) => "No monitor is registered.",
        }
    )
    .map_err(|e| InstallError::Internal(e.to_string()))?;
    writeln!(
        writer,
        "{} {}",
        if ko {
            "프로그램 본체:"
        } else {
            "Program:"
        },
        plan.core["executable"].as_str().unwrap_or(if ko {
            "설치 주체 확인 못함. 본체 보존"
        } else {
            "owner unverified; program preserved"
        })
    )
    .map_err(|e| InstallError::Internal(e.to_string()))?;
    Ok(())
}

/// A file that another program holds open stops the command with a plain result, never as an
/// internal error (OV170-422).
fn execute(
    request: &Request,
    interactive: bool,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    // Before the first change, or the app's own command would stop half way through its folder.
    // A removal that goes on names the file itself.
    let held = if request.dry_run || request.resume.is_some() {
        Vec::new()
    } else {
        pending_host::undeletable(&request.target.user_root)
    };
    if !held.is_empty() {
        return Ok(in_use::refused(&request.target, &held));
    }
    match execute_free(request, interactive, reader, writer, runner) {
        Err(error) if host_state::file_locked_or_busy(error.message()) => Ok(in_use::refused(
            &request.target,
            &in_use::held_by(&request.target, &error),
        )),
        result => result,
    }
}

fn execute_free(
    request: &Request,
    interactive: bool,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    if let Some(id) = &request.resume {
        return removal::resume(&request.target, id, runner);
    }
    let executable = env::current_exe().map_err(|e| InstallError::Internal(e.to_string()))?;
    let plan = preview(&request.target, &executable, &[], runner)?;
    let language = crate::user_setup::load_operational_config(&request.target.root_cap)
        .map_err(|e| InstallError::Conflict(e.message().into()))?
        .map(|config| config.interface_language);
    let mut ko = language == Some(crate::user_setup::InterfaceLanguage::Ko);
    if !request.json {
        if language.is_none() && interactive {
            writeln!(writer, "언어 / Language: 1 한국어 · 2 English")
                .map_err(|e| InstallError::Internal(e.to_string()))?;
            writer
                .flush()
                .map_err(|e| InstallError::Internal(e.to_string()))?;
            let mut answer = String::new();
            reader
                .read_line(&mut answer)
                .map_err(|e| InstallError::Input(e.to_string()))?;
            match answer.trim() {
                "1" => ko = true,
                "2" => ko = false,
                _ => return report(&plan, "needs-input", "hive.uninstall-needs-input", 2, ko),
            }
        }
        describe(&plan, ko, writer)?;
    }
    if request.dry_run {
        return report(&plan, "success", "hive.uninstall-preview", 0, ko);
    }
    if !request.confirmed {
        if !interactive || request.json {
            return report(&plan, "needs-input", "hive.uninstall-needs-input", 2, ko);
        }
        write!(
            writer,
            "{}",
            if ko {
                "이 목록을 제거할까요? [예/아니요, 기본 아니요] "
            } else {
                "Remove this inventory? [yes/no, default no] "
            }
        )
        .map_err(|e| InstallError::Internal(e.to_string()))?;
        writer
            .flush()
            .map_err(|e| InstallError::Internal(e.to_string()))?;
        let mut answer = String::new();
        reader
            .read_line(&mut answer)
            .map_err(|e| InstallError::Input(e.to_string()))?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes" | "예") {
            return report(&plan, "success", "hive.uninstall-declined", 0, ko);
        }
    }
    // `start` compares the confirmed plan with a fresh inventory under the setup lock, before
    // its first write. A second comparison here only doubled that work (OV170-291).
    removal::start(&request.target, plan, ko, runner)
}

/// Runs the command like a script would, with the host programs of a test.
#[cfg(test)]
pub(super) fn run_for_test(
    root: &Path,
    flag: &str,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let arguments = [
        "--user-root",
        &root.to_string_lossy(),
        flag,
        "--output",
        "json",
    ]
    .map(str::to_owned);
    execute(
        &parse(&arguments)?,
        false,
        &mut io::empty(),
        &mut io::sink(),
        runner,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs, io::Cursor};

    thread_local! {
        /// How often this test thread took the whole removal inventory.
        pub(super) static PREVIEWS: Cell<u32> = const { Cell::new(0) };
    }

    fn request(root: &Path, flags: &[&str]) -> Request {
        parse(
            &[
                vec!["--user-root".into(), root.to_string_lossy().into_owned()],
                flags.iter().map(|s| (*s).to_owned()).collect(),
            ]
            .concat(),
        )
        .unwrap()
    }

    #[test]
    fn preview_missing_consent_and_terminal_no_or_eof_never_write() {
        for (flags, interactive, input, code) in [
            (
                vec!["--dry-run", "--output", "json"],
                false,
                "yes\n",
                "hive.uninstall-preview",
            ),
            (
                vec!["--output", "json"],
                true,
                "yes\n",
                "hive.uninstall-needs-input",
            ),
            (vec![], false, "yes\n", "hive.uninstall-needs-input"),
            (vec![], true, "1\nno\n", "hive.uninstall-declined"),
            (vec![], true, "2\n", "hive.uninstall-declined"),
        ] {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join("foreign.txt"), b"keep").unwrap();
            let result = execute(
                &request(root.path(), &flags),
                interactive,
                &mut Cursor::new(input),
                &mut Vec::new(),
                &SystemCommandRunner,
            )
            .unwrap();
            assert_eq!(result.code, code);
            assert_eq!(result.changed_paths, Vec::<String>::new());
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
            assert_eq!(fs::read(root.path().join("foreign.txt")).unwrap(), b"keep");
        }
    }

    #[test]
    fn consent_binds_file_content_new_entries_and_physical_root() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".hive/index");
        fs::create_dir_all(&config).unwrap();
        let file = config.join("derived.db");
        fs::write(&file, b"before").unwrap();
        let req = request(root.path(), &["--dry-run"]);
        let absent = root.path().join("no-program");
        let plan = preview(&req.target, &absent, &[], &SystemCommandRunner).unwrap();
        verify(&req.target, &absent, &plan, &SystemCommandRunner).unwrap();
        fs::write(&file, b"after").unwrap();
        assert!(verify(&req.target, &absent, &plan, &SystemCommandRunner).is_err());
        fs::write(&file, b"before").unwrap();
        fs::write(config.join("new.db"), b"new").unwrap();
        assert!(verify(&req.target, &absent, &plan, &SystemCommandRunner).is_err());
        let other = tempfile::tempdir().unwrap();
        assert!(verify(
            &request(other.path(), &[]).target,
            &absent,
            &plan,
            &SystemCommandRunner
        )
        .is_err());
        assert_eq!(fs::read(file).unwrap(), b"before");
    }

    #[test]
    fn a_change_after_the_shown_plan_stops_the_removal_before_its_first_write() {
        let root = tempfile::tempdir().unwrap();
        let index = root.path().join(".hive/index");
        fs::create_dir_all(&index).unwrap();
        let file = index.join("derived.db");
        fs::write(&file, b"before").unwrap();
        let req = request(root.path(), &["--confirm"]);
        let plan = preview(
            &req.target,
            &env::current_exe().unwrap(),
            &[],
            &SystemCommandRunner,
        )
        .unwrap();
        fs::write(&file, b"after").unwrap();
        let refused = removal::start(&req.target, plan, false, &SystemCommandRunner)
            .err()
            .unwrap();
        assert!(refused.message().contains("nothing was removed"));
        assert_eq!(fs::read(&file).unwrap(), b"after");
        assert!(!root.path().join(".hive/history").exists());
        assert!(!root.path().join("hive-backups").exists());
    }

    #[test]
    fn a_legacy_plan_with_a_device_identity_keeps_its_digest_and_new_plans_omit_it() {
        let root = tempfile::tempdir().unwrap();
        let req = request(root.path(), &["--dry-run"]);
        let absent = root.path().join("no-program");
        let plan = preview(&req.target, &absent, &[], &SystemCommandRunner).unwrap();
        let fresh = serde_json::to_vec(&plan).unwrap();
        assert!(!String::from_utf8_lossy(&fresh).contains("root_identity"));
        // A 0.16 receipt stored device and inode numbers. It still parses, and writing it
        // back yields the same bytes, so `preview_digest` keeps matching (upgrade contract U5).
        let mut legacy = plan.clone();
        legacy.legacy_root_identity = Some(json!([66_311, 4_194_305]));
        let stored = serde_json::to_vec(&legacy).unwrap();
        let parsed: Preview = serde_json::from_slice(&stored).unwrap();
        assert_eq!(serde_json::to_vec(&parsed).unwrap(), stored);
        assert_eq!(digest(&parsed).unwrap(), sha256_digest(&stored));
        // A same-path check never compares the old identity.
        verify(&req.target, &absent, &plan, &SystemCommandRunner).unwrap();
    }

    #[test]
    fn confirmed_uninstall_reverts_both_host_settings_owners_and_clears_the_ledger() {
        let root = tempfile::tempdir().unwrap();
        crate::user_setup::host_settings_ledger::seed_both_owners_for_test(root.path());
        let ledger = root
            .path()
            .join(crate::user_setup::host_settings_ledger::LEDGER_PATH);
        let preview = execute(
            &request(root.path(), &["--dry-run", "--output", "json"]),
            false,
            &mut Cursor::new(""),
            &mut Vec::new(),
            &SystemCommandRunner,
        )
        .unwrap();
        let owners = &preview.data.as_ref().unwrap()["preview"]["host_settings"]["owners"];
        assert_eq!(owners[0]["owner"], "claude-browser-deny");
        assert_eq!(owners[1]["owner"], "claude-statusline");
        assert!(ledger.exists());

        PREVIEWS.set(0);
        let removed = execute(
            &request(root.path(), &["--confirm", "--output", "json"]),
            false,
            &mut Cursor::new(""),
            &mut Vec::new(),
            &SystemCommandRunner,
        )
        .unwrap();
        // Once to show and once under the lock: each inventory reads every owned file and asks
        // every host program, so a third one made removal needlessly slow (OV170-291).
        assert_eq!(PREVIEWS.get(), 2);
        let data = removed.data.unwrap();
        assert_eq!(
            data["host_settings"],
            json!({"reverted": ["claude-browser-deny", "claude-statusline"], "left": []}),
            "{data}"
        );
        assert_eq!(data["steps"]["host_settings"], "reverted");
        let settings: Value =
            serde_json::from_slice(&fs::read(root.path().join(".claude/settings.json")).unwrap())
                .unwrap();
        assert!(settings.get("statusLine").is_none(), "{settings}");
        assert_eq!(settings["permissions"]["deny"], json!(["Bash(rm:*)"]));
        assert_eq!(settings["model"], "opus");
        assert!(!ledger.exists());
    }

    #[test]
    fn inventory_skips_only_live_monitor_locks_and_observations() {
        for name in MONITOR_LOCKS.iter().chain(MONITOR_VOLATILE.iter()) {
            assert!(!inventoried(name), "{name}");
        }
        for name in [
            ".hive/runtime/usage-monitor/program.bin",
            ".hive/runtime/usage-monitor/config.json",
            ".hive/runtime/usage-monitor/state.lock.bak",
            ".hive/runtime/other/state.lock",
            ".hive/index/hive.sqlite3",
        ] {
            assert!(inventoried(name), "{name}");
        }
    }

    #[test]
    fn preview_never_reads_a_monitor_lock_held_by_a_running_monitor() {
        let root = tempfile::tempdir().unwrap();
        let monitor = root.path().join(".hive/runtime/usage-monitor");
        fs::create_dir_all(&monitor).unwrap();
        fs::write(monitor.join("program.bin"), b"monitor program").unwrap();
        let mut held = Vec::new();
        for name in ["state.lock", "control.lock", "controller.lock"] {
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(monitor.join(name))
                .unwrap();
            file.try_lock().unwrap();
            held.push(file);
        }
        // Windows refuses reads of a byte-range locked file, as in the CI failure.
        #[cfg(windows)]
        assert!(fs::read(monitor.join("state.lock")).is_err());
        let req = request(root.path(), &["--dry-run"]);
        let absent = root.path().join("no-program");
        let plan = preview(&req.target, &absent, &[], &SystemCommandRunner).unwrap();
        assert!(plan
            .entries
            .contains_key(".hive/runtime/usage-monitor/program.bin"));
        for lock in MONITOR_LOCKS {
            assert!(!plan.entries.contains_key(lock), "{lock}");
        }
        verify(&req.target, &absent, &plan, &SystemCommandRunner).unwrap();
        drop(held);
    }

    #[test]
    fn malformed_owned_projection_and_unsupported_flags_are_refused_without_deletion() {
        let root = tempfile::tempdir().unwrap();
        for flags in [
            vec!["--full"],
            vec!["--purge"],
            vec!["--confirm", "--confirm"],
            vec!["--dry-run", "--confirm"],
        ] {
            let args = [
                vec![
                    "--user-root".into(),
                    root.path().to_string_lossy().into_owned(),
                ],
                flags.into_iter().map(str::to_owned).collect(),
            ]
            .concat();
            assert!(parse(&args).is_err());
        }
        let config = root.path().join(".hive/config");
        fs::create_dir_all(&config).unwrap();
        let manifest = config.join("user-projection.json");
        // The exact ledger path is obtained from the existing owner, not inferred from content.
        fs::write(&manifest, b"unrelated").unwrap();
        let path = root.path().join(".hive/install/user-projection.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"invalid owned ledger").unwrap();
        let req = request(root.path(), &["--dry-run"]);
        assert!(preview(
            &req.target,
            &root.path().join("none"),
            &[],
            &SystemCommandRunner
        )
        .is_err());
        assert_eq!(fs::read(path).unwrap(), b"invalid owned ledger");
    }
}
