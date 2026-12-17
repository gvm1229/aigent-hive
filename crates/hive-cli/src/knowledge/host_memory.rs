//! `hive knowledge host-memory list` (OV170-076 S19, moving existing host memory; Codex OV170-193).
//!
//! Before a host's own memory is turned off, the memos worth keeping move into Hive knowledge.
//! This command only lists where the memory files are, with their size; it never copies their
//! text into its output and never changes or deletes them. The agent reads the files the user
//! owns, proposes atomic facts, and records only the ones the user picks through the normal
//! write gate (`hive knowledge remember`), so rule conflicts and one-time instructions are caught
//! as for any other fact. Cleaning the original files stays the user's decision.

use super::{parse_options, success, KnowledgeResult, WikiError};
use serde_json::json;

/// Claude Code keeps one `memory/` folder per project here, relative to the user root.
const CLAUDE_PROJECTS: &str = ".claude/projects";
/// Codex keeps its memories here, relative to the user root (default Codex home `~/.codex`):
/// `memories/`, or `memories_v2/` in a newer home.
const CODEX_MEMORY_FOLDERS: &[&str] = &[".codex/memories", ".codex/memories_v2"];
/// Deepest folder level walked below a Codex memory folder.
const CODEX_MAX_DEPTH: usize = 4;
/// Most files listed per host; a larger set is cut and marked.
const MAX_FILES: usize = 200;
/// Largest file whose lines are counted.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// What the agent does with the listing.
const STEPS: &[&str] = &[
    "Read each listed file yourself; Hive never copies memory text into its output.",
    "Propose the memos worth keeping as atomic facts (one condition each, a subject each, a recommended scope each: global, project or both) and ask the user once, as a choice question, which to move and where.",
    "Record only the picked facts with `hive knowledge remember --user-root <user-root> --batch <facts.json> --output json`, each fact with its `scope` (`project` and `both` also need `--target <project-root>` or a `project` name); the write gate checks rule conflicts and one-time instructions as for any fact.",
    "Never edit or delete the memory files; tell the user which files held the moved memos so they can clean them, then offer turning host memory off (`hive setup --scope user --section tools --claude-memory-off status`; for Codex, `use_memories = false` and `generate_memories = false` under `[memories]` in the user's Codex `config.toml`, which the user changes by hand).",
];

pub(super) fn run(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    if arguments.first().map(String::as_str) != Some("list") {
        return Err(WikiError::InvalidInput(
            "knowledge host-memory requires list".to_owned(),
        ));
    }
    let options = parse_options(&arguments[1..], &["--user-root"])?;
    let user_root = super::resolve_user_root_option(&options)?;
    let (files, truncated) = claude_memory_files(&user_root);
    let (codex_files, codex_truncated) = codex_memory_files(&user_root);
    let digest = hive_core::sha256_digest(
        serde_json::to_string(&json!([files, codex_files]))
            .map_err(|error| WikiError::Io(error.to_string()))?
            .as_bytes(),
    );
    Ok(success(
        "ListHostMemory",
        "hive.knowledge-host-memory-listed",
        if files.is_empty() && codex_files.is_empty() {
            "no host memory files were found"
        } else {
            "host memory files to review before moving memos into Hive knowledge"
        },
        Vec::new(),
        CLAUDE_PROJECTS,
        &digest,
        json!({
            "hosts": [
                {"host": "claude", "files": files, "truncated": truncated},
                {"host": "codex", "files": codex_files, "truncated": codex_truncated, "folders": CODEX_MEMORY_FOLDERS, "status": "listed: path and size only, from the default Codex home ~/.codex; a Codex home moved with CODEX_HOME is not followed"},
                {"host": "antigravity", "files": [], "status": "unsupported: Antigravity documents no memory file format; its app data folder holds knowledge items Hive does not read"},
            ],
            "steps": STEPS,
        }),
    ))
}

/// Claude memory files under the user root: location, size and line count only.
fn claude_memory_files(user_root: &std::path::Path) -> (Vec<serde_json::Value>, bool) {
    let mut found = Vec::new();
    if !is_real_folder_chain(user_root, CLAUDE_PROJECTS) {
        return (found, false);
    }
    let Ok(projects) = std::fs::read_dir(user_root.join(CLAUDE_PROJECTS)) else {
        return (found, false);
    };
    let mut projects = projects
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    projects.sort();
    for project in projects {
        let folder = user_root
            .join(CLAUDE_PROJECTS)
            .join(&project)
            .join("memory");
        if !is_real_folder_chain(user_root, &format!("{CLAUDE_PROJECTS}/{project}/memory")) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut names = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| {
                std::path::Path::new(name)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
            })
            .collect::<Vec<_>>();
        names.sort();
        for name in names {
            if found.len() == MAX_FILES {
                return (found, true);
            }
            let path = folder.join(&name);
            let bytes = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
            let lines = (bytes <= MAX_FILE_BYTES)
                .then(|| std::fs::read_to_string(&path).ok())
                .flatten()
                .map(|text| text.lines().filter(|line| !line.trim().is_empty()).count());
            found.push(json!({
                "project_folder": project,
                "path": format!("{CLAUDE_PROJECTS}/{project}/memory/{name}"),
                "bytes": bytes,
                "non_empty_lines": lines,
            }));
        }
    }
    (found, false)
}

/// Codex memory files under the user root: location and size only. Codex memory text is never
/// read here, so no line count either; reading and moving waits for the user's pick.
fn codex_memory_files(user_root: &std::path::Path) -> (Vec<serde_json::Value>, bool) {
    let mut found = Vec::new();
    for folder in CODEX_MEMORY_FOLDERS {
        if !is_real_folder_chain(user_root, folder) {
            continue;
        }
        if walk_codex_folder(&user_root.join(folder), folder, 0, &mut found) {
            return (found, true);
        }
    }
    (found, false)
}

/// True when every component of `relative` under `user_root` is a real folder, not a link, so a
/// linked `.claude`, `.codex` or memory folder never leads a listing outside the host's home.
fn is_real_folder_chain(user_root: &std::path::Path, relative: &str) -> bool {
    let mut path = user_root.to_path_buf();
    relative.split('/').all(|part| {
        path.push(part);
        std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_dir())
    })
}

/// Lists regular files in name order, descending into real folders (links are skipped so the
/// walk stays inside the memory folder). Returns true once the listing was cut at `MAX_FILES`.
fn walk_codex_folder(
    folder: &std::path::Path,
    shown: &str,
    depth: usize,
    found: &mut Vec<serde_json::Value>,
) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    let mut entries = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let kind = entry.file_type().ok()?;
            Some((entry.file_name().to_string_lossy().into_owned(), kind))
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    for (name, kind) in entries {
        let path = folder.join(&name);
        let shown_path = format!("{shown}/{name}");
        if kind.is_file() {
            if found.len() == MAX_FILES {
                return true;
            }
            let bytes = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
            found.push(json!({"path": shown_path, "bytes": bytes}));
        } else if kind.is_dir()
            && depth < CODEX_MAX_DEPTH
            && walk_codex_folder(&path, &shown_path, depth + 1, found)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{run, MAX_FILES};

    fn list(root: &std::path::Path) -> serde_json::Value {
        run(&[
            "list".to_owned(),
            "--user-root".to_owned(),
            root.to_string_lossy().into_owned(),
        ])
        .expect("list")
        .data
        .expect("data")
    }

    #[test]
    fn codex_listing_names_both_memory_folders_by_path_and_size_only() {
        let root = tempfile::tempdir().expect("root");
        let old = root.path().join(".codex/memories");
        let new = root.path().join(".codex/memories_v2/rollout_summaries");
        std::fs::create_dir_all(&old).expect("old");
        std::fs::create_dir_all(&new).expect("new");
        std::fs::write(old.join("MEMORY.md"), "- private codex memo\n").expect("memo");
        std::fs::write(new.join("a.md"), "12345").expect("summary");
        let before = std::fs::read(old.join("MEMORY.md")).expect("bytes");
        let data = list(root.path());
        let codex = &data["hosts"][1];
        assert_eq!(codex["host"], "codex");
        assert_eq!(codex["truncated"], false);
        assert_eq!(
            codex["files"],
            serde_json::json!([
                {"path": ".codex/memories/MEMORY.md", "bytes": 21},
                {"path": ".codex/memories_v2/rollout_summaries/a.md", "bytes": 5},
            ])
        );
        assert!(
            !data.to_string().contains("codex memo"),
            "no memory text in the output"
        );
        assert_eq!(std::fs::read(old.join("MEMORY.md")).expect("bytes"), before);
    }

    #[test]
    fn codex_listing_without_folders_is_empty() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join(".codex")).expect("home");
        let data = list(root.path());
        assert_eq!(data["hosts"][1]["files"], serde_json::json!([]));
        assert_eq!(data["hosts"][1]["truncated"], false);
    }

    /// Links `at` to `target`: a symlink, or on Windows without the symlink privilege a
    /// directory junction, the same kind of link. Returns false when the OS refuses both.
    fn link(target: &std::path::Path, at: &std::path::Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, at).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, at).is_ok()
            || std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(at.to_string_lossy().replace('/', "\\"))
                .arg(target.to_string_lossy().replace('/', "\\"))
                .output()
                .is_ok_and(|output| output.status.success());
    }

    #[test]
    fn claude_listing_skips_a_linked_projects_or_memory_folder() {
        let root = tempfile::tempdir().expect("root");
        let outside = root.path().join("Documents");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(outside.join("private.md"), "outside").expect("file");
        let project = root.path().join(".claude/projects/C--work-app");
        std::fs::create_dir_all(&project).expect("project");
        assert!(link(&outside, &project.join("memory")));
        let data = list(root.path());
        assert_eq!(data["hosts"][0]["files"], serde_json::json!([]), "{data}");
        let linked = tempfile::tempdir().expect("second root");
        let real = linked.path().join("real-projects/C--work-app/memory");
        std::fs::create_dir_all(&real).expect("real");
        std::fs::write(real.join("MEMORY.md"), "- memo\n").expect("memo");
        std::fs::create_dir_all(linked.path().join(".claude")).expect("claude");
        assert!(link(
            &linked.path().join("real-projects"),
            &linked.path().join(".claude/projects")
        ));
        let data = list(linked.path());
        assert_eq!(data["hosts"][0]["files"], serde_json::json!([]), "{data}");
    }

    #[test]
    fn codex_listing_skips_a_linked_home_or_memory_folder() {
        let root = tempfile::tempdir().expect("root");
        let outside = root.path().join("Documents");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(outside.join("private.md"), "outside").expect("file");
        std::fs::create_dir_all(root.path().join(".codex")).expect("home");
        assert!(link(&outside, &root.path().join(".codex/memories")));
        let data = list(root.path());
        assert_eq!(data["hosts"][1]["files"], serde_json::json!([]), "{data}");
        let linked_home = tempfile::tempdir().expect("second root");
        let real_home = linked_home.path().join("real-codex");
        std::fs::create_dir_all(real_home.join("memories_v2")).expect("real");
        std::fs::write(real_home.join("memories_v2/a.md"), "x").expect("memo");
        assert!(link(&real_home, &linked_home.path().join(".codex")));
        let data = list(linked_home.path());
        assert_eq!(data["hosts"][1]["files"], serde_json::json!([]), "{data}");
    }

    #[test]
    fn codex_listing_stops_at_the_file_cap() {
        let root = tempfile::tempdir().expect("root");
        let folder = root.path().join(".codex/memories");
        std::fs::create_dir_all(&folder).expect("folder");
        for index in 0..=MAX_FILES {
            std::fs::write(folder.join(format!("m{index:04}.md")), "x").expect("file");
        }
        let data = list(root.path());
        let files = data["hosts"][1]["files"].as_array().expect("files");
        assert_eq!(files.len(), MAX_FILES);
        assert_eq!(data["hosts"][1]["truncated"], true);
    }

    #[test]
    fn listing_names_files_without_copying_text_and_changes_nothing() {
        let root = tempfile::tempdir().expect("root");
        let memory = root.path().join(".claude/projects/C--work-app/memory");
        std::fs::create_dir_all(&memory).expect("memory");
        std::fs::write(
            memory.join("MEMORY.md"),
            "- secret-looking memo text\n\n- second memo\n",
        )
        .expect("memo");
        std::fs::write(memory.join("notes.txt"), "not markdown").expect("other");
        let before = std::fs::read(memory.join("MEMORY.md")).expect("bytes");
        let arguments = |verb: &str| {
            vec![
                verb.to_owned(),
                "--user-root".to_owned(),
                root.path().to_string_lossy().into_owned(),
            ]
        };
        assert!(run(&arguments("move")).is_err());
        let result = run(&arguments("list")).expect("list");
        assert_eq!(result.changed_paths, Vec::<String>::new());
        let data = result.data.expect("data");
        let files = data["hosts"][0]["files"].as_array().expect("files");
        assert_eq!(files.len(), 1, "only Markdown memory files");
        assert_eq!(
            files[0]["path"],
            ".claude/projects/C--work-app/memory/MEMORY.md"
        );
        assert_eq!(files[0]["non_empty_lines"], 2);
        assert!(
            !data.to_string().contains("memo text"),
            "no memory text in the output"
        );
        assert_eq!(
            std::fs::read(memory.join("MEMORY.md")).expect("bytes"),
            before
        );
        let empty = tempfile::tempdir().expect("empty");
        let none = run(&[
            "list".to_owned(),
            "--user-root".to_owned(),
            empty.path().to_string_lossy().into_owned(),
        ])
        .expect("no memory");
        assert_eq!(
            none.data.expect("data")["hosts"][0]["files"],
            serde_json::json!([])
        );
    }
}
