use super::{
    command_timeout, parse_strict_native_json, qualify_program, unix_seconds,
    verify_executable_identity, CommandRunner, ModelWindow, NormalizedSnapshot, NormalizedWindow,
    RecoveryReport, SensorError, SystemCommandRunner, OUTPUT_LIMIT, VERSION_TIMEOUT,
};
use hive_core::sha256_digest;
use hive_core::usage_guard::{RecoverySignal, UNKNOWN_RESET_UNIX_SECONDS};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const MINIMUM_VERSION: (u64, u64, u64) = (0, 145, 0);
const APP_SERVER_TIMEOUT: Duration = Duration::from_secs(15);
const SENSOR_ID: &str = "codex-app-server";
const SUPPORTED_PLANS: &[&str] = &[
    "free",
    "go",
    "plus",
    "pro",
    "prolite",
    "team",
    "self_serve_business_usage_based",
    "business",
    "enterprise_cbp_usage_based",
    "enterprise",
    "edu",
];

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct MonitorThread {
    pub id: String,
    pub cwd: Option<std::path::PathBuf>,
    pub parent_id: Option<String>,
    pub thread_source: Option<String>,
}

pub(super) fn read(
    requested_account_digest: Option<&str>,
    now: SystemTime,
) -> Result<NormalizedSnapshot, SensorError> {
    read_with_timeout(requested_account_digest, now, APP_SERVER_TIMEOUT)
}

pub(super) fn read_with_timeout(
    requested_account_digest: Option<&str>,
    now: SystemTime,
    timeout: Duration,
) -> Result<NormalizedSnapshot, SensorError> {
    let started = Instant::now();
    let executable = qualify_program("codex")?;
    let version_output = SystemCommandRunner.run(
        &executable,
        &["--version"],
        command_timeout(VERSION_TIMEOUT),
        OUTPUT_LIMIT,
    )?;
    if !version_output.success {
        return Err(SensorError::Failed);
    }
    let version = parse_version(&version_output.stdout)?;
    verify_executable_identity(&executable)?;
    let remaining = timeout
        .checked_sub(started.elapsed())
        .ok_or(SensorError::Timeout)?;
    let (account, limits) = exchange_with_timeout(&executable, remaining)?;
    verify_executable_identity(&executable)?;
    normalize(
        &account,
        &limits,
        &version,
        requested_account_digest,
        unix_seconds(now)?,
    )
}

/// One subscription-authenticated, non-inference reader owned by the monitor worker.
/// Reuse avoids paying CLI startup and shutdown costs for every five-second observation.
pub(crate) struct MonitorSensor {
    connection: Option<MonitorConnection>,
}

struct MonitorConnection {
    executable: super::QualifiedExecutable,
    version: String,
    child: Child,
    stdin: ChildStdin,
    responses: Receiver<Result<Value, SensorError>>,
    opened: Instant,
    next_id: u64,
}

impl Drop for MonitorConnection {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl MonitorSensor {
    pub fn new() -> Self {
        Self { connection: None }
    }

    pub(crate) fn fresh() -> Result<NormalizedSnapshot, SensorError> {
        read_with_timeout(None, SystemTime::now(), Duration::from_secs(5))
    }

    pub fn read(&mut self) -> Result<NormalizedSnapshot, SensorError> {
        if self
            .connection
            .as_ref()
            .is_some_and(|c| c.opened.elapsed() >= Duration::from_mins(4))
        {
            self.connection = None;
        }
        let started = Instant::now();
        let result = self.read_inner(started, Duration::from_secs(5));
        if result.is_err() {
            self.connection = None;
        }
        result
    }

    fn ensure_connection(
        &mut self,
        started: Instant,
        timeout: Duration,
        output_limit: usize,
    ) -> Result<(), SensorError> {
        if self.connection.is_none() {
            let executable = qualify_program("codex")?;
            let output = SystemCommandRunner.run(
                &executable,
                &["--version"],
                timeout.saturating_sub(started.elapsed()),
                OUTPUT_LIMIT,
            )?;
            if !output.success {
                return Err(SensorError::Failed);
            }
            let version = parse_version(&output.stdout)?;
            let mut child = app_server_command(&executable)
                .spawn()
                .map_err(|_| SensorError::Failed)?;
            let stdin = child.stdin.take().ok_or(SensorError::Failed)?;
            let stdout = child.stdout.take().ok_or(SensorError::Failed)?;
            let stderr = child.stderr.take().ok_or(SensorError::Failed)?;
            let responses = spawn_jsonl_reader(stdout, output_limit);
            // This connection is retired before its bounded lifetime output budget is exhausted.
            let _stderr = super::spawn_bounded_reader(stderr, OUTPUT_LIMIT);
            self.connection = Some(MonitorConnection {
                executable,
                version,
                child,
                stdin,
                responses,
                opened: Instant::now(),
                next_id: 1,
            });
            let connection = self.connection.as_mut().ok_or(SensorError::Failed)?;
            monitor_request(
                connection,
                "initialize",
                &serde_json::json!({"clientInfo":{"name":"aigent-hive-usage-monitor","version":env!("CARGO_PKG_VERSION")}}),
                started,
                timeout,
            )?;
            send(
                &mut connection.stdin,
                &serde_json::json!({"method":"initialized","params":{}}),
            )?;
        }
        Ok(())
    }

    /// Metadata-only discovery. No thread is loaded, resumed, or sent a model request.
    pub(crate) fn desktop_threads(&mut self) -> Result<Vec<MonitorThread>, SensorError> {
        if self
            .connection
            .as_ref()
            .is_some_and(|c| c.opened.elapsed() >= Duration::from_secs(15))
        {
            self.connection = None;
        }
        let result = self.desktop_thread_ids_inner();
        if result.is_err() {
            self.connection = None;
        }
        result
    }

    fn desktop_thread_ids_inner(&mut self) -> Result<Vec<MonitorThread>, SensorError> {
        let started = Instant::now();
        let timeout = Duration::from_secs(5);
        self.ensure_connection(started, timeout, 32 * OUTPUT_LIMIT)?;
        let connection = self.connection.as_mut().ok_or(SensorError::Failed)?;
        verify_executable_identity(&connection.executable)?;
        let mut ids = std::collections::BTreeMap::new();
        for archived in [false, true] {
            let mut cursor = Value::Null;
            let mut cursors = std::collections::HashSet::new();
            loop {
                let response = monitor_request(
                    connection,
                    "thread/list",
                    &serde_json::json!({
                        "limit":100,"sortKey":"updated_at","useStateDbOnly":true,"archived":archived,
                        "sourceKinds":["cli","vscode","exec","appServer","subAgent","subAgentReview","subAgentCompact","subAgentThreadSpawn","subAgentOther","unknown"],
                        "cursor":cursor
                    }),
                    started,
                    timeout,
                )?;
                let page = response
                    .get("data")
                    .and_then(Value::as_array)
                    .ok_or(SensorError::Malformed)?;
                if page.len() > 100 {
                    return Err(SensorError::OutputTooLarge);
                }
                for thread in page {
                    let id = thread
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or(SensorError::Malformed)?;
                    if id.len() != 36
                        || !id.bytes().enumerate().all(|(i, b)| {
                            if [8, 13, 18, 23].contains(&i) {
                                b == b'-'
                            } else {
                                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
                            }
                        })
                    {
                        return Err(SensorError::Malformed);
                    }
                    let cwd = thread
                        .get("cwd")
                        .and_then(Value::as_str)
                        .filter(|path| path.len() <= 32768 && !path.chars().any(char::is_control))
                        .map(std::path::PathBuf::from)
                        .filter(|path| path.is_absolute());
                    let parent_id = thread
                        .get("parentThreadId")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            thread
                                .pointer("/source/subAgent/thread_spawn/parent_thread_id")
                                .and_then(Value::as_str)
                        })
                        .filter(|value| value.len() == 36)
                        .map(str::to_owned);
                    let thread_source = thread
                        .get("threadSource")
                        .and_then(Value::as_str)
                        .filter(|source| source.len() <= 64)
                        .map(str::to_owned);
                    ids.insert(
                        id.to_owned(),
                        MonitorThread {
                            id: id.to_owned(),
                            cwd,
                            parent_id,
                            thread_source,
                        },
                    );
                    if ids.len() > 4096 {
                        return Err(SensorError::OutputTooLarge);
                    }
                }
                cursor = response.get("nextCursor").cloned().unwrap_or(Value::Null);
                if cursor.is_null() {
                    break;
                }
                let text = cursor
                    .as_str()
                    .filter(|s| s.len() <= 4096)
                    .ok_or(SensorError::Malformed)?;
                if !cursors.insert(text.to_owned()) {
                    return Err(SensorError::Malformed);
                }
            }
        }
        verify_executable_identity(&connection.executable)?;
        Ok(ids.into_values().collect())
    }

    fn read_inner(
        &mut self,
        started: Instant,
        timeout: Duration,
    ) -> Result<NormalizedSnapshot, SensorError> {
        self.ensure_connection(started, timeout, OUTPUT_LIMIT)?;
        let connection = self.connection.as_mut().ok_or(SensorError::Failed)?;
        verify_executable_identity(&connection.executable)?;
        let account = monitor_request(
            connection,
            "account/read",
            &serde_json::json!({"refreshToken":false}),
            started,
            timeout,
        )?;
        let limits = monitor_request(
            connection,
            "account/rateLimits/read",
            &Value::Null,
            started,
            timeout,
        )?;
        verify_executable_identity(&connection.executable)?;
        normalize(
            &account,
            &limits,
            &connection.version,
            None,
            unix_seconds(SystemTime::now())?,
        )
    }
}

fn monitor_request(
    connection: &mut MonitorConnection,
    method: &str,
    params: &Value,
    started: Instant,
    timeout: Duration,
) -> Result<Value, SensorError> {
    let id = connection.next_id;
    connection.next_id += 1;
    send(
        &mut connection.stdin,
        &serde_json::json!({"method":method,"id":id,"params":params}),
    )?;
    await_response(&connection.responses, id, started, timeout)
}

fn app_server_command(executable: &super::QualifiedExecutable) -> Command {
    let mut command = Command::new(&executable.path);
    command
        .args(["app-server", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn exchange_with_timeout(
    executable: &super::QualifiedExecutable,
    timeout: Duration,
) -> Result<(Value, Value), SensorError> {
    let mut child = app_server_command(executable).spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            SensorError::Unavailable
        } else {
            SensorError::Failed
        }
    })?;
    let mut stdin = child.stdin.take().ok_or(SensorError::Failed)?;
    let stdout = child.stdout.take().ok_or(SensorError::Failed)?;
    let stderr = child.stderr.take().ok_or(SensorError::Failed)?;
    let responses = spawn_jsonl_reader(stdout, OUTPUT_LIMIT);
    let stderr_reader = super::spawn_bounded_reader(stderr, OUTPUT_LIMIT);
    let started = Instant::now();
    let timeout = command_timeout(timeout);
    let result = (|| {
        send(
            &mut stdin,
            &serde_json::json!({
                "method": "initialize",
                "id": 1,
                "params": {
                    "clientInfo": {
                        "name": "aigent-hive",
                        "title": "Aigent Hive",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }
            }),
        )?;
        let _initialize = await_response(&responses, 1, started, timeout)?;
        send(
            &mut stdin,
            &serde_json::json!({"method": "initialized", "params": {}}),
        )?;
        send(
            &mut stdin,
            &serde_json::json!({
                "method": "account/read",
                "id": 2,
                "params": {"refreshToken": false},
            }),
        )?;
        let account = await_response(&responses, 2, started, timeout)?;
        send(
            &mut stdin,
            &serde_json::json!({
                "method": "account/rateLimits/read",
                "id": 3,
                "params": null,
            }),
        )?;
        let limits = await_response(&responses, 3, started, timeout)?;
        Ok((account, limits))
    })();
    drop(stdin);
    let finish_result = finish_child(&mut child, started, timeout);
    let stderr_result = super::receive_output(&stderr_reader, started, timeout);
    finish_result?;
    let _stderr = stderr_result?;
    result
}

fn send(stdin: &mut ChildStdin, value: &Value) -> Result<(), SensorError> {
    serde_json::to_writer(&mut *stdin, value).map_err(|_| SensorError::Failed)?;
    stdin.write_all(b"\n").map_err(|_| SensorError::Failed)?;
    stdin.flush().map_err(|_| SensorError::Failed)
}

fn finish_child(child: &mut Child, started: Instant, timeout: Duration) -> Result<(), SensorError> {
    let graceful_deadline = Duration::from_secs(2);
    let wait_started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(SensorError::Failed),
            Ok(None)
                if wait_started.elapsed() < graceful_deadline && started.elapsed() < timeout =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SensorError::Timeout);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SensorError::Failed);
            }
        }
    }
}

fn spawn_jsonl_reader(
    stdout: impl Read + Send + 'static,
    output_limit: usize,
) -> Receiver<Result<Value, SensorError>> {
    let (sender, receiver) = mpsc::sync_channel(16);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut total = 0_usize;
        loop {
            let line = match read_bounded_line(&mut reader, &mut total, output_limit) {
                Ok(Some(line)) => line,
                Ok(None) => {
                    let _ = sender.send(Err(SensorError::Failed));
                    return;
                }
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };
            let value = parse_strict_native_json(&line);
            let failed = value.is_err();
            if sender.send(value).is_err() || failed {
                return;
            }
        }
    });
    receiver
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    total: &mut usize,
    output_limit: usize,
) -> Result<Option<Vec<u8>>, SensorError> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|_| SensorError::Failed)?;
        if available.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Ok(Some(line))
            };
        }
        let consumed = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |index| index + 1);
        *total = total
            .checked_add(consumed)
            .ok_or(SensorError::OutputTooLarge)?;
        if *total > output_limit || line.len().saturating_add(consumed) > output_limit {
            return Err(SensorError::OutputTooLarge);
        }
        line.extend_from_slice(&available[..consumed]);
        reader.consume(consumed);
        if line.last() == Some(&b'\n') {
            return Ok(Some(line));
        }
    }
}

fn await_response(
    receiver: &Receiver<Result<Value, SensorError>>,
    request_id: u64,
    started: Instant,
    timeout: Duration,
) -> Result<Value, SensorError> {
    loop {
        let remaining = timeout
            .checked_sub(started.elapsed())
            .ok_or(SensorError::Timeout)?;
        let message = receiver
            .recv_timeout(remaining)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => SensorError::Timeout,
                mpsc::RecvTimeoutError::Disconnected => SensorError::Failed,
            })??;
        let object = message.as_object().ok_or(SensorError::Malformed)?;
        let Some(response_id) = object.get("id") else {
            continue;
        };
        if response_id.as_u64() != Some(request_id) {
            return Err(SensorError::WrongSession);
        }
        if object.contains_key("error") && object.contains_key("result") {
            return Err(SensorError::AmbiguousData);
        }
        if object.contains_key("error") {
            return Err(SensorError::Failed);
        }
        return object.get("result").cloned().ok_or(SensorError::Malformed);
    }
}

fn parse_version(stdout: &[u8]) -> Result<String, SensorError> {
    let raw = std::str::from_utf8(stdout)
        .map_err(|_| SensorError::UnsupportedVersion)?
        .trim();
    let version = raw
        .strip_prefix("codex-cli ")
        .ok_or(SensorError::UnsupportedVersion)?;
    let mut parts = version.split('.');
    let parsed = (
        parse_version_part(parts.next())?,
        parse_version_part(parts.next())?,
        parse_version_part(parts.next())?,
    );
    if parts.next().is_some() || parsed < MINIMUM_VERSION {
        return Err(SensorError::UnsupportedVersion);
    }
    Ok(version.to_owned())
}

fn parse_version_part(value: Option<&str>) -> Result<u64, SensorError> {
    let value = value.ok_or(SensorError::UnsupportedVersion)?;
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(SensorError::UnsupportedVersion);
    }
    value.parse().map_err(|_| SensorError::UnsupportedVersion)
}

fn normalize(
    account_response: &Value,
    response: &Value,
    version: &str,
    requested_account_digest: Option<&str>,
    now: u64,
) -> Result<NormalizedSnapshot, SensorError> {
    let account = account_response
        .get("account")
        .and_then(Value::as_object)
        .ok_or(SensorError::MissingIdentity)?;
    match account.get("type").and_then(Value::as_str) {
        Some("chatgpt") => {}
        // API-key, Amazon Bedrock and Google Cloud Vertex logins have no subscription limit:
        // nothing to measure (OV170-165 `basis`; `Account` in the codex-cli 0.178.0 schema).
        Some("apiKey" | "amazonBedrock" | "gcp") => return Err(SensorError::NotApplicable),
        _ => return Err(SensorError::WrongProvider),
    }
    let email = account
        .get("email")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or(SensorError::MissingIdentity)?;
    let plan = account
        .get("planType")
        .and_then(Value::as_str)
        .filter(|value| SUPPORTED_PLANS.contains(value))
        .ok_or(SensorError::Unsupported)?;
    let account_digest = sha256_digest(email.trim().as_bytes());
    if requested_account_digest.is_some_and(|requested| requested != account_digest) {
        return Err(SensorError::AccountNotFound);
    }
    let legacy = response.get("rateLimits").filter(|value| !value.is_null());
    let selected_by_id = response
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .and_then(|limits| limits.get("codex"))
        .filter(|value| !value.is_null());
    let selected = selected_by_id.or(legacy).ok_or(SensorError::WrongWindows)?;
    let mut windows = normalize_limit_windows(selected, plan, now)?;
    if selected_by_id.is_some() {
        if let Some(legacy) = legacy {
            if normalize_limit_windows(legacy, plan, now)? != windows {
                return Err(SensorError::AmbiguousData);
            }
        }
    }
    let recovery = apply_recovery_signals(response, selected, &mut windows)?;
    let model_windows = normalize_model_windows(response, plan, now)?;
    Ok(NormalizedSnapshot {
        sensor_id: SENSOR_ID.to_owned(),
        sensor_version: version.to_owned(),
        provider: "codex".to_owned(),
        account_digest,
        measured_at: now,
        expires_at: now.saturating_add(60),
        source_confidence: "local".to_owned(),
        windows,
        recovery,
        model_windows,
        model_windows_read: true,
    })
}

/// Apply Codex's official recovery signals (schema `GetAccountRateLimitsResponse.ordinaryUsageAllowed`
/// and `RateLimitSnapshot.rateLimitReachedType`, openai/codex `app-server-protocol`, read
/// 2026-12-16). The schema states that a null `ordinaryUsageAllowed` means unavailable and that
/// clients must not infer recovery from percentages or reset times.
///
/// - Field absent (older app-server): no signal; recovery stays inferred (`recovery_source: inferred`).
/// - `null`: every window is `unknown`; recovery is never detected.
/// - `false`, any `rateLimitReachedType`, or `spendControlReached` true: the account is blocked. Windows already at 0% are the
///   blocked ones; when none is at 0%, every window is treated as blocked and reported at 0%.
/// - `true` with blocking evidence (a reached type or a window at 0%): contradiction, the
///   blocking side wins and the contradiction is recorded.
fn apply_recovery_signals(
    response: &Value,
    selected: &Value,
    windows: &mut [NormalizedWindow],
) -> Result<Option<RecoveryReport>, SensorError> {
    let ordinary = match response.get("ordinaryUsageAllowed") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Bool(value)) => Some(Some(*value)),
        Some(_) => return Err(SensorError::Malformed),
    };
    let reached_type = match selected.get("rateLimitReachedType") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        Some(_) => return Err(SensorError::Malformed),
    };
    let spend_reached = spend_control_reached(selected.get("spendControlReached"))?;
    let exhausted = windows.iter().any(|window| window.remaining_percent <= 0.0);
    let blocked = ordinary == Some(Some(false)) || reached_type.is_some() || spend_reached;
    let mut blocked_windows = Vec::new();
    if blocked || (ordinary == Some(Some(true)) && exhausted) {
        for window in windows.iter_mut() {
            if !exhausted || window.remaining_percent <= 0.0 {
                window.remaining_percent = 0.0;
                blocked_windows.push(window.name);
            }
        }
    }
    let Some(ordinary) = ordinary else {
        // Older protocol without the account signal: keep inference, but a reached limit
        // still blocks (applied above).
        return Ok(None);
    };
    for window in windows.iter_mut() {
        window.recovery_signal = Some(match ordinary {
            None => RecoverySignal::Unknown,
            Some(_) if blocked_windows.contains(&window.name) => RecoverySignal::Blocked,
            Some(_) => RecoverySignal::Allowed,
        });
    }
    let contradiction = match ordinary {
        Some(true) if reached_type.is_some() => Some("allowed-but-limit-reached"),
        Some(true) if spend_reached => Some("allowed-but-spend-control-reached"),
        Some(true) if exhausted => Some("allowed-but-exhausted"),
        Some(false) if !exhausted => Some("blocked-with-remaining-quota"),
        _ => None,
    };
    Ok(Some(RecoveryReport {
        ordinary_usage_allowed: ordinary,
        rate_limit_reached_type: reached_type,
        spend_control_reached: spend_reached,
        blocked_windows,
        contradiction,
    }))
}

fn normalize_limit_windows(
    selected: &Value,
    plan: &str,
    now: u64,
) -> Result<Vec<NormalizedWindow>, SensorError> {
    let selected = selected.as_object().ok_or(SensorError::Malformed)?;
    if selected.get("limitId").and_then(Value::as_str) != Some("codex") {
        return Err(SensorError::WrongProvider);
    }
    if selected.get("planType").and_then(Value::as_str) != Some(plan) {
        return Err(SensorError::AmbiguousData);
    }
    let windows = normalize_bucket_windows(selected, now)?;
    if windows.is_empty() {
        // An uncapped spend limit and no other limit: there is nothing to measure, as for a
        // relay's `not_applicable` answer. That is not a window-shape error.
        let uncapped = selected
            .get("individualLimit")
            .and_then(|limit| limit.get("limit"))
            .and_then(Value::as_str)
            == Some("unlimited");
        return Err(if uncapped {
            SensorError::NotApplicable
        } else {
            SensorError::WrongWindows
        });
    }
    Ok(windows)
}

/// The 5-hour, weekly, unknown-cadence and spend-limit windows of one Codex `RateLimitSnapshot`,
/// in that order. Shared by the account limit (`codex`) and the per-model limits.
fn normalize_bucket_windows(
    selected: &serde_json::Map<String, Value>,
    now: u64,
) -> Result<Vec<NormalizedWindow>, SensorError> {
    let mut session = None;
    let mut weekly = None;
    let mut unknown_cadence = Vec::new();
    for name in ["primary", "secondary"] {
        let Some(value) = selected.get(name).filter(|value| !value.is_null()) else {
            continue;
        };
        let window = normalize_window(value, name, now)?;
        match window.name {
            "session" if session.is_none() => session = Some(window),
            "weekly" if weekly.is_none() => weekly = Some(window),
            "provider" => unknown_cadence.push(window),
            _ => return Err(SensorError::WrongWindows),
        }
    }
    let spend = normalize_spend_limit(
        selected.get("individualLimit"),
        spend_control_reached(selected.get("spendControlReached"))?,
        now,
    )?;
    Ok(session
        .into_iter()
        .chain(weekly)
        .chain(unknown_cadence)
        .chain(spend)
        .collect())
}

/// Most per-model buckets one response may carry. More is treated as an oversized answer.
const MAX_MODEL_BUCKETS: usize = 32;
/// Longest bucket key, `limitName` or `normalModelSlug` kept verbatim.
const MAX_MODEL_TEXT: usize = 128;

/// Per-model limits (OV170-178): every `rateLimitsByLimitId` bucket other than `codex`
/// (schema `GetAccountRateLimitsResponse.rateLimitsByLimitId`, "multi-bucket view keyed by
/// metered `limit_id`"; `RateLimitSnapshot.limitName` and `normalModelSlug`, "normal model whose
/// display name and reasoning options describe this quota alias", codex-cli 0.178.0
/// `codex app-server generate-json-schema`, 2026-12-17).
///
/// - No map, or only `codex`: no per-model limit, the reading is unchanged.
/// - Each bucket is normalized like the account limit and recorded in key order. It never
///   joins the account windows, the guard decision or the evidence digest; consumers that
///   choose a model (OV170-168) read it from here.
/// - A bucket Hive cannot read is still recorded, with its reason and no windows, so that limit
///   is unknown rather than plenty (design decision 26). It does not fail the account reading.
/// - `rateLimitReachedType` or `spendControlReached` true reports that bucket's windows at 0%.
/// - A key that is not short single-line text, or more than [`MAX_MODEL_BUCKETS`] buckets, fails
///   the whole reading (`Malformed`, `OutputTooLarge`): such an answer cannot be shown safely.
fn normalize_model_windows(
    response: &Value,
    plan: &str,
    now: u64,
) -> Result<Vec<ModelWindow>, SensorError> {
    let Some(buckets) = response
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
    else {
        return Ok(Vec::new());
    };
    let mut models = Vec::new();
    for (key, bucket) in buckets {
        if key == "codex" || bucket.is_null() {
            continue;
        }
        if models.len() == MAX_MODEL_BUCKETS {
            return Err(SensorError::OutputTooLarge);
        }
        if !model_text_is_plain(key) {
            return Err(SensorError::Malformed);
        }
        models.push(normalize_model_bucket(key, bucket, plan, now));
    }
    Ok(models)
}

fn normalize_model_bucket(key: &str, bucket: &Value, plan: &str, now: u64) -> ModelWindow {
    let mut model = ModelWindow {
        limit_id: key.to_owned(),
        limit_name: None,
        model: None,
        windows: Vec::new(),
        rate_limit_reached_type: None,
        spend_control_reached: false,
        unreadable: None,
    };
    let Some(object) = bucket.as_object() else {
        model.unreadable = Some("malformed");
        return model;
    };
    let text = |field: &str| match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if model_text_is_plain(value) => Ok(Some(value.clone())),
        Some(_) => Err("malformed"),
    };
    let read = (|| {
        if text("limitId")?.is_some_and(|id| id != key) {
            return Err("limit-id-mismatch");
        }
        match object.get("planType") {
            None | Some(Value::Null) => {}
            Some(Value::String(value)) if value == plan => {}
            Some(_) => return Err("plan-mismatch"),
        }
        let limit_name = text("limitName")?;
        let slug = text("normalModelSlug")?;
        let reached_type = match object.get("rateLimitReachedType") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if model_text_is_plain(value) => Some(value.clone()),
            Some(_) => return Err("malformed"),
        };
        let spend_reached =
            spend_control_reached(object.get("spendControlReached")).map_err(|_| "malformed")?;
        let mut windows = normalize_bucket_windows(object, now).map_err(|error| match error {
            SensorError::Stale => "stale",
            SensorError::WrongWindows => "wrong-windows",
            _ => "malformed",
        })?;
        if windows.is_empty() {
            return Err("no-windows");
        }
        if reached_type.is_some() || spend_reached {
            for window in &mut windows {
                window.remaining_percent = 0.0;
            }
        }
        Ok((limit_name, slug, windows, reached_type, spend_reached))
    })();
    match read {
        Ok((limit_name, slug, windows, reached_type, spend_reached)) => {
            model.limit_name = limit_name;
            model.model = slug;
            model.windows = windows;
            model.rate_limit_reached_type = reached_type;
            model.spend_control_reached = spend_reached;
        }
        Err(reason) => model.unreadable = Some(reason),
    }
    model
}

/// A short single-line provider string kept verbatim in the detection result.
fn model_text_is_plain(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= MAX_MODEL_TEXT
        && !value.chars().any(char::is_control)
}

/// Quota pool of the Codex spend-limit window (gateway and workspace accounts).
pub(crate) const SPEND_LIMIT_POOL: &str = "spend-limit";

/// Codex `RateLimitSnapshot.individualLimit` (schema `SpendControlLimitSnapshot`, codex-cli 0.178.0
/// `codex app-server generate-json-schema`, generated 2026-12-16).
///
/// - null or absent: no spend limit, no window.
/// - `limit` `"unlimited"`: the schema says `remainingPercent` is 100 for compatibility and must be
///   ignored, so no ratio window is produced, unless `spendControlReached` is true.
/// - Any other `limit` must be a non-negative decimal amount. The window is a provider-defined
///   window in its own quota pool, so it never conflicts with the 5-hour or weekly windows.
///   `remainingPercent` below 0 is an overrun (0% left); above 100 is malformed.
/// - `reached` (`spendControlReached` true) is a stop signal: the window is reported at 0%, its
///   reset time stays the resume target.
fn normalize_spend_limit(
    value: Option<&Value>,
    reached: bool,
    now: u64,
) -> Result<Option<NormalizedWindow>, SensorError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let object = value.as_object().ok_or(SensorError::Malformed)?;
    let limit = object
        .get("limit")
        .and_then(Value::as_str)
        .ok_or(SensorError::Malformed)?;
    let used = object
        .get("used")
        .and_then(Value::as_str)
        .ok_or(SensorError::Malformed)?;
    if !is_decimal_amount(used) {
        return Err(SensorError::Malformed);
    }
    match object.get("unit") {
        None | Some(Value::Null) => {}
        Some(Value::String(unit)) if matches!(unit.as_str(), "credit" | "usd") => {}
        Some(_) => return Err(SensorError::Malformed),
    }
    let remaining = object
        .get("remainingPercent")
        .and_then(Value::as_i64)
        .ok_or(SensorError::Malformed)?;
    let resets_at = object
        .get("resetsAt")
        .and_then(Value::as_u64)
        .ok_or(SensorError::Malformed)?;
    let unlimited = limit == "unlimited";
    if unlimited && !reached {
        return Ok(None);
    }
    if !unlimited && (!is_decimal_amount(limit) || remaining > 100) {
        return Err(SensorError::Malformed);
    }
    if resets_at <= now {
        return Err(SensorError::Stale);
    }
    let remaining_percent = if reached {
        0.0
    } else {
        // `remaining` is in 0..=100 here, exact in f64.
        f64::from(u8::try_from(remaining.max(0)).map_err(|_| SensorError::Malformed)?)
    };
    Ok(Some(NormalizedWindow {
        name: "provider",
        quota_pool: Some(SPEND_LIMIT_POOL),
        window_minutes: None,
        remaining_percent,
        resets_at,
        recovery_signal: None,
    }))
}

/// A plain non-negative decimal such as `25`, `25.00` or `0.5`.
fn is_decimal_amount(value: &str) -> bool {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    !whole.is_empty()
        && whole.bytes().all(|byte| byte.is_ascii_digit())
        && fraction.bytes().all(|byte| byte.is_ascii_digit())
        && (!value.contains('.') || !fraction.is_empty())
}

/// Codex `RateLimitSnapshot.spendControlReached`. The schema says null is unavailable, not a
/// recovery, so only `true` is a signal; `true` is a stop signal.
fn spend_control_reached(value: Option<&Value>) -> Result<bool, SensorError> {
    match value {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(SensorError::Malformed),
    }
}

/// Quota pools of Codex windows whose cadence Hive does not know (OV170-177), one per slot so
/// two such windows never collide with each other or with the 5-hour and weekly windows.
pub(crate) const UNKNOWN_CADENCE_POOLS: [(&str, &str); 2] = [
    ("primary", "unknown-cadence-primary"),
    ("secondary", "unknown-cadence-secondary"),
];

/// `resets_at` of a window whose `resetsAt` is null ([`UNKNOWN_RESET_UNIX_SECONDS`]).
pub(crate) const UNKNOWN_RESET_AT: u64 = UNKNOWN_RESET_UNIX_SECONDS.unsigned_abs();

/// Codex `RateLimitWindow` (`usedPercent` required; `windowDurationMins` and `resetsAt` int64 or
/// null, codex-cli 0.178.0 `codex app-server generate-json-schema`, 2026-12-17).
///
/// - 300 minutes is the 5-hour window; 10,080 and 43,200 (Codex 0.167's 30-day window) fill
///   the weekly slot. The real duration stays in `window_minutes`.
/// - A null, absent or other duration is kept as an unknown-cadence window (OV170-177): name
///   `provider` in the slot's own quota pool, no `window_minutes`, so no pace is computed. Its
///   remaining quota, reset time, the floor and the official recovery signals still apply.
/// - A null or absent `resetsAt` is [`UNKNOWN_RESET_AT`]: shown as "reset time unknown", never
///   stale, and recovered only through an official signal. A passed reset time is `Stale`.
fn normalize_window(value: &Value, slot: &str, now: u64) -> Result<NormalizedWindow, SensorError> {
    let object = value.as_object().ok_or(SensorError::Malformed)?;
    // Codex can report more than 100% used once a limit is overrun. That is exhaustion
    // (0% left), not a malformed reading: treating it as malformed would drop the
    // measurement and let work continue at the moment the limit was passed.
    let used = object
        .get("usedPercent")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .ok_or(SensorError::Malformed)?
        .min(100.0);
    let minutes = match object.get("windowDurationMins") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
                .ok_or(SensorError::WrongWindows)?,
        ),
    };
    let (name, quota_pool, window_minutes) = match minutes {
        Some(300) => ("session", None, minutes),
        Some(10_080 | 43_200) => ("weekly", None, minutes),
        _ => {
            let pool = UNKNOWN_CADENCE_POOLS
                .iter()
                .find(|(name, _)| *name == slot)
                .map(|(_, pool)| *pool)
                .ok_or(SensorError::WrongWindows)?;
            ("provider", Some(pool), None)
        }
    };
    let resets_at = match object.get("resetsAt") {
        None | Some(Value::Null) => UNKNOWN_RESET_AT,
        Some(value) => match value.as_u64() {
            // At or past the unknown-reset marker is no real reset time.
            Some(value) if value >= UNKNOWN_RESET_AT => return Err(SensorError::Malformed),
            Some(value) if value > now => value,
            _ => return Err(SensorError::Stale),
        },
    };
    Ok(NormalizedWindow {
        name,
        quota_pool,
        window_minutes,
        remaining_percent: 100.0 - used,
        resets_at,
        recovery_signal: None,
    })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::finish_child;
    use super::{await_response, normalize, parse_version, read_bounded_line};
    use crate::usage::{parse_strict_native_json, SensorError};
    use hive_core::sha256_digest;
    use hive_core::usage_guard::RecoverySignal;
    use serde_json::json;
    use std::io::Cursor;
    #[cfg(unix)]
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn supports_the_qualified_codex_version_floor() {
        assert_eq!(
            parse_version(b"codex-cli 0.145.0\n").expect("floor is supported"),
            "0.145.0"
        );
        assert_eq!(
            parse_version(b"codex-cli 0.144.5"),
            Err(SensorError::UnsupportedVersion)
        );
        assert_eq!(
            parse_version(b"codex-cli 0.145.0-dev"),
            Err(SensorError::UnsupportedVersion)
        );
    }

    #[test]
    fn native_limit_id_and_duration_are_normalized_without_raw_identity() {
        let rate_limit = json!({
            "limitId": "codex",
            "planType": "pro",
            "primary": {
                "usedPercent": 21.5,
                "windowDurationMins": 10080,
                "resetsAt": 2_000,
            },
            "secondary": null,
        });
        let snapshot = normalize(
            &json!({
                "account": {
                    "type": "chatgpt",
                    "email": "private@example.invalid",
                    "planType": "pro",
                },
                "requiresOpenaiAuth": true,
            }),
            &json!({
                "rateLimits": rate_limit,
                "rateLimitsByLimitId": {"codex": rate_limit},
            }),
            "0.145.0",
            None,
            1_000,
        )
        .expect("native payload should normalize");

        assert_eq!(snapshot.sensor_id, "codex-app-server");
        assert_eq!(
            snapshot.account_digest,
            sha256_digest(b"private@example.invalid")
        );
        assert_eq!(snapshot.windows[0].name, "weekly");
        assert!((snapshot.windows[0].remaining_percent - 78.5).abs() < f64::EPSILON);
    }

    /// A Pro account response with a 5-hour and a weekly window. `ordinary` is the raw
    /// `ordinaryUsageAllowed` value (`None` leaves the field out, as older app-servers do).
    fn signal_response(
        session_used: f64,
        weekly_used: f64,
        ordinary: Option<serde_json::Value>,
        reached: &serde_json::Value,
    ) -> serde_json::Value {
        let limit = json!({
            "limitId": "codex", "planType": "pro",
            "primary": {"usedPercent": session_used, "windowDurationMins": 300, "resetsAt": 2_000},
            "secondary": {"usedPercent": weekly_used, "windowDurationMins": 10_080, "resetsAt": 9_000},
            "rateLimitReachedType": reached.clone(),
        });
        let mut response = json!({"rateLimits": limit, "rateLimitsByLimitId": {"codex": limit}});
        if let Some(ordinary) = ordinary {
            response["ordinaryUsageAllowed"] = ordinary;
        }
        response
    }

    fn signal_account() -> serde_json::Value {
        json!({"account": {"type": "chatgpt", "email": "private@example.invalid", "planType": "pro"}})
    }

    // Plan test 40: usedPercent over 100 is exhaustion, never Malformed.
    /// OV170-165 test 80: accounts without a subscription limit are "nothing to measure",
    /// distinct from a wrong provider (`Account` in the codex-cli 0.178.0 schema).
    #[test]
    fn subscription_less_accounts_have_nothing_to_measure() {
        let response = signal_response(10.0, 20.0, None, &json!(null));
        for kind in ["apiKey", "amazonBedrock", "gcp"] {
            assert_eq!(
                normalize(
                    &json!({"account": {"type": kind}}),
                    &response,
                    "0.178.0",
                    None,
                    1_000
                )
                .unwrap_err(),
                SensorError::NotApplicable,
                "{kind}"
            );
        }
        assert_eq!(
            normalize(
                &json!({"account": {"type": "other"}}),
                &response,
                "0.178.0",
                None,
                1_000
            )
            .unwrap_err(),
            SensorError::WrongProvider
        );
    }

    #[test]
    fn used_percent_over_one_hundred_is_exhaustion_not_malformed() {
        let snapshot = normalize(
            &signal_account(),
            &signal_response(104.0, 20.0, None, &json!(null)),
            "0.145.0",
            None,
            1_000,
        )
        .expect("an overrun limit is a measurement, not a malformed payload");
        assert_eq!(snapshot.windows[0].name, "session");
        assert_eq!(
            snapshot.windows[0].remaining_percent.to_bits(),
            0.0_f64.to_bits()
        );
        assert!((snapshot.windows[1].remaining_percent - 80.0).abs() < f64::EPSILON);
        // Negative and non-numeric values stay malformed.
        for used in [json!(-1.0), json!("104")] {
            let mut response = signal_response(10.0, 20.0, None, &json!(null));
            response["rateLimits"]["primary"]["usedPercent"] = used.clone();
            response["rateLimitsByLimitId"]["codex"]["primary"]["usedPercent"] = used;
            assert_eq!(
                normalize(&signal_account(), &response, "0.145.0", None, 1_000).unwrap_err(),
                SensorError::Malformed
            );
        }
    }

    // Plan tests 41 and 64: ordinaryUsageAllowed true, false, null, and absent.
    #[test]
    fn ordinary_usage_allowed_sets_the_official_recovery_signal() {
        let read = |ordinary: Option<serde_json::Value>, session_used: f64| {
            normalize(
                &signal_account(),
                &signal_response(session_used, 20.0, ordinary, &json!(null)),
                "0.145.0",
                None,
                1_000,
            )
            .expect("signal payload normalizes")
        };
        let allowed = read(Some(json!(true)), 10.0);
        assert_eq!(allowed.recovery_source(), "official");
        assert!(allowed
            .windows
            .iter()
            .all(|window| window.recovery_signal == Some(RecoverySignal::Allowed)));
        assert_eq!(allowed.recovery.as_ref().unwrap().contradiction, None);

        // false with quota left on every window: every window is blocked at 0%.
        let blocked = read(Some(json!(false)), 10.0);
        assert!(blocked.windows.iter().all(|window| {
            window.recovery_signal == Some(RecoverySignal::Blocked)
                && window.remaining_percent == 0.0
        }));
        let report = blocked.recovery.as_ref().unwrap();
        assert_eq!(report.blocked_windows, ["session", "weekly"]);
        assert_eq!(report.contradiction, Some("blocked-with-remaining-quota"));

        // null: recovery unknown, percentages kept.
        let unknown = read(Some(json!(null)), 10.0);
        assert!(unknown
            .windows
            .iter()
            .all(|window| window.recovery_signal == Some(RecoverySignal::Unknown)));
        assert!((unknown.windows[0].remaining_percent - 90.0).abs() < f64::EPSILON);
        assert_eq!(
            unknown.recovery.as_ref().unwrap().ordinary_usage_allowed,
            None
        );

        // Absent (older protocol): no signal, recovery stays inferred.
        let legacy = read(None, 10.0);
        assert_eq!(legacy.recovery_source(), "inferred");
        assert!(legacy.recovery.is_none());
        assert!(legacy
            .windows
            .iter()
            .all(|window| window.recovery_signal.is_none()));

        // Contradiction: allowed but a window is exhausted. The blocking side wins.
        let contradiction = read(Some(json!(true)), 100.0);
        assert_eq!(
            contradiction.windows[0].recovery_signal,
            Some(RecoverySignal::Blocked)
        );
        assert_eq!(
            contradiction.windows[1].recovery_signal,
            Some(RecoverySignal::Allowed)
        );
        assert_eq!(
            contradiction.recovery.as_ref().unwrap().contradiction,
            Some("allowed-but-exhausted")
        );

        // Wrong type is malformed, not silently ignored.
        assert_eq!(
            normalize(
                &signal_account(),
                &signal_response(10.0, 20.0, Some(json!("yes")), &json!(null)),
                "0.145.0",
                None,
                1_000
            )
            .unwrap_err(),
            SensorError::Malformed
        );
    }

    // Plan test 42: rateLimitReachedType marks the blocked limit and keeps its reset time
    // as the resume target.
    #[test]
    fn rate_limit_reached_type_marks_the_blocked_window() {
        let read = |ordinary: Option<serde_json::Value>, weekly_used: f64, reached: &str| {
            normalize(
                &signal_account(),
                &signal_response(10.0, weekly_used, ordinary, &json!(reached)),
                "0.145.0",
                None,
                1_000,
            )
            .expect("reached payload normalizes")
        };
        // The weekly window is the exhausted one: only it is blocked; its reset is the target.
        let weekly = read(Some(json!(false)), 100.0, "rate_limit_reached");
        let report = weekly.recovery.as_ref().unwrap();
        assert_eq!(report.blocked_windows, ["weekly"]);
        assert_eq!(
            report.rate_limit_reached_type.as_deref(),
            Some("rate_limit_reached")
        );
        assert_eq!(
            weekly.windows[1].recovery_signal,
            Some(RecoverySignal::Blocked)
        );
        assert_eq!(weekly.windows[1].resets_at, 9_000);
        assert_eq!(
            weekly.windows[0].recovery_signal,
            Some(RecoverySignal::Allowed)
        );
        assert!((weekly.windows[0].remaining_percent - 90.0).abs() < f64::EPSILON);

        // Workspace credit depletion with quota left: every window blocked.
        let credits = read(
            Some(json!(false)),
            20.0,
            "workspace_member_credits_depleted",
        );
        assert!(credits
            .windows
            .iter()
            .all(|window| window.remaining_percent == 0.0));

        // Allowed but a limit reached: contradiction, blocking wins.
        let contradiction = read(Some(json!(true)), 20.0, "rate_limit_reached");
        assert!(contradiction
            .windows
            .iter()
            .all(|window| window.recovery_signal == Some(RecoverySignal::Blocked)));
        assert_eq!(
            contradiction.recovery.as_ref().unwrap().contradiction,
            Some("allowed-but-limit-reached")
        );

        // Older protocol with only a reached type still blocks, recovery stays inferred.
        let legacy = read(None, 20.0, "rate_limit_reached");
        assert!(legacy.recovery.is_none());
        assert!(legacy
            .windows
            .iter()
            .all(|window| window.remaining_percent == 0.0));
    }

    /// A gateway-style limit (schema `SpendControlLimitSnapshot`, codex-cli 0.178.0). `windows`
    /// adds the 5-hour and weekly windows; gateway accounts may report neither.
    fn spend_response(
        windows: bool,
        individual: &serde_json::Value,
        reached: &serde_json::Value,
        ordinary: Option<serde_json::Value>,
    ) -> serde_json::Value {
        let mut response = signal_response(10.0, 20.0, ordinary, &json!(null));
        for key in ["rateLimits", "/rateLimitsByLimitId/codex"] {
            let limit = if key == "rateLimits" {
                &mut response["rateLimits"]
            } else {
                response.pointer_mut(key).expect("codex limit")
            };
            if !windows {
                limit["primary"] = json!(null);
                limit["secondary"] = json!(null);
            }
            limit["individualLimit"] = individual.clone();
            limit["spendControlReached"] = reached.clone();
        }
        response
    }

    fn individual(limit: &str, remaining: i64) -> serde_json::Value {
        json!({"limit": limit, "used": "12.50", "remainingPercent": remaining,
            "resetsAt": 5_000, "unit": "usd"})
    }

    fn core_decision(
        snapshot: &crate::usage::NormalizedSnapshot,
    ) -> hive_core::usage_guard::UsageDecision {
        let policy = hive_core::usage_guard::UsagePolicy::new(
            snapshot.sensor_id.clone(),
            snapshot.sensor_version.clone(),
            snapshot.provider.clone(),
            snapshot.account_digest.clone(),
        );
        hive_core::usage_guard::evaluate_usage(&policy, &snapshot.core_snapshots(), &[], 1_000)
    }

    fn read_spend(
        response: &serde_json::Value,
    ) -> Result<crate::usage::NormalizedSnapshot, SensorError> {
        normalize(&signal_account(), response, "0.178.0", None, 1_000)
    }

    // Plan test 74 (1/4): a capped `individualLimit` becomes its own provider window.
    #[test]
    fn seventy_four_capped_spend_limit_is_its_own_window() {
        use hive_core::usage_guard::{UsageDecision, UsageWindow};
        // Next to the cadence windows.
        let capped = read_spend(&spend_response(
            true,
            &individual("50.00", 75),
            &json!(false),
            None,
        ))
        .expect("capped spend limit normalizes");
        assert_eq!(capped.windows.len(), 3);
        let spend = &capped.windows[2];
        assert_eq!(
            (spend.name, spend.quota_pool, spend.window_minutes),
            ("provider", Some(super::SPEND_LIMIT_POOL), None)
        );
        assert!((spend.remaining_percent - 75.0).abs() < f64::EPSILON);
        assert_eq!(spend.resets_at, 5_000);
        assert!(matches!(core_decision(&capped), UsageDecision::Allow(_)));

        // Gateway shape: only the spend limit. No WrongWindows; a low ratio blocks.
        let gateway = read_spend(&spend_response(
            false,
            &individual("50", 5),
            &json!(null),
            None,
        ))
        .expect("gateway spend-only shape normalizes");
        assert_eq!(gateway.windows.len(), 1);
        assert!(matches!(
            core_decision(&gateway),
            UsageDecision::Block(block) if block.window == UsageWindow::Provider
        ));
        // Overrun (negative remaining) is exhaustion.
        let overrun = read_spend(&spend_response(
            false,
            &individual("50", -3),
            &json!(null),
            None,
        ))
        .expect("overrun spend limit normalizes");
        assert_eq!(
            overrun.windows[0].remaining_percent.to_bits(),
            0.0_f64.to_bits()
        );
    }

    // Plan test 74 (2/4): `unlimited` ignores the compatibility ratio.
    #[test]
    fn seventy_four_unlimited_spend_limit_ignores_the_ratio() {
        let unlimited = read_spend(&spend_response(
            true,
            &individual("unlimited", 100),
            &json!(false),
            None,
        ))
        .expect("unlimited spend limit normalizes");
        assert_eq!(unlimited.windows.len(), 2);
        assert!(unlimited
            .windows
            .iter()
            .all(|window| window.quota_pool.is_none()));
        // Unlimited and nothing else: no measurement target, not a window-shape error.
        assert_eq!(
            read_spend(&spend_response(
                false,
                &individual("unlimited", 100),
                &json!(null),
                None
            ))
            .unwrap_err(),
            SensorError::NotApplicable
        );
    }

    // Plan test 74 (3/4): `spendControlReached` true is a stop signal, even with ratio left or an
    // uncapped limit.
    #[test]
    fn seventy_four_spend_control_reached_stops() {
        use hive_core::usage_guard::{UsageDecision, UsageWindow};
        for limit in [individual("50", 60), individual("unlimited", 100)] {
            let stopped = read_spend(&spend_response(
                true,
                &limit,
                &json!(true),
                Some(json!(true)),
            ))
            .expect("reached spend control normalizes");
            let spend = stopped.windows.last().expect("spend window");
            assert_eq!(spend.quota_pool, Some(super::SPEND_LIMIT_POOL));
            assert_eq!(spend.remaining_percent.to_bits(), 0.0_f64.to_bits());
            assert_eq!(spend.recovery_signal, Some(RecoverySignal::Blocked));
            assert_eq!(spend.resets_at, 5_000);
            let report = stopped.recovery.as_ref().expect("official report");
            assert!(report.spend_control_reached);
            assert_eq!(report.blocked_windows, ["provider"]);
            assert_eq!(
                report.contradiction,
                Some("allowed-but-spend-control-reached")
            );
            // The cadence windows keep their quota and stay allowed.
            assert!((stopped.windows[0].remaining_percent - 90.0).abs() < f64::EPSILON);
            assert!(matches!(
                core_decision(&stopped),
                UsageDecision::Block(block) if block.window == UsageWindow::Provider
            ));
        }
        // Reached without any individual limit: every window is blocked.
        let bare = read_spend(&spend_response(true, &json!(null), &json!(true), None))
            .expect("reached without a limit normalizes");
        assert!(bare
            .windows
            .iter()
            .all(|window| window.remaining_percent == 0.0));
    }

    // Plan test 74 (4/4): wrong spend-limit shapes fail closed.
    #[test]
    fn seventy_four_wrong_spend_limit_shapes_fail_closed() {
        for (limit, reached) in [
            (individual("fifty", 50), json!(null)),
            (individual("50", 101), json!(null)),
            (
                json!({"limit": "50", "remainingPercent": 50, "resetsAt": 5_000}),
                json!(null),
            ),
            (individual("50", 50), json!("yes")),
        ] {
            assert_eq!(
                read_spend(&spend_response(true, &limit, &reached, None)).unwrap_err(),
                SensorError::Malformed
            );
        }
        let mut stale = individual("50", 50);
        stale["resetsAt"] = json!(900);
        assert_eq!(
            read_spend(&spend_response(true, &stale, &json!(null), None)).unwrap_err(),
            SensorError::Stale
        );
    }

    #[test]
    fn a_thirty_day_window_fills_the_weekly_slot_and_other_shapes_fail_closed() {
        // Shape observed from codex-cli 0.167.2 on 2026-11-19: one 43,200-minute primary window.
        let account = json!({"account":{"type":"chatgpt","email":"private@example.invalid",
            "planType":"free"}});
        let limits = |primary: serde_json::Value, secondary: serde_json::Value| {
            let limit = json!({"limitId":"codex","limitName":null,"planType":"free",
                "primary":primary,"secondary":secondary,"credits":null,
                "individualLimit":null,"normalModelSlug":null,"rateLimitReachedType":null,
                "spendControlReached":null});
            json!({"rateLimits":limit,"rateLimitsByLimitId":{"codex":limit}})
        };
        let window = |minutes: u64| json!({"usedPercent":12.0,"windowDurationMins":minutes,"resetsAt":2_000});
        let snapshot = normalize(
            &account,
            &limits(window(43_200), json!(null)),
            "0.167.2",
            None,
            1_000,
        )
        .expect("observed 30-day shape");
        assert_eq!(snapshot.windows.len(), 1);
        assert_eq!(snapshot.windows[0].name, "weekly");
        assert_eq!(snapshot.windows[0].window_minutes, Some(43_200));
        assert!((snapshot.windows[0].remaining_percent - 88.0).abs() < f64::EPSILON);
        let both = normalize(
            &account,
            &limits(window(300), window(43_200)),
            "0.167.2",
            None,
            1_000,
        )
        .expect("5-hour plus 30-day shape");
        assert_eq!(both.windows[0].name, "session");
        assert_eq!(both.windows[1].name, "weekly");
        // Two windows in one weekly slot, or an unusable duration, still fail closed. Other
        // durations are unknown-cadence windows (plan test 75).
        let mut zero = window(300);
        zero["windowDurationMins"] = json!(0);
        let mut negative = window(300);
        negative["windowDurationMins"] = json!(-300);
        let mut text = window(300);
        text["windowDurationMins"] = json!("300");
        for (primary, secondary) in [
            (window(10_080), window(43_200)),
            (window(300), window(300)),
            (zero, json!(null)),
            (negative, json!(null)),
            (text, json!(null)),
        ] {
            assert_eq!(
                normalize(
                    &account,
                    &limits(primary, secondary),
                    "0.167.2",
                    None,
                    1_000
                )
                .unwrap_err(),
                SensorError::WrongWindows
            );
        }
    }

    fn unknown_window(
        minutes: &serde_json::Value,
        resets_at: &serde_json::Value,
    ) -> serde_json::Value {
        json!({"usedPercent": 30, "windowDurationMins": minutes, "resetsAt": resets_at})
    }

    #[allow(clippy::needless_pass_by_value)]
    fn read_windows(
        primary: serde_json::Value,
        secondary: serde_json::Value,
        ordinary: Option<serde_json::Value>,
    ) -> Result<crate::usage::NormalizedSnapshot, SensorError> {
        let mut response = signal_response(10.0, 20.0, ordinary, &json!(null));
        for key in ["/rateLimits", "/rateLimitsByLimitId/codex"] {
            let limit = response.pointer_mut(key).expect("codex limit");
            limit["primary"] = primary.clone();
            limit["secondary"] = secondary.clone();
        }
        normalize(&signal_account(), &response, "0.178.0", None, 1_000)
    }

    // Plan test 75: a real codex-cli 0.178.0 `account/rateLimits/read` result (Plus plan,
    // read 2026-12-17, account id replaced) still reads as the two known windows.
    #[test]
    fn seventy_five_real_plus_response_keeps_the_known_windows() {
        let response: serde_json::Value =
            serde_json::from_str(include_str!("testdata/codex-0.178.0-plus-rate-limits.json"))
                .expect("fixture json");
        let snapshot = normalize(&json!({"account": {"type": "chatgpt", "email": "private@example.invalid", "planType": "plus"}}), &response, "0.178.0", None, 1_797_470_000)
            .expect("the real response is read");
        let windows: Vec<_> = snapshot
            .windows
            .iter()
            .map(|window| {
                (
                    window.name,
                    window.quota_pool,
                    window.window_minutes,
                    window.resets_at,
                )
            })
            .collect();
        assert_eq!(
            windows,
            [
                ("session", None, Some(300), 1_797_478_540),
                ("weekly", None, Some(10_080), 1_797_813_380),
            ]
        );
        assert!((snapshot.windows[0].remaining_percent - 100.0).abs() < f64::EPSILON);
        assert!((snapshot.windows[1].remaining_percent - 73.0).abs() < f64::EPSILON);
        assert!(snapshot.recovery.is_some());
    }

    // Plan test 75 (1/3): a null or new duration is kept as an unknown-cadence window.
    #[test]
    fn seventy_five_null_or_new_duration_is_an_unknown_cadence_window() {
        use super::{UNKNOWN_CADENCE_POOLS, UNKNOWN_RESET_AT};
        use hive_core::usage_guard::{UsageDecision, UsageWindow};
        // A 1,440-minute primary next to the weekly window: kept, not WrongWindows.
        let snapshot = read_windows(
            unknown_window(&json!(1_440), &json!(3_000)),
            json!({"usedPercent": 20, "windowDurationMins": 10_080, "resetsAt": 9_000}),
            None,
        )
        .expect("a new duration is kept");
        assert_eq!(snapshot.windows.len(), 2);
        let weekly = &snapshot.windows[0];
        assert_eq!((weekly.name, weekly.quota_pool), ("weekly", None));
        let unknown = &snapshot.windows[1];
        assert_eq!(
            (unknown.name, unknown.quota_pool, unknown.window_minutes),
            ("provider", Some(UNKNOWN_CADENCE_POOLS[0].1), None)
        );
        assert!((unknown.remaining_percent - 70.0).abs() < f64::EPSILON);
        assert_eq!(unknown.resets_at, 3_000);
        assert_ne!(unknown.resets_at, UNKNOWN_RESET_AT);
        assert_eq!(snapshot.selected_window_label(), "multiple");
        let core = snapshot.core_snapshots();
        assert_eq!(core[1].quota_window, UsageWindow::Provider);
        assert_eq!(
            core[1].quota_pool.as_deref(),
            Some("unknown-cadence-primary")
        );
        assert!(matches!(core_decision(&snapshot), UsageDecision::Allow(_)));

        // A null duration in both slots: two windows in their own pools, no collision.
        let both = read_windows(
            unknown_window(&json!(null), &json!(3_000)),
            unknown_window(&json!(null), &json!(9_000)),
            None,
        )
        .expect("null durations are kept");
        assert_eq!(
            both.windows
                .iter()
                .map(|window| (window.name, window.quota_pool))
                .collect::<Vec<_>>(),
            [
                ("provider", Some("unknown-cadence-primary")),
                ("provider", Some("unknown-cadence-secondary")),
            ]
        );
        // An absent duration is the same as null.
        let mut absent = unknown_window(&json!(null), &json!(3_000));
        absent
            .as_object_mut()
            .expect("window")
            .remove("windowDurationMins");
        assert_eq!(
            read_windows(absent, json!(null), None)
                .expect("absent duration")
                .windows,
            read_windows(
                unknown_window(&json!(null), &json!(3_000)),
                json!(null),
                None
            )
            .expect("null duration")
            .windows
        );

        // The floor applies: 5% left blocks at the default 10% floor.
        let mut low = unknown_window(&json!(null), &json!(3_000));
        low["usedPercent"] = json!(95);
        let low = read_windows(low, json!(null), None).expect("low unknown window");
        assert!(matches!(core_decision(&low), UsageDecision::Block(_)));
        assert_ne!(UNKNOWN_RESET_AT, 3_000);
    }

    // Plan test 75 (2/3): a null reset time is kept as "reset time unknown".
    #[test]
    fn seventy_five_null_reset_time_is_unknown_not_stale() {
        use super::UNKNOWN_RESET_AT;
        use hive_core::usage_guard::{UsageDecision, UNKNOWN_RESET_UNIX_SECONDS};
        for minutes in [json!(300), json!(null)] {
            let snapshot = read_windows(unknown_window(&minutes, &json!(null)), json!(null), None)
                .expect("a null reset time is kept");
            let window = &snapshot.windows[0];
            assert_eq!(window.resets_at, UNKNOWN_RESET_AT);
            let core = snapshot.core_snapshots();
            assert_eq!(core[0].resets_at_unix_seconds, UNKNOWN_RESET_UNIX_SECONDS);
            assert!(!core[0].reset_time_known());
            assert!(matches!(core_decision(&snapshot), UsageDecision::Allow(_)));
        }
        let mut absent = unknown_window(&json!(300), &json!(null));
        absent.as_object_mut().expect("window").remove("resetsAt");
        assert_eq!(
            read_windows(absent, json!(null), None)
                .expect("absent reset")
                .windows[0]
                .resets_at,
            UNKNOWN_RESET_AT
        );
        // A passed reset time is still stale; the marker itself is no real reset time.
        assert_eq!(
            read_windows(unknown_window(&json!(null), &json!(900)), json!(null), None).unwrap_err(),
            SensorError::Stale
        );
        assert_eq!(
            read_windows(
                unknown_window(&json!(null), &json!(UNKNOWN_RESET_AT)),
                json!(null),
                None
            )
            .unwrap_err(),
            SensorError::Malformed
        );
    }

    // Plan test 75 (3/3): the official recovery signals apply to unknown windows.
    #[test]
    fn seventy_five_official_signals_apply_to_unknown_windows() {
        let blocked = read_windows(
            unknown_window(&json!(null), &json!(null)),
            json!(null),
            Some(json!(false)),
        )
        .expect("blocked unknown window");
        assert_eq!(
            blocked.windows[0].remaining_percent.to_bits(),
            0.0_f64.to_bits()
        );
        assert_eq!(
            blocked.windows[0].recovery_signal,
            Some(RecoverySignal::Blocked)
        );
        assert_eq!(blocked.recovery_source(), "official");
        let allowed = read_windows(
            unknown_window(&json!(null), &json!(null)),
            json!(null),
            Some(json!(true)),
        )
        .expect("allowed unknown window");
        assert_eq!(
            allowed.windows[0].recovery_signal,
            Some(RecoverySignal::Allowed)
        );
        let mut later = allowed.core_snapshots();
        later[0].measured_at_unix_seconds += 1;
        assert!(
            hive_core::usage_guard::detect_usage_reset(&later, &blocked.core_snapshots()).is_some()
        );
        // Without the account signal (older protocol) a rise is never a recovery.
        let old = read_windows(
            unknown_window(&json!(null), &json!(null)),
            json!(null),
            None,
        )
        .expect("unknown window without a signal");
        let mut low = old.core_snapshots();
        low[0].remaining_percent = 1.0;
        let mut high = old.core_snapshots();
        high[0].measured_at_unix_seconds += 1;
        assert!(hive_core::usage_guard::detect_usage_reset(&high, &low).is_none());
    }

    #[test]
    fn duplicate_json_keys_and_oversized_lines_fail_closed() {
        assert_eq!(
            parse_strict_native_json(br#"{"id":1,"id":2}"#),
            Err(SensorError::DuplicateData)
        );
        let mut reader = Cursor::new(b"123456\n".to_vec());
        let mut total = 0;
        assert_eq!(
            read_bounded_line(&mut reader, &mut total, 3),
            Err(SensorError::OutputTooLarge)
        );
    }

    #[test]
    fn native_integrity_mismatches_preserve_their_error_classes() {
        let account = json!({
            "account": {
                "type": "chatgpt",
                "email": "private@example.invalid",
                "planType": "pro",
            },
        });
        let rate_limit = json!({
            "limitId": "codex",
            "planType": "pro",
            "primary": {
                "usedPercent": 21.5,
                "windowDurationMins": 10080,
                "resetsAt": 2_000,
            },
            "secondary": null,
        });
        let mut conflicting = rate_limit.clone();
        conflicting["primary"]["usedPercent"] = json!(22.0);

        assert_eq!(
            normalize(
                &account,
                &json!({
                    "rateLimits": rate_limit,
                    "rateLimitsByLimitId": {"codex": conflicting},
                }),
                "0.145.0",
                None,
                1_000,
            ),
            Err(SensorError::AmbiguousData)
        );
        assert_eq!(
            normalize(
                &account,
                &json!({
                    "rateLimitsByLimitId": {"codex": rate_limit},
                }),
                "0.145.0",
                Some("sha256:0000000000000000000000000000000000000000000000000000000000000000"),
                1_000,
            ),
            Err(SensorError::AccountNotFound)
        );

        let (sender, receiver) = mpsc::sync_channel(1);
        sender
            .send(Ok(json!({"id": 9, "result": {}})))
            .expect("response should queue");
        assert_eq!(
            await_response(&receiver, 3, Instant::now(), Duration::from_secs(1)),
            Err(SensorError::WrongSession)
        );

        let (sender, receiver) = mpsc::sync_channel(1);
        sender
            .send(Ok(json!({"id": 3, "result": {}, "error": {}})))
            .expect("response should queue");
        assert_eq!(
            await_response(&receiver, 3, Instant::now(), Duration::from_secs(1)),
            Err(SensorError::AmbiguousData)
        );
    }

    #[test]
    fn native_response_timeout_preserves_the_timeout_class() {
        let (_sender, receiver) = mpsc::sync_channel(1);

        assert_eq!(
            await_response(&receiver, 3, Instant::now(), Duration::from_millis(1)),
            Err(SensorError::Timeout)
        );
    }

    #[test]
    fn native_connection_exit_is_not_reported_as_a_timeout() {
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(sender);
        assert_eq!(
            await_response(&receiver, 1, Instant::now(), Duration::from_secs(1)),
            Err(SensorError::Failed)
        );
    }

    #[test]
    fn equivalent_limit_views_ignore_unrelated_metadata_but_not_quota_values() {
        let account =
            json!({"account":{"type":"chatgpt","email":"test@example.invalid","planType":"pro"}});
        let modern = json!({"limitId":"codex","planType":"pro","primary":{"usedPercent":25.0,"windowDurationMins":300,"resetsAt":2000}});
        let mut legacy = modern.clone();
        legacy["secondary"] = serde_json::Value::Null;
        legacy["credits"] = json!({"hasCredits":false});
        assert!(normalize(
            &account,
            &json!({"rateLimits":legacy,"rateLimitsByLimitId":{"codex":modern}}),
            "0.160.1",
            None,
            1000
        )
        .is_ok());
        legacy["primary"]["usedPercent"] = json!(26.0);
        assert_eq!(
            normalize(
                &account,
                &json!({"rateLimits":legacy,"rateLimitsByLimitId":{"codex":modern}}),
                "0.160.1",
                None,
                1000
            ),
            Err(SensorError::AmbiguousData)
        );
    }

    #[test]
    fn unsupported_native_account_plan_is_distinct_from_protocol_malformed() {
        assert_eq!(
            normalize(
                &json!({
                    "account": {
                        "type": "chatgpt",
                        "email": "private@example.invalid",
                        "planType": "future-plan",
                    },
                }),
                &json!({}),
                "0.145.0",
                None,
                1_000,
            ),
            Err(SensorError::Unsupported)
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_process_failure_preserves_the_failed_class() {
        let mut child = Command::new("sh")
            .args(["-c", "exit 7"])
            .spawn()
            .expect("fixture process should spawn");

        assert_eq!(
            finish_child(&mut child, Instant::now(), Duration::from_secs(1)),
            Err(SensorError::Failed)
        );
    }

    /// The plan-test-40 response with extra `rateLimitsByLimitId` buckets beside `codex`.
    fn with_model_buckets(buckets: &[(&str, serde_json::Value)]) -> serde_json::Value {
        let mut response = signal_response(10.0, 20.0, Some(json!(true)), &json!(null));
        for (key, bucket) in buckets {
            response["rateLimitsByLimitId"][*key] = bucket.clone();
        }
        response
    }

    /// A per-model bucket shaped like the codex-cli 0.178.0 schema `RateLimitSnapshot`.
    fn model_bucket(key: &str, session_used: f64, weekly_used: f64) -> serde_json::Value {
        json!({
            "limitId": key, "limitName": "GPT-5.3-Codex-Spark", "planType": "pro",
            "normalModelSlug": "gpt-5.3-codex-spark",
            "primary": {"usedPercent": session_used, "windowDurationMins": 300, "resetsAt": 3_000},
            "secondary": {"usedPercent": weekly_used, "windowDurationMins": 10_080, "resetsAt": 9_500},
            "credits": null, "individualLimit": null,
            "rateLimitReachedType": null, "spendControlReached": false,
        })
    }

    // Plan test 76 (1/3): without other buckets the reading is unchanged; with one, it is
    // recorded as a per-model limit and the account reading, decision input and digest stay
    // the same.
    #[test]
    fn seventy_six_other_limit_ids_are_recorded_as_model_limits() {
        let plain = normalize(
            &signal_account(),
            &with_model_buckets(&[]),
            "0.178.0",
            None,
            1_000,
        )
        .expect("codex bucket only");
        assert_eq!(plain.model_windows.len(), 0);
        assert!(serde_json::to_value(&plain)
            .expect("serialize")
            .get("model_windows")
            .is_none());
        // The legacy single-bucket answer has no map at all.
        let mut legacy = signal_response(10.0, 20.0, None, &json!(null));
        legacy
            .as_object_mut()
            .expect("object")
            .remove("rateLimitsByLimitId");
        let legacy =
            normalize(&signal_account(), &legacy, "0.145.0", None, 1_000).expect("legacy answer");
        assert_eq!(legacy.model_windows.len(), 0);

        let with_model = normalize(
            &signal_account(),
            &with_model_buckets(&[(
                "codex_bengalfox",
                model_bucket("codex_bengalfox", 40.0, 75.5),
            )]),
            "0.178.0",
            None,
            1_000,
        )
        .expect("model bucket beside codex");
        assert_eq!(with_model.windows, plain.windows);
        assert_eq!(with_model.recovery, plain.recovery);
        assert_eq!(with_model.evidence_digest(), plain.evidence_digest());
        assert_eq!(with_model.core_snapshots(), plain.core_snapshots());
        assert_eq!(with_model.model_windows.len(), 1);
        let model = &with_model.model_windows[0];
        assert_eq!(model.limit_id, "codex_bengalfox");
        assert_eq!(model.limit_name.as_deref(), Some("GPT-5.3-Codex-Spark"));
        assert_eq!(model.model.as_deref(), Some("gpt-5.3-codex-spark"));
        assert_eq!(model.unreadable, None);
        assert_eq!(model.windows.len(), 2);
        assert_eq!(model.windows[0].name, "session");
        assert_eq!(model.windows[0].window_minutes, Some(300));
        assert!((model.windows[0].remaining_percent - 60.0).abs() < f64::EPSILON);
        assert_eq!(model.windows[0].resets_at, 3_000);
        assert_eq!(model.windows[1].name, "weekly");
        assert!((model.windows[1].remaining_percent - 24.5).abs() < f64::EPSILON);
        assert_eq!(model.windows[1].resets_at, 9_500);
        let shown = serde_json::to_value(&with_model).expect("serialize");
        assert_eq!(shown["model_windows"][0]["limit_id"], "codex_bengalfox");
        assert_eq!(shown["model_windows"][0]["model"], "gpt-5.3-codex-spark");
        assert!(shown["model_windows"][0].get("unreadable").is_none());

        // A bucket without the optional names, an unknown-cadence window and a capped spend
        // limit is read with the same rules as the account limit; keys stay in order.
        let sparse = json!({
            "limitId": null,
            "primary": {"usedPercent": 5, "windowDurationMins": 1_440, "resetsAt": null},
            "individualLimit": {"limit": "25.00", "used": "5", "remainingPercent": 80,
                "resetsAt": 9_000, "unit": "usd"},
        });
        let two = normalize(
            &signal_account(),
            &with_model_buckets(&[
                ("z_model", sparse),
                ("a_model", model_bucket("a_model", 0.0, 0.0)),
            ]),
            "0.178.0",
            None,
            1_000,
        )
        .expect("two model buckets");
        let ids = two
            .model_windows
            .iter()
            .map(|model| model.limit_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a_model", "z_model"]);
        let sparse = &two.model_windows[1];
        assert_eq!(
            (sparse.limit_name.as_deref(), sparse.model.as_deref()),
            (None, None)
        );
        assert_eq!(sparse.unreadable, None);
        assert_eq!(sparse.windows.len(), 2);
        assert_eq!(sparse.windows[0].name, "provider");
        assert_eq!(sparse.windows[0].window_minutes, None);
        assert_eq!(sparse.windows[0].resets_at, super::UNKNOWN_RESET_AT);
        assert_eq!(sparse.windows[1].quota_pool, Some(super::SPEND_LIMIT_POOL));
        assert!((sparse.windows[1].remaining_percent - 80.0).abs() < f64::EPSILON);
        // A null bucket is no bucket.
        let null = normalize(
            &signal_account(),
            &with_model_buckets(&[("codex_other", json!(null))]),
            "0.178.0",
            None,
            1_000,
        )
        .expect("null bucket");
        assert_eq!(null.model_windows.len(), 0);
    }

    // Plan test 76 (2/3): a model bucket's own stop signals report that bucket at 0% and leave
    // the account reading alone.
    #[test]
    fn seventy_six_model_limit_stop_signals_stay_on_that_model() {
        let mut reached = model_bucket("codex_bengalfox", 40.0, 75.5);
        reached["rateLimitReachedType"] = json!("rate_limit_reached");
        let mut spend = model_bucket("codex_spend", 10.0, 10.0);
        spend["spendControlReached"] = json!(true);
        let snapshot = normalize(
            &signal_account(),
            &with_model_buckets(&[("codex_bengalfox", reached), ("codex_spend", spend)]),
            "0.178.0",
            None,
            1_000,
        )
        .expect("model stop signals");
        let plain = normalize(
            &signal_account(),
            &with_model_buckets(&[]),
            "0.178.0",
            None,
            1_000,
        )
        .expect("codex bucket only");
        assert_eq!(snapshot.windows, plain.windows);
        assert_eq!(snapshot.recovery, plain.recovery);
        let reached = &snapshot.model_windows[0];
        assert_eq!(
            reached.rate_limit_reached_type.as_deref(),
            Some("rate_limit_reached")
        );
        assert!(reached
            .windows
            .iter()
            .all(|window| window.remaining_percent == 0.0));
        let spend = &snapshot.model_windows[1];
        assert!(spend.spend_control_reached);
        assert!(spend
            .windows
            .iter()
            .all(|window| window.remaining_percent == 0.0));
        assert_eq!(
            serde_json::to_value(&snapshot).expect("serialize")["model_windows"][1]
                ["spend_control_reached"],
            true
        );
    }

    // Plan test 76 (3/3): a model bucket Hive cannot read is recorded as unreadable (unknown,
    // never plenty) without failing the account reading; an unsafe key or too many buckets
    // fails the reading.
    #[test]
    fn seventy_six_unreadable_model_limits_are_unknown_not_dropped() {
        let bucket = || model_bucket("m", 10.0, 10.0);
        let mut mismatch = bucket();
        mismatch["limitId"] = json!("other");
        let mut plan = bucket();
        plan["planType"] = json!("free");
        let mut stale = bucket();
        stale["primary"]["resetsAt"] = json!(900);
        let mut doubled = bucket();
        doubled["secondary"]["windowDurationMins"] = json!(300);
        let mut empty = bucket();
        empty["primary"] = json!(null);
        empty["secondary"] = json!(null);
        let mut bad_name = bucket();
        bad_name["limitName"] = json!(7);
        let mut bad_used = bucket();
        bad_used["primary"]["usedPercent"] = json!("10");
        for (value, reason) in [
            (mismatch, "limit-id-mismatch"),
            (plan, "plan-mismatch"),
            (stale, "stale"),
            (doubled, "wrong-windows"),
            (empty, "no-windows"),
            (bad_name, "malformed"),
            (bad_used, "malformed"),
            (json!("text"), "malformed"),
        ] {
            let snapshot = normalize(
                &signal_account(),
                &with_model_buckets(&[("m", value)]),
                "0.178.0",
                None,
                1_000,
            )
            .unwrap_or_else(|error| panic!("{reason}: account reading kept, got {error:?}"));
            assert_eq!(snapshot.windows.len(), 2, "{reason}");
            let model = &snapshot.model_windows[0];
            assert_eq!(model.limit_id, "m");
            assert_eq!(model.unreadable, Some(reason));
            assert!(model.windows.is_empty(), "{reason}");
            assert_eq!(
                serde_json::to_value(&snapshot).expect("serialize")["model_windows"][0]
                    ["unreadable"],
                reason
            );
        }
        for key in ["bad\nkey", " ", &"k".repeat(129)] {
            assert_eq!(
                normalize(
                    &signal_account(),
                    &with_model_buckets(&[(key, bucket())]),
                    "0.178.0",
                    None,
                    1_000,
                )
                .unwrap_err(),
                SensorError::Malformed,
                "{key:?}"
            );
        }
        let many = (0..33)
            .map(|index| (format!("model_{index:02}"), bucket()))
            .collect::<Vec<_>>();
        let many = many
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            normalize(
                &signal_account(),
                &with_model_buckets(&many),
                "0.178.0",
                None,
                1_000
            )
            .unwrap_err(),
            SensorError::OutputTooLarge
        );
        assert_eq!(
            normalize(
                &signal_account(),
                &with_model_buckets(&many[..32]),
                "0.178.0",
                None,
                1_000
            )
            .expect("32 buckets fit")
            .model_windows
            .len(),
            32
        );
    }

    // Plan test 76 against one real answer (the OV170-177 fixture, codex-cli 0.178.0, Plus,
    // 2026-12-17): only the `codex` bucket arrives, so the reading has no per-model limit.
    #[test]
    fn seventy_six_real_plus_answer_has_only_the_codex_bucket() {
        let response = parse_strict_native_json(include_bytes!(
            "testdata/codex-0.178.0-plus-rate-limits.json"
        ))
        .expect("real answer parses");
        let buckets = response["rateLimitsByLimitId"]
            .as_object()
            .expect("multi-bucket view")
            .keys()
            .collect::<Vec<_>>();
        assert_eq!(buckets, ["codex"]);
        let account = json!({"account": {"type": "chatgpt", "email": "private@example.invalid",
            "planType": "plus"}});
        let snapshot = normalize(&account, &response, "0.178.0", None, 1_797_400_000)
            .expect("real answer normalizes");
        assert_eq!(snapshot.model_windows.len(), 0);
        assert!(serde_json::to_value(&snapshot)
            .expect("serialize")
            .get("model_windows")
            .is_none());
    }
}
