//! `hive knowledge optimize plan`: read-only knowledge optimization report (OV170-076 S8).
//! `apply`, `adopt` and `restore` live in `optimize_apply` (S9).

use super::{
    optional, parse_options, require_shared_wiki_enabled, required, sha256_digest, success,
    KnowledgeResult, Path, PathBuf, RagStore, WikiError,
};
use hive_wiki::optimize::{normalize_documents, optimize_plan, OptimizePlan, PlanContext};
use hive_wiki::rag::CanonicalClaim;
use serde_json::Value;

/// Most files walked in the target folder for path and document checks.
const MAX_TARGET_FILES: usize = 20_000;
/// Days without a retrieval after which a claim is a reconfirmation candidate (S11).
const UNUSED_DAYS: i64 = 90;
/// Most document bytes read for the "can be read again" check.
const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const SKIPPED_DIRECTORIES: &[&str] = &[".git", "target", "node_modules", ".hive"];

/// The plan as the digest sees it: without the usage-dependent `unused` findings (S11). Every
/// retrieval updates the usage log, so a lookup between `plan` and `apply` (an agent's own
/// lookup, or the prompt hook on the user's answer) must not make the plan look changed.
/// `groups` (S12) are derived from the findings and leave too.
fn stable_plan(mut value: Value) -> Value {
    if let Some(findings) = value.get_mut("findings").and_then(Value::as_array_mut) {
        findings.retain(|finding| finding["kind"] != "unused");
    }
    if let Some(counts) = value.get_mut("counts").and_then(Value::as_object_mut) {
        counts.remove("unused");
    }
    if let Some(plan) = value.as_object_mut() {
        plan.remove("groups");
    }
    value
}

pub(super) fn run_optimize(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    match arguments.first().map(String::as_str) {
        Some("plan") => plan(&arguments[1..]),
        Some("apply") => super::optimize_apply::apply(&arguments[1..]),
        Some("adopt") => super::optimize_apply::adopt(&arguments[1..]),
        Some("restore") => super::optimize_apply::restore(&arguments[1..]),
        Some("schedule") => super::schedule::run(&arguments[1..]),
        Some("recheck") => super::optimize_apply::recheck(&arguments[1..]),
        _ => Err(WikiError::InvalidInput(
            "knowledge optimize requires plan, apply, adopt, recheck, restore or schedule"
                .to_owned(),
        )),
    }
}

/// The target's Markdown documents, normalized, up to the byte limit; and whether it was cut.
fn read_documents(target: &Path) -> (String, bool) {
    let mut documents = String::new();
    let mut stack = vec![PathBuf::new()];
    let mut seen = 0_usize;
    while let Some(relative) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(target.join(&relative)) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            seen += 1;
            if seen > MAX_TARGET_FILES || documents.len() >= MAX_DOCUMENT_BYTES {
                return (documents, true);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                stack.push(relative.join(&name));
            } else if kind.is_file() && name.to_ascii_lowercase().ends_with(".md") {
                if let Ok(text) = std::fs::read_to_string(entry.path()) {
                    documents.push_str(&normalize_documents(&text));
                }
            }
        }
    }
    (documents, false)
}

fn empty_plan(as_of: &str) -> KnowledgeResult {
    let plan = optimize_plan(
        &[],
        &PlanContext {
            as_of: as_of.to_owned(),
            ..PlanContext::default()
        },
    );
    success(
        "PlanKnowledgeOptimization",
        "hive.knowledge-optimize-planned",
        "knowledge store is not initialized yet; nothing to plan and nothing was changed",
        Vec::new(),
        ".hive/knowledge",
        &sha256_digest(as_of.as_bytes()),
        serde_json::json!({"plan": plan, "changed": false, "initialized": false}),
    )
}

fn read_lines(
    path: &Path,
    shown: &str,
    origin: &hive_wiki::rule_check::RuleOrigin,
) -> Vec<hive_wiki::rule_check::RuleLine> {
    std::fs::read_to_string(path).map_or_else(
        |_| Vec::new(),
        |text| hive_wiki::rule_check::rule_lines(shown, &text, origin),
    )
}

/// Rule lines of the target's instruction files: always-read entry files and references.
fn instruction_lines(target: &Path) -> Vec<hive_wiki::rule_check::RuleLine> {
    use hive_wiki::rule_check::RuleOrigin;
    let mut lines = Vec::new();
    for name in ["AGENTS.md", "CLAUDE.md", "GEMINI.md"] {
        lines.extend(read_lines(
            &target.join(name),
            name,
            &RuleOrigin::AlwaysRead,
        ));
    }
    let mut stack = vec![
        PathBuf::from(".agents/directives"),
        PathBuf::from(".agents/skills"),
    ];
    while let Some(relative) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(target.join(&relative)) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let child = relative.join(entry.file_name());
            let shown = child.to_string_lossy().replace('\\', "/");
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(child),
                Ok(kind) if kind.is_file() && shown.to_ascii_lowercase().ends_with(".md") => {
                    lines.extend(read_lines(&entry.path(), &shown, &RuleOrigin::Reference));
                }
                _ => {}
            }
        }
    }
    lines.sort_by(|left, right| left.path.cmp(&right.path).then(left.line.cmp(&right.line)));
    lines
}

/// Rule lines of a host memory folder, read only on request; findings name file and line only.
fn memory_lines(folder: &Path) -> Vec<hive_wiki::rule_check::RuleLine> {
    use hive_wiki::rule_check::RuleOrigin;
    let mut lines = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return lines;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(".md")
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            lines.extend(read_lines(
                &entry.path(),
                &format!("memory/{name}"),
                &RuleOrigin::HostMemory,
            ));
        }
    }
    lines.sort_by(|left, right| left.path.cmp(&right.path).then(left.line.cmp(&right.line)));
    lines
}

/// Options of `plan`; `apply` takes the same ones so it can recompute the identical plan.
pub(super) const PLAN_OPTIONS: &[&str] = &[
    "--user-root",
    "--target",
    "--as-of",
    "--rules",
    "--host-memory",
    "--current-version",
];

/// A computed plan and what `apply` needs from the same read.
pub(super) struct Computed {
    pub(super) plan: OptimizePlan,
    pub(super) digest: String,
    pub(super) claims: Vec<CanonicalClaim>,
    /// `None` when the knowledge store is not initialized.
    pub(super) store: Option<RagStore>,
    pub(super) user_root: PathBuf,
    /// Collection of the `--target` folder, when it is a registered project (rehome default).
    pub(super) target_collection: Option<String>,
}

fn plan(arguments: &[String]) -> Result<KnowledgeResult, WikiError> {
    let options = parse_options(arguments, PLAN_OPTIONS)?;
    let computed = compute(&options)?;
    if computed.store.is_none() && optional(&options, "--rules") != Some("yes") {
        return Ok(empty_plan(&computed.plan.as_of));
    }
    let Computed { plan, digest, .. } = computed;
    Ok(success(
        "PlanKnowledgeOptimization",
        "hive.knowledge-optimize-planned",
        "read-only knowledge optimization plan; nothing was changed",
        Vec::new(),
        ".hive/knowledge",
        &digest,
        serde_json::json!({"plan": plan, "plan_digest": digest, "changed": false}),
    ))
}

/// Compute the plan for parsed options. Read-only: an uninitialized store stays uninitialized.
#[allow(clippy::too_many_lines)]
pub(super) fn compute(options: &[(&str, &str)]) -> Result<Computed, WikiError> {
    let options = options.to_vec();
    let rules = match optional(&options, "--rules") {
        None | Some("no") => false,
        Some("yes") => true,
        Some(_) => {
            return Err(WikiError::InvalidInput(
                "--rules takes yes or no".to_owned(),
            ))
        }
    };
    if optional(&options, "--host-memory").is_some() && !rules {
        return Err(WikiError::InvalidInput(
            "--host-memory is read only together with --rules yes".to_owned(),
        ));
    }
    if optional(&options, "--current-version").is_some() && !rules {
        return Err(WikiError::InvalidInput(
            "--current-version is used only together with --rules yes".to_owned(),
        ));
    }
    let user_root = PathBuf::from(required(&options, "--user-root")?);
    require_shared_wiki_enabled(&user_root)?;
    let as_of = match optional(&options, "--as-of") {
        Some(day) if day.len() == 10 && day.as_bytes()[4] == b'-' && day.as_bytes()[7] == b'-' => {
            day.to_owned()
        }
        Some(_) => {
            return Err(WikiError::InvalidInput(
                "--as-of takes a date such as 2026-12-31".to_owned(),
            ))
        }
        None => super::lifetime::today(),
    };
    let store = RagStore::open(&user_root)?;
    // Read-only: an uninitialized store is never initialized. Without knowledge only the
    // rule check of instruction files can report anything.
    let registry = store.load_registry().ok();
    if registry.is_none() && !rules {
        return Ok(Computed {
            plan: optimize_plan(
                &[],
                &PlanContext {
                    as_of: as_of.clone(),
                    ..PlanContext::default()
                },
            ),
            digest: sha256_digest(as_of.as_bytes()),
            claims: Vec::new(),
            store: None,
            user_root,
            target_collection: None,
        });
    }
    let claims = match &registry {
        Some(_) => store.load_canonical_snapshot(1)?.claims,
        None => Vec::new(),
    };
    let target = optional(&options, "--target").map(PathBuf::from);
    let target_collection =
        target
            .as_ref()
            .zip(registry.as_ref())
            .and_then(|(target, registry)| {
                super::derive_optional_current_collection_authority(registry, target)
                    .ok()
                    .and_then(|(_, collection)| collection)
            });
    let (documents_text, documents_truncated) = target.as_ref().map_or((None, false), |target| {
        let (text, truncated) = read_documents(target);
        (Some(text), truncated)
    });
    let mut context = PlanContext {
        cutoff: super::lifetime::day_before(&as_of),
        as_of,
        target,
        target_collection,
        documents_truncated,
        hive_commands: crate::cli_help::COMMANDS
            .iter()
            .map(|command| command.name.to_owned())
            .collect(),
        documents_text,
        // Cross-project PR-C: rehome proposals and project rot links read the catalog.
        catalog: crate::project_catalog::plan_catalog(&user_root),
        ..PlanContext::default()
    };
    // OV170-076 S11: claims not retrieved for UNUSED_DAYS are reconfirmation candidates.
    if let Some(log) = super::usage_log::load(&user_root) {
        context.unused_before = super::lifetime::days_from_civil(&context.as_of)
            .map(|day| hive_core::workspace::civil_date(day - UNUSED_DAYS));
        context.usage_started = Some(log.started);
        context.last_used = log
            .claims
            .into_iter()
            .map(|(id, entry)| (id, entry.last))
            .collect();
    }
    let mut plan = optimize_plan(&claims, &context);
    if rules {
        // OV170-076 S15: instruction files of the target, and host memory only when named.
        let mut lines = optional(&options, "--target")
            .map_or_else(Vec::new, |target| instruction_lines(Path::new(target)));
        if let Some(memory) = optional(&options, "--host-memory") {
            lines.extend(memory_lines(Path::new(memory)));
        }
        // PR-C rule rot: the target's files meet its own project's rules and global or shared
        // ones, never another project's private rules.
        let owner = optional(&options, "--target").map(|_| {
            context
                .target_collection
                .as_deref()
                .unwrap_or(hive_wiki::collection::USER_ROOT_COLLECTION_ID)
        });
        let mut rule_findings = hive_wiki::rule_check::rule_findings_for(
            &claims,
            &lines,
            optional(&options, "--current-version"),
            owner,
        );
        hive_wiki::optimize::annotate_projects(&mut rule_findings, &claims, &context.catalog);
        plan.findings.extend(rule_findings);
        plan.findings.sort_by(|left, right| {
            left.grade
                .cmp(&right.grade)
                .then_with(|| left.kind.cmp(&right.kind))
                .then_with(|| left.claim_ids.cmp(&right.claim_ids))
                .then_with(|| left.locations.cmp(&right.locations))
        });
        plan.counts.clear();
        for finding in &plan.findings {
            *plan.counts.entry(finding.kind.clone()).or_insert(0) += 1;
        }
        plan.groups = hive_wiki::optimize::review_groups(&plan.findings);
    }
    let value = serde_json::to_value(&plan).map_err(|error| WikiError::Io(error.to_string()))?;
    let digest = sha256_digest(stable_plan(value).to_string().as_bytes());
    Ok(Computed {
        plan,
        digest,
        claims,
        store: registry.map(|_| store),
        user_root,
        target_collection: context.target_collection.clone(),
    })
}
