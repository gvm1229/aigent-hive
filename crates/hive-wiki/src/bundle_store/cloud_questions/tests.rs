use super::super::cloud_apply::tests::{claim, claim_path, page_portable, Cloud, Computer};
use super::super::SUPPRESSION_RELATIVE;
use super::*;
use crate::cloud_sync::{CloudConflict, CloudConflictKind, CloudPolicy};
use crate::rag::{claim_digest, plan_remember, ClaimLifetime};
use std::fs;

/// Compare, remember what arrived and return the open questions, as the command does.
fn sync(computer: &mut Computer, cloud: &mut Cloud, arrived: &mut BTreeSet<String>) {
    let outcome = computer.sync(cloud);
    arrived.extend(outcome.written);
    *arrived = cloud_shared_keys(computer.root.path(), arrived).expect("shared keys");
}

fn ask(computer: &Computer, arrived: &BTreeSet<String>) -> Vec<CloudQuestion> {
    cloud_questions(computer.root.path(), &computer.state, arrived).expect("questions")
}

fn answer(computer: &mut Computer, cloud: &mut Cloud, question: &CloudQuestion, by: CloudAnswer) {
    let decisions = cloud_decisions(question, by);
    if decisions.is_empty() {
        settle_same_topic(computer.root.path(), question, by, &Default::default())
            .expect("settled");
        computer.sync(cloud);
    } else {
        computer.sync_with(cloud, &decisions, CloudPolicy::default());
    }
}

/// Two facts under one key, as two computers record them on their own.
fn facts() -> (CanonicalClaim, CanonicalClaim) {
    let first = claim("user-root", 'a', "Use tabs.");
    let mut second = claim("user-root", 'b', "Use spaces.");
    second.claim_key.clone_from(&first.claim_key);
    second.digest = claim_digest(&second);
    (first, second)
}

fn current(computer: &Computer) -> Vec<(String, String)> {
    let mut facts = load_claims(computer.root.path())
        .expect("claims")
        .iter()
        .filter(|claim| is_current(claim))
        .map(|claim| (claim.claim_key.clone(), claim.normalized_fact.clone()))
        .collect::<Vec<_>>();
    facts.sort();
    facts
}

#[test]
fn different_facts_under_one_key_become_one_question_with_three_answers() {
    let key = "tests.cloud-a".to_owned();
    for (by, expected) in [
        (CloudAnswer::ThisComputer, vec!["Use spaces."]),
        (CloudAnswer::Cloud, vec!["Use tabs."]),
        (CloudAnswer::Both, vec!["Use tabs.", "Use spaces."]),
    ] {
        let mut cloud = Cloud::default();
        let (mut first, mut second) = (Computer::new(), Computer::new());
        let (mut first_new, mut second_new) = (BTreeSet::new(), BTreeSet::new());
        let (tabs, spaces) = facts();
        first.write_claim(&tabs);
        second.write_claim(&spaces);
        sync(&mut first, &mut cloud, &mut first_new);
        sync(&mut second, &mut cloud, &mut second_new);
        let questions = ask(&second, &second_new);
        assert_eq!(questions.len(), 1);
        let question = &questions[0];
        assert_eq!(question.kind, CloudQuestionKind::SameTopic);
        assert_eq!(question.here.text.as_deref(), Some("Use spaces."));
        assert_eq!(question.cloud.text.as_deref(), Some("Use tabs."));

        answer(&mut second, &mut cloud, question, by);
        assert_eq!(ask(&second, &second_new), []);
        let mut wanted = expected
            .iter()
            .zip([key.clone(), format!("{key}-2")])
            .map(|(fact, key)| (key, (*fact).to_owned()))
            .collect::<Vec<_>>();
        wanted.sort();
        assert_eq!(current(&second), wanted);

        // The other computer gets the result and has nothing left to ask.
        sync(&mut first, &mut cloud, &mut first_new);
        assert_eq!(ask(&first, &first_new), []);
        assert_eq!(first.files(), second.files());
    }
}

#[test]
fn the_same_answer_on_two_computers_ends_without_a_second_question() {
    for by_second in [CloudAnswer::Cloud, CloudAnswer::Both] {
        let by_first = match by_second {
            CloudAnswer::Cloud => CloudAnswer::ThisComputer,
            other => other,
        };
        let mut cloud = Cloud::default();
        let (mut first, mut second) = (Computer::new(), Computer::new());
        let (mut first_new, mut second_new) = (BTreeSet::new(), BTreeSet::new());
        let (tabs, spaces) = facts();
        first.write_claim(&tabs);
        second.write_claim(&spaces);
        // More writes on one side, so the revisions of the two computers differ.
        second.rebuild();
        sync(&mut first, &mut cloud, &mut first_new);
        sync(&mut second, &mut cloud, &mut second_new);
        sync(&mut first, &mut cloud, &mut first_new);
        let (mine, theirs) = (ask(&first, &first_new), ask(&second, &second_new));
        assert_eq!((mine.len(), theirs.len()), (1, 1));
        settle_same_topic(first.root.path(), &mine[0], by_first, &Default::default())
            .expect("first");
        settle_same_topic(
            second.root.path(),
            &theirs[0],
            by_second,
            &Default::default(),
        )
        .expect("second");
        for _ in 0..2 {
            sync(&mut first, &mut cloud, &mut first_new);
            sync(&mut second, &mut cloud, &mut second_new);
        }
        assert!(
            first.state.conflicts.is_empty(),
            "{:?}",
            first.state.conflicts
        );
        assert!(second.state.conflicts.is_empty());
        assert_eq!(ask(&first, &first_new), []);
        assert_eq!(ask(&second, &second_new), []);
        assert_eq!(first.files(), second.files());
    }
}

#[test]
fn a_shared_older_fact_replaced_on_both_sides_asks_only_about_the_new_ones() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let (mut first_new, mut second_new) = (BTreeSet::new(), BTreeSet::new());
    let old = claim("user-root", 'a', "Use tabs.");
    first.write_claim(&old);
    sync(&mut first, &mut cloud, &mut first_new);
    sync(&mut second, &mut cloud, &mut second_new);
    for (computer, fact) in [(&first, "Use two spaces."), (&second, "Use four spaces.")] {
        let store = RagStore::open(computer.root.path()).expect("store");
        let claims = load_claims(computer.root.path()).expect("claims");
        let mut request = request_from(&old);
        request.normalized_fact = fact.to_owned();
        request.supersedes = vec![old.claim_id.clone()];
        let plan = plan_remember(&claims, &request, 7).expect("plan");
        store.apply_remember_plans(&[plan]).expect("replace");
    }
    sync(&mut first, &mut cloud, &mut first_new);
    sync(&mut second, &mut cloud, &mut second_new);
    assert!(second.state.conflicts.is_empty(), "the old fact is settled");
    let questions = ask(&second, &second_new);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].here.text.as_deref(), Some("Use four spaces."));
    assert_eq!(questions[0].cloud.text.as_deref(), Some("Use two spaces."));
    answer(&mut second, &mut cloud, &questions[0], CloudAnswer::Cloud);
    sync(&mut first, &mut cloud, &mut first_new);
    assert_eq!(first.files(), second.files());
    assert_eq!(
        current(&first),
        [("tests.cloud-a".to_owned(), "Use two spaces.".to_owned())]
    );
}

#[test]
fn a_page_changed_twice_can_keep_both_texts() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    first.write_page("guide", "Start.");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    first.write_page("guide", "From first.");
    second.write_page("guide", "From second.");
    first.sync(&mut cloud);
    second.sync(&mut cloud);
    let questions = ask(&second, &BTreeSet::new());
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].answers.len(), 3);
    assert!(questions[0]
        .cloud
        .text
        .as_deref()
        .unwrap()
        .contains("From first."));
    answer(&mut second, &mut cloud, &questions[0], CloudAnswer::Both);
    first.sync(&mut cloud);
    let text = &first.files()[&page_portable("guide")];
    assert!(text.contains("From first.") && text.contains("From second."));
    assert_eq!(first.files(), second.files());
    assert!(second.state.conflicts.is_empty());
}

#[test]
fn a_forgotten_page_that_changed_elsewhere_follows_either_answer() {
    for by in [CloudAnswer::ThisComputer, CloudAnswer::Cloud] {
        // Forgotten on the first computer, changed on the second; asked on each of them.
        for asked_on_second in [true, false] {
            let mut cloud = Cloud::default();
            let (mut first, mut second) = (Computer::new(), Computer::new());
            first.write_page("old", "Forget me.");
            first.sync(&mut cloud);
            second.sync(&mut cloud);
            let ledger = format!(
                "schema_version: 1\nentries:\n- fingerprint: {}\n  source_locator: wiki:old\n  reason: user-request\n  replacement: null\n  timestamp: 2026-12-24T00:00:00Z\n",
                sha256_digest(b"old")
            );
            fs::remove_file(first.page_path("old")).expect("forget");
            fs::write(first.root.path().join(SUPPRESSION_RELATIVE), ledger).expect("ledger");
            first.rebuild();
            second.write_page("old", "Changed here.");
            let (asked, other) = if asked_on_second {
                first.sync(&mut cloud);
                (&mut second, &mut first)
            } else {
                second.sync(&mut cloud);
                (&mut first, &mut second)
            };
            asked.sync(&mut cloud);
            let questions = ask(asked, &BTreeSet::new());
            assert_eq!(questions.len(), 1, "{questions:?}");
            answer(asked, &mut cloud, &questions[0], by);
            assert!(
                asked.state.conflicts.is_empty(),
                "{:?}",
                asked.state.conflicts
            );
            for _ in 0..2 {
                other.sync(&mut cloud);
                asked.sync(&mut cloud);
            }
            let kept = (by == CloudAnswer::ThisComputer) == asked_on_second;
            assert_eq!(
                asked.page_path("old").is_file(),
                kept,
                "{by:?} {asked_on_second}"
            );
            assert_eq!(asked.files(), other.files());
            assert!(other.state.conflicts.is_empty());
        }
    }
}

#[test]
fn a_claim_kept_in_another_place_settles_with_this_computer() {
    let mut cloud = Cloud::default();
    let (mut first, mut third) = (Computer::new(), Computer::new());
    let global = claim("user-root", 'a', "A fact.");
    first.write_claim(&global);
    first.sync(&mut cloud);
    let folder = super::super::cloud_apply::tests::knowledge_folder();
    third.attach_project(folder.path());
    let project = super::super::cloud_apply::tests::project_id();
    let moved = claim(&project, 'a', "A fact.");
    third.write_claim(&moved);
    third.sync(&mut cloud);
    let questions = ask(&third, &BTreeSet::new());
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].kind, CloudQuestionKind::OtherPlace);
    answer(
        &mut third,
        &mut cloud,
        &questions[0],
        CloudAnswer::ThisComputer,
    );
    third.sync(&mut cloud);
    assert!(third.state.conflicts.is_empty());
    assert!(third.files().contains_key(&claim_path(&moved)));
    // The project is not shared, so "everywhere" never takes the fact from another computer.
    first.sync(&mut cloud);
    assert!(first.files().contains_key(&claim_path(&global)));
}

#[test]
fn an_answer_does_not_fit_changed_content() {
    let mut cloud = Cloud::default();
    let (mut first, mut second) = (Computer::new(), Computer::new());
    let mut arrived = BTreeSet::new();
    let (tabs, spaces) = facts();
    first.write_claim(&tabs);
    second.write_claim(&spaces);
    first.sync(&mut cloud);
    sync(&mut second, &mut cloud, &mut arrived);
    let before = ask(&second, &arrived).remove(0);
    let mut dated = spaces.clone();
    dated.subject = Some("design/indent".to_owned());
    dated.lifetime = Some(ClaimLifetime::default()).filter(|lifetime| !lifetime.is_unused());
    dated.digest = claim_digest(&dated);
    second.write_claim(&dated);
    assert_ne!(ask(&second, &arrived).remove(0).id, before.id);
}

/// No answer could send a marked claim, so a saved difference about it asks nothing.
#[test]
fn nothing_is_asked_about_a_marked_claim() {
    let mut cloud = Cloud::default();
    let mut computer = Computer::new();
    let (mut fact, _) = facts();
    computer.write_claim(&fact);
    computer.sync(&mut cloud);
    let path = claim_path(&fact);
    let mut other = cloud.items[&path].clone();
    let mut changed = fact.clone();
    changed.normalized_fact = "Changed elsewhere.".to_owned();
    changed.digest = claim_digest(&changed);
    other.content = crate::rag::render_claim_markdown(&changed).expect("render");
    computer.state.conflicts.insert(
        path,
        CloudConflict {
            kind: CloudConflictKind::DeletedInCloud,
            cloud: other,
        },
    );
    assert_eq!(ask(&computer, &BTreeSet::new()).len(), 1);
    crate::rag::set_kept_here(&mut fact, true);
    computer.write_claim(&fact);
    assert!(ask(&computer, &BTreeSet::new()).is_empty());
}
