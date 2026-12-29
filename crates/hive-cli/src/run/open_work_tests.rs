use super::*;

const NOW: u64 = 1_800_000_000;

fn items(plan: &str) -> Items {
    let mut items = Items::default();
    items.read(plan);
    items
}

/// Pull request 7 is open, 8 is merged, GitHub does not answer about 9; only tag `v1` exists.
fn world(outside: &Outside) -> Result<bool, String> {
    match outside {
        Outside::PullRequest(9) => Err("gh did not answer".to_owned()),
        Outside::PullRequest(number) => Ok(*number == 7),
        Outside::Tag(tag) => Ok(tag != "v1"),
    }
}

fn work(plan: &str, record: &str) -> Work {
    compute(&items(plan), record, NOW, &world)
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
    let record = "\
- question finish: which way to finish A-2
- A-2: waits question:finish
- A-3: after A-2 is merged, both touch the same file
";
    let night = work(PLAN, record);
    assert_eq!(night.ready, ["A-3", "Write the guide: part one"]);
    assert_eq!(night.waiting[Hold::Question as usize], ["A-2"]);
    assert_eq!(night.plan, (1, 4));
    assert_eq!(result(&night).exit_code, 5);
    // The answer arrived and its line is gone: the item is ready without another edit.
    let answered = work(PLAN, "- A-2: waits question:finish\n");
    assert!(answered.ready.contains(&"A-2".to_owned()));
}

#[test]
fn every_kind_of_condition_holds_while_it_is_true_and_no_longer() {
    let soon = "2027-01-15T09:00:00Z";
    assert_eq!(parse_utc(soon), Some(NOW + 3600));
    for (condition, hold) in [
        ("B", Some(Hold::Item)),
        ("Z-1", None),
        ("DONE", None),
        ("pr:7", Some(Hold::PullRequest)),
        ("pr:8", None),
        ("pr:seven", None),
        ("tag:v2", Some(Hold::Tag)),
        ("tag:v1", None),
        ("tag:--upload-pack=x", None),
        ("question:q", Some(Hold::Question)),
        ("question:other", None),
        ("until:2027-01-15T09:00:00Z", Some(Hold::Time)),
        ("until:2027-01-15T07:00:00Z", None),
        // Hive cannot see the job, so nobody may wait for it all night.
        ("until:2027-01-15T12:00:00Z", None),
        ("a worker finishes", None),
    ] {
        let found = work(
            "- [ ] [A] a\n- [ ] [B] b\n- [x] [DONE] c\n",
            &format!("- question q: which one\n- A: waits {condition} | a note, with a comma\n"),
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
    // Another condition that still holds is reason enough.
    let held = work("- [ ] [A] a\n", "- A: waits pr:9, tag:v2\n");
    assert_eq!(result(&held).exit_code, 0);
}

#[test]
fn work_that_no_plan_names_counts_and_finished_work_does_not() {
    let found = work(
        "- [x] [A] a\n",
        "# Record\n\n- stop A: \"stop and ask: if it leaks\"\n- A: waits pr:7\n- check the odd copy: later\n",
    );
    assert_eq!(found.ready, ["check the odd copy"]);
    assert!(found.waiting.iter().all(Vec::is_empty));
}

#[test]
fn the_command_reads_a_plan_folder_and_its_record() {
    let folder = tempfile::tempdir().expect("folder");
    let plans = folder.path().join("plans");
    fs::create_dir(&plans).expect("plans");
    fs::write(plans.join("one.md"), "- [ ] [A] a\n").expect("plan");
    fs::write(plans.join("notes.txt"), "- [ ] [B] b\n").expect("other file");
    let record = folder.path().join("record.md");
    fs::write(&record, "- question q: which\n- A: waits question:q\n").expect("record");
    let arguments = |record: &Path| {
        [
            "--plan",
            plans.to_str().unwrap(),
            "--record",
            record.to_str().unwrap(),
        ]
        .map(str::to_owned)
    };
    assert_eq!(check(&arguments(&record)).expect("check").exit_code, 0);
    fs::write(plans.join("two.md"), "- [ ] [C] c\n").expect("new item");
    let answer = check(&arguments(&record)).expect("check");
    assert_eq!(answer.exit_code, 5);
    assert_eq!(answer.message.lines().count(), 1);
    assert!(answer.message.ends_with(": C"), "{}", answer.message);
    assert_eq!(answer.data.expect("data")["ready"], json!(["C"]));
    assert!(check(&arguments(&folder.path().join("none.md"))).is_err());
}
