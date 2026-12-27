//! Where project settings live from 0.17.0 (OV170-036).
//!
//! Older layouts kept each setting in its own file under `.hive/config/`. From 0.17.0 the bytes
//! of those files live inside `.hive/project.toml` (settings people edit) and
//! `.hive/project.lock` (records only Hive writes). The old path stays the setting's name: the
//! base ledger, the renderer and every frozen release base still speak in old paths, and the
//! stored bytes are exactly the old file's bytes, so moving them changes no value.
//!
//! `.hive/setup-answers.yml` keeps its own file because `copier.yml` names it as Copier's YAML
//! answers file.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

pub const SETTINGS_PATH: &str = ".hive/project.toml";
pub const LOCK_PATH: &str = ".hive/project.lock";
/// Copier's answers file; never moved.
pub const ANSWERS_PATH: &str = ".hive/setup-answers.yml";
/// The settings file region Hive rewrites starts at this line and runs to the end of the file.
pub const SETTINGS_REGION_MARKER: &str =
    "# AIGENT-HIVE:SECTIONS (Hive rewrites from this line to the end of the file; edit values only)";

/// Which new file holds a moved setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    /// `.hive/project.toml`, under `[sections.<name>]`.
    Settings,
    /// `.hive/project.lock`, as one `[[stored]]` entry.
    Lock,
}

/// One old settings file whose bytes moved into a new file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    /// Section name in `project.toml`; unused for the lock.
    pub name: &'static str,
    /// The old file path, kept as the setting's name.
    pub path: &'static str,
    pub home: Home,
    /// Protection class from `harness/manifest.toml`.
    pub protection: &'static str,
}

/// Every moved setting, in the order Hive writes them.
pub const STORED: &[Stored] = &[
    Stored {
        name: "roles",
        path: ".hive/config/role-seeds.yml",
        home: Home::Settings,
        protection: "user-answer-protected",
    },
    Stored {
        name: "knowledge",
        path: ".hive/config/knowledge-scope.yml",
        home: Home::Settings,
        protection: "user-answer-protected",
    },
    Stored {
        name: "skills",
        path: ".hive/config/approved-skills.yml",
        home: Home::Settings,
        protection: "user-consent-protected",
    },
    Stored {
        name: "hooks",
        path: ".hive/config/approved-hooks.yml",
        home: Home::Settings,
        protection: "user-consent-protected",
    },
    Stored {
        name: "project-base",
        path: ".hive/config/project-base.json",
        home: Home::Lock,
        protection: "hive-generated-config",
    },
    Stored {
        name: "update-state",
        path: ".hive/config/update-state.json",
        home: Home::Lock,
        protection: "hive-generated-config",
    },
    Stored {
        name: "active-skills",
        path: ".hive/config/active-skills.yml",
        home: Home::Lock,
        protection: "hive-generated-config",
    },
    Stored {
        name: "skill-providers",
        path: ".hive/config/skill-providers.json",
        home: Home::Lock,
        protection: "hive-generated-config",
    },
    Stored {
        name: "project-overrides",
        path: ".hive/config/project-overrides.json",
        home: Home::Lock,
        protection: "hive-generated-config",
    },
];

/// The moved setting named by an old path, if any.
#[must_use]
pub fn stored(path: &Path) -> Option<&'static Stored> {
    let path = path.to_str()?.replace('\\', "/");
    STORED.iter().find(|entry| entry.path == path)
}

/// Contents by old path.
pub type Contents = BTreeMap<&'static str, String>;

fn parse_table(text: &str, label: &str) -> Result<toml::Table, String> {
    toml::from_str(text).map_err(|error| format!("{label} is invalid: {}", error.message()))
}

/// Stored contents in `project.toml`: `[sections.<name>] content`.
///
/// # Errors
/// Returns a message when the text is not valid TOML or a section has the wrong shape.
pub fn settings_contents(text: &str) -> Result<Contents, String> {
    let table = parse_table(text, SETTINGS_PATH)?;
    let mut contents = Contents::new();
    let Some(sections) = table.get("sections") else {
        return Ok(contents);
    };
    let sections = sections
        .as_table()
        .ok_or_else(|| format!("{SETTINGS_PATH} [sections] must be a table"))?;
    for entry in STORED.iter().filter(|entry| entry.home == Home::Settings) {
        let Some(section) = sections.get(entry.name) else {
            continue;
        };
        let section = section
            .as_table()
            .ok_or_else(|| format!("{SETTINGS_PATH} [sections.{}] must be a table", entry.name))?;
        match section.get("content") {
            None => {}
            Some(toml::Value::String(content)) => {
                contents.insert(entry.path, content.clone());
            }
            Some(_) => {
                return Err(format!(
                    "{SETTINGS_PATH} [sections.{}] content must be a string",
                    entry.name
                ))
            }
        }
    }
    Ok(contents)
}

/// Stored contents in `project.lock`: `[[stored]] path content`.
///
/// # Errors
/// Returns a message when the text is not valid TOML or an entry is unknown or repeated.
pub fn lock_contents(text: &str) -> Result<Contents, String> {
    let table = parse_table(text, LOCK_PATH)?;
    let mut contents = Contents::new();
    let Some(stored_entries) = table.get("stored") else {
        return Ok(contents);
    };
    let stored_entries = stored_entries
        .as_array()
        .ok_or_else(|| format!("{LOCK_PATH} stored must be an array of tables"))?;
    for item in stored_entries {
        let (Some(path), Some(content)) = (
            item.get("path").and_then(toml::Value::as_str),
            item.get("content").and_then(toml::Value::as_str),
        ) else {
            return Err(format!("{LOCK_PATH} stored entry needs path and content"));
        };
        let entry = stored(Path::new(path))
            .filter(|entry| entry.home == Home::Lock)
            .ok_or_else(|| format!("{LOCK_PATH} stores an unknown path {path}"))?;
        if contents.insert(entry.path, content.to_owned()).is_some() {
            return Err(format!("{LOCK_PATH} stores {path} twice"));
        }
    }
    Ok(contents)
}

/// A TOML string whose parsed value is exactly `content`: a multi-line literal when the text
/// allows it, an escaped basic string otherwise.
#[must_use]
pub fn toml_string(content: &str) -> String {
    let literal_safe = !content.contains("'''")
        && !content.ends_with('\'')
        && content
            .chars()
            .all(|character| character == '\n' || character == '\t' || !character.is_control());
    if literal_safe {
        return format!("'''\n{content}'''");
    }
    let mut text = String::from("\"");
    for character in content.chars() {
        match character {
            '"' => text.push_str("\\\""),
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            character if character.is_control() => {
                let _ = write!(text, "\\u{:04X}", u32::from(character));
            }
            character => text.push(character),
        }
    }
    text.push('"');
    text
}

/// Hive writes its project records with LF line ends. A checkout with
/// `core.autocrlf=true` turns them into CRLF, which is the same record, so every reader
/// compares them with LF line ends (OV170-084). Other project files are returned as they are.
#[must_use]
pub fn record_line_ends(relative: &Path, bytes: Vec<u8>) -> Vec<u8> {
    let name = relative.to_str().map(|path| path.replace('\\', "/"));
    let record = name.as_deref().is_some_and(|path| {
        path == SETTINGS_PATH || path == LOCK_PATH || STORED.iter().any(|entry| entry.path == path)
    });
    if !record || !bytes.windows(2).any(|pair| pair == b"\r\n") {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
            continue;
        }
        out.push(*byte);
    }
    out
}

/// Read a moved setting from its new home. `Ok(None)` means it has not moved (or does not
/// exist); the caller then reads the old file. `read` returns the bytes of a project file.
///
/// # Errors
/// Returns `invalid` when the home file is not valid TOML or UTF-8, so a broken home file is
/// never mistaken for a setting that has not moved.
pub fn read_stored<E>(
    relative: &Path,
    mut read: impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
    invalid: impl Fn(String) -> E,
) -> Result<Option<Vec<u8>>, E> {
    let Some(entry) = stored(relative) else {
        return Ok(None);
    };
    let home = match entry.home {
        Home::Settings => SETTINGS_PATH,
        Home::Lock => LOCK_PATH,
    };
    let Some(bytes) = read(Path::new(home))? else {
        return Ok(None);
    };
    let bytes = record_line_ends(Path::new(home), bytes);
    let text = String::from_utf8(bytes).map_err(|_| invalid(format!("{home} is not UTF-8")))?;
    if entry.home == Home::Lock && !text.contains("[[stored]]") {
        return Ok(None);
    }
    if entry.home == Home::Settings && !text.contains("content") {
        return Ok(None);
    }
    if has_conflict_markers(&text) {
        return Err(invalid(format!(
            "{home} has Git conflict markers; run `hive project sync --target \"<project>\"`"
        )));
    }
    let contents = match entry.home {
        Home::Settings => settings_contents(&text),
        Home::Lock => lock_contents(&text),
    }
    .map_err(&invalid)?;
    Ok(contents
        .get(entry.path)
        .map(|content| content.as_bytes().to_vec()))
}

/// Git conflict markers at the start of a line.
#[must_use]
pub fn has_conflict_markers(text: &str) -> bool {
    text.lines().any(|line| {
        line.starts_with("<<<<<<<")
            || line.starts_with(">>>>>>>")
            || line == "======="
            || line.starts_with("======= ")
    })
}

/// Every stored settings file of a project as `old path → exact text`, read from where it lives
/// now: `project.toml`/`project.lock` sections, or an old file a pre-0.17.0 project still has
/// (an old file wins, as in the move). Tests and diagnostics read setup results through this
/// instead of the removed `.hive/config/*` paths. Unreadable or invalid files read as empty.
#[must_use]
pub fn read_project_settings(root: &Path) -> BTreeMap<String, String> {
    let read = |relative: &str| std::fs::read_to_string(root.join(relative)).ok();
    let mut settings = BTreeMap::new();
    if let Some(contents) = read(SETTINGS_PATH).and_then(|text| settings_contents(&text).ok()) {
        settings.extend(
            contents
                .into_iter()
                .map(|(path, text)| (path.to_owned(), text)),
        );
    }
    if let Some(contents) = read(LOCK_PATH).and_then(|text| lock_contents(&text).ok()) {
        settings.extend(
            contents
                .into_iter()
                .map(|(path, text)| (path.to_owned(), text)),
        );
    }
    for entry in STORED {
        if let Some(text) = read(entry.path) {
            settings.insert(entry.path.to_owned(), text);
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OV170-084: Hive records compare with LF line ends; other project files stay as they are.
    #[test]
    fn records_read_with_lf_line_ends_and_other_files_stay() {
        let crlf = b"{\"a\":1}\r\n".to_vec();
        for record in [
            ".hive/config/skill-providers.json",
            ".hive/config/active-skills.yml",
            ".hive\\config\\project-overrides.json",
            SETTINGS_PATH,
            LOCK_PATH,
        ] {
            assert_eq!(
                record_line_ends(Path::new(record), crlf.clone()),
                b"{\"a\":1}\n".to_vec(),
                "{record}"
            );
        }
        assert_eq!(record_line_ends(Path::new("AGENTS.md"), crlf.clone()), crlf);
        let lone = b"a\rb\n".to_vec();
        assert_eq!(record_line_ends(Path::new(LOCK_PATH), lone.clone()), lone);
    }

    #[test]
    fn toml_strings_round_trip_exactly() {
        for content in [
            "",
            "a\n",
            "approved: []\n",
            "ends with quote'",
            "has ''' inside\n",
            "crlf\r\nline\r\n",
            "tab\tand \"quotes\" and \\ backslash\n",
            "\u{7f}control\n",
            "{\"files\":[{\"content\":\"# t\\n\"}]}",
        ] {
            let text = format!("value = {}\n", toml_string(content));
            let table: toml::Table = toml::from_str(&text).expect("valid TOML");
            assert_eq!(table["value"].as_str(), Some(content), "{text}");
        }
    }

    #[test]
    fn stored_contents_come_from_their_home_only() {
        let settings = format!(
            "schema_version = 1\n[hive]\nrange = \"0.17\"\n[sections.skills]\npath = \".hive/config/approved-skills.yml\"\nprotection = \"user-consent-protected\"\ncontent = {}\n",
            toml_string("approved: []\n")
        );
        let read = |home: &'static str| {
            let settings = settings.clone();
            move |path: &Path| -> Result<Option<Vec<u8>>, String> {
                Ok((path == Path::new(home)).then(|| settings.clone().into_bytes()))
            }
        };
        assert_eq!(
            read_stored(
                Path::new(".hive/config/approved-skills.yml"),
                read(SETTINGS_PATH),
                |e| e
            )
            .unwrap(),
            Some(b"approved: []\n".to_vec())
        );
        assert_eq!(
            read_stored(
                Path::new(".hive/config/approved-hooks.yml"),
                read(SETTINGS_PATH),
                |e| e
            )
            .unwrap(),
            None
        );
        assert_eq!(
            read_stored(Path::new(ANSWERS_PATH), read(SETTINGS_PATH), |e| e).unwrap(),
            None
        );
        let lock = format!(
            "schema_version = 1\n[[stored]]\npath = \".hive/config/project-base.json\"\ncontent = {}\n",
            toml_string("{}")
        );
        assert_eq!(
            lock_contents(&lock).unwrap()[".hive/config/project-base.json"],
            "{}"
        );
        let unknown = "[[stored]]\npath = \".hive/config/approved-skills.yml\"\ncontent = \"x\"\n";
        assert!(lock_contents(unknown).is_err());
    }

    #[test]
    fn a_conflicted_home_is_an_error_not_a_missing_setting() {
        let lock = "<<<<<<< ours\n[[stored]]\n=======\n>>>>>>> theirs\n".to_owned();
        let error = read_stored(
            Path::new(".hive/config/project-base.json"),
            |_| Ok::<_, String>(Some(lock.clone().into_bytes())),
            |e| e,
        )
        .unwrap_err();
        assert!(error.contains("conflict"));
    }
}
