use std::fs;
use std::path::Path;

use hive_knowledge::{Concern, Knowledge, New, Sensitive, search_folders, sensitive, today};

const DAY: &str = "2027-01-02";

fn at(home: &Path) -> Knowledge {
    Knowledge::new(home, vec!["app-1".into(), "app-old".into()])
}

fn new(key: &str, text: &str) -> New {
    New { key: key.into(), text: text.into(), ..New::default() }
}

fn keys(facts: &[hive_knowledge::Fact]) -> Vec<&str> {
    facts.iter().map(|fact| fact.key.as_str()).collect()
}

#[test]
fn a_changed_fact_replaces_the_old_one_wherever_it_was() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("deploy-day", "Deploy on Friday."), DAY).unwrap();
    let moved = New { everywhere: true, ..new("deploy-day", "Deploy on Monday.") };
    let added = store.add(moved, DAY).unwrap();
    assert_eq!(added.replaced.as_deref(), Some("Deploy on Friday."));
    let facts = store.facts(DAY).unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].text, "Deploy on Monday.");
    assert!(home.path().join("knowledge/global/deploy-day.md").is_file());
    assert_eq!(store.remove("deploy-day", None, DAY).unwrap(), "Deploy on Monday.");
    assert!(store.facts(DAY).unwrap().is_empty());
    assert!(store.remove("deploy-day", None, DAY).is_err());
}

#[test]
fn a_project_sees_its_own_facts_and_the_global_ones() {
    let home = tempfile::tempdir().unwrap();
    at(home.path()).add(new("only-here", "Port 8080 is taken."), DAY).unwrap();
    let wide = New { everywhere: true, ..new("tone", "Answer briefly.") };
    at(home.path()).add(wide, DAY).unwrap();
    let other = Knowledge::new(home.path(), vec!["other".into()]);
    assert_eq!(keys(&other.facts(DAY).unwrap()), ["tone"]);
    assert_eq!(keys(&at(home.path()).facts(DAY).unwrap()), ["only-here", "tone"]);
}

#[test]
fn facts_written_by_hand_or_under_an_old_project_name_are_read() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("knowledge/app-old");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("plain.md"), "Just text.\r\n").unwrap();
    fs::write(folder.join("odd.md"), "---\nmood: good\nnames: 배포, release\n---\nText\n").unwrap();
    fs::write(folder.join("over.md"), "---\nuntil: 2027-01-01\n---\nFrozen this week.\n").unwrap();
    let facts = at(home.path()).facts(DAY).unwrap();
    assert_eq!(keys(&facts), ["odd", "plain"], "a fact ends after its last day");
    assert_eq!(facts[0].names, ["배포", "release"]);
    assert_eq!(facts[1].text, "Just text.");
}

#[test]
fn a_fact_without_any_extra_comes_back_as_it_was() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let fact = hive_knowledge::Fact {
        key: "bare".into(),
        text: "One line.\n---\nAnd more.".into(),
        ..hive_knowledge::Fact::default()
    };
    store.put(&fact, false).unwrap();
    assert_eq!(store.facts(DAY).unwrap(), [fact]);
}

#[test]
fn personal_data_goes_to_its_own_place_and_secrets_nowhere() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let phone = || new("my-phone", "Call 010-1234-5678.");
    assert!(store.add(phone(), DAY).unwrap_err().contains("--confidential"));
    store.add(New { confidential: true, ..phone() }, DAY).unwrap();
    assert!(home.path().join("private/app-1/my-phone.md").is_file());
    assert!(!home.path().join("knowledge").exists());
    let facts = store.facts(DAY).unwrap();
    assert!(facts[0].key == "my-phone" && facts[0].confidential);
    let key = format!("The key is sk-{}", "a1".repeat(20));
    let secret = New { confidential: true, ..new("api-key", &key) };
    assert!(store.add(secret, DAY).unwrap_err().contains("never stores"));
}

#[test]
fn common_shapes_of_personal_data_and_keys_are_found_and_others_are_not() {
    for text in [
        "me@mail.co.kr",
        "mailto:me@mail.com",
        "+82 10 1234 5678",
        "01012345678",
        "010-1234-5678 2026-12-01",
        "010.1234.5678",
        "+1 415 555 2671",
        "(415) 555-2671",
        "900101-1234567",
        "9001011234567",
        "4111111111111111",
        "4111 1111 1111 1111",
    ] {
        assert!(matches!(sensitive(text), Some(Sensitive::Personal(_))), "{text}");
    }
    let key = "a1B2".repeat(10);
    for text in [
        "AKIAABCDEFGHIJKLMNOP".to_owned(),
        format!("eyJhbGciOiJ9.{key}"),
        "postgres://admin:s3cr/et@host/db".to_owned(),
        format!("token:ghp_{key}"),
        format!("https://x-access-token:{key}@github.com/me/app"),
        "postgres://admin:hunter2@db.local/app".to_owned(),
        format!("use sk-ant-{key}"),
        format!("SLACK=xoxa-{key}"),
    ] {
        assert!(matches!(sensitive(&text), Some(Sensitive::Secret(_))), "{text}");
    }
    for text in [
        "Version 0.17.0-test.41 of 2027-01-02",
        "git@github.com:me/app.git",
        "clone me@host.example:app.git",
        "http://localhost:8080/a@b",
        "Use 1200 by 800 pixels",
        "ports 3000 3001 3002 3003",
        "the years 2024 2025 2026 2027",
        "sk-learn-pipeline-for-the-whole-model-of-the-app",
        "https://user@host.example/path",
        "@scope/name@1.2.3",
        "order 1234567890123",
    ] {
        assert_eq!(sensitive(text), None, "{text}");
    }
}

#[test]
fn a_search_finds_korean_words_with_endings_and_other_names() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("font", "글꼴은 Pretendard를 쓴다."), DAY).unwrap();
    let deploy = New {
        names: vec!["자동 배포".into(), "auto deploy".into()],
        ..new("release-flow", "Releases run from the workflow only.")
    };
    store.add(deploy, DAY).unwrap();
    store.add(new("review", "Every change gets a review."), DAY).unwrap();
    let first = |query: &str| {
        let found = store.search(query, 5, DAY).unwrap();
        found.first().map(|fact| fact.key.clone()).unwrap_or_default()
    };
    assert_eq!(first("글꼴이 뭐였지"), "font");
    assert_eq!(first("자동으로 배포하는 방법"), "release-flow");
    assert_eq!(first("released workflows"), "release-flow");
    assert_eq!(first("완전히 무관한 질문"), "");
}

#[test]
fn a_fact_can_get_its_names_later() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("release-flow", "Releases run from the workflow only."), DAY).unwrap();
    assert!(store.search("배포", 5, DAY).unwrap().is_empty());
    store.name("release-flow", vec!["자동 배포".into()]).unwrap();
    let found = store.search("배포", 5, DAY).unwrap();
    assert_eq!(
        (found[0].text.as_str(), found[0].added.as_str()),
        ("Releases run from the workflow only.", DAY)
    );
    assert!(store.name("release-flow", vec!["a, b".into()]).is_err());
    assert!(store.name("nothing", vec!["a".into()]).is_err());
}

#[test]
fn a_fact_about_the_subject_comes_before_one_that_mentions_it() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let long = "The report lists colors, tables, authors, dates, sources and, at the end, fonts.";
    store.add(new("report-parts", long), DAY).unwrap();
    store
        .add(New { names: vec!["font".into()], ..new("typeface", "Use Pretendard.") }, DAY)
        .unwrap();
    assert_eq!(keys(&store.search("font", 5, DAY).unwrap()), ["typeface", "report-parts"]);
}

#[test]
fn nothing_is_shown_unasked_for_one_chance_word() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("login-page", "The login page uses the old session cookie."), DAY).unwrap();
    store.add(new("login-copy", "The login page uses the old session cookies."), DAY).unwrap();
    let shown = |text: &str| keys(&store.related(text, 5, DAY).unwrap()).len();
    assert_eq!(shown("Write a page about gardening in spring"), 0);
    assert_eq!(shown("Fix the login page"), 1, "two facts that say the same take one place");
    assert_eq!(shown("login"), 1);
    assert_eq!(shown(""), 0);
}

#[test]
fn a_likely_duplicate_is_pointed_out() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("commit-language", "Write commit messages in English."), DAY).unwrap();
    let added = store.add(new("git-language", "Write all commit messages in English."), DAY);
    assert_eq!(keys(&added.unwrap().similar), ["commit-language"]);
}

#[test]
fn keys_and_dates_are_checked() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    for key in ["", "ab", "Has Space", "../up", "한글"] {
        assert!(store.add(new(key, "x"), DAY).is_err(), "{key}");
    }
    let until = |day: &str| New { until: Some(day.into()), ..new("freeze", "No deploys.") };
    assert!(store.add(until("tomorrow"), DAY).is_err());
    assert!(store.add(until("2027-01-01"), DAY).is_err());
    store.add(until("2027-01-09"), DAY).unwrap();
    assert_eq!(today(0), "1970-01-01");
    assert_eq!(today(1_798_848_000), "2027-01-02");
    assert_eq!(today(951_782_400), "2000-02-29");
}

#[test]
fn the_history_keeps_what_changed_until_it_is_forgotten() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("deploy-day", "Friday.\n## not a head"), DAY).unwrap();
    let change = New { because: Some("new team rule".into()), ..new("deploy-day", "Monday.") };
    store.add(change, DAY).unwrap();
    store.add(new("other", "Stays."), DAY).unwrap();
    store.remove("deploy-day", Some("no more deploys"), "2027-02-01").unwrap();
    store.remove("other", None, DAY).unwrap();
    let past = store.past("deploy-day").unwrap();
    assert_eq!(past.len(), 2);
    assert!(past[0].contains("Friday.") && past[0].contains("Reason: new team rule"));
    assert!(past[1].contains("2027-02-01 removed") && past[1].contains("Monday."));
    store.forget("deploy-day").unwrap();
    assert!(store.past("deploy-day").unwrap().is_empty());
    assert_eq!(store.past("other").unwrap().len(), 1);
    assert!(store.facts(DAY).unwrap().is_empty(), "the history is no fact");
}

#[test]
fn a_confidential_fact_leaves_its_history_in_the_confidential_place() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let phone = New { confidential: true, ..new("my-phone", "010-1234-5678") };
    store.add(phone, DAY).unwrap();
    store.remove("my-phone", None, DAY).unwrap();
    assert!(home.path().join("private/history/app-1.md").is_file());
    assert!(!home.path().join("knowledge").exists());
}

#[test]
fn upkeep_names_what_a_person_should_look_at() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let full = |key: &str, name: &str, text: &str| New {
        names: vec![name.into()],
        from: Some("the user, 2027-01-02".into()),
        ..new(key, text)
    };
    store.add(full("commit-a", "message", "Write commit messages in English."), DAY).unwrap();
    store.add(full("commit-b", "text", "Write all commit messages in English."), DAY).unwrap();
    store.add(full("deploy-day", "release day", "Ship on Friday."), DAY).unwrap();
    store.add(full("day-deploy", "release day", "Nothing goes out before Monday."), DAY).unwrap();
    store.add(full("linked", "chain", "See [[deploy-day]] and [[nowhere|this]]."), DAY).unwrap();
    store
        .add(New { until: Some("2027-01-05".into()), ..new("freeze", "No deploys.") }, DAY)
        .unwrap();
    store.add(new("bare", "Something else entirely."), DAY).unwrap();
    let found = store.concerns("2027-01-09").unwrap();
    for wanted in [
        Concern::Double("commit-a".into(), "commit-b".into()),
        Concern::Differ("day-deploy".into(), "deploy-day".into()),
        Concern::Broken("linked".into(), "nowhere".into()),
        Concern::Ended("freeze".into()),
        Concern::NoSource("bare".into()),
        Concern::Unnamed("bare".into()),
    ] {
        assert!(found.contains(&wanted), "{wanted:?} in {found:?}");
    }
    assert_eq!(found.len(), 6, "{found:?}");
}

#[test]
fn connected_folders_are_searched_and_never_touched() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let file = folder.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    write("deep/tea.md", "---\ntitle: \"Green tea\"\n---\n\nWater at 70 degrees.");
    write("coffee.md", "# Coffee\n\nWater at 93 degrees.");
    write(".hidden/tea.md", "tea tea tea");
    write("tea.txt", "tea");
    let gone = folder.path().join("gone");
    let folders = [folder.path().to_owned(), gone];
    let (found, problems) = search_folders(&folders, "tea", 5);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].title.as_str(), found[0].start.as_str()),
        ("Green tea", "Water at 70 degrees.")
    );
    assert!(found[0].file.ends_with("deep/tea.md"));
    assert_eq!(problems.len(), 1);
    assert_eq!(search_folders(&folders, "degrees", 5).0.len(), 2);
}

#[test]
fn a_change_keeps_what_it_does_not_mention() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let first = New {
        names: vec!["커밋 언어".into()],
        from: Some("the user, 2027-01-02".into()),
        everywhere: true,
        confidential: true,
        ..new("commit-language", "Korean.")
    };
    store.add(first, DAY).unwrap();
    assert!(store.add(new("commit-language", "English."), DAY).unwrap().everywhere);
    let fact = store.facts(DAY).unwrap().remove(0);
    assert_eq!(fact.text, "English.");
    assert_eq!((fact.names.len(), fact.from, fact.confidential), (1, None, true), "an old source");
    store.add(New { not_personal: true, ..new("commit-language", "Both.") }, DAY).unwrap();
    let forged = store.remove("commit-language", Some("x\n## other 2027 removed"), DAY);
    assert!(forged.is_err());
    assert!(home.path().join("private/global/commit-language.md").is_file());
}

#[test]
fn nothing_but_a_key_reaches_a_file() {
    let home = tempfile::tempdir().unwrap();
    let mine = home.path().join("mine.md");
    fs::write(&mine, "my own").unwrap();
    let store = Knowledge::new(&home.path().join("hive"), vec!["app".into()]);
    for key in ["../../../mine", "..\\..\\..\\mine"] {
        assert!(store.name(key, vec!["x".into()]).is_err());
        assert!(store.remove(key, None, DAY).is_err());
        store.forget(key).unwrap();
    }
    assert_eq!(fs::read_to_string(&mine).unwrap(), "my own");
}

#[test]
fn a_heading_in_a_text_or_reason_does_not_break_the_history() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    store.add(new("rules", "## Deploy rules\nOnly Fridays."), DAY).unwrap();
    let change = |because: &str| New { because: Some(because.into()), ..new("rules", "Mondays.") };
    assert!(store.add(change("x\n## other 2027 removed"), DAY).is_err());
    store.add(change("x"), DAY).unwrap();
    assert!(store.past("rules").unwrap()[0].contains("Only Fridays."));
    store.forget("rules").unwrap();
    let history = fs::read_to_string(home.path().join("knowledge/history/app-1.md")).unwrap();
    assert!(!history.contains("Fridays"));
}

#[test]
fn a_source_or_title_is_checked_like_the_text() {
    let home = tempfile::tempdir().unwrap();
    let store = at(home.path());
    let from = New { from: Some("me@mail.com".into()), ..new("a-fact", "Text.") };
    assert!(store.add(from, DAY).unwrap_err().contains("--confidential"));
    let title = format!("Key ghp_{}", "a1".repeat(20));
    assert!(store.add(New { title: Some(title), ..new("a-page", "Text.") }, DAY).is_err());
}
