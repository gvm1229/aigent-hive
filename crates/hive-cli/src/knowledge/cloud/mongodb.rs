//! MongoDB Atlas through the separate `hive-cloud-mongodb` program (OV170-285).
//!
//! The MongoDB driver is large, so it is not part of Hive. The program gets the password on
//! its standard input only, never as an argument or in the environment, and answers with the
//! same JSON as the Postgres functions. It names a problem with one word.

use super::credential::{role_name, Secret, ROLE_PREFIX};
use super::mongodb_program::MongodbProgram;
use super::store::{CloudError, CloudProbe, CloudStore, Computer, PushOutcome};
use super::wire;
use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::cloud_sync::CloudItem;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// Above the program's own limits: 20 seconds to reach a server and 40 to wait for a turn.
const TIMEOUT: Duration = Duration::from_secs(90);
/// One page holds 8 MB of text, or one single larger file. Escaping can grow it.
const MAX_ANSWER_BYTES: u64 = 128 * 1024 * 1024;
const SCHEME: &str = "mongodb+srv://";
const HOST_SUFFIX: &str = ".mongodb.net";

/// One Atlas cluster, reached with the database user of this computer.
#[derive(Debug)]
pub(crate) struct Mongodb {
    program: MongodbProgram,
    address: Address,
    computer_id: String,
    timeout: Duration,
    open: Option<Session>,
}

impl Mongodb {
    /// `address` is what [`computer_address`] built.
    pub(crate) fn new(
        program: MongodbProgram,
        address: &Secret,
        computer_id: String,
    ) -> Result<Self, CloudError> {
        Ok(Self {
            program,
            address: Address::parse(address)?,
            computer_id,
            timeout: TIMEOUT,
            open: None,
        })
    }

    /// Create the collections, or leave existing ones and their knowledge as they are.
    pub(crate) fn install(&mut self) -> Result<CloudProbe, CloudError> {
        wire::probe(self.call(&json!({ "call": "install" }))?)
    }

    /// A program that failed or ran out of time is stopped, and the next call starts a new one.
    fn call<T: DeserializeOwned>(&mut self, request: &serde_json::Value) -> Result<T, CloudError> {
        let session = match self.open.take() {
            Some(session) => session,
            None => Session::start(&self.program.verified()?, &self.address)?,
        };
        let answer = session.ask(request, self.timeout)?;
        self.open = Some(session);
        serde_json::from_value(answer).map_err(|_| CloudError::InvalidResponse)
    }
}

impl CloudStore for Mongodb {
    fn probe(&mut self) -> Result<CloudProbe, CloudError> {
        wire::probe(self.call(&json!({ "call": "probe" }))?)
    }

    fn push(&mut self, items: &[CloudUpload]) -> Result<Vec<PushOutcome>, CloudError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let sent = wire::changes(items, &self.computer_id)?;
        let answers = self.call(&json!({ "call": "push", "items": sent }))?;
        wire::outcomes(answers, items)
    }

    fn pull(&mut self, since: u64) -> Result<Vec<CloudItem>, CloudError> {
        wire::page(self.call(&json!({ "call": "pull", "since": since }))?)
    }

    fn seen(&mut self, os: &str, day: &str) -> Result<Vec<Computer>, CloudError> {
        let computer = self.computer_id.clone();
        self.call(&json!({ "call": "seen", "computer": computer, "system": os, "day": day }))
    }

    fn forget(&mut self, computer_id: &str) -> Result<(), CloudError> {
        self.call::<bool>(&json!({ "call": "forget", "computer": computer_id }))
            .map(|_| ())
    }
}

/// Build the address this computer keeps in its credential store. `host` is the cluster's name
/// from the official CLI, with or without `mongodb+srv://`.
pub(crate) fn computer_address(
    host: &str,
    computer_id: &str,
    password: &str,
) -> Result<Secret, CloudError> {
    let host = host.strip_prefix(SCHEME).unwrap_or(host);
    let role = role_name(computer_id)?;
    let address = Secret::new(format!("{SCHEME}{role}:{password}@{host}/"));
    Address::parse(&address).map(|_| address)
}

struct Address {
    host: String,
    user: String,
    password: Secret,
}

impl Address {
    /// Only the exact form of [`computer_address`]. Settings such as `?tls=false` are refused.
    fn parse(text: &Secret) -> Result<Self, CloudError> {
        let parts = text
            .expose()
            .strip_prefix(SCHEME)
            .and_then(|rest| rest.strip_suffix('/'))
            .and_then(|rest| rest.split_once('@'))
            .and_then(|(account, host)| Some((account.split_once(':')?, host)));
        let Some(((user, password), host)) = parts else {
            return Err(CloudError::InvalidTarget);
        };
        if !valid_host(host) {
            return Err(CloudError::InvalidTarget);
        }
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        // Another user could hold more rights than synchronization needs.
        let own_user = user
            .strip_prefix(ROLE_PREFIX)
            .is_some_and(|id| role_name(id).is_ok());
        if !own_user || password.is_empty() || !password.bytes().all(plain) {
            return Err(CloudError::Unauthorized);
        }
        Ok(Self {
            host: host.to_owned(),
            user: user.to_owned(),
            password: Secret::new(password.to_owned()),
        })
    }
}

impl std::fmt::Debug for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Address { <hidden> }")
    }
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.strip_suffix(HOST_SUFFIX).is_some_and(|labels| {
            labels.split('.').all(|label| {
                !label.is_empty()
                    && label.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    })
            })
        })
}

/// The running program. One thread writes a request and reads its answer, so a program that
/// stops reading or answering can never block Hive for longer than the time limit.
struct Session {
    child: Child,
    requests: Sender<Vec<u8>>,
    answers: Receiver<Vec<u8>>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Session { <hidden> }")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Ok(serde_json::Value),
    Error(String),
}

impl Session {
    fn start(program: &Path, address: &Address) -> Result<Self, CloudError> {
        let mut command = Command::new(program);
        // The program needs no setting from outside. Windows finds its network parts here.
        command.env_clear();
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window.
            command.creation_flags(0x0800_0000);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| CloudError::ProgramFailed)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(CloudError::ProgramFailed);
        };
        let first = json!({
            "host": address.host,
            "user": address.user,
            "password": address.password.expose(),
        });
        let (requests, waiting) = channel();
        let (sender, answers) = channel();
        std::thread::spawn(move || exchange(input, output, &first, &waiting, &sender));
        Ok(Self {
            child,
            requests,
            answers,
        })
    }

    fn ask(
        &self,
        request: &serde_json::Value,
        limit: Duration,
    ) -> Result<serde_json::Value, CloudError> {
        let line = serde_json::to_vec(request).map_err(|_| CloudError::InvalidResponse)?;
        self.requests
            .send(line)
            .map_err(|_| CloudError::ProgramFailed)?;
        let line = self
            .answers
            .recv_timeout(limit)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => CloudError::TimedOut,
                RecvTimeoutError::Disconnected => CloudError::ProgramFailed,
            })?;
        match serde_json::from_slice(&line) {
            Ok(Answer::Ok(value)) => Ok(value),
            Ok(Answer::Error(word)) => Err(problem(&word)),
            Err(_) => Err(CloudError::InvalidResponse),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Between calls the program only waits; during a call the database undoes the open
        // transaction by itself.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Ends when Hive drops the session or the program closes its side.
fn exchange(
    mut input: ChildStdin,
    output: ChildStdout,
    first: &serde_json::Value,
    waiting: &Receiver<Vec<u8>>,
    answers: &Sender<Vec<u8>>,
) {
    let mut output = BufReader::new(output);
    let mut send = |line: &[u8]| {
        input.write_all(line)?;
        input.write_all(b"\n")?;
        input.flush()
    };
    if send(first.to_string().as_bytes()).is_err() {
        return;
    }
    while let Ok(request) = waiting.recv() {
        let mut line = Vec::new();
        let read = send(&request).and_then(|()| {
            (&mut output)
                .take(MAX_ANSWER_BYTES)
                .read_until(b'\n', &mut line)
        });
        if read.is_err() || line.pop() != Some(b'\n') || answers.send(line).is_err() {
            return;
        }
    }
}

/// The words of `crates/hive-cloud-mongodb/src/problem.rs`.
fn problem(word: &str) -> CloudError {
    match word {
        "unauthorized" => CloudError::Unauthorized,
        "rate_limited" => CloudError::RateLimited(None),
        "paused" => CloudError::Paused,
        "restricted" => CloudError::Restricted,
        "database" => CloudError::Database,
        "timed_out" => CloudError::TimedOut,
        "offline" => CloudError::Offline,
        "address_not_allowed" => CloudError::AddressNotAllowed,
        "untrusted" => CloudError::Untrusted,
        "too_large" => CloudError::TooLarge,
        "not_installed" => CloudError::NotInstalled,
        "update_required" => CloudError::UpdateRequired,
        "invalid_target" => CloudError::InvalidTarget,
        _ => CloudError::InvalidResponse,
    }
}

#[cfg(test)]
#[path = "mongodb_tests.rs"]
mod tests;
