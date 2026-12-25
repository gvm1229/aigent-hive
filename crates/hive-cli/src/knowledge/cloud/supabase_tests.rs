use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const KEY: &str = "sb_secret_TESTONLY-value_123";
const REF: &str = "abcdefghijklmnopqrst";

/// Local HTTP server: one prepared answer per request; keeps every request it received.
struct Server {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

fn answer(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn serve(answers: Vec<String>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    std::thread::spawn(move || {
        for reply in answers {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut text = Vec::new();
            let mut buffer = [0_u8; 4096];
            loop {
                let read = stream.read(&mut buffer).unwrap_or(0);
                text.extend_from_slice(&buffer[..read]);
                let shown = String::from_utf8_lossy(&text).to_lowercase();
                let complete = shown.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    body.len() >= length
                });
                if complete || read == 0 {
                    break;
                }
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&text).into_owned());
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Server { base, requests }
}

fn client(base: &str, timeout: Duration) -> Supabase {
    Supabase::with_base(
        base.to_owned(),
        Secret::new(KEY.into()),
        "computer-1".into(),
        false,
        timeout,
    )
    .unwrap()
}

fn after(reply: String) -> CloudError {
    let server = serve(vec![reply]);
    client(&server.base, Duration::from_secs(5))
        .probe()
        .unwrap_err()
}

fn upload(path: &str, base_version: u64) -> CloudUpload {
    CloudUpload {
        path: path.into(),
        collection_id: "user-root".into(),
        content: "한글 내용\n".into(),
        sha256: "sha256:x".into(),
        base_version,
        deleted: false,
    }
}

#[test]
fn every_refusal_has_its_own_reason_and_never_shows_the_key() {
    let echo = format!("{{\"message\":\"{KEY}\"}}");
    let cases = [
        ("401 Unauthorized", CloudError::Unauthorized),
        ("403 Forbidden", CloudError::Unauthorized),
        ("402 Payment Required", CloudError::Restricted),
        ("540 Project Paused", CloudError::Paused),
        ("500 Internal Server Error", CloudError::Service(500)),
        ("503 Service Unavailable", CloudError::Service(503)),
        ("544 Gateway Timeout", CloudError::TimedOut),
        ("413 Payload Too Large", CloudError::TooLarge),
        ("404 Not Found", CloudError::Service(404)),
        ("204 No Content", CloudError::Service(204)),
    ];
    for (status, expected) in cases {
        let error = after(answer(status, "", &echo));
        assert_eq!(error, expected, "{status}");
        assert!(!format!("{error:?}{}", error.code()).contains(KEY));
    }
    assert_eq!(
        after(answer("429 Too Many Requests", "Retry-After: 7\r\n", "")),
        CloudError::RateLimited(Some(7))
    );
    assert_eq!(
        after(answer("429 Too Many Requests", "", "")),
        CloudError::RateLimited(None)
    );
    assert_eq!(
        after(answer("404 Not Found", "", r#"{"code":"PGRST202"}"#)),
        CloudError::NotInstalled
    );
    assert_eq!(
        after(answer("200 OK", "", "null")),
        CloudError::NotInstalled
    );
    assert_eq!(
        after(answer("200 OK", "", "<html>")),
        CloudError::InvalidResponse
    );
    // An oversized error page still reports its status.
    assert_eq!(
        after(answer("500 Error", "", &"x".repeat(100_000))),
        CloudError::Service(500)
    );
}

#[test]
fn a_silent_or_missing_server_ends_in_time() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let started = std::time::Instant::now();
    let error = client(&base, Duration::from_millis(300)).probe();
    assert_eq!(error.unwrap_err(), CloudError::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(listener);
    let error = client(&base, Duration::from_secs(5)).probe().unwrap_err();
    assert!(
        matches!(error, CloudError::Offline | CloudError::TimedOut),
        "{error:?}"
    );
}

#[test]
fn a_redirect_is_refused_and_the_other_address_receives_nothing() {
    let other = serve(vec![answer("200 OK", "", "null")]);
    for status in ["301 Moved", "302 Found", "307 Temporary", "308 Permanent"] {
        let location = format!("Location: {}/rest\r\n", other.base);
        assert_eq!(
            after(answer(status, &location, "")),
            CloudError::Redirected,
            "{status}"
        );
    }
    assert!(other.requests.lock().unwrap().is_empty());
}

#[test]
fn only_the_project_address_and_a_current_secret_key_are_accepted() {
    let build = |target: &str, key: &str| {
        Supabase::new(target, Secret::new(key.into()), "computer-1".into()).map(|store| store.base)
    };
    assert_eq!(
        build(REF, KEY).unwrap(),
        "https://abcdefghijklmnopqrst.supabase.co"
    );
    for target in [
        "",
        "short",
        "abcdefghijklmnopqrs/",
        "abcdefghijklmnopqr.x",
        "ABCDEFGHIJKLMNOPQRST",
        "evil.example/#abcdef",
    ] {
        assert_eq!(build(target, KEY).unwrap_err(), CloudError::InvalidTarget);
    }
    for key in [
        "",
        "sb_secret_",
        "sb_publishable_abc",
        "eyJhbGciOi.legacy.jwt",
        "sb_secret_a\r\nx: y",
    ] {
        assert_eq!(build(REF, key).unwrap_err(), CloudError::Unauthorized);
    }
    let store = Supabase::new(REF, Secret::new(KEY.into()), "computer-1".into()).unwrap();
    assert!(!format!("{store:?}").contains(KEY));
    // The product client never speaks plain HTTP.
    let mut plain = Supabase::with_base(
        "http://127.0.0.1:9".into(),
        Secret::new(KEY.into()),
        "computer-1".into(),
        true,
        Duration::from_secs(1),
    )
    .unwrap();
    assert!(plain.probe().is_err());
}

#[test]
fn sending_and_reading_use_the_agreed_form() {
    let stored = r#"[{"path":"a","status":"stored","version":8},{"path":"b","status":"conflict"}]"#;
    let page = r#"[{"path":"a","collection_id":"user-root","content":"한글","sha256":"sha256:x","version":8,"deleted":false,"later_column":1}]"#;
    let probe = r#"{"schema_version":1,"min_client_schema":1,"last_version":8,"database_bytes":1234,"later":true}"#;
    let server = serve(vec![
        answer("200 OK", "", stored),
        answer("200 OK", "", page),
        answer("200 OK", "", probe),
    ]);
    let mut store = client(&server.base, Duration::from_secs(5));
    assert_eq!(
        store.push(&[upload("a", 3), upload("b", 0)]).unwrap(),
        vec![PushOutcome::Stored(8), PushOutcome::Conflict]
    );
    assert_eq!(store.pull(3).unwrap()[0].content, "한글");
    assert_eq!(store.probe().unwrap().database_bytes, 1234);
    assert_eq!(store.push(&[]).unwrap(), Vec::new());

    let requests = server.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].starts_with("POST /rest/v1/rpc/hive_push "));
    assert!(requests[1].starts_with("POST /rest/v1/rpc/hive_pull "));
    for request in requests.iter() {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(head.contains(&format!("apikey: {KEY}")));
        assert!(!head.to_lowercase().contains("authorization"));
        assert!(!body.contains(KEY));
    }
    let body: serde_json::Value =
        serde_json::from_str(requests[0].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["items"][0]["base_version"], 3);
    assert_eq!(body["items"][0]["computer_id"], "computer-1");
    assert_eq!(body["items"][0]["content"], "한글 내용\n");
}

#[test]
fn an_answer_that_does_not_match_the_sent_changes_is_refused() {
    for reply in [
        "[]",
        r#"[{"path":"other","status":"stored","version":8}]"#,
        r#"[{"path":"a","status":"stored"}]"#,
        r#"[{"path":"a","status":"stored","version":3}]"#,
        r#"[{"path":"a","status":"maybe","version":8}]"#,
    ] {
        let server = serve(vec![answer("200 OK", "", reply)]);
        let mut store = client(&server.base, Duration::from_secs(5));
        assert_eq!(
            store.push(&[upload("a", 3)]).unwrap_err(),
            CloudError::InvalidResponse,
            "{reply}"
        );
    }
}

/// The limits and the version live in Rust and in SQL; they must stay equal.
#[test]
fn the_installed_sql_matches_the_client_limits() {
    use super::super::store::{CLOUD_SCHEMA_VERSION, MAX_BATCH_BYTES, MAX_BATCH_ITEMS};
    for text in [
        format!("jsonb_array_length(items) > {MAX_BATCH_ITEMS}"),
        format!("order by version limit {MAX_BATCH_ITEMS}"),
        format!("total <= {MAX_BATCH_BYTES}"),
        format!("installed > {CLOUD_SCHEMA_VERSION}"),
        format!("values (1, {CLOUD_SCHEMA_VERSION}, 1, 0)"),
    ] {
        assert!(INSTALL_SQL.contains(&text), "{text}");
    }
}

/// SB-33: the computers travel through functions of their own, and a replaced key gets nothing.
#[test]
fn the_list_of_computers_is_read_and_a_replaced_key_is_refused() {
    let list =
        r#"[{"computer_id":"computer1","os":"macos","number":1,"last_sync_on":"2026-12-25"}]"#;
    let refused = || answer("401 Unauthorized", "", r#"{"message":"Invalid API key"}"#);
    let server = serve(vec![
        answer("200 OK", "", list),
        answer("200 OK", "", "true"),
        answer("200 OK", "", r#"{"knowledge":2,"last_sync_on":null}"#),
        answer("404 Not Found", "", r#"{"code":"PGRST202"}"#),
        refused(),
        refused(),
        refused(),
    ]);
    let mut store = client(&server.base, Duration::from_secs(5));
    let computers = store.seen("macos", "2026-12-25").unwrap();
    assert_eq!((computers.len(), computers[0].number), (1, 1));
    store.forget("computer2").unwrap();
    let contents = store.contents().unwrap();
    assert_eq!((contents.knowledge, contents.last_sync_on), (2, None));
    // Tables from before the list.
    assert_eq!(store.contents().unwrap_err(), CloudError::NotInstalled);
    assert_eq!(store.pull(0).unwrap_err(), CloudError::Unauthorized);
    let late = store.push(&[upload("a", 0)]);
    assert_eq!(late.unwrap_err(), CloudError::Unauthorized);
    let seen = store.seen("macos", "2026-12-26");
    assert_eq!(seen.unwrap_err(), CloudError::Unauthorized);
    let requests = server.requests.lock().unwrap();
    assert!(requests[0].starts_with("POST /rest/v1/rpc/hive_seen "));
    assert!(
        requests[0].ends_with(r#"{"computer":"computer-1","day":"2026-12-25","system":"macos"}"#)
    );
    assert!(requests[1].starts_with("POST /rest/v1/rpc/hive_forget "));
    assert!(requests[2].starts_with("POST /rest/v1/rpc/hive_survey "));
}
