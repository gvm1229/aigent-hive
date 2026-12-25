use super::*;
use std::fs;

const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki: {enabled: true, language: both}\nprofile: {contexts: [web-developer]}\npersona: {id: balanced}\nselected_hosts: [codex, claude, antigravity]\nskills: {mode: all}\nusage_monitor: {enabled: true, threshold_remaining_percent: 20, codexbar_fallback_enabled: true, discord: {enabled: false}}\n";

struct Fixture {
    _temporary: tempfile::TempDir,
    home: PathBuf,
    work: PathBuf,
}

fn fixture() -> Fixture {
    let temporary = tempfile::tempdir().unwrap();
    let base = canonical_root(temporary.path()).unwrap();
    let home = base.join("home");
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::write(home.join(".hive/config/user-setup.yml"), SETUP).unwrap();
    let work = base.join("work");
    fs::create_dir_all(&work).unwrap();
    Fixture {
        _temporary: temporary,
        home,
        work,
    }
}

fn git(folder: &Path, arguments: &[&str]) {
    let status = crate::user_install::git_command()
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

fn repository(fixture: &Fixture, name: &str) -> PathBuf {
    let folder = fixture.work.join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("README.md"), "# App\n\nA small app.\n").unwrap();
    fs::write(folder.join("NAME"), name).unwrap();
    git(&folder, &["init", "--quiet", "--initial-branch=main"]);
    git(&folder, &["add", "-A"]);
    git(&folder, &["commit", "--quiet", "-m", "first"]);
    folder
}

fn run_register(fixture: &Fixture, folder: &Path, extra: &[&str]) -> ActionResult {
    let mut arguments = vec![
        "--target".to_owned(),
        folder.display().to_string(),
        "--user-root".to_owned(),
        fixture.home.display().to_string(),
    ];
    arguments.extend(extra.iter().map(|value| (*value).to_owned()));
    register(&arguments).unwrap_or_else(|refusal| *refusal)
}

fn data(result: &ActionResult) -> &Value {
    result.data.as_ref().expect("result data")
}

fn collection_id(result: &ActionResult) -> String {
    data(result)["project"]["collection_id"]
        .as_str()
        .expect("collection id")
        .to_owned()
}

fn tree(folder: &Path) -> Vec<String> {
    let mut names = fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn folder_without_git_needs_an_id_and_gets_no_files() {
    let fixture = fixture();
    let folder = fixture.work.join("notes");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("README.md"), "Notes.\n").unwrap();
    let blocked = run_register(&fixture, &folder, &[]);
    assert_eq!(
        (blocked.status, blocked.code),
        ("blocked", "hive.project-id-required")
    );
    let registered = run_register(&fixture, &folder, &["--id", "my-notes"]);
    assert_eq!(
        registered.code, "hive.project-registered",
        "{}",
        registered.message
    );
    assert_eq!(data(&registered)["identity"], "user-id");
    assert_eq!(tree(&folder), vec!["README.md"]);
    let card = fixture
        .home
        .join(card::card_relative(&collection_id(&registered)));
    assert!(card.is_file());
    let again = run_register(&fixture, &folder, &[]);
    assert_eq!(again.code, "hive.project-already-registered");
}

#[test]
fn worktree_is_the_same_project() {
    let fixture = fixture();
    let main = repository(&fixture, "portare");
    let first = run_register(&fixture, &main, &["--alias", "포르타"]);
    assert_eq!(
        data(&first)["identity"],
        "git-root-commit",
        "{}",
        first.message
    );
    let worktree = fixture.work.join("portare-e2e-fix");
    git(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "fix",
            &worktree.display().to_string(),
        ],
    );
    let added = run_register(&fixture, &worktree, &[]);
    assert_eq!(data(&added)["outcome"], "folder-added", "{}", added.message);
    assert_eq!(collection_id(&added), collection_id(&first));
    assert_eq!(
        data(&added)["project"]["folders"].as_array().unwrap().len(),
        2
    );
    assert!(added.next_action.is_some());
    let backups = fs::read_dir(fixture.home.join("hive-backups")).unwrap();
    assert!(backups
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().contains("catalog-move")));
}

#[test]
fn two_projects_with_one_first_commit_are_never_merged() {
    let fixture = fixture();
    let template = repository(&fixture, "template");
    let fork = fixture.work.join("fork");
    let third = fixture.work.join("third");
    for copy in [&fork, &third] {
        git(
            &fixture.work,
            &[
                "clone",
                "--quiet",
                &template.display().to_string(),
                &copy.display().to_string(),
            ],
        );
    }
    let first = run_register(&fixture, &template, &[]);
    let separate = run_register(&fixture, &fork, &["--id", "fork-app"]);
    assert_ne!(collection_id(&first), collection_id(&separate));
    let blocked = run_register(&fixture, &third, &[]);
    assert_eq!(
        blocked.code, "hive.project-identity-ambiguous",
        "{}",
        blocked.message
    );
    assert_eq!(data(&blocked)["candidates"].as_array().unwrap().len(), 2);
}

#[test]
fn alias_rules_block_collisions_and_the_cap() {
    let fixture = fixture();
    let one = repository(&fixture, "one");
    let two = repository(&fixture, "two");
    let first = run_register(&fixture, &one, &["--alias", "오리레키,orireki"]);
    assert_eq!(
        data(&first)["project"]["aliases"],
        json!(["orireki", "오리레키"])
    );
    let taken = run_register(&fixture, &two, &["--alias", "ORIREKI"]);
    assert_eq!(taken.code, "hive.project-alias-conflict");
    let short = run_register(&fixture, &two, &["--alias", "ab"]);
    assert_eq!(short.code, "hive.project-catalog-invalid");
    let many = run_register(&fixture, &one, &["--alias", "aaa,bbb,ccc,ddd"]);
    assert_eq!(many.code, "hive.project-alias-limit");
}

#[test]
fn damaged_card_is_quarantined_and_rebuilt() {
    let fixture = fixture();
    let project = repository(&fixture, "carded");
    let registered = run_register(&fixture, &project, &[]);
    let relative = card::card_relative(&collection_id(&registered));
    fs::write(fixture.home.join(&relative), b"{{{ not json").unwrap();
    let refreshed = refresh_all(&fixture.home).unwrap();
    assert_eq!(refreshed.errors, BTreeMap::new());
    let card = &refreshed.entries[0]["card"];
    assert_eq!(card["status"], "rebuilt-quarantined");
    let moved = card["quarantined"]["moved_to"].as_str().unwrap();
    assert_eq!(fs::read(fixture.home.join(moved)).unwrap(), b"{{{ not json");
    let rebuilt: Value =
        serde_json::from_slice(&fs::read(fixture.home.join(&relative)).unwrap()).unwrap();
    assert_eq!(rebuilt["purpose"], "A small app.");
}

#[test]
fn registration_carries_an_apollon_notice() {
    let fixture = fixture();
    let project = repository(&fixture, "noticed");
    let registered = run_register(&fixture, &project, &["--alias", "noticed-app"]);
    let mut value = serde_json::to_value(&registered).unwrap();
    assert!(crate::notice::decorate(&mut value, "project"));
    assert_eq!(value["actor"], "Apollon");
    let target = value["items"][0]["target"].as_str().unwrap();
    assert!(target.contains("noticed-app"), "{target}");
}

#[test]
fn orphan_cards_are_removed_by_the_catalog_refresh() {
    let fixture = fixture();
    let project = repository(&fixture, "kept");
    run_register(&fixture, &project, &[]);
    let orphan = card::card_relative(&format!("collection-{}", "a".repeat(64)));
    fs::write(fixture.home.join(&orphan), b"{}").unwrap();
    let refreshed = refresh_all(&fixture.home).unwrap();
    assert_eq!(refreshed.removed_orphans, vec![orphan]);
    assert_eq!(refreshed.entries.len(), 1);
}

fn hades(fixture: &Fixture, apply: bool, limit: usize) -> crate::cleanup::Report {
    let roots = crate::cleanup::Roots {
        hive: vec![fixture.home.clone()],
        prefix: None,
        temp: None,
    };
    crate::cleanup::run(&roots, std::time::SystemTime::now(), apply, limit)
}

fn orphan_card(fixture: &Fixture, digit: char) -> PathBuf {
    let path = fixture.home.join(card::card_relative(&format!(
        "collection-{}",
        digit.to_string().repeat(64)
    )));
    fs::write(&path, b"{}").unwrap();
    path
}

#[test]
fn hades_sweep_removes_orphan_cards_and_keeps_live_ones() {
    let fixture = fixture();
    let registered = run_register(&fixture, &repository(&fixture, "live"), &[]);
    let live = fixture
        .home
        .join(card::card_relative(&collection_id(&registered)));
    let orphan = orphan_card(&fixture, 'a');
    let foreign = fixture.home.join(card::CARDS_RELATIVE).join("notes.json");
    fs::write(&foreign, b"{}").unwrap();
    let preview = hades(&fixture, false, 100);
    assert_eq!(preview.candidates.len(), 1);
    let report = hades(&fixture, true, 100);
    assert_eq!(report.removed.len(), 1, "{:?}", report.removed);
    assert!(live.is_file() && foreign.is_file() && !orphan.exists());
}

#[test]
fn hades_sweep_honours_the_cap_and_never_fails_on_a_broken_catalog() {
    let fixture = fixture();
    run_register(&fixture, &repository(&fixture, "capped"), &[]);
    let orphans = ['a', 'b', 'c'].map(|digit| orphan_card(&fixture, digit));
    let capped = hades(&fixture, true, 1);
    assert_eq!(capped.removed.len(), 1);
    let waiting = |report: &crate::cleanup::Report, reason: &str| {
        report
            .pending
            .iter()
            .filter(|item| item["reason"].as_str().unwrap_or("").contains(reason))
            .count()
    };
    assert_eq!(waiting(&capped, "next run"), 2);
    fs::write(fixture.home.join(COLLECTION_REGISTRY_RELATIVE), b"{{{").unwrap();
    let broken = hades(&fixture, true, 100);
    assert_eq!(broken.removed, Vec::<String>::new());
    assert_eq!(waiting(&broken, "cannot be read"), 3);
    assert_eq!(orphans.iter().filter(|path| path.exists()).count(), 2);
}

fn wiki_setup(enabled: bool) -> crate::user_setup::UserSetupConfig {
    let text = SETUP.replace(
        "enabled: true, language",
        &format!("enabled: {enabled}, language"),
    );
    crate::user_setup::parse_and_validate_installed_config(text.as_bytes()).unwrap()
}

fn register_with_wiki_off(fixture: &Fixture, folder: &Path) {
    use hive_wiki::shared::{KnowledgeLanguage, KnowledgeVisibility, RegisteredProject};
    let project = RegisteredProject {
        id: format!("project-{}", "1".repeat(24)),
        root: folder.to_path_buf(),
        enabled: true,
        language: KnowledgeLanguage::Both,
        visibility: KnowledgeVisibility::ProjectPrivate,
    };
    hive_wiki::shared::register_project_with_shared_index_disabled(&fixture.home, project).unwrap();
}

#[test]
fn turning_the_wiki_on_in_user_setup_builds_the_catalog() {
    let fixture = fixture();
    let off = SETUP.replace("enabled: true, language", "enabled: false, language");
    fs::write(fixture.home.join(".hive/config/user-setup.yml"), &off).unwrap();
    register_with_wiki_off(&fixture, &repository(&fixture, "early"));
    let ran = crate::user_setup::refresh_catalog_after_wiki_on;
    assert!(!ran(&fixture.home, None, &wiki_setup(false)));
    assert!(refresh_all(&fixture.home).is_err());
    let cards = fixture.home.join(card::CARDS_RELATIVE);
    assert!(!cards.exists());
    assert!(!fixture.home.join(COLLECTION_REGISTRY_RELATIVE).exists());
    // The user-setup apply path has just written the Wiki-on settings.
    fs::write(fixture.home.join(".hive/config/user-setup.yml"), SETUP).unwrap();
    assert!(ran(&fixture.home, Some(off.as_bytes()), &wiki_setup(true)));
    assert_eq!(live_project_ids(&fixture.home).unwrap().len(), 1);
    assert_eq!(tree(&cards).len(), 1);
    assert!(!ran(
        &fixture.home,
        Some(SETUP.as_bytes()),
        &wiki_setup(true)
    ));
}
