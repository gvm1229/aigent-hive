use super::*;

const KEY: &str = "sb_secret_TESTONLY-value_123";

#[test]
fn a_secret_never_shows_itself() {
    let secret = Secret::new(KEY.into());
    assert_eq!(format!("{secret:?}"), "<hidden>");
    assert_eq!(secret.expose(), KEY);
}

#[test]
fn every_store_problem_has_its_own_code() {
    let codes: std::collections::BTreeSet<_> = [
        CredentialError::Unavailable,
        CredentialError::Refused,
        CredentialError::Invalid,
    ]
    .map(CredentialError::code)
    .into();
    assert_eq!(codes.len(), 3);
}

#[test]
fn a_name_separates_homes_and_projects_without_naming_the_folder() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let name = |root: &Path, target| CredentialName::new(root, "supabase", target);
    let one = name(first.path(), "a");
    assert_eq!(one, name(first.path(), "a"));
    assert_ne!(one, name(second.path(), "a"));
    assert_ne!(one, name(first.path(), "b"));
    let folder = first.path().file_name().unwrap().to_string_lossy();
    assert!(!one.0.contains(&*folder));
}

fn round_trip(store: &dyn CredentialStore) {
    let home = tempfile::tempdir().unwrap();
    let name = CredentialName::new(home.path(), "test", "round-trip");
    assert!(store.load(&name).unwrap().is_none());
    store.save(&name, &Secret::new("first".into())).unwrap();
    store.save(&name, &Secret::new(KEY.into())).unwrap();
    let loaded = store
        .load(&name)
        .unwrap()
        .map(|key| key.expose().to_owned());
    // Clean up before any assertion can stop the test.
    let removed = store.remove(&name);
    assert_eq!(loaded.as_deref(), Some(KEY));
    removed.unwrap();
    store.remove(&name).unwrap();
    assert!(store.load(&name).unwrap().is_none());
}

/// Uses the real store with a random test name and removes it again. macOS and Linux may show
/// an unlock window, so they run it only on request.
#[test]
#[cfg_attr(
    not(windows),
    ignore = "may ask to unlock the desktop credential store"
)]
fn the_system_store_saves_replaces_and_removes() {
    round_trip(&SystemStore);
}

#[cfg(target_os = "linux")]
mod linux_only {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    #[test]
    fn the_agreed_file_is_for_its_owner_only() {
        let home = tempfile::tempdir().unwrap();
        let store = OwnerFileStore::after_consent(home.path());
        round_trip(&store);

        let name = CredentialName::new(home.path(), "supabase", "a");
        store.save(&name, &Secret::new(KEY.into())).unwrap();
        let folder = home.path().join(".hive/runtime/cloud/keys");
        let files: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&folder), mode(&files[0])), (0o700, 0o600));

        std::fs::set_permissions(&files[0], std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(store.load(&name).unwrap_err(), CredentialError::Invalid);
        std::fs::remove_file(&files[0]).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", &files[0]).unwrap();
        assert_eq!(store.load(&name).unwrap_err(), CredentialError::Invalid);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            store.save(&name, &Secret::new(KEY.into())),
            Err(CredentialError::Refused)
        );
    }

    #[test]
    fn the_tool_gets_the_key_on_its_input_and_cannot_hang() {
        let shell = Path::new("/bin/sh");
        let wait = Duration::from_secs(10);
        let answer = linux::run(shell, &["-c", "cat"], Some(KEY), wait).unwrap();
        assert!(answer.success && !answer.complained);
        assert_eq!(answer.output, KEY.as_bytes());
        let answer = linux::run(shell, &["-c", "echo no >&2; exit 1"], None, wait).unwrap();
        assert!(!answer.success && answer.complained);
        let short = Duration::from_millis(100);
        assert_eq!(
            linux::run(shell, &["-c", "exec sleep 30"], None, short).err(),
            Some(CredentialError::Refused)
        );
    }
}
