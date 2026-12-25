use super::*;

const HOSTS: [UserHost; 3] = [UserHost::Codex, UserHost::Claude, UserHost::Antigravity];

fn command(root: &Path, hosts: &[UserHost]) -> UserCommandArguments {
    UserCommandArguments {
        hosts: hosts.to_vec(),
        mode: UserMode::Validate,
        user_root: root.canonicalize().expect("root"),
    }
}

fn valid(host: UserHost) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "ValidateHiveUser",
        status: "success",
        exit_code: 0,
        code: "hive.user-install-valid",
        message: "user installation is valid".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"host": host.as_str()})),
    }
}

fn silent(host: UserHost) -> InstallError {
    InstallError::Verification(format!(
        "{} structured state probe `plugin list --json` failed: usage sensor timed out",
        host.as_str()
    ))
}

fn drifted() -> InstallError {
    InstallError::Verification("user installation drift detected at 1 path(s)".to_owned())
}

/// Every combination of the three states over one, two and three hosts.
#[test]
fn only_all_valid_hosts_make_a_success() {
    let folder = tempfile::tempdir().unwrap();
    for count in 1..=3_usize {
        let hosts = &HOSTS[..count];
        for combination in 0..3_usize.pow(u32::try_from(count).unwrap()) {
            let state = |host: UserHost| {
                let place = HOSTS.iter().position(|known| *known == host).unwrap();
                ["valid", "unverified", "invalid"]
                    [combination / 3_usize.pow(u32::try_from(place).unwrap()) % 3]
            };
            let result = judge(
                UserOperation::Install,
                &command(folder.path(), hosts),
                |host| match state(host) {
                    "valid" => Ok(valid(host)),
                    "unverified" => Err(silent(host)),
                    _ => Err(drifted()),
                },
                |_| true,
            );
            let states = hosts.iter().map(|host| state(*host)).collect::<Vec<_>>();
            let single = count == 1;
            let expected = if states.contains(&"invalid") {
                (5, "hive.user-install-verification-failed")
            } else if states.contains(&"unverified") {
                (
                    5,
                    if single {
                        "hive.user-install-unverified"
                    } else {
                        "hive.user-install-multi-host-unverified"
                    },
                )
            } else if single {
                (0, "hive.user-install-valid")
            } else {
                (0, "hive.user-install-multi-host-valid")
            };
            assert_eq!((result.exit_code, result.code), expected, "{states:?}");
            assert_eq!(result.exit_code == 0, result.status == "success");
            let data = result.data.expect("data");
            for host in hosts {
                assert_eq!(data["host_states"][host.as_str()], state(*host));
            }
            assert_eq!(
                data["host_states"].as_object().unwrap().len(),
                count,
                "a host that was not requested is not part of the check"
            );
            if states.contains(&"unverified") {
                let named = hosts
                    .iter()
                    .filter(|host| state(**host) == "unverified")
                    .map(|host| host.as_str())
                    .collect::<Vec<_>>();
                assert_eq!(data["unverified_hosts"], json!(named));
            } else {
                assert!(data["unverified_hosts"].is_null());
            }
        }
    }
}

#[test]
fn an_invalid_host_keeps_its_failure_and_the_hosts_found_valid_before_it() {
    let folder = tempfile::tempdir().unwrap();
    let result = judge(
        UserOperation::Update,
        &command(folder.path(), &HOSTS),
        |host| match host {
            UserHost::Claude => Err(InstallError::Conflict("changed".to_owned())),
            _ => Ok(valid(host)),
        },
        |_| true,
    );
    assert_eq!(
        (result.exit_code, result.code),
        (3, "hive.user-install-conflict")
    );
    assert_eq!(
        result.message,
        "multi-host operation failed for claude after completed hosts [codex]: changed"
    );
    let data = result.data.unwrap();
    assert_eq!(data["completed_hosts"], json!(["codex"]));
    assert_eq!(data["failed_host"], "claude");
    assert_eq!(data["host_states"]["antigravity"], "valid");
}

/// Each cause has its own label and one step that ends it.
#[test]
fn every_cause_names_its_reason_and_one_next_step() {
    let folder = tempfile::tempdir().unwrap();
    let missing = "codex executable is unavailable; user installation was not changed";
    let locked = "cannot open SKILL.md: being used by another process. (os error 32)";
    for (error, label, next) in [
        (
            missing,
            "host-program-missing",
            "reinstall codex, then run `hive update`",
        ),
        (
            locked,
            "host-files-locked",
            "close codex, then run `hive update`",
        ),
        (
            silent(UserHost::Codex).message(),
            "host-not-answering",
            "open codex once and check that it works, then run `hive update`",
        ),
    ] {
        let result = judge(
            UserOperation::Install,
            &command(folder.path(), &[UserHost::Codex]),
            |_| Err(InstallError::Unsupported(error.to_owned())),
            |_| false,
        );
        assert_eq!(result.exit_code, 5, "{label}");
        assert!(result.message.starts_with("could not check codex ("));
        assert_eq!(result.next_action.as_deref(), Some(next));
        assert_eq!(
            result.data.unwrap()["unverified_causes"],
            json!({"codex": label})
        );
    }
    // One sentence per cause and language, each naming `hive update` once.
    for cause in [
        Cause::FilesLocked,
        Cause::ProgramMissing,
        Cause::Interrupted,
        Cause::RefreshPending,
        Cause::NoAnswer,
    ] {
        for korean in [true, false] {
            assert_eq!(cause.next("claude", korean).matches("`hive ").count(), 1);
            assert_ne!(cause.sentence(korean), "");
        }
    }
}

#[test]
fn a_skipped_host_is_judged_by_its_state_now() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    std::fs::create_dir_all(root.join(".hive/install")).unwrap();
    let missing = "claude executable is unavailable; user installation was not changed";
    pending_host::park(root, SelectedHost::Claude, missing, "").unwrap();
    let check = |found: bool| {
        let result = judge(
            UserOperation::Install,
            &command(root, &[UserHost::Codex, UserHost::Claude]),
            |host| {
                assert_eq!(host, UserHost::Codex, "a skipped host is not probed");
                Ok(valid(host))
            },
            move |_| found,
        );
        assert_eq!(result.exit_code, 5);
        assert!(
            result.message.ends_with("; valid: codex"),
            "{}",
            result.message
        );
        result.data.unwrap()["unverified_causes"]["claude"].clone()
    };
    assert_eq!(check(false), "host-program-missing");
    // The program is back: reinstalling it again would not help, the update does.
    assert_eq!(check(true), "pending-host-refresh");
    // A skipped host the user did not ask about does not change the answer.
    let only_codex = judge(
        UserOperation::Install,
        &command(root, &[UserHost::Codex]),
        |host| Ok(valid(host)),
        |_| true,
    );
    assert_eq!(only_codex.exit_code, 0);
}

#[test]
fn a_setup_check_with_an_unchecked_host_is_not_a_success() {
    let folder = tempfile::tempdir().unwrap();
    let selected = [SelectedHost::Codex, SelectedHost::Claude];
    let mut result = valid(UserHost::Codex);
    result.code = "hive.user-setup-valid";
    settle_setup(folder.path(), &selected, &mut result);
    assert_eq!(
        (result.exit_code, result.code),
        (0, "hive.user-setup-valid")
    );
    let reason = host_failure_reason(folder.path(), silent(UserHost::Claude).message());
    crate::user_setup::mark_unverified_hosts(&mut result, &[(SelectedHost::Claude, reason)]);
    settle_setup(folder.path(), &selected, &mut result);
    assert_eq!(
        (result.status, result.exit_code, result.code),
        ("verification-failed", 5, "hive.user-setup-unverified")
    );
    assert_eq!(
        result.data.unwrap()["host_states"],
        json!({"codex": "valid", "claude": "unverified"})
    );
}
