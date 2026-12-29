//! Process-level checks for the automatic progress save and handoff (OV170-239).
//! Every test uses a temporary home and temporary Git folders; no host or provider runs.
mod support;

use serde_json::{json, Value};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Fixture {
    root: tempfile::TempDir,
    home: PathBuf,
    work: PathBuf,
}

fn fixture() -> Fixture {
    let temporary = std::env::temp_dir();
    let temporary = if cfg!(windows) {
        temporary
    } else {
        fs::canonicalize(temporary).unwrap()
    };
    let root = tempfile::tempdir_in(temporary).unwrap();
    let home = root.path().join("home");
    let work = root.path().join("work");
    fs::create_dir_all(home.join(".hive/config")).unwrap();
    fs::write(
        home.join(".hive/config/user-setup.yml"),
        "interface_language: en\n",
    )
    .unwrap();
    fs::create_dir_all(root.path().join("tmp")).unwrap();
    fs::create_dir_all(&work).unwrap();
    let fixture = Fixture { root, home, work };
    git(&fixture, &fixture.work, &["init", "-q", "-b", "main"]);
    fs::write(fixture.work.join("a.txt"), "one\n").unwrap();
    commit(&fixture, &fixture.work, "feat: first");
    fixture
}

fn git(fixture: &Fixture, folder: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .env("HOME", &fixture.home)
        .env("GIT_CONFIG_GLOBAL", fixture.root.path().join("no-config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .status()
        .unwrap();
    assert!(status.success(), "git {arguments:?}");
}

fn commit(fixture: &Fixture, folder: &Path, subject: &str) {
    git(fixture, folder, &["add", "-A"]);
    git(fixture, folder, &["commit", "-q", "-m", subject]);
}

fn hive(fixture: &Fixture, arguments: &[&str], stdin: &str, extra: &[(&str, &str)]) -> Output {
    let temporary = fixture.root.path().join("tmp");
    let mut child = support::hive()
        .args(arguments)
        .env("HOME", &fixture.home)
        .env("USERPROFILE", &fixture.home)
        .env("TMPDIR", &temporary)
        .env("TEMP", &temporary)
        .env("TMP", &temporary)
        .env_remove("HIVE_AUTO_HANDOFF")
        .envs(extra.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn hook_with(
    fixture: &Fixture,
    host: &str,
    event: &str,
    input: &Value,
    extra: &[(&str, &str)],
) -> String {
    let output = hive(
        fixture,
        &[
            "run",
            "auto-handoff",
            "hook",
            "--host",
            host,
            "--event",
            event,
            "--stdin-json",
        ],
        &input.to_string(),
        extra,
    );
    assert_eq!(output.status.code(), Some(0), "a hook never fails a turn");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn hook(fixture: &Fixture, folder: &Path, session: &str, event: &str) -> String {
    let input = json!({"session_id": session, "cwd": folder, "hook_event_name": event});
    hook_with(fixture, "claude", event, &input, &[])
}

fn records(fixture: &Fixture) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(folders) = fs::read_dir(fixture.home.join(".hive/runtime/handoffs")) else {
        return found;
    };
    for folder in folders {
        for file in fs::read_dir(folder.unwrap().path()).unwrap() {
            found.push(file.unwrap().path());
        }
    }
    found.sort();
    found
}

fn result(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn context(output: &str) -> String {
    let value: Value = serde_json::from_str(output).unwrap();
    assert_eq!(value["hookSpecificOutput"]["hookEventName"], "SessionStart");
    value["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_finished_task_is_saved_without_a_request_and_the_next_session_reads_it() {
    let fixture = fixture();
    assert_eq!(hook(&fixture, &fixture.work, "s1", "SessionStart"), "");
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    commit(&fixture, &fixture.work, "feat: second");
    fs::write(fixture.work.join("a.txt"), "changed\n").unwrap();
    assert_eq!(hook(&fixture, &fixture.work, "s1", "Stop"), "");

    let text = context(&hook(&fixture, &fixture.work, "s2", "SessionStart"));
    assert!(text.contains("feat: second"), "{text}");
    assert!(
        !text.contains("feat: first"),
        "only new commits are listed: {text}"
    );
    assert!(text.contains("a.txt"), "{text}");
    assert!(text.contains("main"), "{text}");
    assert!(text.chars().count() <= 2000);

    // `hive run resume` without a run continues ordinary work from the same record.
    let resumed = result(&hive(
        &fixture,
        &[
            "run",
            "resume",
            "--target",
            fixture.work.to_str().unwrap(),
            "--output",
            "json",
        ],
        "",
        &[],
    ));
    assert_eq!(resumed["status"], "success", "{resumed}");
    assert_eq!(
        resumed["data"]["handoffs"][0]["commits"][0]["subject"],
        "feat: second"
    );
    assert!(!fixture.work.join(".hive").exists());
}

#[test]
fn an_unchanged_result_writes_nothing_again() {
    let fixture = fixture();
    hook(&fixture, &fixture.work, "s1", "SessionStart");
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    hook(&fixture, &fixture.work, "s1", "Stop");
    let path = records(&fixture).pop().unwrap();
    let before = (
        fs::read(&path).unwrap(),
        fs::metadata(&path).unwrap().modified().unwrap(),
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(hook(&fixture, &fixture.work, "s1", "Stop"), "");
    assert_eq!(hook(&fixture, &fixture.work, "s2", "Stop"), "");
    let after = (
        fs::read(&path).unwrap(),
        fs::metadata(&path).unwrap().modified().unwrap(),
    );
    assert_eq!(before, after);
    assert_eq!(records(&fixture).len(), 1);
}

#[test]
fn a_first_session_that_only_reads_leaves_no_handoff() {
    let fixture = fixture();
    fs::write(fixture.work.join("old.txt"), "already dirty\n").unwrap();
    hook(&fixture, &fixture.work, "s1", "SessionStart");
    hook(&fixture, &fixture.work, "s1", "Stop");
    assert_eq!(hook(&fixture, &fixture.work, "s2", "SessionStart"), "");
}

#[test]
fn a_failed_save_lets_the_turn_end_with_one_short_notice_per_session() {
    let fixture = fixture();
    // The runtime folder is a file, so nothing can be saved.
    fs::write(fixture.home.join(".hive/runtime"), "not a folder").unwrap();
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    let first = hook(&fixture, &fixture.work, "s1", "Stop");
    let value: Value = serde_json::from_str(&first).unwrap();
    let notice = value["systemMessage"].as_str().unwrap();
    assert!(!notice.contains('\n') && notice.len() < 300, "{notice}");
    assert!(
        value.get("decision").is_none() && value.get("continue").is_none(),
        "{first}"
    );
    assert_eq!(hook(&fixture, &fixture.work, "s1", "Stop"), "");
    assert_ne!(hook(&fixture, &fixture.work, "s2", "Stop"), "");

    // Antigravity documents no message field on Stop: the next session start carries it.
    let input = json!({"conversationId": "g1", "workspacePaths": [fixture.work]});
    assert_eq!(
        hook_with(&fixture, "antigravity", "Stop", &input, &[]),
        "{}"
    );
    let start = hook_with(&fixture, "antigravity", "SessionStart", &input, &[]);
    assert!(start.contains("injectSteps"), "{start}");
    let broken = hive(
        &fixture,
        &[
            "run",
            "auto-handoff",
            "hook",
            "--host",
            "codex",
            "--event",
            "Stop",
            "--stdin-json",
        ],
        "not json",
        &[],
    );
    assert_eq!(broken.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&broken.stdout), "");
}

#[test]
fn secrets_conversation_text_and_private_paths_stay_out() {
    let fixture = fixture();
    hook(&fixture, &fixture.work, "s1", "SessionStart");
    let token = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0".repeat(2));
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    commit(&fixture, &fixture.work, &format!("feat: use token {token}"));
    fs::write(fixture.work.join("c.txt"), "three\n").unwrap();
    commit(
        &fixture,
        &fixture.work,
        "fix: read /Users/someone/private/notes",
    );
    fs::write(fixture.work.join(".env"), "KEY=1\n").unwrap();
    fs::write(fixture.work.join("server.pem"), "x\n").unwrap();
    let input = json!({
        "session_id": "s1", "cwd": fixture.work, "hook_event_name": "Stop",
        "last_assistant_message": "PRIVATE-ANSWER", "transcript_path": "/secret/t.jsonl",
    });
    assert_eq!(hook_with(&fixture, "claude", "Stop", &input, &[]), "");
    let saved = fs::read_to_string(records(&fixture).pop().unwrap()).unwrap();
    for forbidden in [
        token.as_str(),
        "someone",
        "PRIVATE-ANSWER",
        "t.jsonl",
        ".env",
        "server.pem",
        fixture.root.path().to_str().unwrap(),
    ] {
        assert!(!saved.contains(forbidden), "{forbidden}: {saved}");
    }
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["handoff"]["changed_total"], 2);
    assert_eq!(saved["handoff"]["withheld_names"], 2);

    let next = format!("use {token}");
    let refused = hive(
        &fixture,
        &[
            "run",
            "auto-handoff",
            "save",
            "--target",
            fixture.work.to_str().unwrap(),
            "--next",
            &next,
            "--output",
            "json",
        ],
        "",
        &[],
    );
    assert_eq!(refused.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&refused.stdout).contains(&token));
}

#[test]
fn a_worker_note_reaches_the_commanding_session_from_another_worktree() {
    let fixture = fixture();
    let worker = fixture.root.path().join("worker");
    git(
        &fixture,
        &fixture.work,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature/x",
            worker.to_str().unwrap(),
        ],
    );
    hook(&fixture, &worker, "w1", "SessionStart");
    fs::write(worker.join("w.txt"), "worker\n").unwrap();
    commit(&fixture, &worker, "feat: worker result");
    let save = [
        "run",
        "auto-handoff",
        "save",
        "--target",
        worker.to_str().unwrap(),
        "--task",
        "OV170-232-uninstall-check",
        "--pull-request",
        "550",
        "--next",
        "merge after review",
        "--output",
        "json",
    ];
    let saved = result(&hive(&fixture, &save, "", &[]));
    assert_eq!(saved["code"], "hive.auto-handoff-saved", "{saved}");
    let again = result(&hive(&fixture, &save, "", &[]));
    assert_eq!(again["code"], "hive.auto-handoff-unchanged", "{again}");
    // The end of the turn keeps the note.
    hook(&fixture, &worker, "w1", "Stop");

    let list = result(&hive(
        &fixture,
        &[
            "run",
            "auto-handoff",
            "show",
            "--all",
            "--target",
            fixture.work.to_str().unwrap(),
            "--output",
            "json",
        ],
        "",
        &[],
    ));
    let entries = list["data"]["handoffs"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{list}");
    assert_eq!(entries[0]["branch"], "feature/x");
    assert_eq!(entries[0]["note"]["task"], "OV170-232-uninstall-check");
    assert_eq!(entries[0]["note"]["pull_request"], 550);
    assert_eq!(entries[0]["note"]["next"], "merge after review");
    assert_eq!(entries[0]["commits"][0]["subject"], "feat: worker result");
}

#[test]
fn folders_without_git_or_hive_and_the_off_switch_change_nothing() {
    let fixture = fixture();
    let plain = fixture.root.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    assert_eq!(hook(&fixture, &plain, "s1", "Stop"), "");
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    let input = json!({"session_id": "s1", "cwd": fixture.work});
    let off = [("HIVE_AUTO_HANDOFF", "off")];
    assert_eq!(hook_with(&fixture, "claude", "Stop", &input, &off), "");
    assert_eq!(
        hook_with(&fixture, "antigravity", "Stop", &input, &off),
        "{}"
    );
    assert_eq!(records(&fixture).len(), 0);
    fs::remove_dir_all(fixture.home.join(".hive")).unwrap();
    assert_eq!(hook(&fixture, &fixture.work, "s1", "Stop"), "");
    assert!(!fixture.home.join(".hive").exists());
}

const ROLE: &str = "---\n{\"allowed_capabilities\":[\"filesystem-read\"],\"context_paths\":[\"docs/\"],\"current_assignment\":\"run-1\",\"display_name\":\"Role\",\"handoff_path\":\".hive/runs/run-1/HANDOFF.md\",\"non_responsibilities\":[\"other\"],\"responsibilities\":[\"work\"],\"role_id\":\"reviewer\",\"schema_version\":1,\"verification_duties\":[\"verify\"],\"write_scope\":[\".hive/runs/\"]}\n---\n# reviewer\n";
const HANDOFF: &str = "---\n{\"handoffs\":{\"reviewer\":{\"markdown\":\"human text\",\"updated_at\":\"2026-07-24T00:00:00Z\"}},\"run_id\":\"run-1\",\"schema_version\":1,\"updated_at\":\"2026-07-24T00:00:00Z\"}\n---\n# Role handoffs\n";

fn capability(fixture: &Fixture) -> PathBuf {
    // Capability evidence counts for 60 seconds, so write it right before use.
    let path = fixture.root.path().join("capability.json");
    fs::write(
        &path,
        include_bytes!("../../../tests/fixtures/setup/capabilities-absent.json"),
    )
    .unwrap();
    path
}

fn active_run(fixture: &Fixture) {
    let hive_folder = fixture.work.join(".hive");
    fs::create_dir_all(hive_folder.join("team/roles")).unwrap();
    fs::create_dir_all(hive_folder.join("runs/run-1/evidence")).unwrap();
    fs::write(
        hive_folder.join("runs/run-1/PLAN.md"),
        "# Plan\n\n- [ ] [build] build succeeds\n- [ ] [tests] tests pass\n",
    )
    .unwrap();
    fs::write(hive_folder.join("team/roles/reviewer.md"), ROLE).unwrap();
    fs::write(hive_folder.join("runs/run-1/HANDOFF.md"), HANDOFF).unwrap();
    let request = fixture.root.path().join("request.json");
    fs::write(
        &request,
        json!({
            "schema_version": 1, "run_id": "run-1", "expected_revision": 0, "state": "executing",
            "passed_criteria": [], "failed_criteria": [], "blocked_criteria": [],
            "active_roles": ["reviewer"], "next_action": "finish the build", "latest_evidence": [],
            "blocker": null, "resume_note": null, "criterion_evidence": {},
            "updated_at": "2026-07-24T00:00:00Z",
        })
        .to_string(),
    )
    .unwrap();
    let output = hive(
        fixture,
        &[
            "run",
            "checkpoint",
            "--target",
            fixture.work.to_str().unwrap(),
            "--request",
            request.to_str().unwrap(),
            "--capabilities",
            capability(fixture).to_str().unwrap(),
            "--output",
            "json",
        ],
        "",
        &[],
    );
    assert_eq!(result(&output)["status"], "success");
}

fn run_files(fixture: &Fixture) -> (String, String) {
    let run = fixture.work.join(".hive/runs/run-1");
    (
        fs::read_to_string(run.join("STATUS.md")).unwrap(),
        fs::read_to_string(run.join("HANDOFF.md")).unwrap(),
    )
}

#[test]
fn an_active_run_is_checkpointed_and_resumes_from_the_automatic_handoff() {
    let fixture = fixture();
    active_run(&fixture);
    let input = json!({"session_id": "c1", "cwd": fixture.work, "hook_event_name": "Stop"});
    // A run pinned to another host is not touched.
    let untouched = run_files(&fixture);
    assert_eq!(hook_with(&fixture, "claude", "Stop", &input, &[]), "");
    assert_eq!(run_files(&fixture), untouched);

    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    commit(&fixture, &fixture.work, "feat: run result");
    assert_eq!(hook_with(&fixture, "codex", "Stop", &input, &[]), "");
    let saved = run_files(&fixture);
    assert!(saved.0.contains("\"revision\":2"), "{}", saved.0);
    assert!(saved.0.contains("\"passed_criteria\":[]"));
    assert!(saved.1.contains("human text") && saved.1.contains("feat: run result"));
    // Saving changed `.hive/` files only, so the same result saves nothing again.
    assert_eq!(hook_with(&fixture, "codex", "Stop", &input, &[]), "");
    assert_eq!(run_files(&fixture), saved);

    let resumed = result(&hive(
        &fixture,
        &[
            "run",
            "resume",
            "--target",
            fixture.work.to_str().unwrap(),
            "--run",
            "run-1",
            "--capabilities",
            capability(&fixture).to_str().unwrap(),
            "--output",
            "json",
        ],
        "",
        &[],
    ));
    assert_eq!(resumed["status"], "success", "{resumed}");
    assert!(resumed.to_string().contains("feat: run result"));
    let start = hook_with(&fixture, "codex", "SessionStart", &input, &[]);
    assert!(context(&start).contains("--run run-1"), "{start}");

    // The next result replaces the automatic block instead of growing the handoff.
    fs::write(fixture.work.join("c.txt"), "three\n").unwrap();
    commit(&fixture, &fixture.work, "feat: next result");
    hook_with(&fixture, "codex", "Stop", &input, &[]);
    let next = run_files(&fixture);
    assert!(next.0.contains("\"revision\":3"));
    assert_eq!(next.1.matches("hive:auto-handoff:start").count(), 1);
    assert!(next.1.contains("human text"));
}

#[test]
fn a_run_that_cannot_be_checkpointed_keeps_its_files_and_gives_one_notice() {
    let fixture = fixture();
    active_run(&fixture);
    // The role no longer belongs to this run, so a checkpoint must refuse.
    let role = fixture.work.join(".hive/team/roles/reviewer.md");
    fs::write(
        &role,
        ROLE.replace(
            "\"current_assignment\":\"run-1\"",
            "\"current_assignment\":\"run-2\"",
        ),
    )
    .unwrap();
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    let before = run_files(&fixture);
    let input = json!({"session_id": "c1", "cwd": fixture.work, "hook_event_name": "Stop"});
    let first = hook_with(&fixture, "codex", "Stop", &input, &[]);
    assert!(first.contains("systemMessage"), "{first}");
    assert_eq!(hook_with(&fixture, "codex", "Stop", &input, &[]), "");
    assert_eq!(run_files(&fixture), before);
    // The ordinary record is still saved.
    assert_eq!(records(&fixture).len(), 1);
}

#[test]
fn an_issued_dispatch_keeps_its_revision_and_ambiguous_runs_are_never_guessed() {
    let fixture = fixture();
    active_run(&fixture);
    let input = json!({"session_id": "c1", "cwd": fixture.work, "hook_event_name": "Stop"});
    let digest = format!("sha256:{}", "0".repeat(64));
    let issued = fixture.work.join(".hive/runtime/dispatch-authorizations");
    fs::create_dir_all(&issued).unwrap();
    fs::write(
        issued.join("one.json"),
        json!({
            "schema_version": 2, "authorization_id": digest, "run_id": "run-1",
            "status_revision": 1, "role_id": "reviewer", "brief_digest": digest,
            "usage_evidence_digest": digest, "session_guard_digest": digest,
            "state": "issued", "record_digest": digest,
        })
        .to_string(),
    )
    .unwrap();
    fs::write(fixture.work.join("b.txt"), "two\n").unwrap();
    commit(&fixture, &fixture.work, "feat: while a worker runs");
    assert_eq!(hook_with(&fixture, "codex", "Stop", &input, &[]), "");
    let saved = run_files(&fixture);
    assert!(saved.0.contains("\"revision\":1"), "{}", saved.0);
    assert!(saved.1.contains("feat: while a worker runs"));

    // A second unfinished run of the same host: neither is chosen.
    let second = fixture.work.join(".hive/runs/run-2");
    fs::create_dir_all(&second).unwrap();
    fs::write(second.join("STATUS.md"), saved.0.replace("run-1", "run-2")).unwrap();
    fs::write(fixture.work.join("c.txt"), "three\n").unwrap();
    let output = hook_with(&fixture, "codex", "Stop", &input, &[]);
    assert!(output.contains("2 unfinished runs"), "{output}");
    assert_eq!(run_files(&fixture), saved);
}

/// OV170-466: the commander hands over after ten summaries, so a program counts them.
#[test]
fn every_summary_of_a_conversation_is_counted_for_that_conversation_only() {
    let fixture = fixture();
    let start = |host: &str, session: &str, source: &str| {
        let input = serde_json::json!({
            "cwd": fixture.work, "session_id": session, "source": source,
            "hook_event_name": "SessionStart",
        });
        hook_with(&fixture, host, "SessionStart", &input, &[])
    };
    assert_eq!(start("claude", "s1", "startup"), "");
    for count in 1..=3 {
        let text = context(&start("claude", "s1", "compact"));
        assert!(
            text.contains(&format!("counted by Hive: {count}.")),
            "{text}"
        );
    }
    assert!(!start("claude", "s1", "resume").contains("Summaries"));
    let other = context(&start("codex", "s2", "compact"));
    assert!(other.contains("counted by Hive: 1."), "{other}");
}
