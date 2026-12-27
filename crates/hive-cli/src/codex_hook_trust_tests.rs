//! OV170-402. No test starts Codex or approves a hook. The base answer is what Codex 0.180.0
//! sent from an isolated folder; the other states change only the field named in the test.
use super::*;
use crate::test_tempdir;

const RECORDED: &str = include_str!("../../../tests/fixtures/codex-hooks/0.180.0-untrusted.json");
const SETUP: &str = "schema_version: 1\ninterface_language: ko\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {}\n";

fn answer(change: impl Fn(usize, &mut Value)) -> Value {
    let mut answer: Value = serde_json::from_str(RECORDED).unwrap();
    let hooks = answer["data"][0]["hooks"].as_array_mut().unwrap();
    for (index, hook) in hooks.iter_mut().enumerate() {
        change(index, hook);
    }
    answer
}

fn with_status(status: &str) -> Trust {
    judge(Ok(answer(|_, hook| hook["trustStatus"] = json!(status))))
}

fn user() -> tempfile::TempDir {
    let root = test_tempdir();
    std::fs::create_dir_all(root.path().join(".hive/config")).unwrap();
    std::fs::write(root.path().join(".hive/config/user-setup.yml"), SETUP).unwrap();
    root
}

#[test]
fn each_answer_of_codex_has_one_state() {
    let recorded = judge(Ok(answer(|_, _| {})));
    assert!(matches!(recorded, Trust::Held { hooks: 4, .. }));
    assert!(matches!(
        with_status("modified"),
        Trust::Held { hooks: 4, .. }
    ));
    assert_eq!(with_status("trusted"), Trust::Trusted);
    let one = judge(Ok(answer(|index, hook| {
        if index > 0 {
            hook["trustStatus"] = json!("trusted");
        }
    })));
    assert!(matches!(one, Trust::Held { hooks: 1, .. }));
}

#[test]
fn what_codex_does_not_tell_is_unknown_and_never_trusted() {
    let older = answer(|_, hook| {
        hook.as_object_mut().unwrap().remove("trustStatus");
    });
    assert_eq!(judge(Ok(older)), Trust::Unknown);
    assert_eq!(with_status("a-later-word"), Trust::Unknown);
    assert_eq!(judge(Ok(json!({}))), Trust::Unknown);
    for error in [
        SensorError::Timeout,
        SensorError::Failed,
        SensorError::Unavailable,
    ] {
        assert_eq!(judge(Err(error)), Trust::Unknown);
    }
    let dropped = json!({"data": [{"hooks": [], "errors": [],
        "warnings": ["skipping plugin hook in C:\\x\\aigent-hive\\plugin.json: failed"]}]});
    assert_eq!(judge(Ok(dropped)), Trust::Unknown);
}

#[test]
fn hooks_the_user_turned_off_and_hooks_of_others_say_nothing() {
    let off = answer(|_, hook| hook["enabled"] = json!(false));
    assert_eq!(judge(Ok(off)), Trust::Absent);
    let foreign = answer(|_, hook| hook["pluginId"] = json!("other@market"));
    assert_eq!(judge(Ok(foreign)), Trust::Absent);
}

#[test]
fn a_notice_is_told_once_per_change() {
    let root = user();
    let before = with_status("modified");
    let line = claim_state(root.path(), &before).expect("first notice");
    for part in [
        "훅 4개",
        "`/hooks`",
        "Settings > Hooks",
        "사용자만",
        "마무리 알림",
    ] {
        assert!(line.contains(part), "{line}");
    }
    assert!(is_notice(&line));
    assert_eq!(claim_state(root.path(), &before), None);
    assert_eq!(claim_state(root.path(), &Trust::Trusted), None);
    let after = judge(Ok(answer(|_, hook| {
        hook["currentHash"] = json!("sha256:next/sha256:next");
    })));
    assert!(claim_state(root.path(), &after).is_some());
    assert!(claim_state(root.path(), &Trust::Unknown).is_some());
    assert_eq!(claim_state(root.path(), &Trust::Unknown), None);
}

#[test]
fn codex_is_asked_only_where_the_plugin_is_installed() {
    let root = test_tempdir();
    let never = |_: Option<&Path>, _: &Path| panic!("Codex must not start");
    assert_eq!(read_with(root.path(), None, never), Trust::Absent);
    let codex = root.path().join(".codex");
    std::fs::create_dir_all(codex.join("plugins/cache/aigent-hive")).unwrap();
    // This root is not the home folder of the process, so Codex is told which folder to use.
    let state = read_with(root.path(), None, |home, _| {
        assert_eq!(home, Some(codex.as_path()));
        Err(SensorError::Timeout)
    });
    assert_eq!(state, Trust::Unknown);
    let state = read_with(root.path(), Some(&codex), |home, _| {
        assert_eq!(home, None, "the child inherits the variable");
        Ok(answer(|_, _| {}))
    });
    assert!(matches!(state, Trust::Held { .. }));
}
