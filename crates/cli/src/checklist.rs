//! Shows a checklist in the user's browser and waits for the answers.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

use hive_checklist::{Checklist, Choice, Sheet, serve};
use hive_core::{Language, Settings};

use crate::hive_home;

pub fn ask(file: &Path, open: bool) -> Result<(), String> {
    show(file, open, Settings::read(&hive_home()?)?.language.unwrap_or(Language::En))?;
    Ok(())
}

/// Serves the page until the user presses the finish button.
pub fn show(file: &Path, open: bool, language: Language) -> Result<Sheet, String> {
    // The page shows where the answers are, so the path must make sense anywhere.
    let file = &std::path::absolute(file).map_err(|e| e.to_string())?;
    let list = Checklist::read(file)?;
    let sheet = Sheet::open(&list, file)?;
    let language = language.pick("en", "ko");
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    // The system seeds each `RandomState`, so other programs cannot guess the address.
    let secret = format!("{:016x}{:016x}", random(), random());
    let url = format!("http://{address}/{secret}/");
    println!("Page: {url}\nAnswers: {}", sheet.path.display());
    if open && let Err(error) = browser(&url) {
        eprintln!("hive: could not open a browser, so open the page yourself: {error}");
    }
    let sheet = serve(listener, &secret, language, list, sheet)?;
    println!(
        "Finished: {} yes, {} no, {} postponed",
        sheet.count(Choice::Yes),
        sheet.count(Choice::No),
        sheet.count(Choice::Postponed)
    );
    Ok(sheet)
}

fn random() -> u64 {
    RandomState::new().hash_one(0)
}

fn browser(url: &str) -> Result<(), String> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
    };
    command.arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
}
