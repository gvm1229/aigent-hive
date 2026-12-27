//! Whether a text names a folder of the user (OV170-412).
//!
//! Sync sends the words of the user as they are. A page or fact that names a folder therefore
//! stays on this computer whole: changing the text silently would be worse than not sending it.

use crate::collection::CollectionRegistry;
use std::path::Path;

/// First folders on a drive that belong to the system or to an example, not to a person.
const NOT_OWN: [&str; 5] = [
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "path",
];
/// Places below which a folder names a person, a disk or a project.
const OWN: [&str; 5] = ["/Users/", "/home/", "/root/", "/Volumes/", "/mnt/"];

/// The folders Hive knows on this computer, in the form [`plain`] gives a text.
pub(super) struct OwnFolders(Vec<String>);

impl OwnFolders {
    pub(super) fn new(user_root: &Path, registry: &CollectionRegistry) -> Self {
        let known = registry.collections.iter().flat_map(|collection| {
            let extra = collection.extra_locators.iter();
            collection.local_locator.iter().chain(extra)
        });
        let mut folders = vec![plain(&user_root.to_string_lossy())];
        folders.extend(known.map(|folder| plain(folder)));
        for folder in &mut folders {
            // Windows writes a resolved path as `\\?\C:\...`.
            if let Some(rest) = folder.strip_prefix("/?/") {
                *folder = rest.to_owned();
            }
            // macOS has two names for these: `/private/var/x` is also `/var/x`, and a text may use
            // either. The short one is found inside the long one too.
            for system in ["/private/var/", "/private/tmp/", "/private/etc/"] {
                if folder.starts_with(system) {
                    folder.drain(.."/private".len());
                }
            }
            folder.truncate(folder.trim_end_matches('/').len());
        }
        // A whole disk as the folder would match every path on it.
        folders.retain(|folder| folder.len() > 3);
        Self(folders)
    }

    pub(super) fn named_in(&self, text: &[u8]) -> bool {
        let text = String::from_utf8_lossy(text);
        let plain = plain(&text);
        self.0.iter().any(|folder| {
            plain.match_indices(folder.as_str()).any(|(at, _)| {
                let next = plain[at + folder.len()..].chars().next();
                next.is_none_or(|next| !next.is_alphanumeric() && !"-_".contains(next))
            })
        }) || names_a_place(&text)
    }
}

/// One spelling for `C:\a`, `C:\\a` (escaped in a file header) and `c:/A`.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut after_backslash = false;
    for letter in text.chars() {
        if letter != '\\' {
            plain.extend(letter.to_lowercase());
        } else if !after_backslash {
            plain.push('/');
        }
        after_backslash = letter == '\\';
    }
    plain
}

fn is_name(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '.' | '_' | '-')
}

/// A place on a disk that is a person's own, also one of another computer.
fn names_a_place(text: &str) -> bool {
    if text.contains("file://") {
        return true;
    }
    let mut before = None;
    for (at, letter) in text.char_indices() {
        let rest = &text[at..];
        // Inside a word, a web address or a longer path nothing starts.
        let starts =
            before.is_none_or(|b: char| !b.is_ascii_alphanumeric() && !"._-/\\~%$})".contains(b));
        if starts
            && (drive(rest)
                || server(rest)
                || OWN.iter().any(|place| {
                    let git_bash = |rest: &str| {
                        // `/c/Users/me`, as Git for Windows writes it.
                        let mut letters = rest.chars();
                        letters.next() == Some('/')
                            && letters.next().is_some_and(|c| c.is_ascii_alphabetic())
                            && letters.as_str().starts_with("/Users/")
                    };
                    rest.strip_prefix(place)
                        .is_some_and(|rest| rest.starts_with(is_name))
                        || (letter == '/' && git_bash(rest))
                }))
        {
            return true;
        }
        before = Some(letter);
    }
    false
}

/// `C:\work`, `C:\\work` or `C:/work`.
fn drive(text: &str) -> bool {
    let mut letters = text.chars();
    if !letters.next().is_some_and(|c| c.is_ascii_alphabetic()) || letters.next() != Some(':') {
        return false;
    }
    let rest = letters.as_str();
    let path = rest.trim_start_matches(['\\', '/']);
    if path.len() == rest.len() || !path.starts_with(is_name) {
        return false;
    }
    let end = path.find(['\\', '/', '\n', '"', '`']).unwrap_or(path.len());
    let first = path[..end].trim().to_lowercase();
    if first == "users" {
        // `C:\Users\<name>` is an example.
        return path[end..]
            .trim_start_matches(['\\', '/'])
            .starts_with(is_name);
    }
    !NOT_OWN.contains(&first.as_str())
}

/// `\\server\share`, also escaped.
fn server(text: &str) -> bool {
    let name = text.trim_start_matches('\\');
    if !matches!(text.len() - name.len(), 2 | 4) {
        return false;
    }
    let share = name.trim_start_matches(is_name);
    name.len() - share.len() >= 2
        && share.starts_with('\\')
        && share.trim_start_matches('\\').starts_with(is_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(list: &[&str]) -> OwnFolders {
        OwnFolders(list.iter().map(|folder| plain(folder)).collect())
    }

    #[test]
    fn a_folder_of_a_person_is_found_in_every_spelling() {
        for text in [
            r"The code is in C:\Users\someone\app.",
            r#"summary: "in C:\\Users\\someone\\app""#,
            "D:/work/client",
            "D:\\작업\\고객",
            "`/Users/someone/app`",
            "(/home/someone/app)",
            "/mnt/c/Users/someone",
            "/c/Users/someone",
            "/Volumes/Backup/photos",
            r"\\office\shared\plans",
            "file:///srv/app",
            "<code>/home/someone/app</code>",
            "위치는 C:\\일\\앱, 폴더:/Users/someone",
        ] {
            assert!(folders(&[]).named_in(text.as_bytes()), "{text}");
        }
    }

    #[test]
    fn ordinary_text_stays_shareable() {
        for text in [
            "https://example.com/Users/list and https://example.com/home/me",
            "GET /users/42 returns one user; /api/home/page too",
            "src/home/page.rs and ./home/x",
            "Write to `~/.hive/config` or `$HOME/x`",
            "/etc/hosts, /usr/local/bin and /opt/tool",
            r"C:\Windows\System32 and C:\Program Files\Git\bin",
            r"for example C:\path\to\file or C:\Users\<name>",
            "/Users/<name> and /home/{user}",
            "ratio 1:2, 5/6, TCP/IP, C: drive",
            r"a regular expression \\d+\s and a table row \\ end",
            "",
        ] {
            assert!(!folders(&[]).named_in(text.as_bytes()), "{text}");
        }
    }

    #[test]
    fn the_folders_hive_knows_count_wherever_they_are() {
        let known = folders(&["/srv/data/app", r"E:\Code"]);
        for text in ["see /srv/data/app/x", "/srv/data/app", r"e:\\code\\y"] {
            assert!(known.named_in(text.as_bytes()), "{text}");
        }
        assert!(!known.named_in(b"see /srv/data/apple"));
    }

    #[test]
    fn both_macos_names_of_a_known_folder_count() {
        let registry = CollectionRegistry {
            schema_version: 1,
            collections: Vec::new(),
        };
        for known in ["/private/var/folders/ab/work", "/var/folders/ab/work"] {
            let known = OwnFolders::new(Path::new(known), &registry);
            for text in [
                "in /var/folders/ab/work.",
                "in /private/var/folders/ab/work/x",
            ] {
                assert!(known.named_in(text.as_bytes()), "{text}");
            }
            assert!(!known.named_in(b"in /var/folders/ab/workshop"));
        }
    }
}
