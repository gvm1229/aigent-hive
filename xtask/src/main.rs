use std::path::Path;
use std::process::ExitCode;

use xtask::{run, structure};

const USAGE: &str = "usage: cargo xtask <check | structure>";

fn main() -> ExitCode {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits inside the repository");
    let task = std::env::args().nth(1);
    let result = match task.as_deref() {
        Some("check") => check(root),
        Some("structure") => structure::check(root),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Everything a pull request must pass, cheapest first.
fn check(root: &Path) -> Result<(), String> {
    structure::check(root)?;
    run(root, "cargo", &["fmt", "--all", "--check"])?;
    run(root, "cargo", &["shear"])?;
    run(root, "cargo", &["clippy", "--workspace", "--all-targets", "--locked"])?;
    run(root, "cargo", &["test", "--workspace", "--locked", "--quiet"])
}
