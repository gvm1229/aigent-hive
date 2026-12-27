//! `hive project registry rebuild`: rebuild `~/.hive/config/projects.yml` from projects found on
//! disk (OV160-016 change 9, OV170-026).
//!
//! The registry lists the projects whose Wiki the user-level index reads. When it was lost, the
//! projects themselves still carry `.hive/config/harness.toml`. The command scans one folder
//! (the folder itself and up to three levels below it, no symlinks, no hidden folders), and
//! merges what it finds: an entry is only ever added, never changed or removed. Each new entry
//! uses the same rules as `hive setup` (`reconcile_project_registry`): the canonical root, the id
//! `project-<first 24 hex of sha256(root)>` (or the one shared with another computer), `enabled` = `wiki_enabled`, the Wiki language and
//! `project-private` visibility. Without `--confirm` it is a preview with an approval digest;
//! with the exact digest it first copies the current registry to `hive-backups/`, then adds.
//!
//! A Git linked worktree (a folder whose `.git` is a file pointing into
//! `<main>/.git/worktrees/<name>`) is never a candidate (maintainer decision 2026-11-30): it is a
//! second checkout of a repository, so it is reported under `skipped` with the reason
//! `git-worktree` and its main repository. Hive still works inside such folders; only the shared
//! knowledge registry leaves them out.
use crate::run::{parse_options, required};
use crate::user_setup::InterfaceLanguage;
use crate::{emit_action_result, ActionResult};
use hive_core::sha256_digest;
use hive_wiki::shared::{
    canonical_root, KnowledgeLanguage, KnowledgeVisibility, RegisteredProject,
    PROJECT_REGISTRY_RELATIVE,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const ACTION: &str = "RebuildProjectRegistry";
const HARNESS: &str = ".hive/config/harness.toml";
const MAX_DEPTH: usize = 3;
const MAX_HARNESS_BYTES: u64 = 64 * 1024;
const MAX_GIT_FILE_BYTES: u64 = 4096;
/// Folders that never hold a project root worth registering.
const SKIPPED: &[&str] = &["node_modules", "target", "vendor", "dist", "build"];
pub(crate) const USAGE: &str = "\
Rebuild the user project registry (~/.hive/config/projects.yml) from projects on disk.

USAGE:
    hive project registry rebuild --scan <folder> --user-root <home> [--confirm <approval-digest>] [--output json]

Scans the folder and up to three levels below it for .hive/config/harness.toml. Symlinks and
hidden folders are not followed. Git linked worktrees are never added; they are listed under
skipped with the reason git-worktree. Found projects are only added: existing entries are never
changed or removed. Without --confirm nothing changes; the preview prints the approval digest.
With the exact digest the current registry is first copied to hive-backups/.
";

const USAGE_KO: &str = "\
디스크의 프로젝트로 사용자 프로젝트 목록(~/.hive/config/projects.yml)을 다시 채움.

USAGE:
    hive project registry rebuild --scan <folder> --user-root <home> [--confirm <approval-digest>] [--output json]

지정한 폴더와 세 단계 아래까지 .hive/config/harness.toml을 검색. 심볼릭 링크와 숨김
폴더는 건너뜀. Git 연결 worktree는 추가하지 않고 skipped에 git-worktree 이유로 표시.
찾은 프로젝트를 추가만 하며 기존 항목의 변경·삭제 없음. --confirm이 없으면 변경
없이 미리 보기와 승인 digest 표시. 그 digest를 그대로 주면 현재 목록을
hive-backups/에 먼저 복사.
";

pub(crate) fn usage(language: InterfaceLanguage) -> &'static str {
    match language {
        InterfaceLanguage::Ko => USAGE_KO,
        InterfaceLanguage::En => USAGE,
    }
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if arguments.is_empty() || arguments.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", usage(crate::human_output::language()));
        return ExitCode::SUCCESS;
    }
    let result = match arguments.first().map(String::as_str) {
        Some("rebuild") => rebuild(&arguments[1..]),
        Some(other) => Err(refused(
            2,
            "hive.project-registry-refused",
            format!("unknown project registry command: {other}; use rebuild"),
        )),
        None => unreachable!("empty arguments print usage"),
    };
    emit_action_result(&result.unwrap_or_else(|failure| *failure))
}

fn refused(exit_code: u8, code: &'static str, message: impl Into<String>) -> Box<ActionResult> {
    Box::new(ActionResult {
        schema_version: 1,
        action: ACTION,
        status: if exit_code == 2 { "error" } else { "conflict" },
        exit_code,
        code,
        message: message.into(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    })
}

/// One project found on disk, as `hive setup` would register it.
struct Found {
    registration: RegisteredProject,
}

/// Outcome of comparing the scan with the current registry.
#[derive(Default)]
struct Merge {
    added: Vec<RegisteredProject>,
    kept: Vec<String>,
    skipped: Vec<Value>,
}

/// The options `rebuild` reads.
const REBUILD_OPTIONS: &[&str] = &["--scan", "--user-root", "--confirm"];

#[cfg(test)]
pub(super) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    let [action, rest @ ..] = arguments else {
        return Err("project registry requires rebuild".to_owned());
    };
    if action != "rebuild" {
        return Err(format!("unknown project registry command: {action}"));
    }
    let text = |error: crate::run::AdapterError| error.message().to_owned();
    let options = parse_options(rest, REBUILD_OPTIONS).map_err(text)?;
    required(&options, "--scan").map_err(text)?;
    required(&options, "--user-root").map(drop).map_err(text)
}

fn rebuild(arguments: &[String]) -> Result<ActionResult, Box<ActionResult>> {
    let options = parse_options(arguments, REBUILD_OPTIONS)
        .map_err(|error| refused(2, "hive.project-registry-refused", error.message()))?;
    let input = |name: &str| {
        required(&options, name)
            .map(PathBuf::from)
            .map_err(|error| refused(2, "hive.project-registry-refused", error.message()))
    };
    let user_root = canonical_root(&input("--user-root")?).map_err(|error| {
        refused(
            2,
            "hive.project-registry-refused",
            format!("--user-root: {error}"),
        )
    })?;
    let scan = canonical_root(&input("--scan")?).map_err(|error| {
        refused(
            2,
            "hive.project-registry-refused",
            format!("--scan: {error}"),
        )
    })?;
    let registry =
        hive_wiki::shared::load_project_registry_metadata(&user_root).map_err(|error| {
            refused(
                3,
                "hive.project-registry-unreadable",
                format!("the current project registry cannot be read; nothing changed: {error}"),
            )
        })?;
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    find_projects(&scan, &user_root, 0, &mut found, &mut skipped);
    let mut merge = merge(&registry.projects, found);
    merge.skipped.extend(skipped);
    let added_view = merge
        .added
        .iter()
        .map(|project| {
            json!({"id": project.id, "root": project.root, "enabled": project.enabled,
                "language": project.language, "visibility": project.visibility})
        })
        .collect::<Vec<_>>();
    let approval_digest = sha256_digest(
        serde_json::to_string(&json!({"user_root": user_root, "added": added_view}))
            .unwrap_or_default()
            .as_bytes(),
    );
    let data = json!({
        "registry": PROJECT_REGISTRY_RELATIVE,
        "scan": scan,
        "added": added_view,
        "kept": merge.kept,
        "skipped": merge.skipped,
        "existing": registry.projects.len(),
        "approval_digest": approval_digest,
        "removes": false,
    });
    let Some(confirmation) = options
        .iter()
        .find_map(|(key, value)| (*key == "--confirm").then_some(*value))
    else {
        let mut result = success(
            "hive.project-registry-preview",
            format!(
                "registry rebuild preview only; nothing changed. {} projects would be added, {} already listed",
                merge.added.len(),
                merge.kept.len()
            ),
            data,
        );
        if !merge.added.is_empty() {
            result.next_action = Some(format!(
                "Add them with `hive project registry rebuild --scan \"{}\" --user-root \"{}\" --confirm {approval_digest}`.",
                scan.display(),
                user_root.display()
            ));
        }
        return Ok(result);
    };
    if confirmation != approval_digest {
        return Err(refused(
            3,
            "hive.project-registry-changed",
            "--confirm differs from the current preview digest; preview again and confirm the exact digest",
        ));
    }
    if merge.added.is_empty() {
        return Ok(success(
            "hive.project-registry-rebuilt",
            "nothing to add; the registry is unchanged",
            data,
        ));
    }
    add(&user_root, &merge.added, data)
}

/// Back up the registry, then add each new entry; existing entries are never rewritten.
fn add(
    user_root: &Path,
    added: &[RegisteredProject],
    data: Value,
) -> Result<ActionResult, Box<ActionResult>> {
    let backup = crate::user_install::backup::before_registry_rebuild(user_root)
        .map_err(|message| refused(3, "hive.project-registry-backup-failed", message))?;
    let mut changed = Vec::new();
    for project in added {
        let outcome =
            hive_wiki::shared::register_project(user_root, project.clone()).map_err(|error| {
                refused(
                    3,
                    "hive.project-registry-conflict",
                    format!(
                        "could not add {}: {error}; entries added before it stay",
                        project.root.display()
                    ),
                )
            })?;
        changed.extend(outcome.changed_paths);
    }
    changed.sort();
    changed.dedup();
    let mut result = success(
        "hive.project-registry-rebuilt",
        format!(
            "added {} projects to the registry; no entry was changed or removed",
            added.len()
        ),
        data,
    );
    if let Some(Value::Object(map)) = result.data.as_mut() {
        map.insert(
            "backup".to_owned(),
            json!(backup.as_deref().map(crate::run::portable_relative_path)),
        );
    }
    result.changed_paths = changed
        .into_iter()
        .map(|path| format!("user-root:{path}"))
        .collect();
    Ok(result)
}

fn success(code: &'static str, message: impl Into<String>, data: Value) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: ACTION,
        status: "success",
        exit_code: 0,
        code,
        message: message.into(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

/// Folders holding `.hive/config/harness.toml`, depth first, never through a symlink.
fn find_projects(
    folder: &Path,
    user_root: &Path,
    depth: usize,
    found: &mut Vec<Found>,
    skipped: &mut Vec<Value>,
) {
    let harness = folder.join(HARNESS);
    let is_project = folder != user_root
        && fs::symlink_metadata(&harness).is_ok_and(|metadata| metadata.is_file());
    if let Some(main) = linked_worktree_main(folder) {
        // A second checkout of a repository; its files belong to that repository.
        if is_project {
            skipped.push(json!({"root": folder, "reason": "git-worktree",
                "main_repository": main}));
        }
        return;
    }
    if is_project {
        match registration(folder, &harness, user_root) {
            Ok(registration) => found.push(Found { registration }),
            Err(reason) => skipped.push(json!({"root": folder, "reason": reason})),
        }
        // A project's own subfolders are its own files, not other projects.
        return;
    }
    if depth >= MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut children = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| !name.starts_with('.') && !SKIPPED.contains(&name))
        })
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    children.sort();
    for child in children {
        find_projects(&child, user_root, depth + 1, found, skipped);
    }
}

/// Main repository of a Git linked worktree: `.git` is a regular file holding
/// `gitdir: <main>/.git/worktrees/<name>`. Submodules (`.git/modules/`) are not worktrees.
fn linked_worktree_main(folder: &Path) -> Option<PathBuf> {
    let dot_git = folder.join(".git");
    let metadata = fs::symlink_metadata(&dot_git).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_GIT_FILE_BYTES {
        return None;
    }
    let text = fs::read_to_string(&dot_git).ok()?;
    let gitdir = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let gitdir = folder.join(gitdir);
    let worktrees = gitdir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    let common = worktrees.parent()?;
    let main = if common.file_name().is_some_and(|name| name == ".git") {
        common.parent()?
    } else {
        common
    };
    Some(canonical_root(main).unwrap_or_else(|_| main.to_path_buf()))
}

/// The registration `hive setup` writes for this project.
pub(crate) fn registration(
    folder: &Path,
    harness: &Path,
    user_root: &Path,
) -> Result<RegisteredProject, String> {
    let metadata = fs::symlink_metadata(harness).map_err(|error| error.to_string())?;
    if metadata.len() > MAX_HARNESS_BYTES {
        return Err("harness.toml exceeds 64 KiB".to_owned());
    }
    let text = fs::read_to_string(harness).map_err(|error| error.to_string())?;
    let value: toml::Table = text
        .parse()
        .map_err(|_| "harness.toml is not valid TOML".to_owned())?;
    let enabled = value
        .get("wiki_enabled")
        .and_then(toml::Value::as_bool)
        .ok_or("harness.toml has no wiki_enabled")?;
    let language = match value.get("wiki_language").and_then(toml::Value::as_str) {
        Some("en") => KnowledgeLanguage::En,
        Some("ko") => KnowledgeLanguage::Ko,
        Some("both") => KnowledgeLanguage::Both,
        _ => return Err("harness.toml has no valid wiki_language".to_owned()),
    };
    let root = canonical_root(folder).map_err(|error| error.to_string())?;
    let id = hive_wiki::project_link::project_id_for(user_root, &root)
        .map_err(|error| error.to_string())?;
    Ok(RegisteredProject {
        id,
        root,
        enabled,
        language,
        visibility: KnowledgeVisibility::ProjectPrivate,
    })
}

/// Add only: an existing root or id is kept exactly as it is.
fn merge(existing: &[RegisteredProject], found: Vec<Found>) -> Merge {
    let mut merge = Merge::default();
    for Found { registration } in found {
        if let Some(listed) = existing
            .iter()
            .find(|project| project.root == registration.root)
        {
            merge.kept.push(listed.id.clone());
        } else if existing.iter().any(|project| project.id == registration.id) {
            merge.skipped.push(json!({"root": registration.root,
                "reason": "its id is already listed for another root"}));
        } else {
            merge.added.push(registration);
        }
    }
    merge
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _root: tempfile::TempDir,
        home: PathBuf,
        code: PathBuf,
    }

    fn fixture() -> Fixture {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let code = root.path().join("code");
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::create_dir_all(&code).unwrap();
        Fixture {
            _root: root,
            home,
            code,
        }
    }

    impl Fixture {
        fn project(&self, relative: &str, harness: &str) -> PathBuf {
            let root = self.code.join(relative);
            fs::create_dir_all(root.join(".hive/config")).unwrap();
            fs::write(root.join(HARNESS), harness).unwrap();
            root
        }

        fn run(&self, confirm: Option<&str>) -> Value {
            let mut arguments = vec![
                "--scan".to_owned(),
                self.code.to_str().unwrap().to_owned(),
                "--user-root".to_owned(),
                self.home.to_str().unwrap().to_owned(),
            ];
            if let Some(digest) = confirm {
                arguments.extend(["--confirm".to_owned(), digest.to_owned()]);
            }
            let result = rebuild(&arguments).unwrap_or_else(|failure| *failure);
            let value = serde_json::to_value(result).unwrap();
            hive_core::validate_json_schema(
                include_str!("../../../../schemas/action-result.schema.json"),
                &value,
                "registry rebuild result",
            )
            .unwrap();
            value
        }

        fn registry(&self) -> Vec<u8> {
            fs::read(self.home.join(PROJECT_REGISTRY_RELATIVE)).unwrap_or_default()
        }
    }

    const WIKI_KO: &str = "wiki_enabled = true\nwiki_language = \"ko\"\n";

    #[test]
    fn registry_rebuild_merges_and_matches_setup_ids() {
        let f = fixture();
        let alpha = f.project("alpha", WIKI_KO);
        let beta = f.project("org/beta", "wiki_enabled = false\nwiki_language = \"en\"\n");
        f.project("org/broken", "wiki_enabled = \"yes\"\n");
        f.project(".hidden/gamma", WIKI_KO);
        f.project("node_modules/delta", WIKI_KO);
        // Already listed: kept byte for byte, never rewritten.
        let alpha_root = canonical_root(&alpha).unwrap();
        let listed = RegisteredProject {
            id: "project-listed-by-hand".to_owned(),
            root: alpha_root.clone(),
            enabled: false,
            language: KnowledgeLanguage::En,
            visibility: KnowledgeVisibility::ProjectPrivate,
        };
        hive_wiki::shared::register_project(&f.home, listed).unwrap();
        let before = f.registry();

        let preview = f.run(None);
        assert_eq!(
            preview["code"], "hive.project-registry-preview",
            "{preview}"
        );
        let added = preview["data"]["added"].as_array().unwrap();
        assert_eq!(added.len(), 1, "{preview}");
        let beta_root = canonical_root(&beta).unwrap();
        let digest = sha256_digest(beta_root.to_str().unwrap().as_bytes());
        assert_eq!(
            added[0]["id"],
            format!("project-{}", &digest["sha256:".len()..][..24])
        );
        assert_eq!(added[0]["enabled"], false);
        assert_eq!(added[0]["visibility"], "project-private");
        assert_eq!(preview["data"]["kept"], json!(["project-listed-by-hand"]));
        assert_eq!(preview["data"]["skipped"].as_array().unwrap().len(), 1);
        assert_eq!(f.registry(), before, "preview changes nothing");

        let wrong = f.run(Some("sha256:00"));
        assert_eq!(wrong["code"], "hive.project-registry-changed");
        assert_eq!(f.registry(), before);
        let confirm = preview["data"]["approval_digest"].as_str().unwrap();
        let applied = f.run(Some(confirm));
        assert_eq!(
            applied["code"], "hive.project-registry-rebuilt",
            "{applied}"
        );
        let registry = hive_wiki::shared::load_project_registry_metadata(&f.home).unwrap();
        assert_eq!(registry.projects.len(), 2);
        let kept = registry
            .projects
            .iter()
            .find(|project| project.root == alpha_root)
            .unwrap();
        assert_eq!(kept.id, "project-listed-by-hand");
        assert!(!kept.enabled, "an existing entry is never changed");
        let backup = applied["data"]["backup"].as_str().unwrap();
        assert_eq!(
            fs::read(
                f.home
                    .join(backup)
                    .join("files")
                    .join(PROJECT_REGISTRY_RELATIVE)
            )
            .unwrap(),
            before
        );
        // Running again adds nothing.
        let again = f.run(None);
        assert_eq!(again["data"]["added"], json!([]));
    }

    #[test]
    fn registry_rebuild_skips_git_worktrees_but_adds_normal_repositories() {
        let f = fixture();
        let main = f.project("repo", WIKI_KO);
        fs::create_dir_all(main.join(".git/worktrees/feature")).unwrap();
        let worktree = f.project("repo-feature", WIKI_KO);
        fs::write(
            worktree.join(".git"),
            format!(
                "gitdir: {}\n",
                main.join(".git/worktrees/feature").to_str().unwrap()
            ),
        )
        .unwrap();
        // A relative gitdir is resolved from the worktree folder.
        let relative = f.project("org/relative-wt", WIKI_KO);
        fs::write(
            relative.join(".git"),
            "gitdir: ../../repo/.git/worktrees/relative\n",
        )
        .unwrap();
        // A submodule's `.git` file is not a worktree.
        let submodule = f.project("org/submodule", WIKI_KO);
        fs::write(
            submodule.join(".git"),
            "gitdir: ../../repo/.git/modules/sub\n",
        )
        .unwrap();

        let preview = f.run(None);
        let added = preview["data"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| PathBuf::from(entry["root"].as_str().unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(
            added,
            vec![
                canonical_root(&submodule).unwrap(),
                canonical_root(&main).unwrap()
            ],
            "{preview}"
        );
        let skipped = preview["data"]["skipped"].as_array().unwrap();
        assert_eq!(skipped.len(), 2, "{preview}");
        let main_root = canonical_root(&main).unwrap();
        for entry in skipped {
            assert_eq!(entry["reason"], "git-worktree");
            assert_eq!(
                PathBuf::from(entry["main_repository"].as_str().unwrap()),
                main_root
            );
        }
    }

    #[test]
    fn registry_rebuild_refuses_an_unreadable_registry_and_unknown_commands() {
        let f = fixture();
        f.project("alpha", WIKI_KO);
        fs::write(f.home.join(PROJECT_REGISTRY_RELATIVE), b"projects: [broken").unwrap();
        let refused = f.run(None);
        assert_eq!(
            refused["code"], "hive.project-registry-unreadable",
            "{refused}"
        );
        assert_eq!(
            f.registry(),
            b"projects: [broken",
            "an unreadable registry is never replaced"
        );
        let Err(missing) = rebuild(&["--scan".to_owned(), f.code.to_str().unwrap().to_owned()])
        else {
            panic!("--user-root is required");
        };
        assert_eq!(missing.code, "hive.project-registry-refused");
    }

    #[test]
    fn registry_rebuild_creates_a_missing_registry() {
        let f = fixture();
        f.project("alpha", WIKI_KO);
        let preview = f.run(None);
        let confirm = preview["data"]["approval_digest"].as_str().unwrap();
        let applied = f.run(Some(confirm));
        assert_eq!(
            applied["code"], "hive.project-registry-rebuilt",
            "{applied}"
        );
        let registry = hive_wiki::shared::load_project_registry_metadata(&f.home).unwrap();
        assert_eq!(registry.projects.len(), 1);
        assert!(registry.projects[0].enabled);
    }
}
