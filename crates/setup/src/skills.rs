//! Skill text has one source, in this crate's `skills` folder. Host copies are generated.

use std::fs;
use std::path::Path;

use crate::files;

const SKILLS: [(&str, &str); 6] = [
    ("hive-migrate", include_str!("../skills/hive-migrate.md")),
    ("hive-orchestrate", include_str!("../skills/hive-orchestrate.md")),
    ("interactive-checklist", include_str!("../skills/interactive-checklist.md")),
    ("knowledge-capture", include_str!("../skills/knowledge-capture.md")),
    ("knowledge-upkeep", include_str!("../skills/knowledge-upkeep.md")),
    ("user-setup", include_str!("../skills/user-setup.md")),
];

/// Marks a file that Hive may replace or remove.
const MARK: &str = "<!-- Written by Hive. `hive install` replaces this file. -->";

/// Writes every skill into a host's skill folder.
pub fn write(folder: &Path) -> Result<(), String> {
    for (name, text) in SKILLS {
        let file = folder.join(name).join("SKILL.md");
        let old = files::read(&file)?;
        if !old.is_empty() && !old.contains(MARK) {
            return Err(files::at(&file, "this skill is not Hive's; rename it first"));
        }
        let new = generated(text);
        if new != old {
            files::write(&file, &new)?;
        }
    }
    Ok(())
}

pub fn remove(folder: &Path) -> Result<(), String> {
    for (name, _) in SKILLS {
        let file = folder.join(name).join("SKILL.md");
        if files::read(&file)?.contains(MARK) {
            fs::remove_file(&file).map_err(|e| files::at(&file, e))?;
            // Fails when the user put more files there, which then stay.
            let _ = fs::remove_dir(folder.join(name));
        }
    }
    Ok(())
}

pub fn current(folder: &Path) -> Result<bool, String> {
    for (name, text) in SKILLS {
        if files::read(&folder.join(name).join("SKILL.md"))? != generated(text) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn generated(text: &str) -> String {
    format!("{}\n{MARK}\n", text.trim_end())
}
