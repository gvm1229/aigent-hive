//! A global fact that names a registered project is held back, and lint warns about stored ones
//! (OV170-106).

use super::*;

fn raw_remember(arguments: &[String]) -> KnowledgeResult {
    crate::knowledge::remember::run_remember(arguments).expect("remember result")
}

fn user_with_wiki() -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), true);
    write_empty_knowledge(user.path());
    user
}

/// A Hive project folder named `name`, registered by its first project record.
fn registered_project(user: &Path, parent: &Path, name: &str) -> PathBuf {
    let folder = parent.join(name);
    fs::create_dir_all(&folder).expect("project folder");
    write_empty_knowledge(&folder);
    write_project_harness(&folder);
    let stored = raw_remember(&statement(
        user,
        "The release notes live in docs/changes.",
        &format!("{name}-notes"),
        "project/notes",
        &["--scope", "project", "--target", &folder.to_string_lossy()],
    ));
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    folder
}

fn global_claims(user: &Path) -> usize {
    fs::read_dir(user.join(".hive/knowledge/Claims/user-root")).map_or(0, Iterator::count)
}

fn batch_file(root: &Path, facts: &Value) -> PathBuf {
    let path = root.join("guard-batch.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({"schema_version": 1, "facts": facts})).expect("batch"),
    )
    .expect("write batch");
    path
}

#[test]
fn a_global_fact_that_names_a_project_is_held_back_until_the_user_chooses() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    registered_project(root, parent.path(), "shopfront");
    let before = global_claims(root);

    let held = raw_remember(&statement(
        root,
        "Shopfront checkout always uses Stripe.",
        "shopfront-checkout",
        "payments/checkout",
        &["--scope", "global"],
    ));
    assert_eq!(held.status, "blocked");
    assert_eq!(held.code, "hive.knowledge-project-fact-in-global");
    assert_eq!(held.exit_code, 3);
    assert_eq!(held.changed_paths, Vec::<String>::new());
    assert_eq!(global_claims(root), before, "nothing was written");
    let data = held.data.as_ref().expect("data");
    assert_eq!(data["facts"][0]["projects"], json!(["shopfront"]));
    assert_eq!(data["facts"][0]["scope"], "names-project");
    let choices = data["choices"]
        .as_array()
        .expect("choices")
        .iter()
        .map(|choice| choice["id"].as_str().expect("id").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(choices, ["project", "both", "keep-global"]);

    // Choice 1: the project.
    let in_project = raw_remember(&statement(
        root,
        "Shopfront checkout always uses Stripe.",
        "shopfront-checkout",
        "payments/checkout",
        &["--scope", "project", "--project", "shopfront"],
    ));
    assert_eq!(in_project.status, "success", "{:?}", in_project.data);
    assert_eq!(global_claims(root), before);

    // Choice 3: kept global on purpose.
    let kept = raw_remember(&statement(
        root,
        "Shopfront and every other site use filled buttons.",
        "filled-buttons",
        "design/buttons",
        &["--scope", "global", "--keep-global", "yes"],
    ));
    assert_eq!(kept.status, "success", "{:?}", kept.data);
    assert_eq!(global_claims(root), before + 1);

    // A global fact that names no project is never held.
    let plain = raw_remember(&statement(
        root,
        "Prefer short commit subjects.",
        "short-subjects",
        "git/commits",
        &["--scope", "global"],
    ));
    assert_eq!(plain.status, "success", "{:?}", plain.data);
}

#[test]
fn keep_global_needs_the_global_scope_and_a_yes_or_no() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    registered_project(root, parent.path(), "shopfront");
    let wrong_scope = crate::knowledge::remember::run_remember(&statement(
        root,
        "Shopfront uses pnpm.",
        "shopfront-pnpm",
        "build/tool",
        &[
            "--scope",
            "project",
            "--project",
            "shopfront",
            "--keep-global",
            "yes",
        ],
    ));
    assert!(wrong_scope.is_err());
    let bad_value = crate::knowledge::remember::run_remember(&statement(
        root,
        "Shopfront uses pnpm.",
        "shopfront-pnpm",
        "build/tool",
        &["--scope", "global", "--keep-global", "maybe"],
    ));
    assert!(bad_value.is_err());
}

#[test]
fn a_batch_with_a_project_naming_global_fact_records_nothing() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    registered_project(root, parent.path(), "shopfront");
    let before = global_claims(root);
    let batch = batch_file(
        root,
        &json!([
            {"normalized_fact": "Shopfront ships on Fridays.", "claim_key": "shopfront-ship", "scope": "global"},
            {"normalized_fact": "Prefer short commit subjects.", "claim_key": "short-subjects", "scope": "global"}
        ]),
    );
    let held = raw_remember(&batch_arguments(root, &batch));
    assert_eq!(held.code, "hive.knowledge-project-fact-in-global");
    assert_eq!(global_claims(root), before);
    let facts = held.data.as_ref().expect("data")["facts"]
        .as_array()
        .expect("facts")
        .clone();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0]["fact"], 1);

    let batch = batch_file(
        root,
        &json!([
            {"normalized_fact": "Shopfront ships on Fridays.", "claim_key": "shopfront-ship", "scope": "global", "keep_global": true},
            {"normalized_fact": "Prefer short commit subjects.", "claim_key": "short-subjects", "scope": "global"}
        ]),
    );
    let stored = raw_remember(&batch_arguments(root, &batch));
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    assert_eq!(global_claims(root), before + 2);
}

#[test]
fn an_alias_lets_a_project_known_by_another_name_be_caught() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let folder = registered_project(root, parent.path(), "tasks-bridge");
    let fact = "Cancelled Google Tasks items are deleted.";
    let before = raw_remember(&statement(
        root,
        fact,
        "tasks-cancelled",
        "tasks/management",
        &["--scope", "global"],
    ));
    assert_eq!(
        before.status, "success",
        "without the alias nothing names the project"
    );

    let registered = crate::project_catalog::register_for_test(root, &folder, &["Google Tasks"]);
    assert_eq!(registered["status"], "success", "{registered}");
    let held = raw_remember(&statement(
        root,
        "Google Tasks items are sorted by date.",
        "tasks-sorted",
        "tasks/management",
        &["--scope", "global"],
    ));
    assert_eq!(held.code, "hive.knowledge-project-fact-in-global");
}

#[test]
fn a_project_name_written_with_spaces_or_joined_is_caught() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    registered_project(root, parent.path(), "shop-front");
    for (index, fact) in [
        "For Shop Front, documents keep the plain wording.",
        "ShopFront pages use the wide layout.",
        "shop_front orders ship on Mondays.",
    ]
    .into_iter()
    .enumerate()
    {
        let held = raw_remember(&statement(
            root,
            fact,
            &format!("shop-front-written-{index}"),
            "shop/wording",
            &["--scope", "global"],
        ));
        assert_eq!(held.code, "hive.knowledge-project-fact-in-global", "{fact}");
    }
}

#[test]
fn lint_warns_about_stored_global_facts_that_name_a_project() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    registered_project(root, parent.path(), "shopfront");
    let kept = raw_remember(&statement(
        root,
        "Shopfront deploys only from main.",
        "shopfront-deploy",
        "deployment/branches",
        &["--scope", "global", "--keep-global", "yes"],
    ));
    assert_eq!(kept.status, "success", "{:?}", kept.data);
    let result = run_lint(&[
        "--target".to_owned(),
        root.to_string_lossy().into_owned(),
        "--user-root".to_owned(),
        root.to_string_lossy().into_owned(),
    ])
    .expect("lint");
    assert_eq!(result.status, "success", "a warning is not an error");
    let issues = result.data.expect("data")["issues"].clone();
    let warning = issues
        .as_array()
        .expect("issues")
        .iter()
        .find(|issue| issue["code"] == "global-fact-names-project")
        .cloned()
        .unwrap_or_else(|| panic!("warning missing: {issues}"));
    assert_eq!(warning["severity"], "warning");
    assert!(warning["message"]
        .as_str()
        .expect("message")
        .contains("shopfront-deploy"));
}
