//! A web server for one page and one person on this computer.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Checklist, Sheet};

const PAGE: &str = include_str!("page.html");
const LONGEST_BODY: u64 = 256 * 1024;

struct Session {
    list: Checklist,
    sheet: Mutex<Sheet>,
    language: String,
    /// The only `Host` a browser on this computer sends. Others mean a page tricked it.
    host: String,
    /// The first part of every path, known only to who has the address.
    secret: String,
}

#[derive(Deserialize)]
struct Change {
    id: String,
    #[serde(flatten)]
    answer: Answer,
}

struct Request {
    method: String,
    path: String,
    host: String,
    json: bool,
    body: Vec<u8>,
}

struct Reply {
    status: &'static str,
    kind: &'static str,
    body: String,
    finished: bool,
}

/// Serves the page on `listener` until the user presses the finish button.
pub fn serve(
    listener: TcpListener,
    secret: &str,
    language: &str,
    list: Checklist,
    sheet: Sheet,
) -> Result<Sheet, String> {
    let host = listener.local_addr().map_err(|e| e.to_string())?.to_string();
    let session = Arc::new(Session {
        list,
        sheet: Mutex::new(sheet),
        language: language.to_owned(),
        host,
        secret: secret.to_owned(),
    });
    let (finish, finished) = mpsc::channel();
    let shared = Arc::clone(&session);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // Browsers keep spare connections open, so each one gets its own thread.
            let (session, finish) = (Arc::clone(&shared), finish.clone());
            thread::spawn(move || handle(&session, stream, &finish));
        }
    });
    finished.recv().map_err(|_| "the page stopped".to_owned())?;
    let sheet = session.sheet.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(Sheet { path: sheet.path.clone(), answers: sheet.answers.clone() })
}

fn handle(session: &Session, mut stream: TcpStream, finish: &Sender<()>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(Some(request)) = read(&stream) else { return };
    let reply = session.reply(&request);
    let sent = write!(
        stream,
        "HTTP/1.1 {}\r\nContent-Type: {}; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src \
         'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n{}",
        reply.status,
        reply.kind,
        reply.body.len(),
        reply.body
    );
    let _ = sent.and_then(|()| stream.flush());
    if reply.finished {
        let _ = finish.send(());
    }
}

fn read(stream: &TcpStream) -> io::Result<Option<Request>> {
    let mut reader = BufReader::new(stream.take(LONGEST_BODY));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let (Some(method), Some(path)) = (words.next(), words.next()) else { return Ok(None) };
    let (method, path) = (method.to_owned(), path.to_owned());
    let (mut host, mut json, mut length) = (String::new(), false, 0);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let Some((name, value)) = line.trim_end().split_once(':') else { break };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => value.clone_into(&mut host),
            "content-type" => json = value.starts_with("application/json"),
            "content-length" => length = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    if length > LONGEST_BODY {
        return Ok(None);
    }
    let mut body = Vec::new();
    reader.take(length).read_to_end(&mut body)?;
    Ok((body.len() as u64 == length).then_some(Request { method, path, host, json, body }))
}

impl Session {
    fn reply(&self, request: &Request) -> Reply {
        let inside = request.path.strip_prefix('/').and_then(|p| p.strip_prefix(&self.secret));
        let Some(path) = inside.filter(|_| request.host == self.host) else {
            return Reply::error("404 Not Found", "not found");
        };
        // A page from another site cannot send JSON here without asking first, and never gets a yes.
        match (request.method.as_str(), path, request.json) {
            ("GET", "/", _) => Reply {
                status: "200 OK",
                kind: "text/html",
                body: PAGE.to_owned(),
                finished: false,
            },
            ("GET", "/data", _) => {
                let sheet = self.sheet();
                Reply::json(&json!({
                    "checklist": self.list,
                    "answers": sheet.answers.answers,
                    "file": sheet.path,
                    "language": self.language,
                }))
            }
            ("POST", "/answer", true) => match serde_json::from_slice::<Change>(&request.body) {
                Ok(change) if !self.list.takes(&change.id, &change.answer) => {
                    Reply::error("400 Bad Request", "this answer does not fit the question")
                }
                Ok(change) => done(self.sheet().answer(&change.id, change.answer), false),
                Err(error) => Reply::error("400 Bad Request", &error.to_string()),
            },
            ("POST", "/finish", true) => done(self.sheet().finish(), true),
            _ => Reply::error("404 Not Found", "not found"),
        }
    }

    fn sheet(&self) -> std::sync::MutexGuard<'_, Sheet> {
        self.sheet.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn done(result: Result<(), String>, finished: bool) -> Reply {
    match result {
        Ok(()) => Reply { finished, ..Reply::json(&json!({})) },
        Err(error) => Reply::error("500 Internal Server Error", &error),
    }
}

impl Reply {
    fn json(value: &serde_json::Value) -> Self {
        let body = value.to_string();
        Self { status: "200 OK", kind: "application/json", body, finished: false }
    }

    fn error(status: &'static str, text: &str) -> Self {
        Self { status, kind: "text/plain", body: text.to_owned(), finished: false }
    }
}
