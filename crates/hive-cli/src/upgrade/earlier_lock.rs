//! How long a command waits for the knowledge lock of an earlier Hive (OV170-378).
use crate::user_setup::InterfaceLanguage;

/// Let every command except a hook wait for a knowledge lock that an earlier Hive left or still
/// uses (OV170-378). A host stops its hooks after ten seconds, so those keep the short wait.
pub(crate) fn wait_for(arguments: &[String]) {
    // OV170-452: Hive's own usage monitor is not an earlier Hive, also for a hook.
    if let Some(user_root) = super::first_run::user_root(arguments) {
        hive_wiki::know_own_monitor(user_root, crate::usage_monitor::own_monitor);
    }
    if !is_host_hook(arguments) {
        hive_wiki::wait_for_earlier_hive(|longest| {
            eprintln!(
                "{}",
                waiting_line(
                    longest.as_secs() + 1,
                    crate::human_output::language() == InterfaceLanguage::Ko
                )
            );
        });
    }
}

/// Every hook that Hive installs carries one of these words.
fn is_host_hook(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), "hook" | "--hook" | "--stdin-json"))
}

fn waiting_line(seconds: u64, korean: bool) -> String {
    if korean {
        format!("옛 버전 Hive가 지식 잠금을 쓰고 있거나 남겨 두었습니다. 풀릴 때까지 최대 {seconds}초 기다립니다.")
    } else {
        format!("An earlier Hive uses the knowledge lock or left it behind. Hive waits up to {seconds} seconds for it.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn every_installed_hook_keeps_the_short_wait_and_an_update_does_not() {
        let words = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let manifest =
            include_str!("../../../../harness/plugins/aigent-hive/.claude-plugin/plugin.json");
        let manifest: Value = serde_json::from_str(manifest).unwrap();
        let mut hooks = 0;
        for groups in manifest["hooks"].as_object().unwrap().values() {
            for hook in groups
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| group["hooks"].as_array().unwrap())
            {
                let command = hook["command"].as_str().unwrap();
                if command.starts_with("hive ") {
                    hooks += 1;
                    assert!(is_host_hook(&words(command)), "{command}");
                }
            }
        }
        assert!(hooks > 5);
        for command in [
            "update --confirm",
            "install --apply",
            "setup --scope user",
            "__complete-user-update",
        ] {
            assert!(!is_host_hook(&words(command)), "{command}");
        }
        assert!(waiting_line(60, false).contains("up to 60 seconds"));
        assert!(waiting_line(60, true).contains("최대 60초"));
    }
}
