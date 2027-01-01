//! Repository tooling. `cargo xtask check` is what CI and people run.

pub mod licences;
pub mod models;
pub mod package;
pub mod structure;
pub mod upstream;

use std::path::Path;
use std::process::Command;

/// Runs a program in `root` and turns a non-zero exit into an error.
pub fn run(root: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    println!("> {program} {}", args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|error| format!("cannot start {program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {} failed: {status}", args.join(" ")))
    }
}

/// Runs a program in `root` and returns its standard output.
pub fn output(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let result = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot start {program}: {error}"))?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        return Err(format!("{program} {} failed: {stderr}", args.join(" ")));
    }
    String::from_utf8(result.stdout).map_err(|error| error.to_string())
}
