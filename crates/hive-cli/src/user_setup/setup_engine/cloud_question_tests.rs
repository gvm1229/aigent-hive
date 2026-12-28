//! OV170-284: the question itself. SB-41, SB-42, SB-44 and SB-45 with a made-up start of the
//! connection; `upgrade_tests` of the cloud commands runs the connection behind it.
use super::*;
use std::cell::RefCell;
use std::fs;
use std::io::Cursor;

const OLD: &str = "0.16.1";
const NEW: &str = "0.17.0";
const NEXT: &str = "0.17.1";
const AFTER: &str = "0.18.0";
const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\nwork_style: entrust\n";

fn corpus(kind: &str) -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/schema-corpus")
        .join(kind);
    let mut found = Vec::new();
    for version in fs::read_dir(folder).unwrap().flatten() {
        let name = version.file_name().into_string().unwrap();
        if !name.starts_with('v') {
            continue;
        }
        for sample in fs::read_dir(version.path()).unwrap().flatten() {
            let text = fs::read_to_string(sample.path()).unwrap();
            found.push((format!("{name}/{:?}", sample.file_name()), text));
        }
    }
    found.sort();
    assert!(!found.is_empty(), "{kind}");
    found
}

fn home(setup: &str, answers: Option<&str>) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join(".hive/config")).unwrap();
    fs::write(root.path().join(user_setup::USER_SETUP_RELATIVE), setup).unwrap();
    if let Some(answers) = answers {
        fs::write(root.path().join(USER_FEATURE_ANSWERS_RELATIVE), answers).unwrap();
    }
    root
}

/// One end of an update in a terminal: what was shown and which connections were started.
fn update(root: &Path, package: &str, input: &str, works: bool) -> (String, Vec<String>) {
    let started = RefCell::new(Vec::new());
    let mut terminal = Terminal {
        reader: Cursor::new(input.as_bytes().to_vec()),
        writer: Vec::new(),
        language: InterfaceLanguage::En,
    };
    let mut start = |_: &Path, answer, service: &str| {
        // Nobody waits behind a person or a slow cloud.
        let cap = crate::user_install::open_user_root_for_setup(root).unwrap();
        drop(setup_lock::try_lock(&cap).expect("the lock is free"));
        started.borrow_mut().push(service_command(answer, service));
        (works, "the screen of the service".to_owned())
    };
    ask(root, package, &mut terminal, &mut start).unwrap();
    let shown = String::from_utf8(terminal.writer).unwrap();
    (shown, started.into_inner())
}

fn agent(root: &Path, package: &str, line: &str) -> Value {
    let mut words: Vec<_> = line.split(' ').map(str::to_owned).collect();
    words.extend(["--id", ID, "--output", "json", "--user-root"].map(str::to_owned));
    words.push(root.display().to_string());
    assert!(handles(&words));
    let result = parse(&words)
        .and_then(|request| run(&request, package))
        .unwrap();
    assert_eq!(result.exit_code, 0);
    serde_json::to_value(result).unwrap()
}

const PROMPT: &str = "Keep a copy of your Hive knowledge in a cloud too?";

/// SB-41: every settings and answers format of a stable release gets the question once and
/// keeps the answer and everything else.
#[test]
fn sb41_every_old_format_is_asked_once_and_keeps_its_answers() {
    let setups = corpus("user-setup");
    let answers = corpus("user-feature-answers");
    let olds: Vec<_> = answers
        .iter()
        .filter(|(name, _)| name.starts_with("v1"))
        .map(|(_, text)| Some(text.as_str()))
        .chain([None])
        .collect();
    let mut asked = 0;
    for (name, setup) in &setups {
        let setup = &format!("{}\nwork_style: entrust\n", setup.trim_end());
        // A sample whose user turned the wiki off has nothing to keep in a cloud.
        let keeps = home(setup, None);
        let possible = knowledge::cloud_copy_possible(keeps.path());
        for old in &olds {
            let root = home(setup, *old);
            let vector = |root: &Path| {
                let cap = crate::user_install::open_user_root_for_setup(root).unwrap();
                let mut answers = user_setup::load_feature_answers(&cap).unwrap().1;
                answers.cloud_copy = None;
                answers.schema_version = 1;
                answers
            };
            let before = vector(root.path());
            let (shown, _) = update(root.path(), NEW, "1\n", true);
            assert_eq!(shown.contains(PROMPT), possible, "{name}: {shown}");
            asked += usize::from(possible);
            for package in [NEW, NEXT, AFTER] {
                let (again, _) = update(root.path(), package, "2\n1\n", true);
                assert_eq!(again, "", "{name}");
                let claimed = agent(root.path(), package, "claim");
                assert_eq!(claimed["data"]["question_required"], false, "{name}");
            }
            assert_eq!(vector(root.path()), before, "{name}");
            let kept = fs::read_to_string(root.path().join(user_setup::USER_SETUP_RELATIVE));
            assert_eq!(&kept.unwrap(), setup, "{name}");
            if possible {
                let saved = record(root.path()).unwrap().unwrap();
                assert_eq!(saved.answer, Some(CloudCopyAnswer::Local));
                assert_eq!(saved.times_asked, 1);
            }
        }
    }
    assert!(asked >= olds.len() * 5, "only {asked} samples were asked");
}

/// SB-42: the four answers and no answer.
#[test]
fn sb42_every_answer_does_what_it_says() {
    let connect = "hive knowledge cloud connect --provider";
    for (input, answer, started) in [
        ("\n", Some(CloudCopyAnswer::Local), None),
        ("1\n", Some(CloudCopyAnswer::Local), None),
        (
            "2\n\n",
            Some(CloudCopyAnswer::New),
            Some(format!("{connect} neon")),
        ),
        (
            "2\n2\n",
            Some(CloudCopyAnswer::New),
            Some(format!("{connect} mongodb")),
        ),
        (
            "3\n3\n",
            Some(CloudCopyAnswer::OtherComputer),
            Some("hive setup --join supabase".to_owned()),
        ),
        (
            "3\n4\n",
            Some(CloudCopyAnswer::OtherComputer),
            Some("hive setup --join unsure".to_owned()),
        ),
        // The user stops at the service: nothing starts, and the way on is named.
        ("2\n", Some(CloudCopyAnswer::New), None),
        ("4\n", Some(CloudCopyAnswer::Later), None),
        ("", None, None),
        (":cancel\n", None, None),
    ] {
        let root = home(SETUP, None);
        let (shown, begun) = update(root.path(), NEW, input, true);
        assert!(shown.contains(PROMPT), "{input:?}: {shown}");
        for notice in [
            "Everything keeps working",
            "free plan",
            "confidential",
            "end-to-end",
            "disconnect",
        ] {
            let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(flat.contains(notice), "{notice}: {shown}");
        }
        assert_eq!(begun, Vec::from_iter(started), "{input:?}");
        let saved = record(root.path()).unwrap().unwrap();
        assert_eq!(saved.answer, answer, "{input:?}");
        let same_version = update(root.path(), NEW, "1\n", true).0;
        assert_eq!(same_version, "", "{input:?}");
        // Only "decide later" is asked again: once, after the next upgrade.
        let next = update(root.path(), NEXT, "4\n", true).0;
        assert_eq!(
            next.contains(PROMPT),
            answer == Some(CloudCopyAnswer::Later),
            "{input:?}"
        );
        assert_eq!(update(root.path(), AFTER, "1\n", true).0, "", "{input:?}");
    }
}

/// The agent of the next session: one session gets the question, with a command per answer.
#[test]
fn sb42_the_next_session_asks_when_the_update_could_not() {
    let root = home(SETUP, None);
    let line = session_line(root.path()).unwrap();
    assert!(line.contains("hive setup feature claim --id cloud-copy"));
    let status = agent(root.path(), NEW, "status");
    assert_eq!(status["data"]["question_pending"], true);
    assert_eq!(status["changed_paths"], json!([]));

    let first = agent(root.path(), NEW, "claim");
    assert_eq!(first["data"]["question_required"], true);
    let question = &first["data"]["question"];
    assert_eq!(question["prompt"], PROMPT);
    let ids = |question: &Value| -> Vec<String> {
        let choices = question["choices"].as_array().unwrap().iter();
        choices
            .map(|choice| choice["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids(question), ["local", "new", "other-computer", "later"]);
    assert_eq!(question["choices"][0]["default"], true);
    let command = question["choices"][1]["command"].as_str().unwrap();
    assert!(command.contains("--answer new --user-root"), "{command}");

    let second = agent(root.path(), NEW, "claim");
    assert_eq!(second["data"]["question_required"], false);
    assert_eq!(second["data"]["question"], Value::Null);
    assert_eq!(session_line(root.path()), None);

    let answered = agent(root.path(), NEW, "answer --answer new");
    let services = &answered["data"]["question"];
    assert_eq!(ids(services), ["neon", "mongodb", "supabase"]);
    let command = services["choices"][0]["command"].as_str().unwrap();
    assert!(command.starts_with("hive knowledge cloud connect --provider neon"));
    assert!(answered["next_action"].is_string());
    assert_eq!(answered["data"]["answer"], "new");
    let other = agent(root.path(), NEW, "answer --answer other-computer");
    let command = other["data"]["question"]["choices"][0]["command"].clone();
    assert!(command
        .as_str()
        .unwrap()
        .starts_with("hive setup --join neon"));
    let local = agent(root.path(), NEW, "answer --answer local");
    assert_eq!(local["data"]["question"], Value::Null);
    assert_eq!(local["next_action"], Value::Null);
    for wrong in [
        "answer",
        "answer --answer yes",
        "claim --answer new",
        "prompt",
    ] {
        let mut words: Vec<_> = wrong.split(' ').map(str::to_owned).collect();
        words.extend(["--id".to_owned(), ID.to_owned()]);
        assert!(parse(&words).is_err(), "{wrong}");
    }
}

/// Whoever said in the first setup that this is the only computer is not offered another one.
#[test]
fn the_only_computer_is_not_offered_another_connection() {
    let root = home(SETUP, None);
    knowledge::save_join_answer(root.path(), knowledge::JoinAnswer::First).unwrap();
    let (shown, _) = update(root.path(), NEW, "3\n", true);
    assert!(!shown.contains("Another computer"), "{shown}");
    let saved = record(root.path()).unwrap().unwrap();
    assert_eq!(saved.answer, Some(CloudCopyAnswer::Later));
    for answer in [knowledge::JoinAnswer::Separate, knowledge::JoinAnswer::Neon] {
        let root = home(SETUP, None);
        knowledge::save_join_answer(root.path(), answer).unwrap();
        assert_eq!(update(root.path(), NEW, "2\n1\n", true).0, "");
        assert_eq!(session_line(root.path()), None);
    }
}

/// SB-44: while an upgrade still converts something, nobody asks and nothing is written down.
#[test]
fn sb44_an_unfinished_conversion_holds_the_question() {
    let root = home(SETUP, None);
    let markers = root.path().join(".hive/migrations");
    fs::create_dir_all(&markers).unwrap();
    let pending = markers.join(format!("{}.pending", env!("CARGO_PKG_VERSION")));
    fs::write(&pending, "{\"status\":\"waiting\"}\n").unwrap();
    assert_eq!(
        update(root.path(), NEW, "2\n1\n", true),
        (String::new(), vec![])
    );
    assert_eq!(session_line(root.path()), None);
    let held = agent(root.path(), NEW, "claim");
    assert_eq!(held["data"]["question_required"], false);
    assert_eq!(held["data"]["question_pending"], false);
    assert_eq!(record(root.path()).unwrap(), None);
    fs::remove_file(pending).unwrap();
    assert!(session_line(root.path()).is_some());
    assert!(update(root.path(), NEW, "1\n", true).0.contains(PROMPT));
}

/// SB-45: a connection that fails leaves a finished update, a kept answer and the way on.
#[test]
fn sb45_a_failed_connection_is_only_a_notice() {
    let root = home(SETUP, None);
    let (shown, started) = update(root.path(), NEW, "2\n1\n", false);
    assert_eq!(started.len(), 1);
    assert!(shown.contains("The update is finished."), "{shown}");
    assert!(shown.contains("Only the cloud connection is not done yet."));
    assert!(shown.ends_with("  hive knowledge cloud connect --provider neon\n"));
    let saved = record(root.path()).unwrap().unwrap();
    assert_eq!(saved.answer, Some(CloudCopyAnswer::New));
    assert_eq!(update(root.path(), NEXT, "2\n1\n", false).0, "");
}

/// A record that cannot be read, and a lock another command holds, mean no question and no
/// error; the question then waits for a later moment.
#[test]
fn sb45_unreadable_answers_and_a_busy_lock_only_postpone() {
    for damaged in [
        "{",
        "schema_version: 9\n",
        "schema_version: 1\nfuture: yes\n",
    ] {
        let root = home(SETUP, Some(damaged));
        assert_eq!(update(root.path(), NEW, "1\n", true).0, "", "{damaged}");
        assert_eq!(session_line(root.path()), None);
        let kept = fs::read_to_string(root.path().join(USER_FEATURE_ANSWERS_RELATIVE));
        assert_eq!(kept.unwrap(), damaged);
    }
    let root = home(SETUP, None);
    let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
    let lease = setup_lock::lock(&cap).unwrap();
    let path = root.path().to_owned();
    std::thread::spawn(move || {
        assert_eq!(update(&path, NEW, "1\n", true).0, "");
        assert!(session_line(&path).is_some());
        ended(&path);
        assert_eq!(record(&path).unwrap(), None);
    })
    .join()
    .unwrap();
    drop(lease);
    assert!(update(root.path(), NEW, "1\n", true).0.contains(PROMPT));
}

/// The lock is free while the person thinks, and an answer another session saved meanwhile is
/// replaced by the newer one, not mixed up.
#[test]
fn the_setup_lock_is_free_while_the_question_waits() {
    struct Thinking(PathBuf, Cursor<&'static [u8]>);
    impl io::Read for Thinking {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.1.read(buffer)
        }
    }
    impl BufRead for Thinking {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            let cap = crate::user_install::open_user_root_for_setup(&self.0).unwrap();
            drop(setup_lock::try_lock(&cap).expect("free while the question is open"));
            assert_eq!(setup_lock::hand_over(&cap), None);
            save(&self.0, CloudCopyAnswer::Later, NEW).unwrap();
            self.1.fill_buf()
        }
        fn consume(&mut self, amount: usize) {
            self.1.consume(amount);
        }
    }
    let root = home(SETUP, None);
    let mut terminal = Terminal {
        reader: Thinking(root.path().to_owned(), Cursor::new(b"1\n")),
        writer: Vec::new(),
        language: InterfaceLanguage::Ko,
    };
    ask(
        root.path(),
        NEW,
        &mut terminal,
        &mut |_, _, _| unreachable!(),
    )
    .unwrap();
    let saved = record(root.path()).unwrap().unwrap();
    assert_eq!(saved.answer, Some(CloudCopyAnswer::Local));
    let shown = String::from_utf8(terminal.writer).unwrap();
    assert!(shown.contains("Hive 지식을 클라우드에도 보관할까요?"));
}

/// A downgrade or a numbered test of the same release is no upgrade back and forth.
#[test]
fn only_a_newer_package_asks_again() {
    let later = |asked_in: &str, times_asked| CloudCopyQuestion {
        times_asked,
        asked_in: asked_in.to_owned(),
        answer: Some(CloudCopyAnswer::Later),
        answered_at_unix: None,
    };
    assert!(is_open(None, NEW));
    assert!(is_open(Some(&later(NEW, 1)), NEXT));
    assert!(!is_open(Some(&later(NEW, 1)), NEW));
    assert!(!is_open(Some(&later(NEW, 1)), OLD));
    assert!(!is_open(Some(&later(NEW, 2)), NEXT));
}

/// Files without an answer about a cloud copy keep the format an older Hive reads.
#[test]
fn a_vector_answer_alone_keeps_the_old_format() {
    let root = home(SETUP, Some("schema_version: 1\nvector_search: \"no\"\n"));
    let cap = crate::user_install::open_user_root_for_setup(root.path()).unwrap();
    let (before, answers) = user_setup::load_feature_answers(&cap).unwrap();
    user_setup::save_feature_answers(&cap, before.as_deref(), &answers).unwrap();
    let text = || fs::read_to_string(root.path().join(USER_FEATURE_ANSWERS_RELATIVE)).unwrap();
    assert!(text().starts_with("schema_version: 1\n"));
    update(root.path(), NEW, "1\n", true);
    assert!(text().starts_with("schema_version: 2\n"));
    assert!(text().contains("vector_search: \"no\""));
}
