//! A separate Hive process that a session start leaves behind and never waits for.
use std::path::Path;

/// Runs `program <words> --user-root <user_root>` and goes on at once.
///
/// The process must not hold the output of a hook open: the host would wait for it. Windows
/// hands every inheritable handle to a child unless that is turned off, which the standard
/// library cannot do yet.
#[cfg(windows)]
pub(crate) fn spawn(program: &Path, words: &[&str], user_root: &Path) -> Result<(), String> {
    use winsafe::{co, CreateProcess, STARTUPINFO};
    let program = program.to_str().ok_or("program path")?;
    let root = user_root.to_str().ok_or("user root path")?;
    // A closing backslash would escape the quote after it.
    let end = root.len() - root.trim_end_matches('\\').len();
    let line = format!(
        "\"{program}\" {} --user-root \"{root}{}\"",
        words.join(" "),
        "\\".repeat(end)
    );
    CreateProcess(
        Some(program),
        Some(&line),
        None,
        None,
        false,
        co::CREATE::NO_WINDOW,
        &[],
        // Another folder would be locked while the process runs.
        Some(root),
        &mut STARTUPINFO::default(),
    )
    .map(drop)
    .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
pub(crate) fn spawn(program: &Path, words: &[&str], user_root: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new(program)
        .args(words)
        .arg("--user-root")
        .arg(user_root)
        .current_dir(user_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Closing the terminal of the session does not end it.
        .process_group(0)
        .spawn()
        .map(drop)
        .map_err(|error| error.to_string())
}
