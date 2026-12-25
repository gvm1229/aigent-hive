//! Hive's own pages under `.hive/` that the three-way merge never covered (OV170-313).
//!
//! An upgrade replaces a page only when its bytes are one of the published editions. An edited
//! `.hive/.gitignore` only gains the missing rules; an edited README stays as it is.
use super::{lf_line_ends, read_full_optional, sync, UpdateError};
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use std::path::Path;

const IGNORE_PATH: &str = ".hive/.gitignore";

/// One page: its path, the current bytes and every published edition, oldest first (LF
/// digests). Append the new digest when a page changes; never remove one.
struct Page {
    path: &'static str,
    current: &'static [u8],
    published: &'static [&'static str],
}

const PAGES: [Page; 3] = [
    Page {
        path: IGNORE_PATH,
        current: include_bytes!("../../../../harness/template/.hive/.gitignore"),
        published: &[
            "sha256:6ebe35175150c9b7fd2a5705d531aeb9310f8e0235422bbebe6b73ab742de8e8",
            "sha256:76faef75a0afe0039364b75b54d73b8863f55b0584227352619f2518da2befff",
            "sha256:3ff6592f712e6020baca79b0467b8c03eecaa705748faf27c081b63d6c0d262f",
            "sha256:179397e4107fcb2da0a2cae858517b9ee0de5dbfc34f4bb025f4bc21e16f05fa",
            "sha256:b1cc1defd0faeb609f73c760973b64381e9365b637c8225579d4d48a943aa49e",
        ],
    },
    Page {
        path: ".hive/README.md",
        current: include_bytes!("../../../../harness/template/.hive/README.md"),
        published: &[
            "sha256:8d2552ee12e1e0161d6c0f5ff0a73e6dcbfb9d0a649a709190ef74c578fa4d58",
            "sha256:4f721d4f8d0b821075c27f0e38a6eada345ebc840ee4077fb6efbf9bfcd488c5",
            "sha256:64973f1d6909f2cb252ebddf71b06182a46fdf10737931a03a6dcc7e9dea992f",
            "sha256:6d39b690b473a91eccfcd42f29e833373c3d14cbe7e1b122370e6659294c8038",
            "sha256:dd7c342ce65b8df4028ad3697a0e7bf6e43d113fe4082cd5b54d99ce5c2bd201",
        ],
    },
    Page {
        path: ".hive/team/roles/README.md",
        current: include_bytes!("../../../../harness/template/.hive/team/roles/README.md"),
        published: &[
            "sha256:3ef8208c466e0b625e005f5efd002d9d7bff019732fd6ef969b97f3ae2e2e0a8",
            "sha256:c82dac9fbb43eee036e1749b5146d9bce960a7cdb4ca122e562c43818d891027",
            "sha256:dcf5acd32e4278deecf6ef9398e93e85b5d87ca4f15dcc363bddf7ce9e7d50bb",
            "sha256:4d3ada287037b5b14f2fc9265410bf79e47463afc4bdfc2ab7823c8e3d337e6d",
        ],
    },
];

/// The pages an upgrade writes, with their new bytes in the file's own line ends.
pub(super) fn pending(target: &Dir) -> Result<Vec<(&'static str, Vec<u8>)>, UpdateError> {
    let mut writes = Vec::new();
    for page in &PAGES {
        let local = read_full_optional(target, Path::new(page.path))?;
        let next = match &local {
            // A missing README is a compact project's lazy file; only the ignore rules return.
            None if page.path == IGNORE_PATH => Some(lf_line_ends(page.current.to_vec())),
            None => None,
            Some(local) => {
                let crlf = local.windows(2).any(|pair| pair == b"\r\n");
                let normalized = lf_line_ends(local.clone());
                let current = lf_line_ends(page.current.to_vec());
                if normalized == current {
                    None
                } else if page
                    .published
                    .contains(&sha256_digest(&normalized).as_str())
                {
                    Some(with_line_ends(current, crlf))
                } else if page.path == IGNORE_PATH {
                    add_missing_rules(local, &current, crlf)
                } else {
                    None
                }
            }
        };
        if let Some(next) = next {
            writes.push((page.path, next));
        }
    }
    Ok(writes)
}

fn with_line_ends(bytes: Vec<u8>, crlf: bool) -> Vec<u8> {
    if !crlf {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    for byte in bytes {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

/// The user's bytes, then each Hive rule they lack. A rule the user negated (`!rule`) stays off.
fn add_missing_rules(local: &[u8], current: &[u8], crlf: bool) -> Option<Vec<u8>> {
    let lines: Vec<&[u8]> = local
        .split(|byte| *byte == b'\n')
        .map(<[u8]>::trim_ascii_end)
        .collect();
    let missing: Vec<&[u8]> = current
        .split(|byte| *byte == b'\n')
        .filter(|rule| !rule.is_empty() && !rule.starts_with(b"#"))
        .filter(|rule| {
            !lines
                .iter()
                .any(|line| line == rule || line.strip_prefix(b"!") == Some(*rule))
        })
        .collect();
    if missing.is_empty() {
        return None;
    }
    let end: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    let mut out = local.to_vec();
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.extend_from_slice(end);
    }
    for rule in missing {
        out.extend_from_slice(rule);
        out.extend_from_slice(end);
    }
    Some(out)
}

/// Whether Git already tracks a mediation record, which no ignore rule can hide. Hive never
/// changes the index or deletes the files.
pub(crate) fn mediation_tracked(target: &Path) -> bool {
    sync::git(target, &["ls-files", "--", ".hive/mediation"]).is_some_and(|out| !out.is_empty())
}

/// The one line an upgrade result adds for tracked mediation records.
pub(super) const TRACKED_NOTICE: &str = "; Git already tracks files under .hive/mediation/, which .hive/.gitignore cannot hide: ask the user whether to untrack them (Hive changed nothing in Git)";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_current_page_is_the_newest_published_edition() {
        for page in &PAGES {
            assert_eq!(
                page.published.last().copied(),
                Some(sha256_digest(&lf_line_ends(page.current.to_vec())).as_str()),
                "{}: append the new digest to its published list",
                page.path
            );
        }
    }

    #[test]
    fn a_negated_rule_is_not_added_again() {
        let current = b"/mediation/\n/backups/\n";
        assert_eq!(
            add_missing_rules(b"!/mediation/\n/backups/", current, false),
            None
        );
        assert_eq!(
            add_missing_rules(b"mine", current, false).unwrap(),
            b"mine\n/mediation/\n/backups/\n"
        );
    }
}
