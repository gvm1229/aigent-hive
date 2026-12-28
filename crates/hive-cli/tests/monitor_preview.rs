//! `hive usage monitor preview` gives the reason instead of a fingerprint when `enable` would
//! refuse (OV170-382, OV170-397). Every test uses a temporary home and never registers a
//! monitor. A monitor that is already on needs its own program copy and activation record, so
//! `usage_monitor/readiness.rs` covers that case.
mod support;

use serde_json::{json, Value};
use std::{fs, path::Path};

const MONITOR: &str = "usage_monitor.monitor_enabled";
const BACKGROUND: &str = "usage_monitor.midway.enabled";
const SETUP: &str = "hive setup --scope user --section usage";

fn home(language: &str, host: &str, monitor: bool, background: bool) -> tempfile::TempDir {
    let mut policy = serde_json::to_value(hive_core::preferences::UsageMonitorPolicy::from_legacy(
        true, true, true,
    ))
    .unwrap();
    policy["threshold_remaining_percent"] = json!(20);
    policy["monitor_enabled"] = json!(monitor);
    policy["midway"]["enabled"] = json!(background);
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join(".hive/config")).unwrap();
    // JSON is YAML.
    fs::write(
        home.path().join(".hive/config/user-setup.yml"),
        json!({"schema_version":2,"interface_language":language,"wiki":{"language":language},
            "profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},
            "selected_hosts":[host],"skills":{"mode":"all"},"usage_monitor":policy})
        .to_string(),
    )
    .unwrap();
    install(home.path(), host, env!("CARGO_PKG_VERSION"));
    home
}

/// The record of an installed host app.
fn install(home: &Path, host: &str, version: &str) {
    let folder = home.join(".hive/install");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join(format!("{host}.json")),
        json!({"product_version":version}).to_string(),
    )
    .unwrap();
}

fn run(home: &Path, arguments: &[&str]) -> std::process::Output {
    command(home, arguments).output().unwrap()
}

fn command(home: &Path, arguments: &[&str]) -> std::process::Command {
    let mut command = support::hive();
    command
        .args(["usage", "monitor"])
        .args(arguments)
        .arg("--user-root")
        .arg(home)
        .env("HOME", home)
        .env("USERPROFILE", home);
    // Linux runners have no systemd user session: a stand-in answers that there is one.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = home.join("bin");
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join("systemctl");
        if !program.exists() {
            fs::write(&program, "#!/bin/sh\necho running\n").unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        command.env("PATH", format!("{}:/usr/bin:/bin", folder.display()));
    }
    command
}

/// Whether this computer can keep a monitor running. A Mac without a login screen (SSH, a
/// sandbox) cannot, and the preview must then say so before any other reason; the tests in
/// `usage_monitor/readiness.rs` cover the other answers there.
#[allow(clippy::print_stdout)] // A test helper may say what it left unchecked.
fn autostart_available() -> bool {
    let home = home("en", "codex", true, true);
    let result = json_result(&run(home.path(), &["preview", "--output", "json"]));
    let available = result["data"]["autostart"]["available"] == true;
    if !available {
        assert_eq!(std::env::consts::OS, "macos", "{result}");
        assert_eq!(result["code"], "hive.usage-monitor-autostart-unavailable");
        println!("not checked here, no launchd login session: {result}");
    }
    available
}

fn json_result(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
}

#[test]
fn a_preview_with_switched_off_settings_names_them_and_gives_no_fingerprint() {
    if !autostart_available() {
        return;
    }
    for (language, first, names) in [
        (
            "ko",
            "지금은 백그라운드 측정을 켤 수 없습니다.",
            ["사용량 모니터", "백그라운드 측정"],
        ),
        (
            "en",
            "Background measurement cannot be turned on yet.",
            ["Usage monitor", "Background measurement"],
        ),
    ] {
        for (monitor_on, background_on) in [(false, false), (false, true), (true, false)] {
            let home = home(language, "codex", monitor_on, background_on);
            let output = run(home.path(), &["preview", "--output", "json"]);
            let result = json_result(&output);
            assert!(output.status.success(), "{result}");
            assert_eq!(result["code"], "hive.usage-monitor-settings-off");
            assert_eq!(result["next_action"], SETUP);
            assert!(result["data"].get("preview_digest").is_none(), "{result}");
            let message = result["message"].as_str().unwrap();
            assert!(message.starts_with(first), "{message}");
            let mut off = Vec::new();
            for (on, key, name) in [
                (monitor_on, MONITOR, names[0]),
                (background_on, BACKGROUND, names[1]),
            ] {
                assert_eq!(
                    message.contains(&format!("{name}({key})")),
                    !on,
                    "{message}"
                );
                if !on {
                    off.push(key);
                }
            }
            assert_eq!(result["data"]["settings_off"], json!(off));

            // The same settings still refuse `enable`, before anything is written.
            let digest = format!("sha256:{}", "a".repeat(64));
            let refused = run(
                home.path(),
                &["enable", "--confirm", &digest, "--output", "json"],
            );
            assert!(!refused.status.success());
            assert_eq!(json_result(&refused)["code"], "hive.usage-monitor-failed");
            assert!(!home.path().join(".hive/runtime").exists());

            // People read the same sentence and the same next step.
            let text = run(home.path(), &["preview"]);
            let text = String::from_utf8(text.stdout).unwrap();
            assert!(text.contains(message) && text.contains(SETUP), "{text}");
        }
    }
}

#[test]
fn a_preview_with_the_settings_on_gives_the_fingerprint_for_every_host() {
    if !autostart_available() {
        return;
    }
    for language in ["ko", "en"] {
        for host in ["claude", "codex", "antigravity"] {
            let on = home(language, host, true, true);
            let output = run(on.path(), &["preview", "--output", "json"]);
            let result = json_result(&output);
            assert!(output.status.success(), "{result}");
            assert_eq!(result["code"], "hive.usage-monitor-complete");
            assert_eq!(result["next_action"], Value::Null);
            assert!(result["data"]["preview_digest"]
                .as_str()
                .is_some_and(|digest| digest.starts_with("sha256:")));
            assert!(result["data"].get("settings_off").is_none());

            let off = home(language, host, false, false);
            let result = json_result(&run(off.path(), &["preview", "--output", "json"]));
            assert_eq!(result["code"], "hive.usage-monitor-settings-off", "{host}");
        }
    }
}

/// The preview gives `code`, the next step and no fingerprint, and `enable` still refuses.
fn assert_refused(
    preview: &std::process::Output,
    enable: &std::process::Output,
    language: &str,
    (code, next): (&str, &str),
) -> String {
    let result = json_result(preview);
    assert!(preview.status.success(), "{result}");
    assert_eq!(result["code"], code, "{result}");
    assert_eq!(result["next_action"], next);
    assert!(result["data"].get("preview_digest").is_none(), "{result}");
    let message = result["message"].as_str().unwrap().to_owned();
    let hangul = message.chars().any(|c| ('가'..='힣').contains(&c));
    assert_eq!(hangul, language == "ko", "{message}");

    let refused = json_result(enable);
    assert!(!enable.status.success());
    assert_eq!(refused["code"], "hive.usage-monitor-failed");
    // The preview keeps the exact text of the refusal, in English for every language.
    let reason = if language == "ko" {
        &refused["data"]["diagnostic"]["message_en"]
    } else {
        &refused["message"]
    };
    assert_eq!(&result["data"]["enable_refusal"], reason);
    message
}

#[test]
fn a_preview_with_another_installed_version_asks_for_the_update() {
    if !autostart_available() {
        return;
    }
    let digest = format!("sha256:{}", "a".repeat(64));
    for language in ["ko", "en"] {
        for host in ["claude", "codex", "antigravity"] {
            let home = home(language, host, true, true);
            // The first command of a newer Hive updates an older installation by itself, so the
            // difference that stays is an older Hive beside a newer installation.
            install(home.path(), host, "99.0.0");
            let message = assert_refused(
                &run(home.path(), &["preview", "--output", "json"]),
                &run(
                    home.path(),
                    &["enable", "--confirm", &digest, "--output", "json"],
                ),
                language,
                ("hive.usage-monitor-version-differs", "hive update"),
            );
            assert!(message.contains(env!("CARGO_PKG_VERSION")), "{message}");
            assert!(!home.path().join(".hive/runtime").exists());
        }
    }
}

/// Without a home folder neither launchd nor systemd can hold the monitor.
#[cfg(unix)]
#[test]
fn a_preview_where_autostart_is_unavailable_gives_the_reason() {
    let digest = format!("sha256:{}", "a".repeat(64));
    for (language, reason) in [
        ("ko", "이 세션의 홈 폴더 또는 사용자 확인 불가"),
        (
            "en",
            "the home folder or the user of this session is unknown",
        ),
    ] {
        let home = home(language, "codex", true, true);
        let without_home = |arguments: &[&str]| {
            command(home.path(), arguments)
                .env("HOME", "")
                .output()
                .unwrap()
        };
        let message = assert_refused(
            &without_home(&["preview", "--output", "json"]),
            &without_home(&["enable", "--confirm", &digest, "--output", "json"]),
            language,
            (
                "hive.usage-monitor-autostart-unavailable",
                "hive setup --scope user --section usage",
            ),
        );
        assert!(message.contains(reason), "{message}");
        assert!(!home.path().join(".hive/runtime").exists());
    }
}
