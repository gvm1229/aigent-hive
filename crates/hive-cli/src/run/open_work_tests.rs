use super::*;

/// 2027-01-15T08:00:00Z.
const NOW: u64 = 1_800_000_000;
const ASKED: &str = "since 2027-01-15T01:00:00Z";

fn items(plan: &str) -> Items {
    let mut items = Items::default();
    items.read(plan).expect("plan");
    items
}

/// Pull request 7 is open, 8 is merged, GitHub does not answer about 9; only tag `v1` exists, and
/// only task `T-1` holds a worker slot.
fn world(outside: &Outside) -> Result<bool, String> {
    match outside {
        Outside::PullRequest(9) => Err("gh did not answer".to_owned()),
        Outside::PullRequest(number) => Ok(*number == 7),
        Outside::Tag(tag) => Ok(tag != "v1"),
        Outside::Worker(task) => Ok(task == "T-1"),
    }
}

fn work(plan: &str, record: &str) -> Work {
    compute(&items(plan), record, NOW, &world)
}

fn exit(work: &Work) -> u8 {
    result(work).exit_code
}

const PLAN: &str = "\
- [x] [A-1] done
- [ ] [A-2] waits for an answer
  - state: open
- [ ] [A-3] fix a suspected defect
```
- [ ] [A-9] an example
```
* [ ] Write the guide: part one
";

/// The night of OV170-466. One question holds one item. The suspected defect was put off in words,
/// the guide in no record at all: both are ready, however good the words sound.
#[test]
fn one_open_question_holds_only_its_own_item() {
    let record = format!(
        "- question finish {ASKED}: which way to finish A-2\n- A-2: waits question:finish\n- A-3: after A-2 is merged, both touch the same file\n"
    );
    let night = work(PLAN, &record);
    assert_eq!(night.ready, ["A-3", "Write the guide: part one"]);
    assert_eq!(night.waiting[Hold::Question as usize], ["A-2"]);
    assert_eq!(night.plan, (1, 4));
    assert_eq!(exit(&night), 5);
    // Every answer shows the question, its age and its words, so an answered one stands out.
    assert_eq!(night.questions[0], ["finish (7h: which way to finish A-2)"]);
    // The answer arrived and its line is gone: the item is ready without another edit.
    let answered = work(PLAN, "- A-2: waits question:finish\n");
    assert!(answered.ready.contains(&"A-2".to_owned()));
}

#[test]
fn every_kind_of_condition_holds_while_it_is_true_and_no_longer() {
    for (condition, hold) in [
        ("B", Some(Hold::Item)),
        ("Z-1", None),
        ("DONE", None),
        ("TWICE", None),
        ("pr:7", Some(Hold::PullRequest)),
        ("pr:8", None),
        ("pr:seven", None),
        ("tag:v2", Some(Hold::Tag)),
        ("tag:v1", None),
        ("tag:--upload-pack=x", None),
        ("worker:T-1", Some(Hold::Worker)),
        ("worker:T-2", None),
        ("worker:", None),
        ("question:q", Some(Hold::Question)),
        ("question:other", None),
        ("until:2027-01-15T09:00:00Z", Some(Hold::Time)),
        ("until:2027-01-15T07:00:00Z", None),
        // Hive cannot see the job, so nobody may wait for it all night.
        ("until:2027-01-15T12:00:00Z", None),
        ("a worker finishes", None),
    ] {
        let found = work(
            "- [ ] [A] a\n- [ ] [B] b\n- [x] [DONE] c\n- [ ] [TWICE] d\n- [ ] [TWICE] e\n",
            &format!(
                "- question q {ASKED}: which one\n- A: waits {condition} | a note, with a comma\n"
            ),
        );
        let place = found
            .waiting
            .iter()
            .position(|ids| ids.contains(&"A".to_owned()));
        assert_eq!(place, hold.map(|hold| hold as usize), "{condition}");
        assert_eq!(
            found.ready.contains(&"A".to_owned()),
            hold.is_none(),
            "{condition}"
        );
        assert_eq!(found.over.contains_key("A"), hold.is_none(), "{condition}");
    }
}

/// `until:` is for a job Hive cannot see. Renewed again and again it would put work off for ever.
#[test]
fn a_time_can_be_extended_once_and_it_shows() {
    let waits = |times: &str| work("- [ ] [A] a\n", &format!("- A: waits {times}\n"));
    let first = waits("until:2027-01-15T09:00:00Z");
    assert_eq!((exit(&first), first.extended.len()), (0, 0));
    let second = waits("until:2027-01-15T07:00:00Z, until:2027-01-15T09:00:00Z");
    assert_eq!((exit(&second), second.extended), (0, vec!["A".to_owned()]));
    let third =
        waits("until:2027-01-15T05:00:00Z, until:2027-01-15T07:00:00Z, until:2027-01-15T09:00:00Z");
    assert_eq!(third.ready, ["A"]);
}

#[test]
fn an_item_starts_only_when_its_last_condition_is_over() {
    let plan = "- [ ] [A] a\n- [ ] [B] b\n";
    let waits =
        |conditions: &str| work(plan, &format!("- A: waits {conditions}\n- B: waits pr:7\n"));
    assert_eq!(waits("pr:8, tag:v2").ready, [""; 0]);
    assert_eq!(waits("pr:8, tag:v1").ready, ["A"]);
}

#[test]
fn items_that_wait_for_each_other_are_ready() {
    let plan = "- [ ] [A] a\n- [ ] [B] b\n- [ ] [C] c\n- [ ] [D] d\n";
    let circle = work(
        plan,
        "- A: waits B\n- B: waits C\n- C: waits A\n- D: waits A\n",
    );
    assert_eq!(circle.ready, ["A", "B", "C"]);
    assert_eq!(circle.waiting[Hold::Item as usize], ["D"]);
}

#[test]
fn a_condition_nobody_could_check_is_no_zero() {
    let unknown = work("- [ ] [A] a\n", "- A: waits pr:9\n");
    assert_eq!(unknown.ready, [""; 0]);
    let answer = result(&unknown);
    assert_eq!(
        (answer.exit_code, answer.status),
        (5, "verification-failed")
    );
    assert!(
        answer.message.contains("A (pr:9: gh did not answer)"),
        "{}",
        answer.message
    );
    // Another condition that still holds is reason enough, but the failure shows.
    let held = result(&work("- [ ] [A] a\n", "- A: waits pr:9, tag:v2\n"));
    assert_eq!(held.exit_code, 0);
    assert!(
        held.message.contains("A (pr:9: gh did not answer)"),
        "{}",
        held.message
    );
}

/// The user said when to stop and ask. A found problem then holds this one item until the question
/// is written down, and until the user settles it; "do not ask me now" is no line here.
#[test]
fn a_met_stop_condition_wants_a_question_and_holds_only_its_item() {
    let plan = "- [ ] [A] a\n- [ ] [B] b\n";
    let stop = "- stop A: \"if a leak turns up again, stop and ask\" 2026-12-28\n- B: waits pr:7\n";
    let quiet = work(plan, stop);
    assert_eq!(
        (quiet.ask.len(), quiet.ready.as_slice()),
        (0, ["A".to_owned()].as_slice())
    );
    // After a summary the agent may have forgotten the words, so every answer repeats them.
    assert!(quiet.stops[0].contains("if a leak turns up again"));

    let found = format!("{stop}- problem A: the review found a leak\n");
    // Another condition does not replace the question.
    for waits in ["", "- A: waits pr:7\n", "- A: waits question:leak\n"] {
        let met = work(plan, &format!("{found}{waits}"));
        assert_eq!(
            (met.ask.as_slice(), met.ready.len()),
            (["A".to_owned()].as_slice(), 0)
        );
        assert_eq!(exit(&met), 5, "{waits}");
    }
    let asked =
        format!("{found}- question leak {ASKED}: fix it or not\n- A: waits question:leak\n");
    assert_eq!(exit(&work(plan, &asked)), 0);
    // The answer: the item is ready again, and the next problem stops it again.
    let settled = format!("{found}- settled A: \"fix it\"\n");
    assert_eq!(work(plan, &settled).answers, ["A \"fix it\""]);
    assert_eq!(work(plan, &settled).ready, ["A"]);
    assert_eq!(
        work(plan, &format!("{settled}- problem A: again\n")).ask,
        ["A"]
    );
}

#[test]
fn a_rule_for_every_item_counts_the_problems_of_each() {
    let plan = "- [ ] [A] a\n- [ ] [B] b\n";
    let once = "- stop *: after 2 problems: \"ask again instead of a bigger design\"\n- problem A: high\n- problem B: high\n";
    let first = work(plan, once);
    assert_eq!(first.ready, ["A", "B"]);
    assert_eq!(first.stops.len(), 1);
    let twice = work(plan, &format!("{once}- problem A: high\n"));
    assert_eq!(
        (twice.ask, twice.ready),
        (vec!["A".to_owned()], vec!["B".to_owned()])
    );
}

#[test]
fn a_question_waits_for_the_check_it_rests_on() {
    let record = format!("- question now {ASKED}: a or b | a note\n- question later {ASKED}: c or d | waits pr:7\n- question over {ASKED}: e or f | waits pr:8\n");
    let found = work("", &record);
    assert_eq!(found.questions[0].len(), 2);
    assert_eq!(found.questions[1], ["later (7h: c or d)"]);
}

/// What the record says in another way than this command reads must not vanish.
#[test]
fn a_record_line_nobody_understands_is_named() {
    let plan = "- [ ] [A] a\n- [x] [B] b\n";
    for line in [
        "- check the odd copy",
        "- check the odd copy:",
        "1. check the odd copy",
        "- stop the odd copying: later",
        "- stop A: after many problems: \"ask\"",
        "- question the default value: later",
        "- question q: no time",
        "- question q since today: which",
        "- problem Z: names nothing",
        "- settled Z: \"names nothing\"",
        "- settled A: I decided to go on",
        "- settled A: \"\"",
        // A misspelt or finished item would lose the user's words without a sign.
        "- stop [A]: \"ask on a leak\"",
        "- stop AA: \"ask on a leak\"",
        "- stop B: \"ask on a leak\"",
        "- stop A: \"a quote that goes on",
        "- B: a leak remains",
    ] {
        let found = work(plan, &format!("- A: waits pr:7\n{line}\n"));
        assert_eq!(found.unread.len(), 1, "{line}: {found:?}");
        assert_eq!(exit(&found), 5, "{line}");
    }
    let put_off = work(
        plan,
        "# Record\n\nText.\n- A: waits pr:7\n- check the odd copy: later\n",
    );
    assert_eq!(
        (put_off.ready, put_off.unread.len()),
        (vec!["check the odd copy".to_owned()], 0)
    );
}

#[test]
fn every_shape_of_an_open_box_counts() {
    let shapes = "1. [ ] one\n2) [ ] two\n> - [ ] three\n- [ ]\tfour\n- [~] five\n- [-] six\n  + [ ] seven\n```echo hi```\n- [ ] eight\n````\n```\n- [ ] an example\n````\n- [ ] nine\n- [X] done\n- [1](link) no box\n- [a] no box\n";
    assert_eq!(items(shapes).counts(), (1, 10));
    assert!(Items::default().read("```\n- [ ] hidden\n").is_err());
}

#[test]
fn two_items_with_one_id_are_both_open() {
    let found = work("- [ ] [A] a\n- [ ] [A] b\n", "- A: waits pr:7\n");
    assert_eq!(
        (found.ready, found.plan),
        (vec!["A (2x, each needs its own id)".to_owned()], (0, 2))
    );
}

#[test]
fn progress_is_never_rounded_up_to_the_end() {
    let plan = format!("{}- [ ] [LAST] x\n", "- [x] y\n".repeat(200));
    assert!(result(&work(&plan, "- LAST: waits pr:7\n"))
        .message
        .contains("99% (200/201)"));
}

#[test]
fn open_pull_requests_must_be_named_in_the_record() {
    let record = "- A: waits pr:12, tag:v2\n- B: is in pr:7 since today\n";
    assert_eq!(
        unnamed_pull_requests(record, &[1, 7, 12, 120]),
        ["pr:1", "pr:120"]
    );
}

fn git(folder: &Path, arguments: &[&str]) {
    let done = crate::user_install::git_command()
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(arguments)
        .current_dir(folder)
        .output()
        .expect("git");
    assert!(done.status.success(), "{arguments:?}");
}

#[test]
fn a_worktree_with_commits_only_here_must_be_named() {
    let folder = tempfile::tempdir().expect("folder");
    let main = folder.path().join("main");
    fs::create_dir(&main).expect("main");
    git(&main, &["init", "-q"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(&main, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&main, &["worktree", "add", "-q", "../pushed"]);
    git(&main, &["worktree", "add", "-q", "../here"]);
    git(
        &folder.path().join("here"),
        &["commit", "-q", "--allow-empty", "-m", "two"],
    );
    assert_eq!(
        World::new(&main, Duration::from_secs(60)).unpushed_worktrees(),
        ["here"]
    );
}

#[test]
fn a_worker_condition_reads_the_slot_record_of_the_main_checkout() {
    let folder = tempfile::tempdir().expect("folder");
    let main = folder.path().join("main");
    let slot = main.join(".hive/runtime/orchestrator/slots/slot-1");
    fs::create_dir_all(main.join("docs")).expect("docs");
    git(&main, &["init", "-q"]);
    let holds = |task: &str| {
        World::new(&main.join("docs"), Duration::from_secs(60))
            .holds(&Outside::Worker(task.to_owned()))
    };
    assert_eq!(holds("T-1"), Ok(false));
    fs::create_dir_all(&slot).expect("slot");
    fs::write(slot.join("task.json"), r#"{"task_id": "T-1"}"#).expect("task");
    assert_eq!((holds("T-1"), holds("T-2")), (Ok(true), Ok(false)));
    fs::write(slot.join("task.json"), "{").expect("damage");
    assert!(holds("T-1").is_err());
}

#[test]
fn the_command_reads_a_plan_folder_and_its_record() {
    let folder = tempfile::tempdir().expect("folder");
    let plans = folder.path().join("plans");
    fs::create_dir(&plans).expect("plans");
    let record = folder.path().join("record.md");
    let run = || {
        check(
            &[
                "--plan",
                plans.to_str().unwrap(),
                "--record",
                record.to_str().unwrap(),
            ]
            .map(str::to_owned),
        )
    };
    fs::write(plans.join("notes.txt"), "- [ ] [B] b\n").expect("other file");
    fs::write(plans.join("one.md"), "A table, no boxes.\n").expect("plan");
    assert!(run().is_err());
    fs::write(plans.join("one.md"), "\u{feff}- [ ] [A] a\n").expect("plan");
    let answer = run().expect("no record yet");
    assert_eq!(answer.data.expect("data")["ready"], json!(["A"]));
    // The command reads the real clock, so this question is only asked for its presence.
    fs::write(
        &record,
        format!("- question q {ASKED}: which\n- A: waits question:q\n"),
    )
    .expect("record");
    assert_eq!(run().expect("check").exit_code, 0);
    fs::write(plans.join("two.md"), "- [ ] [C] c\n").expect("new item");
    let answer = run().expect("check");
    assert_eq!((answer.exit_code, answer.message.lines().count()), (5, 1));
    assert!(answer.message.contains(": C."), "{}", answer.message);
}
