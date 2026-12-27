//! OV170-343: one approved pre-stable review starts on tier 1, and nothing else does.

use super::super::start::{judge_start, StartGate, SET_MODEL_TOOL};
use super::super::tests::{code, pid, repo, run_at, store_user_reading, Repo, START, WORKER_MODEL};
use super::*;
use crate::usage_control::{from_shell, ClaudeShell, TEST_SESSION};
use std::sync::Barrier;

const SESSION: &str = "mcp__ccd_session__start_session";
const VERSION: &str = "0.17.0";

fn top() -> String {
    let models = crate::roster_models::built_in_names(1);
    let own = models.into_iter().find(|(host, _)| host == "claude");
    own.unwrap().1
}

fn commanded() -> Repo {
    let repo = repo();
    repo.takeover(TEST_SESSION, 0, false);
    repo
}

fn permit_words(repo: &Repo, session: &str, process: &str, more: &[&str], now: u64) -> Value {
    let mut words = vec!["--host", "claude", "--session-id", session];
    words.extend(["--process-id", process, "--generation", "1"]);
    words.extend(["--approval", "Yes, run the review of 0.17.0"]);
    for (option, value) in [
        ("--purpose", PRE_STABLE_REVIEW),
        ("--product-version", VERSION),
    ] {
        if !more.contains(&option) {
            words.extend([option, value]);
        }
    }
    words.extend(more);
    from_shell(None, || run_at("permit", &repo.main, &words, now))
}

fn granted(repo: &Repo) -> Value {
    let answer = permit_words(repo, TEST_SESSION, &pid(), &[], *START);
    assert_eq!(code(&answer), "hive.review-permit-recorded", "{answer}");
    answer["data"].clone()
}

fn line(permit: &Value) -> String {
    permit["brief_line"].as_str().unwrap().to_owned()
}

fn call(repo: &Repo, tool: &str, input: &Value) -> Value {
    json!({
        "hook_event_name": "PreToolUse", "session_id": TEST_SESSION, "cwd": repo.main,
        "tool_name": tool, "tool_input": input,
    })
}

fn reviewer(repo: &Repo, brief: &str) -> Value {
    call(repo, "Agent", &json!({"prompt": brief, "model": top()}))
}

/// The hook's whole answer: judged, then spent. `Err` is the refusal.
fn begin_at(repo: &Repo, input: &Value, now: u64) -> Result<String, String> {
    match judge_start("claude", input, &repo.home, false, now) {
        StartGate::Review(review) => review.spend(false),
        StartGate::Refuse(reason) => Err(reason),
        other => panic!("{other:?}"),
    }
}

fn begin(repo: &Repo, input: &Value) -> Result<String, String> {
    begin_at(repo, input, *START)
}

fn assert_refused(answer: &Result<String, String>, code: &str) {
    let reason = answer.as_ref().unwrap_err();
    assert!(reason.contains(code), "{code}: {reason}");
}

fn shown(repo: &Repo) -> Value {
    run_at("status", &repo.main, &[], *START)["data"]["review_permits"].clone()
}

#[test]
fn a_permit_lets_exactly_one_tier_1_review_start() {
    let repo = commanded();
    let brief = |line: &str| reviewer(&repo, &format!("Review everything.\n{line}\nReport."));
    assert_refused(&begin(&repo, &brief("")), "hive.slot-model-top-tier");
    assert_eq!(shown(&repo), Value::Null);
    let permit = granted(&repo);
    let open = shown(&repo);
    assert_eq!(open[0]["state"], "open");
    assert_eq!(open[0]["approval"], "Yes, run the review of 0.17.0");
    assert_eq!(open[0]["recorded_by"]["session_id"], TEST_SESSION);
    let token = permit["review_permit"].as_str().unwrap();
    assert!(!open.to_string().contains(token));
    // Without the permit's line every tier 1 start is still refused.
    for other in [
        "",
        "hive-slot: read-only",
        "HIVE_REVIEW=1 pre-stable-review 0.17.0",
    ] {
        assert_refused(&begin(&repo, &brief(other)), "hive.slot-model-top-tier");
    }
    // A worker below tier 1 does not use it up, even with the line.
    let light = json!({"prompt": line(&permit), "model": WORKER_MODEL});
    let light = judge_start(
        "claude",
        &call(&repo, "Agent", &light),
        &repo.home,
        false,
        *START,
    );
    assert_eq!(light, StartGate::Pass);
    assert_eq!(shown(&repo)[0]["state"], "open");
    let started = begin(&repo, &brief(&line(&permit))).unwrap();
    assert!(started.contains(VERSION), "{started}");
    assert_refused(
        &begin(&repo, &brief(&line(&permit))),
        "hive.review-permit-used",
    );
    let used = shown(&repo);
    assert_eq!(used[0]["state"], "used");
    assert_eq!(used[0]["used"]["model"], top());
    assert_eq!(used[0]["start_seen"], true);
    // The next review needs a new approval.
    let next = granted(&repo);
    let session = json!({
        "initiation": "user_asked", "model": top(),
        "prompt": format!("hive-slot: read-only\n{}", line(&next)),
    });
    begin(&repo, &call(&repo, SESSION, &session)).unwrap();
}

#[test]
fn an_expired_changed_or_invented_permit_is_refused_and_stays_unused() {
    let repo = commanded();
    let permit = granted(&repo);
    let good = line(&permit);
    for (brief, code) in [
        (
            good.replace(VERSION, "0.18.0"),
            "hive.review-permit-version",
        ),
        (
            good.replace(PRE_STABLE_REVIEW, "coding"),
            "hive.review-permit-purpose",
        ),
        (
            format!(
                "hive-review-permit: {PRE_STABLE_REVIEW} {VERSION} hive-permit.v1.{}",
                "0".repeat(32)
            ),
            "hive.review-permit-invalid",
        ),
        (
            "hive-review-permit: approved".to_owned(),
            "hive.review-permit-invalid",
        ),
    ] {
        assert_refused(&begin(&repo, &reviewer(&repo, &brief)), code);
    }
    let input = reviewer(&repo, &good);
    let late = *START + PERMIT_SECONDS;
    assert_refused(&begin_at(&repo, &input, late), "hive.review-permit-expired");
    let korean = judge_start("claude", &input, &repo.home, true, late);
    assert!(matches!(&korean, StartGate::Refuse(why) if why.contains("기한이 지난")));
    let mut subagent = input.clone();
    subagent["agent_id"] = json!("a-1");
    assert_refused(&begin(&repo, &subagent), "hive.review-permit-not-owner");
    // Another file in place of the record opens nothing either.
    let id = permit["id"].as_str().unwrap();
    let path = repo.record().join(PERMIT_FOLDER).join(format!("{id}.json"));
    let saved = std::fs::read(&path).unwrap();
    std::fs::write(&path, "{").unwrap();
    assert_refused(&begin(&repo, &input), "hive.review-permit-unreadable");
    std::fs::write(&path, saved).unwrap();
    assert_eq!(shown(&repo)[0]["state"], "open");
    // A takeover ends it.
    repo.takeover(TEST_SESSION, 1, false);
    assert_refused(&begin(&repo, &input), "hive.review-permit-stale");
}

#[test]
fn start_tools_that_open_no_single_new_agent_cannot_use_a_permit() {
    let repo = commanded();
    let good = line(&granted(&repo));
    for (tool, input, code) in [
        (
            SESSION,
            json!({"target": "cloud", "prompt": good, "model": top()}),
            "hive.review-permit-route",
        ),
        (
            SESSION,
            json!({"initiation": "own_initiative", "prompt": good, "model": top()}),
            "hive.review-permit-route",
        ),
        (
            "Workflow",
            json!({"script": format!("agent(`{good}`, {{model: '{}'}})", top())}),
            "hive.slot-model-top-tier",
        ),
        (
            SET_MODEL_TOOL,
            json!({"session_id": "local_1", "model": top()}),
            "hive.slot-model-top-tier",
        ),
        ("Agent", json!({"prompt": good}), "hive.slot-model-required"),
        (
            "Agent",
            json!({"subagent_type": "fork", "prompt": good, "model": top()}),
            "hive.slot-model-required",
        ),
        // A writing worker still needs its slot.
        (
            SESSION,
            json!({"initiation": "user_asked", "prompt": good, "model": top()}),
            "hive.slot-ticket-required",
        ),
    ] {
        assert_refused(&begin(&repo, &call(&repo, tool, &input)), code);
    }
    assert_eq!(shown(&repo)[0]["state"], "open");
}

#[test]
fn only_the_commanding_session_records_a_permit() {
    let repo = commanded();
    let refused = |answer: &Value, code_wanted: &str| {
        assert_eq!(code(answer), code_wanted, "{answer}");
        assert_eq!(answer["exit_code"], 3);
        assert!(!repo.record().join(PERMIT_FOLDER).exists());
    };
    let own = pid();
    let other = permit_words(&repo, "a-worker", &own, &[], *START);
    refused(&other, "hive.slot-not-owner");
    let wrong_process = permit_words(&repo, TEST_SESSION, "1", &[], *START);
    refused(&wrong_process, "hive.review-permit-not-owner");
    let purpose = &["--purpose", "coding"];
    let purpose = permit_words(&repo, TEST_SESSION, &own, purpose, *START);
    refused(&purpose, "hive.review-permit-purpose");
    let words = |target: &Path, shell: &str| {
        let shell = ClaudeShell {
            session: Some(shell.to_owned()),
            desktop: false,
        };
        let words = ["--host", "claude", "--session-id", TEST_SESSION];
        let words = [
            &words[..],
            &["--process-id", &own, "--generation", "1"],
            &["--purpose", PRE_STABLE_REVIEW, "--product-version", VERSION],
            &["--approval", "yes"],
        ]
        .concat();
        from_shell(Some(shell), || run_at("permit", target, &words, *START))
    };
    // The owner's numbers do not help a shell of another session, nor a worker's worktree.
    refused(
        &words(&repo.main, "a-worker"),
        "hive.review-permit-not-owner",
    );
    let worktree = repo.worktree.to_str().unwrap();
    repo.claim_from(&repo.main, 1, "t-1", &["--worktree", worktree]);
    let from_worktree = words(&repo.worktree, TEST_SESSION);
    refused(&from_worktree, "hive.review-permit-not-owner");
    let recorded = words(&repo.main, TEST_SESSION);
    assert_eq!(code(&recorded), "hive.review-permit-recorded", "{recorded}");
    // One open permit at a time.
    let second = words(&repo.main, TEST_SESSION);
    assert_eq!(code(&second), "hive.review-permit-open", "{second}");
}

#[test]
fn the_hook_stops_a_subagent_that_would_record_a_permit() {
    let repo = commanded();
    let command = json!({"command": "hive.exe session  slot permit --target ."});
    let mut input = call(&repo, "Bash", &command);
    let answer = |input: &Value| crate::usage_tools::hook_answer(input, &repo.home, *START);
    assert_eq!(answer(&input), json!({}));
    input["agent_id"] = json!("a-1");
    let denied = answer(&input);
    let reason = &denied["hookSpecificOutput"]["permissionDecisionReason"];
    assert!(reason
        .as_str()
        .unwrap()
        .contains("hive.review-permit-not-owner"));
    input["tool_input"]["command"] = json!("hive session slot verify --ticket permit");
    assert_eq!(answer(&input), json!({}));
}

/// Whether the hook refuses this shell command to a subagent.
fn refused_to_subagent(repo: &Repo, tool: &str, command: &str) -> bool {
    let mut input = call(repo, tool, &json!({ "command": command }));
    input["agent_id"] = json!("a-1");
    let answer = crate::usage_tools::hook_answer(&input, &repo.home, *START);
    answer["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .is_some_and(|reason| reason.contains("hive.review-permit-not-owner"))
}

/// OV170-398: the words of the permit command inside a file name or a text run nothing.
#[test]
fn a_subagent_may_read_files_and_texts_that_name_the_permit_command() {
    let repo = commanded();
    let file = "crates/hive-cli/src/session/slot_permit.rs";
    for command in [
        format!("cat {file}"),
        format!("sed -n 1,80p {file}"),
        format!("sed -n '20p' {file} | head -5"),
        format!("cd /repo && wc -l {file} 2>/dev/null; ls -la {file} 2>&1"),
        format!("git log --oneline -5 -- {file}"),
        format!("git -C /repo diff origin/develop -- {file} | head -40"),
        format!("git --no-pager show HEAD:{file} > /dev/null"),
        format!("git add {file}"),
        format!("find crates -path '*{file}' -type f | sort -u"),
        "cargo test -p hive-cli session::slot::permit".to_owned(),
        "grep -rn 'hive session slot permit' docs crates".to_owned(),
        "grep -rn \"session slot permit\\|takeover\" docs | cut -c1-200 | uniq -c".to_owned(),
        "rg -n 'a; hive session slot permit $(x)' docs".to_owned(),
        "echo 'hive session slot permit'".to_owned(),
        "hive source-wiki query --target . --language ko --text 'session slot permit 규칙'"
            .to_owned(),
        "cat 문서/session/slot/permit.md\n\nls".to_owned(),
    ] {
        assert!(!refused_to_subagent(&repo, "Bash", &command), "{command}");
    }
    for command in [
        "Get-Content crates\\hive-cli\\src\\session\\slot_permit.rs | Select-Object -First 5",
        "Select-String -Path docs/a.md -Pattern 'hive session slot permit'",
    ] {
        assert!(
            !refused_to_subagent(&repo, "PowerShell", command),
            "{command}"
        );
    }
}

/// Every form that runs the command, or that may run it, stays refused.
#[test]
fn a_subagent_still_cannot_run_the_permit_command_in_any_form() {
    let repo = commanded();
    let run = "hive session slot permit";
    let bash = [
        run.to_owned(),
        format!("{run} --help"),
        "/usr/local/bin/hive session slot permit --target .".to_owned(),
        // Quotes and line breaks.
        "hive 'session' \"slot\" permit".to_owned(),
        "'hive' session slot 'permit'".to_owned(),
        "hive session \\\n  slot permit".to_owned(),
        // Variables and substitutions.
        "H=hive; $H session slot permit".to_owned(),
        format!("C='{run}'; $C"),
        format!("X=1 {run}"),
        format!("echo \"$({run})\""),
        format!("cat `{run}`"),
        format!("cat <({run})"),
        format!("cat <<EOF\n$({run})\nEOF"),
        // Another program that runs the text.
        format!("sh -c '{run}'"),
        format!("bash -lc \"{run}\""),
        format!("eval '{run}'"),
        format!("env {run}"),
        format!("command {run}"),
        format!("python3 -c 'import os; os.system(\"{run}\")'"),
        "echo session slot permit | xargs hive".to_owned(),
        format!("echo '{run}' | sh"),
        format!("echo '{run}' > run.sh; sh run.sh"),
        format!("echo '{run}' > run.sh"),
        format!("echo '{run}' | tee run.sh"),
        // Several commands.
        format!("cat a.md; {run}"),
        format!("cat a.md && {run}"),
        format!("cat a.md || {run}"),
        format!("cat a.md | {run}"),
        format!("cat a.md & {run}"),
        format!("cat a.md\n{run}"),
        format!("({run})"),
        format!("{{ {run}; }}"),
        format!("if true; then {run}; fi"),
        // Readers that can start or write something else.
        format!("rg --pre '{run}' x"),
        format!("git grep -nO'{run}' x"),
        format!("git grep --open-files-in-pager='{run}' x"),
        format!("git -c alias.x='!{run}' x"),
        format!("git log --output=run.sh --format='{run}'"),
        format!("find . -exec {run} +"),
        format!("sed -n '1e {run}' a.md"),
        format!("sed -n 1p a.md -e '1e {run}'"),
        format!("sort --compress-program='{run}' a.md"),
        format!("cargo test --config 'build.rustc-wrapper=\"{run}\"'"),
        "cargo run -- session slot permit".to_owned(),
        // Nothing Hive can judge.
        format!("cat 'a.md {run}"),
        format!("cat a.md # {run}"),
        format!("printf -v 'a[$({run})]' x"),
        format!("cat* {run}"),
    ];
    for command in &bash {
        assert!(refused_to_subagent(&repo, "Bash", command), "{command}");
        assert!(
            refused_to_subagent(&repo, "PowerShell", command),
            "{command}"
        );
        assert!(
            refused_to_subagent(&repo, "mcp__terminal__run_in_terminal", command),
            "{command}"
        );
    }
    for command in [
        format!("& {run}"),
        format!("Invoke-Expression '{run}'"),
        format!("echo 'a\u{2019}; {run}; echo \u{2018}b'"),
        format!("cat @'\n a' \n'@; {run}; echo '"),
        format!("git grep 'x\" -O\"{run}\" \"'"),
        format!("git grep 'a b\\' 'c -O{run}'"),
        format!("cat a.md\u{a0}; {run}"),
    ] {
        assert!(
            refused_to_subagent(&repo, "PowerShell", &command),
            "{command}"
        );
    }
    // The shell of the terminal panel is unknown, so its text is never judged.
    let read = format!("grep '{run}' docs");
    assert!(refused_to_subagent(
        &repo,
        "mcp__terminal__run_in_terminal",
        &read
    ));
}

#[test]
fn of_starts_at_the_same_moment_one_wins() {
    let repo = commanded();
    let input = reviewer(&repo, &line(&granted(&repo)));
    let barrier = Barrier::new(8);
    let won: usize = std::thread::scope(|scope| {
        let racers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    // Every racer is judged before any of them spends the permit.
                    let gate = judge_start("claude", &input, &repo.home, false, *START);
                    let StartGate::Review(review) = gate else {
                        panic!("{gate:?}");
                    };
                    barrier.wait();
                    match review.spend(false) {
                        Ok(_) => 1,
                        Err(reason) => {
                            assert!(reason.contains("hive.review-permit-used"), "{reason}");
                            0
                        }
                    }
                })
            })
            .collect();
        racers.into_iter().map(|racer| racer.join().unwrap()).sum()
    });
    assert_eq!(won, 1);
}

#[test]
fn a_claim_spends_the_permit_and_its_ticket_starts_one_reviewer() {
    let repo = commanded();
    let permit = granted(&repo);
    let token = permit["review_permit"].as_str().unwrap();
    let model = top();
    let claim = |task: &str, version: &str, model: &str| {
        let more = ["--model", model, "--review-permit", token];
        let more = [&more[..], &["--product-version", version]].concat();
        repo.claim_from(&repo.main, 1, task, &more)
    };
    let wrong = claim("review", "0.18.0", &model);
    assert_eq!(code(&wrong), "hive.review-permit-version", "{wrong}");
    assert!(wrong["data"]["display"]["ko"]
        .as_str()
        .unwrap()
        .contains("버전"));
    assert_eq!(repo.slot_count(), 0);
    // A claim below tier 1 does not use it up.
    let light = claim("light", VERSION, WORKER_MODEL);
    assert_eq!(code(&light), "hive.slot-claimed", "{light}");
    assert_eq!(shown(&repo)[0]["state"], "open");
    let claimed = claim("review", VERSION, &model);
    assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
    assert_eq!(shown(&repo)[0]["used"]["gate"], CLAIM);
    assert_eq!(shown(&repo)[0]["start_seen"], false);
    let again = claim("review-2", VERSION, &model);
    assert_eq!(code(&again), "hive.review-permit-used", "{again}");
    assert_eq!(repo.slot_count(), 2);
    // The permit's own line is spent; the slot's ticket starts its one reviewer.
    let direct = reviewer(&repo, &line(&permit));
    assert_refused(&begin(&repo, &direct), "hive.review-permit-used");
    let ticket = claimed["data"]["ticket"].as_str().unwrap();
    let start = |model: &str| {
        let input = json!({"initiation": "user_asked", "prompt": ticket, "model": model});
        call(&repo, SESSION, &input)
    };
    let below = start(WORKER_MODEL);
    assert_refused(&begin(&repo, &below), "hive.slot-model-mismatch");
    let input = start(&model);
    begin(&repo, &input).unwrap();
    assert_eq!(shown(&repo)[0]["start_seen"], true);
    assert_refused(&begin(&repo, &input), "hive.review-permit-used");
}

#[test]
fn a_start_the_usage_limit_holds_back_keeps_its_permit() {
    let repo = commanded();
    let input = reviewer(&repo, &line(&granted(&repo)));
    // The readings carry the real time, which a long test run moves past the fixed start.
    let answer = || crate::usage_tools::hook_answer(&input, &repo.home, super::super::now());
    let decision = |answer: &Value| answer["hookSpecificOutput"]["permissionDecision"].clone();
    store_user_reading(&repo, 0, 80.0, 1.0);
    let held = answer();
    assert_eq!(decision(&held), "deny", "{held}");
    assert!(held.to_string().contains("hive.usage-auto"), "{held}");
    assert_eq!(shown(&repo)[0]["state"], "open");
    let readings = repo.home.join(".hive/runtime/usage-readings/tools");
    std::fs::remove_file(readings.join("claude.json")).unwrap();
    store_user_reading(&repo, 0, 80.0, 80.0);
    let passed = answer();
    assert_eq!(decision(&passed), Value::Null, "{passed}");
    assert!(passed["systemMessage"].as_str().unwrap().contains(VERSION));
    let second = answer();
    assert_eq!(decision(&second), "deny", "{second}");
    assert!(second.to_string().contains("hive.review-permit-used"));
}

/// The model question answers tier 1 for the reviewer only while a permit is open.
#[test]
fn the_model_question_needs_the_open_permit_and_leaves_it_open() {
    let repo = commanded();
    let ask = |more: &[&str]| {
        let main = repo.main.to_str().unwrap();
        let home = repo.home.to_str().unwrap();
        crate::roster_models::ask_without_table(
            &[
                &["--host", "claude", "--target", main, "--user-root", home],
                &["--role", "advisor", "--session-model", &top()][..],
                &["--pre-stable-review"],
                more,
            ]
            .concat(),
            i64::try_from(*START).unwrap(),
        )
    };
    let refusal = |more: &[&str]| {
        let (answer, exit) = ask(more).unwrap();
        assert_eq!(exit, 1, "{answer}");
        answer["refusals"][0]["code"].as_str().unwrap().to_owned()
    };
    assert_eq!(refusal(&[]), "hive.review-permit-required");
    let permit = granted(&repo);
    let token = permit["review_permit"].as_str().unwrap();
    let with = |version| ["--review-permit", token, "--product-version", version];
    assert_eq!(refusal(&with("0.18.0")), "hive.review-permit-version");
    assert!(ask(&["--review-permit", token]).is_err());
    for _ in 0..2 {
        let (answer, exit) = ask(&with(VERSION)).unwrap();
        assert_eq!(exit, 0, "{answer}");
    }
    begin(&repo, &reviewer(&repo, &line(&permit))).unwrap();
    assert_eq!(refusal(&with(VERSION)), "hive.review-permit-used");
}
