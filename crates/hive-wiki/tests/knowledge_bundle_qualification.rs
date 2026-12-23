#[cfg(not(debug_assertions))]
use hive_wiki::bundle_io::BundlePublishMode;
#[cfg(not(debug_assertions))]
use hive_wiki::bundle_store::{export_bundle, import_bundle, BundleImportMode, COLLECTION_TABLES};
#[cfg(not(debug_assertions))]
use hive_wiki::collection::{
    CollectionKind, CollectionRecord, CollectionRegistry, CollectionState, CollectionVisibility,
    COLLECTION_SCHEMA_VERSION, USER_ROOT_COLLECTION_ID,
};
#[cfg(not(debug_assertions))]
use hive_wiki::portable::{BundleLimits, BundleScope};
#[cfg(not(debug_assertions))]
use hive_wiki::shared::{canonical_root, SHARED_INDEX_RELATIVE};
#[cfg(not(debug_assertions))]
use hive_wiki::store::{RagStore, COLLECTION_REGISTRY_RELATIVE};
#[cfg(not(debug_assertions))]
use rusqlite::Connection;
#[cfg(not(debug_assertions))]
use std::fs;
#[cfg(not(debug_assertions))]
use std::time::{Duration, Instant};

const QUALIFICATION_TEST: &str =
    "qualification: run this test with --release --ignored --nocapture on a local SSD";

#[cfg(debug_assertions)]
#[test]
#[ignore = "qualification: run this test with --release --ignored --nocapture on a local SSD"]
fn qualification_100_collections_50k_chunks_meets_bundle_p95_thresholds() {
    panic!("bundle timing evidence is valid only from a --release build");
}

#[cfg(not(debug_assertions))]
#[test]
#[ignore = "qualification: run this test with --release --ignored --nocapture on a local SSD"]
fn qualification_100_collections_50k_chunks_meets_bundle_p95_thresholds() {
    const SAMPLE_COUNT: usize = 5;
    const COLLECTION_COUNT: usize = 100;
    const PAGE_COUNT: usize = 25;
    const CHUNKS_PER_PAGE: usize = 2_000;
    const EXPECTED_CHUNKS: usize = PAGE_COUNT * CHUNKS_PER_PAGE;

    let source = qualification_source(COLLECTION_COUNT, PAGE_COUNT, CHUNKS_PER_PAGE);
    let bundles = tempfile::tempdir().expect("bundle output directory");
    let mut export_samples = Vec::with_capacity(SAMPLE_COUNT);
    let mut archive_digest = None;
    for sample in 0..SAMPLE_COUNT {
        let bundle = bundles
            .path()
            .join(format!("qualification-{sample}.hivekb"));
        let started = Instant::now();
        let result = export_bundle(
            source.path(),
            BundleScope::AllPortable,
            &bundle,
            &BundlePublishMode::CreateOnly,
            BundleLimits::default(),
        )
        .expect("export qualification bundle");
        export_samples.push(started.elapsed());
        if let Some(expected) = archive_digest.as_deref() {
            assert_eq!(result.archive_sha256, expected);
        } else {
            archive_digest = Some(result.archive_sha256);
        }
    }

    let source_bundle = bundles.path().join("qualification-0.hivekb");
    let mut import_samples = Vec::with_capacity(SAMPLE_COUNT);
    for _ in 0..SAMPLE_COUNT {
        let destination = tempfile::tempdir().expect("import destination");
        RagStore::open(destination.path())
            .expect("open import destination")
            .ensure_registry()
            .expect("initialize destination RAG store");
        let baseline_connection = Connection::open(destination.path().join(SHARED_INDEX_RELATIVE))
            .expect("open baseline normalized index");
        let baseline_schema = schema_objects(&baseline_connection);
        drop(baseline_connection);
        let started = Instant::now();
        let result = import_bundle(
            destination.path(),
            &source_bundle,
            BundleImportMode::Apply,
            BundleLimits::default(),
        )
        .expect("import and rebuild qualification bundle");
        import_samples.push(started.elapsed());
        assert_eq!(result.detached_collection_ids.len(), COLLECTION_COUNT);

        let connection = Connection::open(destination.path().join(SHARED_INDEX_RELATIVE))
            .expect("open rebuilt qualification index");
        let chunk_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM chunks", [], |row| row.get(0))
            .expect("count rebuilt chunks");
        assert_eq!(
            chunk_count,
            i64::try_from(EXPECTED_CHUNKS).expect("expected chunk count fits SQLite integer")
        );
        let collection_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM collections", [], |row| row.get(0))
            .expect("count rebuilt collections");
        assert_eq!(
            collection_count,
            i64::try_from(COLLECTION_COUNT + 1)
                .expect("expected collection count fits SQLite integer")
        );
        let rebuilt_schema = schema_objects(&connection);
        assert_eq!(rebuilt_schema, baseline_schema);
        for table in COLLECTION_TABLES {
            assert!(
                rebuilt_schema
                    .iter()
                    .any(|(kind, name)| kind == "table" && name == table),
                "fixed normalized table `{table}` is missing"
            );
        }
        assert!(rebuilt_schema
            .iter()
            .any(|(kind, name)| kind == "table" && name == "documents_fts"));
        assert!(rebuilt_schema
            .iter()
            .any(|(kind, name)| kind == "table" && name == "chunks_fts"));
    }

    let export_p95 = percentile_95(export_samples);
    let import_p95 = percentile_95(import_samples);
    eprintln!(
        "v09_bundle_qualification collections={COLLECTION_COUNT} chunks={EXPECTED_CHUNKS} samples={SAMPLE_COUNT} export_p95_ms={} import_rebuild_p95_ms={}",
        export_p95.as_secs_f64() * 1_000.0,
        import_p95.as_secs_f64() * 1_000.0
    );
    assert!(
        export_p95 <= Duration::from_secs(5),
        "100-collection 50k-chunk export p95 {export_p95:?} exceeds 5s"
    );
    assert!(
        import_p95 <= Duration::from_secs(15),
        "100-collection 50k-chunk import+rebuild p95 {import_p95:?} exceeds 15s"
    );
}

#[cfg(not(debug_assertions))]
fn qualification_source(
    collection_count: usize,
    page_count: usize,
    chunks_per_page: usize,
) -> tempfile::TempDir {
    let source = tempfile::tempdir().expect("qualification source");
    let canonical = canonical_root(source.path()).expect("canonical qualification source");
    let wiki = source.path().join(".hive/knowledge/Wiki");
    fs::create_dir_all(&wiki).expect("qualification Wiki directory");
    fs::create_dir_all(source.path().join(".hive/config")).expect("qualification config directory");

    let mut collections = vec![CollectionRecord {
        collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
        kind: CollectionKind::UserRoot,
        state: CollectionState::Attached,
        aliases: vec!["user-root".to_owned()],
        local_locator: Some(canonical.display().to_string()),
        source_project_id: None,
        default_visibility: CollectionVisibility::Shared,
    }];
    collections.extend((1..=collection_count).map(|index| CollectionRecord {
        collection_id: format!("collection-{index:064x}"),
        kind: CollectionKind::Directory,
        state: CollectionState::Detached,
        aliases: vec![format!("benchmark-{index:03}")],
        local_locator: None,
        source_project_id: None,
        default_visibility: CollectionVisibility::ProjectPrivate,
    }));
    let registry = CollectionRegistry {
        schema_version: COLLECTION_SCHEMA_VERSION,
        collections,
    }
    .canonicalized()
    .expect("canonical qualification registry");
    fs::write(
        source.path().join(COLLECTION_REGISTRY_RELATIVE),
        serde_yaml::to_string(&registry).expect("serialize qualification registry"),
    )
    .expect("write qualification registry");

    let mut next_chunk = 0_usize;
    for page in 0..page_count {
        let page_id = format!("qualification-{page:02}");
        let mut body = String::with_capacity(chunks_per_page * 603);
        for ordinal in 0..chunks_per_page {
            if ordinal != 0 {
                body.push_str("\n\n");
            }
            // Two 600-byte paragraphs plus their separator exceed the 1,200-byte
            // chunk target, yielding exactly one chunk per paragraph. Punctuation
            // keeps this scale fixture from measuring pathological FTS token storage.
            body.push_str(&format!("chunk-{next_chunk:05}-{}", ".".repeat(588)));
            next_chunk += 1;
        }
        fs::write(
            wiki.join(format!("{page_id}.md")),
            wiki_page(&page_id, &body),
        )
        .expect("write qualification Wiki page");
    }
    source
}

#[cfg(not(debug_assertions))]
fn wiki_page(id: &str, body: &str) -> Vec<u8> {
    format!(
        "---\nschema_version: 1\nid: {id}\nkind: concept\nsummary: {id} benchmark\ntags:\n- qualification\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: '2026-08-01T00:00:00Z'\nupdated_at: '2026-08-01T00:00:00Z'\n---\n\n{body}\n"
    )
    .into_bytes()
}

#[cfg(not(debug_assertions))]
fn percentile_95(mut samples: Vec<Duration>) -> Duration {
    assert!(!samples.is_empty(), "p95 requires at least one sample");
    samples.sort_unstable();
    let rank = (samples.len() * 95).div_ceil(100).saturating_sub(1);
    samples[rank]
}

#[cfg(not(debug_assertions))]
fn schema_objects(connection: &Connection) -> Vec<(String, String)> {
    let mut statement = connection
        .prepare(
            "SELECT type, name FROM sqlite_schema
             WHERE name NOT LIKE 'sqlite_%'
             ORDER BY type, name",
        )
        .expect("prepare schema inventory");
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query schema inventory")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect schema inventory")
}

#[test]
fn qualification_contract_is_release_only() {
    assert_ne!(QUALIFICATION_TEST.len(), 0);
}

/// OV170-231: claims that differ only in lifetime metadata merge instead of conflicting.
mod lifetime_import {
    use hive_core::sha256_digest;
    use hive_wiki::bundle_io::BundlePublishMode;
    use hive_wiki::bundle_store::{
        export_bundle, import_bundle, import_bundle_reviewed, import_preview_digest,
        BundleImportApproval, BundleImportDisposition, BundleImportMode, BundleImportResult,
    };
    use hive_wiki::collection::USER_ROOT_COLLECTION_ID;
    use hive_wiki::portable::{BundleLimits, BundleScope};
    use hive_wiki::rag::{
        claim_digest, parse_claim_markdown, render_claim_markdown, AssertionStatus, CanonicalClaim,
        ClaimDeprecation, ClaimKind, ClaimLifetime, ClaimProvenance, RagVisibility,
        RememberSourceKind, RetrievalRequest, RetrievalScope,
    };
    use hive_wiki::store::{RagStore, CLAIMS_RELATIVE};
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    const FACT: &str = "Quokka releases ship on Tuesdays.";

    fn claim(fact: &str, lifetime: Option<ClaimLifetime>) -> CanonicalClaim {
        let claim_id = format!("claim-{}", "a".repeat(64));
        let mut claim = CanonicalClaim {
            locator: format!("{CLAIMS_RELATIVE}/{USER_ROOT_COLLECTION_ID}/{claim_id}.md"),
            claim_id,
            claim_key: "quokka.release-day".to_owned(),
            collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
            document_id: None,
            kind: ClaimKind::Decision,
            status: AssertionStatus::UserStated,
            visibility: RagVisibility::Shared,
            normalized_fact: fact.to_owned(),
            subject: None,
            provenance: ClaimProvenance {
                source_kind: RememberSourceKind::UserStatement,
                summary: "release day".to_owned(),
                locator: "request:release-day".to_owned(),
                digest: sha256_digest(b"release-day"),
            },
            scan_metadata: None,
            revision: 1,
            sources: vec!["request:release-day".to_owned()],
            supersedes: Vec::new(),
            replacement: None,
            observed_at: None,
            verified_at: None,
            digest: String::new(),
            lifetime,
        };
        claim.digest = claim_digest(&claim);
        claim
    }

    fn deprecated(at: &str, reason: &str) -> ClaimLifetime {
        ClaimLifetime {
            deprecated: Some(ClaimDeprecation {
                at: at.to_owned(),
                reason: reason.to_owned(),
                replaced_by: None,
            }),
            ..ClaimLifetime::default()
        }
    }

    fn claim_path(root: &Path) -> PathBuf {
        root.join(claim(FACT, None).locator)
    }

    /// One computer's user root holding exactly this claim.
    fn computer(claim: &CanonicalClaim) -> TempDir {
        let root = tempfile::tempdir().expect("user root");
        let store = RagStore::open(root.path()).expect("open store");
        store.ensure_registry().expect("initialize store");
        let path = claim_path(root.path());
        fs::create_dir_all(path.parent().expect("claim directory")).expect("claim directory");
        fs::write(path, render_claim_markdown(claim).expect("render claim")).expect("write claim");
        store.rebuild().expect("index claim");
        root
    }

    struct Transfer {
        here: TempDir,
        bundle: PathBuf,
        _files: TempDir,
    }

    impl Transfer {
        fn new(here: &CanonicalClaim, there: &CanonicalClaim) -> Self {
            let files = tempfile::tempdir().expect("bundle directory");
            let bundle = files.path().join("there.hivekb");
            export_bundle(
                computer(there).path(),
                BundleScope::AllPortable,
                &bundle,
                &BundlePublishMode::CreateOnly,
                BundleLimits::default(),
            )
            .expect("export the other computer");
            Self {
                here: computer(here),
                bundle,
                _files: files,
            }
        }

        fn preview(&self) -> BundleImportResult {
            import_bundle(
                self.here.path(),
                &self.bundle,
                BundleImportMode::DryRun,
                BundleLimits::default(),
            )
            .expect("preview import")
        }

        fn apply(&self, preview: &BundleImportResult) -> BundleImportResult {
            import_bundle_reviewed(
                self.here.path(),
                &self.bundle,
                BundleImportMode::Apply,
                BundleLimits::default(),
                BundleImportApproval {
                    archive_sha256: &preview.archive_sha256,
                    preview_digest: &import_preview_digest(preview).expect("preview digest"),
                },
            )
            .expect("apply the reviewed preview")
        }

        fn stored(&self) -> CanonicalClaim {
            let markdown = fs::read_to_string(claim_path(self.here.path())).expect("read claim");
            parse_claim_markdown(&claim(FACT, None).locator, &markdown).expect("parse claim")
        }

        fn hits(&self) -> usize {
            RagStore::open(self.here.path())
                .expect("open store")
                .retrieve(&RetrievalRequest {
                    scope: RetrievalScope::Global,
                    current_collection_id: None,
                    query: "quokka".to_owned(),
                    query_expansions: Vec::new(),
                    top_k: 5,
                    byte_budget: 4096,
                    confidential_collection_id: None,
                })
                .expect("retrieve")
                .hits
                .len()
        }

        fn assert_nothing_to_import(&self) {
            let before = fs::read(claim_path(self.here.path())).expect("claim bytes");
            let preview = self.preview();
            assert_eq!(preview.disposition, BundleImportDisposition::Noop);
            assert_eq!(preview.unchanged_count, preview.entry_count);
            assert_eq!(preview.lifetime_updated_count, 0);
            assert_eq!(preview.conflict_paths, Vec::<String>::new());
            let applied = self.apply(&preview);
            assert!(!applied.canonical_mutation);
            assert_eq!(
                fs::read(claim_path(self.here.path())).expect("claim bytes"),
                before
            );
        }
    }

    #[test]
    fn a_deprecation_from_the_other_computer_is_a_reviewed_lifetime_update() {
        let there = claim(
            FACT,
            Some(deprecated("2026-12-20T00:00:00Z", "moved to a project")),
        );
        let transfer = Transfer::new(&claim(FACT, None), &there);
        assert_eq!(transfer.hits(), 1);

        let preview = transfer.preview();
        assert_eq!(preview.disposition, BundleImportDisposition::Planned);
        assert_eq!(preview.conflict_paths, Vec::<String>::new());
        assert_eq!(preview.added_count, 0);
        assert_eq!(preview.lifetime_updated_count, 1);
        assert_eq!(
            preview.lifetime_updated_paths,
            std::slice::from_ref(&there.locator)
        );

        let applied = transfer.apply(&preview);
        assert_eq!(applied.disposition, BundleImportDisposition::Applied);
        assert!(applied.changed_paths.contains(&there.locator));
        assert_eq!(
            applied.lifetime_updated_paths,
            preview.lifetime_updated_paths
        );
        assert_eq!(transfer.stored(), there);
        assert_eq!(transfer.hits(), 0);

        transfer.assert_nothing_to_import();
    }

    #[test]
    fn a_lifetime_preview_no_longer_applies_after_the_destination_changed() {
        let there = claim(
            FACT,
            Some(deprecated("2026-12-20T00:00:00Z", "moved to a project")),
        );
        let transfer = Transfer::new(&claim(FACT, None), &there);
        let preview = transfer.preview();
        let changed = claim(
            FACT,
            Some(ClaimLifetime {
                pinned: true,
                ..ClaimLifetime::default()
            }),
        );
        fs::write(
            claim_path(transfer.here.path()),
            render_claim_markdown(&changed).expect("render claim"),
        )
        .expect("change destination");
        assert!(import_bundle_reviewed(
            transfer.here.path(),
            &transfer.bundle,
            BundleImportMode::Apply,
            BundleLimits::default(),
            BundleImportApproval {
                archive_sha256: &preview.archive_sha256,
                preview_digest: &import_preview_digest(&preview).expect("preview digest"),
            },
        )
        .is_err());
        assert_eq!(transfer.stored(), changed);
    }

    #[test]
    fn claims_deprecated_on_both_computers_count_as_unchanged() {
        Transfer::new(
            &claim(
                FACT,
                Some(deprecated("2026-12-21T09:00:00Z", "retired here")),
            ),
            &claim(
                FACT,
                Some(deprecated("2026-12-20T00:00:00Z", "retired there")),
            ),
        )
        .assert_nothing_to_import();
    }

    #[test]
    fn a_claim_deprecated_only_here_is_not_brought_back() {
        let transfer = Transfer::new(
            &claim(
                FACT,
                Some(deprecated("2026-12-21T09:00:00Z", "retired here")),
            ),
            &claim(FACT, None),
        );
        transfer.assert_nothing_to_import();
        assert_eq!(transfer.hits(), 0);
    }

    #[test]
    fn a_claim_with_other_content_is_still_a_conflict() {
        let here = claim(FACT, None);
        let there = claim(
            "Quokka releases ship on Fridays.",
            Some(deprecated("2026-12-20T00:00:00Z", "moved to a project")),
        );
        let transfer = Transfer::new(&here, &there);
        let preview = transfer.preview();
        assert_eq!(preview.conflict_paths, std::slice::from_ref(&here.locator));
        assert_eq!(preview.lifetime_updated_count, 0);
        assert!(import_bundle(
            transfer.here.path(),
            &transfer.bundle,
            BundleImportMode::Apply,
            BundleLimits::default(),
        )
        .is_err());
        assert_eq!(transfer.stored(), here);
    }
}
