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

/// The end of a run. A write error other than a closed reader is named once, and a command
/// that succeeded then ends with the internal error code. `keep_code` is for hooks and other
/// host protocols, whose exit code is their answer to the host.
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
