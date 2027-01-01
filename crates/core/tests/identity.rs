use std::fs;
use std::path::Path;

use hive_core::project_names;

fn clone(folder: &Path, url: &str) -> Vec<String> {
    fs::create_dir_all(folder.join(".git")).unwrap();
    let config = format!(
        "[core]\n\tbare = false\n[remote \"up\"]\n\turl = https://x.y/other\n[remote \"origin\"]\n\turl = {url}\n"
    );
    fs::write(folder.join(".git/config"), config).unwrap();
    project_names(folder)
}

#[test]
fn clones_of_one_repository_share_a_name_on_every_computer() {
    let home = tempfile::tempdir().unwrap();
    let names: Vec<Vec<String>> = [
        "https://github.com/me/App.git",
        "git@github.com:me/app.git",
        "https://me:token@github.com/me/app/",
        "ssh://git@github.com/me/app",
    ]
    .iter()
    .enumerate()
    .map(|(n, url)| clone(&home.path().join(format!("copy{n}")), url))
    .collect();
    assert!(names.iter().all(|found| found.len() == 2 && found[0] == names[0][0]), "{names:?}");
    assert!(names[0][0].starts_with("app-"));
    assert_ne!(names[0][1], names[1][1], "the folder is a name of its own");
}

#[test]
fn a_project_without_an_address_is_known_by_its_folder() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(project_names(home.path()).len(), 1);
    for url in ["/srv/app.git", "../app", r"C:\work\app", "file:///srv/app"] {
        assert_eq!(clone(home.path(), url).len(), 1, "{url}");
    }
}
