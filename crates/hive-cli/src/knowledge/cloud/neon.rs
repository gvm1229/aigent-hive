//! Neon over the Postgres protocol: its own database functions and nothing else.
//!
//! Every connection is encrypted and checks the server's certificate and name before the
//! password is used. The only addresses are `ep-….neon.tech`, and no error carries the
//! password, the address or the server's own text.

use super::credential::{new_password, role_name, Secret, ROLE_PREFIX};
use super::store::{
    CloudContents, CloudError, CloudProbe, CloudStore, Computer, PushOutcome, CLOUD_SCHEMA_VERSION,
};
use super::wire;
use hive_wiki::bundle_store::cloud_apply::CloudUpload;
use hive_wiki::cloud_sync::CloudItem;
use serde::de::DeserializeOwned;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_postgres::config::{ChannelBinding, Host, SslMode};
use tokio_postgres::types::Type;
use tokio_rustls::rustls::{self, pki_types::ServerName, ClientConfig, RootCertStore};

/// Tables, functions and rights, sent as one request.
pub(crate) const INSTALL_SQL: &str = concat!(include_str!("schema.sql"), include_str!("neon.sql"));

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(60);
const HOST_SUFFIX: &str = ".neon.tech";
const MAX_PART_LENGTH: usize = 253;

/// One Neon project, reached with the role of this computer.
#[derive(Debug)]
pub(crate) struct Neon {
    session: Session,
    computer_id: String,
}

impl Neon {
    /// `address` is what [`NeonOwner::add_computer`] returned. The owner's own connection string
    /// is refused, so synchronization never holds more rights than it needs.
    pub(crate) fn new(address: &Secret, computer_id: String) -> Result<Self, CloudError> {
        let address = Address::parse(address)?;
        if !address.user.starts_with(ROLE_PREFIX) {
            return Err(CloudError::Unauthorized);
        }
        Ok(Self {
            session: Session::new(address, public_roots(), CONNECT_TIMEOUT, TIMEOUT)?,
            computer_id,
        })
    }

    fn call<T: DeserializeOwned>(
        &mut self,
        sql: &'static str,
        argument: Option<&str>,
    ) -> Result<Option<T>, CloudError> {
        self.session
            .text(sql, argument)?
            .map(|text| serde_json::from_str(&text).map_err(|_| CloudError::InvalidResponse))
            .transpose()
    }
}

impl CloudStore for Neon {
    fn probe(&mut self) -> Result<CloudProbe, CloudError> {
        wire::probe(self.call("select public.hive_probe()::text", None)?)
    }

    fn push(&mut self, items: &[CloudUpload]) -> Result<Vec<PushOutcome>, CloudError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let sent = serde_json::to_string(&wire::changes(items, &self.computer_id)?)
            .map_err(|_| CloudError::InvalidResponse)?;
        let answers = self
            .call("select public.hive_push($1::jsonb)::text", Some(&sent))?
            .ok_or(CloudError::InvalidResponse)?;
        wire::outcomes(answers, items)
    }

    fn pull(&mut self, since: u64) -> Result<Vec<CloudItem>, CloudError> {
        let rows = self
            .call(
                "select public.hive_pull($1::bigint)::text",
                Some(&since.to_string()),
            )?
            .ok_or(CloudError::InvalidResponse)?;
        wire::page(rows)
    }

    fn seen(&mut self, os: &str, day: &str) -> Result<Vec<Computer>, CloudError> {
        let sent = serde_json::json!([self.computer_id, os, day]).to_string();
        self.call(
            "select public.hive_seen(a->>0, a->>1, a->>2)::text from (select $1::jsonb) as t(a)",
            Some(&sent),
        )?
        .ok_or(CloudError::InvalidResponse)
    }

    /// Only the owner may do this: see [`NeonOwner::remove_computer`].
    fn forget(&mut self, _computer_id: &str) -> Result<(), CloudError> {
        Err(CloudError::Unauthorized)
    }
}

/// What the owner sees in one database.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NeonSurvey {
    pub(crate) probe: CloudProbe,
    /// `None` when the tables come from a Hive that kept no list of computers.
    pub(crate) contents: Option<CloudContents>,
}

impl NeonSurvey {
    /// Whether this Hive should bring the tables and functions up to its own version. Those of
    /// a newer Hive stay as they are.
    pub(crate) const fn outdated(&self) -> bool {
        self.contents.is_none() && self.probe.schema_version <= CLOUD_SCHEMA_VERSION
    }
}

/// The project owner's connection, used only while connecting or removing a computer.
#[derive(Debug)]
pub(crate) struct NeonOwner {
    session: Session,
}

impl NeonOwner {
    /// `address` is the connection string of the official CLI. It is never stored.
    pub(crate) fn new(address: &Secret) -> Result<Self, CloudError> {
        let session = Session::new(
            Address::parse(address)?,
            public_roots(),
            CONNECT_TIMEOUT,
            TIMEOUT,
        )?;
        Ok(Self { session })
    }

    /// Look at the database without changing it. `None`: it holds no Hive tables.
    pub(crate) fn survey(&mut self) -> Result<Option<NeonSurvey>, CloudError> {
        if !self.installed()? {
            return Ok(None);
        }
        let probe = self.answer("select public.hive_probe()::text")?;
        let contents = match self.answer("select public.hive_survey()::text") {
            Ok(contents) => contents,
            Err(CloudError::NotInstalled) => None,
            Err(error) => return Err(error),
        };
        Ok(Some(NeonSurvey {
            probe: wire::probe(probe)?,
            contents,
        }))
    }

    fn answer<T: DeserializeOwned>(&mut self, sql: &str) -> Result<Option<T>, CloudError> {
        self.session
            .text(sql, None)?
            .map(|text| serde_json::from_str(&text).map_err(|_| CloudError::InvalidResponse))
            .transpose()
    }

    /// Whether this database already holds Hive tables.
    fn installed(&mut self) -> Result<bool, CloudError> {
        let found = self.session.text(
            "select (to_regclass('public.hive_state') is not null)::text",
            None,
        )?;
        Ok(found.as_deref() == Some("true"))
    }

    /// Install or repair the tables and functions. Existing knowledge stays.
    pub(crate) fn install(&mut self) -> Result<(), CloudError> {
        self.session.batch(INSTALL_SQL)
    }

    /// Give one computer its own role with a new password and return its connection string.
    /// A computer that connects again gets a new password; its old one stops working.
    pub(crate) fn add_computer(&mut self, computer_id: &str) -> Result<Secret, CloudError> {
        let role = role_name(computer_id)?;
        let password = new_password()?;
        // Neon accepts only the plain password, and it travels inside the checked connection.
        let change = if self.has_role(&role)? {
            format!("alter role {role} login password '{password}'")
        } else {
            format!("create role {role} login password '{password}' in role hive_sync")
        };
        self.session.batch(&change)?;
        let Address {
            host,
            port,
            database,
            ..
        } = &self.session.address;
        Ok(Secret::new(format!(
            "postgresql://{role}:{password}@{host}:{port}/{database}"
        )))
    }

    /// Take the access of one computer away and check that it is gone. A connection that is
    /// still open loses its rights too, because they came from the dropped role. Removing an
    /// unknown computer succeeds.
    pub(crate) fn remove_computer(&mut self, computer_id: &str) -> Result<(), CloudError> {
        let role = role_name(computer_id)?;
        self.session.batch(&format!(
            "drop role if exists {role}; select public.hive_forget('{computer_id}')"
        ))?;
        if self.has_role(&role)? {
            return Err(CloudError::Database);
        }
        Ok(())
    }

    fn has_role(&mut self, role: &str) -> Result<bool, CloudError> {
        let found = self.session.text(
            "select (count(*) > 0)::text from pg_catalog.pg_roles where rolname = $1",
            Some(role),
        )?;
        Ok(found.as_deref() == Some("true"))
    }
}

/// The parts of a connection string that Hive uses. Every other setting in it is ignored, so
/// it can neither switch the certificate check off nor add a second server.
struct Address {
    host: String,
    port: u16,
    user: String,
    password: Secret,
    database: String,
}

impl Address {
    fn parse(text: &Secret) -> Result<Self, CloudError> {
        let config: tokio_postgres::Config = text
            .expose()
            .parse()
            .map_err(|_| CloudError::InvalidTarget)?;
        let [Host::Tcp(host)] = config.get_hosts() else {
            return Err(CloudError::InvalidTarget);
        };
        let port = match config.get_ports() {
            [] => 5432,
            [port] => *port,
            _ => return Err(CloudError::InvalidTarget),
        };
        let (Some(user), Some(database)) = (config.get_user(), config.get_dbname()) else {
            return Err(CloudError::InvalidTarget);
        };
        if !valid_host(host) || !valid_name(user) || !valid_name(database) {
            return Err(CloudError::InvalidTarget);
        }
        let password = config
            .get_password()
            .and_then(|password| std::str::from_utf8(password).ok())
            .filter(|password| !password.is_empty())
            .ok_or(CloudError::Unauthorized)?;
        Ok(Self {
            host: host.clone(),
            port,
            user: user.to_owned(),
            password: Secret::new(password.to_owned()),
            database: database.to_owned(),
        })
    }
}

impl std::fmt::Debug for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Address { <hidden> }")
    }
}

fn valid_host(host: &str) -> bool {
    host.len() <= MAX_PART_LENGTH
        && host.starts_with("ep-")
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
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn public_roots() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

/// One database connection, opened at the first call and reused until a call fails.
struct Session {
    address: Address,
    tls: Arc<ClientConfig>,
    connect_timeout: Duration,
    timeout: Duration,
    open: Option<tokio_postgres::Client>,
    // Last, so the connection's own task outlives the client above.
    runtime: tokio::runtime::Runtime,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Session { <hidden> }")
    }
}

impl Session {
    fn new(
        address: Address,
        roots: RootCertStore,
        connect_timeout: Duration,
        timeout: Duration,
    ) -> Result<Self, CloudError> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| CloudError::Untrusted)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| CloudError::Offline)?;
        Ok(Self {
            address,
            tls: Arc::new(tls),
            connect_timeout,
            timeout,
            open: None,
            runtime,
        })
    }

    /// Run one statement and return its single text value.
    fn text(&mut self, sql: &str, argument: Option<&str>) -> Result<Option<String>, CloudError> {
        self.run(async |client| {
            let row = match &argument {
                Some(value) => client.query_typed_one(sql, &[(value, Type::TEXT)]).await,
                None => client.query_typed_one(sql, &[]).await,
            };
            row.and_then(|row| row.try_get(0))
        })
    }

    /// Run SQL text as one request, so all of it happens or nothing.
    fn batch(&mut self, sql: &str) -> Result<(), CloudError> {
        self.run(async |client| client.batch_execute(sql).await)
    }

    /// The time limit covers connecting, sending and the whole answer. A connection that
    /// failed or ran out of time is dropped, and the next call opens a new one.
    fn run<T>(
        &mut self,
        work: impl AsyncFnOnce(&tokio_postgres::Client) -> Result<T, tokio_postgres::Error>,
    ) -> Result<T, CloudError> {
        let open = self.open.take().filter(|client| !client.is_closed());
        let connect = connect(&self.address, &self.tls);
        let whole = async {
            let client = match open {
                Some(client) => client,
                None => tokio::time::timeout(self.connect_timeout, connect)
                    .await
                    .map_err(|_| CloudError::TimedOut)??,
            };
            let answer = work(&client).await.map_err(|error| problem(&error))?;
            Ok((client, answer))
        };
        let limit = self.timeout;
        let (client, answer) = self.runtime.block_on(async {
            tokio::time::timeout(limit, whole)
                .await
                .map_err(|_| CloudError::TimedOut)?
        })?;
        self.open = Some(client);
        Ok(answer)
    }
}

async fn connect(
    address: &Address,
    tls: &Arc<ClientConfig>,
) -> Result<tokio_postgres::Client, CloudError> {
    let stream = TcpStream::connect((address.host.as_str(), address.port))
        .await
        .map_err(|error| io_problem(&error))?;
    let _ = stream.set_nodelay(true);
    let name = ServerName::try_from(address.host.clone()).map_err(|_| CloudError::InvalidTarget)?;
    let (client, connection) = tokio_postgres::Config::new()
        .user(&address.user)
        .password(address.password.expose())
        .dbname(&address.database)
        .application_name("aigent-hive")
        .ssl_mode(SslMode::Require)
        // `Require` failed with this driver (OV170-280). The certificate and the server name
        // are always checked instead.
        .channel_binding(ChannelBinding::Prefer)
        .connect_raw(
            stream,
            Tls {
                config: Arc::clone(tls),
                name,
            },
        )
        .await
        .map_err(|error| problem(&error))?;
    // Ends by itself when the client is dropped; the client reports every failure.
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

struct Tls {
    config: Arc<ClientConfig>,
    name: ServerName<'static>,
}

impl tokio_postgres::tls::TlsConnect<TcpStream> for Tls {
    type Stream = TlsStream;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<TlsStream>> + Send>>;

    fn connect(self, stream: TcpStream) -> Self::Future {
        let connecting = tokio_rustls::TlsConnector::from(self.config).connect(self.name, stream);
        Box::pin(async move { connecting.await.map(TlsStream) })
    }
}

/// The driver's own trait can only be given to a type of this crate.
struct TlsStream(tokio_rustls::client::TlsStream<TcpStream>);

impl tokio_postgres::tls::TlsStream for TlsStream {
    fn channel_binding(&self) -> tokio_postgres::tls::ChannelBinding {
        tokio_postgres::tls::ChannelBinding::none()
    }
}

impl AsyncRead for TlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(context, buffer)
    }
}

impl AsyncWrite for TlsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context)
    }
}

fn problem(error: &tokio_postgres::Error) -> CloudError {
    if let Some(database) = error.as_db_error() {
        return database_problem(database.code().code(), database.message());
    }
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        if let Some(inner) = inner.downcast_ref::<io::Error>() {
            return io_problem(inner);
        }
        source = inner.source();
    }
    // The driver names its error kinds only in text; these are its own fixed words.
    let text = error.to_string();
    if text.starts_with("error performing TLS handshake") {
        CloudError::Untrusted
    } else if text.starts_with("error deserializing") || text.starts_with("query returned") {
        CloudError::InvalidResponse
    } else {
        CloudError::Offline
    }
}

fn io_problem(error: &io::Error) -> CloudError {
    match error.kind() {
        io::ErrorKind::TimedOut => CloudError::TimedOut,
        // rustls reports a refused certificate as invalid data.
        io::ErrorKind::InvalidData => CloudError::Untrusted,
        _ => CloudError::Offline,
    }
}

fn database_problem(code: &str, message: &str) -> CloudError {
    match code {
        "28000" | "28P01" | "42501" => CloudError::Unauthorized,
        "42883" | "42P01" => CloudError::NotInstalled,
        // Neon suspends a project over its free compute or transfer amount with 53000
        // (https://neon.com/docs/introduction/plans); 53100 is Postgres' "disk full".
        "53000" | "53100" => CloudError::Restricted,
        "53300" => CloudError::RateLimited(None),
        "57014" => CloudError::TimedOut,
        "57P01" | "57P02" | "57P03" => CloudError::Offline,
        // The answers of a project that is gone or whose compute is turned off
        // (https://neon.com/docs/connect/connection-errors).
        _ if message.contains("endpoint could not be found") => CloudError::ProjectGone,
        _ if message.contains("endpoint has been disabled") => CloudError::Paused,
        // Raised by schema.sql.
        _ if message.contains("needs a newer Hive") => CloudError::UpdateRequired,
        // Neon documents this text for full storage without naming its code.
        _ if message.contains("size limit") && message.contains("exceeded") => {
            CloudError::Restricted
        }
        _ => CloudError::Database,
    }
}

#[cfg(test)]
#[path = "neon_tests.rs"]
mod tests;
