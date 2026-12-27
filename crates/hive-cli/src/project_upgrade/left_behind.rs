//! OV170-407: Hive files that an earlier repair left in the text of an older Hive.
//!
//! Until 0.17.0-test.38 a repair whose first attempt failed could report success although it had
//! brought no Hive file forward: this Hive's record was written, and every file with the older text
//! was recorded as an edit of the user. No later check saw a difference from the record.
//!
//! The Git history still holds the older record. A file with exactly that text was never edited, so
//! it takes the new text like in any upgrade. One file that a person put back to its older text
//! looks the same, but such a project holds the new text of the other files; only a project in
//! which nearly nothing moved forward is one the repair left behind.
use super::{read_mergeable, repair, sync, BaseLedger, UpdateError};
use cap_std::fs::Dir;
use std::collections::BTreeMap;
use std::path::Path;

/// The files left behind, each with the older Hive text it holds. Empty for any other project.
pub(super) fn find(
    target: &Path,
    dir: &Dir,
    installed: &BaseLedger,
) -> Result<BTreeMap<String, Vec<u8>>, UpdateError> {
    let differing = sync::file_states(dir, installed)?
        .iter()
        .filter(|(_, state)| {
            matches!(
                state,
                sync::FileState::UserModified | sync::FileState::UnrecordedChange
            )
        })
        .count();
    if differing < 2 {
        return Ok(BTreeMap::new());
    }
    let newest: BTreeMap<&str, &str> = installed
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.content.as_str()))
        .collect();
    for older in repair::recorded_in_git(target) {
        let mut left = BTreeMap::new();
        let (mut behind, mut moved) = (0, 0);
        for file in &older.files {
            let new = newest.get(file.path.as_str());
            if new == Some(&file.content.as_str()) {
                continue;
            }
            let Some(now) = read_mergeable(dir, &file.path)? else {
                continue;
            };
            if now == file.content.as_bytes() {
                behind += usize::from(new.is_some());
                left.insert(file.path.clone(), now);
            } else if new.is_some_and(|new| new.as_bytes() == now) {
                moved += 1;
            }
        }
        if behind >= 2 && behind > 2 * moved {
            return Ok(left);
        }
    }
    Ok(BTreeMap::new())
}
