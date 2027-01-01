//! Skill text has one source, in this crate's `skills` folder. Host copies are generated.
//!
//! Some skills build on other projects. Their text lies unchanged in the `upstream` folder and
//! goes along with its licence. Hive's own page comes first and wins.

use std::fs;
use std::path::Path;

use crate::files;

struct Skill {
    name: &'static str,
    text: &'static str,
    /// Files beside the page, with their path in the skill's folder.
    more: &'static [(&'static str, &'static str)],
}

macro_rules! skill {
    ($name:literal $(, $path:literal = $from:literal)*) => {
        Skill {
            name: $name,
            text: include_str!(concat!("../skills/", $name, ".md")),
            more: &[$((
                concat!("references/", $path),
                include_str!(concat!("../../../upstream/", $from)),
            )),*],
        }
    };
}

const SKILLS: [Skill; 13] = [
    skill!(
        "ai-slop-cleaner",
        "oh-my-claudecode.md" = "oh-my-claudecode/skills/ai-slop-cleaner/SKILL.md",
        "oh-my-claudecode.LICENSE" = "oh-my-claudecode/LICENSE",
        "hallmark.md" = "hallmark/skills/hallmark/SKILL.md",
        "hallmark.LICENSE" = "hallmark/LICENSE"
    ),
    skill!("autonomous-workflow"),
    skill!(
        "design-curate",
        "frontend-design.md" = "anthropic-skills/skills/frontend-design/SKILL.md",
        "frontend-design.LICENSE" = "anthropic-skills/skills/frontend-design/LICENSE.txt",
        "hallmark.md" = "hallmark/skills/hallmark/SKILL.md",
        "hallmark-direction.md" = "hallmark/skills/hallmark/references/direction.md",
        "hallmark-craft.md" = "hallmark/skills/hallmark/references/craft.md",
        "hallmark.LICENSE" = "hallmark/LICENSE",
        "impeccable-shape.md" = "impeccable/plugin/skills/impeccable/reference/shape.md",
        "impeccable-layout.md" = "impeccable/plugin/skills/impeccable/reference/layout.md",
        "impeccable-typeset.md" = "impeccable/plugin/skills/impeccable/reference/typeset.md",
        "impeccable-craft-floor.md" =
            "impeccable/plugin/skills/impeccable/reference/craft-floor.md",
        "impeccable-critique.md" = "impeccable/plugin/skills/impeccable/reference/critique.md",
        "impeccable-critique-rubric.md" =
            "impeccable/plugin/skills/impeccable/reference/critique-rubric.md",
        "impeccable.LICENSE" = "impeccable/LICENSE",
        "impeccable.NOTICE.md" = "impeccable/NOTICE.md"
    ),
    skill!("hive-migrate"),
    skill!("hive-orchestrate"),
    skill!(
        "humanize-kor",
        "im-not-ai.md" = "im-not-ai/skills/humanize-korean/references/quick-rules.md",
        "im-not-ai.LICENSE" = "im-not-ai/LICENSE"
    ),
    skill!("interactive-checklist"),
    skill!("knowledge-capture"),
    skill!("knowledge-upkeep"),
    skill!("research-best-practices"),
    skill!("ship-commits"),
    skill!("user-setup"),
    skill!("wrap-up"),
];

/// Marks a skill that Hive may replace or remove.
const MARK: &str = "<!-- Written by Hive. `hive install` replaces this file. -->";

/// What stands in a host's folder under the name of a skill.
#[derive(PartialEq, Eq)]
enum Found {
    Current,
    /// Missing or old.
    Due,
    /// Someone else's. Hive leaves it alone.
    Foreign,
}

impl Skill {
    fn page(&self) -> String {
        format!("{}\n{MARK}\n", self.text.trim_end())
    }

    fn found(&self, folder: &Path) -> Result<Found, String> {
        let folder = folder.join(self.name);
        let page = files::read(&folder.join("SKILL.md"))?;
        if !page.contains(MARK) {
            // A folder without a page may be a link or hold the user's own files.
            return Ok(if folder.exists() { Found::Foreign } else { Found::Due });
        }
        for (path, text) in self.more {
            if files::read(&folder.join(path))? != *text {
                return Ok(Found::Due);
            }
        }
        Ok(if page == self.page() { Found::Current } else { Found::Due })
    }
}

/// Writes every skill into a host's skill folder, except where the name is taken.
pub fn write(folder: &Path) -> Result<(), String> {
    for skill in &SKILLS {
        if skill.found(folder)? == Found::Due {
            let folder = folder.join(skill.name);
            // The page with the mark comes first, so a copy that stops halfway is still Hive's.
            files::write(&folder.join("SKILL.md"), skill.page())?;
            for (path, text) in skill.more {
                files::write(&folder.join(path), text)?;
            }
        }
    }
    Ok(())
}

pub fn remove(folder: &Path) -> Result<(), String> {
    for skill in &SKILLS {
        let folder = folder.join(skill.name);
        let page = folder.join("SKILL.md");
        if files::read(&page)?.contains(MARK) {
            let more = skill.more.iter().map(|(path, _)| folder.join(path));
            for file in more.chain([page]).filter(|file| file.exists()) {
                fs::remove_file(&file).map_err(|e| files::at(&file, e))?;
            }
            // Fails when the user put more files there, which then stay.
            let _ = fs::remove_dir(folder.join("references"));
            let _ = fs::remove_dir(folder);
        }
    }
    Ok(())
}

pub fn current(folder: &Path) -> Result<bool, String> {
    let found = SKILLS.iter().map(|skill| skill.found(folder));
    Ok(!found.collect::<Result<Vec<_>, _>>()?.contains(&Found::Due))
}

/// The skills whose name belongs to someone else there.
pub fn taken(folder: &Path) -> Result<Vec<&'static str>, String> {
    let mut names = Vec::new();
    for skill in &SKILLS {
        if skill.found(folder)? == Found::Foreign {
            names.push(skill.name);
        }
    }
    Ok(names)
}
