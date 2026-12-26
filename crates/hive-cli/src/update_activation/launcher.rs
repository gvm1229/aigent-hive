//! OV170-204: which program an npm update activated.
//!
//! On Windows a running `hive.exe` cannot be overwritten. `npm install -g` moves the old
//! package aside, or leaves a copy that the launcher no longer picks, and writes the new
//! package where the launcher looks. The old program's own path can then still lead to the
//! old package. The check after the install and the hand-off to the new program follow the
//! npm launcher (`aigent-hive/bin/hive.cjs`) instead of the running image.
use super::{platform_package_name, InstallOwner};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

/// The program the install owner serves after the install.
///
/// `running` is the running program's path as the update received it; `installed_from` is
/// that path resolved before the install. Only a global npm install is followed through the
/// launcher; a direct install replaces its program in place, and the `npx` rescue checks the
/// program it runs.
pub(super) fn activated_program(
    running: &Path,
    installed_from: Option<&Path>,
    owner: &InstallOwner,
    rescue: bool,
) -> PathBuf {
    let Some(installed_from) = installed_from else {
        return running.to_path_buf();
    };
    if rescue || !matches!(owner, InstallOwner::Npm { .. }) {
        return running.to_path_buf();
    }
    let program =
        npm_launcher_target(installed_from).unwrap_or_else(|| installed_from.to_path_buf());
    // Keep the caller's spelling while the running path still leads to the same program.
    if running
        .canonicalize()
        .is_ok_and(|resolved| resolved == program)
    {
        running.to_path_buf()
    } else {
        program
    }
}

/// The program at the place `running` was started from: what another update left there while
/// this process was starting or waiting (OV170-363).
///
/// The caller's spelling stays while it still leads to that program.
pub(super) fn settled(running: &Path) -> PathBuf {
    let resolved = running
        .canonicalize()
        .unwrap_or_else(|_| running.to_path_buf());
    let place = original_place(&resolved);
    let program = npm_launcher_target(&place).unwrap_or(place);
    if program == resolved {
        running.to_path_buf()
    } else {
        program
    }
}

/// `path` before npm moved its package aside (`aigent-hive` to `.aigent-hive-1a2B3c4D`, a platform
/// package in the same way) or before the program was removed. Linux shows both in the path of a
/// running program, the second as `hive (deleted)`.
fn original_place(path: &Path) -> PathBuf {
    let retired = |name: &str| {
        let (_, platform) = platform_package_name().ok()?.split_once('/')?;
        ["aigent-hive", platform].into_iter().find(|package| {
            name.strip_prefix('.')
                .and_then(|name| name.strip_prefix(package))
                .and_then(|name| name.strip_prefix('-'))
                .is_some_and(|random| {
                    random.len() == 8 && random.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
        })
    };
    path.components()
        .map(|part| match (part, part.as_os_str().to_str()) {
            (Component::Normal(_), Some(name)) => OsString::from(
                retired(name).unwrap_or_else(|| name.strip_suffix(" (deleted)").unwrap_or(name)),
            ),
            _ => part.as_os_str().to_owned(),
        })
        .collect()
}

/// The folder in which updates of the install of `program` take turns: npm's folder of global
/// packages, or the Hive folder of a direct install. An update replaces neither.
pub(super) fn turn_folder(program: &Path) -> Option<PathBuf> {
    let program = program
        .canonicalize()
        .unwrap_or_else(|_| program.to_path_buf());
    if let Some(umbrella) = npm_umbrella(&program) {
        return umbrella.parent().map(Path::to_path_buf);
    }
    let bin = program.parent()?;
    let share = bin.parent()?.join("share/aigent-hive");
    (bin.file_name()? == "bin" && share.is_dir()).then_some(share)
}

/// The native program the npm launcher of the global package tree that held `installed_from`
/// starts now, or `None` when `installed_from` is not in an npm platform package.
fn npm_launcher_target(installed_from: &Path) -> Option<PathBuf> {
    umbrella_program(&npm_umbrella(installed_from)?, installed_from.file_name()?)
}

/// Where the `aigent-hive` package of the global tree with this native program belongs.
pub(super) fn npm_umbrella(installed_from: &Path) -> Option<PathBuf> {
    let package = installed_from.parent()?.parent()?;
    let (scope, platform) = platform_package_name().ok()?.split_once('/')?;
    let scope_folder = package.parent()?;
    let modules = scope_folder.parent()?;
    if package.file_name() != Some(OsStr::new(platform))
        || scope_folder.file_name() != Some(OsStr::new(scope))
        || modules.file_name() != Some(OsStr::new("node_modules"))
    {
        return None;
    }
    // The platform package sits inside the umbrella package (nested) or next to it (hoisted).
    Some(match modules.parent() {
        Some(folder) if folder.file_name() == Some(OsStr::new("aigent-hive")) => {
            folder.to_path_buf()
        }
        _ => modules.join("aigent-hive"),
    })
}

/// The native program the npm launcher of the `aigent-hive` package at `umbrella` starts.
pub(super) fn umbrella_program(umbrella: &Path, name: &OsStr) -> Option<PathBuf> {
    let (scope, platform) = platform_package_name().ok()?.split_once('/')?;
    // Node resolves `<scope>/<platform>` from `aigent-hive/bin`: the umbrella's own
    // node_modules first, then the node_modules folder that holds the umbrella. Each part is
    // joined on its own so that a verbatim Windows path (`\\?\C:\…`) stays valid.
    [
        umbrella.join("node_modules"),
        umbrella.parent()?.to_path_buf(),
    ]
    .into_iter()
    .map(|folder| folder.join(scope).join(platform))
    .find(|candidate| candidate.join("package.json").is_file())
    .map(|candidate| candidate.join("bin").join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn platform_parts() -> (&'static str, &'static str) {
        platform_package_name()
            .expect("supported test platform")
            .split_once('/')
            .expect("scoped platform package")
    }

    fn write_package(folder: &Path, name: &str) -> PathBuf {
        let binary = folder.join("bin").join(name);
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, b"hive").unwrap();
        std::fs::write(folder.join("package.json"), b"{}").unwrap();
        binary
    }

    #[test]
    fn the_launcher_prefers_the_nested_package_over_a_hoisted_copy() {
        let root = tempfile::tempdir().unwrap();
        let (scope, platform) = platform_parts();
        let modules = root.path().join("node_modules");
        let hoisted = write_package(&modules.join(scope).join(platform), "hive");
        assert_eq!(npm_launcher_target(&hoisted), Some(hoisted.clone()));
        let nested = write_package(
            &modules
                .join("aigent-hive/node_modules")
                .join(scope)
                .join(platform),
            "hive",
        );
        assert_eq!(npm_launcher_target(&hoisted), Some(nested.clone()));
        assert_eq!(npm_launcher_target(&nested), Some(nested));
    }

    #[test]
    fn a_program_that_npm_moved_aside_leads_to_the_one_in_its_place() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let (scope, platform) = platform_parts();
        let modules = root.join("node_modules");
        let inner = Path::new("node_modules").join(scope).join(platform);
        let live = write_package(&modules.join("aigent-hive").join(&inner), "hive");
        let moved = write_package(&modules.join(".aigent-hive-1a2B3c4D").join(&inner), "hive");
        assert_eq!(settled(&moved), live);
        assert_eq!(settled(&live), live);
        // Linux names the removed image of a running program this way.
        let removed = modules
            .join(".aigent-hive-ZZZZ0000")
            .join(&inner)
            .join("bin/hive (deleted)");
        assert_eq!(settled(&removed), live);
        assert_eq!(turn_folder(&live), Some(modules.clone()));
        // While npm unpacks, the package is not there yet; its place still is.
        std::fs::remove_dir_all(modules.join("aigent-hive")).unwrap();
        assert_eq!(settled(&removed), live);
        assert_eq!(turn_folder(&live), Some(modules));

        let direct = root.join("direct/bin/hive");
        assert_eq!(turn_folder(&direct), None);
        std::fs::create_dir_all(root.join("direct/share/aigent-hive")).unwrap();
        assert_eq!(settled(&root.join("direct/bin/hive (deleted)")), direct);
        assert_eq!(
            turn_folder(&direct),
            Some(root.join("direct").join("share/aigent-hive"))
        );
    }

    #[test]
    fn a_program_outside_an_npm_platform_package_is_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let binary = write_package(root.path(), "hive");
        assert_eq!(npm_launcher_target(&binary), None);
        assert_eq!(npm_launcher_target(Path::new("/usr/local/bin/hive")), None);
    }
}
