//! `hive workspace show|set|hook`: session workspace folder rules (0.17.0, OV170-046–049).
//!
//! Rule 1 (home folder session) and rule 2 (ask once per folder) live in
//! `hive_core::workspace`. This file reads and writes the per-folder choice file and adds the
//! Git exclude line for a folder that uses a workspace folder. `hooks` answers the Claude Code
//! plugin hooks.

mod answer;
mod hooks;

use crate::{emit_action_result, ActionResult};
use hive_core::workspace::{
    decide, hive_project_root, is_user_home_session, Decision, FolderChoice, FolderChoices,
    CHOICES_FILE, MAX_CHOICES_BYTES, WORKSPACE_DIR,
};
use serde_json::{json, Value};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

const PREFIX: &str = "[Hive]";

pub(crate) const WORKSPACE_USAGE: &str = "Usage:\n  hive workspace show --target <dir> [--user-root <path>] [--output json]\n  hive workspace set --target <dir> workspace|direct|project [--user-root <path>] [--output json]\n  hive workspace hook session-start|pre-tool|answer|stop|session-end [--host claude|antigravity] --stdin-json [--user-root <path>]\n\nshow tells which workspace rule applies to a folder.\nset saves the answer for a folder in ~/.hive/config/folder-workspaces.toml.\nhook answers the Claude Code and Antigravity plugin hooks.\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkspaceHookHost {
    Claude,
    Antigravity,
}

struct Options {
    target: Option<PathBuf>,
    user_root: PathBuf,
    choice: Option<FolderChoice>,
    host: WorkspaceHookHost,
}

fn parse(arguments: &[String], accept_choice: bool) -> Result<Options, String> {
    let (mut target, mut user_root, mut choice) = (None, None, None);
    let mut host = WorkspaceHookHost::Claude;
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        match argument {
            "--target" | "--user-root" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| format!("{argument} requires a path"))?;
                let slot = if argument == "--target" {
                    &mut target
                } else {
                    &mut user_root
                };
                if slot.replace(PathBuf::from(value)).is_some() {
                    return Err(format!("{argument} may be given once"));
                }
            }
            "--host" if !accept_choice => {
                index += 1;
                host = match arguments.get(index).map(String::as_str) {
                    Some("claude") => WorkspaceHookHost::Claude,
                    Some("antigravity") => WorkspaceHookHost::Antigravity,
                    _ => return Err("--host must be claude or antigravity".to_owned()),
                };
            }
            "--output" => {
                index += 1;
                if arguments.get(index).map(String::as_str) != Some("json") {
                    return Err("--output accepts only json".to_owned());
                }
            }
            "--stdin-json" => {}
            word if accept_choice && choice.is_none() && FolderChoice::parse(word).is_some() => {
                choice = FolderChoice::parse(word);
            }
            other => return Err(format!("unsupported argument: {other}")),
        }
        index += 1;
    }
    let user_root = match user_root {
        Some(root) => root,
        None => crate::user_install::resolve_user_root_path()?,
    };
    if !user_root.is_absolute() {
        return Err("--user-root must be absolute".to_owned());
    }
    Ok(Options {
        target,
        user_root,
        choice,
        host,
    })
}

fn target_folder(options: &Options) -> Result<PathBuf, String> {
    let target = options
        .target
        .clone()
        .ok_or("this command requires --target <dir>")?;
    let target = std::path::absolute(&target).map_err(|error| error.to_string())?;
    if !target.is_dir() {
        return Err(format!("--target is not a folder: {}", target.display()));
    }
    Ok(target)
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(format!(
            "refusing a symbolic link in the Hive user root: {}",
            path.display()
        )),
        _ => Ok(()),
    }
}

/// Read the choice file; a missing file is an empty list.
pub(crate) fn read_choices(user_root: &Path) -> Result<FolderChoices, String> {
    let path = user_root.join(CHOICES_FILE);
    for checked in [
        user_root.join(".hive"),
        user_root.join(".hive/config"),
        path.clone(),
    ] {
        reject_symlink(&checked)?;
    }
    match fs::metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(FolderChoices::new()),
        Err(error) => Err(format!("cannot inspect {}: {error}", path.display())),
        Ok(metadata) if !metadata.is_file() || metadata.len() > MAX_CHOICES_BYTES => Err(format!(
            "{} must be a regular file of at most {MAX_CHOICES_BYTES} bytes",
            path.display()
        )),
        Ok(_) => {
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            FolderChoices::parse(&text)
        }
    }
}

/// Replace `relative` under the user root through a synced temporary file and a rename.
pub(crate) fn write_user_file(
    user_root: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let path = user_root.join(relative);
    let parent = path.parent().ok_or("user file has no parent")?;
    let mut current = user_root.to_path_buf();
    for component in Path::new(relative)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        current.push(component);
        reject_symlink(&current)?;
    }
    reject_symlink(&path)?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("cannot stage {}: {error}", path.display()))?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    temporary
        .persist(&path)
        .map_err(|error| format!("cannot replace {}: {}", path.display(), error.error))?;
    Ok(path)
}

pub(crate) fn write_choices(user_root: &Path, choices: &FolderChoices) -> Result<PathBuf, String> {
    write_user_file(user_root, CHOICES_FILE, choices.render()?.as_bytes())
}

fn git(folder: &Path, arguments: &[&str]) -> Option<String> {
    let output = crate::user_install::git_command()
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// In a Git repository, add `/<folder>/hive-workspace/` to `.git/info/exclude` once.
/// The shared `.gitignore` is never edited. Returns the exclude file when it changed.
pub(crate) fn exclude_workspace_in_git(folder: &Path) -> Result<Option<PathBuf>, String> {
    let Some(prefix) = git(folder, &["rev-parse", "--show-prefix"]) else {
        return Ok(None);
    };
    let Some(exclude) = git(folder, &["rev-parse", "--git-path", "info/exclude"]) else {
        return Ok(None);
    };
    let exclude = folder.join(exclude);
    let prefix = prefix.trim_end_matches('/');
    let line = if prefix.is_empty() {
        format!("/{WORKSPACE_DIR}/")
    } else {
        format!("/{prefix}/{WORKSPACE_DIR}/")
    };
    let existing = match fs::read_to_string(&exclude) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("cannot read {}: {error}", exclude.display())),
    };
    if existing.lines().any(|current| current.trim() == line) {
        return Ok(None);
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    if let Some(parent) = exclude.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&exclude, text)
        .map_err(|error| format!("cannot write {}: {error}", exclude.display()))?;
    Ok(Some(exclude))
}

fn describe(decision: &Decision, home: &Path) -> Value {
    let (folder, choice) = match decision {
        Decision::Recorded { folder, choice } => (Some(folder.clone()), Some(choice.as_str())),
        Decision::HiveProject { root } => (Some(root.clone()), Some("project")),
        Decision::Ask { folder } => (Some(folder.clone()), None),
        Decision::Home => (Some(home.to_path_buf()), Some("workspace")),
        Decision::InsideWorkspace => (None, Some("direct")),
    };
    json!({
        "rule": decision.rule(),
        "choice": choice,
        "folder": folder,
        "workspace_root": decision.workspace_base(home).map(|base| base.join(WORKSPACE_DIR)),
    })
}

fn success(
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
    emit_action_result(&ActionResult {
        schema_version: 1,
        action,
        status: "failed",
        exit_code: 2,
        code: "hive.workspace-input-invalid",
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    })
}

pub(crate) fn show(target: &Path, user_root: &Path) -> Result<ActionResult, String> {
    let choices = read_choices(user_root)?;
    let decision = decide(target, user_root, &choices);
    let message = match &decision {
        Decision::Home => {
            format!("{PREFIX} home folder: new work goes to ~/{WORKSPACE_DIR}/ without asking")
        }
        Decision::HiveProject { .. } => {
            format!(
                "{PREFIX} Hive project (.hive/ or hive-source.json): work in place, never asked"
            )
        }
        Decision::InsideWorkspace => {
            format!("{PREFIX} already inside a {WORKSPACE_DIR} folder: work in place")
        }
        Decision::Recorded { choice, .. } => format!("{PREFIX} saved answer: {}", choice.as_str()),
        Decision::Ask { .. } => {
            format!("{PREFIX} no answer yet: ask once before the first new file")
        }
    };
    Ok(success(
        "ShowWorkspace",
        "hive.workspace-shown",
        message,
        Vec::new(),
        json!({"target": target, "decision": describe(&decision, user_root)}),
    ))
}

/// Why `choice` is never saved for this folder; `None` when it may be saved.
fn refusal(target: &Path, user_root: &Path, choice: FolderChoice) -> Option<&'static str> {
    if is_user_home_session(target, user_root) {
        return Some("the home folder always uses ~/hive-workspace/ (rule 1); nothing to save");
    }
    (choice == FolderChoice::Workspace && hive_project_root(target, user_root).is_some()).then_some(
        "this folder is already a Hive project (.hive/ or hive-source.json) and always works in place; never nest hive-workspace/ inside a project",
    )
}

/// The answer is valid but could not be stored, for example because a host sandbox keeps the
/// agent's shell out of `~/.hive`. The next step is one line for the person's own terminal.
fn save_failure(target: &Path, choice: FolderChoice, message: String) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "SetWorkspace",
        status: "failed",
        exit_code: 2,
        code: "hive.workspace-save-failed",
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(answer::save_command(target, choice)),
        data: Some(json!({
            "target": target,
            "choice": choice.as_str(),
            "agent_directive": "The answer is not saved. Follow it in this session, do not ask again, and do not retry outside the sandbox or change permissions. Give the user the next_action line once, to run in their own terminal.",
        })),
    }
}

pub(crate) fn set(
    target: &Path,
    user_root: &Path,
    choice: FolderChoice,
) -> Result<ActionResult, String> {
    if let Some(reason) = refusal(target, user_root, choice) {
        return Err(reason.to_owned());
    }
    let mut choices = read_choices(user_root)?;
    let previous = choices.exact(target).map(|(_, choice)| choice);
    let key = choices.set(target, choice);
    let mut changed = Vec::new();
    if previous != Some(choice) {
        changed.push(
            write_choices(user_root, &choices)?
                .to_string_lossy()
                .into_owned(),
        );
    }
    if choice == FolderChoice::Workspace {
        if let Some(exclude) = exclude_workspace_in_git(target)? {
            changed.push(exclude.to_string_lossy().into_owned());
        }
    }
    Ok(success(
        "SetWorkspace",
        "hive.workspace-set",
        format!(
            "{PREFIX} saved {} for this folder; Hive will not ask again here",
            choice.as_str()
        ),
        changed,
        json!({"target": target, "folder": key, "choice": choice.as_str(), "previous": previous.map(FolderChoice::as_str)}),
    ))
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), "--help" | "-h"))
    {
        print!("{WORKSPACE_USAGE}");
        return ExitCode::SUCCESS;
    }
    let Some((action, rest)) = arguments.split_first() else {
        return failure(
            "ShowWorkspace",
            "workspace requires show, set or hook".to_owned(),
        );
    };
    match action.as_str() {
        "show" => {
            let outcome = parse(rest, false).and_then(|options| {
                let target = target_folder(&options)?;
                show(&target, &options.user_root)
            });
            match outcome {
                Ok(result) => emit_action_result(&result),
                Err(message) => failure("ShowWorkspace", message),
            }
        }
        "set" => {
            let outcome = parse(rest, true).and_then(|options| {
                let target = target_folder(&options)?;
                let choice = options
                    .choice
                    .ok_or("set requires workspace, direct or project")?;
                if let Some(reason) = refusal(&target, &options.user_root, choice) {
                    return Err(reason.to_owned());
                }
                Ok(set(&target, &options.user_root, choice)
                    .unwrap_or_else(|message| save_failure(&target, choice, message)))
            });
            match outcome {
                Ok(result) => emit_action_result(&result),
                Err(message) => failure("SetWorkspace", message),
            }
        }
        "hook" => hooks::run_hook(rest),
        other => failure(
            "ShowWorkspace",
            format!("unsupported workspace action: {other}"),
        ),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod set_project_guard_tests {
    use super::*;

    fn test_home() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(root.path()).unwrap().join("home");
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        (root, home)
    }

    fn init_git(repo: &Path) -> Option<PathBuf> {
        let ok = crate::user_install::git_command()
            .arg("init")
            .arg("-q")
            .arg(repo)
            .status()
            .is_ok_and(|status| status.success());
        ok.then(|| repo.join(".git/info/exclude"))
    }

    #[test]
    fn set_workspace_on_dot_hive_project_is_rejected_without_writes() {
        let (_root, home) = test_home();
        let project = home.join("code/app");
        fs::create_dir_all(project.join(".hive")).unwrap();
        let exclude = init_git(&project);
        let exclude_before = exclude.as_ref().and_then(|p| fs::read_to_string(p).ok());

        let Err(err) = set(&project, &home, FolderChoice::Workspace) else {
            panic!("expected Err for .hive/ project");
        };
        assert!(err.contains("Hive project"), "{err}");
        assert!(!home.join(CHOICES_FILE).exists());
        if let Some(exclude_path) = exclude {
            assert_eq!(fs::read_to_string(exclude_path).ok(), exclude_before);
        }
    }

    #[test]
    fn set_workspace_on_hive_source_project_is_rejected_without_writes() {
        let (_root, home) = test_home();
        let source = home.join("code/aigent-hive");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join(hive_core::SOURCE_MARKER_FILE),
            br#"{"schema_version":1,"kind":"aigent-hive-source-workspace","consumer_setup_allowed":false}"#,
        )
        .unwrap();
        let exclude = init_git(&source);
        let exclude_before = exclude.as_ref().and_then(|p| fs::read_to_string(p).ok());

        let Err(err) = set(&source, &home, FolderChoice::Workspace) else {
            panic!("expected Err for hive-source.json project");
        };
        assert!(err.contains("Hive project"), "{err}");
        assert!(!home.join(CHOICES_FILE).exists());
        if let Some(exclude_path) = exclude {
            assert_eq!(fs::read_to_string(exclude_path).ok(), exclude_before);
        }
    }

    #[test]
    fn set_project_and_workspace_on_non_hive_folders_succeed() {
        let (_root, home) = test_home();
        let project_folder = home.join("notes-project");
        let workspace_folder = home.join("scratch");
        fs::create_dir_all(&project_folder).unwrap();
        fs::create_dir_all(&workspace_folder).unwrap();

        let project_res = set(&project_folder, &home, FolderChoice::Project).unwrap();
        assert_eq!(project_res.data.as_ref().unwrap()["choice"], "project");

        let workspace_res = set(&workspace_folder, &home, FolderChoice::Workspace).unwrap();
        assert_eq!(workspace_res.data.as_ref().unwrap()["choice"], "workspace");

        let choices = read_choices(&home).unwrap();
        assert_eq!(
            choices.exact(&project_folder).unwrap().1,
            FolderChoice::Project
        );
        assert_eq!(
            choices.exact(&workspace_folder).unwrap().1,
            FolderChoice::Workspace
        );
    }
}
