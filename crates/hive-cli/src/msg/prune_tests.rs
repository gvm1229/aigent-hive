//! `hive msg prune` archive and restore (OV170-013). Fake hook events only: no host process.
use super::hook::{handle, now_ms, Outcome};
use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

struct Fixture {
    _root: tempfile::TempDir,
    target: PathBuf,
    home: PathBuf,
    /// Wall-clock seconds: hook event records carry the real receive time.
    base: u64,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("consumer");
    let home = root.path().join("home");
    std::fs::create_dir_all(target.join(".hive")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    Fixture {
        _root: root,
        target,
        home,
        base: now_ms() / 1000,
    }
}

impl Fixture {
    fn scoped(&self, items: &[&str]) -> Vec<String> {
        let mut all: Vec<String> = items.iter().map(|item| (*item).to_owned()).collect();
        all.extend([
            "--target".into(),
            self.target.to_str().unwrap().into(),
            "--user-root".into(),
            self.home.to_str().unwrap().into(),
        ]);
        all
    }

    fn run(&self, items: &[&str]) -> Value {
        let result = execute(&self.scoped(items)).unwrap_or_else(|error| failure(error, None));
        let value = serde_json::to_value(result).unwrap();
        hive_core::validate_json_schema(
            include_str!("../../../../schemas/action-result.schema.json"),
            &value,
            "msg action result",
        )
        .unwrap();
        value
    }

    fn at(&self, offset: i64) -> String {
        self.base.saturating_add_signed(offset).to_string()
    }

    fn file(&self, name: &str, text: &str) -> String {
        let path = self.target.parent().unwrap().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn send(&self, body: &str, at: i64, extra: &[&str]) -> String {
        let file = self.file("body.txt", body);
        let now = self.at(at);
        let mut items = vec![
            "send", "--to", "artemis", "--from", "athena", "--file", &file, "--now", &now,
        ];
        items.extend_from_slice(extra);
        let sent = self.run(&items);
        assert_eq!(sent["code"], "hive.msg-queued", "{sent}");
        sent["data"]["message"]["id"].as_str().unwrap().to_owned()
    }

    fn claim_and_ack(&self, id: &str, at: i64, lease: &str) {
        let now = self.at(at);
        let claimed = self.run(&[
            "claim", "--id", id, "--role", "artemis", "--lease", lease, "--now", &now,
        ]);
        assert_eq!(claimed["code"], "hive.msg-claimed", "{claimed}");
        let file = self.file("result.txt", "done");
        let token = super::test_claim_token(&self.target, id);
        let acked = self.run(&[
            "ack", "--id", id, "--claim", &token, "--result", &file, "--now", &now,
        ]);
        assert_eq!(acked["code"], "hive.msg-acknowledged", "{acked}");
    }

    fn apply_hooks(&self) -> String {
        let mut items = vec!["hooks", "preview", "--host", "codex", "--role", "athena"];
        let preview = self.run(&items);
        let digest = preview["data"]["preview"]["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        items[1] = "apply";
        items.extend(["--confirm", &digest]);
        assert_eq!(self.run(&items)["code"], "hive.msg-hooks-configured");
        preview["data"]["preview"]["binding_digest"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn hook(&self, binding: &str, at: i64, session: &str) -> Outcome {
        let now = self.at(at);
        let items = self.scoped(&[
            "--host",
            "codex",
            "--event",
            "Stop",
            "--role",
            "athena",
            "--binding",
            binding,
            "--now",
            &now,
        ]);
        let stdin = json!({"session_id": session, "hook_event_name": "Stop",
            "stop_hook_active": false, "last_assistant_message": "ok"})
        .to_string();
        handle(&items, stdin.as_bytes(), now_ms()).unwrap()
    }

    fn prune(&self, items: &[&str], at: i64) -> Value {
        let now = self.at(at);
        let mut all = vec!["prune"];
        all.extend_from_slice(items);
        all.extend(["--now", &now]);
        self.run(&all)
    }

    /// Every file under `.hive/mediation`, relative path to bytes.
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, path: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(path).into_iter().flatten() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    walk(root, &entry.path(), out);
                } else {
                    let relative = entry.path().strip_prefix(root).unwrap().to_owned();
                    out.insert(
                        relative.to_string_lossy().replace('\\', "/"),
                        std::fs::read(entry.path()).unwrap(),
                    );
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.target, &self.target.join(MEDIATION_ROOT), &mut out);
        out
    }
}

fn reasons(preview: &Value) -> BTreeMap<String, String> {
    preview["data"]["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["id"].as_str().unwrap().to_owned(),
                item["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
#[allow(clippy::too_many_lines)]
fn msg_prune_archives_finished_messages_and_restores_them_byte_for_byte() {
    let f = fixture();
    let binding = f.apply_hooks();
    let done = f.send("finished work", -10_000, &[]);
    f.claim_and_ack(&done, -9_990, "60");
    let running = f.send("long lease", -10_000, &[]);
    let expired = f.send("never claimed", -10_000, &["--ttl", "1"]);
    let delivered = f.hook(&binding, -9_980, "s-prune");
    let record: Value =
        serde_json::from_slice(&std::fs::read(f.target.join(&delivered.record_path)).unwrap())
            .unwrap();
    assert_eq!(record["delivered"], json!([done]), "{record}");
    // Claimed late with a lease that outlives the prune time, then handed back.
    f.claim_and_ack(&running, 6_000, "3600");
    let second = f.hook(&binding, 6_100, "s-prune");
    let record: Value =
        serde_json::from_slice(&std::fs::read(f.target.join(&second.record_path)).unwrap())
            .unwrap();
    assert_eq!(record["delivered"], json!([running]), "{record}");
    let undelivered = f.send("acknowledged after the hook", -9_000, &[]);
    f.claim_and_ack(&undelivered, -8_990, "60");
    let queued = f.send("still waiting", 0, &[]);
    let before = f.snapshot();

    let preview = f.prune(&["preview", "--older-than", "3600"], 7_200);
    assert_eq!(preview["code"], "hive.msg-prune-preview", "{preview}");
    let mut expected = vec![done.clone(), expired.clone()];
    expected.sort();
    assert_eq!(preview["data"]["messages"], json!(expected));
    assert_eq!(preview["data"]["events"].as_array().unwrap().len(), 2);
    assert_eq!(preview["data"]["deletes"], false);
    let skipped = reasons(&preview);
    assert_eq!(skipped[&running], "claim lease still running");
    assert_eq!(
        skipped[&undelivered],
        "result not yet handed back by a hook"
    );
    assert_eq!(skipped[&queued], "state queued is kept");
    assert_eq!(f.snapshot(), before, "preview changes nothing");
    // A shorter window keeps the young event record.
    let young = f.prune(&["preview", "--older-than", "86400"], 7_200);
    assert_eq!(young["data"]["events"], json!([]));

    let wrong = f.prune(
        &["apply", "--confirm", "sha256:00", "--older-than", "3600"],
        7_200,
    );
    assert_eq!(wrong["code"], "hive.msg-prune-changed", "{wrong}");
    assert_eq!(f.snapshot(), before);
    let digest = preview["data"]["approval_digest"].as_str().unwrap();
    let applied = f.prune(
        &["apply", "--confirm", digest, "--older-than", "3600"],
        7_200,
    );
    assert_eq!(applied["code"], "hive.msg-pruned", "{applied}");
    let archive_id = applied["data"]["archive_id"].as_str().unwrap().to_owned();
    assert!(!f
        .target
        .join(mediation::envelope_path("hive-research-specialist", &done))
        .exists());
    assert!(!f.target.join(mediation::receipt_path(&done)).exists());
    assert!(!f
        .target
        .join(hive_core::hook_events::delivery_path(&done))
        .exists());
    assert!(!f.target.join(&delivered.record_path).exists());
    // Keys and sequence reservations stay.
    assert_eq!(
        f.snapshot()
            .keys()
            .filter(|path| path.contains("/keys/") || path.contains("/sequence/"))
            .count(),
        before
            .keys()
            .filter(|path| path.contains("/keys/") || path.contains("/sequence/"))
            .count()
    );

    // The archived message is named, never re-created from its key.
    let status = f.run(&["status", "--id", &done, "--now", &f.at(7_200)]);
    assert_eq!(status["code"], "hive.msg-archived", "{status}");
    assert!(status["next_action"]
        .as_str()
        .unwrap()
        .contains(&format!("restore --archive {archive_id}")));
    let file = f.file("body.txt", "finished work");
    let now = f.at(7_200);
    let resent = f.run(&[
        "send", "--to", "artemis", "--from", "athena", "--file", &file, "--now", &now,
    ]);
    assert_eq!(resent["code"], "hive.msg-archived", "{resent}");
    let inbox = f.run(&["inbox", "--now", &now]);
    let listed: Vec<&str> = inbox["data"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["id"].as_str().unwrap())
        .collect();
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert!(!listed.contains(&done.as_str()) && !listed.contains(&expired.as_str()));
    let after_prune = f.snapshot();

    let restored = f.run(&["prune", "restore", "--archive", &archive_id]);
    assert_eq!(restored["code"], "hive.msg-restored", "{restored}");
    let after = f.snapshot();
    for (path, bytes) in &before {
        assert_eq!(
            after.get(path),
            Some(bytes),
            "{path} restored byte for byte"
        );
    }
    assert!(
        after
            .keys()
            .all(|path| !path.contains("/archive/") && !path.contains("/archived/")),
        "no archive copy or marker left"
    );
    assert!(after_prune.keys().any(|path| path.contains("/archived/")));
    let status = f.run(&["status", "--id", &done, "--now", &f.at(7_200)]);
    assert_eq!(
        status["data"]["message"]["state"], "acknowledged",
        "{status}"
    );
    // The same set can be archived again with the same digest.
    let again = f.prune(&["preview", "--older-than", "3600"], 7_200);
    assert_eq!(
        again["data"]["approval_digest"],
        preview["data"]["approval_digest"]
    );
}

#[test]
fn msg_prune_restore_refuses_to_replace_changed_files_and_damaged_archives() {
    let f = fixture();
    let expired = f.send("never claimed", -10_000, &["--ttl", "1"]);
    let preview = f.prune(&["preview", "--older-than", "60"], 0);
    assert_eq!(preview["data"]["messages"], json!([expired]), "{preview}");
    let digest = preview["data"]["approval_digest"].as_str().unwrap();
    let applied = f.prune(&["apply", "--confirm", digest, "--older-than", "60"], 0);
    let archive_id = applied["data"]["archive_id"].as_str().unwrap().to_owned();
    let envelope = f.target.join(mediation::envelope_path(
        "hive-research-specialist",
        &expired,
    ));
    std::fs::write(&envelope, b"{}\n").unwrap();
    let archived = f.snapshot();
    let refused = f.run(&["prune", "restore", "--archive", &archive_id]);
    assert_eq!(refused["code"], "hive.msg-conflict", "{refused}");
    assert_eq!(f.snapshot(), archived, "nothing restored");
    std::fs::remove_file(&envelope).unwrap();
    // A changed archive copy is refused too.
    let copy = f.target.join(format!(
        "{MEDIATION_ROOT}/archive/{archive_id}/files/inbox/hive-research-specialist/{expired}.body"
    ));
    std::fs::write(&copy, b"tampered").unwrap();
    let damaged = f.run(&["prune", "restore", "--archive", &archive_id]);
    assert_eq!(damaged["code"], "hive.msg-archive-damaged", "{damaged}");
    let missing = f.run(&["prune", "restore", "--archive", "prune-0-none"]);
    assert_eq!(missing["code"], "hive.msg-not-found");
    let unsafe_id = f.run(&["prune", "restore", "--archive", "../x"]);
    assert_eq!(unsafe_id["code"], "hive.msg-path-refused");
}

#[test]
fn msg_prune_with_nothing_finished_changes_nothing() {
    let f = fixture();
    f.send("still waiting", 0, &[]);
    let before = f.snapshot();
    let preview = f.prune(&["preview"], 10);
    assert_eq!(preview["data"]["messages"], json!([]));
    assert!(preview["next_action"].is_null());
    let digest = preview["data"]["approval_digest"].as_str().unwrap();
    let applied = f.prune(&["apply", "--confirm", digest], 10);
    assert_eq!(applied["code"], "hive.msg-pruned", "{applied}");
    assert!(applied["data"]["archive_id"].is_null());
    assert_eq!(f.snapshot(), before);
    assert_eq!(f.run(&["prune", "drop"])["code"], "hive.msg-refused");
}

/// Hook latency with 1,000 finished messages in the inbox, before and after prune. Slow in a
/// debug build; run with
/// `cargo test -p hive-cli --release msg_prune_hook_latency -- --ignored --nocapture`.
#[test]
#[ignore = "measurement: 1,000 messages"]
fn msg_prune_hook_latency_at_1000_messages() {
    const COUNT: usize = 1000;
    let f = fixture();
    let binding = f.apply_hooks();
    let started = Instant::now();
    for index in 0..COUNT {
        f.send(&format!("finished {index}"), -10_000, &["--ttl", "1"]);
    }
    let pending = f.send("still waiting", 0, &[]);
    println!(
        "setup: {COUNT} messages in {} ms",
        started.elapsed().as_millis()
    );
    // The first event announces up to 10 withheld ids; measure steady-state events after it.
    f.hook(&binding, 0, "s-warm");
    let mut before = Vec::new();
    for round in 0..5 {
        let started = Instant::now();
        let outcome = f.hook(&binding, 0, &format!("s-before-{round}"));
        before.push(started.elapsed().as_millis());
        assert!(f.target.join(&outcome.record_path).is_file());
    }
    let preview = f.prune(&["preview", "--older-than", "3600"], 0);
    assert_eq!(preview["data"]["messages"].as_array().unwrap().len(), COUNT);
    let digest = preview["data"]["approval_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let started = Instant::now();
    let applied = f.prune(&["apply", "--confirm", &digest, "--older-than", "3600"], 0);
    let apply_ms = started.elapsed().as_millis();
    assert_eq!(applied["code"], "hive.msg-pruned", "{applied}");
    let mut after = Vec::new();
    for round in 0..5 {
        let started = Instant::now();
        let outcome = f.hook(&binding, 0, &format!("s-after-{round}"));
        after.push(started.elapsed().as_millis());
        let record: Value =
            serde_json::from_slice(&std::fs::read(f.target.join(&outcome.record_path)).unwrap())
                .unwrap();
        assert_eq!(record["pending"], json!([pending]));
    }
    let archive_id = applied["data"]["archive_id"].as_str().unwrap().to_owned();
    let started = Instant::now();
    let restored = f.run(&["prune", "restore", "--archive", &archive_id]);
    let restore_ms = started.elapsed().as_millis();
    assert_eq!(restored["code"], "hive.msg-restored");
    before.sort_unstable();
    after.sort_unstable();
    println!(
        "hook ms with {COUNT} finished messages: {before:?}; after prune: {after:?}; apply {apply_ms} ms; restore {restore_ms} ms"
    );
    // Budget (OV170-013): a hook call answers within 1,000 ms at 1,000 inbox messages.
    assert!(before[2] < 1000, "{before:?}");
    assert!(after[2] < 100, "{after:?}");
}
