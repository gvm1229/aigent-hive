//! The only way an integration test starts Hive (OV170-323).

use std::path::Path;
use std::process::Command;

thread_local! {
    /// The test harness runs each test on its own thread, so the folder is deleted when the
    /// test ends.
    static HOME: tempfile::TempDir = tempfile::Builder::new()
        .prefix("hive-integration-home-")
        .tempdir()
        .expect("disposable home for an integration test");
}

/// The Hive program with every user-level folder in a disposable home. A test that needs its
/// own home folder sets `HOME` and `USERPROFILE` again; the other folders stay disposable.
pub fn hive() -> Command {
    HOME.with(|home| isolated(home.path()))
}

fn isolated(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hive"));
    command.env("HOME", home).env("USERPROFILE", home);
    for (name, place) in [
        ("APPDATA", "AppData/Roaming"),
        ("LOCALAPPDATA", "AppData/Local"),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_STATE_HOME", ".local/state"),
        ("XDG_CACHE_HOME", ".cache"),
        ("NPM_CONFIG_PREFIX", "npm-prefix"),
        ("NPM_CONFIG_CACHE", "npm-cache"),
    ] {
        let folder = home.join(place);
        std::fs::create_dir_all(&folder).expect("disposable user-level folder");
        command.env(name, folder);
    }
    // `hive doctor` and a finished setup may ask the login shell for the bot token (OV170-418). A
    // test reads only the profiles of its disposable home: these names lead a shell elsewhere.
    for name in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "GEMINI_CLI_HOME",
        "ZDOTDIR",
        "BASH_ENV",
        "ENV",
    ] {
        command.env_remove(name);
    }
    if cfg!(unix) {
        command.env("SHELL", "/bin/sh");
    }
    command
}
