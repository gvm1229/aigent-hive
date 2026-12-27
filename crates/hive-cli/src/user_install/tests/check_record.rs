//! OV170-421: a cut-off write of the record of `hive update --check` is ended by the next install
//! or update, and a check that is saving right now is left alone.
use super::uninstall_repair::installed;
use super::*;

const RECORD: &str = ".hive/runtime/update-check.json";

/// Dates the folder back, like one that a killed check left an hour ago.
fn age(folder: &Path) {
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES on a folder needs FILE_FLAG_BACKUP_SEMANTICS.
        options.access_mode(0x100).custom_flags(0x0200_0000);
    }
    #[cfg(unix)]
    options.read(true);
    let past = SystemTime::now() - Duration::from_secs(3600);
    options
        .open(folder)
        .and_then(|folder| folder.set_modified(past))
        .expect("older folder");
}

/// A record that is there stays, and one that was moved aside comes back.
#[test]
fn an_install_or_update_ends_a_cut_off_check_record_only() {
    for operation in [UserOperation::Install, UserOperation::Update] {
        for (current, kept) in [(None, "old"), (Some("new"), "new"), (Some("old"), "old")] {
            for live in [true, false] {
                let (temporary, runner) = installed(&[UserHost::Claude]);
                let home = temporary.path();
                let record = home.join(RECORD);
                let claim = home
                    .join(".hive/runtime")
                    .join(claim_name(Path::new(RECORD)));
                fs::create_dir_all(&claim).expect("claim");
                fs::write(claim.join("claimed.bin"), "old").expect("old record");
                if let Some(text) = current {
                    fs::write(&record, text).expect("record");
                }
                if !live {
                    age(&claim);
                }
                let result = apply_to(home, operation, &[UserHost::Claude], &runner);
                let context = format!("{operation:?} {current:?} {live}: {}", result.message);
                assert_eq!(result.exit_code, 0, "{context}");
                assert_eq!(claim.exists(), live, "{context}");
                let now = fs::read_to_string(&record).ok();
                if live {
                    assert_eq!(now.as_deref(), current, "{context}");
                    let old = fs::read(claim.join("claimed.bin")).expect("claimed");
                    assert_eq!(old, b"old", "{context}");
                } else {
                    assert_eq!(now.as_deref(), Some(kept), "{context}");
                    let root = open_user_root(home).expect("root");
                    let before = now.as_deref().map(str::as_bytes);
                    replace_user_setup_file(&root, Path::new(RECORD), before, Some(b"next"))
                        .expect("the next check saves its record");
                }
            }
        }
    }
}
