//! OV170-416: `hive doctor` names what Discord lacks while it is on, in a temporary home folder.
mod support;

use std::fs;

const TOKEN: &str = "HIVE_DISCORD_BOT_TOKEN";
/// Not a real token; only its absence from every output matters.
const SECRET: &str = "made-up-value-that-must-stay-hidden";

/// `hive doctor` with the given Discord settings: standard output and standard error together.
fn doctor(language: &str, discord: &str, token: Option<&str>, json: bool) -> String {
    doctor_with_shell(language, discord, token, json, "/bin/sh", None)
}

/// The same with a login shell and its profile, both in the temporary home folder's reach only.
fn doctor_with_shell(
    language: &str,
    discord: &str,
    token: Option<&str>,
    json: bool,
    shell: &str,
    profile: Option<&str>,
) -> String {
    let base = fs::canonicalize(std::env::temp_dir()).unwrap();
    let root = tempfile::tempdir_in(base).unwrap();
    let config = root.path().join(".hive/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("user-setup.yml"),
        format!("schema_version: 1\ninterface_language: {language}\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n{discord}"),
    )
    .unwrap();
    if let Some(profile) = profile {
        fs::write(root.path().join(".profile"), profile).unwrap();
    }
    let mut command = support::hive();
    command
        .arg("doctor")
        .current_dir(root.path())
        .env("USERPROFILE", root.path())
        .env("HOME", root.path())
        .env("CODEX_HOME", root.path().join(".codex"))
        .env("SHELL", shell)
        .env_remove("ENV")
        .env_remove("HIVE_READING_PROFILE")
        .env_remove(TOKEN);
    if json {
        command.args(["--output", "json"]);
    }
    if let Some(token) = token {
        command.env(TOKEN, token);
    }
    let output = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(!text.contains(SECRET), "the token was shown");
    text
}

#[test]
fn doctor_names_every_empty_value_in_the_saved_language() {
    for (language, marks) in [
        ("ko", ["봇 토큰:", "보낼 채널:", "답할 사람"]),
        ("en", ["Bot token:", "Channel:", "People who may answer"]),
    ] {
        let text = doctor(language, "    enabled: true\n", None, false);
        for mark in marks {
            assert_eq!(text.matches(mark).count(), 1, "{mark}: {text}");
        }
    }
}

#[test]
fn doctor_says_only_that_a_token_is_there_and_never_its_value() {
    let on = "    enabled: true\n";
    let text = doctor("ko", on, Some(SECRET), false);
    assert!(!text.contains("봇 토큰:"), "{text}");
    assert!(text.contains("보낼 채널:"), "{text}");
    let value: serde_json::Value =
        serde_json::from_str(&doctor("ko", on, Some(SECRET), true)).unwrap();
    assert_eq!(
        value["data"]["discord_missing"]["values"],
        serde_json::json!(["channel", "allowed-user-ids"])
    );
}

#[test]
fn doctor_is_silent_when_discord_is_off_or_complete() {
    let full = "    enabled: true\n    default_channel_id: '100000000000000001'\n    allowed_user_ids:\n      - '200000000000000002'\n";
    for (discord, token) in [("    enabled: false\n", None), (full, Some(SECRET))] {
        let text = doctor("ko", discord, token, false);
        assert!(!text.contains("Discord"), "{text}");
        let value: serde_json::Value =
            serde_json::from_str(&doctor("ko", discord, token, true)).unwrap();
        assert!(value["data"]["discord_missing"].is_null());
    }
}

/// OV170-418: a token that stands only in the shell profile is there for the background monitor,
/// so the doctor must not call it missing; a shell that gives no answer proves nothing.
#[cfg(unix)]
#[test]
fn doctor_judges_the_token_as_the_background_monitor_does() {
    let on = "    enabled: true\n";
    let export = format!("echo welcome\nexport {TOKEN}={SECRET}\n");
    let missing = |discord: &str, shell: &str, profile: &str| -> serde_json::Value {
        let text = doctor_with_shell("ko", discord, None, true, shell, Some(profile));
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["data"]["discord_missing"].clone()
    };
    let found = missing(on, "/bin/sh", &export);
    assert_eq!(
        found["values"],
        serde_json::json!(["channel", "allowed-user-ids"])
    );
    assert!(found["token_unchecked"].is_null());
    let none = missing(on, "/bin/sh", "echo welcome\n");
    assert_eq!(
        none["values"],
        serde_json::json!(["bot-token", "channel", "allowed-user-ids"])
    );
    let failed = missing(on, "/usr/bin/false", "");
    assert_eq!(failed["values"], found["values"]);
    assert_eq!(failed["token_unchecked"], "shell-failed");
    let shown = doctor_with_shell("ko", on, None, false, "/usr/bin/false", None);
    assert!(shown.contains("토큰이 없다는 뜻은 아님"), "{shown}");

    // The profile leaves a mark when a shell reads it: none while Discord is off, and one, not an
    // endless chain, when the profile itself runs the doctor.
    let base = fs::canonicalize(std::env::temp_dir()).unwrap();
    let folder = tempfile::tempdir_in(base).unwrap();
    let mark = folder.path().join("asked");
    let ask = format!("echo asked >> '{}'\n", mark.display());
    missing("    enabled: false\n", "/bin/sh", &ask);
    assert!(!mark.exists());
    let again = format!(
        "{ask}'{}' doctor >/dev/null 2>&1\n",
        env!("CARGO_BIN_EXE_hive")
    );
    missing(on, "/bin/sh", &again);
    assert_eq!(fs::read_to_string(&mark).unwrap().lines().count(), 1);
}
