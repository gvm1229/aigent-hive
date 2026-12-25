use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Script {
    pages: VecDeque<Result<Vec<CloudItem>, CloudError>>,
    answers: VecDeque<Result<Vec<PushOutcome>, CloudError>>,
    asked: Vec<u64>,
    batches: Vec<usize>,
}

impl CloudStore for Script {
    fn probe(&mut self) -> Result<CloudProbe, CloudError> {
        Err(CloudError::Offline)
    }
    fn push(&mut self, items: &[CloudUpload]) -> Result<Vec<PushOutcome>, CloudError> {
        self.batches.push(items.len());
        self.answers.pop_front().unwrap()
    }
    fn pull(&mut self, since: u64) -> Result<Vec<CloudItem>, CloudError> {
        self.asked.push(since);
        self.pages.pop_front().unwrap()
    }
    fn seen(&mut self, _os: &str, _day: &str) -> Result<Vec<Computer>, CloudError> {
        Err(CloudError::NotInstalled)
    }
    fn forget(&mut self, _computer_id: &str) -> Result<(), CloudError> {
        Err(CloudError::NotInstalled)
    }
}

fn item(path: &str, version: u64) -> CloudItem {
    CloudItem {
        path: path.into(),
        collection_id: "user-root".into(),
        content: "x".into(),
        sha256: "sha256:x".into(),
        version,
        deleted: false,
    }
}

fn upload(path: &str, bytes: usize) -> CloudUpload {
    CloudUpload {
        path: path.into(),
        collection_id: "user-root".into(),
        content: "x".repeat(bytes),
        sha256: "sha256:x".into(),
        base_version: 0,
        deleted: false,
    }
}

#[test]
fn reading_continues_until_an_empty_page_and_keeps_the_newest_state() {
    let mut store = Script {
        pages: [
            Ok(vec![item("a", 3), item("b", 4)]),
            Ok(vec![item("a", 9)]),
            Ok(vec![]),
        ]
        .into(),
        ..Script::default()
    };
    let items = pull_all(&mut store, 2).unwrap();
    assert_eq!(items, vec![item("b", 4), item("a", 9)]);
    assert_eq!(store.asked, vec![2, 4, 9]);
}

#[test]
fn a_page_that_does_not_advance_stops_instead_of_looping() {
    for page in [
        vec![item("a", 2)],
        vec![item("a", 4), item("b", 3)],
        vec![item("a", 4), item("b", 4)],
    ] {
        let mut store = Script {
            pages: [Ok(page)].into(),
            ..Script::default()
        };
        assert_eq!(
            pull_all(&mut store, 2).unwrap_err(),
            CloudError::InvalidResponse
        );
    }
}

#[test]
fn batches_respect_the_count_and_size_limits_and_lose_nothing() {
    let many: Vec<_> = (0..1001).map(|n| upload(&n.to_string(), 1)).collect();
    let sizes: Vec<_> = batches(&many).map(<[_]>::len).collect();
    assert_eq!(sizes, vec![500, 500, 1]);

    let large = [
        upload("a", MAX_BATCH_BYTES + 1),
        upload("b", MAX_BATCH_BYTES),
        upload("c", 1),
    ];
    let paths: Vec<Vec<_>> = batches(&large)
        .map(|batch| batch.iter().map(|item| item.path.as_str()).collect())
        .collect();
    assert_eq!(paths, vec![vec!["a"], vec!["b"], vec!["c"]]);
    assert_eq!(batches(&[]).count(), 0);
}

#[test]
fn accepted_changes_are_saved_before_a_later_batch_fails() {
    let uploads: Vec<_> = (0..501).map(|n| upload(&format!("p{n}"), 1)).collect();
    let mut first: Vec<_> = (1..=500).map(PushOutcome::Stored).collect();
    first[7] = PushOutcome::Conflict;
    let mut store = Script {
        answers: [Ok(first), Err(CloudError::Offline)].into(),
        ..Script::default()
    };
    let mut state = CloudState::default();
    let mut saved = Vec::new();
    let error = push_all(&mut store, &uploads, &mut state, |state| {
        saved.push(state.base.len());
        Ok::<_, CloudError>(())
    })
    .unwrap_err();
    assert_eq!(error, CloudError::Offline);
    assert_eq!(store.batches, vec![500, 1]);
    assert_eq!(saved, vec![499]);
    assert!(!state.base.contains_key("p7"));
    assert_eq!(state.base["p8"].version, 9);
}

#[test]
fn conflicts_are_reported_and_a_short_answer_is_refused() {
    let uploads = [upload("a", 1), upload("b", 1)];
    let mut store = Script {
        answers: [
            Ok(vec![PushOutcome::Stored(5), PushOutcome::Conflict]),
            Ok(vec![PushOutcome::Stored(6)]),
        ]
        .into(),
        ..Script::default()
    };
    let mut state = CloudState::default();
    let save = |_: &CloudState| Ok::<_, CloudError>(());
    let report = push_all(&mut store, &uploads, &mut state, save).unwrap();
    assert_eq!(report.stored, 1);
    assert_eq!(report.conflicts, vec!["b".to_owned()]);
    let before = state.clone();
    assert_eq!(
        push_all(&mut store, &uploads, &mut state, save).unwrap_err(),
        CloudError::InvalidResponse
    );
    assert_eq!(state, before);
}

#[test]
fn a_database_for_newer_clients_asks_for_an_update() {
    let probe = |min_client_schema| CloudProbe {
        schema_version: 9,
        min_client_schema,
        last_version: 0,
        database_bytes: 0,
    };
    // Newer columns alone are fine; only the required client version decides.
    assert!(probe(CLOUD_SCHEMA_VERSION).ensure_supported().is_ok());
    assert_eq!(
        probe(CLOUD_SCHEMA_VERSION + 1).ensure_supported(),
        Err(CloudError::UpdateRequired)
    );
}
