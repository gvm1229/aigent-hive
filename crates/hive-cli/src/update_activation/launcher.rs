//! OV170-204: which program an npm update activated.
//!
//! On Windows a running `hive.exe` cannot be overwritten. `npm install -g` moves the old
//! package aside, or leaves a copy that the launcher no longer picks, and writes the new
//! package where the launcher looks. The old program's own path can then still lead to the
//! old package. The check after the install and the hand-off to the new program follow the
//! npm launcher (`aigent-hive/bin/hive.cjs`) instead of the running image.
use super::{platform_package_name, InstallOwner};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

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

/// The native program the npm launcher of the global package tree that held `installed_from`
/// starts now, or `None` when `installed_from` is not in an npm platform package.
fn npm_launcher_target(installed_from: &Path) -> Option<PathBuf> {
    let name = installed_from.file_name()?;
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
    let umbrella = match modules.parent() {
        Some(folder) if folder.file_name() == Some(OsStr::new("aigent-hive")) => {
            folder.to_path_buf()
        }
        _ => modules.join("aigent-hive"),
    };
    umbrella_program(&umbrella, name)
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
    fn a_program_outside_an_npm_platform_package_is_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let binary = write_package(root.path(), "hive");
        assert_eq!(npm_launcher_target(&binary), None);
        assert_eq!(npm_launcher_target(Path::new("/usr/local/bin/hive")), None);
    }
}
