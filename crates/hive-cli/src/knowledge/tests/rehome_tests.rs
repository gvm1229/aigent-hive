//! Rehome, the hook pointer line and project rot links (cross-project PR-C).

use super::*;

fn user_with_wiki() -> TempDir {
    let user = temp_root();
    write_user_setup(user.path(), true);
    write_empty_knowledge(user.path());
    user
}

/// A Hive project folder named `name` inside `parent`, registered by a first record.
fn project(user: &Path, parent: &Path, name: &str, fact: &str) -> PathBuf {
    let folder = parent.join(name);
    fs::create_dir_all(&folder).expect("project folder");
    write_empty_knowledge(&folder);
    write_project_harness(&folder);
    let stored = remember::run_remember(&statement(
        user,
        fact,
        &format!("{name}-fact"),
        "project/notes",
        &["--scope", "project", "--target", &folder.to_string_lossy()],
    ))
    .expect("project fact");
    assert_eq!(stored.status, "success", "{:?}", stored.data);
    folder
}

fn hook(user: &Path, prompt: &str, cwd: &Path) -> Option<String> {
    let event = json!({"prompt": prompt, "cwd": cwd.to_string_lossy()}).to_string();
    prompt_context::prompt_context(&event, user).map(|output| {
        serde_json::from_str::<Value>(&output).expect("hook JSON")["hookSpecificOutput"]
            ["additionalContext"]
            .as_str()
            .expect("context")
            .to_owned()
    })
}

fn pointer(context: Option<&str>) -> Option<String> {
    context?
        .lines()
        .find(|line| line.contains("--project"))
        .map(str::to_owned)
}

#[test]
fn the_hook_points_at_another_named_project_without_its_facts() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let shop = project(
        root,
        parent.path(),
        "shopfront",
        "Shopfront cobalt checkout palette.",
    );
    let home = project(
        root,
        parent.path(),
        "homepage",
        "Homepage hero uses a serif face.",
    );
    let text = hook(root, "shopfront의 체크아웃 색은?", &home).expect("pointer only");
    let line = pointer(Some(&text)).expect("line");
    assert_eq!(
        line,
        "Catalog project `shopfront` is named in this prompt; its knowledge is not included here. If needed, run `hive knowledge retrieve --project shopfront`."
    );
    assert!(line.len() <= 160, "pointer costs {} bytes", line.len());
    assert!(
        !text.contains("cobalt"),
        "the other project's facts stay out"
    );
    // The current project is never pointed at; a word inside another word never counts.
    assert_eq!(
        pointer(hook(root, "shopfront checkout colour", &shop).as_deref()),
        None
    );
    assert_eq!(
        pointer(hook(root, "myshopfront2 colour", &home).as_deref()),
        None
    );
}

#[test]
fn the_hook_stays_silent_for_a_shared_name_or_without_a_catalog() {
    let user = user_with_wiki();
    let root = user.path();
    let (first, second) = (temp_root(), temp_root());
    project(root, first.path(), "twinsite", "First twin fact.");
    project(root, second.path(), "twinsite", "Second twin fact.");
    let other = project(root, first.path(), "elsewhere", "Elsewhere fact.");
    assert_eq!(
        pointer(hook(root, "twinsite design?", &other).as_deref()),
        None
    );
    for backend in ["off", "notion"] {
        if backend == "off" {
            write_user_setup(root, false);
        } else {
            fs::write(
                root.join(".hive/config/user-setup.yml"),
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: notion\n  notion:\n    workspace_id: workspace-a\n    scope_id: scope-a\n    local_index_consent: true\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: individual\n  selected:\n    - setup-hive\nusage_guard:\n  enabled: false\n  stop_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
            )
            .expect("notion setup");
        }
        assert_eq!(
            hook(root, "elsewhere design?", first.path()),
            None,
            "{backend}"
        );
    }
}

fn optimize(user: &Path, verb: &str, extra: &[&str]) -> Result<KnowledgeResult, WikiError> {
    let mut arguments = vec![
        verb.to_owned(),
        "--user-root".to_owned(),
        user.to_string_lossy().into_owned(),
    ];
    arguments.extend(extra.iter().map(|value| (*value).to_owned()));
    optimize::run_optimize(&arguments)
}

fn plan(user: &Path) -> Value {
    optimize(user, "plan", &[])
        .expect("plan")
        .data
        .expect("data")
}

fn active(user: &Path, key: &str) -> Vec<CanonicalClaim> {
    RagStore::open(user)
        .expect("store")
        .load_canonical_snapshot(1)
        .expect("snapshot")
        .claims
        .into_iter()
        .filter(|claim| claim.claim_key == key && !hive_wiki::rag::is_retired(claim))
        .collect()
}

fn review(user: &Path, digest: &str, actions: &Value) -> PathBuf {
    let path = user.join("review.json");
    fs::write(
        &path,
        serde_json::to_vec(
            &json!({"schema_version": 1, "plan_digest": digest, "actions": actions}),
        )
        .expect("review json"),
    )
    .expect("review");
    path
}

fn apply(user: &Path, digest: &str, review: &Path) -> Result<KnowledgeResult, WikiError> {
    optimize(
        user,
        "apply",
        &[
            "--plan-digest",
            digest,
            "--review",
            &review.to_string_lossy(),
        ],
    )
}

fn adopt(user: &Path, draft: &str) -> KnowledgeResult {
    optimize(
        user,
        "adopt",
        &["--draft", draft, "--confirm-optimize-adopt", "yes"],
    )
    .expect("adopt")
}

#[test]
fn a_global_fact_about_one_project_is_rehomed_only_after_adopt() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let shop = project(
        root,
        parent.path(),
        "shopfront",
        "Shopfront ships on Mondays.",
    );
    run_remember(&statement(
        root,
        "shopfront의 결제 버튼은 남색",
        "shop-button",
        "design/button",
        &[],
    ))
    .expect("global fact");
    let planned = plan(root);
    let finding = planned["plan"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .find(|finding| finding["kind"] == "rehome")
        .expect("rehome finding")
        .clone();
    assert_eq!(finding["grade"], "review", "never applied without review");
    assert!(finding["detail"]
        .as_str()
        .expect("detail")
        .contains("project `shopfront` (suggested)"));
    let original = active(root, "shop-button").remove(0);
    let digest = planned["plan_digest"].as_str().expect("digest");
    let file = review(
        root,
        digest,
        &json!([{"action": "rehome", "claim_ids": [original.claim_id], "scope": "project", "project": "shopfront"}]),
    );
    let applied = apply(root, digest, &file)
        .expect("apply")
        .data
        .expect("data");
    assert_eq!(
        active(root, "shop-button"),
        vec![original.clone()],
        "a draft changes nothing"
    );
    let draft = applied["draft"]["draft_id"]
        .as_str()
        .expect("draft")
        .to_owned();
    assert_eq!(
        applied["draft"]["decisions"][0]["place"]["scope"],
        "project"
    );
    let adopted = adopt(root, &draft);
    assert_eq!(adopted.status, "success", "{:?}", adopted.data);
    let moved = active(root, "shop-button");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].collection_id, project_collection_id(root, &shop));
    assert_eq!(moved[0].normalized_fact, original.normalized_fact);
    assert_eq!(moved[0].visibility, RagVisibility::ProjectPrivate);
    // The original is kept, deprecated and pointing at its new place; a backup was made.
    let kept = RagStore::open(root)
        .expect("store")
        .load_canonical_snapshot(1)
        .expect("snapshot");
    let old = kept
        .claims
        .iter()
        .find(|claim| claim.claim_id == original.claim_id)
        .expect("kept");
    let deprecation = old
        .lifetime
        .as_ref()
        .and_then(|lifetime| lifetime.deprecated.as_ref())
        .expect("deprecated");
    assert_eq!(
        deprecation.replaced_by.as_deref(),
        Some(moved[0].claim_id.as_str())
    );
    let backup = adopted.data.as_ref().expect("data")["rehome"]["backup"]
        .as_str()
        .expect("backup")
        .to_owned();
    assert!(root.join(backup).is_dir());
}

#[test]
fn a_project_fact_becomes_both_by_same_key_replacement() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let shop = project(
        root,
        parent.path(),
        "shopfront",
        "Use pnpm in all projects.",
    );
    let planned = plan(root);
    let keys = planned["plan"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|finding| finding["kind"] == "rehome")
        .map(|finding| finding["claim_keys"][0].clone())
        .collect::<Vec<_>>();
    assert_eq!(keys, [json!("shopfront-fact")], "user-wide wording");
    let original = active(root, "shopfront-fact").remove(0);
    let digest = planned["plan_digest"].as_str().expect("digest");
    // Without `project` the fact's own project is used.
    let file = review(
        root,
        digest,
        &json!([{"action": "rehome", "claim_ids": [original.claim_id], "scope": "both"}]),
    );
    let applied = apply(root, digest, &file)
        .expect("apply")
        .data
        .expect("data");
    adopt(root, applied["draft"]["draft_id"].as_str().expect("draft"));
    let moved = active(root, "shopfront-fact");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].collection_id, project_collection_id(root, &shop));
    assert_eq!(moved[0].visibility, RagVisibility::Shared);
}

#[test]
fn a_rehome_review_is_refused_before_anything_is_written() {
    let user = user_with_wiki();
    let root = user.path();
    run_remember(&statement(
        root,
        "Keep commits small.",
        "small-commits",
        "git/commit",
        &[],
    ))
    .expect("global fact");
    let planned = plan(root);
    assert!(
        planned["plan"]["project_checks_skipped"]
            .as_str()
            .is_some_and(|reason| reason.contains("hive project register")),
        "{planned}"
    );
    let original = active(root, "small-commits").remove(0);
    let digest = planned["plan_digest"].as_str().expect("digest").to_owned();
    for (action, wanted) in [
        (
            json!({"action": "rehome", "claim_ids": [original.claim_id], "scope": "project", "project": "nowhere"}),
            "no catalog project is named",
        ),
        (
            json!({"action": "rehome", "claim_ids": [original.claim_id], "scope": "global"}),
            "already stored there",
        ),
        (
            json!({"action": "rehome", "claim_ids": [original.claim_id]}),
            "rehome needs `scope`",
        ),
        (
            json!({"action": "rehome", "claim_ids": [original.claim_id], "scope": "project"}),
            "names the catalog project",
        ),
        (
            json!({"action": "deprecate", "claim_ids": [original.claim_id], "reason": "x", "scope": "global"}),
            "only rehome takes",
        ),
    ] {
        let file = review(root, &digest, &json!([action]));
        let Err(error) = apply(root, &digest, &file) else {
            panic!("{action} was accepted");
        };
        let error = error.to_string();
        assert!(error.contains(wanted), "{error}");
    }
    assert_eq!(active(root, "small-commits"), vec![original]);
    assert!(!root.join(".hive/state/knowledge-optimize/drafts").exists());
}

#[test]
fn project_rot_links_report_a_missing_folder() {
    let user = user_with_wiki();
    let root = user.path();
    let parent = temp_root();
    let gone = project(root, parent.path(), "oldsite", "Oldsite deploys by FTP.");
    fs::remove_dir_all(&gone).expect("remove folder");
    let planned = plan(root);
    let finding = planned["plan"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .find(|finding| finding["kind"] == "project-folder-missing")
        .expect("missing folder finding")
        .clone();
    assert_eq!(finding["claim_keys"], json!(["oldsite-fact"]));
    assert!(finding["detail"]
        .as_str()
        .expect("detail")
        .contains("--project oldsite"));
}
