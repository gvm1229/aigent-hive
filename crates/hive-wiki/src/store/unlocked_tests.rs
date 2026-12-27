use super::*;
use crate::store::{claim_locator, render_claim_markdown};
use std::sync::atomic::{AtomicBool, Ordering};

/// The same user root as a process sees it that may read but not write there.
fn reader(root: &Path) -> RagStore {
    let store = RagStore::open(root).unwrap();
    store.refusal.set(Some("test".to_owned())).unwrap();
    store
}

#[test]
fn a_reader_without_the_lock_sees_only_whole_generations_while_facts_are_written() {
    let (root, writer) = store();
    let done = AtomicBool::new(false);
    let reads = std::thread::scope(|scope| {
        let reading = scope.spawn(|| {
            let mut reads = 0;
            while !done.load(Ordering::Relaxed) {
                // The first fact is in every generation, so a torn read would lose it or fail.
                assert_eq!(hits(&reader(root.path()), "Buttons").unwrap(), 1);
                let listed = reader(root.path())
                    .unlocked(|| reader(root.path()).load_canonical_snapshot(1))
                    .unwrap();
                assert!(listed.claims.iter().any(|claim| claim.claim_key == "first"));
                reads += 1;
            }
            reads
        });
        for number in 0..12 {
            assert_eq!(
                remember(
                    &writer,
                    &format!("key-{number}"),
                    &format!("Fact {number}.")
                ),
                None
            );
        }
        done.store(true, Ordering::Relaxed);
        reading.join().unwrap()
    });
    assert!(reads > 0);
}

#[test]
fn an_unusable_index_is_built_in_memory_and_nothing_is_written() {
    for relative in [
        SHARED_INDEX_RELATIVE,
        RAG_MANIFEST_RELATIVE,
        RAG_TRUST_RELATIVE,
    ] {
        let (root, _writer) = store();
        std::fs::write(root.path().join(relative), b"damaged").unwrap();
        let reader = reader(root.path());
        assert!(hits(&reader, "Buttons").is_err(), "{relative}");
        assert_eq!(reader.ensure_index_ready().unwrap(), IndexReadiness::Ready);
        assert_eq!(hits(&reader, "Buttons").unwrap(), 1, "{relative}");
        assert_eq!(
            std::fs::read(root.path().join(relative)).unwrap(),
            b"damaged"
        );
        assert!(!root.path().join(".hive/quarantine").exists());
        assert_eq!(
            hive_core::write_access::take_skipped(),
            [crate::store::unlocked::INDEX]
        );
    }
}

#[test]
fn an_interrupted_write_is_read_from_markdown_but_a_running_one_is_waited_for() {
    let (root, writer) = store();
    let planned = [(PathBuf::from("collections/user-root/x.md"), b"x".to_vec())];
    let journal = writer.begin_external_canonical_mutation(&planned).unwrap();
    // Nobody holds the lock: the writer stopped, and Markdown is the truth.
    let stopped = reader(root.path());
    assert_eq!(stopped.ensure_index_ready().unwrap(), IndexReadiness::Ready);
    assert_eq!(hits(&stopped, "Buttons").unwrap(), 1);
    assert!(root.path().join(RAG_DIRTY_RELATIVE).exists());
    // A live writer finishes while the reader waits.
    writer.abort_external_canonical_mutation(&journal).unwrap();
    let journal_bytes = json_bytes(&journal, "journal").unwrap();
    let held = writer.acquire_authorization_lock().unwrap();
    std::fs::write(root.path().join(RAG_DIRTY_RELATIVE), journal_bytes).unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| hits(&reader(root.path()), "Buttons").unwrap());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!waiting.is_finished());
        std::fs::remove_file(root.path().join(RAG_DIRTY_RELATIVE)).unwrap();
        drop(held);
        assert_eq!(waiting.join().unwrap(), 1);
    });
}

/// Cost of the in-memory index. Run by hand: `cargo test -p hive-wiki --release -- --ignored`.
#[test]
#[ignore = "prints a measurement"]
fn measure_the_in_memory_index() {
    let (root, writer) = store();
    for number in 0..500 {
        let revision = writer.pending_index_base().unwrap().generation + 1;
        let fact = request(
            &format!("key-{number}"),
            &format!("Fact number {number} about a tool and the way it is used in a project."),
        );
        let plan = plan_remember(&[], &fact, revision).unwrap();
        let claim = plan.new_claim.unwrap();
        let path = root
            .path()
            .join(claim_locator("user-root", &claim.claim_id));
        std::fs::write(path, render_claim_markdown(&claim).unwrap()).unwrap();
    }
    let started = std::time::Instant::now();
    let store = reader(root.path());
    store.unlocked(|| store.load_canonical_snapshot(1)).unwrap();
    eprintln!("read 501 facts: {:?}", started.elapsed());
    std::fs::write(root.path().join(SHARED_INDEX_RELATIVE), b"x").unwrap();
    let started = std::time::Instant::now();
    store.ensure_index_ready().unwrap();
    eprintln!("index of 501 facts in memory: {:?}", started.elapsed());
}
