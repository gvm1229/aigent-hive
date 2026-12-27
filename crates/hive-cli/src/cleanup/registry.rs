//! The Hades marker registry (`.hive/state/hades-registry.json` under the user root).
//!
//! Hades removes an agent worktree or a scratch folder only when an entry here names it. Hive
//! never infers the marker from a name or a path pattern: the Hive step or host session that
//! creates a worktree registers it with `hive storage worktree register`, and a plan item's
//! scratch folder is registered with `hive storage scratch register` and becomes removable only
//! after `hive storage scratch close` marks its plan item closed. A missing registry is an empty
//! one, so existing installs keep working; a registry Hive cannot read stops only this step.
use crate::ActionResult;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const HADES_REGISTRY: &str = ".hive/state/hades-registry.json";
const HADES_REGISTRY_LOCK: &str = ".hive/state/hades-registry.lock";
const SCHEMA_VERSION: u32 = 1;
/// An agent worktree must stay unused this long before Hades removes it.
pub(crate) const DEFAULT_IDLE_HOURS: u32 = 24;
const MAX_IDLE_HOURS: u32 = 24 * 365;
const MAX_REGISTRY_BYTES: u64 = 4 * 1024 * 1024;

/// A removal that failed, kept so the next run retries it and the user sees why.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) reason: String,
    pub(crate) attempts: u32,
    pub(crate) last_attempt_unix: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct WorktreeEntry {
    /// The worktree folder as Git lists it.
    pub(crate) path: String,
    /// The main checkout of the repository the worktree belongs to.
    pub(crate) repository: String,
    /// The branch checked out when it was registered.
    #[serde(default)]
    pub(crate) branch: Option<String>,
    /// The branch it must be merged into; detected from the repository when absent.
    #[serde(default)]
    pub(crate) base: Option<String>,
    /// Who created it: `hive` or the host session (`claude`, `codex`, ...).
    pub(crate) created_by: String,
    pub(crate) registered_unix: u64,
    #[serde(default)]
    pub(crate) failure: Option<Failure>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ScratchEntry {
    pub(crate) path: String,
    pub(crate) plan_item: String,
    pub(crate) registered_unix: u64,
    #[serde(default)]
    pub(crate) closed_unix: Option<u64>,
    #[serde(default)]
    pub(crate) failure: Option<Failure>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Registry {
    pub(crate) schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) worktree_idle_hours: Option<u32>,
    #[serde(default)]
    pub(crate) worktrees: Vec<WorktreeEntry>,
    #[serde(default)]
    pub(crate) scratch: Vec<ScratchEntry>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            worktree_idle_hours: None,
            worktrees: Vec::new(),
            scratch: Vec::new(),
        }
    }
}

impl Registry {
    pub(crate) fn idle_hours(&self) -> u32 {
        self.worktree_idle_hours.unwrap_or(DEFAULT_IDLE_HOURS)
    }
}

pub(crate) fn registry_path(root: &Path) -> PathBuf {
    super::under(root, HADES_REGISTRY)
}

/// Read the registry; a missing file is an empty registry.
pub(crate) fn load(root: &Path) -> Result<Registry, String> {
    let path = registry_path(root);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Registry::default())
        }
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    if !metadata.is_file() || metadata.len() > MAX_REGISTRY_BYTES {
        return Err(format!(
            "{} is not a regular file within {MAX_REGISTRY_BYTES} bytes; Hades removes nothing it registers",
            path.display()
        ));
    }
    let bytes =
        fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let registry: Registry = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "{} cannot be read ({error}); Hades removes nothing it registers",
            path.display()
        )
    })?;
    if registry.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "{} has schema_version {}, and this Hive reads {SCHEMA_VERSION}; Hades removes nothing it registers",
            path.display(),
            registry.schema_version
        ));
    }
    Ok(registry)
}

/// Write the registry through a temporary file and a rename, so a reader never sees half.
pub(crate) fn save(root: &Path, registry: &Registry) -> Result<(), String> {
    let path = registry_path(root);
    let parent = path.parent().ok_or("the registry has no folder")?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    let mut bytes = serde_json::to_vec_pretty(registry).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    let mut staged = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    std::io::Write::write_all(&mut staged, &bytes)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    staged
        .persist(&path)
        .map_err(|error| format!("cannot write {}: {}", path.display(), error.error))?;
    Ok(())
}

/// Hold the registry lock. `wait` false returns `Ok(None)` when another process still holds
/// it after about two seconds.
pub(crate) fn lock(root: &Path, wait: bool) -> Result<Option<fs::File>, String> {
    let path = super::under(root, HADES_REGISTRY_LOCK);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    if wait {
        file.lock()
            .map_err(|error| format!("cannot lock {}: {error}", path.display()))?;
        Ok(Some(file))
    } else {
        // On Unix a `flock` belongs to the open file description, and a child that another
        // thread forks at that moment shares it until its `exec`. Retry briefly so such a
        // short overlap does not count as another Hive process changing the registry.
        for _ in 0..40 {
            if file.try_lock().is_ok() {
                return Ok(Some(file));
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(None)
    }
}

fn now_unix() -> u64 {
    super::unix(SystemTime::now())
}

/// Two paths name the same folder.
pub(crate) fn same(left: &Path, right: &Path) -> bool {
    match (
        super::worktrees::canonical(left),
        super::worktrees::canonical(right),
    ) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Register a worktree. It must be a linked worktree (never a main checkout) that Git lists.
pub(crate) fn register_worktree(
    root: &Path,
    path: &Path,
    base: Option<&str>,
    host: &str,
    now: u64,
) -> Result<WorktreeEntry, String> {
    if !path.is_absolute() {
        return Err("--path must be absolute".to_owned());
    }
    if !path.is_dir() {
        return Err(format!("{} is not a folder", path.display()));
    }
    if let Some(base) = base {
        if base.is_empty() || base.starts_with('-') || base.chars().any(char::is_whitespace) {
            return Err(format!("--base is not a branch name: {base}"));
        }
    }
    if host.is_empty()
        || host.len() > 32
        || !host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!(
            "--host takes lowercase letters, digits and '-': {host}"
        ));
    }
    let executable = crate::knowledge_scan::resolve_git(path)
        .ok_or("Git is not available, so the worktree cannot be checked")?;
    let git = super::worktrees::Git(executable);
    let worktrees = super::worktrees::list(&git, path)?;
    let main = worktrees.first().ok_or("Git lists no worktree here")?;
    if same(&main.path, path) {
        return Err(format!(
            "{} is the main checkout; only a linked worktree can be registered",
            path.display()
        ));
    }
    let found = worktrees
        .iter()
        .skip(1)
        .find(|worktree| same(&worktree.path, path))
        .ok_or_else(|| {
            format!(
                "{} is not the top folder of a linked Git worktree",
                path.display()
            )
        })?;
    let entry = WorktreeEntry {
        path: super::show(&found.path),
        repository: super::show(&main.path),
        branch: found.branch.clone(),
        base: base.map(str::to_owned),
        created_by: host.to_owned(),
        registered_unix: now,
        failure: None,
    };
    let _lock = lock(root, true)?;
    let mut registry = load(root)?;
    registry
        .worktrees
        .retain(|old| !same(Path::new(&old.path), &found.path));
    registry.worktrees.push(entry.clone());
    save(root, &registry)?;
    Ok(entry)
}

fn valid_plan_item(item: &str) -> Result<(), String> {
    if item.is_empty()
        || item.len() > 64
        || !item
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!(
            "--plan-item takes letters, digits, '-', '_' and '.': {item}"
        ));
    }
    Ok(())
}

/// Register a scratch folder against a plan item. The folder must be a real folder (no link),
/// hold no Git checkout, and be neither a drive root, the user root nor a folder above it.
pub(crate) fn register_scratch(
    root: &Path,
    path: &Path,
    plan_item: &str,
    now: u64,
) -> Result<ScratchEntry, String> {
    valid_plan_item(plan_item)?;
    if !path.is_absolute() {
        return Err("--path must be absolute".to_owned());
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !metadata.is_dir() {
        return Err(format!(
            "{} is not a folder (links are refused)",
            path.display()
        ));
    }
    let canonical = fs::canonicalize(path).map_err(|error| error.to_string())?;
    let canonical_root = fs::canonicalize(root).map_err(|error| error.to_string())?;
    if canonical.parent().is_none() || canonical_root.starts_with(&canonical) {
        return Err(format!(
            "{} is a drive root, the user root or a folder that holds it",
            path.display()
        ));
    }
    if canonical.starts_with(canonical_root.join(".hive")) {
        return Err(format!("{} is inside Hive's own state", path.display()));
    }
    if path.join(".git").exists() {
        return Err(format!(
            "{0} holds a Git checkout; register a worktree with `hive storage worktree register --path \"{0}\"`",
            path.display()
        ));
    }
    let entry = ScratchEntry {
        path: super::show(path),
        plan_item: plan_item.to_owned(),
        registered_unix: now,
        closed_unix: None,
        failure: None,
    };
    let _lock = lock(root, true)?;
    let mut registry = load(root)?;
    registry
        .scratch
        .retain(|old| !same(Path::new(&old.path), path));
    registry.scratch.push(entry.clone());
    save(root, &registry)?;
    Ok(entry)
}

/// Mark every scratch folder of `plan_item` closed; returns their paths.
pub(crate) fn close_plan_item(
    root: &Path,
    plan_item: &str,
    now: u64,
) -> Result<Vec<String>, String> {
    valid_plan_item(plan_item)?;
    let _lock = lock(root, true)?;
    let mut registry = load(root)?;
    let mut closed = Vec::new();
    for entry in &mut registry.scratch {
        if entry.plan_item == plan_item {
            entry.closed_unix.get_or_insert(now);
            closed.push(entry.path.clone());
        }
    }
    if closed.is_empty() {
        return Err(format!("no scratch folder is registered for {plan_item}"));
    }
    save(root, &registry)?;
    Ok(closed)
}

/// Remove a registration. The folder itself is never touched.
fn unregister(root: &Path, path: &Path, worktree: bool) -> Result<bool, String> {
    let _lock = lock(root, true)?;
    let mut registry = load(root)?;
    let before = registry.worktrees.len() + registry.scratch.len();
    let matches = |old: &str| same(Path::new(old), path) || Path::new(old) == path;
    if worktree {
        registry.worktrees.retain(|old| !matches(&old.path));
    } else {
        registry.scratch.retain(|old| !matches(&old.path));
    }
    let changed = registry.worktrees.len() + registry.scratch.len() != before;
    if changed {
        save(root, &registry)?;
    }
    Ok(changed)
}

fn set_idle_hours(root: &Path, hours: u32) -> Result<(), String> {
    if hours == 0 || hours > MAX_IDLE_HOURS {
        return Err(format!("--idle-hours takes 1 to {MAX_IDLE_HOURS}"));
    }
    let _lock = lock(root, true)?;
    let mut registry = load(root)?;
    registry.worktree_idle_hours = Some(hours);
    save(root, &registry)
}

fn success(
    action: &'static str,
    code: &'static str,
    mut message: String,
    data: serde_json::Value,
) -> ActionResult {
    message.insert_str(0, "[Hades] ");
    ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

/// Options shared by `hive storage worktree|scratch ...`.
#[derive(Default)]
struct Options {
    user_root: Option<PathBuf>,
    path: Option<PathBuf>,
    base: Option<String>,
    host: Option<String>,
    plan_item: Option<String>,
    idle_hours: Option<u32>,
}

fn parse(arguments: &[String], allowed: &[&str]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        index += 1;
        let value = arguments
            .get(index)
            .cloned()
            .ok_or_else(|| format!("{option} requires a value"))?;
        index += 1;
        if option == "--output" {
            if value != "json" {
                return Err("--output accepts only json".to_owned());
            }
            continue;
        }
        if option != "--user-root" && !allowed.contains(&option) {
            return Err(format!("unsupported option: {option}"));
        }
        let repeated = match option {
            "--user-root" => options.user_root.replace(PathBuf::from(value)).is_some(),
            "--path" => options.path.replace(PathBuf::from(value)).is_some(),
            "--base" => options.base.replace(value).is_some(),
            "--host" => options.host.replace(value).is_some(),
            "--plan-item" => options.plan_item.replace(value).is_some(),
            "--idle-hours" => options
                .idle_hours
                .replace(
                    value
                        .parse()
                        .map_err(|_| format!("--idle-hours takes a whole number: {value}"))?,
                )
                .is_some(),
            other => return Err(format!("unsupported option: {other}")),
        };
        if repeated {
            return Err(format!("{option} may be given once"));
        }
    }
    Ok(options)
}

/// Whether `hive storage worktree|scratch <arguments>` has every option it needs. The command
/// itself runs against an empty user root, where nothing but a wrong command line can say
/// "requires" or "unsupported".
#[cfg(test)]
pub(crate) fn check_arguments(worktree: bool, arguments: &[String]) -> Result<(), String> {
    let home = tempfile::tempdir().map_err(|error| error.to_string())?;
    fs::create_dir(home.path().join(".hive")).map_err(|error| error.to_string())?;
    let mut arguments = arguments.to_vec();
    arguments.extend([
        "--user-root".to_owned(),
        home.path().to_string_lossy().into_owned(),
    ]);
    let run = if worktree {
        worktree_command(&arguments)
    } else {
        scratch_command(&arguments)
    };
    match run {
        Err(message) if message.contains("requires") || message.contains("unsupported") => {
            Err(message)
        }
        _ => Ok(()),
    }
}

fn user_root(options: &Options) -> Result<PathBuf, String> {
    let root = match &options.user_root {
        Some(root) => root.clone(),
        None => crate::user_install::resolve_user_root_path()?,
    };
    if !root.is_absolute() {
        return Err("--user-root must be absolute".to_owned());
    }
    if !root.join(".hive").is_dir() {
        return Err(format!(
            "Hive is not set up in {}; nothing was registered",
            root.display()
        ));
    }
    Ok(root)
}

fn registry_view(root: &Path) -> Result<serde_json::Value, String> {
    let registry = load(root)?;
    Ok(json!({
        "registry": super::show(&registry_path(root)),
        "worktree_idle_hours": registry.idle_hours(),
        "worktree_idle_hours_default": DEFAULT_IDLE_HOURS,
        "worktrees": registry.worktrees,
        "scratch": registry.scratch,
    }))
}

/// `hive storage worktree register|unregister|list|config`.
pub(crate) fn worktree_command(arguments: &[String]) -> Result<ActionResult, String> {
    let (action, rest) = arguments
        .split_first()
        .ok_or("storage worktree requires register, unregister, list or config")?;
    match action.as_str() {
        "register" => {
            let options = parse(rest, &["--path", "--base", "--host"])?;
            let root = user_root(&options)?;
            let path = options
                .path
                .ok_or("storage worktree register requires --path")?;
            let host = options.host.unwrap_or_else(|| "hive".to_owned());
            let entry =
                register_worktree(&root, &path, options.base.as_deref(), &host, now_unix())?;
            Ok(success(
                "RegisterAgentWorktree",
                "hive.storage-worktree-registered",
                format!(
                    "registered {} for cleanup once it is merged, clean, without an open pull request, not in use and unused for the idle time",
                    entry.path
                ),
                json!({"entry": entry, "registry": super::show(&registry_path(&root))}),
            ))
        }
        "unregister" => {
            let options = parse(rest, &["--path"])?;
            let root = user_root(&options)?;
            let path = options
                .path
                .ok_or("storage worktree unregister requires --path")?;
            let removed = unregister(&root, &path, true)?;
            Ok(success(
                "UnregisterAgentWorktree",
                "hive.storage-worktree-unregistered",
                if removed {
                    format!(
                        "{} is no longer registered; Hades leaves it alone",
                        path.display()
                    )
                } else {
                    format!("{} was not registered", path.display())
                },
                json!({"path": path, "unregistered": removed}),
            ))
        }
        "list" => {
            let options = parse(rest, &[])?;
            let root = user_root(&options)?;
            Ok(success(
                "ListHadesRegistry",
                "hive.storage-registry-listed",
                "registered agent worktrees and scratch folders listed; nothing changed".to_owned(),
                registry_view(&root)?,
            ))
        }
        "config" => {
            let options = parse(rest, &["--idle-hours"])?;
            let root = user_root(&options)?;
            if let Some(hours) = options.idle_hours {
                set_idle_hours(&root, hours)?;
            }
            let view = registry_view(&root)?;
            Ok(success(
                "ConfigureAgentWorktreeCleanup",
                "hive.storage-worktree-configured",
                format!(
                    "agent worktrees are removed after {} hour(s) unused",
                    view["worktree_idle_hours"]
                ),
                view,
            ))
        }
        other => Err(format!("unsupported worktree action: {other}")),
    }
}

/// `hive storage scratch register|close|unregister|list`.
pub(crate) fn scratch_command(arguments: &[String]) -> Result<ActionResult, String> {
    let (action, rest) = arguments
        .split_first()
        .ok_or("storage scratch requires register, close, unregister or list")?;
    match action.as_str() {
        "register" => {
            let options = parse(rest, &["--path", "--plan-item"])?;
            let root = user_root(&options)?;
            let path = options
                .path
                .ok_or("storage scratch register requires --path")?;
            let item = options
                .plan_item
                .ok_or("storage scratch register requires --plan-item")?;
            let entry = register_scratch(&root, &path, &item, now_unix())?;
            Ok(success(
                "RegisterScratchFolder",
                "hive.storage-scratch-registered",
                format!(
                    "registered {} against {}; Hades removes it after that plan item is closed",
                    entry.path, entry.plan_item
                ),
                json!({"entry": entry, "registry": super::show(&registry_path(&root))}),
            ))
        }
        "close" => {
            let options = parse(rest, &["--plan-item"])?;
            let root = user_root(&options)?;
            let item = options
                .plan_item
                .ok_or("storage scratch close requires --plan-item")?;
            let closed = close_plan_item(&root, &item, now_unix())?;
            Ok(success(
                "CloseScratchPlanItem",
                "hive.storage-scratch-closed",
                format!(
                    "{item} is closed; Hades removes its {} scratch folder(s) on its next run",
                    closed.len()
                ),
                json!({"plan_item": item, "folders": closed}),
            ))
        }
        "unregister" => {
            let options = parse(rest, &["--path"])?;
            let root = user_root(&options)?;
            let path = options
                .path
                .ok_or("storage scratch unregister requires --path")?;
            let removed = unregister(&root, &path, false)?;
            Ok(success(
                "UnregisterScratchFolder",
                "hive.storage-scratch-unregistered",
                if removed {
                    format!(
                        "{} is no longer registered; Hades leaves it alone",
                        path.display()
                    )
                } else {
                    format!("{} was not registered", path.display())
                },
                json!({"path": path, "unregistered": removed}),
            ))
        }
        "list" => {
            let options = parse(rest, &[])?;
            let root = user_root(&options)?;
            Ok(success(
                "ListHadesRegistry",
                "hive.storage-registry-listed",
                "registered agent worktrees and scratch folders listed; nothing changed".to_owned(),
                registry_view(&root)?,
            ))
        }
        other => Err(format!("unsupported scratch action: {other}")),
    }
}
