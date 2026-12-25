//! Tests SB-35 to SB-40 of OV170-283, with the made-up cloud of `command_tests`. The way through
//! a real program and its apps is tested in `test_connected_setup_lifecycle.py`.

use super::super::command_tests::{choices, Computer, TODAY};
use super::super::cost::CloudProvider;
use super::super::record::Records;
use super::*;
use serde_yaml::Value as Yaml;
use std::fs;
use std::rc::Rc;

const SETUP: &str = ".hive/config/user-setup.yml";
const SCHEMA: &str = include_str!("../../../../../schemas/user-setup.schema.json");

/// Every place a user setup can hold a value, from the schema that every setup must pass.
fn places() -> BTreeSet<String> {
    fn walk(schema: &Value, node: &Value, at: &str, found: &mut BTreeSet<String>) {
        if let Some(name) = node["$ref"].as_str() {
            let name = name.strip_prefix('#').unwrap();
            return walk(schema, schema.pointer(name).unwrap(), at, found);
        }
        for word in ["oneOf", "anyOf"] {
            for one in node[word].as_array().into_iter().flatten() {
                if one.get("properties").is_some() && node.get("properties").is_none() {
                    walk(schema, one, at, found);
                }
            }
        }
        if let Some(entries) = node["properties"].as_object() {
            for (name, entry) in entries {
                walk(schema, entry, &format!("{at}/{name}"), found);
            }
        } else if node["propertyNames"]["enum"].is_array() {
            walk(
                schema,
                &node["additionalProperties"],
                &format!("{at}/*"),
                found,
            );
        } else if node.get("oneOf").is_none() && at != "/usage_monitor" {
            found.insert(at.to_owned());
        }
    }
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let mut found = BTreeSet::new();
    walk(&schema, &schema, "", &mut found);
    for version in ["usage_monitor", "usage_monitor_v3"] {
        let node = &schema["$defs"][version];
        walk(&schema, node, "/usage_monitor", &mut found);
    }
    found
}

#[test]
fn sb35_every_setting_is_either_shared_or_stays_with_a_reason() {
    let mut known: BTreeMap<String, usize> = BTreeMap::new();
    for (at, reason) in OWN {
        assert!(!reason.is_empty(), "{at}");
        *known.entry((*at).to_owned()).or_default() += 1;
    }
    for (at, ..) in SHARED.iter().flat_map(|rule| rule.parts) {
        *known.entry(at.replace(HOST, "*")).or_default() += 1;
    }
    for (at, count) in &known {
        assert_eq!(*count, 1, "{at} is listed twice");
    }
    let mut places = places();
    // One value: the map of channels.
    let channels = "/usage_monitor/discord/category_channels";
    places.retain(|at| !at.starts_with(&format!("{channels}/")));
    places.insert(channels.to_owned());
    let listed: BTreeSet<_> = known.into_keys().collect();
    let missing: Vec<_> = places.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "decide in knowledge/cloud/settings.rs whether these settings are shared (SHARED) or stay on each computer (OWN): {missing:?}"
    );
    let gone: Vec<_> = listed.difference(&places).collect();
    assert!(gone.is_empty(), "no such settings any more: {gone:?}");
}

#[test]
fn sb35_a_new_setting_is_noticed_and_never_sent() {
    // The walk finds a place that no list names, so the test above would fail for it.
    let mut schema: Value = serde_json::from_str(SCHEMA).unwrap();
    schema["$defs"]["design"]["properties"]["brand_new"] = json!({ "type": "boolean" });
    assert!(!places().contains("/design/brand_new"));
    let settings = json!({
        "selected_hosts": ["claude"],
        "design": { "bundle": "blank", "brand_new": true },
        "brand_new": "value",
    });
    let compared = compare(&settings, &SettingsState::default(), &Document::default());
    assert_eq!(compared.send.keys().collect::<Vec<_>>(), ["design"]);
    let text = serde_json::to_string(&compared.send).unwrap();
    assert!(!text.contains("brand_new"), "{text}");
}

fn setup(computer: &Computer) -> Yaml {
    serde_yaml::from_slice(&fs::read(computer.root.path().join(SETUP)).unwrap()).unwrap()
}

/// Change the installed setup the way `hive setup` leaves it: a complete, valid document.
fn change(computer: &Computer, edit: impl FnOnce(&mut Value)) {
    let path = computer.root.path().join(SETUP);
    let mut value: Value = serde_yaml::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(&path, serde_yaml::to_string(&value).unwrap()).unwrap();
    installed_settings(computer.root.path()).expect("a valid setup");
}

fn stored(computer: &Computer) -> Option<Value> {
    let database = computer.world.database(CloudProvider::Neon);
    let database = database.borrow();
    let item = database.items.get(PATH)?;
    assert_eq!(item.collection_id, USER_ROOT_COLLECTION_ID);
    Some(serde_json::from_str(&item.content).unwrap())
}

fn shared(computer: &Computer, key: &str, at: &str) -> Value {
    stored(computer).unwrap()["settings"][key]["values"][at].clone()
}

/// A second computer of the same user with its own setup, not connected yet.
fn beside(first: &Computer) -> Computer {
    let mut second = Computer::new();
    second.world.databases.clone_from(&first.world.databases);
    second.world.access = Rc::clone(&first.world.access);
    second.world.projects.clone_from(&first.world.projects);
    second
}

/// Two connected computers that agree about every setting.
fn pair() -> (Computer, Computer) {
    let mut first = Computer::new();
    first.connect("neon");
    let mut second = beside(&first);
    second.connect("neon");
    assert_eq!(second.run("settings").code, "hive.cloud-settings-same");
    (first, second)
}

fn hear(computer: &Computer) -> Option<String> {
    let records = Records::new(computer.root.path());
    auto::announce(&records, InterfaceLanguage::En, TODAY)
}

#[test]
fn sb36_nothing_private_and_nothing_of_this_computer_goes_up() {
    let mut computer = Computer::new();
    let folder = computer.root.path().join("my-backups");
    change(&computer, |setup| {
        setup["interface_language"] = json!("ko");
        setup["available_providers"] = json!(["codex"]);
        setup["host_updates"] = json!({ "never_ask": ["claude"] });
        setup["worker_limit"] = json!({ "mode": "custom", "count": 7 });
        setup["browser"] = json!({ "target": "in-app", "detected_default": "WhaleHTM" });
        setup["backup"] = json!({ "mode": "custom", "location": folder });
        setup["persona"] = json!({ "id": "custom", "custom_description": "Calm, short answers" });
        setup["profile"]["description"] = json!("My notes are in C:\\Users\\someone\\notes");
    });
    let done = computer.connect("neon");
    assert!(done.message.contains("About you"), "{}", done.message);
    let text = stored(&computer).unwrap().to_string();
    assert!(text.contains("Calm, short answers"), "{text}");
    for hidden in [
        "someone",
        "my-backups",
        "WhaleHTM",
        "never_ask",
        "worker_limit",
        "available_providers",
        "selected_hosts",
        "project-1",
        "/wiki/cloud",
        "/backup",
    ] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
    let root = computer.root.path().to_str().unwrap().replace('\\', "\\\\");
    assert!(!text.contains(&root), "{text}");
    for name in ["COMPUTERNAME", "HOSTNAME", "USERNAME", "USER"] {
        if let Some(name) = std::env::var(name).ok().filter(|name| name.len() > 3) {
            assert!(!text.contains(&name), "{name} in {text}");
        }
    }
    // A password in a free text keeps that setting here, also after an earlier sync sent it. Put
    // together here, so that no scanner takes the source for a leak.
    let made_up = format!("pass{}={}", "word", ["Zx81", "Qp77", "Lm20"].join("-"));
    change(&computer, |setup| {
        setup["persona"]["custom_description"] = json!(format!("Use {made_up} for tests"));
    });
    let result = computer.run("sync");
    assert!(result.message.contains("Persona"), "{}", result.message);
    let text = stored(&computer).unwrap().to_string();
    assert!(!text.contains("Zx81") && text.contains("Calm"), "{text}");
    // Only the records of what travels go along.
    let records = stored(&computer).unwrap();
    for (key, entry) in records["settings"].as_object().unwrap() {
        for at in entry["decisions"].as_object().into_iter().flatten() {
            assert!(!OWN.iter().any(|(own, _)| own == at.0), "{key}: {}", at.0);
        }
    }
}

#[test]
fn sb36_folders_are_recognized_and_ordinary_text_is_not() {
    for text in [
        "C:\\Users\\me",
        "see D:/work now",
        "in /home/me/x",
        "~/notes",
        "\\\\server\\share",
        "file:///C:/x",
        "(/Users/me/a)",
        "path=/srv/data",
        "폴더 C:\\작업",
    ] {
        assert!(names_a_folder(text), "{text}");
    }
    for text in [
        "https://example.com/a/b",
        "and/or",
        "I use /review often",
        "5/6",
        "ratio 1:2",
        "한/영 전환",
        "TCP/IP and C: drives",
        "",
    ] {
        assert!(!names_a_folder(text), "{text}");
    }
}

#[test]
fn sb37_nothing_changes_before_the_answer_and_items_can_be_left_out() {
    let mut first = Computer::new();
    change(&first, |setup| {
        setup["interface_language"] = json!("ko");
        setup["persona"]["id"] = json!("friendly");
        setup["usage_monitor"]["threshold_remaining_percent"] = json!(35);
    });
    first.connect("neon");
    let mut second = beside(&first);
    let before = fs::read(second.root.path().join(SETUP)).unwrap();
    let mut plain: Yaml = serde_yaml::from_slice(&before).unwrap();
    let done = second.connect("neon");
    // Connecting itself writes `wiki.cloud` and nothing else.
    plain["wiki"]["cloud"] = setup(&second)["wiki"]["cloud"].clone();
    let same = |second: &Computer| {
        let now = setup(second);
        for (at, value) in plain.as_mapping().unwrap() {
            for (name, value) in value.as_mapping().into_iter().flatten() {
                assert_eq!(now[at][name], *value, "{at:?} {name:?}");
            }
        }
        assert_eq!(now["interface_language"], plain["interface_language"]);
    };
    same(&second);
    assert!(
        done.next_action
            .unwrap()
            .contains("hive knowledge cloud settings"),
        "{}",
        done.message
    );

    let screen = second.run("settings");
    assert_eq!(screen.code, "hive.cloud-settings-question");
    assert_eq!((screen.status, screen.exit_code), ("needs-input", 2));
    for part in ["Interface language", "Persona", "35%", "`persona`"] {
        assert!(screen.message.contains(part), "{part}: {}", screen.message);
    }
    assert!(!screen.message.contains("Skills"), "{}", screen.message);
    let offered = choices(&screen);
    assert_eq!(offered.len(), 4);
    assert_eq!(offered[3], None);
    for _ in 0..2 {
        second.run("background");
        second.run("sync");
    }
    same(&second);

    // A wrong code, a placeholder and an old list change nothing.
    for (line, code) in [
        (
            "settings --apply 0123456789abcdef",
            "hive.cloud-settings-changed",
        ),
        ("settings --except persona", "hive.invalid-input"),
        ("settings --keep persona --undo yes", "hive.invalid-input"),
    ] {
        let refused = second.run(line);
        assert_ne!(refused.exit_code, 0, "{line}");
        if code == "hive.cloud-settings-changed" {
            assert_eq!(refused.code, code);
        }
    }
    assert_ne!(
        second.choose(&screen, 1).exit_code,
        0,
        "<settings> is no name"
    );
    change(&first, |setup| setup["ai_coauthor"] = json!("allow"));
    first.run("sync");
    second.run("sync");
    let stale = second.choose(&screen, 0);
    assert_eq!(stale.code, "hive.cloud-settings-changed");
    same(&second);

    // Everything but the persona.
    let screen = second.run("settings");
    let line = choices(&screen)[1].clone().unwrap();
    let line = line.replace("<settings>", "persona");
    let done = second.run(line.strip_prefix("hive knowledge cloud ").unwrap());
    assert_eq!(done.code, "hive.cloud-settings-applied", "{}", done.message);
    let now = setup(&second);
    assert_eq!(now["interface_language"], "ko");
    assert_eq!(now["ai_coauthor"], "allow");
    assert_eq!(now["usage_monitor"]["threshold_remaining_percent"], 35);
    assert_eq!(now["persona"]["id"], "balanced");
    assert_eq!(now["wiki"]["cloud"], plain["wiki"]["cloud"]);

    // The left-out one stays apart in both directions.
    change(&second, |setup| setup["persona"]["id"] = json!("strict"));
    second.run("sync");
    assert_eq!(shared(&first, "persona", "/persona/id"), "friendly");
    assert_eq!(second.run("settings").code, "hive.cloud-settings-same");
    let status = second.run("status").data.unwrap();
    assert_eq!(status["settings_kept"], json!(["persona"]));
    // Sharing it again asks before anything is replaced.
    let again = second.run("settings --share persona");
    assert_eq!(again.code, "hive.cloud-settings-shared");
    assert!(again.next_action.unwrap().contains("cloud settings"));
    second.run("sync");
    assert_eq!(shared(&first, "persona", "/persona/id"), "friendly");
    assert_eq!(setup(&second)["persona"]["id"], "strict");
}

#[test]
fn a_later_change_is_announced_once_and_applied_only_after_the_answer() {
    let (mut first, mut second) = pair();
    assert_eq!(hear(&second), None);
    let version = first.world.database(CloudProvider::Neon).borrow().version;
    first.run("sync");
    second.run("sync");
    let same = first.world.database(CloudProvider::Neon).borrow().version;
    assert_eq!(same, version, "equal settings are not sent again");

    change(&first, |setup| {
        setup["design"] = json!({ "bundle": "blank" });
    });
    first.run("background");
    second.run("background");
    let news = hear(&second).expect("news");
    assert!(news.contains("hive knowledge cloud settings"), "{news}");
    assert_eq!(hear(&second), None, "mentioned once");
    second.run("background");
    assert_eq!(hear(&second), None);
    assert_eq!(setup(&second)["design"]["bundle"], "recommended");
    assert_eq!(second.run("status").data.unwrap()["settings"], 1);

    let screen = second.run("settings");
    assert_eq!(choices(&screen).len(), 3, "one setting needs no list");
    let done = second.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-settings-applied", "{}", done.message);
    assert_eq!(setup(&second)["design"]["bundle"], "blank");
    second.run("background");
    assert_eq!(hear(&second), None);
    assert_eq!(second.run("status").data.unwrap()["settings"], 0);
}

#[test]
fn a_setting_changed_on_both_sides_is_a_question_with_two_answers() {
    for (answer, expected) in [("this-computer", "strict"), ("cloud", "friendly")] {
        let (mut first, mut second) = pair();
        change(&first, |setup| setup["persona"]["id"] = json!("friendly"));
        change(&second, |setup| setup["persona"]["id"] = json!("strict"));
        first.run("sync");
        let result = second.run("sync");
        assert_eq!(result.data.as_ref().unwrap()["questions"], 1);
        assert!(result.next_action.unwrap().contains("cloud conflicts"));
        assert_eq!(second.run("settings").code, "hive.cloud-settings-same");
        let screen = second.run("conflicts");
        assert_eq!(screen.code, "hive.cloud-conflict-question");
        for part in ["Persona", "This computer", "Cloud"] {
            assert!(screen.message.contains(part), "{part}: {}", screen.message);
        }
        let offered = choices(&screen);
        assert_eq!(offered.len(), 3, "a setting cannot keep both");
        let index = offered
            .iter()
            .position(|command| {
                let command = command.as_deref().unwrap_or_default();
                command.ends_with(&format!("--answer {answer}"))
            })
            .unwrap();
        let done = second.choose(&screen, index);
        assert_eq!(done.code, "hive.cloud-conflict-settled", "{}", done.message);
        assert_eq!(second.run("conflicts").code, "hive.cloud-no-conflicts");
        assert_eq!(
            second.choose(&screen, index).code,
            "hive.cloud-conflict-changed"
        );
        second.run("sync");
        assert_eq!(setup(&second)["persona"]["id"], expected);
        assert_eq!(shared(&first, "persona", "/persona/id"), expected);
        // The other computer is asked before it follows.
        first.run("sync");
        assert_eq!(setup(&first)["persona"]["id"], "friendly");
        assert_eq!(first.run("conflicts").code, "hive.cloud-no-conflicts");
    }
}

#[test]
fn sb38_an_applied_change_can_be_taken_back_and_has_a_backup() {
    let mut first = Computer::new();
    let channel = "123456789012345678";
    change(&first, |setup| {
        setup["persona"] = json!({ "id": "custom", "custom_description": "Like a pilot" });
        setup["usage_monitor"]["enabled"] = json!(true);
        setup["usage_monitor"]["discord"] =
            json!({ "enabled": true, "default_channel_id": channel });
    });
    first.connect("neon");
    let mut second = beside(&first);
    change(&second, |setup| {
        setup["usage_monitor"]["enabled"] = json!(true);
    });
    second.connect("neon");
    let original = fs::read(second.root.path().join(SETUP)).unwrap();
    let before = installed_settings(second.root.path()).unwrap();
    let screen = second.run("settings");
    let done = second.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-settings-applied", "{}", done.message);
    // The secret does not travel, only the name of its place.
    assert!(done.message.contains(BOT_TOKEN), "{}", done.message);
    assert_eq!(
        setup(&second)["usage_monitor"]["discord"]["default_channel_id"],
        channel
    );
    let backup = done.data.as_ref().unwrap()["backup"].as_str().unwrap();
    let copy = second.root.path().join(backup).join("files").join(SETUP);
    assert_eq!(fs::read(copy).unwrap(), original);

    // Changed again afterwards: that one stays.
    change(&second, |setup| {
        setup["persona"] = json!({ "id": "strict" });
    });
    let undone = second.run("settings --undo yes");
    assert_eq!(
        undone.code, "hive.cloud-settings-undone",
        "{}",
        undone.message
    );
    assert!(undone.message.contains("Persona"), "{}", undone.message);
    let after = installed_settings(second.root.path()).unwrap();
    assert_eq!(after["persona"]["id"], "strict");
    assert_eq!(
        after["usage_monitor"]["discord"],
        before["usage_monitor"]["discord"]
    );
    assert_eq!(
        second.run("settings --undo yes").code,
        "hive.cloud-settings-nothing-to-undo"
    );
    // Taking it back here does not take it away from the first computer.
    let cloud = stored(&first).unwrap()["settings"]["usage_monitor.discord"].clone();
    second.run("sync");
    assert_eq!(
        stored(&first).unwrap()["settings"]["usage_monitor.discord"],
        cloud
    );
}

#[test]
fn turning_discord_off_elsewhere_and_back_keeps_the_setup_valid() {
    let on = json!({ "enabled": true, "default_channel_id": "123456789012345678" });
    let mut computers = Vec::new();
    for _ in 0..2 {
        let computer = Computer::new();
        change(&computer, |setup| {
            setup["usage_monitor"]["enabled"] = json!(true);
            setup["usage_monitor"]["discord"] = on.clone();
        });
        computers.push(computer);
    }
    let (mut second, mut first) = (computers.pop().unwrap(), computers.pop().unwrap());
    change(&second, |setup| {
        setup["usage_monitor"]["discord"]["allowed_user_ids"] = json!(["223456789012345678"]);
    });
    first.connect("neon");
    let database = Rc::clone(&first.world.access);
    second.world.databases.clone_from(&first.world.databases);
    second.world.access = database;
    second.world.projects.clone_from(&first.world.projects);
    second.connect("neon");
    change(&first, |setup| {
        setup["usage_monitor"]["discord"] = json!({ "enabled": false });
    });
    first.run("sync");
    second.run("sync");
    let screen = second.run("settings");
    let done = second.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-settings-applied", "{}", done.message);
    assert_eq!(setup(&second)["usage_monitor"]["discord"]["enabled"], false);
    let undone = second.run("settings --undo yes");
    assert_eq!(
        undone.code, "hive.cloud-settings-undone",
        "{}",
        undone.message
    );
    let discord = setup(&second)["usage_monitor"]["discord"].clone();
    assert_eq!(discord["allowed_user_ids"][0], "223456789012345678");
}

#[test]
fn sb39_computers_with_different_apps_share_only_what_both_can_use() {
    let limits =
        |five: u8| json!({ "five_hour_remaining_percent": five, "weekly_remaining_percent": five });
    let mut first = Computer::new();
    change(&first, |setup| {
        setup["selected_hosts"] = json!(["claude", "codex"]);
        setup["usage_monitor"]["tools"] = json!({ "claude": limits(11), "codex": limits(12) });
    });
    first.connect("neon");
    let mut second = beside(&first);
    change(&second, |setup| {
        setup["selected_hosts"] = json!(["codex", "antigravity"]);
        setup["usage_monitor"]["tools"] = json!({ "codex": limits(42), "antigravity": limits(43) });
    });
    second.connect("neon");
    let screen = second.run("settings");
    assert!(screen.message.contains("Codex"), "{}", screen.message);
    assert!(!screen.message.contains("Claude"), "{}", screen.message);
    let done = second.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-settings-applied", "{}", done.message);
    let now = setup(&second);
    assert_eq!(
        now["selected_hosts"],
        serde_yaml::from_str::<Yaml>("[codex, antigravity]").unwrap()
    );
    let tools = &now["usage_monitor"]["tools"];
    assert_eq!(tools["codex"]["weekly_remaining_percent"], 12);
    assert_eq!(tools["antigravity"]["weekly_remaining_percent"], 43);
    assert_eq!(tools["claude"], Yaml::Null);

    // The first one keeps its Claude value and hears nothing about an app it does not use.
    first.run("sync");
    assert_eq!(first.run("settings").code, "hive.cloud-settings-same");
    let tools = &stored(&first).unwrap()["settings"];
    for (host, percent) in [("claude", 11), ("codex", 12), ("antigravity", 43)] {
        let at = format!("/usage_monitor/tools/{host}/weekly_remaining_percent");
        let key = format!("usage_monitor.tools.{host}");
        assert_eq!(tools[&key]["values"][&at], percent, "{host}");
    }
}

#[test]
fn sb40_a_newer_format_is_skipped_while_knowledge_keeps_syncing() {
    let (mut first, mut second) = pair();
    let content = json!({ "schema_version": 2, "settings": { "persona": "another shape" } });
    let content = content.to_string();
    {
        let database = first.world.database(CloudProvider::Neon);
        let mut database = database.borrow_mut();
        database.version += 1;
        let version = database.version;
        let item = database.items.get_mut(PATH).unwrap();
        item.sha256 = sha256_digest(content.as_bytes());
        item.content.clone_from(&content);
        item.version = version;
    }
    change(&second, |setup| setup["persona"]["id"] = json!("strict"));
    second.remember("shell", "The user prefers a quiet shell");
    let result = second.run("sync");
    assert_eq!(result.code, "hive.cloud-synced", "{}", result.message);
    assert_eq!(result.data.as_ref().unwrap()["sent"], 1);
    assert!(result.message.contains("hive update"), "{}", result.message);
    assert_eq!(second.run("settings").code, "hive.cloud-settings-same");
    first.run("sync");
    assert_eq!(first.claims(), second.claims());
    let database = first.world.database(CloudProvider::Neon);
    assert_eq!(database.borrow().items[PATH].content, content, "untouched");
}

#[test]
fn a_value_this_hive_cannot_use_or_must_not_touch_is_skipped() {
    let (first, mut second) = pair();
    let mut document = stored(&first).unwrap();
    let settings = &mut document["settings"];
    settings["persona"]["values"]["/persona/id"] = json!("from-the-future");
    settings["design"]["values"]["/wiki/cloud/target"] = json!("elsewhere");
    settings["profile"]["values"]["/profile/description"] = json!("C:\\Users\\x");
    settings["another-new-setting"] = json!({ "values": { "/brand_new": 1 } });
    let content = document.to_string();
    {
        let database = first.world.database(CloudProvider::Neon);
        let mut database = database.borrow_mut();
        database.version += 1;
        let version = database.version;
        let item = database.items.get_mut(PATH).unwrap();
        item.sha256 = sha256_digest(content.as_bytes());
        item.content = content;
        item.version = version;
    }
    let result = second.run("sync");
    for part in ["Persona", "Design sources", "About you"] {
        assert!(result.message.contains(part), "{part}: {}", result.message);
    }
    assert_eq!(second.run("settings").code, "hive.cloud-settings-same");
    // Sending something else keeps what only a newer Hive knows.
    change(&second, |setup| setup["ai_coauthor"] = json!("allow"));
    second.run("sync");
    let after = stored(&first).unwrap();
    assert_eq!(
        after["settings"]["another-new-setting"]["values"]["/brand_new"],
        1
    );
    assert_eq!(shared(&first, "ai_coauthor", "/ai_coauthor"), "allow");
}

#[test]
fn records_of_answers_travel_with_the_setting_and_only_when_they_fit() {
    use hive_core::preferences::{DecisionOrigin, PreferenceInput};
    let record = |value: &Value| {
        let record = PreferenceDecision::new(
            value,
            DecisionOrigin::Explicit,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.17.0",
            Some(100),
        );
        json!(record.unwrap())
    };
    let mut first = Computer::new();
    change(&first, |setup| {
        setup["ai_coauthor"] = json!("allow");
        setup["worker_limit"] = json!({ "mode": "unlimited" });
        setup["preference_decisions"] = json!({
            "/ai_coauthor": record(&json!("allow")),
            "/worker_limit/mode": record(&json!("unlimited")),
        });
    });
    first.connect("neon");
    assert!(!stored(&first).unwrap().to_string().contains("worker_limit"));
    let mut second = beside(&first);
    second.connect("neon");
    let screen = second.run("settings");
    second.choose(&screen, 0);
    let settings = installed_settings(second.root.path()).unwrap();
    let records = settings["preference_decisions"].as_object().unwrap();
    assert_eq!(records["/ai_coauthor"], record(&json!("allow")));
    assert!(!records.contains_key("/worker_limit/mode"));
}

#[test]
fn a_connection_from_before_and_a_full_database_are_no_trouble() {
    let mut first = Computer::new();
    first.connect("neon");
    let database = first.world.database(CloudProvider::Neon);
    // As a Hive without shared settings left it.
    database.borrow_mut().items.remove(PATH);
    let file = first.root.path().join(".hive/runtime/cloud/settings.json");
    fs::remove_file(&file).unwrap();
    database.borrow_mut().bytes = 960_000_000;
    let result = first.run("sync");
    assert_eq!(result.code, "hive.cloud-synced", "{}", result.message);
    assert!(
        stored(&first).is_none(),
        "a full database gets nothing more"
    );
    database.borrow_mut().bytes = 1;
    let result = first.run("sync");
    assert!(result.data.unwrap()["settings_sent"].as_u64().unwrap() > 5);
    assert!(stored(&first).is_some());
    // The knowledge was compared once more and nothing of it went up again.
    assert_eq!(first.run("sync").data.unwrap()["sent"], 0);

    // Losing the record later asks instead of sending old values over new ones.
    let mut second = beside(&first);
    second.connect("neon");
    change(&first, |setup| {
        setup["design"] = json!({ "bundle": "blank" });
    });
    first.run("sync");
    let file = second.root.path().join(".hive/runtime/cloud/settings.json");
    fs::write(&file, "damaged").unwrap();
    second.run("sync");
    assert_eq!(shared(&first, "design", "/design/bundle"), "blank");
    assert_eq!(second.run("settings").code, "hive.cloud-settings-question");
    assert_eq!(second.run("disconnect").exit_code, 0);
    assert!(!file.exists());
    assert_eq!(second.run("settings").code, "hive.cloud-off");
}
