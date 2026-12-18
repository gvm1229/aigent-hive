//! OV170-202: every command's `--user-root` names the user's home folder.
//!
//! Agents read the `--user-root` option name and pass the Hive data folder (`~/.hive`), whose
//! `config/user-setup.yml` makes the mistake provable. Rejecting it (OV170-102) still stopped the
//! agent's work after every test install, so the entry point now corrects it to the home folder
//! for every command and prints one notice on standard error. Only a folder that is both the
//! Hive data folder of its parent and a user root of its own (`.hive/.hive/config/...`) is
//! ambiguous; that one stays an input error naming both candidates.

use crate::human_output;
use crate::user_setup::InterfaceLanguage;
use std::path::{Path, PathBuf};

const USER_SETUP: [&str; 2] = ["config", "user-setup.yml"];

/// The outcome for one `--user-root` value.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Correction {
    /// The value already names a user root, or nothing proves it wrong.
    Keep,
    /// The value named the Hive data folder; this is its home folder.
    Home { given: PathBuf, home: PathBuf },
    /// The value is a `.hive` folder that holds both setups; the caller cannot choose.
    Ambiguous { given: PathBuf, home: PathBuf },
}

fn holds_user_setup(folder: &Path) -> bool {
    folder.join(USER_SETUP[0]).join(USER_SETUP[1]).is_file()
}

/// A leading `~` is the home folder: PowerShell passes it unexpanded to native programs.
fn expand_home(value: &str, home: Option<&Path>) -> PathBuf {
    let rest = if value == "~" {
        Some("")
    } else {
        value
            .strip_prefix("~/")
            .or_else(|| value.strip_prefix("~\\"))
    };
    match (rest, home) {
        (Some(""), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(value),
    }
}

/// Classify one `--user-root` value. `current` resolves a relative value; `home` expands `~`.
pub(crate) fn classify(value: &str, current: &Path, home: Option<&Path>) -> Correction {
    let path = expand_home(value, home);
    let absolute = if path.is_absolute() {
        path
    } else {
        current.join(path)
    };
    let given = hive_core::normalize_platform_root(&absolute);
    if given.file_name() != Some(std::ffi::OsStr::new(".hive")) || !holds_user_setup(&given) {
        return Correction::Keep;
    }
    let Some(home) = given.parent().map(Path::to_path_buf) else {
        return Correction::Keep;
    };
    if holds_user_setup(&given.join(".hive")) {
        Correction::Ambiguous { given, home }
    } else {
        Correction::Home { given, home }
    }
}

fn notice(language: InterfaceLanguage, given: &Path, home: &Path) -> String {
    match language {
        InterfaceLanguage::Ko => format!(
            "안내: --user-root에 Hive 데이터 폴더 {}가 들어와 홈 폴더 {}로 고쳐 실행함. --user-root는 생략 가능(기본값은 홈 폴더)",
            given.display(),
            home.display()
        ),
        InterfaceLanguage::En => format!(
            "notice: --user-root named the Hive data folder {}; ran with the home folder {} instead. --user-root can be omitted (it defaults to the home folder)",
            given.display(),
            home.display()
        ),
    }
}

fn ambiguity(given: &Path, home: &Path) -> String {
    format!(
        "--user-root {} is ambiguous: it is the Hive data folder of {} and also holds its own nested Hive setup ({}). Pass --user-root {} (or omit --user-root) for the home folder setup",
        given.display(),
        home.display(),
        given.join(".hive").display(),
        home.display()
    )
}

/// One corrected value: the Hive data folder given and the home folder used instead.
pub(crate) type Corrected = (PathBuf, PathBuf);

/// Correct every `--user-root` value in place. Returns the error for an ambiguous value.
pub(crate) fn correct_arguments(
    arguments: &mut [String],
    current: &Path,
    home: Option<&Path>,
) -> Result<Vec<Corrected>, String> {
    let mut corrected = Vec::new();
    for index in 1..arguments.len() {
        if arguments[index - 1] != "--user-root" {
            continue;
        }
        match classify(&arguments[index], current, home) {
            Correction::Keep => {}
            Correction::Home { given, home } => {
                arguments[index] = home.display().to_string();
                corrected.push((given, home));
            }
            Correction::Ambiguous { given, home } => return Err(ambiguity(&given, &home)),
        }
    }
    Ok(corrected)
}

/// Entry-point correction for the real process. Runs before the display language is read,
/// because that read itself follows `--user-root`.
pub(crate) fn correct_process_arguments(
    arguments: &mut [String],
) -> Result<Vec<Corrected>, String> {
    if !arguments.iter().any(|argument| argument == "--user-root") {
        return Ok(Vec::new());
    }
    let Ok(current) = std::env::current_dir() else {
        return Ok(Vec::new());
    };
    let home = crate::user_install::resolve_user_root_path().ok();
    correct_arguments(arguments, &current, home.as_deref())
}

/// One notice per corrected value on standard error, so JSON on standard output stays parseable.
pub(crate) fn emit_notices(corrected: &[Corrected]) {
    for (given, home) in corrected {
        eprintln!("{}", notice(human_output::language(), given, home));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn write_setup(folder: &Path) {
        fs::create_dir_all(folder.join("config")).expect("config folder");
        fs::write(folder.join("config/user-setup.yml"), b"schema_version: 1\n")
            .expect("setup file");
    }

    #[test]
    fn dot_hive_with_setup_is_corrected_to_the_home_folder_with_a_notice() {
        let home_dir = tempdir().expect("home");
        // macOS temporary folders sit under the `/var` link; the result names the real path.
        let home = hive_core::normalize_platform_root(home_dir.path());
        write_setup(&home.join(".hive"));
        let dot_hive = home.join(".hive");
        let mut arguments = vec![
            "knowledge".to_owned(),
            "retrieve".to_owned(),
            "--user-root".to_owned(),
            dot_hive.display().to_string(),
            "--output".to_owned(),
            "json".to_owned(),
        ];
        let corrected = correct_arguments(&mut arguments, home.as_path(), None).expect("corrected");
        assert_eq!(arguments[3], home.as_path().display().to_string());
        assert_eq!(
            corrected,
            vec![(dot_hive.clone(), home.as_path().to_path_buf())]
        );
        let english = notice(InterfaceLanguage::En, &dot_hive, home.as_path());
        assert!(english.contains("Hive data folder"), "{english}");
        assert!(
            english.contains(&home.as_path().display().to_string()),
            "{english}"
        );
        let korean = notice(InterfaceLanguage::Ko, &dot_hive, home.as_path());
        assert!(
            korean.starts_with("안내: --user-root에 Hive 데이터 폴더"),
            "{korean}"
        );
    }

    #[test]
    fn home_folder_and_unproven_dot_hive_values_are_kept() {
        let home = tempdir().expect("home");
        write_setup(&home.path().join(".hive"));
        assert_eq!(
            classify(&home.path().display().to_string(), home.path(), None),
            Correction::Keep
        );
        // A `.hive` folder without setup proves nothing: keep it (setup may not exist yet).
        let other = tempdir().expect("other");
        fs::create_dir_all(other.path().join(".hive")).expect("empty .hive");
        assert_eq!(
            classify(
                &other.path().join(".hive").display().to_string(),
                other.path(),
                None
            ),
            Correction::Keep
        );
        // A folder with setup that is not named `.hive` is never touched.
        let named = home.path().join("hive-data");
        write_setup(&named);
        assert_eq!(
            classify(&named.display().to_string(), home.path(), None),
            Correction::Keep
        );
    }

    #[test]
    fn relative_and_tilde_values_resolve_before_correction() {
        let home_dir = tempdir().expect("home");
        let home = hive_core::normalize_platform_root(home_dir.path());
        write_setup(&home.join(".hive"));
        assert_eq!(
            classify(".hive", &home, None),
            Correction::Home {
                given: home.join(".hive"),
                home: home.clone()
            }
        );
        let elsewhere = tempdir().expect("elsewhere");
        for value in ["~/.hive", "~\\.hive"] {
            assert_eq!(
                classify(value, elsewhere.path(), Some(home.as_path())),
                Correction::Home {
                    given: home.as_path().join(".hive"),
                    home: home.as_path().to_path_buf()
                },
                "{value}"
            );
        }
        assert_eq!(
            classify("~", elsewhere.path(), Some(home.as_path())),
            Correction::Keep
        );
    }

    #[test]
    fn nested_setup_inside_dot_hive_stays_an_input_error_naming_both_folders() {
        let home = tempdir().expect("home");
        let dot_hive = home.path().join(".hive");
        write_setup(&dot_hive);
        write_setup(&dot_hive.join(".hive"));
        let mut arguments = vec!["--user-root".to_owned(), dot_hive.display().to_string()];
        let error = correct_arguments(&mut arguments, home.path(), None).expect_err("ambiguous");
        assert!(error.contains("is ambiguous"), "{error}");
        assert!(
            error.contains(&home.path().display().to_string()),
            "{error}"
        );
        assert_eq!(arguments[1], dot_hive.display().to_string());
    }
}
