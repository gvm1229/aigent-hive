use super::*;

fn items(plan: &str) -> Items {
    let mut items = Items::default();
    items.read(plan);
    items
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

/// The night of OV170-466: one question waits, the suspected defect was put off "after A-2".
#[test]
fn an_item_nobody_sorted_is_named_while_a_question_waits() {
    let sorted = sort(&items(PLAN), "- A-2: user which way to finish\n");
    assert_eq!(sorted.missing, ["A-3", "Write the guide: part one"]);
    assert_eq!(sorted.counts, [0, 0, 0, 1, 0]);
}

#[test]
fn a_ready_item_fails_and_a_full_record_passes() {
    let record = "\
- A-2: user which way to finish
- A-3: ready
- Write the guide: part one: running PR 7
";
    assert_eq!(sort(&items(PLAN), record).ready, ["A-3"]);
    let record = record.replace("ready", "needs A-2 its answer picks the code to fix");
    let sorted = sort(&items(PLAN), &record);
    assert_eq!(sorted.problems(), 0, "{sorted:?}");
    assert_eq!(sorted.counts, [0, 1, 1, 1, 0]);
}

#[test]
fn a_reason_that_no_longer_holds_is_outdated() {
    let sort_third = |third: &str| {
        let record = format!(
            "- A-1: ready\n- A-2: outside the release\n- Write the guide: part one: needs A-3 text\n- A-3: {third}\n"
        );
        sort(&items(PLAN), &record)
    };
    // A finished item, an unknown one, and two items that wait for each other.
    for third in [
        "needs A-1 its code",
        "needs A-20 its code",
        "needs Write the guide: part one",
    ] {
        let sorted = sort_third(third);
        assert!(sorted.outdated.contains(&"A-3".to_owned()), "{third}");
    }
    assert_eq!(sort_third("needs A-2, its code").problems(), 0);
}

#[test]
fn every_wait_needs_a_reason_and_one_line() {
    let sorted = sort(
        &items("- [ ] [A] a\n- [ ] [B] b\n"),
        "- A: outside\n- B: running CI\n- B: running CI\n- put-off check: ready\n",
    );
    assert_eq!(sorted.unclear, ["B", "A"]);
    // Work that no plan names counts too.
    assert_eq!(sorted.ready, ["put-off check"]);
}

#[test]
fn an_old_record_never_passes() {
    let sorted = Sorted::default();
    assert_eq!(result(&sorted, false).exit_code, 0);
    let old = result(&sorted, true);
    assert_eq!((old.exit_code, old.status), (5, "verification-failed"));
    assert!(old.next_action.is_some());
}

#[test]
fn the_command_reads_a_plan_folder_and_its_record() {
    let folder = tempfile::tempdir().expect("folder");
    let plans = folder.path().join("plans");
    fs::create_dir(&plans).expect("plans");
    fs::write(plans.join("one.md"), "- [ ] [A] a\n").expect("plan");
    fs::write(plans.join("notes.txt"), "- [ ] [B] b\n").expect("other file");
    let record = folder.path().join("record.md");
    fs::write(&record, "- A: outside the store review\n").expect("record");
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
    assert_eq!(answer.data.expect("data")["missing"], json!(["C"]));
    assert!(check(&arguments(&folder.path().join("none.md"))).is_err());
}
