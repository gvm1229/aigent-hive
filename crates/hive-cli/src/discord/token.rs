//! Where the Hive Discord bot token comes from (OV170-418).
//!
//! The one place is the fixed `HIVE_DISCORD_BOT_TOKEN` environment variable. launchd and systemd
//! start the background usage monitor without reading a shell profile, so on macOS and Linux a
//! token that stands only in the profile is missing there. The monitor then asks the user's own
//! login shell for that one variable, at the moment of each notice: a token added or changed later
//! is used by the next notice, without a restart. `hive doctor` and a finished setup look the same
//! way while Discord is on. No hook and no session start asks a shell.
//!
//! The value travels through the shell's output pipe into memory and nowhere else. It is never
//! put into this process's environment, an argument, a file, a log or a message. The profile's
//! own output cannot become part of it: only the text between two marks of this one call counts.
use super::BOT_TOKEN_ENV;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// Where a token was found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Source {
    Environment,
    #[cfg_attr(not(unix), allow(dead_code))]
    LoginShell,
}

/// Why there is no token. It never carries a value or any shell output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) enum Missing {
    /// Neither the environment nor, where it was asked, the login shell has the variable.
    NotSet,
    /// This user has no shell program that could be asked.
    NoShell,
    ShellTimedOut,
    /// The shell could not be started, ended before it answered or, as in a sandbox, could not
    /// read its profile or start `printenv`.
    ShellFailed,
}

/// A found value. It may still have the wrong shape; the sender checks that.
pub(crate) struct Found {
    pub(crate) value: String,
    pub(crate) source: Source,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Found")
            .field("value", &"<hidden>")
            .field("source", &self.source)
            .finish()
    }
}

/// The stable name of a lookup result: `environment`, `login-shell`, `invalid` (a value without
/// the shape of a bot token), `not-set`, `no-shell`, `shell-timed-out` or `shell-failed`.
pub(crate) fn state(result: &Result<Found, Missing>) -> &'static str {
    match result {
        Ok(found) if !hive_core::discord_decision::plausible_bot_token(found.value.trim()) => {
            "invalid"
        }
        Ok(found) => match found.source {
            Source::Environment => "environment",
            Source::LoginShell => "login-shell",
        },
        Err(Missing::NotSet) => "not-set",
        Err(Missing::NoShell) => "no-shell",
        Err(Missing::ShellTimedOut) => "shell-timed-out",
        Err(Missing::ShellFailed) => "shell-failed",
    }
}

/// One sentence about a [`state`] name, for `hive usage monitor status` and `hive doctor`.
pub(crate) fn describe(state: &str, korean: bool) -> &'static str {
    match (state, korean) {
        ("environment", true) => "환경 변수에서 찾음",
        ("environment", false) => "found in the environment",
        ("login-shell", true) => "로그인 셸의 설정 파일에서 찾음",
        ("login-shell", false) => "found through your login shell's profile",
        ("invalid", true) => "값이 있지만 봇 토큰 형식이 아님",
        ("invalid", false) => "a value is there, but it does not look like a bot token",
        ("not-set", true) => "없음. 환경 변수에도 로그인 셸에도 `HIVE_DISCORD_BOT_TOKEN`이 없음",
        ("not-set", false) => {
            "missing: neither the environment nor your login shell has HIVE_DISCORD_BOT_TOKEN"
        }
        ("no-shell", true) => "확인하지 못함. 물어볼 로그인 셸을 찾지 못함",
        ("no-shell", false) => "not checked: no login shell to ask was found",
        ("shell-timed-out", true) => "확인하지 못함. 로그인 셸이 10초 안에 답하지 않음",
        ("shell-timed-out", false) => {
            "not checked: your login shell did not answer within 10 seconds"
        }
        ("shell-failed", true) => "확인하지 못함. 로그인 셸이 설정을 읽거나 답하지 못함",
        ("shell-failed", false) => {
            "not checked: your login shell could not read its profile or did not answer"
        }
        (_, true) => "확인하지 못함",
        (_, false) => "not checked",
    }
}

/// Look for the token the way the background monitor does: this process's environment first,
/// then, on macOS and Linux, the user's login shell. The one judgement of "there is a token" for
/// the monitor and for every screen that reports on it. It can take up to ten seconds.
pub(crate) fn find() -> Result<Found, Missing> {
    find_with(|name| std::env::var(name).ok(), ask_login_shell)
}

fn find_with(
    environment: impl FnOnce(&str) -> Option<String>,
    login_shell: impl FnOnce() -> Result<Option<String>, Missing>,
) -> Result<Found, Missing> {
    if let Some(value) = environment(BOT_TOKEN_ENV).filter(|value| !value.trim().is_empty()) {
        return Ok(Found {
            value,
            source: Source::Environment,
        });
    }
    login_shell()?
        .filter(|value| !value.trim().is_empty())
        .map(|value| Found {
            value,
            source: Source::LoginShell,
        })
        .ok_or(Missing::NotSet)
}

/// Unit tests never start the shell of the person who runs them.
#[cfg(all(unix, not(test)))]
fn ask_login_shell() -> Result<Option<String>, Missing> {
    login_shell::ask()
}

#[cfg(any(not(unix), test))]
#[allow(clippy::unnecessary_wraps)] // The same signature as the real question above.
fn ask_login_shell() -> Result<Option<String>, Missing> {
    Ok(None)
}

/// Whether this process is the background monitor.
static BACKGROUND: AtomicBool = AtomicBool::new(false);
/// The latest lookup of the background monitor, by its [`state`] name.
static LATEST: Mutex<Option<&'static str>> = Mutex::new(None);

/// From here on this process sends with the token the background monitor finds. Every other
/// Hive command sends with its own environment only.
pub(crate) fn act_as_background_monitor() {
    BACKGROUND.store(true, Ordering::Relaxed);
}

/// The variable lookup of every notice.
pub(super) fn resolve(name: &str) -> Option<String> {
    if name == BOT_TOKEN_ENV && BACKGROUND.load(Ordering::Relaxed) {
        look_and_note().ok().map(|found| found.value)
    } else {
        std::env::var(name).ok()
    }
}

/// [`find`], and keep the name of its result for the monitor's status.
pub(crate) fn look_and_note() -> Result<Found, Missing> {
    let result = find();
    *LATEST.lock().unwrap_or_else(PoisonError::into_inner) = Some(state(&result));
    result
}

/// The result name of the latest lookup, or `None` before the first one.
pub(crate) fn latest() -> Option<&'static str> {
    *LATEST.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(unix)]
mod login_shell {
    use super::{Missing, BOT_TOKEN_ENV};
    use process_wrap::std::{ChildWrapper, CommandWrap, ProcessSession};
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    /// A profile that loads many tools can take seconds; a longer wait only delays the notice.
    const TIMEOUT: Duration = Duration::from_secs(10);
    /// Set for the shell while Hive asks it.
    const READING: &str = "HIVE_READING_PROFILE";
    /// Carries this one call's proof that the shell can start `printenv`.
    const PROOF: &str = "HIVE_READING_PROOF";
    /// More output than this is a broken profile.
    const MAX_OUTPUT: usize = 1024 * 1024;

    #[cfg_attr(test, allow(dead_code))]
    pub(super) fn ask() -> Result<Option<String>, Missing> {
        // A profile that itself runs `hive doctor` must not start the next shell without end.
        if std::env::var_os(READING).is_some() {
            return Err(Missing::ShellFailed);
        }
        let absolute = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let default = if cfg!(target_os = "macos") {
            "/bin/zsh"
        } else {
            "/bin/bash"
        };
        let shell = absolute("SHELL").unwrap_or_else(|| PathBuf::from(default));
        ask_with(&shell, absolute("HOME").as_deref(), TIMEOUT)
    }

    /// Whether a profile file is there that this process may not read, as in a sandbox. The shell
    /// skips it with a message only, so its answer "no such variable" proves nothing. The files are
    /// opened, never read.
    fn unreadable_profile(home: &Path) -> bool {
        [
            ".zshenv",
            ".zprofile",
            ".zshrc",
            ".zlogin",
            ".bash_profile",
            ".bash_login",
            ".bashrc",
            ".profile",
            ".config/fish/config.fish",
        ]
        .iter()
        .any(|file| {
            std::fs::File::open(home.join(file))
                .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
        })
    }

    /// Start `shell` as a new terminal does (login and interactive, so every usual profile file
    /// counts), let it print the one variable between two marks and end it.
    pub(super) fn ask_with(
        shell: &Path,
        home: Option<&Path>,
        timeout: Duration,
    ) -> Result<Option<String>, Missing> {
        if !shell.is_file() {
            return Err(Missing::NoShell);
        }
        let (begin, end) = marks();
        let proof = format!("{begin}-proof");
        let mut command = Command::new(shell);
        command
            .args(["-i", "-l", "-c"])
            // `printenv` works the same from every shell and sees exported variables only. The
            // second one prints a variable that is always there: without its line the shell could
            // not start the program, as in a sandbox, and an empty answer proves nothing.
            .arg(format!(
                "echo {begin}; /usr/bin/env printenv {BOT_TOKEN_ENV} || true; \
                 /usr/bin/env printenv {PROOF} || true; echo {end}"
            ))
            .env(PROOF, &proof)
            // An empty value of this process must not hide or replace the profile's.
            .env_remove(BOT_TOKEN_ENV)
            // Lets a profile skip slow or interactive parts for this question.
            .env(READING, "1")
            .env("TERM", "dumb")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(home) = home.filter(|home| home.is_dir()) {
            command.current_dir(home);
        }
        let mut command = CommandWrap::from(command);
        // An own session: an interactive shell never touches the terminal of a Hive command, and
        // whatever the profile leaves running in its group ends with it.
        command.wrap(ProcessSession);
        let mut child = command.spawn().map_err(|_| Missing::ShellFailed)?;
        let answer = child
            .stdout()
            .take()
            .map_or(Err(Missing::ShellFailed), |output| {
                let (send, receive) = mpsc::sync_channel(1);
                std::thread::spawn(move || {
                    let _ = send.send(read_answer(output, &begin, &end, &proof));
                });
                wait_for_answer(child.as_mut(), &receive, timeout)
            });
        // The answer is complete at the second mark; nothing that follows is waited for.
        finish(child.as_mut());
        match answer {
            Ok(None) if home.is_some_and(unreadable_profile) => Err(Missing::ShellFailed),
            answer => answer,
        }
    }

    /// The end of the output alone does not show a failed shell: a program that this process
    /// starts at the same moment can hold the pipe open. So the end of the shell counts too.
    fn wait_for_answer(
        child: &mut dyn ChildWrapper,
        receive: &mpsc::Receiver<Result<Option<String>, Missing>>,
        timeout: Duration,
    ) -> Result<Option<String>, Missing> {
        const STEP: Duration = Duration::from_millis(50);
        const AFTER_END: Duration = Duration::from_millis(500);
        let mut deadline = Instant::now() + timeout;
        let mut ended = false;
        loop {
            match receive.recv_timeout(STEP) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Missing::ShellFailed),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if Instant::now() >= deadline {
                return Err(if ended {
                    Missing::ShellFailed
                } else {
                    Missing::ShellTimedOut
                });
            }
            if !ended && !matches!(child.try_wait(), Ok(None)) {
                ended = true;
                deadline = deadline.min(Instant::now() + AFTER_END);
            }
        }
    }

    /// Two marks no profile prints by chance: they differ for every call.
    fn marks() -> (String, String) {
        static CALLS: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let mark = format!("hive-{}-{call}-{nanos}", std::process::id());
        (format!("{mark}-begin"), format!("{mark}-end"))
    }

    /// Read up to the second mark. An end or too much output before it is a failure.
    fn read_answer(
        mut output: impl Read,
        begin: &str,
        end: &str,
        proof: &str,
    ) -> Result<Option<String>, Missing> {
        let mut kept = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let count = match output.read(&mut buffer) {
                Ok(0) => return Err(Missing::ShellFailed),
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Missing::ShellFailed),
            };
            kept.extend_from_slice(&buffer[..count]);
            if let Some(value) = between(&String::from_utf8_lossy(&kept), begin, end) {
                let (value, proven) = value
                    .strip_suffix(proof)
                    .map_or((value.as_str(), false), |value| (value.trim_end(), true));
                return match (value.is_empty(), proven) {
                    (false, _) => Ok(Some(value.to_owned())),
                    (true, true) => Ok(None),
                    (true, false) => Err(Missing::ShellFailed),
                };
            }
            if kept.len() > MAX_OUTPUT {
                return Err(Missing::ShellFailed);
            }
        }
    }

    fn between(text: &str, begin: &str, end: &str) -> Option<String> {
        let (_, rest) = text.split_once(begin)?;
        rest.split_once(end)
            .map(|(value, _)| value.trim().to_owned())
    }

    fn finish(child: &mut dyn ChildWrapper) {
        let _ = child.start_kill();
        for _ in 0..100 {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
#[path = "token_tests.rs"]
mod tests;
