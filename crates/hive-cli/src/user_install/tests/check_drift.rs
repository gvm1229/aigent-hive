//! OV170-424: `hive install --validate` accepts what the user wrote outside the Hive block of a
//! shared file. A real difference is named with its path and the next step.
use super::uninstall_repair::{everything, guidance_file, installed};
use super::*;

fn run(
    home: &Path,
    operation: UserOperation,
    hosts: &[UserHost],
    mode: UserMode,
    runner: &EveryHostRunner,
) -> ActionResult {
    let command = UserCommandArguments {
        hosts: hosts.to_vec(),
        mode,
        user_root: home.canonicalize().expect("canonical root"),
    };
    execute_command(operation, &command, runner)
}

fn check(home: &Path, hosts: &[UserHost], runner: &EveryHostRunner) -> ActionResult {
    run(
        home,
        UserOperation::Install,
        hosts,
        UserMode::Validate,
        runner,
    )
}

fn host_sets() -> Vec<Vec<UserHost>> {
    let mut sets = EVERY_HOST.map(|host| vec![host]).to_vec();
    sets.push(EVERY_HOST.to_vec());
    sets
}

/// `installed` itself writes a line below the block of every host after the install.
#[test]
fn lines_of_the_user_around_the_block_are_not_drift() {
    for hosts in host_sets() {
        let (temporary, runner) = installed(&hosts);
        let home = temporary.path();
        let before = everything(home);
        let below = check(home, &hosts, &runner);
        assert_eq!(below.exit_code, 0, "{hosts:?}: {}", below.message);
        for host in &hosts {
            let path = guidance_file(home, *host);
            let text = [b"Above.\n".to_vec(), fs::read(&path).expect("text")].concat();
            fs::write(&path, text).expect("line above");
        }
        let above = check(home, &hosts, &runner);
        assert_eq!(above.exit_code, 0, "{hosts:?}: {}", above.message);
        for host in &hosts {
            let path = guidance_file(home, *host);
            let text = fs::read(&path).expect("text");
            fs::write(&path, &text["Above.\n".len()..]).expect("restore");
        }
        assert_eq!(everything(home), before, "a check changes nothing");
    }
}

/// A changed block, a missing block and a changed Hive file are drift. Each is named, the
/// install record is not blamed for the user's own lines, and the named step ends it.
#[test]
fn real_drift_names_its_path_and_the_step_that_ends_it() {
    for host in EVERY_HOST {
        for case in ["block", "no-block", "plugin-file"] {
            let (temporary, runner) = installed(&[host]);
            let home = temporary.path();
            let guidance = guidance_file(home, host);
            let text = String::from_utf8(fs::read(&guidance).expect("text")).expect("UTF-8");
            let end = std::str::from_utf8(USER_MARKER_END).expect("marker");
            let path = match case {
                "block" => {
                    let changed = text.replace(end, &format!("changed inside\n{end}"));
                    fs::write(&guidance, changed).expect("edit");
                    guidance.clone()
                }
                "no-block" => {
                    fs::write(&guidance, "Only mine.\n").expect("edit");
                    guidance.clone()
                }
                _ => {
                    let file = home.join(plugin_file(host, PRODUCT_UPDATE));
                    fs::remove_file(&file).expect("missing Hive file");
                    file
                }
            };
            let named = portable(path.strip_prefix(home).expect("below the home"));
            let result = check(home, &[host], &runner);
            let context = format!("{host:?} {case}: {}", result.message);
            assert_ne!(result.exit_code, 0, "{context}");
            assert!(result.message.contains(&named), "{context}");
            if case != "plugin-file" {
                assert_eq!(result.exit_code, 5, "{context}");
                assert!(!result.message.contains(".hive/install/"), "{context}");
                let next = result.next_action.expect("next step");
                assert!(next.contains("`hive update`"), "{context}: {next}");
            }
            let update = run(
                home,
                UserOperation::Update,
                &[host],
                UserMode::Apply,
                &runner,
            );
            assert_eq!(update.exit_code, 0, "{context}: {}", update.message);
            let after = check(home, &[host], &runner);
            assert_eq!(after.exit_code, 0, "{context}: {}", after.message);
        }
    }
}

/// OV170-423: an install goes on without a guide it may neither read nor move, and says so.
#[test]
fn an_install_past_a_stuck_guide_names_it() {
    let (temporary, runner) = installed(&[UserHost::Claude]);
    let home = temporary.path();
    let guide = home.join(backup::skipped::DISCORD_GUIDE);
    fs::create_dir_all(guide.parent().expect("folder")).expect("folder");
    fs::write(&guide, b"old guide").expect("guide");
    let Some(denied) = backup::skipped::NoRead::stuck(&guide) else {
        return;
    };
    let result = run(
        home,
        UserOperation::Install,
        &[UserHost::Claude],
        UserMode::Apply,
        &runner,
    );
    assert_eq!(result.exit_code, 0, "{}", result.message);
    assert!(result.message.contains(backup::skipped::DISCORD_GUIDE));
    drop(denied);
    assert_eq!(fs::read(&guide).expect("guide"), b"old guide");
}
