//! One list of every Hive state path and what Hive may do with it (OV170-088, upgrade
//! contract U4).
//!
//! User data is what a person cannot get back: knowledge, setup answers, project files and
//! records that let Hive undo its own edits. Hive never discards it automatically. Derived
//! state is what Hive can rebuild: progress records, journals, locks, indexes, caches,
//! previews and runtime state. When such a file is unreadable, has another schema, or its
//! fingerprint or binding no longer matches, Hive copies it to `~/hive-backups/`, moves it to
//! `~/.hive/quarantine/` and continues instead of stopping.
//!
//! Every path constant under `.hive/` in the product code must match an entry here.
//! `scripts/check-state-registry.py` fails the conformance tests when one does not.

/// Whether Hive may set a file aside on its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateClass {
    /// Never discarded automatically. A mismatch stops only this item.
    UserData,
    /// Rebuildable. A mismatch is backed up, quarantined and rebuilt.
    Derived,
}

/// What Hive does after a derived file is quarantined.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rebuild {
    /// User data: nothing is rebuilt because nothing is discarded.
    Keep,
    /// Recomputed from user data or the installed product.
    Recompute,
    /// Starts empty, as on a fresh install.
    StartEmpty,
}

/// One registered path. A `path` that ends with `/` covers everything below it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StateEntry {
    /// Path relative to the user root or project root, with `/` separators.
    pub path: &'static str,
    /// User data or derived state.
    pub class: StateClass,
    /// What happens after quarantine.
    pub rebuild: Rebuild,
    /// The name reports use for this file.
    pub report_name: &'static str,
}

const fn user(path: &'static str, report_name: &'static str) -> StateEntry {
    StateEntry {
        path,
        class: StateClass::UserData,
        rebuild: Rebuild::Keep,
        report_name,
    }
}

const fn derived(path: &'static str, rebuild: Rebuild, report_name: &'static str) -> StateEntry {
    StateEntry {
        path,
        class: StateClass::Derived,
        rebuild,
        report_name,
    }
}

use Rebuild::{Recompute, StartEmpty};

/// Every Hive state path. The longest matching entry decides.
pub const STATE_REGISTRY: &[StateEntry] = &[
    // User data.
    user(".hive/knowledge/", "knowledge"),
    user(".hive/config/user-setup.yml", "user settings"),
    user(".hive/config/user-feature-answers.yml", "feature answers"),
    user(".hive/config/user-preferences.json", "user preferences"),
    user(".hive/config/projects.yml", "project registry"),
    user(".hive/config/collections.yml", "knowledge collections"),
    user(
        ".hive/config/folder-workspaces.toml",
        "folder workspace choices",
    ),
    user(".hive/config/custom-subagents/", "custom agents"),
    user(
        ".hive/config/graphify-code-consent.json",
        "code graph consent",
    ),
    user(".hive/config/rag-trust.json", "retrieval trust"),
    user(".hive/config/rule-coexistence.json", "rule coexistence"),
    user(".hive/config/skill-providers.json", "Skill providers"),
    user(".hive/config/harness.toml", "project harness"),
    user(
        ".hive/config/capability-resolution.yml",
        "capability choices",
    ),
    user(".hive/config/project-overrides.json", "project overrides"),
    user(".hive/roster.toml", "roster"),
    user(".hive/team/", "team roles"),
    user(".hive/runs/", "run records"),
    user(".hive/setup-answers.yml", "project setup answers"),
    user(".hive/project.toml", "project settings"),
    user(".hive/backups/", "backups"),
    user(".hive/state/host-settings.json", "host settings record"),
    user(".hive/state/host-memory.json", "host memory record"),
    user(
        ".hive/state/claude-browser-deny.json",
        "Claude browser record",
    ),
    user(".hive/state/claude-memory-off.json", "Claude memory record"),
    user(
        ".hive/state/claude-statusline.json",
        "Claude status line record",
    ),
    user(".hive/state/knowledge-optimize/", "knowledge review drafts"),
    // Derived and temporary state.
    derived(".hive/config/setup-progress/", StartEmpty, "setup progress"),
    derived(
        ".hive/config/user-setup-progress.yml",
        StartEmpty,
        "old setup progress",
    ),
    derived(
        ".hive/config/user-setup-review.yml",
        Recompute,
        "old setup review",
    ),
    derived(".hive/config/update-state.json", StartEmpty, "update state"),
    derived(
        ".hive/config/user-active-skills.yml",
        Recompute,
        "active Skill list",
    ),
    derived(
        ".hive/config/setup-apply.lock",
        StartEmpty,
        "setup apply lock",
    ),
    derived(
        ".hive/config/project-base.json",
        Recompute,
        "project base record",
    ),
    derived(".hive/project.lock", Recompute, "project lock"),
    derived(".hive/state/", StartEmpty, "Hive counters"),
    derived(".hive/runtime/", StartEmpty, "runtime state"),
    derived(".hive/index/", Recompute, "knowledge index"),
    derived(".hive/install/", Recompute, "install record"),
    derived(
        ".hive/install-transactions/",
        StartEmpty,
        "install transaction",
    ),
    derived(".hive/marketplaces/", Recompute, "plugin copy"),
    derived(".hive/plugins/", Recompute, "plugin copy"),
    derived(".hive/mediation/", StartEmpty, "coordination state"),
    derived(".hive/loops/", StartEmpty, "loop state"),
    derived(".hive/history/", StartEmpty, "lifecycle history"),
    derived(".hive/portable/", Recompute, "portable export"),
    derived(".hive/language-packs/", Recompute, "language pack"),
    derived(".hive/hooks/", Recompute, "hook copy"),
    derived(".hive/guides/", Recompute, "guide copy"),
    derived(".hive/maintenance/", StartEmpty, "maintenance state"),
    derived(".hive/quarantine/", StartEmpty, "quarantined state"),
];

/// The entry that decides `relative` (with `/` or `\` separators), if any.
#[must_use]
pub fn classify(relative: &str) -> Option<&'static StateEntry> {
    let relative = relative.replace('\\', "/");
    STATE_REGISTRY
        .iter()
        .filter(|entry| {
            relative == entry.path
                || (entry.path.ends_with('/') && relative.starts_with(entry.path))
                || relative.as_str() == entry.path.trim_end_matches('/')
        })
        .max_by_key(|entry| entry.path.len())
}

/// True only for registered derived state, which Hive may quarantine.
#[must_use]
pub fn may_quarantine(relative: &str) -> bool {
    classify(relative).is_some_and(|entry| entry.class == StateClass::Derived)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_entry_decides_and_user_data_is_never_quarantined() {
        assert!(may_quarantine(".hive/config/setup-progress/user.yml"));
        assert!(may_quarantine(".hive\\config\\setup-progress\\user.yml"));
        assert!(!may_quarantine(".hive/config/user-setup.yml"));
        assert!(!may_quarantine(".hive/knowledge/Claims/a.md"));
        assert!(!may_quarantine(".hive/state/host-settings.json"));
        assert!(may_quarantine(".hive/state/rule-reminder-counts.json"));
        assert!(classify(".hive/unregistered.json").is_none());
        assert_eq!(
            classify(".hive/runtime").map(|entry| entry.class),
            Some(StateClass::Derived)
        );
    }

    #[test]
    fn every_entry_is_unique_and_relative() {
        let mut seen = std::collections::BTreeSet::new();
        for entry in STATE_REGISTRY {
            assert!(entry.path.starts_with(".hive/"), "{}", entry.path);
            assert!(!entry.path.contains(".."), "{}", entry.path);
            assert!(seen.insert(entry.path), "duplicate {}", entry.path);
            assert_eq!(
                entry.class == StateClass::UserData,
                entry.rebuild == Rebuild::Keep,
                "{}",
                entry.path
            );
        }
    }
}
