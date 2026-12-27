use super::*;
use hive_core::model_table::{file_url, TrustRoot, PACKAGE_FILES, REGISTRY_LATEST_URL};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;

const NOW: i64 = 20_803 * 86_400; // 2026-12-17

fn fixture(name: &str) -> Vec<u8> {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/model-table/signed");
    std::fs::read(dir.join(name)).unwrap()
}

/// Test trust root from the fixture produced by the Python publisher.
fn test_root() -> TrustRoot {
    TrustRoot::from_files(
        &fixture("recovery-key.json"),
        &fixture("trust.json"),
        &fixture("trust.json.sig"),
    )
    .unwrap()
}

#[derive(Default)]
struct Fake {
    files: BTreeMap<String, Result<Vec<u8>, String>>,
    asked: RefCell<Vec<String>>,
}

impl Fake {
    fn serving_fixture() -> Self {
        let mut fake = Self::default();
        fake.files.insert(
            REGISTRY_LATEST_URL.into(),
            Ok(br#"{"name":"aigent-hive-model-table","version":"1.0.1"}"#.to_vec()),
        );
        for name in PACKAGE_FILES {
            let source = if name == "model-tiers.toml" {
                "table.toml"
            } else {
                name
            };
            fake.files
                .insert(file_url("1.0.1", name), Ok(fixture(source)));
        }
        fake
    }
}

impl Transport for Fake {
    fn get(&self, url: &str, _max: usize) -> Result<Vec<u8>, String> {
        self.asked.borrow_mut().push(url.to_owned());
        self.files
            .get(url)
            .cloned()
            .unwrap_or_else(|| Err(format!("{url}: unreachable")))
    }
}

fn dirs(user_roster: &str) -> (tempfile::TempDir, Vec<String>) {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".hive")).unwrap();
    if !user_roster.is_empty() {
        std::fs::write(home.path().join(".hive/roster.toml"), user_roster).unwrap();
    }
    let path = home.path().to_string_lossy().into_owned();
    let args = vec![
        "--host".into(),
        "claude".into(),
        "--target".into(),
        path.clone(),
        "--user-root".into(),
        path,
        "--output".into(),
        "json".into(),
    ];
    (home, args)
}

#[test]
fn without_a_trust_root_the_defaults_answer_and_nothing_is_fetched() {
    let (_home, args) = dirs("");
    let fake = Fake::serving_fixture();
    let (value, code) = execute(&args, None, &fake, NOW).unwrap();
    assert_eq!(code, 0);
    assert!(fake.asked.borrow().is_empty());
    assert_eq!(value["table"]["use"], "seed");
    assert_eq!(value["refresh"]["decision"], "not-configured");
    // All roles, worker at each difficulty.
    assert_eq!(value["answers"].as_array().unwrap().len(), 5);
    assert!(value["answers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["model"]["source"] == "default"));
}

#[test]
fn the_first_choice_fetches_verifies_and_answers_from_the_table() {
    let (home, mut args) = dirs("");
    args.extend(["--role".into(), "worker".into()]);
    let fake = Fake::serving_fixture();
    let root = test_root();
    let (value, code) = execute(&args, Some(&root), &fake, NOW).unwrap();
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["refresh"]["result"]["status"], "updated");
    assert_eq!(value["table"]["use"], "verified");
    assert_eq!(value["table"]["version"], "1.0.1");
    assert_eq!(value["answers"][0]["model"]["value"], "fixture-model");
    assert_eq!(value["answers"][0]["model"]["source"], "table");
    let asked = fake.asked.borrow().clone();
    assert_eq!(asked.len(), 6);
    let home_text = home.path().to_string_lossy().into_owned();
    assert!(asked.iter().all(|url| !url.contains(&home_text)));
    // Within 24 hours nothing is fetched again.
    fake.asked.borrow_mut().clear();
    let (value, _) = execute(&args, Some(&root), &fake, NOW + 3_600).unwrap();
    assert_eq!(value["refresh"]["decision"], "skipped-fresh");
    assert!(fake.asked.borrow().is_empty());
    // A day later the registry is unreachable: the verified cache answers and the cause is kept.
    let down = Fake::default();
    let (value, code) = execute(&args, Some(&root), &down, NOW + 2 * 86_400).unwrap();
    assert_eq!(code, 0);
    assert_eq!(value["refresh"]["result"]["status"], "failed");
    assert!(value["refresh"]["last_failure"]["reason"]
        .as_str()
        .unwrap()
        .contains("unreachable"));
    assert_eq!(value["table"]["use"], "verified");
    assert_eq!(value["answers"][0]["model"]["value"], "fixture-model");
    // Fifteen minutes of rest after the failure.
    let (value, _) = execute(&args, Some(&root), &down, NOW + 2 * 86_400 + 60).unwrap();
    assert_eq!(value["refresh"]["decision"], "skipped-backoff");
    assert_eq!(down.asked.borrow().len(), 1);
    // The table expired on 2027-04-15: inside the grace it is used and flagged, after it the
    // defaults answer.
    let expired = (hive_core::model_table::parse_day("2027-04-20").unwrap()) * 86_400;
    let (value, _) = execute(&args, Some(&root), &down, expired).unwrap();
    assert_eq!(value["table"]["use"], "verified-expired");
    assert!(value["notices"].to_string().contains("expired"));
    let late = (hive_core::model_table::parse_day("2027-05-01").unwrap()) * 86_400;
    let (value, _) = execute(&args, Some(&root), &down, late).unwrap();
    assert_eq!(value["table"]["use"], "expired-fallback");
    assert_eq!(value["answers"][0]["model"]["source"], "default");
}

#[test]
fn refresh_off_fetches_only_on_request() {
    let (_home, args) = dirs("[model_table]\nrefresh = \"off\"\n");
    let fake = Fake::serving_fixture();
    let root = test_root();
    let (value, _) = execute(&args, Some(&root), &fake, NOW).unwrap();
    assert_eq!(value["refresh"]["decision"], "skipped-off");
    assert!(fake.asked.borrow().is_empty());
    let mut forced = args.clone();
    forced.push("--refresh".into());
    let (value, _) = execute(&forced, Some(&root), &fake, NOW).unwrap();
    assert_eq!(value["refresh"]["result"]["status"], "updated");
}

#[test]
fn the_pre_stable_review_flag_is_for_an_inheriting_advisor_only() {
    let (_home, args) = dirs("");
    let run = |more: &[&str]| {
        let mut args = args.clone();
        args.extend(more.iter().map(|s| (*s).to_owned()));
        execute(&args, None, &Fake::default(), NOW)
    };
    run(&[
        "--role",
        "advisor",
        "--session-model",
        "any",
        "--pre-stable-review",
    ])
    .unwrap();
    for more in [
        &["--pre-stable-review"][..],
        &["--role", "advisor", "--pre-stable-review"],
        &[
            "--role",
            "worker",
            "--session-model",
            "any",
            "--pre-stable-review",
        ],
    ] {
        assert!(run(more).unwrap_err().message().contains("--role advisor"));
    }
}

#[test]
fn a_refusal_exits_one_and_names_the_role() {
    let (_home, mut args) = dirs("[model_policy.claude]\nallowed = []\n");
    args.extend(["--role".into(), "advisor".into()]);
    let (value, code) = execute(&args, Some(&test_root()), &Fake::serving_fixture(), NOW).unwrap();
    assert_eq!(code, 1);
    assert_eq!(value["status"], "refused");
    assert_eq!(value["refusals"][0]["code"], "hive.model-policy-empty");
    assert!(execute(&["--host".into()], None, &Fake::default(), NOW).is_err());
}

/// One-shot local HTTP server answering `response` to the first request.
fn serve(response: Vec<u8>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buffer = [0_u8; 2048];
            let _ = stream.read(&mut buffer);
            let _ = stream.write_all(&response);
        }
    });
    format!("http://{address}/file")
}

fn plain_http() -> HttpsTransport {
    HttpsTransport {
        deadline: Instant::now() + Duration::from_secs(5),
        https_only: false,
    }
}

#[test]
fn the_transport_refuses_redirects_oversize_bodies_and_plain_http() {
    let url = serve(
        b"HTTP/1.1 302 Found\r\nLocation: https://elsewhere.example/file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec(),
    );
    let error = plain_http().get(&url, 1024).unwrap_err();
    assert!(error.contains("redirect"), "{error}");

    let mut big = b"HTTP/1.1 200 OK\r\nContent-Length: 2048\r\nConnection: close\r\n\r\n".to_vec();
    big.extend(std::iter::repeat_n(b'x', 2048));
    let url = serve(big);
    let error = plain_http().get(&url, 1024).unwrap_err();
    assert!(error.contains("over 1024 bytes"), "{error}");

    let url =
        serve(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec());
    assert_eq!(plain_http().get(&url, 1024).unwrap(), b"ok");

    let secure = HttpsTransport::new(Duration::from_secs(1));
    assert!(secure
        .get("http://127.0.0.1:9/x", 10)
        .unwrap_err()
        .contains("only HTTPS"));
    let spent = HttpsTransport {
        deadline: Instant::now(),
        https_only: true,
    };
    assert!(spent
        .get("https://127.0.0.1:9/x", 10)
        .unwrap_err()
        .contains("limit ran out"));
}

#[test]
fn help_snapshot_fits_eighty_columns_and_names_every_option() {
    assert!(USAGE.lines().all(|line| line.chars().count() <= 80));
    for option in [
        "--host",
        "--target",
        "--user-root",
        "--role",
        "--difficulty",
        "--session-model",
        "--pre-stable-review",
        "--review-permit",
        "--product-version",
        "--refresh",
        "--output",
    ] {
        assert!(USAGE.contains(option), "{option}");
    }
}

/// OV170-168: each answer names the model family that links it to a per-model limit in the
/// usage monitor's `auto.model_windows`, the same family the slot reservation reads.
#[test]
fn answers_name_the_model_family_of_their_per_model_limit() {
    let (_home, args) = dirs("");
    let (value, _) = execute(&args, None, &Fake::serving_fixture(), NOW).unwrap();
    for answer in value["answers"].as_array().unwrap() {
        let model = answer["model"]["value"].as_str().unwrap();
        assert_eq!(
            answer["model_family"].as_str(),
            hive_core::usage_policy::auto::model_family("claude", model).as_deref(),
            "{answer}"
        );
        assert!(answer["model_family"].is_string(), "{answer}");
    }
}

/// The built-in names as a verified table, with every `from` tier turned into `to`.
fn table_with(from: u8, to: u8) -> ModelTable {
    let mut table = ModelTable::parse(&fixture("table.toml")).unwrap();
    table.hosts = KnownModels::of(None, None).built_in;
    for model in table.hosts.values_mut().flat_map(|host| &mut host.models) {
        if model.tier == from {
            model.tier = to;
        }
    }
    table
}

/// OV170-335: a tier 1 model is known without a table, from a table long past its expiry and for
/// another host's model; a table in use decides over the built-in names.
#[test]
fn a_tier_1_model_is_known_whatever_the_state_of_the_table() {
    let none = KnownModels::of(None, None);
    let top = built_in_names(1);
    let second = built_in_names(2);
    assert_eq!(top.len(), 3, "one per host: {top:?}");
    for (host, model) in &top {
        for own in ["claude", "codex", "antigravity"] {
            assert_eq!(none.top_tier(own, model), Some(host.as_str()), "{model}");
        }
    }
    for (host, model) in &second {
        assert_eq!(none.top_tier(host, model), None, "{model}");
    }
    assert_eq!(none.top_tier("claude", "a-model-nobody-lists"), None);
    // The table in use moved the models to tier 2: the built-in names no longer count.
    let moved = KnownModels::of(Some(table_with(1, 2)), None);
    assert!(top
        .iter()
        .all(|(host, model)| moved.top_tier(host, model).is_none()));
    // An expired table alone lifts nothing, and what it calls tier 1 stays known.
    let expired = KnownModels::of(None, Some(table_with(1, 2)));
    assert!(top
        .iter()
        .all(|(host, model)| expired.top_tier(host, model).is_some()));
    let expired = KnownModels::of(None, Some(table_with(2, 1)));
    assert!(second
        .iter()
        .all(|(host, model)| expired.top_tier(host, model).is_some()));
}

/// A Claude version newer or older than the table belongs to its family's tier.
#[test]
fn an_unlisted_version_of_a_tier_1_claude_family_is_tier_1() {
    let known = KnownModels::of(None, None);
    let family = |tier| {
        let names = built_in_names(tier);
        let (_, model) = names.iter().find(|(host, _)| host == "claude").unwrap();
        hive_core::usage_policy::auto::model_family("claude", model).unwrap()
    };
    let version = |tier| format!("claude-{}-99-1", family(tier));
    assert_eq!(known.top_tier("claude", &version(1)), Some("claude"));
    assert_eq!(known.top_tier("claude", &version(2)), None);
    assert!(known.same("claude", &family(2), &built_in_names(2)[1].1));
    assert!(!known.same("claude", &family(2), &family(3)));
}

/// Without a table `--session-model` used to let a tier 1 model through.
#[test]
fn inheriting_a_tier_1_model_is_refused_without_a_table() {
    let (_home, args) = dirs("");
    let run = |more: &[&str]| {
        let mut args = args.clone();
        args.extend(more.iter().map(|word| (*word).to_owned()));
        execute(&args, None, &Fake::default(), NOW).unwrap().0
    };
    for (_, model) in built_in_names(1) {
        for role in ["worker", "advisor"] {
            let value = run(&["--role", role, "--session-model", &model]);
            assert_eq!(value["refusals"][0]["code"], TOP_TIER_CODE, "{value}");
        }
        let commander = run(&["--role", "orchestrator", "--session-model", &model]);
        assert_eq!(commander["status"], "ok", "{commander}");
    }
}
