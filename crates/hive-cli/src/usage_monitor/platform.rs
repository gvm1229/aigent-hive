use crate::run::AdapterError;
use base64::Engine;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub(super) const SCRIPT: &str = include_str!("windows.ps1");

pub(super) fn command(script: &str) -> Result<Command, AdapterError> {
    if !cfg!(windows) {
        return Err(AdapterError::Unsupported(
            "the usage monitor supports Windows only".into(),
        ));
    }
    let system_root =
        std::env::var_os("SystemRoot").ok_or_else(|| failure("SystemRoot missing"))?;
    let executable = Path::new(&system_root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    // Source bytes are fixed product data. Put bounded chunks in this child's
    // environment so the command line stays small as the adapter grows.
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(script.replace("\r\n", "\n").as_bytes());
    if encoded.len() > 262_144 {
        return Err(failure("embedded Windows adapter exceeds source limit"));
    }
    let chunks = encoded.as_bytes().chunks(16000).collect::<Vec<_>>();
    let bootstrap = format!("$p=[Text.StringBuilder]::new();for($i=0;$i -lt {};$i++){{[void]$p.Append([Environment]::GetEnvironmentVariable('AIGENT_HIVE_FIXED_PS_'+$i))}};& ([scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($p.ToString()))))",chunks.len());
    let mut command = Command::new(executable);
    for (index, chunk) in chunks.iter().enumerate() {
        command.env(
            format!("AIGENT_HIVE_FIXED_PS_{index}"),
            String::from_utf8_lossy(chunk).as_ref(),
        );
    }
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &bootstrap,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    Ok(command)
}

/// Every invocation is bounded; model calls and credentials are never accepted here.
pub(super) fn call(request: &Value, timeout: Duration) -> Result<Value, AdapterError> {
    // Name the failed step without copying native error text into durable state.
    let operation = adapter_operation(request);
    let mut request = request.clone();
    if let Some(fields) = request.as_object_mut() {
        fields.insert(
            "former_task_description".to_owned(),
            hive_core::usage_name_migration::FORMER_TASK_DESCRIPTION.into(),
        );
    }
    call_inner(&request, timeout).map_err(|failure| labelled(&failure, operation))
}

fn adapter_operation(request: &Value) -> &'static str {
    match request["operation"].as_str() {
        Some("inspect") => "inspect",
        Some("register") => "register",
        Some("start") => "start",
        Some("inspect-task") => "inspect-task",
        Some("unregister") => "unregister",
        _ => "other",
    }
}

/// The only timeout texts `call_inner` builds; `is_timeout` reads these same constants.
#[cfg(windows)]
pub(super) const ADAPTER_TIMED_OUT: &str = "Windows monitor adapter timed out";
#[cfg(target_os = "macos")]
pub(super) const ADAPTER_TIMED_OUT: &str = "macOS monitor adapter timed out";
#[cfg(not(any(windows, target_os = "macos")))]
pub(super) const ADAPTER_TIMED_OUT: &str = "Linux monitor adapter timed out";
const OUTPUT_TIMED_OUT: &str = "adapter output timed out";

fn label(message: &str, operation: &str) -> String {
    format!("{message} during {operation}")
}

/// True only for a timeout that `call` itself reported for this exact adapter operation.
pub(super) fn is_timeout(failure: &AdapterError, operation: &str) -> bool {
    matches!(failure, AdapterError::Safety(message)
        if [ADAPTER_TIMED_OUT, OUTPUT_TIMED_OUT]
            .iter()
            .any(|timeout| *message == label(timeout, operation)))
}

/// The error `call` returns when the adapter process runs out of time.
#[cfg(test)]
pub(super) fn timed_out(request: &Value) -> AdapterError {
    labelled(&failure(ADAPTER_TIMED_OUT), adapter_operation(request))
}

fn labelled(failure: &AdapterError, operation: &str) -> AdapterError {
    let message = label(failure.message(), operation);
    match failure {
        AdapterError::Input(_) => AdapterError::Input(message),
        AdapterError::Safety(_) => AdapterError::Safety(message),
        AdapterError::Conflict(_) => AdapterError::Conflict(message),
        AdapterError::UpdateRecoveryRequired(_) => AdapterError::UpdateRecoveryRequired(message),
        AdapterError::OwnerBlocked(_) => AdapterError::OwnerBlocked(message),
        AdapterError::Unsupported(_) => AdapterError::Unsupported(message),
        AdapterError::OwnerUnsupported(_) => AdapterError::OwnerUnsupported(message),
        AdapterError::Verification(_) => AdapterError::Verification(message),
        AdapterError::Internal(_) => AdapterError::Internal(message),
        AdapterError::Rollback(_) => AdapterError::Rollback(message),
    }
}

#[cfg(test)]
mod operation_label_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_real_inspect_task_timeout_is_classified_as_a_timeout() {
        let request = json!({"operation":"inspect-task"});
        assert!(is_timeout(&timed_out(&request), "inspect-task"));
        let output = labelled(&failure(OUTPUT_TIMED_OUT), adapter_operation(&request));
        assert!(is_timeout(&output, "inspect-task"));
        assert!(crate::usage_monitor::is_inspect_task_timeout(&timed_out(
            &request
        )));
        for other in [
            timed_out(&json!({"operation":"register"})),
            labelled(
                &failure("Windows monitor adapter failed"),
                adapter_operation(&request),
            ),
            AdapterError::Verification(timed_out(&request).message().to_owned()),
        ] {
            assert!(!crate::usage_monitor::is_inspect_task_timeout(&other));
        }
    }

    #[test]
    fn adapter_failures_name_the_step_without_native_text() {
        let failure = labelled(
            &AdapterError::Verification("Windows monitor adapter failed".to_owned()),
            adapter_operation(&json!({"operation":"inspect"})),
        );
        assert_eq!(
            failure.message(),
            "Windows monitor adapter failed during inspect"
        );
        assert_eq!(
            adapter_operation(&json!({"operation":"unknown-op"})),
            "other"
        );
    }
}

/// The digest a preview binds its consent to: the adapter this computer uses.
pub(super) fn adapter_digest() -> String {
    if cfg!(windows) {
        hive_core::sha256_digest(SCRIPT.as_bytes())
    } else {
        hive_core::sha256_digest(super::os::format_identity().as_bytes())
    }
}

fn call_inner(request: &Value, timeout: Duration) -> Result<Value, AdapterError> {
    if !cfg!(windows) {
        return super::os::call(request, timeout);
    }
    let mut child = command(SCRIPT)?
        .spawn()
        .map_err(|_| failure("cannot start Windows monitor adapter"))?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| failure("adapter input unavailable"))?;
    input
        .write_all(&serde_json::to_vec(request).map_err(|_| failure("adapter serialization"))?)
        .map_err(|_| failure("adapter input failed"))?;
    drop(input);
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| failure("adapter stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| failure("adapter stderr unavailable"))?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.take(65537).read_to_end(&mut bytes);
        let _ = send.send((result.is_ok(), bytes));
    });
    // Never copy native errors or host command lines into durable usage state.
    thread::spawn(move || {
        let _ = stderr.take(65537).read_to_end(&mut Vec::new());
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err(failure("Windows monitor adapter failed"));
                }
                let (ok, bytes) = receive
                    .recv_timeout(timeout.saturating_sub(started.elapsed()))
                    .map_err(|_| failure(OUTPUT_TIMED_OUT))?;
                if !ok || bytes.len() > 65536 {
                    return Err(failure("invalid adapter output"));
                }
                return crate::usage::parse_strict_native_json(&bytes)
                    .map_err(|_| failure("invalid adapter JSON"));
            }
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure(ADAPTER_TIMED_OUT));
            }
        }
    }
}

fn failure(message: &str) -> AdapterError {
    AdapterError::Safety(message.to_owned())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn fixed_source_larger_than_the_windows_argument_limit_launches_without_truncation() {
        let source = format!(
            "#{}\n[Console]::Out.Write('payload-ok')",
            "x".repeat(40_000)
        );
        let output = super::command(&source).unwrap().output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"payload-ok");
    }

    #[test]
    fn adapter_helpers_are_windowless_and_no_notice_window_remains() {
        let source = include_str!("platform.rs");
        // Helper consoles use CREATE_NO_WINDOW; the notice window of 0.16.x and earlier is gone.
        assert!(source.contains(concat!("0x0800", "_0000")));
        for removed in [concat!("notice", ".ps1"), concat!("fn ", "notify(")] {
            assert!(!source.contains(removed), "{removed}");
        }
        if cfg!(windows) {
            assert!(super::command(super::SCRIPT).is_ok());
        }
    }
}
