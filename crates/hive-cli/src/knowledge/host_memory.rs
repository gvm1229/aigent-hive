//! `hive knowledge host-memory list` (OV170-076 S19, moving existing host memory).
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
/// Most files listed; a larger set is cut and marked.
const MAX_FILES: usize = 200;
/// Largest file whose lines are counted.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// What the agent does with the listing.
const STEPS: &[&str] = &[
    "Read each listed file yourself; Hive never copies memory text into its output.",
    "Propose the memos worth keeping as atomic facts (one condition each, a subject each, a recommended scope each: global, project or both) and ask the user once, as a choice question, which to move and where.",
    "Record only the picked facts with `hive knowledge remember --user-root <user-root> --batch <facts.json> --output json`, each fact with its `scope` (`project` and `both` also need `--target <project-root>` or a `project` name); the write gate checks rule conflicts and one-time instructions as for any fact.",
    "Never edit or delete the memory files; tell the user which files held the moved memos so they can clean them, then offer turning host memory off (`hive setup --scope user --section tools --claude-memory-off status`).",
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
    let digest = hive_core::sha256_digest(
        serde_json::to_string(&files)
            .map_err(|error| WikiError::Io(error.to_string()))?
            .as_bytes(),
    );
    Ok(success(
        "ListHostMemory",
        "hive.knowledge-host-memory-listed",
        if files.is_empty() {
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
                {"host": "codex", "files": [], "status": "unsupported: Hive does not list Codex memories yet (Codex keeps them in memories/ or memories_v2/ under its Codex home, ~/.codex by default)"},
                {"host": "antigravity", "files": [], "status": "unsupported: Antigravity documents no memory file format; its app data folder holds knowledge items Hive does not read"},
            ],
            "steps": STEPS,
        }),
    ))
}

/// Claude memory files under the user root: location, size and line count only.
fn claude_memory_files(user_root: &std::path::Path) -> (Vec<serde_json::Value>, bool) {
    let mut found = Vec::new();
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

#[cfg(test)]
mod tests {
    use super::run;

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
