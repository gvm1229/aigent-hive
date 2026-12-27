//! OV170-389: a plugin the user turned off in Antigravity delivers no Skill, as in Codex and
//! Claude, while an update still accepts it and keeps it off.
use super::*;

/// How `agy plugin list` describes the registered Hive plugin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Listed {
    On,
    Off,
    /// The `--json` array without the flag: Hive cannot read it.
    WithoutFlag,
    /// The `imports` object of an older `agy`, which never has the flag.
    ImportsWithoutFlag,
}

fn installed(listed: Listed) -> (tempfile::TempDir, AntigravityRunner) {
    let temporary = tempdir().expect("tempdir");
    let root = temporary.path();
    write_operational_setup(root, &["antigravity"]);
    let setup = root.join(".hive/config/user-setup.yml");
    let every_skill = fs::read_to_string(&setup).expect("setup").replace(
        "  mode: individual\n  selected:\n    - setup-hive\n    - hive-update\n",
        "  mode: all\n",
    );
    fs::write(&setup, every_skill).expect("setup with every Skill");
    let runner = AntigravityRunner::new(root);
    let install = args(root, UserHost::Antigravity, UserMode::Apply);
    execute(UserOperation::Install, &install, &runner).expect("install");
    *runner.listed_1_5_enabled.lock().expect("1.5") = match listed {
        Listed::On | Listed::WithoutFlag => Some(true),
        Listed::Off => Some(false),
        Listed::ImportsWithoutFlag => None,
    };
    *runner.listed_1_5_omits_flag.lock().expect("flag") = listed == Listed::WithoutFlag;
    (temporary, runner)
}

/// The plugins a project command relies on while `agy` answers like this.
pub(crate) fn plugins_seen_with(listed: Listed) -> hive_render::skill_delivery::VerifiedPlugins {
    let (temporary, runner) = installed(listed);
    project_plugin_files_seen_by(temporary.path(), &runner).unwrap_or_default()
}

#[test]
fn only_a_plugin_that_is_not_turned_off_delivers_skills() {
    for (listed, delivers, unconfirmed) in [
        (Listed::On, true, false),
        (Listed::Off, false, false),
        (Listed::WithoutFlag, false, false),
        (Listed::ImportsWithoutFlag, true, true),
    ] {
        let seen = plugins_seen_with(listed);
        assert_eq!(seen.hosts.contains("antigravity"), delivers, "{listed:?}");
        assert_eq!(
            seen.unconfirmed.contains("antigravity"),
            unconfirmed,
            "{listed:?}"
        );
    }
}

/// `hive install --validate` answers like it does for Codex and Claude; the check inside setup
/// and update still accepts the user's choice.
#[test]
fn a_check_of_a_plugin_that_is_turned_off_is_no_success() {
    for (listed, code) in [
        (Listed::On, "hive.user-install-valid"),
        (Listed::Off, "hive.user-install-verification-failed"),
        (Listed::ImportsWithoutFlag, "hive.user-install-valid"),
    ] {
        let (temporary, runner) = installed(listed);
        let command = UserCommandArguments {
            hosts: vec![UserHost::Antigravity],
            mode: UserMode::Validate,
            user_root: temporary.path().canonicalize().expect("root"),
        };
        let result = execute_command(UserOperation::Install, &command, &runner);
        assert_eq!(result.code, code, "{listed:?}: {}", result.message);
        assert_eq!(
            result.message.contains("agy plugin enable"),
            listed == Listed::Off
        );
        let inside_setup = args(temporary.path(), UserHost::Antigravity, UserMode::Validate);
        execute(UserOperation::Install, &inside_setup, &runner)
            .unwrap_or_else(|error| panic!("{listed:?}: {error:?}"));
    }
}

#[test]
fn an_import_entry_that_carries_the_flag_is_believed() {
    let answer = |flag: serde_json::Value| {
        let mut entry = json!({"name": "aigent-hive", "source": "antigravity",
            "importedAt": "2026-07-26T00:00:00Z", "components": ["skills", "hooks"]});
        if !flag.is_null() {
            entry["enabled"] = flag;
        }
        let state = parse_antigravity_plugin_state(
            &serde_json::to_vec(&json!({"imports": [entry]})).expect("JSON"),
        )
        .expect("state")
        .expect("plugin");
        (state.enabled, state.switch_reported)
    };
    assert_eq!(answer(json!(false)), (false, true));
    assert_eq!(answer(json!(true)), (true, true));
    assert_eq!(answer(json!(null)), (true, false));
}
