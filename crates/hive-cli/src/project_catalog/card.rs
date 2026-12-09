//! Project cards: one derived summary per catalog project (cross-project design, PR-A).
//!
//! A card lists what another session needs to find its way into a project without opening it:
//! the purpose (first README paragraph), the stack (manifest names), design evidence files,
//! database schema files, project Skill and MCP server names, and the main instruction files.
//! It holds paths, names and one short summary only, never file contents or secrets. Every
//! listed file is hashed; when a hash changes the card is stale and is rebuilt. Cards live at
//! `~/.hive/index/project-cards/<collection_id>.json`, registered derived state: damaged bytes
//! are backed up, quarantined and rebuilt (upgrade contract U4). No time or volatile file
//! identity is stored (U5), so an unchanged project rebuilds byte-identical.
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Folder of the cards, relative to the user root.
pub(crate) const CARDS_RELATIVE: &str = ".hive/index/project-cards";
const CARD_SCHEMA: u32 = 1;
const MAX_DEPTH: usize = 3;
const MAX_VISITED: usize = 4000;
const MAX_LISTED: usize = 20;
const MAX_HASHED_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CARD_BYTES: u64 = 256 * 1024;
const MAX_PURPOSE_CHARS: usize = 280;
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    "out",
    "coverage",
    "__pycache__",
    "venv",
];
const INSTRUCTIONS: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
    ".github/copilot-instructions.md",
    ".cursorrules",
];
const MANIFESTS: &[(&str, &str)] = &[
    ("Cargo.toml", "Rust"),
    ("package.json", "Node.js"),
    ("pyproject.toml", "Python"),
    ("requirements.txt", "Python"),
    ("go.mod", "Go"),
    ("pom.xml", "Java"),
    ("build.gradle", "Java/Kotlin"),
    ("build.gradle.kts", "Kotlin"),
    ("Gemfile", "Ruby"),
    ("composer.json", "PHP"),
    ("pubspec.yaml", "Dart"),
    ("Package.swift", "Swift"),
];
const SKILL_FOLDERS: &[&str] = &[".claude/skills", ".agents/skills"];
const MCP_FILES: &[(&str, &str)] = &[
    (".mcp.json", "mcpServers"),
    (".cursor/mcp.json", "mcpServers"),
    (".vscode/mcp.json", "servers"),
];
const READMES: &[&str] = &["README.md", "readme.md", "Readme.md", "README"];

/// One project card. Field order is the serialized order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectCard {
    pub(crate) schema_version: u32,
    pub(crate) product_version: String,
    pub(crate) collection_id: String,
    pub(crate) name: String,
    pub(crate) has_hive: bool,
    pub(crate) root_commit: Option<String>,
    pub(crate) purpose: Option<String>,
    pub(crate) stack: Vec<String>,
    pub(crate) design: Vec<String>,
    pub(crate) schema: Vec<String>,
    pub(crate) skills: Vec<String>,
    pub(crate) mcp_servers: Vec<String>,
    pub(crate) instructions: Vec<String>,
    /// Project-relative path to `sha256:` digest of every hashed evidence file.
    pub(crate) sources: BTreeMap<String, String>,
    pub(crate) fingerprint: String,
}

impl ProjectCard {
    fn computed_fingerprint(&self) -> String {
        let mut unsigned = self.clone();
        unsigned.fingerprint = String::new();
        sha256_digest(&serde_json::to_vec(&unsigned).unwrap_or_default())
    }

    /// The short view `hive project list` prints.
    pub(crate) fn summary(&self) -> Value {
        json!({
            "purpose": self.purpose,
            "stack": self.stack,
            "design": self.design,
            "schema": self.schema,
            "skills": self.skills,
            "mcp_servers": self.mcp_servers,
            "instructions": self.instructions,
            "root_commit": self.root_commit,
        })
    }
}

/// What a card is built from.
pub(crate) struct CardInput<'a> {
    pub(crate) collection_id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) folder: Option<&'a Path>,
}

/// What happened to one card.
pub(crate) struct CardOutcome {
    pub(crate) relative: String,
    pub(crate) status: &'static str,
    pub(crate) card: Option<ProjectCard>,
    pub(crate) quarantined: Option<Value>,
}

impl CardOutcome {
    pub(crate) fn view(&self) -> Value {
        json!({
            "path": self.relative,
            "status": self.status,
            "stale": self.status.starts_with("rebuilt"),
            "summary": self.card.as_ref().map(ProjectCard::summary),
            "quarantined": self.quarantined,
        })
    }
}

/// The card path for one collection, relative to the user root.
pub(crate) fn card_relative(collection_id: &str) -> String {
    format!("{CARDS_RELATIVE}/{collection_id}.json")
}

/// Bring one card up to date: keep a current one, rebuild a stale, older or damaged one.
///
/// # Errors
///
/// Returns an error when the card folder is unsafe or the card cannot be written.
pub(crate) fn refresh(user_root: &Path, input: &CardInput<'_>) -> Result<CardOutcome, String> {
    let relative = card_relative(input.collection_id);
    let (stored, quarantined) = match read_stored(user_root, &relative, input.collection_id)? {
        Stored::Damaged { field, reason } => {
            let moved = quarantine(user_root, &relative, field, &reason)?;
            (None, moved)
        }
        Stored::Missing => (None, None),
        Stored::Valid(card) => (Some((card, true)), None),
        Stored::Older(card) => (Some((card, false)), None),
    };
    let Some(folder) = input
        .folder
        .filter(|folder| fs::symlink_metadata(folder).is_ok_and(|meta| meta.is_dir()))
    else {
        // The folder is gone or detached: the last good card stays, nothing is rebuilt.
        return Ok(CardOutcome {
            relative,
            status: if stored.is_some() {
                "kept-folder-missing"
            } else {
                "none-folder-missing"
            },
            card: stored.map(|(card, _)| card),
            quarantined,
        });
    };
    let fresh = build(input, folder);
    let status = match &stored {
        Some((card, true)) if *card == fresh => "current",
        Some((_, true)) => "rebuilt-stale",
        Some((_, false)) => "rebuilt-older",
        None if quarantined.is_some() => "rebuilt-quarantined",
        None => "built",
    };
    if status != "current" {
        write_card(user_root, &relative, &fresh)?;
    }
    Ok(CardOutcome {
        relative,
        status,
        card: Some(fresh),
        quarantined,
    })
}

/// The collection id of a card file name Hive writes (`collection-<64 hex>.json`), or `None`
/// for any other name, which Hive never removes.
pub(crate) fn card_collection_id(name: &str) -> Option<&str> {
    let id = name.strip_suffix(".json")?;
    id.strip_prefix("collection-")
        .is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .then_some(id)
}

/// Remove cards whose collection is no longer in the catalog. Returns the removed paths.
pub(crate) fn remove_orphans(user_root: &Path, known: &BTreeSet<String>) -> Vec<String> {
    let Ok(entries) = fs::read_dir(user_root.join(CARDS_RELATIVE)) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = card_collection_id(&name) else {
            continue;
        };
        let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
        if is_file && !known.contains(id) && fs::remove_file(entry.path()).is_ok() {
            removed.push(card_relative(id));
        }
    }
    removed.sort();
    removed
}

/// Evidence files the stored card lists that no longer exist in `folder`, read without
/// changing anything (cross-project PR-C rot links). A missing or damaged card lists none.
pub(crate) fn missing_sources(user_root: &Path, collection_id: &str, folder: &Path) -> Vec<String> {
    match read_stored(user_root, &card_relative(collection_id), collection_id) {
        Ok(Stored::Valid(card) | Stored::Older(card)) => card
            .sources
            .keys()
            .filter(|relative| fs::symlink_metadata(folder.join(relative)).is_err())
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

enum Stored {
    Missing,
    Valid(ProjectCard),
    Older(ProjectCard),
    Damaged { field: &'static str, reason: String },
}

fn read_stored(user_root: &Path, relative: &str, collection_id: &str) -> Result<Stored, String> {
    let path = user_root.join(relative);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Stored::Missing),
        Err(error) => return Err(format!("cannot inspect {relative}: {error}")),
    };
    if !metadata.is_file() {
        return Err(format!(
            "{relative} is not a regular file; it was left alone"
        ));
    }
    if metadata.len() > MAX_CARD_BYTES {
        return Ok(Stored::Damaged {
            field: "document",
            reason: "the card is larger than any card Hive writes".to_owned(),
        });
    }
    let bytes = fs::read(&path).map_err(|error| format!("cannot read {relative}: {error}"))?;
    let card: ProjectCard = match serde_json::from_slice(&bytes) {
        Ok(card) => card,
        Err(error) => {
            return Ok(Stored::Damaged {
                field: "document",
                reason: format!("the card is not readable: {error}"),
            })
        }
    };
    if card.schema_version != CARD_SCHEMA || card.collection_id != collection_id {
        return Ok(Stored::Damaged {
            field: "schema_version",
            reason: "the card has another schema or belongs to another project".to_owned(),
        });
    }
    if card.fingerprint != card.computed_fingerprint() {
        return Ok(Stored::Damaged {
            field: "fingerprint",
            reason: "the card fingerprint does not match its contents".to_owned(),
        });
    }
    Ok(if card.product_version == env!("CARGO_PKG_VERSION") {
        Stored::Valid(card)
    } else {
        Stored::Older(card)
    })
}

fn quarantine(
    user_root: &Path,
    relative: &str,
    field: &str,
    reason: &str,
) -> Result<Option<Value>, String> {
    let root = crate::user_install::open_user_root_for_setup(user_root)?;
    let moved = crate::user_install::backup::quarantine(&root, Path::new(relative), field, reason)?;
    Ok(moved.map(|item| {
        json!({
            "path": item.path,
            "field": item.field,
            "reason": item.reason,
            "backup": item.backup,
            "moved_to": item.moved_to,
            "rebuild": item.rebuild,
        })
    }))
}

fn write_card(user_root: &Path, relative: &str, card: &ProjectCard) -> Result<(), String> {
    let folder = user_root.join(CARDS_RELATIVE);
    fs::create_dir_all(&folder)
        .map_err(|error| format!("cannot create {CARDS_RELATIVE}: {error}"))?;
    if fs::symlink_metadata(&folder).map_or(true, |meta| !meta.is_dir()) {
        return Err(format!("{CARDS_RELATIVE} must be a regular folder"));
    }
    let mut bytes =
        serde_json::to_vec_pretty(card).map_err(|error| format!("cannot encode card: {error}"))?;
    bytes.push(b'\n');
    // The text a reader sees passes the secret patterns; commit IDs and digests are hex
    // fingerprints Hive computed, not project text, so they are left out of this check.
    let mut text = card.clone();
    text.root_commit = None;
    text.sources.clear();
    text.fingerprint.clear();
    hive_wiki::check_no_likely_credentials(&serde_json::to_vec(&text).unwrap_or_default())
        .map_err(|error| format!("the card was not written: {error}"))?;
    let mut staged = tempfile::Builder::new()
        .prefix(".card-")
        .tempfile_in(&folder)
        .map_err(|error| format!("cannot stage card: {error}"))?;
    staged
        .write_all(&bytes)
        .map_err(|error| format!("cannot stage card: {error}"))?;
    staged
        .persist(user_root.join(relative))
        .map_err(|error| format!("cannot publish {relative}: {}", error.error))?;
    Ok(())
}

/// Build a fresh card from the project folder.
fn build(input: &CardInput<'_>, folder: &Path) -> ProjectCard {
    let files = walk(folder);
    let mut sources = BTreeMap::new();
    let mut hashed = |relative: &str| {
        if let Some(digest) = hash_file(&folder.join(relative)) {
            sources.insert(relative.to_owned(), digest);
        }
    };
    let instructions = existing(folder, INSTRUCTIONS);
    for path in &instructions {
        hashed(path);
    }
    let mut stack = BTreeSet::new();
    for (manifest, language) in MANIFESTS {
        if folder.join(manifest).is_file() {
            stack.insert(format!("{language} ({manifest})"));
            hashed(manifest);
        }
    }
    let design = matching(&files, is_design);
    let schema = matching(&files, is_schema);
    design.iter().chain(&schema).for_each(|path| {
        if !path.ends_with('/') {
            hashed(path);
        }
    });
    let skills = skill_names(folder, &mut hashed);
    let mcp_servers = mcp_names(folder, &mut hashed);
    let purpose = READMES.iter().find_map(|name| {
        let path = folder.join(name);
        let text = fs::read(&path)
            .ok()
            .filter(|bytes| bytes.len() < 512 * 1024)?;
        hashed(name);
        first_paragraph(&String::from_utf8_lossy(&text))
    });
    let mut card = ProjectCard {
        schema_version: CARD_SCHEMA,
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        collection_id: input.collection_id.to_owned(),
        name: input.name.to_owned(),
        has_hive: folder.join(".hive/config/harness.toml").is_file()
            || folder.join(".hive/project.toml").is_file(),
        root_commit: super::root_commit(folder),
        purpose: purpose.filter(|text| safe(text)),
        stack: stack.into_iter().filter(|text| safe(text)).collect(),
        design: design.into_iter().filter(|text| safe(text)).collect(),
        schema: schema.into_iter().filter(|text| safe(text)).collect(),
        skills: skills.into_iter().filter(|text| safe(text)).collect(),
        mcp_servers: mcp_servers.into_iter().filter(|text| safe(text)).collect(),
        instructions,
        sources,
        fingerprint: String::new(),
    };
    card.sources.retain(|path, _| safe(path));
    card.fingerprint = card.computed_fingerprint();
    card
}

fn safe(text: &str) -> bool {
    hive_wiki::check_no_likely_credentials(text.as_bytes()).is_ok()
}

fn existing(folder: &Path, candidates: &[&str]) -> Vec<String> {
    candidates
        .iter()
        .filter(|relative| {
            fs::symlink_metadata(folder.join(relative)).is_ok_and(|meta| meta.is_file())
        })
        .map(|relative| (*relative).to_owned())
        .collect()
}

fn hash_file(path: &Path) -> Option<String> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_HASHED_BYTES {
        return None;
    }
    fs::read(path).ok().map(|bytes| sha256_digest(&bytes))
}

/// Project-relative paths (folders end with `/`) up to three levels down, sorted. Hidden,
/// dependency and build folders and symlinks are never followed.
fn walk(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut queue = vec![(PathBuf::new(), 0_usize)];
    let mut visited = 0_usize;
    while let Some((relative, depth)) = queue.pop() {
        let Ok(entries) = fs::read_dir(folder.join(&relative)) else {
            continue;
        };
        let mut entries = entries.flatten().collect::<Vec<_>>();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            visited += 1;
            if visited > MAX_VISITED {
                found.sort();
                return found;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let child = relative.join(&name);
            let text = child.to_string_lossy().replace('\\', "/");
            if kind.is_dir() {
                if name.starts_with('.') || SKIPPED_DIRS.contains(&name.as_str()) {
                    continue;
                }
                found.push(format!("{text}/"));
                if depth + 1 < MAX_DEPTH {
                    queue.push((child, depth + 1));
                }
            } else if kind.is_file() {
                found.push(text);
            }
        }
    }
    found.sort();
    found
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn is_design(path: &str) -> bool {
    let name = file_name(path);
    if path.ends_with('/') {
        return matches!(name, "styles" | "design-tokens" | "tokens");
    }
    matches!(
        name,
        "DESIGN.md"
            | "design.md"
            | "design-tokens.json"
            | "tokens.json"
            | "tokens.css"
            | "theme.json"
    ) || name.starts_with("tailwind.config.")
}

fn is_schema(path: &str) -> bool {
    let name = file_name(path);
    if path.ends_with('/') {
        return name == "migrations";
    }
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
        || matches!(name, "schema.prisma" | "schema.graphql")
        || name.starts_with("drizzle.config.")
}

fn matching(files: &[String], keep: fn(&str) -> bool) -> Vec<String> {
    files
        .iter()
        .filter(|path| keep(path))
        // A file inside a listed folder (migrations/001.sql) is covered by the folder.
        .filter(|path| {
            !files.iter().any(|other| {
                other.ends_with('/')
                    && other != *path
                    && path.starts_with(other.as_str())
                    && keep(other)
            })
        })
        .take(MAX_LISTED)
        .cloned()
        .collect()
}

fn skill_names(folder: &Path, hashed: &mut impl FnMut(&str)) -> Vec<String> {
    let mut names = BTreeSet::new();
    for skills in SKILL_FOLDERS {
        let Ok(entries) = fs::read_dir(folder.join(skills)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = format!("{skills}/{name}/SKILL.md");
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && folder.join(&relative).is_file()
            {
                hashed(&relative);
                names.insert(name);
            }
        }
    }
    names.into_iter().take(MAX_LISTED).collect()
}

fn mcp_names(folder: &Path, hashed: &mut impl FnMut(&str)) -> Vec<String> {
    let mut names = BTreeSet::new();
    for (relative, key) in MCP_FILES {
        let path = folder.join(relative);
        if fs::symlink_metadata(&path).map_or(true, |meta| {
            !meta.is_file() || meta.len() > MAX_HASHED_BYTES
        }) {
            continue;
        }
        hashed(relative);
        let Ok(value) = serde_json::from_slice::<Value>(&fs::read(&path).unwrap_or_default())
        else {
            continue;
        };
        if let Some(servers) = value[*key].as_object() {
            names.extend(servers.keys().cloned());
        }
    }
    names.into_iter().take(MAX_LISTED).collect()
}

/// The first prose paragraph of a README: headings, badges, HTML, tables and code are skipped.
fn first_paragraph(text: &str) -> Option<String> {
    let mut in_code = false;
    let mut paragraph: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        let skipped = in_code
            || line.starts_with('#')
            || line.starts_with('<')
            || line.starts_with("![")
            || line.starts_with("[![")
            || line.starts_with('|')
            || line.starts_with("---")
            || line.starts_with('>');
        if line.is_empty() || skipped {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        paragraph.push(line);
    }
    let joined = paragraph.join(" ");
    let joined = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.is_empty() {
        return None;
    }
    Some(if joined.chars().count() > MAX_PURPOSE_CHARS {
        let cut = joined
            .chars()
            .take(MAX_PURPOSE_CHARS - 1)
            .collect::<String>();
        format!("{}…", cut.trim_end())
    } else {
        joined
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::write(
            root.join("README.md"),
            "# Orireki\n\n![badge](x)\n\nA travel diary app that keeps routes.\n\n## More\n",
        )
        .unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join("DESIGN.md"), "tokens").unwrap();
        fs::create_dir_all(root.join("db/migrations")).unwrap();
        fs::write(root.join("db/migrations/001.sql"), "create table a();").unwrap();
        fs::write(root.join("schema.prisma"), "model A {}").unwrap();
        fs::create_dir_all(root.join(".claude/skills/deploy")).unwrap();
        fs::write(root.join(".claude/skills/deploy/SKILL.md"), "x").unwrap();
        fs::write(
            root.join(".mcp.json"),
            r#"{"mcpServers":{"supabase":{"env":{"TOKEN":"ghp_secretvalue"}}}}"#,
        )
        .unwrap();
        fs::write(root.join("AGENTS.md"), "rules").unwrap();
        folder
    }

    fn input(folder: &Path) -> CardInput<'_> {
        CardInput {
            collection_id:
                "collection-0000000000000000000000000000000000000000000000000000000000000001",
            name: "orireki",
            folder: Some(folder),
        }
    }

    #[test]
    fn card_lists_paths_and_names_only() {
        let folder = project();
        let card = build(&input(folder.path()), folder.path());
        assert_eq!(
            card.purpose.as_deref(),
            Some("A travel diary app that keeps routes.")
        );
        assert_eq!(card.stack, vec!["Node.js (package.json)"]);
        assert_eq!(card.design, vec!["DESIGN.md"]);
        assert_eq!(card.schema, vec!["db/migrations/", "schema.prisma"]);
        assert_eq!(card.skills, vec!["deploy"]);
        assert_eq!(card.mcp_servers, vec!["supabase"]);
        assert_eq!(card.instructions, vec!["AGENTS.md"]);
        let bytes = serde_json::to_vec(&card).unwrap();
        hive_wiki::check_no_likely_credentials(&bytes).expect("no secret in the card");
        assert!(card.sources.contains_key(".mcp.json"));
    }

    #[test]
    fn changed_evidence_makes_the_card_stale_then_current() {
        let folder = project();
        let home = tempfile::tempdir().unwrap();
        let first = refresh(home.path(), &input(folder.path())).unwrap();
        assert_eq!(first.status, "built");
        assert_eq!(
            refresh(home.path(), &input(folder.path())).unwrap().status,
            "current"
        );
        fs::write(folder.path().join("schema.prisma"), "model B {}").unwrap();
        assert_eq!(
            refresh(home.path(), &input(folder.path())).unwrap().status,
            "rebuilt-stale"
        );
    }

    #[test]
    fn readme_purpose_is_short_prose() {
        assert_eq!(
            first_paragraph("# T\n\n```\ncode\n```\n\nHello\nworld\n"),
            Some("Hello world".to_owned())
        );
        assert_eq!(first_paragraph("# only heading\n"), None);
        let long = "a".repeat(400);
        assert_eq!(
            first_paragraph(&long).unwrap().chars().count(),
            MAX_PURPOSE_CHARS
        );
    }
}
