//! Merges `.agents/directives/00-hive-user.md` when it is not UTF-8 text (OV170-344).
//!
//! An editor or a shell can save the file in another encoding, or add a line in one. That never
//! stops an update:
//!
//! - A whole file in another encoding becomes UTF-8 text again. Only proof counts: a byte-order
//!   mark, or a Hive line that reads right in that encoding and in no earlier candidate.
//! - Any other text keeps its bytes. The merge sees each byte that is not UTF-8 as one unused
//!   character, so the user's lines come back exactly as they were.
//! - Binary content without a single Hive line is damage, and Hive's text is written again.
//!
//! The caller keeps a copy of the file whenever its bytes are replaced.
use encoding_rs::{Encoding, BIG5, EUC_KR, GBK, SHIFT_JIS, UTF_16BE, UTF_16LE, WINDOWS_1252};
use hive_update::{three_way_merge_hive_directive, MergeDisposition, MergeOutcome, UpdateError};
use std::collections::BTreeSet;
use std::path::Path;

/// Report reason for a directive that is written again as UTF-8 text.
pub(super) const REWRITTEN: &str = "not-utf-8-text-rewritten";

/// The encodings Windows and older editors save text in.
const ENCODINGS: [&Encoding; 7] = [
    UTF_16LE,
    UTF_16BE,
    EUC_KR,
    SHIFT_JIS,
    GBK,
    BIG5,
    WINDOWS_1252,
];

/// Merges the directive. The second value tells that the file was not kept as it was stored, so
/// its old bytes need a copy.
pub(super) fn merge(
    path: &Path,
    base: Option<&[u8]>,
    local: Option<&[u8]>,
    incoming: Option<&[u8]>,
) -> Result<(MergeOutcome, bool), UpdateError> {
    let plain = |local: Option<&[u8]>| three_way_merge_hive_directive(path, base, local, incoming);
    let (Some(base_bytes), Some(stored), Some(new)) = (base, local, incoming) else {
        return plain(local).map(|merged| (merged, false));
    };
    let is_text = std::str::from_utf8(stored).is_ok();
    if is_text && !stored.contains(&0) {
        return plain(local).map(|merged| (merged, false));
    }
    let hive = hive_lines(base_bytes, new);
    if let Some(text) = decode(stored, &hive) {
        return plain(Some(text.as_bytes())).map(|merged| (merged, true));
    }
    if stored.contains(&0) && !shares_a_line(stored, &hive) {
        let written = MergeOutcome {
            bytes: Some(new.to_vec()),
            disposition: MergeDisposition::IncomingReplace,
            omitted_incoming_hunks: 0,
            local_priority: false,
        };
        return Ok((written, true));
    }
    if is_text {
        return plain(local).map(|merged| (merged, false));
    }
    let merged = Marks::unused_in(&[stored, base_bytes, new]).and_then(|marks| {
        let mut merged = plain(Some(marks.hide(stored).as_bytes())).ok()?;
        merged.bytes = merged.bytes.map(|bytes| marks.restore(&bytes));
        Some(merged)
    });
    // Too large to compare line by line: all of it stays the user's.
    let merged = merged.unwrap_or_else(|| MergeOutcome {
        bytes: Some(stored.to_vec()),
        disposition: MergeDisposition::LocalPreserved,
        omitted_incoming_hunks: 1,
        local_priority: true,
    });
    Ok((merged, false))
}

/// The non-empty lines Hive wrote or writes now.
fn hive_lines<'a>(base: &'a [u8], incoming: &'a [u8]) -> BTreeSet<&'a str> {
    [base, incoming]
        .into_iter()
        .filter_map(|bytes| std::str::from_utf8(bytes).ok())
        .flat_map(str::lines)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

fn shares_a_line(stored: &[u8], hive: &BTreeSet<&str>) -> bool {
    stored
        .split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .any(|line| hive.contains(line.trim()))
}

/// The text of a file stored in another encoding.
fn decode(stored: &[u8], hive: &BTreeSet<&str>) -> Option<String> {
    let marked = Encoding::for_bom(stored).map(|(encoding, _)| encoding);
    if let Some(encoding) = marked.filter(|found| *found == UTF_16LE || *found == UTF_16BE) {
        let (text, broken) = encoding.decode_with_bom_removal(stored);
        return (!broken).then(|| text.into_owned());
    }
    ENCODINGS.into_iter().find_map(|encoding| {
        let text = encoding.decode_without_bom_handling_and_without_replacement(stored)?;
        // An ASCII line reads the same in most encodings, so there it proves nothing.
        let wide = encoding == UTF_16LE || encoding == UTF_16BE;
        text.lines()
            .map(str::trim)
            .any(|line| (wide || !line.is_ascii()) && hive.contains(line))
            .then(|| text.into_owned())
    })
}

/// 256 characters that stand for the 256 byte values.
struct Marks(u32);

impl Marks {
    /// A block of private-use characters that none of the texts uses.
    fn unused_in(texts: &[&[u8]]) -> Option<Self> {
        let used = texts
            .iter()
            .flat_map(|text| text.utf8_chunks())
            .flat_map(|chunk| chunk.valid().chars())
            .map(|character| u32::from(character) >> 8)
            .collect::<BTreeSet<_>>();
        // The last block ends in two code points that are no characters.
        (0x1000..0x10ff)
            .find(|block| !used.contains(block))
            .map(|block| Self(block << 8))
    }

    fn hide(&self, bytes: &[u8]) -> String {
        let mut text = String::with_capacity(bytes.len());
        for chunk in bytes.utf8_chunks() {
            text.push_str(chunk.valid());
            text.extend(
                chunk
                    .invalid()
                    .iter()
                    .filter_map(|byte| char::from_u32(self.0 + u32::from(*byte))),
            );
        }
        text
    }

    fn restore(&self, bytes: &[u8]) -> Vec<u8> {
        let mut restored = Vec::with_capacity(bytes.len());
        for character in String::from_utf8_lossy(bytes).chars() {
            match u32::from(character)
                .checked_sub(self.0)
                .and_then(|value| u8::try_from(value).ok())
            {
                Some(byte) => restored.push(byte),
                None => {
                    restored.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
                }
            }
        }
        restored
    }
}

#[cfg(test)]
mod tests;
