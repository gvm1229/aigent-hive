//! Commands that set Hive up, shown in words.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use hive_setup::{Computer, Finding, Import};

use crate::{hive_home, home};

pub fn install() -> Result<(), String> {
    hive_setup::install(&computer()?)?;
    doctor()
}

pub fn uninstall() -> Result<(), String> {
    hive_setup::uninstall(&computer()?)?;
    println!("Hive is out of every host. Your data is still in {}.", hive_home()?.display());
    Ok(())
}

pub fn doctor() -> Result<(), String> {
    let mut problems = 0;
    for finding in hive_setup::doctor(&computer()?) {
        match finding {
            Finding::Good(text) => println!("ok       {text}"),
            Finding::Note(text) => println!("note     {text}"),
            Finding::Problem(text) => {
                problems += 1;
                println!("PROBLEM  {text}");
            }
        }
    }
    if problems == 0 { Ok(()) } else { Err(format!("{problems} to fix")) }
}

pub fn backup() -> Result<(), String> {
    println!("{}", hive_setup::backup(&computer()?)?.display());
    Ok(())
}

pub fn import(file: &Path, yes: bool) -> Result<(), String> {
    let at = |error: String| format!("{}: {error}", file.display());
    let text = fs::read_to_string(file).map_err(|e| at(e.to_string()))?;
    let import = Import::parse(&text).map_err(at)?;
    let computer = computer()?;
    for step in import.plan(&computer)? {
        println!("{step}");
    }
    if yes {
        println!("Done. Backup: {}", import.apply(&computer)?.display());
    } else {
        println!("Nothing has changed yet. Add --yes to do this.");
    }
    Ok(())
}

fn computer() -> Result<Computer<'static>, String> {
    Ok(Computer {
        home: home()?,
        hive: hive_home()?,
        program: env::current_exe().map_err(|e| e.to_string())?,
        windows: cfg!(windows),
        variable: &|name| env::var_os(name),
        now: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
    })
}
