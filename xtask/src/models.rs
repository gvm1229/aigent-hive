//! Keeps the table of suggested models current from the providers' own lists.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::output;

type Table = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Families {
    pages: BTreeMap<String, String>,
    family: Vec<Family>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Family {
    host: String,
    kind: String,
    page: String,
    id: String,
    /// The maintainer's hold: this version, until one appears that is not in `skip`.
    stay: Option<String>,
    #[serde(default)]
    skip: Vec<String>,
}

/// Reads the pages and writes the table. A family that a page no longer names keeps its model, and
/// the run fails so that somebody looks.
pub fn update(root: &Path) -> Result<(), String> {
    let folder = root.join("models");
    let read =
        |name: &str| fs::read_to_string(folder.join(name)).map_err(|e| format!("{name}: {e}"));
    let families: Families = toml::from_str(&read("families.toml")?).map_err(|e| e.to_string())?;
    let mut pages = BTreeMap::new();
    for (name, address) in &families.pages {
        let arguments = ["-fsSL", "--proto", "=https", "--max-time", "60", address];
        pages.insert(name.as_str(), output(root, "curl", &arguments)?);
    }
    let old = read("table.json").ok().and_then(|text| serde_json::from_str(&text).ok());
    let (table, missing) = choose(&families.family, &pages, &old.unwrap_or_default());
    let text = serde_json::to_string_pretty(&table).map_err(|e| e.to_string())?;
    fs::write(folder.join("table.json"), text + "\n").map_err(|e| e.to_string())?;
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("no model found for: {}", missing.join(", ")))
    }
}

/// The table for these pages, and the families that no page names.
pub fn choose_from(families: &str, page: &str, old: &str) -> Result<(String, Vec<String>), String> {
    let families: Families = toml::from_str(families).map_err(|e| e.to_string())?;
    let pages = families.pages.keys().map(|name| (name.as_str(), page.to_owned())).collect();
    let old = serde_json::from_str(old).map_err(|e| e.to_string())?;
    let (table, missing) = choose(&families.family, &pages, &old);
    Ok((serde_json::to_string(&table).map_err(|e| e.to_string())?, missing))
}

fn choose(
    families: &[Family],
    pages: &BTreeMap<&str, String>,
    old: &Table,
) -> (Table, Vec<String>) {
    let (mut table, mut missing) = (Table::new(), Vec::new());
    for family in families {
        let page = pages.get(family.page.as_str()).map_or("", String::as_str);
        let found = versions(page, &family.id).into_iter();
        let newest = found
            .filter(|one| !family.skip.iter().any(|skip| same(skip, one)))
            .max_by_key(|v| parts(v));
        let held = family
            .stay
            .as_ref()
            .filter(|stay| newest.as_ref().is_none_or(|newest| parts(newest) <= parts(stay)));
        let before = old.get(&family.host).and_then(|kinds| kinds.get(&family.kind));
        let id = match held.or(newest.as_ref()) {
            Some(version) => {
                // The page decides how a version is written, such as 5-6 or 6.1.
                let dash = family.host == "claude";
                let version = if dash { version.replace('.', "-") } else { version.clone() };
                Some(family.id.replace("{}", &version))
            }
            None => {
                missing.push(format!("{} {}", family.host, family.kind));
                before.cloned()
            }
        };
        if let Some(id) = id {
            table.entry(family.host.clone()).or_default().insert(family.kind.clone(), id);
        }
    }
    (table, missing)
}

/// Every version of a family on a page. Only digits count, so nothing else of the page gets
/// into the table, and a longer name such as one with a date is another model.
fn versions(page: &str, id: &str) -> Vec<String> {
    let Some((start, end)) = id.split_once("{}") else { return Vec::new() };
    let found = page.match_indices(start).filter_map(|(at, _)| {
        let rest = &page[at + start.len()..];
        let length = rest.find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
        let version = rest[..length.unwrap_or(rest.len())].trim_end_matches(['-', '.']);
        let after = rest[version.len()..].strip_prefix(end)?;
        let whole = !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-');
        let small = parts(version).iter().all(|part| *part < 100);
        (whole && small && !version.is_empty()).then(|| version.to_owned())
    });
    found.collect()
}

fn same(one: &str, other: &str) -> bool {
    parts(one) == parts(other)
}

fn parts(version: &str) -> Vec<u32> {
    version.split(['.', '-']).map(|part| part.parse().unwrap_or(u32::MAX)).collect()
}
