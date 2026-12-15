//! Global facts that name a registered project (OV170-106).
//!
//! A project's rules belong to that project. Hive spots a project rule stored globally by one
//! general signal, shared with the optimization plan's `rehome` finding: the fact names a catalog
//! project by its name, alias or folder name ([`hive_wiki::optimize::mentioned_projects`]). No
//! keyword list is involved; a project known under another name gets it with
//! `hive project register --alias`. `remember` holds such a global fact back and `lint` warns
//! about the ones already stored.

use super::{LintIssue, LintSeverity, Path, RagStore};
use hive_wiki::optimize::CatalogProject;

/// Lint code of a stored global fact that names a registered project.
pub(super) const LINT_CODE: &str = "global-fact-names-project";

/// The catalog projects to compare global facts against; empty when the catalog is not ready
/// or cannot be read, so the check never stops anything for a reason of its own.
pub(super) fn catalog_projects(user_root: &Path) -> Vec<CatalogProject> {
    if !crate::project_catalog::catalog_ready(user_root) {
        return Vec::new();
    }
    RagStore::open(user_root)
        .and_then(|store| store.load_registry())
        .map_or_else(
            |_| Vec::new(),
            |registry| crate::project_catalog::prompt_projects(&registry),
        )
}

/// Shown names of the catalog projects a fact mentions, in catalog order.
pub(super) fn named_projects(fact: &str, projects: &[CatalogProject]) -> Vec<String> {
    hive_wiki::optimize::mentioned_projects(fact, projects)
        .into_iter()
        .map(|(project, _)| project.name.clone())
        .collect()
}

/// One warning per live global fact that names a registered project.
pub(super) fn lint_warnings(user_root: &Path) -> Vec<LintIssue> {
    let projects = catalog_projects(user_root);
    if projects.is_empty() {
        return Vec::new();
    }
    let Ok(snapshot) = RagStore::open(user_root).and_then(|store| store.load_canonical_snapshot(1))
    else {
        return Vec::new();
    };
    warnings_for(&snapshot.claims, &projects)
}

fn warnings_for(
    claims: &[hive_wiki::rag::CanonicalClaim],
    projects: &[CatalogProject],
) -> Vec<LintIssue> {
    claims
        .iter()
        .filter(|claim| {
            claim.collection_id == hive_wiki::collection::USER_ROOT_COLLECTION_ID
                && !hive_wiki::rag::is_retired(claim)
                && !super::lifetime::ended(claim)
        })
        .filter_map(|claim| {
            let named = named_projects(&claim.normalized_fact, projects);
            (!named.is_empty()).then(|| LintIssue {
                code: LINT_CODE.to_owned(),
                severity: LintSeverity::Warning,
                locator: claim.locator.clone(),
                message: format!(
                    "global fact `{}` names project {}; a project's rules belong to that project: move it with a `hive knowledge optimize` rehome decision, or keep it global if it is a rule for every project",
                    claim.claim_key,
                    named
                        .iter()
                        .map(|name| format!("`{name}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{named_projects, warnings_for, LINT_CODE};
    use hive_wiki::optimize::CatalogProject;

    fn project(name: &str, aliases: &[&str]) -> CatalogProject {
        let mut names = aliases
            .iter()
            .map(|alias| (*alias).to_owned())
            .collect::<Vec<_>>();
        names.push(name.to_owned());
        CatalogProject {
            collection_id: format!("collection-{name}"),
            name: name.to_owned(),
            names,
            folder_missing: false,
            missing_sources: Vec::new(),
        }
    }

    fn claim(key: &str, collection: &str, fact: &str) -> hive_wiki::rag::CanonicalClaim {
        serde_json::from_value(serde_json::json!({
            "claim_id": format!("claim-{key}"), "claim_key": key, "collection_id": collection,
            "locator": format!(".hive/knowledge/Claims/{collection}/claim-{key}.md"),
            "kind": "convention", "status": "user-stated", "visibility": "shared",
            "normalized_fact": fact,
            "provenance": {"source_kind": "user-statement", "summary": "s", "locator": "l",
                "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"},
            "revision": 1, "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        }))
        .expect("claim")
    }

    #[test]
    fn a_fact_names_a_project_by_name_or_alias_only_as_a_whole_word() {
        let projects = vec![
            project("google-tasks-mcp", &["Google Tasks", "Witchform"]),
            project("PortareFolium", &[]),
        ];
        assert_eq!(
            named_projects("Google Tasks에서 취소된 작업은 삭제한다.", &projects),
            vec!["google-tasks-mcp"]
        );
        assert_eq!(
            named_projects("Witchform order QR codes must be official.", &projects),
            vec!["google-tasks-mcp"]
        );
        assert_eq!(
            named_projects("portarefolium 이력서 핵심 역량", &projects),
            vec!["PortareFolium"]
        );
        // A word that only contains a project name is not a mention.
        assert_eq!(
            named_projects("Google Taskschedule docs", &projects),
            Vec::<String>::new()
        );
        assert_eq!(
            named_projects("Prefer filled buttons.", &projects),
            Vec::<String>::new()
        );
    }

    #[test]
    fn only_live_global_facts_that_name_a_project_are_warned_about() {
        let projects = vec![project("krrpinfo", &[])];
        let mut claims = Vec::new();
        for (key, collection, fact) in [
            (
                "krrpinfo-vercel",
                "user-root",
                "krrpinfo keeps only the current Vercel deployment.",
            ),
            ("filled-buttons", "user-root", "Buttons are filled."),
            (
                "krrpinfo-local",
                "collection-krrpinfo",
                "krrpinfo uses NextAuth.",
            ),
        ] {
            claims.push(claim(key, collection, fact));
        }
        let warnings = warnings_for(&claims, &projects);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].code, LINT_CODE);
        assert!(warnings[0].message.contains("krrpinfo-vercel"));
        assert!(warnings[0].message.contains("`krrpinfo`"));
    }
}
