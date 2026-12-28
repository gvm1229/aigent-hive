//! OV170-446 with the real program: a setup lock file this account may not use stops an update,
//! a setup and an install before any change and names the file and the next step; an old
//! lifecycle record it may not read stops nothing. The host program is the update matrix's
//! stand-in.

#![allow(clippy::print_stderr)] // A test may say what it left unchecked.

mod support;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LOCK: &str = ".hive/config/setup-apply.lock";
const WORKER: &str = ".hive/config/setup-apply-worker.lock";
const HOLDER: &str = ".hive/config/setup-apply-holder.lock";
const HISTORY: &str = ".hive/history/lifecycle";

/// What the account may not do with a file: the Windows rights of a deny entry, the Unix mode.
const DENIALS: [(&str, u32); 3] = [("(R)", 0o200), ("(W)", 0o400), ("(R,W)", 0o000)];

/// One file this account may not use until it is dropped.
struct Blocked(PathBuf);

impl Blocked {
    /// `None` when this account uses the file anyway, as root does.
    fn new(path: &Path, denial: (&str, u32)) -> Option<Self> {
        let blocked = Self(path.to_owned());
        #[cfg(windows)]
        icacls(path, &["/deny", &format!("*S-1-1-0:{}", denial.0)]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(denial.1)).expect("chmod");
        }
        let both = fs::OpenOptions::new().read(true).write(true).open(path);
        if both.is_ok() {
            eprintln!("skipped: this account uses a file without permission");
            return None;
        }
        Some(blocked)
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        // Gone when a command removed it, which the test then reports.
        if fs::symlink_metadata(&self.0).is_err() {
            return;
        }
        #[cfg(windows)]
        icacls(&self.0, &["/remove:d", "*S-1-1-0"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o600));
        }
    }
}

#[cfg(windows)]
fn icacls(path: &Path, arguments: &[&str]) {
    let status = Command::new("icacls")
        .arg(path)
        .args(arguments)
        .stdout(Stdio::null())
        .status()
        .expect("icacls runs");
    assert!(status.success(), "icacls {arguments:?} {}", path.display());
}

struct Home {
    _base: tempfile::TempDir,
    root: PathBuf,
    path: std::ffi::OsString,
}

impl Home {
    fn new() -> Self {
        let base = tempfile::tempdir_in(hive_core::normalize_platform_root(&std::env::temp_dir()))
            .expect("disposable folder");
        let folder = hive_core::normalize_platform_root(&base.path().canonicalize().unwrap());
        let root = folder.join("home");
        let bin = folder.join("fake-bin");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&bin).unwrap();
        install_host_stand_in(&bin);
        let mut path = bin.into_os_string();
        path.push(if cfg!(windows) { ";" } else { ":" });
        path.push(if cfg!(windows) {
            std::env::var_os("PATH").unwrap_or_default()
        } else {
            "/usr/bin:/bin".into()
        });
        let answers = json!({
            "schema_version": 1, "interface_language": "en", "selected_hosts": ["claude"],
            "wiki": {"enabled": true, "language": "en", "backend": "markdown"},
            "profile": {"contexts": ["non-developer"]}, "persona": {"id": "balanced"},
            "skills": {"mode": "all"}, "update_check": {"enabled": false},
            "usage_guard": {"enabled": false, "stop_remaining_percent": 20,
                "codexbar_fallback_enabled": false, "discord": {"enabled": false}},
            "judge_invocation": "explicit",
        });
        fs::write(folder.join("answers.json"), answers.to_string()).unwrap();
        let home = Self {
            _base: base,
            root,
            path,
        };
        let (code, first) = home.run(&home.setup());
        assert_eq!(code, 0, "{first}");
        home
    }

    fn setup(&self) -> Vec<String> {
        let answers = self.root.with_file_name("answers.json");
        [
            "setup",
            "--scope",
            "user",
            "--quick-answers",
            answers.to_str().unwrap(),
            "--apply",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn install() -> Vec<String> {
        ["install", "--scope", "user", "--hosts", "claude", "--apply"]
            .map(str::to_owned)
            .to_vec()
    }

    /// The step `hive update` leaves to the new program.
    fn update(&self) -> Vec<String> {
        [
            "__complete-user-update",
            "--user-root",
            self.root.to_str().unwrap(),
            "--interaction",
            "non-interactive",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn commands(&self) -> [(&'static str, Vec<String>); 3] {
        [
            ("update", self.update()),
            ("setup", self.setup()),
            ("install", Self::install()),
        ]
    }

    fn run(&self, arguments: &[String]) -> (i32, Value) {
        let mut arguments = arguments.to_vec();
        if arguments[0] != "__complete-user-update" {
            arguments.extend(["--output".to_owned(), "json".to_owned()]);
        }
        let output = support::hive()
            .args(&arguments)
            .current_dir(&self.root)
            .env("HOME", &self.root)
            .env("USERPROFILE", &self.root)
            .env("PATH", &self.path)
            .env("HIVE_TEST_HOST_LOG", self.root.with_file_name("host.jsonl"))
            .env("HIVE_BROWSER_DETECT", "off")
            .stdin(Stdio::null())
            .output()
            .expect("hive runs");
        let result =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        (output.status.code().unwrap_or(-1), result)
    }

    /// Every file of the user folder with its bytes.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        read_tree(&self.root, &self.root, &mut files);
        files
    }
}

fn read_tree(root: &Path, folder: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(folder).expect("folder") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            read_tree(root, &path, files);
        } else {
            let name = path.strip_prefix(root).unwrap();
            let name = name.to_string_lossy().replace('\\', "/");
            let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
            files.insert(name, bytes);
        }
    }
}

fn changed(before: &BTreeMap<String, Vec<u8>>, after: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut names: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|name| before.get(*name) != after.get(*name))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

fn install_host_stand_in(bin: &Path) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/native-orchestration/plugin-host-stub.py");
    let script = bin.join("claude.py");
    fs::copy(source, &script).expect("host stand-in");
    let python = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args(["-c", "import sys;print(sys.executable)"])
        .output()
        .expect("python runs");
    let python = String::from_utf8(python.stdout).unwrap();
    let python = python.trim();
    if cfg!(windows) {
        fs::write(
            bin.join("claude.cmd"),
            format!("@\"{python}\" \"%~dp0claude.py\" %*\r\n"),
        )
        .unwrap();
    } else {
        let launcher = bin.join("claude");
        let text = fs::read_to_string(&script).unwrap();
        fs::write(&launcher, format!("#!{python}\n{text}")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

#[test]
fn a_blocked_lock_file_stops_before_any_change_and_names_it() {
    let home = Home::new();
    let mut failures = Vec::new();
    for file in [LOCK, WORKER] {
        let path = home.root.join(file);
        if !path.exists() {
            fs::write(&path, b"").unwrap();
        }
        for denial in DENIALS {
            for (name, command) in home.commands() {
                let before = home.files();
                let Some(blocked) = Blocked::new(&path, denial) else {
                    return;
                };
                let (code, result) = home.run(&command);
                drop(blocked);
                let case = format!("{file} {denial:?} {name}");
                let message = result["message"].as_str().unwrap_or_default();
                let next = result["next_action"].as_str().unwrap_or_default();
                let tool = if cfg!(windows) { "icacls" } else { "chmod" };
                if code != 3
                    || !message.contains(file)
                    || !next.contains(tool)
                    || !next.replace('\\', "/").contains(file)
                    || next.contains("Hive command")
                {
                    failures.push(format!("{case}: {code} {message} -> {next}"));
                }
                let changed = changed(&before, &home.files());
                if !changed.is_empty() {
                    failures.push(format!("{case} changed {changed:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The holder file only names who holds the lock, so a blocked one is replaced.
#[test]
fn a_blocked_holder_note_stops_nothing() {
    let home = Home::new();
    let path = home.root.join(HOLDER);
    let mut failures = Vec::new();
    for denial in DENIALS {
        for (name, command) in home.commands() {
            fs::write(&path, b"left by a killed command").unwrap();
            let Some(blocked) = Blocked::new(&path, denial) else {
                return;
            };
            let (code, result) = home.run(&command);
            drop(blocked);
            if code != 0 || path.exists() {
                failures.push(format!("{denial:?} {name}: {code} {result}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn an_old_record_that_may_not_be_read_stops_nothing() {
    let home = Home::new();
    let mut failures = Vec::new();
    for denial in DENIALS {
        for (name, command) in home.commands() {
            let record = fs::read_dir(home.root.join(HISTORY))
                .expect("a finished setup leaves its record")
                .map(|entry| entry.unwrap().path())
                .next()
                .expect("record");
            let bytes = fs::read(&record).unwrap();
            let Some(blocked) = Blocked::new(&record, denial) else {
                return;
            };
            // A Unix record closed only for writing still reads, so nothing is reported.
            let unreadable = fs::read(&record).is_err();
            let (code, result) = home.run(&command);
            drop(blocked);
            // A direct install writes no lifecycle record, so it reads none.
            let named = result["message"]
                .as_str()
                .is_some_and(|message| message.contains(HISTORY));
            if code != 0 || named != (unreadable && name != "install") {
                failures.push(format!("{denial:?} {name}: {code} {result}"));
            }
            assert_eq!(fs::read(&record).unwrap(), bytes, "{denial:?} {name}");
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_record_folder_that_may_not_be_used_stops_before_any_change() {
    let home = Home::new();
    let folder = home.root.join(HISTORY);
    let mut failures = Vec::new();
    for (name, command) in home.commands() {
        if name == "install" {
            // A direct install writes no lifecycle record.
            continue;
        }
        let before = home.files();
        #[cfg(windows)]
        icacls(&folder, &["/deny", "*S-1-1-0:(WD,AD)"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).expect("chmod");
        }
        let writable = fs::write(folder.join("probe"), b"").is_ok();
        let outcome = (!writable).then(|| home.run(&command));
        #[cfg(windows)]
        icacls(&folder, &["/remove:d", "*S-1-1-0"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).expect("chmod");
        }
        let Some((code, result)) = outcome else {
            eprintln!("skipped: this account writes a folder without permission");
            return;
        };
        let message = result["message"].as_str().unwrap_or_default();
        let next = result["next_action"].as_str().unwrap_or_default();
        if code != 3 || !message.contains(HISTORY) || !next.replace('\\', "/").contains(HISTORY) {
            failures.push(format!("{name}: {code} {message} -> {next}"));
        }
        let changed = changed(&before, &home.files());
        if !changed.is_empty() {
            failures.push(format!("{name} changed {changed:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
