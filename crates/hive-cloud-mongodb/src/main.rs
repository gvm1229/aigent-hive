//! The optional MongoDB part of Hive's cloud copy (OV170-285).
//!
//! Hive starts this program, sends one JSON line that says where to connect, then one JSON
//! line per call, and reads one JSON line per answer. The password arrives only on standard
//! input. Answers name a kind of problem and never carry the password, the address or the
//! server's own text. The program ends when Hive closes standard input.
#![forbid(unsafe_code)]

mod database;
mod plan;
mod problem;

use database::Database;
use plan::PushItem;
use problem::Problem;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, Read, Write};
use std::process::ExitCode;

/// Above the largest batch Hive sends: 8 MB of text, escaped, or one single larger file.
const MAX_LINE_BYTES: u64 = 128 * 1024 * 1024;

/// Where to connect. There is no connection string, so no setting in one can weaken the
/// connection.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    host: String,
    user: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(tag = "call", rename_all = "snake_case", deny_unknown_fields)]
enum Call {
    /// Create the collections, or leave existing ones as they are.
    Install,
    Probe,
    Push {
        items: Vec<PushItem>,
    },
    Pull {
        since: u64,
    },
    /// Note the sync of one computer and answer with all of them.
    Seen {
        computer: String,
        system: String,
        day: String,
    },
    /// Take one computer off the list. Its database user is removed through the Atlas CLI.
    Forget {
        computer: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Ok(Value),
    Error(Problem),
}

impl From<Result<Value, Problem>> for Answer {
    fn from(result: Result<Value, Problem>) -> Self {
        match result {
            Ok(value) => Self::Ok(value),
            Err(problem) => Self::Error(problem),
        }
    }
}

fn main() -> ExitCode {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ExitCode::FAILURE;
    };
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let served = runtime.block_on(serve(&mut input, &mut output));
    // Never wait for the driver's background tasks once Hive is gone.
    runtime.shutdown_background();
    if served.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

async fn serve(input: &mut impl BufRead, output: &mut impl Write) -> std::io::Result<()> {
    let Some(first) = line(input)? else {
        return Ok(());
    };
    let mut database = match serde_json::from_slice::<Connection>(&first) {
        Ok(to) => Database::connect(&to.host, &to.user, &to.password).await,
        Err(_) => Err(Problem::InvalidRequest),
    };
    drop(first);
    while let Some(request) = line(input)? {
        let result = match (&mut database, serde_json::from_slice(&request)) {
            (Err(problem), _) => Err(*problem),
            (_, Err(_)) => Err(Problem::InvalidRequest),
            (Ok(database), Ok(call)) => answer(database, call).await,
        };
        serde_json::to_writer(&mut *output, &Answer::from(result))?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

async fn answer(database: &mut Database, call: Call) -> Result<Value, Problem> {
    let value = match call {
        Call::Install => serde_json::to_value(database.install().await?),
        Call::Probe => serde_json::to_value(database.probe().await?),
        Call::Push { items } => serde_json::to_value(database.push(&items).await?),
        Call::Pull { since } => serde_json::to_value(database.pull(since).await?),
        Call::Seen {
            computer,
            system,
            day,
        } => serde_json::to_value(database.seen(&computer, &system, &day).await?),
        Call::Forget { computer } => serde_json::to_value(database.forget(&computer).await?),
    };
    value.map_err(|_| Problem::InvalidResponse)
}

/// One line without its end, or nothing at the end of the input.
fn line(input: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let read = input.take(MAX_LINE_BYTES).read_until(b'\n', &mut bytes)?;
    if read == 0 {
        return Ok(None);
    }
    if bytes.pop() != Some(b'\n') {
        // Cut off or too long: the rest of the input can no longer be read as lines.
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "Hv7-TESTONLY-password";

    fn talk(lines: &str) -> String {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut output = Vec::new();
        runtime
            .block_on(serve(&mut lines.as_bytes(), &mut output))
            .unwrap();
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn a_wrong_address_or_request_is_named_without_repeating_it() {
        for host in [
            "example.com",
            "a.mongodb.net.example.com",
            "127.0.0.1",
            "x.mongodb.net/?tls=false",
        ] {
            let first = format!(
                r#"{{"host":"{host}","user":"hive_sync_abcd1234","password":"{PASSWORD}"}}"#
            );
            let said = talk(&format!("{first}\n{{\"call\":\"probe\"}}\n"));
            assert_eq!(said, "{\"error\":\"invalid_target\"}\n", "{host}");
        }
        let said = talk(&format!(
            "{{\"uri\":\"{PASSWORD}\"}}\n{{\"call\":\"probe\"}}\n{{\"call\":\"probe\"}}\n"
        ));
        assert_eq!(said, "{\"error\":\"invalid_request\"}\n".repeat(2));
        assert_eq!(talk(""), "");
    }

    #[test]
    fn a_cut_off_line_ends_the_program() {
        assert!(line(&mut &b"{\"call\""[..]).is_err());
        assert_eq!(line(&mut &b"{}\n"[..]).unwrap().unwrap(), b"{}");
    }
}
