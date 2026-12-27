//! What tells that a folder is the same project as a folder of another computer (OV170-411,
//! ADR-0036).
//!
//! Git only answers here; nothing is written into the project. Only digests leave this file. The
//! key mixes the first commit into the remote address, so somebody who sees the digest cannot
//! test guesses about a private repository without knowing its first commit.

use hive_core::sha256_digest;
use hive_wiki::project_link::ProjectEvidence;
use std::collections::BTreeSet;
use std::path::Path;

/// Merged histories can have several first commits. More are not needed to recognize one.
const MAX_ROOTS: usize = 8;
/// Hosts whose repository names ignore upper and lower case.
const FOLDING_HOSTS: [&str; 3] = ["github.com", "gitlab.com", "bitbucket.org"];

/// What Git says about the history around a folder.
enum History {
    /// First commits, and the folder inside its repository.
    Known(BTreeSet<String>, String),
    /// No repository, no commit, a shallow copy, or a folder Git does not track.
    None,
}

/// What can be said about the project in `folder`. `None` when Git does not answer, which says
/// nothing about the project.
pub(crate) fn evidence(folder: &Path) -> Option<ProjectEvidence> {
    let name = folder.file_name().map(|name| {
        let name = composed(&name.to_string_lossy().to_lowercase());
        digest(&["name", &name])
    });
    let mut found = ProjectEvidence {
        name,
        ..ProjectEvidence::default()
    };
    let History::Known(roots, inside) = history(folder)? else {
        return Some(found);
    };
    let remote = git(folder, &["remote", "get-url", "origin"])
        .and_then(|address| normalized_remote(address.trim()));
    for root in &roots {
        found.roots.insert(digest(&["root", root, &inside]));
        if let Some(remote) = &remote {
            found.keys.insert(digest(&["key", root, remote, &inside]));
        }
    }
    Some(found)
}

/// A shallow copy does not know its first commit, and a folder that Git does not track says
/// nothing about the repository around it.
fn history(folder: &Path) -> Option<History> {
    if folder
        .ancestors()
        .all(|above| above.join(".git").symlink_metadata().is_err())
    {
        return Some(History::None);
    }
    let place = git(
        folder,
        &["rev-parse", "--is-shallow-repository", "--show-prefix"],
    )?;
    let mut lines = place.lines();
    let shallow = lines.next()?.trim() != "false";
    let inside = lines.next().unwrap_or("").trim_end_matches('/').to_owned();
    if shallow || git(folder, &["rev-parse", "--verify", "--quiet", "HEAD:./"]).is_none() {
        return Some(History::None);
    }
    // Also the other branches: one without a common history, such as a branch for a website,
    // can be checked out for a while.
    let roots = git(
        folder,
        &[
            "rev-list",
            "--max-parents=0",
            "HEAD",
            "--branches",
            "--remotes=origin",
        ],
    )?;
    let mut roots = roots
        .lines()
        .map(str::trim)
        .filter(|line| {
            matches!(line.len(), 40 | 64) && line.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    roots.sort();
    roots.truncate(MAX_ROOTS);
    if roots.is_empty() {
        return Some(History::None);
    }
    Some(History::Known(roots.into_iter().collect(), inside))
}

fn git(folder: &Path, arguments: &[&str]) -> Option<String> {
    let mut command = crate::user_install::git_command();
    // A hook of another repository sets these for its own commands.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_PREFIX"] {
        command.env_remove(name);
    }
    let output = command
        .arg("-C")
        .arg(folder)
        .args(["-c", "core.fsmonitor=false"])
        .args(arguments)
        .output()
        .ok()?;
    let text = output.status.success().then_some(output.stdout)?;
    String::from_utf8(text).ok()
}

/// 64 hexadecimal digits. The parts cannot run into each other: none holds a zero byte.
fn digest(parts: &[&str]) -> String {
    let text = format!("hive-project-link-1\0{}", parts.join("\0"));
    sha256_digest(text.as_bytes())["sha256:".len()..].to_owned()
}

/// `host/path` of a remote address without user name, password, token or query. `None` for an
/// address that another computer can understand differently: a folder, a short host name from
/// the SSH settings, or an address inside one network.
fn normalized_remote(address: &str) -> Option<String> {
    let address = address.split(['?', '#']).next()?;
    let (host, path) = if let Some((scheme, rest)) = address.split_once("://") {
        let default_port = match scheme.to_ascii_lowercase().as_str() {
            "https" => ":443",
            "http" => ":80",
            "ssh" | "git+ssh" => ":22",
            "git" => ":9418",
            _ => return None,
        };
        let (host, path) = rest.split_once('/')?;
        let host = host.rsplit('@').next()?;
        let host = host.strip_suffix(default_port).unwrap_or(host);
        (host, path.trim_start_matches('/').to_owned())
    } else {
        // `user@host:path`. A Windows drive has one letter and no dot before the colon.
        let (host, path) = address.split_once(':')?;
        (host.rsplit('@').next()?, path.to_owned())
    };
    let host = host.to_ascii_lowercase();
    let name = host.split(':').next()?;
    let public_name = name.contains('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        && name.bytes().any(|byte| byte.is_ascii_alphabetic())
        && name.rsplit('.').next() != Some("local");
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let path = path.trim_end_matches('/');
    if !public_name || path.is_empty() || path.contains('\0') {
        return None;
    }
    let path = if FOLDING_HOSTS.contains(&name) {
        path.trim_start_matches('/').to_lowercase()
    } else {
        path.to_owned()
    };
    Some(format!("{host}/{path}"))
}

/// macOS can store a Korean folder name as separate letters. Join them, so the same name gives
/// the same digest on every system.
fn composed(name: &str) -> String {
    let mut text = String::new();
    for character in name.chars() {
        let last = text.chars().next_back().map_or(0, u32::from);
        let code = u32::from(character);
        let joined = match (last, code) {
            (0x1100..=0x1112, 0x1161..=0x1175) => {
                Some(0xAC00 + ((last - 0x1100) * 21 + (code - 0x1161)) * 28)
            }
            (0xAC00..=0xD7A3, 0x11A8..=0x11C2) if (last - 0xAC00).is_multiple_of(28) => {
                Some(last + (code - 0x11A7))
            }
            _ => None,
        };
        if let Some(joined) = joined.and_then(char::from_u32) {
            text.pop();
            text.push(joined);
        } else {
            text.push(character);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_repository_has_one_address_and_no_secret() {
        for address in [
            "https://github.com/Me/App.git",
            "https://me:ghp_token@github.com/me/app",
            "https://token@GitHub.com:443/me/app/?private_token=x",
            "git@github.com:me/app.git",
            "ssh://git@github.com:22/me/app.git/",
        ] {
            let found = normalized_remote(address);
            assert_eq!(found.as_deref(), Some("github.com/me/app"), "{address}");
        }
        assert_ne!(
            normalized_remote("https://git.example.org/Me/app"),
            normalized_remote("https://git.example.org/me/app")
        );
    }

    #[test]
    fn an_address_that_means_something_else_elsewhere_is_no_address() {
        for address in [
            "C:\\code\\app",
            "C:/code/app",
            "/srv/git/app.git",
            "../app",
            "file:///srv/git/app.git",
            "work:me/app.git",
            "git@localhost:me/app.git",
            "ssh://git@192.168.0.5/me/app.git",
            "http://nas.local/me/app.git",
            "https://github.com/",
            "",
        ] {
            assert_eq!(normalized_remote(address), None, "{address}");
        }
    }

    #[test]
    fn a_korean_name_from_a_mac_is_the_same_name() {
        assert_eq!(composed("\u{1112}\u{1161}\u{11AB}글 노트"), "한글 노트");
        assert_eq!(composed("plain-name"), "plain-name");
    }
}
