//! Orphaned derived records ([`Cleanup::Orphaned`](hive_core::state_registry::Cleanup)): a
//! project card whose collection is no longer in the project catalog.
//!
//! Only names Hive writes (`collection-<64 hex>.json`) are considered. The card names are
//! listed before the catalog is read: a registration commits its catalog entry before it writes
//! the card, so a card that appears during the run is either not listed or already backed by a
//! catalog entry. When the catalog cannot be read every card stays and waits for the next run.
use super::{pending, show, under, Report};
use hive_core::state_registry::CleanupTarget;
use serde_json::json;
use std::fs;
use std::path::Path;

pub(super) fn sweep(
    target: &CleanupTarget,
    base: &Path,
    apply: bool,
    limit: usize,
    report: &mut Report,
) {
    let folder = under(base, target.folder);
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            report.error(format!("cannot list {}: {error}", folder.display()));
            return;
        }
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| crate::project_catalog::card_collection_id(name).is_some())
        .collect();
    names.sort();
    if names.is_empty() {
        return;
    }
    let live = match crate::project_catalog::live_project_ids(base) {
        Ok(live) => live,
        Err(reason) => {
            let reason = format!("the project catalog cannot be read ({reason})");
            for name in &names {
                report
                    .pending
                    .push(pending(&folder.join(name), target, &reason, None));
            }
            return;
        }
    };
    for name in names {
        let id = crate::project_catalog::card_collection_id(&name).unwrap_or_default();
        if live.contains(id) {
            continue;
        }
        let path = folder.join(&name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => {
                report.pending.push(pending(
                    &path,
                    target,
                    "not a regular file; Hive never follows or removes it here",
                    None,
                ));
                continue;
            }
            Err(error) => {
                report
                    .skipped
                    .push(json!({"path": show(&path), "reason": error.to_string()}));
                continue;
            }
        }
        if !apply {
            let bytes = fs::metadata(&path).map_or(0, |metadata| metadata.len());
            report
                .candidates
                .push(json!({"path": show(&path), "kind": target.report_name, "bytes": bytes}));
            continue;
        }
        if report.removals() >= limit {
            report
                .pending
                .push(pending(&path, target, "waits for the next run", None));
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => report.removed_because(
                show(&path),
                target.report_name,
                "its collection is no longer in the project catalog",
            ),
            Err(error) => {
                report.skipped_because(&show(&path), target.report_name, &error.to_string());
            }
        }
    }
}
