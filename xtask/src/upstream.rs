//! The texts from other projects that Hive's skills build on, and the list that says which.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{output, run};

const HEAD: &str =
    "# Text from other projects that Hive's skills build on. `cargo xtask upstream check` compares
# the files with this list. `cargo xtask upstream update` fetches the newest ones, and a person
# reviews the difference in a pull request.

";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    source: Vec<Source>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    /// On GitHub, as `owner/name`.
    repository: String,
    license: String,
    #[serde(default)]
    commit: String,
    /// Each file with the id Git gives its content.
    files: BTreeMap<String, String>,
}

/// Every file must be there and be exactly what the list says.
pub fn check(root: &Path) -> Result<(), String> {
    let mut problems = Vec::new();
    for source in read(root)?.source {
        for (path, id) in &source.files {
            let file = format!("upstream/{}/{path}", source.name);
            match identity(root, &file) {
                Ok(found) if found == *id => {}
                Ok(_) => problems.push(format!("{file} is not what upstream/lock.toml lists")),
                Err(_) => problems.push(format!("{file} is missing")),
            }
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) }
}

/// Fetches every file at the newest commit of its project.
pub fn update(root: &Path) -> Result<(), String> {
    let mut lock = read(root)?;
    for source in &mut lock.source {
        let address = format!("https://github.com/{}", source.repository);
        let head = output(root, "git", &["ls-remote", &address, "HEAD"])?;
        let commit = head.split_whitespace().next().ok_or("no commit")?.to_owned();
        for (path, id) in &mut source.files {
            let file = format!("upstream/{}/{path}", source.name);
            let from =
                format!("https://raw.githubusercontent.com/{}/{commit}/{path}", source.repository);
            let folder = root.join(&file);
            let folder = folder.parent().ok_or("no folder")?;
            fs::create_dir_all(folder).map_err(|e| format!("{file}: {e}"))?;
            run(root, "curl", &["-fsSL", "--proto", "=https", "-o", &file, &from])?;
            *id = identity(root, &file)?;
        }
        println!("{} at {commit}", source.name);
        source.commit = commit;
    }
    let text = toml::to_string(&lock).map_err(|e| e.to_string())?;
    fs::write(root.join("upstream/lock.toml"), format!("{HEAD}{text}")).map_err(|e| e.to_string())
}

fn read(root: &Path) -> Result<Lock, String> {
    let file = root.join("upstream/lock.toml");
    let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

fn identity(root: &Path, file: &str) -> Result<String, String> {
    Ok(output(root, "git", &["hash-object", "--no-filters", file])?.trim().to_owned())
}
