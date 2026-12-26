use super::*;

const FILE: &str = ".agents/directives/00-hive-user.md";
const BASE: &str = "# Hive\n\n- 모든 응답은 한국어로 작성\n- An old rule\n- Ask first\n";
const NEW: &str = "# Hive\n\n- 모든 응답은 한국어로 작성\n- A new rule\n- Ask first\n";

fn run(local: &[u8]) -> (MergeOutcome, bool) {
    merge(
        Path::new(FILE),
        Some(BASE.as_bytes()),
        Some(local),
        Some(NEW.as_bytes()),
    )
    .expect("a directive that is not UTF-8 never stops the merge")
}

fn utf_16(text: &str, little: bool) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|unit| {
            if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            }
        })
        .collect()
}

#[test]
fn a_file_saved_in_another_encoding_is_text_again_with_the_users_lines() {
    let mine = format!("{BASE}\n내가 적은 줄\n");
    let expected = format!("{NEW}\n내가 적은 줄\n");
    let stored = [
        ("CP949", EUC_KR.encode(&mine).0.into_owned()),
        (
            "UTF-16LE with a mark",
            [b"\xff\xfe".as_slice(), &utf_16(&mine, true)].concat(),
        ),
        (
            "UTF-16BE with a mark",
            [b"\xfe\xff".as_slice(), &utf_16(&mine, false)].concat(),
        ),
        ("UTF-16LE", utf_16(&mine, true)),
        ("UTF-16BE", utf_16(&mine, false)),
    ];
    for (name, bytes) in stored {
        assert!(std::str::from_utf8(&bytes).is_err() || bytes.contains(&0));
        let (merged, rewritten) = run(&bytes);
        assert_eq!(
            merged.bytes.as_deref(),
            Some(expected.as_bytes()),
            "{name}: {:?}",
            merged.bytes.as_deref().map(String::from_utf8_lossy)
        );
        assert!(rewritten && merged.local_priority, "{name}");
    }
}

#[test]
fn a_line_in_an_unknown_encoding_keeps_its_bytes_and_the_rest_is_updated() {
    // The second file also uses the first private characters the merge would pick.
    for extra in ["", "\u{100041}\u{100080}\n"] {
        let line = [extra.as_bytes(), b"\xb3\xbb\xb0\xa1 \xff my line\n"].concat();
        let (merged, rewritten) = run(&[BASE.as_bytes(), &line].concat());
        assert_eq!(merged.bytes, Some([NEW.as_bytes(), &line].concat()));
        assert!(!rewritten && merged.local_priority);
    }
}

#[test]
fn the_users_own_document_in_another_encoding_stays_whole() {
    let mine = EUC_KR.encode("내 문서\n전부 내가 쓴 글\n").0.into_owned();
    let (merged, rewritten) = run(&mine);
    assert_eq!(merged.bytes, Some(mine));
    assert!(!rewritten && merged.local_priority);
}

#[test]
fn binary_content_is_damage_and_hives_text_comes_back() {
    for damage in [b"{{{ damaged \x00\xff".as_slice(), &[0; 64]] {
        let (merged, rewritten) = run(damage);
        assert_eq!(merged.bytes.as_deref(), Some(NEW.as_bytes()));
        assert!(rewritten && !merged.local_priority);
    }
}

#[test]
fn a_file_too_large_to_compare_stays_whole() {
    let mine = [BASE.as_bytes(), &vec![0xff; 1024 * 1024]].concat();
    let (merged, rewritten) = run(&mine);
    assert_eq!(merged.bytes, Some(mine));
    assert!(!rewritten && merged.local_priority);
}
