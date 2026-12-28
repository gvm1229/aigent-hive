//! Rehome, the hook pointer line and project rot links (cross-project PR-C).

use super::*;
use std::collections::BTreeMap;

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
    prompt_context::prompt_context(&event, user).and_then(|output| beyond_language_line(&output))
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
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: notion\n  notion:\n    workspace_id: workspace-a\n    scope_id: scope-a\n    local_index_consent: true\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: individual\n  selected:\n    - setup-hive\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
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
        // Stored globally on purpose so the plan has contamination to rehome (OV170-106).
        &["--keep-global", "yes"],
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

/// Every claim file under the knowledge folder, by path.
fn claim_files(user: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(folder: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(folder).expect("claims folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, files);
            } else {
                files.insert(path.clone(), fs::read(&path).expect("claim bytes"));
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(&user.join(hive_wiki::store::CLAIMS_RELATIVE), &mut files);
    files
}

fn restore(user: &Path, operation: &str) -> Result<KnowledgeResult, WikiError> {
    optimize(
        user,
        "restore",
        &[
            "--operation",
            operation,
            "--confirm-optimize-restore",
            "yes",
        ],
    )
}

/// A user root with the catalog project `shopfront` and one global fact that names no
/// catalog alias, so no plan finding suggests moving it.
fn shop_and_global_fact(fact: &str, key: &str) -> (TempDir, TempDir, PathBuf, CanonicalClaim) {
    let user = user_with_wiki();
    let parent = temp_root();
    let shop = project(
        user.path(),
        parent.path(),
        "shopfront",
        "Shopfront ships on Mondays.",
    );
    run_remember(&statement(user.path(), fact, key, "ops/deploy", &[])).expect("global fact");
    let original = active(user.path(), key).remove(0);
    (user, parent, shop, original)
}

/// Review a rehome of `claim` to `shopfront` and adopt it; returns the adopt data.
fn rehome_to_shop(user: &Path, claim: &CanonicalClaim) -> Value {
    let planned = plan(user);
    let digest = planned["plan_digest"].as_str().expect("digest");
    let file = review(
        user,
        digest,
        &json!([{"action": "rehome", "claim_ids": [claim.claim_id], "scope": "project", "project": "shopfront"}]),
    );
    let applied = apply(user, digest, &file)
        .expect("apply")
        .data
        .expect("data");
    let adopted = adopt(user, applied["draft"]["draft_id"].as_str().expect("draft"));
    assert_eq!(adopted.status, "success", "{:?}", adopted.data);
    adopted.data.expect("data")
}

#[test]
fn a_fact_outside_the_plan_moves_to_a_named_project_by_meaning() {
    let (user, _parent, shop, original) =
        shop_and_global_fact("Deploys run at nine at night.", "deploy-time");
    let root = user.path();
    let planned = plan(root);
    assert!(
        !planned["plan"]["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .any(|finding| finding["claim_keys"] == json!(["deploy-time"])),
        "no finding names the fact: {planned}"
    );
    rehome_to_shop(root, &original);
    let moved = active(root, "deploy-time");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].collection_id, project_collection_id(root, &shop));
    assert_eq!(moved[0].normalized_fact, original.normalized_fact);
}

#[test]
fn a_rehome_adopt_is_undone_by_restore_to_the_exact_bytes() {
    let (user, _parent, _shop, original) =
        shop_and_global_fact("Deploys run at nine at night.", "deploy-time");
    let root = user.path();
    let before = claim_files(root);
    let adopted = rehome_to_shop(root, &original);
    let operation = adopted["operation_id"].as_str().expect("operation");
    assert_eq!(adopted["rehome"]["operation_id"], operation);
    assert!(adopted["restore"]
        .as_str()
        .expect("restore")
        .contains(operation));
    assert_ne!(claim_files(root), before);
    let restored = restore(root, operation).expect("restore");
    assert_eq!(restored.status, "success", "{:?}", restored.data);
    assert_eq!(claim_files(root), before, "claim files are byte-identical");
    assert_eq!(active(root, "deploy-time"), vec![original]);
    let store = RagStore::open(root).expect("store");
    store.validate_current().expect("derived index is current");
    assert!(restore(root, operation).is_err(), "a record restores once");
}

#[test]
fn a_tampered_rehome_record_restores_nothing() {
    let (user, _parent, _shop, original) =
        shop_and_global_fact("Deploys run at nine at night.", "deploy-time");
    let root = user.path();
    let adopted = rehome_to_shop(root, &original);
    let operation = adopted["operation_id"].as_str().expect("operation");
    let path = root
        .join(".hive/backups/knowledge-optimize")
        .join(format!("{operation}.json"));
    let mut record: Value =
        serde_json::from_slice(&fs::read(&path).expect("record")).expect("json");
    record["created"][0]["normalized_fact"] = json!("Something else entirely.");
    fs::write(&path, serde_json::to_vec(&record).expect("bytes")).expect("tamper");
    let after = claim_files(root);
    let Err(error) = restore(root, operation) else {
        panic!("a tampered record was restored");
    };
    let error = error.to_string();
    assert!(error.contains("nothing was written"), "{error}");
    assert_eq!(claim_files(root), after);
}

#[test]
fn an_unknown_retired_or_scanned_claim_is_not_rehomed() {
    let (user, _parent, _shop, original) =
        shop_and_global_fact("Deploys run at nine at night.", "deploy-time");
    let root = user.path();
    run_remember(&statement(
        root,
        "Deploys run at ten at night.",
        "deploy-time",
        "ops/deploy",
        &[],
    ))
    .expect("replacement");
    let planned = plan(root);
    let digest = planned["plan_digest"].as_str().expect("digest");
    for id in ["0123456789abcdef", original.claim_id.as_str()] {
        let file = review(
            root,
            digest,
            &json!([{"action": "rehome", "claim_ids": [id], "scope": "project", "project": "shopfront"}]),
        );
        let Err(error) = apply(root, digest, &file) else {
            panic!("{id} was rehomed");
        };
        let error = error.to_string();
        assert!(error.contains("is not active"), "{error}");
    }
    assert!(!root.join(".hive/state/knowledge-optimize/drafts").exists());
    let mut scanned = active(root, "deploy-time").remove(0);
    scanned.scan_metadata = Some(
        serde_json::from_value(json!({"review_id": "r1", "evidence": [],
            "review_status": "agent-reviewed", "global_promotion_candidate": false,
            "promotion_status": "not-candidate"}))
        .expect("scan metadata"),
    );
    let error = super::super::optimize_rehome::destination(
        root,
        &scanned,
        Some("project"),
        Some("shopfront"),
        None,
    )
    .expect_err("scanned")
    .to_string();
    assert!(error.contains("reviewed scan"), "{error}");
}

fn kept_here_ids(user: &Path, ids: &[&str]) {
    let ids = ids.iter().map(|id| (*id).to_owned()).collect();
    RagStore::open(user)
        .expect("store")
        .set_keep_here(&ids, true)
        .expect("mark");
}

#[test]
fn a_moved_claim_keeps_its_mark() {
    let (user, _parent, _shop, original) =
        shop_and_global_fact("Deploys run at nine at night.", "deploy-time");
    let root = user.path();
    kept_here_ids(root, &[&original.claim_id]);
    let marked = active(root, "deploy-time").remove(0);
    rehome_to_shop(root, &marked);
    let moved = active(root, "deploy-time").remove(0);
    assert_ne!(moved.claim_id, marked.claim_id);
    assert!(hive_wiki::rag::is_kept_here(&moved));
}

/// A merge retires every duplicate but one, so the survivor inherits the mark, and undoing the
/// merge never removes it (OV170-428).
#[test]
fn a_merged_duplicate_keeps_its_mark() {
    let user = user_with_wiki();
    let root = user.path();
    for key in ["editor-one", "editor-two"] {
        run_remember(&statement(
            root,
            "The user prefers a dark editor.",
            key,
            "tools/editor",
            &[],
        ))
        .expect("fact");
    }
    let planned = plan(root);
    let finding = planned["plan"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .find(|finding| finding["kind"] == "exact-duplicate")
        .expect("duplicate finding")
        .clone();
    let survivor = finding["claim_ids"][0].as_str().expect("kept").to_owned();
    let retired = finding["claim_ids"][1]
        .as_str()
        .expect("retired")
        .to_owned();
    kept_here_ids(root, &[&retired]);
    let planned = plan(root);
    let digest = planned["plan_digest"].as_str().expect("digest");
    let file = review(
        root,
        digest,
        &json!([{"action": "merge", "claim_ids": [retired], "keep": survivor, "reason": "same text"}]),
    );
    let drafted = apply(root, digest, &file)
        .expect("apply")
        .data
        .expect("data");
    let draft = drafted["draft"]["draft_id"].as_str().expect("draft");
    let applied = adopt(root, draft).data.expect("data");
    let marked = |id: &str| {
        let claims = RagStore::open(root)
            .expect("store")
            .load_canonical_snapshot(1)
            .expect("snapshot")
            .claims;
        let claim = claims.iter().find(|claim| claim.claim_id == id);
        hive_wiki::rag::is_kept_here(claim.expect("claim"))
    };
    assert!(marked(&survivor), "{applied}");
    let operation = applied["operation_id"].as_str().expect("operation");
    restore(root, operation).expect("restore");
    assert!(marked(&survivor) && marked(&retired));
}
