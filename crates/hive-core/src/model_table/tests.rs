//! Receiving-side tests of the signed model table (OV170-156). Test keys only.

use super::select::{select, Request};
use super::store::{
    decide_refresh, table_use, RefreshDecision, RefreshMode, RefreshResult, Step, Store, TableUse,
    Transport, TrustState, STOP_AFTER, TRUST_STATE_PATH,
};
use super::*;
use crate::roster::Roster;
use base64::Engine as _;
use ed25519_dalek::{Signer as _, SigningKey};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const DAY: i64 = 86_400;
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn sign_b64(key: &SigningKey, bytes: &[u8]) -> Vec<u8> {
    format!("{}\n", b64(&key.sign(bytes).to_bytes())).into_bytes()
}

/// Sorted keys, two-space indent, final newline: the publisher's `canonical_json`.
fn canonical(value: &serde_json::Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(value).unwrap();
    bytes.push(b'\n');
    bytes
}

fn recovery() -> SigningKey {
    key(1)
}

struct TrustSpec<'a> {
    epoch: u64,
    keys: &'a [(&'a str, &'a SigningKey)],
    revoked: &'a [&'a str],
    expires: &'a str,
}

fn trust(spec: &TrustSpec<'_>, signer: &SigningKey) -> (Vec<u8>, Vec<u8>) {
    let keys: Vec<_> = spec
        .keys
        .iter()
        .enumerate()
        .map(|(i, (id, key))| {
            serde_json::json!({
                "key_id": id,
                "public_key": b64(key.verifying_key().as_bytes()),
                "status": if i == 0 { "active" } else { "standby" },
            })
        })
        .collect();
    let doc = canonical(&serde_json::json!({
        "expires": spec.expires,
        "issued": "2026-12-01",
        "min_serial": 1,
        "recovery_key_id": "mt-recovery-test",
        "revoked_key_ids": spec.revoked,
        "schema": "hive.model-table.trust/v1",
        "signing_keys": keys,
        "trust_epoch": spec.epoch,
    }));
    let sig = sign_b64(signer, &doc);
    (doc, sig)
}

fn epoch1() -> (Vec<u8>, Vec<u8>) {
    trust(
        &TrustSpec {
            epoch: 1,
            keys: &[("mt-test-a", &key(2)), ("mt-test-b", &key(3))],
            revoked: &[],
            expires: "2028-12-01",
        },
        &recovery(),
    )
}

fn epoch2() -> (Vec<u8>, Vec<u8>) {
    trust(
        &TrustSpec {
            epoch: 2,
            keys: &[("mt-test-b", &key(3)), ("mt-test-c", &key(4))],
            revoked: &["mt-test-a"],
            expires: "2028-12-01",
        },
        &recovery(),
    )
}

fn root_with(trust: &(Vec<u8>, Vec<u8>)) -> TrustRoot {
    let recovery_file = serde_json::json!({
        "schema": "hive.model-table.recovery-key/v1",
        "key_id": "mt-recovery-test",
        "public_key": b64(recovery().verifying_key().as_bytes()),
    });
    TrustRoot::from_files(
        &serde_json::to_vec(&recovery_file).unwrap(),
        &trust.0,
        &trust.1,
    )
    .unwrap()
}

/// A table with made-up models: Hive code never names real ones.
fn table_text(serial: u64, key_id: &str, expires: &str) -> String {
    format!(
        r#"schema_version = 1
serial = {serial}
published = "2026-12-16"
expires = "{expires}"
key_id = "{key_id}"
future_field = "ignored"

[roles]
orchestrator = {{ tier = 2, effort = "high", escalate = {{ tier = 1, effort = "medium" }} }}
worker = {{ tier = 2, effort = "medium" }}
advisor = {{ tier = 2, effort = "high" }}

[difficulty]
standard = {{ tier_shift = 0 }}
light = {{ tier_shift = 1, effort = "medium" }}
trivial = {{ tier_shift = 2, effort = "low" }}

[hosts.claude]
provider = "vendor-a"
spawn_id = "alias"

[[hosts.claude.models]]
tier = 1
name = "Test One"
model = "test-one"
alias = "one"
efforts = ["low", "medium", "high"]
price_usd_per_mtok = [8, 40]

[[hosts.claude.models]]
tier = 2
name = "Test Two"
model = "test-two"
alias = "two"
efforts = ["low", "medium", "high", "xhigh"]

[[hosts.claude.models]]
tier = 3
name = "Test Three"
model = "test-three"
alias = "three"
efforts = ["low", "medium"]

[[hosts.claude.models]]
tier = 4
name = "Test Four"
model = "test-four"
efforts = ["medium"]

[hosts.antigravity]
provider = "vendor-c"
spawn_id = "model"
id_template = "{{model}}-{{effort}}"
id_verified = false

[[hosts.antigravity.models]]
tier = 2
name = "Test Neon"
model = "test-neon"
efforts = ["low", "medium", "high"]

[[hosts.antigravity.models]]
tier = 3
name = "Test Hydro"
model = "test-hydro"
efforts = ["low", "medium", "high"]
"#
    )
}

struct Pkg {
    epoch: u64,
    serial: u64,
    key_id: &'static str,
    signer: SigningKey,
    trust: (Vec<u8>, Vec<u8>),
    expires: &'static str,
}

impl Pkg {
    fn new(epoch: u64, serial: u64) -> Self {
        let (key_id, signer, trust) = if epoch == 1 {
            ("mt-test-a", key(2), epoch1())
        } else {
            ("mt-test-b", key(3), epoch2())
        };
        Self {
            epoch,
            serial,
            key_id,
            signer,
            trust,
            expires: "2027-04-15",
        }
    }

    fn manifest_value(&self, table: &[u8]) -> serde_json::Value {
        serde_json::json!({
            "expires": self.expires,
            "key_id": self.key_id,
            "package": PACKAGE_NAME,
            "published": "2026-12-16",
            "schema": "hive.model-table.manifest/v1",
            "serial": self.serial,
            "source_commit": SHA,
            "table_sha256": sha256_hex(table),
            "trust_epoch": self.epoch,
            "version": package_version(self.epoch, self.serial),
            "workflow_sha256": "f".repeat(64),
        })
    }

    fn files(&self) -> PackageFiles {
        let table = table_text(self.serial, self.key_id, self.expires).into_bytes();
        let manifest = canonical(&self.manifest_value(&table));
        self.with_manifest(table, manifest)
    }

    fn with_manifest(&self, table: Vec<u8>, manifest: Vec<u8>) -> PackageFiles {
        PackageFiles {
            manifest_sig: sign_b64(&self.signer, &manifest),
            table,
            manifest,
            trust: self.trust.0.clone(),
            trust_sig: self.trust.1.clone(),
        }
    }
}

fn verify(
    root: &TrustRoot,
    accepted: &Accepted,
    files: PackageFiles,
) -> Result<Verified, Rejected> {
    Verifier {
        root,
        accepted,
        expected_version: None,
        today: None,
    }
    .verify(files)
}

fn err(result: Result<Verified, Rejected>) -> String {
    result.map(|_| ()).unwrap_err().0
}

#[test]
fn a_correct_package_verifies_and_unknown_table_fields_are_ignored() {
    let root = root_with(&epoch1());
    let verified = verify(&root, &Accepted::default(), Pkg::new(1, 3).files()).unwrap();
    assert_eq!(verified.version, "1.0.3");
    assert_eq!(verified.table.hosts["claude"].models.len(), 4);
}

#[test]
fn name_version_and_fingerprint_mismatches_are_refused() {
    let root = root_with(&epoch1());
    let pkg = Pkg::new(1, 3);
    let table = table_text(3, "mt-test-a", "2027-04-15").into_bytes();
    for (field, value, needle) in [
        (
            "package",
            serde_json::json!("other-package"),
            "package name",
        ),
        ("version", serde_json::json!("1.0.4"), "version"),
        (
            "table_sha256",
            serde_json::json!("0".repeat(64)),
            "fingerprint",
        ),
    ] {
        let mut manifest = pkg.manifest_value(&table);
        manifest[field] = value;
        let files = pkg.with_manifest(table.clone(), canonical(&manifest));
        assert!(
            err(verify(&root, &Accepted::default(), files)).contains(needle),
            "{field}"
        );
    }
    let wanted = Verifier {
        root: &root,
        accepted: &Accepted::default(),
        expected_version: Some("1.0.9"),
        today: None,
    }
    .verify(pkg.files());
    assert!(err(wanted).contains("requested version"));
}

#[test]
fn reserialized_manifest_bytes_are_refused() {
    let root = root_with(&epoch1());
    let mut files = Pkg::new(1, 3).files();
    let parsed: serde_json::Value = serde_json::from_slice(&files.manifest).unwrap();
    files.manifest = serde_json::to_vec(&parsed).unwrap();
    assert!(err(verify(&root, &Accepted::default(), files)).contains("exact bytes"));
}

#[test]
fn trust_changes_need_the_recovery_key_and_never_go_back() {
    let root = root_with(&epoch1());
    // A publishing key signs a trust document that revokes the standby key: refused.
    let forged = trust(
        &TrustSpec {
            epoch: 2,
            keys: &[("mt-test-a", &key(2))],
            revoked: &["mt-test-b"],
            expires: "2028-12-01",
        },
        &key(2),
    );
    let mut pkg = Pkg::new(1, 3);
    pkg.trust = forged;
    assert!(err(verify(&root, &Accepted::default(), pkg.files())).contains("recovery key"));
    // Same epoch, different bytes: refused.
    let mut pkg = Pkg::new(1, 3);
    pkg.trust = trust(
        &TrustSpec {
            epoch: 1,
            keys: &[("mt-test-a", &key(2))],
            revoked: &[],
            expires: "2028-12-02",
        },
        &recovery(),
    );
    assert!(err(verify(&root, &Accepted::default(), pkg.files())).contains("same trust epoch"));
    // A lower epoch than the accepted one: refused.
    let accepted = Accepted {
        trust: Some(epoch2().0),
        pair: None,
    };
    assert!(err(verify(&root, &accepted, Pkg::new(1, 3).files())).contains("lower than"));
}

#[test]
fn a_new_trust_epoch_outranks_a_huge_serial_from_a_leaked_key() {
    let root = root_with(&epoch1());
    let leaked = verify(&root, &Accepted::default(), Pkg::new(1, 999).files()).unwrap();
    let after = Accepted {
        trust: Some(leaked.files.trust.clone()),
        pair: Some((1, 999, leaked.table_sha256.clone())),
    };
    let recovered = verify(&root, &after, Pkg::new(2, 5).files()).unwrap();
    assert_eq!(recovered.pair(), (2, 5));
    let after = Accepted {
        trust: Some(recovered.files.trust.clone()),
        pair: Some((2, 5, recovered.table_sha256.clone())),
    };
    assert!(err(verify(&root, &after, Pkg::new(1, 1000).files())).contains("lower than"));
    // The revoked key cannot sign in the new epoch either.
    let mut pkg = Pkg::new(2, 6);
    pkg.signer = key(2);
    pkg.key_id = "mt-test-a";
    assert!(err(verify(&root, &after, pkg.files())).contains("not signed"));
}

#[test]
fn older_pairs_and_same_pair_with_other_bytes_are_refused() {
    let root = root_with(&epoch1());
    let accepted = Accepted {
        trust: None,
        pair: Some((1, 5, "0".repeat(64))),
    };
    assert!(err(verify(&root, &accepted, Pkg::new(1, 4).files())).contains("older"));
    assert!(err(verify(&root, &accepted, Pkg::new(1, 5).files())).contains("different fingerprint"));
}

#[test]
fn oversized_files_and_unknown_schema_are_refused() {
    let root = root_with(&epoch1());
    let pkg = Pkg::new(1, 3);
    let mut table = table_text(3, "mt-test-a", "2027-04-15").into_bytes();
    table.extend(std::iter::repeat_n(b'#', MAX_FILE_BYTES));
    let manifest = canonical(&pkg.manifest_value(&table));
    assert!(err(verify(
        &root,
        &Accepted::default(),
        pkg.with_manifest(table, manifest)
    ))
    .contains("larger"));
    let table = table_text(3, "mt-test-a", "2027-04-15")
        .replace("schema_version = 1", "schema_version = 2")
        .into_bytes();
    let manifest = canonical(&pkg.manifest_value(&table));
    assert!(err(verify(
        &root,
        &Accepted::default(),
        pkg.with_manifest(table, manifest)
    ))
    .contains("schema_version"));
}

#[test]
fn package_versions_parse_strictly() {
    assert_eq!(parse_package_version("1.0.12"), Some((1, 12)));
    for bad in [
        "1.0",
        "1.1.2",
        "01.0.2",
        "1.0.0",
        "1.0.2-beta",
        "a.0.1",
        "1.0.2.3",
    ] {
        assert_eq!(parse_package_version(bad), None, "{bad}");
    }
    assert_eq!(parse_day("1970-01-02"), Some(1));
    assert_eq!(parse_day("2027-02-29"), None);
}

/// Serves fixed bytes per URL and records every URL asked for.
#[derive(Default)]
struct FakeTransport {
    files: BTreeMap<String, Result<Vec<u8>, String>>,
    asked: RefCell<Vec<String>>,
}

impl FakeTransport {
    fn serving(pkg: &Pkg) -> Self {
        let mut fake = Self::default();
        fake.publish(pkg);
        fake
    }

    fn publish(&mut self, pkg: &Pkg) {
        let version = package_version(pkg.epoch, pkg.serial);
        self.files.insert(
            REGISTRY_LATEST_URL.to_owned(),
            Ok(format!(r#"{{"name":"{PACKAGE_NAME}","version":"{version}"}}"#).into_bytes()),
        );
        let files = pkg.files();
        for name in PACKAGE_FILES {
            self.files.insert(
                file_url(&version, name),
                Ok(files.get(name).unwrap().to_vec()),
            );
        }
    }
}

impl Transport for FakeTransport {
    fn get(&self, url: &str, max: usize) -> Result<Vec<u8>, String> {
        self.asked.borrow_mut().push(url.to_owned());
        let bytes = self
            .files
            .get(url)
            .cloned()
            .unwrap_or_else(|| Err(format!("{url}: 404")))?;
        if bytes.len() > max {
            return Err("too large".into());
        }
        Ok(bytes)
    }
}

const NOW: i64 = 20_800 * DAY; // 2026-12-14

fn store<'a>(home: &'a Path, root: &'a TrustRoot) -> Store<'a> {
    Store {
        user_root: home,
        root,
    }
}

#[test]
fn refresh_uses_only_the_fixed_addresses_and_caches_the_verified_table() {
    let home = tempfile::tempdir().unwrap();
    let root = root_with(&epoch1());
    let store = store(home.path(), &root);
    let fake = FakeTransport::serving(&Pkg::new(1, 3));
    assert_eq!(
        store.refresh(&fake, NOW).unwrap(),
        RefreshResult::Updated {
            version: "1.0.3".into()
        }
    );
    let mut expected = vec![REGISTRY_LATEST_URL.to_owned()];
    expected.extend(PACKAGE_FILES.iter().map(|f| file_url("1.0.3", f)));
    assert_eq!(*fake.asked.borrow(), expected);
    assert!(expected.iter().all(|url| url.starts_with("https://")
        && !url.contains('?')
        && !url.contains(&*home.path().to_string_lossy())));
    let loaded = store.load().unwrap();
    assert_eq!(loaded.table.unwrap().version, "1.0.3");
    assert_eq!(loaded.state.last_success_unix, Some(NOW));
    // The same version again downloads nothing but the version.
    fake.asked.borrow_mut().clear();
    assert!(matches!(
        store.refresh(&fake, NOW + 1).unwrap(),
        RefreshResult::Unchanged { .. }
    ));
    assert_eq!(fake.asked.borrow().len(), 1);
}

#[test]
fn a_failed_refresh_keeps_the_last_verified_table_and_records_why() {
    let home = tempfile::tempdir().unwrap();
    let root = root_with(&epoch1());
    let store = store(home.path(), &root);
    store
        .refresh(&FakeTransport::serving(&Pkg::new(1, 3)), NOW)
        .unwrap();
    let mut bad = FakeTransport::serving(&Pkg::new(1, 4));
    bad.files.insert(
        file_url("1.0.4", MANIFEST_SIG_FILE),
        Err("connection reset".into()),
    );
    let result = store.refresh(&bad, NOW + 2 * DAY).unwrap();
    assert!(
        matches!(result, RefreshResult::Failed { ref reason } if reason.contains("connection reset"))
    );
    let loaded = store.load().unwrap();
    assert_eq!(loaded.table.unwrap().version, "1.0.3");
    let failure = loaded.state.last_failure.clone().unwrap();
    assert!(failure.reason.contains("connection reset"));
    let state = loaded.state;
    let at = NOW + 2 * DAY;
    assert_eq!(
        decide_refresh(&state, RefreshMode::Auto, false, at + 60),
        RefreshDecision::Backoff
    );
    assert_eq!(
        decide_refresh(&state, RefreshMode::Auto, false, at + 15 * 60),
        RefreshDecision::Run
    );
    assert_eq!(
        decide_refresh(&state, RefreshMode::Off, false, at + DAY),
        RefreshDecision::Off
    );
    assert_eq!(
        decide_refresh(&state, RefreshMode::Off, true, at + 60),
        RefreshDecision::Run
    );
    let fresh = TrustState {
        last_success_unix: Some(at),
        ..TrustState::default()
    };
    assert_eq!(
        decide_refresh(&fresh, RefreshMode::Auto, false, at + DAY - 1),
        RefreshDecision::Fresh
    );
    assert_eq!(
        decide_refresh(&fresh, RefreshMode::Auto, false, at + DAY),
        RefreshDecision::Run
    );
    // A tampered download is refused the same way, and the cache stays.
    let mut tampered = FakeTransport::serving(&Pkg::new(1, 4));
    tampered.files.insert(
        file_url("1.0.4", TABLE_FILE),
        Ok(table_text(4, "mt-test-a", "2099-01-01").into_bytes()),
    );
    let result = store.refresh(&tampered, NOW + 3 * DAY).unwrap();
    assert!(
        matches!(result, RefreshResult::Failed { ref reason } if reason.contains("fingerprint"))
    );
    assert_eq!(store.load().unwrap().table.unwrap().version, "1.0.3");
}

#[test]
fn an_interrupted_swap_leaves_a_consistent_verified_state() {
    for (step, expect) in [
        (Step::StagingWritten, "1.0.3"),
        (Step::StateTempWritten, "1.0.3"),
        (Step::CurrentMoved, "1.0.3"),
        (Step::StagingMoved, "1.0.4"),
        (Step::PreviousRemoved, "1.0.4"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let root = root_with(&epoch1());
        let store = store(home.path(), &root);
        store
            .refresh(&FakeTransport::serving(&Pkg::new(1, 3)), NOW)
            .unwrap();
        STOP_AFTER.with(|s| s.set(Some(step)));
        let result = store.refresh(&FakeTransport::serving(&Pkg::new(1, 4)), NOW + 2 * DAY);
        STOP_AFTER.with(|s| s.set(None));
        assert!(
            matches!(result.unwrap(), RefreshResult::Failed { .. }),
            "{step:?}"
        );
        let loaded = store.load().unwrap();
        let table = loaded.table.expect("a verified table remains");
        assert_eq!(table.version, expect, "{step:?}");
        assert_eq!(loaded.state.version.as_deref(), Some(expect), "{step:?}");
        let cache = home.path().join(super::store::CACHE_ROOT);
        assert!(
            !cache.join("staging").exists() && !cache.join("previous").exists(),
            "{step:?}"
        );
        // A second load needs no repair and agrees.
        assert_eq!(store.load().unwrap().table.unwrap().version, expect);
    }
}

#[test]
fn a_missing_trust_state_is_rebuilt_only_from_a_cache_that_verifies() {
    let home = tempfile::tempdir().unwrap();
    let root = root_with(&epoch1());
    let store = store(home.path(), &root);
    store
        .refresh(&FakeTransport::serving(&Pkg::new(1, 3)), NOW)
        .unwrap();
    fs::remove_file(home.path().join(TRUST_STATE_PATH)).unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded.table.unwrap().version, "1.0.3");
    assert!(loaded.notices.iter().any(|n| n.contains("was missing")));
    assert!(home.path().join(TRUST_STATE_PATH).is_file());
    // A cache whose bytes no longer verify is never used, and the accepted pair stays.
    let cached = home
        .path()
        .join(super::store::CACHE_ROOT)
        .join("current")
        .join(TABLE_FILE);
    fs::write(&cached, table_text(3, "mt-test-a", "2099-12-31")).unwrap();
    let loaded = store.load().unwrap();
    assert!(loaded.table.is_none());
    assert!(loaded.notices.iter().any(|n| n.contains("discarded")));
    assert_eq!(loaded.state.serial, Some(3));
}

#[test]
fn a_cache_signed_by_a_key_revoked_later_is_discarded() {
    let home = tempfile::tempdir().unwrap();
    let root = root_with(&epoch1());
    store(home.path(), &root)
        .refresh(&FakeTransport::serving(&Pkg::new(1, 3)), NOW)
        .unwrap();
    // A newer Hive carries trust epoch 2, which revokes the key that signed the cache.
    let newer = root_with(&epoch2());
    let loaded = store(home.path(), &newer).load().unwrap();
    assert!(loaded.table.is_none());
    assert!(loaded.notices.iter().any(|n| n.contains("lower than")));
    // The same holds when the newer trust arrived with a package and sits in the state.
    let home = tempfile::tempdir().unwrap();
    let store1 = store(home.path(), &root);
    store1
        .refresh(&FakeTransport::serving(&Pkg::new(2, 5)), NOW)
        .unwrap();
    let cache = home.path().join(super::store::CACHE_ROOT).join("current");
    let old = Pkg::new(1, 6).files();
    for name in PACKAGE_FILES {
        fs::write(cache.join(name), old.get(name).unwrap()).unwrap();
    }
    assert!(store1.load().unwrap().table.is_none());
}

#[test]
fn expiry_grace_then_seed() {
    let root = root_with(&epoch1());
    let verified = verify(&root, &Accepted::default(), Pkg::new(1, 3).files()).unwrap();
    let expires = parse_day("2027-04-15").unwrap();
    assert_eq!(
        table_use(Some(&verified), expires),
        TableUse::Table { expired: false }
    );
    assert_eq!(
        table_use(Some(&verified), expires + 1),
        TableUse::Table { expired: true }
    );
    assert_eq!(
        table_use(Some(&verified), expires + 14),
        TableUse::Table { expired: true }
    );
    assert_eq!(
        table_use(Some(&verified), expires + 15),
        TableUse::ExpiredFallback
    );
    assert_eq!(table_use(None, expires), TableUse::Seed);
}

#[test]
fn files_signed_by_the_python_publisher_verify() {
    // Produced by scripts/model_table_publish.py with test seeds; see the fixture README.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/model-table/signed");
    let read = |name: &str| fs::read(dir.join(name)).unwrap();
    let root = TrustRoot::from_files(
        &read("recovery-key.json"),
        &read(TRUST_FILE),
        &read(TRUST_SIG_FILE),
    )
    .unwrap();
    let files = PackageFiles {
        table: read("table.toml"),
        manifest: read(MANIFEST_FILE),
        manifest_sig: read(MANIFEST_SIG_FILE),
        trust: read(TRUST_FILE),
        trust_sig: read(TRUST_SIG_FILE),
    };
    let verified = verify(&root, &Accepted::default(), files.clone()).unwrap();
    assert_eq!(verified.version, "1.0.1");
    let mut changed = files;
    changed.table.push(b'\n');
    assert!(err(verify(&root, &Accepted::default(), changed)).contains("fingerprint"));
}

// ------------------------------------------------------------------ model choice

fn roster(user: &str, project: &str) -> (tempfile::TempDir, tempfile::TempDir, Roster) {
    let (home, target) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (dir, text) in [(&home, user), (&target, project)] {
        fs::create_dir(dir.path().join(".hive")).unwrap();
        if !text.is_empty() {
            fs::write(dir.path().join(".hive/roster.toml"), text).unwrap();
        }
    }
    let roster = Roster::load(home.path(), target.path()).unwrap();
    (home, target, roster)
}

fn table() -> ModelTable {
    ModelTable::parse(table_text(3, "mt-test-a", "2027-04-15").as_bytes()).unwrap()
}

fn ask<'a>(host: &'a str, role: &'a str, difficulty: Option<&'a str>) -> Request<'a> {
    Request {
        host,
        role,
        difficulty,
        session_model: None,
        pre_stable_review: false,
    }
}

#[test]
fn every_value_names_its_source() {
    let table = table();
    let (_h, _t, plain) = roster("", "");
    let answer = select(Some(&table), &plain, ask("claude", "worker", Some("light"))).unwrap();
    assert_eq!(
        (answer.model.value.as_str(), answer.model.source),
        ("test-three", "table")
    );
    assert_eq!(answer.effort.value, "medium");
    assert_eq!(answer.spawn_id, "three");
    let answer = select(
        Some(&table),
        &plain,
        ask("claude", "advisor", Some("light")),
    )
    .unwrap();
    assert_eq!(answer.model.value, "test-two");
    assert!(answer.notices.iter().any(|n| n.contains("only to worker")));
    // The user roster names a model; the project roster then names another, and wins.
    let user = "[providers.claude.roles.worker]\nmodel = \"test-one\"\n";
    let (_h, _t, named) = roster(user, "");
    let answer = select(
        Some(&table),
        &named,
        ask("claude", "worker", Some("trivial")),
    )
    .unwrap();
    assert_eq!(
        (answer.model.value.as_str(), answer.model.source),
        ("test-one", "user-roster")
    );
    assert_eq!(answer.effort.source, "table");
    assert!(answer.notices.iter().any(|n| n.contains("not applied")));
    let project = "[roles.worker]\nmodel = \"test-two\"\neffort = \"high\"\n";
    let (_h, _t, both) = roster(user, project);
    let answer = select(Some(&table), &both, ask("claude", "worker", None)).unwrap();
    assert_eq!(
        (answer.model.source, answer.effort.source),
        ("project-roster", "project-roster")
    );
    // A user limit lowers the tier and says so.
    let (_h, _t, capped) = roster("[model_policy.claude]\nmax_tier = 3\n", "");
    let answer = select(Some(&table), &capped, ask("claude", "orchestrator", None)).unwrap();
    assert_eq!(
        (answer.model.value.as_str(), answer.model.source),
        ("test-three", "policy-capped")
    );
    assert_eq!(answer.tier.unwrap().source, "policy-capped");
    // Without a table the built-in defaults answer, marked `default`.
    let answer = select(None, &plain, ask("claude", "worker", None)).unwrap();
    assert_eq!(answer.model.source, "default");
    assert_eq!(
        Some(answer.model.value),
        plain.seed_role("claude", "worker").map(|s| s.0)
    );
}

#[test]
fn an_empty_intersection_runs_nothing() {
    let table = table();
    let (_h, _t, none) = roster("[model_policy.claude]\nallowed = [\"elsewhere\"]\n", "");
    let refusal = select(Some(&table), &none, ask("claude", "worker", None)).unwrap_err();
    assert_eq!(refusal.code, "hive.model-policy-empty");
    // Layers only narrow: user allows one, project allows another, nothing is left.
    let (_h, _t, narrowed) = roster(
        "[model_policy.claude]\nallowed = [\"test-two\"]\n",
        "[model_policy.claude]\nallowed = [\"test-three\"]\n",
    );
    assert_eq!(
        select(Some(&table), &narrowed, ask("claude", "worker", None))
            .unwrap_err()
            .code,
        "hive.model-policy-empty"
    );
    // A model the roster names but the policy forbids is refused, not replaced.
    let (_h, _t, conflict) = roster(
        "[model_policy.claude]\nforbidden = [\"one\"]\n[roles.worker]\nmodel = \"test-one\"\n",
        "",
    );
    assert_eq!(
        select(Some(&table), &conflict, ask("claude", "worker", None))
            .unwrap_err()
            .code,
        "hive.model-policy-conflict"
    );
}

#[test]
fn an_unsupported_effort_goes_down_never_up() {
    let table = table();
    let (_h, _t, capped) = roster("[model_policy.claude]\nmax_tier = 3\n", "");
    // Tier 3 supports low and medium; the advisor asks for high and gets medium.
    let answer = select(Some(&table), &capped, ask("claude", "advisor", None)).unwrap();
    assert_eq!(answer.effort.value, "medium");
    assert!(answer
        .adjustments
        .iter()
        .any(|a| a.contains("lowered to medium")));
    // Tier 4 supports only medium; a low request has nothing at or below it.
    let (_h, _t, cheapest) = roster("[model_policy.claude]\nmax_tier = 4\n", "");
    let refusal = select(
        Some(&table),
        &cheapest,
        ask("claude", "worker", Some("trivial")),
    )
    .unwrap_err();
    assert_eq!(refusal.code, "hive.model-effort-unsupported");
    // A host without the wanted tier uses the nearest available one and reports it.
    let (_h, _t, plain) = roster("", "");
    let answer = select(
        Some(&table),
        &plain,
        ask("antigravity", "worker", Some("trivial")),
    )
    .unwrap();
    assert_eq!(answer.spawn_id, "test-hydro-low");
    assert!(answer.adjustments.iter().any(|a| a.contains("tier 4")));
}

#[test]
fn hive_never_picks_the_gpt_6_2_family_on_its_own() {
    use super::select::is_prohibited_model;
    for model in [
        "gpt-6.2",
        "gpt-6.2-sol",
        "gpt-6.2-astra",
        "GPT-6.2 Sol",
        "gpt-6.2-new",
    ] {
        assert!(is_prohibited_model(model), "{model}");
    }
    for model in [
        "gpt-6.1-sol",
        "gpt-6-sol",
        "gpt-6.3-astra",
        "gpt-6.20-sol",
        "gpt-5.2-sol",
    ] {
        assert!(!is_prohibited_model(model), "{model}");
    }
    // A table that still lists 6.2 at tier 2: the choice moves to another allowed tier.
    let text = table_text(3, "mt-test-a", "2027-04-15").replace(
        "[hosts.antigravity]",
        r#"[hosts.codex]
provider = "vendor-b"
spawn_id = "model"

[[hosts.codex.models]]
tier = 2
name = "GPT-6.2 Sol"
model = "gpt-6.2-sol"
efforts = ["low", "medium", "high"]

[[hosts.codex.models]]
tier = 3
name = "GPT-6.1 Terra"
model = "gpt-6.1-terra"
efforts = ["low", "medium", "high"]

[hosts.antigravity]"#,
    );
    let table = ModelTable::parse(text.as_bytes()).unwrap();
    let (_h, _t, plain) = roster("", "");
    let answer = select(Some(&table), &plain, ask("codex", "worker", None)).unwrap();
    assert_eq!(answer.model.value, "gpt-6.1-terra");
    // A model the user names in the roster, with or without a table, or a session the user
    // runs it in, is honored with a one-line notice: the ban covers only Hive's own picks.
    let (_h, _t, named) = roster(
        "[providers.codex.roles.worker]\nmodel = \"gpt-6.2-sol\"\n",
        "",
    );
    for table in [Some(&table), None] {
        let answer = select(table, &named, ask("codex", "worker", None)).unwrap();
        assert_eq!(
            (answer.model.value.as_str(), answer.model.source),
            ("gpt-6.2-sol", "user-roster")
        );
        assert!(answer.notices.iter().any(|n| n.contains("you chose it")));
    }
    let mut request = ask("codex", "worker", None);
    request.session_model = Some("gpt-6.2-sol");
    let answer = select(Some(&table), &plain, request).unwrap();
    assert_eq!(answer.model.source, "session");
    assert!(answer.notices.iter().any(|n| n.contains("faulty")));
    // The built-in seed never names it.
    let answer = select(None, &plain, ask("codex", "worker", None)).unwrap();
    assert!(!is_prohibited_model(&answer.model.value));
}

#[test]
fn inheriting_a_model_outside_the_policy_is_refused() {
    let table = table();
    let (_h, _t, policy) = roster(
        "[model_policy.claude]\nforbidden = [\"test-three\"]\nmax_tier = 2\n",
        "",
    );
    let mut request = ask("claude", "worker", None);
    request.session_model = Some("three");
    assert_eq!(
        select(Some(&table), &policy, request).unwrap_err().code,
        "hive.model-inherit-refused"
    );
    request.session_model = Some("test-two");
    let answer = select(Some(&table), &policy, request).unwrap();
    assert_eq!(answer.model.source, "session");
    request.session_model = Some("unlisted-model");
    assert_eq!(
        select(Some(&table), &policy, request).unwrap_err().code,
        "hive.model-inherit-refused"
    );
}

/// OV170-312: only the commanding session, and the one pre-stable review, inherit tier 1,
/// judged by the table's tier number on every host.
#[test]
fn only_the_commanding_session_inherits_a_tier_1_model() {
    let text = table_text(3, "mt-test-a", "2027-04-15")
        + r#"
[hosts.codex]
provider = "vendor-b"
spawn_id = "model"

[[hosts.codex.models]]
tier = 1
name = "Test Sun"
model = "test-sun"
efforts = ["medium", "high"]

[[hosts.codex.models]]
tier = 2
name = "Test Moon"
model = "test-moon"
efforts = ["medium", "high"]

[[hosts.antigravity.models]]
tier = 1
name = "Test Carbon"
model = "test-carbon"
efforts = ["low", "medium", "high"]
"#;
    let table = ModelTable::parse(text.as_bytes()).unwrap();
    let (_h, _t, plain) = roster("", "");
    let inherit = |host, role, session, pre_stable_review| {
        let mut request = ask(host, role, None);
        request.session_model = Some(session);
        request.pre_stable_review = pre_stable_review;
        select(Some(&table), &plain, request)
    };
    for (host, session, below) in [
        ("claude", "test-one", "test-two"),
        ("claude", "one", "test-two"),
        ("claude", "Test-One[1m]", "test-two"),
        ("codex", "test-sun", "test-moon"),
        ("antigravity", "test-carbon", "test-neon"),
        ("antigravity", "test-carbon-high", "test-neon"),
    ] {
        for role in ["worker", "advisor"] {
            let refusal = inherit(host, role, session, false).unwrap_err();
            assert_eq!(
                refusal.code, "hive.model-inherit-top-tier",
                "{host} {session}"
            );
            assert!(
                refusal
                    .message
                    .contains(&format!("use {below} (tier 2) instead")),
                "{}",
                refusal.message
            );
        }
        assert_eq!(
            inherit(host, "orchestrator", session, false)
                .unwrap()
                .tier
                .unwrap()
                .value,
            1
        );
        inherit(host, "advisor", session, true).unwrap();
        // The review flag never helps a worker.
        inherit(host, "worker", session, true).unwrap_err();
    }
    inherit("claude", "worker", "two", false).unwrap();
}

#[test]
fn model_policy_and_refresh_settings_are_checked_at_load() {
    let (home, target) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for dir in [&home, &target] {
        fs::create_dir(dir.path().join(".hive")).unwrap();
    }
    let write = |dir: &tempfile::TempDir, text: &str| {
        fs::write(dir.path().join(".hive/roster.toml"), text).unwrap();
    };
    write(&home, "[model_policy.unknown]\nmax_tier = 2\n");
    assert!(Roster::load(home.path(), target.path()).is_err());
    write(&home, "[model_policy.claude]\nmax_tier = 0\n");
    assert!(Roster::load(home.path(), target.path()).is_err());
    write(&home, "[model_policy.claude]\nnope = 1\n");
    assert!(Roster::load(home.path(), target.path()).is_err());
    write(&home, "[model_table]\nrefresh = \"off\"\n");
    write(&target, "[model_table]\nrefresh = \"auto\"\n");
    let loaded = Roster::load(home.path(), target.path()).unwrap();
    assert_eq!(loaded.model_table.refresh, Some(RefreshMode::Off));
    assert!(loaded
        .notices
        .contains(&crate::roster::PROJECT_MODEL_TABLE_NOTICE.to_owned()));
    // Hive adds no limit of its own.
    let (_h, _t, plain) = roster("", "");
    assert!(plain.model_policy.is_empty());
}

#[path = "../../../hive-cli/tests/support/deny.rs"]
mod deny;

/// OV170-396: a host sandbox that allows reading only.
#[test]
fn a_cache_that_cannot_be_written_still_answers_whatever_a_stopped_refresh_left() {
    for (step, expect) in [
        (None, "1.0.3"),
        (Some(Step::StagingWritten), "1.0.3"),
        (Some(Step::CurrentMoved), "1.0.3"),
        (Some(Step::StagingMoved), "1.0.4"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let root = root_with(&epoch1());
        let store = store(home.path(), &root);
        store
            .refresh(&FakeTransport::serving(&Pkg::new(1, 3)), NOW)
            .unwrap();
        let newer = FakeTransport::serving(&Pkg::new(1, 4));
        if step.is_some() {
            STOP_AFTER.with(|s| s.set(step));
            store.refresh(&newer, NOW + 2 * DAY).unwrap();
            STOP_AFTER.with(|s| s.set(None));
        }
        let Some(denied) = deny::Denied::new(home.path()) else {
            return;
        };
        let loaded = store.load();
        let refreshed = store.refresh(&newer, NOW + 4 * DAY);
        let mut state = TrustState::default();
        let notice = store.expiry_notice_due(&mut state, 1);
        drop(denied);
        assert_eq!(loaded.unwrap().table.unwrap().version, expect, "{step:?}");
        assert!(
            matches!(refreshed, Ok(RefreshResult::NotWritable { .. })),
            "{refreshed:?}"
        );
        assert_eq!(notice, Ok(true));
    }
}

#[test]
fn a_read_beside_running_refreshes_never_loses_the_table() {
    let home = tempfile::tempdir().unwrap();
    let root = root_with(&epoch1());
    store(home.path(), &root)
        .refresh(&FakeTransport::serving(&Pkg::new(1, 3)), NOW)
        .unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reading = scope.spawn(|| {
            let mut reads = 0;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let loaded = store(home.path(), &root).load_unlocked().unwrap();
                assert!(loaded.table.is_some(), "{:?}", loaded.notices);
                reads += 1;
            }
            reads
        });
        for serial in 4..24 {
            let served = FakeTransport::serving(&Pkg::new(1, serial));
            // Windows may refuse to move a folder that a reader has open; the refresh then fails
            // and the last table stays.
            let _ = store(home.path(), &root).refresh(&served, NOW + 2 * DAY);
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(reading.join().unwrap() > 0);
    });
}
