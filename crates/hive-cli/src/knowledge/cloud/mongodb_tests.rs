use super::super::credential::new_password;
use super::super::mongodb_program::MongodbProgram;
use super::super::store::{pull_all, push_all};
use super::*;
use hive_wiki::cloud_sync::CloudState;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

const PASSWORD: &str = "Hv7-TESTONLY-password";
const HOST: &str = "hive-knowledge.abc12.mongodb.net";
const CASES: &str = include_str!("../../../../../tests/fixtures/cloud/same-results.json");

/// Stands in for the real program: keeps everything it is told in `heard`, and answers with
/// the next line of `answers`. The line `silence` makes it wait, and no line makes it end.
const FAKE: &str = r#"
use std::io::{BufRead, Write};
fn main() {
    let program = std::env::current_exe().unwrap();
    let folder = program.parent().unwrap();
    let answers = std::fs::read_to_string(folder.join("answers")).unwrap();
    let mut heard = std::fs::OpenOptions::new()
        .create(true).append(true).open(folder.join("heard")).unwrap();
    let names: Vec<_> = std::env::vars().map(|(name, _)| name).collect();
    writeln!(heard, "{} {}", std::env::args().count(), names.join(",")).unwrap();
    let mut lines = std::io::stdin().lock().lines();
    writeln!(heard, "{}", lines.next().unwrap().unwrap()).unwrap();
    let mut answers = answers.lines();
    while let Some(Ok(line)) = lines.next() {
        writeln!(heard, "{line}").unwrap();
        match answers.next() {
            Some("silence") => std::thread::sleep(std::time::Duration::from_secs(60)),
            Some(answer) => println!("{answer}"),
            None => return,
        }
    }
}
"#;

fn fake_program() -> &'static [u8] {
    static PROGRAM: OnceLock<Vec<u8>> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let home = tempfile::tempdir().unwrap();
        let source = home.path().join("fake.rs");
        std::fs::write(&source, FAKE).unwrap();
        let program = home.path().join("fake.exe");
        let built = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg("-o")
            .args([&program, &source])
            .status()
            .unwrap();
        assert!(built.success());
        std::fs::read(program).unwrap()
    })
}

struct Fake {
    home: tempfile::TempDir,
    store: Mongodb,
}

impl Fake {
    fn new(answers: &[Value]) -> Self {
        let lines: Vec<_> = answers
            .iter()
            .map(|answer| {
                answer
                    .as_str()
                    .map_or_else(|| answer.to_string(), str::to_owned)
            })
            .collect();
        let home = tempfile::tempdir().unwrap();
        let digest = hive_core::sha256_digest(fake_program());
        let program = MongodbProgram::with_digest(home.path(), digest.strip_prefix("sha256:"));
        program.install(|_, _| Ok(fake_program().to_vec())).unwrap();
        let installed = program.verified().unwrap();
        if cfg!(unix) {
            // Linux refuses to start a file that any process holds open for writing. Another
            // test that starts a program right now can hold this one, so `cp` writes the copy
            // that runs and this process never opens it.
            let copy = installed.with_extension("copy");
            let copied = Command::new("cp").args([&installed, &copy]).status();
            assert!(copied.unwrap().success());
            std::fs::rename(&copy, &installed).unwrap();
        }
        let folder = installed.parent().unwrap().to_owned();
        std::fs::write(folder.join("answers"), lines.join("\n")).unwrap();
        let address = computer_address(HOST, "abcd1234", PASSWORD).unwrap();
        let store = Mongodb::new(program, &address, "computer-1".into()).unwrap();
        Self { home, store }
    }

    fn heard(&self) -> Vec<String> {
        let path: PathBuf = self.home.path().join(".hive/runtime/cloud/programs/heard");
        let text = std::fs::read_to_string(path).unwrap();
        text.lines().map(str::to_owned).collect()
    }
}

fn uploads(items: &Value) -> Vec<CloudUpload> {
    let text = |item: &Value, key: &str| item[key].as_str().unwrap().to_owned();
    let items = items.as_array().unwrap().iter();
    items
        .map(|item| CloudUpload {
            path: text(item, "path"),
            collection_id: text(item, "collection_id"),
            content: text(item, "content"),
            sha256: text(item, "sha256"),
            base_version: item["base_version"].as_u64().unwrap(),
            deleted: item["deleted"].as_bool().unwrap(),
        })
        .collect()
}

/// SB-54, the Hive side: the shared cases travel through the program unchanged. The program
/// reads the same file in its own tests.
#[test]
fn every_shared_case_is_sent_and_read_as_written() {
    let cases: Value = serde_json::from_str(CASES).unwrap();
    let steps = cases["steps"].as_array().unwrap();
    let answers: Vec<_> = steps
        .iter()
        .map(|step| {
            let mut answer = step["answer"].clone();
            if step.get("probe").is_some() {
                answer["database_bytes"] = json!(2048);
            }
            json!({ "ok": answer })
        })
        .collect();
    let mut fake = Fake::new(&answers);
    for step in steps {
        let answer = step["answer"].as_array();
        if let Some(items) = step.get("push") {
            let outcomes = fake.store.push(&uploads(items)).unwrap();
            for (outcome, expected) in outcomes.iter().zip(answer.unwrap()) {
                let expected = expected["version"]
                    .as_u64()
                    .map_or(PushOutcome::Conflict, PushOutcome::Stored);
                assert_eq!(*outcome, expected);
            }
        } else if let Some(since) = step.get("pull") {
            let rows = fake.store.pull(since.as_u64().unwrap()).unwrap();
            let shown: Vec<_> = rows
                .iter()
                .map(|row| (&*row.content, row.version))
                .collect();
            let expected = answer.unwrap().iter();
            let expected: Vec<_> = expected
                .map(|row| {
                    (
                        row["content"].as_str().unwrap(),
                        row["version"].as_u64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(shown, expected);
        } else if let Some(words) = step.get("seen") {
            // The list keeps every computer; this store always speaks for its own.
            let list = fake
                .store
                .seen(words[1].as_str().unwrap(), words[2].as_str().unwrap());
            assert_eq!(serde_json::to_value(list.unwrap()).unwrap(), step["answer"]);
        } else if let Some(computer) = step.get("forget") {
            fake.store.forget(computer.as_str().unwrap()).unwrap();
        } else {
            let probe = fake.store.probe().unwrap().ensure_supported().unwrap();
            assert_eq!((probe.last_version, probe.database_bytes), (6, 2048));
        }
    }
    let heard = fake.heard();
    // One start for all calls. The password is on standard input only.
    assert_eq!(heard.len(), steps.len() + 2);
    let (arguments, names) = heard[0].split_once(' ').unwrap();
    assert_eq!(arguments, "1");
    assert!(
        names.split(',').all(|name| name.is_empty()
            || name.eq_ignore_ascii_case("SystemRoot")
            || name.starts_with("__CF")),
        "{names}"
    );
    let first: Value = serde_json::from_str(&heard[1]).unwrap();
    assert_eq!(
        first,
        json!({ "host": HOST, "user": "hive_sync_abcd1234", "password": PASSWORD })
    );
    for (line, step) in heard[2..].iter().zip(steps) {
        let line: Value = serde_json::from_str(line).unwrap();
        assert!(!line.to_string().contains(PASSWORD));
        if let Some(items) = step.get("push") {
            assert_eq!(line, json!({ "call": "push", "items": items }));
        } else if let Some(since) = step.get("pull") {
            assert_eq!(line, json!({ "call": "pull", "since": since }));
        } else if let Some(words) = step.get("seen") {
            assert_eq!(
                line,
                json!({ "call": "seen", "computer": "computer-1", "system": words[1], "day": words[2] })
            );
        } else if let Some(computer) = step.get("forget") {
            assert_eq!(line, json!({ "call": "forget", "computer": computer }));
        } else {
            assert_eq!(line, json!({ "call": "probe" }));
        }
    }
}

/// SB-7: the program's list of words and Hive's stay equal.
#[test]
fn every_word_of_the_program_has_its_own_error() {
    let source = include_str!("../../../../hive-cloud-mongodb/src/problem.rs");
    let (_, list) = source.split_once("pub(crate) enum Problem {").unwrap();
    let (list, _) = list.split_once("\n}").unwrap();
    let mut words = 0;
    for name in list
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("///"))
    {
        let Some(name) = name.strip_suffix(',') else {
            continue;
        };
        let mut word = String::new();
        for letter in name.chars() {
            if letter.is_uppercase() && !word.is_empty() {
                word.push('_');
            }
            word.extend(letter.to_lowercase());
        }
        let unnamed = matches!(word.as_str(), "invalid_request" | "invalid_response");
        assert_eq!(
            problem(&word) == CloudError::InvalidResponse,
            unnamed,
            "{word}"
        );
        words += 1;
    }
    assert_eq!(words, 15);
}

#[test]
fn a_refusal_never_shows_the_password_and_the_next_call_starts_again() {
    let mut fake = Fake::new(&[json!({ "error": "address_not_allowed" })]);
    let error = fake.store.probe().unwrap_err();
    assert_eq!(error, CloudError::AddressNotAllowed);
    assert_eq!(
        fake.store.pull(0).unwrap_err(),
        CloudError::AddressNotAllowed
    );
    assert_eq!(fake.heard().len(), 6);
    assert!(!format!("{:?}{error:?}{}", fake.store, error.code()).contains(PASSWORD));

    let empty = json!({ "schema_version": 1, "min_client_schema": 1, "last_version": 0,
        "database_bytes": 0 });
    let mut fake = Fake::new(&[json!({ "ok": empty })]);
    assert_eq!(fake.store.install().unwrap().last_version, 0);
    assert_eq!(fake.heard()[2], r#"{"call":"install"}"#);

    let mut fake = Fake::new(&[json!({ "error": PASSWORD })]);
    let error = fake.store.probe().unwrap_err();
    assert_eq!(error, CloudError::InvalidResponse);
    for broken in [json!("<html>"), json!({ "ok": [] }), json!({ "ok": null })] {
        let error = Fake::new(&[broken]).store.probe().unwrap_err();
        assert!(matches!(
            error,
            CloudError::InvalidResponse | CloudError::NotInstalled
        ));
    }
}

#[test]
fn a_silent_or_ended_program_never_blocks_hive() {
    let mut fake = Fake::new(&[json!("silence")]);
    fake.store.timeout = Duration::from_millis(500);
    let started = Instant::now();
    assert_eq!(fake.store.probe().unwrap_err(), CloudError::TimedOut);
    // More text than a pipe holds.
    let large = json!([{ "path": "a", "collection_id": "c", "content": "x".repeat(2_000_000),
        "sha256": "s", "base_version": 0, "deleted": false }]);
    assert_eq!(
        fake.store.push(&uploads(&large)).unwrap_err(),
        CloudError::TimedOut
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    let mut fake = Fake::new(&[]);
    assert_eq!(fake.store.probe().unwrap_err(), CloudError::ProgramFailed);
}

/// SB-52: without the right program only the cloud call fails.
#[test]
fn a_missing_or_changed_program_is_named_and_never_started() {
    let mut fake = Fake::new(&[json!({ "ok": [] })]);
    let program = fake.store.program.verified().unwrap();
    let mut bytes = std::fs::read(&program).unwrap();
    bytes.push(0);
    std::fs::write(&program, bytes).unwrap();
    assert_eq!(fake.store.pull(0).unwrap_err(), CloudError::ProgramChanged);
    std::fs::remove_file(&program).unwrap();
    assert_eq!(fake.store.pull(0).unwrap_err(), CloudError::ProgramMissing);
    assert!(!program.with_file_name("heard").exists());
    // The shared loops change nothing on this computer.
    let mut state = CloudState::default();
    let before = state.clone();
    let cases: Value = serde_json::from_str(CASES).unwrap();
    let sent = uploads(&cases["steps"][0]["push"]);
    let save = |_: &CloudState| -> Result<(), CloudError> { panic!("nothing was stored") };
    assert_eq!(
        push_all(&mut fake.store, &sent, &mut state, save).unwrap_err(),
        CloudError::ProgramMissing
    );
    assert_eq!(
        pull_all(&mut fake.store, 0).unwrap_err(),
        CloudError::ProgramMissing
    );
    assert_eq!(state, before);
}

/// SB-9.
#[test]
fn only_an_atlas_address_and_a_computer_user_are_accepted() {
    let made = computer_address(&format!("{SCHEME}{HOST}"), "abcd1234", PASSWORD).unwrap();
    let good = format!("{SCHEME}hive_sync_abcd1234:{PASSWORD}@{HOST}/");
    assert_eq!(made.expose(), good);
    assert!(computer_address(HOST, "abcd1234", &new_password().unwrap()).is_ok());
    let read = |text: &str| Address::parse(&Secret::new(text.into())).map(drop);
    assert_eq!(read(&good), Ok(()));
    for host in [
        "example.com",
        "a.mongodb.net.example.com",
        "evilmongodb.net",
        "a..mongodb.net",
        "127.0.0.1",
        "a.mongodb.net,b.mongodb.net",
        "x@a.mongodb.net",
        "a.mongodb.net/?tls=false",
    ] {
        assert!(
            computer_address(host, "abcd1234", PASSWORD).is_err(),
            "{host}"
        );
    }
    for text in [
        "",
        "mongodb://a.mongodb.net/",
        &format!("{good}?tls=false"),
        &format!("{SCHEME}{HOST}/"),
    ] {
        assert_eq!(read(text), Err(CloudError::InvalidTarget), "{text}");
    }
    // The owner's user can do more than synchronization needs.
    for account in [
        "admin:x",
        "hive_sync_abcd1234:",
        "hive_sync_x:x",
        "hive_sync_abcd1234:a%40",
    ] {
        let text = format!("{SCHEME}{account}@{HOST}/");
        assert_eq!(read(&text), Err(CloudError::Unauthorized), "{account}");
    }
}
