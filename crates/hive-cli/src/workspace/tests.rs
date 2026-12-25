use super::*;

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(root.path()).unwrap().join("home");
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::create_dir_all(home.join("Documents")).unwrap();
    fs::write(home.join("notes.md"), "keep").unwrap();
    Fixture { _root: root, home }
}

#[test]
fn set_show_and_change_a_folder_choice() {
    let f = fixture();
    let folder = f.home.join("Documents");
    let shown = show(&folder, &f.home).unwrap();
    assert_eq!(shown.data.as_ref().unwrap()["decision"]["rule"], "ask");
    let saved = set(&folder, &f.home, FolderChoice::Workspace).unwrap();
    assert_eq!(saved.changed_paths.len(), 1);
    let file = fs::read_to_string(f.home.join(CHOICES_FILE)).unwrap();
    assert!(file.contains("= \"workspace\""), "{file}");
    let shown = show(&folder, &f.home).unwrap();
    let decision = &shown.data.as_ref().unwrap()["decision"];
    assert_eq!(decision["rule"], "recorded");
    assert_eq!(decision["choice"], "workspace");
    assert_eq!(
        decision["workspace_root"],
        json!(PathBuf::from(hive_core::workspace::folder_key(&folder)).join(WORKSPACE_DIR))
    );
    // A subfolder inherits the nearest saved answer.
    fs::create_dir_all(folder.join("sub")).unwrap();
    let inherited = show(&folder.join("sub"), &f.home).unwrap();
    assert_eq!(
        inherited.data.as_ref().unwrap()["decision"]["choice"],
        "workspace"
    );
    // Saving the same answer again changes nothing; a new answer replaces the old one.
    let again = set(&folder, &f.home, FolderChoice::Workspace).unwrap();
    assert_eq!(again.changed_paths, Vec::<String>::new());
    let changed = set(&folder, &f.home, FolderChoice::Direct).unwrap();
    assert_eq!(changed.data.as_ref().unwrap()["previous"], "workspace");
    let choices = read_choices(&f.home).unwrap();
    assert_eq!(choices.folders.len(), 1);
    assert_eq!(choices.exact(&folder).unwrap().1, FolderChoice::Direct);
    // The home folder is rule 1 and never saved.
    assert!(set(&f.home, &f.home, FolderChoice::Direct).is_err());
    // No temporary file is left next to the choice file.
    let leftovers: Vec<_> = fs::read_dir(f.home.join(".hive/config"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["folder-workspaces.toml"]);
}

#[test]
fn hive_projects_are_projects_without_a_saved_answer() {
    let f = fixture();
    let project = f.home.join("code/app");
    fs::create_dir_all(project.join(".hive")).unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    for folder in [&project, &project.join("src")] {
        let shown = show(folder, &f.home).unwrap();
        let decision = &shown.data.as_ref().unwrap()["decision"];
        assert_eq!(decision["rule"], "hive-project");
        assert_eq!(decision["choice"], "project");
        assert!(decision["workspace_root"].is_null());
    }
    // The home folder's own ~/.hive/ does not make Documents a project.
    let documents = show(&f.home.join("Documents"), &f.home).unwrap();
    assert_eq!(documents.data.as_ref().unwrap()["decision"]["rule"], "ask");
    let home = show(&f.home, &f.home).unwrap();
    assert_eq!(home.data.as_ref().unwrap()["decision"]["rule"], "home");
}

#[test]
fn hive_source_workspace_is_a_project_without_a_saved_answer() {
    let f = fixture();
    let source = f.home.join("code/aigent-hive");
    fs::create_dir_all(source.join("crates")).unwrap();
    fs::write(source.join(hive_core::SOURCE_MARKER_FILE), br#"{"schema_version":1,"kind":"aigent-hive-source-workspace","consumer_setup_allowed":false}"#).unwrap();
    for folder in [&source, &source.join("crates")] {
        let shown = show(folder, &f.home).unwrap();
        let decision = &shown.data.as_ref().unwrap()["decision"];
        assert_eq!(decision["rule"], "hive-project");
        assert_eq!(decision["choice"], "project");
        assert!(decision["workspace_root"].is_null());
    }
}

#[test]
fn choice_file_symlink_and_bad_content_are_refused() {
    let f = fixture();
    fs::write(
        f.home.join(CHOICES_FILE),
        "schema_version = 1\n[folders]\n\"/x\" = \"later\"\n",
    )
    .unwrap();
    assert!(read_choices(&f.home).is_err());
    #[cfg(unix)]
    {
        fs::remove_file(f.home.join(CHOICES_FILE)).unwrap();
        let elsewhere = f.home.join("elsewhere.toml");
        fs::write(&elsewhere, "schema_version = 1\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, f.home.join(CHOICES_FILE)).unwrap();
        assert!(read_choices(&f.home).is_err());
        assert!(set(&f.home.join("Documents"), &f.home, FolderChoice::Direct).is_err());
        assert_eq!(
            fs::read_to_string(elsewhere).unwrap(),
            "schema_version = 1\n"
        );
    }
}

#[test]
fn workspace_choice_excludes_the_folder_in_git_only() {
    let f = fixture();
    let repository = f.home.join("repo");
    let folder = repository.join("docs");
    fs::create_dir_all(&folder).unwrap();
    let initialized = crate::user_install::git_command()
        .arg("init")
        .arg("-q")
        .arg(&repository)
        .status()
        .is_ok_and(|status| status.success());
    if !initialized {
        return;
    }
    fs::write(repository.join(".gitignore"), "target/\n").unwrap();
    let saved = set(&folder, &f.home, FolderChoice::Workspace).unwrap();
    let exclude = repository.join(".git/info/exclude");
    assert!(saved
        .changed_paths
        .iter()
        .any(|path| path.ends_with("exclude")));
    let text = fs::read_to_string(&exclude).unwrap();
    assert_eq!(text.matches("/docs/hive-workspace/").count(), 1);
    assert!(exclude_workspace_in_git(&folder).unwrap().is_none());
    assert_eq!(fs::read_to_string(&exclude).unwrap(), text);
    assert_eq!(
        fs::read_to_string(repository.join(".gitignore")).unwrap(),
        "target/\n"
    );
    // A folder outside Git gets no exclude file.
    assert!(exclude_workspace_in_git(&f.home.join("Documents"))
        .unwrap()
        .is_none());
}

#[test]
fn a_failed_save_names_one_command_for_the_users_terminal() {
    let folder = Path::new("/work/it's");
    let result = save_failure(folder, FolderChoice::Direct, "cannot stage".to_owned());
    assert_eq!(result.code, "hive.workspace-save-failed");
    assert_eq!(result.exit_code, 2);
    let command = result.next_action.unwrap();
    let quoted = if cfg!(windows) {
        "'/work/it''s'"
    } else {
        "'/work/it'\"'\"'s'"
    };
    assert_eq!(
        command,
        format!("hive workspace set --target {quoted} direct")
    );
}
