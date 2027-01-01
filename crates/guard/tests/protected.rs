use std::fs;

use hive_guard::{Fate, Vault, key_files};

#[test]
fn a_protected_file_can_be_brought_back() {
    let home = tempfile::tempdir().unwrap();
    let (file, folder) = (home.path().join("orders.db"), home.path().join("vault"));
    let open = || Vault::open(&folder).unwrap();
    fs::write(&file, "orders").unwrap();
    open().add(&file, false, true).unwrap();
    let one = open().files.remove(0);
    assert_eq!(one.fate(), Fate::Same);
    for broken in ["broken", "broken again"] {
        fs::write(&file, broken).unwrap();
        assert_eq!(one.fate(), Fate::Changed);
        assert!(open().add(&file, false, true).is_err(), "the good copy stays");
        let aside = open().restore(&one).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "orders");
        assert_eq!(fs::read_to_string(aside).unwrap(), broken);
    }
    assert!(home.path().join("orders.db.before-restore-1").is_file());
    fs::remove_file(&file).unwrap();
    assert_eq!(one.fate(), Fate::Gone);
    assert_eq!(open().restore(&one).unwrap(), None);
    assert!(open().add(home.path(), false, true).is_err());

    fs::write(&file, "new").unwrap();
    open().add(&file, true, true).unwrap();
    let one = open().files.remove(0);
    assert_eq!(one.fate(), Fate::Same);
    let last = open().remove(&one).unwrap().unwrap();
    assert_eq!(fs::read_to_string(last).unwrap(), "new");
    assert!(open().files.is_empty());
}

#[test]
fn a_file_with_keys_is_watched_and_never_copied() {
    let home = tempfile::tempdir().unwrap();
    for name in [".env", "server.pem", "id_ed25519", ".npmrc", "secrets.json"] {
        let (file, folder) = (home.path().join(name), home.path().join("vault"));
        fs::write(&file, "KEY=1").unwrap();
        let mut vault = Vault::open(&folder).unwrap();
        vault.add(&file, false, true).unwrap();
        let one = vault.files.last().unwrap();
        assert!(!vault.has_copy(one), "{name}");
        fs::write(&file, "KEY=2").unwrap();
        assert_eq!(one.fate(), Fate::Changed);
        assert!(vault.restore(one).is_err());
    }
}

#[test]
fn files_with_keys_are_found_in_a_project() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        ".env",
        ".env.example",
        "web/.env.local",
        "a/b/.env",
        "a/b/c/.env",
        "node_modules/x/.env",
        "environment.ts",
    ] {
        let file = root.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "KEY=1").unwrap();
    }
    let large = root.path().join(".cache");
    fs::create_dir(&large).unwrap();
    for number in 0..2100 {
        fs::write(large.join(number.to_string()), "").unwrap();
    }
    let found = key_files(root.path());
    // A large folder hides nothing.
    let names: Vec<String> = found
        .iter()
        .map(|file| file.strip_prefix(root.path()).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(names, [".env", "a/b/.env", "web/.env.local"]);
}

#[cfg(unix)]
#[test]
fn a_file_is_known_behind_a_link() {
    let home = tempfile::tempdir().unwrap();
    let (real, link) = (home.path().join("real"), home.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    fs::write(real.join("a.db"), "1").unwrap();
    let mut vault = Vault::open(&home.path().join("vault")).unwrap();
    vault.add(&real.join("a.db"), false, true).unwrap();
    let files = [vault.files.remove(0).path];
    assert!(hive_guard::is_one_of(&link.join("a.db"), home.path(), &files));
    let guarded = hive_guard::Guarded { home: home.path(), kept: &files, locked: &[], hidden: &[] };
    assert!(hive_guard::danger("rm link/*.db", home.path(), guarded, &|_| true).is_some());
}
