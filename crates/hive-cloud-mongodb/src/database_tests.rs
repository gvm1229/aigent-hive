use super::*;
use mongodb::options::{ServerAddress, Tls, TlsOptions};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::future::Future;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

const PASSWORD: &str = "Hv7-TESTONLY-password";
const LIMIT: Duration = Duration::from_secs(5);

fn run<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(work)
}

fn local(port: u16) -> ClientOptions {
    ClientOptions::builder()
        .hosts(vec![ServerAddress::Tcp {
            host: "127.0.0.1".into(),
            port: Some(port),
        }])
        .repl_set_name("rs0".to_owned())
        .build()
}

fn change(path: &str, base_version: u64, content: &str) -> PushItem {
    PushItem {
        path: path.into(),
        collection_id: "user-root".into(),
        content: content.into(),
        sha256: "sha256:x".into(),
        base_version,
        deleted: false,
        computer_id: "computer-1".into(),
    }
}

/// A server that speaks just enough of the protocol: it answers each command with the next
/// prepared answer for it, or with success, and keeps every command.
#[derive(Clone, Default)]
struct Server {
    answers: Arc<Mutex<HashMap<String, VecDeque<Document>>>>,
    seen: Arc<Mutex<Vec<(String, Document)>>>,
}

impl Server {
    fn start(self) -> (u16, Self) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = server.clone();
                std::thread::spawn(move || while server.serve(&stream, port).is_some() {});
            }
        });
        (port, self)
    }

    fn answer(self, command: &str, answer: Document) -> Self {
        self.answers
            .lock()
            .unwrap()
            .entry(command.into())
            .or_default()
            .push_back(answer);
        self
    }

    fn commands(&self) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.iter().map(|(name, _)| name.clone()).collect()
    }

    fn sent(&self, command: &str) -> Document {
        let seen = self.seen.lock().unwrap();
        let (_, found) = seen.iter().find(|(name, _)| name == command).unwrap();
        found.clone()
    }

    fn serve(&self, mut stream: &TcpStream, port: u16) -> Option<()> {
        let mut head = [0_u8; 16];
        stream.read_exact(&mut head).ok()?;
        let word = |at: usize| i32::from_le_bytes(head[at..at + 4].try_into().unwrap());
        let mut body = vec![0_u8; usize::try_from(word(0)).unwrap() - 16];
        stream.read_exact(&mut body).ok()?;
        assert_eq!(word(12), 2013, "only OP_MSG is expected");
        let mut command = message(&body[4..]);
        let name = command.keys().next().unwrap().clone();
        let mut reply = if name == "hello" {
            doc! {
                "ok": 1, "isWritablePrimary": true, "setName": "rs0", "maxWireVersion": 25,
                "minWireVersion": 0, "hosts": [format!("127.0.0.1:{port}")],
                "me": format!("127.0.0.1:{port}"), "logicalSessionTimeoutMinutes": 30,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            }
        } else {
            command.remove("lsid");
            let documents = command.get_array("documents").map_or(1, Vec::len);
            let count = i32::try_from(documents).unwrap();
            self.seen.lock().unwrap().push((name.clone(), command));
            let mut answers = self.answers.lock().unwrap();
            let next = answers.get_mut(&name).and_then(VecDeque::pop_front);
            next.unwrap_or_else(|| doc! { "ok": 1, "n": count, "nModified": 1 })
        };
        if !reply.contains_key("ok") {
            reply.insert("ok", 1);
        }
        let mut answer = vec![0_u8; 16];
        answer.extend(0_u32.to_le_bytes());
        answer.push(0);
        reply.to_writer(&mut answer).unwrap();
        let length = i32::try_from(answer.len()).unwrap();
        answer[0..4].copy_from_slice(&length.to_le_bytes());
        answer[8..12].copy_from_slice(&head[4..8]);
        answer[12..16].copy_from_slice(&2013_i32.to_le_bytes());
        stream.write_all(&answer).ok()
    }
}

/// The command, with the documents of its second part under their own name.
fn message(mut body: &[u8]) -> Document {
    let mut command = Document::new();
    let mut parts = Vec::new();
    while let Some((kind, rest)) = body.split_first() {
        let size = usize::try_from(i32::from_le_bytes(rest[..4].try_into().unwrap())).unwrap();
        let (part, left) = rest.split_at(size);
        if *kind == 0 {
            command = Document::from_reader(part).unwrap();
        } else {
            let end = part.iter().skip(4).position(|byte| *byte == 0).unwrap() + 4;
            let name = String::from_utf8(part[4..end].to_vec()).unwrap();
            let mut rows = &part[end + 1..];
            let mut documents = Vec::new();
            while !rows.is_empty() {
                documents.push(Bson::Document(Document::from_reader(&mut rows).unwrap()));
            }
            parts.push((name, documents));
        }
        body = left;
    }
    for (name, documents) in parts {
        command.insert(name, documents);
    }
    command
}

fn state(last_version: i64) -> Document {
    doc! { "value": { "_id": 1, "schema_version": 1, "min_client_schema": 1, "last_version": last_version } }
}

fn rows(collection: &str, rows: Vec<Document>) -> Document {
    doc! { "cursor": { "id": 0_i64, "ns": format!("{DATABASE}.{collection}"), "firstBatch": rows } }
}

fn refusal(code: i32, message: &str, labels: &[&str]) -> Document {
    doc! { "ok": 0, "code": code, "codeName": "Test", "errmsg": message, "errorLabels": labels }
}

fn busy() -> Document {
    refusal(112, "Write conflict", &[TRANSIENT_TRANSACTION_ERROR])
}

#[test]
fn one_push_is_one_transaction_that_starts_with_the_state() {
    let (port, server) = Server::default()
        .answer("findAndModify", state(7))
        .answer(
            "find",
            rows(ITEMS, vec![doc! { "_id": "b", "version": 4_i64 }]),
        )
        .start();
    let outcomes = run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        let items = [
            change("a", 0, "한글\n'"),
            change("b", 3, "old"),
            change("b", 4, "new"),
        ];
        database.push(&items).await.unwrap()
    });
    assert_eq!(
        serde_json::to_value(outcomes).unwrap(),
        json!([
            { "path": "a", "status": "stored", "version": 8 },
            { "path": "b", "status": "conflict" },
            { "path": "b", "status": "stored", "version": 9 },
        ])
    );
    let commands = server.commands();
    assert_eq!(
        commands[..6],
        [
            "findAndModify",
            "find",
            "delete",
            "insert",
            "update",
            "commitTransaction"
        ]
    );
    let first = server.sent("findAndModify");
    assert_eq!(first.get_bool("startTransaction"), Ok(true));
    let number = first.get_i64("txnNumber").unwrap();
    for command in ["find", "delete", "insert", "update", "commitTransaction"] {
        let sent = server.sent(command);
        assert_eq!(sent.get_i64("txnNumber"), Ok(number), "{command}");
        assert_eq!(sent.get_bool("autocommit"), Ok(false), "{command}");
    }
    let inserted = server.sent("insert");
    let inserted = inserted.get_array("documents").unwrap();
    assert_eq!(inserted.len(), 2);
    let first = inserted[0].as_document().unwrap();
    assert_eq!(first.get_str("content"), Ok("한글\n'"));
    assert_eq!(first.get_i64("version"), Ok(8));
    let updated = server.sent("update").to_string();
    assert!(updated.contains("\"last_version\": 9"), "{updated}");
}

#[test]
fn a_new_computer_gets_the_next_number_and_a_known_one_keeps_it() {
    let row = |id: &str, number: i64| {
        doc! { "_id": id, "os": "windows", "number": number, "last_sync_on": "2026-12-25" }
    };
    let list = || rows(COMPUTERS, vec![row("abcd1234", 1), row("efgh5678", 2)]);
    let mut counted = state(7);
    counted
        .get_document_mut("value")
        .unwrap()
        .insert("computers", 2_i64);
    let (port, server) = Server::default()
        .answer("update", doc! { "n": 0, "nModified": 0 })
        .answer("findAndModify", counted)
        .answer("find", list())
        .answer("find", list())
        .start();
    let shown = run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        let first = database.seen("efgh5678", "windows", "2026-12-25").await;
        database
            .seen("efgh5678", "windows", "2026-12-26")
            .await
            .unwrap();
        assert!(database.forget("abcd1234").await.unwrap());
        for (computer, day) in [("a$b", "2026-12-25"), ("abcd1234", "yesterday!")] {
            let refused = database.seen(computer, "windows", day).await;
            assert_eq!(refused.unwrap_err(), Problem::InvalidRequest);
        }
        first.unwrap()
    });
    assert_eq!(
        serde_json::to_value(&shown[1]).unwrap(),
        json!({ "computer_id": "efgh5678", "os": "windows", "number": 2, "last_sync_on": "2026-12-25" })
    );
    assert_eq!(
        server.commands(),
        [
            "update",
            "findAndModify",
            "insert",
            "find",
            "update",
            "find",
            "delete"
        ]
    );
    let inserted = server.sent("insert");
    let inserted = inserted.get_array("documents").unwrap()[0].as_document();
    assert_eq!(inserted.unwrap().get_i64("number"), Ok(2));
}

#[test]
fn a_push_without_a_fitting_change_writes_nothing() {
    let (port, server) = Server::default()
        .answer("findAndModify", state(7))
        .answer("find", rows(ITEMS, vec![]))
        .start();
    let outcomes = run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        database.push(&[change("a", 3, "x")]).await.unwrap()
    });
    assert_eq!(outcomes[0].status, "conflict");
    assert_eq!(
        server.commands(),
        ["findAndModify", "find", "abortTransaction"]
    );
}

#[test]
fn a_busy_database_is_tried_again_and_only_for_a_limited_time() {
    let (port, server) = Server::default()
        .answer("findAndModify", busy())
        .answer("findAndModify", busy())
        .answer("findAndModify", state(0))
        .answer("find", rows(ITEMS, vec![]))
        .answer(
            "commitTransaction",
            refusal(91, "stopping", &[UNKNOWN_TRANSACTION_COMMIT_RESULT]),
        )
        .start();
    let outcomes = run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        database.push(&[change("a", 0, "x")]).await.unwrap()
    });
    assert_eq!(outcomes[0].version, Some(1));
    let count = |name: &str| server.commands().iter().filter(|one| *one == name).count();
    assert_eq!((count("findAndModify"), count("insert")), (3, 1));
    assert!(count("commitTransaction") >= 2);

    let mut server = Server::default();
    for _ in 0..50 {
        server = server.answer("findAndModify", busy());
    }
    let (port, _) = server.start();
    let started = Instant::now();
    let error = run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        database.retry_time = Duration::from_millis(400);
        database.push(&[change("a", 0, "x")]).await.unwrap_err()
    });
    assert_eq!(error, Problem::RateLimited);
    assert!(started.elapsed() < LIMIT);
}

#[test]
fn a_page_ends_at_its_size_but_never_before_its_first_row() {
    let row = |version: i64, size: usize| {
        doc! { "_id": format!("n{version}"), "collection_id": "user-root", "content": "x".repeat(size),
        "sha256": "s", "version": version, "deleted": false }
    };
    let (port, _) = Server::default()
        .answer("find", rows(ITEMS, vec![row(1, 9_000_000), row(2, 10)]))
        .answer(
            "find",
            rows(
                ITEMS,
                vec![row(2, 4_000_000), row(3, 4_000_000), row(4, 4_000_000)],
            ),
        )
        .answer(
            "find",
            rows(ITEMS, vec![doc! { "_id": "broken", "version": -1_i64 }]),
        )
        .start();
    run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        let versions = |rows: Vec<Row>| rows.iter().map(|row| row.version).collect::<Vec<_>>();
        assert_eq!(versions(database.pull(0).await.unwrap()), [1]);
        assert_eq!(versions(database.pull(1).await.unwrap()), [2, 3]);
        assert_eq!(
            database.pull(4).await.unwrap_err(),
            Problem::InvalidResponse
        );
    });
}

#[test]
fn a_missing_newer_or_refusing_database_has_its_own_word() {
    let newer = doc! { "_id": 1, "schema_version": 2, "min_client_schema": 1, "last_version": 0 };
    let (port, server) = Server::default()
        .answer("find", rows(STATE, vec![]))
        .answer("findAndModify", doc! { "value": null })
        .answer("find", rows(STATE, vec![newer]))
        .answer("find", refusal(13, PASSWORD, &[]))
        .answer("find", refusal(8000, "you are over your space quota", &[]))
        .start();
    run(async {
        let mut database = Database::open(local(port), LIMIT).unwrap();
        assert_eq!(database.probe().await.unwrap_err(), Problem::NotInstalled);
        let push = database.push(&[change("a", 0, "x")]).await;
        assert_eq!(push.unwrap_err(), Problem::NotInstalled);
        assert_eq!(
            database.install().await.unwrap_err(),
            Problem::UpdateRequired
        );
        assert!(!server.commands().contains(&"createIndexes".to_owned()));
        let refused = database.probe().await.unwrap_err();
        assert_eq!(serde_json::to_value(refused).unwrap(), "unauthorized");
        assert_eq!(database.pull(0).await.unwrap_err(), Problem::Restricted);
        let many = vec![change("a", 0, "x"); MAX_ITEMS + 1];
        assert_eq!(database.push(&many).await.unwrap_err(), Problem::TooLarge);
        let large = [change("a", 0, &"x".repeat(MAX_CONTENT_BYTES + 1))];
        assert_eq!(database.push(&large).await.unwrap_err(), Problem::TooLarge);
    });
}

/// The size counts documents before compression, as the free limit does.
#[test]
fn a_probe_adds_the_sizes_of_documents_and_indexes() {
    let found =
        doc! { "_id": 1, "schema_version": 1, "min_client_schema": 1, "last_version": 3_i64 };
    let (port, _) = Server::default()
        .answer("find", rows(STATE, vec![found]))
        .answer(
            "dbStats",
            doc! { "dataSize": 1000.0, "indexSize": 24, "storageSize": 5 },
        )
        .start();
    let probe = run(async { Database::open(local(port), LIMIT).unwrap().probe().await }).unwrap();
    assert_eq!((probe.last_version, probe.database_bytes), (3, 1024));
}

/// Accept connections and hand each to `greet`.
fn doorkeeper(greet: impl Fn(TcpStream) + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || listener.incoming().flatten().for_each(greet));
    port
}

fn encrypted(port: u16) -> Problem {
    let mut options = local(port);
    options.tls = Some(Tls::Enabled(TlsOptions::default()));
    options.credential = Some(
        Credential::builder()
            .username("hive_sync_abcd1234".to_owned())
            .password(PASSWORD.to_owned())
            .build(),
    );
    let started = Instant::now();
    let problem = run(async {
        let mut database = Database::open(options, Duration::from_secs(2)).unwrap();
        database.probe().await.unwrap_err()
    });
    assert!(started.elapsed() < Duration::from_secs(10));
    problem
}

/// SB-50: the three reasons for "no connection" stay apart.
#[test]
fn a_refused_address_a_wrong_certificate_and_no_internet_are_told_apart() {
    // What Atlas does with an address that is not on its list: an alert during the handshake.
    let alert = doorkeeper(|mut stream| {
        let _ = stream.read(&mut [0_u8; 4096]);
        let _ = stream.write_all(&[21, 3, 3, 0, 2, 2, 80]);
    });
    assert_eq!(encrypted(alert), Problem::AddressNotAllowed);

    let issued = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(issued.signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![issued.cert.der().clone()], key.into())
    .unwrap();
    let config = Arc::new(config);
    let received = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&received);
    let stranger = doorkeeper(move |stream| {
        let session = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
        let mut stream = rustls::StreamOwned::new(session, stream);
        let _ = stream.read_to_end(&mut kept.lock().unwrap());
    });
    assert_eq!(encrypted(stranger), Problem::Untrusted);
    assert_eq!(*received.lock().unwrap(), Vec::<u8>::new());

    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let problem = encrypted(port);
    // Windows answers a closed local port only after a while.
    let slow = cfg!(windows) && problem == Problem::AddressNotAllowed;
    assert!(problem == Problem::Offline || slow, "{problem:?}");
}

/// The local port of a disposable replica set without sign-in. CI starts one on Linux, so a
/// missing server fails there.
fn real_server() -> Option<u16> {
    let Ok(port) = std::env::var("HIVE_TEST_MONGODB_PORT") else {
        let required =
            cfg!(target_os = "linux") && std::env::var("CI").is_ok_and(|value| value == "true");
        assert!(!required, "this CI job has no MongoDB");
        eprintln!("skipped: no MongoDB server; set HIVE_TEST_MONGODB_PORT");
        return None;
    };
    Some(port.parse().unwrap())
}

/// One server, so the tests that need an empty database run inside one test.
#[test]
fn a_real_server_keeps_every_promise() {
    let Some(port) = real_server() else { return };
    run(async {
        let open = || Database::open(local(port), Duration::from_secs(30)).unwrap();
        let mut database = open();
        let empty = async |database: &mut Database| {
            database.client.database(DATABASE).drop().await.unwrap();
            assert_eq!(database.probe().await.unwrap_err(), Problem::NotInstalled);
            let push = database.push(&[change("a", 0, "x")]).await;
            assert_eq!(push.unwrap_err(), Problem::NotInstalled);
            assert_eq!(database.install().await.unwrap().last_version, 0);
        };
        empty(&mut database).await;
        same_results(&mut database).await;
        // Installing again keeps the knowledge.
        assert_eq!(database.install().await.unwrap().last_version, 6);

        empty(&mut database).await;
        four_computers(&mut database, &open).await;

        empty(&mut database).await;
        database.push(&[change("a", 0, "x")]).await.unwrap();
        let mut writers = tokio::task::JoinSet::new();
        for number in 0..6 {
            let mut writer = open();
            writers.spawn(async move {
                let outcome = writer.push(&[change("a", 1, &number.to_string())]).await;
                outcome.unwrap()[0].status
            });
        }
        let mut results = writers.join_all().await;
        results.sort_unstable();
        assert_eq!(
            results,
            ["conflict", "conflict", "conflict", "conflict", "conflict", "stored"]
        );

        empty(&mut database).await;
        let batch: Vec<_> = (0..500).map(|n| change(&format!("n{n}"), 0, "x")).collect();
        database.push(&batch).await.unwrap();
        database.push(&[change("last", 0, "x")]).await.unwrap();
        assert_eq!(database.pull(0).await.unwrap().len(), 500);
        assert_eq!(database.pull(500).await.unwrap().len(), 1);
        database.client.database(DATABASE).drop().await.unwrap();
    });
}

fn seen(step: &Value) -> Option<[&str; 3]> {
    let words = step.get("seen")?;
    Some([0, 1, 2].map(|at| words[at].as_str().unwrap()))
}

/// SB-54.
async fn same_results(database: &mut Database) {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/cloud/same-results.json"
    ))
    .unwrap();
    for step in cases["steps"].as_array().unwrap() {
        let answer = if let Some(items) = step.get("push") {
            let items: Vec<PushItem> = serde_json::from_value(items.clone()).unwrap();
            serde_json::to_value(database.push(&items).await.unwrap())
        } else if let Some(since) = step.get("pull") {
            serde_json::to_value(database.pull(since.as_u64().unwrap()).await.unwrap())
        } else if let Some([computer, system, day]) = seen(step) {
            serde_json::to_value(database.seen(computer, system, day).await.unwrap())
        } else if let Some(computer) = step.get("forget") {
            serde_json::to_value(database.forget(computer.as_str().unwrap()).await.unwrap())
        } else {
            let mut probe = serde_json::to_value(database.probe().await.unwrap()).unwrap();
            let bytes = probe.as_object_mut().unwrap().remove("database_bytes");
            assert!(bytes.unwrap().as_u64().unwrap() > 0);
            Ok(probe)
        };
        assert_eq!(answer.unwrap(), step["answer"], "{step}");
    }
}

/// SB-10: a reader that follows along misses nothing while four computers write.
async fn four_computers(database: &mut Database, open: &impl Fn() -> Database) {
    let mut writers = tokio::task::JoinSet::new();
    for computer in 0..4 {
        let mut writer = open();
        writers.spawn(async move {
            for index in 0..25 {
                let pair = [
                    change(&format!("{computer}/{index}/a"), 0, "x"),
                    change(&format!("{computer}/{index}/b"), 0, "x"),
                ];
                let outcomes = writer.push(&pair).await.unwrap();
                assert!(outcomes.iter().all(|one| one.status == "stored"));
            }
        });
    }
    let (mut seen, mut since) = (Vec::new(), 0);
    loop {
        while let Some(done) = writers.try_join_next() {
            done.unwrap();
        }
        let finished = writers.is_empty();
        let page = database.pull(since).await.unwrap();
        since = page.last().map_or(since, |row| row.version);
        let ended = page.is_empty();
        seen.extend(page.into_iter().map(|row| row.path));
        if finished && ended {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!((seen.len(), since), (200, 200));
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 200);
}
