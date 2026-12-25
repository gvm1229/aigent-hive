use super::*;

const BYTES: &[u8] = b"the program of this version";

fn program(home: &Path, bytes: &[u8]) -> MongodbProgram {
    let digest = hive_core::sha256_digest(bytes);
    MongodbProgram::with_digest(home, digest.strip_prefix("sha256:"))
}

fn names(program: &MongodbProgram) -> usize {
    fs::read_dir(&program.folder).map_or(0, Iterator::count)
}

/// SB-52.
#[test]
fn only_the_expected_program_is_stored_and_an_update_replaces_it() {
    let home = tempfile::tempdir().unwrap();
    let old = program(home.path(), b"older");
    assert_eq!(old.verified().unwrap_err(), CloudError::ProgramMissing);
    old.install(|_, _| Ok(b"older".to_vec())).unwrap();

    let new = program(home.path(), BYTES);
    // After an update of Hive the older program no longer counts.
    assert_eq!(new.verified().unwrap_err(), CloudError::ProgramMissing);
    let refused = new.install(|_, _| Ok(b"something else".to_vec()));
    assert_eq!(refused.unwrap_err(), CloudError::ProgramChanged);
    let offline = new.install(|_, _| Err(CloudError::Offline));
    assert_eq!(offline.unwrap_err(), CloudError::Offline);
    // A failed update leaves what was there and no half file.
    assert_eq!((names(&new), old.verified().is_ok()), (1, true));

    new.install(|url, limit| {
        assert!(url.starts_with("https://github.com/gvm1229/aigent-hive/releases/download/v"));
        assert!(url.contains("/aigent-hive-cloud-mongodb-") && limit == MAX_BYTES);
        Ok(BYTES.to_vec())
    })
    .unwrap();
    assert_eq!(fs::read(new.verified().unwrap()).unwrap(), BYTES);
    assert_eq!(
        (names(&new), old.verified()),
        (1, Err(CloudError::ProgramMissing))
    );
    new.install(|_, _| panic!("it is already here")).unwrap();

    fs::write(new.verified().unwrap(), b"changed").unwrap();
    assert_eq!(new.verified().unwrap_err(), CloudError::ProgramChanged);
    new.install(|_, _| Ok(BYTES.to_vec())).unwrap();
    assert!(new.verified().is_ok());

    fs::write(new.folder.join("keep"), "x").unwrap();
    new.remove().unwrap();
    new.remove().unwrap();
    assert_eq!(
        (names(&new), new.verified()),
        (1, Err(CloudError::ProgramMissing))
    );
}

#[cfg(unix)]
#[test]
fn a_link_is_not_the_program_and_others_get_no_rights() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let program = program(home.path(), BYTES);
    program.install(|_, _| Ok(BYTES.to_vec())).unwrap();
    let path = program.verified().unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let real = home.path().join("real");
    fs::rename(&path, &real).unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert_eq!(program.verified().unwrap_err(), CloudError::ProgramChanged);
}

#[test]
fn a_plain_address_is_never_asked() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    assert!(download(&url, 10).is_err());
    assert!(listener.accept().is_err());
}

#[test]
fn a_build_without_a_digest_never_downloads() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(MongodbProgram::new(home.path()).digest.as_deref(), EXPECTED);
    for digest in [None, Some(""), Some("../../../../etc")] {
        let program = MongodbProgram::with_digest(home.path(), digest);
        let result = program.install(|_, _| panic!("nothing to compare with"));
        assert_eq!(result.unwrap_err(), CloudError::ProgramUnavailable);
        assert_eq!(
            program.verified().unwrap_err(),
            CloudError::ProgramUnavailable
        );
        program.remove().unwrap();
    }
}
