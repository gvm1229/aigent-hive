//! OV170-416 and 418. No test calls Discord, starts a login shell or reads this computer's token.
use super::*;
use crate::user_setup::{DiscordCategory, DiscordLayout, InterfaceLanguage};

const CHANNEL: &str = "100000000000000001";
const USER: &str = "200000000000000002";

fn discord(channel: bool, answerers: bool) -> DiscordNoticePreferences {
    DiscordNoticePreferences {
        enabled: true,
        default_channel_id: channel.then(|| CHANNEL.to_owned()),
        allowed_user_ids: answerers.then(|| USER.to_owned()).into_iter().collect(),
        ..DiscordNoticePreferences::default()
    }
}

fn setup(language: &str, discord: &str) -> tempfile::TempDir {
    let root = crate::test_tempdir();
    std::fs::create_dir_all(root.path().join(".hive/config")).unwrap();
    std::fs::write(
        root.path().join(".hive/config/user-setup.yml"),
        format!("schema_version: 1\ninterface_language: {language}\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\n  - claude\n  - antigravity\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n{discord}"),
    )
    .unwrap();
    root
}

fn completed(code: &'static str, exit_code: u8) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "SetupHiveUser",
        status: "success",
        exit_code,
        code,
        message: "user setup completed".to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

/// Each empty value alone, all together, none, and Discord off, in both languages.
#[test]
fn names_exactly_the_empty_values_in_both_languages() {
    let marks = [
        ("bot-token", "봇 토큰:", "Bot token:"),
        ("channel", "보낼 채널:", "Channel:"),
        ("allowed-user-ids", "답할 사람", "People who may answer"),
    ];
    for bits in 0..8_u8 {
        let [token, channel, answerers] = [1, 2, 4].map(|bit| bits & bit != 0);
        let look = if token { Token::There } else { Token::Empty };
        let missing = check(&discord(channel, answerers), look);
        if token && channel && answerers {
            assert_eq!(missing, None);
            continue;
        }
        let missing = missing.unwrap();
        for ((name, ko, en), present) in marks.into_iter().zip([token, channel, answerers]) {
            let values = missing.values();
            let listed = values.as_array().unwrap().contains(&json!(name));
            assert_eq!(listed, !present, "{name} {bits}");
            assert_eq!(missing.line(true).contains(ko), !present, "{name} {bits}");
            assert_eq!(missing.line(false).contains(en), !present, "{name} {bits}");
        }
        assert!(!missing
            .line(false)
            .chars()
            .any(|letter| ('가'..='힣').contains(&letter)));
    }
}

#[test]
fn discord_that_is_off_says_nothing() {
    let off = DiscordNoticePreferences::default();
    assert_eq!(check(&off, Token::Empty), None);
}

#[test]
fn a_channel_for_one_kind_counts_as_a_channel() {
    let mut split = discord(false, true);
    split.layout = DiscordLayout::Split;
    split
        .category_channels
        .insert(DiscordCategory::Loop, CHANNEL.to_owned());
    assert_eq!(check(&split, Token::There), None);
}

#[test]
fn a_shell_without_an_answer_is_not_a_missing_token() {
    use token::Missing as Reason;
    assert_eq!(judge(&Err(Reason::NotSet)), Token::Empty);
    for (reason, name) in [
        (Reason::NoShell, "no-shell"),
        (Reason::ShellTimedOut, "shell-timed-out"),
        (Reason::ShellFailed, "shell-failed"),
    ] {
        let looked = judge(&Err(reason));
        assert_eq!(looked, Token::Unchecked(name));
        let only = check(&discord(true, true), looked).unwrap();
        assert!(!only.any_empty());
        assert_eq!(
            report(Some(only)),
            json!({"values": [], "token_unchecked": name})
        );
        for korean in [true, false] {
            let line = only.line(korean);
            assert!(line.contains(token::describe(name, korean)), "{line}");
            assert!(
                !line.contains("없음. ") && !line.contains("missing"),
                "{line}"
            );
            assert!(!line.contains("비어") && !line.contains("empty"), "{line}");
        }
        // Another empty value keeps its own sentence beside it.
        let both = check(&discord(false, true), looked).unwrap();
        assert_eq!(both.values(), json!(["channel"]));
        assert!(both.line(true).contains("보낼 채널:"));
        assert!(both.line(true).contains("확인하지 못함"));
    }
}

/// The value stops at the judgement: nothing that is shown can carry it.
#[test]
fn a_found_token_is_there_whatever_its_source() {
    for source in [token::Source::Environment, token::Source::LoginShell] {
        let found = token::Found {
            value: "x".to_owned(),
            source,
        };
        assert_eq!(judge(&Ok(found)), Token::There);
    }
}

/// Only a finished setup is told, once on the screen, and its exit code stays.
#[test]
fn a_finished_setup_says_what_is_empty() {
    for (language, shown) in [("ko", InterfaceLanguage::Ko), ("en", InterfaceLanguage::En)] {
        let root = setup(language, "    enabled: true\n");
        let missing = Some(all_missing());
        let mut result = completed("hive.user-setup-complete", 0);
        add(root.path(), || missing, &mut result);
        let line = all_missing().line(language == "ko");
        assert_eq!((result.exit_code, result.status), (0, "success"));
        assert!(result.message.ends_with(&line));
        for summary in [false, true] {
            let mut copy = completed("hive.user-setup-complete", 0);
            add(root.path(), || missing, &mut copy);
            let value =
                serde_json::to_value(crate::user_setup::setup_summary(copy, summary)).unwrap();
            assert_eq!(value["data"]["discord_missing"]["note"], json!(line));
            let screen = crate::human_output::render(&value, shown, "setup");
            assert_eq!(screen.matches(&line).count(), 1, "{screen}");
        }
        for (code, exit_code) in [
            ("hive.user-setup-valid", 0),
            ("hive.user-setup-complete", 5),
        ] {
            let mut other = completed(code, exit_code);
            add(root.path(), || panic!("nothing is looked up"), &mut other);
            assert_eq!(other.message, "user setup completed");
            assert!(other.data.is_none());
        }
    }
}

/// The saved file is what decides; without one there is nothing to say.
#[test]
fn the_saved_setup_decides() {
    let never = || panic!("a shell is asked only while Discord is on");
    assert_eq!(found_with(crate::test_tempdir().path(), never), None);
    let off = setup("ko", "    enabled: false\n");
    assert_eq!(found_with(off.path(), never), None);
    let root = setup("ko", "    enabled: true\n");
    let missing = found(root.path()).unwrap();
    assert!(missing.channel && missing.answerers);
}
