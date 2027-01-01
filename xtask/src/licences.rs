//! The licences of everything that is built into the program, as they ask to go along with it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::output;

const HEAD: &str = "Aigent Hive is licensed under Apache-2.0, see LICENSE. The program also contains \
the following software, each under its own licence, and the standard library of Rust (MIT or \
Apache-2.0, https://www.rust-lang.org). It also carries texts from im-not-ai, \
oh-my-claudecode, hallmark (MIT), anthropics/skills and impeccable (Apache-2.0), and writes their \
licences beside each skill that uses them.\n";

/// Names, versions and licence texts of every crate in the program, on any platform.
pub fn third_party(root: &Path) -> Result<String, String> {
    let text = output(root, "cargo", &["metadata", "--format-version", "1", "--locked"])?;
    let all: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();

    let packages: BTreeMap<String, Value> =
        list(&all["packages"]).into_iter().map(|one| (text(&one["id"]), one)).collect();
    let mut needs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for node in list(&all["resolve"]["nodes"]) {
        // A kind of null is an ordinary dependency. Those for tests and builds do not ship.
        let ships =
            |one: &&Value| list(&one["dep_kinds"]).iter().any(|kind| kind["kind"].is_null());
        let found = list(&node["deps"]);
        let found = found.iter().filter(ships).map(|one| text(&one["pkg"]));
        needs.insert(text(&node["id"]), found.collect());
    }
    let program = packages.iter().find(|(_, one)| one["name"] == "hive").ok_or("no crate hive")?;
    let mut seen = BTreeSet::new();
    let mut next = vec![program.0.clone()];
    while let Some(id) = next.pop() {
        if seen.insert(id.clone()) {
            next.extend(needs.get(&id).into_iter().flatten().cloned());
        }
    }
    let mut parts = BTreeMap::new();
    for one in seen.iter().filter_map(|id| packages.get(id)).filter(|one| !one["source"].is_null())
    {
        let name =
            format!("{} {} ({})", text(&one["name"]), text(&one["version"]), text(&one["license"]));
        let file = text(&one["manifest_path"]);
        let found = texts(Path::new(&file).parent().ok_or("no folder")?)?;
        if found.is_empty() {
            return Err(format!("{name} brings no licence text; find out what it asks for"));
        }
        parts.insert(name, found);
    }
    let parts = parts.iter().map(|(name, text)| format!("\n{}\n{name}\n\n{text}", "=".repeat(78)));
    Ok(HEAD.to_owned() + &parts.collect::<String>())
}

fn texts(folder: &Path) -> Result<String, String> {
    let entries = fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut files: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    files.sort();
    let mut all = String::new();
    for file in files.iter().filter(|file| file.is_file()) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let starts = ["licence", "license", "copying", "notice", "unlicense"];
        if starts.iter().any(|start| name.starts_with(start)) {
            let text = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
            all.push_str(String::from_utf8_lossy(&text).trim());
            all.push_str("\n\n");
        }
    }
    Ok(all)
}
