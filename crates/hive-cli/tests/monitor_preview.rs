//! `hive usage monitor preview` names the switched-off settings that `enable` refuses
//! (OV170-382). Every test uses a temporary home and never registers a monitor.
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
    home
}

fn run(home: &Path, arguments: &[&str]) -> std::process::Output {
    support::hive()
        .args(["usage", "monitor"])
        .args(arguments)
        .arg("--user-root")
        .arg(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .output()
        .unwrap()
}

fn json_result(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
}

#[test]
fn a_preview_with_switched_off_settings_names_them_and_gives_no_fingerprint() {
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
