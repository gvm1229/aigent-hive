//! OV170-248 tests HV-1 to HV-13. No test runs a real host program or a real update.
use super::*;
use crate::test_tempdir;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const SETUP: &str = "schema_version: 1\ninterface_language: ko\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\n  - claude\n  - antigravity\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {}\n";
const CURRENT: [&str; 3] = ["0.179.0", "2.1.355", "1.5.32"];

/// Host programs that report the given versions; a successful update moves to `after`.
struct Fake {
    versions: Mutex<Vec<(Host, String)>>,
    after: Option<&'static str>,
    failure: Option<&'static str>,
    updates: AtomicUsize,
}

impl Fake {
    /// In the order Codex, Claude Code, Antigravity CLI; an empty text is an unknown version.
    fn new(versions: [&str; 3]) -> Self {
        Self {
            versions: Mutex::new(
                Host::ALL
                    .into_iter()
                    .zip(versions.map(str::to_owned))
                    .collect(),
            ),
            after: None,
            failure: None,
            updates: AtomicUsize::new(0),
        }
    }

    fn updates(&self) -> usize {
        self.updates.load(Ordering::SeqCst)
    }
}

impl Programs for Fake {
    fn version(&self, host: Host) -> Option<String> {
        let versions = self.versions.lock().unwrap();
        let found = versions.iter().find(|(item, _)| *item == host)?;
        (!found.1.is_empty()).then(|| found.1.clone())
    }

    fn update(&self, host: Host) -> Result<(), String> {
        self.updates.fetch_add(1, Ordering::SeqCst);
        if let Some(reason) = self.failure {
            return Err(reason.to_owned());
        }
        if let Some(after) = self.after {
            let mut versions = self.versions.lock().unwrap();
            versions.retain(|(item, _)| *item != host);
            versions.push((host, after.to_owned()));
        }
        Ok(())
    }
}

fn user(setup: &str) -> tempfile::TempDir {
    let root = test_tempdir();
    std::fs::create_dir_all(root.path().join(".hive/config")).unwrap();
    std::fs::write(root.path().join(".hive/config/user-setup.yml"), setup).unwrap();
    root
}

fn everything() -> Facts {
    Facts {
        selected: Host::ALL.to_vec(),
        usage_on: true,
        ..Facts::default()
    }
}

fn screen(host: Host, surface: Surface, text: &str) -> Screen {
    Screen {
        host,
        surface,
        current: parse_three_part_version(text).unwrap(),
    }
}

fn features(gap: &Gap) -> Vec<HostFeature> {
    match &gap.problem {
        Problem::TooOld { missing, .. } => missing.iter().map(|row| row.feature).collect(),
        Problem::TooNew => Vec::new(),
    }
}

fn result() -> ActionResult {
    finished("success", 0, "test", "done".to_owned(), json!({}))
}

fn state_file(root: &Path) -> PathBuf {
    root.join(STATE)
}

fn answer(root: &Path, host: Host, mode: Mode, programs: &Fake) -> ActionResult {
    let arguments = Arguments {
        host,
        mode,
        user_root: root.to_owned(),
    };
    execute(&arguments, programs)
}

/// HV-1: just below, at and above every verified terminal minimum of each host.
#[test]
fn hv_1_below_at_and_above_each_minimum() {
    for (host, below, at, above, missing) in [
        (
            Host::Codex,
            "0.146.9",
            "0.147.0",
            "0.147.1",
            vec![HostFeature::CustomAgents],
        ),
        (
            Host::Claude,
            "2.1.286",
            "2.1.287",
            "2.1.288",
            vec![HostFeature::UsageMeasurement, HostFeature::PluginNotices],
        ),
        (
            Host::Antigravity,
            "1.1.17",
            "1.1.18",
            "1.1.19",
            vec![HostFeature::UsageMeasurement],
        ),
    ] {
        let found = gaps(&everything(), &[screen(host, Surface::Terminal, below)]);
        assert_eq!(found.len(), 1, "{host:?}");
        assert_eq!(features(&found[0]), missing, "{host:?}");
        for enough in [at, above] {
            let found = gaps(&everything(), &[screen(host, Surface::Terminal, enough)]);
            assert!(found.is_empty(), "{host:?} {enough}");
        }
    }
    // One bundle names the highest minimum.
    let found = gaps(
        &everything(),
        &[screen(Host::Codex, Surface::Terminal, "0.144.9")],
    );
    assert_eq!(found[0].key(), "codex/terminal/0.144.9/0.147.0");
    assert_eq!(features(&found[0]).len(), 3);
}

/// HV-2: the same combination is told once; a new version is a new combination.
#[test]
fn hv_2_a_combination_is_told_once() {
    let root = user(SETUP);
    let old = Fake::new(["0.140.0", CURRENT[1], CURRENT[2]]);
    let first = session_start_with(root.path(), &old).expect("told");
    assert!(
        first.contains("0.140.0") && first.contains("0.147.0"),
        "{first}"
    );
    assert_eq!(session_start_with(root.path(), &old), None);
    let newer = Fake::new(["0.146.0", CURRENT[1], CURRENT[2]]);
    assert!(session_start_with(root.path(), &newer).is_some());
    assert_eq!(session_start_with(root.path(), &newer), None);
}

/// HV-3: an unknown version, an unselected host and a feature turned off say nothing.
#[test]
fn hv_3_nothing_is_said_without_a_reason() {
    let root = user(SETUP);
    for versions in [["", "", ""], ["0.140.0-dev", "x", "1.0"], CURRENT] {
        assert_eq!(session_start_with(root.path(), &Fake::new(versions)), None);
    }
    let unselected = user(&SETUP.replace("  - claude\n  - antigravity\n", ""));
    let old_others = Fake::new([CURRENT[0], "2.1.1", "1.1.8"]);
    assert_eq!(session_start_with(unselected.path(), &old_others), None);
    assert!(!state_file(unselected.path()).exists());

    let off = Facts {
        usage_on: false,
        ..everything()
    };
    let agy = [screen(Host::Antigravity, Surface::Terminal, "1.1.17")];
    assert!(gaps(&off, &agy).is_empty(), "usage is turned off");
    let claude = [screen(Host::Claude, Surface::Terminal, "2.1.286")];
    let connected = Facts {
        claude_status_line: true,
        ..everything()
    };
    assert_eq!(
        features(&gaps(&connected, &claude)[0]),
        [HostFeature::PluginNotices],
        "the status line measures"
    );
    let blocked = Facts {
        claude_plugin_blocked: true,
        ..everything()
    };
    assert!(
        gaps(&blocked, &claude).is_empty(),
        "an update changes nothing"
    );
    assert_eq!(
        session_start_with(&root.path().join("none"), &old_others),
        None
    );
}

/// HV-4: each screen is judged by its own version.
#[test]
fn hv_4_only_the_old_screen_is_named() {
    let terminal = |version| screen(Host::Claude, Surface::Terminal, version);
    let desktop = |version| screen(Host::Claude, Surface::Desktop, version);
    let found = gaps(&everything(), &[terminal("2.1.286"), desktop("2.1.286")]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].screen.surface, Surface::Terminal);
    let found = gaps(&everything(), &[terminal("2.1.287"), desktop("2.1.285")]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].screen.surface, Surface::Desktop);
}

/// HV-5: a record that cannot be written shows nothing and stops nothing.
#[test]
fn hv_5_an_unwritable_record_never_stops_work() {
    let root = user(SETUP);
    // A folder where the record file belongs.
    std::fs::create_dir_all(state_file(root.path())).unwrap();
    let old = Fake::new(["0.140.0", CURRENT[1], CURRENT[2]]);
    assert_eq!(session_start_with(root.path(), &old), None);
    let mut finished_setup = result();
    ask_with(
        root.path(),
        &old,
        &mut "1\n".as_bytes(),
        &mut Vec::new(),
        &mut finished_setup,
    );
    assert_eq!((finished_setup.exit_code, old.updates()), (0, 0));
    let later = answer(root.path(), Host::Codex, Mode::Later, &old);
    assert_eq!(later.code, "hive.host-update-answer-not-stored");
}

/// HV-6: above the checked range Hive, not the host, is the one to update.
#[test]
fn hv_6_a_newer_host_points_to_a_hive_update() {
    let root = user(SETUP);
    let newer = Fake::new(["1.0.0", "3.0.0", "3.0.0"]);
    let text = session_start_with(root.path(), &newer).unwrap();
    assert_eq!(text.matches("`hive update`").count(), 3, "{text}");
    assert!(
        !text.contains("codex update") && !text.contains("--confirm"),
        "{text}"
    );
    let confirmed = answer(root.path(), Host::Claude, Mode::Confirm, &newer);
    assert_eq!(confirmed.code, "hive.host-update-not-needed");
    assert_eq!(newer.updates(), 0);
    let hint = unsupported_hint(SelectedHost::Codex, (1, 0, 0));
    assert!(hint.contains("hive update"), "{hint}");
    let hint = unsupported_hint(SelectedHost::Claude, (2, 0, 9));
    assert!(
        hint.contains("2.1.0") && hint.contains("claude update"),
        "{hint}"
    );
}

/// HV-7: both languages name the feature, both versions and the command.
#[test]
fn hv_7_korean_and_english() {
    let versions = ["0.140.0", "2.1.286", "1.1.17"];
    let ko = session_start_with(user(SETUP).path(), &Fake::new(versions)).unwrap();
    let english = SETUP.replace("interface_language: ko", "interface_language: en");
    let en = session_start_with(user(&english).path(), &Fake::new(versions)).unwrap();
    for text in [&ko, &en] {
        for part in [
            "0.140.0",
            "0.147.0",
            "2.1.286",
            "2.1.287",
            "1.1.17",
            "1.1.18",
            "`codex update`",
            "`claude update`",
            "`agy update`",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
    assert!(ko.contains("제가 자동으로 업데이트할까요?") && ko.contains("사용량 자동 측정"));
    assert!(ko.contains("배경 서버") && ko.contains("다시 시작"), "{ko}");
    assert!(en.contains("Shall I update it for you?") && en.contains("automatic usage"));
    assert!(!en.contains(|c: char| ('가'..='힣').contains(&c)), "{en}");
}

/// HV-8: nothing but an explicit yes runs an update command.
#[test]
fn hv_8_no_update_without_a_yes() {
    let old = || Fake::new(["0.140.0", CURRENT[1], CURRENT[2]]);
    for typed in ["", "\n", "2\n", "3\n", "yes\n", "네\n1", "codex=2\n"] {
        let root = user(SETUP);
        let programs = old();
        ask_with(
            root.path(),
            &programs,
            &mut typed.as_bytes(),
            &mut Vec::new(),
            &mut result(),
        );
        let expected = usize::from(typed == "네\n1");
        assert_eq!(programs.updates(), expected, "{typed:?}");
    }
    let root = user(SETUP);
    let programs = old();
    session_start_with(root.path(), &programs);
    for mode in [Mode::Preview, Mode::Later, Mode::NeverAsk] {
        assert_eq!(
            answer(root.path(), Host::Codex, mode, &programs).exit_code,
            0
        );
    }
    report_with(root.path(), &programs);
    assert_eq!(programs.updates(), 0);
}

/// HV-9: one question covers exactly the selected hosts that are too old.
#[test]
fn hv_9_only_old_selected_hosts_are_asked() {
    let root = user(&SETUP.replace("  - antigravity\n", ""));
    let programs = Fake::new(["0.140.0", CURRENT[1], "1.1.8"]);
    let text = session_start_with(root.path(), &programs).unwrap();
    assert!(
        text.contains("`hive host update --host codex --confirm --output json`"),
        "{text}"
    );
    assert!(
        !text.contains("Antigravity") && !text.contains("Claude Code"),
        "{text}"
    );

    let root = user(SETUP);
    let programs = Fake {
        after: Some("2.1.355"),
        ..Fake::new(["0.140.0", "2.1.200", CURRENT[2]])
    };
    let mut screen = Vec::new();
    let mut outcome = result();
    ask_with(
        root.path(),
        &programs,
        &mut "claude=1 codex=3\n".as_bytes(),
        &mut screen,
        &mut outcome,
    );
    let screen = String::from_utf8(screen).unwrap();
    assert_eq!(screen.matches("제가 자동으로 업데이트할까요?").count(), 1);
    assert_eq!(programs.updates(), 1, "{}", outcome.message);
    assert!(
        outcome.message.contains("2.1.200 → 2.1.355"),
        "{}",
        outcome.message
    );
    let saved = load_config(root.path()).unwrap();
    assert_eq!(saved.host_updates.never_ask, [SelectedHost::Codex]);
}

/// HV-10: "later" lasts 7 days for the same versions; "do not ask" lasts until setup undoes it.
#[test]
fn hv_10_later_and_never() {
    let root = user(SETUP);
    let programs = Fake::new(["0.140.0", CURRENT[1], CURRENT[2]]);
    assert!(session_start_with(root.path(), &programs)
        .unwrap()
        .contains("--confirm"));
    let later = answer(root.path(), Host::Codex, Mode::Later, &programs);
    assert_eq!(later.code, "hive.host-update-later");
    assert_eq!(session_start_with(root.path(), &programs), None);
    let key = "codex/terminal/0.140.0/0.147.0";
    let stored = |root: &Path| -> Record {
        serde_json::from_slice(&std::fs::read(state_file(root)).unwrap()).unwrap()
    };
    let until = stored(root.path()).later[key];
    assert!(until.abs_diff(now() + 7 * 86_400) < 60);
    assert!(!stored(root.path()).may_ask(key, until - 1));
    // Seven days later the question comes back, once.
    change(root.path(), |record| {
        record.later.insert(key.to_owned(), now() - 1);
        Some(())
    })
    .unwrap();
    assert!(session_start_with(root.path(), &programs)
        .unwrap()
        .contains("--confirm"));
    assert_eq!(session_start_with(root.path(), &programs), None);

    let refused = answer(root.path(), Host::Codex, Mode::NeverAsk, &programs);
    assert_eq!(
        refused.code, "hive.host-update-never-ask",
        "{}",
        refused.message
    );
    let newer = Fake::new(["0.141.0", CURRENT[1], CURRENT[2]]);
    let text = session_start_with(root.path(), &newer).expect("the notice itself stays");
    assert!(!text.contains("--confirm"), "{text}");
    let words = |host: &str| {
        ["--scope", "user", "--host-update-ask", host, "--user-root"]
            .map(str::to_owned)
            .into_iter()
            .chain([root.path().to_str().unwrap().to_owned()])
            .collect::<Vec<_>>()
    };
    assert!(handles_setup(&words("codex")));
    assert_eq!(
        ask_again(&words("codex")).unwrap().code,
        "hive.host-update-ask-again"
    );
    let text = session_start_with(root.path(), &newer).expect("asked again");
    assert!(text.contains("--confirm"), "{text}");
    assert!(ask_again(&words("vim")).is_err());
}

/// HV-11: success, failure, still too old and an unreadable version are four results.
#[test]
fn hv_11_update_results_differ() {
    let run = |after, failure, version: &str| {
        let root = user(SETUP);
        let programs = Fake {
            after,
            failure,
            ..Fake::new([version, CURRENT[1], CURRENT[2]])
        };
        let done = answer(root.path(), Host::Codex, Mode::Confirm, &programs);
        assert!(!state_file(root.path()).exists(), "a yes is stored nowhere");
        (done, programs.updates())
    };
    let (done, _) = run(Some("0.179.0"), None, "0.140.0");
    assert_eq!((done.code, done.exit_code), ("hive.host-updated", 0));
    let data = done.data.unwrap();
    assert_eq!(data["version_before"], "0.140.0");
    assert_eq!(data["version_after"], "0.179.0");
    assert_eq!(data["version_needed"], "0.147.0");

    let (done, _) = run(None, Some("EBUSY: file in use"), "0.140.0");
    assert_eq!((done.code, done.exit_code), ("hive.host-update-failed", 1));
    for part in ["EBUSY: file in use", "0.140.0", "`codex update`"] {
        assert!(done.message.contains(part), "{}", done.message);
    }
    let (done, _) = run(Some("0.146.0"), None, "0.140.0");
    assert_eq!(
        (done.code, done.exit_code),
        ("hive.host-update-still-old", 5)
    );
    assert!(done.message.contains("0.147.0"), "{}", done.message);
    let (done, _) = run(Some(""), None, "0.140.0");
    assert_eq!(
        (done.code, done.exit_code),
        ("hive.host-update-unverified", 5)
    );
    // Nothing runs without a need or a readable version.
    let (done, updates) = run(None, None, "0.179.0");
    assert_eq!((done.code, updates), ("hive.host-update-not-needed", 0));
    let (done, updates) = run(None, None, "");
    assert_eq!(
        (done.code, updates),
        ("hive.host-update-version-unknown", 0)
    );
    let unselected = user(&SETUP.replace("  - codex\n", ""));
    let programs = Fake::new(["0.140.0", CURRENT[1], CURRENT[2]]);
    let done = answer(unselected.path(), Host::Codex, Mode::Confirm, &programs);
    assert_eq!(
        (done.code, programs.updates()),
        ("hive.host-update-not-selected", 0)
    );
}

/// HV-12: where nobody can answer there is a notice and no question; the next session asks.
#[test]
fn hv_12_no_question_without_input() {
    let root = user(SETUP);
    let programs = Fake::new(["0.140.0", CURRENT[1], CURRENT[2]]);
    let (due, _) = due(root.path(), &programs, false);
    assert_eq!((due.lines.len(), due.offers.len()), (1, 0));
    assert!(!due.lines[0].contains("--confirm"));
    assert_eq!(programs.updates(), 0);
    let text = session_start_with(root.path(), &programs).expect("asked where it can be");
    assert!(text.contains("--confirm"), "{text}");
    assert_eq!(session_start_with(root.path(), &programs), None);
}

/// HV-13: the desktop app and IDEs update themselves, so Hive never offers to.
#[test]
fn hv_13_apps_get_a_notice_without_an_offer() {
    let root = user(SETUP);
    let found = gaps(
        &everything(),
        &[screen(Host::Claude, Surface::Desktop, "2.1.200")],
    );
    let due = claim(root.path(), found, &|_| true, true);
    assert_eq!((due.lines.len(), due.offers.len()), (1, 0));
    assert!(
        due.lines[0].contains("앱의 업데이트 확인"),
        "{}",
        due.lines[0]
    );
    assert!(
        !due.lines[0].contains("`claude update`"),
        "{}",
        due.lines[0]
    );
}

#[test]
fn the_doctor_lists_every_host_screen_and_feature() {
    let root = user(SETUP);
    let programs = Fake::new(["0.140.0", CURRENT[1], ""]);
    let report = report_with(root.path(), &programs);
    let rows = report["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|host| host["requirements"].as_array().unwrap().len())
        .sum::<usize>();
    assert_eq!(rows, HOST_REQUIREMENTS.len());
    assert_eq!(report["notices"].as_array().unwrap().len(), 1);
    let lines = report["lines"].to_string();
    assert!(lines.contains("0.147.0 이상(부족)"), "{lines}");
    assert!(lines.contains("버전 확인 못함"), "{lines}");
    assert!(
        !state_file(root.path()).exists(),
        "the doctor writes nothing"
    );
    assert_eq!(
        report_with(&root.path().join("none"), &programs)["configured"],
        false
    );
}

#[test]
fn the_command_line_takes_one_host_and_one_answer() {
    let root = test_tempdir();
    let words = |extra: &[&str]| {
        let root = root.path().to_str().unwrap();
        ["update", "--user-root", root]
            .iter()
            .chain(extra)
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    let parsed = parse(&words(&["--host", "codex", "--output", "json"])).unwrap();
    assert_eq!((parsed.host, parsed.mode), (Host::Codex, Mode::Preview));
    let parsed = parse(&words(&["--confirm", "--host", "antigravity"])).unwrap();
    assert_eq!(
        (parsed.host, parsed.mode),
        (Host::Antigravity, Mode::Confirm)
    );
    for refused in [
        vec![],
        vec!["--host", "vim"],
        vec!["--host"],
        vec!["--host", "codex", "--confirm", "--later"],
        vec!["--host", "codex", "--output", "yaml"],
        vec!["--host", "codex", "--host", "claude"],
    ] {
        assert!(parse(&words(&refused)).is_err(), "{refused:?}");
    }
    assert!(parse(&["status".to_owned()]).is_err());
}

/// The updater starts what a shell would start, passes one fixed word, gives no input and keeps
/// the program's own error.
#[test]
fn a_launcher_runs_with_a_fixed_argument_and_no_input() {
    let folder = test_tempdir();
    let (name, body) = if cfg!(windows) {
        (
            "fakehost.cmd",
            "@echo off\r\nset line=none\r\nset /p line=\r\necho %1 %line%\r\nif exist \"%~dp0fail\" exit /b 7\r\n",
        )
    } else {
        (
            "fakehost",
            "#!/bin/sh\nline=none\nread -r line || line=none\necho \"$1 $line\"\n[ ! -e \"$(dirname \"$0\")/fail\" ] || exit 7\n",
        )
    };
    let path = folder.path().join(name);
    std::fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let search = std::env::join_paths([PathBuf::from("relative"), folder.path().to_owned()]);
    let found = launcher_in("fakehost", &search.unwrap()).expect("found on PATH");
    assert_eq!(found, path);
    run_to_end(&found, "update", Duration::from_secs(30)).unwrap();
    std::fs::write(folder.path().join("fail"), "").unwrap();
    let error = run_to_end(&found, "update", Duration::from_secs(30)).unwrap_err();
    assert!(
        error.contains("update none") && error.contains('7'),
        "{error}"
    );
    assert_eq!(launcher("codex"), None, "tests never reach a real host");
}

/// OV170-402: an answered version question replaces its own lines and keeps the hook notice.
#[test]
fn the_codex_hook_notice_survives_the_version_answer() {
    let hooks = "Aigent Hive: Codex ... `/hooks`".to_owned();
    let mut result = result();
    carry(&mut result, &hooks, true);
    assert!(result.message.contains("`/hooks`"));
    add(&mut result, &["updated".to_owned()]);
    let message = result.message.clone();
    carry(&mut result, &hooks, false);
    carry(&mut result, &hooks, false);
    assert_eq!(result.message, message);
    let data = result.data.unwrap();
    assert_eq!(data["host_version_notice"], json!(["updated", hooks]));
}

/// OV170-405: every command in the question runs as it is written, one host at a time.
#[test]
fn the_question_names_commands_that_run_as_written() {
    for language in ["en", "ko"] {
        let setup = SETUP.replace(
            "interface_language: ko",
            &format!("interface_language: {language}"),
        );
        let root = user(&setup);
        let programs = Fake::new(["0.140.0", "2.0.0", CURRENT[2]]);
        let text = session_start_with(root.path(), &programs).unwrap();
        let commands = text
            .split('`')
            .filter(|part| part.starts_with("hive host update --host"))
            .collect::<Vec<_>>();
        assert_eq!(commands.len(), 6, "{text}");
        for host in ["codex", "claude"] {
            for choice in ["--confirm", "--later", "--never-ask"] {
                let command = format!("hive host update --host {host} {choice} --output json");
                assert!(commands.contains(&command.as_str()), "{text}");
            }
        }
        assert!(!text.contains(['<', '>', '|']), "{text}");
    }
}
