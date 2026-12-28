//! U3: the user-data migration chain gives the expected bytes and changes nothing the second time.
//!
//! `schema_corpus` proves every old sample reads in this Hive. This module runs the product's
//! own rewrite functions over the same samples: each result must equal the file under
//! `tests/fixtures/schema-corpus/<kind>/expected/v<from>/`, must still read with this Hive, and a
//! second run over the result must change nothing. Every pair of adjacent versions of a kind
//! is either such a link or listed in `KEPT_AS_WRITTEN` with the reason no rewrite exists.
//! Kinds with one version have nothing to compare and are listed by the test.
//!
//! `HIVE_CORPUS_BLESS=1` writes missing expected files instead of failing on them.
use super::schema_corpus::{corpus, read};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// One rewrite the product applies to a stored file. `Ok(None)` means the file stays as is.
struct Link {
    kind: &'static str,
    from: u64,
    to: u64,
    function: &'static str,
    extension: &'static str,
    apply: fn(&str) -> Result<Option<String>, String>,
}

const LINKS: [Link; 5] = [
    // `hive update` (user roster) and the project upgrade (project roster) both call it.
    Link {
        kind: "roster",
        from: 0,
        to: 0,
        function: "hive_core::roster::rename_legacy_table",
        extension: "toml",
        apply: hive_core::roster::rename_legacy_table,
    },
    // Project setup over saved v1 answers adds the preference records of schema 2.
    Link {
        kind: "project-setup-answers",
        from: 1,
        to: 2,
        function: "user_setup::setup_engine::project::existing::answers",
        extension: "json",
        apply: migrate_saved_answers,
    },
    // Every `hive update` and the first ordinary command (`first_run::rename_usage_settings`).
    Link {
        kind: "user-setup",
        from: 2,
        to: 3,
        function: "hive_core::usage_name_migration::stored_user_setup",
        extension: "json",
        apply: hive_core::usage_name_migration::stored_user_setup,
    },
    // Only when an answer about a cloud copy is written down (OV170-284); until then v1 stays.
    Link {
        kind: "user-feature-answers",
        from: 1,
        to: 2,
        function: "user_setup::feature_answers_to_v2",
        extension: "json",
        apply: crate::user_setup::feature_answers_as_v2,
    },
    // Read this way until the project upgrade renders the file again; the format stays v1.
    Link {
        kind: "project-harness",
        from: 1,
        to: 1,
        function: "hive_core::usage_name_migration::project_harness",
        extension: "toml",
        apply: |text| {
            let current = hive_core::usage_name_migration::project_harness(text);
            Ok((current != text).then(|| current.into_owned()))
        },
    },
];

/// Adjacent versions `(kind, from)` that no rewrite joins: both stay as written and this Hive
/// reads each (`schema_corpus`). The reason says why.
const KEPT_AS_WRITTEN: [(&str, u64, &str); 6] = [
    (
        "user-setup",
        1,
        "no command rewrites a v1 file by itself (ADR-0031: the first run lists it with an AI agent prompt, hive migration old-formats; test_mixed_version_root_converts_once_and_keeps_newer_files); the next hive setup --scope user apply writes v3 from the answers it reads",
    ),
    (
        "roster",
        0,
        "no writer adds schema_version to an existing roster; the [gods] rename (link above) keeps v0 and v0 reads as the same format",
    ),
    (
        "user-feature-answers",
        2,
        "no command rewrites a v2 file by itself; it becomes v3 only when the work style question is written down (OV170-437), and until then an older Hive goes on reading it",
    ),
    (
        "knowledge-claim",
        1,
        "the version follows the optional parts a claim uses (subject, lifetime); an old claim is never rewritten",
    ),
    (
        "knowledge-claim",
        2,
        "the version follows the optional parts a claim uses (subject, lifetime); an old claim is never rewritten",
    ),
    (
        "user-install-backup",
        2,
        "a backup manifest records one finished backup and is never rewritten; v3 only adds the index removal kind",
    ),
];

fn product_placeholder(text: &str) -> String {
    text.replace(env!("CARGO_PKG_VERSION"), "{product}")
}

fn migrate_saved_answers(text: &str) -> Result<Option<String>, String> {
    let before: Value = serde_yaml::from_str(text).map_err(|error| error.to_string())?;
    let after = crate::user_setup::migrated_saved_answers(text.as_bytes())?;
    if after == before {
        return Ok(None);
    }
    let yaml = serde_yaml::to_string(&after).map_err(|error| error.to_string())?;
    Ok(Some(yaml))
}

/// The stored form of a result: rewrites to YAML are compared as pretty JSON, so a change of
/// key order in the YAML writer does not fail the test.
fn comparable(link: &Link, result: &str) -> String {
    let text = if link.extension == "json" {
        let value: Value = serde_yaml::from_str(result).expect("rewrite result is YAML");
        serde_json::to_string_pretty(&value).expect("JSON") + "\n"
    } else {
        result.to_owned()
    };
    product_placeholder(&text)
}

/// The version a rewritten file reads as in this Hive.
fn reads_as(kind: &str, versions: &[u64], text: &str) -> Option<u64> {
    versions.iter().copied().find(|version| {
        let scratch = tempfile::tempdir().unwrap();
        read(kind, *version, text, scratch.path()).is_ok()
    })
}

fn samples(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .map_or_default(|entries| entries.map(|entry| entry.unwrap().path()).collect());
    found.retain(|path| path.is_file());
    found.sort();
    found
}

fn inventory_kinds() -> Vec<(String, Vec<u64>)> {
    let inventory: Value =
        serde_json::from_slice(&std::fs::read(corpus().join("inventory.json")).unwrap()).unwrap();
    inventory["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| {
            let versions = kind["versions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|version| version.as_u64().unwrap())
                .collect();
            (kind["name"].as_str().unwrap().to_owned(), versions)
        })
        .collect()
}

/// Every adjacent pair is a link or kept as written, never both; no reason for a missing pair.
/// Returns the kinds with one version only.
fn check_pairs(kinds: &[(String, Vec<u64>)]) -> Vec<&str> {
    let mut single = Vec::new();
    let mut pairs = BTreeSet::new();
    for (name, versions) in kinds {
        if versions.len() == 1 {
            single.push(name.as_str());
            continue;
        }
        for pair in versions.windows(2) {
            let linked = LINKS
                .iter()
                .any(|link| link.kind == name && link.from == pair[0] && link.to == pair[1]);
            let listed = KEPT_AS_WRITTEN
                .iter()
                .any(|(kind, from, _)| kind == name && *from == pair[0]);
            assert!(
                linked != listed,
                "{name} v{} -> v{}: needs exactly one migration link or a KEPT_AS_WRITTEN reason",
                pair[0],
                pair[1]
            );
            pairs.insert((name.clone(), pair[0]));
        }
    }
    for (kind, from, _) in KEPT_AS_WRITTEN {
        assert!(
            pairs.contains(&(kind.to_owned(), from)),
            "{kind} v{from}: KEPT_AS_WRITTEN entry for a pair the inventory does not have"
        );
    }
    single
}

/// Runs one link over every sample of its `from` version; returns the number of rewrites.
fn compare_link(link: &Link, versions: &[u64], bless: bool) -> usize {
    let expected_folder = corpus()
        .join(link.kind)
        .join("expected")
        .join(format!("v{}", link.from));
    let mut used = BTreeSet::new();
    for sample in samples(&corpus().join(link.kind).join(format!("v{}", link.from))) {
        let name = sample.file_stem().unwrap().to_string_lossy().into_owned();
        let expected_path = expected_folder.join(format!("{name}.{}", link.extension));
        let text = std::fs::read_to_string(&sample).unwrap();
        let Some(result) = (link.apply)(&text)
            .unwrap_or_else(|error| panic!("{} {}: {error}", link.function, sample.display()))
        else {
            assert!(
                !expected_path.exists(),
                "{}: unchanged, but {} expects a rewrite",
                sample.display(),
                expected_path.display()
            );
            continue;
        };
        let actual = comparable(link, &result);
        if bless && !expected_path.exists() {
            std::fs::create_dir_all(&expected_folder).unwrap();
            std::fs::write(&expected_path, &actual).unwrap();
        }
        let expected = std::fs::read_to_string(&expected_path).unwrap_or_else(|error| {
            panic!(
                "{}: {error} (HIVE_CORPUS_BLESS=1 writes it)",
                expected_path.display()
            )
        });
        assert_eq!(
            actual,
            expected,
            "{} -> {}",
            sample.display(),
            link.function
        );
        used.insert(expected_path);
        assert_eq!(
            reads_as(link.kind, versions, &result),
            Some(link.to),
            "{}: the rewritten file must read as v{}",
            sample.display(),
            link.to
        );
        let again = (link.apply)(&result).unwrap_or_else(|error| {
            panic!("{} second run {}: {error}", link.function, sample.display())
        });
        assert_eq!(
            again,
            None,
            "{}: a second {} must change nothing",
            sample.display(),
            link.function
        );
    }
    for stale in samples(&expected_folder) {
        assert!(
            used.contains(&stale),
            "{}: expected file without a sample that rewrites to it",
            stale.display()
        );
    }
    used.len()
}

#[test]
fn every_migration_link_gives_the_expected_bytes_and_a_second_run_changes_nothing() {
    let bless = std::env::var("HIVE_CORPUS_BLESS").is_ok_and(|value| value == "1");
    let kinds = inventory_kinds();
    let single = check_pairs(&kinds);
    let mut compared = 0;
    for link in &LINKS {
        let versions = &kinds
            .iter()
            .find(|(name, _)| name == link.kind)
            .unwrap_or_else(|| panic!("{}: not in inventory.json", link.kind))
            .1;
        compared += compare_link(link, versions, bless);
    }
    println!("compared links: {compared}");
    println!(
        "one version only, nothing to compare: {}",
        single.join(", ")
    );
    for (kind, from, reason) in KEPT_AS_WRITTEN {
        println!(
            "{kind} v{from} -> v{}: kept as written ({reason})",
            from + 1
        );
    }
    assert!(compared >= 2, "{compared}");
}
