//! The part of Hive that runs inside a host, where there is one.

use std::fs;
use std::path::{Path, PathBuf};

use hive_hosts::Host;

use crate::{Computer, files};

/// Its files with their full paths. Empty for a host that runs none.
fn wanted(computer: &Computer, host: &Host, folder: &Path) -> Vec<(PathBuf, String)> {
    let Some(module) = &host.module else { return Vec::new() };
    let place = computer.skills_folder(host, folder).join(&module.folder);
    let program = computer.hook_program();
    let all = module.files(&program.to_string_lossy(), &computer.hive.to_string_lossy());
    all.into_iter().map(|(path, text)| (place.join(path), text)).collect()
}

pub(crate) fn write(computer: &Computer, host: &Host, folder: &Path) -> Result<(), String> {
    let all = wanted(computer, host, folder);
    // A folder of that name without Hive's own file belongs to somebody else.
    if let Some((first, text)) = all.first() {
        let taken = first.ancestors().nth(2).is_some_and(|place| place.exists());
        let name = text.lines().find(|line| line.contains("\"name\"")).unwrap_or_default();
        if taken && !files::read(first)?.contains(name) {
            return Ok(());
        }
    }
    for (file, text) in all {
        if files::read(&file)? != text {
            files::write(&file, &text)?;
        }
    }
    Ok(())
}

pub(crate) fn current(computer: &Computer, host: &Host, folder: &Path) -> Result<bool, String> {
    let mut all = wanted(computer, host, folder).into_iter();
    all.try_fold(true, |same, (file, text)| Ok(same && files::read(&file)? == text))
}

pub(crate) fn remove(computer: &Computer, host: &Host, folder: &Path) -> Result<(), String> {
    for (file, _) in wanted(computer, host, folder) {
        if file.exists() {
            fs::remove_file(&file).map_err(|e| files::at(&file, e))?;
        }
        // Fails when the user put more files there, which then stay.
        for folder in file.ancestors().skip(1).take(2) {
            let _ = fs::remove_dir(folder);
        }
    }
    Ok(())
}
