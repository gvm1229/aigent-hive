use std::fs;

use xtask::upstream;

#[test]
fn a_changed_or_missing_source_is_found() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("upstream/other");
    fs::create_dir_all(&folder).unwrap();
    // Git's own id for the six bytes of "hello" and a line break.
    let lock = "[[source]]\nname = \"other\"\nrepository = \"a/b\"\nlicense = \"MIT\"\n\
                [source.files]\n\"a.md\" = \"ce013625030ba8dba906f756967f9e9ca394464a\"\n";
    fs::write(root.path().join("upstream/lock.toml"), lock).unwrap();
    assert!(upstream::check(root.path()).unwrap_err().contains("missing"));
    fs::write(folder.join("a.md"), "hello\n").unwrap();
    upstream::check(root.path()).unwrap();
    fs::write(folder.join("a.md"), "hello\r\n").unwrap();
    assert!(upstream::check(root.path()).unwrap_err().contains("other/a.md is not what"));
}
