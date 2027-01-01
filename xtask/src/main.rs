use std::path::Path;
use std::process::ExitCode;

use xtask::{models, output, package, run, structure, upstream};

const USAGE: &str = "usage: cargo xtask <check | structure | version | package PROGRAMS OUT | models | upstream check | upstream update>";

fn main() -> ExitCode {
    // Asked for now and not when this was built: two checkouts may share one build folder.
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR").to_owned());
    let root = Path::new(&here).parent().expect("xtask sits inside the repository");
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["check"] => check(root),
        ["structure"] => structure::check(root),
        ["upstream", "check"] => upstream::check(root),
        ["upstream", "update"] => upstream::update(root),
        ["models"] => models::update(root),
        ["version"] => version(root).map(|version| println!("{version}")),
        ["package", programs, out] => version(root)
            .and_then(|v| package::package(root, &v, Path::new(programs), Path::new(out))),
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
    upstream::check(root)?;
    run(root, "cargo", &["fmt", "--all", "--check"])?;
    run(root, "cargo", &["shear"])?;
    run(root, "cargo", &["clippy", "--workspace", "--all-targets", "--locked"])?;
    run(root, "cargo", &["test", "--workspace", "--locked", "--quiet"])
}

/// The product version, as Cargo reads it.
fn version(root: &Path) -> Result<String, String> {
    let id = output(root, "cargo", &["pkgid", "--package", "hive"])?;
    let version = id.trim().rsplit(['#', '@']).next().unwrap_or_default();
    Ok(version.to_owned())
}
