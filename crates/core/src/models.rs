use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Models by host, then by kind of work.
pub type Models = BTreeMap<String, BTreeMap<String, String>>;

/// The models that Hive suggests: the newest table that was fetched, or the one built in.
pub fn suggested(hive: &Path) -> Models {
    let fetched = fs::read_to_string(file(hive)).ok().and_then(|text| read(&text));
    fetched.or_else(|| read(include_str!("../../../models/table.json"))).unwrap_or_default()
}

/// Keeps a fetched table. It comes over the network, so it may hold names and nothing else.
pub fn keep(hive: &Path, text: &str) -> Result<(), String> {
    read(text).ok_or("the table of models is not one")?;
    let file = file(hive);
    let next = file.with_extension(format!("{}.next", std::process::id()));
    fs::create_dir_all(hive.join("local"))
        .and_then(|()| fs::write(&next, text))
        .and_then(|()| fs::rename(&next, &file))
        .map_err(|e| format!("{}: {e}", file.display()))
}

fn read(text: &str) -> Option<Models> {
    let models: Models = serde_json::from_str(text).ok()?;
    let plain = |name: &String| {
        let letters = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
        (1..=64).contains(&name.len()) && name.chars().all(letters)
    };
    let fits = |(host, kinds): (&String, &BTreeMap<String, String>)| {
        plain(host) && kinds.iter().all(|(kind, model)| plain(kind) && plain(model))
    };
    (!models.is_empty() && models.iter().all(fits)).then_some(models)
}

fn file(hive: &Path) -> PathBuf {
    hive.join("local").join("models.json")
}
