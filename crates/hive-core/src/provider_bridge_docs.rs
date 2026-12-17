//! The public bridge tables match the bridge table (OV170-164).
//!
//! `README.md`, `docs/readme/README.ko.md` and `website/src/index.html` each show the bridges to
//! other providers between `provider-bridges:<language>:start` and `provider-bridges:<language>:end`
//! markers. Each row there names one direction and its status. These tests read those documents and
//! require the same rows, in the same order, as `provider_bridge::BRIDGES`. A changed bridge
//! therefore fails the tests until the public text changes with it.

use crate::provider_bridge::{BridgeStatus, BRIDGES};
use std::path::Path;

/// One public document and the languages it shows.
const DOCUMENTS: &[(&str, &[&str])] = &[
    ("README.md", &["en"]),
    ("docs/readme/README.ko.md", &["ko"]),
    ("website/src/index.html", &["en", "ko", "ja"]),
];

fn host_name(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => panic!("no public host name for {other}"),
    }
}

fn provider_name(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => panic!("no public provider name for {other}"),
    }
}

fn status_label(status: BridgeStatus, language: &str) -> &'static str {
    match (status, language) {
        (BridgeStatus::Confirmed, "en") => "Used after checks",
        (BridgeStatus::Unconfirmed, "en") => "Not used (unconfirmed)",
        (BridgeStatus::Forbidden, "en") => "Never used",
        (BridgeStatus::Confirmed, "ko") => "확인 뒤 사용",
        (BridgeStatus::Unconfirmed, "ko") => "미확인, 사용 안 함",
        (BridgeStatus::Forbidden, "ko") => "사용 금지",
        (BridgeStatus::Confirmed, "ja") => "確認後に使用",
        (BridgeStatus::Unconfirmed, "ja") => "未確認のため不使用",
        (BridgeStatus::Forbidden, "ja") => "使用禁止",
        (_, other) => panic!("no status labels for language {other}"),
    }
}

/// The (direction, status) rows the bridge table requires in one language.
fn expected_rows(language: &str) -> Vec<(String, String)> {
    BRIDGES
        .iter()
        .map(|bridge| {
            (
                format!("{} → {}", host_name(bridge.from), provider_name(bridge.to)),
                status_label(bridge.status, language).to_owned(),
            )
        })
        .collect()
}

/// The first two cells of one row: a Markdown table row or a JavaScript array of strings.
fn row_cells(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    let cells: Vec<String> = if line.starts_with('|') {
        line.split('|')
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .map(str::to_owned)
            .collect()
    } else if line.starts_with('[') {
        line.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    } else {
        return None;
    };
    match cells.as_slice() {
        [direction, status, ..] => Some((direction.clone(), status.clone())),
        _ => None,
    }
}

/// The (direction, status) rows between one language's markers.
fn documented_rows(text: &str, language: &str) -> Result<Vec<(String, String)>, String> {
    let start = format!("provider-bridges:{language}:start");
    let end = format!("provider-bridges:{language}:end");
    let begin = text
        .find(&start)
        .ok_or_else(|| format!("missing marker {start}"))?;
    if text.matches(&start).count() != 1 {
        return Err(format!("marker {start} appears more than once"));
    }
    let after = &text[begin + start.len()..];
    let stop = after
        .find(&end)
        .ok_or_else(|| format!("missing marker {end}"))?;
    let rows = after[..stop]
        .lines()
        .filter(|line| line.contains('→'))
        .map(|line| row_cells(line).ok_or_else(|| format!("unreadable bridge row: {line}")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[test]
fn the_public_bridge_tables_match_the_bridge_table() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, languages) in DOCUMENTS {
        let text = std::fs::read_to_string(root.join(path))
            .unwrap_or_else(|error| panic!("read {path}: {error}"));
        for language in *languages {
            let rows = documented_rows(&text, language)
                .unwrap_or_else(|error| panic!("{path} ({language}): {error}"));
            assert_eq!(
                rows,
                expected_rows(language),
                "{path} ({language}) differs from provider_bridge::BRIDGES"
            );
        }
    }
}

#[test]
fn a_changed_missing_or_extra_row_is_detected() {
    let markdown = |rows: &[(&str, &str)]| {
        let mut body = String::new();
        for (direction, status) in rows {
            body.push_str("| ");
            body.push_str(direction);
            body.push_str(" | ");
            body.push_str(status);
            body.push_str(" | why |\n");
        }
        format!(
            "<!-- provider-bridges:en:start -->\n| Direction | Status | Why |\n| --- | --- | --- |\n{body}<!-- provider-bridges:en:end -->\n"
        )
    };
    let expected = expected_rows("en");
    let complete: Vec<(&str, &str)> = expected
        .iter()
        .map(|(direction, status)| (direction.as_str(), status.as_str()))
        .collect();
    assert_eq!(
        documented_rows(&markdown(&complete), "en").unwrap(),
        expected
    );

    let mut wrong_status = complete.clone();
    wrong_status[1].1 = "Used after checks";
    assert_ne!(
        documented_rows(&markdown(&wrong_status), "en").unwrap(),
        expected
    );

    let missing = &complete[..complete.len() - 1];
    assert_ne!(documented_rows(&markdown(missing), "en").unwrap(), expected);

    let mut extra = complete.clone();
    extra.push(("Codex → Gemini", "Never used"));
    assert_ne!(documented_rows(&markdown(&extra), "en").unwrap(), expected);

    assert!(documented_rows("no markers here", "en").is_err());
    assert!(documented_rows(&markdown(&complete), "ko").is_err());
}

#[test]
fn website_rows_are_read_from_javascript_arrays() {
    let text = "// provider-bridges:ja:start\n        [\"Claude Code → Codex\", \"確認後に使用\", \"理由\"],\n// provider-bridges:ja:end\n";
    assert_eq!(
        documented_rows(text, "ja").unwrap(),
        [("Claude Code → Codex".to_owned(), "確認後に使用".to_owned())]
    );
}
