//! The hook never points at the session's own project, whatever spelling the host gives its
//! folder, and withholds the pointer when that project cannot be resolved.

use super::*;

fn user_with_wiki() -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), true);
    write_empty_knowledge(user.path());
    user
}

fn project(user: &Path, parent: &Path, name: &str) -> PathBuf {
    let folder = parent.join(name);
    fs::create_dir_all(&folder).expect("project folder");
    write_empty_knowledge(&folder);
    write_project_harness(&folder);
    let stored = remember::run_remember(&statement(
        user,
        &format!("{name} keeps a teal accent colour."),
        &format!("{name}-fact"),
        "project/notes",
        &["--scope", "project", "--target", &folder.to_string_lossy()],
    ))
    .expect("project fact");
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    folder
}

fn traced(
    user: &Path,
    prompt: &str,
    cwd: Option<&str>,
) -> (Option<String>, prompt_context::PromptContextTrace) {
    let mut event = json!({"prompt": prompt, "hook_event_name": "UserPromptSubmit"});
    if let Some(cwd) = cwd {
        event["cwd"] = json!(cwd);
    }
    let mut trace = prompt_context::PromptContextTrace::default();
    let output =
        prompt_context::prompt_context_traced(&event.to_string(), user, &mut trace).map(|output| {
            serde_json::from_str::<Value>(&output).expect("hook JSON")["hookSpecificOutput"]
                ["additionalContext"]
                .as_str()
                .expect("context")
                .to_owned()
        });
    (output, trace)
}

fn pointed(context: Option<&str>) -> Vec<String> {
    context
        .into_iter()
        .flat_map(str::lines)
        .filter(|line| line.starts_with("Catalog project"))
        .map(str::to_owned)
        .collect()
}

/// The host spellings of one folder: native, forward slashes, and on Windows the Git Bash
/// drive form and a lowercase drive letter.
fn spellings(folder: &Path) -> Vec<String> {
    let native = folder.to_string_lossy().into_owned();
    let mut forms = vec![native.clone(), native.replace('\\', "/")];
    if cfg!(windows) {
        let forward = native.replace('\\', "/");
        if let Some((drive, rest)) = forward.split_once(':') {
            forms.push(format!("/{}{rest}", drive.to_ascii_lowercase()));
            forms.push(format!("{}:{}", drive.to_ascii_lowercase(), &native[2..]));
        }
    }
    forms
}

fn assert_only_other(user: &Path, cwd: &str) {
    let (own, trace) = traced(user, "pointerhome release check", Some(cwd));
    assert_eq!(
        pointed(own.as_deref()),
        Vec::<String>::new(),
        "{cwd}: {trace:?}"
    );
    assert_eq!(trace.pointer_error, None, "{cwd}");
    let (other, _) = traced(user, "pointerhome and pointershop release check", Some(cwd));
    let lines = pointed(other.as_deref());
    assert_eq!(lines.len(), 1, "{cwd}: {lines:?}");
    assert!(lines[0].contains("`pointershop`"), "{cwd}: {lines:?}");
    assert!(!lines[0].contains("pointerhome"), "{cwd}: {lines:?}");
}

#[test]
fn the_current_project_is_never_pointed_at_in_any_spelling() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let home = project(root, parent.path(), "pointerhome");
    project(root, parent.path(), "pointershop");
    let subfolder = home.join("src").join("deep");
    fs::create_dir_all(&subfolder).expect("subfolder");
    for folder in [&home, &subfolder] {
        for cwd in spellings(folder) {
            assert_only_other(root, &cwd);
            assert_only_other(root, &format!("{cwd}{}", std::path::MAIN_SEPARATOR));
        }
    }
}

#[test]
fn the_hive_source_checkout_and_its_worktrees_count_as_the_current_project() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let home = project(root, parent.path(), "pointerhome");
    project(root, parent.path(), "pointershop");
    // The Hive source checkout carries the source marker, which the retrieval scope refuses.
    fs::write(home.join(hive_core::SOURCE_MARKER_FILE), "{}").expect("source marker");
    // A linked worktree outside the project, laid out the way `git worktree add` leaves it.
    let admin = home.join(".git").join("worktrees").join("side");
    fs::create_dir_all(&admin).expect("worktree admin");
    fs::write(admin.join("commondir"), "../..\n").expect("commondir");
    let worktree = parent.path().join("side-checkout");
    fs::create_dir_all(worktree.join("crates")).expect("worktree");
    fs::write(
        worktree.join(".git"),
        format!("gitdir: {}\n", admin.to_string_lossy()),
    )
    .expect("worktree link");
    for folder in [home.clone(), worktree.clone(), worktree.join("crates")] {
        for cwd in spellings(&folder) {
            assert_only_other(root, &cwd);
        }
    }
}

#[test]
fn an_unresolvable_folder_withholds_the_pointer_and_records_why() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    project(root, parent.path(), "pointerhome");
    project(root, parent.path(), "pointershop");
    let missing = parent.path().join("gone").to_string_lossy().into_owned();
    for cwd in [Some(missing.as_str()), None] {
        let (output, trace) = traced(root, "pointershop release check", cwd);
        assert_eq!(pointed(output.as_deref()), Vec::<String>::new(), "{cwd:?}");
        let error = trace.pointer_error.expect("recorded error");
        assert!(
            error.contains("cannot be resolved") || error.contains("no cwd"),
            "{error}"
        );
    }
}

#[test]
fn a_withheld_pointer_still_returns_the_normal_knowledge_context() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    project(root, parent.path(), "pointerhome");
    project(root, parent.path(), "pointershop");
    let stored = remember::run_remember(&statement(
        root,
        "Every pointershop release check runs the full suite first.",
        "release-check-suite",
        "workflow/release",
        &["--scope", "global", "--keep-global", "yes"],
    ))
    .expect("global fact");
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    let missing = parent.path().join("gone").to_string_lossy().into_owned();
    for cwd in [Some(missing.as_str()), None] {
        let (output, trace) = traced(root, "pointershop release check", cwd);
        assert!(trace.pointer_error.is_some(), "{cwd:?}");
        let context = output.expect("the hook still answers when the pointer is withheld");
        assert!(context.contains("runs the full suite first"), "{context}");
        assert_eq!(pointed(Some(&context)), Vec::<String>::new(), "{cwd:?}");
    }
}
