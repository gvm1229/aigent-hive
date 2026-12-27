//! `hive project register` and `hive project list`: the project catalog (cross-project design,
//! PR-A; sub-function Apollon).
//!
//! The catalog is the existing collection registry (`~/.hive/config/collections.yml`); there is
//! no second store. A project with `.hive/` is registered through the first-record path, the
//! same rules as `hive setup`. A project without `.hive/` becomes a directory collection with
//! project-private visibility, and nothing is written into its folder. Its identity seed is the
//! git root commit, or a user-given `--id`; a path is never a seed. Git worktrees and copies of
//! one repository share the root commit, so they join the same project as extra folders. Two
//! different projects with one root commit (template clones, forks) are never merged: the
//! command is blocked and asks for `--id`. Each project has a derived card ([`card`]).
mod card;

pub(crate) use card::card_collection_id;

use crate::ActionResult;
use card::{CardInput, CardOutcome};
use hive_wiki::collection::{
    derive_collection_id, folded_alias, validate_catalog_alias, CollectionKind, CollectionRecord,
    CollectionRegistry, CollectionState, CollectionVisibility, COLLECTION_SCHEMA_VERSION,
    MAX_CATALOG_ALIASES,
};
use hive_wiki::project_link::{is_link_alias, ProjectLinks};
use hive_wiki::shared::{canonical_root, PROJECT_REGISTRY_RELATIVE};
use hive_wiki::store::{CollectionRegistration, RagStore, COLLECTION_REGISTRY_RELATIVE};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const REGISTER: &str = "RegisterProject";
const LIST: &str = "ListProjects";
const HARNESS: &str = ".hive/config/harness.toml";
const DIRECTORY_NAMESPACE: &str = "directory";

type Refusal = Box<ActionResult>;
/// The options of `hive project register` besides `--user-root` and `--output`.
const REGISTER_OPTIONS: &[&str] = &["--target", "--id", "--alias"];

/// Route `hive project register|list`.
pub(crate) fn run(action: &str, arguments: &[String]) -> ExitCode {
    let result = match action {
        "register" => register(arguments),
        _ => list(arguments),
    };
    crate::emit_action_result(&result.unwrap_or_else(|refusal| *refusal))
}

fn refusal(
    action: &'static str,
    status: &'static str,
    code: &'static str,
    message: impl Into<String>,
) -> Refusal {
    Box::new(ActionResult {
        schema_version: 1,
        action,
        status,
        exit_code: match status {
            "error" => 2,
            _ => 3,
        },
        code,
        message: message.into(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    })
}

fn blocked(code: &'static str, message: impl Into<String>, next: String, data: Value) -> Refusal {
    let mut result = refusal(REGISTER, "blocked", code, message);
    result.next_action = Some(next);
    result.data = Some(data);
    result
}

struct Options {
    target: Option<PathBuf>,
    user_root: Option<PathBuf>,
    id: Option<String>,
    aliases: Vec<String>,
}

fn parse(action: &'static str, arguments: &[String], allow: &[&str]) -> Result<Options, Refusal> {
    let invalid =
        |message: String| refusal(action, "error", "hive.project-catalog-invalid", message);
    let mut options = Options {
        target: None,
        user_root: None,
        id: None,
        aliases: Vec::new(),
    };
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| invalid(format!("missing value for {option}")))?;
        let duplicate = |slot: bool| {
            if slot {
                Err(invalid(format!("duplicate option: {option}")))
            } else {
                Ok(())
            }
        };
        match option {
            "--output" if value == "json" => {}
            "--target" if allow.contains(&option) => {
                duplicate(options.target.is_some())?;
                options.target = Some(PathBuf::from(value));
            }
            "--user-root" => {
                duplicate(options.user_root.is_some())?;
                options.user_root = Some(PathBuf::from(value));
            }
            "--id" if allow.contains(&option) => {
                duplicate(options.id.is_some())?;
                options.id = Some(value.trim().to_owned());
            }
            "--alias" if allow.contains(&option) => {
                options.aliases.extend(
                    value
                        .split(',')
                        .filter(|alias| !alias.trim().is_empty())
                        .map(str::to_owned),
                );
            }
            _ => return Err(invalid(format!("unknown option: {option} {value}"))),
        }
        index += 2;
    }
    Ok(options)
}

/// Whether the parser of `hive project register|list` accepts the arguments. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(action: &str, arguments: &[String]) -> Result<(), String> {
    let allow: &[&str] = if action == "register" {
        REGISTER_OPTIONS
    } else {
        &[]
    };
    parse(LIST, arguments, allow)
        .map(drop)
        .map_err(|refused| refused.message.clone())
}

fn user_root(action: &'static str, options: &Options) -> Result<PathBuf, Refusal> {
    let root = match &options.user_root {
        Some(root) => root.clone(),
        None => crate::user_install::resolve_user_root_path()
            .map_err(|message| refusal(action, "error", "hive.project-catalog-invalid", message))?,
    };
    let root = canonical_root(&root).map_err(|error| {
        refusal(
            action,
            "error",
            "hive.project-catalog-invalid",
            format!("--user-root: {error}"),
        )
    })?;
    catalog_available(&root).map_err(|message| {
        refusal(
            action,
            "conflict",
            "hive.project-catalog-unavailable",
            message,
        )
    })?;
    Ok(root)
}

/// The catalog needs the Markdown global Wiki. The catalog is the knowledge store's collection
/// registry, and every write to it (`RagStore::sync_project_registry`, collection registration)
/// is a canonical knowledge-store commit that also publishes a new generation of the shared
/// `SQLite` index. While the Wiki is off Hive keeps that index absent on purpose (setup removes
/// it and `validate_shared_derived_state_absent` fails if it reappears), and the Notion backend
/// has no local Markdown store at all. So the catalog is skipped instead of recreating state the
/// user turned off; turning the Wiki on later runs [`refresh_all`] from user setup.
fn catalog_available(user_root: &Path) -> Result<(), String> {
    match crate::user_setup::operational_wiki_preferences(user_root) {
        Ok(wiki) if wiki.enabled && wiki.backend == crate::user_setup::WikiBackend::Markdown => {
            Ok(())
        }
        Ok(_) => Err(
            "the project catalog lives in the Markdown global Wiki, which is off or uses another backend; nothing changed"
                .to_owned(),
        ),
        Err(message) => Err(message),
    }
}

/// The current catalog, after the registered `.hive/` projects are synchronized into it.
fn catalog(user_root: &Path, store: &RagStore) -> Result<CollectionRegistry, String> {
    if user_root.join(PROJECT_REGISTRY_RELATIVE).is_file() {
        hive_wiki::shared::sync_current_project_registry(user_root, store)
            .map_err(|error| format!("the project registry could not be synchronized: {error}"))?;
    }
    if user_root.join(COLLECTION_REGISTRY_RELATIVE).is_file() {
        store.load_registry().map_err(|error| error.to_string())
    } else {
        Ok(CollectionRegistry {
            schema_version: COLLECTION_SCHEMA_VERSION,
            collections: Vec::new(),
        })
    }
}

fn is_project(record: &CollectionRecord) -> bool {
    matches!(
        record.kind,
        CollectionKind::RegisteredProject | CollectionKind::Directory
    ) && !ProjectLinks::of(record).moved
}

/// Every folder of a project: its attached locator first, then recorded worktrees and copies.
fn folders(record: &CollectionRecord) -> Vec<PathBuf> {
    record
        .local_locator
        .iter()
        .chain(&record.extra_locators)
        .map(PathBuf::from)
        .collect()
}

fn primary_folder(record: &CollectionRecord) -> Option<PathBuf> {
    folders(record).into_iter().find(|folder| folder.is_dir())
}

/// User aliases: every alias except the legacy project ID the registry adds itself.
fn user_aliases(record: &CollectionRecord) -> Vec<String> {
    record
        .aliases
        .iter()
        .filter(|alias| {
            record.source_project_id.as_deref() != Some(alias.as_str()) && !is_link_alias(alias)
        })
        .cloned()
        .collect()
}

fn display_name(record: &CollectionRecord) -> String {
    user_aliases(record)
        .into_iter()
        .next()
        .or_else(|| {
            folders(record).iter().find_map(|folder| {
                folder
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
        })
        .unwrap_or_else(|| record.collection_id.clone())
}

fn same_folder(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
    } else {
        left == right
    }
}

fn find_by_folder<'a>(
    registry: &'a CollectionRegistry,
    folder: &Path,
) -> Option<&'a CollectionRecord> {
    registry
        .collections
        .iter()
        .filter(|record| is_project(record))
        .find(|record| {
            folders(record)
                .iter()
                .any(|known| same_folder(known, folder))
        })
}

/// The git root commit of a repository top folder, or `None` for a folder that is not one.
/// A history with several roots uses the smallest, so every copy picks the same one.
pub(crate) fn root_commit(folder: &Path) -> Option<String> {
    std::fs::symlink_metadata(folder.join(".git")).ok()?;
    let output = crate::user_install::git_command()
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "core.fsmonitor=false",
            "rev-list",
            "--max-parents=0",
            "HEAD",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| {
            matches!(line.len(), 40 | 64) && line.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .map(str::to_owned)
        .min()
}

/// Catalog projects whose identity or folder resolves to this root commit.
fn same_root(registry: &CollectionRegistry, root: &str) -> Vec<String> {
    let seeded = derive_collection_id(DIRECTORY_NAMESPACE, root).ok();
    registry
        .collections
        .iter()
        .filter(|record| is_project(record))
        .filter(|record| {
            seeded.as_deref() == Some(record.collection_id.as_str())
                || primary_folder(record)
                    .and_then(|folder| root_commit(&folder))
                    .as_deref()
                    == Some(root)
        })
        .map(|record| record.collection_id.clone())
        .collect()
}

/// Leave out projects of another computer that only share the first commit, as forks and copies
/// do. The same address proves the project; otherwise the next cloud sync asks. Returns whether
/// one was left out.
fn drop_unproven(
    user_root: &Path,
    registry: &CollectionRegistry,
    folder: &Path,
    matches: &mut Vec<String>,
) -> bool {
    let foreign = |id: &String| {
        registry
            .collections
            .iter()
            .find(|record| &record.collection_id == id)
            .map(ProjectLinks::of)
            .filter(|links| links.elsewhere)
    };
    if !matches.iter().any(|id| foreign(id).is_some()) {
        return false;
    }
    let keys =
        crate::knowledge::project_evidence(folder).map_or_else(BTreeSet::new, |found| found.keys);
    let known = matches.len();
    // What another cloud said proves nothing.
    let cloud = crate::knowledge::cloud_in_use(user_root);
    let proven =
        |links: ProjectLinks| cloud.is_some() && links.cloud == cloud && links.has_key(&keys);
    matches.retain(|id| foreign(id).is_none_or(proven));
    let apart = matches.len() < known;
    let proven = matches
        .iter()
        .filter(|id| foreign(id).is_some())
        .cloned()
        .collect::<Vec<_>>();
    if proven.len() == 1 {
        // The address decides also when a fork with the same first commit is here.
        *matches = proven;
    }
    apart
}

/// The plain first commit already names the project of the other computer.
fn separate_seed(root: &str) -> String {
    let moment = format!("{:?}{}", std::time::SystemTime::now(), std::process::id());
    let digest = hive_core::sha256_digest(moment.as_bytes());
    format!("{root}-{}", &digest["sha256:".len()..][..16])
}

fn candidates(registry: &CollectionRegistry, ids: &[String]) -> Value {
    Value::Array(
        registry
            .collections
            .iter()
            .filter(|record| ids.contains(&record.collection_id))
            .map(|record| {
                json!({"collection_id": record.collection_id, "name": display_name(record),
                    "folders": folders(record)})
            })
            .collect(),
    )
}

/// Validate the requested aliases against the cap and every other project's names.
fn check_aliases(
    registry: &CollectionRegistry,
    owner: Option<&str>,
    aliases: &[String],
) -> Result<Vec<String>, Refusal> {
    let mut accepted = Vec::new();
    let mut seen = BTreeSet::new();
    for alias in aliases {
        let alias = validate_catalog_alias(alias).map_err(|error| {
            refusal(
                REGISTER,
                "error",
                "hive.project-catalog-invalid",
                error.to_string(),
            )
        })?;
        if seen.insert(folded_alias(&alias)) {
            accepted.push(alias);
        }
    }
    for alias in &accepted {
        let folded = folded_alias(alias);
        let taken = registry.collections.iter().find(|record| {
            Some(record.collection_id.as_str()) != owner
                && record
                    .aliases
                    .iter()
                    .chain(std::iter::once(&record.collection_id))
                    .chain(record.source_project_id.iter())
                    .any(|name| folded_alias(name) == folded)
        });
        if let Some(record) = taken {
            return Err(blocked(
                "hive.project-alias-conflict",
                format!("alias `{alias}` already names another project; nothing changed"),
                "Choose another --alias for this project.".to_owned(),
                json!({"alias": alias, "taken_by": candidates(registry, std::slice::from_ref(&record.collection_id))}),
            ));
        }
    }
    let existing = owner
        .and_then(|id| {
            registry
                .collections
                .iter()
                .find(|record| record.collection_id == id)
        })
        .map_or_else(Vec::new, user_aliases);
    let total = existing
        .iter()
        .chain(&accepted)
        .map(|alias| folded_alias(alias))
        .collect::<BTreeSet<_>>()
        .len();
    if total > MAX_CATALOG_ALIASES {
        return Err(blocked(
            "hive.project-alias-limit",
            format!("a project keeps at most {MAX_CATALOG_ALIASES} aliases; it would have {total}; nothing changed"),
            format!("Pass at most {} new --alias values.", MAX_CATALOG_ALIASES.saturating_sub(existing.len())),
            json!({"existing": existing, "requested": accepted}),
        ));
    }
    Ok(accepted)
}

/// How a register run resolved the folder.
struct Resolution {
    collection_id: String,
    outcome: &'static str,
    identity: &'static str,
    changed: Vec<String>,
}

fn register(arguments: &[String]) -> Result<ActionResult, Refusal> {
    let mut options = parse(REGISTER, arguments, REGISTER_OPTIONS)?;
    let user_root = user_root(REGISTER, &options)?;
    options.user_root = Some(user_root.clone());
    let invalid =
        |message: String| refusal(REGISTER, "error", "hive.project-catalog-invalid", message);
    let target = match &options.target {
        Some(target) => target.clone(),
        None => std::env::current_dir().map_err(|error| invalid(error.to_string()))?,
    };
    let folder = canonical_root(&target).map_err(|error| invalid(format!("--target: {error}")))?;
    if same_folder(&folder, &user_root) {
        return Err(invalid("the user root is not a project folder".to_owned()));
    }
    hive_core::ensure_consumer_target(&folder).map_err(|error| invalid(error.to_string()))?;
    if let Some(id) = &options.id {
        derive_collection_id(DIRECTORY_NAMESPACE, id)
            .map_err(|error| invalid(format!("--id: {error}")))?;
    }
    let store = RagStore::open(&user_root).map_err(|error| conflict(&error.to_string()))?;
    let registry = catalog(&user_root, &store).map_err(|message| conflict(&message))?;
    let resolution = resolve(&user_root, &store, &registry, &folder, &options)?;
    finish(&user_root, &store, &resolution)
}

/// `hive project register` for tests: the result as JSON, refusals included.
#[cfg(test)]
pub(crate) fn register_for_test(user_root: &Path, folder: &Path, aliases: &[&str]) -> Value {
    let mut arguments = vec![
        "--target".to_owned(),
        folder.to_string_lossy().into_owned(),
        "--user-root".to_owned(),
        user_root.to_string_lossy().into_owned(),
    ];
    for alias in aliases {
        arguments.extend(["--alias".to_owned(), (*alias).to_owned()]);
    }
    let result = register(&arguments).unwrap_or_else(|refusal| *refusal);
    serde_json::to_value(&result).expect("result JSON")
}

fn conflict(message: &str) -> Refusal {
    refusal(
        REGISTER,
        "conflict",
        "hive.project-catalog-conflict",
        message,
    )
}

fn store_error(error: &hive_wiki::WikiError) -> Refusal {
    conflict(&format!("the catalog was not changed: {error}"))
}

fn resolve(
    user_root: &Path,
    store: &RagStore,
    registry: &CollectionRegistry,
    folder: &Path,
    options: &Options,
) -> Result<Resolution, Refusal> {
    if let Some(record) = find_by_folder(registry, folder) {
        if options.id.is_some() {
            return Err(refusal(
                REGISTER,
                "error",
                "hive.project-catalog-invalid",
                format!(
                    "{} is already registered as {}; --id names a new project only",
                    folder.display(),
                    display_name(record)
                ),
            ));
        }
        return add_to(
            store,
            registry,
            record,
            None,
            options,
            "already-registered",
            "existing",
        );
    }
    let has_hive = folder.join(HARNESS).is_file()
        && crate::knowledge::auto_register::linked_worktree_main(folder).is_none();
    if has_hive && options.id.is_some() {
        return Err(refusal(
            REGISTER,
            "error",
            "hive.project-catalog-invalid",
            "a folder with .hive/ keeps its Hive project identity; --id is only for folders without .hive/",
        ));
    }
    if let Some(id) = &options.id {
        let seeded = derive_collection_id(DIRECTORY_NAMESPACE, id).unwrap_or_default();
        if let Some(record) = registry
            .collections
            .iter()
            .find(|record| record.collection_id == seeded)
        {
            return add_to(
                store,
                registry,
                record,
                Some(folder),
                options,
                "folder-added",
                "user-id",
            );
        }
        return create(store, registry, folder, id, options, "user-id");
    }
    let root = root_commit(folder);
    let mut matches = root
        .as_deref()
        .map_or_else(Vec::new, |root| same_root(registry, root));
    let apart = drop_unproven(store.root_path(), registry, folder, &mut matches);
    if let [only] = matches.as_slice() {
        let record = registry
            .collections
            .iter()
            .find(|record| &record.collection_id == only)
            .ok_or_else(|| conflict("the matched project disappeared"))?;
        return add_to(
            store,
            registry,
            record,
            Some(folder),
            options,
            "folder-added",
            "git-root-commit",
        );
    }
    if has_hive {
        return register_hive(user_root, store, folder, options);
    }
    let Some(root) = root else {
        return Err(blocked(
            "hive.project-id-required",
            format!(
                "{} has no git history to identify it; nothing changed",
                folder.display()
            ),
            format!(
                "Name it once: `hive project register --target \"{}\" --id <name>`.",
                folder.display()
            ),
            json!({"folder": folder}),
        ));
    };
    if matches.len() > 1 {
        return Err(blocked(
            "hive.project-identity-ambiguous",
            format!("{} projects share this folder's first git commit (template copies or forks); it is never merged silently; nothing changed", matches.len()),
            format!("Give this project its own name: `hive project register --target \"{}\" --id <name>`.", folder.display()),
            json!({"folder": folder, "root_commit": root, "candidates": candidates(registry, &matches)}),
        ));
    }
    let seed = if apart { separate_seed(&root) } else { root };
    create(store, registry, folder, &seed, options, "git-root-commit")
}

fn add_to(
    store: &RagStore,
    registry: &CollectionRegistry,
    record: &CollectionRecord,
    folder: Option<&Path>,
    options: &Options,
    outcome: &'static str,
    identity: &'static str,
) -> Result<Resolution, Refusal> {
    let aliases = check_aliases(registry, Some(&record.collection_id), &options.aliases)?;
    // A directory project whose own folder is gone moved: the new folder becomes its locator.
    let moved = folder.is_some()
        && record.kind == CollectionKind::Directory
        && record
            .local_locator
            .as_deref()
            .is_none_or(|locator| !Path::new(locator).is_dir());
    let mut changed = Vec::new();
    let mut outcome = outcome;
    if moved {
        let (_, digest) = store
            .load_registry_snapshot()
            .map_err(|error| store_error(&error))?;
        let commit = store
            .set_collection_attachment(&record.collection_id, folder, &digest)
            .map_err(|error| store_error(&error))?;
        changed.extend(commit.store.changed_paths);
        outcome = "moved";
    }
    let new_folder = folder.filter(|folder| {
        !moved
            && !folders(record)
                .iter()
                .any(|known| same_folder(known, folder))
    });
    if let (Some(_), Some(user_root)) = (new_folder, options.user_root.as_deref()) {
        // An older 0.17 test build refuses `extra_locators`; this copy is the rollback path.
        crate::user_install::backup::before_catalog_move(user_root).map_err(|message| {
            conflict(&format!("no backup before recording the folder: {message}"))
        })?;
    }
    let commit = store
        .update_collection_catalog(
            &record.collection_id,
            if moved { None } else { folder },
            &aliases,
        )
        .map_err(|error| store_error(&error))?;
    changed.extend(commit.store.changed_paths);
    if outcome == "already-registered" && !changed.is_empty() {
        outcome = "aliases-added";
    }
    Ok(Resolution {
        collection_id: record.collection_id.clone(),
        outcome,
        identity,
        changed,
    })
}

fn create(
    store: &RagStore,
    registry: &CollectionRegistry,
    folder: &Path,
    seed: &str,
    options: &Options,
    identity: &'static str,
) -> Result<Resolution, Refusal> {
    let aliases = check_aliases(registry, None, &options.aliases)?;
    let commit = store
        .register_collection(CollectionRegistration {
            collection_id: None,
            kind: CollectionKind::Directory,
            state: CollectionState::Attached,
            aliases,
            local_locator: Some(folder.to_path_buf()),
            source_project_id: None,
            default_visibility: CollectionVisibility::ProjectPrivate,
            portable_identity: Some(seed.to_owned()),
            reviewed_inventory_digest: None,
        })
        .map_err(|error| store_error(&error))?;
    Ok(Resolution {
        collection_id: commit.collection.collection_id,
        outcome: "registered",
        identity,
        changed: commit.store.changed_paths,
    })
}

fn register_hive(
    user_root: &Path,
    store: &RagStore,
    folder: &Path,
    options: &Options,
) -> Result<Resolution, Refusal> {
    let mut changed = Vec::new();
    if crate::knowledge::auto_register::register_hive_project(folder, user_root)
        .map_err(|error| conflict(&error.to_string()))?
        .is_some()
    {
        changed.push(PROJECT_REGISTRY_RELATIVE.to_owned());
    }
    let registry = catalog(user_root, store).map_err(|message| conflict(&message))?;
    let record = find_by_folder(&registry, folder)
        .ok_or_else(|| conflict("the registered Hive project has no catalog entry"))?;
    let mut resolution = add_to(
        store,
        &registry,
        record,
        None,
        options,
        "registered",
        "hive-project",
    )?;
    resolution.changed.append(&mut changed);
    resolution.outcome = "registered";
    Ok(resolution)
}

fn finish(
    user_root: &Path,
    store: &RagStore,
    resolution: &Resolution,
) -> Result<ActionResult, Refusal> {
    let registry = store.load_registry().map_err(|error| store_error(&error))?;
    let record = registry
        .collections
        .iter()
        .find(|record| record.collection_id == resolution.collection_id)
        .ok_or_else(|| conflict("the catalog lost the registered project"))?;
    let card = refresh_card(user_root, record);
    let mut changed = resolution
        .changed
        .iter()
        .map(|path| format!("user-root:{path}"))
        .collect::<Vec<_>>();
    if let Ok(card) = &card {
        if card.status != "current" && card.card.is_some() {
            changed.push(format!("user-root:{}", card.relative));
        }
    }
    changed.sort();
    changed.dedup();
    let name = display_name(record);
    let message = match resolution.outcome {
        "registered" => {
            format!("registered {name} in the project catalog; nothing was written in its folder")
        }
        "folder-added" => format!(
            "added this folder to {name}: it is the same project (same first git commit or --id)"
        ),
        "moved" => format!("{name} moved: its catalog entry now points at this folder"),
        "aliases-added" => format!("{name} was already registered; added its new aliases"),
        _ => format!("{name} is already registered; nothing changed"),
    };
    let next_action = (resolution.outcome == "folder-added" && resolution.identity == "git-root-commit").then(|| {
        "If this folder is a different project (a template copy or fork), register it with its own name: `hive project register --target <folder> --id <name>`.".to_owned()
    });
    Ok(ActionResult {
        schema_version: 1,
        action: REGISTER,
        status: "success",
        exit_code: 0,
        code: if changed.is_empty() {
            "hive.project-already-registered"
        } else {
            "hive.project-registered"
        },
        message,
        changed_paths: changed,
        evidence: Vec::new(),
        next_action,
        data: Some(json!({
            "outcome": resolution.outcome,
            "identity": resolution.identity,
            "project": entry_view(record, card.as_ref().ok()),
            "card_error": card.as_ref().err(),
            "repository_files_written": 0,
        })),
    })
}

fn refresh_card(user_root: &Path, record: &CollectionRecord) -> Result<CardOutcome, String> {
    let name = display_name(record);
    let folder = primary_folder(record);
    card::refresh(
        user_root,
        &CardInput {
            collection_id: &record.collection_id,
            name: &name,
            folder: folder.as_deref(),
        },
    )
}

fn entry_view(record: &CollectionRecord, card: Option<&CardOutcome>) -> Value {
    let primary = primary_folder(record);
    json!({
        "collection_id": record.collection_id,
        "name": display_name(record),
        "kind": record.kind,
        "state": record.state,
        "has_hive": record.kind == CollectionKind::RegisteredProject,
        "aliases": user_aliases(record),
        "folders": folders(record),
        "folder_missing": primary.is_none(),
        "card": card.map(CardOutcome::view),
    })
}

/// Cards for every catalog project, with orphan cards removed.
pub(crate) struct Refreshed {
    pub(crate) entries: Vec<Value>,
    pub(crate) removed_orphans: Vec<String>,
    pub(crate) errors: BTreeMap<String, String>,
}

/// Synchronize the catalog with the project registry and bring every card up to date.
///
/// # Errors
///
/// Returns an error when the catalog is unavailable or cannot be read.
pub(crate) fn refresh_all(user_root: &Path) -> Result<Refreshed, String> {
    catalog_available(user_root)?;
    let store = RagStore::open(user_root).map_err(|error| error.to_string())?;
    let registry = catalog(user_root, &store)?;
    let mut entries = Vec::new();
    let mut errors = BTreeMap::new();
    let mut known = BTreeSet::new();
    for record in registry
        .collections
        .iter()
        .filter(|record| is_project(record))
    {
        known.insert(record.collection_id.clone());
        let card = refresh_card(user_root, record);
        if let Err(error) = &card {
            errors.insert(record.collection_id.clone(), error.clone());
        }
        entries.push(entry_view(record, card.as_ref().ok()));
    }
    let removed_orphans = card::remove_orphans(user_root, &known);
    Ok(Refreshed {
        entries,
        removed_orphans,
        errors,
    })
}

/// The collection ids of every catalog project, read without changing anything; empty when
/// there is no catalog. The Hades sweep uses it to find cards of projects that left the catalog.
///
/// # Errors
///
/// Returns an error when the catalog exists but cannot be read.
pub(crate) fn live_project_ids(user_root: &Path) -> Result<BTreeSet<String>, String> {
    if !user_root.join(COLLECTION_REGISTRY_RELATIVE).exists() {
        return Ok(BTreeSet::new());
    }
    let registry = RagStore::open(user_root)
        .and_then(|store| store.load_registry())
        .map_err(|error| error.to_string())?;
    Ok(registry
        .collections
        .into_iter()
        .filter(is_project)
        .map(|record| record.collection_id)
        .collect())
}

/// Whether the project catalog can be used here (the Markdown global Wiki is on).
pub(crate) fn catalog_ready(user_root: &Path) -> bool {
    catalog_available(user_root).is_ok()
}

/// One catalog project with the names a fact or prompt may mention: user aliases, the shown
/// name and folder names. Nothing is read from disk.
fn named_view(record: &CollectionRecord) -> hive_wiki::optimize::CatalogProject {
    let mut names = user_aliases(record);
    names.push(display_name(record));
    names.extend(folders(record).iter().filter_map(|folder| {
        folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }));
    let mut seen = BTreeSet::new();
    names.retain(|name| seen.insert(folded_alias(name)));
    hive_wiki::optimize::CatalogProject {
        collection_id: record.collection_id.clone(),
        name: display_name(record),
        names,
        ..hive_wiki::optimize::CatalogProject::default()
    }
}

/// Catalog projects with their names only, for the prompt hook's pointer line (PR-C).
pub(crate) fn prompt_projects(
    registry: &CollectionRegistry,
) -> Vec<hive_wiki::optimize::CatalogProject> {
    registry
        .collections
        .iter()
        .filter(|record| is_project(record))
        .map(named_view)
        .collect()
}

/// Catalog projects as the optimize plan sees them, from a loaded registry: names, a missing
/// folder and deleted card evidence, read without changing anything (cross-project PR-C).
pub(crate) fn plan_projects(
    user_root: &Path,
    registry: &CollectionRegistry,
) -> Vec<hive_wiki::optimize::CatalogProject> {
    registry
        .collections
        .iter()
        .filter(|record| is_project(record))
        .map(|record| {
            let primary = primary_folder(record);
            hive_wiki::optimize::CatalogProject {
                folder_missing: primary.is_none(),
                missing_sources: primary.map_or_else(Vec::new, |folder| {
                    card::missing_sources(user_root, &record.collection_id, &folder)
                }),
                ..named_view(record)
            }
        })
        .collect()
}

/// The catalog for the optimize plan, read-only: unavailable (with the reason) when the
/// Markdown global Wiki is off or uses another backend, or when the registry cannot be read.
pub(crate) fn plan_catalog(user_root: &Path) -> hive_wiki::optimize::CatalogView {
    use hive_wiki::optimize::CatalogView;
    if let Err(reason) = catalog_available(user_root) {
        return CatalogView::Unavailable(reason);
    }
    let registry = if user_root.join(COLLECTION_REGISTRY_RELATIVE).is_file() {
        match RagStore::open(user_root).and_then(|store| store.load_registry()) {
            Ok(registry) => registry,
            Err(error) => {
                return CatalogView::Unavailable(format!(
                    "the project catalog could not be read: {error}"
                ))
            }
        }
    } else {
        CollectionRegistry {
            schema_version: COLLECTION_SCHEMA_VERSION,
            collections: Vec::new(),
        }
    };
    CatalogView::Known {
        projects: plan_projects(user_root, &registry),
        other_collections: registry
            .collections
            .iter()
            .filter(|record| !is_project(record))
            .map(|record| record.collection_id.clone())
            .collect(),
    }
}

/// A catalog project named by `--project` on `remember` or `retrieve` (cross-project PR-B).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NamedProject {
    pub(crate) collection_id: String,
    pub(crate) name: String,
}

/// Why a `--project` name found no single catalog project.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NamedLookupError {
    /// The Markdown global Wiki is off or uses another backend (Notion): there is no catalog.
    Unavailable(String),
    /// No project has this name; the known project names are listed.
    Unknown(Vec<String>),
    /// Several projects answer to this name; the candidates are listed.
    Ambiguous(Value),
    /// The catalog exists but could not be read.
    Unreadable(String),
}

/// Find one catalog project by collection id, alias or folder name, read-only.
///
/// The id and aliases resolve through the collection registry's own resolution, so a name two
/// projects share is ambiguous there too; only when that finds nothing does the shown name (first
/// alias or folder name) match, case-insensitively.
///
/// # Errors
///
/// Returns why the name found no single project.
pub(crate) fn find_named(user_root: &Path, name: &str) -> Result<NamedProject, NamedLookupError> {
    catalog_available(user_root).map_err(NamedLookupError::Unavailable)?;
    let registry = if user_root.join(COLLECTION_REGISTRY_RELATIVE).is_file() {
        RagStore::open(user_root)
            .and_then(|store| store.load_registry())
            .map_err(|error| NamedLookupError::Unreadable(error.to_string()))?
    } else {
        CollectionRegistry {
            schema_version: COLLECTION_SCHEMA_VERSION,
            collections: Vec::new(),
        }
    };
    let project_ids = |ids: Vec<String>| {
        ids.into_iter()
            .filter(|id| {
                registry
                    .collections
                    .iter()
                    .any(|record| &record.collection_id == id && is_project(record))
            })
            .collect::<Vec<_>>()
    };
    let mut matches = match registry.resolve_collection(name.trim()) {
        hive_wiki::collection::CollectionResolution::Resolved(id) => project_ids(vec![id]),
        hive_wiki::collection::CollectionResolution::Ambiguous(ids) => project_ids(ids),
        hive_wiki::collection::CollectionResolution::Unknown => Vec::new(),
    };
    if matches.is_empty() {
        let folded = folded_alias(name.trim());
        matches = registry
            .collections
            .iter()
            .filter(|record| is_project(record))
            .filter(|record| {
                folded_alias(&display_name(record)) == folded
                    || folders(record).iter().any(|folder| {
                        folder
                            .file_name()
                            .is_some_and(|base| folded_alias(&base.to_string_lossy()) == folded)
                    })
            })
            .map(|record| record.collection_id.clone())
            .collect();
    }
    match matches.as_slice() {
        [] => Err(NamedLookupError::Unknown(
            registry
                .collections
                .iter()
                .filter(|record| is_project(record))
                .map(display_name)
                .collect(),
        )),
        [only] => Ok(NamedProject {
            collection_id: only.clone(),
            name: registry
                .collections
                .iter()
                .find(|record| &record.collection_id == only)
                .map_or_else(|| only.clone(), display_name),
        }),
        _ => Err(NamedLookupError::Ambiguous(candidates(&registry, &matches))),
    }
}

/// After `hive setup --scope project` or a project refresh: make sure the project is in the
/// catalog (first-record path for a `.hive/` project) and its card is current. Best effort:
/// the catalog is derived convenience and never fails the setup or refresh itself.
pub(crate) fn after_project_change(user_root: &Path, folder: &Path) {
    if catalog_available(user_root).is_err() {
        return;
    }
    let Ok(folder) = canonical_root(folder) else {
        return;
    };
    let _ = crate::knowledge::auto_register::register_hive_project(&folder, user_root);
    let Ok(store) = RagStore::open(user_root) else {
        return;
    };
    let Ok(registry) = catalog(user_root, &store) else {
        return;
    };
    if let Some(record) = find_by_folder(&registry, &folder) {
        let _ = refresh_card(user_root, record);
    }
}

fn list(arguments: &[String]) -> Result<ActionResult, Refusal> {
    let options = parse(LIST, arguments, &[])?;
    let user_root = user_root(LIST, &options)?;
    let refreshed = refresh_all(&user_root)
        .map_err(|message| refusal(LIST, "conflict", "hive.project-catalog-conflict", message))?;
    let names = refreshed
        .entries
        .iter()
        .map(|entry| {
            let stale = entry["card"]["stale"] == true;
            let missing = entry["folder_missing"] == true;
            let name = entry["name"].as_str().unwrap_or_default();
            match (stale, missing) {
                (_, true) => format!("{name} (folder missing)"),
                (true, false) => format!("{name} (card rebuilt)"),
                _ => name.to_owned(),
            }
        })
        .collect::<Vec<_>>();
    let message = if names.is_empty() {
        "the project catalog is empty; register a folder with `hive project register --target <folder>`".to_owned()
    } else {
        format!("{} catalog projects: {}", names.len(), names.join(", "))
    };
    Ok(ActionResult {
        schema_version: 1,
        action: LIST,
        status: "success",
        exit_code: 0,
        code: "hive.project-catalog-listed",
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "projects": refreshed.entries,
            "removed_orphan_cards": refreshed.removed_orphans,
            "card_errors": refreshed.errors,
        })),
    })
}

#[cfg(test)]
mod tests;
