//! SB-29 to SB-34: a second computer joins, meets existing knowledge and loses its access.

use super::*;

const NAMES: [&str; 3] = ["neon", "mongodb", "supabase"];

fn provider(name: &str) -> CloudProvider {
    CloudProvider::parse(name).unwrap()
}

/// The first computer of an account, connected and with one fact.
fn first(name: &str) -> Computer {
    let mut computer = Computer::new();
    computer.write_page("The dark theme is the default.");
    computer.connect(name);
    computer
}

fn second(name: &str, first: &Computer) -> Computer {
    let mut computer = Computer::empty().sign_in_like(first);
    let done = computer.join(name);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    computer
}

/// Every file of the folder by name.
fn texts(folder: &Path) -> BTreeMap<String, String> {
    let entries = fs::read_dir(folder).into_iter().flatten();
    entries
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect()
}

impl Computer {
    /// A page both computers can have under one name with different text.
    fn write_page(&self, body: &str) {
        let folder = self.root.path().join(".hive/knowledge/Wiki");
        fs::create_dir_all(&folder).unwrap();
        let text = format!("---\nschema_version: 1\nid: theme\nkind: concept\nsummary: theme summary\ntags:\n- stable\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: '2026-08-01T00:00:00Z'\nupdated_at: '2026-08-01T00:00:00Z'\n---\n\n{body}\n");
        fs::write(folder.join("theme.md"), text).unwrap();
        hive_wiki::store::RagStore::open(self.root.path())
            .unwrap()
            .rebuild()
            .unwrap();
    }

    /// Every fact and page of this computer.
    fn knowledge(&self) -> BTreeMap<String, String> {
        let folder = self.root.path().join(".hive/knowledge");
        let mut all = texts(&folder.join("Claims/user-root"));
        all.extend(texts(&folder.join("Wiki")));
        all
    }

    fn holds(&self, fact: &str) -> bool {
        self.knowledge().values().any(|text| text.contains(fact))
    }

    fn created(&self) -> bool {
        let words = ["projects create", "clusters create", "db query", "install"];
        let made = |line: &String| words.iter().any(|word| line.contains(word));
        self.world.ran.iter().any(made)
    }

    fn sync(&mut self) -> KnowledgeResult {
        let result = self.run("sync");
        assert_eq!(result.code, "hive.cloud-synced", "{}", result.message);
        result
    }

    /// Every file of the backups a result names.
    fn backups(&self, result: &KnowledgeResult) -> BTreeMap<String, String> {
        let (_, places) = result
            .message
            .split_once("changed or went away: ")
            .expect("the message names the backup");
        let places = places.lines().next().unwrap().split(", ");
        let mut all = BTreeMap::new();
        for place in places {
            let folder = self.root.path().join(place);
            let folder = folder.join(".hive/portable/collections/user-root");
            all.extend(texts(&folder.join("Claims")));
            all.extend(texts(&folder.join("Wiki")));
        }
        all
    }
}

#[test]
fn sb29_a_second_computer_joins_with_nothing_but_a_sign_in() {
    for name in NAMES {
        let mut one = first(name);
        let mut two = Computer::empty().sign_in_like(&one);
        two.world.signed_in = false;
        let step = two.run(&format!("join {name}"));
        assert_eq!(step.code, "hive.cloud-sign-in-needed");
        two.world.signed_in = true;
        let screen = two.run(&format!("join {name}"));
        assert_eq!(
            screen.code, "hive.cloud-confirmation-needed",
            "{}",
            screen.message
        );
        assert!(screen.message.contains("your other computer already uses"));
        if name != "mongodb" {
            // Atlas shows nothing before there is a database user.
            let facts = "last sync 2026-12-25, 2 pieces of knowledge";
            assert!(screen.message.contains(facts), "{}", screen.message);
        }
        assert_eq!(two.world.changes(), Vec::<&String>::new(), "{name}");
        // Without knowledge here there is nothing to ask about.
        let done = two.choose(&screen, 0);
        assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
        assert!(!two.created(), "{:?}", two.world.ran);
        assert_eq!(two.knowledge(), one.knowledge());
        assert_ne!(two.id(), one.id());

        two.remember("shell", "The user prefers a quiet shell");
        two.sync();
        one.sync();
        assert!(one.holds("a quiet shell"));
        assert_eq!(two.knowledge(), one.knowledge());

        let status = one.run("status");
        assert_eq!(status.data.as_ref().unwrap()["computers"][1]["number"], 2);
        for text in [
            "computer 1 (this computer) · last sync 2026-12-25",
            "computer 2 · ",
        ] {
            assert!(status.message.contains(text), "{}", status.message);
        }
        // Joining again only syncs.
        let before = two.world.changes().len();
        assert_eq!(
            two.run(&format!("join {name}")).code,
            "hive.cloud-connected"
        );
        assert_eq!(two.world.changes().len(), before);
    }
}

#[test]
fn sb30_without_a_copy_nothing_is_created_and_the_ways_on_are_shown() {
    for name in NAMES {
        // Another account, or an account that never had Hive.
        let mut computer = Computer::empty();
        let step = computer.run(&format!("join {name}"));
        assert_eq!(step.code, "hive.cloud-copy-not-found", "{}", step.message);
        assert!(step.message.contains("organizations: Home"));
        let offers = choices(&step);
        assert!(offers[0].as_ref().unwrap().contains("login"));
        assert_eq!(offers[1].as_deref(), Some("hive setup --join"));
        assert_eq!(offers[2], None);
        assert_eq!(offers[3].as_deref(), Some("hive setup --join separate"));

        // A project of the user that only has the same name.
        let id = "abcdefghijklmnopqrst";
        let entry = (
            provider(name),
            id.into(),
            "hive-knowledge".into(),
            "ACTIVE_HEALTHY",
        );
        computer.world.projects.push(entry);
        let step = computer.run(&format!("join {name}"));
        assert_eq!(step.code, "hive.cloud-copy-not-found", "{}", step.message);
        assert!(step.message.contains("without Hive knowledge"));
        assert_eq!(computer.world.changes(), Vec::<&String>::new());
        assert!(computer.cloud().is_none());
    }
}

#[test]
fn sb30_an_atlas_cluster_without_hive_data_leaves_no_user_behind() {
    let one = first("mongodb");
    let mut two = Computer::empty().sign_in_like(&one);
    let database = one.world.database(CloudProvider::Mongodb);
    database.borrow_mut().installed = false;
    let step = two.join("mongodb");
    assert_eq!(step.code, "hive.cloud-copy-not-found", "{}", step.message);
    assert_eq!(one.world.access.borrow().mongodb.len(), 1);
    assert!(!database.borrow().installed);
    assert!(two.world.keys.0.borrow().is_empty());
}

#[test]
fn sb30_several_copies_are_told_apart_by_date_and_size() {
    let one = first("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    let other = Rc::new(RefCell::new(Database {
        installed: true,
        ..Database::default()
    }));
    two.world.more.insert("project-2".into(), other);
    let entry = (
        CloudProvider::Neon,
        "project-2".into(),
        "hive-knowledge".into(),
        "",
    );
    two.world.projects.insert(0, entry);
    let step = two.run("join neon");
    assert_eq!(step.code, "hive.cloud-copy-question", "{}", step.message);
    let labels = step.data.as_ref().unwrap()["choices"].to_string();
    assert!(
        labels.contains("Home · project-1 · last sync 2026-12-25, 2 pieces")
            && labels.contains("Home · project-2 · last sync unknown, 0 pieces"),
        "{labels}"
    );
    let command = choices(&step)[0].clone().unwrap();
    assert_eq!(command, "hive setup --join neon --project project-1");
    // The choice is remembered through the next steps.
    let screen = two.choose(&step, 0);
    assert_eq!(screen.code, "hive.cloud-confirmation-needed");
    let done = two.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert_eq!(two.cloud().unwrap().target, "project-1");
    assert_eq!(two.knowledge(), one.knowledge());
}

#[test]
fn sb30_a_newer_paused_or_paid_copy_is_not_used() {
    for name in NAMES {
        let one = first(name);
        let database = one.world.database(provider(name));
        database.borrow_mut().newer = true;
        let mut two = Computer::empty().sign_in_like(&one);
        let step = two.join(name);
        assert_eq!(step.code, "hive.cloud-update-required", "{}", step.message);
        assert!(step.message.contains("hive update"));
        assert!(two.cloud().is_none());
    }

    let one = first("supabase");
    let mut two = Computer::empty().sign_in_like(&one);
    two.world.projects[0].3 = "INACTIVE";
    assert_eq!(two.run("join supabase").code, "hive.cloud-paused");
    two.world.projects[0].3 = "ACTIVE_HEALTHY";
    let screen = two.run("join supabase");
    // "Another plan, or I cannot tell".
    assert_eq!(two.choose(&screen, 2).code, "hive.cloud-not-free");
    assert!(two.cloud().is_none());

    for plan in ["launch", "something-new"] {
        let one = first("neon");
        let mut two = Computer::empty().sign_in_like(&one);
        two.world.organizations = vec![("org-one", "Home", plan)];
        assert_eq!(two.run("join neon").code, "hive.cloud-not-free", "{plan}");
        assert_eq!(two.world.changes(), Vec::<&String>::new());
    }
    let one = first("mongodb");
    let mut two = Computer::empty().sign_in_like(&one);
    two.world.cluster = Some("M10");
    assert_eq!(two.run("join mongodb").code, "hive.cloud-not-free");
    assert_eq!(two.world.changes(), Vec::<&String>::new());
}

#[test]
fn sb30_tables_without_a_list_of_computers_get_one_when_a_computer_joins() {
    for name in ["neon", "supabase"] {
        let one = first(name);
        let database = one.world.database(provider(name));
        database.borrow_mut().old = true;
        database.borrow_mut().computers.clear();
        let two = second(name, &one);
        assert!(!database.borrow().old, "{name}");
        assert_eq!(database.borrow().computers.len(), 1);
        assert_eq!(two.knowledge(), one.knowledge());
    }
}

/// An older computer with another text of one page, another answer under the key of one fact,
/// and a fact of its own.
fn older(name: &str, one: &Computer) -> Computer {
    let mut two = Computer::empty().sign_in_like(one);
    two.remember("editor", "The user prefers a light editor");
    two.remember("mouse", "The user prefers a small mouse");
    two.write_page("The light theme is the default.");
    let screen = two.run(&format!("join {name}"));
    let question = two.choose(&screen, 0);
    assert_eq!(
        question.code, "hive.cloud-merge-question",
        "{}",
        question.message
    );
    assert!(question.message.contains("already holds 3 pieces"));
    assert_eq!(two.world.changes(), Vec::<&String>::new());
    two
}

#[test]
fn sb31_following_the_cloud_backs_up_first_and_asks_about_the_rest() {
    for name in NAMES {
        let mut one = first(name);
        let mut two = older(name, &one);
        let before = two.knowledge();
        let step = two.run(&format!("join {name} --merge cloud"));
        assert_eq!(
            step.code, "hive.cloud-local-only-question",
            "{}",
            step.message
        );
        assert!(step.message.contains("The user prefers a small mouse"));
        assert!(!step.message.contains("light editor"), "{}", step.message);
        assert!(two.holds("a dark editor") && !two.holds("a light editor"));
        assert!(two.holds("The dark theme") && !two.holds("The light theme"));
        assert!(two.holds("a small mouse"));
        one.sync();
        assert!(!one.holds("a small mouse"), "nothing went up unasked");

        // Whatever changed or went away is in the backup, byte for byte.
        let now = two.knowledge();
        let lost: BTreeMap<_, _> = before
            .into_iter()
            .filter(|(file, text)| now.get(file) != Some(text))
            .collect();
        assert_eq!(lost.len(), 2);
        assert_eq!(two.backups(&step), lost);
        let folder = two.root.path().join(".hive/knowledge/Wiki/theme.md");
        let followed = fs::read_to_string(&folder).unwrap();
        fs::write(&folder, &lost["theme.md"]).unwrap();
        assert!(
            two.holds("The light theme"),
            "putting the backup back works"
        );
        fs::write(&folder, followed).unwrap();

        // Until the user answers, no sync sends it, and a sync asks again.
        let again = two.run("sync");
        assert_eq!(again.code, step.code, "{}", again.message);
        assert!(two.run("status").message.contains("kept only here: 1"));

        let sent = two.choose(&step, 0);
        assert_eq!(sent.data.as_ref().unwrap()["sent"], 1, "{}", sent.message);
        one.sync();
        assert!(one.holds("a small mouse"));
        assert_eq!(one.knowledge(), two.knowledge());
    }
}

#[test]
fn sb31_knowledge_of_one_computer_can_stay_or_go() {
    let one = first("neon");
    let database = one.world.database(CloudProvider::Neon);
    let files = database.borrow().items.len();
    let mut two = older("neon", &one);
    let step = two.run("join neon --merge cloud");
    let kept = two.choose(&step, 1);
    assert_eq!(kept.code, "hive.cloud-synced", "{}", kept.message);
    assert!(two.holds("a small mouse"));
    two.sync();
    assert_eq!(database.borrow().items.len(), files);

    // The mark is the answer: the old screen's "delete" no longer reaches it (OV170-428).
    assert_eq!(two.choose(&step, 2).code, "hive.cloud-synced");
    assert!(two.holds("a small mouse"));

    let one = first("neon");
    let database = one.world.database(CloudProvider::Neon);
    let files = database.borrow().items.len();
    let mut two = older("neon", &one);
    let step = two.run("join neon --merge cloud");
    let gone = two.choose(&step, 2);
    assert_eq!(gone.code, "hive.cloud-synced", "{}", gone.message);
    assert!(!two.holds("a small mouse"));
    let saved = two.backups(&gone);
    assert!(saved.values().any(|text| text.contains("a small mouse")));
    assert_eq!(database.borrow().items.len(), files);
}

/// Every difference becomes a question of `conflicts`, one after the other.
#[test]
fn sb31_one_by_one_keeps_this_computer_and_leads_through_every_difference() {
    let mut one = first("neon");
    let mut two = older("neon", &one);
    let before = two.knowledge();
    let step = two.run("join neon --merge one-by-one");
    assert_eq!(
        step.code, "hive.cloud-local-only-question",
        "{}",
        step.message
    );
    // The other answer to the known topic has a question of its own.
    assert!(step.message.contains("a small mouse"), "{}", step.message);
    assert!(!step.message.contains("light editor"), "{}", step.message);
    let now = two.knowledge();
    assert!(before.iter().all(|(file, text)| now[file] == *text));
    assert!(
        two.holds("a dark editor"),
        "what only the cloud had came in"
    );

    let sent = two.choose(&step, 0);
    assert_eq!(sent.code, "hive.cloud-synced", "{}", sent.message);
    assert_eq!(sent.data.as_ref().unwrap()["questions"], 2);
    assert!(sent.next_action.unwrap().contains("cloud conflicts"));
    let mut seen = String::new();
    for _ in 0..2 {
        let asked = two.run("conflicts");
        assert_eq!(asked.code, "hive.cloud-conflict-question");
        seen.push_str(&asked.message);
        let command = choices(&asked).into_iter().flatten();
        let cloud = command
            .into_iter()
            .find(|command| command.ends_with("--answer cloud"))
            .unwrap();
        let line = cloud.strip_prefix("hive knowledge cloud ").unwrap();
        assert_eq!(two.run(line).exit_code, 0);
    }
    for text in [
        "a dark editor",
        "a light editor",
        "The dark theme",
        "The light theme",
    ] {
        assert!(seen.contains(text), "{text}: {seen}");
    }
    assert_eq!(two.run("conflicts").code, "hive.cloud-no-conflicts");
    two.sync();
    one.sync();
    assert_eq!(one.run("conflicts").code, "hive.cloud-no-conflicts");
    assert!(one.holds("The dark theme") && one.holds("a small mouse"));
    assert!(two.holds("The dark theme") && !two.holds("The light theme"));
}

#[test]
fn sb31_a_first_sync_in_the_background_leaves_its_question_for_the_next_session() {
    let one = first("neon");
    let mut two = older("neon", &one);
    let database = one.world.database(CloudProvider::Neon);
    database.borrow_mut().cut_off = true;
    let step = two.run("join neon --merge cloud");
    assert_eq!(step.code, "hive.cloud-offline", "{}", step.message);
    database.borrow_mut().cut_off = false;
    let files = database.borrow().items.len();
    two.run("background");
    assert!(two.holds("a dark editor") && two.holds("a small mouse"));
    assert_eq!(database.borrow().items.len(), files);
    let news =
        super::super::auto::announce(&two.records(), InterfaceLanguage::En, TODAY).expect("news");
    assert!(news.contains("1 pieces of Hive knowledge only this computer has"));
    let step = two.run("sync");
    assert_eq!(step.code, "hive.cloud-local-only-question");
    assert_eq!(two.choose(&step, 1).code, "hive.cloud-synced");
    two.sync();
}

#[test]
fn sb31_leaving_this_computer_as_it_is_changes_nothing() {
    for name in NAMES {
        let one = first(name);
        let mut two = older(name, &one);
        let (before, version) = (
            two.knowledge(),
            one.world.database(provider(name)).borrow().version,
        );
        let question = two.run(&format!("join {name}"));
        assert_eq!(question.code, "hive.cloud-merge-question");
        let done = two.choose(&question, 2);
        assert_eq!(
            done.code, "hive.cloud-join-answer-saved",
            "{}",
            done.message
        );
        assert_eq!(two.knowledge(), before);
        assert!(two.cloud().is_none());
        assert!(two.records().connecting().is_none());
        assert!(two.world.keys.0.borrow().is_empty());
        assert_eq!(two.world.changes(), Vec::<&String>::new());
        assert_eq!(one.world.database(provider(name)).borrow().version, version);
    }
}

#[test]
fn sb31_an_interrupted_first_sync_keeps_the_answer() {
    let one = first("neon");
    let mut two = older("neon", &one);
    let database = one.world.database(CloudProvider::Neon);
    database.borrow_mut().cut_off = true;
    let step = two.run("join neon --merge cloud");
    assert_eq!(step.code, "hive.cloud-offline", "{}", step.message);
    assert!(step.message.contains("first sync is not done"));
    database.borrow_mut().cut_off = false;
    let files = database.borrow().items.len();
    // A plain sync, for example one that started by itself, still holds the answer.
    let step = two.run("sync");
    assert_eq!(
        step.code, "hive.cloud-local-only-question",
        "{}",
        step.message
    );
    assert!(two.holds("a dark editor"));
    assert_eq!(database.borrow().items.len(), files);
}

#[test]
fn connecting_to_a_copy_with_knowledge_never_sends_unasked() {
    // `connect` finds the same project; it does not know of another computer.
    let one = first("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    two.remember("mouse", "The user prefers a small mouse");
    let screen = two.run("connect --provider neon");
    let step = two.choose(&screen, 0);
    assert_eq!(
        step.code, "hive.cloud-local-only-question",
        "{}",
        step.message
    );
    assert!(two.holds("a dark editor") && two.holds("a small mouse"));
}

#[test]
fn sb32_the_guide_for_the_other_computer_holds_nothing_private() {
    for name in NAMES {
        let mut one = Computer::new();
        let done = one.connect(name);
        let guide = one.run("add-computer");
        assert_eq!(guide.code, "hive.cloud-computer-guide");
        let line = format!("hive setup --join {name}");
        assert!(guide.message.contains(&line) && done.message.contains(&line));
        assert_eq!(guide.data.as_ref().unwrap()["commands"][1], *line);
        let mut private: Vec<String> = SECRETS.map(str::to_owned).to_vec();
        private.extend(one.world.keys.0.borrow().values().cloned());
        private.extend([one.id(), one.cloud().unwrap().target, "Home".into()]);
        private.push("org-one".into());
        private.push(one.root.path().to_str().unwrap().to_owned());
        let text = serde_json::to_string(&guide).unwrap();
        for word in private {
            assert!(!text.contains(&word), "{name}: {word}");
        }
    }
    // The guide needs no network, and a computer without a cloud says how to start.
    let mut computer = Computer::new();
    assert_eq!(computer.run("add-computer").code, "hive.cloud-off");
    assert_eq!(computer.world.ran, Vec::<String>::new());
}

#[test]
fn sb33_a_removed_computer_is_out_and_the_others_go_on() {
    for name in ["neon", "mongodb"] {
        let mut one = first(name);
        let mut two = second(name, &one);
        let mut three = second(name, &one);
        let step = one.run("remove-computer");
        assert_eq!(step.code, "hive.cloud-computer-question");
        assert_eq!(choices(&step).len(), 3, "two computers and a way out");
        let step = one.run(&format!("remove-computer --computer {}", two.id()));
        assert_eq!(step.code, "hive.cloud-removal-confirmation-needed");
        let wrong = format!("remove-computer --computer {} --confirm yes", two.id());
        assert_eq!(one.run(&wrong).code, step.code);
        two.sync();

        let done = one.choose(&step, 0);
        assert_eq!(done.code, "hive.cloud-computer-removed", "{}", done.message);
        assert!(done.message.contains("change your"), "{}", done.message);
        assert_eq!(done.data.as_ref().unwrap()["removed"], *two.id());

        two.remember("mouse", "The user prefers a small mouse");
        let refused = two.run("sync");
        assert_eq!(
            refused.code, "hive.cloud-unauthorized",
            "{}",
            refused.message
        );
        assert!(refused.message.contains("keeps working"));
        assert!(two.holds("a dark editor") && two.holds("a small mouse"));
        for other in [&mut one, &mut three] {
            other.remember("shell", "The user prefers a quiet shell");
            other.sync();
            assert!(!other.holds("a small mouse"));
        }
        let status = three.run("status");
        let list = status.data.as_ref().unwrap()["computers"].as_array();
        assert_eq!(list.unwrap().len(), 2);
        let again = one.run(&format!("remove-computer --computer {}", two.id()));
        assert_eq!(again.code, "hive.cloud-computer-unknown");

        // Only a person who signs in there brings it back, with a new key.
        let back = two.run(&format!("join {name}"));
        assert_eq!(back.code, "hive.cloud-connected", "{}", back.message);
        one.sync();
        assert!(one.holds("a small mouse"));
    }
}

#[test]
fn sb33_a_removal_that_atlas_did_not_do_is_no_success() {
    let mut one = first("mongodb");
    let two = second("mongodb", &one);
    let step = one.run(&format!("remove-computer --computer {}", two.id()));
    one.world.keep_users = true;
    let failed = one.choose(&step, 0);
    assert_eq!(failed.code, "hive.cloud-removal-failed");
    one.world.keep_users = false;
    let done = one.choose(&step, 0);
    assert_eq!(done.code, "hive.cloud-computer-removed", "{}", done.message);
}

#[test]
fn sb33_supabase_blocks_a_computer_only_after_the_shared_key_changed() {
    let mut one = first("supabase");
    let mut two = second("supabase", &one);
    let mut three = second("supabase", &one);
    let step = one.run(&format!("remove-computer --computer {}", two.id()));
    assert_eq!(step.code, "hive.cloud-key-replacement-needed");
    assert!(step.message.contains("/settings/api-keys"));

    // The user's word is not enough: the old key still works.
    let still = one.choose(&step, 0);
    assert_eq!(
        still.code, "hive.cloud-old-key-still-works",
        "{}",
        still.message
    );
    let access = Rc::clone(&one.world.access);
    access.borrow_mut().supabase.push("sb_secret_second".into());
    assert_eq!(one.choose(&step, 0).code, "hive.cloud-old-key-still-works");
    two.sync();

    access.borrow_mut().supabase.remove(0);
    let done = one.choose(&step, 0);
    assert_eq!(done.code, "hive.cloud-computer-removed", "{}", done.message);
    assert!(done.message.contains("hive setup --join supabase"));
    one.sync();
    for other in [&mut two, &mut three] {
        assert_eq!(other.run("sync").code, "hive.cloud-unauthorized");
    }
    // The kept computer signs in once; it keeps its number and is asked nothing.
    let back = three.run("join supabase");
    assert_eq!(back.code, "hive.cloud-connected", "{}", back.message);
    let list = back.data.as_ref().unwrap();
    assert_eq!(list["conflicts"].as_array().unwrap().len(), 0);
    let status = one.sync();
    assert_eq!(status.exit_code, 0);
    let list = one.records().computers(&one.cloud().unwrap());
    let numbers: Vec<_> = list.iter().map(|computer| computer.number).collect();
    assert_eq!(numbers, [1, 3]);

    // The next removal needs another new key.
    let step = one.run(&format!("remove-computer --computer {}", three.id()));
    assert_eq!(one.choose(&step, 0).code, "hive.cloud-old-key-still-works");
}

#[test]
fn sb33_a_new_key_taken_by_connecting_again_counts_for_a_computer_not_seen_since() {
    let mut one = first("supabase");
    let two = second("supabase", &one);
    let access = Rc::clone(&one.world.access);
    access.borrow_mut().supabase = vec!["sb_secret_second".into()];
    assert_eq!(one.on("2026-12-28", "sync").code, "hive.cloud-unauthorized");
    let back = one.on("2026-12-28", "connect --provider supabase");
    assert_eq!(back.code, "hive.cloud-connected", "{}", back.message);
    let line = format!("remove-computer --computer {} --key-replaced yes", two.id());
    let done = one.on("2026-12-28", &line);
    assert_eq!(done.code, "hive.cloud-computer-removed", "{}", done.message);
}

#[test]
fn this_computer_and_a_lonely_one_are_not_removed() {
    let mut one = first("neon");
    assert_eq!(one.run("remove-computer").code, "hive.cloud-computer-none");
    let line = format!("remove-computer --computer {}", one.id());
    assert_eq!(one.run(&line).code, "hive.cloud-computer-is-this-one");
    one.sync();
    let mut off = Computer::new();
    assert_eq!(off.run("remove-computer").code, "hive.cloud-off");
}

#[test]
fn sb34_an_answered_question_is_not_asked_again() {
    let mut computer = Computer::new();
    let step = computer.run("join");
    assert_eq!(step.code, "hive.cloud-service-question");
    assert_eq!(choices(&step).len(), 4);
    let pending = |computer: &Computer| {
        let mut data = None;
        let root = computer.root.path();
        super::super::command::setup_offer(root, InterfaceLanguage::En, &mut data);
        data.unwrap()["cloud_sync"]["other_computer"]["question_pending"].clone()
    };
    assert_eq!(pending(&computer), true);
    let account = computer.choose(&step, 3);
    assert_eq!(account.code, "hive.cloud-account-question");
    assert!(!account.message.contains("sign up"));
    let root = computer.root.path().to_owned();
    let waiting = || super::super::command::pending_join(&root);
    assert_eq!(waiting(), Some(JoinAnswer::Unsure));
    let done = computer.choose(&account, 3);
    assert_eq!(done.code, "hive.cloud-join-answer-saved");
    assert_eq!((pending(&computer), waiting()), (json!(false), None));

    // The service that worked is remembered, and ending the connection ends the wish.
    let one = first("neon");
    let mut two = second("neon", &one);
    let root = two.root.path().to_owned();
    assert_eq!(two.records().join_answer(), Some(JoinAnswer::Neon));
    two.run("disconnect");
    assert_eq!(two.records().join_answer(), Some(JoinAnswer::Separate));
    assert_eq!(super::super::command::pending_join(&root), None);
}

#[test]
fn a_new_computer_finishes_its_first_setup_before_it_joins() {
    let one = first("neon");
    let mut two = Computer::empty().sign_in_like(&one);
    let setup = two.root.path().join(".hive/config/user-setup.yml");
    fs::remove_file(&setup).unwrap();
    let step = two.run("join neon");
    assert_eq!(step.code, "hive.cloud-setup-first", "{}", step.message);
    assert_eq!(two.world.ran, Vec::<String>::new());
    assert_eq!(two.records().join_answer(), Some(JoinAnswer::Neon));
    fs::write(&setup, SETUP).unwrap();
    assert_eq!(two.join("neon").code, "hive.cloud-connected");
}

#[test]
fn every_suggested_command_of_a_join_goes_on_with_the_join() {
    let one = first("mongodb");
    let mut two = Computer::empty().sign_in_like(&one);
    let root = two.root.path().to_str().unwrap().to_owned();
    let screen = two.run(&format!("join mongodb --user-root {root}"));
    for command in choices(&screen).into_iter().flatten() {
        assert!(command.starts_with("hive setup --join mongodb --confirm "));
        assert!(command.ends_with(&format!("--user-root \"{root}\"")));
    }
    for line in [
        "--join firebase",
        "--join neon --region x",
        "--join neon --merge both",
    ] {
        let words: Vec<_> = line.split(' ').map(str::to_owned).collect();
        let result = super::super::command::run_join(
            &[words, vec!["--user-root".into(), root.clone()]].concat(),
        );
        assert_eq!(result.exit_code, 2, "{line}: {}", result.message);
        assert_eq!(result.code, "hive.knowledge-invalid-input", "{line}");
    }
}
