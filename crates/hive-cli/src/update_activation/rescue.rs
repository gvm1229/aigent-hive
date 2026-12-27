//! OV170-089 3.4: `npx -y aigent-hive@latest update --confirm` replaces the global install.
//!
//! An older Hive can stop before it downloads anything (0.8.0–0.9.4 accept only a person's
//! terminal; 0.14.0–0.16.1 read setup progress first). `npx` runs the newest program from its
//! cache instead. That program must not treat the cache as its install: it updates the global
//! install (a direct install found on `PATH`, otherwise the global npm package) and then
//! finishes the user level like any update.
use super::{InstallOwner, PackageVersion};
use crate::usage::{CommandRunner, SystemCommandRunner};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// True when the running program sits in an `npx` cache (`…/_npx/<hash>/…`).
pub(super) fn in_npx_cache(executable: &Path) -> bool {
    let resolved = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.to_path_buf());
    resolved
        .components()
        .any(|part| matches!(part, Component::Normal(name) if name == "_npx"))
}

/// The global install an `npx` run replaces: a direct install on `PATH`, otherwise npm.
pub(super) fn global_owner(executable: &Path, version: &PackageVersion) -> Option<InstallOwner> {
    if !in_npx_cache(executable) {
        return None;
    }
    Some(owner_on_path(&path_folders(), version))
}

/// The program whose replacement this run finishes. An `npx` run replaces the direct install on
/// `PATH`, never the cache it runs from; looking beside itself left the replacement record behind
/// every time (OV170-421).
pub(super) fn replaced_program(executable: &Path) -> PathBuf {
    super::parse_package_version(env!("HIVE_PACKAGE_VERSION"))
        .ok()
        .and_then(|version| global_owner(executable, &version))
        .filter(|owner| matches!(owner, InstallOwner::Direct { .. }))
        .and_then(|owner| installed_program(&owner))
        .unwrap_or_else(|| executable.to_path_buf())
}

/// The folders of `PATH`. Tests name their own folders instead of changing the process.
fn path_folders() -> Vec<PathBuf> {
    #[cfg(test)]
    if let Some(folders) = TEST_PATH.with(|path| path.borrow().clone()) {
        return folders;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).collect()
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_PATH: std::cell::RefCell<Option<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// The owner of the `hive` the user actually runs: the first one on `PATH` outside the `npx`
/// cache. A direct install shadowed behind an earlier npm launcher is not that program
/// (#407 defect 13), so only the first match decides; without any match npm is the owner.
fn owner_on_path(folders: &[PathBuf], version: &PackageVersion) -> InstallOwner {
    let direct_name = if cfg!(windows) { "hive.exe" } else { "hive" };
    // npm's global launchers: `hive.cmd` on Windows, a `hive` link elsewhere.
    let names: &[&str] = if cfg!(windows) {
        &["hive.exe", "hive.cmd"]
    } else {
        &["hive"]
    };
    let first = folders
        .iter()
        .filter(|folder| !in_npx_cache(folder))
        .find(|folder| names.iter().any(|name| folder.join(name).is_file()));
    first
        .and_then(|folder| {
            let prefix = folder.parent()?;
            (folder.file_name()? == "bin"
                && folder.join(direct_name).is_file()
                && prefix
                    .join("share/aigent-hive/install-receipt.json")
                    .is_file())
            .then(|| InstallOwner::Direct {
                package_version: version.clone(),
                prefix: prefix.to_path_buf(),
            })
        })
        .unwrap_or_else(|| InstallOwner::Npm {
            package_version: version.clone(),
        })
}

/// The folder in which the updates of the global install take turns (OV170-363). While npm swaps
/// the packages its launcher is missing from `PATH`; the lock of that update then names the folder.
pub(super) fn turn_folder() -> Option<PathBuf> {
    turn_folder_on_path(&path_folders()).or_else(npm_global_folder)
}

fn turn_folder_on_path(folders: &[PathBuf]) -> Option<PathBuf> {
    let launcher = if cfg!(windows) { "hive.cmd" } else { "hive" };
    folders
        .iter()
        .filter(|folder| !in_npx_cache(folder))
        .find_map(|folder| {
            let prefix = folder.parent()?;
            let share = prefix.join("share/aigent-hive");
            if folder.file_name() == Some(std::ffi::OsStr::new("bin"))
                && share.join("install-receipt.json").is_file()
            {
                return Some(share);
            }
            let modules = if cfg!(windows) {
                folder.join("node_modules")
            } else {
                // `bin/hive` links to `<modules>/aigent-hive/bin/hive.cjs`.
                folder
                    .join(launcher)
                    .canonicalize()
                    .ok()
                    .and_then(|target| target.ancestors().nth(3).map(Path::to_path_buf))
                    .unwrap_or_else(|| prefix.join("lib/node_modules"))
            };
            let found = folder.join(launcher).is_file() || modules.join(super::turn::LOCK).exists();
            (found && modules.is_dir()).then_some(modules)
        })
}

/// Where `npm install -g` puts a first install.
fn npm_global_folder() -> Option<PathBuf> {
    let runner = SystemCommandRunner;
    let npm = runner
        .qualify(if cfg!(windows) { "npm.cmd" } else { "npm" })
        .ok()?;
    let output = runner
        .run(&npm, &["root", "-g"], Duration::from_secs(15), 16_384)
        .ok()
        .filter(|output| output.success)?;
    let folder = PathBuf::from(std::str::from_utf8(&output.stdout).ok()?.trim());
    (folder.is_absolute() && folder.is_dir()).then_some(folder)
}

/// The program the rescue owner serves after the install (#407 defect 13): the direct
/// install's own `bin/hive`, or the native program the first global npm launcher on `PATH`
/// starts. `None` when that program cannot be found, so the rescue is never verified against
/// the `npx` cache it runs from.
pub(super) fn installed_program(owner: &InstallOwner) -> Option<PathBuf> {
    program_for(owner, &path_folders())
}

fn program_for(owner: &InstallOwner, folders: &[PathBuf]) -> Option<PathBuf> {
    let native = if cfg!(windows) { "hive.exe" } else { "hive" };
    match owner {
        InstallOwner::Direct { prefix, .. } => {
            let program = prefix.join("bin").join(native);
            program.is_file().then_some(program)
        }
        InstallOwner::Npm { .. } => {
            let launcher = if cfg!(windows) { "hive.cmd" } else { "hive" };
            let folder = folders
                .iter()
                .filter(|folder| !in_npx_cache(folder))
                .find(|folder| folder.join(launcher).is_file())?;
            // Windows: `<prefix>\hive.cmd` next to `<prefix>\node_modules\aigent-hive`.
            // Elsewhere: `<prefix>/bin/hive` links to `aigent-hive/bin/hive.cjs`.
            let umbrella = if cfg!(windows) {
                folder.join("node_modules").join("aigent-hive")
            } else {
                let target = folder.join(launcher).canonicalize().ok()?;
                let umbrella = target.parent()?.parent()?.to_path_buf();
                (umbrella.file_name()? == "aigent-hive").then_some(umbrella)?
            };
            let program =
                super::launcher::umbrella_program(&umbrella, std::ffi::OsStr::new(native))?;
            program.is_file().then_some(program)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version() -> PackageVersion {
        super::super::parse_package_version("0.17.0").unwrap()
    }

    #[test]
    fn an_npx_cache_is_recognised_and_a_global_install_is_not() {
        assert!(in_npx_cache(Path::new(
            "/home/u/.npm/_npx/1a2b/node_modules/@aigent-hive/linux-x64/bin/hive"
        )));
        assert!(!in_npx_cache(Path::new(
            "/usr/lib/node_modules/aigent-hive/node_modules/@aigent-hive/linux-x64/bin/hive"
        )));
        assert!(global_owner(Path::new("/usr/local/bin/hive"), &version()).is_none());
    }

    #[test]
    fn a_direct_install_on_path_wins_and_npm_is_the_fallback() {
        let temporary = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "hive.exe" } else { "hive" };
        let npx = temporary.path().join("_npx/abc/node_modules/.bin");
        std::fs::create_dir_all(&npx).unwrap();
        std::fs::write(npx.join(name), b"cache").unwrap();
        assert!(matches!(
            owner_on_path(std::slice::from_ref(&npx), &version()),
            InstallOwner::Npm { .. }
        ));
        let prefix = temporary.path().join("direct");
        std::fs::create_dir_all(prefix.join("bin")).unwrap();
        std::fs::create_dir_all(prefix.join("share/aigent-hive")).unwrap();
        std::fs::write(prefix.join("bin").join(name), b"direct").unwrap();
        std::fs::write(prefix.join("share/aigent-hive/install-receipt.json"), b"{}").unwrap();
        match owner_on_path(&[npx, prefix.join("bin")], &version()) {
            InstallOwner::Direct { prefix: found, .. } => assert_eq!(found, prefix),
            InstallOwner::Npm { .. } => panic!("the direct install on PATH is the owner"),
        }
    }

    /// OV170-421: the rescue finishes the replacement of the direct install, not of its own cache.
    #[test]
    fn a_rescue_finishes_the_replacement_of_the_direct_install_it_replaced() {
        let temporary = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "hive.exe" } else { "hive" };
        let cached = temporary
            .path()
            .join("_npx/abc/node_modules/@aigent-hive/x/bin")
            .join(name);
        let direct = temporary.path().join("direct");
        let program = direct.join("bin").join(name);
        for (path, bytes) in [
            (&cached, "cache"),
            (&program, "direct"),
            (&direct.join("share/aigent-hive/install-receipt.json"), "{}"),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let on_path = |folders: Vec<PathBuf>| {
            TEST_PATH.with(|path| *path.borrow_mut() = Some(folders));
            let found = (replaced_program(&cached), replaced_program(&program));
            TEST_PATH.with(|path| *path.borrow_mut() = None);
            found
        };
        // An ordinary update finishes its own replacement, whatever `PATH` says.
        assert_eq!(
            on_path(vec![direct.join("bin")]),
            (program.clone(), program.clone())
        );
        assert_eq!(on_path(Vec::new()), (cached.clone(), program.clone()));
    }

    #[test]
    fn a_rescue_takes_turns_in_the_folder_of_the_install_it_replaces() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let npx = root.join("_npx/abc/node_modules/.bin");
        std::fs::create_dir_all(npx.join("node_modules")).unwrap();
        std::fs::write(npx.join("hive.cmd"), b"cache").unwrap();
        let (npm, modules) = if cfg!(windows) {
            (root.join("npm"), root.join("npm/node_modules"))
        } else {
            (root.join("npm/bin"), root.join("npm/lib/node_modules"))
        };
        std::fs::create_dir_all(&npm).unwrap();
        std::fs::create_dir_all(&modules).unwrap();
        let direct = root.join("direct");
        std::fs::create_dir_all(direct.join("bin")).unwrap();
        std::fs::create_dir_all(direct.join("share/aigent-hive")).unwrap();
        std::fs::write(direct.join("share/aigent-hive/install-receipt.json"), b"{}").unwrap();
        let folders = [npx, npm, direct.join("bin")];
        assert_eq!(
            turn_folder_on_path(&folders),
            Some(direct.join("share/aigent-hive"))
        );
        // An update of the npm install runs, so its launcher is missing for a moment.
        std::fs::write(modules.join(super::super::turn::LOCK), b"").unwrap();
        assert_eq!(turn_folder_on_path(&folders), Some(modules));
        assert_eq!(turn_folder_on_path(&folders[..1]), None);
    }

    // #407 결함 13 재현
    /// The first `hive` on `PATH` is the global npm launcher; a direct install shadowed
    /// behind it is not the program the user runs and must not be chosen as the rescue owner.
    #[cfg(unix)]
    #[test]
    fn issue_407_defect_13_an_npm_launcher_earlier_on_path_wins_over_a_shadowed_direct_install() {
        let temporary = tempfile::tempdir().unwrap();
        // Global npm prefix: bin/hive is a symlink to the package launcher.
        let npm_prefix = temporary.path().join("npm-global");
        let launcher = npm_prefix.join("lib/node_modules/aigent-hive/bin/hive.cjs");
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, b"#!/usr/bin/env node").unwrap();
        std::fs::create_dir_all(npm_prefix.join("bin")).unwrap();
        std::os::unix::fs::symlink(&launcher, npm_prefix.join("bin/hive")).unwrap();
        // An older direct install later on PATH.
        let direct = temporary.path().join("direct");
        std::fs::create_dir_all(direct.join("bin")).unwrap();
        std::fs::create_dir_all(direct.join("share/aigent-hive")).unwrap();
        std::fs::write(direct.join("bin/hive"), b"direct").unwrap();
        std::fs::write(direct.join("share/aigent-hive/install-receipt.json"), b"{}").unwrap();
        match owner_on_path(&[npm_prefix.join("bin"), direct.join("bin")], &version()) {
            InstallOwner::Npm { .. } => {}
            InstallOwner::Direct { prefix, .. } => panic!(
                "the shadowed direct install {} was chosen over the npm hive first on PATH",
                prefix.display()
            ),
        }
    }

    // #407 결함 13 재현
    /// Windows: an `npx` rescue whose first `hive` on `PATH` is a direct install defers the
    /// locked `hive.exe` of that install; with the npm `hive.cmd` first it does not.
    #[cfg(windows)]
    #[test]
    fn issue_407_defect_13_windows_rescue_defers_only_for_a_direct_owner() {
        let temporary = tempfile::tempdir().unwrap();
        let expected: hive_update::SemVersion = env!("CARGO_PKG_VERSION").parse().unwrap();
        let target = super::super::parse_package_version(env!("CARGO_PKG_VERSION")).unwrap();
        let npx = temporary.path().join("_npx/abc/node_modules/.bin");
        std::fs::create_dir_all(&npx).unwrap();
        std::fs::write(npx.join("hive.cmd"), b"cache").unwrap();
        let direct = temporary.path().join("direct");
        std::fs::create_dir_all(direct.join("bin")).unwrap();
        std::fs::create_dir_all(direct.join("share/aigent-hive")).unwrap();
        std::fs::write(direct.join("bin/hive.exe"), b"direct").unwrap();
        std::fs::write(direct.join("share/aigent-hive/install-receipt.json"), b"{}").unwrap();
        let npm_prefix = temporary.path().join("npm-global");
        std::fs::create_dir_all(&npm_prefix).unwrap();
        std::fs::write(npm_prefix.join("hive.cmd"), b"@echo off").unwrap();
        let owner = owner_on_path(
            &[npx.clone(), direct.join("bin"), npm_prefix.clone()],
            &target,
        );
        assert!(super::super::rescue_defers_loaded_image(
            Some(&owner),
            &target,
            &expected
        ));
        let owner = owner_on_path(&[npx, npm_prefix, direct.join("bin")], &target);
        assert!(!super::super::rescue_defers_loaded_image(
            Some(&owner),
            &target,
            &expected
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_rescue_program_is_the_global_install_not_the_cache() {
        let temporary = tempfile::tempdir().unwrap();
        let (scope, platform) = super::super::platform_package_name()
            .unwrap()
            .split_once('/')
            .unwrap();
        // Global npm prefix: bin/hive links to the umbrella launcher; the platform package is
        // nested in the umbrella.
        let prefix = temporary.path().join("npm-global");
        let umbrella = prefix.join("lib/node_modules/aigent-hive");
        std::fs::create_dir_all(umbrella.join("bin")).unwrap();
        std::fs::write(umbrella.join("bin/hive.cjs"), b"#!/usr/bin/env node").unwrap();
        let package = umbrella.join("node_modules").join(scope).join(platform);
        std::fs::create_dir_all(package.join("bin")).unwrap();
        std::fs::write(package.join("package.json"), b"{}").unwrap();
        std::fs::write(package.join("bin/hive"), b"global hive").unwrap();
        std::fs::create_dir_all(prefix.join("bin")).unwrap();
        std::os::unix::fs::symlink(umbrella.join("bin/hive.cjs"), prefix.join("bin/hive")).unwrap();
        let npx = temporary.path().join("_npx/abc/node_modules/.bin");
        std::fs::create_dir_all(&npx).unwrap();
        std::fs::write(npx.join("hive"), b"cache").unwrap();
        let npm = InstallOwner::Npm {
            package_version: version(),
        };
        let found = program_for(&npm, &[npx.clone(), prefix.join("bin")]).unwrap();
        assert_eq!(
            found.canonicalize().unwrap(),
            package.join("bin/hive").canonicalize().unwrap()
        );
        // Only the cache on PATH: no global program, so nothing to verify against.
        assert!(program_for(&npm, &[npx]).is_none());
        let direct = temporary.path().join("direct");
        std::fs::create_dir_all(direct.join("bin")).unwrap();
        std::fs::write(direct.join("bin/hive"), b"direct").unwrap();
        let owner = InstallOwner::Direct {
            package_version: version(),
            prefix: direct.clone(),
        };
        assert_eq!(program_for(&owner, &[]), Some(direct.join("bin/hive")));
    }
}
