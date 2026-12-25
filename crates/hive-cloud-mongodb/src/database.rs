//! One Atlas cluster: a state document that numbers changes, and one document per path.

use crate::plan::{decide, Outcome, PushItem, MAX_ITEMS, MAX_PAGE_BYTES};
use crate::problem::{problem, Problem};
use futures_util::StreamExt;
use mongodb::bson::{doc, Bson, Document};
use mongodb::error::{Error, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::event::sdam::SdamEvent;
use mongodb::event::EventHandler;
use mongodb::options::{
    ClientOptions, Credential, IndexOptions, ReadConcern, ReturnDocument, ServerApi,
    ServerApiVersion, WriteConcern,
};
use mongodb::{Client, ClientSession, Collection, IndexModel};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const SCHEMA_VERSION: u64 = 1;
const DATABASE: &str = "hive_knowledge";
const STATE: &str = "hive_state";
const ITEMS: &str = "hive_items";
const COMPUTERS: &str = "hive_computers";
const HOST_SUFFIX: &str = ".mongodb.net";
/// Largest document MongoDB takes, less room for the fields around the text.
const MAX_CONTENT_BYTES: usize = 16 * 1024 * 1024 - 64 * 1024;
const SELECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Computers that push at the same moment take turns; this is the longest wait for a turn.
const RETRY_TIME: Duration = Duration::from_secs(40);
const FIRST_DELAY: Duration = Duration::from_millis(50);
const LONGEST_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Serialize)]
pub(crate) struct Probe {
    schema_version: u64,
    min_client_schema: u64,
    last_version: u64,
    database_bytes: u64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Row {
    path: String,
    collection_id: String,
    content: String,
    sha256: String,
    version: u64,
    deleted: bool,
}

/// One computer, with the names the SQL functions use.
#[derive(Debug, Serialize)]
pub(crate) struct Computer {
    #[allow(clippy::struct_field_names)] // The name the SQL functions use.
    computer_id: String,
    os: String,
    number: u64,
    last_sync_on: String,
}

type LastCheck = Arc<Mutex<Option<Error>>>;

pub(crate) struct Database {
    client: Client,
    last_check: LastCheck,
    retry_time: Duration,
}

/// One failed try of a push.
enum Failure {
    /// Another computer was faster. Nothing was stored.
    Again(Error),
    Final(Error),
    Known(Problem),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        if error.contains_label(TRANSIENT_TRANSACTION_ERROR) {
            Self::Again(error)
        } else {
            Self::Final(error)
        }
    }
}

impl Database {
    /// Look the cluster up. The first call opens the connection and signs in.
    pub(crate) async fn connect(host: &str, user: &str, password: &str) -> Result<Self, Problem> {
        if !valid_host(host) || !valid_name(user) || password.is_empty() {
            return Err(Problem::InvalidTarget);
        }
        // This form always encrypts and always checks the certificate and the server name.
        let mut options = ClientOptions::parse(format!("mongodb+srv://{host}/"))
            .await
            .map_err(|error| problem(&error, None))?;
        // The lookup may set the sign-in database and the server group, nothing else.
        let source = options
            .credential
            .take()
            .and_then(|credential| credential.source)
            .unwrap_or_else(|| "admin".to_owned());
        options.credential = Some(
            Credential::builder()
                .username(user.to_owned())
                .password(password.to_owned())
                .source(source)
                .build(),
        );
        Self::open(options, SELECT_TIMEOUT)
    }

    fn open(mut options: ClientOptions, select_timeout: Duration) -> Result<Self, Problem> {
        let last_check = LastCheck::default();
        let seen = Arc::clone(&last_check);
        options.app_name = Some("aigent-hive".to_owned());
        // Shorter, so the reason of a failed try is known when the search for a server ends.
        options.connect_timeout = Some(select_timeout / 2);
        options.server_selection_timeout = Some(select_timeout);
        options.max_pool_size = Some(2);
        options.server_api = Some(ServerApi::builder().version(ServerApiVersion::V1).build());
        options.sdam_event_handler = Some(EventHandler::callback(move |event| {
            if let SdamEvent::ServerHeartbeatFailed(failed) = event {
                *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(failed.failure);
            }
        }));
        let client = Client::with_options(options).map_err(|error| problem(&error, None))?;
        Ok(Self {
            client,
            last_check,
            retry_time: RETRY_TIME,
        })
    }

    fn problem(&self, error: &Error) -> Problem {
        let last = self
            .last_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        problem(error, last.as_ref())
    }

    fn state(&self) -> Collection<Document> {
        self.client.database(DATABASE).collection(STATE)
    }

    fn items(&self) -> Collection<Document> {
        self.client.database(DATABASE).collection(ITEMS)
    }

    fn computers(&self) -> Collection<Document> {
        self.client.database(DATABASE).collection(COMPUTERS)
    }

    async fn read_state(&self) -> Result<Option<Document>, Problem> {
        self.state()
            .find_one(doc! { "_id": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| self.problem(&error))
    }

    /// Safe to run again. Existing knowledge stays, and a newer structure is refused.
    pub(crate) async fn install(&mut self) -> Result<Probe, Problem> {
        if let Some(state) = self.read_state().await? {
            if number(&state, "schema_version")? > SCHEMA_VERSION {
                return Err(Problem::UpdateRequired);
            }
        }
        let versions = IndexModel::builder()
            .keys(doc! { "version": 1 })
            .options(
                IndexOptions::builder()
                    .name("hive_items_version".to_owned())
                    .unique(true)
                    .build(),
            )
            .build();
        self.items()
            .create_index(versions)
            .await
            .map_err(|error| self.problem(&error))?;
        self.state()
            .update_one(
                doc! { "_id": 1 },
                doc! { "$setOnInsert": {
                    "schema_version": 1_i64, "min_client_schema": 1_i64, "last_version": 0_i64,
                } },
            )
            .upsert(true)
            .write_concern(WriteConcern::majority())
            .await
            .map_err(|error| self.problem(&error))?;
        self.probe().await
    }

    pub(crate) async fn probe(&mut self) -> Result<Probe, Problem> {
        let state = self.read_state().await?.ok_or(Problem::NotInstalled)?;
        let sizes = self
            .client
            .database(DATABASE)
            .run_command(doc! { "dbStats": 1 })
            .await
            .map_err(|error| self.problem(&error))?;
        Ok(Probe {
            schema_version: number(&state, "schema_version")?,
            min_client_schema: number(&state, "min_client_schema")?,
            last_version: number(&state, "last_version")?,
            // The free limit counts documents before compression, and indexes.
            database_bytes: number(&sizes, "dataSize")? + number(&sizes, "indexSize")?,
        })
    }

    /// Store one batch completely or not at all, waiting for a turn when others write.
    pub(crate) async fn push(&mut self, items: &[PushItem]) -> Result<Vec<Outcome>, Problem> {
        if items.len() > MAX_ITEMS
            || items
                .iter()
                .any(|item| item.content.len() > MAX_CONTENT_BYTES)
        {
            return Err(Problem::TooLarge);
        }
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|error| self.problem(&error))?;
        let started = Instant::now();
        let mut delay = FIRST_DELAY;
        loop {
            let failure = match self.push_once(&mut session, items, started).await {
                Ok(outcomes) => return Ok(outcomes),
                Err(failure) => failure,
            };
            // Harmless when the transaction already ended.
            let _ = session.abort_transaction().await;
            match failure {
                Failure::Again(_) if started.elapsed() + delay < self.retry_time => {
                    tokio::time::sleep(delay.mul_f64(spread())).await;
                    delay = (delay * 2).min(LONGEST_DELAY);
                }
                Failure::Again(error) | Failure::Final(error) => return Err(self.problem(&error)),
                Failure::Known(problem) => return Err(problem),
            }
        }
    }

    async fn push_once(
        &self,
        session: &mut ClientSession,
        items: &[PushItem],
        started: Instant,
    ) -> Result<Vec<Outcome>, Failure> {
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await?;
        // Writing the state document first makes pushes take turns, so numbers become visible
        // in rising order and a reader never skips one.
        let state = self
            .state()
            .find_one_and_update(doc! { "_id": 1 }, doc! { "$inc": { "pushes": 1_i64 } })
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await?
            .ok_or(Failure::Known(Problem::NotInstalled))?;
        let last_version = number(&state, "last_version").map_err(Failure::Known)?;
        let paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
        let mut found = self
            .items()
            .find(doc! { "_id": { "$in": paths } })
            .projection(doc! { "version": 1 })
            .session(&mut *session)
            .await?;
        let mut current = HashMap::new();
        while let Some(row) = found.next(session).await {
            let row = row?;
            let path = text(&row, "_id").map_err(Failure::Known)?;
            current.insert(path, number(&row, "version").map_err(Failure::Known)?);
        }
        drop(found);
        let plan = decide(items, current, last_version);
        if plan.stored.is_empty() {
            // The caller ends the transaction; there is nothing to keep.
            let _ = session.abort_transaction().await;
            return Ok(plan.outcomes);
        }
        let mut rows = Vec::with_capacity(plan.stored.len());
        for (item, version) in &plan.stored {
            rows.push(document(item, *version).map_err(Failure::Known)?);
        }
        let changed: Vec<&str> = plan
            .stored
            .iter()
            .map(|(item, _)| item.path.as_str())
            .collect();
        self.items()
            .delete_many(doc! { "_id": { "$in": changed } })
            .session(&mut *session)
            .await?;
        self.items()
            .insert_many(rows)
            .session(&mut *session)
            .await?;
        let last_version = signed(plan.last_version).map_err(Failure::Known)?;
        self.state()
            .update_one(
                doc! { "_id": 1 },
                doc! { "$set": { "last_version": last_version } },
            )
            .session(&mut *session)
            .await?;
        self.commit(session, started).await?;
        Ok(plan.outcomes)
    }

    /// Repeating a commit is safe: the server knows which transaction it belongs to.
    async fn commit(&self, session: &mut ClientSession, started: Instant) -> Result<(), Failure> {
        loop {
            match session.commit_transaction().await {
                Ok(()) => return Ok(()),
                Err(error)
                    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
                        && started.elapsed() < self.retry_time =>
                {
                    tokio::time::sleep(FIRST_DELAY).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// One page: at most 500 rows and about 8 MB of text, but always at least one row.
    pub(crate) async fn pull(&mut self, since: u64) -> Result<Vec<Row>, Problem> {
        let mut found = self
            .items()
            .find(doc! { "version": { "$gt": signed(since)? } })
            .sort(doc! { "version": 1 })
            .limit(i64::try_from(MAX_ITEMS).unwrap_or(i64::MAX))
            .projection(doc! { "computer_id": 0 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| self.problem(&error))?;
        let (mut rows, mut bytes) = (Vec::new(), 0);
        while let Some(row) = found.next().await {
            let row = self::row(&row.map_err(|error| self.problem(&error))?)?;
            bytes += row.content.len();
            if !rows.is_empty() && bytes > MAX_PAGE_BYTES {
                break;
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// The rules of `hive_seen` in `schema.sql`: a new computer gets the next number, and a
    /// number is never used again.
    pub(crate) async fn seen(
        &mut self,
        computer: &str,
        system: &str,
        day: &str,
    ) -> Result<Vec<Computer>, Problem> {
        if !valid_name(computer) || !valid_name(system) || !valid_day(day) {
            return Err(Problem::InvalidRequest);
        }
        let known = self
            .computers()
            .update_one(
                doc! { "_id": computer },
                doc! { "$set": { "os": system, "last_sync_on": day } },
            )
            .write_concern(WriteConcern::majority())
            .await
            .map_err(|error| self.problem(&error))?;
        if known.matched_count == 0 {
            let state = self
                .state()
                .find_one_and_update(doc! { "_id": 1 }, doc! { "$inc": { "computers": 1_i64 } })
                .return_document(ReturnDocument::After)
                .write_concern(WriteConcern::majority())
                .await
                .map_err(|error| self.problem(&error))?
                .ok_or(Problem::NotInstalled)?;
            let number = signed(number(&state, "computers")?)?;
            self.computers()
                .insert_one(
                    doc! { "_id": computer, "os": system, "number": number, "last_sync_on": day },
                )
                .write_concern(WriteConcern::majority())
                .await
                .map_err(|error| self.problem(&error))?;
        }
        let mut found = self
            .computers()
            .find(doc! {})
            .sort(doc! { "number": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| self.problem(&error))?;
        let mut computers = Vec::new();
        while let Some(row) = found.next().await {
            let row = row.map_err(|error| self.problem(&error))?;
            computers.push(Computer {
                computer_id: text(&row, "_id")?,
                os: text(&row, "os")?,
                number: number(&row, "number")?,
                last_sync_on: text(&row, "last_sync_on")?,
            });
        }
        Ok(computers)
    }

    /// Forgetting an unknown computer succeeds.
    pub(crate) async fn forget(&mut self, computer: &str) -> Result<bool, Problem> {
        self.computers()
            .delete_one(doc! { "_id": computer })
            .write_concern(WriteConcern::majority())
            .await
            .map(|_| true)
            .map_err(|error| self.problem(&error))
    }
}

fn valid_day(day: &str) -> bool {
    day.len() == 10
        && day.bytes().enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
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

fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Between 0.5 and 1.5, so waiting computers do not all return at the same moment. The clock
/// is random enough for that and needs no further dependency.
fn spread() -> f64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.subsec_nanos());
    0.5 + f64::from(nanos / 100 % 1000) / 1000.0
}

fn signed(value: u64) -> Result<i64, Problem> {
    i64::try_from(value).map_err(|_| Problem::InvalidRequest)
}

/// The server answers with any of its three number kinds.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn number(document: &Document, key: &str) -> Result<u64, Problem> {
    match document.get(key) {
        Some(Bson::Int32(value)) => u64::try_from(*value).ok(),
        Some(Bson::Int64(value)) => u64::try_from(*value).ok(),
        // Sizes only; far below the point where a double loses whole numbers.
        Some(Bson::Double(value)) if (0.0..=9_007_199_254_740_992.0).contains(value) => {
            Some(*value as u64)
        }
        _ => None,
    }
    .ok_or(Problem::InvalidResponse)
}

fn text(document: &Document, key: &str) -> Result<String, Problem> {
    document
        .get_str(key)
        .map(str::to_owned)
        .map_err(|_| Problem::InvalidResponse)
}

fn document(item: &PushItem, version: u64) -> Result<Document, Problem> {
    Ok(doc! {
        "_id": &item.path,
        "collection_id": &item.collection_id,
        "content": &item.content,
        "sha256": &item.sha256,
        "version": signed(version)?,
        "deleted": item.deleted,
        "computer_id": &item.computer_id,
    })
}

fn row(document: &Document) -> Result<Row, Problem> {
    Ok(Row {
        path: text(document, "_id")?,
        collection_id: text(document, "collection_id")?,
        content: text(document, "content")?,
        sha256: text(document, "sha256")?,
        version: number(document, "version")?,
        deleted: document
            .get_bool("deleted")
            .map_err(|_| Problem::InvalidResponse)?,
    })
}

#[cfg(test)]
#[path = "database_tests.rs"]
mod tests;
