//! Required `--scope` and `--project` on remember and retrieve (cross-project PR-B).

use super::*;

/// Remember without the test wrapper, so a missing scope stays missing.
fn raw_remember(arguments: &[String]) -> KnowledgeResult {
    crate::knowledge::remember::run_remember(arguments).expect("remember result")
}

fn user_with_wiki() -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), true);
    write_empty_knowledge(user.path());
    user
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn all_claim_files(user: &Path) -> usize {
    let Ok(collections) = fs::read_dir(user.join(".hive/knowledge/Claims")) else {
        return 0;
    };
    collections
        .map(|entry| entry.expect("collection").path())
        .map(|path| fs::read_dir(path).map_or(0, Iterator::count))
        .sum()
}

fn retrieve(user: &Path, target: &Path, query: &str, projects: &[&str]) -> KnowledgeResult {
    let mut arguments = strings(&[
        "--user-root",
        &user.to_string_lossy(),
        "--target",
        &target.to_string_lossy(),
        "--query",
        query,
        "--output",
        "json",
    ]);
    for project in projects {
        arguments.extend(["--project".to_owned(), (*project).to_owned()]);
    }
    run_retrieve(&arguments).expect("retrieve result")
}

fn hit_texts(result: &KnowledgeResult) -> Vec<String> {
    result.data.as_ref().expect("data")["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["text"].as_str().map(str::to_owned))
        .collect()
}

/// A Hive project folder named `name` inside its own parent, registered by a first record.
fn registered_project(user: &Path, parent: &Path, name: &str, fact: &str) -> PathBuf {
    let folder = parent.join(name);
    fs::create_dir_all(&folder).expect("project folder");
    write_empty_knowledge(&folder);
    write_project_harness(&folder);
    let stored = raw_remember(&statement(
        user,
        fact,
        &format!("{name}-fact"),
        "project/notes",
        &["--scope", "project", "--target", &folder.to_string_lossy()],
    ));
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    folder
}

#[test]
fn a_remember_without_a_scope_is_blocked_on_every_path_and_writes_nothing() {
    let user = user_with_wiki();
    let root = user.path();
    let single = raw_remember(&statement(
        root,
        "Use pnpm.",
        "build-tool",
        "build/tool",
        &[],
    ));
    let request = write_remember_request(root);
    let strict = raw_remember(&strings(&[
        "--user-root",
        &root.to_string_lossy(),
        "--request",
        &request.to_string_lossy(),
    ]));
    let batch = write_raw_batch(
        root,
        &json!([
            {"normalized_fact": "Use pnpm.", "claim_key": "build-tool", "scope": "global"},
            {"normalized_fact": "Write tests first.", "claim_key": "tests-first"}
        ]),
    );
    let batched = raw_remember(&batch_arguments(root, &batch));
    for result in [&single, &strict, &batched] {
        assert_eq!(result.status, "blocked");
        assert_eq!(result.code, "hive.knowledge-scope-required");
        assert_eq!(result.exit_code, 3);
        assert_eq!(result.changed_paths, Vec::<String>::new());
    }
    assert_eq!(all_claim_files(root), 0);
    // Only the fact without a scope waits; the scoped one is not listed.
    let facts = batched.data.as_ref().expect("data")["facts"]
        .as_array()
        .expect("facts")
        .clone();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0]["fact"], 2);
    assert_eq!(facts[0]["scope"], "needs-scope");
}

/// The wording lists the three choices and the exact flags, so a caller with stale guidance
/// recovers in one retry.
#[test]
fn the_scope_required_result_names_every_choice_and_flag() {
    let user = user_with_wiki();
    let result = raw_remember(&statement(
        user.path(),
        "Use pnpm.",
        "build-tool",
        "build/tool",
        &[],
    ));
    assert_eq!(
        result.message,
        "every remember needs a scope, so nothing was recorded: --scope global (all projects), --scope project (this project only) or --scope both (the project, also found globally)"
    );
    let next = result.next_action.as_deref().expect("next action");
    for flag in [
        "--scope global|project|both",
        "\"scope\" per fact",
        "--target <project-root>",
        "--project <name>",
        "recommend one scope",
        "one choice question",
        "autonomous run, hold the save",
    ] {
        assert!(next.contains(flag), "{flag}: {next}");
    }
    let choices = &result.data.as_ref().expect("data")["choices"];
    assert_eq!(choices[0]["id"], "global");
    assert_eq!(choices[1]["id"], "project");
    assert_eq!(choices[2]["id"], "both");
    assert!(ko_notice(&result)
        .contains("저장 범위 선택 필요 (기록 안 함)\n- [선호] build/tool: Use pnpm."));
}

fn write_raw_batch(root: &Path, facts: &Value) -> PathBuf {
    let path = root.join("raw-batch.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({"schema_version": 1, "facts": facts})).expect("batch"),
    )
    .expect("write batch");
    path
}

#[test]
fn user_root_is_an_alias_of_global_and_a_batch_mixes_scopes() {
    let user = user_with_wiki();
    let root = user.path();
    let alias = raw_remember(&statement(
        root,
        "Use pnpm.",
        "build-tool",
        "build/tool",
        &["--scope", "user-root"],
    ));
    assert_eq!(alias.status, "success");
    assert_eq!(
        alias.data.as_ref().expect("data")["facts"][0]["scope"],
        "user-root"
    );
    let project = consumer_project();
    let batch = write_raw_batch(
        root,
        &json!([
            {"normalized_fact": "Write tests first.", "claim_key": "tests-first", "scope": "global"},
            {"normalized_fact": "Keep answers short.", "claim_key": "short", "scope": "user-root"},
            {"normalized_fact": "Figma holds the design.", "claim_key": "design", "scope": "project"},
            {"normalized_fact": "Notes list done work.", "claim_key": "notes", "scope": "both"}
        ]),
    );
    let mut arguments = batch_arguments(root, &batch);
    arguments.extend([
        "--target".to_owned(),
        project.path().to_string_lossy().into_owned(),
    ]);
    let mixed = raw_remember(&arguments);
    assert_eq!(mixed.status, "success", "{:?}", mixed.data);
    let scopes = mixed.data.as_ref().expect("data")["facts"]
        .as_array()
        .expect("facts")
        .iter()
        .map(|fact| fact["scope"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(scopes, ["user-root", "user-root", "project", "both"]);
    assert_eq!(user_root_claim_files(root).len(), 3);
}

#[test]
fn a_strict_request_scope_must_match_its_collection() {
    let user = user_with_wiki();
    let root = user.path();
    let request = write_remember_request(root);
    let mismatch = crate::knowledge::remember::run_remember(&strings(&[
        "--user-root",
        &root.to_string_lossy(),
        "--request",
        &request.to_string_lossy(),
        "--scope",
        "project",
    ]))
    .err()
    .expect("a user-root request is not a project fact");
    assert!(mismatch.to_string().contains("does not match the request"));
    let stored = raw_remember(&strings(&[
        "--user-root",
        &root.to_string_lossy(),
        "--request",
        &request.to_string_lossy(),
        "--scope",
        "global",
    ]));
    assert_eq!(stored.status, "success");
}

#[test]
fn remember_project_stores_into_a_named_catalog_project_from_any_folder() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let shop = registered_project(root, parent.path(), "shopfront", "Shop uses Stripe.");
    let collection = project_collection_id(root, &shop);
    let before = collection_claim_files(root, &collection).len();
    let stored = raw_remember(&statement(
        root,
        "Shop orders ship on Mondays.",
        "shop-shipping",
        "shop/shipping",
        &["--scope", "project", "--project", "ShopFront"],
    ));
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    assert_eq!(collection_claim_files(root, &collection).len(), before + 1);
    let fact = &stored.data.as_ref().expect("data")["facts"][0];
    assert_eq!(fact["scope"], "other-project");
    assert_eq!(fact["visibility"], "project-private");
    assert!(ko_notice(&stored).contains(
        "다른 프로젝트에 저장\n- [선호] shop/shipping: Shop orders ship on Mondays. → shopfront"
    ));
    // A batch fact names its project the same way.
    let batch = write_raw_batch(
        root,
        &json!([{"normalized_fact": "Shop prices include tax.", "claim_key": "shop-tax",
                 "scope": "both", "project": "shopfront"}]),
    );
    let batched = raw_remember(&batch_arguments(root, &batch));
    assert_eq!(batched.status, "success", "{:?}", batched.data);
    assert_eq!(collection_claim_files(root, &collection).len(), before + 2);
    assert_eq!(user_root_claim_files(root), Vec::<PathBuf>::new());
}

#[test]
fn an_unknown_or_ambiguous_project_name_is_blocked_and_writes_nothing() {
    let user = user_with_wiki();
    let root = user.path();
    let first = temp_root();
    let second = temp_root();
    registered_project(root, first.path(), "twin", "First twin fact.");
    registered_project(root, second.path(), "twin", "Second twin fact.");
    let files = all_claim_files(root);
    let unknown = raw_remember(&statement(
        root,
        "A fact.",
        "a-fact",
        "misc/a",
        &["--scope", "project", "--project", "nowhere"],
    ));
    assert_eq!(unknown.code, "hive.knowledge-project-unknown");
    assert_eq!(unknown.status, "blocked");
    assert!(unknown
        .next_action
        .as_deref()
        .is_some_and(|next| next.contains("hive project register --target <folder>")));
    assert!(ko_notice(&unknown).contains("프로젝트를 찾지 못함 (기록 안 함)"));
    let ambiguous = raw_remember(&statement(
        root,
        "A fact.",
        "a-fact",
        "misc/a",
        &["--scope", "project", "--project", "twin"],
    ));
    assert_eq!(ambiguous.code, "hive.knowledge-project-ambiguous");
    let candidates = &ambiguous.data.as_ref().expect("data")["detail"]["candidates"];
    assert_eq!(candidates.as_array().map(Vec::len), Some(2));
    let retrieved = retrieve(root, first.path(), "twin fact", &["twin"]);
    assert_eq!(retrieved.code, "hive.knowledge-project-ambiguous");
    assert_eq!(all_claim_files(root), files);
}

#[test]
fn retrieve_project_adds_a_named_projects_private_knowledge() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    registered_project(
        root,
        parent.path(),
        "ledger",
        "Ledger invoices use the cobalt template.",
    );
    let elsewhere = temp_root();
    let plain = retrieve(root, elsewhere.path(), "cobalt template", &[]);
    assert!(hit_texts(&plain)
        .iter()
        .all(|text| !text.contains("cobalt")));
    let named = retrieve(root, elsewhere.path(), "cobalt template", &["ledger"]);
    assert_eq!(named.status, "success");
    assert!(
        hit_texts(&named).iter().any(|text| text.contains("cobalt")),
        "{:?}",
        named.data
    );
    assert_eq!(
        named.data.as_ref().expect("data")["projects"][0]["name"],
        "ledger"
    );
    let unknown = retrieve(root, elsewhere.path(), "cobalt template", &["nowhere"]);
    assert_eq!(unknown.code, "hive.knowledge-project-unknown");
    assert_eq!(unknown.data.as_ref().expect("data")["searched"], false);
}

/// A named project's hit comes first, so a small `--top-k` and `--byte-budget` trim the
/// ordinary results and never the project the user asked for, and the totals stay in budget.
#[test]
fn retrieve_project_keeps_the_named_hit_when_the_budget_is_small() {
    let user = user_with_wiki();
    let root = user.path();
    for (index, fact) in [
        "Cobalt template drafts live in the shared drafts folder.",
        "Cobalt template colors follow the brand sheet.",
        "Cobalt template reviews happen on Fridays.",
    ]
    .iter()
    .enumerate()
    {
        let stored = raw_remember(&statement(
            root,
            fact,
            &format!("cobalt-{index}"),
            "misc/cobalt",
            &["--scope", "global"],
        ));
        assert_eq!(stored.status, "success", "{:?}", stored.data);
    }
    let parent = temp_root();
    registered_project(root, parent.path(), "ledger", "Ledger cobalt template.");
    let elsewhere = temp_root();
    let plain = retrieve(root, elsewhere.path(), "cobalt template", &[]);
    assert!(hit_texts(&plain).len() >= 3, "{:?}", plain.data);
    let arguments = strings(&[
        "--user-root",
        &root.to_string_lossy(),
        "--target",
        &elsewhere.path().to_string_lossy(),
        "--query",
        "cobalt template",
        "--top-k",
        "2",
        "--byte-budget",
        "40",
        "--project",
        "ledger",
        "--output",
        "json",
    ]);
    let named = run_retrieve(&arguments).expect("retrieve result");
    let data = named.data.as_ref().expect("data");
    let texts = hit_texts(&named);
    assert_eq!(
        texts.first().map(String::as_str),
        Some("Ledger cobalt template.")
    );
    assert!(texts.len() <= 2, "{texts:?}");
    let bytes = texts.iter().map(String::len).sum::<usize>();
    assert!(bytes <= 40, "{texts:?}");
    assert_eq!(data["returned_bytes"], bytes);
    assert_eq!(data["insufficient_budget"], true);
    assert_eq!(data["projects"][0]["hits"], 1);
}

/// Without a catalog (Markdown Wiki off, or the Notion backend) `--project` is blocked with the
/// reason and the way to turn the Markdown Wiki on, never an empty answer.
#[test]
fn project_without_a_catalog_is_blocked_on_both_backends() {
    for backend in ["off", "notion"] {
        let user = temp_root();
        let root = user.path();
        write_empty_knowledge(root);
        if backend == "off" {
            write_user_setup(root, false);
        } else {
            write_notion_setup(root);
        }
        let remembered = raw_remember(&statement(
            root,
            "A fact.",
            "a-fact",
            "misc/a",
            &["--scope", "project", "--project", "shop"],
        ));
        let retrieved = retrieve(root, root, "anything", &["shop"]);
        for result in [&remembered, &retrieved] {
            assert_eq!(result.status, "blocked", "{backend}");
            assert_eq!(result.code, "hive.knowledge-project-catalog-unavailable");
            assert!(
                result.message.contains("Markdown global Wiki"),
                "{}",
                result.message
            );
            assert!(result
                .next_action
                .as_deref()
                .is_some_and(|next| next.contains("hive setup --scope user --section wiki")));
        }
        assert_eq!(all_claim_files(root), 0);
    }
}

fn write_notion_setup(root: &Path) {
    fs::create_dir_all(root.join(".hive/config")).expect("user config");
    fs::write(
        root.join(".hive/config/user-setup.yml"),
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: notion\n  notion:\n    workspace_id: workspace-a\n    scope_id: scope-a\n    local_index_consent: true\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: individual\n  selected:\n    - setup-hive\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
    )
    .expect("Notion user setup");
}
