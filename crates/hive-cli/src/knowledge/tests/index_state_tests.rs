//! A damaged or held knowledge index never stops a knowledge command (OV170-300).

use super::*;

const DAMAGE: &[u8] = b"{{{ damaged \x00\xff";

fn user() -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), true);
    remember(
        user.path(),
        "button-fill",
        "Buttons are filled with a visible color.",
    );
    user
}

fn remember(root: &Path, key: &str, fact: &str) -> KnowledgeResult {
    let mut result = super::run_remember(
        &[
            "--user-root",
            root.to_str().unwrap(),
            "--user-statement",
            fact,
            "--claim-key",
            key,
            "--kind",
            "preference",
            "--subject",
            "design/buttons",
        ]
        .map(str::to_owned),
    )
    .expect("remember");
    index_state::annotate(&mut result);
    result
}

fn retrieve(root: &Path, query: &str) -> KnowledgeResult {
    let mut result = run_retrieve(
        &[
            "--user-root",
            root.to_str().unwrap(),
            "--target",
            root.to_str().unwrap(),
            "--query",
            query,
        ]
        .map(str::to_owned),
    )
    .expect("retrieve");
    index_state::annotate(&mut result);
    result
}

fn hits(result: &KnowledgeResult) -> usize {
    result.data.as_ref().unwrap()["hits"]
        .as_array()
        .unwrap()
        .len()
}

fn finds(root: &Path, query: &str, fact: &str) -> bool {
    retrieve(root, query).data.as_ref().unwrap()["hits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|hit| hit["text"].as_str().unwrap().contains(fact))
}

fn context(root: &Path) -> String {
    let event = json!({"prompt": "filled buttons color", "cwd": root.to_string_lossy()});
    prompt_context::prompt_context(&event.to_string(), root).expect("prompt context")
}

#[test]
fn a_search_over_a_damaged_index_answers_and_says_it_was_rebuilt() {
    let user = user();
    fs::write(user.path().join(SHARED_INDEX_RELATIVE), DAMAGE).unwrap();
    let result = retrieve(user.path(), "filled buttons");
    assert_eq!((result.exit_code, hits(&result)), (0, 1));
    let index = &result.data.as_ref().unwrap()["index"];
    assert_eq!(index["state"], "rebuilt");
    let kept = index["set_aside"][0]["moved_to"].as_str().unwrap();
    assert_eq!(fs::read(user.path().join(kept)).unwrap(), DAMAGE);
    assert!(result
        .message
        .ends_with("The knowledge index was rebuilt from Markdown."));
    assert!(index_state::human_line(result.data.as_ref().unwrap(), true)
        .unwrap()
        .contains("다시 만들었습니다"));
    // The next search has nothing to report.
    let again = retrieve(user.path(), "filled buttons");
    assert!(again.data.as_ref().unwrap().get("index").is_none());
}

#[test]
fn a_fact_recorded_over_an_unreadable_journal_is_searchable() {
    let user = user();
    fs::write(
        user.path().join(hive_wiki::store::RAG_DIRTY_RELATIVE),
        DAMAGE,
    )
    .unwrap();
    let result = remember(user.path(), "corners", "Corners are rounded.");
    assert_eq!(result.data.as_ref().unwrap()["index"]["state"], "rebuilt");
    assert!(finds(
        user.path(),
        "rounded corners",
        "Corners are rounded."
    ));
}

#[test]
fn automatic_prompt_context_repairs_the_index_and_says_so_once() {
    let user = user();
    fs::write(
        user.path().join(hive_wiki::store::RAG_MANIFEST_RELATIVE),
        DAMAGE,
    )
    .unwrap();
    let first = context(user.path());
    assert!(first.contains("Buttons are filled") && first.contains("rebuilt its damaged"));
    assert!(!context(user.path()).contains("rebuilt its damaged"));
}

#[test]
fn an_hour_old_lock_of_an_earlier_hive_is_moved_aside_and_reported() {
    let user = user();
    let lock = user.path().join(".hive/index/.knowledge.lock");
    fs::write(&lock, b"schema_version=1\n").unwrap();
    let written = std::time::SystemTime::now() - std::time::Duration::from_mins(61);
    fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(written)
        .unwrap();
    // Programs that run since long before, with `hive` inside their name (OV170-444).
    hive_wiki::list_other_programs(&[
        ("ArchiveService", 1),
        ("Archive Utility", 1),
        ("The Unarchiver", 1),
        ("archiver", 1),
    ]);
    let result = retrieve(user.path(), "filled buttons");
    assert_eq!((result.exit_code, hits(&result)), (0, 1));
    let index = &result.data.as_ref().unwrap()["index"];
    assert_eq!(index["state"], "unlocked");
    assert_eq!(index["set_aside"][0]["path"], ".hive/index/.knowledge.lock");
    assert!(result.message.contains("leftover knowledge lock"));
}

/// A folder stands in for a link, which Windows lets only some accounts create.
#[test]
fn an_index_path_that_is_not_a_file_is_refused_by_search_and_recording() {
    let user = user();
    let index = user.path().join(SHARED_INDEX_RELATIVE);
    fs::remove_file(&index).unwrap();
    fs::create_dir(&index).unwrap();
    let root = user.path().to_str().unwrap();
    let search = ["--user-root", root, "--target", root, "--query", "buttons"].map(str::to_owned);
    let record = [
        "--user-root",
        root,
        "--user-statement",
        "Corners are rounded.",
        "--claim-key",
        "corners",
    ]
    .map(str::to_owned);
    for result in [run_retrieve(&search), super::run_remember(&record)] {
        let Err(error) = result else {
            panic!("a foreign index object was accepted");
        };
        assert!(error.is_unsafe_index_path(), "{error}");
    }
    assert!(index.is_dir());
    assert!(!user.path().join(".hive/quarantine").exists());
}

#[test]
fn a_wiki_query_repairs_the_index_first() {
    let user = user();
    fs::write(user.path().join(SHARED_INDEX_RELATIVE), DAMAGE).unwrap();
    let result = run_shared_query(user.path(), user.path(), Some("buttons"), None, None, 5)
        .expect("query after repair");
    assert_eq!(result.exit_code, 0);
}

#[cfg(windows)]
#[test]
fn a_held_index_leaves_every_command_working() {
    use std::os::windows::fs::OpenOptionsExt;
    let user = user();
    let holder = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(user.path().join(SHARED_INDEX_RELATIVE))
        .unwrap();
    let search = retrieve(user.path(), "filled buttons");
    assert_eq!((search.exit_code, hits(&search)), (0, 0));
    assert_eq!(search.code, "hive.knowledge-index-unavailable");
    assert!(search.next_action.unwrap().contains("hive index rebuild"));
    let saved = remember(user.path(), "corners", "Corners are rounded.");
    assert_eq!(saved.exit_code, 0);
    assert_eq!(saved.data.as_ref().unwrap()["index"]["state"], "pending");
    assert!(context(user.path()).contains("did not run for this prompt"));
    drop(holder);
    assert!(finds(
        user.path(),
        "rounded corners",
        "Corners are rounded."
    ));
}

/// OV170-390: the rebuild that `hive doctor` prints for a user's note runs as printed.
#[test]
fn the_rebuild_doctor_prints_for_a_note_succeeds() {
    let user = user();
    let wiki = user.path().join(".hive/knowledge/Wiki");
    std::fs::create_dir_all(&wiki).unwrap();
    std::fs::write(wiki.join("my-note.md"), "# My note\n").unwrap();
    let notes = left_out::found(user.path());
    assert_eq!(notes.len(), 1);
    let next = left_out::report(&notes, Some(user.path()))["next"]
        .as_str()
        .unwrap()
        .to_owned();
    let command = next
        .split('`')
        .find_map(|part| part.strip_prefix("hive index "))
        .unwrap();
    // The path is quoted, so it is one word whatever it holds.
    let (words, path) = command.split_once('"').unwrap();
    let mut arguments: Vec<String> = words.split_whitespace().map(str::to_owned).collect();
    arguments.push(path.trim_end_matches('"').to_owned());
    assert_eq!(arguments[..2], ["rebuild", "--user-root"]);
    assert_eq!(run_index(&arguments), ExitCode::SUCCESS);
}
