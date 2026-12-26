//! Update evidence is derived from saved settings and a read-only monitor inspection.
use crate::{
    user_setup::{self, SetupError, UserSetupConfig},
    ActionResult,
};
use hive_core::preferences::PreferenceScope;
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn baseline(root: &Path, config: Option<&UserSetupConfig>) -> Option<Value> {
    let config = config?;
    // A legacy comparison needs its original monitor choice. Unreadable state is unknown,
    // never proof that a setting was disabled by this update.
    let migrated = user_setup::migration::inspect(root, config).ok()?;
    serde_json::to_value(
        migrated
            .as_ref()
            .map_or(config, |preview| &preview.candidate),
    )
    .ok()
}

pub(super) fn incomplete(root: &Path, result: &mut ActionResult) {
    let data = result.data.get_or_insert_with(|| json!({}));
    data["steps"] = json!({"settings":"incomplete","harness":"unverified","monitor":"unverified"});
    data["effective_usage_policy"] = Value::Null;
    data["monitor_state"] = crate::usage_monitor::setup_status(root);
    // OV170-068: what the failed update did to bring a paused monitor back.
    data["monitor_restore"] = crate::usage_monitor::last_setup_restore(root);
    data["resume_command"] = json!(result.next_action);
}

/// A vendored upstream source is copied as one unit, so the compact update result names its
/// folder once instead of every file under `references/upstream/<source>/`.
fn compact_vendored_paths(paths: &mut Vec<String>) {
    let mut compacted = Vec::with_capacity(paths.len());
    for path in paths.drain(..) {
        let entry = match path.split_once("/references/upstream/") {
            Some((skill, rest)) => match rest.split_once('/') {
                Some((source, _)) => format!("{skill}/references/upstream/{source}/"),
                None => path,
            },
            None => path,
        };
        if !compacted.contains(&entry) {
            compacted.push(entry);
        }
    }
    *paths = compacted;
}

pub(super) fn complete(
    root: &Path,
    before: Option<&Value>,
    prior_version: Option<&str>,
    saved: &UserSetupConfig,
    result: &mut ActionResult,
) -> Result<(), SetupError> {
    compact_vendored_paths(&mut result.changed_paths);
    let current = serde_json::to_value(saved).map_err(|e| SetupError::Internal(e.to_string()))?;
    let keys = super::catalog()?
        .questions
        .into_iter()
        .filter(|q| q.scope == PreferenceScope::User && q.applicable(&current))
        .map(|q| q.key)
        .collect::<std::collections::BTreeSet<_>>();
    let changed = before.map(|before| {
        keys.iter()
            .filter(|key| before.pointer(key) != current.pointer(key))
            .cloned()
            .collect::<Vec<_>>()
    });
    let monitor = crate::usage_monitor::setup_status(root);
    let policy = saved.usage_monitor.policy.as_ref().map(|policy| json!({
        "scope":"user-defaults","schema_version":2,"monitor_enabled":policy.monitor_enabled,
        "warnings_enabled":policy.warnings_enabled,"threshold_remaining_percent":saved.usage_monitor.threshold_remaining_percent,
        "preflight":policy.effective_preflight(),"midway":policy.effective_midway(),
        "session_overrides_evaluated":false,"project_overrides_evaluated":false,"authorizes_dispatch":false
    }));
    let pending = user_setup::migration::pending_questions(saved);
    if !pending.is_empty() {
        // An update asks no preference question (OV170-089 3.3), so another one ends nothing.
        result.next_action = Some(crate::update_advice::answer_questions(
            root,
            saved.interface_language == user_setup::InterfaceLanguage::Ko,
        ));
    }
    let data = result.data.get_or_insert_with(|| json!({}));
    // Projection inventories already have changed_paths/evidence. Keep the compact update
    // contract and recovery facts without copying profile text or every generated file.
    if let Some(data) = data.as_object_mut() {
        data.retain(|key, _| {
            matches!(
                key.as_str(),
                "operation_id"
                    | "recovered"
                    | "remaining_applied"
                    | "monitor_review"
                    | "settings_draft_preserved"
                    | "monitor_transition"
                    | "monitor_activation"
                    | "unverified_hosts"
                    | "unverified_reasons"
            )
        });
    }
    data["pending_questions"] = json!(pending);
    data["settings_schema"] = json!(saved.schema_version);
    data["interface_language"] = json!(saved.interface_language);
    data["selected_hosts"] = json!(saved.selected_hosts);
    // OV170-165: only the usage monitor policy itself. Notification channels and an empty
    // project override table stay behind `settings_command`, so the machine result keeps
    // real room under its 8 KiB budget for the update notes that follow.
    let mut stored = json!(saved.usage_monitor);
    if let Some(stored) = stored.as_object_mut() {
        stored.retain(|key, value| match key.as_str() {
            "discord" | "popup_enabled" | "codexbar_fallback_enabled" => false,
            "project_overrides" => !value.as_object().is_some_and(serde_json::Map::is_empty),
            _ => true,
        });
    }
    data["stored_usage_policy"] = stored;
    data["model_calls"] = json!(0);
    data["steps"] = json!({"settings":"verified","harness":"verified",
        "monitor":if monitor["controller_state"] == "unverified"
            || data["monitor_activation"]["runtime_verification"] == "unverified" {"unverified"} else {"inspected"}});
    data["settings_changes"] = json!({"comparison":"current-invocation", "changed_keys":changed,
        "before_verified":before.is_some(),"stored_digest":hive_core::preferences::declaration_digest(&current)
            .map_err(SetupError::Internal)?,
        "preserved": ["user-content","project-files"]});
    data["effective_usage_policy"] = json!(policy);
    data["monitor_state"] = monitor;
    // OV170-260: read from the record itself, since the setup worker's reply carries only the
    // unverified hosts and their reasons.
    let skipped = crate::user_install::pending_host::report(root);
    if !skipped.is_empty() {
        data["pending_host_refresh"] = Value::Object(skipped);
    }
    // OV170-248: hosts too old for a Hive feature, once per version.
    let host_versions = crate::host_update::update_lines(root);
    if !host_versions.is_empty() {
        data["host_version_notice"] = json!(host_versions);
    }
    data["resume_command"] = json!(result.next_action);
    data["to_version"] = json!(env!("CARGO_PKG_VERSION"));
    // OV170-052: an update from an install older than the migration guide points to it.
    if let Some(pointer) = crate::migration::pointer(
        prior_version,
        saved.selected_hosts.first().map(|host| host.as_str()),
    ) {
        // An older `hive update` prints only known data keys; see `LEGACY_PRINTER_KEY`.
        data[crate::migration::LEGACY_PRINTER_KEY] =
            json!(crate::migration::pointer_sentence(&pointer));
        data["migration_guide"] = pointer;
    }
    let root = crate::disk_space::strip_verbatim(root);
    let path = root.to_string_lossy();
    let quoted = if cfg!(windows) {
        path.replace('\'', "''")
    } else {
        path.replace('\'', "'\"'\"'")
    };
    data["settings_command"] = json!(format!(
        "hive setup --scope user --user-root '{quoted}' --show"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_policy_is_preserved_and_recovery_details_survive() {
        let root = tempfile::tempdir().unwrap();
        let answers = super::super::default_answers(Some(user_setup::InterfaceLanguage::En));
        let saved =
            user_setup::parse_and_validate_installed_config(&serde_json::to_vec(&answers).unwrap())
                .unwrap();
        let before = serde_json::to_value(&saved).unwrap();
        let mut result =
            super::super::interactive::pending(user_setup::InterfaceLanguage::En, "test");
        result.data = Some(json!({"recovered":true,"monitor_review":{"withdrawn":true}}));
        complete(
            root.path(),
            Some(&before),
            Some("0.17.0"),
            &saved,
            &mut result,
        )
        .unwrap();
        let data = result.data.unwrap();
        assert!(data.get("migration_guide").is_none());
        assert!(data.get("message").is_none());
        assert_eq!(data["settings_changes"]["changed_keys"], json!([]));
        assert_eq!(data["recovered"], true);
        assert_eq!(data["monitor_review"]["withdrawn"], true);
        assert_eq!(
            data["effective_usage_policy"]["preflight"]["zero_quota_enabled"],
            false
        );
        assert_eq!(data["monitor_state"]["controller_state"], "not-configured");
        assert!(!root.path().join(".hive").exists());
    }

    #[test]
    fn an_update_from_an_install_older_than_the_guide_points_to_it() {
        let root = tempfile::tempdir().unwrap();
        let answers = super::super::default_answers(Some(user_setup::InterfaceLanguage::Ko));
        let saved =
            user_setup::parse_and_validate_installed_config(&serde_json::to_vec(&answers).unwrap())
                .unwrap();
        let mut result =
            super::super::interactive::pending(user_setup::InterfaceLanguage::Ko, "test");
        complete(root.path(), None, Some("0.16.1"), &saved, &mut result).unwrap();
        let data = result.data.unwrap();
        assert_eq!(
            data["migration_guide"]["command"],
            "hive migration guide --from 0.16.1"
        );
        assert_eq!(data["migration_guide"]["version"], "0.17.0");
        assert!(data["message"]
            .as_str()
            .is_some_and(|text| text.contains("hive migration guide --from 0.16.1")));
        // A fresh install has no earlier record and needs no pointer.
        let mut fresh =
            super::super::interactive::pending(user_setup::InterfaceLanguage::Ko, "test");
        complete(root.path(), None, None, &saved, &mut fresh).unwrap();
        assert!(fresh.data.unwrap().get("migration_guide").is_none());
    }

    /// A 0.16.1 `hive update` copies the new completion's `data` into its own result, keeps its
    /// fixed `hive.update-complete` sentence and prints only the `data` keys it knows. The pointer
    /// must survive that printer (the shared generic field list is unchanged since 0.16.1).
    #[test]
    fn a_0_16_1_printer_still_shows_the_migration_guide_pointer() {
        let root = tempfile::tempdir().unwrap();
        let answers = super::super::default_answers(Some(user_setup::InterfaceLanguage::Ko));
        let saved =
            user_setup::parse_and_validate_installed_config(&serde_json::to_vec(&answers).unwrap())
                .unwrap();
        let mut completion =
            super::super::interactive::pending(user_setup::InterfaceLanguage::Ko, "test");
        completion.status = "success";
        completion.exit_code = 0;
        completion.code = "hive.user-update-complete";
        complete(root.path(), None, Some("0.16.1"), &saved, &mut completion).unwrap();
        let mut data = completion.data.clone().unwrap();
        data["from_version"] = json!("0.16.1");
        data["to_version"] = json!(env!("CARGO_PKG_VERSION"));
        data["outcome"] = json!("installed");
        data["completion"] = serde_json::to_value(&completion).unwrap();
        let legacy = json!({
            "schema_version":1,"action":"UpdateHiveUser","status":"success","exit_code":0,
            "code":"hive.update-complete","message":completion.message,
            "changed_paths":completion.changed_paths,"evidence":[],
            "next_action":completion.next_action,"data":data,
        });
        for language in [
            user_setup::InterfaceLanguage::Ko,
            user_setup::InterfaceLanguage::En,
        ] {
            let text = crate::human_output::render(&legacy, language, "update");
            assert!(
                text.contains("hive migration guide --from 0.16.1"),
                "{text}"
            );
        }
    }

    /// OV170-103 3.1 item 3: every row of the handoff result table, after the one settle step,
    /// still decodes in a 0.14.0 to 0.16.1 parent: the action name, the status and exit pair,
    /// and on success `data.selected_hosts`.
    #[test]
    fn every_handoff_result_row_is_accepted_by_a_0_16_1_parent() {
        let root = tempfile::tempdir().unwrap();
        let mut answers = super::super::default_answers(Some(user_setup::InterfaceLanguage::En));
        answers["selected_hosts"] = json!(["codex"]);
        let saved =
            user_setup::parse_and_validate_installed_config(&serde_json::to_vec(&answers).unwrap())
                .unwrap();
        let mut success =
            super::super::interactive::pending(user_setup::InterfaceLanguage::En, "test");
        success.status = "success";
        success.exit_code = 0;
        success.code = "hive.user-update-complete";
        complete(root.path(), None, Some("0.16.1"), &saved, &mut success).unwrap();
        // Only optional questions are left: still a success for the parent.
        let mut waiting =
            super::super::interactive::pending(user_setup::InterfaceLanguage::En, "test");
        waiting.status = "success";
        waiting.exit_code = 0;
        waiting.code = "hive.user-update-complete-pending-input";
        complete(root.path(), None, Some("0.16.1"), &saved, &mut waiting).unwrap();
        let mut rows = vec![success, waiting];
        for (status, exit_code, code) in [
            ("needs-input", 2, "hive.update-input-pending"),
            ("conflict", 3, "hive.setup-resume-required"),
            (
                "verification-failed",
                5,
                "hive.user-setup-verification-failed",
            ),
            ("error", 2, "hive.update-failed"),
        ] {
            let mut row =
                super::super::interactive::pending(user_setup::InterfaceLanguage::En, code);
            row.status = status;
            row.exit_code = exit_code;
            rows.push(row);
        }
        for mut row in rows {
            row.action = crate::user_install::HANDOFF_ACTION;
            crate::update_help::settle(
                root.path(),
                &mut row,
                Some("0.16.1"),
                crate::update_help::Delivery::Message,
            );
            crate::update_activation::accepted_by_older_parent(&row)
                .unwrap_or_else(|error| panic!("{} {}: {error}", row.status, row.code));
            if row.exit_code != 0 {
                assert!(
                    row.message.contains(crate::update_help::page()),
                    "{}",
                    row.message
                );
            }
        }
    }

    #[test]
    fn vendored_upstream_files_are_named_once_per_source() {
        let mut paths = vec![
            ".agents/skills/ai-slop-cleaner/SKILL.md".to_owned(),
            ".agents/skills/ai-slop-cleaner/references/upstream/hallmark/LICENSE".to_owned(),
            ".agents/skills/ai-slop-cleaner/references/upstream/hallmark/UPSTREAM-SKILL.md"
                .to_owned(),
            ".agents/skills/design-curate/references/upstream/hallmark/UPSTREAM-SKILL.md"
                .to_owned(),
            ".agents/skills/design-curate/references/conflicts.md".to_owned(),
        ];
        compact_vendored_paths(&mut paths);
        assert_eq!(
            paths,
            [
                ".agents/skills/ai-slop-cleaner/SKILL.md",
                ".agents/skills/ai-slop-cleaner/references/upstream/hallmark/",
                ".agents/skills/design-curate/references/upstream/hallmark/",
                ".agents/skills/design-curate/references/conflicts.md",
            ]
        );
    }

    #[test]
    fn incomplete_application_never_claims_a_verified_policy_or_harness() {
        let root = tempfile::tempdir().unwrap();
        let mut result =
            super::super::interactive::pending(user_setup::InterfaceLanguage::Ko, "test");
        incomplete(root.path(), &mut result);
        let data = result.data.unwrap();
        assert!(data["effective_usage_policy"].is_null());
        assert_eq!(data["steps"]["harness"], "unverified");
        assert_eq!(data["monitor_state"]["sensor_queries"], 0);
        assert!(!root.path().join(".hive").exists());
    }
}
