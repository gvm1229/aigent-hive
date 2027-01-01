use std::fs;

use hive_guard::{Fate, Protected, key_files};

#[test]
fn a_protected_file_can_be_brought_back() {
    let home = tempfile::tempdir().unwrap();
    let (file, copies) = (home.path().join("orders.db"), home.path().join("copies"));
    fs::write(&file, "orders").unwrap();
    let protected = Protected::new(&file, &copies).unwrap();
    assert_eq!(protected.fate(), Fate::Same);
    fs::write(&file, "broken").unwrap();
    assert_eq!(protected.fate(), Fate::Changed);
    let aside = protected.restore(&copies).unwrap().unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "orders");
    assert_eq!(fs::read_to_string(aside).unwrap(), "broken");
    fs::remove_file(&file).unwrap();
    assert_eq!(protected.fate(), Fate::Gone);
    assert_eq!(protected.restore(&copies).unwrap(), None);
    assert_eq!(protected.fate(), Fate::Same);
    assert!(Protected::new(home.path(), &copies).is_err());
}

#[test]
fn a_file_with_keys_is_watched_and_never_copied() {
    let home = tempfile::tempdir().unwrap();
    let copies = home.path().join("copies");
    for name in [".env", "server.pem", "id_ed25519"] {
        fs::write(home.path().join(name), "KEY=1").unwrap();
        let protected = Protected::new(&home.path().join(name), &copies).unwrap();
        assert!(!protected.has_copy(&copies) && !copies.exists(), "{name}");
        fs::write(home.path().join(name), "KEY=2").unwrap();
        assert_eq!(protected.fate(), Fate::Changed);
        assert!(protected.restore(&copies).is_err());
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
        fs::write(file, "").unwrap();
    }
    let found = key_files(root.path());
    let names: Vec<String> = found
        .iter()
        .map(|file| file.strip_prefix(root.path()).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(names, [".env", "a/b/.env", "web/.env.local"]);
}
