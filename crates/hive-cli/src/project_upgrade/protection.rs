//! Per-path protection classes and the one automatic-apply gate (OV170-037).
//!
//! `project sync` and `project upgrade --apply` both ask [`UpgradePlan::auto_applicable`].
//! A plan that changes a file holding the user's answers or consents is never applied without
//! the person approving that exact plan; overlapping user edits always need review.
use super::{PathReport, UpgradePlan};
use serde::Serialize;
use std::collections::BTreeMap;

/// How freely Hive may change one project path.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Protection {
    /// Rendered Hive guidance and Skills; three-way merged with local edits.
    HiveManaged,
    /// Hive's own settings and ledgers.
    HiveManagedConfig,
    /// Rendered from the user's setup answers; a change alters what the user answered.
    UserAnswerProtected,
    /// Records an explicit user approval; a change alters what the user consented to.
    UserConsentProtected,
}

impl Protection {
    pub(crate) const fn needs_approval(self) -> bool {
        matches!(self, Self::UserAnswerProtected | Self::UserConsentProtected)
    }
}

/// Paths whose content is the user's own answer or consent.
const PROTECTED: &[(&str, Protection)] = &[
    (".hive/setup-answers.yml", Protection::UserAnswerProtected),
    (
        ".hive/config/role-seeds.yml",
        Protection::UserAnswerProtected,
    ),
    (
        ".hive/config/knowledge-scope.yml",
        Protection::UserAnswerProtected,
    ),
    (
        ".hive/config/approved-skills.yml",
        Protection::UserConsentProtected,
    ),
    (
        ".hive/config/approved-hooks.yml",
        Protection::UserConsentProtected,
    ),
];

const ANSWERS_PATH: &str = ".hive/setup-answers.yml";

/// Setup-answer keys that each declared migration in `normalized_fields` rewrites.
fn migrated_answer_keys(normalized: &[String]) -> Vec<&'static str> {
    let mut keys = Vec::new();
    for field in normalized {
        if field == "project_profile" {
            keys.push("project_profile");
        } else if field.starts_with("project_kind:") {
            keys.extend(["project_kind", "preference_decisions"]);
        } else if field == "project_skill_policy_version" || field == "selected_project_skills" {
            keys.push("skills");
        }
    }
    keys
}

/// The protection class of one project-relative path.
pub(crate) fn protection_for(path: &str) -> Protection {
    if let Some((_, class)) = PROTECTED.iter().find(|(protected, _)| *protected == path) {
        return *class;
    }
    if path.starts_with(".hive/config/") || path.starts_with(".hive/project.") {
        Protection::HiveManagedConfig
    } else {
        Protection::HiveManaged
    }
}

/// Why a plan cannot be applied without review.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewNeeds {
    /// Changed paths that hold the user's answers or consents.
    pub(crate) protected: Vec<String>,
    /// Paths where incoming changes overlap local edits and would be omitted.
    pub(crate) overlapping: Vec<String>,
}

impl ReviewNeeds {
    pub(crate) fn is_empty(&self) -> bool {
        self.protected.is_empty() && self.overlapping.is_empty()
    }
}

/// A file this Hive retired has no incoming change that an edit could overlap (OV170-408).
fn overlapping(reports: &[PathReport]) -> Vec<String> {
    reports
        .iter()
        .filter(|report| report.omitted_incoming_hunks > 0 && report.incoming_digest.is_some())
        .map(|report| report.path.clone())
        .collect()
}

impl UpgradePlan {
    /// Protection class of every path this plan changes.
    pub(crate) fn protection(&self) -> BTreeMap<String, Protection> {
        self.changed_paths
            .iter()
            .map(|path| (path.clone(), protection_for(path)))
            .collect()
    }

    /// Whether the change to one protected path alters what the user answered or approved.
    ///
    /// `.hive/setup-answers.yml` is rewritten by Hive's own versioned migrations. A change that
    /// keeps every existing value, only adds keys a newer schema defines, or touches only the keys
    /// a declared migration in `normalized_fields` owns, is not a new answer; changing or removing
    /// any other existing answer needs approval.
    fn changes_user_content(&self, path: &str) -> bool {
        if path != ANSWERS_PATH {
            return true;
        }
        let parse = |bytes: Option<&[u8]>| {
            bytes.and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Mapping>(bytes).ok())
        };
        let before = parse(
            self.expected_before
                .get(path)
                .and_then(|expected| expected.bytes.as_deref()),
        );
        let after = parse(self.final_files.get(path).and_then(Option::as_deref));
        let (Some(before), Some(after)) = (before, after) else {
            return true;
        };
        let migrated = migrated_answer_keys(&self.normalized_fields);
        // A key the older file did not have is a schema addition with its default value.
        before.iter().any(|(key, value)| {
            after.get(key) != Some(value)
                && !key.as_str().is_some_and(|key| migrated.contains(&key))
        })
    }

    /// Everything that keeps this plan from applying on its own.
    pub(crate) fn review_needs(&self) -> ReviewNeeds {
        ReviewNeeds {
            protected: self
                .protection()
                .into_iter()
                .filter(|(path, class)| class.needs_approval() && self.changes_user_content(path))
                .map(|(path, _)| path)
                .collect(),
            overlapping: overlapping(&self.reports),
        }
    }

    /// The single gate for automatic application: nothing protected changes and no local edit
    /// overlaps an incoming change.
    pub(crate) fn auto_applicable(&self) -> bool {
        self.review_needs().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_and_answers_are_protected_and_guidance_is_not() {
        assert_eq!(
            protection_for(".hive/config/approved-skills.yml"),
            Protection::UserConsentProtected
        );
        assert_eq!(
            protection_for(".hive/config/approved-hooks.yml"),
            Protection::UserConsentProtected
        );
        assert_eq!(
            protection_for(".hive/setup-answers.yml"),
            Protection::UserAnswerProtected
        );
        assert_eq!(
            protection_for(".hive/config/knowledge-scope.yml"),
            Protection::UserAnswerProtected
        );
        assert_eq!(
            protection_for(".hive/config/project-base.json"),
            Protection::HiveManagedConfig
        );
        assert_eq!(protection_for("AGENTS.md"), Protection::HiveManaged);
        assert!(!Protection::HiveManagedConfig.needs_approval());
        assert!(Protection::UserConsentProtected.needs_approval());
    }
}
