use super::*;
use rcgen::{generate_simple_self_signed, CertifiedKey, KeyPair};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const PASSWORD: &str = "Hv7-TESTONLY_value-123";
const HOST: &str = "ep-quiet-sky-a1b2c3.ap-southeast-1.aws.neon.tech";

fn certificate(name: &str) -> CertifiedKey<KeyPair> {
    generate_simple_self_signed(vec![name.to_owned()]).unwrap()
}

fn trusting(identity: &CertifiedKey<KeyPair>) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots.add(identity.cert.der().clone()).unwrap();
    roots
}

/// The product client, pointed at a server on this computer.
fn local(port: u16, user: &str, roots: RootCertStore, limit: Duration) -> Neon {
    let address = Address {
        host: "127.0.0.1".into(),
        port,
        user: user.into(),
        password: Secret::new(PASSWORD.into()),
        database: "knowledge".into(),
    };
    Neon {
        session: Session::new(address, roots, limit, limit).unwrap(),
        computer_id: "computer-1".into(),
    }
}

/// A server that ends the encrypted start of one connection with `reply`. It returns what the
/// client sent after encryption, which is empty when the client refused the certificate.
fn serve(
    identity: &CertifiedKey<KeyPair>,
    reply: Vec<u8>,
) -> (u16, std::thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let key = rustls::pki_types::PrivateKeyDer::try_from(identity.signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![identity.cert.der().clone()], key.unwrap())
        .unwrap();
    let work = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 8];
        stream.read_exact(&mut request).unwrap();
        assert_eq!(request, [0, 0, 0, 8, 4, 210, 22, 47], "not an SSL request");
        stream.write_all(b"S").unwrap();
        let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut stream = rustls::StreamOwned::new(connection, stream);
        let mut received = vec![0_u8; 4096];
        let read = stream.read(&mut received).unwrap_or(0);
        received.truncate(read);
        if read > 0 {
            let _ = stream.write_all(&reply);
            let _ = stream.flush();
        }
        received
    });
    (port, work)
}

fn refusal(code: &str, message: &str) -> Vec<u8> {
    let mut fields = Vec::new();
    for (kind, value) in [
        (b'S', "FATAL"),
        (b'V', "FATAL"),
        (b'C', code),
        (b'M', message),
    ] {
        fields.push(kind);
        fields.extend_from_slice(value.as_bytes());
        fields.push(0);
    }
    fields.push(0);
    let mut reply = vec![b'E'];
    reply.extend_from_slice(&u32::try_from(fields.len() + 4).unwrap().to_be_bytes());
    reply.extend(fields);
    reply
}

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn every_refusal_has_its_own_reason_and_never_shows_the_password() {
    let identity = certificate("127.0.0.1");
    let full = "could not extend file because project size limit (1024 MB) has been exceeded";
    let echo = format!("wrong password {PASSWORD}");
    for (code, message, expected) in [
        ("28P01", echo.as_str(), CloudError::Unauthorized),
        ("42501", "permission denied", CloudError::Unauthorized),
        ("42883", "no function", CloudError::NotInstalled),
        ("42P01", "no table", CloudError::NotInstalled),
        ("53000", "over the free amount", CloudError::Restricted),
        ("53100", full, CloudError::Restricted),
        ("XX000", full, CloudError::Restricted),
        ("53300", "too many", CloudError::RateLimited(None)),
        ("57014", "canceled", CloudError::TimedOut),
        ("57P01", "stopping", CloudError::Offline),
        (
            "XX000",
            "The requested endpoint could not be found, or you don't have access to it.",
            CloudError::ProjectGone,
        ),
        (
            "XX000",
            "The endpoint has been disabled. Enable it using Neon API and retry.",
            CloudError::Paused,
        ),
        ("XX000", "other", CloudError::Database),
    ] {
        let (port, server) = serve(&identity, refusal(code, message));
        let mut store = local(port, "hive_sync_computer1", trusting(&identity), LIMIT);
        let error = store.probe().unwrap_err();
        assert_eq!(error, expected, "{code} {message}");
        assert!(!format!("{error:?}{}{store:?}", error.code()).contains(PASSWORD));
        assert_ne!(server.join().unwrap(), Vec::<u8>::new());
    }
}

/// SB-19: an unknown issuer, another server's certificate and a server without encryption.
#[test]
fn a_server_that_cannot_prove_its_name_never_receives_a_byte() {
    let (known, other) = (certificate("127.0.0.1"), certificate("other.example"));
    for (served, trusted) in [(&known, &other), (&other, &other)] {
        let (port, server) = serve(served, refusal("28P01", "reached"));
        let mut store = local(port, "hive_sync_computer1", trusting(trusted), LIMIT);
        assert_eq!(store.probe().unwrap_err(), CloudError::Untrusted);
        assert_eq!(server.join().unwrap(), Vec::<u8>::new());
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.read_exact(&mut [0_u8; 8]).unwrap();
        stream.write_all(b"N").unwrap();
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
        rest
    });
    let mut store = local(port, "hive_sync_computer1", trusting(&known), LIMIT);
    assert_eq!(store.probe().unwrap_err(), CloudError::Untrusted);
    assert_eq!(server.join().unwrap(), Vec::<u8>::new());
}

#[test]
fn a_silent_or_missing_server_ends_in_time() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let short = Duration::from_millis(300);
    let started = Instant::now();
    let mut store = local(port, "hive_sync_computer1", RootCertStore::empty(), short);
    assert_eq!(store.probe().unwrap_err(), CloudError::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(listener);
    let mut store = local(port, "hive_sync_computer1", RootCertStore::empty(), LIMIT);
    let error = store.probe().unwrap_err();
    assert!(
        matches!(error, CloudError::Offline | CloudError::TimedOut),
        "{error:?}"
    );
}

#[test]
fn only_a_neon_address_and_a_computer_role_are_accepted() {
    let open = |text: &str| Neon::new(&Secret::new(text.into()), "computer-1".into()).map(drop);
    let role = "hive_sync_computer1";
    let good = format!("postgresql://{role}:{PASSWORD}@{HOST}/neondb");
    assert_eq!(open(&good), Ok(()));
    // Settings in the string never weaken the connection; they are not used at all.
    let mut loose = Neon::new(
        &Secret::new(format!("{good}?sslmode=disable&channel_binding=require")),
        "computer-1".into(),
    )
    .unwrap();
    loose.session.address.host = "127.0.0.1".into();
    let identity = certificate("127.0.0.1");
    let (port, server) = serve(&identity, Vec::new());
    loose.session.address.port = port;
    assert_eq!(loose.probe().unwrap_err(), CloudError::Untrusted);
    server.join().unwrap();

    for host in [
        "example.com",
        "ep-a.neon.tech.example.com",
        "evilneon.tech",
        "ep-a..neon.tech",
        "ep-a_b.neon.tech",
        "127.0.0.1",
        "ep-a.neon.tech,ep-b.neon.tech",
    ] {
        let text = format!("postgresql://{role}:{PASSWORD}@{host}/neondb");
        assert_eq!(open(&text), Err(CloudError::InvalidTarget), "{host}");
    }
    for text in [
        "",
        "not an address",
        "postgresql://ep-a.neon.tech/neondb",
        "postgresql://hive_sync_computer1:x@ep-a.neon.tech",
        "postgresql://hive_sync_computer1:x@ep-a.neon.tech/a'b",
    ] {
        assert_eq!(open(text), Err(CloudError::InvalidTarget), "{text}");
    }
    let without_password = format!("postgresql://{role}@{HOST}/neondb");
    assert_eq!(open(&without_password), Err(CloudError::Unauthorized));
    // The owner can change everything, so synchronization refuses its address.
    let owner = Secret::new(format!(
        "postgresql://neondb_owner:{PASSWORD}@{HOST}/neondb"
    ));
    assert_eq!(open(owner.expose()), Err(CloudError::Unauthorized));
    let owner = NeonOwner::new(&owner).unwrap();
    assert!(!format!("{owner:?}").contains(PASSWORD));
}

#[test]
fn role_names_and_passwords_are_safe_inside_sql() {
    assert_eq!(role_name("abcd1234").unwrap(), "hive_sync_abcd1234");
    for name in [
        "",
        "short",
        "ABCD1234",
        "abcd-1234",
        "abcd1234'; drop",
        &"a".repeat(41),
    ] {
        assert_eq!(role_name(name).unwrap_err(), CloudError::InvalidTarget);
    }
    let (first, second) = (new_password().unwrap(), new_password().unwrap());
    assert_ne!(first, second);
    assert_eq!(first.len(), 36);
    let safe = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    assert!(first.bytes().all(safe));
}

/// The limits and the version live in Rust and in SQL; they must stay equal.
#[test]
fn both_providers_install_the_same_tables_and_functions() {
    let shared = include_str!("schema.sql");
    assert!(INSTALL_SQL.starts_with(shared));
    assert!(super::super::supabase::INSTALL_SQL.starts_with(shared));
}

/// A disposable Postgres with a certificate and an owner that is no superuser, like Neon's.
struct Postgres {
    programs: PathBuf,
    home: tempfile::TempDir,
    port: u16,
    identity: CertifiedKey<KeyPair>,
}

impl Postgres {
    /// `None` only where the CI rule does not apply: the Linux CI image contains Postgres, so a
    /// missing server fails there.
    fn start() -> Option<Self> {
        let suffix = std::env::consts::EXE_SUFFIX;
        let chosen = std::env::var_os("HIVE_TEST_POSTGRES_BIN").map(PathBuf::from);
        let installed = std::fs::read_dir("/usr/lib/postgresql")
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path().join("bin")));
        let programs = chosen
            .into_iter()
            .chain(installed)
            .find(|folder| folder.join(format!("initdb{suffix}")).is_file());
        let Some(programs) = programs else {
            let required =
                cfg!(target_os = "linux") && std::env::var("CI").is_ok_and(|value| value == "true");
            assert!(!required, "this CI image has no Postgres");
            eprintln!("skipped: no Postgres server programs; set HIVE_TEST_POSTGRES_BIN");
            return None;
        };
        let home = tempfile::tempdir().unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let server = Self {
            programs,
            home,
            port,
            identity: certificate("127.0.0.1"),
        };
        let data = server.data();
        let words = server.home.path().join("password");
        std::fs::write(&words, PASSWORD).unwrap();
        server.tool("initdb", |command| {
            command
                .args(["-U", "root_owner", "-A", "scram-sha-256", "-E", "UTF8"])
                .arg("-N")
                .arg("-D")
                .arg(&data)
                .arg(format!("--pwfile={}", words.display()));
        });
        std::fs::write(data.join("server.crt"), server.identity.cert.pem()).unwrap();
        let key = data.join("server.key");
        std::fs::write(&key, server.identity.signing_key.serialize_pem()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        // Only encrypted connections, as Neon demands.
        std::fs::write(
            data.join("pg_hba.conf"),
            "hostssl all all all scram-sha-256\n",
        )
        .unwrap();
        let sockets = if cfg!(unix) {
            format!(
                " -c unix_socket_directories={}",
                server.home.path().display()
            )
        } else {
            String::new()
        };
        let options =
            format!("-p {port} -c listen_addresses=127.0.0.1 -c ssl=on -c fsync=off{sockets}");
        server.tool("pg_ctl", |command| {
            command
                .args(["-w", "-o", &options, "-D"])
                .arg(&data)
                .arg("-l")
                .arg(server.home.path().join("log"))
                .arg("start");
        });
        let mut root = server.owner("root_owner", "postgres");
        root.batch(&format!(
            "create role neondb_owner login createrole password '{PASSWORD}'"
        ))
        .unwrap();
        root.batch("create database knowledge owner neondb_owner")
            .unwrap();
        Some(server)
    }

    fn data(&self) -> PathBuf {
        self.home.path().join("data")
    }

    fn tool(&self, name: &str, arguments: impl FnOnce(&mut Command)) {
        let program: &Path = &self.programs;
        let mut command =
            Command::new(program.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
        arguments(&mut command);
        // The server keeps inherited output open, so none is captured.
        let status = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{name} failed");
    }

    fn session(&self, user: &str, password: &str, database: &str) -> Session {
        let address = Address {
            host: "127.0.0.1".into(),
            port: self.port,
            user: user.into(),
            password: Secret::new(password.into()),
            database: database.into(),
        };
        Session::new(address, trusting(&self.identity), LIMIT, 6 * LIMIT).unwrap()
    }

    fn owner(&self, user: &str, database: &str) -> Session {
        self.session(user, PASSWORD, database)
    }

    /// The product path: the returned connection string, with this computer as the address.
    fn computer(&self, address: &Secret, computer_id: &str) -> Neon {
        let config: tokio_postgres::Config = address.expose().parse().unwrap();
        let password = String::from_utf8(config.get_password().unwrap().to_vec()).unwrap();
        Neon {
            session: self.session(config.get_user().unwrap(), &password, "knowledge"),
            computer_id: computer_id.into(),
        }
    }
}

impl Drop for Postgres {
    fn drop(&mut self) {
        let data = self.data();
        let program = self
            .programs
            .join(format!("pg_ctl{}", std::env::consts::EXE_SUFFIX));
        let _ = Command::new(program)
            .args(["-m", "immediate", "-w", "-D"])
            .arg(data)
            .arg("stop")
            .stdout(std::process::Stdio::null())
            .status();
    }
}

fn upload(path: &str, base_version: u64, content: &str) -> CloudUpload {
    CloudUpload {
        path: path.into(),
        collection_id: "user-root".into(),
        content: content.into(),
        sha256: "sha256:x".into(),
        base_version,
        deleted: false,
    }
}

/// SB-7–SB-10 and SB-18 with the product client, a real server, real encryption and sign-in.
#[test]
fn computers_connect_share_and_lose_access_on_a_real_server() {
    let Some(server) = Postgres::start() else {
        return;
    };
    let mut owner = NeonOwner {
        session: server.owner("neondb_owner", "knowledge"),
    };
    assert_eq!(owner.survey().unwrap(), None);
    owner.install().unwrap();
    assert!(owner.installed().unwrap());
    let first = owner.add_computer("firstcomputer").unwrap();
    let second = owner.add_computer("secondcomputer").unwrap();
    let mut one = server.computer(&first, "firstcomputer");
    let mut two = server.computer(&second, "secondcomputer");

    let text = "한글\n'\"\\ $1";
    assert_eq!(
        one.push(&[upload("a", 0, text), upload("b", 0, "b")])
            .unwrap(),
        [PushOutcome::Stored(1), PushOutcome::Stored(2)]
    );
    let items = two.pull(0).unwrap();
    assert_eq!((items.len(), items[0].content.as_str()), (2, text));
    assert_eq!(
        two.push(&[upload("a", 0, "stale"), upload("b", 2, "new")])
            .unwrap(),
        [PushOutcome::Conflict, PushOutcome::Stored(3)]
    );
    let probe = one.probe().unwrap().ensure_supported().unwrap();
    assert_eq!((probe.schema_version, probe.last_version), (1, 3));
    assert!(probe.database_bytes > 0);

    // Installing again keeps the knowledge and every computer's access.
    owner.install().unwrap();
    assert_eq!(two.pull(2).unwrap()[0].content, "new");

    for statement in [
        "select * from public.hive_items",
        "delete from public.hive_items",
        "update public.hive_state set last_version = 0",
        "create table public.x (i int)",
        "create role evil",
        "alter function public.hive_probe() security invoker",
    ] {
        let mut role = server.computer(&second, "secondcomputer");
        assert_eq!(
            role.session.batch(statement),
            Err(CloudError::Unauthorized),
            "{statement}"
        );
    }

    // A new password replaces the old one; a removed computer is out, the other stays.
    let renewed = owner.add_computer("firstcomputer").unwrap();
    let mut old = server.computer(&first, "firstcomputer");
    assert_eq!(old.probe().unwrap_err(), CloudError::Unauthorized);
    server.computer(&renewed, "firstcomputer").probe().unwrap();
    // SB-33: the list names both, and the removed one loses even an open connection.
    let mut open = server.computer(&renewed, "firstcomputer");
    open.seen("windows", "2026-12-24").unwrap();
    let list = two.seen("linux", "2026-12-25").unwrap();
    let shown: Vec<_> = list
        .iter()
        .map(|one| (one.computer_id.as_str(), one.number, one.os.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("firstcomputer", 1, "windows"),
            ("secondcomputer", 2, "linux")
        ]
    );
    let survey = owner.survey().unwrap().unwrap();
    assert!(!survey.outdated());
    let day = survey.contents.unwrap().last_sync_on;
    assert_eq!(day.as_deref(), Some("2026-12-25"));
    assert_eq!(two.forget("firstcomputer"), Err(CloudError::Unauthorized));
    assert!(open.session.open.is_some());
    owner.remove_computer("firstcomputer").unwrap();
    owner.remove_computer("firstcomputer").unwrap();
    assert_eq!(open.pull(0).unwrap_err(), CloudError::Unauthorized);
    assert_eq!(
        open.push(&[upload("c", 0, "late")]).unwrap_err(),
        CloudError::Unauthorized
    );
    let mut gone = server.computer(&renewed, "firstcomputer");
    assert_eq!(gone.probe().unwrap_err(), CloudError::Unauthorized);
    two.probe().unwrap();
    assert_eq!(two.seen("linux", "2026-12-26").unwrap().len(), 1);

    // SB-30: a newer structure is named, and an older Hive never installs over it.
    let newer = "update public.hive_state set schema_version = 2, min_client_schema = 2";
    owner.session.batch(newer).unwrap();
    let survey = owner.survey().unwrap().unwrap();
    assert!(survey.probe.ensure_supported().is_err() && !survey.outdated());
    assert_eq!(owner.install(), Err(CloudError::UpdateRequired));
    let back = "update public.hive_state set schema_version = 1, min_client_schema = 1";
    owner.session.batch(back).unwrap();

    // After a stopped connection the next call opens a new one.
    two.session.open = None;
    assert_eq!(two.probe().unwrap().last_version, 3);
}

#[test]
fn an_empty_database_says_that_nothing_is_installed() {
    let Some(server) = Postgres::start() else {
        return;
    };
    let mut store = Neon {
        session: server.owner("neondb_owner", "knowledge"),
        computer_id: "computer-1".into(),
    };
    assert_eq!(store.probe().unwrap_err(), CloudError::NotInstalled);
    assert_eq!(store.pull(0).unwrap_err(), CloudError::NotInstalled);
    // A failed call drops its connection.
    assert!(store.session.open.is_none());
}
