//! `hive update repair`: an AI agent merges new Hive content into the files the user changed
//! (OV170-309).
//!
//! Without `--finish` it names, per waiting file, where to read the Hive content the user's
//! version is based on, the content this Hive ships and the user's version. `--finish` takes one
//! decision per file and installs the result with the ordinary host transaction, so a failure
//! puts that host's files back. `repair_id` only rejects decisions made for an older state; it
//! approves nothing.
use super::{
    copy_path, fits, keep_copy, load, read_with_digest, record_installed, settle, store,
    user_bytes, Edit, Observed, UserHost, DROPPED, FOLDER,
};
use crate::user_install::{
    build_desired_user_files, lock_user_setup, open_canonical_user_root, pending_host,
    record_recovery, resolve_user_root, InstallError, UserArguments, UserMode,
};
use crate::user_setup::{InterfaceLanguage, SelectedHost, UserSetupConfig};
use crate::{emit_action_result, ActionResult};
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const ACTION: &str = "RepairUserUpdate";
const NEEDED: &str = "hive.update-repair-needed";
const NONE: &str = "hive.update-repair-none";
const REFUSED: &str = "hive.update-repair-refused";
const FAILED: &str = "hive.update-repair-failed";
const DONE: &str = "hive.update-repaired";
const MAX_DECISIONS_BYTES: u64 = 64 * 1024 * 1024;
const USAGE: &str = "\
Merge new Hive content into installed Hive files that you changed.

USAGE:
    hive update repair [--finish --request <decisions.json>] [--user-root <home>] [--output json]

Without --finish no installed file changes: the result names, per file, where to read the Hive
content your version is based on, the content from this Hive and your version. The decisions file
is {\"repair_id\": \"...\", \"files\": [{\"path\": \"...\", \"take\": \"current|incoming|merged\",
\"content\": \"...\"}]}, with content only for merged. --finish keeps a copy of your version first
and installs the decided files for every host, or puts a host's files back.
";

struct Request {
    user_root: PathBuf,
    finish: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::user_install) struct Decisions {
    repair_id: String,
    files: Vec<Decision>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    path: String,
    take: Take,
    #[serde(default)]
    content: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Take {
    Current,
    Incoming,
    Merged,
}

/// One changed file that waits for the new Hive content.
struct Item {
    edit: Edit,
    current: Vec<u8>,
    /// `None`: this Hive no longer ships the file.
    incoming: Option<Vec<u8>>,
}

impl Item {
    /// The new Hive content as a digest, as [`Edit::original_digest`] stores it.
    fn incoming_digest(&self) -> String {
        self.incoming
            .as_deref()
            .map_or_else(|| DROPPED.to_owned(), sha256_digest)
    }
}

pub(in crate::user_install) struct Inspection {
    user_root: PathBuf,
    root: Dir,
    config: UserSetupConfig,
    skills: Vec<String>,
    items: Vec<Item>,
    /// Hosts whose own update did not finish; their files cannot be merged yet.
    unfinished: Vec<String>,
    repair_id: String,
    _lease: crate::user_install::setup_lock::SetupLease,
}

/// Whether the parser of `hive update repair` accepts the arguments. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    parse(arguments)
        .map(drop)
        .map_err(|error| error.message().to_owned())
}

fn parse(arguments: &[String]) -> Result<Request, InstallError> {
    let input = |message: String| InstallError::Input(message);
    let (mut root, mut request, mut finish) = (None, None, false);
    let mut arguments = arguments.iter();
    while let Some(option) = arguments.next() {
        if option == "--finish" {
            if finish {
                return Err(input("duplicate option: --finish".into()));
            }
            finish = true;
            continue;
        }
        if !matches!(option.as_str(), "--user-root" | "--request" | "--output") {
            return Err(input(format!("unknown option: {option}")));
        }
        let value = arguments
            .next()
            .ok_or_else(|| input(format!("missing value for {option}")))?;
        let slot = match option.as_str() {
            "--user-root" => &mut root,
            "--request" => &mut request,
            _ if value == "json" => continue,
            _ => return Err(input("--output must be json".into())),
        };
        if slot.replace(PathBuf::from(value)).is_some() {
            return Err(input(format!("duplicate option: {option}")));
        }
    }
    if finish != request.is_some() {
        return Err(input(
            "--finish and --request <decisions.json> belong together".into(),
        ));
    }
    Ok(Request {
        user_root: root.map_or_else(resolve_user_root, Ok)?,
        finish: request,
    })
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), "--help" | "-h"))
    {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let result = parse(arguments)
        .and_then(|request| {
            let inspection = inspect(&request.user_root)?;
            match request.finish {
                None => materials(&inspection),
                Some(path) => {
                    finish(&inspection, load_decisions(&path)?, &apply_host).map(|mut result| {
                        let korean = crate::human_output::language() == InterfaceLanguage::Ko;
                        super::saved::name_new(&inspection.user_root, korean, &mut result);
                        result
                    })
                }
            }
        })
        .unwrap_or_else(|error| {
            let (status, exit_code) = match &error {
                InstallError::Input(_) => ("needs-input", 2),
                InstallError::Conflict(_) => ("conflict", 3),
                _ => ("verification-failed", 5),
            };
            result(
                (status, exit_code, FAILED),
                error.message().to_owned(),
                Some("run `hive update repair --help` for the accepted options".to_owned()),
                json!({}),
            )
        });
    emit_action_result(&result)
}

/// The command that starts the repair. The home folder is named only when it is not this user's.
pub(crate) fn command(user_root: &Path) -> String {
    format!("hive update repair{}", user_root_option(user_root))
}

/// ` --user-root "..."` when the folder is not this user's own home, else nothing.
pub(in crate::user_install) fn user_root_option(user_root: &Path) -> String {
    let plain = crate::disk_space::strip_verbatim(user_root);
    let own = resolve_user_root()
        .is_ok_and(|home| home == plain || home.canonicalize().is_ok_and(|home| home == user_root));
    if own {
        String::new()
    } else {
        format!(" --user-root \"{}\"", plain.display())
    }
}

/// For a person in a terminal: an agent session does the work.
pub(crate) fn person_line(korean: bool) -> String {
    if korean {
        "AI 에이전트 세션을 열면 에이전트가 새 Hive 내용을 합칩니다".to_owned()
    } else {
        "Open an AI agent session and the agent merges the new Hive content".to_owned()
    }
}

/// JSON is read by an agent. The text form is read by a person, and also by an agent that ran
/// `hive doctor` without `--output json`, so it names the command too (OV170-410).
pub(crate) fn next_line(user_root: &Path, korean: bool) -> String {
    let agent = agent_line(user_root, korean);
    if crate::human_output::machine() {
        agent
    } else {
        format!("{}\n{agent}", person_line(korean))
    }
}

/// For the agent that finds waiting files: an instruction, never "ask the user to run it".
pub(crate) fn agent_line(user_root: &Path, korean: bool) -> String {
    let command = command(user_root);
    if korean {
        format!("에이전트가 할 일: `{command} --output json`을 직접 실행하고 결과의 안내대로 새 Hive 내용을 합치세요. 사용자에게 실행을 부탁하지 마세요. 사용자가 고친 줄은 지우지 마세요.")
    } else {
        format!("For the agent: run `{command} --output json` yourself and merge the new Hive content as its result says. Do not ask the user to run it. Never drop a line the user changed.")
    }
}

fn result(
    (status, exit_code, code): (&'static str, u8, &'static str),
    message: String,
    next_action: Option<String>,
    data: Value,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: ACTION,
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action,
        data: Some(data),
    }
}

fn selected(host: UserHost) -> SelectedHost {
    match host {
        UserHost::Codex => SelectedHost::Codex,
        UserHost::Claude => SelectedHost::Claude,
        UserHost::Antigravity => SelectedHost::Antigravity,
    }
}

/// What this Hive installs for `host`, seen from the files the user changed.
fn observe(
    user_root: &Path,
    root: &Dir,
    host: UserHost,
    operational: &(UserSetupConfig, Vec<String>),
) -> Result<Vec<Observed>, InstallError> {
    let arguments = UserArguments {
        host,
        mode: UserMode::Validate,
        user_root: user_root.to_path_buf(),
        root_cap: root
            .try_clone()
            .map_err(|error| InstallError::Internal(error.to_string()))?,
        setup_override: None,
    };
    build_desired_user_files(&arguments, Some(operational)).map(|desired| desired.user_edits)
}

pub(in crate::user_install) fn inspect(user_root: &Path) -> Result<Inspection, InstallError> {
    let (user_root, root) = open_canonical_user_root(user_root)?;
    let lease = lock_user_setup(&root).map_err(InstallError::Conflict)?;
    let operational = crate::user_setup::resolved_operational_skills(&root)
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?
        .ok_or_else(|| InstallError::Conflict("Hive is not set up for this user yet".to_owned()))?;
    // A change made after the last update is listed before anything is compared.
    let settled = settle(&user_root, &root).map_err(InstallError::Conflict)?;
    if !settled.recovered.is_empty() {
        let korean = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
        eprintln!(
            "Aigent Hive: {}",
            record_recovery::sentence(&settled.recovered, korean)
        );
    }
    let mut unfinished = pending_host::behind(&user_root)
        .into_iter()
        .map(|entry| entry.host.as_str().to_owned())
        .chain(
            pending_host::pending(&user_root)
                .into_iter()
                .map(|(host, _)| host.as_str().to_owned()),
        )
        // Changes in the files an open app holds may not be listed yet (OV170-340).
        .chain(settled.held.iter().map(|host| host.as_str().to_owned()))
        .collect::<BTreeSet<_>>();
    let mut incoming = BTreeMap::new();
    for host in super::HOSTS {
        if unfinished.contains(host.as_str())
            || !operational.0.selected_hosts.contains(&selected(host))
        {
            continue;
        }
        let observed = observe(&user_root, &root, host, &operational)?;
        record_installed(&root, host, &observed)?;
        for seen in observed {
            incoming.insert((host.as_str(), seen.path), seen.incoming);
        }
    }
    let mut items = Vec::new();
    let waiting = load(&root).files.into_iter().filter(|edit| edit.waiting);
    let mut held = BTreeSet::new();
    for edit in waiting {
        let Some(incoming) = incoming.remove(&(edit.host.as_str(), edit.path.clone())) else {
            held.insert(edit.host.as_str().to_owned());
            continue;
        };
        let Some(current) = user_bytes(&root, &edit) else {
            continue;
        };
        items.push(Item {
            edit,
            current,
            incoming,
        });
    }
    unfinished.retain(|host| held.contains(host));
    let state = items
        .iter()
        .map(|item| {
            json!([
                item.edit.path,
                item.edit.original_digest,
                item.edit.edited_digest,
                item.incoming_digest(),
                item.edit.others
            ])
        })
        .collect::<Vec<_>>();
    let state = json!([env!("HIVE_PACKAGE_VERSION"), state]).to_string();
    Ok(Inspection {
        user_root,
        root,
        config: operational.0,
        skills: operational.1,
        items,
        unfinished: unfinished.into_iter().collect(),
        repair_id: sha256_digest(state.as_bytes()),
        _lease: lease,
    })
}

/// Names the three versions of every waiting file.
pub(in crate::user_install) fn materials(
    inspection: &Inspection,
) -> Result<ActionResult, InstallError> {
    let command = command(&inspection.user_root);
    let unfinished = (!inspection.unfinished.is_empty()).then(|| {
        format!(
            "the update of {} did not finish; after the user approves, run `hive update --non-interactive --confirm`, then `{command}` again",
            inspection.unfinished.join(", ")
        )
    });
    if inspection.items.is_empty() {
        return Ok(result(
            ("success", 0, NONE),
            "no changed Hive file waits to be merged".to_owned(),
            unfinished,
            json!({"files": [], "unfinished_hosts": inspection.unfinished}),
        ));
    }
    let mut files = Vec::new();
    for item in &inspection.items {
        let copy =
            |digest: &str| json!({"file": copy_path(&item.edit.path, digest), "digest": digest});
        let original = &item.edit.original_digest;
        let before = read_with_digest(
            &inspection.root,
            &copy_path(&item.edit.path, original),
            original,
        );
        keep_copy(&inspection.root, &item.edit.path, &item.current)?;
        if let Some(incoming) = &item.incoming {
            keep_copy(&inspection.root, &item.edit.path, incoming)?;
        }
        files.push(json!({
            "path": item.edit.path,
            "host": item.edit.host.as_str(),
            "in_place": item.edit.in_place,
            "before": before.map(|_| copy(original)),
            "incoming": item.incoming.as_ref().map(|_| copy(&item.incoming_digest())),
            "current": copy(&item.edit.edited_digest),
            "also": item.edit.others.iter().map(|digest| copy(digest)).collect::<Vec<_>>(),
        }));
    }
    let mut next = format!(
        "the AI agent reads the files (relative to data.user_root), writes the decisions and runs `{command} --finish --request <decisions.json>`"
    );
    if inspection
        .items
        .iter()
        .any(|item| !item.edit.others.is_empty())
    {
        next.push_str("; the user also changed the app's own copy of a file: merge each version listed under `also` into the same content");
    }
    if let Some(unfinished) = unfinished {
        next = format!("{next}; {unfinished}");
    }
    Ok(result(
        ("blocked", 3, NEEDED),
        format!(
            "new Hive content waits to be merged into {} changed file(s); no installed file changed",
            files.len()
        ),
        Some(next),
        json!({
            "repair_id": inspection.repair_id,
            "user_root": crate::disk_space::strip_verbatim(&inspection.user_root),
            "files": files,
            "unfinished_hosts": inspection.unfinished,
        }),
    ))
}

fn load_decisions(path: &Path) -> Result<Decisions, InstallError> {
    let unreadable = |error: std::io::Error| {
        InstallError::Input(format!("the decisions file cannot be read: {error}"))
    };
    let meta = std::fs::symlink_metadata(path).map_err(unreadable)?;
    if !meta.is_file() || meta.len() > MAX_DECISIONS_BYTES {
        return Err(InstallError::Input(
            "the decisions file must be a regular file within the size limit".to_owned(),
        ));
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    // The parser's position is safe to show; the content is not repeated.
    serde_json::from_slice(&bytes).map_err(|error| {
        InstallError::Input(format!(
            "the decisions file has the wrong shape at line {}, column {}; expected {{\"repair_id\", \"files\": [{{\"path\", \"take\", \"content\"}}]}}",
            error.line(),
            error.column()
        ))
    })
}

/// The `name:` line of a Skill's header.
fn skill_name(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let (header, _) = text.strip_prefix("---\n")?.split_once("\n---")?;
    header
        .lines()
        .find_map(|line| line.strip_prefix("name:"))
        .map(|name| name.trim().to_owned())
}

fn content_problem(
    item: &Item,
    take: Take,
    bytes: Option<&[u8]>,
) -> Option<(&'static str, &'static str)> {
    let bytes = bytes.filter(|_| take != Take::Incoming)?;
    let incoming = item.incoming.as_deref();
    if incoming.is_some_and(|incoming| !fits(&item.edit.path, bytes, incoming)) {
        return Some((
            "host-cannot-load",
            "keep a JSON file valid and a text file readable, not empty; in plugin.json and marketplace.json change only descriptions, or use take incoming and tell the user",
        ));
    }
    if take == Take::Current {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    if text
        .lines()
        .any(|line| line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>") || line == "=======")
    {
        return Some((
            "conflict-markers",
            "resolve the conflict markers in content and remove them",
        ));
    }
    if item.edit.path.ends_with("/SKILL.md")
        && incoming.is_some_and(|incoming| skill_name(bytes) != skill_name(incoming))
    {
        return Some((
            "skill-name-changed",
            "keep the header and its name line as incoming has them",
        ));
    }
    None
}

/// The accepted content per path (`None`: take Hive's file). Every decision is checked at once,
/// so one correction can fix them all.
type Accepted = BTreeMap<String, Option<Vec<u8>>>;

fn check(inspection: &Inspection, decisions: Decisions) -> Result<Accepted, Vec<Value>> {
    let mut problems = Vec::new();
    let mut accepted = BTreeMap::new();
    let mut problem = |path: Option<&str>, problem: &str, fix: &str| {
        problems.push(json!({"path": path, "problem": problem, "fix": fix}));
    };
    if decisions.repair_id != inspection.repair_id {
        problem(
            None,
            "stale-repair-id",
            "a file changed since the decisions were made: run `hive update repair` again, read the files it names and use its repair_id",
        );
        return Err(problems);
    }
    let mut seen = BTreeSet::new();
    for decision in decisions.files {
        let path = decision.path.as_str();
        if !seen.insert(path.to_owned()) {
            problem(Some(path), "duplicate", "keep one decision for this path");
            continue;
        }
        let Some(item) = inspection.items.iter().find(|item| item.edit.path == path) else {
            problem(
                Some(path),
                "not-asked",
                "remove this entry; Hive handles or keeps this file by itself",
            );
            continue;
        };
        let bytes = match (decision.take, decision.content) {
            (Take::Merged, Some(content)) => Some(content.into_bytes()),
            (Take::Merged, None) => {
                problem(
                    Some(path),
                    "content-missing",
                    "add the merged text as content",
                );
                continue;
            }
            (_, Some(_)) => {
                problem(
                    Some(path),
                    "content-unexpected",
                    "use take merged, or remove content",
                );
                continue;
            }
            (Take::Current, None) => Some(item.current.clone()),
            (Take::Incoming, None) => None,
        };
        if let Some((name, fix)) = content_problem(item, decision.take, bytes.as_deref()) {
            problem(Some(path), name, fix);
            continue;
        }
        accepted.insert(decision.path, bytes);
    }
    for item in &inspection.items {
        if !seen.contains(&item.edit.path) {
            problem(
                Some(&item.edit.path),
                "missing",
                "add a decision for this path",
            );
        }
    }
    if problems.is_empty() {
        Ok(accepted)
    } else {
        Err(problems)
    }
}

fn apply_host(inspection: &Inspection, host: UserHost) -> Result<(), String> {
    crate::user_install::apply_configured_host(
        &inspection.user_root,
        selected(host),
        &inspection.config,
        &inspection.skills,
    )
    .map(|_| ())
    .map_err(String::from)
}

/// Lists the decided content for one host, installs it and proves the bytes on disk. A failure
/// restores the list; the host transaction restored the files.
fn finish_host(
    inspection: &Inspection,
    host: UserHost,
    accepted: &Accepted,
    apply: &dyn Fn(&Inspection, UserHost) -> Result<(), String>,
) -> Result<(), String> {
    let root = &inspection.root;
    let text = |error: InstallError| error.message().to_owned();
    let before = load(root);
    let mut ledger = before.clone();
    let decided = inspection
        .items
        .iter()
        .filter(|item| item.edit.host == host)
        .filter_map(|item| Some((item, accepted.get(&item.edit.path)?)))
        .collect::<Vec<_>>();
    for (item, bytes) in &decided {
        // The user's version stays in the backup folder whatever was decided.
        keep_copy(root, &item.edit.path, &item.current).map_err(text)?;
        if let Some(incoming) = &item.incoming {
            keep_copy(root, &item.edit.path, incoming).map_err(text)?;
        }
        let Some(bytes) = bytes else {
            ledger
                .files
                .retain(|edit| edit.host != host || edit.path != item.edit.path);
            continue;
        };
        keep_copy(root, &item.edit.path, bytes).map_err(text)?;
        for edit in &mut ledger.files {
            if edit.host == host && edit.path == item.edit.path {
                edit.original_digest = item.incoming_digest();
                edit.replace_version(sha256_digest(bytes));
                // The decision covers the versions made in the host's own copy as well.
                let merged = std::mem::take(&mut edit.others);
                edit.earlier.extend(merged);
            }
        }
    }
    store(root, &mut ledger).map_err(text)?;
    let installed = apply(inspection, host).and_then(|()| {
        for (item, bytes) in &decided {
            let path = Path::new(&item.edit.path);
            let wanted = bytes.as_ref().or(item.incoming.as_ref());
            let found = super::read_optional_regular(root, path, super::MAX_USER_FILE_BYTES)
                .map_err(text)?;
            if found.as_ref() != wanted {
                return Err(format!(
                    "{} does not hold the decided content",
                    item.edit.path
                ));
            }
        }
        Ok(())
    });
    installed.map_err(|error| {
        let mut before = before;
        match store(root, &mut before) {
            Ok(_) => error,
            Err(second) => format!(
                "{error}; the list of changed files was not restored: {}",
                second.message()
            ),
        }
    })
}

pub(in crate::user_install) fn finish(
    inspection: &Inspection,
    decisions: Decisions,
    apply: &dyn Fn(&Inspection, UserHost) -> Result<(), String>,
) -> Result<ActionResult, InstallError> {
    let command = command(&inspection.user_root);
    if inspection.items.is_empty() {
        return materials(inspection);
    }
    let accepted = match check(inspection, decisions) {
        Ok(accepted) => accepted,
        Err(problems) => {
            let named = problems
                .iter()
                .take(5)
                .map(|problem| {
                    format!(
                        "{}: {}",
                        problem["path"].as_str().unwrap_or("repair_id"),
                        problem["problem"].as_str().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Ok(result(
                ("blocked", 3, REFUSED),
                format!("the decisions were not accepted and nothing changed: {named}"),
                Some(format!(
                    "fix each entry of data.problems and run again: `{command} --finish --request <decisions.json>`"
                )),
                json!({"problems": problems}),
            ));
        }
    };
    let hosts = inspection
        .items
        .iter()
        .map(|item| item.edit.host.as_str())
        .collect::<BTreeSet<_>>();
    let mut failures = Vec::new();
    let mut done = Vec::new();
    for host in super::HOSTS {
        if !hosts.contains(host.as_str()) {
            continue;
        }
        match finish_host(inspection, host, &accepted, apply) {
            Ok(()) => done.extend(
                inspection
                    .items
                    .iter()
                    .filter(|item| item.edit.host == host)
                    .map(|item| item.edit.path.clone()),
            ),
            Err(error) => failures.push(json!({"host": host.as_str(), "reason": error})),
        }
    }
    let data = json!({"merged": done, "failures": failures, "backup": FOLDER,
        "unfinished_hosts": inspection.unfinished});
    let mut answer = if failures.is_empty() {
        result(
            ("success", 0, DONE),
            format!("{} changed Hive file(s) installed as decided", done.len()),
            None,
            data,
        )
    } else {
        let named = failures
            .iter()
            .map(|failure| {
                format!(
                    "{}: {}",
                    failure["host"].as_str().unwrap_or_default(),
                    failure["reason"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        result(
            ("verification-failed", 5, FAILED),
            format!("the files of at least one host were put back: {named}"),
            Some(format!(
                "correct what the message names, then start again with `{command} --output json`"
            )),
            data,
        )
    };
    answer.changed_paths = done;
    Ok(answer)
}
