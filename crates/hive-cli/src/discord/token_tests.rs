//! Fake tokens and stand-in shells only: nothing here reads a real profile or calls Discord.
use super::*;

/// A token-shaped fake value; it opens nothing.
fn fake_token() -> String {
    format!("{}.{}.{}", "F".repeat(26), "k".repeat(6), "e_-".repeat(13))
}

#[test]
fn the_environment_comes_first_and_the_login_shell_is_asked_only_without_it() {
    let token = fake_token();
    let found = find_with(
        |name| (name == "HIVE_DISCORD_BOT_TOKEN").then(|| token.clone()),
        || panic!("a value in the environment never starts a shell"),
    )
    .unwrap();
    assert_eq!(
        (found.value.as_str(), found.source),
        (token.as_str(), Source::Environment)
    );
    assert!(!format!("{found:?}").contains(&token));
    for empty in [None, Some(" \n".to_owned())] {
        let found = find_with(|_| empty, || Ok(Some(token.clone())));
        assert_eq!(state(&found), "login-shell");
        assert_eq!(found.unwrap().value, token);
    }
}

#[test]
fn every_missing_token_keeps_its_reason_and_a_wrong_shape_is_named() {
    for (answer, name) in [
        (Ok(None), "not-set"),
        (Ok(Some("  ".to_owned())), "not-set"),
        (Ok(Some("not a token".to_owned())), "invalid"),
        (Err(Missing::NoShell), "no-shell"),
        (Err(Missing::ShellTimedOut), "shell-timed-out"),
        (Err(Missing::ShellFailed), "shell-failed"),
    ] {
        assert_eq!(state(&find_with(|_| None, || answer)), name);
        for korean in [true, false] {
            assert_ne!(describe(name, korean), describe("unknown-name", korean));
        }
    }
}

/// Only the background monitor asks a shell; a command in a terminal reads its environment.
#[test]
fn other_commands_look_only_at_their_own_environment() {
    assert!(!BACKGROUND.load(Ordering::Relaxed));
    assert_eq!(resolve("HIVE_TEST_NAME_NOBODY_SETS"), None);
    assert_eq!(latest(), None);
}

#[cfg(unix)]
mod shell {
    use super::super::login_shell::ask_with;
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    const LONG: Duration = Duration::from_secs(30);

    /// A stand-in shell: `profile` runs first, then the command that Hive passes with `-c`.
    fn shell(folder: &Path, profile: &str) -> PathBuf {
        let path = folder.join("shell");
        std::fs::write(
            &path,
            format!("#!/bin/sh\n[ \"$1 $2 $3\" = \"-i -l -c\" ] || exit 9\n{profile}\neval \"$4\"\necho goodbye\n"),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn ask(profile: &str, timeout: Duration) -> Result<Option<String>, Missing> {
        let folder = crate::test_tempdir();
        ask_with(&shell(folder.path(), profile), Some(folder.path()), timeout)
    }

    #[test]
    fn a_token_in_the_profile_is_read_without_the_other_output_of_the_profile() {
        let token = fake_token();
        let export = format!("export HIVE_DISCORD_BOT_TOKEN='{token}'");
        assert_eq!(ask(&export, LONG), Ok(Some(token.clone())));
        // Text before, on the same line and on the error output, and a profile that stops on errors.
        let noisy = format!(
            "set -e\necho hello\necho HIVE_DISCORD_BOT_TOKEN=wrong\n{export}\necho warning >&2\nprintf 'no line end '"
        );
        assert_eq!(ask(&noisy, LONG), Ok(Some(token)));
        // Set, but not exported: programs started from a terminal do not see it either.
        assert_eq!(ask("HIVE_DISCORD_BOT_TOKEN=x", LONG), Ok(None));
        assert_eq!(ask("export HIVE_DISCORD_BOT_TOKEN=", LONG), Ok(None));
        assert_eq!(ask("set -e", LONG), Ok(None));
    }

    #[test]
    fn a_slow_or_failing_shell_ends_in_time_with_its_reason() {
        let begun = Instant::now();
        assert_eq!(
            ask("sleep 60", Duration::from_millis(300)),
            Err(Missing::ShellTimedOut)
        );
        assert!(begun.elapsed() < Duration::from_secs(20));
        assert_eq!(ask("exit 3", LONG), Err(Missing::ShellFailed));
        assert_eq!(ask("exec true", LONG), Err(Missing::ShellFailed));
        // A profile that never stops printing is cut off, not kept in memory.
        assert_eq!(ask("exec yes", LONG), Err(Missing::ShellFailed));
        assert_eq!(
            ask_with(Path::new("/nonexistent/shell"), None, LONG),
            Err(Missing::NoShell)
        );
    }

    /// OV170-418: what a sandbox holds back must not read as "there is no token".
    #[test]
    fn an_empty_answer_counts_only_from_a_shell_that_could_look() {
        // The profile and the marks work, but no other program starts.
        let folder = crate::test_tempdir();
        let program = folder.path().join("shell");
        std::fs::write(
            &program,
            "#!/bin/sh\neval \"$(printf '%s' \"$4\" | sed 's|/usr/bin/env|/nonexistent/env|g')\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            ask_with(&program, Some(folder.path()), LONG),
            Err(Missing::ShellFailed)
        );

        // A profile file that this user may not read. The superuser reads every file.
        let folder = crate::test_tempdir();
        let closed = folder.path().join(".zshenv");
        std::fs::write(&closed, "").unwrap();
        let asked = |profile: &str| {
            let program = shell(folder.path(), profile);
            ask_with(&program, Some(folder.path()), LONG)
        };
        assert_eq!(asked(""), Ok(None));
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&closed).is_err() {
            assert_eq!(asked(""), Err(Missing::ShellFailed));
            let token = fake_token();
            let export = format!("export HIVE_DISCORD_BOT_TOKEN={token}");
            assert_eq!(asked(&export), Ok(Some(token)));
        }
    }

    /// A program that the profile leaves running holds the output open; the answer does not wait.
    #[test]
    fn a_program_left_running_by_the_profile_does_not_delay_the_answer() {
        let token = fake_token();
        let begun = Instant::now();
        let profile = format!("sleep 25 &\nexport HIVE_DISCORD_BOT_TOKEN={token}");
        assert_eq!(ask(&profile, LONG), Ok(Some(token)));
        assert!(begun.elapsed() < Duration::from_secs(20));
    }

    /// The command line that other programs can see names the variable, never the value.
    #[test]
    fn the_shell_gets_no_token_in_its_arguments_or_environment() {
        let folder = crate::test_tempdir();
        let seen = folder.path().join("seen");
        let token = fake_token();
        let profile = format!(
            "{{ echo \"$@\"; env; }} > '{}'\nexport HIVE_DISCORD_BOT_TOKEN={token}",
            seen.display()
        );
        let program = shell(folder.path(), &profile);
        assert_eq!(
            ask_with(&program, Some(folder.path()), LONG),
            Ok(Some(token.clone()))
        );
        let seen = std::fs::read_to_string(seen).unwrap();
        assert!(seen.contains("printenv HIVE_DISCORD_BOT_TOKEN"), "{seen}");
        assert!(seen.contains("HIVE_READING_PROFILE=1"), "{seen}");
        assert!(!seen.contains(&token));
    }
}
