//! The macOS and Linux side of the monitor adapter (OV170-232).
//!
//! It answers the same JSON requests as the Windows `PowerShell` adapter (`windows.ps1`):
//! a start-at-login entry the user owns (launchd user agent, systemd user unit) and the
//! identity of processes of the current user. It never ends or signals a process it did not
//! register, and it copies no native error text into its answers.
pub(super) mod launchd;
pub(super) mod process;
pub(super) mod systemd;

use crate::run::AdapterError;
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Which service manager keeps the monitor running on this operating system.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    WindowsTask,
    Launchd,
    Systemd,
}

impl Kind {
    pub(super) const fn current() -> Self {
        if cfg!(windows) {
            Self::WindowsTask
        } else if cfg!(target_os = "macos") {
            Self::Launchd
        } else {
            Self::Systemd
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::WindowsTask => "windows-scheduled-task",
            Self::Launchd => "launchd-user-agent",
            Self::Systemd => "systemd-user-unit",
        }
    }

    /// The command a person runs to start a registered monitor again.
    pub(super) fn restart_command(self, task: &str) -> String {
        let key = task.rsplit('-').next().unwrap_or_default();
        match self {
            Self::WindowsTask => format!("schtasks /Run /TN \"{task}\""),
            Self::Launchd => format!("launchctl kickstart gui/$(id -u)/{}", launchd::label(key)),
            Self::Systemd => format!("systemctl --user start {}", systemd::unit_name(key)),
        }
    }
}

/// The result of one bounded service-manager command. No error text is kept.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Ran {
    /// `None`: the program could not be started or was ended by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub timed_out: bool,
}

impl Ran {
    pub(super) fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Everything a backend reads from the computer, so tests can give it a stand-in.
pub(super) struct Host<'a> {
    /// The operating-system home of the current user, not the Hive user root.
    pub home: PathBuf,
    /// `XDG_CONFIG_HOME` when it is an absolute path.
    pub config_home: Option<PathBuf>,
    /// The numeric id of the current user, as text.
    pub uid: String,
    /// The `PATH` a registration saves so the monitor finds `codex` as this shell does.
    pub search_path: Option<String>,
    pub run: &'a dyn Fn(&[&str]) -> Ran,
}

impl Host<'_> {
    /// Run one command; a command that ran out of time ends the whole adapter call.
    pub(super) fn run(&self, arguments: &[&str]) -> Result<Ran, AdapterError> {
        let ran = (self.run)(arguments);
        if ran.timed_out {
            return Err(failure(super::platform::ADAPTER_TIMED_OUT));
        }
        Ok(ran)
    }
}

/// The start-at-login entry one request names: its key and the exact command it runs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Spec {
    /// The sixteen hexadecimal digits that end the task name.
    pub key: String,
    /// The monitor executable and its fixed arguments.
    pub argv: Vec<String>,
}

impl Spec {
    /// Accepts only the request shape `task_request` builds for a monitor without a launcher.
    pub(super) fn parse(request: &Value) -> Result<Self, AdapterError> {
        let key = request["task_name"]
            .as_str()
            .and_then(|name| name.strip_prefix("AigentHive-UsageMonitor-"))
            .filter(|key| {
                key.len() == 16
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
            .ok_or_else(|| failure("invalid owned monitor entry name"))?;
        let executable = request["executable"]
            .as_str()
            // launchd and systemd take POSIX paths, whatever system this program was built for.
            .filter(|path| path.starts_with('/') && plain(path))
            .ok_or_else(|| failure("invalid monitor executable"))?;
        let root = request["arguments"]
            .as_str()
            .and_then(|text| text.strip_prefix("usage monitor run --user-root \""))
            .and_then(|text| text.strip_suffix("\" --output json"))
            .filter(|root| !root.contains('"') && plain(root))
            .ok_or_else(|| failure("unsupported monitor arguments"))?;
        let mut argv = vec![executable.to_owned()];
        argv.extend(
            [
                "usage",
                "monitor",
                "run",
                "--user-root",
                root,
                "--output",
                "json",
            ]
            .map(str::to_owned),
        );
        Ok(Self {
            key: key.to_owned(),
            argv,
        })
    }
}

/// Text that can stand on one line of a plist or a unit file.
pub(super) fn plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}

pub(super) fn failure(message: &str) -> AdapterError {
    AdapterError::Safety(message.to_owned())
}

/// Create one new file with exactly these bytes; an existing file is never replaced.
pub(super) fn create_new(path: &std::path::Path, text: &str) -> Result<(), AdapterError> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| failure("invalid autostart entry path"))?;
    std::fs::create_dir_all(parent).map_err(|_| failure("cannot create autostart folder"))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| failure("cannot create autostart entry"))?;
    if file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .is_err()
    {
        let _ = std::fs::remove_file(path);
        return Err(failure("cannot write autostart entry"));
    }
    Ok(())
}

/// The bytes of a regular file the current user owns; `None` when nothing is there.
pub(super) fn read_entry(
    host: &Host<'_>,
    path: &std::path::Path,
) -> Result<Option<Result<String, ()>>, AdapterError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(failure("cannot inspect autostart entry")),
    };
    if !metadata.is_file() || metadata.len() > 65536 || !owned_by(host, &metadata) {
        return Ok(Some(Err(())));
    }
    Ok(Some(std::fs::read_to_string(path).map_err(|_| ())))
}

#[cfg(unix)]
fn owned_by(host: &Host<'_>, metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.uid().to_string() == host.uid
}

#[cfg(not(unix))]
fn owned_by(_: &Host<'_>, _: &std::fs::Metadata) -> bool {
    true
}

/// Whether this computer can keep a monitor running, and why not.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Autostart {
    pub kind: Kind,
    pub available: bool,
    pub reason: Option<&'static str>,
}

impl Autostart {
    /// The reason in Korean, for the setup question.
    pub(super) fn reason_ko(&self) -> Option<&'static str> {
        self.reason.map(|reason| match reason {
            launchd::NO_SESSION => "이 사용자의 그래픽 로그인 세션(launchd gui 영역) 없음",
            launchd::NO_LAUNCHCTL => "launchctl 실행 불가",
            systemd::NO_SESSION => {
                "이 사용자의 systemd 사용자 세션 없음(systemctl --user 연결 불가)"
            }
            systemd::NO_SYSTEMCTL => "systemctl 실행 불가(systemd 없는 컴퓨터)",
            _ => "이 세션의 홈 폴더 또는 사용자 확인 불가",
        })
    }
}

/// The reason both backends give when the home folder or the user cannot be read.
pub(super) const UNKNOWN_USER: &str = "the home folder or the user of this session is unknown";

pub(super) fn availability(kind: Kind, host: &Host<'_>) -> Autostart {
    let reason = match kind {
        Kind::WindowsTask => None,
        Kind::Launchd => launchd::unavailable(host),
        Kind::Systemd => systemd::unavailable(host),
    };
    Autostart {
        kind,
        available: reason.is_none(),
        reason,
    }
}

/// The current computer's answer. Windows registers through the `PowerShell` adapter.
pub(super) fn autostart() -> Autostart {
    let kind = Kind::current();
    // In-process unit tests never ask the real service manager: every test sees the same
    // computer, and no test thread starts a program while another test holds a monitor lock
    // (a starting child keeps a lock file open for a moment). The backends' own tests cover
    // each answer with a stand-in, and `unix-monitor-ci.py` asks the real one.
    if kind == Kind::WindowsTask || cfg!(test) {
        return Autostart {
            kind,
            available: true,
            reason: None,
        };
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    availability(kind, &real_host(&|arguments| bounded(arguments, deadline)))
}

/// A stable text for the consent digest: it changes when the entry format changes.
pub(super) fn format_identity() -> String {
    let spec = Spec {
        key: "0".repeat(16),
        argv: vec!["/hive".to_owned()],
    };
    match Kind::current() {
        Kind::Systemd => systemd::render(&spec, None),
        _ => launchd::render(&spec, None),
    }
}

/// One adapter request on macOS or Linux, within `timeout`.
pub(super) fn call(request: &Value, timeout: Duration) -> Result<Value, AdapterError> {
    let deadline = Instant::now() + timeout;
    let run = |arguments: &[&str]| bounded(arguments, deadline);
    dispatch(Kind::current(), &real_host(&run), request)
}

pub(super) fn dispatch(
    kind: Kind,
    host: &Host<'_>,
    request: &Value,
) -> Result<Value, AdapterError> {
    let operation = request["operation"].as_str().unwrap_or_default();
    match operation {
        "session-identity" => {
            return process::session_identity(
                request["pid"].as_u64(),
                request["executable"].as_str(),
            )
        }
        "inspect" => return Ok(process::inspect(request["caller_pid"].as_u64())),
        "register" | "start" | "inspect-task" | "unregister" => {}
        _ => return Err(failure("unsupported monitor operation")),
    }
    let spec = Spec::parse(request)?;
    let reuse = request["allow_existing_exact"] == true;
    match (kind, operation) {
        (Kind::Launchd, "register") => launchd::register(host, &spec, reuse),
        (Kind::Launchd, "start") => launchd::start(host, &spec),
        (Kind::Launchd, "inspect-task") => launchd::inspect(host, &spec),
        (Kind::Launchd, _) => launchd::unregister(host, &spec),
        (Kind::Systemd, "register") => systemd::register(host, &spec, reuse),
        (Kind::Systemd, "start") => systemd::start(host, &spec),
        (Kind::Systemd, "inspect-task") => systemd::inspect(host, &spec),
        (Kind::Systemd, _) => systemd::unregister(host, &spec),
        (Kind::WindowsTask, _) => Err(failure("unsupported monitor operation")),
    }
}

fn real_host(run: &dyn Fn(&[&str]) -> Ran) -> Host<'_> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    Host {
        home: absolute("HOME").unwrap_or_default(),
        config_home: absolute("XDG_CONFIG_HOME"),
        uid: process::current_user().unwrap_or_default(),
        search_path: std::env::var("PATH").ok().filter(|path| plain(path)),
        run,
    }
}

/// Run a service-manager command without a shell, keep at most 64 KiB of its output and end
/// it at `deadline`. The command is one Hive started itself.
fn bounded(arguments: &[&str], deadline: Instant) -> Ran {
    let Some((program, rest)) = arguments.split_first() else {
        return Ran::default();
    };
    let spawned = Command::new(program)
        .args(rest)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else {
        return Ran::default();
    };
    let reader = child.stdout.take().map(|mut stdout| {
        thread::spawn(move || {
            let mut kept = Vec::new();
            let _ = stdout.by_ref().take(65536).read_to_end(&mut kept);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
            kept
        })
    });
    let (code, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.code(), false),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
        }
    };
    let stdout = match reader.and_then(|reader| reader.join().ok()) {
        Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        None => String::new(),
    };
    Ran {
        code,
        stdout,
        timed_out,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    pub(in crate::usage_monitor) const TASK: &str = "AigentHive-UsageMonitor-463f6decec1ce880";
    pub(in crate::usage_monitor) const KEY: &str = "463f6decec1ce880";

    pub(in crate::usage_monitor) fn request(operation: &str, executable: &str) -> Value {
        json!({"operation":operation,"task_name":TASK,"executable":executable,
            "arguments":"usage monitor run --user-root \"/home/u ser\" --output json"})
    }

    /// A host whose home is a temporary folder and whose service manager is `manager`.
    pub(in crate::usage_monitor) fn host<'a>(
        home: &std::path::Path,
        manager: &'a dyn Fn(&[&str]) -> Ran,
    ) -> Host<'a> {
        Host {
            home: home.to_path_buf(),
            config_home: None,
            uid: process::current_user().unwrap(),
            search_path: Some("/opt/tools/bin:/usr/bin".to_owned()),
            run: manager,
        }
    }

    pub(in crate::usage_monitor) fn ran(code: i32, stdout: &str) -> Ran {
        Ran {
            code: Some(code),
            stdout: stdout.to_owned(),
            timed_out: false,
        }
    }

    #[test]
    fn a_request_names_one_exact_command_or_is_refused() {
        let spec = Spec::parse(&request("register", "/home/u ser/bin/hive.exe")).unwrap();
        assert_eq!(spec.key, KEY);
        assert_eq!(
            spec.argv,
            [
                "/home/u ser/bin/hive.exe",
                "usage",
                "monitor",
                "run",
                "--user-root",
                "/home/u ser",
                "--output",
                "json"
            ]
        );
        let mut windows = request("register", "/bin/conhost.exe");
        windows["arguments"] =
            json!("--headless \"/x\" usage monitor run --user-root \"/r\" --output json");
        let mut name = request("register", "/x");
        name["task_name"] = json!("AigentHive-UsageMonitor-463F6DECEC1CE880");
        let mut glob = request("register", "/x");
        glob["task_name"] = json!("AigentHive-UsageMonitor-*");
        let mut line = request("register", "/x");
        line["arguments"] =
            json!("usage monitor run --user-root \"/r\nExecStartPre=/evil\" --output json");
        for refused in [
            windows,
            name,
            glob,
            line,
            request("register", "relative/hive"),
        ] {
            assert!(Spec::parse(&refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn every_operating_system_names_its_own_restart_command() {
        assert_eq!(
            Kind::WindowsTask.restart_command(TASK),
            format!("schtasks /Run /TN \"{TASK}\"")
        );
        assert_eq!(
            Kind::Launchd.restart_command(TASK),
            format!("launchctl kickstart gui/$(id -u)/com.aigent-hive.usage-monitor.{KEY}")
        );
        assert_eq!(
            Kind::Systemd.restart_command(TASK),
            format!("systemctl --user start aigent-hive-usage-monitor-{KEY}.service")
        );
        let names = [Kind::WindowsTask, Kind::Launchd, Kind::Systemd].map(Kind::name);
        assert_eq!(
            names,
            [
                "windows-scheduled-task",
                "launchd-user-agent",
                "systemd-user-unit"
            ]
        );
    }

    #[test]
    fn a_command_that_runs_out_of_time_ends_the_call_as_an_adapter_timeout() {
        let home = tempfile::tempdir().unwrap();
        let slow = |_: &[&str]| Ran {
            timed_out: true,
            ..Ran::default()
        };
        for kind in [Kind::Launchd, Kind::Systemd] {
            let entry = match kind {
                Kind::Launchd => launchd::path(&host(home.path(), &slow), KEY),
                _ => systemd::path(&host(home.path(), &slow), KEY),
            };
            create_new(&entry, "foreign").unwrap();
            let failure = dispatch(
                kind,
                &host(home.path(), &slow),
                &request("inspect-task", "/x/hive.exe"),
            )
            .unwrap_err();
            assert_eq!(
                failure.message(),
                crate::usage_monitor::platform::ADAPTER_TIMED_OUT
            );
        }
        // The real runner ends a command at its deadline and reports it.
        if cfg!(unix) {
            let began = Instant::now();
            let ran = bounded(
                &["sleep", "30"],
                Instant::now() + Duration::from_millis(100),
            );
            assert!(ran.timed_out && ran.code.is_none());
            assert!(began.elapsed() < Duration::from_secs(10));
            assert_eq!(
                bounded(
                    &["sh", "-c", "printf ok"],
                    Instant::now() + Duration::from_secs(10)
                ),
                ran_ok()
            );
        }
        assert_eq!(
            bounded(&["hive-no-such-program"], Instant::now()),
            Ran::default()
        );
    }

    fn ran_ok() -> Ran {
        ran(0, "ok")
    }

    #[test]
    fn unknown_operations_and_windows_tasks_are_refused_without_a_command() {
        let home = tempfile::tempdir().unwrap();
        let calls = RefCell::new(0);
        let manager = |_: &[&str]| {
            *calls.borrow_mut() += 1;
            Ran::default()
        };
        let host = host(home.path(), &manager);
        assert!(dispatch(Kind::Systemd, &host, &json!({"operation":"stop-session"})).is_err());
        assert!(dispatch(
            Kind::WindowsTask,
            &host,
            &request("register", "/x/hive.exe")
        )
        .is_err());
        assert_eq!(*calls.borrow(), 0);
        assert_eq!(
            availability(Kind::WindowsTask, &host),
            Autostart {
                kind: Kind::WindowsTask,
                available: true,
                reason: None
            }
        );
    }
}
