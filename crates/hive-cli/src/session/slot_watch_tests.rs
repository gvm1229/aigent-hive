//! OV170-266: SW-1 to SW-7 of `docs/research/overhaul/OV170-266.md`.

use super::super::tests::{pid, repo, run_at, Repo, START};
use super::*;
use std::fs;

const OWN: &str = "own-session";

fn claude(repo: &Repo, file: &str, id: &str, process: &str, cwd: &Path) {
    let folder = repo.home.join(".claude/sessions");
    fs::create_dir_all(&folder).unwrap();
    let value = json!({
        "pid": process.parse::<u32>().unwrap(), "sessionId": id,
        "hostSessionId": format!("local_{id}"), "cwd": cwd, "name": "a name", "status": "busy",
    });
    fs::write(folder.join(format!("{file}.json")), value.to_string()).unwrap();
}

fn codex(repo: &Repo, id: &str, cwd: &Path, source: &Value) -> PathBuf {
    let folder = repo.home.join(".codex/sessions/2026/12/24");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("rollout-{id}.jsonl"));
    let value =
        json!({"type": "session_meta", "payload": {"id": id, "cwd": cwd, "source": source}});
    fs::write(&path, format!("{value}\n{{}}\n")).unwrap();
    path
}

fn started() -> Repo {
    let repo = repo();
    repo.takeover(OWN, 0, false);
    let link = format!("{}\n", repo.worktree.join(".git").display());
    fs::write(repo.main.join(".git/worktrees/wt-1/gitdir"), link).unwrap();
    claude(&repo, "1", OWN, &pid(), &repo.main);
    repo
}

fn look(repo: &Repo, generation: &str) -> Value {
    run_at(
        "watch",
        &repo.main,
        &[
            "--host",
            "claude",
            "--session-id",
            OWN,
            "--generation",
            generation,
            "--once",
            "--user-root",
            repo.home.to_str().unwrap(),
        ],
        *START,
    )
}

fn ids(answer: &Value) -> Vec<&str> {
    answer["data"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["session_id"].as_str().unwrap())
        .collect()
}

#[test]
fn sw1_reports_each_unknown_session_once_and_never_itself() {
    let repo = started();
    assert_eq!(look(&repo, "1")["code"], "hive.session-watch-clear");
    claude(&repo, "2", "rogue", &pid(), &repo.worktree);
    codex(&repo, "codex-rogue", &repo.main, &json!("exec"));
    let found = look(&repo, "1");
    assert_eq!(found["code"], "hive.session-watch-found", "{found}");
    assert_eq!(ids(&found), ["rogue", "codex-rogue"]);
    assert_eq!(look(&repo, "1")["code"], "hive.session-watch-clear");
}

#[test]
fn sw2_ignores_other_projects_ended_processes_old_codex_files_and_subagents() {
    let repo = started();
    let sibling = repo.main.with_file_name("main-2");
    claude(&repo, "2", "elsewhere", &pid(), &sibling);
    claude(&repo, "3", "ended", "99999996", &repo.main);
    codex(&repo, "child", &repo.main, &json!({"subagent": "review"}));
    let old = codex(&repo, "old", &repo.main, &json!("cli"));
    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(old)
        .unwrap()
        .set_modified(hour_ago)
        .unwrap();
    let answer = look(&repo, "1");
    assert_eq!(answer["code"], "hive.session-watch-clear", "{answer}");
}

#[test]
fn sw3_a_worker_in_the_slot_record_is_known_by_its_host_id() {
    let repo = started();
    let root = open_record(&resolve_checkout(&repo.main).unwrap()).unwrap();
    let slot = json!({
        "schema_version": 1, "task_id": "T", "generation": 1, "slot": 1, "ticket_digest": "d",
        "attempt": 1, "state": "running", "claimed_at_unix_seconds": 1,
        "updated_at_unix_seconds": 1, "permit_id": "p", "usage_code": "u", "worker": "local_worker",
    });
    root.create_dir_all("slots/slot-1").unwrap();
    root.write("slots/slot-1/task.json", slot.to_string())
        .unwrap();
    claude(&repo, "2", "worker", &pid(), &repo.worktree);
    assert_eq!(look(&repo, "1")["code"], "hive.session-watch-clear");
    // A released slot does not turn its idle worker into a rogue session.
    root.remove_dir_all("slots/slot-1").unwrap();
    assert_eq!(look(&repo, "1")["code"], "hive.session-watch-clear");
}

#[test]
fn sw4_refuses_when_its_own_session_is_not_in_the_host_files() {
    let repo = started();
    fs::remove_file(repo.home.join(".claude/sessions/1.json")).unwrap();
    let answer = look(&repo, "1");
    assert_eq!(answer["code"], "hive.session-watch-unavailable");
    assert_eq!(answer["exit_code"], 3);
}

#[test]
fn sw5_stops_for_an_older_generation_and_a_new_one_hears_of_everyone_again() {
    let repo = started();
    claude(&repo, "2", "rogue", &pid(), &repo.main);
    assert_eq!(ids(&look(&repo, "1")), ["rogue"]);
    repo.takeover(OWN, 1, false);
    assert_eq!(look(&repo, "1")["code"], "hive.slot-generation-stale");
    assert_eq!(ids(&look(&repo, "2")), ["rogue"]);
}

#[test]
fn sw6_names_a_new_worktree_only_when_no_session_runs_in_it() {
    let repo = started();
    let add = |name: &str| {
        let path = repo.main.with_file_name(name);
        fs::create_dir_all(&path).unwrap();
        let link = repo.main.join(".git/worktrees").join(name);
        fs::create_dir_all(&link).unwrap();
        fs::write(
            link.join("gitdir"),
            format!("{}\n", path.join(".git").display()),
        )
        .unwrap();
        path
    };
    add("before");
    assert_eq!(look(&repo, "1")["code"], "hive.session-watch-clear");
    let empty = add("empty");
    let used = add("used");
    claude(&repo, "2", "rogue", &pid(), &used);
    let found = look(&repo, "1");
    assert_eq!(ids(&found), ["rogue"]);
    assert_eq!(
        found["data"]["worktrees"],
        json!([empty.display().to_string()])
    );
}

#[test]
fn sw7_the_interval_is_sixty_seconds_and_the_command_needs_an_identity() {
    assert_eq!(INTERVAL, Duration::from_secs(60));
    let arguments = ["--target".to_owned(), ".".to_owned()];
    assert!(super::super::parse(Action::Watch, &arguments).is_err());
}
