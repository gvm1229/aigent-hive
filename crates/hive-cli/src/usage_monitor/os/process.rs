//! Processes of the current user on macOS and Linux: the monitor's own identity and whether
//! Codex is in use. Read-only: nothing here ends, signals or attaches to a process.
use super::failure;
use crate::run::AdapterError;
use hive_core::sha256_digest;
use serde_json::{json, Value};
use std::path::Path;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

fn refresh(system: &mut System, which: ProcessesToUpdate<'_>) {
    system.refresh_processes_specifics(
        which,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_exe(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
}

/// The numeric id of the user this process runs as, as text.
pub(in crate::usage_monitor) fn current_user() -> Option<String> {
    let this = Pid::from_u32(std::process::id());
    let mut system = System::new();
    refresh(&mut system, ProcessesToUpdate::Some(&[this]));
    system
        .process(this)
        .and_then(sysinfo::Process::user_id)
        .map(user_text)
}

#[cfg(unix)]
fn user_text(user: &sysinfo::Uid) -> String {
    (**user).to_string()
}

#[cfg(not(unix))]
fn user_text(user: &sysinfo::Uid) -> String {
    user.to_string()
}

/// Whether two spellings name one executable file.
pub(in crate::usage_monitor) fn same_executable(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (std::fs::canonicalize(left), std::fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

/// The same answer shape as the Windows adapter's `session-identity`, without `uptime_ms`:
/// a digest of process id, start time and executable, for a process of the current user.
pub(super) fn session_identity(
    pid: Option<u64>,
    executable: Option<&str>,
) -> Result<Value, AdapterError> {
    let (Some(pid), Some(executable)) = (pid.and_then(|pid| u32::try_from(pid).ok()), executable)
    else {
        return Err(failure("invalid session identity request"));
    };
    let (this, target) = (Pid::from_u32(std::process::id()), Pid::from_u32(pid));
    let mut system = System::new();
    // sysinfo drops a process that is named twice in one request.
    let both = [this, target];
    refresh(
        &mut system,
        ProcessesToUpdate::Some(if this == target { &both[..1] } else { &both }),
    );
    let process = system
        .process(target)
        .ok_or_else(|| failure("session process unavailable"))?;
    let image = process
        .exe()
        .filter(|image| same_executable(image, Path::new(executable)))
        .ok_or_else(|| failure("session process unavailable"))?;
    let owner = system.process(this).and_then(sysinfo::Process::user_id);
    if owner.is_none() || process.user_id() != owner {
        return Err(failure("session owner mismatch"));
    }
    let identity = format!("{pid}|{}|{}", process.start_time(), image.display());
    Ok(json!({"digest":sha256_digest(identity.as_bytes())}))
}

/// Whether a process is the Codex command-line program or part of the Codex desktop app.
fn is_codex(name: &str, image: Option<&Path>) -> bool {
    let file = image
        .and_then(Path::file_name)
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or(name);
    matches!(file, "codex" | "codex.exe")
        || image.is_some_and(|image| {
            image
                .components()
                .any(|component| component.as_os_str() == "Codex.app")
        })
}

/// One process as the inspection sees it.
#[derive(Clone, Copy, Debug)]
struct Row {
    pid: u32,
    parent: Option<u32>,
    /// A Codex process of the current user.
    codex: bool,
}

/// How many Codex processes run that this monitor did not start, and whether `caller` runs
/// inside one of them.
fn summarize(rows: &[Row], this: u32, caller: Option<u32>) -> (usize, bool) {
    let parent = |pid: u32| {
        rows.iter()
            .find(|row| row.pid == pid)
            .and_then(|row| row.parent)
    };
    let chain = |start: u32| {
        let mut cursor = Some(start);
        std::iter::from_fn(move || {
            let pid = cursor?;
            cursor = parent(pid).filter(|next| *next != pid);
            Some(pid)
        })
        .take(64)
    };
    // The monitor's own measurement helper runs `codex app-server`; it is not a session.
    let foreign: Vec<u32> = rows
        .iter()
        .filter(|row| row.codex && !chain(row.pid).any(|pid| pid == this))
        .map(|row| row.pid)
        .collect();
    let within = caller.is_some_and(|caller| chain(caller).any(|pid| foreign.contains(&pid)));
    (foreign.len(), within)
}

/// The same answer shape as the Windows adapter's `inspect`, without `uptime_ms`.
pub(super) fn inspect(caller: Option<u64>) -> Value {
    let this = Pid::from_u32(std::process::id());
    let mut system = System::new();
    refresh(&mut system, ProcessesToUpdate::All);
    let owner = system.process(this).and_then(sysinfo::Process::user_id);
    let rows: Vec<Row> = system
        .processes()
        .iter()
        .map(|(pid, process)| Row {
            pid: pid.as_u32(),
            parent: process.parent().map(Pid::as_u32),
            codex: owner.is_some()
                && process.user_id() == owner
                && is_codex(&process.name().to_string_lossy(), process.exe()),
        })
        .collect();
    let caller = caller.and_then(|caller| u32::try_from(caller).ok());
    let (count, within) = summarize(&rows, this.as_u32(), caller);
    json!({"available":owner.is_some(),"app_count":count,"roots":[],"caller_within_app":within,
        "desktop_package_version":null,"identity":"current-user-codex-processes"})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_a_stable_identity_and_another_executable_or_process_has_none() {
        let pid = u64::from(std::process::id());
        let image = std::env::current_exe().unwrap();
        let image = image.to_str().unwrap();
        let first = session_identity(Some(pid), Some(image)).unwrap();
        let digest = first["digest"].as_str().unwrap();
        assert!(crate::is_sha256_digest(digest), "{digest}");
        assert_eq!(first, session_identity(Some(pid), Some(image)).unwrap());
        assert!(first.get("uptime_ms").is_none());
        let other = std::env::temp_dir().join("hive-not-this-program");
        assert!(session_identity(Some(pid), other.to_str()).is_err());
        assert!(session_identity(Some(u64::from(u32::MAX - 7)), Some(image)).is_err());
        assert!(session_identity(None, Some(image)).is_err());
        assert!(session_identity(Some(u64::MAX), Some(image)).is_err());
        assert!(current_user().is_some_and(|user| !user.is_empty()));
    }

    #[test]
    fn inspection_answers_in_the_shape_the_monitor_reads() {
        let answer = inspect(Some(u64::from(std::process::id())));
        assert_eq!(answer["available"], true);
        assert!(answer["app_count"].as_u64().is_some());
        assert_eq!(answer["caller_within_app"], false);
        assert!(answer.get("uptime_ms").is_none());
        assert!(crate::usage_monitor::require_desktop_inspection(&answer).is_ok());
    }

    #[test]
    fn codex_is_recognized_by_its_program_name_or_its_desktop_app_folder() {
        for (name, image) in [
            ("codex", None),
            ("node", Some("/opt/homebrew/bin/codex")),
            ("codex", Some("/home/u/.npm/lib/node_modules/@openai/codex/vendor/x/codex/codex")),
            ("Codex", Some("/Applications/Codex.app/Contents/MacOS/Codex")),
            (
                "Codex Helper",
                Some("/Applications/Codex.app/Contents/Frameworks/Codex Helper.app/Contents/MacOS/Codex Helper"),
            ),
        ] {
            assert!(is_codex(name, image.map(Path::new)), "{name} {image:?}");
        }
        for (name, image) in [
            ("codex-notes", None),
            ("codex", Some("/usr/bin/vim")),
            ("hive", Some("/home/u/codex/bin/hive")),
            (
                "Code",
                Some("/Applications/Visual Studio Code.app/Contents/MacOS/Electron"),
            ),
        ] {
            assert!(!is_codex(name, image.map(Path::new)), "{name} {image:?}");
        }
    }

    #[test]
    fn the_monitors_own_helper_is_not_counted_and_a_caller_inside_codex_is_found() {
        let row = |pid, parent, codex| Row {
            pid,
            parent: Some(parent),
            codex,
        };
        // 10 is this monitor, 11 its worker, 12 the worker's `codex app-server`.
        // 20 is a person's Codex session, 21 a shell it started, 22 a tool in that shell.
        let rows = [
            row(1, 1, false),
            row(10, 1, false),
            row(11, 10, false),
            row(12, 11, true),
            row(20, 1, true),
            row(21, 20, false),
            row(22, 21, false),
        ];
        assert_eq!(summarize(&rows, 10, Some(10)), (1, false));
        assert_eq!(summarize(&rows, 10, Some(22)), (1, true));
        assert_eq!(summarize(&rows, 10, None), (1, false));
        // Another Hive command sees the monitor's helper as Codex in use, never itself.
        assert_eq!(summarize(&rows, 22, Some(22)), (2, true));
        assert_eq!(summarize(&rows[..4], 10, Some(10)), (0, false));
        // A parent loop in a damaged table ends.
        let looped = [row(30, 31, false), row(31, 30, false)];
        assert_eq!(summarize(&looped, 1, Some(30)), (0, false));
    }
}
