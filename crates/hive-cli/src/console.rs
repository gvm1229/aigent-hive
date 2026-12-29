//! All output of the program (OV170-451). `println!` and its relatives panic when a write fails,
//! for example when the reader closed the pipe early (`hive doctor | head -c 10`). Output goes
//! through here instead: after the first failed write a stream is dropped and the command
//! carries on, so no work stops midway. A closed reader is nothing to report. Any other error,
//! such as a full disk, is reported by [`finish`].

use std::fmt;
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// The first write error that was not a closed reader.
static FAILURE: OnceLock<String> = OnceLock::new();
static OUT_DROPPED: AtomicBool = AtomicBool::new(false);
static ERR_DROPPED: AtomicBool = AtomicBool::new(false);

/// A writer that never fails, for code that writes to the console while it works.
pub(crate) struct Console<W> {
    inner: W,
    name: &'static str,
    dropped: &'static AtomicBool,
}

pub(crate) fn stdout() -> Console<io::StdoutLock<'static>> {
    Console {
        inner: io::stdout().lock(),
        name: "standard output",
        dropped: &OUT_DROPPED,
    }
}

pub(crate) fn stderr() -> Console<io::StderrLock<'static>> {
    Console {
        inner: io::stderr().lock(),
        name: "standard error",
        dropped: &ERR_DROPPED,
    }
}

impl<W: Write> Console<W> {
    fn settle<T>(&mut self, result: io::Result<T>, instead: T) -> io::Result<T> {
        match result {
            Err(error) if error.kind() != io::ErrorKind::Interrupted => {
                self.dropped.store(true, Ordering::Relaxed);
                if error.kind() != io::ErrorKind::BrokenPipe {
                    let _ = FAILURE.set(format!("cannot write {}: {error}", self.name));
                }
                Ok(instead)
            }
            other => other,
        }
    }
}

impl<W: Write> Write for Console<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.dropped.load(Ordering::Relaxed) {
            return Ok(bytes.len());
        }
        let result = self.inner.write(bytes);
        self.settle(result, bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.dropped.load(Ordering::Relaxed) {
            return Ok(());
        }
        let result = self.inner.flush();
        self.settle(result, ())
    }
}

/// What `out!` and `outln!` call.
#[cfg_attr(test, allow(clippy::print_stdout))]
pub(crate) fn print(text: fmt::Arguments<'_>) {
    // Unit tests keep the capture of the test harness, which only the standard macros reach.
    #[cfg(test)]
    std::print!("{text}");
    #[cfg(not(test))]
    let _ = stdout().write_fmt(text);
}

/// What `errln!` calls.
#[cfg_attr(test, allow(clippy::print_stderr))]
pub(crate) fn report(text: fmt::Arguments<'_>) {
    #[cfg(test)]
    std::eprint!("{text}");
    #[cfg(not(test))]
    let _ = stderr().write_fmt(text);
}

/// Whether the exit code of this command is its answer to a host, as for every hook Hive
/// registers and every other host protocol. It only decides [`finish`]; what a command prints
/// stays with `human_output::machine_protocol`.
pub(crate) fn answers_a_host(arguments: &[String]) -> bool {
    let word = |index: usize| arguments.get(index).map(String::as_str);
    crate::human_output::machine_protocol(arguments)
        || matches!(
            (word(0), word(1)),
            (Some("knowledge"), Some("prompt-context" | "rule-reminder"))
                | (Some("session"), Some("title-hook"))
                | (Some("msg"), Some("hook"))
        )
        || matches!(
            (word(0), word(1), word(2)),
            (
                Some("run"),
                Some("auto-handoff" | "open-work"),
                Some("hook")
            )
        )
        || ((word(0), word(1)) == (Some("project"), Some("sync"))
            && arguments.iter().any(|argument| argument == "--hook"))
}

/// The end of a run. A write error other than a closed reader is named once, and a command
/// that succeeded then ends with the internal error code, unless `keep_code` is set.
pub(crate) fn finish(code: ExitCode, keep_code: bool) -> ExitCode {
    // The standard library ignores an error of its own flush at exit.
    let _ = stdout().flush();
    let Some(failure) = FAILURE.get() else {
        return code;
    };
    report(format_args!("error: {failure}\n"));
    if code == ExitCode::SUCCESS && !keep_code {
        ExitCode::from(10)
    } else {
        code
    }
}

/// `print!` that cannot panic.
macro_rules! out {
    ($($text:tt)*) => {
        $crate::console::print(format_args!($($text)*))
    };
}

/// `println!` that cannot panic.
macro_rules! outln {
    () => {
        $crate::console::print(format_args!("\n"))
    };
    ($($text:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($text)*)))
    };
}

/// `eprintln!` that cannot panic.
macro_rules! errln {
    () => {
        $crate::console::report(format_args!("\n"))
    };
    ($($text:tt)*) => {
        $crate::console::report(format_args!("{}\n", format_args!($($text)*)))
    };
}

#[cfg(test)]
mod tests {
    use super::answers_a_host;
    use serde_json::Value;
    use std::path::Path;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace()
            .take_while(|word| !word.contains('>') && !word.starts_with('|'))
            .map(str::to_owned)
            .collect()
    }

    fn json_commands(value: &Value, found: &mut Vec<Vec<String>>) {
        match value {
            Value::Object(map) => {
                if let Some(line) = map.get("command").and_then(Value::as_str) {
                    found.extend(line.strip_prefix("hive ").map(words));
                }
                map.values().for_each(|value| json_commands(value, found));
            }
            Value::Array(list) => list.iter().for_each(|value| json_commands(value, found)),
            _ => {}
        }
    }

    /// Every `hive` command a file of the plugin registers with a host: a `command` of a JSON
    /// manifest, a line of a capture script, or an argument list of the hooks module.
    fn plugin_commands(folder: &Path, found: &mut Vec<Vec<String>>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "skills" && name != "assets" {
                    plugin_commands(&path, found);
                }
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                json_commands(&serde_json::from_str(&text).unwrap(), found);
            } else if path.extension().is_none() {
                found.extend(
                    text.lines()
                        .filter_map(|line| line.strip_prefix("hive "))
                        .map(words),
                );
            } else if path.extension().is_some_and(|extension| extension == "ts")
                && !name.contains(".test.")
            {
                for list in text.split("['hive', ").skip(1) {
                    let list = &list[..list.find(']').unwrap()];
                    found.push(words(&list.replace(['\'', ','], "")));
                }
            }
        }
    }

    #[test]
    fn every_registered_hook_command_keeps_its_exit_code() {
        let plugin =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../harness/plugins/aigent-hive");
        let mut found = Vec::new();
        plugin_commands(&plugin, &mut found);
        assert!(found.len() > 20, "{found:?}");
        // Hive writes these two into project host files itself.
        found.push(words("msg hook --host claude"));
        found.push(words("policy hook --host claude"));
        let missed: Vec<_> = found
            .iter()
            .filter(|command| !answers_a_host(command))
            .collect();
        assert!(missed.is_empty(), "add to answers_a_host: {missed:?}");
        for ordinary in ["doctor", "project sync --check", "run auto-handoff save"] {
            assert!(!answers_a_host(&words(ordinary)), "{ordinary}");
        }
    }
}
