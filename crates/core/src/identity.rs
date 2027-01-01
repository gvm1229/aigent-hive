use std::fs;
use std::path::{Path, PathBuf};

/// The names a project goes by, the best one first.
///
/// The address it was cloned from is the same on every computer, so that comes first. The
/// folder is always the last, which keeps what was saved before the project had an address.
pub fn project_names(root: &Path) -> Vec<String> {
    let address = git_config(root).and_then(|file| fs::read_to_string(file).ok());
    let address = address.as_deref().and_then(origin).and_then(cleaned);
    let shared = address.map(|address| {
        let name = address.rsplit('/').next().unwrap_or("").to_owned();
        named(&name, &address)
    });
    shared.into_iter().chain([folder_name(root)]).collect()
}

/// A short name for a text, the same on every computer.
pub fn text_id(text: &str) -> String {
    format!("{:016x}", fnv1a(text.trim().as_bytes()))
}

/// A readable name for a folder that no other folder has.
pub(crate) fn folder_name(root: &Path) -> String {
    let name = root.file_name().map_or("root".into(), |n| n.to_string_lossy());
    named(&name, &root.to_string_lossy())
}

fn named(name: &str, whole: &str) -> String {
    let name: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    format!("{name}-{:016x}", fnv1a(whole.as_bytes()))
}

fn git_config(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    if git.is_dir() {
        return Some(git.join("config"));
    }
    let link = fs::read_to_string(git).ok()?;
    Some(root.join(link.trim().strip_prefix("gitdir:")?.trim()).join("config"))
}

/// The `url` of the remote called origin.
fn origin(config: &str) -> Option<&str> {
    let mut inside = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[remote \"origin\"]";
        } else if inside
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == "url"
        {
            return Some(value.trim());
        }
    }
    None
}

/// The address without its protocol, sign-in name and ending, so that every way to clone one
/// repository gives the same text. A folder on this computer is no address.
fn cleaned(url: &str) -> Option<String> {
    let (address, scheme) = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => (rest, true),
        None => (url, false),
    };
    let host_end = address.find(['/', ':'])?;
    // Only `user@host:path` has an address without a protocol. `C:\x` and `../x` have not.
    if !scheme && !address[..host_end].contains(['@', '.']) || address.starts_with('.') {
        return None;
    }
    let address = address.rsplit_once('@').map_or(address, |(_, rest)| rest);
    let address = address.replace(':', "/").to_lowercase();
    let address = address.trim_end_matches('/').trim_end_matches(".git");
    Some(address.to_owned())
}

/// A hash that never changes between Rust versions, unlike the standard library's.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
