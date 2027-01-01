use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::thread;

use hive_checklist::{Answers, Checklist, Choice, Sheet, serve};

const LIST: &str = r#"{"schema": 1, "title": "Features", "groups": [{"title": "Core", "items": [
    {"id": "sync", "title": "Sync", "suggest": "no", "why": "Rarely used"},
    {"id": "search", "title": "Search"}
]}]}"#;

fn ask(address: SocketAddr, host: &str, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    let length = body.len();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\n\r\n{body}"
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

fn saved(file: &Path) -> Answers {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn every_click_is_in_the_file_and_no_click_means_postponed() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("features.json");
    let answers = folder.path().join("features.answers.json");
    fs::write(&file, LIST).unwrap();

    let list = Checklist::read(&file).unwrap();
    let sheet = Sheet::open(&list, &file).unwrap();
    assert_eq!(saved(&answers).answers["search"].choice, Choice::Postponed);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let host = address.to_string();
    let page = thread::spawn(move || serve(listener, "secret", "ko", list, sheet).unwrap());
    // A browser's spare connection must not keep the others waiting.
    let _spare = TcpStream::connect(address).unwrap();

    assert!(ask(address, &host, "GET", "/secret/", "").contains("<!doctype html>"));
    assert!(ask(address, &host, "GET", "/secret/data", "").contains("Rarely used"));
    let click = r#"{"id": "sync", "choice": "yes", "note": "매일 씁니다"}"#;
    assert!(ask(address, &host, "POST", "/secret/answer", click).starts_with("HTTP/1.1 200"));
    let now = saved(&answers);
    assert_eq!(now.answers["sync"].choice, Choice::Yes);
    assert_eq!(now.answers["sync"].note, "매일 씁니다");
    assert!(!now.finished);

    let clear = r#"{"id": "sync", "choice": "no"}"#;
    for (host, path) in [("evil.example", "/secret/answer"), (host.as_str(), "/guess/answer")] {
        assert!(ask(address, host, "POST", path, clear).starts_with("HTTP/1.1 404"));
    }
    assert_eq!(saved(&answers).answers["sync"].choice, Choice::Yes);

    ask(address, &host, "POST", "/secret/finish", "{}");
    let sheet = page.join().unwrap();
    assert_eq!((sheet.count(Choice::Yes), sheet.count(Choice::Postponed)), (1, 1));
    assert!(saved(&answers).finished);

    let again = Sheet::open(&Checklist::read(&file).unwrap(), &file).unwrap();
    assert_eq!(again.answers.answers["sync"].note, "매일 씁니다");
}

#[test]
fn a_list_that_would_mix_up_answers_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("list.json");
    fs::write(&file, LIST.replace("search", "sync")).unwrap();
    assert!(Checklist::read(&file).unwrap_err().contains("used twice"));
}
